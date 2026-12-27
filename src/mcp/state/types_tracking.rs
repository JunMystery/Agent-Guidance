//! Path/file tracking, failure signature tracking, cancellation, and progress methods on `ServerState`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::types::{ServerState, WorkflowStage};

impl ServerState {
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
            .chain(self.followup_checklist.iter())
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
        self.followup_checklist.clear();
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
