use anyhow::Result;
use rusqlite::Connection;
use std::path::Path;

pub mod schema;
pub mod aliases;
pub mod context_vector;
pub mod file_search;
pub mod semantic;
pub mod storage;
pub mod vectors;

pub use vectors::{bytes_to_f32_vec, cosine_similarity};

pub struct CodeGraphDb {
    pub(crate) conn: Connection,
}

impl CodeGraphDb {
    pub fn open(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path)?;
        let _ = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get::<_, String>(0));
        // Must be set before table creation so `PRAGMA incremental_vacuum` in `prune_orphaned_files`
        // actually reclaims freelist pages on newly created databases.
        let _ = conn.pragma_update(None, "auto_vacuum", "INCREMENTAL");
        let _ = conn.busy_timeout(std::time::Duration::from_millis(5000));
        let _ = conn.pragma_update(None, "synchronous", "NORMAL");
        let _ = conn.pragma_update(None, "foreign_keys", "ON");

        let mut db = Self { conn };
        db.init_schema()?;
        Ok(db)
    }

    pub fn open_for_project(project_path: &Path) -> Result<Self> {
        crate::mcp::impact::ensure_agent_context_gitignored(project_path);
        let db_path = project_path.join(".agent-context").join("code_graph.db");
        Self::open(&db_path)
    }

    pub fn open_read_only(db_path: &Path) -> Result<Self> {
        let conn = Connection::open_with_flags(
            db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(std::time::Duration::from_millis(5000))?;
        Ok(Self { conn })
    }

    pub fn file_count(&self) -> Result<i64> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0))?;
        Ok(count)
    }

    fn init_schema(&mut self) -> Result<()> {
        schema::init_schema(&mut self.conn)?;
        vectors::invalidate_if_empty(&self.conn);
        Ok(())
    }
}

pub(crate) const PHASE2_BIND_CHUNK_SIZE: usize = 500;

/// Escapes SQL `LIKE` wildcards (`\`, `%`, `_`) for use with `ESCAPE '\'`.
pub(crate) fn escape_like_literal(input: &str) -> String {
    let mut escaped = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' | '%' | '_' => {
                escaped.push('\\');
                escaped.push(ch);
            }
            _ => escaped.push(ch),
        }
    }
    escaped
}

fn sanitize_fts5_tokens(query: &str) -> Vec<String> {
    let cleaned: String = query
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c.is_whitespace() || c == '_' {
                c
            } else {
                ' '
            }
        })
        .collect();

    cleaned
        .split_whitespace()
        .filter(|t| {
            !t.eq_ignore_ascii_case("AND")
                && !t.eq_ignore_ascii_case("OR")
                && !t.eq_ignore_ascii_case("NOT")
                && !t.eq_ignore_ascii_case("NEAR")
        })
        .map(str::to_string)
        .collect()
}

pub fn sanitize_fts5_query(query: &str) -> String {
    // Strip FTS5 operators and special chars: double quotes, asterisks, AND, OR, NOT, NEAR, etc.
    let tokens = sanitize_fts5_tokens(query);
    if tokens.is_empty() {
        String::new()
    } else {
        tokens
            .iter()
            .map(|t| format!("\"{}\"", t))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

const FTS_STOP_WORDS: &[&str] = &[
    "how", "to", "use", "what", "is", "the", "a", "an", "in", "for",
    "of", "on", "with", "do", "does", "can", "should", "guide", "docs",
    "test", "tests", "find", "search", "get", "check", "view", "run",
    "where", "which", "about", "from", "this", "that", "into", "please",
    "show", "explain", "list", "tell", "need", "want", "code", "file",
    "function", "method",
];

/// Builds a relaxed `OR`-joined FTS5 query from >= 2 non-stopword content tokens (capped at 8).
pub fn sanitize_fts5_or_query(query: &str) -> String {
    let mut seen = std::collections::HashSet::new();
    let mut selected = Vec::new();
    for tok in sanitize_fts5_tokens(query) {
        if tok.chars().count() < 2 {
            continue;
        }
        let lower = tok.to_lowercase();
        if FTS_STOP_WORDS.contains(&lower.as_str()) {
            continue;
        }
        if seen.insert(lower) {
            selected.push(format!("\"{}\"", tok));
            if selected.len() >= 8 {
                break;
            }
        }
    }
    if selected.len() < 2 {
        String::new()
    } else {
        selected.join(" OR ")
    }
}


#[cfg(test)]
#[path = "../db_tests.rs"]
mod tests;

