//! Batched symbol and code chunk embedding with content-addressable caching.

use anyhow::Result;
use crate::context::db::CodeGraphDb;
use super::compute_hash;

pub const DEFAULT_EMBEDDING_MODEL_VERSION: &str = "multilingual-e5-small";
pub const CHUNK_PASSAGE_MAX_CHARS: usize = 1500;

/// Formats a symbol passage, preserving exact legacy text when parent and receiver are absent.
pub fn format_symbol_passage(
    kind: &str,
    file_path: &str,
    name: &str,
    signature: Option<&str>,
    parent: Option<&str>,
    receiver: Option<&str>,
) -> String {
    let sig_or_name = signature
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(name);
    let parent_part = parent.map(str::trim).filter(|s| !s.is_empty());
    let receiver_part = receiver.map(str::trim).filter(|s| !s.is_empty());

    match (parent_part, receiver_part) {
        (None, None) => format!("{} in {} — {}", kind, file_path, sig_or_name),
        (Some(p), None) => format!("{} in {} (in {}) — {}", kind, file_path, p, sig_or_name),
        (None, Some(r)) => format!("{} in {} (receiver {}) — {}", kind, file_path, r, sig_or_name),
        (Some(p), Some(r)) => format!(
            "{} in {} (in {}, receiver {}) — {}",
            kind, file_path, p, r, sig_or_name
        ),
    }
}

/// Formats a chunk passage capped at `CHUNK_PASSAGE_MAX_CHARS` characters.
pub fn format_chunk_passage(file_path: &str, start: usize, end: usize, text: &str) -> String {
    let truncated: String = text.chars().take(CHUNK_PASSAGE_MAX_CHARS).collect();
    format!("code in {} lines {}-{}: {}", file_path, start, end, truncated)
}

/// Resolves the active embedding model version from the loaded model, falling back to default.
pub fn active_embedding_model_version() -> String {
    crate::ml::embeddings::try_cached_model()
        .map(|m| m.model_id().to_string())
        .unwrap_or_else(|| DEFAULT_EMBEDDING_MODEL_VERSION.to_string())
}

/// Embeds symbols without vectors in batches, checking content-addressable cache first.
pub fn embed_symbols_batched(db: &CodeGraphDb, limit: usize, batch_size: usize) -> Result<usize> {
    embed_symbols_batched_inner(db, limit, batch_size, None)
}

/// Embeds symbols without vectors using an explicit model version for cache isolation.
#[cfg(test)]
pub fn embed_symbols_batched_with_model(
    db: &CodeGraphDb,
    limit: usize,
    batch_size: usize,
    model_version: &str,
) -> Result<usize> {
    embed_symbols_batched_inner(db, limit, batch_size, Some(model_version))
}

fn embed_symbols_batched_inner(
    db: &CodeGraphDb,
    limit: usize,
    batch_size: usize,
    explicit_model: Option<&str>,
) -> Result<usize> {
    let unindexed = db.get_symbols_without_vectors_with_context(limit)?;
    if unindexed.is_empty() {
        return Ok(0);
    }

    let lookup_version = explicit_model
        .map(str::to_string)
        .unwrap_or_else(active_embedding_model_version);
    let mut cache_hits = 0;
    let mut misses = Vec::new();

    for (id, name, kind, file_path, sig, parent, receiver) in unindexed {
        let passage = format_symbol_passage(
            &kind,
            &file_path,
            &name,
            sig.as_deref(),
            parent.as_deref(),
            receiver.as_deref(),
        );
        let p_hash = compute_hash(&passage);

        if let Ok(Some(cached_vec)) = db.get_cached_embedding_for_model(&p_hash, &lookup_version) {
            let _ = db.store_symbol_vector(&id, &cached_vec, &lookup_version);
            cache_hits += 1;
        } else {
            misses.push((id, p_hash, passage));
        }
    }

    if misses.is_empty() {
        return Ok(cache_hits);
    }

    let model_guard = match crate::ml::embeddings::try_cached_model() {
        Some(m) => m,
        None => return Ok(cache_hits),
    };

    let active_version = explicit_model.unwrap_or_else(|| model_guard.model_id());
    let texts: Vec<&str> = misses.iter().map(|m| m.2.as_str()).collect();
    let b_size = if batch_size == 0 { 32 } else { batch_size };
    let vectors = model_guard.embed_batch(&texts, Some("passage"), b_size)?;

    let mut fresh_embedded = 0;
    for ((id, p_hash, _), vec) in misses.iter().zip(vectors.iter()) {
        let _ = db.store_symbol_vector(id, vec, active_version);
        let _ = db.store_cached_embedding(p_hash, vec, active_version);
        fresh_embedded += 1;
    }

    Ok(cache_hits + fresh_embedded)
}

/// Embeds code chunks without vectors in batches, checking content-addressable cache first.
pub fn embed_chunks_batched(db: &CodeGraphDb, limit: usize, batch_size: usize) -> Result<usize> {
    embed_chunks_batched_inner(db, limit, batch_size, None)
}

/// Embeds code chunks without vectors using an explicit model version for cache isolation.
#[cfg(test)]
pub fn embed_chunks_batched_with_model(
    db: &CodeGraphDb,
    limit: usize,
    batch_size: usize,
    model_version: &str,
) -> Result<usize> {
    embed_chunks_batched_inner(db, limit, batch_size, Some(model_version))
}

fn embed_chunks_batched_inner(
    db: &CodeGraphDb,
    limit: usize,
    batch_size: usize,
    explicit_model: Option<&str>,
) -> Result<usize> {
    let unindexed = db.get_chunks_without_vectors(limit)?;
    if unindexed.is_empty() {
        return Ok(0);
    }

    let lookup_version = explicit_model
        .map(str::to_string)
        .unwrap_or_else(active_embedding_model_version);
    let mut cache_hits = 0;
    let mut misses = Vec::new();

    for (chunk_id, file_path, start, end, text) in unindexed {
        let passage = format_chunk_passage(&file_path, start, end, &text);
        let p_hash = compute_hash(&passage);

        if let Ok(Some(cached_vec)) = db.get_cached_embedding_for_model(&p_hash, &lookup_version) {
            let _ = db.store_chunk_vector(chunk_id, &cached_vec, &lookup_version);
            cache_hits += 1;
        } else {
            misses.push((chunk_id, p_hash, passage));
        }
    }

    if misses.is_empty() {
        return Ok(cache_hits);
    }

    let model_guard = match crate::ml::embeddings::try_cached_model() {
        Some(m) => m,
        None => return Ok(cache_hits),
    };

    let active_version = explicit_model.unwrap_or_else(|| model_guard.model_id());
    let texts: Vec<&str> = misses.iter().map(|m| m.2.as_str()).collect();
    let b_size = if batch_size == 0 { 32 } else { batch_size };
    let vectors = model_guard.embed_batch(&texts, Some("passage"), b_size)?;

    let mut fresh_embedded = 0;
    for ((chunk_id, p_hash, _), vec) in misses.iter().zip(vectors.iter()) {
        let _ = db.store_chunk_vector(*chunk_id, vec, active_version);
        let _ = db.store_cached_embedding(p_hash, vec, active_version);
        fresh_embedded += 1;
    }

    Ok(cache_hits + fresh_embedded)
}
