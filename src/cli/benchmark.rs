//! Automated search latency (p50/p95/p99) & SQLite fragmentation telemetry CLI (`agent-guidance --benchmark`).

use anyhow::Result;
use std::path::Path;
use std::time::Instant;

use crate::context::db::CodeGraphDb;

const BENCH_ITERATIONS: usize = 20;

#[derive(Debug, Default)]
pub(crate) struct LatencyStats {
    pub p50_us: u128,
    pub p95_us: u128,
    pub p99_us: u128,
}

#[derive(Debug, Default)]
pub(crate) struct BenchmarkReport {
    pub files: i64,
    pub db_present: bool,
    pub symbol_fts: LatencyStats,
    pub content_fts: LatencyStats,
    pub freelist_ratio: f64,
}

fn percentile_stats(mut samples: Vec<u128>) -> LatencyStats {
    if samples.is_empty() {
        return LatencyStats::default();
    }
    samples.sort_unstable();
    let idx = |pct: usize| -> usize {
        ((samples.len() * pct).saturating_add(99) / 100)
            .saturating_sub(1)
            .min(samples.len() - 1)
    };
    LatencyStats {
        p50_us: samples[idx(50)],
        p95_us: samples[idx(95)],
        p99_us: samples[idx(99)],
    }
}

pub fn handle_benchmark(args: &[String]) -> Result<bool> {
    let proj_path = super::project_flag(args)?;

    let report = run_benchmark(&proj_path)?;
    println!("============================================================");
    println!("  Agent Guidance Benchmark — {}", proj_path.display());
    println!("============================================================");
    if !report.db_present {
        println!("  [INFO] No .agent-context/code_graph.db found (run --reindex first).");
        return Ok(true);
    }
    println!("  Indexed files:      {}", report.files);
    println!(
        "  Symbol FTS5 (us):   p50={} p95={} p99={}",
        report.symbol_fts.p50_us, report.symbol_fts.p95_us, report.symbol_fts.p99_us
    );
    println!(
        "  Content FTS5 (us):  p50={} p95={} p99={}",
        report.content_fts.p50_us, report.content_fts.p95_us, report.content_fts.p99_us
    );
    println!("  DB freelist ratio:  {:.1}%", report.freelist_ratio * 100.0);
    if report.freelist_ratio > 0.20 {
        println!("  [TIP] Fragmentation > 20%. Run 'agent-guidance --cleanup' to VACUUM.");
    }
    Ok(true)
}

pub(crate) fn run_benchmark(proj_path: &Path) -> Result<BenchmarkReport> {
    let db_path = proj_path.join(".agent-context").join("code_graph.db");
    if !db_path.is_file() {
        return Ok(BenchmarkReport::default());
    }
    let db = CodeGraphDb::open_read_only(&db_path)?;
    let files = db.file_count()?;

    let mut sym_samples = Vec::with_capacity(BENCH_ITERATIONS);
    let mut content_samples = Vec::with_capacity(BENCH_ITERATIONS);
    for _ in 0..BENCH_ITERATIONS {
        let t1 = Instant::now();
        db.search_symbols("main", 10)
            .map_err(|e| anyhow::anyhow!("Symbol FTS5 benchmark query failed: {}", e))?;
        sym_samples.push(t1.elapsed().as_micros());

        let t2 = Instant::now();
        db.search_content_fts("pub fn", 10)
            .map_err(|e| anyhow::anyhow!("Content FTS5 benchmark query failed: {}", e))?;
        content_samples.push(t2.elapsed().as_micros());
    }

    let page_count: i64 = db
        .conn
        .query_row("PRAGMA page_count", [], |r| r.get::<_, i64>(0))?
        .max(1);
    let freelist_count: i64 = db
        .conn
        .query_row("PRAGMA freelist_count", [], |r| r.get::<_, i64>(0))?;

    Ok(BenchmarkReport {
        files,
        db_present: true,
        symbol_fts: percentile_stats(sym_samples),
        content_fts: percentile_stats(content_samples),
        freelist_ratio: freelist_count as f64 / page_count as f64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_run_benchmark_modes_and_broken_fts() {
        let dir = std::env::temp_dir().join(format!("ag_cli_bench_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // Read-only without DB
        let rep = run_benchmark(&dir).unwrap();
        assert!(!rep.db_present);
        assert!(!dir.join(".agent-context").exists());

        // Indexed empty DB
        let db = CodeGraphDb::open_for_project(&dir).unwrap();
        let rep_db = run_benchmark(&dir).unwrap();
        assert!(rep_db.db_present);
        assert_eq!(rep_db.files, 0);
        assert!(rep_db.freelist_ratio >= 0.0);

        // Broken FTS table must fail benchmark
        db.conn.execute_batch("DROP TABLE IF EXISTS symbols_fts;").unwrap();
        drop(db);
        let err = run_benchmark(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(err.is_err(), "broken FTS table must fail benchmark instead of reporting fake latency");
    }
}
