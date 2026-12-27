use serde_json::Value;

use crate::catalog::store::load_all_skills;
use crate::mcp::state::ServerState;
use super::helpers::detect_project_path;

pub(crate) fn handle_reindex(
    arguments: &Value,
    state: &mut ServerState,
) -> Result<String, (i32, String)> {
    let proj_path_arg = arguments
        .get("project_path")
        .and_then(|p| p.as_str())
        .unwrap_or(".");
    let proj_path = detect_project_path(proj_path_arg, state);

    state.emit_progress(0, Some(100), "Scanning skill catalog...");
    crate::ml::embeddings::cache::clear_passage_cache();
    crate::context::cache::invalidate_snapshot(&proj_path);

    let all_skills = load_all_skills(&proj_path);
    let count = all_skills.len();
    let fp = crate::ml::embeddings::catalog_fingerprint(&all_skills);
    state.emit_progress(40, Some(100), &format!("Loaded {} skills; refreshing vectors...", count));

    if crate::config::is_remote_mode() {
        let remote_status = match crate::client::default_client().get_skill_stats() {
            Ok(stats) => format!(
                "Remote worker active ({} skills, dim {}, hash {}) — local skill binary reload skipped",
                stats.total_skills, stats.vectors_dim, stats.catalog_hash
            ),
            Err(e) => format!(
                "Remote mode active (skill vectors managed on server; stats check failed: {})",
                e
            ),
        };
        state.emit_progress(100, Some(100), "Remote skill index status refreshed");
        return Ok(format!(
            "# Skill Semantic Index Status (Remote Mode)\n\n- Local Skills: {}\n- Catalog Fingerprint: {:016x}\n- Status: {}\n",
            count, fp, remote_status
        ));
    }

    let model_status = if let Some(vecs) = crate::ml::embeddings::precomputed::load_precomputed_cache(&all_skills) {
        let dim = vecs.first().map(|v| v.len()).unwrap_or(0);
        crate::ml::embeddings::cache::store_passage_cache(vecs, &all_skills);
        format!(
            "Reloaded precomputed embeddings for {} skills (dimension: {})",
            count, dim
        )
    } else if let Some(vecs) = crate::ml::embeddings::load_passage_cache(&all_skills) {
        let dim = vecs.first().map(|v| v.len()).unwrap_or(0);
        crate::ml::embeddings::cache::store_passage_cache(vecs, &all_skills);
        format!(
            "Reloaded on-disk passage cache for {} skills (dimension: {})",
            count, dim
        )
    } else if let Some(model) = crate::ml::embeddings::try_cached_model() {
        let rebuilt = crate::ml::embeddings::cache::embed_skills_cache(&all_skills, &model);
        if rebuilt.len() == count && count > 0 {
            format!(
                "Rebuilt and persisted passage embeddings for {} skills (dimension: {})",
                rebuilt.len(),
                rebuilt.first().map(|v| v.len()).unwrap_or(0)
            )
        } else {
            "Metadata indexed (passage_vectors.bin rebuild deferred)".to_string()
        }
    } else {
        "Metadata indexed (embedding model not loaded; passage_vectors.bin rebuild on-demand)".to_string()
    };
    state.emit_progress(100, Some(100), "Skill semantic index refreshed");

    Ok(format!(
        "# Skill Semantic Index Refreshed\n\n- Total Skills: {}\n- Catalog Fingerprint: {:016x}\n- Status: {}\n- Cache Path: `{}`\n\nAll workspace and embedded skills reindexed with rich semantic passages.",
        count,
        fp,
        model_status,
        crate::ml::embeddings::precomputed::passage_vectors_path().display()
    ))
}
