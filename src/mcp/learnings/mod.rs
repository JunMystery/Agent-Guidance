use anyhow::Result;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use tracing::info;

static ATOMIC_WRITE_SEQ: AtomicU64 = AtomicU64::new(0);

pub(super) fn write_file_atomically(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let seq = ATOMIC_WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!("{}.tmp.{}.{}", file_name, std::process::id(), seq);
    let tmp_path = path.with_file_name(tmp_name);

    if let Err(e) = fs::write(&tmp_path, content) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e.into());
    }

    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e.into());
    }

    Ok(())
}

pub mod matching;
pub use matching::{
    DEFAULT_LEARNINGS_SIMILARITY_THRESHOLD, generate_session_diff_summary,
    get_semantic_relevant_learnings, write_handoff_summary,
};

#[cfg(test)]
pub use matching::{compute_line_delta, match_category_keywords};
#[cfg(test)]
pub use crate::mcp::state::ServerState;

const MAX_LEARNINGS_FIFO: usize = 30;

pub(crate) fn learnings_file_path(proj_path: &Path) -> PathBuf {
    proj_path.join(".agent-context").join("learnings.md")
}

pub(crate) fn handoff_file_path(proj_path: &Path) -> PathBuf {
    proj_path.join(".agent-context").join("handoff.md")
}

#[derive(Debug, Clone)]
pub struct LearningItem {
    pub category: String,
    pub content: String,
    pub is_pinned: bool,
}

pub(crate) fn parse_learnings_file(proj_path: &Path) -> Vec<LearningItem> {
    let path = learnings_file_path(proj_path);
    if !path.exists() {
        return Vec::new();
    }

    let Ok(content) = fs::read_to_string(&path) else {
        return Vec::new();
    };

    let mut items = Vec::new();
    let mut current_cat = "general".to_string();
    let mut current_pinned = false;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("## [") && trimmed.ends_with(']') {
            let header = &trimmed[4..trimmed.len() - 1];
            if header.len() >= 7
                && header.is_char_boundary(7)
                && header[..7].eq_ignore_ascii_case("PINNED:")
            {
                current_pinned = true;
                current_cat = header[7..].to_string();
            } else {
                current_pinned = false;
                current_cat = header.to_string();
            }
        } else if let Some(rest) = trimmed.strip_prefix("- ") {
            let entry = rest.trim().to_string();
            if !entry.is_empty() {
                items.push(LearningItem {
                    category: current_cat.clone(),
                    content: entry,
                    is_pinned: current_pinned,
                });
            }
        }
    }

    items
}

fn sanitize_learning_category(category: &str) -> String {
    let cleaned: String = category
        .replace(['\r', '\n', '[', ']'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("_");
    let stripped = if cleaned.len() >= 7
        && cleaned.is_char_boundary(7)
        && cleaned[..7].eq_ignore_ascii_case("PINNED:")
    {
        cleaned[7..].trim()
    } else {
        cleaned.as_str()
    };
    if stripped.is_empty() {
        "general".to_string()
    } else {
        stripped.to_string()
    }
}

fn sanitize_learning_content(learning: &str) -> String {
    learning
        .replace(['\r', '\n'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn write_learnings_file(proj_path: &Path, items: &[LearningItem]) -> Result<()> {
    let path = learnings_file_path(proj_path);

    let mut output = String::from("# Project Memorized Learnings\n\n> Shared operational memory and distilled project rules.\n\n");

    let pinned_items: Vec<&LearningItem> = items.iter().filter(|i| i.is_pinned).collect();
    let transient_items: Vec<&LearningItem> = items.iter().filter(|i| !i.is_pinned).collect();

    let mut current_cat = String::new();
    for item in &pinned_items {
        let safe_cat = sanitize_learning_category(&item.category);
        let safe_content = sanitize_learning_content(&item.content);
        if safe_content.is_empty() {
            continue;
        }
        let cat_key = format!("PINNED:{}", safe_cat);
        if cat_key != current_cat {
            current_cat = cat_key.clone();
            output.push_str(&format!("## [{}]\n", current_cat));
        }
        output.push_str(&format!("- {}\n", safe_content));
    }

    current_cat.clear();
    for item in &transient_items {
        let safe_cat = sanitize_learning_category(&item.category);
        let safe_content = sanitize_learning_content(&item.content);
        if safe_content.is_empty() {
            continue;
        }
        if safe_cat != current_cat {
            current_cat = safe_cat.clone();
            output.push_str(&format!("## [{}]\n", current_cat));
        }
        output.push_str(&format!("- {}\n", safe_content));
    }

    write_file_atomically(&path, &output)?;
    Ok(())
}

/// Records a new project learning item with Pinned support and Semantic Deduplication.
pub fn record_project_learning(
    proj_path: &Path,
    learning: &str,
    category: &str,
    is_pinned: bool,
) -> Result<String> {
    let sanitized_learning = sanitize_learning_content(learning);
    if sanitized_learning.is_empty() {
        return Ok("Empty learning string ignored.".to_string());
    }

    let clean_cat = sanitize_learning_category(category);

    let mut items = parse_learnings_file(proj_path);
    let mut duplicate_found = false;

    // 1. Exact match fast check
    if let Some(existing) = items
        .iter_mut()
        .find(|i| i.category == clean_cat && i.content.eq_ignore_ascii_case(&sanitized_learning))
    {
        if is_pinned {
            existing.is_pinned = true;
        }
        duplicate_found = true;
    }

    // 2. Semantic Deduplication check via single batched ML vector call (Cosine >= 0.88 for recent category items)
    if !duplicate_found {
        let candidate_indices: Vec<usize> = items
            .iter()
            .enumerate()
            .rev()
            .take(10)
            .filter(|(_, existing)| existing.category == clean_cat)
            .map(|(idx, _)| idx)
            .collect();
        if !candidate_indices.is_empty() {
            let mut batch_texts = Vec::with_capacity(1 + candidate_indices.len());
            batch_texts.push(format!("{}: {}", clean_cat, sanitized_learning));
            for &idx in &candidate_indices {
                batch_texts.push(format!("{}: {}", items[idx].category, items[idx].content));
            }
            let refs: Vec<&str> = batch_texts.iter().map(String::as_str).collect();
            let vecs_opt = if crate::config::is_remote_mode() {
                crate::client::default_client()
                    .embed_texts(&refs, "passage")
                    .ok()
                    .map(|(_, v)| v)
            } else {
                crate::ml::embeddings::try_cached_model()
                    .and_then(|model| model.embed_batch(&refs, Some("passage"), 32).ok())
            };
            if let Some(vecs) = vecs_opt
                && vecs.len() == refs.len()
            {
                let new_vec = &vecs[0];
                for (offset, &idx) in candidate_indices.iter().enumerate() {
                    let sim = crate::ml::embeddings::cosine_similarity(new_vec, &vecs[offset + 1]);
                    if sim >= 0.88 {
                        items[idx].content = sanitized_learning.clone();
                        if is_pinned {
                            items[idx].is_pinned = true;
                        }
                        duplicate_found = true;
                        info!("Semantic duplicate learning updated (Cosine: {:.2}): '{}'", sim, sanitized_learning);
                        break;
                    }
                }
            }
        }
    }

    if !duplicate_found {
        items.push(LearningItem {
            category: clean_cat.clone(),
            content: sanitized_learning.clone(),
            is_pinned,
        });

        // Enforce FIFO cap of 30 items ONLY on non-pinned (transient) items
        let transient_count = items.iter().filter(|i| !i.is_pinned).count();
        if transient_count > MAX_LEARNINGS_FIFO {
            let mut drop_needed = transient_count - MAX_LEARNINGS_FIFO;
            items.retain(|i| {
                if !i.is_pinned && drop_needed > 0 {
                    drop_needed -= 1;
                    false
                } else {
                    true
                }
            });
        }
    }

    write_learnings_file(proj_path, &items)?;
    let pin_label = if is_pinned { " (PINNED)" } else { "" };
    info!("Saved project learning in category '{}{}'", clean_cat, pin_label);

    Ok(format!(
        "# Project Learning Saved\n\n- Category: `{}`{}\n- Learning: {}\n- Total Memorized Items: {}\n- File: `.agent-context/learnings.md`",
        clean_cat, pin_label, sanitized_learning, items.len()
    ))
}

#[cfg(test)]
#[path = "../learnings_tests.rs"]
mod tests;

