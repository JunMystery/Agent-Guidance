use serde::{Deserialize, Serialize};
use std::{sync::Arc, sync::atomic::{AtomicBool, AtomicU64, Ordering}, time::{SystemTime, UNIX_EPOCH}};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkflowStage {
    Context,
    Plan,
    #[serde(rename = "Ask_Revise")]
    AskRevise,
    Build,
    #[serde(rename = "Test_Recheck")]
    TestRecheck,
    Fix,
    Proposal,
}

impl WorkflowStage {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "context" => Some(Self::Context),
            "plan" => Some(Self::Plan),
            "ask_revise" | "ask" | "revise" | "ask/revise" => Some(Self::AskRevise),
            "build" => Some(Self::Build),
            "test_recheck" | "test" | "recheck" | "test/recheck" => Some(Self::TestRecheck),
            "fix" => Some(Self::Fix),
            "proposal" | "document" | "review" | "proposal/review" => Some(Self::Proposal),
            _ => None,
        }
    }

    pub fn is_edit_stage(self) -> bool {
        matches!(self, Self::Build | Self::Fix)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Context => "Context",
            Self::Plan => "Plan",
            Self::AskRevise => "Ask_Revise",
            Self::Build => "Build",
            Self::TestRecheck => "Test_Recheck",
            Self::Fix => "Fix",
            Self::Proposal => "Proposal",
        }
    }
}

pub const SESSION_STALE_TIMEOUT_SECS: u64 = 300;
static SESSION_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlanChecklistItem {
    pub text: String,
    pub done: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerState {
    #[serde(default = "generate_session_id")]
    pub session_id: String,
    #[serde(default)]
    pub priority_gate_passed: bool,
    #[serde(default = "default_workflow_stage")]
    pub workflow_stage: String,
    #[serde(default)]
    pub plan_approved: bool,
    #[serde(default)]
    pub fix_attempts: u32,
    #[serde(default)]
    pub tool_calls: u32,
    #[serde(default)]
    pub tokens_original: u64,
    #[serde(default)]
    pub tokens_optimized: u64,
    #[serde(default)]
    pub last_raw_baseline_tokens: Option<u64>,
    #[serde(default)]
    pub project_path: Option<String>,
    #[serde(default)]
    pub agent_client_name: Option<String>,
    #[serde(default)]
    pub workspace_roots: Vec<String>,
    #[serde(default)]
    pub last_session_start: Option<u64>,
    #[serde(default)]
    pub user_intent_summary: Option<String>,
    #[serde(default)]
    pub verification_command: Option<String>,
    #[serde(default)]
    pub expected_output_keyword: Option<String>,
    #[serde(default)]
    pub verification_passed: bool,
    #[serde(default)]
    pub last_risk_level: Option<String>,
    #[serde(default)]
    pub active_phase: Option<String>,
    #[serde(default)]
    pub active_task: Option<String>,
    #[serde(default)]
    pub recent_tasks: Vec<String>,
    #[serde(default)]
    pub edit_authorized: bool,
    #[serde(default)]
    pub active_architecture_pattern: Option<String>,
    #[serde(default)]
    pub modified_files: Vec<String>,
    #[serde(default)]
    pub authorized_files: Vec<String>,
    #[serde(default)]
    pub dirty_files: Vec<String>,
    #[serde(default)]
    pub deferred_authorized_paths: Vec<String>,
    #[serde(default)]
    pub is_fast_path: bool,
    #[serde(default)]
    pub fast_path_files: Vec<String>,
    #[serde(default)]
    pub plan_artifact_path: Option<String>,
    #[serde(default)]
    pub plan_checklist: Vec<PlanChecklistItem>,
    #[serde(default)]
    pub impacted_related_files: Vec<String>,
    #[serde(default)]
    pub inspected_files: Vec<String>,
    #[serde(default)]
    pub failure_signature_counts: std::collections::HashMap<String, u32>,
    #[serde(default)]
    pub last_failure_signature: Option<String>,
    #[serde(default)]
    pub last_failure_summary: Option<String>,
    #[serde(default)]
    pub last_failure_files_hash: Option<String>,
    #[serde(default)]
    pub plan_checklist_hash: Option<String>,
    #[serde(skip, default)]
    pub pending_skill_proposals: Vec<(String, String, f32)>,
    #[serde(skip, default)]
    pub cancellation: Option<Arc<AtomicBool>>,
    #[serde(skip, default)]
    pub ast_cache: crate::mcp::tools::context_cache::AstResponseCache,
    #[serde(skip, default)]
    pub emitted_micro_rules: std::collections::HashMap<String, String>,
    #[serde(skip, default)]
    pub auth_tip_shown: bool,
    #[serde(skip, default)]
    pub progress_token: Option<serde_json::Value>,
    #[serde(skip, default)]
    pub progress_tx: Option<tokio::sync::mpsc::UnboundedSender<serde_json::Value>>,
}

fn default_workflow_stage() -> String {
    "Context".to_string()
}

pub fn generate_session_id() -> String {
    let pid = std::process::id();
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let seq = SESSION_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("session_{}_{}_{}", pid, ts, seq)
}

impl Default for ServerState {
    fn default() -> Self {
        Self {
            session_id: generate_session_id(),
            priority_gate_passed: false,
            workflow_stage: "Context".to_string(),
            plan_approved: false,
            fix_attempts: 0,
            tool_calls: 0,
            tokens_original: 0,
            tokens_optimized: 0,
            last_raw_baseline_tokens: None,
            project_path: None,
            agent_client_name: None,
            workspace_roots: Vec::new(),
            last_session_start: None,
            user_intent_summary: None,
            verification_command: None,
            expected_output_keyword: None,
            verification_passed: false,
            last_risk_level: None,
            active_phase: None,
            active_task: None,
            recent_tasks: Vec::new(),
            edit_authorized: false,
            active_architecture_pattern: None,
            modified_files: Vec::new(),
            authorized_files: Vec::new(),
            dirty_files: Vec::new(),
            deferred_authorized_paths: Vec::new(),
            is_fast_path: false,
            fast_path_files: Vec::new(),
            plan_artifact_path: None,
            plan_checklist: Vec::new(),
            impacted_related_files: Vec::new(),
            inspected_files: Vec::new(),
            failure_signature_counts: std::collections::HashMap::new(),
            last_failure_signature: None,
            last_failure_summary: None,
            last_failure_files_hash: None,
            plan_checklist_hash: None,
            pending_skill_proposals: Vec::new(),
            cancellation: None,
            ast_cache: crate::mcp::tools::context_cache::AstResponseCache::default(),
            emitted_micro_rules: std::collections::HashMap::new(),
            auth_tip_shown: false,
            progress_token: None,
            progress_tx: None,
        }
    }
}

fn sanitize_client_id_segment(name: &str) -> String {
    let mut out = String::with_capacity(name.len().min(40));
    let mut last_was_sep = false;
    for ch in name.trim().chars() {
        let mapped = if ch.is_ascii_alphanumeric() {
            last_was_sep = false;
            Some(ch.to_ascii_lowercase())
        } else if ch == '-' || ch == '_' || ch.is_whitespace() {
            if last_was_sep || out.is_empty() {
                None
            } else {
                last_was_sep = true;
                Some('_')
            }
        } else if !last_was_sep && !out.is_empty() {
            last_was_sep = true;
            Some('_')
        } else {
            None
        };
        if let Some(c) = mapped {
            out.push(c);
            if out.len() >= 40 {
                break;
            }
        }
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() {
        "client".to_string()
    } else {
        trimmed
    }
}

impl ServerState {
    pub fn new() -> Self {
        Self::with_client_name(None)
    }

    pub fn with_client_name(client_name: Option<String>) -> Self {
        let mut s = Self::default();
        if let Some(ref name) = client_name {
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis();
            let seq = SESSION_SEQ.fetch_add(1, Ordering::Relaxed);
            let safe_name = sanitize_client_id_segment(name);
            s.session_id = format!(
                "session_{}_{}_{}_{}",
                std::process::id(),
                safe_name,
                ts,
                seq
            );
        }
        s.agent_client_name = client_name;
        s
    }

    pub fn queue_deferred_authorization(&mut self, paths: &[String]) {
        for p in paths {
            if !self.deferred_authorized_paths.contains(p) {
                self.deferred_authorized_paths.push(p.clone());
            }
        }
    }

    #[cfg(test)]
    pub fn drain_deferred_authorized_paths(&mut self) -> Vec<String> {
        std::mem::take(&mut self.deferred_authorized_paths)
    }

    pub fn clear_deferred_authorized_paths(&mut self) {
        self.deferred_authorized_paths.clear();
    }

    pub fn record_fast_path_file(&mut self, file: &str) {
        let clean = file
            .trim()
            .trim_start_matches("./")
            .trim_start_matches(".\\")
            .trim_start_matches(['/', '\\'])
            .replace('\\', "/");
        if !clean.is_empty() && !self.fast_path_files.iter().any(|f| f == &clean) {
            self.fast_path_files.push(clean);
        }
    }

    pub fn clear_fast_path(&mut self) {
        self.is_fast_path = false;
        self.fast_path_files.clear();
    }

    /// Records a relative file path authorized for editing (not yet confirmed modified).
    pub fn record_authorized_file(&mut self, rel_path: &str) {
        let clean = rel_path
            .trim()
            .trim_start_matches(['/', '\\'])
            .replace('\\', "/");
        if !clean.is_empty() {
            if !self.authorized_files.contains(&clean) {
                self.authorized_files.push(clean.clone());
            }
            self.impacted_related_files.retain(|f| f != &clean);
            if !self.dirty_files.contains(&clean) {
                self.dirty_files.push(clean);
            }
        }
    }

    /// Records a relative file path modified during this active session.
    pub fn record_modified_file(&mut self, rel_path: &str) {
        let clean = rel_path
            .trim()
            .trim_start_matches(['/', '\\'])
            .replace('\\', "/");
        if !clean.is_empty() {
            self.ast_cache.invalidate_file(&clean);
            if !self.modified_files.contains(&clean) {
                self.modified_files.push(clean.clone());
            }
            self.impacted_related_files.retain(|f| f != &clean);
            if !self.dirty_files.contains(&clean) {
                self.dirty_files.push(clean);
            }
        }
    }

    /// Records a task to the rolling recent tasks list (max 5).
    pub fn push_recent_task(&mut self, task: &str) {
        let t = task.trim();
        if t.is_empty() || t == "general task" {
            return;
        }
        if self.recent_tasks.last().map(|s| s.as_str()) == Some(t) {
            return;
        }
        self.recent_tasks.push(t.to_string());
        if self.recent_tasks.len() > 5 {
            self.recent_tasks.remove(0);
        }
    }

    /// Drains all dirty files queued for write-through invalidation.
    pub fn drain_dirty_files(&mut self) -> Vec<String> {
        let dirty = std::mem::take(&mut self.dirty_files);
        for f in &dirty {
            self.ast_cache.invalidate_file(f);
        }
        dirty
    }

    pub fn record_impacted_related_files(&mut self, files: &[String]) {
        for raw in files {
            let clean = raw
                .trim()
                .trim_start_matches("./")
                .trim_start_matches(".\\")
                .trim_start_matches(['/', '\\'])
                .replace('\\', "/");
            if clean.is_empty()
                || self.authorized_files.contains(&clean)
                || self.modified_files.contains(&clean)
                || self.impacted_related_files.contains(&clean)
            {
                continue;
            }
            self.impacted_related_files.push(clean);
        }
    }

    fn normalize_inspected_rel(rel_path: &str) -> String {
        let s = rel_path.trim().replace('\\', "/");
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

    pub(crate) fn contains_normalized_path(list: &[String], rel_path: &str) -> bool {
        let clean = Self::normalize_inspected_rel(rel_path);
        if clean.is_empty() {
            return false;
        }
        if cfg!(windows) {
            list.iter().any(|f| Self::normalize_inspected_rel(f).eq_ignore_ascii_case(&clean))
        } else {
            list.iter().any(|f| Self::normalize_inspected_rel(f) == clean)
        }
    }

    pub fn has_authorized_file(&self, rel_path: &str) -> bool {
        Self::contains_normalized_path(&self.authorized_files, rel_path)
    }

    pub fn has_modified_file(&self, rel_path: &str) -> bool {
        Self::contains_normalized_path(&self.modified_files, rel_path)
    }

    pub fn record_inspected_file(&mut self, rel_path: &str) {
        let clean = Self::normalize_inspected_rel(rel_path);
        if clean.is_empty() {
            return;
        }
        if !Self::contains_normalized_path(&self.inspected_files, &clean) {
            if self.inspected_files.len() >= 512 {
                self.inspected_files.remove(0);
            }
            self.inspected_files.push(clean);
        }
    }

    #[cfg(test)]
    pub fn has_inspected_file(&self, rel_path: &str) -> bool {
        Self::contains_normalized_path(&self.inspected_files, rel_path)
    }

    pub fn pending_checklist_items(&self) -> Vec<&str> {
        self.plan_checklist
            .iter()
            .filter(|item| !item.done)
            .map(|item| item.text.as_str())
            .collect()
    }

    pub fn clear_failure_tracking(&mut self) {
        self.failure_signature_counts.clear();
        self.last_failure_signature = None;
        self.last_failure_summary = None;
        self.last_failure_files_hash = None;
    }

    pub fn record_failure_signature(
        &mut self,
        sig_hash: String,
        summary: String,
        files_hash: String,
    ) -> (u32, bool) {
        let files_unchanged = !files_hash.is_empty()
            && self.last_failure_files_hash.as_deref() == Some(files_hash.as_str());
        if !self.failure_signature_counts.contains_key(&sig_hash)
            && self.failure_signature_counts.len() >= 32
            && let Some(evict_key) = self
                .failure_signature_counts
                .iter()
                .min_by(|a, b| a.1.cmp(b.1).then_with(|| a.0.cmp(b.0)))
                .map(|(k, _)| k.clone())
        {
            self.failure_signature_counts.remove(&evict_key);
        }
        let count = self.failure_signature_counts.entry(sig_hash.clone()).or_insert(0);
        *count += 1;
        let new_count = *count;
        self.last_failure_signature = Some(sig_hash);
        self.last_failure_summary = Some(summary);
        self.last_failure_files_hash = (!files_hash.is_empty()).then_some(files_hash);
        (new_count, files_unchanged)
    }

    pub fn max_repeated_failure_count(&self) -> u32 {
        self.failure_signature_counts.values().copied().max().unwrap_or(0)
    }

    pub fn clear_plan_tracking(&mut self) {
        self.plan_artifact_path = None;
        self.plan_checklist.clear();
        self.plan_checklist_hash = None;
        self.impacted_related_files.clear();
    }
    pub fn is_edit_allowed(&self) -> bool {
        WorkflowStage::parse(&self.workflow_stage).is_some_and(WorkflowStage::is_edit_stage)
            && self.plan_approved
            && self.edit_authorized
    }

    pub fn record_call(&mut self, orig_tokens: u64, opt_tokens: u64) {
        self.tool_calls += 1;
        self.tokens_original += orig_tokens;
        self.tokens_optimized += opt_tokens;
    }

    pub fn set_cancellation(&mut self, cancellation: Arc<AtomicBool>) {
        self.cancellation = Some(cancellation);
    }

    pub fn clear_cancellation(&mut self) {
        self.cancellation = None;
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancellation
            .as_ref()
            .map(|flag| flag.load(Ordering::Relaxed))
            .unwrap_or(false)
    }

    pub fn set_progress_sink(
        &mut self,
        token: Option<serde_json::Value>,
        tx: Option<tokio::sync::mpsc::UnboundedSender<serde_json::Value>>,
    ) {
        self.progress_token = token;
        self.progress_tx = tx;
    }

    pub fn clear_progress_sink(&mut self) {
        self.progress_token = None;
        self.progress_tx = None;
    }

    pub fn emit_progress(&self, progress: u64, total: Option<u64>, message: &str) {
        if let (Some(token), Some(tx)) = (&self.progress_token, &self.progress_tx) {
            let mut params = serde_json::json!({
                "progressToken": token,
                "progress": progress,
                "message": message,
            });
            if let Some(t) = total
                && let Some(obj) = params.as_object_mut()
            {
                obj.insert("total".to_string(), serde_json::json!(t));
            }
            let _ = tx.send(serde_json::json!({
                "jsonrpc": "2.0",
                "method": "notifications/progress",
                "params": params
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_server_state_sanitization_init_and_fast_path_normalization() {
        let s = ServerState::with_client_name(Some("Claude Desktop (v1.2) / ../evil".to_string()));
        assert!(
            ServerState::is_valid_session_id(&s.session_id),
            "Sanitized session_id must be valid: {}",
            s.session_id
        );

        let mut state = ServerState::new();
        let dir = std::env::temp_dir().join(format!(
            "ag_init_notokio_{}_{}",
            std::process::id(),
            SESSION_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::create_dir_all(&dir);
        state.set_roots_from_initialize(&serde_json::json!({
            "rootPath": dir.to_string_lossy()
        }));
        assert_eq!(state.workspace_roots.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);

        state.record_fast_path_file("src\\main.rs");
        state.record_fast_path_file("./src/main.rs");
        state.record_fast_path_file("/src/main.rs");
        assert_eq!(state.fast_path_files, vec!["src/main.rs"]);
    }
}
