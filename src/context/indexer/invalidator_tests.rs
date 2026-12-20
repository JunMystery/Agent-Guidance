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
