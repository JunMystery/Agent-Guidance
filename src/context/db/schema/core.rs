use anyhow::Result;
use rusqlite::Transaction;

pub fn create_core_tables(tx: &Transaction) -> Result<()> {
    tx.execute(
        "CREATE TABLE IF NOT EXISTS files (
            path TEXT PRIMARY KEY,
            content_hash TEXT NOT NULL,
            size INTEGER NOT NULL,
            modified_at INTEGER NOT NULL,
            indexed_at INTEGER NOT NULL
        );",
        [],
    )?;

    tx.execute(
        "CREATE TABLE IF NOT EXISTS symbols (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            kind TEXT NOT NULL,
            file_path TEXT NOT NULL,
            parent TEXT,
            start_line INTEGER NOT NULL,
            end_line INTEGER NOT NULL,
            signature TEXT,
            language TEXT DEFAULT 'unknown',
            namespace TEXT,
            receiver TEXT,
            is_abstract INTEGER DEFAULT 0,
            doc_comment TEXT,
            FOREIGN KEY (file_path) REFERENCES files(path) ON DELETE CASCADE
        );",
        [],
    )?;

    // Safe backward compatibility migrations
    let _ = tx.execute("ALTER TABLE symbols ADD COLUMN language TEXT DEFAULT 'unknown';", []);
    let _ = tx.execute("ALTER TABLE symbols ADD COLUMN namespace TEXT;", []);
    let _ = tx.execute("ALTER TABLE symbols ADD COLUMN receiver TEXT;", []);
    let _ = tx.execute("ALTER TABLE symbols ADD COLUMN is_abstract INTEGER DEFAULT 0;", []);
    let _ = tx.execute("ALTER TABLE symbols ADD COLUMN doc_comment TEXT;", []);

    let existing_fts_sql: Option<String> = tx
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='symbols_fts'",
            [],
            |r| r.get(0),
        )
        .ok();
    let needs_fts_rebuild = existing_fts_sql
        .as_deref()
        .is_some_and(|sql| !sql.to_ascii_lowercase().contains("doc_comment"));
    if needs_fts_rebuild {
        tx.execute("DROP TRIGGER IF EXISTS symbols_ai;", [])?;
        tx.execute("DROP TRIGGER IF EXISTS symbols_ad;", [])?;
        tx.execute("DROP TRIGGER IF EXISTS symbols_au;", [])?;
        tx.execute("DROP TABLE IF EXISTS symbols_fts;", [])?;
    }

    tx.execute(
        "CREATE VIRTUAL TABLE IF NOT EXISTS symbols_fts USING fts5(
            name,
            kind,
            signature,
            doc_comment,
            content='symbols',
            content_rowid='rowid'
        );",
        [],
    )?;

    tx.execute(
        "CREATE INDEX IF NOT EXISTS idx_symbols_file_path ON symbols(file_path);",
        [],
    )?;
    tx.execute(
        "CREATE INDEX IF NOT EXISTS idx_files_modified_at ON files(modified_at);",
        [],
    )?;

    // FTS5 Triggers for symbols
    tx.execute(
        "CREATE TRIGGER IF NOT EXISTS symbols_ai AFTER INSERT ON symbols BEGIN
            INSERT INTO symbols_fts(rowid, name, kind, signature, doc_comment) VALUES (new.rowid, new.name, new.kind, new.signature, new.doc_comment);
        END;",
        [],
    )?;
    tx.execute(
        "CREATE TRIGGER IF NOT EXISTS symbols_ad AFTER DELETE ON symbols BEGIN
            INSERT INTO symbols_fts(symbols_fts, rowid, name, kind, signature, doc_comment) VALUES('delete', old.rowid, old.name, old.kind, old.signature, old.doc_comment);
        END;",
        [],
    )?;
    tx.execute(
        "CREATE TRIGGER IF NOT EXISTS symbols_au AFTER UPDATE ON symbols BEGIN
            INSERT INTO symbols_fts(symbols_fts, rowid, name, kind, signature, doc_comment) VALUES('delete', old.rowid, old.name, old.kind, old.signature, old.doc_comment);
            INSERT INTO symbols_fts(rowid, name, kind, signature, doc_comment) VALUES (new.rowid, new.name, new.kind, new.signature, new.doc_comment);
        END;",
        [],
    )?;
    if needs_fts_rebuild {
        tx.execute("INSERT INTO symbols_fts(symbols_fts) VALUES('rebuild');", [])?;
    }

    Ok(())
}
