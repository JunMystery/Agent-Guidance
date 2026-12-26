//! Pre-creation reuse/abstraction guard matching OOP bases, sibling types, and shared modules.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::context::ast::metrics::is_test_file_path;
use crate::context::db::CodeGraphDb;
use crate::mcp::tools::gate_exemptions::is_exempt_from_loc_limit;

use super::reusability::is_shared_path;

pub use super::reuse_guard_post::collect_post_edit_reuse_advisories;

const STOP_TOKENS: &[&str] = &[
    "mod", "lib", "index", "main", "init", "app", "src", "new", "impl", "default",
    "base", "abstract", "common", "shared", "utils", "util", "helpers", "helper",
    "types", "type", "test", "tests", "spec",
];

const ROLE_TOKENS: &[&str] = &[
    "service", "handler", "controller", "repository", "repo", "gateway", "provider",
    "adapter", "client", "worker", "processor", "validator", "parser", "formatter",
    "builder", "factory", "manager", "store", "cache", "strategy",
];

const GENERIC_STEMS: &[&str] = &["mod", "lib", "index", "__init__", "main"];

const SIG_ABSTRACTION_MARKERS: &[&str] = &[
    "abstract class", "abstract ", "open class", "sealed class", "protocol ", "abcmeta",
];

const NAME_ABSTRACTION_SUFFIXES: &[&str] = &[
    "Base", "Interface", "Trait", "Protocol", "Mixin", "Contract", "Abstract",
];

#[derive(Debug, Clone)]
pub struct ReuseCandidate {
    pub name: String,
    pub file_path: String,
    pub start_line: usize,
    pub kind: String,
    pub implementor_count: usize,
    pub reason: String,
    pub score: u32,
}

pub(super) struct IndexedSym {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) kind: String,
    pub(super) file_path: String,
    pub(super) start_line: usize,
    pub(super) signature: String,
    pub(super) is_abstract: bool,
}

pub(super) fn normalize_rel(path: &str) -> String {
    let s = path.trim().replace('\\', "/");
    let mut view = s.as_str();
    while let Some(rest) = view.strip_prefix("./") {
        view = rest;
    }
    let view = view.trim_start_matches('/');
    if view.len() == s.len() {
        s
    } else {
        view.to_string()
    }
}

pub(crate) fn normalize_cmp(path: &str) -> String {
    let norm = normalize_rel(path);
    if cfg!(windows) {
        norm.to_ascii_lowercase()
    } else {
        norm
    }
}

pub(crate) fn parent_dir_of(rel_path: &str) -> String {
    let norm = normalize_rel(rel_path);
    Path::new(&norm)
        .parent()
        .map(|p| normalize_rel(&p.to_string_lossy()))
        .unwrap_or_default()
}

pub(super) fn file_stem_of(rel_path: &str) -> String {
    let norm = normalize_rel(rel_path);
    Path::new(&norm)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string()
}

fn normalize_stem(stem: &str) -> String {
    stem.to_ascii_lowercase().replace('-', "_")
}

/// Splits `snake_case`, `kebab-case`, `camelCase`, `PascalCase`, and acronyms into lowercase tokens.
pub fn split_identifier_tokens(raw: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = raw.chars().collect();
    let mut cur = String::new();
    for i in 0..chars.len() {
        let ch = chars[i];
        if !ch.is_alphanumeric() {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur).to_ascii_lowercase());
            }
            continue;
        }
        let prev_lower = i > 0 && chars[i - 1].is_ascii_lowercase();
        let prev_upper = i > 0 && chars[i - 1].is_ascii_uppercase();
        let next_lower = i + 1 < chars.len() && chars[i + 1].is_ascii_lowercase();
        if !cur.is_empty() && ch.is_ascii_uppercase() && (prev_lower || (prev_upper && next_lower)) {
            tokens.push(std::mem::take(&mut cur).to_ascii_lowercase());
        }
        cur.push(ch);
    }
    if !cur.is_empty() {
        tokens.push(cur.to_ascii_lowercase());
    }
    tokens
}

fn is_interface_i_prefix(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() >= 4
        && bytes[0] == b'I'
        && bytes[1].is_ascii_uppercase()
        && bytes[2].is_ascii_lowercase()
}

fn looks_like_abstraction_name(name: &str) -> bool {
    if let Some(rest) = name.strip_prefix("Base").or_else(|| name.strip_prefix("Abstract"))
        && rest.chars().next().is_some_and(|c| c.is_ascii_uppercase())
    {
        return true;
    }
    if NAME_ABSTRACTION_SUFFIXES
        .iter()
        .any(|sfx| name.len() > sfx.len() && name.ends_with(sfx))
    {
        return true;
    }
    is_interface_i_prefix(name)
}

fn looks_like_abstraction_stem(stem: &str) -> bool {
    let low = normalize_stem(stem);
    low.starts_with("base_")
        || low.starts_with("abstract_")
        || low.ends_with("_base")
        || low.ends_with("_interface")
        || low.ends_with("_trait")
        || low.ends_with("_protocol")
        || looks_like_abstraction_name(stem)
}

fn has_python_abstraction_base(sig_low: &str) -> bool {
    let trimmed = sig_low.trim_start();
    if !trimmed.starts_with("class ") {
        return false;
    }
    let Some(open) = trimmed.find('(') else {
        return false;
    };
    let rest = &trimmed[open + 1..];
    let bases = rest.split(')').next().unwrap_or("");
    bases.split(',').any(|entry| {
        let base = entry.split('=').next_back().unwrap_or(entry);
        let head = base.split('[').next().unwrap_or(base).trim();
        matches!(
            head,
            "abc"
                | "abc.abc"
                | "abcmeta"
                | "abc.abcmeta"
                | "protocol"
                | "typing.protocol"
                | "typing_extensions.protocol"
        )
    })
}

fn go_type_rhs_token(sig_low: &str) -> Option<&str> {
    let header = sig_low.lines().next().map(str::trim)?;
    if header.starts_with("typedef ") {
        return None;
    }
    let rest = header.strip_prefix("type ").unwrap_or(header).trim_start();
    let after_name = rest
        .trim_start_matches(|c: char| c.is_alphanumeric() || c == '_')
        .trim_start();
    let after_type_params = if let Some(inner) = after_name.strip_prefix('[') {
        let mut depth = 1usize;
        let mut end = None;
        for (i, ch) in inner.char_indices() {
            match ch {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(i + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        end.map_or(after_name, |i| inner[i..].trim_start())
    } else {
        after_name
    };
    let after_eq = after_type_params
        .strip_prefix('=')
        .map(str::trim_start)
        .unwrap_or(after_type_params);
    after_eq
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .next()
}

pub(super) fn is_go_interface_sig(sig_low: &str) -> bool {
    go_type_rhs_token(sig_low) == Some("interface")
}

pub(super) fn is_go_struct_sig(sig_low: &str) -> bool {
    go_type_rhs_token(sig_low) == Some("struct")
}

pub(super) fn is_concrete_type_sym(kind: &str, signature: &str) -> bool {
    matches!(kind, "class" | "struct" | "record")
        || (kind == "type" && is_go_struct_sig(&signature.to_ascii_lowercase()))
}

/// Classifies whether a symbol represents a base class, abstract class, interface, trait, or protocol.
pub fn is_abstraction_symbol(
    name: &str,
    kind: &str,
    signature: Option<&str>,
    implementor_count: usize,
) -> bool {
    if matches!(kind, "trait" | "interface" | "protocol") {
        return true;
    }
    if !matches!(kind, "class" | "struct" | "record" | "type" | "type_alias") {
        return false;
    }
    if implementor_count >= 1 {
        return true;
    }
    let sig_low = signature.unwrap_or("").to_ascii_lowercase();
    if kind == "type" && is_go_interface_sig(&sig_low) {
        return true;
    }
    if SIG_ABSTRACTION_MARKERS.iter().any(|m| sig_low.contains(m))
        || has_python_abstraction_base(&sig_low)
    {
        return true;
    }
    looks_like_abstraction_name(name)
}

fn domain_and_role(tokens: &[String]) -> (HashSet<String>, Option<String>) {
    let role = tokens
        .iter()
        .rev()
        .find(|t| ROLE_TOKENS.contains(&t.as_str()))
        .cloned();
    let domain = tokens
        .iter()
        .filter(|t| {
            t.len() >= 2
                && !STOP_TOKENS.contains(&t.as_str())
                && role.as_deref() != Some(t.as_str())
        })
        .cloned()
        .collect();
    (domain, role)
}

pub(super) fn is_abstraction_indexed(sym: &IndexedSym, implementor_count: usize) -> bool {
    sym.is_abstract || is_abstraction_symbol(&sym.name, &sym.kind, Some(&sym.signature), implementor_count)
}

pub(super) fn load_impl_edges(db: &CodeGraphDb) -> Vec<(String, String, String)> {
    let Ok(mut stmt) = db.conn.prepare(
        "SELECT e.target_id, s.file_path, s.name
         FROM symbol_edges e
         JOIN symbols s ON e.source_id = s.id
         WHERE e.edge_type = 'implements_trait'",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    }) else {
        return Vec::new();
    };
    rows.flatten().collect()
}

fn load_impl_stats(
    db: &CodeGraphDb,
    new_parent_dir_cmp: &str,
) -> (HashMap<String, usize>, HashSet<String>) {
    let mut impl_counts: HashMap<String, usize> = HashMap::new();
    let mut same_dir_targets: HashSet<String> = HashSet::new();
    for (target_id, src_path, _) in load_impl_edges(db) {
        *impl_counts.entry(target_id.clone()).or_insert(0) += 1;
        if !new_parent_dir_cmp.is_empty()
            && normalize_cmp(&parent_dir_of(&src_path)) == new_parent_dir_cmp
        {
            same_dir_targets.insert(target_id);
        }
    }
    (impl_counts, same_dir_targets)
}

pub(super) fn load_indexed_symbols(db: &CodeGraphDb, exclude_cmp: &str) -> Vec<IndexedSym> {
    let Ok(mut stmt) = db.conn.prepare(
        "SELECT id, name, kind, file_path, start_line, signature, COALESCE(is_abstract, 0)
         FROM symbols
         WHERE kind IN ('class', 'struct', 'record', 'interface', 'trait', 'protocol', 'type', 'type_alias', 'function', 'method')
         ORDER BY id ASC",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok(IndexedSym {
            id: row.get(0)?,
            name: row.get(1)?,
            kind: row.get(2)?,
            file_path: row.get(3)?,
            start_line: row.get::<_, i64>(4)?.max(1) as usize,
            signature: row.get::<_, Option<String>>(5)?.unwrap_or_default(),
            is_abstract: row.get::<_, i64>(6)? != 0,
        })
    }) else {
        return Vec::new();
    };
    rows.flatten()
        .filter(|s| {
            let norm = normalize_rel(&s.file_path);
            !is_test_file_path(&norm) && normalize_cmp(&norm) != exclude_cmp
        })
        .collect()
}

struct NewFileProfile {
    norm_rel: String,
    parent_dir_cmp: String,
    stem_norm: String,
    domain_tokens: HashSet<String>,
    role_token: Option<String>,
    declares_abstraction: bool,
}

fn score_symbol_candidate(
    sym: &IndexedSym,
    profile: &NewFileProfile,
    impl_count: usize,
    same_dir_target: bool,
) -> Option<(u32, String)> {
    let sym_path = normalize_rel(&sym.file_path);
    let sym_dir_cmp = normalize_cmp(&parent_dir_of(&sym_path));
    let sym_stem = file_stem_of(&sym_path);
    let sym_stem_norm = normalize_stem(&sym_stem);
    let sym_name_norm = normalize_stem(&sym.name);
    let is_abs = is_abstraction_indexed(sym, impl_count);
    let is_shared = is_shared_path(&sym_path);

    let (name_domain, sym_role) = domain_and_role(&split_identifier_tokens(&sym.name));
    let (stem_domain, _) = domain_and_role(&split_identifier_tokens(&sym_stem));
    let sym_domain: HashSet<String> = name_domain.into_iter().chain(stem_domain).collect();
    let shared_domain_count = profile.domain_tokens.intersection(&sym_domain).count();
    let role_match = profile.role_token.is_some() && profile.role_token == sym_role;
    let exact_name_or_stem =
        sym_name_norm == profile.stem_norm || sym_stem_norm == profile.stem_norm;

    if is_abs
        && (same_dir_target
            || (!profile.parent_dir_cmp.is_empty() && sym_dir_cmp == profile.parent_dir_cmp))
        && (!profile.declares_abstraction || exact_name_or_stem)
    {
        let reason = if same_dir_target {
            "Implemented by sibling file(s) in the same directory"
        } else {
            "Abstraction in the same directory"
        };
        return Some((100, reason.to_string()));
    }
    if is_abs {
        if role_match && shared_domain_count >= 1 {
            return Some((95, "Matching domain and role abstraction".to_string()));
        }
        if role_match && impl_count >= 2 && (shared_domain_count >= 1 || is_shared) {
            return Some((90, format!("Established role base ({} implementors)", impl_count)));
        }
        if is_shared && shared_domain_count >= 1 {
            return Some((85, "Shared-directory domain abstraction".to_string()));
        }
    }
    if is_shared
        && (exact_name_or_stem || (role_match && shared_domain_count >= 1) || shared_domain_count >= 2)
    {
        let score = if sym_name_norm == profile.stem_norm { 81 } else { 80 };
        return Some((score, "Matching module/helper in shared directory".to_string()));
    }
    if is_concrete_type_sym(&sym.kind, &sym.signature)
        && !profile.parent_dir_cmp.is_empty()
        && sym_dir_cmp == profile.parent_dir_cmp
        && (exact_name_or_stem || (role_match && shared_domain_count >= 1) || shared_domain_count >= 2)
    {
        return Some((75, "Near-duplicate sibling class/struct in same directory".to_string()));
    }
    None
}

fn append_shared_file_candidates(
    db: &CodeGraphDb,
    profile: &NewFileProfile,
    out: &mut Vec<ReuseCandidate>,
) {
    let Ok(mut stmt) = db.conn.prepare("SELECT path FROM files") else {
        return;
    };
    let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) else {
        return;
    };
    let exclude_cmp = normalize_cmp(&profile.norm_rel);
    for raw_path in rows.flatten() {
        let norm = normalize_rel(&raw_path);
        let norm_cmp = normalize_cmp(&norm);
        if is_test_file_path(&norm) || !is_shared_path(&norm) || norm_cmp == exclude_cmp {
            continue;
        }
        let stem = file_stem_of(&norm);
        let stem_norm = normalize_stem(&stem);
        let (f_domain, f_role) = domain_and_role(&split_identifier_tokens(&stem));
        let shared_domain = profile.domain_tokens.intersection(&f_domain).count();
        let role_match = profile.role_token.is_some() && profile.role_token == f_role;
        let matches = stem_norm == profile.stem_norm
            || (role_match && shared_domain >= 1)
            || shared_domain >= 2;
        if matches && !out.iter().any(|c| normalize_cmp(&c.file_path) == norm_cmp) {
            out.push(ReuseCandidate {
                name: stem,
                file_path: norm,
                start_line: 1,
                kind: "module".to_string(),
                implementor_count: 0,
                reason: "Matching module in shared directory".to_string(),
                score: 80,
            });
        }
    }
}

fn candidate_rank(
    c: &ReuseCandidate,
) -> (u32, usize, bool, std::cmp::Reverse<usize>, std::cmp::Reverse<&str>) {
    let non_callable = !matches!(c.kind.as_str(), "function" | "method");
    (
        c.score,
        c.implementor_count,
        non_callable,
        std::cmp::Reverse(c.start_line),
        std::cmp::Reverse(c.kind.as_str()),
    )
}

/// Finds high-precision existing OOP abstractions, sibling types, and shared modules matching a new file.
pub fn find_reuse_candidates_for_new_file(db: &CodeGraphDb, rel_path: &str) -> Vec<ReuseCandidate> {
    let norm_rel = normalize_rel(rel_path);
    if is_test_file_path(&norm_rel) || is_exempt_from_loc_limit(&norm_rel) {
        return Vec::new();
    }
    let stem = file_stem_of(&norm_rel);
    let stem_norm = normalize_stem(&stem);
    if stem_norm.is_empty() || GENERIC_STEMS.contains(&stem_norm.as_str()) {
        return Vec::new();
    }
    let (domain_tokens, role_token) = domain_and_role(&split_identifier_tokens(&stem));
    let profile = NewFileProfile {
        parent_dir_cmp: normalize_cmp(&parent_dir_of(&norm_rel)),
        declares_abstraction: looks_like_abstraction_stem(&stem),
        norm_rel,
        stem_norm,
        domain_tokens,
        role_token,
    };

    let (impl_counts, same_dir_targets) = load_impl_stats(db, &profile.parent_dir_cmp);
    let symbols = load_indexed_symbols(db, &normalize_cmp(&profile.norm_rel));
    let mut best_by_key: HashMap<(String, String), ReuseCandidate> = HashMap::new();

    for sym in &symbols {
        let impl_count = impl_counts.get(&sym.id).copied().unwrap_or(0);
        let same_dir_target = same_dir_targets.contains(&sym.id);
        if let Some((score, reason)) =
            score_symbol_candidate(sym, &profile, impl_count, same_dir_target)
        {
            let norm_path = normalize_rel(&sym.file_path);
            let key = (normalize_cmp(&norm_path), sym.name.to_ascii_lowercase());
            let cand = ReuseCandidate {
                name: sym.name.clone(),
                file_path: norm_path,
                start_line: sym.start_line,
                kind: sym.kind.clone(),
                implementor_count: impl_count,
                reason,
                score,
            };
            // Keep the highest-ranked symbol per (file, name) with a total order so a same-named constructor never hides a base class.
            let replace = match best_by_key.get(&key) {
                None => true,
                Some(prev) => candidate_rank(&cand) > candidate_rank(prev),
            };
            if replace {
                best_by_key.insert(key, cand);
            }
        }
    }

    let mut candidates: Vec<ReuseCandidate> = best_by_key.into_values().collect();
    append_shared_file_candidates(db, &profile, &mut candidates);
    candidates.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| b.implementor_count.cmp(&a.implementor_count))
            .then_with(|| a.file_path.cmp(&b.file_path))
            .then_with(|| a.name.cmp(&b.name))
    });

    // Collapse non-abstraction shared-module matches (score 80/81) to 1 representative per file.
    let mut shared_files_kept = HashSet::new();
    let mut deduped = Vec::with_capacity(candidates.len().min(5));
    for cand in candidates {
        if matches!(cand.score, 80 | 81) && !shared_files_kept.insert(normalize_cmp(&cand.file_path)) {
            continue;
        }
        deduped.push(cand);
        if deduped.len() >= 5 {
            break;
        }
    }
    deduped
}

fn find_bounded(lower: &str, needle: &str, start: usize) -> Option<(usize, usize)> {
    if needle.is_empty() || start > lower.len() {
        return None;
    }
    let check_left = needle
        .chars()
        .next()
        .is_some_and(|c| c.is_alphanumeric() || c == '_');
    let check_right = needle
        .chars()
        .next_back()
        .is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut pos = start;
    while let Some(rel) = lower[pos..].find(needle) {
        let abs = pos + rel;
        let end = abs + needle.len();
        let left_ok = !check_left
            || lower[..abs]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphanumeric() && c != '_');
        let right_ok = !check_right
            || lower[end..]
                .chars()
                .next()
                .is_none_or(|c| !c.is_alphanumeric() && c != '_');
        if left_ok && right_ok {
            return Some((abs, end));
        }
        let step = lower[abs..].chars().next().map_or(1, char::len_utf8);
        pos = abs + step;
    }
    None
}

pub(super) fn contains_word_ci(haystack_lower: &str, needle_lower: &str) -> bool {
    if needle_lower.len() < 2 {
        return false;
    }
    find_bounded(haystack_lower, needle_lower, 0).is_some()
}

fn unique_candidate_paths(candidates: &[ReuseCandidate]) -> Vec<String> {
    let mut paths = Vec::new();
    for c in candidates {
        if !paths.contains(&c.file_path) {
            paths.push(c.file_path.clone());
        }
    }
    paths
}

/// Returns true when at least one candidate file has already been read in this session.
pub fn has_inspected_any_candidate(
    candidates: &[ReuseCandidate],
    inspected_files: &[String],
) -> bool {
    let inspected: HashSet<String> = inspected_files.iter().map(|f| normalize_cmp(f)).collect();
    candidates
        .iter()
        .any(|c| inspected.contains(&normalize_cmp(&c.file_path)))
}

/// Formats the opt-in block message when `require_reuse_justification = true` and no candidate was inspected.
pub fn format_uninspected_block(rel_path: &str, candidates: &[ReuseCandidate]) -> String {
    let paths_json = unique_candidate_paths(candidates)
        .iter()
        .map(|p| format!("\"{}\"", p))
        .collect::<Vec<_>>()
        .join(", ");
    let list = candidates
        .iter()
        .map(|c| {
            format!(
                "- `{}` ({}, {} impls) in `{}:L{}` — {}",
                c.name, c.kind, c.implementor_count, c.file_path, c.start_line, c.reason
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "REUSE_ABSTRACTION_CHECK_REQUIRED: Creating `{}` overlaps existing abstraction(s) or shared module(s):\n{}\n\n**Action Required**: Inspect at least one candidate file first (`project_context(operation=\"read\", relative_paths=[{}])`), then re-run `authorize_edit`.\n*(Disable per-project via `[workflow] require_reuse_justification = false` in `.agent-guidance.toml`.)*",
        rel_path, list, paths_json
    )
}

/// Formats a non-blocking reminder listing matched abstractions/shared modules.
pub fn format_reuse_reminder(
    rel_path: &str,
    candidates: &[ReuseCandidate],
    any_inspected: bool,
) -> String {
    let refs = candidates
        .iter()
        .take(3)
        .map(|c| format!("`{}` (`{}`)", c.name, c.file_path))
        .collect::<Vec<_>>()
        .join(", ");
    let read_hint = if any_inspected {
        String::new()
    } else {
        let paths = unique_candidate_paths(candidates)
            .into_iter()
            .take(3)
            .map(|p| format!("\"{}\"", p))
            .collect::<Vec<_>>()
            .join(", ");
        format!(" Consider reading [{}] first.", paths)
    };
    format!(
        "**REUSE_ABSTRACTION_REMINDER**: New file `{}` matches existing abstraction(s)/shared module(s): {}.{} Confirm you extend, implement, compose, or reuse them rather than duplicating logic.",
        rel_path, refs, read_hint
    )
}

#[cfg(test)]
#[path = "reuse_guard_tests.rs"]
mod tests;
