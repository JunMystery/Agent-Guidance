use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{OwnedRwLockWriteGuard, RwLock, Semaphore};
use tokio::time::timeout;
use tracing::{error, info};

use crate::mcp::protocol::{JsonRpcRequest, JsonRpcResponse};
use crate::mcp::router::{handle_request, is_read_only_request};
use crate::mcp::state::ServerState;

const MAX_REQUEST_WORKERS: usize = 32;
static REQUEST_WORKERS: std::sync::OnceLock<Arc<Semaphore>> = std::sync::OnceLock::new();

struct CancellationGuard {
    state: OwnedRwLockWriteGuard<ServerState>,
}

impl CancellationGuard {
    fn new(
        mut state: OwnedRwLockWriteGuard<ServerState>,
        cancellation: Arc<AtomicBool>,
        progress_token: Option<serde_json::Value>,
        progress_tx: Option<tokio::sync::mpsc::UnboundedSender<serde_json::Value>>,
    ) -> Self {
        state.set_cancellation(cancellation);
        state.set_progress_sink(progress_token, progress_tx);
        Self { state }
    }
}

impl Drop for CancellationGuard {
    fn drop(&mut self) {
        self.state.clear_cancellation();
        self.state.clear_progress_sink();
    }
}

fn configured_request_timeout_secs() -> u64 {
    std::env::var("AGENT_GUIDANCE_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|&v| v > 0)
        .unwrap_or(60)
}

async fn read_bounded_line<R: AsyncBufReadExt + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> std::io::Result<Option<Result<String, ()>>> {
    let mut buf = Vec::new();
    let mut oversized = false;
    loop {
        let avail = reader.fill_buf().await?;
        if avail.is_empty() {
            if buf.is_empty() && !oversized {
                return Ok(None);
            }
            if oversized {
                return Ok(Some(Err(())));
            }
            if buf.ends_with(b"\r") {
                buf.pop();
            }
            let s = String::from_utf8(buf)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
            return Ok(Some(Ok(s)));
        }
        if let Some(pos) = avail.iter().position(|&b| b == b'\n') {
            if oversized || buf.len() + pos > max_bytes {
                reader.consume(pos + 1);
                return Ok(Some(Err(())));
            }
            buf.extend_from_slice(&avail[..pos]);
            reader.consume(pos + 1);
            if buf.ends_with(b"\r") {
                buf.pop();
            }
            let s = String::from_utf8(buf)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
            return Ok(Some(Ok(s)));
        }
        let len = avail.len();
        if !oversized {
            if buf.len() + len > max_bytes {
                oversized = true;
                buf.clear();
                buf.shrink_to_fit();
            } else {
                buf.extend_from_slice(avail);
            }
        }
        reader.consume(len);
    }
}

/// Maximum number of pipelined lines buffered while a request is in flight.
const MAX_PENDING_LINES: usize = 64;

/// A cancel notification only applies when its `params.requestId` matches the active request.
/// Untargeted cancels are ignored so they cannot abort unrelated in-flight work.
fn is_cancel_notification_for(line: &str, active_id: Option<&serde_json::Value>) -> bool {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(line) else {
        return false;
    };
    if val.get("method").and_then(|m| m.as_str()) != Some("notifications/cancelled") {
        return false;
    }
    let Some(target_id) = val.get("params").and_then(|p| p.get("requestId")) else {
        return false;
    };
    active_id.is_some_and(|aid| aid == target_id)
}

/// Queue a pipelined line. When the queue is full the line is rejected; `Err(Some(frame))`
/// carries an overload error frame to send back when the rejected line was a request with an id.
fn enqueue_pending_line(pending: &mut VecDeque<String>, line: String) -> Result<(), Option<String>> {
    if pending.len() < MAX_PENDING_LINES {
        pending.push_back(line);
        return Ok(());
    }
    let id = serde_json::from_str::<serde_json::Value>(&line)
        .ok()
        .and_then(|v| v.get("id").filter(|id| !id.is_null()).cloned());
    Err(id.map(|id| {
        let resp = JsonRpcResponse::error(
            id,
            -32000,
            format!("Server overloaded: more than {} pipelined requests pending", MAX_PENDING_LINES),
        );
        serde_json::to_string(&resp).unwrap_or_default() + "\n"
    }))
}

async fn write_frame<W: tokio::io::AsyncWrite + Unpin>(writer: &mut W, out: &str) -> std::io::Result<()> {
    writer.write_all(out.as_bytes()).await?;
    writer.flush().await
}

type WorkerResult = (Result<serde_json::Value, (i32, String)>, String);

/// Wait (bounded) for a timed-out worker that may still hold the state write guard.
/// Returns the worker's final session id when it finished in time.
async fn drain_orphan_worker(
    orphan: Option<tokio::task::JoinHandle<WorkerResult>>,
    wait: Duration,
) -> Option<String> {
    match timeout(wait, orphan?).await {
        Ok(Ok((_, session_id))) => Some(session_id),
        Ok(Err(e)) => {
            error!("Timed-out request worker failed: {}", e);
            None
        }
        Err(_) => {
            error!("Timed-out request worker still running at disconnect");
            None
        }
    }
}

/// Release leases and persist session state at disconnect. Leases are released using the
/// session id captured outside the lock so they are never leaked when the guard is busy.
fn finalize_session(state: &RwLock<ServerState>, last_session_id: &str) {
    crate::mcp::state::locks::release_session_leases(last_session_id);
    let Ok(guard) = state.try_read() else {
        error!("Session state still locked at disconnect; state not persisted");
        return;
    };
    if guard.session_id != last_session_id {
        crate::mcp::state::locks::release_session_leases(&guard.session_id);
    }
    if let Some(ref proj_str) = guard.project_path {
        let proj = Path::new(proj_str);
        if proj.is_dir()
            && (guard.tool_calls > 0
                || !guard.modified_files.is_empty()
                || !guard.recent_tasks.is_empty()
                || guard.plan_approved)
        {
            let _ = guard.save_to_dir(proj);
        }
    }
}

async fn next_input_line<R: AsyncBufReadExt + Unpin>(
    reader: &mut R,
    pending_lines: &mut VecDeque<String>,
    max_bytes: usize,
) -> std::io::Result<Option<Result<String, ()>>> {
    if let Some(queued) = pending_lines.pop_front() {
        return Ok(Some(Ok(queued)));
    }
    read_bounded_line(reader, max_bytes).await
}

pub async fn handle_mcp_lines<R, W>(reader: R, mut writer: W)
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
    W: tokio::io::AsyncWrite + Unpin + Send,
{
    let mut reader = BufReader::new(reader);
    let client_name = std::env::var("AGENT_CLIENT_NAME").ok();
    let state = Arc::new(RwLock::new(ServerState::with_client_name(client_name)));

    // Eagerly warm up ML models in background only when running local standalone (Zero-ML Client Invariant)
    if !crate::config::current_config().server.is_remote() {
        crate::ml::embeddings::spawn_background_auto_warmup();
    }

    const MAX_LINE_BYTES: usize = 10 * 1024 * 1024;
    let request_timeout_secs = configured_request_timeout_secs();
    let mut pending_lines: VecDeque<String> = VecDeque::new();
    let mut eof_reached = false;
    let mut last_session_id = state.read().await.session_id.clone();
    let mut orphan_worker: Option<tokio::task::JoinHandle<WorkerResult>> = None;

    loop {
        let line = match if pending_lines.is_empty() && eof_reached {
            Ok(None)
        } else {
            next_input_line(&mut reader, &mut pending_lines, MAX_LINE_BYTES).await
        } {
            Ok(Some(Ok(l))) => l,
            Ok(Some(Err(()))) => {
                error!(
                    "Request line exceeded max limit of {} bytes",
                    MAX_LINE_BYTES
                );
                let err_resp = JsonRpcResponse::error(
                    serde_json::Value::Null,
                    -32600,
                    "Invalid Request: payload too large",
                );
                let out = serde_json::to_string(&err_resp).unwrap_or_default() + "\n";
                if let Err(e) = writer.write_all(out.as_bytes()).await {
                    error!("Write error: {}", e);
                    break;
                }
                if let Err(e) = writer.flush().await {
                    error!("Flush error: {}", e);
                    break;
                }
                continue;
            }
            Ok(None) => {
                info!("Client disconnected (EOF on stdio stream). Session terminated cleanly.");
                crate::mcp::mcp_logger::log_mcp(
                    crate::mcp::mcp_logger::LogLevel::Info,
                    "mcp_stdio",
                    "Client disconnected (EOF on stdio stream). Session terminated cleanly.",
                    None,
                    None,
                );
                break;
            }
            Err(e) => {
                error!("MCP read error: {}", e);
                crate::mcp::mcp_logger::log_mcp(
                    crate::mcp::mcp_logger::LogLevel::Error,
                    "mcp_stdio",
                    &format!("MCP stream read error: {}", e),
                    None,
                    None,
                );
                break;
            }
        };

        if line.trim().is_empty() {
            continue;
        }

        let request: JsonRpcRequest = match serde_json::from_str(&line) {
            Ok(req) => req,
            Err(e) => {
                error!("Invalid JSON-RPC request: {}", e);
                let err_resp = JsonRpcResponse::error(
                    serde_json::Value::Null,
                    -32700,
                    format!("Parse error: {}", e),
                );
                let out = serde_json::to_string(&err_resp).unwrap_or_default() + "\n";
                if let Err(e) = writer.write_all(out.as_bytes()).await {
                    error!("Write error: {}", e);
                    break;
                }
                if let Err(e) = writer.flush().await {
                    error!("Flush error: {}", e);
                    break;
                }
                continue;
            }
        };

        if request.jsonrpc != "2.0" {
            error!("Unsupported JSON-RPC version: {}", request.jsonrpc);
            if let Some(id) = request.id {
                let err_resp = JsonRpcResponse::error(
                    id,
                    -32600,
                    format!(
                        "Invalid Request: jsonrpc must be '2.0', got '{}'",
                        request.jsonrpc
                    ),
                );
                let out = serde_json::to_string(&err_resp).unwrap_or_default() + "\n";
                if let Err(e) = writer.write_all(out.as_bytes()).await {
                    error!("Write error: {}", e);
                    break;
                }
                if let Err(e) = writer.flush().await {
                    error!("Flush error: {}", e);
                    break;
                }
            }
            continue;
        }

        let req_id = request.id.clone();
        let request_method = request.method.clone();
        let timeout_method = request_method.clone();
        let request_params = request.params;
        let cancellation = Arc::new(AtomicBool::new(false));
        let worker_cancellation = cancellation.clone();

        // Keep synchronous parsing, filesystem, indexing, and ML work off Tokio's I/O workers.
        let worker_pool = REQUEST_WORKERS
            .get_or_init(|| Arc::new(Semaphore::new(MAX_REQUEST_WORKERS)))
            .clone();
        let permit = match timeout(
            Duration::from_secs(request_timeout_secs),
            worker_pool.acquire_owned(),
        )
        .await
        {
            Ok(Ok(permit)) => permit,
            Ok(Err(_)) => {
                error!("Request worker pool closed");
                continue;
            }
            Err(_) => {
                error!(
                    "Request worker pool wait exceeded {}s",
                    request_timeout_secs
                );
                if let Some(id) = req_id.clone() {
                    let resp =
                        JsonRpcResponse::error(id, -32000, "Request worker pool is saturated");
                    let out = serde_json::to_string(&resp).unwrap_or_default() + "\n";
                    let _ = writer.write_all(out.as_bytes()).await;
                    let _ = writer.flush().await;
                }
                continue;
            }
        };

        // Classify read-only requests for telemetry; execute all requests on the live connection
        // state so AST cache, micro-rule dedup, auth tips, token counters, timeout, progress, and
        // mid-request cancellation are always preserved.
        let is_read_only = is_read_only_request(&request_method, &request_params);
        let state_guard = match timeout(
            Duration::from_secs(request_timeout_secs),
            state.clone().write_owned(),
        )
        .await
        {
            Ok(guard) => guard,
            Err(_) => {
                drop(permit);
                error!(
                    "Request state lock wait exceeded {}s (read_only={}): {}",
                    request_timeout_secs, is_read_only, timeout_method
                );
                if let Some(id) = req_id {
                    let resp = JsonRpcResponse::error(
                        id,
                        -32000,
                        format!(
                            "Server state busy: previous request exceeded {}s timeout",
                            request_timeout_secs
                        ),
                    );
                    let out = serde_json::to_string(&resp).unwrap_or_default() + "\n";
                    let _ = writer.write_all(out.as_bytes()).await;
                    let _ = writer.flush().await;
                }
                continue;
            }
        };

        let progress_token = if req_id.is_some() {
            request_params
                .as_ref()
                .and_then(|p| p.get("_meta"))
                .and_then(|m| m.get("progressToken"))
                .filter(|v| v.is_string() || v.is_number())
                .cloned()
        } else {
            None
        };
        let (ptx, mut prx) = if progress_token.is_some() {
            let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };

        let mut join_handle = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let started = Instant::now();
            let mut guard =
                CancellationGuard::new(state_guard, worker_cancellation, progress_token, ptx);
            let res = if guard.state.is_cancelled() {
                Err((-32000, "Request cancelled".to_string()))
            } else {
                handle_request(&request_method, request_params, &mut guard.state)
            };
            info!(
                method = %request_method,
                elapsed_ms = started.elapsed().as_millis() as u64,
                "MCP request completed"
            );
            (res, guard.state.session_id.clone())
        });

        let sleep = tokio::time::sleep(Duration::from_secs(request_timeout_secs));
        tokio::pin!(sleep);
        let mut timed_out = false;
        let mut write_failed = false;
        let mut join_outcome = None;

        loop {
            tokio::select! {
                res = &mut join_handle => {
                    join_outcome = Some(res);
                    break;
                }
                read_res = async {
                    if eof_reached {
                        std::future::pending().await
                    } else {
                        read_bounded_line(&mut reader, MAX_LINE_BYTES).await
                    }
                } => {
                    match read_res {
                        Ok(Some(Ok(next_line))) => {
                            if is_cancel_notification_for(&next_line, req_id.as_ref()) {
                                cancellation.store(true, Ordering::Relaxed);
                            } else if !next_line.trim().is_empty()
                                && let Err(Some(frame)) = enqueue_pending_line(&mut pending_lines, next_line)
                                && write_frame(&mut writer, &frame).await.is_err()
                            {
                                write_failed = true;
                                break;
                            }
                        }
                        Ok(Some(Err(()))) => {
                            let err_resp = JsonRpcResponse::error(
                                serde_json::Value::Null,
                                -32600,
                                "Invalid Request: payload too large",
                            );
                            let out = serde_json::to_string(&err_resp).unwrap_or_default() + "\n";
                            if writer.write_all(out.as_bytes()).await.is_err()
                                || writer.flush().await.is_err()
                            {
                                write_failed = true;
                                break;
                            }
                        }
                        Ok(None) | Err(_) => {
                            eof_reached = true;
                        }
                    }
                }
                Some(notif) = async {
                    match prx.as_mut() {
                        Some(rx) => rx.recv().await,
                        None => std::future::pending().await,
                    }
                } => {
                    let out = serde_json::to_string(&notif).unwrap_or_default() + "\n";
                    if let Err(e) = writer.write_all(out.as_bytes()).await {
                        error!("Write error: {}", e);
                        write_failed = true;
                        break;
                    }
                    if let Err(e) = writer.flush().await {
                        error!("Flush error: {}", e);
                        write_failed = true;
                        break;
                    }
                }
                _ = &mut sleep => {
                    timed_out = true;
                    break;
                }
            }
        }
        if write_failed {
            cancellation.store(true, Ordering::Relaxed);
            if join_outcome.is_none() {
                orphan_worker = Some(join_handle);
            }
            break;
        }
        if !timed_out {
            if let Some(ref mut rx) = prx {
                while let Ok(notif) = rx.try_recv() {
                    let out = serde_json::to_string(&notif).unwrap_or_default() + "\n";
                    if writer.write_all(out.as_bytes()).await.is_err()
                        || writer.flush().await.is_err()
                    {
                        write_failed = true;
                        break;
                    }
                }
            }
            if write_failed {
                break;
            }
        }

        let result = if timed_out {
            cancellation.store(true, Ordering::Relaxed);
            // Retain the still-running worker so disconnect handling can wait for it.
            orphan_worker = Some(join_handle);
            error!(
                "Request timed out after {}s: {}",
                request_timeout_secs, timeout_method
            );
            if let Some(id) = req_id {
                let resp = JsonRpcResponse::error(
                    id,
                    -32000,
                    format!("Request timed out after {}s", request_timeout_secs),
                );
                let out = serde_json::to_string(&resp).unwrap_or_default() + "\n";
                let _ = writer.write_all(out.as_bytes()).await;
                let _ = writer.flush().await;
            }
            continue;
        } else {
            match join_outcome {
                Some(Ok((res, session_id))) => {
                    // This worker held the lock after any earlier orphan, so it is authoritative.
                    orphan_worker = None;
                    last_session_id = session_id;
                    res
                }
                Some(Err(e)) => Err((-32000, format!("Request worker failed: {}", e))),
                None => Err((-32000, "Request worker terminated without result".to_string())),
            }
        };

        match result {
            Ok(resp_value) => {
                if let Some(id) = req_id {
                    let resp = JsonRpcResponse::success(id, resp_value);
                    let out = serde_json::to_string(&resp).unwrap_or_default() + "\n";
                    if let Err(e) = writer.write_all(out.as_bytes()).await {
                        error!("Write error: {}", e);
                        break;
                    }
                    if let Err(e) = writer.flush().await {
                        error!("Flush error: {}", e);
                        break;
                    }
                }
            }
            Err((code, msg)) => {
                if let Some(id) = req_id {
                    let resp = JsonRpcResponse::error(id, code, msg);
                    let out = serde_json::to_string(&resp).unwrap_or_default() + "\n";
                    if let Err(e) = writer.write_all(out.as_bytes()).await {
                        error!("Write error: {}", e);
                        break;
                    }
                    if let Err(e) = writer.flush().await {
                        error!("Flush error: {}", e);
                        break;
                    }
                }
            }
        }
    }

    if let Some(session_id) = drain_orphan_worker(orphan_worker, Duration::from_secs(5)).await {
        last_session_id = session_id;
    }
    finalize_session(&state, &last_session_id);
    crate::mcp::db::logger::flush_usage_logs();
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    #[tokio::test]
    async fn test_handler_ignores_notification_errors_and_updates_state_for_reads() {
        let (client_tx, server_rx) = tokio::io::duplex(4096);
        let (server_tx, client_rx) = tokio::io::duplex(4096);

        let handle = tokio::spawn(async move {
            handle_mcp_lines(server_rx, server_tx).await;
        });

        let mut writer = client_tx;
        let mut reader = BufReader::new(client_rx).lines();

        // 1. Notification with wrong jsonrpc version (id: None) -> MUST NOT emit error response
        writer
            .write_all(b"{\"jsonrpc\":\"1.0\",\"method\":\"ping\"}\n")
            .await
            .unwrap();
        // 2. Notification with unknown method (id: None) -> MUST NOT emit error response
        writer
            .write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/unknown\"}\n")
            .await
            .unwrap();
        // 3. Real request with id: 1 -> first response MUST be id: 1
        writer
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n")
            .await
            .unwrap();
        // 4. Read-only resource read + gate check still runs cleanly on live ServerState
        writer
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"resources/read\",\"params\":{\"uri\":\"agent-guidance://system/edit-allowed\"}}\n")
            .await
            .unwrap();
        writer.flush().await.unwrap();
        drop(writer);

        let line1 = reader.next_line().await.unwrap().unwrap();
        let val1: serde_json::Value = serde_json::from_str(&line1).unwrap();
        assert_eq!(val1["id"], 1);
        assert!(val1.get("result").is_some());

        let line2 = reader.next_line().await.unwrap().unwrap();
        let val2: serde_json::Value = serde_json::from_str(&line2).unwrap();
        assert_eq!(val2["id"], 2);
        assert!(val2.get("result").is_some());

        assert!(reader.next_line().await.unwrap().is_none());
        handle.await.unwrap();
    }

    #[tokio::test]
    async fn test_handler_emits_progress_notifications_before_response() {
        let temp_dir = std::env::temp_dir().join(format!("ag_progress_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(temp_dir.join("src")).unwrap();
        std::fs::write(temp_dir.join("src").join("lib.rs"), "pub fn ping() {}\n").unwrap();

        let (client_tx, server_rx) = tokio::io::duplex(8192);
        let (server_tx, client_rx) = tokio::io::duplex(8192);

        let handle = tokio::spawn(async move {
            handle_mcp_lines(server_rx, server_tx).await;
        });

        let mut writer = client_tx;
        let mut reader = BufReader::new(client_rx).lines();

        let init_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        });
        let tp_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "task_pipeline",
                "arguments": {
                    "task": "reindex test project",
                    "project_path": temp_dir.to_str().unwrap(),
                    "phase": "build",
                    "is_minor": true
                }
            }
        });
        let reindex_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "_meta": { "progressToken": "tok-reindex-1" },
                "name": "project_context",
                "arguments": {
                    "operation": "reindex",
                    "project_path": temp_dir.to_str().unwrap()
                }
            }
        });

        writer.write_all(format!("{}\n{}\n{}\n", init_req, tp_req, reindex_req).as_bytes()).await.unwrap();
        writer.flush().await.unwrap();
        drop(writer);

        let mut saw_progress = false;
        let mut saw_response = false;
        while let Some(line) = reader.next_line().await.unwrap() {
            let val: serde_json::Value = serde_json::from_str(&line).unwrap();
            if val.get("method").and_then(|m| m.as_str()) == Some("notifications/progress") {
                assert_eq!(val["params"]["progressToken"], "tok-reindex-1");
                assert!(!saw_response, "Progress notifications must arrive before final response");
                saw_progress = true;
            } else if val.get("id") == Some(&serde_json::json!(3)) {
                assert!(val.get("result").is_some());
                saw_response = true;
            }
        }
        assert!(saw_progress, "Expected at least one notifications/progress frame");
        assert!(saw_response, "Expected final JSON-RPC response for id 3");

        handle.await.unwrap();
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_cancel_matching_and_pending_line_queue_cap() {
        let req_1 = serde_json::json!(1);
        let req_2 = serde_json::json!(2);
        let targeted = r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}}"#;
        let untargeted = r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{}}"#;
        let other = r#"{"jsonrpc":"2.0","id":3,"method":"ping"}"#;

        assert!(is_cancel_notification_for(targeted, Some(&req_1)));
        assert!(!is_cancel_notification_for(targeted, Some(&req_2)));
        assert!(!is_cancel_notification_for(untargeted, Some(&req_1)));
        assert!(!is_cancel_notification_for(other, Some(&req_1)));

        let mut pending = VecDeque::new();
        for i in 0..MAX_PENDING_LINES {
            let line = format!(r#"{{"jsonrpc":"2.0","id":{},"method":"ping"}}"#, i);
            assert!(enqueue_pending_line(&mut pending, line).is_ok());
        }
        let overflow = r#"{"jsonrpc":"2.0","id":"x","method":"ping"}"#.to_string();
        let frame = enqueue_pending_line(&mut pending, overflow).unwrap_err().unwrap();
        let val: serde_json::Value = serde_json::from_str(frame.trim()).unwrap();
        assert_eq!(val["id"], "x");
        assert_eq!(val["error"]["code"], -32000);
        let notif = r#"{"jsonrpc":"2.0","method":"notifications/x"}"#.to_string();
        assert_eq!(enqueue_pending_line(&mut pending, notif), Err(None));
        assert_eq!(pending.len(), MAX_PENDING_LINES);
    }

    #[test]
    fn test_finalize_session_releases_leases_even_when_state_locked() {
        use crate::mcp::state::locks::acquire_file_lease;
        let proj = std::env::temp_dir().join(format!("ag_finalize_lease_{}", std::process::id()));
        let owner = format!("sess_finalize_a_{}", std::process::id());
        let other = format!("sess_finalize_b_{}", std::process::id());
        let ttl = Duration::from_secs(30);
        assert!(acquire_file_lease(&proj, "src/lib.rs", &owner, ttl).is_ok());

        let state = Arc::new(RwLock::new(ServerState::default()));
        let _held = state.clone().try_write_owned().unwrap();
        // Guard held by a timed-out worker: leases must still be released, without blocking.
        finalize_session(&state, &owner);
        assert!(acquire_file_lease(&proj, "src/lib.rs", &other, ttl).is_ok());
        crate::mcp::state::locks::release_session_leases(&other);
    }
}
