use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{OwnedRwLockWriteGuard, RwLock, Semaphore};
use tokio::time::timeout;
use tracing::{error, info};

use crate::mcp::protocol::{JsonRpcRequest, JsonRpcResponse};
use crate::mcp::router::{handle_request, is_read_only_request};
use crate::mcp::state::ServerState;
use crate::mcp::state::sessions::{SessionKey, SessionRegistry};

use super::handler::{
    MAX_LINE_BYTES, WorkerResult, enqueue_pending_line, is_cancel_notification_for,
    read_bounded_line,
};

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

pub(super) struct DispatchCtx<'a, R, W> {
    pub reader: &'a mut R,
    pub writer: &'a mut W,
    pub conn_id: u64,
    pub default_session_id: &'a mut String,
    pub workspace_roots: &'a mut Vec<String>,
    pub client_name: &'a mut Option<String>,
    pub touched_sessions: &'a mut HashSet<SessionKey>,
    pub pending_lines: &'a mut VecDeque<String>,
    pub eof_reached: &'a mut bool,
    pub last_session_id: &'a mut String,
    pub orphan_worker: &'a mut Option<tokio::task::JoinHandle<WorkerResult>>,
    pub request_timeout_secs: u64,
}

fn extract_request_session_id(method: &str, params: &Option<serde_json::Value>) -> Option<String> {
    let p = params.as_ref()?;
    let raw = if method == "initialize" {
        p.get("sessionId")
            .or_else(|| p.get("session_id"))
            .or_else(|| p.get("conversationId"))
            .or_else(|| p.get("conversation_id"))
            .or_else(|| p.get("chatId"))
            .or_else(|| p.get("chat_id"))
            .or_else(|| p.get("clientInfo").and_then(|c| c.get("id")))
    } else if method == "tools/call" {
        let args = p.get("arguments")?;
        args.get("conversation_id")
            .or_else(|| args.get("session_id"))
            .or_else(|| args.get("chat_id"))
    } else {
        None
    }?;
    let trimmed = raw.as_str()?.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn extract_request_project_path(method: &str, params: &Option<serde_json::Value>) -> Option<String> {
    if method != "tools/call" {
        return None;
    }
    let raw = params
        .as_ref()?
        .get("arguments")?
        .get("project_path")?
        .as_str()?
        .trim();
    (!raw.is_empty() && raw != ".").then(|| raw.to_string())
}

fn is_explicit_session_switch(method: &str, params: &Option<serde_json::Value>) -> bool {
    if method != "tools/call" {
        return false;
    }
    let Some(p) = params.as_ref() else { return false };
    p.get("name").and_then(|n| n.as_str()) == Some("session_continuity")
        && p.get("arguments")
            .and_then(|a| a.get("operation"))
            .and_then(|o| o.as_str())
            == Some("switch")
}

fn capture_connection_metadata(
    method: &str,
    params: &Option<serde_json::Value>,
    req_sid: Option<&str>,
    default_session_id: &mut String,
    workspace_roots: &mut Vec<String>,
    client_name: &mut Option<String>,
) {
    let Some(p) = params.as_ref() else { return };
    if method == "initialize" {
        let mut seed = ServerState::new();
        seed.set_roots_from_initialize(p);
        if !seed.workspace_roots.is_empty() {
            *workspace_roots = seed.workspace_roots;
        }
        if let Some(name) = p.get("clientInfo").and_then(|c| c.get("name")).and_then(|n| n.as_str()) {
            *client_name = Some(name.to_string());
        }
        if let Some(sid) = req_sid {
            *default_session_id = sid.to_string();
        }
    } else if method == "client/connect"
        && let Some(name) = p.get("name").and_then(|n| n.as_str())
    {
        *client_name = Some(name.to_string());
    }
}

pub(super) async fn write_json_response<W: AsyncWrite + Unpin>(
    writer: &mut W,
    resp: &JsonRpcResponse,
) -> std::io::Result<()> {
    let out = serde_json::to_string(resp).unwrap_or_default() + "\n";
    writer.write_all(out.as_bytes()).await?;
    writer.flush().await
}

async fn write_error_if_id<W: AsyncWrite + Unpin>(
    writer: &mut W,
    req_id: Option<serde_json::Value>,
    code: i32,
    msg: String,
) {
    if let Some(id) = req_id {
        let _ = write_json_response(writer, &JsonRpcResponse::error(id, code, msg)).await;
    }
}

async fn drain_progress_notifications<W: AsyncWrite + Unpin>(
    writer: &mut W,
    prx: Option<&mut tokio::sync::mpsc::UnboundedReceiver<serde_json::Value>>,
) -> bool {
    let Some(rx) = prx else {
        return true;
    };
    while let Ok(notif) = rx.try_recv() {
        let out = serde_json::to_string(&notif).unwrap_or_default() + "\n";
        if writer.write_all(out.as_bytes()).await.is_err() || writer.flush().await.is_err() {
            return false;
        }
    }
    true
}

async fn acquire_worker_and_state<W: AsyncWrite + Unpin>(
    writer: &mut W,
    state: &Arc<RwLock<ServerState>>,
    req_id: &Option<serde_json::Value>,
    method: &str,
    params: &Option<serde_json::Value>,
    timeout_secs: u64,
) -> Option<(tokio::sync::OwnedSemaphorePermit, OwnedRwLockWriteGuard<ServerState>)> {
    // Keep synchronous parsing, filesystem, indexing, and ML work off Tokio's I/O workers.
    let worker_pool = REQUEST_WORKERS
        .get_or_init(|| Arc::new(Semaphore::new(MAX_REQUEST_WORKERS)))
        .clone();
    let permit = match timeout(Duration::from_secs(timeout_secs), worker_pool.acquire_owned()).await {
        Ok(Ok(permit)) => permit,
        Ok(Err(_)) => {
            error!("Request worker pool closed");
            return None;
        }
        Err(_) => {
            error!("Request worker pool wait exceeded {}s", timeout_secs);
            write_error_if_id(writer, req_id.clone(), -32000, "Request worker pool is saturated".into()).await;
            return None;
        }
    };
    // Execute all requests on the live connection state so AST cache, micro-rule dedup,
    // auth tips, token counters, timeout, progress, and mid-request cancellation stay exact.
    let is_read_only = is_read_only_request(method, params);
    match timeout(Duration::from_secs(timeout_secs), state.clone().write_owned()).await {
        Ok(guard) => Some((permit, guard)),
        Err(_) => {
            drop(permit);
            error!(
                "Request state lock wait exceeded {}s (read_only={}): {}",
                timeout_secs, is_read_only, method
            );
            write_error_if_id(
                writer,
                req_id.clone(),
                -32000,
                format!("Server state busy: previous request exceeded {}s timeout", timeout_secs),
            )
            .await;
            None
        }
    }
}

fn spawn_request_worker(
    permit: tokio::sync::OwnedSemaphorePermit,
    state_guard: OwnedRwLockWriteGuard<ServerState>,
    cancellation: Arc<AtomicBool>,
    progress_token: Option<serde_json::Value>,
    ptx: Option<tokio::sync::mpsc::UnboundedSender<serde_json::Value>>,
    method: String,
    params: Option<serde_json::Value>,
) -> tokio::task::JoinHandle<WorkerResult> {
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let started = Instant::now();
        let mut guard = CancellationGuard::new(state_guard, cancellation, progress_token, ptx);
        let res = if guard.state.is_cancelled() {
            Err((-32000, "Request cancelled".to_string()))
        } else {
            handle_request(&method, params, &mut guard.state)
        };
        info!(
            method = %method,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "MCP request completed"
        );
        (res, guard.state.session_id.clone())
    })
}

/// Returns `false` when the client writer fails and the session loop should terminate.
pub(super) async fn dispatch_request<R, W>(ctx: &mut DispatchCtx<'_, R, W>, request: JsonRpcRequest) -> bool
where
    R: AsyncBufReadExt + Unpin,
    W: AsyncWrite + Unpin,
{
    let req_id = request.id;
    let request_method = request.method;
    let timeout_method = request_method.clone();
    let request_params = request.params;

    let explicit_switch = is_explicit_session_switch(&request_method, &request_params);
    let req_sid = extract_request_session_id(&request_method, &request_params);
    if let Some(ref sid) = req_sid
        && !ServerState::is_valid_session_id(sid)
    {
        write_error_if_id(
            ctx.writer,
            req_id,
            -32602,
            format!(
                "Invalid session_id '{}': must contain only safe identifier characters without path separators or '..'.",
                sid
            ),
        )
        .await;
        return true;
    }
    capture_connection_metadata(
        &request_method,
        &request_params,
        req_sid.as_deref(),
        ctx.default_session_id,
        ctx.workspace_roots,
        ctx.client_name,
    );

    // Route explicit switch directly to the requested session slot so the previous session entry stays intact.
    let proj_hint = extract_request_project_path(&request_method, &request_params);
    let fallback_sid = if req_sid.is_none() && request_method == "tools/call" && !explicit_switch {
        SessionRegistry::global()
            .resolve_unique_connection_session(ctx.conn_id, proj_hint.as_deref())
    } else {
        None
    };
    let target_sid = req_sid
        .as_deref()
        .or(fallback_sid.as_deref())
        .unwrap_or(ctx.default_session_id.as_str());
    let (session_key, state_arc) = SessionRegistry::global().get_or_create(
        ctx.conn_id,
        target_sid,
        proj_hint.as_deref(),
        ctx.workspace_roots,
        ctx.client_name.as_deref(),
    );
    ctx.touched_sessions.insert(session_key);

    let Some((permit, state_guard)) = acquire_worker_and_state(
        ctx.writer,
        &state_arc,
        &req_id,
        &request_method,
        &request_params,
        ctx.request_timeout_secs,
    )
    .await
    else {
        return true;
    };

    let progress_token = req_id.as_ref().and_then(|_| {
        request_params
            .as_ref()
            .and_then(|p| p.get("_meta"))
            .and_then(|m| m.get("progressToken"))
            .filter(|v| v.is_string() || v.is_number())
            .cloned()
    });
    let (ptx, mut prx) = if progress_token.is_some() {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        (Some(tx), Some(rx))
    } else {
        (None, None)
    };
    let cancellation = Arc::new(AtomicBool::new(false));
    let mut join_handle = spawn_request_worker(
        permit,
        state_guard,
        cancellation.clone(),
        progress_token,
        ptx,
        request_method,
        request_params,
    );

    let sleep = tokio::time::sleep(Duration::from_secs(ctx.request_timeout_secs));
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
                if *ctx.eof_reached {
                    std::future::pending().await
                } else {
                    read_bounded_line(ctx.reader, MAX_LINE_BYTES).await
                }
            } => {
                match read_res {
                    Ok(Some(Ok(next_line))) => {
                        if is_cancel_notification_for(&next_line, req_id.as_ref()) {
                            cancellation.store(true, Ordering::Relaxed);
                        } else if !next_line.trim().is_empty()
                            && let Err(Some(frame)) = enqueue_pending_line(ctx.pending_lines, next_line)
                            && super::handler::write_frame(ctx.writer, &frame).await.is_err()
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
                        if write_json_response(ctx.writer, &err_resp).await.is_err() {
                            write_failed = true;
                            break;
                        }
                    }
                    Ok(None) | Err(_) => *ctx.eof_reached = true,
                }
            }
            Some(notif) = async {
                match prx.as_mut() {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                let out = serde_json::to_string(&notif).unwrap_or_default() + "\n";
                if super::handler::write_frame(ctx.writer, &out).await.is_err() {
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
            *ctx.orphan_worker = Some(join_handle);
        }
        return false;
    }
    if timed_out {
        cancellation.store(true, Ordering::Relaxed);
        *ctx.orphan_worker = Some(join_handle);
        error!("Request timed out after {}s: {}", ctx.request_timeout_secs, timeout_method);
        write_error_if_id(
            ctx.writer,
            req_id,
            -32000,
            format!("Request timed out after {}s", ctx.request_timeout_secs),
        )
        .await;
        return true;
    }
    if !drain_progress_notifications(ctx.writer, prx.as_mut()).await {
        return false;
    }

    let result = match join_outcome {
        Some(Ok((res, session_id))) => {
            *ctx.orphan_worker = None;
            if explicit_switch && res.is_ok() {
                *ctx.default_session_id = session_id.clone();
            }
            *ctx.last_session_id = session_id;
            res
        }
        Some(Err(e)) => Err((-32000, format!("Request worker failed: {}", e))),
        None => Err((-32000, "Request worker terminated without result".to_string())),
    };
    if let Some(id) = req_id {
        let resp = match result {
            Ok(resp_value) => JsonRpcResponse::success(id, resp_value),
            Err((code, msg)) => JsonRpcResponse::error(id, code, msg),
        };
        if let Err(e) = write_json_response(ctx.writer, &resp).await {
            error!("Write/flush error: {}", e);
            return false;
        }
    }
    true
}
