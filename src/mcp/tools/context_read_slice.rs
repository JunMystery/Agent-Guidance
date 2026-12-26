//! Symbol extraction, line-range capping, and content formatting helpers for `context_read`.

use std::path::Path;

pub(super) struct ReadRequestMeta<'a> {
    pub total_lines: usize,
    pub resolved_subpath: &'a str,
    pub auth_root: &'a Path,
    pub target_path: &'a str,
    pub target_symbol: Option<&'a str>,
    pub start_line: Option<usize>,
    pub end_line: Option<usize>,
    pub show_line_numbers: bool,
    pub is_exempt: bool,
    pub read_budget: &'a crate::context::quality::ReadBudgetConfig,
}

pub(super) struct SliceSelection<'a> {
    pub display_lines: Vec<&'a str>,
    pub line_offset: usize,
    pub symbol_found: bool,
    pub heuristic_capped: bool,
    pub range_notice: String,
    pub range_capped: bool,
    pub range_out_of_bounds: bool,
}

fn contains_ident_word(haystack: &str, ident: &str) -> Option<usize> {
    if ident.is_empty() {
        return None;
    }
    let is_ident_char = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let bytes = haystack.as_bytes();
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(ident) {
        let abs = start + pos;
        let end = abs + ident.len();
        let left_ok = abs == 0 || !is_ident_char(bytes[abs - 1]);
        let right_ok = end == bytes.len() || !is_ident_char(bytes[end]);
        if left_ok && right_ok {
            return Some(abs);
        }
        start = abs + ident.len();
    }
    None
}

fn line_declares_symbol(line: &str, symbol: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || trimmed.starts_with('*')
        || trimmed.starts_with('#')
        || trimmed.starts_with("--")
        || trimmed.starts_with("use ")
        || trimmed.starts_with("pub use ")
        || trimmed.starts_with("pub(crate) use ")
        || trimmed.starts_with("pub(super) use ")
        || trimmed.starts_with("import ")
        || trimmed.starts_with("from ")
        || trimmed.starts_with("package ")
        || trimmed.starts_with("using ")
    {
        return false;
    }

    let Some(pos) = contains_ident_word(trimmed, symbol) else {
        return false;
    };
    let prefix = trimmed[..pos].trim();
    let suffix = trimmed[pos + symbol.len()..].trim_start();
    let has_decl_kw = [
        "fn", "struct", "enum", "trait", "impl", "type", "const", "static", "mod",
        "def", "class", "fun", "func", "function", "interface", "protocol", "record",
        "object", "val", "var", "let", "export", "pub", "async", "suspend",
        "public", "private", "protected", "internal", "virtual", "override",
    ]
    .iter()
    .any(|kw| contains_ident_word(prefix, kw).is_some());

    if has_decl_kw {
        return true;
    }

    // Fallback for bare method/field definitions like `my_func(x) {` or `my_key:`
    prefix.is_empty() && (suffix.starts_with('(') || suffix.starts_with('<') || suffix.starts_with(':'))
}

pub(crate) fn enclosing_function_span(
    content: &str,
    rel_path: &str,
    start_line: usize,
    end_line: usize,
) -> Option<(usize, usize)> {
    if start_line == 0 || end_line < start_line {
        return None;
    }
    let lang = crate::context::ast::AstLanguage::from_path(rel_path);
    if !lang.is_supported() {
        return None;
    }
    let req_len = end_line - start_line + 1;
    crate::context::ast::AstEngine::extract_symbols(content, lang)
        .into_iter()
        .filter(|s| (s.kind == "function" || s.kind == "method") && s.start_line > 0 && s.end_line >= s.start_line)
        .find(|s| {
            let ov_start = start_line.max(s.start_line);
            let ov_end = end_line.min(s.end_line);
            ov_start <= ov_end && (ov_end - ov_start + 1) * 4 >= req_len * 3
        })
        .map(|s| (s.start_line, s.end_line))
}

fn scan_heuristic_symbol<'a>(
    lines: &[&'a str],
    symbol: &str,
    max_symbol_read_cap: usize,
) -> Option<(usize, Vec<&'a str>, bool)> {
    let mut matched = Vec::new();
    let mut capturing = false;
    let mut brace_count = 0;
    let mut has_braces = false;
    let mut snippet_start = 1;
    let mut heuristic_capped = false;

    for (idx, line) in lines.iter().enumerate() {
        if !capturing && line_declares_symbol(line, symbol) {
            capturing = true;
            snippet_start = idx + 1;
        }
        if capturing {
            matched.push(*line);
            let open_b = line.matches('{').count() as i32;
            let close_b = line.matches('}').count() as i32;
            if open_b > 0 {
                has_braces = true;
            }
            brace_count += open_b - close_b;

            if has_braces
                && matched.len() > 1
                && brace_count <= 0
                && (line.contains('}') || line.trim().is_empty())
            {
                break;
            }
            if !has_braces && matched.len() >= 30 && line.trim().is_empty() {
                break;
            }
            if matched.len() >= max_symbol_read_cap {
                if idx + 1 < lines.len() {
                    heuristic_capped = true;
                }
                break;
            }
        }
    }
    (!matched.is_empty()).then_some((snippet_start, matched, heuristic_capped))
}

pub(super) fn select_slice<'a>(
    content: &str,
    lines: Vec<&'a str>,
    meta: &ReadRequestMeta<'_>,
) -> SliceSelection<'a> {
    let total_lines = lines.len();
    let has_range = meta.start_line.is_some() || meta.end_line.is_some();
    let mut sel = SliceSelection {
        display_lines: lines,
        line_offset: 1,
        symbol_found: false,
        heuristic_capped: false,
        range_notice: String::new(),
        range_capped: false,
        range_out_of_bounds: false,
    };

    if let Some(symbol) = meta.target_symbol {
        let lang = crate::context::ast::AstLanguage::from_path(meta.resolved_subpath);
        let ast_snippet = lang
            .is_supported()
            .then(|| crate::context::ast::AstEngine::find_symbol(content, lang, symbol))
            .flatten()
            .filter(|s| s.start_line > 0 && s.start_line <= total_lines && s.end_line <= total_lines && s.end_line >= s.start_line);

        if let Some(sym) = ast_snippet {
            sel.line_offset = sym.start_line;
            sel.display_lines = sel.display_lines[sym.start_line - 1..sym.end_line].to_vec();
            sel.symbol_found = true;
        } else if let Some((start, snippet, capped)) =
            scan_heuristic_symbol(&sel.display_lines, symbol, meta.read_budget.max_symbol_read_cap)
        {
            sel.line_offset = start;
            sel.display_lines = snippet;
            sel.symbol_found = true;
            sel.heuristic_capped = capped;
        }
        return sel;
    }

    if !has_range || total_lines == 0 {
        if has_range && total_lines == 0 {
            sel.display_lines = Vec::new();
        }
        return sel;
    }

    let raw_start = meta.start_line.unwrap_or(1);
    let raw_end = meta.end_line.unwrap_or(total_lines);
    if raw_start == 0 || raw_start > total_lines || raw_end < raw_start {
        sel.range_out_of_bounds = true;
        sel.range_notice = format!(
            "\n\n> [!WARNING] Requested line range ({}-{}) is out of range for `{}` ({} total lines).",
            raw_start, raw_end, meta.target_path, total_lines
        );
        sel.display_lines = Vec::new();
        return sel;
    }

    let start = raw_start.max(1);
    let end = raw_end.min(total_lines);
    sel.line_offset = start;
    let requested_len = end - start + 1;
    let effective_range_cap = if enclosing_function_span(content, meta.resolved_subpath, start, end).is_some() {
        meta.read_budget.max_symbol_read_cap
    } else {
        meta.read_budget.default_read_cap
    };
    let slice_len = requested_len.min(effective_range_cap);
    if requested_len > effective_range_cap {
        sel.range_capped = true;
        let shown_end = start + slice_len - 1;
        sel.range_notice.push_str(&format!(
            "\n\n> [!NOTE] **Read Cap Applied (`was_capped=true`)**: Requested range {}-{} ({} lines) exceeded the {}-line cap; showing lines {}-{}. Continue with `start_line={}`.",
            start, end, requested_len, effective_range_cap, start, shown_end, shown_end + 1
        ));
    } else if raw_end > total_lines {
        sel.range_notice.push_str(&format!(
            "\n\n> [!NOTE] End line {} exceeded file length ({} lines); clamped to line {}.",
            raw_end, total_lines, total_lines
        ));
    }
    sel.display_lines = sel.display_lines[start - 1..(start - 1 + slice_len).min(total_lines)].to_vec();
    sel
}

pub(super) fn format_read_output(
    sel: SliceSelection<'_>,
    meta: &ReadRequestMeta<'_>,
) -> (String, bool) {
    let has_range = meta.start_line.is_some() || meta.end_line.is_some();
    let count = sel.display_lines.len();
    let render_cap = if sel.symbol_found {
        meta.read_budget.max_symbol_read_cap
    } else if has_range {
        count
    } else {
        meta.read_budget.default_read_cap
    };
    let was_symbol_capped = sel.symbol_found && (count > render_cap || sel.heuristic_capped);
    let was_capped = sel.range_capped
        || was_symbol_capped
        || (!has_range && !sel.symbol_found && count > render_cap);

    let bounded = if meta.show_line_numbers {
        sel.display_lines
            .into_iter()
            .take(render_cap)
            .enumerate()
            .map(|(i, line)| format!("L{}: {}", sel.line_offset + i, line))
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        sel.display_lines
            .into_iter()
            .take(render_cap)
            .collect::<Vec<_>>()
            .join("\n")
    };

    let slice_end = if count == 0 { 0 } else { (sel.line_offset + count.min(render_cap)).saturating_sub(1) };
    let slice_start = if count == 0 { 0 } else { sel.line_offset };
    let loc_warning = format_loc_warning(
        meta,
        was_symbol_capped,
        was_capped,
        sel.heuristic_capped,
        sel.range_capped,
        count,
        render_cap,
        slice_start,
        slice_end,
    );

    let is_indent_sensitive = meta.resolved_subpath.ends_with(".py")
        || meta.resolved_subpath.ends_with(".yaml")
        || meta.resolved_subpath.ends_with(".yml")
        || meta.resolved_subpath.ends_with("Makefile")
        || meta.resolved_subpath.ends_with(".mk")
        || meta.resolved_subpath.ends_with(".nim");
    let indent_note = if is_indent_sensitive {
        "> **Language Note**: Indent-sensitive syntax (Python/YAML/Makefile). Whitespace and indentation preserved 100%.\n\n"
    } else {
        ""
    };

    let main_body = if let Some(symbol) = meta.target_symbol {
        if sel.symbol_found {
            format!(
                "# Target Symbol Extracted: '{}' from {} (Lines {}-{} of {})\n\n{}{}{}",
                symbol, meta.target_path, slice_start, slice_end, meta.total_lines, indent_note, bounded, loc_warning
            )
        } else {
            format!(
                "# Symbol Not Found: '{}' in {} (Showing Lines {}-{} of {})\n\n> [!WARNING] Target symbol `{}` was not found in `{}`.\n\n{}{}{}",
                symbol, meta.target_path, slice_start, slice_end, meta.total_lines, symbol, meta.target_path, indent_note, bounded, loc_warning
            )
        }
    } else if meta.total_lines == 0 {
        format!("# Bounded File Content: {} (Empty file, 0 lines)\n\n", meta.target_path)
    } else {
        format!(
            "# Bounded File Content: {} (Lines {}-{} of {})\n\n{}{}{}{}",
            meta.target_path, slice_start, slice_end, meta.total_lines, indent_note, bounded, sel.range_notice, loc_warning
        )
    };
    (main_body, sel.range_out_of_bounds)
}

#[allow(clippy::too_many_arguments)]
fn format_loc_warning(
    meta: &ReadRequestMeta<'_>,
    was_symbol_capped: bool,
    was_capped: bool,
    heuristic_capped: bool,
    range_capped: bool,
    count: usize,
    render_cap: usize,
    slice_start: usize,
    slice_end: usize,
) -> String {
    if was_symbol_capped {
        let sym_name = meta.target_symbol.unwrap_or("symbol");
        if heuristic_capped && count <= render_cap {
            return format!(
                "\n\n---\n> [!NOTE] **Symbol Read Cap Applied (`was_capped=true`)**: Symbol `{}` spans at least {} lines (L{}-L{}+); showing first {} lines (ceiling: {}). Continue with `start_line={}`.",
                sym_name, count, slice_start, slice_end, count.min(render_cap), meta.read_budget.max_symbol_read_cap, slice_end + 1
            );
        }
        return format!(
            "\n\n---\n> [!NOTE] **Symbol Read Cap Applied (`was_capped=true`)**: Symbol `{}` spans {} lines (L{}-L{}); showing first {} lines (ceiling: {}). Continue with `start_line={}`.",
            sym_name, count, slice_start, slice_start + count - 1, render_cap, meta.read_budget.max_symbol_read_cap, slice_end + 1
        );
    }
    if !(was_capped && meta.target_symbol.is_none() && !range_capped) {
        return String::new();
    }
    if meta.is_exempt {
        return format!(
            "\n\n---\n> [!NOTE] **Read Cap Applied (`was_capped=true`)**: File `{}` has **{} total lines** (capped at {} lines; pass `start_line`/`end_line` to read further).",
            meta.target_path, meta.total_lines, render_cap
        );
    }
    let lang = crate::context::ast::AstLanguage::from_path(meta.resolved_subpath);
    let db_path = meta.auth_root.join(".agent-context").join("code_graph.db");
    let db_opt = db_path
        .is_file()
        .then(|| crate::context::db::CodeGraphDb::open_read_only(&db_path).ok())
        .flatten();
    let profile = crate::context::quality::resolve_project_quality_profile(meta.auth_root, db_opt.as_ref());
    let eff = crate::context::quality::resolve_file_thresholds(&profile, meta.resolved_subpath, lang);
    if meta.total_lines > eff.soft_file_loc {
        format!(
            "\n\n---\n> [!NOTE] **Read Cap Applied (`was_capped=true`)**: File `{}` has **{} total lines** (capped at {} lines for token budget; pass `start_line`/`end_line` to continue).\n**Code Quality Note (Adaptive Soft Limit > {} LOC [{}])**: If editing, check whether it mixes unrelated domains or contains complex functions (>{} LOC).",
            meta.target_path, meta.total_lines, render_cap, eff.soft_file_loc, eff.source_label, eff.max_fn_loc
        )
    } else {
        format!(
            "\n\n---\n> [!NOTE] **Read Cap Applied (`was_capped=true`)**: File `{}` has **{} total lines** (capped at {} lines for token budget; pass `start_line`/`end_line` to read further).",
            meta.target_path, meta.total_lines, render_cap
        )
    }
}
