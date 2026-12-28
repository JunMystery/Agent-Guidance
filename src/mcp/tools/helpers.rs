use std::path::Path;
use crate::context::db::CodeGraphDb;
use crate::context::scanner::scan_project;
use crate::context::watcher::{is_watching, start_watching};
use crate::mcp::state::ServerState;

#[cfg(test)]
pub use super::helpers_path::validate_path_scoped;
pub use super::helpers_path::{
    detect_project_path, detect_project_path_with_targets, validate_path,
    validate_path_scoped_normalized,
};
pub use super::helpers_spec::TargetPathSpec;

pub fn ensure_not_cancelled(state: &ServerState) -> Result<(), (i32, String)> {
    if state.is_cancelled() {
        Err((-32000, "Request cancelled after timeout".to_string()))
    } else {
        Ok(())
    }
}

pub fn detect_project_architecture(proj_path: &Path) -> String {
    // 1. Check persistent project architecture configuration if present
    if let Some(persisted) = ServerState::load_persisted_architecture(proj_path) {
        return persisted;
    }

    // 2. Check GraphRAG communities hierarchy if available
    if let Some(hierarchy) = crate::context::graph_rag::persistence::load_hierarchy(proj_path)
        && !hierarchy.detected_architecture.is_empty()
        && !hierarchy.detected_architecture.eq_ignore_ascii_case("auto")
        && !hierarchy.detected_architecture.eq_ignore_ascii_case("none")
    {
        let _ = ServerState::save_persisted_architecture(proj_path, &hierarchy.detected_architecture);
        return hierarchy.detected_architecture;
    }

    let files = scan_project(proj_path, 8);
    let source_dir_segments: Vec<Vec<String>> = files
        .into_iter()
        .map(|f| f.path.replace('\\', "/").to_lowercase())
        .filter(|p| {
            !crate::context::quality::topology::has_noise_directory_segment(p)
                && !crate::mcp::tools::gate_exemptions::is_exempt_from_loc_limit(p)
        })
        .map(|p| {
            let mut segs: Vec<String> = p.split('/').filter(|s| !s.is_empty()).map(str::to_string).collect();
            if !segs.is_empty() {
                segs.pop(); // exclude filename; match directory segments only
            }
            segs
        })
        .collect();

    let has_dir_seg = |targets: &[&str]| -> bool {
        source_dir_segments
            .iter()
            .any(|segs| segs.iter().any(|s| targets.contains(&s.as_str())))
    };

    let detected = if has_dir_seg(&["domain", "usecase", "usecases", "use_case", "use_cases", "infrastructure", "infra", "entities", "entity"]) {
        "Clean_Architecture".to_string()
    } else if has_dir_seg(&["controller", "controllers", "service", "services", "model", "models", "viewmodel", "viewmodels", "repository", "repositories", "dao", "database"]) {
        "Layered_Architecture".to_string()
    } else if has_dir_seg(&["feature", "features", "module", "modules", "screens", "pages"]) {
        "Package_By_Feature".to_string()
    } else if has_dir_seg(&["commands", "command", "cli", "cmd", "args", "opt"]) {
        "CLI_Pipeline".to_string()
    } else if source_dir_segments.len() <= 12 {
        "Flat_Library".to_string()
    } else {
        "Orchestrator".to_string()
    };

    // Automatically persist the detected pattern to .agent-context/architecture.json
    let _ = ServerState::save_persisted_architecture(proj_path, &detected);
    detected
}

pub fn resolve_architecture_pattern(raw_pattern: &str, proj_path: &Path, state: &ServerState) -> String {
    let trimmed = raw_pattern.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("auto")
        || trimmed.eq_ignore_ascii_case("none")
    {
        if let Some(active) = &state.active_architecture_pattern
            && !active.eq_ignore_ascii_case("auto")
            && !active.eq_ignore_ascii_case("none")
            && !active.is_empty()
        {
            return active.clone();
        }
        detect_project_architecture(proj_path)
    } else {
        trimmed.to_string()
    }
}



pub fn ensure_indexed(proj_path: &Path) -> Option<CodeGraphDb> {
    let _ = crate::context::graph_rag::jit_sync::ensure_fresh_graph(proj_path, 15);
    if !is_watching(proj_path) {
        start_watching(proj_path);
    }
    let db = CodeGraphDb::open_for_project(proj_path).ok()?;
    let has_files = db.file_count().map(|c| c > 0).unwrap_or(false);
    if !has_files && crate::context::graph_rag::jit_sync::is_indexing(proj_path) {
        let start = std::time::Instant::now();
        while crate::context::graph_rag::jit_sync::is_indexing(proj_path)
            && start.elapsed() < std::time::Duration::from_millis(200)
        {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    Some(db)
}

pub fn embed_query_with_model_for_project(
    proj_path: &Path,
    query: &str,
) -> Option<(String, Vec<f32>)> {
    if crate::config::is_remote_mode() {
        let client = crate::client::default_client();
        return match client.embed_texts(&[query], "query") {
            Ok((model_id, mut vecs)) => vecs.pop().map(|v| (model_id, v)),
            Err(e) => {
                tracing::warn!("Remote query embed failed: {}", e);
                None
            }
        };
    }
    if let Some(code_model) = crate::ml::embeddings::code_model::try_code_embedding_model(proj_path)
    {
        let _permit = crate::ml::ml_queue().acquire();
        let vec = code_model.embed_text(query, Some("query")).ok()?;
        return Some((code_model.model_id().to_string(), vec));
    }
    let model = crate::ml::embeddings::try_cached_model()?;
    let _permit = crate::ml::ml_queue().acquire();
    let vec = model.embed_text(query, Some("query")).ok()?;
    Some((model.model_id().to_string(), vec))
}

/// Truncate string to at most `max_chars` UTF-8 characters safely without splitting multibyte characters.
pub fn truncate_chars(s: &str, max_chars: usize) -> &str {
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

pub const EDGE_LIST_MAX_BYTES: usize = 8 * 1024;
pub const MULTI_ITEM_MAX_BYTES: usize = 12 * 1024;
pub const SINGLE_READ_MAX_BYTES: usize = 16 * 1024;

/// Truncate string to at most `max_bytes` without splitting UTF-8 char boundaries.
pub fn truncate_bytes_safe(s: &str, max_bytes: usize) -> &str {
    if max_bytes >= s.len() {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Caps `body + footer` to `max_bytes` without truncating `footer` or leaving an unclosed code fence.
pub fn cap_output_bytes_preserving_footer(
    body: &str,
    footer: &str,
    max_bytes: usize,
    hint: &str,
) -> String {
    if body.len() + footer.len() <= max_bytes {
        return format!("{}{}", body, footer);
    }
    let notice = format!(
        "\n[ag: Output capped at {} KB to prevent spill; {}]",
        max_bytes.div_ceil(1024),
        hint
    );
    let reserved = footer.len() + notice.len() + 8;
    let body_budget = max_bytes.saturating_sub(reserved);
    let mut sliced = truncate_bytes_safe(body, body_budget);
    if let Some(nl) = sliced.rfind('\n')
        && nl * 5 >= body_budget * 3
    {
        sliced = &sliced[..nl];
    }
    let fence_count = sliced
        .lines()
        .filter(|l| l.trim_start().starts_with("```"))
        .count();
    let close_fence = if fence_count % 2 == 1 { "\n```" } else { "" };
    format!("{}{}{}{}", sliced, close_fence, notice, footer)
}

#[cfg(test)]
mod byte_cap_tests {
    use super::*;

    #[test]
    fn test_cap_output_bytes_preserves_footer_utf8_and_fences() {
        let footer = "\n---\n# Auth Footer\nStatus: PASSED";
        let line = "```rust\nlet msg = \"Xin chao — tieng Viet\";\n";
        let body = format!("{}{}", line, "let x = 1234567890;\n".repeat(120));
        let capped = cap_output_bytes_preserving_footer(&body, footer, 512, "use :start-end");
        assert!(capped.ends_with(footer));
        assert!(capped.contains("[ag: Output capped at 1 KB"), "got: {capped}");
        let fence_count = capped
            .lines()
            .filter(|l| l.trim_start().starts_with("```"))
            .count();
        assert_eq!(fence_count % 2, 0, "unclosed fence in:\n{capped}");
        assert!(capped.len() <= 512);

        let vn = "```text\nThiết kế mô-đun — đa ngôn ngữ\n".repeat(30);
        let capped_vn = cap_output_bytes_preserving_footer(&vn, footer, 400, "narrow query");
        assert!(capped_vn.ends_with(footer));
        assert!(capped_vn.len() <= 400);
        assert_eq!(EDGE_LIST_MAX_BYTES, 8 * 1024);
        assert_eq!(MULTI_ITEM_MAX_BYTES, 12 * 1024);
        assert_eq!(SINGLE_READ_MAX_BYTES, 16 * 1024);
    }
}
