//! In-memory multi-agent session registry keyed by `(session_id, canonical_project_key)`.
//!
//! Prevents interleaved requests from distinct `conversation_id`s or `project_path`s on the
//! singleton daemon from clobbering each other's workflow stage, approvals, or file leases.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use tokio::sync::RwLock;

use super::ServerState;
use super::locks::release_session_leases;
use super::workspace::canonicalize_or_normalize;

pub const MAX_LIVE_SESSIONS: usize = 128;

pub type SessionKey = (String, String);

struct SessionEntry {
    state: Arc<RwLock<ServerState>>,
    last_used: Instant,
    active_conns: HashSet<u64>,
}

pub struct SessionRegistry {
    entries: Mutex<HashMap<SessionKey, SessionEntry>>,
}

static GLOBAL_REGISTRY: OnceLock<SessionRegistry> = OnceLock::new();

pub fn normalize_project_key(path: Option<&str>) -> String {
    let Some(raw) = path.map(str::trim).filter(|s| !s.is_empty() && *s != ".") else {
        return String::new();
    };
    let canon = canonicalize_or_normalize(Path::new(raw));
    let s = canon.to_string_lossy().into_owned();
    if cfg!(windows) { s.to_lowercase() } else { s }
}

fn is_non_trivial(state: &ServerState) -> bool {
    state.tool_calls > 0
        || !state.modified_files.is_empty()
        || !state.recent_tasks.is_empty()
        || state.plan_approved
        || state.edit_authorized
        || state.workflow_stage != "Context"
        || state.active_task.is_some()
}

fn persist_state_if_needed(state: &ServerState) {
    if !is_non_trivial(state) || !ServerState::is_valid_session_id(&state.session_id) {
        return;
    }
    if let Some(ref proj_str) = state.project_path {
        let proj = Path::new(proj_str);
        if proj.is_dir() {
            let _ = state.save_to_dir(proj);
        }
    }
}

fn load_cold_session(
    session_id: &str,
    proj_hint: Option<&str>,
    seed_roots: &[String],
    seed_client: Option<&str>,
) -> ServerState {
    let mut state = ServerState::with_client_name(seed_client.map(str::to_string));
    state.session_id = session_id.to_string();
    state.workspace_roots = seed_roots.to_vec();

    let clean_proj = proj_hint.map(str::trim).filter(|s| !s.is_empty() && *s != ".");
    if let Some(root_str) = clean_proj {
        let root_path = Path::new(root_str);
        let inside_roots = seed_roots.is_empty() || state.is_path_inside_workspace(root_path);
        if inside_roots && root_path.is_dir() {
            if let Ok(mut loaded) = ServerState::load_session_by_id(root_path, session_id) {
                crate::mcp::tools::continuity_sessions::sanitize_loaded_session_workspace(
                    &mut loaded,
                    seed_roots,
                );
                crate::mcp::tools::continuity_sessions::apply_zero_trust_reset(&mut loaded, false);
                if loaded.agent_client_name.is_none() {
                    loaded.agent_client_name = seed_client.map(str::to_string);
                }
                loaded.session_id = session_id.to_string();
                return loaded;
            }
            state.project_path = Some(root_str.to_string());
        }
    }
    state
}

impl Default for SessionRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionRegistry {
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }

    pub fn global() -> &'static Self {
        GLOBAL_REGISTRY.get_or_init(Self::new)
    }

    /// Resolves (or lazily creates) the live session state for `(session_id, project_path)`
    /// without resetting permissions or releasing sibling leases.
    pub fn get_or_create(
        &self,
        conn_id: u64,
        session_id: &str,
        proj_hint: Option<&str>,
        seed_roots: &[String],
        seed_client: Option<&str>,
    ) -> (SessionKey, Arc<RwLock<ServerState>>) {
        let proj_key = normalize_project_key(proj_hint);
        let mut evicted: Option<(String, Arc<RwLock<ServerState>>)> = None;

        let result = {
            let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();

            // When project_path is omitted, reuse the most recently used live entry for this session.
            if proj_key.is_empty()
                && let Some((existing_key, entry)) = guard
                    .iter_mut()
                    .filter(|((sid, _), _)| sid == session_id)
                    .max_by_key(|(_, e)| e.last_used)
            {
                entry.last_used = now;
                entry.active_conns.insert(conn_id);
                return (existing_key.clone(), Arc::clone(&entry.state));
            }

            let key = (session_id.to_string(), proj_key.clone());
            if let Some(entry) = guard.get_mut(&key) {
                entry.last_used = now;
                entry.active_conns.insert(conn_id);
                return (key, Arc::clone(&entry.state));
            }

            if guard.len() >= MAX_LIVE_SESSIONS {
                evicted = Self::evict_oldest_unlocked(&mut guard);
            }

            let state = Arc::new(RwLock::new(load_cold_session(
                session_id,
                proj_hint,
                seed_roots,
                seed_client,
            )));
            let mut active_conns = HashSet::new();
            active_conns.insert(conn_id);
            guard.insert(
                key.clone(),
                SessionEntry {
                    state: Arc::clone(&state),
                    last_used: now,
                    active_conns,
                },
            );
            (key, state)
        };

        if let Some((evicted_sid, evicted_state)) = evicted {
            if let Ok(st) = evicted_state.try_read() {
                persist_state_if_needed(&st);
            }
            if !self.has_live_session_id(&evicted_sid) {
                release_session_leases(&evicted_sid);
            }
        }
        result
    }

    fn evict_oldest_unlocked(
        guard: &mut HashMap<SessionKey, SessionEntry>,
    ) -> Option<(String, Arc<RwLock<ServerState>>)> {
        let victim_key = guard
            .iter()
            .filter(|(_, entry)| entry.state.try_write().is_ok())
            .min_by_key(|(_, entry)| entry.last_used)
            .map(|(k, _)| k.clone())?;
        let removed = guard.remove(&victim_key)?;
        Some((victim_key.0, removed.state))
    }

    fn has_live_session_id(&self, session_id: &str) -> bool {
        let guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        guard.keys().any(|(sid, _)| sid == session_id)
    }

    /// Looks up a live parent session matching `(parent_id, canonical_proj_key)` for plan delegation.
    /// Returns `(plan_approved, is_fast_path, active_architecture_pattern)` when found.
    pub fn find_live_parent(
        &self,
        parent_id: &str,
        proj_path: &Path,
    ) -> Option<(bool, bool, Option<String>)> {
        let target_key = normalize_project_key(Some(&proj_path.to_string_lossy()));
        let state_arc = {
            let guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            let entry = guard
                .get(&(parent_id.to_string(), target_key.clone()))
                .or_else(|| {
                    guard
                        .iter()
                        .filter(|((sid, _), _)| sid == parent_id)
                        .max_by_key(|(_, e)| e.last_used)
                        .map(|(_, e)| e)
                })?;
            Arc::clone(&entry.state)
        };
        let guard = state_arc.try_read().ok()?;
        let parent_proj = normalize_project_key(guard.project_path.as_deref());
        if parent_proj != target_key {
            return None;
        }
        Some((
            guard.plan_approved,
            guard.is_fast_path,
            guard.active_architecture_pattern.clone(),
        ))
    }

    /// Returns the unique unlocked `session_id` attached to `conn_id` (optionally scoped to `proj_hint`).
    /// Returns `None` when zero or multiple distinct unlocked sessions match so multiplexed pipes stay isolated.
    pub fn resolve_unique_connection_session(
        &self,
        conn_id: u64,
        proj_hint: Option<&str>,
    ) -> Option<String> {
        let proj_key = normalize_project_key(proj_hint);
        let guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let mut matched: Option<String> = None;

        for ((sid, key_proj), entry) in guard.iter() {
            if !entry.active_conns.contains(&conn_id) {
                continue;
            }
            let Ok(st) = entry.state.try_read() else {
                continue;
            };
            if !st.priority_gate_passed {
                continue;
            }
            if !proj_key.is_empty() {
                let effective_proj = if !key_proj.is_empty() {
                    key_proj.clone()
                } else {
                    normalize_project_key(st.project_path.as_deref())
                };
                if effective_proj != proj_key {
                    continue;
                }
            }
            match matched.as_deref() {
                None => matched = Some(sid.clone()),
                Some(existing) if existing == sid => {}
                Some(_) => return None,
            }
        }
        matched
    }

    /// Persists touched sessions and releases leases for sessions with zero remaining active connections.
    pub fn finalize_connection(&self, conn_id: u64, touched_keys: &HashSet<SessionKey>) {
        let mut to_persist: Vec<Arc<RwLock<ServerState>>> = Vec::new();
        let mut candidate_sids: HashSet<String> = HashSet::new();

        {
            let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            for key in touched_keys {
                if let Some(entry) = guard.get_mut(key) {
                    entry.active_conns.remove(&conn_id);
                    to_persist.push(Arc::clone(&entry.state));
                    if entry.active_conns.is_empty() {
                        candidate_sids.insert(key.0.clone());
                    }
                }
            }
            for sid in candidate_sids {
                let still_active = guard
                    .iter()
                    .any(|((s, _), e)| s == &sid && !e.active_conns.is_empty());
                if !still_active {
                    release_session_leases(&sid);
                }
            }
        }

        for state_arc in to_persist {
            if let Ok(st) = state_arc.try_read() {
                persist_state_if_needed(&st);
            }
        }
    }

    #[cfg(test)]
    pub fn live_count(&self) -> usize {
        self.entries.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    #[test]
    fn test_session_registry_isolation_eviction_and_finalize() {
        let reg = SessionRegistry::new();
        let root_a = std::env::temp_dir().join(format!("ag_reg_a_{}_{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
        let root_b = std::env::temp_dir().join(format!("ag_reg_b_{}_{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::create_dir_all(&root_a);
        let _ = std::fs::create_dir_all(&root_b);

        let (k_a, s_a) = reg.get_or_create(1, "worker-a", root_a.to_str(), &[], Some("test"));
        let (k_b, s_b) = reg.get_or_create(2, "worker-b", root_b.to_str(), &[], Some("test"));
        assert_ne!(k_a, k_b);
        assert_eq!(reg.live_count(), 2);

        {
            let mut g_a = s_a.blocking_write();
            g_a.plan_approved = true;
            g_a.workflow_stage = "Build".to_string();
            g_a.project_path = Some(root_a.to_string_lossy().to_string());
        }
        assert!(reg.find_live_parent("worker-a", &root_a).is_some_and(|(ok, fp, _)| ok && !fp));
        assert!(reg.find_live_parent("worker-a", &root_b).is_none());

        // Same session ID on a different project stays isolated.
        let (k_a2, s_a2) = reg.get_or_create(1, "worker-a", root_b.to_str(), &[], Some("test"));
        assert_ne!(k_a, k_a2);
        assert!(!s_a2.blocking_read().plan_approved);
        assert!(s_b.blocking_read().workflow_stage == "Context");

        // Eviction caps live entries at MAX_LIVE_SESSIONS.
        for i in 0..(MAX_LIVE_SESSIONS + 4) {
            let sid = format!("evict-{}", i);
            let _ = reg.get_or_create(99, &sid, root_a.to_str(), &[], Some("test"));
        }
        assert_eq!(reg.live_count(), MAX_LIVE_SESSIONS);

        let mut touched = HashSet::new();
        touched.insert(k_a);
        reg.finalize_connection(1, &touched);

        let _ = std::fs::remove_dir_all(&root_a);
        let _ = std::fs::remove_dir_all(&root_b);
    }

    #[test]
    fn test_multi_agent_parallel_sessions_conflict_and_delegation() {
        let root_a = std::env::temp_dir().join(format!("ag_ma_a_{}_{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
        let root_b = std::env::temp_dir().join(format!("ag_ma_b_{}_{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&root_a);
        let _ = std::fs::remove_dir_all(&root_b);
        std::fs::create_dir_all(root_a.join("src")).unwrap();
        std::fs::create_dir_all(root_b.join("src")).unwrap();
        for i in 1..=5 {
            let dir = if i <= 3 { &root_a } else { &root_b };
            std::fs::write(dir.join(format!("src/file_{i}.rs")), format!("pub fn f{i}() -> i32 {{ {i} }}\n")).unwrap();
        }

        let reg = SessionRegistry::global();
        let parent_id = format!("ma-parent-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed));
        let (pk, parent_arc) = reg.get_or_create(100, &parent_id, root_a.to_str(), &[], Some("test"));
        {
            let mut p = parent_arc.blocking_write();
            p.update_project_path(&root_a);
            p.priority_gate_pass();
            p.plan_approved = true;
            p.is_fast_path = false;
            p.workflow_stage = "Build".to_string();
            p.active_architecture_pattern = Some("Flat_Library".to_string());
        }

        let mut handles = Vec::new();
        for i in 1..=5 {
            let dir = if i <= 3 { root_a.clone() } else { root_b.clone() };
            let sid = format!("ma-worker-{}-{}-{i}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed));
            let pid = parent_id.clone();
            handles.push(std::thread::spawn(move || {
                let reg = SessionRegistry::global();
                let (k, st_arc) = reg.get_or_create(100 + i as u64, &sid, dir.to_str(), &[], Some("test"));
                let mut st = st_arc.blocking_write();
                let init_args = if i <= 3 {
                    serde_json::json!({
                        "task": format!("Update file {i}"),
                        "project_path": dir.to_str().unwrap(),
                        "phase": "build",
                        "parent_conversation_id": pid
                    })
                } else {
                    serde_json::json!({
                        "task": format!("Fix typo in file {i}"),
                        "project_path": dir.to_str().unwrap(),
                        "phase": "build",
                        "is_minor": true
                    })
                };
                let init = crate::mcp::router::handle_request(
                    "tools/call",
                    Some(serde_json::json!({ "name": "task_pipeline", "arguments": init_args })),
                    &mut st,
                )
                .unwrap();
                let init_txt = init["content"][0]["text"].as_str().unwrap();
                assert!(!init_txt.contains("BLOCKED"), "worker {i} init blocked: {init_txt}");

                let auth = crate::mcp::router::handle_request(
                    "tools/call",
                    Some(serde_json::json!({
                        "name": "workflow_gate",
                        "arguments": {
                            "action": "authorize_edit",
                            "project_path": dir.to_str().unwrap(),
                            "relative_paths": [format!("src/file_{i}.rs")],
                            "risk_level": "LOW",
                            "justification": "parallel isolated edit"
                        }
                    })),
                    &mut st,
                )
                .unwrap();
                let auth_txt = auth["content"][0]["text"].as_str().unwrap();
                assert!(
                    !auth_txt.contains("CONCURRENT_EDIT_CONFLICT") && !auth_txt.contains("PRIORITY_REQUIRED"),
                    "worker {i} auth failed: {auth_txt}"
                );
                drop(st);
                let mut touched = HashSet::new();
                touched.insert(k);
                reg.finalize_connection(100 + i as u64, &touched);
            }));
        }
        for h in handles {
            h.join().unwrap();
        }

        // Cross-project delegation must return PARENT_PLAN_NOT_APPROVED.
        let child_bad_sid = format!("ma-bad-child-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed));
        let (bk, bad_arc) = reg.get_or_create(200, &child_bad_sid, root_b.to_str(), &[], Some("test"));
        {
            let mut st = bad_arc.blocking_write();
            let bad_resp = crate::mcp::router::handle_request(
                "tools/call",
                Some(serde_json::json!({
                    "name": "task_pipeline",
                    "arguments": {
                        "task": "Cross-project attempt",
                        "project_path": root_b.to_str().unwrap(),
                        "phase": "build",
                        "parent_conversation_id": parent_id
                    }
                })),
                &mut st,
            )
            .unwrap();
            assert!(bad_resp["content"][0]["text"].as_str().unwrap().contains("PARENT_PLAN_NOT_APPROVED"));
        }

        // Two live sessions targeting the exact same file must return CONCURRENT_EDIT_CONFLICT.
        let c1_sid = format!("ma-c1-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed));
        let c2_sid = format!("ma-c2-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed));
        let (k1, s1) = reg.get_or_create(301, &c1_sid, root_a.to_str(), &[], Some("test"));
        let (k2, s2) = reg.get_or_create(302, &c2_sid, root_a.to_str(), &[], Some("test"));
        for (idx, st_arc) in [(1, &s1), (2, &s2)] {
            let mut st = st_arc.blocking_write();
            let _ = crate::mcp::router::handle_request(
                "tools/call",
                Some(serde_json::json!({
                    "name": "task_pipeline",
                    "arguments": { "task": "Edit shared file", "project_path": root_a.to_str().unwrap(), "phase": "build", "parent_conversation_id": parent_id }
                })),
                &mut st,
            )
            .unwrap();
            let r = crate::mcp::router::handle_request(
                "tools/call",
                Some(serde_json::json!({
                    "name": "workflow_gate",
                    "arguments": { "action": "authorize_edit", "project_path": root_a.to_str().unwrap(), "relative_path": "src/file_1.rs", "risk_level": "LOW", "justification": "shared write" }
                })),
                &mut st,
            )
            .unwrap();
            let txt = r["content"][0]["text"].as_str().unwrap();
            if idx == 1 {
                assert!(!txt.contains("CONCURRENT_EDIT_CONFLICT"), "first writer conflicted: {txt}");
            } else {
                assert!(txt.contains("CONCURRENT_EDIT_CONFLICT"), "second writer did not conflict: {txt}");
            }
        }

        // Invalid conversation_id rejected with -32602.
        let mut dummy = ServerState::new();
        let bad_id_err = crate::mcp::router::handle_request(
            "tools/call",
            Some(serde_json::json!({ "name": "task_pipeline", "arguments": { "task": "x", "project_path": root_a.to_str().unwrap(), "phase": "plan", "conversation_id": "../bad" } })),
            &mut dummy,
        )
        .unwrap_err();
        assert_eq!(bad_id_err.0, -32602);

        for (cid, key) in [(100, pk), (200, bk), (301, k1), (302, k2)] {
            let mut t = HashSet::new();
            t.insert(key);
            reg.finalize_connection(cid, &t);
        }
        let _ = std::fs::remove_dir_all(&root_a);
        let _ = std::fs::remove_dir_all(&root_b);
    }

    #[test]
    fn test_approve_plan_auto_lease_hands_off_immediately_to_delegated_children() {
        let root = std::env::temp_dir().join(format!(
            "ag_ma_handoff_{}_{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/a.rs"), "pub fn a() {}\n").unwrap();
        std::fs::write(root.join("src/b.rs"), "pub fn b() {}\n").unwrap();
        std::fs::write(root.join("src/c.rs"), "pub fn c() {}\n").unwrap();
        let plan_path = root.join("implementation_plan.md");
        std::fs::write(
            &plan_path,
            "# Plan\n\n## Critical Challenge / Trade-offs\nSplit files cleanly across children.\n\n## Cross-Feature Impact\nTouches src/a.rs, src/b.rs, src/c.rs only.\n\n## Edge Cases & Failure Modes\nEmpty inputs, lease conflict, rollback safety, caller contract, Windows paths.\n\n## Affected Files\n- `src/a.rs`\n- `src/b.rs`\n- `src/c.rs`\n\n## Checklist\n- [ ] Update src/a.rs\n- [ ] Update src/b.rs\n",
        )
        .unwrap();

        let reg = SessionRegistry::global();
        let parent_id = format!("hp-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed));
        let child1_id = format!("hc1-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed));
        let child2_id = format!("hc2-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed));
        let (pk, p_arc) = reg.get_or_create(400, &parent_id, root.to_str(), &[], Some("test"));
        {
            let mut p = p_arc.blocking_write();
            p.priority_gate_pass();
            p.update_project_path(&root);
            let app = crate::mcp::router::handle_request(
                "tools/call",
                Some(serde_json::json!({
                    "name": "workflow_gate",
                    "arguments": {
                        "action": "approve_plan",
                        "user_confirmed": true,
                        "project_path": root.to_str().unwrap(),
                        "artifact_path": plan_path.to_str().unwrap()
                    }
                })),
                &mut p,
            )
            .unwrap();
            assert!(app["content"][0]["text"].as_str().unwrap().contains("Plan Approved: true"));
            // Explicitly lease src/c.rs from parent -> must still block delegated child.
            let exp = crate::mcp::router::handle_request(
                "tools/call",
                Some(serde_json::json!({
                    "name": "workflow_gate",
                    "arguments": {
                        "action": "authorize_edit",
                        "project_path": root.to_str().unwrap(),
                        "relative_path": "src/c.rs",
                        "risk_level": "LOW",
                        "justification": "Parent owns src/c.rs explicitly"
                    }
                })),
                &mut p,
            )
            .unwrap();
            assert!(exp["content"][0]["text"].as_str().unwrap().contains("PASSED"));
        }

        // Child 1 takes src/a.rs immediately (zero wait) and Child 2 takes src/b.rs immediately.
        let (c1k, c1_arc) = reg.get_or_create(401, &child1_id, root.to_str(), &[], Some("test"));
        let (c2k, c2_arc) = reg.get_or_create(402, &child2_id, root.to_str(), &[], Some("test"));
        for (arc, rel) in [(&c1_arc, "src/a.rs"), (&c2_arc, "src/b.rs")] {
            let mut st = arc.blocking_write();
            let init = crate::mcp::router::handle_request(
                "tools/call",
                Some(serde_json::json!({
                    "name": "task_pipeline",
                    "arguments": {
                        "task": format!("Edit {rel}"),
                        "project_path": root.to_str().unwrap(),
                        "phase": "build",
                        "parent_conversation_id": parent_id
                    }
                })),
                &mut st,
            )
            .unwrap();
            assert!(init["content"][0]["text"].as_str().unwrap().contains("Delegated From Parent"));
            let auth = crate::mcp::router::handle_request(
                "tools/call",
                Some(serde_json::json!({
                    "name": "workflow_gate",
                    "arguments": {
                        "action": "authorize_edit",
                        "project_path": root.to_str().unwrap(),
                        "relative_path": rel,
                        "risk_level": "LOW",
                        "justification": "Delegated child edit"
                    }
                })),
                &mut st,
            )
            .unwrap();
            let txt = auth["content"][0]["text"].as_str().unwrap();
            assert!(txt.contains("PASSED") && !txt.contains("CONCURRENT_EDIT_CONFLICT"), "got: {txt}");
        }

        // Child 2 touching parent's explicit src/c.rs OR Child 1's src/a.rs must conflict.
        {
            let mut st2 = c2_arc.blocking_write();
            for contested in ["src/c.rs", "src/a.rs"] {
                let r = crate::mcp::router::handle_request(
                    "tools/call",
                    Some(serde_json::json!({
                        "name": "workflow_gate",
                        "arguments": {
                            "action": "authorize_edit",
                            "project_path": root.to_str().unwrap(),
                            "relative_path": contested,
                            "risk_level": "LOW",
                            "justification": "Should conflict"
                        }
                    })),
                    &mut st2,
                )
                .unwrap();
                assert!(
                    r["content"][0]["text"].as_str().unwrap().contains("CONCURRENT_EDIT_CONFLICT"),
                    "expected conflict on {contested}"
                );
            }
        }

        for (cid, key) in [(400, pk), (401, c1k), (402, c2k)] {
            let mut t = HashSet::new();
            t.insert(key);
            reg.finalize_connection(cid, &t);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_resolve_unique_connection_session_fallback_and_isolation() {
        let reg = SessionRegistry::new();
        let root_a = std::env::temp_dir().join(format!(
            "ag_uniq_a_{}_{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let root_b = std::env::temp_dir().join(format!(
            "ag_uniq_b_{}_{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::create_dir_all(&root_a);
        let _ = std::fs::create_dir_all(&root_b);
        let a_str = root_a.to_str();
        let b_str = root_b.to_str();

        let (_, s_a) = reg.get_or_create(10, "conv-a", a_str, &[], Some("test"));
        // Locked session must not resolve.
        assert_eq!(reg.resolve_unique_connection_session(10, a_str), None);

        s_a.blocking_write().priority_gate_passed = true;
        // Single unlocked session resolves on matching project and omitted project.
        assert_eq!(
            reg.resolve_unique_connection_session(10, a_str).as_deref(),
            Some("conv-a")
        );
        assert_eq!(
            reg.resolve_unique_connection_session(10, None).as_deref(),
            Some("conv-a")
        );
        // Different connection or different project stays isolated.
        assert_eq!(reg.resolve_unique_connection_session(11, a_str), None);
        assert_eq!(reg.resolve_unique_connection_session(10, b_str), None);

        // Additional locked session on same connection/project does not poison unique match.
        let (_, _s_locked) = reg.get_or_create(10, "conv-locked", a_str, &[], Some("test"));
        assert_eq!(
            reg.resolve_unique_connection_session(10, a_str).as_deref(),
            Some("conv-a")
        );

        // Second unlocked session on same connection/project makes resolution ambiguous -> None.
        let (_, s_b) = reg.get_or_create(10, "conv-b", a_str, &[], Some("test"));
        s_b.blocking_write().priority_gate_passed = true;
        assert_eq!(reg.resolve_unique_connection_session(10, a_str), None);
        assert_eq!(reg.resolve_unique_connection_session(10, None), None);

        let _ = std::fs::remove_dir_all(&root_a);
        let _ = std::fs::remove_dir_all(&root_b);
    }
}
