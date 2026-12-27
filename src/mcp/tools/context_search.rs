use serde_json::Value;
use std::path::Path;

use crate::mcp::state::ServerState;
use super::helpers::{embed_query_with_model_for_project, ensure_indexed};

pub(crate) fn handle_search(
    query: &str,
    proj_path: &Path,
    intent: Option<&str>,
    _state: &mut ServerState,
) -> String {
    if query.trim().is_empty() {
        return "Error: query is required for search operation. Example: project_context(operation=\"search\", project_path=\"...\", query=\"search_term\")".to_string();
    }

    let db_opt = ensure_indexed(proj_path);
    let mut results = Vec::new();
    let mut source = "fallback_scan";
    let mut detected_intent = crate::context::search::SearchIntent::Universal;
    let mut top_hit: Option<(String, Option<String>, usize, f64, &'static str)> = None;
    let mut top_raw_vector_score: Option<f32> = None;

    if let Some(ref db) = db_opt {
        let precomputed_query = if crate::config::is_remote_mode() {
            embed_query_with_model_for_project(proj_path, query)
        } else {
            None
        };
        let (code_model, primary_model) = if crate::config::is_remote_mode() {
            (None, None)
        } else {
            let cm = crate::ml::embeddings::code_model::try_code_embedding_model(proj_path);
            let pm = if cm.is_none() {
                crate::ml::embeddings::try_cached_model()
            } else {
                None
            };
            (cm, pm)
        };
        let active_model = precomputed_query
            .as_ref()
            .map(|(m, _)| m.as_str())
            .or_else(|| code_model.as_ref().map(|m| m.model_id()))
            .or_else(|| primary_model.as_ref().map(|m| m.model_id()));
        let exec = crate::context::search::execute_ranked_search_for_model(
            db,
            query,
            intent,
            10,
            active_model,
            |q| {
                if let Some((_, ref vec)) = precomputed_query {
                    return Some(vec.clone());
                }
                if crate::config::is_remote_mode() {
                    return None;
                }
                let _permit = crate::ml::ml_queue().acquire();
                if let Some(ref m) = code_model {
                    m.embed_text(q, Some("query")).ok()
                } else {
                    primary_model.as_ref()?.embed_text(q, Some("query")).ok()
                }
            },
        );
        source = exec.source;
        detected_intent = exec.intent;
        top_raw_vector_score = exec.top_raw_vector_score;

        if let Some(first) = exec.results.first() {
            let is_synthetic_range = first.name.starts_with('L')
                && first.name[1..].split_once('-').is_some_and(|(a, b)| {
                    !a.is_empty()
                        && !b.is_empty()
                        && a.bytes().all(|c| c.is_ascii_digit())
                        && b.bytes().all(|c| c.is_ascii_digit())
                });
            let sym_opt = match first.source {
                "symbol_fts" | "symbol_vector" if !first.name.is_empty() => Some(first.name.clone()),
                "hybrid_rrf" if !first.name.is_empty() && !is_synthetic_range => {
                    Some(first.name.clone())
                }
                _ => None,
            };
            top_hit = Some((
                first.path.clone(),
                sym_opt,
                first.line,
                first.score,
                first.source,
            ));
        }

        for r in exec.results {
            let label = match r.source {
                "file_match" => format!("({:.2}) [file]", r.score),
                "alias_cache" => format!("({:.2}) [alias cache]", (r.score / 2.0).clamp(0.0, 1.0)),
                "symbol_fts" => format!("({:.2}) [sym:bm25]", r.score),
                "symbol_vector" => format!("({:.2}) [sym:vec]", r.score),
                "content_fts" => format!("({:.2}) [fts]", r.score),
                "content_vector" => format!("({:.2}) [rag]", r.score),
                "hybrid_rrf" => format!("({:.2}) [hybrid]", r.score),
                other => format!("({:.2}) [{}]", r.score, other),
            };

            let line_fmt = if let Some(end) = r.end_line {
                format!("{}:L{}-{}", r.path, r.line, end)
            } else {
                format!("{}:L{}", r.path, r.line)
            };

            if let Some(snip) = r.snippet {
                results.push(format!("- {} → `{}` {}", line_fmt, snip.replace('\n', " "), label));
            } else {
                results.push(format!("- {} → `{}` {}", line_fmt, r.name, label));
            }
        }
    }

    // Phase 6: Multi-Project Cascade (<20ms)
    if results.is_empty() {
        let linked = crate::context::multi_project::discover_linked_projects(proj_path);
        if !linked.is_empty() {
            let syms = crate::context::multi_project::search_linked_symbols(&linked, query, 5);
            if !syms.is_empty() {
                source = "linked_symbol";
                for (proj_name, path, name, line) in syms {
                    results.push(format!(
                        "- linked:{}/{}:L{} → `{}` [linked symbol: {}]",
                        proj_name, path, line, name, proj_name
                    ));
                }
            } else {
                let content_hits = crate::context::multi_project::search_linked_content(&linked, query, 5);
                if !content_hits.is_empty() {
                    source = "linked_content";
                    for (proj_name, path, start, end, snip) in content_hits {
                        results.push(format!(
                            "- linked:{}/{}:L{}-{} → `{}` [linked content: {}]",
                            proj_name, path, start, end, snip.replace('\n', " "), proj_name
                        ));
                    }
                }
            }
        }
    }

    // Auto-Learn: learn top result only if natural language multi-word conceptual query
    let is_code_syntax = query.chars().any(|c| matches!(c, '@' | '(' | ')' | '{' | '}' | '[' | ']' | ';' | ':' | '<' | '>' | '=' | '.' | '/' | '\\' | '"' | '\'' | '!' | '$' | '%' | '^' | '&' | '*' | '+' | '~' | '`'));
    let word_count = query.split_whitespace().count();
    let can_auto_learn = !results.is_empty()
        && source != "alias_cache"
        && !source.starts_with("linked_")
        && detected_intent != crate::context::search::SearchIntent::Logic
        && !is_code_syntax
        && word_count >= 2
        && query.trim().len() >= 4;

    if can_auto_learn
        && let (Some(db), Some((top_path, top_sym, top_line, top_score, top_src))) =
            (&db_opt, &top_hit)
        && *top_score >= 0.70
        && !top_path.trim().is_empty()
    {
        let alias_eligible = match *top_src {
            "file_match" | "symbol_fts" | "hybrid_rrf" => true,
            "symbol_vector" | "content_vector" => {
                top_raw_vector_score.is_some_and(|s| s >= 0.65)
            }
            _ => false,
        };
        if alias_eligible {
            let _ = db.upsert_alias(query, top_path, top_sym.as_deref(), Some(*top_line));
        }
    }

    let intent_tag = match detected_intent {
        crate::context::search::SearchIntent::Logic => "Logic",
        crate::context::search::SearchIntent::Guidance => "Guidance",
        crate::context::search::SearchIntent::Universal => "Universal",
    };

    format!(
        "# Context Search Results for '{}' [Intent: {} | Source: {}]\n\n{}",
        query,
        intent_tag,
        source,
        if results.is_empty() {
            "No matches found.".to_string()
        } else {
            results.join("\n")
        }
    )
}

pub(crate) fn handle_navigate(
    arguments: &Value,
    query: &str,
    proj_path: &Path,
    _state: &mut ServerState,
) -> Result<String, (i32, String)> {
    let trimmed_query = query.trim();
    if trimmed_query.is_empty() {
        return Err((-32602, "Error: query is required for navigate operation.".to_string()));
    }

    let scope = arguments
        .get("scope")
        .and_then(|s| s.as_str())
        .unwrap_or("all");
    if !matches!(scope, "all" | "files" | "symbols" | "edges" | "content" | "linked") {
        return Err((
            -32602,
            format!(
                "Invalid scope '{}'. Expected one of: all, files, symbols, edges, content, linked.",
                scope
            ),
        ));
    }

    let db_opt = ensure_indexed(proj_path);
    let mut sections = Vec::new();

    if let Some(ref db) = db_opt {
        // 1. Alias section
        if matches!(scope, "all" | "symbols" | "files")
            && let Ok(aliases) = db.lookup_aliases(trimmed_query, 5)
            && !aliases.is_empty()
        {
            let lines: Vec<String> = aliases
                .iter()
                .map(|a| {
                    format!(
                        "- {}:L{} → `{}` (confidence: {:.2})",
                        a.resolved_path,
                        a.resolved_line.unwrap_or(1),
                        a.resolved_symbol.as_deref().unwrap_or("—"),
                        a.confidence
                    )
                })
                .collect();
            sections.push(format!("## From Alias Cache (Instant)\n\n{}", lines.join("\n")));
        }

        // 2. File index section
        if (scope == "all" || scope == "files")
            && let Ok(files) = db.search_files(trimmed_query, 15)
            && !files.is_empty()
        {
            let lines: Vec<String> = files
                .iter()
                .map(|f| {
                    if f.top_symbols.is_empty() {
                        format!("- {}", f.path)
                    } else {
                        format!("- {} (symbols: {})", f.path, f.top_symbols.join(", "))
                    }
                })
                .collect();
            sections.push(format!("## From File Index\n\n{}", lines.join("\n")));
        }

        // 3. Symbol FTS section
        if (scope == "all" || scope == "symbols")
            && let Ok(syms) = db.search_symbols(trimmed_query, 5)
            && !syms.is_empty()
        {
            let lines: Vec<String> = syms
                .iter()
                .map(|(p, n, l)| format!("- {}:L{} → `{}`", p, l, n))
                .collect();
            sections.push(format!("## From Symbol Index (FTS5)\n\n{}", lines.join("\n")));
        }

        // 4. Content FTS section
        if (scope == "all" || scope == "content")
            && let Ok(content_hits) = db.search_content_fts(trimmed_query, 5)
            && !content_hits.is_empty()
        {
            let lines: Vec<String> = content_hits
                .iter()
                .map(|(p, s, e, snip)| {
                    format!("- {}:L{}-{} → `{}`", p, s, e, snip.replace('\n', " "))
                })
                .collect();
            sections.push(format!("## From Content Full-Text (FTS5)\n\n{}", lines.join("\n")));
        }

        // 5. Vector Semantic section (only embed when vector scopes are requested)
        if matches!(scope, "all" | "symbols" | "content")
            && let Some((model_id, qv)) = embed_query_with_model_for_project(proj_path, trimmed_query)
        {
            if (scope == "all" || scope == "symbols")
                && let Ok(sym_vecs) = db.vector_search_symbols_for_model(&qv, 5, 0.50, Some(&model_id))
                && !sym_vecs.is_empty()
            {
                let lines: Vec<String> = sym_vecs
                    .iter()
                    .map(|v| {
                        format!(
                            "- {}:L{} → `{}` (cosine: {:.2})",
                            v.file_path, v.start_line, v.name, v.score
                        )
                    })
                    .collect();
                sections.push(format!("## From Symbol Semantic Vector\n\n{}", lines.join("\n")));
            }

            if (scope == "all" || scope == "content")
                && let Ok(chunk_vecs) = db.vector_search_chunks_for_model(&qv, 5, 0.45, Some(&model_id))
                && !chunk_vecs.is_empty()
            {
                let lines: Vec<String> = chunk_vecs
                    .iter()
                    .map(|c| {
                        format!(
                            "- {}:L{}-{} (cosine: {:.2})",
                            c.file_path, c.start_line, c.end_line, c.score
                        )
                    })
                    .collect();
                sections.push(format!(
                    "## From RAG Code Chunk Semantic Vector\n\n{}",
                    lines.join("\n")
                ));
            }
        }

        // 6. Related Graph Edges
        if (scope == "all" || scope == "edges")
            && let Ok(related) = db.search_related_symbols(trimmed_query)
            && !related.is_empty()
        {
            let lines: Vec<String> = related
                .iter()
                .map(|(s1, edge, s2)| format!("- `{}` --[{}]--> `{}`", s1, edge, s2))
                .collect();
            sections.push(format!("## Related Graph Symbols (DAG)\n\n{}", lines.join("\n")));
        }
    }

    // 7. Linked Projects section
    let linked = crate::context::multi_project::discover_linked_projects(proj_path);
    if !linked.is_empty() && (scope == "all" || scope == "symbols" || scope == "linked") {
        let syms = crate::context::multi_project::search_linked_symbols(&linked, trimmed_query, 5);
        if !syms.is_empty() {
            let lines: Vec<String> = syms
                .into_iter()
                .map(|(proj, p, n, l)| format!("- linked:{}/{}:L{} → `{}`", proj, p, l, n))
                .collect();
            sections.push(format!(
                "## From Linked Projects (Cross-Workspace)\n\n{}",
                lines.join("\n")
            ));
        }
    }

    Ok(format!(
        "# Code Graph Navigation for '{}'\n\n{}",
        trimmed_query,
        if sections.is_empty() {
            "No navigation nodes found.".to_string()
        } else {
            sections.join("\n\n")
        }
    ))
}
