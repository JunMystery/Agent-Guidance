//! Batched symbol and code chunk embedding with content-addressable caching.

use anyhow::Result;
use std::path::Path;
use crate::context::db::CodeGraphDb;
use crate::ml::embeddings::code_model::{active_code_embedding_model_id, try_code_embedding_model};
use super::compute_hash;

pub const DEFAULT_EMBEDDING_MODEL_VERSION: &str =
    crate::ml::embeddings::model::DEFAULT_EMBEDDING_MODEL_ID;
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

fn resolve_lookup_version(proj_path: Option<&Path>, explicit_model: Option<&str>) -> String {
    if let Some(m) = explicit_model {
        return m.to_string();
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
    let mut wrote_any = false;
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

        if let Ok(Some(cached_vec)) = db.get_cached_embedding_for_model(&p_hash, lookup_version) {
            if db.store_symbol_vector_no_invalidate(&id, &cached_vec, lookup_version).is_ok() {
                wrote_any = true;
            }
            cache_hits += 1;
        } else {
            misses.push((id, p_hash, passage));
        }
    }

    if misses.is_empty() {
        if wrote_any {
            db.invalidate_vector_cache("symbol_vectors");
        }
        return Ok(cache_hits);
    }

    let texts: Vec<&str> = misses.iter().map(|m| m.2.as_str()).collect();
    let Some((detected_version, vectors)) = run_embed_batch(proj_path, &texts, batch_size)? else {
        if wrote_any {
            db.invalidate_vector_cache("symbol_vectors");
        }
        return Ok(cache_hits);
    };
    let active_version = explicit_model.unwrap_or(&detected_version);

    let mut fresh_embedded = 0;
    for ((id, p_hash, _), vec) in misses.iter().zip(vectors.iter()) {
        if db.store_symbol_vector_no_invalidate(id, vec, active_version).is_ok() {
            wrote_any = true;
        }
        let _ = db.store_cached_embedding(p_hash, vec, active_version);
        fresh_embedded += 1;
    }
    if wrote_any {
        db.invalidate_vector_cache("symbol_vectors");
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
    let mut wrote_any = false;
    let mut misses = Vec::new();

    for (chunk_id, file_path, start, end, text) in unindexed {
        let passage = format_chunk_passage(&file_path, start, end, &text);
        let p_hash = compute_hash(&passage);

        if let Ok(Some(cached_vec)) = db.get_cached_embedding_for_model(&p_hash, lookup_version) {
            if db.store_chunk_vector_no_invalidate(chunk_id, &cached_vec, lookup_version).is_ok() {
                wrote_any = true;
            }
            cache_hits += 1;
        } else {
            misses.push((chunk_id, p_hash, passage));
        }
    }

    if misses.is_empty() {
        if wrote_any {
            db.invalidate_vector_cache("chunk_vectors");
        }
        return Ok(cache_hits);
    }

    let texts: Vec<&str> = misses.iter().map(|m| m.2.as_str()).collect();
    let Some((detected_version, vectors)) = run_embed_batch(proj_path, &texts, batch_size)? else {
        if wrote_any {
            db.invalidate_vector_cache("chunk_vectors");
        }
        return Ok(cache_hits);
    };
    let active_version = explicit_model.unwrap_or(&detected_version);

    let mut fresh_embedded = 0;
    for ((chunk_id, p_hash, _), vec) in misses.iter().zip(vectors.iter()) {
        if db.store_chunk_vector_no_invalidate(*chunk_id, vec, active_version).is_ok() {
            wrote_any = true;
        }
        let _ = db.store_cached_embedding(p_hash, vec, active_version);
        fresh_embedded += 1;
    }
    if wrote_any {
        db.invalidate_vector_cache("chunk_vectors");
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
