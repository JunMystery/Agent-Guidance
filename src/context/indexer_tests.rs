    use super::*;

    #[test]
    fn test_extract_symbols_chunks_and_edges_uses_symbol_id() {
        let pay_code = "pub struct PaymentService { api_key: String }\nimpl PaymentService {\n    pub fn process_payment(&self, amount: u64) -> bool {\n        let timeout = 30;\n        true\n    }\n}\n";
        let symbols = extract_symbols_from_content("src/payment.rs", pay_code);
        assert!(symbols.iter().any(|s| s.name == "PaymentService" && s.kind == "struct") && symbols.iter().any(|s| s.name == "process_payment" && s.kind == "function"));
        let chunks = chunk_code_content("src/payment.rs", pay_code, 50, 10);
        assert!(chunks.len() == 2 && chunks.iter().any(|c| c.text.contains("process_payment")));

        let app_code = "pub fn helper() -> bool { true }\npub fn main_runner() { helper(); }\n";
        let app_syms = extract_symbols_from_content("src/app.rs", app_code);
        let edges = extract_edges_from_content("src/app.rs", app_code, &app_syms);
        assert!(!edges.is_empty());
        assert!(edges[0].edge_type == "calls" && edges[0].source_id.contains("src/app.rs::function::main_runner") && edges[0].target_id.contains("src/app.rs::function::helper"));
    }

    #[test]
    fn test_cross_edges_verb_suppression_imports_file_and_shares_package() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::context::db::schema::init_schema(&mut conn).unwrap();
        let dir = std::env::temp_dir().join(format!("test_cross_edges_all_{}_{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pkg")).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();

        for f in ["pkg/a.rs", "pkg/b.rs", "src/utils.ts", "src/app.ts", "src/A.kt", "src/B.kt"] {
            conn.execute("INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES (?1, 'h', 1, 1, 1)", [f]).unwrap();
        }
        std::fs::write(dir.join("pkg/a.rs"), "pub fn new() {}").unwrap();
        std::fs::write(dir.join("pkg/b.rs"), "pub fn caller() { new(); }").unwrap();
        std::fs::write(dir.join("src/utils.ts"), "export const PI = 3.14;").unwrap();
        std::fs::write(dir.join("src/app.ts"), "import { PI } from './utils';").unwrap();
        let kt_a = "package com.example\nfun foo() {}\n";
        let kt_b = "package com.example\nfun bar() {}\n";
        std::fs::write(dir.join("src/A.kt"), kt_a).unwrap();
        std::fs::write(dir.join("src/B.kt"), kt_b).unwrap();

        for (id, name, kind, path, sig) in [
            ("pkg/a.rs::function::new::L1", "new", "function", "pkg/a.rs", "pub fn new()"),
            ("pkg/b.rs::function::caller::L1", "caller", "function", "pkg/b.rs", "pub fn caller()"),
            ("src/utils.ts::module::utils.ts::L1", "utils.ts", "module", "src/utils.ts", "mod src/utils.ts"),
            ("src/app.ts::module::app.ts::L1", "app.ts", "module", "src/app.ts", "mod src/app.ts"),
        ] {
            conn.execute(
                "INSERT INTO symbols (id, name, kind, file_path, parent, start_line, end_line, signature) VALUES (?1, ?2, ?3, ?4, NULL, 1, 5, ?5)",
                rusqlite::params![id, name, kind, path, sig],
            ).unwrap();
        }
        for s in extract_symbols_from_content("src/A.kt", kt_a).into_iter().chain(extract_symbols_from_content("src/B.kt", kt_b)) {
            let path = if s.id.contains("A.kt") { "src/A.kt" } else { "src/B.kt" };
            conn.execute(
                "INSERT INTO symbols (id, name, kind, file_path, parent, start_line, end_line, signature) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                rusqlite::params![s.id, s.name, s.kind, path, s.parent, s.start_line as i64, s.end_line as i64, s.signature],
            ).unwrap();
        }

        let _ = cross_edges::resolve_all_cross_edges(&mut conn, &dir).unwrap();
        let mut stmt = conn.prepare("SELECT edge_type, source_id, target_id FROM symbol_edges").unwrap();
        let rows: Vec<(String, String, String)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().flatten().collect();

        assert!(!rows.iter().any(|(t, _, _)| t == "calls"), "Generic verb 'new' must not be linked across files");
        let imports: Vec<_> = rows.iter().filter(|(t, _, _)| t == "imports_file").collect();
        assert_eq!(imports.len(), 1);
        assert_eq!((imports[0].1.as_str(), imports[0].2.as_str()), ("src/app.ts::module::app.ts::L1", "src/utils.ts::module::utils.ts::L1"));
        assert!(rows.iter().any(|(t, _, _)| t == "shares_package"), "Files sharing package com.example must produce shares_package edge");

        let _ = std::fs::remove_dir_all(&dir);
    }
