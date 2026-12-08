use std::path::Path;
use crate::context::db::CodeGraphDb;
use crate::context::scanner::scan_project;
use crate::context::watcher::{is_watching, start_watching};
use crate::mcp::state::ServerState;

#[allow(unused_imports)]
pub use super::helpers_path::{
    detect_parent_process_cwd, detect_project_path, detect_project_path_with_targets,
    is_generic_home_dir, validate_path, validate_path_scoped, validate_path_scoped_normalized,
};
pub use super::helpers_spec::TargetPathSpec;
#[allow(unused_imports)]
pub use crate::mcp::state::permissions::is_valid_architecture_pattern;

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

pub fn embed_query_for_project(proj_path: &Path, query: &str) -> Option<Vec<f32>> {
    embed_query_with_model_for_project(proj_path, query).map(|(_, vec)| vec)
}

pub fn embed_query_with_model_for_project(
    proj_path: &Path,
    query: &str,
) -> Option<(String, Vec<f32>)> {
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

/// Truncate string to at most `max_bytes` without splitting UTF-8 char boundaries.
#[cfg(test)]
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
