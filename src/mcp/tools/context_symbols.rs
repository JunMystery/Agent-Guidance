use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

use crate::context::ast::{AstEngine, AstLanguage};
use crate::context::db::CodeGraphDb;
use crate::context::scanner::scan_project;
use super::helpers::{validate_path, validate_path_scoped_normalized};

fn extract_symbols_via_db(proj_path: &Path, rel_path: &str) -> Vec<(usize, String)> {
    let db_path = proj_path.join(".agent-context").join("code_graph.db");
    if !db_path.exists() {
        return Vec::new();
    }
    let Ok(db) = CodeGraphDb::open_read_only(&db_path) else {
        return Vec::new();
    };
    let norm = rel_path.trim().trim_start_matches("./").replace('\\', "/");
    let mut stmt = match db.conn.prepare(
        "SELECT start_line, kind, name, signature
         FROM symbols
         WHERE REPLACE(file_path, '\\', '/') = ?1
         ORDER BY start_line ASC",
    ) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let Ok(rows) = stmt.query_map([norm], |row| {
        let line: i64 = row.get(0)?;
        let kind: String = row.get(1)?;
        let name: String = row.get(2)?;
        let sig: Option<String> = row.get(3)?;
        Ok((line.max(1) as usize, kind, name, sig))
    }) else {
        return Vec::new();
    };

    rows.flatten()
        .map(|(line, kind, name, sig)| {
            let label = sig
                .as_deref()
                .and_then(|s| s.lines().next())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| format!("[{}] {}", kind, s))
                .unwrap_or_else(|| format!("[{}] {}", kind, name));
            (line, label)
        })
        .collect()
}

fn is_modifier_symbol_line(trimmed: &str) -> bool {
    if trimmed.is_empty()
        || trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || trimmed.starts_with('*')
        || trimmed.starts_with('#')
    {
        return false;
    }
    let prefixes = [
        "pub ", "pub(", "async fn ", "fn ", "struct ", "enum ", "trait ", "impl ",
        "type ", "mod ", "def ", "async def ", "class ", "fun ", "suspend fun ",
        "override fun ", "object ", "companion object", "interface ", "export ",
        "async function ", "function ", "func ", "public ", "private ", "protected ",
        "internal ", "abstract ", "sealed ", "open ", "data class ",
    ];
    prefixes.iter().any(|p| trimmed.starts_with(p))
}

pub(crate) fn handle_symbols(
    proj_path: &Path,
    rel_path: &str,
    state: &mut crate::mcp::state::ServerState,
) -> String {
    if rel_path.is_empty() {
        return "Error: relative_path is required for symbols/structure operation. Example: project_context(operation=\"symbols\", project_path=\"...\", relative_path=\"src/main.rs\")".to_string();
    }

    match validate_path_scoped_normalized(proj_path, rel_path, false) {
        Ok((full_path, norm_rel)) => {
            if let Ok(content) = std::fs::read_to_string(&full_path) {
                state.record_inspected_file(&norm_rel);
                let lang = AstLanguage::from_path(&norm_rel);
                let mut by_line: BTreeMap<usize, String> = BTreeMap::new();

                if lang.is_supported() {
                    for sym in AstEngine::extract_symbols(&content, lang) {
                        let sig_line = sym
                            .signature
                            .lines()
                            .next()
                            .unwrap_or(&sym.signature)
                            .trim();
                        let display = if sig_line.is_empty() {
                            format!("[{}] {}", sym.kind, sym.name)
                        } else {
                            format!("[{}] {}", sym.kind, sig_line)
                        };
                        by_line.entry(sym.start_line.max(1)).or_insert(display);
                    }
                    if lang == AstLanguage::Kotlin {
                        for (idx, line) in content.lines().enumerate() {
                            let trimmed = line.trim();
                            if trimmed.starts_with("companion object")
                                || trimmed.starts_with("object ")
                            {
                                by_line
                                    .entry(idx + 1)
                                    .or_insert_with(|| format!("[object] {}", trimmed));
                            }
                        }
                    }
                }

                if by_line.is_empty() {
                    for (line, label) in extract_symbols_via_db(proj_path, &norm_rel) {
                        by_line.entry(line).or_insert(label);
                    }
                }

                if by_line.is_empty() && !lang.is_supported() {
                    for (idx, line) in content.lines().enumerate() {
                        let trimmed = line.trim();
                        if is_modifier_symbol_line(trimmed) {
                            by_line.insert(idx + 1, trimmed.to_string());
                        }
                    }
                }

                let symbols: Vec<String> = by_line
                    .into_iter()
                    .map(|(line, sig)| format!("L{:04}: {}", line, sig))
                    .collect();

                format!(
                    "# Code Symbol Signatures: {}\n\n{}",
                    norm_rel,
                    if symbols.is_empty() {
                        "No top-level symbol signatures found.".to_string()
                    } else {
                        symbols.join("\n")
                    }
                )
            } else {
                format!("Failed to read file '{}'", norm_rel)
            }
        }
        Err(err_msg) => format!("Security Error: {}", err_msg),
    }
}

fn is_ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '$'
}

fn contains_with_boundary(line: &str, needle: &str, case_sensitive: bool) -> bool {
    let hay = if case_sensitive { line.to_string() } else { line.to_lowercase() };
    let n = if case_sensitive { needle.to_string() } else { needle.to_lowercase() };
    if n.is_empty() {
        return false;
    }
    let check_bounds = n.chars().next().is_some_and(is_ident_char)
        && n.chars().next_back().is_some_and(is_ident_char);
    for (idx, _) in hay.match_indices(&n) {
        if !check_bounds {
            return true;
        }
        let before_ok = hay[..idx].chars().next_back().is_none_or(|c| !is_ident_char(c));
        let after_ok = hay[idx + n.len()..].chars().next().is_none_or(|c| !is_ident_char(c));
        if before_ok && after_ok {
            return true;
        }
    }
    false
}

fn is_markup_or_style_path(path: &str) -> bool {
    let low = path.to_ascii_lowercase();
    low.ends_with(".css") || low.ends_with(".scss") || low.ends_with(".sass")
        || low.ends_with(".less") || low.ends_with(".html") || low.ends_with(".md")
}

fn format_ref_entry(path: &str, line_no: usize, line_text: &str) -> String {
    let trimmed = line_text.trim();
    let bounded = if trimmed.chars().count() > 100 {
        crate::mcp::tools::helpers::truncate_chars(trimmed, 100)
    } else {
        trimmed
    };
    format!("{}:L{} -> {}", path, line_no, bounded)
}

fn collect_reference_hits(
    files: Vec<(String, usize, usize, String)>,
    proj_path: &Path,
    term: &str,
    prefer_exact_case: bool,
) -> (Vec<(bool, String, usize, String)>, bool) {
    use std::collections::{HashMap, HashSet};
    let mut exact_hits: Vec<(bool, String, usize, String)> = Vec::new();
    let mut ci_hits: Vec<(bool, String, usize, String)> = Vec::new();
    let mut seen_exact: HashSet<(String, usize)> = HashSet::new();
    let mut seen_ci: HashSet<(String, usize)> = HashSet::new();
    let mut content_cache: HashMap<String, String> = HashMap::new();

    for (path, start_line, end_line, snippet) in files {
        let norm_path = path.replace('\\', "/");
        let content = content_cache.entry(norm_path.clone()).or_insert_with(|| {
            validate_path(proj_path, &norm_path)
                .ok()
                .and_then(|fp| std::fs::read_to_string(fp).ok())
                .unwrap_or_default()
        });
        let markup = is_markup_or_style_path(&norm_path);
        if content.is_empty() {
            let line_text = snippet.lines().next().unwrap_or(&snippet);
            if contains_with_boundary(line_text, term, false) && seen_ci.insert((norm_path.clone(), start_line)) {
                ci_hits.push((markup, norm_path.clone(), start_line, format_ref_entry(&norm_path, start_line, line_text)));
            }
            continue;
        }
        for (idx, line_text) in content.lines().enumerate() {
            let line_no = idx + 1;
            if line_no < start_line || line_no > end_line {
                continue;
            }
            if prefer_exact_case && contains_with_boundary(line_text, term, true) {
                if seen_exact.insert((norm_path.clone(), line_no)) {
                    exact_hits.push((markup, norm_path.clone(), line_no, format_ref_entry(&norm_path, line_no, line_text)));
                }
            } else if contains_with_boundary(line_text, term, false) && seen_ci.insert((norm_path.clone(), line_no)) {
                ci_hits.push((markup, norm_path.clone(), line_no, format_ref_entry(&norm_path, line_no, line_text)));
            }
        }
    }
    if prefer_exact_case && !exact_hits.is_empty() {
        (exact_hits, true)
    } else {
        (ci_hits, false)
    }
}

pub(crate) fn handle_references(
    arguments: &Value,
    proj_path: &Path,
    query: &str,
    rel_path: &str,
) -> String {
    if query.is_empty() && rel_path.is_empty() {
        return "Error: query symbol is required for references operation. Example: project_context(operation=\"references\", project_path=\"...\", query=\"MyStruct\")".to_string();
    }

    // Fast Path 1: Language Server Protocol (LSP) if line or relative_path is provided
    if let Some(lsp_resp) = super::context_lsp::try_lsp_references(arguments, proj_path, query, rel_path) {
        return lsp_resp;
    }

    let limit = arguments
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(20)
        .clamp(1, 200) as usize;
    let search_term = if query.is_empty() { rel_path } else { query };
    let prefer_exact_case =
        search_term.chars().any(|c| c.is_ascii_uppercase()) && search_term.chars().any(|c| c.is_ascii_lowercase());

    // Fast Path 2: Query SQLite CodeGraphDb FTS5 index (over-fetch chunks, scan all lines per chunk)
    let mut candidates: Vec<(bool, String, usize, String)> = Vec::new();
    let mut used_exact = false;
    if let Ok(db) = CodeGraphDb::open_for_project(proj_path)
        && let Ok(hits) = db.search_content_fts(search_term, 200)
    {
        let (rows, exact) = collect_reference_hits(hits, proj_path, search_term, prefer_exact_case);
        candidates = rows;
        used_exact = exact;
    }

    // Fallback: Filesystem scan (depth 12) if DB returned zero boundary-matched hits
    if candidates.is_empty() {
        let mut scan_hits = Vec::new();
        let files = scan_project(proj_path, 12);
        for file in files.iter().filter(|f| f.file_type == "file") {
            if let Ok(path) = validate_path(proj_path, &file.path)
                && let Ok(content) = std::fs::read_to_string(&path)
            {
                let total = content.lines().count().max(1);
                scan_hits.push((file.path.clone(), 1, total, String::new()));
            }
        }
        let (rows, exact) = collect_reference_hits(scan_hits, proj_path, search_term, prefer_exact_case);
        candidates = rows;
        used_exact = exact;
    }

    // Rank code files ahead of CSS/HTML/Markdown noise, then deterministic path + line order.
    candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));
    let total_found = candidates.len();
    let summary_line = if total_found > limit {
        let mut file_counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        let mut dir_counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for (_, fp, _, _) in &candidates {
            *file_counts.entry(fp.clone()).or_insert(0) += 1;
            let dir = fp.rsplit_once('/').map(|(d, _)| d).unwrap_or(".").to_string();
            *dir_counts.entry(dir).or_insert(0) += 1;
        }
        let mut dirs: Vec<(String, usize)> = dir_counts.into_iter().collect();
        dirs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let top: Vec<String> = dirs.into_iter().take(5).map(|(d, c)| format!("{} ({})", d, c)).collect();
        format!(
            "- **Summary**: {} matches across {} files — top dirs: {}\n",
            total_found,
            file_counts.len(),
            top.join(", ")
        )
    } else {
        String::new()
    };
    let refs: Vec<String> = candidates.into_iter().take(limit).map(|(_, _, _, line)| line).collect();
    let case_note = if used_exact { ", exact-case" } else { "" };
    let header = if total_found > refs.len() {
        format!(
            "# Symbol References for '{}' (Showing {} of {}{}; pass `limit` up to 200):",
            search_term, refs.len(), total_found, case_note
        )
    } else {
        format!(
            "# Symbol References for '{}' (Found: {}{}):",
            search_term, total_found, case_note
        )
    };

    let body = format!(
        "{}\n- **Coverage**: `fts_scan` (SQLite FTS5 / bounded file scan with word-boundary matching; pass `line` with `relative_path` for LSP semantic references)\n{}\n{}",
        header,
        summary_line,
        if refs.is_empty() {
            "No references found.".to_string()
        } else {
            refs.join("\n")
        }
    );
    super::helpers::cap_output_bytes_preserving_footer(
        &body,
        "",
        super::helpers::MULTI_ITEM_MAX_BYTES,
        "narrow query, pass relative_path, or lower limit",
    )
}

pub(crate) fn handle_learn_alias(
    arguments: &Value,
    proj_path: &Path,
    rel_path: &str,
) -> String {
    let alias_term = arguments.get("alias_term").and_then(|a| a.as_str()).unwrap_or("");
    let resolved_symbol = arguments.get("resolved_symbol").and_then(|s| s.as_str());
    let resolved_line = arguments.get("resolved_line").and_then(|l| l.as_u64()).map(|l| l as usize);

    if alias_term.is_empty() || rel_path.is_empty() {
        "Error: alias_term and relative_path are required for learn_alias. Example: project_context(operation=\"learn_alias\", project_path=\"...\", alias_term=\"login\", relative_path=\"src/auth/service.rs\")".to_string()
    } else if rel_path.contains("..") || rel_path.contains('\0') {
        "Security Error: Path traversal or null byte is strictly prohibited in relative_path.".to_string()
    } else {
        if proj_path.exists()
            && let Err(err_msg) = validate_path(proj_path, rel_path)
        {
            return format!("Security Error: {}", err_msg);
        }
        match CodeGraphDb::open_for_project(proj_path) {
            Ok(db) => match db.upsert_alias(alias_term, rel_path, resolved_symbol, resolved_line) {
                Ok(()) => {
                    format!(
                        "# Alias Learned Successfully\n\n- Alias Term: `{}`\n- Resolved Path: `{}`\n- Symbol: `{}`\n- Line: {}\n- Persistence: Saved in `.agent-context/code_graph.db`",
                        alias_term,
                        rel_path,
                        resolved_symbol.unwrap_or("—"),
                        resolved_line.map(|l| l.to_string()).unwrap_or_else(|| "—".to_string())
                    )
                }
                Err(e) => format!("Failed to record alias: {}", e),
            },
            Err(e) => format!("Failed to open code graph database: {}", e),
        }
    }
}
