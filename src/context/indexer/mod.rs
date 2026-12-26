use anyhow::Result;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::context::db::CodeGraphDb;
use crate::context::scanner::scan_project;

pub mod batch;
pub mod chunking;
pub mod cross_edges;
pub mod cross_edges_dataflow;
pub mod cross_edges_dispatch;
pub mod doc_data;
pub mod edge_parser;
pub mod embedder;
pub mod import_resolver;
pub mod invalidator;
pub mod parsers;
pub mod resolver;
pub use edge_parser::extract_edges_from_content;
pub use parsers::{
    chunk_code_content,
    extract_symbols_from_content,
};

pub(crate) const MAX_INDEXABLE_BYTES: usize = 100 * 1024;
const SCOPED_CROSS_EDGE_LIMIT: usize = 32;

pub(crate) fn file_mtime_ms(metadata: &std::fs::Metadata) -> i64 {
    metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Default, Clone)]
pub struct IndexReport {
    pub files_scanned: usize,
    pub files_indexed: usize,
    pub indexed_paths: Vec<String>,
    pub files_deleted: usize,
    pub files_skipped: usize,
    pub symbols_extracted: usize,
    pub edges_created: usize,
    pub chunks_created: usize,
    pub duration_ms: u64,
    pub deferred_full_cross_edges: bool,
}

pub struct IncrementalIndexer {
    db: CodeGraphDb,
    project_path: PathBuf,
}

pub fn compute_hash(content: &str) -> String {
    let mut hasher = DefaultHasher::new();
    content.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

struct BatchTxGuard<'a> {
    conn: &'a rusqlite::Connection,
    committed: bool,
}

impl<'a> BatchTxGuard<'a> {
    fn new(conn: &'a rusqlite::Connection) -> Self {
        batch::begin_batch(conn);
        Self {
            conn,
            committed: false,
        }
    }

    fn checkpoint(&self) {
        batch::checkpoint_batch(self.conn);
    }

    fn commit(mut self) {
        batch::commit_batch(self.conn);
        self.committed = true;
    }
}

impl Drop for BatchTxGuard<'_> {
    fn drop(&mut self) {
        if !self.committed {
            let _ = self.conn.execute_batch("ROLLBACK;");
        }
    }
}

impl IncrementalIndexer {
    pub fn new(project_path: &Path) -> Result<Self> {
        let db = CodeGraphDb::open_for_project(project_path)?;
        Ok(Self {
            db,
            project_path: project_path.to_path_buf(),
        })
    }

    /// Full index: index all discovered files regardless of existing cache
    pub fn full_index(&mut self) -> Result<IndexReport> {
        let start = Instant::now();
        let files = scan_project(&self.project_path, 12);
        let mut report = IndexReport {
            files_scanned: files.len(),
            ..Default::default()
        };

        {
            let tx = BatchTxGuard::new(&self.db.conn);
            for file in files.iter().filter(|f| f.file_type == "file") {
                if self.index_file(&file.path, &mut report)? {
                    report.files_indexed += 1;
                    if report.files_indexed.is_multiple_of(50) {
                        tx.checkpoint();
                    }
                } else {
                    report.files_skipped += 1;
                }
            }
            tx.commit();
        }
        let _ = self.db.prune_orphaned_files(&self.project_path);

        if let Ok(cross_count) = cross_edges::resolve_all_cross_edges(&mut self.db.conn, &self.project_path) {
            report.edges_created += cross_count;
        }

        report.duration_ms = start.elapsed().as_millis() as u64;
        Ok(report)
    }

    /// Incremental index: only index files whose size, mtime, or content hash has changed
    pub fn incremental_index(&mut self) -> Result<IndexReport> {
        let start = Instant::now();
        let files = scan_project(&self.project_path, 12);
        let mut report = IndexReport {
            files_scanned: files.len(),
            ..Default::default()
        };

        {
            let tx = BatchTxGuard::new(&self.db.conn);
            for file in files.iter().filter(|f| f.file_type == "file") {
                let full_path = self.project_path.join(&file.path);
                let metadata = match std::fs::metadata(&full_path) {
                    Ok(m) => m,
                    Err(_) => continue,
                };
                let disk_size = metadata.len();
                let disk_modified = file_mtime_ms(&metadata);

                // Fast path: if size and modified_at match cached SQLite record, skip reading disk!
                if let Ok(Some((_cached_hash, cached_size, cached_mod))) =
                    self.db.get_file_metadata(&file.path)
                    && cached_size == disk_size
                    && cached_mod == disk_modified
                {
                    report.files_skipped += 1;
                    continue;
                }

                if let Ok(content) = std::fs::read_to_string(&full_path) {
                    let current_hash = compute_hash(&content);
                    if let Ok(Some((cached_hash, _, _))) = self.db.get_file_metadata(&file.path)
                        && cached_hash == current_hash
                    {
                        self.db
                            .upsert_file(&file.path, &current_hash, disk_size, disk_modified)?;
                        report.files_skipped += 1;
                        continue;
                    }
                    if self.index_file_content(&file.path, &content, current_hash, &mut report)? {
                        report.files_indexed += 1;
                        if report.files_indexed.is_multiple_of(50) {
                            tx.checkpoint();
                        }
                    }
                }
            }
            tx.commit();
        }
        if files.iter().any(|f| f.file_type == "file") {
            let _ = self.db.prune_orphaned_files(&self.project_path);
        }

        if report.files_indexed > 0
            && let Ok(cross_count) =
                cross_edges::resolve_all_cross_edges(&mut self.db.conn, &self.project_path)
        {
            report.edges_created += cross_count;
        }

        report.duration_ms = start.elapsed().as_millis() as u64;
        Ok(report)
    }

    /// Index a specific list of relative file paths in one transaction with scoped cross-edge refresh.
    pub fn index_specific_files(&mut self, paths: &[PathBuf]) -> Result<IndexReport> {
        let start = Instant::now();
        let mut unique_paths = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for path in paths {
            let clean = path
                .to_string_lossy()
                .replace('\\', "/")
                .trim_start_matches("./")
                .trim_start_matches('/')
                .to_string();
            if !clean.is_empty() && seen.insert(clean.clone()) {
                unique_paths.push(clean);
            }
        }

        let mut report = IndexReport {
            files_scanned: unique_paths.len(),
            ..Default::default()
        };
        let mut incoming_files = std::collections::HashSet::new();
        for clean_str in &unique_paths {
            if let Ok(incoming) = self.db.get_incoming_edge_files(clean_str) {
                incoming_files.extend(incoming);
            }
        }

        let mut indexed_files = std::collections::HashSet::new();
        {
            let tx = BatchTxGuard::new(&self.db.conn);
            for clean_str in &unique_paths {
                if crate::context::exclusion::is_excluded_path(clean_str) {
                    if self.db.get_file_metadata(clean_str).ok().flatten().is_some()
                        && self.db.delete_file(clean_str).is_ok()
                    {
                        report.files_deleted += 1;
                    }
                    report.files_skipped += 1;
                    continue;
                }
                let full_path = self.project_path.join(clean_str);
                if !full_path.exists() {
                    if let Ok(removed) = self.db.delete_file_or_dir_prefix(clean_str) {
                        report.files_deleted += removed;
                    }
                    continue;
                }

                if self.index_file(clean_str, &mut report)? {
                    report.files_indexed += 1;
                    indexed_files.insert(clean_str.clone());
                } else {
                    report.files_skipped += 1;
                }
            }
            tx.commit();
        }

        if report.files_indexed > 0 || report.files_deleted > 0 {
            report.indexed_paths = indexed_files.iter().cloned().collect();
            let affected: std::collections::HashSet<String> = indexed_files
                .into_iter()
                .chain(incoming_files)
                .filter(|f| self.project_path.join(f).exists())
                .collect();
            if !affected.is_empty() {
                if affected.len() <= SCOPED_CROSS_EDGE_LIMIT {
                    if let Ok(cross_count) = cross_edges::resolve_scoped_cross_edges(
                        &mut self.db.conn,
                        &self.project_path,
                        &affected,
                    ) {
                        report.edges_created += cross_count;
                    }
                } else {
                    report.deferred_full_cross_edges = true;
                }
            }
        }

        report.duration_ms = start.elapsed().as_millis() as u64;
        Ok(report)
    }

    pub fn resolve_all_cross_edges(&mut self) -> Result<usize> {
        cross_edges::resolve_all_cross_edges(&mut self.db.conn, &self.project_path)
    }

    pub fn embed_priority_files(&self, files: &[String]) -> Result<usize> {
        embedder::embed_priority_files_for_project(&self.db, &self.project_path, files, 32)
    }

    fn index_file(&self, rel_path: &str, report: &mut IndexReport) -> Result<bool> {
        let full_path = self.project_path.join(rel_path);
        match std::fs::read_to_string(&full_path) {
            Ok(content) => {
                let current_hash = compute_hash(&content);
                self.index_file_content(rel_path, &content, current_hash, report)
            }
            Err(_) => Ok(false),
        }
    }

    fn index_file_content(
        &self,
        rel_path: &str,
        content: &str,
        current_hash: String,
        report: &mut IndexReport,
    ) -> Result<bool> {
        if content.len() > MAX_INDEXABLE_BYTES
            || rel_path.ends_with(".min.js")
            || rel_path.ends_with(".lock")
            || crate::context::exclusion::is_excluded_path(rel_path)
        {
            return Ok(false);
        }
        let _ = self.db.clear_file_data(rel_path);
        batch::clear_file_edges(&self.db.conn, rel_path);

        let metadata = std::fs::metadata(self.project_path.join(rel_path));
        let size = metadata.as_ref().map(|m| m.len()).unwrap_or(content.len() as u64);
        let modified = metadata.as_ref().map(file_mtime_ms).unwrap_or(0);

        self.db.upsert_file(rel_path, &current_hash, size, modified)?;

        let symbols = extract_symbols_from_content(rel_path, content);
        batch::persist_file_symbols(&self.db, rel_path, &symbols, report)?;

        let edges = extract_edges_from_content(rel_path, content, &symbols);
        batch::persist_file_edges(&self.db, edges, report)?;

        let chunks = chunk_code_content(rel_path, content, 50, 10);
        batch::persist_file_chunks(&self.db, rel_path, chunks, report)?;

        Ok(true)
    }

    pub fn has_unembedded_for_model(&self, model_version: &str) -> bool {
        self.db.has_unembedded_for_model(model_version)
    }

    fn embed_in_batches(
        &self,
        batch_size: usize,
        cap: usize,
        mut step: impl FnMut(&CodeGraphDb, &Path, usize, usize) -> Result<usize>,
    ) -> Result<usize> {
        let mut total = 0;
        while total < cap {
            let remaining = (cap - total).min(batch_size);
            let embedded = step(&self.db, &self.project_path, remaining, 32)?;
            if embedded == 0 {
                break;
            }
            total += embedded;
        }
        Ok(total)
    }

    /// Background embedding of symbols without vectors, bounded at `cap` items per pass.
    pub fn embed_symbols_bounded(&self, cap: usize) -> Result<usize> {
        self.embed_in_batches(128, cap, |db, proj, limit, bs| {
            embedder::embed_symbols_batched_for_project(db, proj, limit, bs)
        })
    }

    /// Background embedding of code chunks without vectors, bounded at `cap` items per pass.
    pub fn embed_chunks_bounded(&self, cap: usize) -> Result<usize> {
        self.embed_in_batches(64, cap, |db, proj, limit, bs| {
            embedder::embed_chunks_batched_for_project(db, proj, limit, bs)
        })
    }

    /// Background embedding of all symbols that do not have vectors yet (batched up to 4096 per pass)
    pub fn embed_symbols(&self) -> Result<usize> {
        self.embed_symbols_bounded(4096)
    }

    /// Background embedding of all code chunks (RAG) that do not have vectors yet (batched up to 4096 per pass)
    pub fn embed_chunks(&self) -> Result<usize> {
        self.embed_chunks_bounded(4096)
    }

    /// Background refresh of GraphRAG hierarchical community clustering
    pub fn update_graph_rag(&self, arch_pattern: &str) -> Result<()> {
        let engine = crate::context::graph_rag::GraphRagEngine::new(&self.project_path);
        let _ = engine.build_or_update(arch_pattern);
        Ok(())
    }
}

#[cfg(test)]
#[path = "../indexer_tests.rs"]
mod tests;
#[cfg(test)]
mod chunking_tests;
#[cfg(test)]
mod embedder_tests;
#[cfg(test)]
mod dispatch_tests;
#[cfg(test)]
mod dataflow_tests;
#[cfg(test)]
mod invalidator_tests;

#[cfg(test)]
mod batch_tx_guard_tests {
    use super::*;

    #[test]
    fn test_batch_tx_guard_rolls_back_on_drop_and_commits_explicitly() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE items (id INT);").unwrap();

        {
            let _tx = BatchTxGuard::new(&conn);
            conn.execute("INSERT INTO items VALUES (1);", []).unwrap();
            // Drop without commit -> must roll back cleanly
        }
        let count_after_rollback: i64 = conn
            .query_row("SELECT COUNT(*) FROM items;", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count_after_rollback, 0);

        {
            let tx = BatchTxGuard::new(&conn);
            conn.execute("INSERT INTO items VALUES (2);", []).unwrap();
            tx.commit();
        }
        let count_after_commit: i64 = conn
            .query_row("SELECT COUNT(*) FROM items;", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count_after_commit, 1);
    }

    #[test]
    fn test_incremental_index_prunes_orphans_and_updates_mtime_metadata() {
        let dir = std::env::temp_dir().join(format!(
            "ag_inc_prune_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let keep_path = dir.join("src").join("keep.rs");
        let gone_path = dir.join("src").join("gone.rs");
        std::fs::write(&keep_path, "pub fn keep() {}\n").unwrap();
        std::fs::write(&gone_path, "pub fn gone() {}\n").unwrap();

        let mut indexer = IncrementalIndexer::new(&dir).unwrap();
        let r1 = indexer.incremental_index().unwrap();
        assert!(r1.files_indexed >= 2);
        assert!(indexer.db.get_file_metadata("src/keep.rs").unwrap().is_some());
        assert!(indexer.db.get_file_metadata("src/gone.rs").unwrap().is_some());

        // Simulate stale cached mtime with unchanged content hash
        let (hash, size, real_mod) = indexer.db.get_file_metadata("src/keep.rs").unwrap().unwrap();
        indexer.db.upsert_file("src/keep.rs", &hash, size, real_mod.saturating_sub(10)).unwrap();

        // Delete gone.rs so incremental_index must prune it
        std::fs::remove_file(&gone_path).unwrap();

        let r2 = indexer.incremental_index().unwrap();
        assert_eq!(r2.files_indexed, 0);
        assert!(r2.files_skipped >= 1);

        // Cached metadata for keep.rs must be refreshed to real_mod
        let (_, _, updated_mod) = indexer.db.get_file_metadata("src/keep.rs").unwrap().unwrap();
        assert_eq!(updated_mod, real_mod);

        // Orphaned gone.rs must be pruned from files table
        assert!(indexer.db.get_file_metadata("src/gone.rs").unwrap().is_none());

        drop(indexer);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_embed_symbols_loops_beyond_single_batch_128() {
        let dir = std::env::temp_dir().join(format!(
            "ag_multi_batch_emb_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();

        let indexer = IncrementalIndexer::new(&dir).unwrap();
        let active_model =
            crate::ml::embeddings::code_model::active_code_embedding_model_id(&dir);
        indexer.db.upsert_file("src/many.rs", "h_many", 100, 1).unwrap();
        for i in 0..150 {
            let name = format!("sym_{}", i);
            let sig = format!("fn {}()", name);
            let passage = embedder::format_symbol_passage(
                "function",
                "src/many.rs",
                &name,
                Some(&sig),
                None,
                None,
            );
            let hash = compute_hash(&passage);
            indexer
                .db
                .store_cached_embedding(&hash, &[1.0, 0.0, 0.0, 0.0], &active_model)
                .unwrap();
            indexer
                .db
                .insert_symbol(
                    &format!("src/many.rs::fn::{}::L{}", name, i + 1),
                    &name,
                    "function",
                    "src/many.rs",
                    None,
                    i + 1,
                    i + 1,
                    Some(&sig),
                )
                .unwrap();
        }

        assert!(indexer.has_unembedded_for_model(&active_model));
        let embedded = indexer.embed_symbols().unwrap();
        assert_eq!(embedded, 150, "Must loop past single-batch 128 cap");
        assert!(!indexer.has_unembedded_for_model(&active_model));

        drop(indexer);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
