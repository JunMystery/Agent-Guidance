//! Repository topology, sibling naming convention detection, and GraphRAG community hints.

use std::collections::HashMap;
use std::path::Path;

use crate::context::db::CodeGraphDb;
use crate::context::graph_rag::persistence::load_hierarchy;
use crate::context::scanner::scan_project;

use super::SplitRecommendation;

pub fn is_noise_directory_segment(seg: &str) -> bool {
    matches!(
        seg.to_ascii_lowercase().as_str(),
        "skills"
            | ".agents"
            | ".claude"
            | ".opencode"
            | "docs"
            | "tests"
            | "test"
            | "__tests__"
            | "benches"
            | "packaging"
            | "scripts"
            | "examples"
            | "fixtures"
            | "vendor"
            | "third_party"
            | "node_modules"
            | "target"
            | "dist"
            | "build"
            | ".git"
            | ".agent-context"
    )
}

pub fn has_noise_directory_segment(rel_path: &str) -> bool {
    let norm = rel_path.replace('\\', "/");
    let mut parts = norm.split('/').filter(|s| !s.is_empty()).peekable();
    while let Some(seg) = parts.next() {
        if parts.peek().is_some() && is_noise_directory_segment(seg) {
            return true;
        }
    }
    false
}

pub fn detect_real_top_dirs(proj_path: &Path, db: Option<&CodeGraphDb>) -> Vec<String> {
    let paths = collect_source_paths(proj_path, db);
    let mut counts: HashMap<String, usize> = HashMap::new();

    for p in paths {
        let segs: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
        if segs.len() < 2 {
            continue;
        }
        let dir_key = if segs.len() >= 3
            && matches!(segs[0].to_ascii_lowercase().as_str(), "src" | "app" | "internal" | "packages" | "crates")
        {
            format!("{}/{}/", segs[0], segs[1])
        } else {
            format!("{}/", segs[0])
        };
        *counts.entry(dir_key).or_insert(0) += 1;
    }

    let mut ranked: Vec<(String, usize)> = counts.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    ranked.into_iter().take(6).map(|(dir, _)| dir).collect()
}

pub fn infer_split_recommendation(
    proj_path: &Path,
    rel_path: &str,
    db: Option<&CodeGraphDb>,
    _arch_pattern: &str,
) -> SplitRecommendation {
    let norm = super::normalize_rel_path(rel_path);
    let path_obj = Path::new(&norm);
    let parent_dir = path_obj
        .parent()
        .and_then(|p| p.to_str())
        .unwrap_or("")
        .trim_matches('/')
        .to_string();
    let file_name = path_obj.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let stem = path_obj.file_stem().and_then(|s| s.to_str()).unwrap_or("module");
    let ext = path_obj.extension().and_then(|e| e.to_str()).unwrap_or("rs");

    let siblings = list_sibling_files(proj_path, &parent_dir, file_name, db);
    let (sibling_style, suggested_target_pattern) =
        classify_sibling_convention(&parent_dir, stem, ext, &siblings);

    let community_hint = load_hierarchy(proj_path).and_then(|h| {
        h.find_community_for_file(&norm)
            .map(|c| format!("{} ({})", c.summary.title, c.summary.layer))
    });

    SplitRecommendation {
        parent_dir: if parent_dir.is_empty() { ".".to_string() } else { parent_dir },
        sibling_style,
        suggested_target_pattern,
        community_hint,
    }
}

pub fn parent_dir_uses_plural_convention(
    proj_path: &Path,
    rel_path: &str,
    suffix: &str,
    db: Option<&CodeGraphDb>,
) -> bool {
    let norm = super::normalize_rel_path(rel_path);
    let path_obj = Path::new(&norm);
    let parent_dir = path_obj.parent().and_then(|p| p.to_str()).unwrap_or("").trim_matches('/');
    let file_name = path_obj.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let siblings = list_sibling_files(proj_path, parent_dir, file_name, db);

    let suffix_lower = suffix.to_ascii_lowercase();
    let matches = siblings
        .iter()
        .filter(|sib| {
            let s = Path::new(sib.as_str())
                .file_stem()
                .and_then(|st| st.to_str())
                .unwrap_or("")
                .to_ascii_lowercase()
                .replace('-', "_");
            s == suffix_lower || s.ends_with(&format!("_{}", suffix_lower))
        })
        .count();
    matches >= 2
}

fn collect_source_paths(proj_path: &Path, db: Option<&CodeGraphDb>) -> Vec<String> {
    if let Some(db_ref) = db
        && let Ok(mut stmt) = db_ref.conn.prepare("SELECT path FROM files")
        && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0))
    {
        let paths: Vec<String> = rows
            .flatten()
            .map(|p| p.replace('\\', "/"))
            .filter(|p| !super::calibration::is_excluded_calibration_path(p))
            .collect();
        if !paths.is_empty() {
            return paths;
        }
    }

    scan_project(proj_path, 4)
        .into_iter()
        .map(|f| f.path.replace('\\', "/"))
        .filter(|p| !super::calibration::is_excluded_calibration_path(p))
        .collect()
}

fn list_sibling_files(
    proj_path: &Path,
    parent_dir: &str,
    current_file: &str,
    db: Option<&CodeGraphDb>,
) -> Vec<String> {
    let mut out = Vec::new();
    let target_dir = if parent_dir.is_empty() {
        proj_path.to_path_buf()
    } else {
        proj_path.join(parent_dir)
    };
    if let Ok(entries) = std::fs::read_dir(&target_dir) {
        for entry in entries.flatten() {
            if entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                let name = entry.file_name().to_string_lossy().to_string();
                if name != current_file {
                    out.push(name);
                }
            }
        }
    }
    if !out.is_empty() {
        return out;
    }

    if let Some(db_ref) = db {
        let prefix = if parent_dir.is_empty() { String::new() } else { format!("{}/", parent_dir) };
        if let Ok(mut stmt) = db_ref.conn.prepare("SELECT path FROM files")
            && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0))
        {
            for p in rows.flatten() {
                let norm = p.replace('\\', "/");
                if let Some(rest) = norm.strip_prefix(&prefix)
                    && !rest.contains('/')
                    && rest != current_file
                {
                    out.push(rest.to_string());
                }
            }
        }
    }
    out
}

fn classify_sibling_convention(
    parent_dir: &str,
    stem: &str,
    ext: &str,
    siblings: &[String],
) -> (String, String) {
    let dir_prefix = if parent_dir.is_empty() { String::new() } else { format!("{}/", parent_dir) };

    let prefix_token = stem.split('_').next().unwrap_or(stem);
    let prefix_family_count = siblings
        .iter()
        .filter(|s| s.starts_with(&format!("{}_", stem)) || (prefix_token.len() >= 3 && s.starts_with(&format!("{}_", prefix_token))))
        .count();
    if prefix_family_count >= 2 {
        let base_prefix = if siblings.iter().any(|s| s.starts_with(&format!("{}_", stem))) {
            stem
        } else {
            prefix_token
        };
        return (
            format!("prefix-family ({}_*.{})", base_prefix, ext),
            format!("{}{}_<subconcern>.{}", dir_prefix, base_prefix, ext),
        );
    }

    let dot_role_count = siblings
        .iter()
        .filter(|s| s.split('.').count() >= 3)
        .count();
    if dot_role_count >= 2 {
        let domain = stem.split('.').next().unwrap_or(stem);
        return (
            format!("dot-role (*.*.{} )", ext).replace(" )", ")"),
            format!("{}{}.<role>.{}", dir_prefix, domain, ext),
        );
    }

    let is_dir_module = siblings
        .iter()
        .any(|s| matches!(s.as_str(), "mod.rs" | "index.ts" | "index.js" | "__init__.py"));
    if is_dir_module {
        return (
            "submodule-dir".to_string(),
            format!("{}{}_<subconcern>.{}", dir_prefix, stem, ext),
        );
    }

    (
        "colocated-sibling".to_string(),
        format!("{}{}_<subconcern>.{}", dir_prefix, stem, ext),
    )
}
