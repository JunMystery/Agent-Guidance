use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::context::ast::metrics::is_test_file_path;
use crate::context::db::vectors::dot_similarity;
use crate::context::db::{bytes_to_f32_vec, CodeGraphDb};
use super::reuse_guard::{
    is_abstraction_symbol, is_concrete_type_sym, is_go_struct_sig, normalize_cmp, normalize_rel,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReusableSymbol {
    pub name: String,
    pub file_path: String,
    pub symbol_kind: String,
    pub fan_in: usize,
    pub callers: Vec<String>,
    pub is_shared_location: bool,
    pub reusability_score: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BaseAbstractionEntry {
    pub name: String,
    pub file_path: String,
    pub kind: String,
    pub implementor_count: usize,
    pub is_shared_location: bool,
    pub signature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SemanticClonePair {
    pub symbol_a: String,
    pub file_a: String,
    pub symbol_b: String,
    pub file_b: String,
    pub similarity: f32,
    pub recommendation: String,
}

pub(super) fn clone_similarity_threshold(file_a: &str, file_b: &str, is_type: bool) -> f32 {
    let dir_a = super::reuse_guard::parent_dir_of(file_a);
    let dir_b = super::reuse_guard::parent_dir_of(file_b);
    let base: f32 = if dir_a.eq_ignore_ascii_case(&dir_b)
        || is_shared_path(file_a)
        || is_shared_path(file_b)
    {
        0.88
    } else if super::leiden::extract_macro_subsystem(file_a)
        == super::leiden::extract_macro_subsystem(file_b)
    {
        0.90
    } else {
        0.95
    };
    if is_type { base.max(0.92) } else { base }
}

pub fn is_shared_path(path: &str) -> bool {
    let lower = path.to_lowercase().replace('\\', "/");
    lower.contains("/shared/")
        || lower.starts_with("shared/")
        || lower.contains("/common/")
        || lower.starts_with("common/")
        || lower.contains("/utils/")
        || lower.starts_with("utils/")
        || lower.contains("/helpers/")
        || lower.starts_with("helpers/")
        || lower.contains("/core/")
        || lower.starts_with("core/")
}

pub fn calculate_reusability_score(fan_in: usize, is_shared_dir: bool, is_public: bool) -> f32 {
    let mut score = (fan_in as f32) * 2.0;
    if is_shared_dir {
        score += 5.0;
    }
    if is_public {
        score += 1.5;
    }
    score
}

pub fn compute_cosine_similarity(v1: &[f32], v2: &[f32]) -> f32 {
    if v1.len() != v2.len() || v1.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0f32;
    let mut n1 = 0.0f32;
    let mut n2 = 0.0f32;
    for (a, b) in v1.iter().zip(v2.iter()) {
        dot += a * b;
        n1 += a * a;
        n2 += b * b;
    }
    if n1 <= 0.0 || n2 <= 0.0 {
        0.0
    } else {
        (dot / (n1.sqrt() * n2.sqrt())).clamp(-1.0, 1.0)
    }
}

const OS_BUILD_SUFFIXES: &[&str] = &[
    "_unix", "_windows", "_linux", "_darwin", "_bsd", "_android", "_ios",
    "_js", "_wasm", "_plan9", "_solaris", "_freebsd", "_openbsd", "_netbsd",
];

fn split_os_build_stem(rel_path: &str) -> Option<(String, String)> {
    let norm = normalize_rel(rel_path);
    let (dir, fname) = norm.rsplit_once('/').map_or(("", norm.as_str()), |(d, f)| (d, f));
    let stem = fname.rsplit_once('.').map_or(fname, |(s, _)| s).to_ascii_lowercase();
    for sfx in OS_BUILD_SUFFIXES {
        if let Some(base) = stem.strip_suffix(sfx)
            && !base.is_empty()
        {
            return Some((format!("{}/{}", dir, base).to_ascii_lowercase(), (*sfx).to_string()));
        }
    }
    None
}

fn has_go_build_constraint(project_path: &Path, rel_path: &str) -> Option<String> {
    if !rel_path.to_ascii_lowercase().ends_with(".go") {
        return None;
    }
    let content = std::fs::read_to_string(project_path.join(rel_path)).ok()?;
    for line in content.lines().take(12) {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("//go:build") {
            return Some(rest.trim().to_string());
        }
        if let Some(rest) = trimmed.strip_prefix("// +build") {
            return Some(rest.trim().to_string());
        }
        if trimmed.starts_with("package ") {
            break;
        }
    }
    None
}

/// Returns true when two files are platform-specific build-tag siblings (e.g. `foo_unix.go` vs `foo_windows.go`).
/// Caches Go build-constraint reads and skips disk I/O unless both files are `.go` files in the same directory.
pub(super) fn is_os_build_sibling_pair_cached(
    project_path: Option<&Path>,
    file_a: &str,
    file_b: &str,
    build_tag_cache: &mut HashMap<String, Option<String>>,
) -> bool {
    if let (Some((base_a, sfx_a)), Some((base_b, sfx_b))) =
        (split_os_build_stem(file_a), split_os_build_stem(file_b))
        && base_a == base_b
        && sfx_a != sfx_b
    {
        return true;
    }
    if let Some(root) = project_path {
        let norm_a = normalize_rel(file_a);
        let norm_b = normalize_rel(file_b);
        if norm_a.to_ascii_lowercase().ends_with(".go")
            && norm_b.to_ascii_lowercase().ends_with(".go")
        {
            let dir_a = norm_a.rsplit_once('/').map(|(d, _)| d.to_ascii_lowercase());
            let dir_b = norm_b.rsplit_once('/').map(|(d, _)| d.to_ascii_lowercase());
            if dir_a == dir_b {
                let tag_a = build_tag_cache
                    .entry(norm_a.clone())
                    .or_insert_with(|| has_go_build_constraint(root, &norm_a))
                    .clone();
                let tag_b = build_tag_cache
                    .entry(norm_b.clone())
                    .or_insert_with(|| has_go_build_constraint(root, &norm_b))
                    .clone();
                if let (Some(ta), Some(tb)) = (tag_a, tag_b)
                    && ta != tb
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Convenience wrapper for single checks/tests; hot loops should use `is_os_build_sibling_pair_cached`.
#[cfg(test)]
pub(super) fn is_os_build_sibling_pair(
    project_path: Option<&Path>,
    file_a: &str,
    file_b: &str,
) -> bool {
    let mut cache = HashMap::new();
    is_os_build_sibling_pair_cached(project_path, file_a, file_b, &mut cache)
}

fn is_request_handler_name(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low.starts_with("handle") || low.ends_with("handler") || low.ends_with("endpoint")
}

fn is_small_header_helper_name(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    (low.starts_with("set") || low.starts_with("write") || low.starts_with("add") || low.starts_with("apply"))
        && (low.contains("header") || low.contains("cors"))
}

/// Filters noisy clone pairs matching an HTTP/request handler against a small header utility.
pub(super) fn is_role_mismatched_clone(name_a: &str, name_b: &str) -> bool {
    (is_request_handler_name(name_a) && is_small_header_helper_name(name_b))
        || (is_request_handler_name(name_b) && is_small_header_helper_name(name_a))
}

fn has_control_flow_keyword(code: &str) -> bool {
    const KEYWORDS: &[&str] = &["if", "for", "while", "switch", "match", "loop"];
    code.split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|tok| KEYWORDS.contains(&tok))
}

fn has_lock_guard_marker(code_low: &str) -> bool {
    const MARKERS: &[&str] = &[
        ".lock(",
        ".rlock(",
        ".unlock(",
        ".runlock(",
        "defer ",
        "lock_guard",
        "scoped_lock",
    ];
    MARKERS.iter().any(|m| code_low.contains(m))
}

fn has_closure_marker(code: &str) -> bool {
    if code.contains("func(")
        || code.contains("func (")
        || code.contains("function(")
        || code.contains("function (")
        || code.contains("=>")
        || code.contains("lambda")
    {
        return true;
    }
    let bytes = code.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'|'
            && (i == 0 || bytes[i - 1] != b'|')
            && bytes.get(i + 1) != Some(&b'|')
            && let Some(rel_end) = code[i + 1..].find('|')
        {
            let end_idx = i + 1 + rel_end;
            let inner = &code[i + 1..end_idx];
            if bytes.get(end_idx + 1) != Some(&b'|')
                && !inner.is_empty()
                && inner == inner.trim()
                && inner.len() <= 40
                && !inner.contains('\n')
                && !inner.contains(" | ")
                && inner.chars().all(|c| {
                    c.is_alphanumeric()
                        || matches!(c, '_' | ',' | ' ' | ':' | '&' | '*' | '<' | '>')
                })
            {
                return true;
            }
            i = end_idx + 1;
            continue;
        }
        i += 1;
    }
    false
}

fn delegates_same_name_call(code_low: &str, name_low: &str) -> bool {
    for prefix in ['.', ':'] {
        let needle = if prefix == ':' {
            format!("::{}(", name_low)
        } else {
            format!(".{}(", name_low)
        };
        if code_low.contains(&needle) {
            return true;
        }
    }
    false
}

pub(super) fn strip_body_comments(lines: &[&str]) -> String {
    let mut out = String::new();
    let mut in_block = false;
    for raw in lines {
        let mut chars = raw.chars().peekable();
        while let Some(ch) = chars.next() {
            if in_block {
                if ch == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    in_block = false;
                }
                continue;
            }
            if ch == '/' && chars.peek() == Some(&'/') {
                break;
            }
            if ch == '/' && chars.peek() == Some(&'*') {
                chars.next();
                in_block = true;
                continue;
            }
            if ch == '#' {
                break;
            }
            out.push(ch);
        }
        out.push('\n');
    }
    out
}

/// Returns true when a symbol is a short pass-through wrapper delegating to a same-name method
/// (either directly or inside a closure callback such as `exec(func(c) { return c.Method(...) })`).
pub(super) fn is_thin_same_name_passthrough(
    project_path: &Path,
    file_path: &str,
    symbol_name: &str,
    start_line: usize,
    end_line: usize,
    cache: &mut HashMap<String, Option<Vec<String>>>,
) -> bool {
    if start_line == 0 || end_line < start_line || (end_line - start_line + 1) > 10 {
        return false;
    }
    let norm = normalize_rel(file_path);
    let lines_opt = cache.entry(norm.clone()).or_insert_with(|| {
        std::fs::read_to_string(project_path.join(&norm))
            .ok()
            .map(|content| content.lines().map(str::to_string).collect())
    });
    let Some(lines) = lines_opt.as_ref() else {
        return false;
    };
    let s_idx = start_line.saturating_sub(1);
    let e_idx = end_line.min(lines.len());
    if s_idx >= e_idx {
        return false;
    }
    let slice: Vec<&str> = lines[s_idx..e_idx].iter().map(String::as_str).collect();
    let stripped = strip_body_comments(&slice);
    let mut body_lines: Vec<String> = Vec::new();
    for (i, l) in stripped.lines().enumerate() {
        let t = l.trim();
        if i == 0 {
            let inline = t
                .find('{')
                .map(|pos| t[pos + 1..].trim().trim_end_matches('}').trim())
                .or_else(|| {
                    t.find("=>")
                        .map(|pos| t[pos + 2..].trim().trim_end_matches([';', '}']).trim())
                });
            if let Some(code) = inline
                && !code.is_empty()
            {
                body_lines.push(code.to_string());
            }
            continue;
        }
        if t.is_empty() || matches!(t, "{" | "}" | "});" | "})" | ");") {
            continue;
        }
        body_lines.push(t.to_string());
        if body_lines.len() > 6 {
            return false;
        }
    }
    if body_lines.is_empty() {
        return false;
    }
    let body = body_lines.join("\n");
    let body_low = body.to_ascii_lowercase();
    let name_low = symbol_name.to_ascii_lowercase();
    if has_control_flow_keyword(&body_low) || !delegates_same_name_call(&body_low, &name_low) {
        return false;
    }
    let closure_sig_and_body = format!("{}\n{}", slice.first().copied().unwrap_or(""), body);
    body_lines.len() <= 3
        || ((has_closure_marker(&closure_sig_and_body) || has_lock_guard_marker(&body_low))
            && body_lines.len() <= 6)
}

pub(super) type ClonePairKey = ((String, String), (String, String));

pub(super) fn canonical_clone_key(
    cmp_a: &str,
    name_a: &str,
    cmp_b: &str,
    name_b: &str,
) -> (ClonePairKey, bool) {
    let key_a = (cmp_a.to_string(), name_a.to_ascii_lowercase());
    let key_b = (cmp_b.to_string(), name_b.to_ascii_lowercase());
    if key_a <= key_b {
        ((key_a, key_b), false)
    } else {
        ((key_b, key_a), true)
    }
}

#[cfg(test)]
pub fn analyze_project_reusability(project_path: &Path) -> Result<String> {
    analyze_project_reusability_for_query(project_path, None)
}

fn query_tokens(query: Option<&str>) -> Vec<String> {
    const STOP: &[&str] = &[
        "the", "and", "for", "with", "that", "this", "from", "into", "are", "how",
        "find", "audit", "check", "reuse", "reusable", "shared", "duplicate", "clone", "code",
    ];
    query
        .unwrap_or("")
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .map(|w| w.to_ascii_lowercase())
        .filter(|w| w.len() >= 2 && !STOP.contains(&w.as_str()))
        .collect()
}

fn token_score(tokens: &[String], fields: &[&str]) -> usize {
    if tokens.is_empty() {
        return 0;
    }
    let hay = fields.join(" ").to_ascii_lowercase();
    tokens.iter().filter(|t| hay.contains(t.as_str())).count()
}

const MAX_UNFILTERED_CLONE_VECTORS: usize = 1500;
const MAX_QUERY_MATCHED_CLONE_VECTORS: usize = 400;
const MAX_QUERY_CORPUS_CLONE_VECTORS: usize = 2500;

struct CloneScanEntry {
    id: String,
    name: String,
    file_path: String,
    file_cmp: String,
    is_type: bool,
    unit_vec: Vec<f32>,
    start_line: usize,
    end_line: usize,
    q_score: usize,
    is_shared: bool,
    fan_in: usize,
}

fn normalize_unit_vector(vec: Vec<f32>) -> Option<Vec<f32>> {
    if vec.is_empty() {
        return None;
    }
    let norm_sq: f32 = vec.iter().map(|v| v * v).sum();
    if !norm_sq.is_finite() || norm_sq <= 1e-12 {
        return None;
    }
    let inv_norm = norm_sq.sqrt().recip();
    Some(vec.into_iter().map(|v| v * inv_norm).collect())
}

fn check_cancelled(cancellation: Option<&AtomicBool>) -> Result<()> {
    if cancellation.is_some_and(|c| c.load(Ordering::Relaxed)) {
        anyhow::bail!("Reusability analysis cancelled");
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn score_and_record_pair(
    project_path: &Path,
    a: &CloneScanEntry,
    b: &CloneScanEntry,
    direct_calls_from: &HashMap<String, HashSet<String>>,
    broad_floor: f32,
    file_cache: &mut HashMap<String, Option<Vec<String>>>,
    build_tag_cache: &mut HashMap<String, Option<String>>,
    best_pairs: &mut HashMap<ClonePairKey, SemanticClonePair>,
) {
    if a.file_cmp == b.file_cmp || a.is_type != b.is_type {
        return;
    }
    // Cheap SIMD dot-product floor check FIRST before string allocations or disk I/O.
    let min_floor = if a.is_type { 0.92_f32 } else { 0.88_f32 }.max(broad_floor);
    let sim = dot_similarity(&a.unit_vec, &b.unit_vec);
    if sim < min_floor {
        return;
    }
    let threshold = clone_similarity_threshold(&a.file_path, &b.file_path, a.is_type).max(broad_floor);
    if sim < threshold {
        return;
    }
    if a.name.eq_ignore_ascii_case(&b.name)
        && (direct_calls_from
            .get(&a.id)
            .is_some_and(|targets| targets.contains(&b.id))
            || direct_calls_from
                .get(&b.id)
                .is_some_and(|targets| targets.contains(&a.id)))
    {
        return;
    }
    if is_role_mismatched_clone(&a.name, &b.name)
        || is_os_build_sibling_pair_cached(
            Some(project_path),
            &a.file_path,
            &b.file_path,
            build_tag_cache,
        )
    {
        return;
    }
    if !a.is_type
        && a.name.eq_ignore_ascii_case(&b.name)
        && (is_thin_same_name_passthrough(
            project_path,
            &a.file_path,
            &a.name,
            a.start_line,
            a.end_line,
            file_cache,
        ) || is_thin_same_name_passthrough(
            project_path,
            &b.file_path,
            &b.name,
            b.start_line,
            b.end_line,
            file_cache,
        ))
    {
        return;
    }
    let (pair_key, swapped) = canonical_clone_key(&a.file_cmp, &a.name, &b.file_cmp, &b.name);
    let (sym_a, f_a, sym_b, f_b) = if swapped {
        (&b.name, &b.file_path, &a.name, &a.file_path)
    } else {
        (&a.name, &a.file_path, &b.name, &b.file_path)
    };
    if best_pairs
        .get(&pair_key)
        .is_none_or(|prev| sim > prev.similarity)
    {
        best_pairs.insert(
            pair_key,
            SemanticClonePair {
                symbol_a: sym_a.clone(),
                file_a: f_a.clone(),
                symbol_b: sym_b.clone(),
                file_b: f_b.clone(),
                similarity: sim,
                recommendation: "Review for shared helper or common abstraction".to_string(),
            },
        );
    }
}

fn sort_clone_pairs(best_pairs: HashMap<ClonePairKey, SemanticClonePair>) -> Vec<SemanticClonePair> {
    let mut clone_pairs: Vec<SemanticClonePair> = best_pairs.into_values().collect();
    clone_pairs.sort_by(|a, b| {
        b.similarity
            .partial_cmp(&a.similarity)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.file_a.cmp(&b.file_a))
            .then_with(|| a.symbol_a.cmp(&b.symbol_a))
            .then_with(|| a.file_b.cmp(&b.file_b))
            .then_with(|| a.symbol_b.cmp(&b.symbol_b))
    });
    clone_pairs
}

fn detect_semantic_clones(
    project_path: &Path,
    entries: &[CloneScanEntry],
    direct_calls_from: &HashMap<String, HashSet<String>>,
    q_tokens: &[String],
    broad_floor: f32,
    cancellation: Option<&AtomicBool>,
) -> Result<Vec<SemanticClonePair>> {
    let mut file_cache: HashMap<String, Option<Vec<String>>> = HashMap::new();
    let mut build_tag_cache: HashMap<String, Option<String>> = HashMap::new();
    let mut best_pairs: HashMap<ClonePairKey, SemanticClonePair> = HashMap::new();

    if !q_tokens.is_empty() {
        let mut matched_indices: Vec<usize> = entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| (e.q_score > 0).then_some(i))
            .collect();
        matched_indices.sort_by(|&a, &b| {
            entries[b]
                .q_score
                .cmp(&entries[a].q_score)
                .then_with(|| entries[b].is_shared.cmp(&entries[a].is_shared))
                .then_with(|| entries[b].fan_in.cmp(&entries[a].fan_in))
                .then_with(|| entries[a].file_path.cmp(&entries[b].file_path))
                .then_with(|| entries[a].name.cmp(&entries[b].name))
        });
        matched_indices.truncate(MAX_QUERY_MATCHED_CLONE_VECTORS);
        if matched_indices.is_empty() {
            return Ok(Vec::new());
        }
        let matched_set: HashSet<usize> = matched_indices.iter().copied().collect();
        let corpus_indices: Vec<usize> = if entries.len() > MAX_QUERY_CORPUS_CLONE_VECTORS {
            let mut rest: Vec<usize> = (0..entries.len())
                .filter(|i| !matched_set.contains(i))
                .collect();
            rest.sort_by(|&a, &b| {
                entries[b]
                    .is_shared
                    .cmp(&entries[a].is_shared)
                    .then_with(|| entries[b].fan_in.cmp(&entries[a].fan_in))
                    .then_with(|| entries[a].file_path.cmp(&entries[b].file_path))
                    .then_with(|| entries[a].name.cmp(&entries[b].name))
            });
            let mut combined = matched_indices.clone();
            let remain = MAX_QUERY_CORPUS_CLONE_VECTORS.saturating_sub(combined.len());
            combined.extend(rest.into_iter().take(remain));
            combined
        } else {
            (0..entries.len()).collect()
        };

        for &i in &matched_indices {
            check_cancelled(cancellation)?;
            for &j in &corpus_indices {
                if j == i || (matched_set.contains(&j) && j < i) {
                    continue;
                }
                score_and_record_pair(
                    project_path,
                    &entries[i],
                    &entries[j],
                    direct_calls_from,
                    broad_floor,
                    &mut file_cache,
                    &mut build_tag_cache,
                    &mut best_pairs,
                );
            }
        }
        return Ok(sort_clone_pairs(best_pairs));
    }

    let mut indices: Vec<usize> = (0..entries.len()).collect();
    if indices.len() > MAX_UNFILTERED_CLONE_VECTORS {
        indices.sort_by(|&a, &b| {
            entries[b]
                .is_shared
                .cmp(&entries[a].is_shared)
                .then_with(|| entries[b].fan_in.cmp(&entries[a].fan_in))
                .then_with(|| entries[a].file_path.cmp(&entries[b].file_path))
                .then_with(|| entries[a].name.cmp(&entries[b].name))
        });
        indices.truncate(MAX_UNFILTERED_CLONE_VECTORS);
    }
    for pos in 0..indices.len() {
        check_cancelled(cancellation)?;
        let i = indices[pos];
        for &j in &indices[(pos + 1)..] {
            score_and_record_pair(
                project_path,
                &entries[i],
                &entries[j],
                direct_calls_from,
                broad_floor,
                &mut file_cache,
                &mut build_tag_cache,
                &mut best_pairs,
            );
        }
    }
    Ok(sort_clone_pairs(best_pairs))
}

#[cfg(test)]
pub fn analyze_project_reusability_for_query(
    project_path: &Path,
    query: Option<&str>,
) -> Result<String> {
    analyze_project_reusability_for_query_cancellable(project_path, query, None)
}

pub fn analyze_project_reusability_for_query_cancellable(
    project_path: &Path,
    query: Option<&str>,
    cancellation: Option<&AtomicBool>,
) -> Result<String> {
    check_cancelled(cancellation)?;
    let db = CodeGraphDb::open_for_project(project_path)?;

    // 1. Fetch symbols & compute fan-in / inheritance topology
    let mut stmt = db.conn.prepare(
        "SELECT id, name, kind, file_path, signature, COALESCE(is_abstract, 0) FROM symbols WHERE kind IN ('function', 'method', 'struct', 'record', 'class', 'interface', 'trait', 'protocol', 'type', 'type_alias') ORDER BY id ASC"
    )?;
    let symbol_rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            normalize_rel(&row.get::<_, String>(3)?),
            row.get::<_, Option<String>>(4)?,
            row.get::<_, i64>(5)? != 0,
        ))
    })?;

    let mut symbols = Vec::new();
    for row in symbol_rows.flatten() {
        symbols.push(row);
    }

    // 2. Fetch edges to calculate fan-in (callers only) and implementor counts
    let mut edge_stmt = db.conn.prepare("SELECT target_id, source_id, edge_type FROM symbol_edges")?;
    let mut callers_map: HashMap<String, HashSet<String>> = HashMap::new();
    let mut direct_calls_from: HashMap<String, HashSet<String>> = HashMap::new();
    let mut impl_counts: HashMap<String, usize> = HashMap::new();
    let edge_rows = edge_stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
    })?;
    for (target, source, etype) in edge_rows.flatten() {
        if etype == "calls" {
            direct_calls_from
                .entry(source.clone())
                .or_default()
                .insert(target.clone());
        }
        if matches!(etype.as_str(), "calls" | "dynamic_dispatch") {
            callers_map.entry(target.clone()).or_default().insert(source);
        }
        if etype == "implements_trait" {
            *impl_counts.entry(target).or_insert(0) += 1;
        }
    }

    // 3. Collect base abstractions and reusable symbol rankings
    let mut base_abstractions = Vec::new();
    let mut reusable_symbols = Vec::new();
    for (id, name, kind, file_path, sig, is_abstract) in &symbols {
        if is_test_file_path(file_path) {
            continue;
        }
        let callers = callers_map.get(id).map(|c| c.iter().cloned().collect::<Vec<_>>()).unwrap_or_default();
        let fan_in = callers.len();
        let impl_count = impl_counts.get(id).copied().unwrap_or(0);
        let is_shared = is_shared_path(file_path);
        let is_public = sig
            .as_ref()
            .map(|s| s.contains("pub ") || s.contains("export ") || s.contains("public "))
            .unwrap_or(false)
            || (file_path.ends_with(".go")
                && name.chars().next().is_some_and(|c| c.is_ascii_uppercase()))
            || (file_path.ends_with(".py") && !name.starts_with('_'));

        if *is_abstract || is_abstraction_symbol(name, kind, sig.as_deref(), impl_count) {
            base_abstractions.push(BaseAbstractionEntry {
                name: name.clone(),
                file_path: file_path.clone(),
                kind: kind.clone(),
                implementor_count: impl_count,
                is_shared_location: is_shared,
                signature: sig.as_deref().and_then(|s| s.lines().next()).unwrap_or("").trim().to_string(),
            });
        }

        if is_shared || fan_in > 0 {
            let score = calculate_reusability_score(fan_in, is_shared, is_public);
            reusable_symbols.push(ReusableSymbol {
                name: name.clone(),
                file_path: file_path.clone(),
                symbol_kind: kind.clone(),
                fan_in,
                callers,
                is_shared_location: is_shared,
                reusability_score: score,
            });
        }
    }
    base_abstractions.sort_by(|a, b| {
        b.implementor_count
            .cmp(&a.implementor_count)
            .then_with(|| b.is_shared_location.cmp(&a.is_shared_location))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.file_path.cmp(&b.file_path))
    });
    reusable_symbols.sort_by(|a, b| {
        b.reusability_score
            .partial_cmp(&a.reusability_score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.file_path.cmp(&b.file_path))
            .then_with(|| a.name.cmp(&b.name))
    });

    // 4. ML Semantic Duplicate Detection across different files (same kind group: callables vs types)
    let active_model =
        crate::ml::embeddings::code_model::active_code_embedding_model_id(project_path);
    let mut vec_stmt = db.conn.prepare(
        "SELECT s.id, s.name, s.kind, s.file_path, s.signature, sv.vector, s.start_line, s.end_line
         FROM symbols s
         JOIN symbol_vectors sv ON s.id = sv.symbol_id
         WHERE sv.model_version = ?1
           AND s.kind IN ('function', 'method', 'class', 'struct', 'record', 'type')
         ORDER BY s.id ASC"
    )?;
    let vec_rows = vec_stmt.query_map(rusqlite::params![active_model], |row| {
        let raw_bytes: Vec<u8> = row.get(5)?;
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            normalize_rel(&row.get::<_, String>(3)?),
            row.get::<_, Option<String>>(4)?.unwrap_or_default(),
            bytes_to_f32_vec(&raw_bytes),
            row.get::<_, i64>(6).unwrap_or(0).max(0) as usize,
            row.get::<_, i64>(7).unwrap_or(0).max(0) as usize,
        ))
    })?;

    let q_tokens = query_tokens(query);
    let broad_floor: f32 = if q_tokens.len() >= 2 { 0.92 } else { 0.0 };
    let mut scan_entries = Vec::new();
    for row in vec_rows.flatten() {
        if is_test_file_path(&row.3)
            || (row.2 == "type" && !is_go_struct_sig(&row.4.to_ascii_lowercase()))
        {
            continue;
        }
        let Some(unit_vec) = normalize_unit_vector(row.5) else {
            continue;
        };
        let q_score = token_score(&q_tokens, &[&row.1, &row.3]);
        let file_cmp = normalize_cmp(&row.3);
        let is_type = is_concrete_type_sym(&row.2, &row.4);
        let is_shared = is_shared_path(&row.3);
        let fan_in = callers_map.get(&row.0).map_or(0, HashSet::len);
        scan_entries.push(CloneScanEntry {
            id: row.0,
            name: row.1,
            file_path: row.3,
            file_cmp,
            is_type,
            unit_vec,
            start_line: row.6,
            end_line: row.7,
            q_score,
            is_shared,
            fan_in,
        });
    }

    let clone_pairs = detect_semantic_clones(
        project_path,
        &scan_entries,
        &direct_calls_from,
        &q_tokens,
        broad_floor,
        cancellation,
    )?;

    if !q_tokens.is_empty() {
        let mut f_abs: Vec<BaseAbstractionEntry> = base_abstractions
            .iter()
            .filter(|a| token_score(&q_tokens, &[&a.name, &a.file_path, &a.signature]) > 0)
            .cloned()
            .collect();
        f_abs.sort_by(|a, b| {
            token_score(&q_tokens, &[&b.name, &b.file_path, &b.signature])
                .cmp(&token_score(&q_tokens, &[&a.name, &a.file_path, &a.signature]))
                .then_with(|| b.implementor_count.cmp(&a.implementor_count))
        });

        let mut f_syms: Vec<ReusableSymbol> = reusable_symbols
            .iter()
            .filter(|s| token_score(&q_tokens, &[&s.name, &s.file_path]) > 0)
            .cloned()
            .collect();
        f_syms.sort_by(|a, b| {
            token_score(&q_tokens, &[&b.name, &b.file_path])
                .cmp(&token_score(&q_tokens, &[&a.name, &a.file_path]))
                .then_with(|| b.reusability_score.total_cmp(&a.reusability_score))
        });

        let mut f_clones: Vec<SemanticClonePair> = clone_pairs
            .iter()
            .filter(|c| token_score(&q_tokens, &[&c.symbol_a, &c.file_a, &c.symbol_b, &c.file_b]) > 0)
            .cloned()
            .collect();
        f_clones.sort_by(|a, b| {
            token_score(&q_tokens, &[&b.symbol_a, &b.file_a, &b.symbol_b, &b.file_b])
                .cmp(&token_score(&q_tokens, &[&a.symbol_a, &a.file_a, &a.symbol_b, &a.file_b]))
                .then_with(|| b.similarity.total_cmp(&a.similarity))
        });

        let q_label = query.unwrap_or("").trim();
        if !f_abs.is_empty() || !f_syms.is_empty() || !f_clones.is_empty() {
            let mut out = format!(
                "> Filtered by query `{}` (matched {} base(s), {} shared symbol(s), {} clone pair(s))\n\n",
                q_label, f_abs.len(), f_syms.len(), f_clones.len()
            );
            out.push_str(&format_reusable_report(&f_abs, &f_syms, &f_clones));
            return Ok(out);
        }
        check_cancelled(cancellation)?;
        let global_clones = detect_semantic_clones(
            project_path,
            &scan_entries,
            &direct_calls_from,
            &[],
            broad_floor,
            cancellation,
        )?;
        let mut out = format!(
            "> No direct matches for query `{}` — showing top global reusable candidates:\n\n",
            q_label
        );
        out.push_str(&format_reusable_report(&base_abstractions, &reusable_symbols, &global_clones));
        return Ok(out);
    }

    Ok(format_reusable_report(&base_abstractions, &reusable_symbols, &clone_pairs))
}

fn escape_md_cell(raw: &str) -> String {
    raw.replace('|', "\\|")
}

pub fn format_reusable_report(
    base_abstractions: &[BaseAbstractionEntry],
    reusable_symbols: &[ReusableSymbol],
    clone_pairs: &[SemanticClonePair],
) -> String {
    let mut out = String::new();
    out.push_str("# Code Reusability & Shared Function Analysis\n\n");

    if !base_abstractions.is_empty() {
        out.push_str("### Existing Base Classes, Interfaces & Traits (Extend/Implement Before Creating New)\n\n");
        out.push_str("| Symbol | Location | Kind | Implementors | Signature |\n");
        out.push_str("|---|---|---|---|---|\n");
        for abs in base_abstractions.iter().take(20) {
            out.push_str(&format!(
                "| `{}` | `{}` | `{}` | {} | `{}` |\n",
                abs.name,
                abs.file_path,
                abs.kind,
                abs.implementor_count,
                escape_md_cell(&abs.signature)
            ));
        }
        out.push('\n');
    }

    if !reusable_symbols.is_empty() {
        out.push_str("### Identified Shared / Highly-Reusable Functions\n\n");
        out.push_str("| Symbol | Location | Kind | Fan-in (Callers) | Shared Path | Score |\n");
        out.push_str("|---|---|---|---|---|---|\n");
        for sym in reusable_symbols.iter().take(15) {
            let shared_tag = if sym.is_shared_location { "Yes" } else { "No" };
            out.push_str(&format!(
                "| `{}` | `{}` | `{}` | {} | {} | {:.1} |\n",
                sym.name, sym.file_path, sym.symbol_kind, sym.fan_in, shared_tag, sym.reusability_score
            ));
        }
        out.push('\n');
    }

    if !clone_pairs.is_empty() {
        let heading = if clone_pairs.len() > 10 {
            format!("### Potential Duplicate Logic / Semantic Clones (Showing 10 of {} clone pair(s))\n\n", clone_pairs.len())
        } else {
            "### Potential Duplicate Logic / Semantic Clones (DRY Warning)\n\n".to_string()
        };
        out.push_str(&heading);
        out.push_str("| Function A | Function B | Semantic Similarity | Recommended Action |\n");
        out.push_str("|---|---|---|---|\n");
        for clone in clone_pairs.iter().take(10) {
            out.push_str(&format!(
                "| `{}:{}` | `{}:{}` | {:.1}% | {} |\n",
                clone.file_a, clone.symbol_a, clone.file_b, clone.symbol_b,
                clone.similarity * 100.0, clone.recommendation
            ));
        }
        out.push_str("\n**Action**: Unify duplicated logic into a shared helper module or base abstraction.\n");
    }

    if base_abstractions.is_empty() && reusable_symbols.is_empty() && clone_pairs.is_empty() {
        out.push_str("No duplicate, base abstraction, or cross-module shared symbols detected in the current index.\n");
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reusability_shared_path_and_score() {
        assert!(is_shared_path("src/utils/format.rs"));
        assert!(is_shared_path("components/shared/Button.tsx"));
        assert!(is_shared_path("src/common/auth.ts"));
        assert!(!is_shared_path("src/features/login/login_view.rs"));
        assert_eq!(calculate_reusability_score(3, true, true), 12.5);
        assert_eq!(calculate_reusability_score(0, false, false), 0.0);

        let bases = vec![BaseAbstractionEntry {
            name: "BaseGateway".into(),
            file_path: "src/payments/base.py".into(),
            kind: "class".into(),
            implementor_count: 2,
            is_shared_location: false,
            signature: "class BaseGateway(ABC): # int | str".into(),
        }];
        let report = format_reusable_report(&bases, &[], &[]);
        assert!(report.contains("Existing Base Classes, Interfaces & Traits"));
        assert!(report.contains("`BaseGateway`") && report.contains("| 2 |"));
        assert!(report.contains(r"int \| str"));

        // Verify analyze_project_reusability keeps max similarity per (file, name) pair across overloads
        let temp = std::env::temp_dir().join(format!("ag_reus_dedup_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp);
        std::fs::create_dir_all(temp.join(".agent-context")).unwrap();
        let db_path = temp.join(".agent-context").join("code_graph.db");
        let mut conn = rusqlite::Connection::open(&db_path).unwrap();
        crate::context::db::schema::init_schema(&mut conn).unwrap();
        for f in ["src/a.rs", r".\src\b.rs"] {
            conn.execute(
                "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES (?1, 'h', 1, 1, 1)",
                rusqlite::params![f],
            ).unwrap();
        }
        for (id, f) in [("a1", "src/a.rs"), ("a2", "src/a.rs"), ("b1", r".\src\b.rs")] {
            conn.execute(
                "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES (?1, 'parse', 'method', ?2, 1, 5, 'fn parse()')",
                rusqlite::params![id, f],
            ).unwrap();
        }
        let active_model = crate::ml::embeddings::code_model::active_code_embedding_model_id(&temp);
        let v_89: Vec<u8> = [0.89f32, 0.456, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        let v_100: Vec<u8> = [1.0f32, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        for (id, v) in [("a1", &v_89), ("a2", &v_100), ("b1", &v_100)] {
            conn.execute(
                "INSERT INTO symbol_vectors (symbol_id, vector, model_version, created_at) VALUES (?1, ?2, ?3, 1)",
                rusqlite::params![id, v, active_model],
            ).unwrap();
        }
        // Mismatched model vector must be excluded from cross-model cosine comparison
        conn.execute(
            "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES ('src/c.rs', 'h', 1, 1, 1)",
            [],
        ).unwrap();
        conn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES ('c1', 'legacy_parse', 'method', 'src/c.rs', 1, 5, 'fn legacy_parse()')",
            [],
        ).unwrap();
        conn.execute(
            "INSERT INTO symbol_vectors (symbol_id, vector, model_version, created_at) VALUES ('c1', ?1, 'stale-other-model', 1)",
            rusqlite::params![&v_100],
        ).unwrap();
        drop(conn);
        let full_report = analyze_project_reusability(&temp).unwrap();
        assert_eq!(full_report.matches("`src/a.rs:parse`").count(), 1, "got: {full_report}");
        assert!(full_report.contains("`src/b.rs:parse`") && !full_report.contains(r".\src\b.rs"), "got: {full_report}");
        assert!(!full_report.contains("legacy_parse"), "stale model vector leaked into clones: {full_report}");
        assert!(full_report.contains("100.0%"), "got: {full_report}");
        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn test_reusability_fan_in_excludes_implements_trait_and_uses_is_abstract() {
        let temp = std::env::temp_dir().join(format!("ag_reus_edges_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp);
        std::fs::create_dir_all(temp.join(".agent-context")).unwrap();
        let db_path = temp.join(".agent-context").join("code_graph.db");
        let mut conn = rusqlite::Connection::open(&db_path).unwrap();
        crate::context::db::schema::init_schema(&mut conn).unwrap();
        for f in ["src/sink.hpp", "src/impl.hpp", "src/util.java"] {
            conn.execute(
                "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES (?1, 'h', 1, 1, 1)",
                rusqlite::params![f],
            ).unwrap();
        }
        conn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature, is_abstract) VALUES ('sink', 'StreamSink', 'class', 'src/sink.hpp', 1, 5, 'class StreamSink', 1)",
            [],
        ).unwrap();
        conn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES ('impl', 'FileSink', 'class', 'src/impl.hpp', 1, 5, 'class FileSink : public StreamSink')",
            [],
        ).unwrap();
        conn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES ('fn', 'formatId', 'method', 'src/util.java', 1, 5, 'public static String formatId()')",
            [],
        ).unwrap();
        conn.execute(
            "INSERT INTO symbol_edges (source_id, target_id, edge_type, weight, confidence, category) VALUES ('impl', 'sink', 'implements_trait', 1.0, 1.0, 'structural')",
            [],
        ).unwrap();
        conn.execute(
            "INSERT INTO symbol_edges (source_id, target_id, edge_type, weight, confidence, category) VALUES ('impl', 'fn', 'calls', 1.0, 1.0, 'symbol')",
            [],
        ).unwrap();
        // Go/Python visibility scoring
        for (id, name, f) in [
            ("go_pub", "Exported", "src/svc.go"),
            ("go_priv", "unexported", "src/svc.go"),
            ("py_pub", "public_fn", "src/svc.py"),
            ("py_priv", "_private_fn", "src/svc.py"),
        ] {
            conn.execute(
                "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES (?1, 'h', 1, 1, 1)",
                rusqlite::params![f],
            ).ok();
            conn.execute(
                "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES (?1, ?2, 'function', ?3, 1, 5, '')",
                rusqlite::params![id, name, f],
            ).unwrap();
            conn.execute(
                "INSERT INTO symbol_edges (source_id, target_id, edge_type, weight, confidence, category) VALUES ('impl', ?1, 'calls', 1.0, 1.0, 'symbol')",
                rusqlite::params![id],
            ).unwrap();
        }
        drop(conn);

        let report = analyze_project_reusability(&temp).unwrap();
        assert!(report.contains("| `StreamSink` | `src/sink.hpp` | `class` | 1 | `class StreamSink` |"), "abstract C++ class missing: {report}");
        assert!(!report.contains("| `StreamSink` | `src/sink.hpp` | `class` | 1 | No |"), "implements_trait inflated fan_in: {report}");
        assert!(report.contains("| `formatId` | `src/util.java` | `method` | 1 | No | 3.5 |"), "public visibility missing in score: {report}");
        assert!(report.contains("| `Exported` | `src/svc.go` | `function` | 1 | No | 3.5 |"), "Go exported visibility missing: {report}");
        assert!(report.contains("| `unexported` | `src/svc.go` | `function` | 1 | No | 2.0 |"), "Go unexported should not get public bonus: {report}");
        assert!(report.contains("| `public_fn` | `src/svc.py` | `function` | 1 | No | 3.5 |"), "Python public visibility missing: {report}");
        assert!(report.contains("| `_private_fn` | `src/svc.py` | `function` | 1 | No | 2.0 |"), "Python private should not get public bonus: {report}");

        let filtered = analyze_project_reusability_for_query(&temp, Some("formatId")).unwrap();
        assert!(filtered.contains("Filtered by query `formatId`") && filtered.contains("formatId") && !filtered.contains("StreamSink"), "query filter failed: {filtered}");
        let fallback = analyze_project_reusability_for_query(&temp, Some("completelyUnmatchedToken")).unwrap();
        assert!(fallback.contains("No direct matches for query") && fallback.contains("StreamSink"), "fallback failed: {fallback}");

        // Subsystem-aware clone thresholds (extract_macro_subsystem keeps 2 segments under src/)
        assert!((clone_similarity_threshold("src/auth/a.rs", "src/auth/b.rs", false) - 0.88).abs() < 1e-6);
        assert!((clone_similarity_threshold("src/auth/a.rs", "src/shared/b.rs", false) - 0.88).abs() < 1e-6);
        assert!((clone_similarity_threshold("src/auth/jwt/v1/a.rs", "src/auth/jwt/v2/b.rs", false) - 0.90).abs() < 1e-6);
        assert!((clone_similarity_threshold("src/auth/a.rs", "src/billing/b.rs", false) - 0.95).abs() < 1e-6);
        assert!((clone_similarity_threshold("src/auth/a.rs", "src/auth/b.rs", true) - 0.92).abs() < 1e-6);
        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn test_clone_filters_os_siblings_role_mismatch_and_cap_header() {
        assert!(is_os_build_sibling_pair(None, "pkg/diskfree_unix.go", "pkg/diskfree_windows.go"));
        assert!(!is_os_build_sibling_pair(None, "pkg/diskfree_unix.go", "pkg/other_windows.go"));
        assert!(is_role_mismatched_clone("HandleSubmit", "setJSONHeaders"));
        assert!(!is_role_mismatched_clone("HandleSubmit", "HandleUpdate"));

        let clones: Vec<SemanticClonePair> = (0..12)
            .map(|i| SemanticClonePair {
                symbol_a: format!("fnA{i}"),
                file_a: format!("src/a{i}.rs"),
                symbol_b: format!("fnB{i}"),
                file_b: format!("src/b{i}.rs"),
                similarity: 0.95,
                recommendation: "Review".to_string(),
            })
            .collect();
        let report = format_reusable_report(&[], &[], &clones);
        assert!(report.contains("Showing 10 of 12 clone pair(s)"), "got: {report}");
    }

    #[test]
    fn test_same_name_direct_calls_delegation_excluded_from_clones() {
        let temp = std::env::temp_dir().join(format!("ag_reus_passthrough_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp);
        std::fs::create_dir_all(temp.join(".agent-context")).unwrap();
        let db_path = temp.join(".agent-context").join("code_graph.db");
        let mut conn = rusqlite::Connection::open(&db_path).unwrap();
        crate::context::db::schema::init_schema(&mut conn).unwrap();
        let model = crate::context::indexer::embedder::DEFAULT_EMBEDDING_MODEL_VERSION;
        let vec_bytes: Vec<u8> = [1.0f32, 0.0, 0.0]
            .iter()
            .flat_map(|f| f.to_le_bytes())
            .collect();
        for f in ["src/handler/user.rs", "src/service/user.rs"] {
            conn.execute(
                "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES (?1, 'h', 1, 1, 1)",
                rusqlite::params![f],
            ).unwrap();
        }
        conn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES
             ('h_create', 'create', 'method', 'src/handler/user.rs', 1, 5, 'fn create()'),
             ('s_create', 'create', 'method', 'src/service/user.rs', 1, 5, 'fn create()')",
            [],
        ).unwrap();
        conn.execute(
            "INSERT INTO symbol_vectors (symbol_id, vector, model_version, created_at) VALUES
             ('h_create', ?1, ?2, 1),
             ('s_create', ?1, ?2, 1)",
            rusqlite::params![&vec_bytes, model],
        ).unwrap();
        conn.execute(
            "INSERT INTO symbol_edges (source_id, target_id, edge_type, weight, confidence, category) VALUES
             ('h_create', 's_create', 'calls', 1.0, 1.0, 'symbol')",
            [],
        ).unwrap();
        drop(conn);

        let report = analyze_project_reusability(&temp).unwrap();
        assert!(!report.contains("Potential Duplicate"), "direct pass-through leaked as clone: {report}");
        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn test_closure_wrapped_passthrough_excluded_but_real_duplicate_kept() {
        let temp = std::env::temp_dir().join(format!("ag_reus_closure_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp);
        std::fs::create_dir_all(temp.join("internal/usecase")).unwrap();
        std::fs::create_dir_all(temp.join("other/usecase")).unwrap();
        std::fs::create_dir_all(temp.join(".agent-context")).unwrap();

        let engine_go = "\
func (e *Engine) OpenDoor(ctx context.Context, id int) error {
    return e.exec(func(c TerminalController) error {
        return c.OpenDoor(ctx, id)
    })
}
";
        let terminal_go = "\
func (uc *TerminalUC) OpenDoor(ctx context.Context, id int) error {
    if err := uc.ctrl.OpenDoor(ctx, id); err != nil {
        return wrapErr(err)
    }
    uc.repo.UpdateSeen(ctx, id)
    return nil
}
";
        let dup_a = "\
func ComputeTax(amount float64, region string) float64 {
    if amount <= 0 {
        return 0
    }
    rate := lookupRate(region)
    return amount * rate
}
";
        let dup_b = "\
func ComputeTax(amount float64, region string) float64 {
    if amount <= 0 {
        return 0
    }
    rate := lookupRate(region)
    return amount * rate
}
";
        std::fs::write(temp.join("internal/usecase/engine.go"), engine_go).unwrap();
        std::fs::write(temp.join("internal/usecase/terminal.go"), terminal_go).unwrap();
        std::fs::write(temp.join("internal/usecase/tax_a.go"), dup_a).unwrap();
        std::fs::write(temp.join("other/usecase/tax_b.go"), dup_b).unwrap();

        let db_path = temp.join(".agent-context/code_graph.db");
        let mut conn = rusqlite::Connection::open(&db_path).unwrap();
        crate::context::db::schema::init_schema(&mut conn).unwrap();
        let model = crate::ml::embeddings::code_model::active_code_embedding_model_id(&temp);
        let v1: Vec<u8> = [1.0f32, 0.0, 0.0].iter().flat_map(|f| f.to_le_bytes()).collect();
        let v2: Vec<u8> = [0.0f32, 1.0, 0.0].iter().flat_map(|f| f.to_le_bytes()).collect();
        for f in [
            "internal/usecase/engine.go",
            "internal/usecase/terminal.go",
            "internal/usecase/tax_a.go",
            "other/usecase/tax_b.go",
        ] {
            conn.execute(
                "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES (?1, 'h', 1, 1, 1)",
                rusqlite::params![f],
            ).unwrap();
        }
        conn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES
             ('eng_open', 'OpenDoor', 'method', 'internal/usecase/engine.go', 1, 5, 'func (e *Engine) OpenDoor()'),
             ('trm_open', 'OpenDoor', 'method', 'internal/usecase/terminal.go', 1, 7, 'func (uc *TerminalUC) OpenDoor()'),
             ('tax_a', 'ComputeTax', 'function', 'internal/usecase/tax_a.go', 1, 7, 'func ComputeTax()'),
             ('tax_b', 'ComputeTax', 'function', 'other/usecase/tax_b.go', 1, 7, 'func ComputeTax()')",
            [],
        ).unwrap();
        for (id, vec) in [("eng_open", &v1), ("trm_open", &v1), ("tax_a", &v2), ("tax_b", &v2)] {
            conn.execute(
                "INSERT INTO symbol_vectors (symbol_id, vector, model_version, created_at) VALUES (?1, ?2, ?3, 1)",
                rusqlite::params![id, vec, model],
            ).unwrap();
        }
        drop(conn);

        let report = analyze_project_reusability(&temp).unwrap();
        assert!(!report.contains("OpenDoor"), "closure-wrapped pass-through leaked as clone:\n{report}");
        assert!(report.contains("ComputeTax"), "real duplicate was falsely filtered:\n{report}");
        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn test_has_closure_marker_and_single_line_passthrough() {
        assert!(!has_closure_marker("if a || b || c { return true }"));
        assert!(!has_closure_marker("let x = a | b | c;"));
        assert!(has_closure_marker("items.iter().map(|c| c.open())"));
        assert!(has_closure_marker("exec(func(c T) error { return c.Open() })"));
        assert!(has_closure_marker("exec(func (c T) error { return c.Open() })"));
        assert!(has_closure_marker("run(function(c) { return c.open(); })"));
        assert!(has_closure_marker("run(function (c) { return c.open(); })"));
        assert!(has_closure_marker("run(() => c.open())"));

        let temp = std::env::temp_dir().join(format!("ag_reus_oneline_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp);
        std::fs::create_dir_all(temp.join("pkg")).unwrap();
        std::fs::write(
            temp.join("pkg/engine.go"),
            "func (e *Engine) Ping() error { return e.ctrl.Ping() }\n",
        )
        .unwrap();
        let mut cache = HashMap::new();
        assert!(is_thin_same_name_passthrough(
            &temp,
            "pkg/engine.go",
            "Ping",
            1,
            1,
            &mut cache
        ));
        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn test_mutex_guarded_passthrough_excluded_and_branching_kept() {
        let temp = std::env::temp_dir().join(format!("ag_reus_lockguard_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp);
        std::fs::create_dir_all(temp.join("pkg")).unwrap();
        std::fs::write(
            temp.join("pkg/gateway.go"),
            "\
func (e *GatewayEngine) ConnectedTerminalCount() int {
    e.mu.RLock()
    tr := e.transport
    e.mu.RUnlock()
    return tr.ConnectedTerminalCount()
}
",
        )
        .unwrap();
        std::fs::write(
            temp.join("pkg/branch.go"),
            "\
func (e *GatewayEngine) ConnectedTerminalCount() int {
    e.mu.RLock()
    defer e.mu.RUnlock()
    if e.transport == nil {
        return 0
    }
    return e.transport.ConnectedTerminalCount()
}
",
        )
        .unwrap();
        let mut cache = HashMap::new();
        assert!(is_thin_same_name_passthrough(
            &temp,
            "pkg/gateway.go",
            "ConnectedTerminalCount",
            1,
            6,
            &mut cache
        ));
        assert!(!is_thin_same_name_passthrough(
            &temp,
            "pkg/branch.go",
            "ConnectedTerminalCount",
            1,
            8,
            &mut cache
        ));
        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn test_query_scoped_clone_scan_skips_unrelated_and_caps_unfiltered() {
        let temp = std::env::temp_dir().join(format!("ag_reus_qscope_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp);
        std::fs::create_dir_all(&temp).unwrap();
        let mk = |id: &str, name: &str, file: &str, q_score: usize, unit: Vec<f32>| CloneScanEntry {
            id: id.to_string(),
            name: name.to_string(),
            file_path: file.to_string(),
            file_cmp: normalize_cmp(file),
            is_type: false,
            unit_vec: unit,
            start_line: 1,
            end_line: 1,
            q_score,
            is_shared: false,
            fan_in: 0,
        };
        let entries = vec![
            mk("a1", "unrelatedOne", "src/x/a.rs", 0, vec![0.0, 1.0, 0.0]),
            mk("a2", "unrelatedTwo", "src/y/b.rs", 0, vec![0.0, 1.0, 0.0]),
            mk("b1", "taxCalc", "src/billing/a.rs", 1, vec![1.0, 0.0, 0.0]),
            mk("b2", "taxCalc", "src/orders/b.rs", 1, vec![1.0, 0.0, 0.0]),
        ];
        let calls = HashMap::new();
        let q = vec!["tax".to_string()];
        let scoped = detect_semantic_clones(&temp, &entries, &calls, &q, 0.0, None).unwrap();
        // Query-matched taxCalc pair is found; identical unrelated pair is skipped.
        assert_eq!(scoped.len(), 1);
        assert_eq!(scoped[0].symbol_a, "taxCalc");
        assert_eq!(scoped[0].symbol_b, "taxCalc");

        let mut no_match = entries;
        for e in &mut no_match {
            e.q_score = 0;
        }
        assert!(detect_semantic_clones(&temp, &no_match, &calls, &q, 0.0, None).unwrap().is_empty());

        // Cooperative cancellation aborts immediately before scanning.
        let cancelled = AtomicBool::new(true);
        assert!(detect_semantic_clones(&temp, &no_match, &calls, &[], 0.0, Some(&cancelled)).is_err());
        assert!(analyze_project_reusability_for_query_cancellable(&temp, Some("tax"), Some(&cancelled)).is_err());

        // Broad query cap prioritizes highest q_score / shared / fan_in pairs cleanly.
        let q_many: Vec<CloneScanEntry> = (0..(MAX_QUERY_MATCHED_CLONE_VECTORS + 120))
            .map(|i| CloneScanEntry {
                id: format!("qid_{i}"),
                name: format!("qfn_{i}"),
                file_path: format!("src/qd_{i}/m.rs"),
                file_cmp: format!("src/qd_{i}/m.rs"),
                is_type: false,
                unit_vec: if i < 2 { vec![1.0, 0.0] } else { vec![(i as f32).cos(), (i as f32).sin()] },
                start_line: 1,
                end_line: 1,
                q_score: if i < 2 { 5 } else { 1 },
                is_shared: i < 2,
                fan_in: if i < 2 { 20 } else { 0 },
            })
            .collect();
        let q_capped = detect_semantic_clones(&temp, &q_many, &calls, &q, 0.0, None).unwrap();
        assert!(q_capped.iter().any(|p| p.symbol_a == "qfn_0" && p.symbol_b == "qfn_1"));

        // Unfiltered cap handles > MAX_UNFILTERED_CLONE_VECTORS deterministically
        let many: Vec<CloneScanEntry> = (0..(MAX_UNFILTERED_CLONE_VECTORS + 50))
            .map(|i| CloneScanEntry {
                id: format!("id_{i}"),
                name: format!("fn_{i}"),
                file_path: format!("src/d_{i}/m.rs"),
                file_cmp: format!("src/d_{i}/m.rs"),
                is_type: false,
                unit_vec: if i < 2 { vec![1.0, 0.0] } else { vec![(i as f32).cos(), (i as f32).sin()] },
                start_line: 1,
                end_line: 1,
                q_score: 0,
                is_shared: i < 2,
                fan_in: if i < 2 { 10 } else { 0 },
            })
            .collect();
        let unfiltered = detect_semantic_clones(&temp, &many, &calls, &[], 0.0, None).unwrap();
        assert!(unfiltered.iter().any(|p| p.symbol_a == "fn_0" && p.symbol_b == "fn_1"));
        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn test_os_build_sibling_pair_cached_skips_cross_dir_disk_reads() {
        let temp = std::env::temp_dir().join(format!(
            "ag_build_tag_cache_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(temp.join("pkg/a")).unwrap();
        std::fs::create_dir_all(temp.join("pkg/b")).unwrap();
        std::fs::write(temp.join("pkg/a/x.go"), "//go:build linux\npackage a\n").unwrap();
        std::fs::write(temp.join("pkg/a/y.go"), "//go:build windows\npackage a\n").unwrap();
        std::fs::write(temp.join("pkg/b/z.go"), "//go:build darwin\npackage b\n").unwrap();

        let mut cache = HashMap::new();
        // Cross-dir .go files must NOT populate the cache or hit disk.
        assert!(!is_os_build_sibling_pair_cached(Some(&temp), "pkg/a/x.go", "pkg/b/z.go", &mut cache));
        assert!(cache.is_empty());

        // Same-dir .go files populate cache once and detect differing build tags.
        assert!(is_os_build_sibling_pair_cached(Some(&temp), "pkg/a/x.go", "pkg/a/y.go", &mut cache));
        assert_eq!(cache.len(), 2);
        assert!(is_os_build_sibling_pair_cached(Some(&temp), "pkg/a/x.go", "pkg/a/y.go", &mut cache));
        assert_eq!(cache.len(), 2);

        let _ = std::fs::remove_dir_all(&temp);
    }
}
