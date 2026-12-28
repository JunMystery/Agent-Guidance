//! Multi-agent workspace file lease registry preventing concurrent edit clobbering across sessions.
//!
//! Leases are in-process only: separate processes (direct-stdio fallback, CLI tools) do not
//! coordinate through this registry.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const DEFAULT_LEASE_TTL: Duration = Duration::from_secs(60);

#[derive(Clone, Debug)]
struct LeaseEntry {
    owner_session: String,
    expires_at: Instant,
    auto_approved: bool,
}

/// `(namespace, canonical project root, normalized relative path)`.
/// The namespace is always empty in production; tests use it to isolate parallel test threads
/// while still allowing explicit cross-thread contention tests via `set_test_lease_namespace`.
type LeaseKey = (String, PathBuf, String);

static FILE_LEASES: OnceLock<Mutex<HashMap<LeaseKey, LeaseEntry>>> = OnceLock::new();

#[cfg(test)]
thread_local! {
    static TEST_LEASE_NAMESPACE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Pins the lease namespace for the current test thread. Threads sharing the same namespace
/// contend for the same leases; threads without an explicit namespace are isolated per thread.
#[cfg(test)]
pub fn set_test_lease_namespace(ns: &str) {
    TEST_LEASE_NAMESPACE.with(|cell| *cell.borrow_mut() = Some(ns.to_string()));
}

#[cfg(test)]
fn lease_namespace() -> String {
    TEST_LEASE_NAMESPACE.with(|cell| {
        cell.borrow()
            .clone()
            .unwrap_or_else(|| format!("{:?}", std::thread::current().id()))
    })
}

#[cfg(not(test))]
fn lease_namespace() -> String {
    String::new()
}

fn leases_map() -> &'static Mutex<HashMap<LeaseKey, LeaseEntry>> {
    FILE_LEASES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Windows paths are case-insensitive: fold case so `E:\repo` and `e:\repo` share a lease.
fn fold_case_for_platform(s: String) -> String {
    if cfg!(windows) { s.to_lowercase() } else { s }
}

fn canonical_key(proj_path: &Path, rel_path: &str) -> LeaseKey {
    let root = super::workspace::canonicalize_or_normalize(proj_path);
    let root = PathBuf::from(fold_case_for_platform(root.to_string_lossy().into_owned()));
    let norm = rel_path
        .trim()
        .trim_start_matches("./")
        .trim_start_matches(".\\")
        .trim_start_matches(['/', '\\'])
        .replace('\\', "/");
    (lease_namespace(), root, fold_case_for_platform(norm))
}

/// Attempts to acquire or renew an exclusive edit lease on `rel_path` for `session_id`.
/// Returns `Ok(())` when granted, or `Err((owner_session, remaining_secs))` on conflict.
#[cfg(test)]
pub fn acquire_file_lease(
    proj_path: &Path,
    rel_path: &str,
    session_id: &str,
    ttl: Duration,
) -> Result<(), (String, u64)> {
    acquire_file_lease_with_options(proj_path, rel_path, session_id, ttl, false, None)
}

/// Acquires or renews an edit lease while allowing immediate handoff of parent plan
/// auto-pre-authorized leases (`auto_approved == true`) to matching delegated children.
/// Explicit leases (`auto_approved == false`) always block other sessions.
pub fn acquire_file_lease_with_options(
    proj_path: &Path,
    rel_path: &str,
    session_id: &str,
    ttl: Duration,
    auto_approved: bool,
    handoff_from_parent: Option<&str>,
) -> Result<(), (String, u64)> {
    let key = canonical_key(proj_path, rel_path);
    let now = Instant::now();
    let mut guard = leases_map().lock().unwrap_or_else(|e| e.into_inner());
    guard.retain(|_, entry| entry.expires_at > now);

    if let Some(existing) = guard.get(&key) {
        if existing.owner_session == session_id {
            // Explicit authorize_edit upgrades auto_approved -> false; repeated approve_plan never downgrades.
            let next_auto = existing.auto_approved && auto_approved;
            guard.insert(
                key,
                LeaseEntry {
                    owner_session: session_id.to_string(),
                    expires_at: now + ttl,
                    auto_approved: next_auto,
                },
            );
            return Ok(());
        }
        if existing.auto_approved && handoff_from_parent == Some(existing.owner_session.as_str()) {
            guard.insert(
                key,
                LeaseEntry {
                    owner_session: session_id.to_string(),
                    expires_at: now + ttl,
                    auto_approved: false,
                },
            );
            return Ok(());
        }
        let remaining = existing.expires_at.saturating_duration_since(now).as_secs().max(1);
        return Err((existing.owner_session.clone(), remaining));
    }

    guard.insert(
        key,
        LeaseEntry {
            owner_session: session_id.to_string(),
            expires_at: now + ttl,
            auto_approved,
        },
    );
    Ok(())
}

/// Releases all leases held by `session_id` (used on rollback/session teardown/stage resets).
pub fn release_session_leases(session_id: &str) {
    let mut guard = leases_map().lock().unwrap_or_else(|e| e.into_inner());
    guard.retain(|_, entry| entry.owner_session != session_id);
}

/// Releases all leases belonging to `proj_path` in the active namespace (used on `clear(all=true)`).
pub fn release_project_leases(proj_path: &Path) {
    let ns = lease_namespace();
    let root = super::workspace::canonicalize_or_normalize(proj_path);
    let folded_root = PathBuf::from(fold_case_for_platform(root.to_string_lossy().into_owned()));
    let mut guard = leases_map().lock().unwrap_or_else(|e| e.into_inner());
    guard.retain(|(entry_ns, entry_root, _), _| !(entry_ns == &ns && entry_root == &folded_root));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_file_lease_blocks_other_session_and_allows_owner_renewal() {
        let proj = std::env::temp_dir().join(format!("ag_lease_test_{}", std::process::id()));
        let s1 = format!("sess_a_{}", std::process::id());
        let s2 = format!("sess_b_{}", std::process::id());

        assert!(acquire_file_lease(&proj, "src/lib.rs", &s1, Duration::from_secs(30)).is_ok());
        assert!(acquire_file_lease(&proj, "src/lib.rs", &s1, Duration::from_secs(30)).is_ok());

        let conflict = acquire_file_lease(&proj, "src/lib.rs", &s2, Duration::from_secs(30)).unwrap_err();
        assert_eq!(conflict.0, s1);
        assert!(conflict.1 >= 1);

        release_session_leases(&s1);
        assert!(acquire_file_lease(&proj, "src/lib.rs", &s2, Duration::from_secs(30)).is_ok());
        release_session_leases(&s2);
    }

    #[test]
    fn test_file_lease_contention_across_threads_with_shared_namespace() {
        let ns = format!("xthread_ns_{}", std::process::id());
        let proj = std::env::temp_dir().join(format!("ag_lease_xthread_{}", std::process::id()));
        let owner = format!("sess_owner_{}", std::process::id());
        set_test_lease_namespace(&ns);
        assert!(acquire_file_lease(&proj, "src/a.rs", &owner, Duration::from_secs(30)).is_ok());

        let (ns2, proj2) = (ns.clone(), proj.clone());
        let other = std::thread::spawn(move || {
            set_test_lease_namespace(&ns2);
            acquire_file_lease(&proj2, "./src\\a.rs", "sess_other_thread", Duration::from_secs(30))
        })
        .join()
        .expect("thread join");
        assert_eq!(other.unwrap_err().0, owner);
        release_session_leases(&owner);
    }

    #[cfg(windows)]
    #[test]
    fn test_file_lease_key_is_case_insensitive_on_windows() {
        let proj = std::env::temp_dir().join(format!("ag_lease_case_{}", std::process::id()));
        let upper = PathBuf::from(proj.to_string_lossy().to_uppercase());
        let s1 = format!("sess_case_a_{}", std::process::id());
        assert!(acquire_file_lease(&proj, "src/Lib.rs", &s1, Duration::from_secs(30)).is_ok());
        let conflict = acquire_file_lease(&upper, "SRC/lib.rs", "sess_case_b", Duration::from_secs(30));
        assert_eq!(conflict.unwrap_err().0, s1);
        release_session_leases(&s1);
    }

    #[test]
    fn test_release_project_leases_only_clears_target_project() {
        let proj_a = std::env::temp_dir().join(format!("ag_lease_rel_a_{}", std::process::id()));
        let proj_b = std::env::temp_dir().join(format!("ag_lease_rel_b_{}", std::process::id()));
        let ttl = Duration::from_secs(30);
        acquire_file_lease(&proj_a, "src/a.rs", "sess_1", ttl).unwrap();
        acquire_file_lease(&proj_a, "src/b.rs", "sess_2", ttl).unwrap();
        acquire_file_lease(&proj_b, "src/a.rs", "sess_1", ttl).unwrap();

        release_project_leases(&proj_a);

        assert!(acquire_file_lease(&proj_a, "src/a.rs", "sess_new", ttl).is_ok());
        assert!(acquire_file_lease(&proj_a, "src/b.rs", "sess_new", ttl).is_ok());
        assert_eq!(
            acquire_file_lease(&proj_b, "src/a.rs", "sess_other", ttl).unwrap_err().0,
            "sess_1"
        );
        release_project_leases(&proj_a);
        release_project_leases(&proj_b);
    }

    #[test]
    fn test_auto_approved_parent_lease_handoff_and_explicit_lock_protection() {
        let proj = std::env::temp_dir().join(format!("ag_lease_handoff_{}", std::process::id()));
        let ttl = Duration::from_secs(30);
        let parent = "parent_sess";
        let child1 = "child_sess_1";
        let child2 = "child_sess_2";
        let outsider = "outsider_sess";

        // 1. Parent approve_plan acquires auto_approved=true lease.
        assert!(acquire_file_lease_with_options(&proj, "src/a.rs", parent, ttl, true, None).is_ok());

        // 2. Unrelated session is still blocked by parent auto-lease.
        assert_eq!(
            acquire_file_lease_with_options(&proj, "src/a.rs", outsider, ttl, false, None)
                .unwrap_err()
                .0,
            parent
        );

        // 3. Matching delegated child immediately takes over without waiting.
        assert!(
            acquire_file_lease_with_options(&proj, "src/a.rs", child1, ttl, false, Some(parent))
                .is_ok()
        );

        // 4. Second child targeting the same file is blocked with child1 as owner.
        assert_eq!(
            acquire_file_lease_with_options(&proj, "src/a.rs", child2, ttl, false, Some(parent))
                .unwrap_err()
                .0,
            child1
        );

        // 5. Explicit parent authorize_edit upgrades auto_approved -> false, and repeat approve_plan never downgrades.
        assert!(acquire_file_lease_with_options(&proj, "src/b.rs", parent, ttl, true, None).is_ok());
        assert!(acquire_file_lease_with_options(&proj, "src/b.rs", parent, ttl, false, None).is_ok());
        assert!(acquire_file_lease_with_options(&proj, "src/b.rs", parent, ttl, true, None).is_ok());
        assert_eq!(
            acquire_file_lease_with_options(&proj, "src/b.rs", child1, ttl, false, Some(parent))
                .unwrap_err()
                .0,
            parent
        );

        release_session_leases(parent);
        release_session_leases(child1);
        release_session_leases(child2);
    }
}
