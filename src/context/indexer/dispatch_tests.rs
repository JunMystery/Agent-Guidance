use rusqlite::Connection;
use std::fs;
use std::path::PathBuf;

fn temp_dir_for_test(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("ag_test_{}_{}_{}", name, std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros()));
    let _ = fs::remove_dir_all(&p);
    p
}

fn insert_test_file(conn: &Connection, path: &str) {
    conn.execute(
        "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES (?1, 'h', 1, 1, 1)",
        rusqlite::params![path],
    ).unwrap();
}

#[allow(clippy::too_many_arguments)]
fn insert_test_symbol(conn: &Connection, id: &str, name: &str, kind: &str, path: &str, parent: Option<&str>, start: usize, end: usize) {
    conn.execute(
        "INSERT INTO symbols (id, name, kind, file_path, parent, start_line, end_line, signature)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        rusqlite::params![id, name, kind, path, parent, start as i64, end as i64, format!("sig {}", name)],
    ).unwrap();
}

#[test]
fn test_dispatch_polyglot_trait_interface_protocol_and_verb_suppression() {
    let mut conn = Connection::open_in_memory().unwrap();
    crate::context::db::schema::init_schema(&mut conn).unwrap();
    let dir = temp_dir_for_test("dispatch_all");
    let src_dir = dir.join("src");
    fs::create_dir_all(&src_dir).unwrap();

    let files = [
        ("lib.rs", "pub trait Processor { fn process(&self, data: &str); }"),
        ("worker.rs", "use super::Processor;\npub struct BatchWorker;\nimpl Processor for BatchWorker { fn process(&self, data: &str) { println!(\"{}\", data); } }"),
        ("logger.ts", "export interface Logger { log(msg: string): void; }"),
        ("console.ts", "export class ConsoleLogger implements Logger { log(msg: string): void { console.log(msg); } }"),
        ("a.rs", "pub trait Stringer { fn string(&self) -> String; }"),
        ("b.rs", "use super::Stringer; pub struct Item; impl Stringer for Item { fn string(&self) -> String { String::new() } }"),
        ("repo.py", "class Repository:\n    def find_all(self):\n        pass\n"),
        ("sql_repo.py", "from repo import Repository\nclass SqlRepository(Repository):\n    def find_all(self):\n        return []\n"),
        ("iface.go", "package main\ntype Notifier interface { Notify(msg string) }\n"),
        ("impl.go", "package main\ntype EmailNotifier struct{}\nfunc (e *EmailNotifier) Notify(msg string){}\nvar _ Notifier = (*EmailNotifier)(nil)\n"),
        ("traits.rs", "pub trait TaskHandler { fn handle(&self); }"),
        ("handler.rs", "use crate::tasks::TaskHandler; pub struct MyHandler; impl tasks::TaskHandler for MyHandler { fn handle(&self) {} }"),
    ];
    for (name, body) in files {
        fs::write(src_dir.join(name), body).unwrap();
        insert_test_file(&conn, &format!("src/{name}"));
    }

    let syms = [
        ("src/lib.rs::trait::Processor::L1", "Processor", "trait", "src/lib.rs", None),
        ("src/lib.rs::function::process::L1", "process", "function", "src/lib.rs", Some("Processor")),
        ("src/worker.rs::struct::BatchWorker::L2", "BatchWorker", "struct", "src/worker.rs", None),
        ("src/worker.rs::function::process::L3", "process", "function", "src/worker.rs", Some("BatchWorker")),
        ("src/logger.ts::interface::Logger::L1", "Logger", "interface", "src/logger.ts", None),
        ("src/logger.ts::function::log::L1", "log", "function", "src/logger.ts", Some("Logger")),
        ("src/console.ts::class::ConsoleLogger::L1", "ConsoleLogger", "class", "src/console.ts", None),
        ("src/console.ts::function::log::L1", "log", "function", "src/console.ts", Some("ConsoleLogger")),
        ("src/a.rs::trait::Stringer::L1", "Stringer", "trait", "src/a.rs", None),
        ("src/a.rs::function::string::L1", "string", "function", "src/a.rs", Some("Stringer")),
        ("src/b.rs::struct::Item::L1", "Item", "struct", "src/b.rs", None),
        ("src/b.rs::function::string::L1", "string", "function", "src/b.rs", Some("Item")),
        ("src/repo.py::class::Repository::L1", "Repository", "class", "src/repo.py", None),
        ("src/repo.py::function::find_all::L2", "find_all", "function", "src/repo.py", Some("Repository")),
        ("src/sql_repo.py::class::SqlRepository::L2", "SqlRepository", "class", "src/sql_repo.py", None),
        ("src/sql_repo.py::function::find_all::L3", "find_all", "function", "src/sql_repo.py", Some("SqlRepository")),
        ("src/iface.go::interface::Notifier::L2", "Notifier", "interface", "src/iface.go", None),
        ("src/iface.go::function::Notify::L2", "Notify", "function", "src/iface.go", Some("Notifier")),
        ("src/impl.go::struct::EmailNotifier::L2", "EmailNotifier", "struct", "src/impl.go", None),
        ("src/impl.go::function::Notify::L3", "Notify", "function", "src/impl.go", Some("EmailNotifier")),
        ("src/traits.rs::trait::TaskHandler::L1", "TaskHandler", "trait", "src/traits.rs", None),
        ("src/traits.rs::function::handle::L1", "handle", "function", "src/traits.rs", Some("TaskHandler")),
        ("src/handler.rs::struct::MyHandler::L1", "MyHandler", "struct", "src/handler.rs", None),
        ("src/handler.rs::function::handle::L1", "handle", "function", "src/handler.rs", Some("MyHandler")),
    ];
    for (id, name, kind, path, parent) in syms {
        insert_test_symbol(&conn, id, name, kind, path, parent, 1, 3);
    }

    let _ = crate::context::indexer::cross_edges::resolve_all_cross_edges(&mut conn, &dir).unwrap();
    let mut stmt = conn.prepare("SELECT edge_type, source_id, target_id FROM symbol_edges WHERE edge_type IN ('implements_trait', 'implements_method', 'dynamic_dispatch')").unwrap();
    let rows: Vec<(String, String, String)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().flatten().collect();

    assert!(rows.iter().any(|(t, s, tg)| t == "implements_trait" && s.contains("BatchWorker") && tg.contains("Processor")));
    assert!(rows.iter().any(|(t, s, tg)| t == "implements_method" && s.contains("src/worker.rs::function::process") && tg.contains("src/lib.rs::function::process")));
    assert!(rows.iter().any(|(t, s, tg)| t == "implements_trait" && s.contains("ConsoleLogger") && tg.contains("Logger")));
    assert!(rows.iter().any(|(t, s, tg)| t == "implements_method" && s.contains("src/console.ts::function::log") && tg.contains("src/logger.ts::function::log")));
    assert!(!rows.iter().any(|(t, _, _)| t == "dynamic_dispatch"), "Generic verb 'string' must not synthesize dynamic_dispatch");
    assert!(rows.iter().any(|(t, s, tg)| t == "implements_trait" && s.contains("SqlRepository") && tg.contains("Repository")));
    assert!(rows.iter().any(|(t, s, tg)| t == "implements_trait" && s.contains("EmailNotifier") && tg.contains("Notifier")));
    assert!(rows.iter().any(|(t, s, tg)| t == "implements_trait" && s.contains("MyHandler") && tg.contains("TaskHandler")));

    let _ = fs::remove_dir_all(&dir);
}
