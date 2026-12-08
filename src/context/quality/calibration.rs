//! Empirical distribution calibration from `code_graph.db` with language cold-start fallbacks.

use crate::context::ast::AstLanguage;
use crate::context::db::CodeGraphDb;

use super::topology::has_noise_directory_segment;

const MIN_CALIBRATION_FILES: usize = 10;
const MIN_CALIBRATION_FNS: usize = 10;

pub struct CalibrationResult {
    pub soft_file_loc: usize,
    pub max_fn_loc: usize,
    pub indexed_source_files: usize,
    pub calibrated: bool,
    pub source_label: String,
}

pub fn is_excluded_calibration_path(rel_path: &str) -> bool {
    crate::context::ast::metrics::is_test_file_path(rel_path)
        || crate::mcp::tools::gate_exemptions::is_exempt_from_loc_limit(rel_path)
        || has_noise_directory_segment(rel_path)
}

pub fn calibrate_from_db(db: Option<&CodeGraphDb>) -> CalibrationResult {
    let Some(db_ref) = db else {
        return cold_start_result(0);
    };

    let mut file_locs = query_source_file_locs(db_ref);
    if file_locs.len() < MIN_CALIBRATION_FILES {
        return cold_start_result(file_locs.len());
    }

    file_locs.sort_unstable();
    let soft_file_loc = percentile_nearest_rank(&file_locs, 80).clamp(220, 550);

    let mut fn_locs = query_function_locs(db_ref);
    let max_fn_loc = if fn_locs.len() >= MIN_CALIBRATION_FNS {
        fn_locs.sort_unstable();
        percentile_nearest_rank(&fn_locs, 85).clamp(45, 90)
    } else {
        60
    };

    CalibrationResult {
        soft_file_loc,
        max_fn_loc,
        indexed_source_files: file_locs.len(),
        calibrated: true,
        source_label: format!("calibrated P80 ({} files)", file_locs.len()),
    }
}

pub fn cold_start_for_language(lang: AstLanguage) -> (usize, usize, &'static str) {
    match lang {
        AstLanguage::Python => (280, 55, "cold-start Python"),
        AstLanguage::TypeScript | AstLanguage::JavaScript | AstLanguage::Tsx => {
            (300, 60, "cold-start TS/JS")
        }
        AstLanguage::Vue | AstLanguage::Svelte | AstLanguage::Astro => (360, 70, "cold-start UI"),
        AstLanguage::Java | AstLanguage::Kotlin | AstLanguage::CSharp => {
            (350, 60, "cold-start JVM/CLR")
        }
        AstLanguage::Rust | AstLanguage::Go | AstLanguage::C | AstLanguage::Cpp => {
            (300, 60, "cold-start Systems")
        }
        _ => (300, 60, "cold-start default"),
    }
}

fn cold_start_result(indexed_source_files: usize) -> CalibrationResult {
    CalibrationResult {
        soft_file_loc: 300,
        max_fn_loc: 60,
        indexed_source_files,
        calibrated: false,
        source_label: "cold-start default".to_string(),
    }
}

fn query_source_file_locs(db: &CodeGraphDb) -> Vec<usize> {
    let Ok(mut stmt) = db.conn.prepare(
        "SELECT f.path, f.size, COALESCE(MAX(s.end_line), 0)
         FROM files f
         LEFT JOIN symbols s ON s.file_path = f.path
         GROUP BY f.path",
    ) else {
        return Vec::new();
    };

    let Ok(rows) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1).unwrap_or(0),
            row.get::<_, i64>(2).unwrap_or(0),
        ))
    }) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for item in rows.flatten() {
        let (path, size, max_end_line) = item;
        if is_excluded_calibration_path(&path) {
            continue;
        }
        let est = if max_end_line > 0 {
            max_end_line as usize
        } else {
            ((size.max(0) as usize) / 36).max(1)
        };
        out.push(est);
    }
    out
}

fn query_function_locs(db: &CodeGraphDb) -> Vec<usize> {
    let Ok(mut stmt) = db.conn.prepare(
        "SELECT file_path, (end_line - start_line + 1)
         FROM symbols
         WHERE kind IN ('function', 'method') AND end_line >= start_line",
    ) else {
        return Vec::new();
    };

    let Ok(rows) = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1).unwrap_or(0)))
    }) else {
        return Vec::new();
    };

    rows.flatten()
        .filter(|(path, loc)| *loc > 0 && !is_excluded_calibration_path(path))
        .map(|(_, loc)| loc as usize)
        .collect()
}

fn percentile_nearest_rank(sorted: &[usize], pct: usize) -> usize {
    if sorted.is_empty() {
        return 0;
    }
    let idx = ((sorted.len() * pct).saturating_add(99) / 100).saturating_sub(1);
    sorted[idx.min(sorted.len() - 1)]
}
