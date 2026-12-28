use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::info;

use super::ServerState;
use super::types::SESSION_STALE_TIMEOUT_SECS;

impl ServerState {
    pub fn priority_gate_path() -> std::path::PathBuf {
        if cfg!(test) {
            let tid = format!("{:?}", std::thread::current().id()).replace(['(', ')'], "");
            std::env::temp_dir().join(format!("gate_passed_test_{}_{}", std::process::id(), tid))
        } else {
            dirs::home_dir()
                .map(|h| h.join(".agent-guidance").join(".gate_passed"))
                .unwrap_or_else(|| std::path::PathBuf::from(".gate_passed"))
        }
    }

    /// Resets per-task workflow, edit, verification, and lease state without clearing project-level architecture or AST cache.
    pub fn reset_for_new_task(&mut self) {
        self.workflow_stage = "Plan".to_string();
        self.plan_approved = false;
        self.edit_authorized = false;
        self.auth_tip_shown = false;
        self.fix_attempts = 0;
        self.clear_failure_tracking();
        self.verification_command = None;
        self.expected_output_keyword = None;
        self.verification_passed = false;
        self.last_risk_level = None;
        self.modified_files.clear();
        self.authorized_files.clear();
        self.dirty_files.clear();
        self.inspected_files.clear();
        self.clear_deferred_authorized_paths();
        self.clear_fast_path();
        self.clear_plan_tracking();
        self.delegated_from_parent = None;
        self.pending_skill_proposals.clear();
        super::locks::release_session_leases(&self.session_id);
    }

    pub fn reset_for_context_switch(&mut self) {
        self.reset_for_new_task();
        self.workflow_stage = "Context".to_string();
        self.active_phase = None;
        self.active_task = None;
        self.user_intent_summary = None;
        self.recent_tasks.clear();
        self.active_architecture_pattern = None;
        self.ast_cache.clear();
    }

    pub fn priority_gate_pass(&mut self) {
        self.priority_gate_passed = true;
        self.last_session_start = Some(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        );
        let path = Self::priority_gate_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let active_proj = self
            .project_path
            .as_deref()
            .or_else(|| self.workspace_roots.first().map(|s| s.as_str()));
        let sentinel = serde_json::json!({
            "status": "PASSED",
            "timestamp": self.last_session_start,
            "session_id": self.session_id,
            "project_path": active_proj
        });
        let payload = serde_json::to_string(&sentinel).unwrap_or_default();
        let _ = super::persistence::atomic_write_file(&path, payload.as_bytes());
    }

    pub fn priority_gate_check(&mut self) -> Result<(), String> {
        if self.priority_gate_passed {
            if let Some(ts) = self.last_session_start {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                if now > ts && now - ts > SESSION_STALE_TIMEOUT_SECS {
                    let mins = (now - ts) / 60;
                    info!(
                        "Session is stale ({}m since last task_pipeline). Agent should re-call task_pipeline.",
                        mins
                    );
                }
            }
            return Ok(());
        }

        let path = Self::priority_gate_path();
        if path.exists()
            && let Ok(content) = fs::read_to_string(&path)
                && let Ok(sentinel) = serde_json::from_str::<serde_json::Value>(&content)
                    && let Some(ts) = sentinel.get("timestamp").and_then(|t| t.as_u64()) {
                        let now = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs();
                        let fresh = now.saturating_sub(ts) <= SESSION_STALE_TIMEOUT_SECS;
                        let active_proj = self
                            .project_path
                            .as_deref()
                            .or_else(|| self.workspace_roots.first().map(|s| s.as_str()));
                        let sentinel_proj = sentinel
                            .get("project_path")
                            .and_then(|p| p.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty());
                        let sentinel_sess = sentinel
                            .get("session_id")
                            .and_then(|s| s.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty());
                        let same_session = sentinel_sess == Some(self.session_id.as_str());
                        let same_project = match (active_proj, sentinel_proj) {
                            (Some(cur), Some(sent)) => {
                                let can_cur = super::workspace::canonicalize_or_normalize(Path::new(cur));
                                let can_sent = super::workspace::canonicalize_or_normalize(Path::new(sent));
                                can_cur == can_sent
                            }
                            _ => false,
                        };
                        if fresh && same_session && same_project {
                            self.priority_gate_passed = true;
                            self.last_session_start = Some(ts);
                            if self.workflow_stage == "Context" {
                                self.workflow_stage = "Plan".to_string();
                            }
                            return Ok(());
                        }
                        if fresh && same_session && !same_project {
                            return Err(format!(
                                "PRIORITY_REQUIRED: Priority gate sentinel project_path mismatch (sentinel: '{}', active: '{}'). Call task_pipeline for the active project.",
                                sentinel_proj.unwrap_or("<missing>"),
                                active_proj.unwrap_or("<missing>")
                            ));
                        }
                    }

        Err("PRIORITY_REQUIRED: Priority gate locked. Call task_pipeline first to unlock gated tools (or pass the same conversation_id used in task_pipeline).".to_string())
    }

    pub fn session_freshness_note(&self) -> Option<String> {
        let ts = self.last_session_start?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if now > ts && now - ts > SESSION_STALE_TIMEOUT_SECS {
            let mins = (now - ts) / 60;
            Some(format!(
                "Notice: Session may be stale — {}m since last task_pipeline. Consider re-calling task_pipeline for fresh context.",
                mins
            ))
        } else {
            None
        }
    }

    pub fn approve_plan(&mut self) {
        self.plan_approved = true;
        self.clear_fast_path();
    }

    pub fn load_persisted_architecture(proj_path: &Path) -> Option<String> {
        let arch_file = proj_path.join(".agent-context").join("architecture.json");
        if arch_file.exists()
            && let Ok(content) = fs::read_to_string(&arch_file)
                && let Ok(val) = serde_json::from_str::<serde_json::Value>(&content)
                    && let Some(pat) = val.get("architecture_pattern").and_then(|p| p.as_str()) {
                        let trimmed = pat.trim();
                        if !trimmed.is_empty()
                            && !trimmed.eq_ignore_ascii_case("auto")
                            && !trimmed.eq_ignore_ascii_case("none")
                        {
                            return Some(trimmed.to_string());
                        }
                    }
        None
    }

    pub fn save_persisted_architecture(proj_path: &Path, pattern: &str) -> Result<(), String> {
        let dir = proj_path.join(".agent-context");
        if let Err(e) = fs::create_dir_all(&dir) {
            return Err(format!("Failed to create .agent-context directory: {}", e));
        }
        let arch_file = dir.join("architecture.json");
        let payload = serde_json::json!({
            "architecture_pattern": pattern,
            "updated_at": SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
        });
        let content = serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?;
        super::persistence::atomic_write_file(&arch_file, content.as_bytes())
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn effective_max_fix_attempts(&self) -> u32 {
        use std::collections::HashMap;
        use std::path::PathBuf;
        use std::sync::{Mutex, OnceLock};
        use std::time::SystemTime;

        type CacheEntry = (Option<(SystemTime, u64)>, u32);
        static MAX_FIX_CACHE: OnceLock<Mutex<HashMap<PathBuf, CacheEntry>>> = OnceLock::new();

        let Some(p) = self.project_path.as_deref() else {
            return 3;
        };
        let proj = Path::new(p);
        let cfg_path = proj.join(".agent-guidance.toml");
        let stamp = fs::metadata(&cfg_path)
            .ok()
            .filter(|m| m.is_file())
            .map(|m| (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()));
        let key = super::workspace::canonicalize_or_normalize(proj);

        let cache = MAX_FIX_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Ok(guard) = cache.lock()
            && let Some((cached_stamp, val)) = guard.get(&key)
            && *cached_stamp == stamp
        {
            return *val;
        }
        let val = crate::context::quality::config::load_project_config(proj)
            .effective_max_fix_attempts();
        if let Ok(mut guard) = cache.lock() {
            if guard.len() >= 64
                && let Some(evict_key) = guard.keys().next().cloned()
            {
                guard.remove(&evict_key);
            }
            guard.insert(key, (stamp, val));
        }
        val
    }

    pub fn effective_max_distinct_failures(&self) -> u32 {
        let Some(p) = self.project_path.as_deref() else {
            return 5;
        };
        crate::context::quality::config::load_project_config(Path::new(p))
            .effective_max_distinct_failures()
    }

    pub fn trip_circuit_breaker(&mut self) {
        self.workflow_stage = super::types::WorkflowStage::AskRevise.as_str().to_string();
        self.plan_approved = false;
        self.edit_authorized = false;
        self.verification_passed = false;
        self.clear_deferred_authorized_paths();
        self.clear_fast_path();
        self.fix_attempts = 0;
        self.clear_failure_tracking();
        super::locks::release_session_leases(&self.session_id);
    }

    /// Cleanly revokes Minor Task Fast-Path back to `Plan`, clearing auth and releasing leases.
    pub fn revoke_fast_path(&mut self) {
        self.clear_fast_path();
        self.workflow_stage = "Plan".to_string();
        self.plan_approved = false;
        self.edit_authorized = false;
        self.authorized_files.clear();
        super::locks::release_session_leases(&self.session_id);
    }

    pub fn set_stage(&mut self, target: &str) -> Result<String, String> {
        use super::types::WorkflowStage;

        let Some(stage) = WorkflowStage::parse(target) else {
            return Err(format!(
                "Invalid workflow stage '{}'. Allowed stages: Context, Plan, Ask_Revise, Build, Test_Recheck, Fix, Proposal (or Review).",
                target
            ));
        };
        let normalized = stage.as_str();

        if matches!(stage, WorkflowStage::Plan | WorkflowStage::Context | WorkflowStage::AskRevise) {
            self.plan_approved = false;
            self.edit_authorized = false;
            self.clear_deferred_authorized_paths();
            self.clear_fast_path();
            if matches!(stage, WorkflowStage::Plan | WorkflowStage::Context) {
                self.clear_plan_tracking();
                self.fix_attempts = 0;
                self.clear_failure_tracking();
            } else {
                self.verification_passed = false;
            }
            super::locks::release_session_leases(&self.session_id);
            // Note: active_architecture_pattern is preserved across stages for session consistency
        }

        if stage.is_edit_stage() && !self.plan_approved {
            return Err(format!(
                "WORKFLOW_STAGE_BLOCKED: Cannot enter '{}' stage because plan_approved is false. Obtain explicit user approval first.",
                normalized
            ));
        }

        if stage == WorkflowStage::TestRecheck && !self.plan_approved {
            return Err(
                "WORKFLOW_STAGE_BLOCKED: Cannot enter 'Test_Recheck' stage because plan_approved is false. Obtain explicit user approval first."
                    .to_string(),
            );
        }

        if stage == WorkflowStage::Proposal
            && matches!(
                WorkflowStage::parse(&self.workflow_stage),
                Some(WorkflowStage::Context | WorkflowStage::Plan | WorkflowStage::AskRevise)
            )
        {
            return Err(format!(
                "WORKFLOW_STAGE_BLOCKED: Cannot jump directly from '{}' to 'Proposal'. Approve and execute the plan first.",
                self.workflow_stage
            ));
        }

        if stage == WorkflowStage::Fix {
            let max_fix = self
                .effective_max_distinct_failures()
                .max(self.effective_max_fix_attempts());
            self.fix_attempts += 1;
            if self.fix_attempts > max_fix {
                self.trip_circuit_breaker();
                return Err(format!(
                    "WORKFLOW_STAGE_BLOCKED: Circuit breaker triggered after {} consecutive failed fix attempts. Workflow stage automatically reset to 'Ask_Revise' with plan_approved=false. Please request user guidance.",
                    max_fix
                ));
            }
        } else if matches!(stage, WorkflowStage::Proposal | WorkflowStage::Context) {
            self.fix_attempts = 0;
            self.clear_failure_tracking();
            if stage == WorkflowStage::Proposal {
                super::locks::release_session_leases(&self.session_id);
            }
        }

        self.workflow_stage = normalized.to_string();
        Ok(self.workflow_stage.clone())
    }
}
