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

#[test]
fn test_dispatch_extended_oop_inheritance_tier1_and_tier2() {
    let mut conn = Connection::open_in_memory().unwrap();
    crate::context::db::schema::init_schema(&mut conn).unwrap();
    let dir = temp_dir_for_test("dispatch_oop_ext");
    let src_dir = dir.join("src");
    fs::create_dir_all(&src_dir).unwrap();

    let files = [
        ("BaseService.java", "public abstract class BaseService { public void run() {} }"),
        ("Auditable.java", "public interface Auditable { void audit(); }"),
        ("OrderService.java", "public class OrderService extends BaseService implements Auditable { public void audit() {} }"),
        ("IRepo.cs", "public interface IRepo<T> { T Find(int id); }"),
        ("BaseRepo.cs", "public abstract class BaseRepo<T> { public void Save() {} }"),
        ("SqlRepo.cs", "public class SqlRepo : BaseRepo<string>, IRepo<string> { public string Find(int id) { return \"\"; } }"),
        ("engine.cpp", "class BaseEngine { public: virtual void start() {} };\nclass FastEngine : public BaseEngine { public: void start() {} };\n"),
        ("handler.ts", "export abstract class BaseHandler { abstract execute(): void; }\nexport class HttpHandler extends BaseHandler { execute(): void {} }\n"),
        ("job.py", "from abc import ABC\nclass BaseJob(ABC):\n    pass\nclass SyncJob(BaseJob):\n    pass\n"),
        ("usecase.kt", "open class BaseUseCase {}\ninterface Trackable {}\nclass LoginUseCase : BaseUseCase(), Trackable {}\n"),
        ("bloc.dart", "abstract class BaseBloc {}\nabstract class Disposable {}\nclass CartBloc extends BaseBloc implements Disposable {}\n"),
        ("controller.php", "<?php\nabstract class BaseController {}\ninterface AuthContract {}\nclass UserController extends BaseController implements AuthContract {}\n"),
        ("cache.swift", "protocol Cacheable {}\nclass MemoryCache: Cacheable {}\n"),
        ("worker.rb", "class BaseWorker\nend\nclass SyncWorker < BaseWorker\nend\n"),
    ];
    for (name, body) in files {
        let full = src_dir.join(name);
        fs::write(&full, body).unwrap();
        let rel = format!("src/{name}");
        insert_test_file(&conn, &rel);
        let lang = crate::context::ast::AstLanguage::from_path(&rel);
        for sym in crate::context::ast::AstEngine::extract_symbols(body, lang) {
            if matches!(sym.kind.as_str(), "class" | "struct" | "interface" | "trait" | "record" | "type") {
                let id = format!("{rel}::{}::{}::L{}", sym.kind, sym.name, sym.start_line);
                insert_test_symbol(&conn, &id, &sym.name, &sym.kind, &rel, sym.parent_symbol.as_deref(), sym.start_line, sym.end_line);
            }
        }
    }

    let _ = crate::context::indexer::cross_edges::resolve_all_cross_edges(&mut conn, &dir).unwrap();
    let mut stmt = conn
        .prepare("SELECT source_id, target_id FROM symbol_edges WHERE edge_type = 'implements_trait'")
        .unwrap();
    let edges: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .flatten()
        .collect();

    for (child, parent) in [
        ("OrderService", "BaseService"),
        ("OrderService", "Auditable"),
        ("SqlRepo", "BaseRepo"),
        ("SqlRepo", "IRepo"),
        ("FastEngine", "BaseEngine"),
        ("HttpHandler", "BaseHandler"),
        ("SyncJob", "BaseJob"),
        ("LoginUseCase", "BaseUseCase"),
        ("LoginUseCase", "Trackable"),
        ("CartBloc", "BaseBloc"),
        ("CartBloc", "Disposable"),
        ("UserController", "BaseController"),
        ("UserController", "AuthContract"),
        ("MemoryCache", "Cacheable"),
        ("SyncWorker", "BaseWorker"),
    ] {
        assert!(
            edges.iter().any(|(s, t)| s.contains(&format!("::{child}::")) && t.contains(&format!("::{parent}::"))),
            "missing implements_trait {child} -> {parent}; got edges: {edges:?}"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn test_dispatch_generics_metaclasses_primary_ctor_dart3_and_comments() {
    let mut conn = Connection::open_in_memory().unwrap();
    crate::context::db::schema::init_schema(&mut conn).unwrap();
    let dir = temp_dir_for_test("dispatch_oop_edges");
    let src_dir = dir.join("src");
    fs::create_dir_all(&src_dir).unwrap();

    let files = [
        ("ts_adv.ts", "export interface BaseContract { id: string; }\nexport interface SubContract extends BaseContract { ok: boolean; }\nexport interface GenRepo<T> { get(): T; }\nexport class UserRepo implements GenRepo<string> { get(): string { return ''; } }\nexport class NsChild extends ns.SubContract {}\n"),
        ("py_adv.py", "from abc import ABCMeta\nfrom typing_extensions import Protocol\nclass MetaBase(metaclass=ABCMeta):\n    pass\nclass ExtProto(Protocol):\n    pass\nclass GenBase:\n    pass\nclass ConcreteSub(GenBase[str]):\n    pass\n"),
        ("cs_adv.cs", "public class PrimaryBase { public PrimaryBase(string c) {} }\npublic class PrimaryChild(string conn) : PrimaryBase(conn) {}\n"),
        ("dart3_adv.dart", "abstract interface class PayGateway {}\nabstract base class BaseRunner {}\nabstract final class FinalBase {}\nabstract mixin class MixBase {}\nsealed class SealedState {}\nmixin Loggable {}\nclass CardGateway   implements   PayGateway   with   Loggable // inline note\n{}\n"),
        ("php_adv.php", "<?php\nreadonly abstract class BaseDto {}\nclass OrderDto extends BaseDto // inline comment\n{}\nclass ItemDto extends BaseDto /* block comment */\n{}\n"),
        ("kt_adv.kt", "open class BaseFlow {}\nsealed interface FlowTag {}\nclass LoginFlow : BaseFlow(), FlowTag // trailing comment\n{}\n"),
        ("swift_adv.swift", "protocol Storeable {}\nfileprivate actor CacheActor: Storeable // note\n{}\n"),
        ("java_adv.java", "public interface Identifiable { String id(); }\npublic class JavaBase { public JavaBase() {} }\n@SuppressWarnings(\"abstract\")\npublic class JavaChild extends JavaBase { public JavaChild() { super(); } }\npublic record UserRec(String id) implements Identifiable {}\n"),
    ];
    for (name, body) in files {
        let full = src_dir.join(name);
        fs::write(&full, body).unwrap();
        let rel = format!("src/{name}");
        insert_test_file(&conn, &rel);
        let lang = crate::context::ast::AstLanguage::from_path(&rel);
        // Seed ALL extracted symbols (including constructors) to ensure dispatch edges only bind type kinds
        for sym in crate::context::ast::AstEngine::extract_symbols(body, lang) {
            let id = format!("{rel}::{}::{}::L{}", sym.kind, sym.name, sym.start_line);
            insert_test_symbol(&conn, &id, &sym.name, &sym.kind, &rel, sym.parent_symbol.as_deref(), sym.start_line, sym.end_line);
        }
    }

    let _ = crate::context::indexer::cross_edges::resolve_all_cross_edges(&mut conn, &dir).unwrap();
    let mut stmt = conn
        .prepare("SELECT source_id, target_id FROM symbol_edges WHERE edge_type = 'implements_trait'")
        .unwrap();
    let edges: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .flatten()
        .collect();

    for (child, parent) in [
        ("SubContract", "BaseContract"),
        ("UserRepo", "GenRepo"),
        ("NsChild", "SubContract"),
        ("ConcreteSub", "GenBase"),
        ("PrimaryChild", "PrimaryBase"),
        ("CardGateway", "PayGateway"),
        ("CardGateway", "Loggable"),
        ("OrderDto", "BaseDto"),
        ("ItemDto", "BaseDto"),
        ("LoginFlow", "BaseFlow"),
        ("LoginFlow", "FlowTag"),
        ("CacheActor", "Storeable"),
        ("JavaChild", "JavaBase"),
        ("UserRec", "Identifiable"),
    ] {
        assert!(
            edges.iter().any(|(s, t)| s.contains(&format!("::{child}::")) && t.contains(&format!("::{parent}::"))),
            "missing implements_trait {child} -> {parent}; got edges: {edges:?}"
        );
    }
    // Primary constructor argument `conn` must not become a base type
    assert!(edges.iter().all(|(_, t)| !t.contains("::conn::")), "bogus primary ctor arg edge: {edges:?}");
    // Constructors sharing class names must never create duplicate implements_trait edges
    let java_ctor_edges: Vec<_> = edges
        .iter()
        .filter(|(s, t)| s.contains("java_adv.java") || t.contains("java_adv.java"))
        .filter(|(s, t)| s.contains("::function::") || t.contains("::function::"))
        .collect();
    assert!(java_ctor_edges.is_empty(), "constructor polluted implements_trait: {java_ctor_edges:?}");
    let java_child_base_count = edges
        .iter()
        .filter(|(s, t)| s.contains("::class::JavaChild::") && t.contains("::class::JavaBase::"))
        .count();
    assert_eq!(java_child_base_count, 1, "expected 1 edge JavaChild -> JavaBase, got: {edges:?}");

    // Verify Dart 3, PHP, Kotlin sealed interface, Java annotation false-positive guard, Python ABCMeta/typing_extensions.Protocol, and Tier-2 record parent
    let dart_specs = crate::context::ast::extract_polyglot_trait_bindings(files[3].1, crate::context::ast::AstLanguage::Dart).0;
    for (name, expected_kind) in [
        ("PayGateway", "interface"),
        ("BaseRunner", "abstract_class"),
        ("FinalBase", "abstract_class"),
        ("MixBase", "abstract_class"),
        ("SealedState", "abstract_class"),
        ("Loggable", "trait"),
    ] {
        assert!(
            dart_specs.iter().any(|s| s.name == name && s.kind == expected_kind),
            "missing dart spec {name} ({expected_kind}); got {dart_specs:?}"
        );
    }
    let php_specs = crate::context::ast::extract_polyglot_trait_bindings(files[4].1, crate::context::ast::AstLanguage::Php).0;
    assert!(php_specs.iter().any(|s| s.name == "BaseDto" && s.kind == "abstract_class"));
    let (_, php_inline_binds) = crate::context::ast::extract_polyglot_trait_bindings(
        "<?php\nclass SameLineDto extends BaseDto /* note */ { }\n",
        crate::context::ast::AstLanguage::Php,
    );
    assert!(php_inline_binds.iter().any(|b| b.implementor_name == "SameLineDto" && b.trait_name == "BaseDto"));
    let kt_specs = crate::context::ast::extract_polyglot_trait_bindings(files[5].1, crate::context::ast::AstLanguage::Kotlin).0;
    assert!(kt_specs.iter().any(|s| s.name == "FlowTag" && s.kind == "interface"));
    let (kt_fun_specs, kt_fun_binds) = crate::context::ast::extract_polyglot_trait_bindings(
        "fun interface Validator : FlowTag {\n  fun check(): Boolean\n}\n",
        crate::context::ast::AstLanguage::Kotlin,
    );
    assert!(kt_fun_specs.iter().any(|s| s.name == "Validator" && s.kind == "interface"));
    assert!(kt_fun_binds.iter().any(|b| b.implementor_name == "Validator" && b.trait_name == "FlowTag"));
    let kt_fun_syms = crate::context::ast::AstEngine::extract_symbols(
        "fun interface Validator {\n  fun check(): Boolean\n}\n",
        crate::context::ast::AstLanguage::Kotlin,
    );
    assert!(kt_fun_syms.iter().any(|s| s.name == "Validator" && s.kind == "interface"));
    assert!(kt_fun_syms.iter().all(|s| s.name != "interface"), "fun interface parsed bogus fn: {kt_fun_syms:?}");
    let (_, swift_ext_binds) = crate::context::ast::extract_polyglot_trait_bindings(
        "extension MemoryCache: Storeable {}\nextension AppModule.DiskCache: Storeable {}\n",
        crate::context::ast::AstLanguage::Swift,
    );
    assert!(swift_ext_binds.iter().any(|b| b.implementor_name == "MemoryCache" && b.trait_name == "Storeable"));
    assert!(swift_ext_binds.iter().any(|b| b.implementor_name == "DiskCache" && b.trait_name == "Storeable"));
    let (_, kt_adv_binds) = crate::context::ast::extract_polyglot_trait_bindings(
        "class LoggingGateway(g: Gateway) : Gateway by g\nclass Stripe(c: Client = defaultClient()) : BaseGateway()\n",
        crate::context::ast::AstLanguage::Kotlin,
    );
    assert!(kt_adv_binds.iter().any(|b| b.implementor_name == "LoggingGateway" && b.trait_name == "Gateway"), "got {kt_adv_binds:?}");
    assert!(kt_adv_binds.iter().any(|b| b.implementor_name == "Stripe" && b.trait_name == "BaseGateway"), "got {kt_adv_binds:?}");
    let java_tree = crate::context::ast::AstEngine::parse(files[7].1, crate::context::ast::AstLanguage::Java).unwrap();
    let (java_specs, _) = crate::context::ast::extract_trait_bindings(java_tree.root_node(), files[7].1.as_bytes(), crate::context::ast::AstLanguage::Java);
    assert!(java_specs.iter().all(|s| s.name != "JavaChild"), "annotation must not mark JavaChild abstract: {java_specs:?}");
    let py_tree = crate::context::ast::AstEngine::parse(files[1].1, crate::context::ast::AstLanguage::Python).unwrap();
    let (py_specs, _) = crate::context::ast::extract_trait_bindings(py_tree.root_node(), files[1].1.as_bytes(), crate::context::ast::AstLanguage::Python);
    assert!(py_specs.iter().any(|s| s.name == "MetaBase" && s.kind == "abstract_class"));
    assert!(py_specs.iter().any(|s| s.name == "ExtProto" && s.kind == "protocol"));
    let rec_syms = crate::context::ast::AstEngine::extract_symbols("record Money {\n  fun format() {}\n}\n", crate::context::ast::AstLanguage::Kotlin);
    assert!(rec_syms.iter().any(|s| s.name == "format" && s.parent_symbol.as_deref() == Some("Money")), "got {rec_syms:?}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn test_dispatch_scopes_same_named_classes_to_source_file() {
    let mut conn = Connection::open_in_memory().unwrap();
    crate::context::db::schema::init_schema(&mut conn).unwrap();
    let dir = temp_dir_for_test("dispatch_scope");
    fs::create_dir_all(dir.join("src/a")).unwrap();
    fs::create_dir_all(dir.join("src/b")).unwrap();
    fs::write(dir.join("src/a/base.py"), "class Base:\n    pass\n").unwrap();
    fs::write(dir.join("src/a/handler.py"), "from .base import Base\nclass Handler(Base):\n    pass\n").unwrap();
    fs::write(dir.join("src/b/handler.py"), "class Handler:\n    pass\n").unwrap();
    for f in ["src/a/base.py", "src/a/handler.py", "src/b/handler.py"] {
        insert_test_file(&conn, f);
    }
    insert_test_symbol(&conn, "a_base", "Base", "class", "src/a/base.py", None, 1, 2);
    insert_test_symbol(&conn, "a_h", "Handler", "class", "src/a/handler.py", None, 2, 3);
    insert_test_symbol(&conn, "b_h", "Handler", "class", "src/b/handler.py", None, 1, 2);

    let _ = crate::context::indexer::cross_edges::resolve_all_cross_edges(&mut conn, &dir).unwrap();
    let mut stmt = conn
        .prepare("SELECT source_id, target_id FROM symbol_edges WHERE edge_type = 'implements_trait'")
        .unwrap();
    let edges: Vec<(String, String)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().flatten().collect();
    assert_eq!(edges, vec![("a_h".to_string(), "a_base".to_string())]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn test_dispatch_cross_file_rust_go_csharp_implementors() {
    let mut conn = Connection::open_in_memory().unwrap();
    crate::context::db::schema::init_schema(&mut conn).unwrap();
    let dir = temp_dir_for_test("dispatch_cross_file");
    for d in ["src/models", "src/services", "src/pay", "src/cs"] {
        fs::create_dir_all(dir.join(d)).unwrap();
    }
    let files = [
        ("src/traits.rs", "pub trait Processor { fn execute_job(&self); }"),
        ("src/models/item.rs", "pub struct CrossItem;"),
        ("src/services/item_impl.rs", "use crate::traits::Processor;\nuse crate::models::item::CrossItem;\nimpl Processor for CrossItem { fn execute_job(&self) {} }"),
        ("src/pay/iface.go", "package pay\ntype Gateway interface { Charge() error }\n"),
        ("src/pay/stripe.go", "package pay\ntype StripeGw struct{}\n"),
        ("src/pay/wire.go", "package pay\nvar _ Gateway = (*StripeGw)(nil)\n"),
        ("src/cs/job.cs", "interface IJob { void Run(); }\n"),
        ("src/cs/worker_def.cs", "partial class CrossWorker {}\n"),
        ("src/cs/worker_impl.cs", "partial class CrossWorker : IJob { public void Run() {} }\n"),
    ];
    for (rel, body) in files {
        fs::write(dir.join(rel), body).unwrap();
        insert_test_file(&conn, rel);
    }
    for (id, name, kind, rel, parent) in [
        ("rs_t", "Processor", "trait", "src/traits.rs", None),
        ("rs_tm", "execute_job", "function", "src/traits.rs", Some("Processor")),
        ("rs_s", "CrossItem", "struct", "src/models/item.rs", None),
        ("rs_cm", "execute_job", "function", "src/services/item_impl.rs", Some("CrossItem")),
        ("go_i", "Gateway", "type", "src/pay/iface.go", None),
        ("go_s", "StripeGw", "type", "src/pay/stripe.go", None),
        ("go_w_mod", "wire.go", "module", "src/pay/wire.go", None),
        ("cs_i", "IJob", "interface", "src/cs/job.cs", None),
        ("cs_w", "CrossWorker", "class", "src/cs/worker_def.cs", None),
        ("cs_w_mod", "worker_impl.cs", "module", "src/cs/worker_impl.cs", None),
    ] {
        insert_test_symbol(&conn, id, name, kind, rel, parent, 1, 3);
    }

    let _ = crate::context::indexer::cross_edges::resolve_all_cross_edges(&mut conn, &dir).unwrap();
    let mut stmt = conn.prepare("SELECT source_id, target_id, edge_type FROM symbol_edges").unwrap();
    let edges: Vec<(String, String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .flatten()
        .collect();
    for expected in [
        ("rs_s", "rs_t", "implements_trait"),
        ("rs_cm", "rs_tm", "implements_method"),
        ("go_s", "go_i", "implements_trait"),
        ("cs_w", "cs_i", "implements_trait"),
    ] {
        assert!(
            edges.iter().any(|(s, t, e)| s == expected.0 && t == expected.1 && e == expected.2),
            "missing edge {expected:?}; got {edges:?}"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn test_dispatch_same_file_and_generic_impl_no_method_self_edge() {
    let mut conn = Connection::open_in_memory().unwrap();
    crate::context::db::schema::init_schema(&mut conn).unwrap();
    let dir = temp_dir_for_test("dispatch_no_self");
    fs::create_dir_all(dir.join("src")).unwrap();
    let files = [
        (
            "src/same.rs",
            "pub trait Runner { fn execute_task(&self); }\npub struct LocalRunner;\nimpl Runner for LocalRunner { fn execute_task(&self) {} }\n",
        ),
        (
            "src/gen.rs",
            "pub trait Handler { fn dispatch_job(&self); }\npub struct GenHandler<T>(T);\nimpl<T> Handler for GenHandler<T> { fn dispatch_job(&self) {} }\n",
        ),
    ];
    for (rel, body) in files {
        fs::write(dir.join(rel), body).unwrap();
        insert_test_file(&conn, rel);
    }
    for (id, name, kind, rel, parent) in [
        ("r_t", "Runner", "trait", "src/same.rs", None),
        ("r_tm", "execute_task", "function", "src/same.rs", Some("Runner")),
        ("r_s", "LocalRunner", "struct", "src/same.rs", None),
        ("r_cm", "execute_task", "function", "src/same.rs", Some("LocalRunner")),
        ("g_t", "Handler", "trait", "src/gen.rs", None),
        ("g_tm", "dispatch_job", "function", "src/gen.rs", Some("Handler")),
        ("g_s", "GenHandler", "struct", "src/gen.rs", None),
        ("g_cm", "dispatch_job", "function", "src/gen.rs", Some("GenHandler<T>")),
    ] {
        insert_test_symbol(&conn, id, name, kind, rel, parent, 1, 3);
    }

    let _ = crate::context::indexer::cross_edges::resolve_all_cross_edges(&mut conn, &dir).unwrap();
    let mut stmt = conn
        .prepare("SELECT source_id, target_id FROM symbol_edges WHERE edge_type = 'implements_method'")
        .unwrap();
    let edges: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .flatten()
        .collect();
    assert!(edges.contains(&("r_cm".to_string(), "r_tm".to_string())), "got {edges:?}");
    assert!(edges.contains(&("g_cm".to_string(), "g_tm".to_string())), "got {edges:?}");
    assert!(edges.iter().all(|(s, t)| s != t), "self-edge detected: {edges:?}");

    // C++ data fields must not enter TraitBinding.methods; C# global:: must not emit bogus "global" parent
    let cpp_src = "class Base { public: virtual void start() = 0; };\nclass Impl : public Base { int id; virtual void start() override; };\n";
    let cpp_tree = crate::context::ast::AstEngine::parse(cpp_src, crate::context::ast::AstLanguage::Cpp).unwrap();
    let (_, cpp_binds) = crate::context::ast::extract_trait_bindings(cpp_tree.root_node(), cpp_src.as_bytes(), crate::context::ast::AstLanguage::Cpp);
    let impl_bind = cpp_binds.iter().find(|b| b.implementor_name == "Impl" && b.trait_name == "Base").expect("missing cpp binding");
    assert!(impl_bind.methods.contains(&"start".to_string()) && !impl_bind.methods.contains(&"id".to_string()), "got {:?}", impl_bind.methods);

    let cs_src = "public class GlobalChild : global::MyNs.BaseRepo<string> {}\n";
    let cs_tree = crate::context::ast::AstEngine::parse(cs_src, crate::context::ast::AstLanguage::CSharp).unwrap();
    let (_, cs_binds) = crate::context::ast::extract_trait_bindings(cs_tree.root_node(), cs_src.as_bytes(), crate::context::ast::AstLanguage::CSharp);
    assert!(cs_binds.iter().any(|b| b.implementor_name == "GlobalChild" && b.trait_name == "BaseRepo"), "got {cs_binds:?}");
    assert!(cs_binds.iter().all(|b| b.trait_name != "global" && b.trait_name != "MyNs"), "bogus alias/qualifier: {cs_binds:?}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn test_dispatch_scoping_origin_reindex_and_polyglot_upgrades() {
    let dir = temp_dir_for_test("dispatch_oop_fixes");
    for d in ["src/auth", "src/billing", "src/models", "src/services", "src/noise"] {
        fs::create_dir_all(dir.join(d)).unwrap();
    }
    let files = [
        ("src/auth/repo.ts", "export interface Repository { save(): void; }\nexport class AuthRepo implements Repository { save(): void {} }\n"),
        ("src/billing/repo.ts", "export interface Repository { save(): void; }\nexport class BillingRepo implements Repository { save(): void {} }\n"),
        ("src/traits.rs", "pub trait Processor { fn execute_job(&self); }\n"),
        ("src/models/item.rs", "pub struct CrossItem;\n"),
        ("src/services/item_impl.rs", "use crate::traits::Processor;\nuse crate::models::item::CrossItem;\nimpl Processor for CrossItem { fn execute_job(&self) {} }\n"),
        ("src/auth/item.rs", "pub struct Dup;\n"),
        ("src/billing/item.rs", "pub struct Dup;\n"),
        ("src/services/dup_impl.rs", "use crate::traits::Processor;\nimpl Processor for Dup { fn execute_job(&self) {} }\n"),
        ("src/noise/serializable.java", "public interface Serializable {}\npublic class UserDto implements Serializable {}\n"),
    ];
    for (rel, body) in files {
        fs::write(dir.join(rel), body).unwrap();
    }

    let mut indexer = crate::context::indexer::IncrementalIndexer::new(&dir).unwrap();
    indexer.full_index().unwrap();
    let db = crate::context::db::CodeGraphDb::open_for_project(&dir).unwrap();
    let query_impls = || -> Vec<(String, String, Option<String>)> {
        let mut stmt = db
            .conn
            .prepare("SELECT source_id, target_id, origin_file FROM symbol_edges WHERE edge_type = 'implements_trait'")
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .flatten()
            .collect()
    };

    let edges = query_impls();
    // #1: AuthRepo must only bind src/auth/repo.ts::Repository, never src/billing/repo.ts::Repository.
    assert!(edges.iter().any(|(s, t, _)| s.contains("src/auth/repo.ts::class::AuthRepo") && t.contains("src/auth/repo.ts::interface::Repository")), "got {edges:?}");
    assert!(edges.iter().all(|(s, t, _)| !(s.contains("src/auth/repo.ts::class::AuthRepo") && t.contains("src/billing/repo.ts::interface::Repository"))), "cross-package leak: {edges:?}");
    // #3: Unimported cross-dir ambiguous Dup must not emit repo-wide implements_trait edges.
    assert!(edges.iter().all(|(s, _, _)| !s.contains("::Dup::")), "unscoped Dup leaked: {edges:?}");
    // #7: Tier-1 NOISE_SUPERTYPES filtered even when local Serializable interface exists.
    assert!(edges.iter().all(|(_, t, _)| !t.contains("::Serializable::")), "noise supertype leaked: {edges:?}");
    // #2: origin_file recorded on cross-file impl edge and preserved across scoped reindex of trait file.
    assert!(edges.iter().any(|(s, t, o)| s.contains("CrossItem") && t.contains("Processor") && o.as_deref() == Some("src/services/item_impl.rs")), "missing origin_file: {edges:?}");
    let incoming = db.get_incoming_edge_files("src/traits.rs").unwrap();
    assert!(incoming.contains(&"src/services/item_impl.rs".to_string()), "got {incoming:?}");
    drop(db);

    fs::write(dir.join("src/traits.rs"), "pub trait Processor { fn execute_job(&self); fn tag(&self) -> usize { 1 } }\n").unwrap();
    indexer.index_specific_files(&[PathBuf::from("src/traits.rs")]).unwrap();
    let db2 = crate::context::db::CodeGraphDb::open_for_project(&dir).unwrap();
    let after: Vec<(String, String)> = {
        let mut stmt2 = db2
            .conn
            .prepare("SELECT source_id, target_id FROM symbol_edges WHERE edge_type = 'implements_trait'")
            .unwrap();
        stmt2.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().flatten().collect()
    };
    assert!(after.iter().any(|(s, t)| s.contains("CrossItem") && t.contains("Processor")), "cross-file impl dropped on trait reindex: {after:?}");
    drop(db2);

    // #8: Go grouped var (...) and generic type assertion.
    let go_src = "package p\ntype Gw interface { Run() }\ntype Stripe[T any] struct{}\nvar (\n    _ Gw = (*Stripe[int])(nil)\n    _   Gw   =   &Local{}\n)\n";
    let go_tree = crate::context::ast::AstEngine::parse(go_src, crate::context::ast::AstLanguage::Go).unwrap();
    let (_, go_binds) = crate::context::ast::extract_trait_bindings(go_tree.root_node(), go_src.as_bytes(), crate::context::ast::AstLanguage::Go);
    assert!(go_binds.iter().any(|b| b.trait_name == "Gw" && b.implementor_name == "Stripe"), "got {go_binds:?}");
    assert!(go_binds.iter().any(|b| b.trait_name == "Gw" && b.implementor_name == "Local"), "got {go_binds:?}");

    // #9: PHP class-body trait use, Ruby mixins, multiline Kotlin & Dart headers.
    let (_, php_binds) = crate::context::ast::extract_polyglot_trait_bindings(
        "<?php\nclass Order {\n    use Loggable, Auditable as AuditAlias;\n    public function f() { return function() use ($x) {}; }\n}\n",
        crate::context::ast::AstLanguage::Php,
    );
    assert!(php_binds.iter().any(|b| b.implementor_name == "Order" && b.trait_name == "Loggable"), "got {php_binds:?}");
    assert!(php_binds.iter().any(|b| b.implementor_name == "Order" && b.trait_name == "Auditable"), "got {php_binds:?}");
    assert!(php_binds.iter().all(|b| b.trait_name != "x"), "closure use leaked: {php_binds:?}");

    let (_, rb_binds) = crate::context::ast::extract_polyglot_trait_bindings(
        "class Account\n  include Persistable\n  extend Finder\n  prepend Guard\nend\n",
        crate::context::ast::AstLanguage::Ruby,
    );
    for m in ["Persistable", "Finder", "Guard"] {
        assert!(rb_binds.iter().any(|b| b.implementor_name == "Account" && b.trait_name == m), "missing ruby mixin {m}: {rb_binds:?}");
    }

    let (_, kt_binds) = crate::context::ast::extract_polyglot_trait_bindings(
        "class Flow(\n  val dep: String\n) : BaseFlow(),\n    Trackable {\n}\n",
        crate::context::ast::AstLanguage::Kotlin,
    );
    assert!(kt_binds.iter().any(|b| b.implementor_name == "Flow" && b.trait_name == "BaseFlow"), "got {kt_binds:?}");
    assert!(kt_binds.iter().any(|b| b.implementor_name == "Flow" && b.trait_name == "Trackable"), "got {kt_binds:?}");

    let (_, dart_binds) = crate::context::ast::extract_polyglot_trait_bindings(
        "class CardGw\n  extends BaseGw\n  with Loggable\n  implements Payable {}\n",
        crate::context::ast::AstLanguage::Dart,
    );
    for p in ["BaseGw", "Loggable", "Payable"] {
        assert!(dart_binds.iter().any(|b| b.implementor_name == "CardGw" && b.trait_name == p), "missing dart parent {p}: {dart_binds:?}");
    }

    // #12: C++ pure-virtual class persists is_abstract = 1 even with 0 implementors.
    let cpp_src = "class StreamSink {\npublic:\n    virtual void flush() = 0;\n};\n";
    let cpp_syms = crate::context::indexer::parsers::extract_symbols_from_content("src/sink.hpp", cpp_src);
    let sink = cpp_syms.iter().find(|s| s.name == "StreamSink" && s.kind == "class").expect("missing StreamSink");
    assert!(sink.is_abstract, "expected C++ pure-virtual class marked is_abstract: {sink:?}");

    let _ = fs::remove_dir_all(&dir);
}
