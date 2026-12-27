//! Batched symbol and code chunk embedding with content-addressable caching.

use anyhow::Result;
use std::path::Path;
use crate::context::db::CodeGraphDb;
use crate::ml::embeddings::code_model::{active_code_embedding_model_id, try_code_embedding_model};
use super::compute_hash;

pub const DEFAULT_EMBEDDING_MODEL_VERSION: &str =
    crate::ml::embeddings::model::DEFAULT_EMBEDDING_MODEL_ID;
pub const CHUNK_PASSAGE_MAX_CHARS: usize = 1500;

/// Splits `snake_case`, `camelCase`, and acronym boundaries (`HTTPServer` -> `http server`).
pub fn split_identifier_words(ident: &str) -> String {
    let chars: Vec<char> = ident.chars().collect();
    let mut out = String::with_capacity(ident.len() + 8);
    for (i, &c) in chars.iter().enumerate() {
        if c == '_' || c == '-' || c == '.' || c == ':' {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
            continue;
        }
        if c.is_ascii_uppercase() {
            let prev = i.checked_sub(1).map(|j| chars[j]);
            let next = chars.get(i + 1).copied();
            let prev_lower_or_digit = prev.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit());
            let prev_upper = prev.is_some_and(|p| p.is_ascii_uppercase());
            let next_lower = next.is_some_and(|n| n.is_ascii_lowercase());
            if !out.is_empty() && !out.ends_with(' ') && (prev_lower_or_digit || (prev_upper && next_lower)) {
                out.push(' ');
            }
            out.push(c.to_ascii_lowercase());
        } else if c.is_ascii_lowercase() {
            let prev_digit = i.checked_sub(1).is_some_and(|j| chars[j].is_ascii_digit());
            if !out.is_empty() && !out.ends_with(' ') && prev_digit {
                out.push(' ');
            }
            out.push(c);
        } else {
            out.push(c.to_ascii_lowercase());
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Formats a symbol passage with optional context fields.
#[cfg(test)]
pub fn format_symbol_passage(
    kind: &str,
    file_path: &str,
    name: &str,
    signature: Option<&str>,
    parent: Option<&str>,
    receiver: Option<&str>,
) -> String {
    format_symbol_passage_enriched(kind, file_path, name, signature, parent, receiver, None, &[])
}

/// Formats an enriched symbol passage including split identifier tokens, doc comment, and top callees.
#[allow(clippy::too_many_arguments)]
pub fn format_symbol_passage_enriched(
    kind: &str,
    file_path: &str,
    name: &str,
    signature: Option<&str>,
    parent: Option<&str>,
    receiver: Option<&str>,
    doc_comment: Option<&str>,
    callees: &[String],
) -> String {
    let sig_or_name = signature
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(name);
    let parent_part = parent.map(str::trim).filter(|s| !s.is_empty());
    let receiver_part = receiver.map(str::trim).filter(|s| !s.is_empty());

    let mut out = match (parent_part, receiver_part) {
        (None, None) => format!("{} in {} — {}", kind, file_path, sig_or_name),
        (Some(p), None) => format!("{} in {} (in {}) — {}", kind, file_path, p, sig_or_name),
        (None, Some(r)) => format!("{} in {} (receiver {}) — {}", kind, file_path, r, sig_or_name),
        (Some(p), Some(r)) => format!(
            "{} in {} (in {}, receiver {}) — {}",
            kind, file_path, p, r, sig_or_name
        ),
    };
    let words = split_identifier_words(name);
    if !words.is_empty() && words != name.to_ascii_lowercase() {
        out.push_str(&format!(" | terms: {words}"));
    }
    if let Some(doc) = doc_comment.map(str::trim).filter(|s| !s.is_empty()) {
        let clipped: String = doc.chars().take(400).collect();
        out.push_str(&format!(" | doc: {}", clipped.trim()));
    }
    if !callees.is_empty() {
        out.push_str(&format!(" | calls: {}", callees.join(", ")));
    }
    out
}

/// Formats a chunk passage capped at `CHUNK_PASSAGE_MAX_CHARS` characters.
pub fn format_chunk_passage(file_path: &str, start: usize, end: usize, text: &str) -> String {
    let truncated: String = text.chars().take(CHUNK_PASSAGE_MAX_CHARS).collect();
    format!("code in {} lines {}-{}: {}", file_path, start, end, truncated)
}

/// Resolves the active embedding model version from the remote server or loaded local model.
pub fn active_embedding_model_version() -> String {
    if crate::config::is_remote_mode() {
        return crate::client::remote_active_embedding_model_id()
            .unwrap_or_else(|| DEFAULT_EMBEDDING_MODEL_VERSION.to_string());
    }
    crate::ml::embeddings::try_cached_model()
        .map(|m| m.model_id().to_string())
        .unwrap_or_else(|| DEFAULT_EMBEDDING_MODEL_VERSION.to_string())
}

fn resolve_lookup_version(proj_path: Option<&Path>, explicit_model: Option<&str>) -> String {
    if let Some(m) = explicit_model {
        return m.to_string();
    }
    // Zero-ML thin client: ignore local `[ml]` ONNX overrides when running against a remote GPU worker.
    if crate::config::is_remote_mode() {
        return active_embedding_model_version();
    }
    match proj_path {
        Some(p) => active_code_embedding_model_id(p),
        None => active_embedding_model_version(),
    }
}

fn run_embed_batch(
    proj_path: Option<&Path>,
    texts: &[&str],
    batch_size: usize,
) -> Result<Option<(String, Vec<Vec<f32>>)>> {
    if crate::config::is_remote_mode() {
        let client = crate::client::default_client();
        return match client.embed_texts(texts, "passage") {
            Ok((model_id, vectors)) => {
                if vectors.len() != texts.len()
                    || vectors.iter().any(|v| v.is_empty() || v.iter().any(|x| !x.is_finite()))
                {
                    tracing::warn!("Remote embed returned invalid vector batch; skipping SQLite write");
                    Ok(None)
                } else {
                    Ok(Some((model_id, vectors)))
                }
            }
            Err(e) => {
                tracing::warn!("Remote embed failed: {}", e);
                Ok(None)
            }
        };
    }
    let b_size = if batch_size == 0 { 32 } else { batch_size };
    if let Some(p) = proj_path
        && let Some(code_model) = try_code_embedding_model(p)
    {
        let _permit = crate::ml::bg_embed_queue().acquire();
        let vectors = code_model.embed_batch(texts, Some("passage"), b_size)?;
        return Ok(Some((code_model.model_id().to_string(), vectors)));
    }
    let Some(model_guard) = crate::ml::embeddings::try_cached_model() else {
        return Ok(None);
    };
    let _permit = crate::ml::bg_embed_queue().acquire();
    let vectors = model_guard.embed_batch(texts, Some("passage"), b_size)?;
    Ok(Some((model_guard.model_id().to_string(), vectors)))
}

/// Embeds symbols without vectors in batches, checking content-addressable cache first.
#[cfg(test)]
pub fn embed_symbols_batched(db: &CodeGraphDb, limit: usize, batch_size: usize) -> Result<usize> {
    embed_symbols_batched_inner(db, None, limit, batch_size, None)
}

/// Embeds symbols using project-specific `[ml]` ONNX config (falling back to primary model).
pub fn embed_symbols_batched_for_project(
    db: &CodeGraphDb,
    proj_path: &Path,
    limit: usize,
    batch_size: usize,
) -> Result<usize> {
    embed_symbols_batched_inner(db, Some(proj_path), limit, batch_size, None)
}

/// Embeds symbols without vectors using an explicit model version for cache isolation.
#[cfg(test)]
pub fn embed_symbols_batched_with_model(
    db: &CodeGraphDb,
    limit: usize,
    batch_size: usize,
    model_version: &str,
) -> Result<usize> {
    embed_symbols_batched_inner(db, None, limit, batch_size, Some(model_version))
}

fn embed_symbols_batched_inner(
    db: &CodeGraphDb,
    proj_path: Option<&Path>,
    limit: usize,
    batch_size: usize,
    explicit_model: Option<&str>,
) -> Result<usize> {
    let lookup_version = resolve_lookup_version(proj_path, explicit_model);
    let unindexed = if proj_path.is_some() || explicit_model.is_some() {
        db.get_symbols_without_vectors_for_model(limit, &lookup_version)?
    } else {
        db.get_symbols_without_vectors_with_context(limit)?
    };
    embed_symbol_rows(db, proj_path, unindexed, &lookup_version, batch_size, explicit_model)
}

struct InvalidateOnDrop<'a> {
    db: &'a CodeGraphDb,
    table: &'static str,
    dirty: bool,
}

impl Drop for InvalidateOnDrop<'_> {
    fn drop(&mut self) {
        if self.dirty {
            self.db.invalidate_vector_cache(self.table);
        }
    }
}

fn embed_symbol_rows(
    db: &CodeGraphDb,
    proj_path: Option<&Path>,
    unindexed: Vec<crate::context::db::vectors::SymbolWithContextRow>,
    lookup_version: &str,
    batch_size: usize,
    explicit_model: Option<&str>,
) -> Result<usize> {
    if unindexed.is_empty() {
        return Ok(0);
    }

    let mut cache_hits = 0;
    let mut inv_guard = InvalidateOnDrop {
        db,
        table: "symbol_vectors",
        dirty: false,
    };
    let mut misses = Vec::new();

    let id_refs: Vec<&str> = unindexed.iter().map(|r| r.0.as_str()).collect();
    let callees_map = db.get_top_callees_for_symbols(&id_refs, 5).unwrap_or_default();

    for (id, name, kind, file_path, sig, parent, receiver, doc_comment) in unindexed {
        let callees = callees_map.get(&id).map(Vec::as_slice).unwrap_or(&[]);
        let passage = format_symbol_passage_enriched(
            &kind,
            &file_path,
            &name,
            sig.as_deref(),
            parent.as_deref(),
            receiver.as_deref(),
            doc_comment.as_deref(),
            callees,
        );
        let p_hash = compute_hash(&passage);

        if let Ok(Some(cached_vec)) = db.get_cached_embedding_for_model(&p_hash, lookup_version) {
            if db.store_symbol_vector_no_invalidate(&id, &cached_vec, lookup_version).is_ok() {
                inv_guard.dirty = true;
            }
            cache_hits += 1;
        } else {
            misses.push((id, p_hash, passage));
        }
    }

    if misses.is_empty() {
        if cache_hits > 0 {
            let active_version = explicit_model.unwrap_or(lookup_version);
            let _ = db.purge_stale_model_vectors(active_version);
        }
        return Ok(cache_hits);
    }

    let texts: Vec<&str> = misses.iter().map(|m| m.2.as_str()).collect();
    let Some((detected_version, vectors)) = run_embed_batch(proj_path, &texts, batch_size)? else {
        return Ok(cache_hits);
    };
    let active_version = explicit_model.unwrap_or(&detected_version);
    if !vectors.is_empty()
        && let Ok(purged) = db.purge_stale_model_vectors(active_version)
        && purged > 0
    {
        tracing::info!(
            model = %active_version,
            purged,
            "Purged stale vectors from previous embedding model"
        );
    }

    let mut fresh_embedded = 0;
    for ((id, p_hash, _), vec) in misses.iter().zip(vectors.iter()) {
        if db.store_symbol_vector_no_invalidate(id, vec, active_version).is_ok() {
            inv_guard.dirty = true;
        }
        let _ = db.store_cached_embedding(p_hash, vec, active_version);
        fresh_embedded += 1;
    }

    Ok(cache_hits + fresh_embedded)
}

/// Embeds code chunks without vectors in batches, checking content-addressable cache first.
#[cfg(test)]
pub fn embed_chunks_batched(db: &CodeGraphDb, limit: usize, batch_size: usize) -> Result<usize> {
    embed_chunks_batched_inner(db, None, limit, batch_size, None)
}

/// Embeds chunks using project-specific `[ml]` ONNX config (falling back to primary model).
pub fn embed_chunks_batched_for_project(
    db: &CodeGraphDb,
    proj_path: &Path,
    limit: usize,
    batch_size: usize,
) -> Result<usize> {
    embed_chunks_batched_inner(db, Some(proj_path), limit, batch_size, None)
}

/// Embeds code chunks without vectors using an explicit model version for cache isolation.
#[cfg(test)]
pub fn embed_chunks_batched_with_model(
    db: &CodeGraphDb,
    limit: usize,
    batch_size: usize,
    model_version: &str,
) -> Result<usize> {
    embed_chunks_batched_inner(db, None, limit, batch_size, Some(model_version))
}

fn embed_chunks_batched_inner(
    db: &CodeGraphDb,
    proj_path: Option<&Path>,
    limit: usize,
    batch_size: usize,
    explicit_model: Option<&str>,
) -> Result<usize> {
    let lookup_version = resolve_lookup_version(proj_path, explicit_model);
    let unindexed = if proj_path.is_some() || explicit_model.is_some() {
        db.get_chunks_without_vectors_for_model(limit, &lookup_version)?
    } else {
        db.get_chunks_without_vectors(limit)?
    };
    embed_chunk_rows(db, proj_path, unindexed, &lookup_version, batch_size, explicit_model)
}

fn embed_chunk_rows(
    db: &CodeGraphDb,
    proj_path: Option<&Path>,
    unindexed: Vec<crate::context::db::vectors::ChunkWithoutVectorRow>,
    lookup_version: &str,
    batch_size: usize,
    explicit_model: Option<&str>,
) -> Result<usize> {
    if unindexed.is_empty() {
        return Ok(0);
    }

    let mut cache_hits = 0;
    let mut inv_guard = InvalidateOnDrop {
        db,
        table: "chunk_vectors",
        dirty: false,
    };
    let mut misses = Vec::new();

    for (chunk_id, file_path, start, end, text) in unindexed {
        let passage = format_chunk_passage(&file_path, start, end, &text);
        let p_hash = compute_hash(&passage);

        if let Ok(Some(cached_vec)) = db.get_cached_embedding_for_model(&p_hash, lookup_version) {
            if db.store_chunk_vector_no_invalidate(chunk_id, &cached_vec, lookup_version).is_ok() {
                inv_guard.dirty = true;
            }
            cache_hits += 1;
        } else {
            misses.push((chunk_id, p_hash, passage));
        }
    }

    if misses.is_empty() {
        if cache_hits > 0 {
            let active_version = explicit_model.unwrap_or(lookup_version);
            let _ = db.purge_stale_model_vectors(active_version);
        }
        return Ok(cache_hits);
    }

    let texts: Vec<&str> = misses.iter().map(|m| m.2.as_str()).collect();
    let Some((detected_version, vectors)) = run_embed_batch(proj_path, &texts, batch_size)? else {
        return Ok(cache_hits);
    };
    let active_version = explicit_model.unwrap_or(&detected_version);
    if !vectors.is_empty()
        && let Ok(purged) = db.purge_stale_model_vectors(active_version)
        && purged > 0
    {
        tracing::info!(
            model = %active_version,
            purged,
            "Purged stale chunk vectors from previous embedding model"
        );
    }

    let mut fresh_embedded = 0;
    for ((chunk_id, p_hash, _), vec) in misses.iter().zip(vectors.iter()) {
        if db.store_chunk_vector_no_invalidate(*chunk_id, vec, active_version).is_ok() {
            inv_guard.dirty = true;
        }
        let _ = db.store_cached_embedding(p_hash, vec, active_version);
        fresh_embedded += 1;
    }

    Ok(cache_hits + fresh_embedded)
}

/// Embeds symbols and chunks for recently modified priority files before general backlog.
pub fn embed_priority_files_for_project(
    db: &CodeGraphDb,
    proj_path: &Path,
    files: &[String],
    batch_size: usize,
) -> Result<usize> {
    embed_priority_files_inner(db, Some(proj_path), files, batch_size, None)
}

/// Embeds symbols and chunks for priority files using an explicit model version.
#[cfg(test)]
pub fn embed_priority_files_with_model(
    db: &CodeGraphDb,
    files: &[String],
    batch_size: usize,
    model_version: &str,
) -> Result<usize> {
    embed_priority_files_inner(db, None, files, batch_size, Some(model_version))
}

fn embed_priority_files_inner(
    db: &CodeGraphDb,
    proj_path: Option<&Path>,
    files: &[String],
    batch_size: usize,
    explicit_model: Option<&str>,
) -> Result<usize> {
    if files.is_empty() {
        return Ok(0);
    }
    let lookup_version = resolve_lookup_version(proj_path, explicit_model);
    let syms = db.get_symbols_without_vectors_for_files(files, 512, &lookup_version)?;
    let sym_count = embed_symbol_rows(db, proj_path, syms, &lookup_version, batch_size, explicit_model)?;
    let chunks = db.get_chunks_without_vectors_for_files(files, 512, &lookup_version)?;
    let chunk_count = embed_chunk_rows(db, proj_path, chunks, &lookup_version, batch_size, explicit_model)?;
    Ok(sym_count + chunk_count)
}
