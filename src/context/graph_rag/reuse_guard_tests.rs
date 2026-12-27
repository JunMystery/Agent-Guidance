use super::*;
use crate::context::db::schema::init_schema;
use rusqlite::{Connection, params};

fn make_db_with_payments() -> CodeGraphDb {
    let mut conn = Connection::open_in_memory().unwrap();
    init_schema(&mut conn).unwrap();
    for f in [
        "src/payments/base_gateway.py",
        "src/payments/paypal_gateway.py",
        "src/payments/adyen_gateway.py",
        "src/shared/date_formatter.ts",
        "src/errors.rs",
    ] {
        conn.execute(
            "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES (?1, 'h', 1, 1, 1)",
            params![f],
        ).unwrap();
    }
    for (id, name, kind, path, line, sig) in [
        ("bg", "BasePaymentGateway", "class", "src/payments/base_gateway.py", 1, "class BasePaymentGateway(ABC):"),
        ("pp", "PaypalGateway", "class", "src/payments/paypal_gateway.py", 1, "class PaypalGateway(BasePaymentGateway):"),
        ("ad", "AdyenGateway", "class", "src/payments/adyen_gateway.py", 1, "class AdyenGateway(BasePaymentGateway):"),
        ("df", "format_date", "function", "src/shared/date_formatter.ts", 1, "export function format_date()"),
        ("be", "BaseError", "struct", "src/errors.rs", 1, "pub struct BaseError"),
    ] {
        conn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6)",
            params![id, name, kind, path, line, sig],
        ).unwrap();
    }
    for src in ["pp", "ad"] {
        conn.execute(
            "INSERT INTO symbol_edges (source_id, target_id, edge_type, weight, confidence, category) VALUES (?1, 'bg', 'implements_trait', 1.0, 1.0, 'structural')",
            params![src],
        ).unwrap();
    }
    CodeGraphDb { conn }
}

#[test]
fn test_tokens_abstraction_classifier_and_matching_precision() {
    assert_eq!(split_identifier_tokens("BasePaymentGateway"), vec!["base", "payment", "gateway"]);
    assert_eq!(split_identifier_tokens("HTTPClient_v2"), vec!["http", "client", "v2"]);
    assert_eq!(split_identifier_tokens("date-formatter"), vec!["date", "formatter"]);

    assert!(is_abstraction_symbol("IPaymentGateway", "class", None, 0));
    assert!(is_abstraction_symbol("BaseService", "class", None, 0));
    assert!(is_abstraction_symbol("Handler", "trait", None, 0));
    assert!(is_abstraction_symbol("Repo", "class", None, 1));
    assert!(is_abstraction_symbol("Custom", "class", Some("abstract class Custom"), 0));
    assert!(is_abstraction_symbol("Remote", "class", Some("class Remote(abc.ABC):"), 0));
    assert!(is_abstraction_symbol("Proto", "class", Some("class Proto(typing.Protocol):"), 0));
    assert!(is_abstraction_symbol("Combo", "class", Some("class Combo(Mixin, ABC):"), 0));
    assert!(is_abstraction_symbol("ProtoGen", "class", Some("class ProtoGen(Protocol, Generic[T]):"), 0));
    assert!(is_abstraction_symbol("ProtoExt", "class", Some("class ProtoExt(typing_extensions.Protocol):"), 0));
    // Methods and C++ virtual-inheritance subclasses must not be misclassified as abstractions
    assert!(!is_abstraction_symbol("charge", "function", Some("public abstract void charge()"), 2));
    assert!(!is_abstraction_symbol("start", "method", Some("virtual void start()"), 3));
    assert!(!is_abstraction_symbol("hook", "method", Some("@abstractmethod def hook(self):"), 0));
    assert!(!is_abstraction_symbol("Derived", "class", Some("class Derived : public virtual Base"), 0));
    assert!(!is_abstraction_symbol("OrderModel", "class", Some("class OrderModel"), 0));
    assert!(!is_abstraction_symbol("Id", "struct", Some("pub struct Id"), 0));
    // Go struct containing interface{} field must not be misclassified as an interface
    assert!(is_abstraction_symbol("Reader", "type", Some("Reader interface {\n  Read() error\n}"), 0));
    assert!(is_abstraction_symbol("GenReader", "type", Some("type GenReader[T any] interface { Read() T }"), 0));
    assert!(is_abstraction_symbol("AliasReader", "type", Some("type AliasReader = interface{}"), 0));
    assert!(!is_abstraction_symbol("Payload", "type", Some("Payload struct {\n  Raw interface{}\n}"), 0));
    assert!(!is_abstraction_symbol("SingleLine", "type", Some("type SingleLine struct { Data interface{} }"), 0));
    assert!(!is_abstraction_symbol("Pair", "type", Some("type Pair[T [2]int] struct { Data interface{} }"), 0));
    assert!(!is_abstraction_symbol("Fake", "type", Some("type Fake interfaceFoo struct {}"), 0));
    assert_eq!(parent_dir_of(r"src\payments\base_gateway.py"), "src/payments");
    assert_eq!(file_stem_of(r"src\payments\base_gateway.py"), "base_gateway");

    let db = make_db_with_payments();
    let stripe = find_reuse_candidates_for_new_file(&db, "src/payments/stripe_gateway.py");
    assert!(stripe.iter().any(|c| c.name == "BasePaymentGateway" && c.implementor_count == 2));

    let role_match = find_reuse_candidates_for_new_file(&db, "src/checkout/square_gateway.py");
    assert!(
        role_match.iter().all(|c| c.name != "BasePaymentGateway"),
        "cross-domain gateway without domain overlap should not hard-match under tightened #6 rule: {role_match:?}"
    );
    let domain_match = find_reuse_candidates_for_new_file(&db, "src/checkout/payment_gateway.py");
    assert!(domain_match.iter().any(|c| c.name == "BasePaymentGateway"));

    let shared_match = find_reuse_candidates_for_new_file(&db, "src/billing/date_formatter.ts");
    assert!(shared_match.iter().any(|c| c.file_path == "src/shared/date_formatter.ts"));

    assert!(find_reuse_candidates_for_new_file(&db, "src/reporting/csv_exporter.rs").is_empty());
    assert!(find_reuse_candidates_for_new_file(&db, "tests/test_stripe_gateway.py").is_empty());
}

#[test]
fn test_role_precedence_and_shared_file_candidate_dedup() {
    let mut conn = Connection::open_in_memory().unwrap();
    init_schema(&mut conn).unwrap();
    conn.execute(
        "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES ('src/core/gateway_manager.rs', 'h', 1, 1, 1)",
        [],
    ).unwrap();
    conn.execute(
        "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES ('src/shared/money_formatter.py', 'h', 1, 1, 1)",
        [],
    ).unwrap();
    for (id, name, path) in [
        ("au", "Auditable", "src/core/gateway_manager.rs"),
        ("a1", "ImplOne", "src/core/gateway_manager.rs"),
        ("a2", "ImplTwo", "src/core/gateway_manager.rs"),
    ] {
        let kind = if id == "au" { "trait" } else { "struct" };
        let sig = if id == "au" { "pub trait Auditable" } else { "pub struct Impl" };
        conn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES (?1, ?2, ?3, ?4, 1, 5, ?5)",
            params![id, name, kind, path, sig],
        ).unwrap();
    }
    for src in ["a1", "a2"] {
        conn.execute(
            "INSERT INTO symbol_edges (source_id, target_id, edge_type, weight, confidence, category) VALUES (?1, 'au', 'implements_trait', 1.0, 1.0, 'structural')",
            params![src],
        ).unwrap();
    }
    for i in 0..8 {
        conn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES (?1, ?2, 'function', 'src/shared/money_formatter.py', ?3, ?3, 'def f()')",
            params![format!("m{i}"), format!("fmt_helper_{i}"), i + 1],
        ).unwrap();
    }
    let db = CodeGraphDb { conn };
    // `trait Auditable` inside `gateway_manager.rs` must not inherit role `manager`
    let mgr = find_reuse_candidates_for_new_file(&db, "src/orders/order_manager.rs");
    assert!(mgr.iter().all(|c| c.name != "Auditable"), "unexpected Auditable match: {mgr:?}");
    // 8 functions in one shared file collapse to a single representative candidate
    let money = find_reuse_candidates_for_new_file(&db, "src/billing/money_formatter.py");
    let shared_hits: Vec<_> = money.iter().filter(|c| c.file_path == "src/shared/money_formatter.py").collect();
    assert_eq!(shared_hits.len(), 1, "expected 1 representative, got: {money:?}");
}

#[test]
fn test_normalize_rel_and_inspected_candidate_helpers() {
    let db = make_db_with_payments();
    let cands = find_reuse_candidates_for_new_file(&db, "src/payments/stripe_gateway.py");
    assert!(!cands.is_empty());

    assert_eq!(normalize_rel(r"./.\src\payments\base_gateway.py"), "src/payments/base_gateway.py");
    assert_eq!(normalize_rel(r".\./src/payments/base_gateway.py"), "src/payments/base_gateway.py");
    assert!(contains_word_ci("xa.a.a", "a.a"));

    assert!(!has_inspected_any_candidate(&cands, &[]));
    assert!(has_inspected_any_candidate(&cands, &[r".\src\payments\base_gateway.py".to_string()]));
    let blk = format_uninspected_block("src/payments/stripe_gateway.py", &cands);
    assert!(blk.contains("REUSE_ABSTRACTION_CHECK_REQUIRED") && blk.contains("base_gateway.py"));
    let rem_unread = format_reuse_reminder("src/payments/stripe_gateway.py", &cands, false);
    assert!(rem_unread.contains("Consider reading"));
    let rem_read = format_reuse_reminder("src/payments/stripe_gateway.py", &cands, true);
    assert!(!rem_read.contains("Consider reading"));
}

#[test]
fn test_post_edit_cross_dir_base_multi_base_and_symmetric_clone_dedup() {
    let temp = std::env::temp_dir().join(format!("ag_reuse_post_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(temp.join("src/core")).unwrap();
    std::fs::create_dir_all(temp.join("src/payments")).unwrap();
    std::fs::create_dir_all(temp.join(".agent-context")).unwrap();
    std::fs::write(
        temp.join("src/payments/stripe.py"),
        "class StripeGateway:\n    def charge(self):\n        pass\n",
    ).unwrap();
    std::fs::write(
        temp.join("src/payments/refund.py"),
        "class RefundService:\n    def __init__(self, gw: BasePaymentGateway):\n        self.gw = gw\n",
    ).unwrap();

    let db_path = temp.join(".agent-context").join("code_graph.db");
    let mut conn = Connection::open(&db_path).unwrap();
    init_schema(&mut conn).unwrap();
    for f in [
        "src/core/base_gateway.py",
        "src/core/base_refund.py",
        "src/payments/paypal.py",
        "src/payments/stripe.py",
        "src/payments/refund.py",
    ] {
        conn.execute(
            "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES (?1, 'h', 1, 1, 1)",
            params![f],
        ).unwrap();
    }
    for (id, name, kind, path) in [
        ("bg", "BasePaymentGateway", "class", "src/core/base_gateway.py"),
        ("br", "BaseRefund", "class", "src/core/base_refund.py"),
        ("pp", "PaypalGateway", "class", "src/payments/paypal.py"),
        ("st", "StripeGateway", "class", "src/payments/stripe.py"),
        ("rf", "RefundService", "class", "src/payments/refund.py"),
    ] {
        conn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES (?1, ?2, ?3, ?4, 1, 5, 'class X:')",
            params![id, name, kind, path],
        ).unwrap();
    }
    for (src, tgt) in [("pp", "bg"), ("pp", "br")] {
        conn.execute(
            "INSERT INTO symbol_edges (source_id, target_id, edge_type, weight, confidence, category) VALUES (?1, ?2, 'implements_trait', 1.0, 1.0, 'structural')",
            params![src, tgt],
        ).unwrap();
    }
    let active_model = crate::ml::embeddings::code_model::active_code_embedding_model_id(&temp);
    let vec_bytes: Vec<u8> = [1.0f32, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    for id in ["pp", "st"] {
        conn.execute(
            "INSERT INTO symbol_vectors (symbol_id, vector, model_version, created_at) VALUES (?1, ?2, ?3, 1)",
            params![id, vec_bytes, active_model],
        ).unwrap();
    }
    drop(conn);

    let touched = vec![
        "./src/payments/stripe.py".to_string(),
        "src/payments/stripe.py".to_string(),
        "src/payments/paypal.py".to_string(),
        "src/payments/refund.py".to_string(),
    ];
    let advs = collect_post_edit_reuse_advisories(&temp, &touched);
    // Cross-dir base detected deterministically for stripe.py (BasePaymentGateway sorts before BaseRefund) and deduped
    let stripe_inh_count = advs
        .iter()
        .filter(|a| a.contains("StripeGateway") && a.contains("BasePaymentGateway"))
        .count();
    assert_eq!(stripe_inh_count, 1, "expected 1 deduped StripeGateway advisory, got: {advs:?}");
    // refund.py already references BasePaymentGateway -> no false warning for BaseRefund
    assert!(advs.iter().all(|a| !a.contains("RefundService")), "false warning on RefundService: {advs:?}");
    // Symmetric clone (paypal <-> stripe) emitted exactly once
    let clone_count = advs.iter().filter(|a| a.contains("Semantic duplicate")).count();
    assert_eq!(clone_count, 1, "expected 1 deduped clone advisory, got: {advs:?}");

    let _ = std::fs::remove_dir_all(&temp);
}

#[test]
fn test_post_edit_struct_advisory_and_overloaded_clone_detection() {
    let temp = std::env::temp_dir().join(format!("ag_reuse_post_edge_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(temp.join("src/pay")).unwrap();
    std::fs::create_dir_all(temp.join(".agent-context")).unwrap();
    std::fs::write(
        temp.join("src/pay/new_gw.rs"),
        "pub struct NewGw { pub id: u32 }\nimpl Default for NewGw { fn default() -> Self { Self { id: 0 } } }\nimpl NewGw { pub fn run(&self) {} }\n",
    ).unwrap();
    let db_path = temp.join(".agent-context").join("code_graph.db");
    let mut conn = Connection::open(&db_path).unwrap();
    init_schema(&mut conn).unwrap();
    for f in ["src/pay/gw.rs", "src/pay/old_gw.rs", "src/pay/new_gw.rs"] {
        conn.execute(
            "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES (?1, 'h', 1, 1, 1)",
            params![f],
        ).unwrap();
    }
    for (id, name, kind, path) in [
        ("tr", "PayGateway", "trait", "src/pay/gw.rs"),
        ("old", "OldGw", "struct", "src/pay/old_gw.rs"),
        ("new", "NewGw", "struct", "src/pay/new_gw.rs"),
        ("ov1", "parse", "method", "src/pay/old_gw.rs"),
        ("ov2", "parse", "method", "src/pay/old_gw.rs"),
        ("nv1", "parse", "method", "src/pay/new_gw.rs"),
    ] {
        conn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES (?1, ?2, ?3, ?4, 1, 5, 'sig')",
            params![id, name, kind, path],
        ).unwrap();
    }
    conn.execute(
        "INSERT INTO symbol_edges (source_id, target_id, edge_type, weight, confidence, category) VALUES ('old', 'tr', 'implements_trait', 1.0, 1.0, 'structural')",
        [],
    ).unwrap();
    let active_model = crate::ml::embeddings::code_model::active_code_embedding_model_id(&temp);
    let vec_a: Vec<u8> = [1.0f32, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    let vec_b: Vec<u8> = [0.0f32, 1.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    // First overload pair (ov1 vs nv1) has similarity 0.0; second (ov2 vs nv1) has similarity 1.0.
    for (id, vec) in [("ov1", &vec_a), ("ov2", &vec_b), ("nv1", &vec_b)] {
        conn.execute(
            "INSERT INTO symbol_vectors (symbol_id, vector, model_version, created_at) VALUES (?1, ?2, ?3, 1)",
            params![id, vec, active_model],
        ).unwrap();
    }
    drop(conn);

    let advs = collect_post_edit_reuse_advisories(&temp, &["src/pay/new_gw.rs".to_string()]);
    assert!(
        advs.iter().any(|a| a.contains("Struct `NewGw`") && a.contains("PayGateway")),
        "expected struct advisory, got: {advs:?}"
    );
    assert!(
        advs.iter().any(|a| a.contains("Semantic duplicate") && a.contains("parse")),
        "expected overloaded method clone after non-matching first overload, got: {advs:?}"
    );
    let _ = std::fs::remove_dir_all(&temp);
}

#[test]
fn test_dedup_prefers_abstraction_go_struct_and_max_overload_similarity() {
    // 1. Same-named constructor function must never shadow an abstract class in reuse_guard dedup.
    let mut conn = Connection::open_in_memory().unwrap();
    init_schema(&mut conn).unwrap();
    for f in ["src/shared/BaseGateway.java", "src/pay/ImplOne.java"] {
        conn.execute(
            "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES (?1, 'h', 1, 1, 1)",
            params![f],
        ).unwrap();
    }
    for (id, name, kind, path, sig) in [
        ("00_ctor", "BaseGateway", "function", "src/shared/BaseGateway.java", "public BaseGateway()"),
        ("zz_cls", "BaseGateway", "class", "src/shared/BaseGateway.java", "public abstract class BaseGateway"),
        ("im1", "ImplOne", "class", "src/pay/ImplOne.java", "class ImplOne extends BaseGateway"),
    ] {
        conn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES (?1, ?2, ?3, ?4, 1, 5, ?5)",
            params![id, name, kind, path, sig],
        ).unwrap();
    }
    conn.execute(
        "INSERT INTO symbol_edges (source_id, target_id, edge_type, weight, confidence, category) VALUES ('im1', 'zz_cls', 'implements_trait', 1.0, 1.0, 'structural')",
        [],
    ).unwrap();
    let db = CodeGraphDb { conn };
    let cands = find_reuse_candidates_for_new_file(&db, "src/pay/StripeGateway.java");
    let bg = cands.iter().find(|c| c.name == "BaseGateway").expect("missing BaseGateway");
    assert_eq!((bg.kind.as_str(), bg.implementor_count), ("class", 1));

    // 2. Go concrete struct classification rejects C typedef structs.
    assert!(is_go_struct_sig("type newgw struct { id int }"));
    assert!(is_go_struct_sig("newgw struct {\n id int\n}"));
    assert!(!is_go_struct_sig("typedef struct foo bar;"));
    assert!(!is_go_struct_sig("type reader interface { read() }"));

    // 3. Go concrete struct gets post-edit sibling advisory AND overload clones keep max similarity (100%, not 89%).
    let temp = std::env::temp_dir().join(format!("ag_reuse_go_maxsim_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(temp.join("src/pay")).unwrap();
    std::fs::create_dir_all(temp.join(".agent-context")).unwrap();
    std::fs::write(
        temp.join("src/pay/stripe.go"),
        "package pay\ntype StripeGw struct { id int }\nfunc (s *StripeGw) Run() {}\n",
    ).unwrap();
    let db_path = temp.join(".agent-context").join("code_graph.db");
    let mut pconn = Connection::open(&db_path).unwrap();
    init_schema(&mut pconn).unwrap();
    for f in ["src/pay/iface.go", "src/pay/old.go", "src/pay/stripe.go"] {
        pconn.execute(
            "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES (?1, 'h', 1, 1, 1)",
            params![f],
        ).unwrap();
    }
    for (id, name, kind, path, sig) in [
        ("if", "PayGateway", "type", "src/pay/iface.go", "type PayGateway interface { Run() }"),
        ("old", "OldGw", "type", "src/pay/old.go", "type OldGw struct{}"),
        ("st", "StripeGw", "type", "src/pay/stripe.go", "type StripeGw struct{}"),
        ("ov1", "parse", "method", "src/pay/old.go", "func parse()"),
        ("ov2", "parse", "method", "src/pay/old.go", "func parse()"),
        ("nv1", "parse", "method", "src/pay/stripe.go", "func parse()"),
    ] {
        pconn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES (?1, ?2, ?3, ?4, 1, 5, ?5)",
            params![id, name, kind, path, sig],
        ).unwrap();
    }
    pconn.execute(
        "INSERT INTO symbol_edges (source_id, target_id, edge_type, weight, confidence, category) VALUES ('old', 'if', 'implements_trait', 1.0, 1.0, 'structural')",
        [],
    ).unwrap();
    let active_model = crate::ml::embeddings::code_model::active_code_embedding_model_id(&temp);
    let v_89: Vec<u8> = [0.89f32, 0.456, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    let v_100: Vec<u8> = [1.0f32, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    for (id, vec) in [("ov1", &v_89), ("ov2", &v_100), ("nv1", &v_100)] {
        pconn.execute(
            "INSERT INTO symbol_vectors (symbol_id, vector, model_version, created_at) VALUES (?1, ?2, ?3, 1)",
            params![id, vec, active_model],
        ).unwrap();
    }
    drop(pconn);

    let advs = collect_post_edit_reuse_advisories(&temp, &["src/pay/stripe.go".to_string()]);
    assert!(
        advs.iter().any(|a| a.contains("Struct `StripeGw`") && a.contains("PayGateway")),
        "expected Go struct sibling advisory, got: {advs:?}"
    );
    assert!(
        advs.iter().any(|a| a.contains("100% match") && a.contains("parse")),
        "expected max similarity 100% instead of first 89% match, got: {advs:?}"
    );

    // 4. Tied (score, impl_count) dedup strictly prefers concrete class at L10 over function at L2 (total order).
    let mut tconn = Connection::open_in_memory().unwrap();
    init_schema(&mut tconn).unwrap();
    tconn.execute(
        "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES ('src/shared/order_helper.ts', 'h', 1, 1, 1)",
        [],
    ).unwrap();
    for (id, name, kind, line, sig) in [
        ("a_fn", "OrderHelper", "function", 2, "export function OrderHelper()"),
        ("z_cls", "OrderHelper", "class", 10, "export class OrderHelper {}"),
    ] {
        tconn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES (?1, ?2, ?3, 'src/shared/order_helper.ts', ?4, ?4, ?5)",
            params![id, name, kind, line, sig],
        ).unwrap();
    }
    let tdb = CodeGraphDb { conn: tconn };
    let tcands = find_reuse_candidates_for_new_file(&tdb, "src/billing/order_helper.ts");
    let oh = tcands.iter().find(|c| c.name == "OrderHelper").expect("missing OrderHelper");
    assert_eq!((oh.kind.as_str(), oh.start_line), ("class", 10));

    // 5. Cross-file implements_trait edge in DB suppresses false post-edit missing-inheritance warning.
    let pconn2 = Connection::open(&db_path).unwrap();
    pconn2.execute(
        "INSERT INTO symbol_edges (source_id, target_id, edge_type, weight, confidence, category) VALUES ('st', 'if', 'implements_trait', 1.0, 1.0, 'structural')",
        [],
    ).unwrap();
    drop(pconn2);
    let advs_after = collect_post_edit_reuse_advisories(&temp, &["src/pay/stripe.go".to_string()]);
    assert!(
        advs_after.iter().all(|a| !a.contains("Struct `StripeGw`")),
        "cross-file implements_trait should suppress warning, got: {advs_after:?}"
    );
    let _ = std::fs::remove_dir_all(&temp);
}

#[test]
fn test_cross_domain_role_and_comment_scoped_post_edit() {
    let db = make_db_with_payments();
    // #6: Generic role with 2 implementors in another domain must NOT match unrelated service.
    db.conn.execute("INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES ('src/payments/base_service.py', 'h', 1, 1, 1)", []).unwrap();
    db.conn.execute("INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES ('src/payments/s1.py', 'h', 1, 1, 1)", []).unwrap();
    db.conn.execute("INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES ('src/payments/s2.py', 'h', 1, 1, 1)", []).unwrap();
    for (id, name, path) in [
        ("bps", "BasePaymentService", "src/payments/base_service.py"),
        ("ps1", "CardPaymentService", "src/payments/s1.py"),
        ("ps2", "BankPaymentService", "src/payments/s2.py"),
    ] {
        db.conn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES (?1, ?2, 'class', ?3, 1, 5, 'class X(ABC):')",
            params![id, name, path],
        ).unwrap();
    }
    for s in ["ps1", "ps2"] {
        db.conn.execute(
            "INSERT INTO symbol_edges (source_id, target_id, edge_type, weight, confidence, category) VALUES (?1, 'bps', 'implements_trait', 1.0, 1.0, 'structural')",
            params![s],
        ).unwrap();
    }
    let unrelated = find_reuse_candidates_for_new_file(&db, "src/auth/login_service.py");
    assert!(
        unrelated.iter().all(|c| c.name != "BasePaymentService"),
        "cross-domain generic role falsely matched: {unrelated:?}"
    );
    let same_domain = find_reuse_candidates_for_new_file(&db, "src/billing/payment_service.py");
    assert!(
        same_domain.iter().any(|c| c.name == "BasePaymentService"),
        "same-domain role base should still match: {same_domain:?}"
    );

    // #11: Comment mentioning BasePaymentGateway must NOT suppress concrete class advisory in same file,
    // and referencing base inside ClassA must NOT suppress unrelated ClassB.
    let temp = std::env::temp_dir().join(format!("ag_reuse_comment_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(temp.join("src/pay")).unwrap();
    std::fs::create_dir_all(temp.join(".agent-context")).unwrap();
    std::fs::write(
        temp.join("src/pay/combo.py"),
        "# not using BasePaymentGateway\nclass GoodGw(BasePaymentGateway):\n    pass\n\nclass StandaloneGw:\n    pass\n",
    ).unwrap();
    let db_path = temp.join(".agent-context").join("code_graph.db");
    let mut pconn = Connection::open(&db_path).unwrap();
    init_schema(&mut pconn).unwrap();
    for f in ["src/pay/base.py", "src/pay/old.py", "src/pay/combo.py"] {
        pconn.execute(
            "INSERT INTO files (path, content_hash, size, modified_at, indexed_at) VALUES (?1, 'h', 1, 1, 1)",
            params![f],
        ).unwrap();
    }
    for (id, name, kind, path, sig) in [
        ("b", "BasePaymentGateway", "class", "src/pay/base.py", "class BasePaymentGateway(ABC):"),
        ("o", "OldGw", "class", "src/pay/old.py", "class OldGw(BasePaymentGateway):"),
    ] {
        pconn.execute(
            "INSERT INTO symbols (id, name, kind, file_path, start_line, end_line, signature) VALUES (?1, ?2, ?3, ?4, 1, 5, ?5)",
            params![id, name, kind, path, sig],
        ).unwrap();
    }
    pconn.execute(
        "INSERT INTO symbol_edges (source_id, target_id, edge_type, weight, confidence, category) VALUES ('o', 'b', 'implements_trait', 1.0, 1.0, 'structural')",
        [],
    ).unwrap();
    drop(pconn);

    let advs = collect_post_edit_reuse_advisories(&temp, &["src/pay/combo.py".to_string()]);
    assert!(advs.iter().any(|a| a.contains("StandaloneGw")), "comment/other class falsely suppressed advisory: {advs:?}");
    assert!(advs.iter().all(|a| !a.contains("GoodGw")), "GoodGw extends base and should not warn: {advs:?}");
    let _ = std::fs::remove_dir_all(&temp);
}
