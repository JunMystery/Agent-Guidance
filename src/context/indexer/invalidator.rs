//! Write-Through AST Invalidator & Targeted JIT File Synchronization.

use anyhow::Result;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::context::db::CodeGraphDb;
use crate::context::indexer::IncrementalIndexer;

#[derive(Debug, Clone, Default)]
pub struct FileInvalidationReport {
    pub rel_path: String,
    pub is_dirty: bool,
    pub reindexed: bool,
    pub symbols_extracted: usize,
    pub edges_created: usize,
    pub duration_ms: u64,
}

fn is_unsafe_rel_path(clean_path: &str) -> bool {
    if clean_path.is_empty() || clean_path.contains('\0') {
        return true;
    }
    Path::new(clean_path)
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
}

/// Fast check whether a file on disk has changed compared to SQLite index.
pub fn is_file_dirty(project_path: &Path, rel_path: &str) -> bool {
    let clean_path = rel_path
        .trim()
        .trim_start_matches(['/', '\\'])
        .replace('\\', "/");

    if is_unsafe_rel_path(&clean_path) || crate::context::exclusion::is_excluded_path(&clean_path) {
        return false;
    }

    let full_path = project_path.join(&clean_path);

    if !full_path.exists() {
        return true; // File deleted
    }

    let Ok(metadata) = std::fs::metadata(&full_path) else {
        return false;
    };

    let disk_size = metadata.len();
    let disk_modified = metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    let Ok(db) = CodeGraphDb::open_for_project(project_path) else {
        return true;
    };

    match db.get_file_metadata(&clean_path) {
        Ok(Some((_hash, cached_size, cached_mod))) => {
            cached_size != disk_size || cached_mod != disk_modified
        }
        _ => true, // Not yet indexed
    }
}

/// Synchronously invalidates and re-indexes a single file with < 10ms latency.
pub fn invalidate_and_sync_file(
    project_path: &Path,
    rel_path: &str,
) -> Result<FileInvalidationReport> {
    let report = invalidate_and_sync_file_inner(project_path, rel_path)?;
    if report.reindexed {
        // Reuse the coalesced, deduplicated background refresh worker instead of unbounded spawns.
        crate::context::watcher::spawn_background_graph_refresh(project_path, None);
    }
    Ok(report)
}

fn invalidate_and_sync_file_inner(
    project_path: &Path,
    rel_path: &str,
) -> Result<FileInvalidationReport> {
    let start = Instant::now();
    let clean_path = rel_path
        .trim()
        .trim_start_matches(['/', '\\'])
        .replace('\\', "/");

    let mut report = FileInvalidationReport {
        rel_path: clean_path.clone(),
        ..Default::default()
    };

    if is_unsafe_rel_path(&clean_path)
        || crate::context::exclusion::is_excluded_path(&clean_path)
        || !is_file_dirty(project_path, &clean_path)
    {
        report.duration_ms = start.elapsed().as_millis() as u64;
        return Ok(report);
    }

    report.is_dirty = true;

    let mut indexer = IncrementalIndexer::new(project_path)?;
    let index_report = indexer.index_specific_files(&[PathBuf::from(&clean_path)])?;

    report.reindexed = index_report.files_indexed > 0;
    report.symbols_extracted = index_report.symbols_extracted;
    report.edges_created = index_report.edges_created;
    report.duration_ms = start.elapsed().as_millis() as u64;

    crate::context::lsp::notify_lsp_file_changed(project_path, &clean_path);

    Ok(report)
}

/// Batch syncs multiple dirty files (e.g. from session dirty queue).
pub fn sync_dirty_files(
    project_path: &Path,
    rel_paths: &[String],
) -> Result<Vec<FileInvalidationReport>> {
    let reports = sync_dirty_files_no_refresh(project_path, rel_paths)?;
    if !reports.is_empty() {
        crate::context::watcher::spawn_background_graph_refresh(project_path, None);
    }
    Ok(reports)
}

/// Batch syncs dirty files without scheduling a background refresh (caller manages lifecycle).
pub(crate) fn sync_dirty_files_no_refresh(
    project_path: &Path,
    rel_paths: &[String],
) -> Result<Vec<FileInvalidationReport>> {
    let mut reports = Vec::new();
    for p in rel_paths {
        if let Ok(rep) = invalidate_and_sync_file_inner(project_path, p)
            && rep.reindexed
        {
            reports.push(rep);
        }
    }
    Ok(reports)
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
