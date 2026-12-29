//! Post-edit reuse advisories for missing sibling inheritance and semantic vector clones.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::context::ast::metrics::is_test_file_path;
use crate::context::ast::{
    AstEngine, AstLanguage, extract_polyglot_trait_bindings, extract_trait_bindings,
};
use crate::context::db::{CodeGraphDb, bytes_to_f32_vec};
use crate::mcp::tools::gate_exemptions::is_exempt_from_loc_limit;

use super::reusability::{
    ClonePairKey, canonical_clone_key, clone_similarity_threshold, compute_cosine_similarity,
    is_os_build_sibling_pair_cached, is_role_mismatched_clone, is_thin_same_name_passthrough,
    strip_body_comments,
};
use super::reuse_guard::{
    IndexedSym, contains_word_ci, is_abstraction_indexed, is_abstraction_symbol,
    is_concrete_type_sym, is_go_struct_sig, load_impl_edges, load_indexed_symbols,
    normalize_cmp, normalize_rel, parent_dir_of,
};

const TIER1_MARKER_TRAITS: &[&str] = &[
    "Default", "Debug", "Display", "Clone", "Copy", "PartialEq", "Eq",
    "PartialOrd", "Ord", "Hash", "Send", "Sync", "From", "Into", "TryFrom",
    "TryInto", "AsRef", "AsMut", "Deref", "DerefMut", "Drop", "ToString",
    "Serialize", "Deserialize", "Generic", "NamedTuple", "TypedDict",
    "IAsyncDisposable", "IEquatable", "IComparable", "AutoCloseable",
    "IFormattable", "ICloneable",
];

fn is_marker_or_stdlib_trait(raw_trait: &str) -> bool {
    let head = raw_trait
        .split('<')
        .next()
        .unwrap_or(raw_trait)
        .split('[')
        .next()
        .unwrap_or(raw_trait)
        .trim();
    let leaf = head
        .rsplit("::")
        .next()
        .unwrap_or(head)
        .rsplit('.')
        .next()
        .unwrap_or(head);
    crate::context::ast::polyglot_traits::NOISE_SUPERTYPES.contains(&leaf)
        || TIER1_MARKER_TRAITS.contains(&leaf)
}

struct DirBaseIndex<'a> {
    dir_bases: HashMap<String, Vec<&'a IndexedSym>>,
    impl_sources: HashSet<(String, String)>,
}

fn build_dir_bases<'a>(db: &CodeGraphDb, all_syms: &'a [IndexedSym]) -> DirBaseIndex<'a> {
    let mut impl_counts: HashMap<String, usize> = HashMap::new();
    let mut impl_dirs: HashMap<String, HashSet<String>> = HashMap::new();
    let mut impl_sources: HashSet<(String, String)> = HashSet::new();
    for (target_id, src_path, src_name) in load_impl_edges(db) {
        *impl_counts.entry(target_id.clone()).or_insert(0) += 1;
        impl_sources.insert((normalize_cmp(&src_path), src_name.to_ascii_lowercase()));
        let dir = normalize_cmp(&parent_dir_of(&src_path));
        if !dir.is_empty() {
            impl_dirs.entry(target_id).or_default().insert(dir);
        }
    }

    let mut dir_bases: HashMap<String, Vec<&'a IndexedSym>> = HashMap::new();
    let mut inserted: HashSet<(String, &str)> = HashSet::new();
    for sym in all_syms {
        let count = impl_counts.get(&sym.id).copied().unwrap_or(0);
        // Require explicit abstraction signal (trait/interface/abstract/Base*) or >=2 implementors
        // so concrete UI components extended once do not spam unrelated sibling files.
        let is_explicit_abs =
            is_abstraction_symbol(&sym.name, &sym.kind, Some(sym.signature.as_str()), 0);
        if count < 1 || !is_abstraction_indexed(sym, count) || (!is_explicit_abs && count < 2) {
            continue;
        }
        let own_dir = normalize_cmp(&parent_dir_of(&sym.file_path));
        if !own_dir.is_empty() && inserted.insert((own_dir.clone(), sym.id.as_str())) {
            dir_bases.entry(own_dir).or_default().push(sym);
        }
        if let Some(dirs) = impl_dirs.get(&sym.id) {
            for dir in dirs {
                if inserted.insert((dir.clone(), sym.id.as_str())) {
                    dir_bases.entry(dir.clone()).or_default().push(sym);
                }
            }
        }
    }
    for list in dir_bases.values_mut() {
        list.sort_by(|a, b| {
            impl_counts
                .get(&b.id)
                .copied()
                .unwrap_or(0)
                .cmp(&impl_counts.get(&a.id).copied().unwrap_or(0))
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.file_path.cmp(&b.file_path))
        });
    }
    DirBaseIndex {
        dir_bases,
        impl_sources,
    }
}

fn collect_missing_inheritance_advisories(
    proj_path: &Path,
    db: &CodeGraphDb,
    touched_files: &[String],
) -> Vec<String> {
    let mut advisories = Vec::new();
    let all_syms = load_indexed_symbols(db, "");
    let index = build_dir_bases(db, &all_syms);

    let mut seen = HashSet::new();
    for rel in touched_files {
        let norm = normalize_rel(rel);
        let norm_cmp = normalize_cmp(&norm);
        if !seen.insert(norm_cmp.clone()) {
            continue;
        }
        if is_test_file_path(&norm) || is_exempt_from_loc_limit(&norm) {
            continue;
        }
        let Some(bases) = index.dir_bases.get(&normalize_cmp(&parent_dir_of(&norm))) else {
            continue;
        };
        let other_bases: Vec<&&IndexedSym> = bases
            .iter()
            .filter(|b| normalize_cmp(&b.file_path) != norm_cmp)
            .collect();
        if other_bases.is_empty() {
            continue;
        }
        let full = proj_path.join(&norm);
        let Ok(content) = std::fs::read_to_string(&full) else {
            continue;
        };
        let lang = AstLanguage::from_path(&norm);
        if !lang.is_supported() {
            continue;
        }
        let syms = AstEngine::extract_symbols(&content, lang);
        let bindings = if let Some(tree) = AstEngine::parse(&content, lang) {
            extract_trait_bindings(tree.root_node(), content.as_bytes(), lang).1
        } else if lang.is_tier2() {
            extract_polyglot_trait_bindings(&content, lang).1
        } else {
            Vec::new()
        };
        let lines: Vec<&str> = content.lines().collect();
        let base_names_low: Vec<String> = other_bases.iter().map(|b| b.name.to_lowercase()).collect();
        for sym in syms {
            if !is_concrete_type_sym(&sym.kind, &sym.signature)
                || is_abstraction_symbol(&sym.name, &sym.kind, Some(&sym.signature), 0)
            {
                continue;
            }
            if index
                .impl_sources
                .contains(&(norm_cmp.clone(), sym.name.to_ascii_lowercase()))
            {
                continue;
            }
            if bindings.iter().any(|b| {
                let leaf = b
                    .implementor_name
                    .rsplit("::")
                    .next()
                    .and_then(|s| s.rsplit('.').next())
                    .unwrap_or(&b.implementor_name);
                leaf == sym.name && !is_marker_or_stdlib_trait(&b.trait_name)
            }) {
                continue;
            }
            let start_idx = sym.start_line.saturating_sub(1).min(lines.len());
            let end_idx = sym.end_line.min(lines.len()).max(start_idx);
            let sym_code_low = strip_body_comments(&lines[start_idx..end_idx]).to_lowercase();
            if base_names_low.iter().any(|b| contains_word_ci(&sym_code_low, b)) {
                continue;
            }
            let base = other_bases[0];
            let label = if sym.kind == "struct"
                || (sym.kind == "type" && is_go_struct_sig(&sym.signature.to_ascii_lowercase()))
            {
                "Struct"
            } else if sym.kind == "record" {
                "Record"
            } else {
                "Class"
            };
            advisories.push(format!(
                "- {} `{}` in `{}` does not extend/implement or reference sibling abstraction `{}` (`{}:L{}`). Verify whether it should extend/compose it.",
                label,
                sym.name, norm, base.name, normalize_rel(&base.file_path), base.start_line
            ));
        }
    }
    advisories
}

fn collect_vector_clone_advisories(
    proj_path: &Path,
    db: &CodeGraphDb,
    touched_files: &[String],
) -> Vec<String> {
    let touched_set: HashSet<String> = touched_files.iter().map(|f| normalize_cmp(f)).collect();
    if touched_set.is_empty() {
        return Vec::new();
    }
    let active_model =
        crate::ml::embeddings::code_model::active_code_embedding_model_id(proj_path);
    let Ok(mut stmt) = db.conn.prepare(
        "SELECT s.name, s.kind, s.file_path, s.signature, sv.vector, s.start_line, s.end_line
         FROM symbols s
         JOIN symbol_vectors sv ON s.id = sv.symbol_id
         WHERE sv.model_version = ?1
           AND s.kind IN ('function', 'method', 'class', 'struct', 'record', 'type')
         ORDER BY s.id ASC",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map(rusqlite::params![active_model], |row| {
        let raw: Vec<u8> = row.get(4)?;
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            normalize_rel(&row.get::<_, String>(2)?),
            row.get::<_, Option<String>>(3)?.unwrap_or_default(),
            bytes_to_f32_vec(&raw),
            row.get::<_, i64>(5).unwrap_or(0).max(0) as usize,
            row.get::<_, i64>(6).unwrap_or(0).max(0) as usize,
        ))
    }) else {
        return Vec::new();
    };
    type VectorSymRow = (String, String, String, String, Vec<f32>, usize, usize);
    let entries: Vec<VectorSymRow> = rows
        .flatten()
        .filter(|(_, k, f, sig, v, _, _)| {
            !v.is_empty()
                && !is_test_file_path(f)
                && (k != "type" || is_go_struct_sig(&sig.to_ascii_lowercase()))
        })
        .collect();
    let mut file_cache: HashMap<String, Option<Vec<String>>> = HashMap::new();
    let mut build_tag_cache: HashMap<String, Option<String>> = HashMap::new();
    let mut best_pairs: HashMap<ClonePairKey, (f32, String)> = HashMap::new();
    for (name_a, kind_a, file_a, sig_a, vec_a, start_a, end_a) in &entries {
        let cmp_a = normalize_cmp(file_a);
        if !touched_set.contains(&cmp_a) {
            continue;
        }
        let is_type_a = is_concrete_type_sym(kind_a, sig_a);
        let min_floor = if is_type_a { 0.92_f32 } else { 0.88_f32 };
        for (name_b, kind_b, file_b, sig_b, vec_b, start_b, end_b) in &entries {
            let cmp_b = normalize_cmp(file_b);
            if cmp_a == cmp_b || is_type_a != is_concrete_type_sym(kind_b, sig_b) {
                continue;
            }
            let sim = compute_cosine_similarity(vec_a, vec_b);
            if sim < min_floor {
                continue;
            }
            let threshold = clone_similarity_threshold(file_a, file_b, is_type_a);
            if sim >= threshold
                && !is_role_mismatched_clone(name_a, name_b)
                && !is_os_build_sibling_pair_cached(
                    Some(proj_path),
                    file_a,
                    file_b,
                    &mut build_tag_cache,
                )
            {
                if !is_type_a
                    && name_a.eq_ignore_ascii_case(name_b)
                    && (is_thin_same_name_passthrough(
                        proj_path,
                        file_a,
                        name_a,
                        *start_a,
                        *end_a,
                        &mut file_cache,
                    ) || is_thin_same_name_passthrough(
                        proj_path,
                        file_b,
                        name_b,
                        *start_b,
                        *end_b,
                        &mut file_cache,
                    ))
                {
                    continue;
                }
                let (pair_key, _) = canonical_clone_key(&cmp_a, name_a, &cmp_b, name_b);
                let msg = format!(
                    "- Semantic duplicate ({:.0}% match): `{}` (`{}`) vs `{}` (`{}`). Consider reusing or extracting a shared abstraction.",
                    sim * 100.0, name_a, file_a, name_b, file_b
                );
                let replace = match best_pairs.get(&pair_key) {
                    None => true,
                    Some((prev_sim, prev_msg)) => {
                        sim > *prev_sim || (sim == *prev_sim && msg < *prev_msg)
                    }
                };
                if replace {
                    best_pairs.insert(pair_key, (sim, msg));
                }
            }
        }
    }
    let mut hits: Vec<(f32, String)> = best_pairs.into_values().collect();
    hits.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.cmp(&b.1))
    });
    hits.truncate(5);
    hits.into_iter().map(|(_, msg)| msg).collect()
}

/// Collects non-blocking post-edit advisories for missing sibling inheritance and semantic clones.
pub fn collect_post_edit_reuse_advisories(
    proj_path: &Path,
    touched_files: &[String],
) -> Vec<String> {
    let db_path = proj_path.join(".agent-context").join("code_graph.db");
    if !db_path.is_file() {
        return Vec::new();
    }
    let Ok(db) = CodeGraphDb::open_read_only(&db_path) else {
        return Vec::new();
    };
    let mut out = collect_missing_inheritance_advisories(proj_path, &db, touched_files);
    out.extend(collect_vector_clone_advisories(proj_path, &db, touched_files));
    out
}
