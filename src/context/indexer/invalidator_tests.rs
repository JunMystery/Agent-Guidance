use std::fs;
use std::path::PathBuf;

use crate::context::graph_rag::jit_sync::ensure_fresh_targeted_file;
use crate::context::indexer::invalidator::{
    invalidate_and_sync_file, is_file_dirty, sync_dirty_files,
};

fn test_dir(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "ag_inval_{}_{}_{}",
        name,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_micros()
    ));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(p.join("src")).unwrap();
    p
}

#[test]
fn test_invalidator_dirty_batch_jit_leading_slash_and_delete() {
    let dir = test_dir("inval_all");
    let f_svc = "src/service.rs";
    let f_a = "src/a.rs";
    let f_b = "src/b.rs";
    let f_w = "src/worker.rs";
    let f_nested = "src/nested/mod.rs";
    fs::create_dir_all(dir.join("src/nested")).unwrap();
    fs::write(dir.join(f_svc), "pub fn execute() -> bool { true }\n").unwrap();
    fs::write(dir.join(f_a), "pub fn a() {}\n").unwrap();
    fs::write(dir.join(f_b), "pub fn b() {}\n").unwrap();
    fs::write(dir.join(f_w), "pub fn do_work() {}\n").unwrap();
    fs::write(dir.join(f_nested), "pub fn helper() -> i32 { 42 }\n").unwrap();

    // Dirty -> sync -> clean -> modify -> re-sync
    assert!(is_file_dirty(&dir, f_svc));
    let rep1 = invalidate_and_sync_file(&dir, f_svc).unwrap();
    assert!(rep1.is_dirty && rep1.reindexed && rep1.symbols_extracted >= 1);
    assert!(!is_file_dirty(&dir, f_svc));
    let rep2 = invalidate_and_sync_file(&dir, f_svc).unwrap();
    assert!(!rep2.is_dirty && !rep2.reindexed);
    fs::write(dir.join(f_svc), "pub fn execute() -> bool { true }\npub fn terminate() {}\n").unwrap();
    assert!(is_file_dirty(&dir, f_svc));
    let rep3 = invalidate_and_sync_file(&dir, f_svc).unwrap();
    assert!(rep3.is_dirty && rep3.reindexed && rep3.symbols_extracted >= 2);

    // Batch sync
    let batch = vec![f_a.to_string(), f_b.to_string()];
    let brep = sync_dirty_files(&dir, &batch).unwrap();
    assert!(brep.len() == 2 && brep.iter().all(|r| r.reindexed));
    assert!(sync_dirty_files(&dir, &batch).unwrap().is_empty());

    // Targeted JIT sync bypasses debounce
    assert!(ensure_fresh_targeted_file(&dir, f_w).is_ok() && !is_file_dirty(&dir, f_w));
    fs::write(dir.join(f_w), "pub fn do_work() {}\npub fn extra_work() {}\n").unwrap();
    assert!(is_file_dirty(&dir, f_w));
    assert!(ensure_fresh_targeted_file(&dir, f_w).is_ok() && !is_file_dirty(&dir, f_w));

    // Leading slash normalization + deleted file invalidation
    assert!(is_file_dirty(&dir, "/src/nested/mod.rs") && is_file_dirty(&dir, "\\src\\nested\\mod.rs"));
    let nrep = invalidate_and_sync_file(&dir, "/src/nested/mod.rs").unwrap();
    assert!(nrep.reindexed && nrep.rel_path == f_nested && !is_file_dirty(&dir, "/src/nested/mod.rs"));
    fs::remove_file(dir.join(f_nested)).unwrap();
    assert!(is_file_dirty(&dir, f_nested));
    assert!(invalidate_and_sync_file(&dir, f_nested).unwrap().is_dirty);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn test_same_length_edit_detected_by_content_hash() {
    let dir = test_dir("same_len");
    let rel = "src/flag.rs";
    fs::write(dir.join(rel), "pub fn alpha() -> bool { true }\n").unwrap();
    let rep1 = invalidate_and_sync_file(&dir, rel).unwrap();
    assert!(rep1.reindexed);
    assert!(!is_file_dirty(&dir, rel));

    // Exact same byte length written immediately without sleeping (same mtime ms possible).
    fs::write(dir.join(rel), "pub fn bravo() -> bool { true }\n").unwrap();
    assert!(is_file_dirty(&dir, rel));
    let rep2 = invalidate_and_sync_file(&dir, rel).unwrap();
    assert!(rep2.is_dirty && rep2.reindexed);

    let db = crate::context::db::CodeGraphDb::open_for_project(&dir).unwrap();
    let bravo_hits = db.search_symbols("bravo", 5).unwrap();
    let alpha_hits = db.search_symbols("alpha", 5).unwrap();
    assert!(bravo_hits.iter().any(|(_, n, _)| n == "bravo"));
    assert!(!alpha_hits.iter().any(|(_, n, _)| n == "alpha"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn test_scoped_cross_edges_preserved_and_snapshot_invalidated() {
    let dir = test_dir("scoped_edges");
    fs::write(dir.join("src/callee.rs"), "pub fn target_op() {}\n").unwrap();
    fs::write(
        dir.join("src/caller.rs"),
        "use crate::callee::target_op;\npub fn invoke() { target_op(); }\n",
    )
    .unwrap();

    let mut indexer = crate::context::indexer::IncrementalIndexer::new(&dir).unwrap();
    indexer.full_index().unwrap();
    drop(indexer);

    let snap_before = crate::context::cache::project_snapshot(&dir);
    fs::write(
        dir.join("src/callee.rs"),
        "pub fn target_op() {}\npub fn extra_op() {}\n",
    )
    .unwrap();

    let reps = sync_dirty_files(&dir, &["src/callee.rs".to_string()]).unwrap();
    assert!(reps.len() == 1 && reps[0].reindexed);

    let snap_after = crate::context::cache::project_snapshot(&dir);
    assert!(
        !std::sync::Arc::ptr_eq(&snap_before, &snap_after),
        "expected ProjectSnapshot invalidated after sync"
    );

    let db = crate::context::db::CodeGraphDb::open_for_project(&dir).unwrap();
    let incoming = db.get_incoming_edge_files("src/callee.rs").unwrap();
    assert!(
        incoming.iter().any(|f| f == "src/caller.rs"),
        "expected caller->callee edge preserved, got {:?}",
        incoming
    );
    let extra_hits = db.search_symbols("extra_op", 5).unwrap();
    assert!(extra_hits.iter().any(|(_, n, _)| n == "extra_op"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn test_high_fan_in_defers_full_cross_edges() {
    let dir = test_dir("high_fan_in");
    fs::write(dir.join("src/hub.rs"), "pub fn hub_fn() {}\n").unwrap();
    for i in 0..33 {
        fs::write(
            dir.join(format!("src/caller_{i}.rs")),
            format!("use crate::hub::hub_fn;\npub fn c_{i}() {{ hub_fn(); }}\n"),
        )
        .unwrap();
    }

    let mut indexer = crate::context::indexer::IncrementalIndexer::new(&dir).unwrap();
    indexer.full_index().unwrap();

    fs::write(dir.join("src/hub.rs"), "pub fn hub_fn() {}\npub fn hub_extra() {}\n").unwrap();
    let report = indexer
        .index_specific_files(&[PathBuf::from("src/hub.rs")])
        .unwrap();
    assert!(report.deferred_full_cross_edges);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn test_oversized_file_and_unindexed_excluded_path_do_not_loop_or_fake_delete() {
    let dir = test_dir("oversized_excl");
    let oversized_rel = "src/oversized.rs";
    let body = format!("pub fn big() {{ let _s = \"{}\"; }}\n", "x".repeat(105 * 1024));
    fs::write(dir.join(oversized_rel), body).unwrap();

    assert!(!is_file_dirty(&dir, oversized_rel));
    let rep = invalidate_and_sync_file(&dir, oversized_rel).unwrap();
    assert!(!rep.is_dirty && !rep.reindexed);

    let mut indexer = crate::context::indexer::IncrementalIndexer::new(&dir).unwrap();
    let excl_rep = indexer
        .index_specific_files(&[PathBuf::from("target/unindexed.rs")])
        .unwrap();
    assert_eq!(excl_rep.files_deleted, 0);

    drop(indexer);
    let _ = fs::remove_dir_all(&dir);
}
