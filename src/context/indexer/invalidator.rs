//! Write-Through AST Invalidator & Targeted JIT File Synchronization.

use anyhow::Result;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::context::db::CodeGraphDb;
use crate::context::indexer::{compute_hash, IncrementalIndexer, MAX_INDEXABLE_BYTES};

#[derive(Debug, Clone, Default)]
pub struct FileInvalidationReport {
    pub rel_path: String,
    pub is_dirty: bool,
    pub reindexed: bool,
    pub symbols_extracted: usize,
    pub edges_created: usize,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct BatchSyncOutcome {
    pub reports: Vec<FileInvalidationReport>,
    pub changed_files: Vec<String>,
    pub deferred_full_cross_edges: bool,
}

fn normalize_rel_path(rel_path: &str) -> String {
    rel_path
        .trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_start_matches('/')
        .to_string()
}

fn is_unsafe_rel_path(clean_path: &str) -> bool {
    if clean_path.is_empty() || clean_path.contains('\0') {
        return true;
    }
    Path::new(clean_path)
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
}

fn is_file_dirty_with_db(db: &CodeGraphDb, project_path: &Path, clean_path: &str) -> bool {
    if is_unsafe_rel_path(clean_path) || crate::context::exclusion::is_excluded_path(clean_path) {
        return false;
    }

    let full_path = project_path.join(clean_path);
    if !full_path.exists() {
        return db.get_file_metadata(clean_path).ok().flatten().is_some();
    }

    let Ok(metadata) = std::fs::metadata(&full_path) else {
        return false;
    };
    let disk_size = metadata.len();
    if (disk_size as usize) > MAX_INDEXABLE_BYTES {
        return false;
    }

    match db.get_file_metadata(clean_path) {
        Ok(Some((cached_hash, cached_size, _cached_mod))) => {
            if cached_size != disk_size {
                return true;
            }
            match std::fs::read_to_string(&full_path) {
                Ok(content) => compute_hash(&content) != cached_hash,
                Err(_) => false,
            }
        }
        Ok(None) | Err(_) => true,
    }
}

/// Fast check whether a file on disk has changed compared to SQLite index.
#[cfg(test)]
pub fn is_file_dirty(project_path: &Path, rel_path: &str) -> bool {
    let clean_path = normalize_rel_path(rel_path);
    if is_unsafe_rel_path(&clean_path) || crate::context::exclusion::is_excluded_path(&clean_path) {
        return false;
    }
    let full_path = project_path.join(&clean_path);
    let Ok(db) = CodeGraphDb::open_for_project(project_path) else {
        return full_path.exists();
    };
    is_file_dirty_with_db(&db, project_path, &clean_path)
}

/// Synchronously invalidates and re-indexes a single file using scoped cross-edge refresh.
pub fn invalidate_and_sync_file(
    project_path: &Path,
    rel_path: &str,
) -> Result<FileInvalidationReport> {
    let clean_path = normalize_rel_path(rel_path);
    if is_unsafe_rel_path(&clean_path) || crate::context::exclusion::is_excluded_path(&clean_path) {
        return Ok(FileInvalidationReport {
            rel_path: clean_path,
            ..Default::default()
        });
    }
    let outcome = sync_dirty_files_batch_no_refresh(project_path, std::slice::from_ref(&clean_path))?;
    if !outcome.changed_files.is_empty() || outcome.deferred_full_cross_edges {
        crate::context::watcher::spawn_background_graph_refresh_with_options(
            project_path,
            None,
            &outcome.changed_files,
            outcome.deferred_full_cross_edges,
        );
    }
    Ok(outcome.reports.into_iter().next().unwrap_or(FileInvalidationReport {
        rel_path: clean_path,
        ..Default::default()
    }))
}

/// Batch syncs multiple dirty files (e.g. from session dirty queue or rollback).
pub fn sync_dirty_files(
    project_path: &Path,
    rel_paths: &[String],
) -> Result<Vec<FileInvalidationReport>> {
    let outcome = sync_dirty_files_batch_no_refresh(project_path, rel_paths)?;
    if !outcome.changed_files.is_empty() || outcome.deferred_full_cross_edges {
        crate::context::watcher::spawn_background_graph_refresh_with_options(
            project_path,
            None,
            &outcome.changed_files,
            outcome.deferred_full_cross_edges,
        );
    }
    Ok(outcome.reports)
}

/// Batch syncs dirty files in one transaction without scheduling a background refresh.
pub(crate) fn sync_dirty_files_batch_no_refresh(
    project_path: &Path,
    rel_paths: &[String],
) -> Result<BatchSyncOutcome> {
    let start = Instant::now();
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    for raw in rel_paths {
        let clean = normalize_rel_path(raw);
        if !is_unsafe_rel_path(&clean)
            && !crate::context::exclusion::is_excluded_path(&clean)
            && seen.insert(clean.clone())
        {
            candidates.push(clean);
        }
    }
    if candidates.is_empty() {
        return Ok(BatchSyncOutcome::default());
    }

    let (dirty_paths, missing_paths): (Vec<String>, Vec<String>) = {
        let db = CodeGraphDb::open_for_project(project_path)?;
        let mut dirty = Vec::new();
        let mut missing = Vec::new();
        for p in candidates {
            if is_file_dirty_with_db(&db, project_path, &p) {
                dirty.push(p);
            } else if !project_path.join(&p).exists() {
                missing.push(p);
            }
        }
        (dirty, missing)
    };
    if dirty_paths.is_empty() {
        let mut deleted_reports = Vec::new();
        for p in &missing_paths {
            crate::context::lsp::notify_lsp_file_changed(project_path, p);
            deleted_reports.push(FileInvalidationReport {
                rel_path: p.clone(),
                ..Default::default()
            });
        }
        return Ok(BatchSyncOutcome {
            reports: deleted_reports,
            ..Default::default()
        });
    }

    let path_bufs: Vec<PathBuf> = dirty_paths.iter().map(PathBuf::from).collect();
    let mut indexer = IncrementalIndexer::new(project_path)?;
    let index_report = indexer.index_specific_files(&path_bufs)?;
    drop(indexer);

    let any_change = index_report.files_indexed > 0 || index_report.files_deleted > 0;
    if any_change {
        crate::context::cache::invalidate_snapshot(project_path);
    }

    let indexed_set: HashSet<&str> = index_report
        .indexed_paths
        .iter()
        .map(String::as_str)
        .collect();
    let duration_ms = start.elapsed().as_millis() as u64;
    let mut reports = Vec::with_capacity(dirty_paths.len());
    let mut changed_files = Vec::new();
    for p in dirty_paths {
        let exists = project_path.join(&p).exists();
        let reindexed = indexed_set.contains(p.as_str());
        if any_change || !exists {
            crate::context::lsp::notify_lsp_file_changed(project_path, &p);
        }
        if reindexed {
            changed_files.push(p.clone());
        }
        reports.push(FileInvalidationReport {
            rel_path: p,
            is_dirty: true,
            reindexed,
            symbols_extracted: index_report.symbols_extracted,
            edges_created: index_report.edges_created,
            duration_ms,
        });
    }
    for p in missing_paths {
        crate::context::lsp::notify_lsp_file_changed(project_path, &p);
    }

    Ok(BatchSyncOutcome {
        reports,
        changed_files,
        deferred_full_cross_edges: index_report.deferred_full_cross_edges,
    })
}

#[cfg(test)]
mod security_tests {
    use super::*;

    #[test]
    fn test_rejects_parent_traversal_and_null_byte_paths() {
        let project = std::env::temp_dir();
        for bad in ["../outside.rs", "src/../../outside.rs", "src/bad\0name.rs", "..\\outside.rs"] {
            assert!(!is_file_dirty(&project, bad), "expected unsafe path rejected: {:?}", bad);
            let rep = invalidate_and_sync_file(&project, bad).unwrap();
            assert!(!rep.is_dirty);
            assert!(!rep.reindexed);
            assert_eq!(rep.symbols_extracted, 0);
            assert_eq!(rep.edges_created, 0);
        }

        // Filenames merely containing ".." inside a normal segment are not traversal components
        assert!(!is_unsafe_rel_path("src/v1..v2.rs"));
    }
}
