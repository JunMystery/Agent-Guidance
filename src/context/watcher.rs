use notify::{EventKind, RecursiveMode, Watcher};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::context::indexer::IncrementalIndexer;

#[derive(Default)]
struct BgRefreshState {
    rerun_requested: bool,
    needs_full_cross_edges: bool,
    priority_files: HashSet<String>,
}

/// Registry of active watchers — 1 per project
static WATCHERS: OnceLock<Mutex<HashMap<PathBuf, WatcherHandle>>> = OnceLock::new();
/// Tracks per-project coalesced background refresh state.
static BG_REFRESH_IN_FLIGHT: OnceLock<Mutex<HashMap<PathBuf, BgRefreshState>>> = OnceLock::new();

struct WatcherHandle {
    active: Arc<AtomicBool>,
    last_touched_secs: Arc<std::sync::atomic::AtomicU64>,
}

const DEFAULT_WATCHER_IDLE_SECS: u64 = 120;

fn now_epoch_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn watcher_idle_ttl() -> Duration {
    let secs = std::env::var("AGENT_GUIDANCE_WATCHER_IDLE_SECS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|&s| s > 0)
        .unwrap_or(DEFAULT_WATCHER_IDLE_SECS);
    Duration::from_secs(secs)
}

fn is_watcher_idle(last_touched_secs: &std::sync::atomic::AtomicU64, ttl: Duration) -> bool {
    let last = last_touched_secs.load(Ordering::Relaxed);
    now_epoch_secs().saturating_sub(last) >= ttl.as_secs()
}

fn canonical_watch_root(project_path: &Path) -> PathBuf {
    project_path
        .canonicalize()
        .unwrap_or_else(|_| project_path.to_path_buf())
}

/// Start watching a project directory for changes in background.
/// Idempotent: if already watching, refreshes its idle TTL and returns immediately.
pub fn start_watching(project_path: &Path) {
    let canonical = canonical_watch_root(project_path);
    let registry = WATCHERS.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(mut guard) = registry.lock() else {
        return;
    };
    let now = now_epoch_secs();
    if let Some(existing) = guard.get(&canonical) {
        existing.last_touched_secs.store(now, Ordering::Relaxed);
        return;
    }

    let active = Arc::new(AtomicBool::new(true));
    let last_touched_secs = Arc::new(std::sync::atomic::AtomicU64::new(now));
    let active_clone = active.clone();
    let touch_clone = last_touched_secs.clone();
    let proj_for_thread = canonical.clone();

    if std::thread::Builder::new()
        .name(format!(
            "ag-watcher-{}",
            canonical
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "unknown".into())
        ))
        .spawn(move || {
            watcher_loop(proj_for_thread, active_clone, touch_clone);
        })
        .is_ok()
    {
        guard.insert(
            canonical,
            WatcherHandle {
                active,
                last_touched_secs,
            },
        );
    }
}

fn unregister_if_same(project_path: &Path, active: &Arc<AtomicBool>) {
    if let Some(registry) = WATCHERS.get()
        && let Ok(mut guard) = registry.lock()
        && guard
            .get(project_path)
            .is_some_and(|handle| Arc::ptr_eq(&handle.active, active))
    {
        guard.remove(project_path);
    }
}

/// Stop watching a project directory and signal its background thread to exit.
#[allow(dead_code)]
pub fn stop_watching(project_path: &Path) {
    let canonical = canonical_watch_root(project_path);
    let registry = WATCHERS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut guard) = registry.lock()
        && let Some(handle) = guard.remove(&canonical)
    {
        handle.active.store(false, Ordering::Relaxed);
    }
}

/// Check if a project is actively being watched
pub fn is_watching(project_path: &Path) -> bool {
    let canonical = canonical_watch_root(project_path);
    let registry = WATCHERS.get_or_init(|| Mutex::new(HashMap::new()));
    registry
        .lock()
        .map(|g| g.contains_key(&canonical))
        .unwrap_or(false)
}

const POLL_INTERVAL: Duration = Duration::from_secs(2);
const REINDEX_INTERVAL: Duration = Duration::from_secs(60);
const RECV_SLICE: Duration = Duration::from_millis(250);
const DEBOUNCE_WINDOW: Duration = Duration::from_millis(500);
const TARGETED_SYNC_THRESHOLD: usize = 25;

enum WatchTarget {
    File(String),
    DirectoryChanged,
}

fn classify_watch_path(project_root: &Path, path: &Path) -> Option<WatchTarget> {
    let rel_str = match path.strip_prefix(project_root) {
        Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
        Err(_) => {
            let root_str = project_root.to_string_lossy();
            let path_str = path.to_string_lossy();
            let clean_root = root_str.strip_prefix(r"\\?\").unwrap_or(&root_str);
            let clean_path = path_str.strip_prefix(r"\\?\").unwrap_or(&path_str);
            Path::new(clean_path)
                .strip_prefix(Path::new(clean_root))
                .ok()?
                .to_string_lossy()
                .replace('\\', "/")
        }
    };

    if rel_str.is_empty() || crate::context::exclusion::is_excluded_path(&rel_str) {
        return None;
    }

    if path.exists() && path.is_dir() {
        return Some(WatchTarget::DirectoryChanged);
    }
    Some(WatchTarget::File(rel_str))
}

#[cfg(test)]
pub(crate) fn is_relevant_path(project_root: &Path, path: &Path) -> bool {
    matches!(classify_watch_path(project_root, path), Some(WatchTarget::File(_)))
}

pub(crate) fn spawn_background_graph_refresh(project_path: &Path, active: Option<Arc<AtomicBool>>) {
    spawn_background_graph_refresh_with_options(project_path, active, &[], false);
}

pub(crate) fn spawn_background_graph_refresh_with_options(
    project_path: &Path,
    active: Option<Arc<AtomicBool>>,
    priority_files: &[String],
    needs_full_cross_edges: bool,
) {
    let proj = canonical_watch_root(project_path);
    let inflight = BG_REFRESH_IN_FLIGHT.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut guard) = inflight.lock() {
        if let Some(state) = guard.get_mut(&proj) {
            state.rerun_requested = true;
            state.needs_full_cross_edges |= needs_full_cross_edges;
            state.priority_files.extend(priority_files.iter().cloned());
            return;
        }
        guard.insert(
            proj.clone(),
            BgRefreshState {
                rerun_requested: false,
                needs_full_cross_edges,
                priority_files: priority_files.iter().cloned().collect(),
            },
        );
    }
    let spawned = std::thread::Builder::new()
        .name("ag-watcher-embed".to_string())
        .spawn(move || {
            run_background_refresh_loop(&proj, active);
        });
    if spawned.is_err()
        && let Ok(mut guard) = inflight.lock()
    {
        guard.remove(&canonical_watch_root(project_path));
    }
}

fn run_background_refresh_loop(proj: &Path, active: Option<Arc<AtomicBool>>) {
    loop {
        if active.as_ref().is_some_and(|a| !a.load(Ordering::Relaxed)) {
            break;
        }
        let (run_cross_edges, prio_files) = BG_REFRESH_IN_FLIGHT
            .get()
            .and_then(|m| m.lock().ok())
            .and_then(|mut guard| {
                guard.get_mut(proj).map(|st| {
                    let cross = std::mem::take(&mut st.needs_full_cross_edges);
                    let files: Vec<String> = st.priority_files.drain().collect();
                    (cross, files)
                })
            })
            .unwrap_or((false, Vec::new()));

        if let Ok(mut indexer) = IncrementalIndexer::new(proj) {
            if run_cross_edges {
                let _ = indexer.resolve_all_cross_edges();
            }
            if !prio_files.is_empty() {
                let _ = indexer.embed_priority_files(&prio_files);
            }
            let _ = indexer.embed_symbols();
            let _ = indexer.embed_chunks();
            if active.as_ref().is_none_or(|a| a.load(Ordering::Relaxed)) {
                let _ = indexer.update_graph_rag("Auto");
            }
        }

        let Some(map) = BG_REFRESH_IN_FLIGHT.get() else {
            break;
        };
        let Ok(mut guard) = map.lock() else {
            break;
        };
        let should_rerun = guard
            .get(proj)
            .is_some_and(|st| st.rerun_requested || st.needs_full_cross_edges || !st.priority_files.is_empty());
        if should_rerun && active.as_ref().is_none_or(|a| a.load(Ordering::Relaxed)) {
            if let Some(st) = guard.get_mut(proj) {
                st.rerun_requested = false;
            }
            continue;
        }
        guard.remove(proj);
        return;
    }
    if let Some(map) = BG_REFRESH_IN_FLIGHT.get()
        && let Ok(mut guard) = map.lock()
    {
        guard.remove(proj);
    }
}

#[cfg(test)]
fn wait_for_bg_refresh_idle(project_path: &Path, timeout: Duration) {
    let canonical = canonical_watch_root(project_path);
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let busy = BG_REFRESH_IN_FLIGHT
            .get()
            .and_then(|m| m.lock().ok())
            .is_some_and(|g| g.contains_key(&canonical));
        if !busy {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn flush_debounced_batch(
    project_path: &Path,
    batch: &[String],
    force_incremental: bool,
    active: &Arc<AtomicBool>,
) {
    if batch.is_empty() && !force_incremental {
        return;
    }
    if !force_incremental && batch.len() <= TARGETED_SYNC_THRESHOLD {
        if let Ok(outcome) =
            crate::context::indexer::invalidator::sync_dirty_files_batch_no_refresh(
                project_path,
                batch,
            )
            && (!outcome.changed_files.is_empty() || outcome.deferred_full_cross_edges)
        {
            spawn_background_graph_refresh_with_options(
                project_path,
                Some(Arc::clone(active)),
                &outcome.changed_files,
                outcome.deferred_full_cross_edges,
            );
        }
        return;
    }
    if let Ok(mut indexer) = IncrementalIndexer::new(project_path)
        && let Ok(report) = indexer.incremental_index()
    {
        crate::context::cache::invalidate_snapshot(project_path);
        crate::context::lsp::pool::sync_all_open_docs_for_project(project_path);
        if report.files_indexed > 0 {
            // Decouple heavy embedding & Leiden community refresh from watcher event loop.
            spawn_background_graph_refresh(project_path, Some(Arc::clone(active)));
        }
    }
}

fn polling_fallback_loop(
    project_path: &Path,
    active: &Arc<AtomicBool>,
    last_touched_secs: &Arc<std::sync::atomic::AtomicU64>,
) {
    let mut last_snapshot_time = Instant::now();
    let idle_ttl = watcher_idle_ttl();
    while active.load(Ordering::Relaxed) {
        if is_watcher_idle(last_touched_secs, idle_ttl) {
            tracing::info!("File watcher idle TTL reached for {:?}; releasing handle.", project_path);
            break;
        }
        std::thread::sleep(POLL_INTERVAL);
        if last_snapshot_time.elapsed() >= REINDEX_INTERVAL {
            if let Ok(mut indexer) = IncrementalIndexer::new(project_path)
                && let Ok(report) = indexer.incremental_index()
            {
                crate::context::cache::invalidate_snapshot(project_path);
                crate::context::lsp::pool::sync_all_open_docs_for_project(project_path);
                if report.files_indexed > 0 {
                    spawn_background_graph_refresh(project_path, Some(Arc::clone(active)));
                }
            }
            last_snapshot_time = Instant::now();
        }
    }
}

fn watcher_loop(
    project_path: PathBuf,
    active: Arc<AtomicBool>,
    last_touched_secs: Arc<std::sync::atomic::AtomicU64>,
) {
    let idle_ttl = watcher_idle_ttl();
    let (tx, rx) = std::sync::mpsc::channel();
    let mut watcher = match notify::recommended_watcher(move |res| {
        let _ = tx.send(res);
    }) {
        Ok(w) => w,
        Err(e) => {
            tracing::warn!(
                "OS file watcher unavailable for {:?} ({}); falling back to 60s polling",
                project_path,
                e
            );
            polling_fallback_loop(&project_path, &active, &last_touched_secs);
            unregister_if_same(&project_path, &active);
            return;
        }
    };

    if let Err(e) = watcher.watch(&project_path, RecursiveMode::Recursive) {
        tracing::warn!(
            "OS file watcher failed to watch {:?} ({}); falling back to 60s polling",
            project_path,
            e
        );
        polling_fallback_loop(&project_path, &active, &last_touched_secs);
        unregister_if_same(&project_path, &active);
        return;
    }

    let mut pending: HashSet<String> = HashSet::new();
    let mut pending_dir_scan = false;
    let mut last_event_at: Option<Instant> = None;

    while active.load(Ordering::Relaxed) {
        if is_watcher_idle(&last_touched_secs, idle_ttl) {
            tracing::info!("File watcher idle TTL reached for {:?}; dropping OS handle.", project_path);
            break;
        }
        match rx.recv_timeout(RECV_SLICE) {
            Ok(Ok(event)) => {
                let is_mutation = matches!(
                    event.kind,
                    EventKind::Create(_)
                        | EventKind::Modify(_)
                        | EventKind::Remove(_)
                        | EventKind::Any
                );
                if is_mutation {
                    let mut matched = false;
                    for path in &event.paths {
                        match classify_watch_path(&project_path, path) {
                            Some(WatchTarget::File(rel)) => {
                                pending.insert(rel);
                                matched = true;
                            }
                            Some(WatchTarget::DirectoryChanged) => {
                                pending_dir_scan = true;
                                matched = true;
                            }
                            None => {}
                        }
                    }
                    if matched {
                        last_event_at = Some(Instant::now());
                    }
                }
            }
            Ok(Err(e)) => {
                tracing::debug!("Watcher event warning for {:?}: {}", project_path, e);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                if active.load(Ordering::Relaxed) {
                    tracing::warn!(
                        "OS file watcher channel disconnected for {:?}; falling back to 60s polling",
                        project_path
                    );
                    polling_fallback_loop(&project_path, &active, &last_touched_secs);
                }
                break;
            }
        }

        if (!pending.is_empty() || pending_dir_scan)
            && last_event_at.is_some_and(|ts| ts.elapsed() >= DEBOUNCE_WINDOW)
        {
            let batch: Vec<String> = pending.drain().collect();
            let force_incremental = std::mem::take(&mut pending_dir_scan);
            last_event_at = None;
            flush_debounced_batch(&project_path, &batch, force_incremental, &active);
        }
    }
    unregister_if_same(&project_path, &active);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::db::CodeGraphDb;

    #[test]
    fn test_relevant_path_filtering() {
        let root = Path::new("/workspace/myproject");
        assert!(is_relevant_path(root, &root.join("src/main.rs")));
        assert!(!is_relevant_path(root, &root.join(".git/HEAD")));
        assert!(!is_relevant_path(root, &root.join(".agent-context/code_graph.db")));
        assert!(!is_relevant_path(root, &root.join("target/debug/build")));
        assert!(!is_relevant_path(root, &root.join("package-lock.json.lock")));
    }

    #[test]
    fn test_watcher_idempotency() {
        let temp_dir = std::env::temp_dir().join(format!("ag_watch_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&temp_dir);

        assert!(!is_watching(&temp_dir));
        start_watching(&temp_dir);
        assert!(is_watching(&temp_dir));
        start_watching(&temp_dir); // Idempotent call
        assert!(is_watching(&temp_dir));

        stop_watching(&temp_dir);
        assert!(!is_watching(&temp_dir));
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_watcher_detects_real_file_modification() {
        let temp_dir = std::env::temp_dir().join(format!(
            "ag_watch_real_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(temp_dir.join("src")).unwrap();
        let file_path = temp_dir.join("src").join("lib.rs");
        std::fs::write(&file_path, "pub fn alpha_initial() {}\n").unwrap();

        let mut indexer = IncrementalIndexer::new(&temp_dir).unwrap();
        indexer.full_index().unwrap();
        drop(indexer);

        start_watching(&temp_dir);
        std::thread::sleep(Duration::from_millis(50));

        // Update file on disk and verify OS watcher updates code_graph.db via debounced sync.
        std::fs::write(&file_path, "pub fn beta_updated_by_watcher() {}\n").unwrap();

        let mut found = false;
        for _ in 0..160 {
            if let Ok(db) = CodeGraphDb::open_for_project(&temp_dir)
                && let Ok(syms) = db.search_symbols("beta_updated_by_watcher", 5)
                && syms.iter().any(|(_, name, _)| name == "beta_updated_by_watcher")
            {
                found = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }

        stop_watching(&temp_dir);
        wait_for_bg_refresh_idle(&temp_dir, Duration::from_secs(5));
        let _ = std::fs::remove_dir_all(&temp_dir);
        assert!(found, "OS watcher should reindex modified file within 4 seconds");
    }

    #[test]
    fn test_watcher_idle_ttl_unregisters_and_releases() {
        let temp_dir = std::env::temp_dir().join(format!(
            "ag_watch_idle_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).unwrap();
        let canonical = canonical_watch_root(&temp_dir);

        start_watching(&temp_dir);
        assert!(is_watching(&temp_dir));
        // Backdate last_touched_secs beyond default TTL so the watcher exits cleanly without slow sleep.
        if let Some(reg) = WATCHERS.get()
            && let Ok(guard) = reg.lock()
            && let Some(handle) = guard.get(&canonical)
        {
            handle.last_touched_secs.store(0, Ordering::Relaxed);
        }
        let mut released = false;
        for _ in 0..40 {
            if !is_watching(&temp_dir) {
                released = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = std::fs::remove_dir_all(&temp_dir);
        assert!(released, "Watcher must exit and unregister once idle TTL expires");
    }
}
