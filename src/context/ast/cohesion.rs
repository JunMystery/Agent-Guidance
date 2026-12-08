//! Structural cohesion analyzer for AST symbols and function groupings.

use std::collections::{HashMap, HashSet};

use super::engine::AstEngine;
use super::metrics::FunctionMetrics;
use super::types::AstLanguage;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CohesionSummary {
    pub type_count: usize,
    pub fn_count: usize,
    pub cluster_count: usize,
    pub looks_cohesive: bool,
    pub suggested_extract_groups: Vec<String>,
}

pub fn analyze_cohesion(
    content: &str,
    lang: AstLanguage,
    functions: &[FunctionMetrics],
) -> CohesionSummary {
    let fn_count = functions.len();
    if !lang.is_supported() {
        return CohesionSummary {
            type_count: 0,
            fn_count,
            cluster_count: usize::from(fn_count > 0),
            looks_cohesive: fn_count <= 25,
            suggested_extract_groups: Vec::new(),
        };
    }

    let symbols = AstEngine::extract_symbols(content, lang);
    let mut type_names: Vec<String> = Vec::new();
    let mut seen_types: HashSet<String> = HashSet::new();
    let mut clusters: HashMap<String, usize> = HashMap::new();

    for sym in &symbols {
        if matches!(
            sym.kind.as_str(),
            "struct" | "class" | "enum" | "interface" | "trait" | "record"
        ) && seen_types.insert(sym.name.clone())
        {
            type_names.push(sym.name.clone());
        } else if sym.kind == "function" || sym.kind == "method" {
            let key = cluster_key_for_symbol(&sym.name, sym.parent_symbol.as_deref());
            *clusters.entry(key).or_insert(0) += 1;
        }
    }

    if clusters.is_empty() && !functions.is_empty() {
        for f in functions {
            let key = cluster_key_for_symbol(&f.name, None);
            *clusters.entry(key).or_insert(0) += 1;
        }
    }

    let multi_fn_clusters: Vec<(String, usize)> = clusters
        .into_iter()
        .filter(|(_, count)| *count >= 2)
        .collect();
    let cluster_count = multi_fn_clusters.len().max(usize::from(fn_count > 0));
    let type_count = type_names.len();

    let looks_cohesive = type_count <= 2 && multi_fn_clusters.len() <= 2 && fn_count <= 25;

    let mut suggested_extract_groups = Vec::new();
    if !looks_cohesive {
        let mut sorted = multi_fn_clusters;
        sorted.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        for (name, count) in sorted.into_iter().take(3) {
            suggested_extract_groups.push(format!("{} ({} fns)", name, count));
        }
        if suggested_extract_groups.is_empty() {
            for t in type_names.into_iter().take(3) {
                suggested_extract_groups.push(t);
            }
        }
    }

    CohesionSummary {
        type_count,
        fn_count,
        cluster_count,
        looks_cohesive,
        suggested_extract_groups,
    }
}

fn cluster_key_for_symbol(name: &str, parent_symbol: Option<&str>) -> String {
    if let Some(parent) = parent_symbol {
        let trimmed = parent.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    let clean = name.rsplit("::").next().unwrap_or(name);
    let prefix = clean.split('_').next().unwrap_or(clean).to_ascii_lowercase();
    if prefix.len() <= 2 || matches!(prefix.as_str(), "get" | "set" | "new" | "run" | "test") {
        clean.to_string()
    } else {
        prefix
    }
}
