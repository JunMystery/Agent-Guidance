use serde_json::Value;
use std::path::{Path, PathBuf};

use crate::mcp::state::ServerState;
use super::context_read_slice::{ReadRequestMeta, format_read_output, select_slice};
pub(crate) use super::context_read_slice::enclosing_function_span;
use super::helpers::{validate_path, validate_path_scoped_normalized};

pub(crate) struct ResolvedReadPath {
    pub full_path: PathBuf,
    pub resolved_subpath: String,
    pub auth_root: PathBuf,
    pub is_linked: bool,
}

pub(crate) enum ReadPathError {
    Security(String),
    LinkedNotFound(String),
}

impl ReadPathError {
    pub fn format_message(&self) -> String {
        match self {
            Self::Security(e) => format!("Security Error: {}", e),
            Self::LinkedNotFound(e) => format!("Error: {}", e),
        }
    }
}

pub(crate) fn resolve_read_target_path(
    proj_path: &Path,
    target_path: &str,
    allow_cross: bool,
) -> Result<ResolvedReadPath, ReadPathError> {
    if target_path.starts_with("linked:") {
        let linked = crate::context::multi_project::discover_linked_projects(proj_path);
        if let Some((proj, subpath)) =
            crate::context::multi_project::resolve_cross_project_path(target_path, &linked)
        {
            let full_path =
                validate_path(&proj.root_path, subpath).map_err(ReadPathError::Security)?;
            Ok(ResolvedReadPath {
                full_path,
                resolved_subpath: subpath.to_string(),
                auth_root: proj.root_path.clone(),
                is_linked: true,
            })
        } else {
            Err(ReadPathError::LinkedNotFound(format!(
                "Linked project not found for path '{}'. Ensure the project is registered in .agent-context/linked_projects.json or AGENT_GUIDANCE_LINKED_PROJECTS.",
                target_path
            )))
        }
    } else {
        let (full_path, norm_subpath) =
            validate_path_scoped_normalized(proj_path, target_path, allow_cross)
                .map_err(ReadPathError::Security)?;
        Ok(ResolvedReadPath {
            full_path,
            resolved_subpath: norm_subpath,
            auth_root: proj_path.to_path_buf(),
            is_linked: false,
        })
    }
}

pub(crate) fn handle_read(
    arguments: &Value,
    proj_path: &Path,
    rel_path: &str,
    state: &mut ServerState,
) -> String {
    let op = arguments.get("operation").and_then(|v| v.as_str()).unwrap_or("");
    let explicit_cluster = matches!(op, "cluster_read" | "read_cluster");
    let paths = crate::mcp::tools::gate_edit::extract_target_paths(arguments);
    if paths.len() > 1
        || (explicit_cluster && !paths.is_empty())
        || (paths.is_empty() && (arguments.get("relative_paths").is_some() || arguments.get("files").is_some()))
    {
        return super::context_read_cluster::handle_cluster_read(arguments, proj_path, &paths, state);
    }

    let raw_target = if !rel_path.is_empty() {
        rel_path
    } else if let Some(first) = paths.first() {
        first.as_str()
    } else {
        return "Error: relative_path or relative_paths is required for read operation. Example: project_context(operation=\"read\", project_path=\"...\", relative_paths=[\"src/a.rs\", \"src/b.rs\"])".to_string();
    };

    let spec = super::helpers::TargetPathSpec::parse(raw_target);
    let target_path = &spec.clean_path;

    let target_symbol = arguments
        .get("target_symbol")
        .and_then(|s| s.as_str())
        .or(spec.target_symbol.as_deref());
    let view_mode = arguments.get("view_mode").and_then(|v| v.as_str()).unwrap_or("auto");
    let start_line_arg = arguments
        .get("start_line")
        .and_then(|v| v.as_u64())
        .map(|v| v as usize)
        .or_else(|| spec.line_range.map(|r| r.0));
    let end_line_arg = arguments
        .get("end_line")
        .and_then(|v| v.as_u64())
        .map(|v| v as usize)
        .or_else(|| spec.line_range.map(|r| r.1));
    let show_line_numbers = arguments
        .get("line_numbers")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let allow_cross = arguments
        .get("allow_cross_workspace")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let resolved = match resolve_read_target_path(proj_path, target_path, allow_cross) {
        Ok(r) => r,
        Err(err) => return err.format_message(),
    };
    let full_path = &resolved.full_path;
    let resolved_subpath = &resolved.resolved_subpath;

    let authorize_requested = arguments
        .get("authorize")
        .or_else(|| arguments.get("pre_authorize"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let is_auth_op = op == "read_and_authorize" || op == "read_auth";

    let eval_auth = |st: &mut ServerState| {
        if resolved.is_linked && (authorize_requested || is_auth_op) {
            if !allow_cross {
                return format!(
                    "\n---\n# Edit Approval Gate Authorization\n\n- Status: BLOCKED (CROSS_WORKSPACE_WARNING)\n- Active Workspace: `{}`\n- Linked Project: `{}`\n- Target File: `{}`\n\n> [!WARNING] **Cross-Workspace Authorization Blocked**: Authorizing edits on a `linked:` cross-project file requires `allow_cross_workspace=true`.",
                    proj_path.display(),
                    resolved.auth_root.display(),
                    target_path
                );
            }
            if st.plan_approved {
                return super::helpers_auth::evaluate_read_authorization(
                    arguments,
                    &resolved.auth_root,
                    std::slice::from_ref(resolved_subpath),
                    st,
                );
            }
            let abs_target = full_path.to_string_lossy().replace('\\', "/");
            return super::helpers_auth::evaluate_read_authorization(
                arguments,
                proj_path,
                &[abs_target],
                st,
            );
        }
        super::helpers_auth::evaluate_read_authorization(
            arguments,
            &resolved.auth_root,
            std::slice::from_ref(resolved_subpath),
            st,
        )
    };

    if !full_path.exists() {
        let ext = Path::new(resolved_subpath)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("");
        let lang_tag = super::context_read_cluster::detect_lang_tag(ext);
        let auth_footer = eval_auth(state);
        return format!(
            "# Pending New File: {}\n\n```{}\n// [NEW FILE - Pending Creation]\n```\n> [!NOTE] This file does not exist yet on disk and will be created during edits.{}",
            resolved_subpath, lang_tag, auth_footer
        );
    }

    let cache_key = super::context_cache::AstCacheKey {
        path: full_path.to_string_lossy().replace('\\', "/"),
        target_symbol: target_symbol.map(|s| s.to_string()),
        view_mode: view_mode.to_string(),
        start_line: start_line_arg,
        end_line: end_line_arg,
        show_line_numbers,
    };

    if let Some((cached_body, age_secs, baseline_tokens)) = state.ast_cache.get(&cache_key, full_path) {
        if !resolved.is_linked {
            state.record_inspected_file(resolved_subpath);
        }
        state.last_raw_baseline_tokens = Some(baseline_tokens);
        let hit_notice = format!("\n[ag: AST Response Cache Hit (freshness: {}s/30s)]", age_secs);
        let hit_body = format!("{}{}", cached_body, hit_notice);
        let auth_footer = eval_auth(state);
        return super::helpers::cap_output_bytes_preserving_footer(
            &hit_body,
            &auth_footer,
            super::helpers::SINGLE_READ_MAX_BYTES,
            "file has ultra-wide/minified lines; use start_line/end_line or target_symbol",
        );
    }

    match std::fs::read_to_string(full_path) {
        Ok(content) => {
            let full_file_tokens = crate::optimizer::compressor::estimate_tokens(&content, false) as u64;
            state.last_raw_baseline_tokens = Some(full_file_tokens);
            let lines: Vec<&str> = content.lines().collect();
            let total_lines = lines.len();
            let is_exempt = crate::mcp::tools::gate_edit::is_exempt_from_loc_limit(resolved_subpath);
            let read_budget = crate::context::quality::resolve_read_budget(&resolved.auth_root);

            // 1. If explicit skeleton requested, or code file exceeds default read cap and no target symbol/range requested
            let has_range = start_line_arg.is_some() || end_line_arg.is_some();
            if (view_mode == "skeleton"
                || (total_lines > read_budget.default_read_cap
                    && target_symbol.is_none()
                    && !has_range
                    && view_mode != "full"))
                && !is_exempt
            {
                let skeleton = crate::optimizer::skeleton::generate_code_skeleton(&content, resolved_subpath);
                let body = format!(
                    "```\n{}\n```\n[ag: AST Structural Skeleton ({} lines) | Token Saver Mode: use target_symbol or line range for full body]",
                    skeleton,
                    total_lines
                );
                if !resolved.is_linked {
                    state.record_inspected_file(resolved_subpath);
                }
                state.ast_cache.insert(cache_key, body.clone(), full_path, full_file_tokens);
                let auth_footer = eval_auth(state);
                return super::helpers::cap_output_bytes_preserving_footer(
                    &body,
                    &auth_footer,
                    super::helpers::SINGLE_READ_MAX_BYTES,
                    "file has ultra-wide/minified lines; use start_line/end_line or target_symbol",
                );
            }

            // 2. AST Semantic Context Slicing (Zoom Read)
            if let Some(symbol) = target_symbol.filter(|_| {
                view_mode == "zoom" || view_mode == "slice"
            })
                && let Some(slice) = crate::optimizer::skeleton::generate_zoom_slice(&content, resolved_subpath, symbol) {
                    let body = format!(
                        "```\n{}\n```\n[ag: Zoom Read (focus: {}) | {} folded functions, ~{}% token reduction]",
                        slice.sliced_content,
                        symbol,
                        slice.folded_functions_count,
                        slice.savings_percent
                    );
                    if !resolved.is_linked {
                        state.record_inspected_file(resolved_subpath);
                    }
                    state.ast_cache.insert(cache_key, body.clone(), full_path, full_file_tokens);
                    let auth_footer = eval_auth(state);
                    return super::helpers::cap_output_bytes_preserving_footer(
                        &body,
                        &auth_footer,
                        super::helpers::SINGLE_READ_MAX_BYTES,
                        "file has ultra-wide/minified lines; use start_line/end_line or target_symbol",
                    );
                }

            // 3. Fallback to isolated symbol snippet or bounded file content
            let meta = ReadRequestMeta {
                total_lines,
                resolved_subpath,
                auth_root: &resolved.auth_root,
                target_path,
                target_symbol,
                start_line: start_line_arg,
                end_line: end_line_arg,
                show_line_numbers,
                is_exempt,
                read_budget: &read_budget,
            };
            let sel = select_slice(&content, lines, &meta);
            if let Some(symbol) = target_symbol
                && !sel.symbol_found && total_lines > read_budget.default_read_cap && !is_exempt {
                    let skeleton = crate::optimizer::skeleton::generate_code_skeleton(&content, resolved_subpath);
                    let body = format!(
                        "# Symbol Not Found: '{}' in {} ({} total lines)\n\n> [!WARNING] Target symbol `{}` was not found. Falling back to AST Structural Skeleton.\n\n```\n{}\n```",
                        symbol, target_path, total_lines, symbol, skeleton
                    );
                    if !resolved.is_linked {
                        state.record_inspected_file(resolved_subpath);
                    }
                    state.ast_cache.insert(cache_key, body.clone(), full_path, full_file_tokens);
                    let auth_footer = eval_auth(state);
                    return super::helpers::cap_output_bytes_preserving_footer(
                        &body,
                        &auth_footer,
                        super::helpers::SINGLE_READ_MAX_BYTES,
                        "file has ultra-wide/minified lines; use start_line/end_line or target_symbol",
                    );
                }

            let (main_body, range_out_of_bounds) = format_read_output(sel, &meta);
            if !range_out_of_bounds {
                if !resolved.is_linked {
                    state.record_inspected_file(resolved_subpath);
                }
                state.ast_cache.insert(cache_key, main_body.clone(), full_path, full_file_tokens);
            }
            let auth_footer = eval_auth(state);
            super::helpers::cap_output_bytes_preserving_footer(
                &main_body,
                &auth_footer,
                super::helpers::SINGLE_READ_MAX_BYTES,
                "file has ultra-wide/minified lines; use start_line/end_line or target_symbol",
            )
        }
        Err(e) => format!("Failed to read file '{}': {}", target_path, e),
    }
}
