//! Database Schema & IDL AST Extractor for SQL, Prisma, and GraphQL.

use super::types::{AstCall, AstLanguage, AstSymbol};
use regex::Regex;
use std::sync::LazyLock;

// SQL Regexes
static SQL_TABLE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)create\s+(table|view|index|procedure|function|trigger)\s+(?:if\s+not\s+exists\s+)?([a-zA-Z0-9_"]+)"#).unwrap()
});

static SQL_REFERENCES_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)references\s+([a-zA-Z0-9_"]+)\s*\("#).unwrap()
});

// Prisma Regexes
static PRISMA_MODEL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^\s*(model|enum|datasource|generator)\s+([A-Za-z0-9_]+)\s*\{"#).unwrap()
});

static PRISMA_FIELD_TYPE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s*[a-zA-Z0-9_]+\s+([A-Z][A-Za-z0-9_]+)(?:\[\])?\s*"#).unwrap()
});

// GraphQL Regexes
static GQL_TYPE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^\s*(type|interface|enum|union|input)\s+([A-Za-z0-9_]+)"#).unwrap()
});

static GQL_FIELD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#":\s*\[?([A-Z][A-Za-z0-9_]+)!?\]?!"#).unwrap()
});

/// Extracts database schema symbols (tables, views, models, GraphQL types).
pub fn extract_symbols(content: &str, lang: AstLanguage) -> Vec<AstSymbol> {
    let mut symbols = Vec::new();
    let lines: Vec<&str> = content.lines().collect();

    match lang {
        AstLanguage::Sql => {
            for (idx, line) in lines.iter().enumerate() {
                let line_num = idx + 1;
                if let Some(cap) = SQL_TABLE_RE.captures(line)
                    && let (Some(kind_m), Some(name_m)) = (cap.get(1), cap.get(2)) {
                        let name = clean_ident(name_m.as_str());
                        let kind = match kind_m.as_str().to_ascii_lowercase().as_str() {
                            "view" => "view",
                            "index" => "index",
                            "procedure" | "function" => "function",
                            "trigger" => "trigger",
                            _ => "table",
                        };
                        symbols.push(build_sym(&name, kind, line_num, &lines, lang));
                    }
            }
        }
        AstLanguage::Prisma => {
            for cap in PRISMA_MODEL_RE.captures_iter(content) {
                if let (Some(kind_m), Some(name_m)) = (cap.get(1), cap.get(2)) {
                    let line = line_number(content, name_m.start());
                    symbols.push(build_sym(name_m.as_str(), kind_m.as_str(), line, &lines, lang));
                }
            }
        }
        AstLanguage::Graphql => {
            for cap in GQL_TYPE_RE.captures_iter(content) {
                if let (Some(kind_m), Some(name_m)) = (cap.get(1), cap.get(2)) {
                    let line = line_number(content, name_m.start());
                    symbols.push(build_sym(name_m.as_str(), kind_m.as_str(), line, &lines, lang));
                }
            }
        }
        _ => {}
    }

    symbols
}

/// Extracts cross-table relationships, Prisma model relations, and GraphQL field types.
pub fn extract_calls(content: &str, lang: AstLanguage) -> Vec<AstCall> {
    let mut calls = Vec::new();
    let lines: Vec<&str> = content.lines().collect();

    match lang {
        AstLanguage::Sql => {
            for (idx, line) in lines.iter().enumerate() {
                let line_num = idx + 1;
                for cap in SQL_REFERENCES_RE.captures_iter(line) {
                    if let Some(m) = cap.get(1) {
                        calls.push(AstCall {
                            caller_name: None,
                            callee_name: clean_ident(m.as_str()),
                            line: line_num,
                            receiver: None,
                            namespace: None,
                        });
                    }
                }
            }
        }
        AstLanguage::Prisma => {
            for (idx, line) in lines.iter().enumerate() {
                let line_num = idx + 1;
                let trimmed = line.trim();
                if let Some(cap) = PRISMA_FIELD_TYPE_RE.captures(trimmed)
                    && let Some(m) = cap.get(1) {
                        let ty = m.as_str();
                        if !is_prisma_scalar(ty) {
                            calls.push(AstCall {
                                caller_name: None,
                                callee_name: ty.to_string(),
                                line: line_num,
                                receiver: None,
                                namespace: None,
                            });
                        }
                    }
            }
        }
        AstLanguage::Graphql => {
            for (idx, line) in lines.iter().enumerate() {
                let line_num = idx + 1;
                for cap in GQL_FIELD_RE.captures_iter(line) {
                    if let Some(m) = cap.get(1) {
                        let ty = m.as_str();
                        if !is_graphql_scalar(ty) {
                            calls.push(AstCall {
                                caller_name: None,
                                callee_name: ty.to_string(),
                                line: line_num,
                                receiver: None,
                                namespace: None,
                            });
                        }
                    }
                }
            }
        }
        _ => {}
    }

    calls
}

fn build_sym(name: &str, kind: &str, line: usize, lines: &[&str], lang: AstLanguage) -> AstSymbol {
    let sig = lines.get(line.saturating_sub(1)).unwrap_or(&"").trim().to_string();
    AstSymbol {
        name: name.to_string(),
        kind: kind.to_string(),
        start_line: line,
        end_line: line,
        start_byte: 0,
        end_byte: 0,
        signature: sig,
        body_start_line: Some(line),
        body_end_line: Some(line),
        parent_symbol: None,
        package: None,
        language: lang.as_str().to_string(),
        doc_comment: None,
    }
}

fn clean_ident(s: &str) -> String {
    s.trim_matches('"').trim_matches('`').trim().to_string()
}

fn line_number(content: &str, byte_idx: usize) -> usize {
    let limit = byte_idx.min(content.len());
    content.as_bytes()[..limit].iter().filter(|&&b| b == b'\n').count() + 1
}

fn is_prisma_scalar(name: &str) -> bool {
    matches!(
        name,
        "String" | "Boolean" | "Int" | "BigInt" | "Float" | "Decimal" | "DateTime" | "Json" | "Bytes"
    )
}

fn is_graphql_scalar(name: &str) -> bool {
    matches!(name, "String" | "Int" | "Float" | "Boolean" | "ID")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sql_prisma_and_graphql_extraction() {
        let sql = "CREATE TABLE users (id INTEGER PRIMARY KEY, username TEXT NOT NULL);\n\
                   CREATE TABLE posts (id INTEGER PRIMARY KEY, user_id INTEGER REFERENCES users(id), title TEXT NOT NULL);\n\
                   CREATE TABLE reviews (id INT);\nCREATE TABLE trigger_logs (id INT);\nCREATE VIEW active_tables AS SELECT 1;\n";
        let syms = extract_symbols(sql, AstLanguage::Sql);
        for (name, kind) in [("users", "table"), ("posts", "table"), ("reviews", "table"), ("trigger_logs", "table"), ("active_tables", "view")] {
            assert!(syms.iter().any(|s| s.name == name && s.kind == kind), "missing SQL {kind} {name}");
        }
        assert!(extract_calls(sql, AstLanguage::Sql).iter().any(|c| c.callee_name == "users"));

        let prisma = "datasource db { provider = \"postgresql\" }\nmodel User {\n  id Int @id @default(autoincrement())\n  posts Post[]\n}\nmodel Post {\n  id Int @id\n  authorId Int\n  author User @relation(fields: [authorId], references: [id])\n}\n";
        let p_syms = extract_symbols(prisma, AstLanguage::Prisma);
        assert!(p_syms.iter().any(|s| s.name == "User" && s.kind == "model") && p_syms.iter().any(|s| s.name == "Post" && s.kind == "model"));
        let p_calls = extract_calls(prisma, AstLanguage::Prisma);
        assert!(p_calls.iter().any(|c| c.callee_name == "Post") && p_calls.iter().any(|c| c.callee_name == "User"));

        let gql = "type User { id: ID!\n  posts: [Post!]!\n}\ntype Post { id: ID!\n  title: String!\n}\n";
        let g_syms = extract_symbols(gql, AstLanguage::Graphql);
        assert!(g_syms.iter().any(|s| s.name == "User" && s.kind == "type") && g_syms.iter().any(|s| s.name == "Post" && s.kind == "type"));
        assert!(extract_calls(gql, AstLanguage::Graphql).iter().any(|c| c.callee_name == "Post"));
    }
}
