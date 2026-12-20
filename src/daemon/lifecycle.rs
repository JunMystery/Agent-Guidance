//! Daemon Client Lifecycle & Auto-Shutdown Monitor
//!
//! Monitors active IDE connections and system-wide IDE processes.
//! Keeps the singleton daemon resident in memory as long as at least one IDE is running.

use std::sync::atomic::Ordering;
use std::time::Duration;
use tracing::info;

use super::{ACTIVE_CLIENTS, CLIENT_NOTIFY};

pub const DEFAULT_IDLE_COOLDOWN_SECS: u64 = 60;
pub const DEFAULT_STARTUP_TIMEOUT_SECS: u64 = 30;
pub const DEFAULT_MAX_IDLE_COOLDOWN_SECS: u64 = 180;

pub async fn monitor_client_lifecycle(startup_timeout_secs: u64) {
    let mut sys = sysinfo::System::new();
    let cooldown_secs: u64 = std::env::var("AGENT_GUIDANCE_IDLE_TIMEOUT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_IDLE_COOLDOWN_SECS);
    let max_idle_secs: u64 = std::env::var("AGENT_GUIDANCE_MAX_IDLE_TIMEOUT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_MAX_IDLE_COOLDOWN_SECS);

    monitor_client_lifecycle_with_checker(
        startup_timeout_secs,
        cooldown_secs,
        max_idle_secs,
        || crate::daemon::has_running_ide_processes(&mut sys),
    )
    .await;
}

pub(crate) async fn monitor_client_lifecycle_with_checker<F>(
    startup_timeout_secs: u64,
    idle_cooldown_secs: u64,
    max_idle_cooldown_secs: u64,
    has_ides_fn: F,
) where
    F: FnMut() -> bool,
{
    monitor_client_lifecycle_with_durations(
        Duration::from_secs(startup_timeout_secs),
        Duration::from_secs(idle_cooldown_secs),
        Duration::from_secs(max_idle_cooldown_secs),
        Duration::from_secs(5),
        has_ides_fn,
    )
    .await;
}

async fn monitor_client_lifecycle_with_durations<F>(
    startup_limit: Duration,
    idle_limit: Duration,
    max_idle_limit: Duration,
    tick_interval: Duration,
    mut has_ides_fn: F,
) where
    F: FnMut() -> bool,
{
    let mut has_connected = false;
    let startup_started = tokio::time::Instant::now();
    let mut zero_clients_since: Option<tokio::time::Instant> = None;
    let mut zero_ides_since: Option<tokio::time::Instant> = None;
    let mut next_sleep = tick_interval;
    let mut last_ide_log = tokio::time::Instant::now();

    loop {
        tokio::select! {
            _ = tokio::time::sleep(next_sleep) => {},
            _ = CLIENT_NOTIFY.notified() => {},
        }

        let active = ACTIVE_CLIENTS.load(Ordering::SeqCst);
        if active > 0 {
            has_connected = true;
            zero_clients_since = None;
            zero_ides_since = None;
            next_sleep = tick_interval;
            continue;
        }

        let now = tokio::time::Instant::now();
        if has_connected {
            let clients_idle_start = *zero_clients_since.get_or_insert(now);
            let idle_without_clients = now.saturating_duration_since(clients_idle_start);

            if has_ides_fn() {
                zero_ides_since = None;
                if idle_without_clients >= max_idle_limit {
                    info!(
                        "Max idle cooldown reached ({:?} with 0 active client connections despite running IDE process). Shutting down daemon cleanly.",
                        max_idle_limit
                    );
                    break;
                }
                if last_ide_log.elapsed() >= Duration::from_secs(30) {
                    info!(
                        "0 active MCP client connections (idle {}s / max {}s), IDE process(es) still detected. Keeping daemon temporarily resident.",
                        idle_without_clients.as_secs(), max_idle_limit.as_secs()
                    );
                    last_ide_log = now;
                }
                let remaining = max_idle_limit.saturating_sub(idle_without_clients);
                next_sleep = tick_interval.min(remaining);
            } else {
                let ides_idle_start = *zero_ides_since.get_or_insert(now);
                let idle_without_ides = now.saturating_duration_since(ides_idle_start);
                if idle_without_ides >= idle_limit {
                    info!(
                        "No IDEs detected for {:?} (cooldown reached). Shutting down daemon cleanly.",
                        idle_limit
                    );
                    break;
                }
                let remaining = idle_limit.saturating_sub(idle_without_ides);
                next_sleep = tick_interval.min(remaining);
            }
        } else {
            let startup_elapsed = now.saturating_duration_since(startup_started);
            if startup_elapsed >= startup_limit {
                info!(
                    "No IDE client connected within startup window ({:?}). Shutting down daemon cleanly.",
                    startup_limit
                );
                break;
            }
            let remaining = startup_limit.saturating_sub(startup_elapsed);
            next_sleep = tick_interval.min(remaining);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon::{client_connected, client_disconnected};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    static TEST_MUTEX: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    #[tokio::test]
    async fn test_daemon_stays_alive_while_ide_is_running() {
        let _guard = TEST_MUTEX.lock().await;
        ACTIVE_CLIENTS.store(0, Ordering::SeqCst);
        let ide_running = Arc::new(AtomicBool::new(true));
        let ide_flag = ide_running.clone();

        let monitor_handle = tokio::spawn(async move {
            monitor_client_lifecycle_with_durations(
                Duration::from_millis(500),
                Duration::from_millis(60),
                Duration::from_millis(400),
                Duration::from_millis(15),
                move || ide_flag.load(Ordering::SeqCst),
            )
            .await;
        });

        tokio::time::sleep(Duration::from_millis(10)).await;
        client_connected();
        assert_eq!(ACTIVE_CLIENTS.load(Ordering::SeqCst), 1);

        tokio::time::sleep(Duration::from_millis(10)).await;
        client_disconnected();
        assert_eq!(ACTIVE_CLIENTS.load(Ordering::SeqCst), 0);

        // 0 active clients, but IDE is STILL RUNNING -> must stay alive before max idle (400ms)
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert!(!monitor_handle.is_finished(), "Daemon MUST stay alive while at least 1 IDE is running and max idle not reached");

        // IDE terminates -> must finish after 60ms cooldown
        ide_running.store(false, Ordering::SeqCst);
        CLIENT_NOTIFY.notify_waiters();

        let completed = tokio::time::timeout(Duration::from_millis(400), monitor_handle).await;
        assert!(completed.is_ok(), "Daemon must exit when 0 IDEs are running");
    }

    #[tokio::test]
    async fn test_daemon_multi_client_lifecycle() {
        let _guard = TEST_MUTEX.lock().await;
        ACTIVE_CLIENTS.store(0, Ordering::SeqCst);

        let monitor_handle = tokio::spawn(async {
            monitor_client_lifecycle_with_durations(
                Duration::from_millis(500),
                Duration::from_millis(60),
                Duration::from_millis(400),
                Duration::from_millis(15),
                || false,
            )
            .await;
        });

        tokio::time::sleep(Duration::from_millis(10)).await;
        client_connected();
        assert_eq!(ACTIVE_CLIENTS.load(Ordering::SeqCst), 1);
        tokio::time::sleep(Duration::from_millis(10)).await;
        client_connected();
        assert_eq!(ACTIVE_CLIENTS.load(Ordering::SeqCst), 2);

        tokio::time::sleep(Duration::from_millis(10)).await;
        client_disconnected();
        assert_eq!(ACTIVE_CLIENTS.load(Ordering::SeqCst), 1);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!monitor_handle.is_finished(), "Daemon must still run while >= 1 client is active");

        client_disconnected();
        assert_eq!(ACTIVE_CLIENTS.load(Ordering::SeqCst), 0);

        let completed = tokio::time::timeout(Duration::from_millis(400), monitor_handle).await;
        assert!(completed.is_ok(), "Monitor must exit when 0 active clients and 0 IDEs running");
    }

    #[tokio::test]
    async fn test_daemon_max_idle_cooldown_triggers_shutdown_despite_ide_running() {
        let _guard = TEST_MUTEX.lock().await;
        ACTIVE_CLIENTS.store(0, Ordering::SeqCst);

        let monitor_handle = tokio::spawn(async {
            monitor_client_lifecycle_with_durations(
                Duration::from_millis(500),
                Duration::from_millis(400),
                Duration::from_millis(60),
                Duration::from_millis(15),
                || true,
            )
            .await;
        });

        tokio::time::sleep(Duration::from_millis(10)).await;
        client_connected();
        tokio::time::sleep(Duration::from_millis(10)).await;
        client_disconnected();

        let completed = tokio::time::timeout(Duration::from_millis(400), monitor_handle).await;
        assert!(completed.is_ok(), "Daemon MUST shut down after max_idle_limit even if IDE process is running");
    }

    #[tokio::test]
    async fn test_rapid_client_notify_does_not_accelerate_timeouts() {
        let _guard = TEST_MUTEX.lock().await;
        ACTIVE_CLIENTS.store(0, Ordering::SeqCst);

        let monitor_handle = tokio::spawn(async {
            monitor_client_lifecycle_with_durations(
                Duration::from_millis(400),
                Duration::from_millis(400),
                Duration::from_millis(400),
                Duration::from_millis(15),
                || false,
            )
            .await;
        });

        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(5)).await;
            CLIENT_NOTIFY.notify_waiters();
        }

        assert!(
            !monitor_handle.is_finished(),
            "Rapid CLIENT_NOTIFY wakeups must not prematurely trigger startup timeout"
        );

        monitor_handle.abort();
    }
}
