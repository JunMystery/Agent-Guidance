use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use crate::mcp::state::ServerState;

const MAX_CO_CHANGE_SESSIONS: usize = 64;

struct BoundedCoChangeMap {
    map: HashMap<String, HashSet<(String, String)>>,
    order: VecDeque<String>,
}

impl BoundedCoChangeMap {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn get_or_insert(&mut self, key: &str) -> &mut HashSet<(String, String)> {
        if self.map.contains_key(key) {
            if let Some(pos) = self.order.iter().position(|k| k == key) {
                self.order.remove(pos);
            }
            self.order.push_back(key.to_string());
        } else {
            while self.map.len() >= MAX_CO_CHANGE_SESSIONS {
                if let Some(oldest) = self.order.pop_front() {
                    self.map.remove(&oldest);
                } else {
                    break;
                }
            }
            self.order.push_back(key.to_string());
            self.map.insert(key.to_string(), HashSet::new());
        }
        self.map.entry(key.to_string()).or_default()
    }

    fn retain<F: FnMut(&String, &mut HashSet<(String, String)>) -> bool>(&mut self, mut f: F) {
        self.map.retain(|k, v| f(k, v));
        self.order.retain(|k| self.map.contains_key(k));
    }

    fn remove(&mut self, key: &str) {
        self.map.remove(key);
        self.order.retain(|k| k != key);
    }
}

static RECORDED_CO_CHANGES: OnceLock<Mutex<BoundedCoChangeMap>> = OnceLock::new();

fn co_change_session_key(proj_path: &Path, session_id: &str) -> String {
    let canon = proj_path
        .canonicalize()
        .unwrap_or_else(|_| proj_path.to_path_buf());
    format!("{}::{}", canon.to_string_lossy(), session_id)
}

pub(crate) fn handle_save(state: &ServerState, proj_path: &Path) -> String {
    // Milestone v1.9.0: Evolutionary Coupling Graph - record pairwise co-changes once per session
    if state.modified_files.len() >= 2
        && let Ok(db) = crate::context::db::CodeGraphDb::open_for_project(proj_path) {
            let mut unique_files: Vec<String> = state
                .modified_files
                .iter()
                .map(|f| crate::context::co_change::recorder::clean_path(f))
                .filter(|f| !f.is_empty())
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            unique_files.sort();

            let key = co_change_session_key(proj_path, &state.session_id);
            let map = RECORDED_CO_CHANGES.get_or_init(|| Mutex::new(BoundedCoChangeMap::new()));
            let mut guard = map.lock().unwrap_or_else(|p| p.into_inner());
            let seen_pairs = guard.get_or_insert(&key);

            for i in 0..unique_files.len() {
                for j in (i + 1)..unique_files.len() {
                    if let Some(pair) = crate::context::co_change::recorder::normalize_file_pair(
                        &unique_files[i],
                        &unique_files[j],
                    )
                        && !seen_pairs.contains(&pair)
                            && crate::context::co_change::recorder::record_co_change(
                                &db.conn,
                                &pair.0,
                                &pair.1,
                            )
                            .unwrap_or(false)
                        {
                            seen_pairs.insert(pair);
                        }
                }
            }
        }

    match state.save_to_dir(proj_path) {
        Ok(_) => format!(
            "# Session Continuity\n\nSession state saved successfully to `.agent-context/sessions/{}.json`.",
            state.session_id
        ),
        Err(e) => format!("Failed to save session: {}", e),
    }
}

pub(crate) fn apply_zero_trust_reset(state: &mut ServerState, reset_session_scope: bool) {
    state.priority_gate_passed = false;
    state.plan_approved = false;
    state.edit_authorized = false;
    state.verification_passed = false;
    state.verification_command = None;
    state.expected_output_keyword = None;
    state.fix_attempts = 0;
    state.clear_failure_tracking();
    state.clear_fast_path();
    state.clear_deferred_authorized_paths();
    state.delegated_from_parent = None;
    state.inspected_files.clear();
    state.pending_skill_proposals.clear();
    if reset_session_scope {
        state.active_architecture_pattern = None;
    }
}

pub(crate) fn sanitize_loaded_session_workspace(loaded: &mut ServerState, active_roots: &[String]) {
    if !active_roots.is_empty() {
        loaded.workspace_roots = active_roots.to_vec();
        if let Some(ref proj) = loaded.project_path
            && !loaded.is_path_inside_workspace(Path::new(proj))
        {
            loaded.project_path = active_roots.first().cloned();
        }
        if let Some(ref plan_path) = loaded.plan_artifact_path {
            let roots: Vec<&Path> = active_roots.iter().map(Path::new).collect();
            if !super::gate_plan_parser::is_allowed_plan_artifact_path(&roots, Path::new(plan_path)) {
                loaded.plan_artifact_path = None;
                loaded.plan_checklist.clear();
                loaded.followup_checklist.clear();
                loaded.plan_checklist_hash = None;
            }
        }
    } else if let Some(ref plan_path) = loaded.plan_artifact_path
        && (plan_path.contains('\0')
            || plan_path.replace('\\', "/").split('/').any(|seg| seg == ".."))
    {
        loaded.plan_artifact_path = None;
        loaded.plan_checklist.clear();
        loaded.followup_checklist.clear();
        loaded.plan_checklist_hash = None;
    }
}

fn build_load_resume_summary(
    state: &ServerState,
    proj_path: &Path,
    sync_err: Option<&str>,
) -> String {
    let pending = state.pending_checklist_items();
    let has_plan = state.plan_artifact_path.is_some();
    if !has_plan
        && pending.is_empty()
        && state.modified_files.is_empty()
        && state.authorized_files.is_empty()
    {
        return String::new();
    }

    let mut target_files: Vec<String> = Vec::new();
    let mut push_unique = |p: &str| {
        let clean = p.trim().replace('\\', "/");
        if !clean.is_empty() && !target_files.contains(&clean) {
            target_files.push(clean);
        }
    };
    if let Some(ref plan_str) = state.plan_artifact_path {
        let raw_path = Path::new(plan_str);
        let resolved = if raw_path.is_absolute() {
            raw_path.to_path_buf()
        } else {
            proj_path.join(raw_path)
        };
        let allowed_roots: Vec<&Path> = if !state.workspace_roots.is_empty() {
            state.workspace_roots.iter().map(Path::new).collect()
        } else {
            vec![proj_path]
        };
        if super::gate_plan_parser::is_allowed_plan_artifact_path(&allowed_roots, &resolved)
            && let Ok(content) = std::fs::read_to_string(&resolved)
        {
            let analysis = super::gate_plan_checklist::analyze_plan_content(&content, proj_path);
            for tp in &analysis.target_paths {
                push_unique(tp);
            }
        }
    }
    for f in state.modified_files.iter().chain(state.authorized_files.iter()) {
        push_unique(f);
    }

    let mut lines = vec!["\n\n## Resume Summary".to_string()];
    if let Some(ref plan_str) = state.plan_artifact_path {
        lines.push(format!("- Plan Artifact: `{}`", plan_str));
    }
    if let Some(ref hash) = state.plan_checklist_hash
        && !hash.is_empty()
    {
        lines.push(format!(
            "- Checklist Lock: `{}`",
            super::gate_plan_parser::short_lock_hash(hash)
        ));
    }
    if has_plan || !pending.is_empty() {
        if pending.is_empty() {
            lines.push("- Pending Items (0): All tracked checklist items completed.".to_string());
        } else {
            lines.push(format!("- Pending Items ({}):", pending.len()));
            for item in pending.iter().take(8) {
                lines.push(format!("  - [ ] {}", item));
            }
            if pending.len() > 8 {
                lines.push(format!("  - (+{} more)", pending.len() - 8));
            }
        }
    }
    if !target_files.is_empty() {
        let shown: Vec<String> = target_files
            .iter()
            .take(10)
            .map(|f| format!("`{}`", f))
            .collect();
        let tail = if target_files.len() > 10 {
            format!(" (+{} more)", target_files.len() - 10)
        } else {
            String::new()
        };
        lines.push(format!("- Target Files: {}{}", shown.join(", "), tail));
    }
    if let Some(err) = sync_err {
        lines.push(format!("- Sync Warning: {}", err));
    }
    if let Some(ref plan_str) = state.plan_artifact_path {
        let escaped_plan = plan_str.replace('\\', "/");
        lines.push(format!(
            "- Quick Resume: After `task_pipeline`, call `workflow_gate(action=\"approve_plan\", user_confirmed=true, artifact_path=\"{}\")` to re-approve in 1 turn.",
            escaped_plan
        ));
    }
    lines.join("\n")
}

pub(crate) fn handle_load(state: &mut ServerState, proj_path: &Path) -> String {
    let result = if !state.session_id.is_empty() {
        ServerState::load_session_by_id(proj_path, &state.session_id)
    } else {
        ServerState::load_from_dir(proj_path)
    };

    match result {
        Ok(mut loaded) => {
            let prev_cancel = state.cancellation.clone();
            let prev_roots = state.workspace_roots.clone();
            let prev_progress_token = state.progress_token.clone();
            let prev_progress_tx = state.progress_tx.clone();
            sanitize_loaded_session_workspace(&mut loaded, &prev_roots);
            loaded.cancellation = prev_cancel;
            loaded.progress_token = prev_progress_token;
            loaded.progress_tx = prev_progress_tx;
            *state = loaded;
            apply_zero_trust_reset(state, true);
            let sync_err = super::gate_plan_checklist::verify_and_sync_plan_from_disk(state, proj_path).err();
            let resume_summary = build_load_resume_summary(state, proj_path, sync_err.as_deref());
            format!(
                "# Session Continuity\n\nLoaded state for session '{}'. Permission flags reset (plan_approved=false). Total Calls: {}{}",
                state.session_id, state.tool_calls, resume_summary
            )
        }
        Err(e) => format!("Failed to load session: {}", e),
    }
}

pub(crate) fn handle_clear(
    arguments: &Value,
    state: &mut ServerState,
    proj_path: &Path,
) -> String {
    let clear_all = arguments
        .get("all")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let sessions_dir = proj_path.join(".agent-context").join("sessions");
    let legacy_file = proj_path.join(".agent-context").join("session.json");

    if clear_all {
        if sessions_dir.exists() {
            let _ = std::fs::remove_dir_all(&sessions_dir);
        }
        if legacy_file.exists() {
            let _ = std::fs::remove_file(&legacy_file);
        }
        let _ = crate::mcp::snapshots::clear_all_snapshots(proj_path);
        if let Some(map) = RECORDED_CO_CHANGES.get() {
            let prefix = format!(
                "{}::",
                proj_path
                    .canonicalize()
                    .unwrap_or_else(|_| proj_path.to_path_buf())
                    .to_string_lossy()
            );
            if let Ok(mut guard) = map.lock() {
                guard.retain(|k, _| !k.starts_with(&prefix));
            }
        }
    } else {
        if ServerState::is_valid_session_id(&state.session_id) {
            let active_session_file = sessions_dir.join(format!("{}.json", state.session_id));
            if active_session_file.exists() {
                let _ = std::fs::remove_file(&active_session_file);
            }
            let clean_snap = state.session_id.replace(['/', '\\', ':', '.'], "_");
            let active_snap_dir = proj_path
                .join(".agent-context")
                .join("snapshots")
                .join(clean_snap);
            if active_snap_dir.exists() {
                let _ = std::fs::remove_dir_all(&active_snap_dir);
            }
        }
        if legacy_file.exists() {
            let legacy_matches_active = std::fs::read_to_string(&legacy_file)
                .ok()
                .and_then(|c| serde_json::from_str::<ServerState>(&c).ok())
                .map(|s| s.session_id == state.session_id)
                .unwrap_or(false);
            let no_remaining_sessions = !sessions_dir.exists()
                || std::fs::read_dir(&sessions_dir)
                    .map(|mut d| {
                        !d.any(|e| {
                            e.ok()
                                .and_then(|ent| {
                                    ent.path()
                                        .extension()
                                        .and_then(|ext| ext.to_str())
                                        .map(|ext| ext == "json")
                                })
                                .unwrap_or(false)
                        })
                    })
                    .unwrap_or(true);
            if legacy_matches_active || no_remaining_sessions {
                let _ = std::fs::remove_file(&legacy_file);
            }
        }
        if let Some(map) = RECORDED_CO_CHANGES.get() {
            let key = co_change_session_key(proj_path, &state.session_id);
            if let Ok(mut guard) = map.lock() {
                guard.remove(&key);
            }
        }
    }

    if clear_all {
        crate::mcp::state::locks::release_project_leases(proj_path);
    } else {
        crate::mcp::state::locks::release_session_leases(&state.session_id);
    }
    let prev_cancel = state.cancellation.clone();
    let prev_roots = state.workspace_roots.clone();
    let prev_client = state.agent_client_name.clone();
    let prev_progress_token = state.progress_token.clone();
    let prev_progress_tx = state.progress_tx.clone();
    let mut fresh = ServerState::with_client_name(prev_client);
    fresh.workspace_roots = prev_roots;
    fresh.cancellation = prev_cancel;
    fresh.progress_token = prev_progress_token;
    fresh.progress_tx = prev_progress_tx;
    *state = fresh;

    if clear_all {
        "# Session Continuity: [clear]\n\nAll saved sessions and rollback snapshots cleared successfully. Active session state reset.".to_string()
    } else {
        "# Session Continuity: [clear]\n\nActive session state and rollback snapshots cleared successfully.".to_string()
    }
}

pub(crate) fn handle_list(state: &ServerState, proj_path: &Path) -> String {
    let sessions = ServerState::list_sessions(proj_path);
    if sessions.is_empty() {
        "# Active & Archived Sessions\n\nNo session snapshots found in `.agent-context/sessions/`.".to_string()
    } else {
        let mut table = String::from("# Active & Archived Sessions\n\n| Session ID | Client / IDE | Workflow Stage | Architecture | Modified Files |\n| :--- | :--- | :--- | :--- | :---: |\n");
        for s in &sessions {
            let is_current = s.session_id == state.session_id;
            let id_str = if is_current {
                format!("`{}` **(Current)**", s.session_id)
            } else {
                format!("`{}`", s.session_id)
            };
            let client_str = s.agent_client_name.as_deref().unwrap_or("Default");
            let arch_str = s.active_architecture_pattern.as_deref().unwrap_or("Auto");
            let mod_count = format!("{} files", s.modified_files.len());
            table.push_str(&format!(
                "| {} | {} | `{}` | {} | {} |\n",
                id_str, client_str, s.workflow_stage, arch_str, mod_count
            ));
        }
        table.push_str("\n**To switch**: Run `session_continuity(operation=\"switch\", session_id=\"<session_id>\")`");
        table
    }
}

pub(crate) fn handle_switch(
    arguments: &Value,
    state: &mut ServerState,
    proj_path: &Path,
) -> String {
    let target_id = arguments
        .get("session_id")
        .or_else(|| arguments.get("conversation_id"))
        .or_else(|| arguments.get("chat_id"))
        .or_else(|| arguments.get("id"))
        .and_then(|s| s.as_str())
        .unwrap_or("");

    if target_id.trim().is_empty() {
        "# Session Continuity: [switch]\n\nError: `session_id` parameter is required for switch operation. Call `session_continuity(operation=\"list\")` to view available sessions.".to_string()
    } else {
        match ServerState::load_session_by_id(proj_path, target_id.trim()) {
            Ok(mut loaded) => {
                apply_zero_trust_reset(&mut loaded, false);
                let prev_id = state.session_id.clone();
                let prev_cancel = state.cancellation.clone();
                let prev_roots = state.workspace_roots.clone();
                let prev_progress_token = state.progress_token.clone();
                let prev_progress_tx = state.progress_tx.clone();
                sanitize_loaded_session_workspace(&mut loaded, &prev_roots);
                loaded.cancellation = prev_cancel;
                loaded.progress_token = prev_progress_token;
                loaded.progress_tx = prev_progress_tx;
                *state = loaded;

                format!(
                    "# Session Continuity: [switch]\n\nSuccessfully switched active session from `{}` to `{}`.\n\n- Active Workflow Stage: `{}`\n- Client / IDE: `{}`\n- Architecture Pattern: `{}`\n- Modified Files: {}\n- Zero-Trust Security: `plan_approved=false`, `edit_authorized=false` (Call `task_pipeline` or `workflow_gate` to proceed).",
                    prev_id,
                    state.session_id,
                    state.workflow_stage,
                    state.agent_client_name.as_deref().unwrap_or("Default"),
                    state.active_architecture_pattern.as_deref().unwrap_or("Auto"),
                    state.modified_files.len()
                )
            }
            Err(err) => format!("# Session Continuity: [switch]\n\nFailed to switch session: {}", err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    #[test]
    fn test_clear_removes_legacy_session_and_preserves_runtime_context() {
        let temp_dir = std::env::temp_dir().join(format!(
            "ag_clear_legacy_{}_{}",
            std::process::id(),
            TEST_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).unwrap();

        let flag = Arc::new(AtomicBool::new(false));
        let mut state = ServerState::with_client_name(Some("antigravity".to_string()));
        state.workspace_roots = vec![temp_dir.to_string_lossy().to_string()];
        state.set_cancellation(flag.clone());
        state.tool_calls = 42;
        state.record_inspected_file("src/payments/base_gateway.py");
        state.save_to_dir(&temp_dir).unwrap();

        let legacy_file = temp_dir.join(".agent-context").join("session.json");
        assert!(legacy_file.exists());

        // Switching/loading a saved session must clear inspected_files (Zero-Trust reset)
        let mut switcher = ServerState::new();
        let saved_id = state.session_id.clone();
        handle_switch(&serde_json::json!({ "session_id": saved_id }), &mut switcher, &temp_dir);
        assert!(switcher.inspected_files.is_empty(), "inspected_files must be cleared on switch");

        handle_clear(&serde_json::json!({}), &mut state, &temp_dir);
        assert!(!legacy_file.exists(), "Legacy session.json must be deleted on clear");
        assert_eq!(state.workspace_roots, vec![temp_dir.to_string_lossy().to_string()]);
        assert!(state.cancellation.is_some());

        // Subsequent load must not resurrect the cleared session
        handle_load(&mut state, &temp_dir);
        assert_eq!(state.tool_calls, 0);
        assert!(state.cancellation.is_some());

        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
