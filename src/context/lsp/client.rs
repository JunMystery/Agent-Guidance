//! Stdio LSP client with timeout protection and JSON-RPC dispatch.

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

use super::detect::LspServerConfig;
use super::protocol::{decode_message, encode_message, path_to_uri, LspLocation};

const DEFAULT_INIT_TIMEOUT_MS: u64 = 5_000;
const DEFAULT_QUERY_TIMEOUT_MS: u64 = 3_000;

pub(crate) fn resolve_lsp_timeout(default_ms: u64) -> Duration {
    let ms = std::env::var("AGENT_GUIDANCE_LSP_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(|v| v.clamp(500, 30_000))
        .unwrap_or(default_ms);
    Duration::from_millis(ms)
}

/// Active client session with an LSP server process.
pub struct LspClient {
    child: Option<Child>,
    writer: Box<dyn Write + Send>,
    rx: Receiver<Value>,
    next_id: u64,
    pub server_name: String,
    query_timeout: Duration,
    disconnected: bool,
}

impl LspClient {
    /// Launches the language server and performs the standard initialize handshake.
    pub fn start(config: &LspServerConfig, proj_path: &Path) -> Result<Self, String> {
        let mut child = Command::new(&config.command)
            .args(&config.args)
            .current_dir(proj_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Failed to spawn {}: {}", config.command, e))?;

        let stdin = child.stdin.take().ok_or("Failed to open child stdin")?;
        let mut stdout = child.stdout.take().ok_or("Failed to open child stdout")?;

        let (tx, rx) = channel::<Value>();
        const MAX_STDOUT_BUF_BYTES: usize = 4 * 1024 * 1024;
        std::thread::spawn(move || {
            let mut buf = Vec::with_capacity(4096);
            let mut temp = [0u8; 2048];
            loop {
                match stdout.read(&mut temp) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if buf.len() + n > MAX_STDOUT_BUF_BYTES {
                            break;
                        }
                        buf.extend_from_slice(&temp[..n]);
                        while let Some((val, consumed)) = decode_message(&buf) {
                            let _ = tx.send(val);
                            buf.drain(..consumed);
                        }
                    }
                }
            }
        });

        let mut client = Self {
            child: Some(child),
            writer: Box::new(stdin),
            rx,
            next_id: 1,
            server_name: config.name.clone(),
            query_timeout: resolve_lsp_timeout(DEFAULT_QUERY_TIMEOUT_MS),
            disconnected: false,
        };

        // Handshake: initialize
        let root_uri = path_to_uri(proj_path);
        let init_params = json!({
            "processId": std::process::id(),
            "rootUri": root_uri,
            "capabilities": {}
        });

        let _ = client.call(
            "initialize",
            init_params,
            resolve_lsp_timeout(DEFAULT_INIT_TIMEOUT_MS),
        )?;

        // Handshake: initialized notification
        let notif = json!({
            "jsonrpc": "2.0",
            "method": "initialized",
            "params": {}
        });
        client.send_raw(&notif)?;

        Ok(client)
    }

    #[cfg(test)]
    pub(crate) fn from_io(
        server_name: impl Into<String>,
        writer: Box<dyn Write + Send>,
        rx: Receiver<Value>,
        query_timeout: Duration,
    ) -> Self {
        Self {
            child: None,
            writer,
            rx,
            next_id: 1,
            server_name: server_name.into(),
            query_timeout,
            disconnected: false,
        }
    }

    /// Returns whether the backing child process is still running.
    pub fn is_alive(&mut self) -> bool {
        if self.disconnected {
            return false;
        }
        match &mut self.child {
            Some(c) => matches!(c.try_wait(), Ok(None)),
            None => true,
        }
    }

    /// Sends a raw JSON-RPC payload without awaiting a response.
    fn send_raw(&mut self, payload: &Value) -> Result<(), String> {
        let encoded = encode_message(payload);
        if let Err(e) = self.writer.write_all(&encoded).and_then(|_| self.writer.flush()) {
            self.disconnected = true;
            return Err(format!("Failed to write to LSP stdin: {}", e));
        }
        Ok(())
    }

    /// Notifies the language server that a document has been opened.
    pub fn did_open(
        &mut self,
        uri: &str,
        language_id: &str,
        version: i32,
        text: &str,
    ) -> Result<(), String> {
        let notif = json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "languageId": language_id,
                    "version": version,
                    "text": text
                }
            }
        });
        self.send_raw(&notif)
    }

    /// Notifies the language server of full-document changes on an opened file.
    pub fn did_change(&mut self, uri: &str, version: i32, text: &str) -> Result<(), String> {
        let notif = json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "version": version
                },
                "contentChanges": [{ "text": text }]
            }
        });
        self.send_raw(&notif)
    }

    /// Notifies the language server that an opened document was saved.
    pub fn did_save(&mut self, uri: &str) -> Result<(), String> {
        let notif = json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didSave",
            "params": {
                "textDocument": { "uri": uri }
            }
        });
        self.send_raw(&notif)
    }

    /// Notifies the language server that a document was closed or removed.
    pub fn did_close(&mut self, uri: &str) -> Result<(), String> {
        let notif = json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didClose",
            "params": {
                "textDocument": { "uri": uri }
            }
        });
        self.send_raw(&notif)
    }

    /// Dispatches a JSON-RPC request and awaits the corresponding response within `timeout`.
    pub fn call(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let req_id = self.next_id;
        self.next_id += 1;

        let req = json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "method": method,
            "params": params
        });

        self.send_raw(&req)?;

        let deadline = std::time::Instant::now() + timeout;
        while std::time::Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            match self.rx.recv_timeout(remaining.min(Duration::from_millis(100))) {
                Ok(msg) => {
                    if msg.get("id").and_then(|id| id.as_u64()) == Some(req_id) {
                        if let Some(err) = msg.get("error") {
                            return Err(format!("LSP error: {}", err));
                        }
                        return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    self.disconnected = true;
                    return Err(format!("LSP server '{}' exited unexpectedly", self.server_name));
                }
            }
        }

        Err(format!("LSP request '{}' timed out after {:?}", method, timeout))
    }

    /// Queries all references of a symbol at the given document coordinates.
    pub fn find_references(&mut self, uri: &str, line: u32, character: u32) -> Result<Vec<LspLocation>, String> {
        let params = json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": character },
            "context": { "includeDeclaration": true }
        });

        let res = self.call("textDocument/references", params, self.query_timeout)?;
        parse_locations(&res)
    }

    /// Queries the definition of a symbol at the given document coordinates.
    pub fn goto_definition(&mut self, uri: &str, line: u32, character: u32) -> Result<Vec<LspLocation>, String> {
        let params = json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": character }
        });

        let res = self.call("textDocument/definition", params, self.query_timeout)?;
        parse_locations(&res)
    }

    /// Queries the type definition of a symbol at the given document coordinates.
    pub fn goto_type_definition(&mut self, uri: &str, line: u32, character: u32) -> Result<Vec<LspLocation>, String> {
        let params = json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": character }
        });

        let res = self.call("textDocument/typeDefinition", params, self.query_timeout)?;
        parse_locations(&res)
    }
}

impl Drop for LspClient {
    fn drop(&mut self) {
        let mut exited_gracefully = false;
        if !self.disconnected {
            let shutdown = json!({
                "jsonrpc": "2.0",
                "id": self.next_id,
                "method": "shutdown",
                "params": Value::Null
            });
            let _ = self.send_raw(&shutdown);
            let exit = json!({
                "jsonrpc": "2.0",
                "method": "exit",
                "params": Value::Null
            });
            exited_gracefully = self.send_raw(&exit).is_ok();
        }
        if let Some(mut child) = self.child.take() {
            if exited_gracefully {
                for _ in 0..5 {
                    if matches!(child.try_wait(), Ok(Some(_))) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn parse_locations(val: &Value) -> Result<Vec<LspLocation>, String> {
    if val.is_null() {
        return Ok(Vec::new());
    }
    if let Some(arr) = val.as_array() {
        let mut locs = Vec::new();
        for item in arr {
            if let Ok(loc) = serde_json::from_value::<LspLocation>(item.clone()) {
                locs.push(loc);
            }
        }
        Ok(locs)
    } else if let Ok(single) = serde_json::from_value::<LspLocation>(val.clone()) {
        Ok(vec![single])
    } else {
        Ok(Vec::new())
    }
}
