//! Persistent per-project LSP client pool with didOpen/didChange lifecycle management.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::client::LspClient;
use super::detect::LspServerConfig;
use super::protocol::path_to_uri;

const MAX_POOLED_SERVERS: usize = 4;
const IDLE_TTL: Duration = Duration::from_secs(300);
const MAX_OPEN_DOC_BYTES: u64 = 2 * 1024 * 1024;

type PoolMap = HashMap<(PathBuf, String), Arc<Mutex<PooledLspEntry>>>;

static LSP_POOL: OnceLock<Mutex<PoolMap>> = OnceLock::new();

pub(crate) struct PooledLspEntry {
    pub(crate) client: LspClient,
    pub(crate) config: LspServerConfig,
    pub(crate) opened_docs: HashMap<String, i32>,
    pub(crate) last_used: Instant,
}

fn pool_map() -> &'static Mutex<PoolMap> {
    LSP_POOL.get_or_init(|| Mutex::new(HashMap::new()))
}

fn canonical_project_key(proj_path: &Path) -> PathBuf {
    proj_path
        .canonicalize()
        .unwrap_or_else(|_| proj_path.to_path_buf())
}

pub(crate) fn language_id_for_path(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match ext.as_str() {
        "rs" => "rust",
        "ts" => "typescript",
        "tsx" => "typescriptreact",
        "js" | "mjs" | "cjs" => "javascript",
        "jsx" => "javascriptreact",
        "py" | "pyw" => "python",
        "go" => "go",
        "java" => "java",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hxx" => "cpp",
        "cs" => "csharp",
        _ => "plaintext",
    }
}

fn read_bounded_file(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path)
        .map_err(|e| format!("Failed to stat {:?}: {}", path, e))?;
    if meta.len() > MAX_OPEN_DOC_BYTES {
        return Err(format!(
            "File {:?} exceeds {} byte LSP open limit",
            path, MAX_OPEN_DOC_BYTES
        ));
    }
    std::fs::read_to_string(path)
        .map_err(|e| format!("Failed to read {:?}: {}", path, e))
}

fn sweep_idle_and_dead(map: &mut PoolMap, evicted: &mut Vec<Arc<Mutex<PooledLspEntry>>>) {
    let mut to_remove = Vec::new();
    for (key, arc) in map.iter() {
        if let Ok(mut entry) = arc.try_lock()
            && (entry.last_used.elapsed() > IDLE_TTL || !entry.client.is_alive())
        {
            to_remove.push(key.clone());
        }
    }
    for key in to_remove {
        if let Some(removed) = map.remove(&key) {
            evicted.push(removed);
        }
    }
}

fn evict_lru_if_full(map: &mut PoolMap, evicted: &mut Vec<Arc<Mutex<PooledLspEntry>>>) {
    while map.len() >= MAX_POOLED_SERVERS {
        let oldest = map
            .iter()
            .filter_map(|(k, arc)| {
                arc.try_lock().ok().map(|e| (k.clone(), e.last_used))
            })
            .min_by_key(|(_, ts)| *ts)
            .map(|(k, _)| k);
        match oldest {
            Some(k) => {
                if let Some(removed) = map.remove(&k) {
                    evicted.push(removed);
                }
            }
            None => break,
        }
    }
}

fn evict_pool_key(key: &(PathBuf, String), target: &Arc<Mutex<PooledLspEntry>>) {
    let removed = {
        let mut map = pool_map().lock().unwrap_or_else(|e| e.into_inner());
        if map.get(key).is_some_and(|cur| Arc::ptr_eq(cur, target)) {
            map.remove(key)
        } else {
            None
        }
    };
    drop(removed);
}

fn get_or_start_entry(
    canon_proj: &Path,
    config: &LspServerConfig,
) -> Result<Arc<Mutex<PooledLspEntry>>, String> {
    let key = (canon_proj.to_path_buf(), config.name.clone());
    {
        let mut evicted = Vec::new();
        let existing = {
            let mut map = pool_map().lock().unwrap_or_else(|e| e.into_inner());
            sweep_idle_and_dead(&mut map, &mut evicted);
            map.get(&key).map(Arc::clone)
        };
        drop(evicted);
        if let Some(entry_arc) = existing {
            return Ok(entry_arc);
        }
    }

    let client = LspClient::start(config, canon_proj)?;
    let entry = Arc::new(Mutex::new(PooledLspEntry {
        client,
        config: config.clone(),
        opened_docs: HashMap::new(),
        last_used: Instant::now(),
    }));

    let mut evicted = Vec::new();
    let winner = {
        let mut map = pool_map().lock().unwrap_or_else(|e| e.into_inner());
        sweep_idle_and_dead(&mut map, &mut evicted);
        if let Some(existing) = map.get(&key) {
            Some(Arc::clone(existing))
        } else {
            evict_lru_if_full(&mut map, &mut evicted);
            map.insert(key, Arc::clone(&entry));
            None
        }
    };
    drop(evicted);
    if let Some(existing) = winner {
        drop(entry);
        return Ok(existing);
    }
    Ok(entry)
}

pub(crate) fn ensure_doc_opened(entry: &mut PooledLspEntry, doc_path: &Path) -> Result<String, String> {
    let uri = path_to_uri(doc_path);
    if let Some(existing_key) = find_matching_uri_key(&entry.opened_docs, &uri) {
        return Ok(existing_key);
    }
    let text = read_bounded_file(doc_path)?;
    let lang_id = language_id_for_path(doc_path);
    entry.client.did_open(&uri, lang_id, 1, &text)?;
    entry.opened_docs.insert(uri.clone(), 1);
    Ok(uri)
}

/// Executes an LSP query on a pooled server session, ensuring `didOpen` was sent.
pub fn with_pooled_client<T, F>(
    proj_path: &Path,
    config: &LspServerConfig,
    doc_path: &Path,
    op: F,
) -> Result<(String, T), String>
where
    F: FnOnce(&mut LspClient, &str) -> Result<T, String>,
{
    let canon_proj = canonical_project_key(proj_path);
    let key = (canon_proj.clone(), config.name.clone());
    let entry_arc = get_or_start_entry(&canon_proj, config)?;

    let mut entry = entry_arc
        .lock()
        .map_err(|_| "Pooled LSP entry lock poisoned".to_string())?;

    if !entry.client.is_alive() {
        match LspClient::start(&entry.config, &canon_proj) {
            Ok(client) => {
                entry.client = client;
                entry.opened_docs.clear();
            }
            Err(err) => {
                drop(entry);
                evict_pool_key(&key, &entry_arc);
                return Err(err);
            }
        }
    }

    let uri = match ensure_doc_opened(&mut entry, doc_path) {
        Ok(uri) => uri,
        Err(err) => {
            let dead = !entry.client.is_alive();
            drop(entry);
            if dead {
                evict_pool_key(&key, &entry_arc);
            }
            return Err(err);
        }
    };
    let server_name = entry.client.server_name.clone();
    let res = op(&mut entry.client, &uri);
    entry.last_used = Instant::now();

    if res.is_err() && !entry.client.is_alive() {
        drop(entry);
        evict_pool_key(&key, &entry_arc);
    }

    res.map(|val| (server_name, val))
}

fn uri_matches(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

fn uri_starts_with(uri: &str, prefix: &str) -> bool {
    if cfg!(windows) {
        uri.get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    } else {
        uri.starts_with(prefix)
    }
}

fn find_matching_uri_key(opened_docs: &HashMap<String, i32>, target_uri: &str) -> Option<String> {
    if opened_docs.contains_key(target_uri) {
        return Some(target_uri.to_string());
    }
    opened_docs
        .keys()
        .find(|k| uri_matches(k, target_uri))
        .cloned()
}

pub(crate) fn sync_entry_document(
    entry: &mut PooledLspEntry,
    doc_path: &Path,
    uri: &str,
) {
    if doc_path.is_file() {
        let Some(key) = find_matching_uri_key(&entry.opened_docs, uri) else {
            return;
        };
        if let Ok(text) = read_bounded_file(doc_path)
            && let Some(ver) = entry.opened_docs.get_mut(&key)
        {
            *ver += 1;
            let next_ver = *ver;
            let _ = entry.client.did_change(&key, next_ver, &text);
            let _ = entry.client.did_save(&key);
            entry.last_used = Instant::now();
        }
        return;
    }

    let dir_prefix = format!("{}/", uri.trim_end_matches('/'));
    let close_uris: Vec<String> = entry
        .opened_docs
        .keys()
        .filter(|u| uri_matches(u, uri) || uri_starts_with(u, &dir_prefix))
        .cloned()
        .collect();
    for close_uri in close_uris {
        entry.opened_docs.remove(&close_uri);
        let _ = entry.client.did_close(&close_uri);
        entry.last_used = Instant::now();
    }
}

/// Synchronizes all currently opened documents across pooled LSP sessions for `proj_path`.
pub fn sync_all_open_docs_for_project(proj_path: &Path) {
    let canon_proj = canonical_project_key(proj_path);
    let entries: Vec<Arc<Mutex<PooledLspEntry>>> = {
        let map = pool_map().lock().unwrap_or_else(|e| e.into_inner());
        map.iter()
            .filter(|((p, _), _)| p == &canon_proj)
            .map(|(_, arc)| Arc::clone(arc))
            .collect()
    };
    for arc in entries {
        if let Ok(mut entry) = arc.lock() {
            let open_uris: Vec<String> = entry.opened_docs.keys().cloned().collect();
            for uri in open_uris {
                let rel = super::protocol::uri_to_rel_path(&uri, &canon_proj);
                let doc_path = if Path::new(&rel).is_absolute() {
                    PathBuf::from(&rel)
                } else {
                    canon_proj.join(&rel)
                };
                sync_entry_document(&mut entry, &doc_path, &uri);
            }
        }
    }
}

/// Notifies any active pooled LSP session for `proj_path` that `rel_path` changed or was deleted.
pub fn notify_file_changed(proj_path: &Path, rel_path: &str) {
    let clean_rel = rel_path
        .trim()
        .trim_start_matches(['/', '\\'])
        .replace('\\', "/");
    if clean_rel.is_empty() {
        return;
    }
    let canon_proj = canonical_project_key(proj_path);
    let entries: Vec<Arc<Mutex<PooledLspEntry>>> = {
        let map = pool_map().lock().unwrap_or_else(|e| e.into_inner());
        map.iter()
            .filter(|((p, _), _)| p == &canon_proj)
            .map(|(_, arc)| Arc::clone(arc))
            .collect()
    };
    if entries.is_empty() {
        return;
    }

    let doc_path = canon_proj.join(&clean_rel);
    let uri = path_to_uri(&doc_path);
    for arc in entries {
        if let Ok(mut entry) = arc.lock() {
            sync_entry_document(&mut entry, &doc_path, &uri);
        }
    }
}

#[cfg(test)]
pub(crate) fn insert_test_entry(proj_path: &Path, server_name: &str, entry: PooledLspEntry) {
    let canon_proj = canonical_project_key(proj_path);
    let mut map = pool_map().lock().unwrap_or_else(|e| e.into_inner());
    map.insert(
        (canon_proj, server_name.to_string()),
        Arc::new(Mutex::new(entry)),
    );
}

#[cfg(test)]
pub(crate) fn pool_len_for_test() -> usize {
    pool_map().lock().unwrap_or_else(|e| e.into_inner()).len()
}

#[cfg(test)]
pub(crate) fn clear_pool() {
    let drained: Vec<_> = {
        let mut map = pool_map().lock().unwrap_or_else(|e| e.into_inner());
        map.drain().collect()
    };
    drop(drained);
}
