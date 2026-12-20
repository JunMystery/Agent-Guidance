//! Tests for AST parsing, symbol extraction, call detection, and skeleton generation.

#[cfg(test)]
#[allow(clippy::module_inception)]
mod tests {
    use crate::context::ast::{AstEngine, AstLanguage};

    #[test]
    fn test_ast_polyglot_symbol_and_call_extraction() {
        let rs = "pub struct Service { name: String }\nimpl Service {\n    pub fn process(&self) -> bool { self.validate(); true }\n    fn validate(&self) { println!(\"validating\"); }\n}\n";
        let rs_syms = AstEngine::extract_symbols(rs, AstLanguage::Rust);
        assert!(rs_syms.iter().any(|s| s.name == "Service" && s.kind == "struct") && rs_syms.iter().any(|s| s.name == "process" && s.kind == "function") && rs_syms.iter().any(|s| s.name == "validate" && s.kind == "function"));
        assert!(AstEngine::extract_calls(rs, AstLanguage::Rust).iter().any(|c| c.callee_name == "validate"));

        let py = "class TaskHandler:\n    def execute(self):\n        self.cleanup()\n        return True\n    def cleanup(self):\n        pass\n";
        let py_syms = AstEngine::extract_symbols(py, AstLanguage::Python);
        assert!(py_syms.iter().any(|s| s.name == "TaskHandler" && s.kind == "class") && py_syms.iter().any(|s| s.name == "execute" && s.kind == "function") && py_syms.iter().any(|s| s.name == "cleanup" && s.kind == "function"));
        assert!(AstEngine::extract_calls(py, AstLanguage::Python).iter().any(|c| c.callee_name == "cleanup"));

        let ts = "export interface UserConfig { timeout: number; }\nexport class Client {\n    async fetch(url: string): Promise<string> { return this.send(url); }\n    private send(url: string): string { return url; }\n}\n";
        let ts_syms = AstEngine::extract_symbols(ts, AstLanguage::TypeScript);
        assert!(ts_syms.iter().any(|s| s.name == "UserConfig" && s.kind == "interface") && ts_syms.iter().any(|s| s.name == "Client" && s.kind == "class") && ts_syms.iter().any(|s| s.name == "fetch" && s.kind == "function") && ts_syms.iter().any(|s| s.name == "send" && s.kind == "function"));
        assert!(AstEngine::extract_calls(ts, AstLanguage::TypeScript).iter().any(|c| c.callee_name == "send"));

        let go = "package main\ntype Server struct { port int }\nfunc (s *Server) Start() { s.log() }\nfunc (s *Server) log() { println(\"ready\") }\n";
        let go_syms = AstEngine::extract_symbols(go, AstLanguage::Go);
        assert!(go_syms.iter().any(|s| s.name == "Server" && s.kind == "type") && go_syms.iter().any(|s| s.name == "Start" && s.kind == "function") && go_syms.iter().any(|s| s.name == "log" && s.kind == "function"));
        assert!(AstEngine::extract_calls(go, AstLanguage::Go).iter().any(|c| c.callee_name == "log"));

        let kt = "package com.example.app\nenum class ScreenTransition { SLIDE, FADE }\ndata class User(val id: String)\nclass HomeViewModel {\n    fun loadData() { fetchUser() }\n    private fun fetchUser() {}\n}\n";
        let kt_syms = AstEngine::extract_symbols(kt, AstLanguage::Kotlin);
        assert!(kt_syms.iter().any(|s| s.name == "ScreenTransition" && s.kind == "enum") && !kt_syms.iter().any(|s| s.name == "class") && kt_syms.iter().any(|s| s.name == "User" && s.kind == "class") && kt_syms.iter().any(|s| s.name == "loadData" && s.kind == "function"));
        assert!(AstEngine::extract_calls(kt, AstLanguage::Kotlin).iter().any(|c| c.callee_name == "fetchUser"));

        let java_syms = AstEngine::extract_symbols("package com.service;\npublic class OrderProcessor { public void processOrder() { validate(); } }\n", AstLanguage::Java);
        assert!(java_syms.iter().any(|s| s.name == "OrderProcessor") && java_syms.iter().any(|s| s.name == "processOrder"));

        let cs = "namespace Core.Services { public class Worker { public void DoWork() { Helper.Run(); } } }\n";
        let cs_syms = AstEngine::extract_symbols(cs, AstLanguage::CSharp);
        assert!(cs_syms.iter().any(|s| s.name == "Worker") && cs_syms.iter().any(|s| s.name == "DoWork"));
        assert!(AstEngine::extract_calls(cs, AstLanguage::CSharp).iter().any(|c| c.callee_name == "Run" && c.receiver.as_deref() == Some("Helper")));

        let sh = "source ./common.sh\ndeploy_service() { echo \"deploying\"; }\n";
        assert!(AstEngine::extract_symbols(sh, AstLanguage::Shell).iter().any(|s| s.name == "deploy_service"));
        assert!(AstEngine::extract_calls(sh, AstLanguage::Shell).iter().any(|c| c.receiver.as_deref() == Some("source")));

        let rb_calls = AstEngine::extract_calls("class Service\n  def first\n    call_a()\n  end\n  def second\n    call_b()\n  end\nend\n", AstLanguage::Ruby);
        assert_eq!(rb_calls.iter().find(|c| c.callee_name == "call_a").unwrap().caller_name.as_deref(), Some("first"));
        assert_eq!(rb_calls.iter().find(|c| c.callee_name == "call_b").unwrap().caller_name.as_deref(), Some("second"));

        let zig_syms = AstEngine::extract_symbols("pub const Point = struct {\n    pub fn add(a: i32, b: i32) i32 { return a + b; }\n};\n", AstLanguage::Zig);
        assert!(zig_syms.iter().any(|s| s.name == "Point" && s.kind == "struct") && zig_syms.iter().any(|s| s.name == "add" && s.kind == "function"));

        let c_syms = AstEngine::extract_symbols("int calculate_tax(int amount);\nvoid render(void) {}\n", AstLanguage::C);
        assert!(c_syms.iter().any(|s| s.name == "calculate_tax" && s.kind == "function") && c_syms.iter().any(|s| s.name == "render" && s.kind == "function"));

        let cargo_calls = AstEngine::extract_calls("[package]\nname = \"my_pkg\"\n[dependencies]\nserde = \"1.0\"\nrusqlite = \"0.31\"\n", AstLanguage::CargoManifest);
        assert!(cargo_calls.iter().any(|c| c.callee_name == "serde") && cargo_calls.iter().any(|c| c.callee_name == "rusqlite"));
        assert!(AstEngine::extract_calls("{\"name\": \"web\", \"dependencies\": {\"react\": \"^18.0.0\"}}", AstLanguage::NpmManifest).iter().any(|c| c.callee_name == "react"));
    }

    #[test]
    fn test_ast_find_symbol_and_skeleton_generation() {
        let find_code = "\nfn first() {}\n\nfn target_function() -> i32 {\n    let x = 10;\n    x * 2\n}\n\nfn last() {}\n";
        let sym = AstEngine::find_symbol(find_code, AstLanguage::Rust, "target_function").unwrap();
        assert_eq!((sym.start_line, sym.end_line), (4, 7));

        let rs_code = "\npub struct Data {\n    id: u64,\n}\n\nimpl Data {\n    pub fn process(&self) -> bool {\n        let x = 1;\n        let y = 2;\n        x + y > 0\n    }\n}\n";
        let skel = AstEngine::generate_skeleton(rs_code, AstLanguage::Rust, "test.rs").unwrap();
        assert!(skel.contains("pub fn process(&self) -> bool { /* L8-11: 4 lines */ }") && skel.contains("pub struct Data {"));

        let py_code = "\nclass Worker:\n    def run(self):\n        step_one()\n        step_two()\n        return True\n";
        let py_skel = AstEngine::generate_skeleton(py_code, AstLanguage::Python, "test.py").unwrap();
        assert!(py_skel.contains("def run(self):") && py_skel.contains("... /* L4-6: 3 lines */"));
    }

    #[test]
    fn test_ast_tier1_c_cpp_java_csharp_symbols_calls_and_skeleton() {
        assert!(AstLanguage::Java.is_tier1());
        assert!(AstLanguage::C.is_tier1());
        assert!(AstLanguage::Cpp.is_tier1());
        assert!(AstLanguage::CSharp.is_tier1());

        let c_code = r#"
typedef struct Point {
    int x;
    int y;
} Point;

int* create_buf(int size) {
    return alloc_mem(size);
}
"#;
        let c_syms = AstEngine::extract_symbols(c_code, AstLanguage::C);
        assert!(c_syms.iter().any(|s| s.name == "Point" && s.kind == "struct"));
        assert!(c_syms.iter().any(|s| s.name == "create_buf" && s.kind == "function"));
        let c_calls = AstEngine::extract_calls(c_code, AstLanguage::C);
        assert!(c_calls.iter().any(|c| {
            c.caller_name.as_deref() == Some("create_buf") && c.callee_name == "alloc_mem"
        }));

        let cpp_code = r#"
namespace engine {
    template <typename T>
    class Pool {
    public:
        void acquire() {
            metrics.inc();
            std::log();
        }
    };
}
"#;
        let cpp_syms = AstEngine::extract_symbols(cpp_code, AstLanguage::Cpp);
        assert!(cpp_syms.iter().any(|s| s.name == "engine" && s.kind == "namespace"));
        assert!(cpp_syms.iter().any(|s| s.name == "Pool" && s.kind == "class"));
        assert!(cpp_syms.iter().any(|s| s.name == "acquire" && s.kind == "function"));
        let cpp_calls = AstEngine::extract_calls(cpp_code, AstLanguage::Cpp);
        assert!(cpp_calls.iter().any(|c| c.callee_name == "inc" && c.receiver.as_deref() == Some("metrics")));
        assert!(cpp_calls.iter().any(|c| c.callee_name == "log" && c.namespace.as_deref() == Some("std")));

        let java_code = r#"
public class OrderService {
    public OrderService() {
        initPool();
    }
    public void submit(Client client) {
        client.send();
    }
}
"#;
        let java_syms = AstEngine::extract_symbols(java_code, AstLanguage::Java);
        assert!(java_syms.iter().any(|s| s.name == "OrderService" && s.kind == "class"));
        assert!(java_syms.iter().any(|s| s.name == "submit" && s.kind == "function"));
        let java_calls = AstEngine::extract_calls(java_code, AstLanguage::Java);
        assert!(java_calls.iter().any(|c| c.callee_name == "send" && c.receiver.as_deref() == Some("client")));
        let java_skel = AstEngine::generate_skeleton(java_code, AstLanguage::Java, "OrderService.java").unwrap();
        assert!(java_skel.contains("public void submit(Client client)"));
        assert!(!java_skel.contains("client.send();"));

        let cs_code = r#"
namespace MyApp.Jobs;

public class Worker {
    public void Execute() {
        logger.Info();
    }
}
"#;
        let cs_syms = AstEngine::extract_symbols(cs_code, AstLanguage::CSharp);
        assert!(
            cs_syms.iter().any(|s| s.name == "MyApp.Jobs" && s.kind == "namespace"),
            "expected C# file-scoped namespace: {:?}",
            cs_syms
        );
        assert!(cs_syms.iter().any(|s| s.name == "Worker" && s.kind == "class"));
        assert!(cs_syms.iter().any(|s| s.name == "Execute" && s.kind == "function"));
    }

    #[test]
    fn test_tier1_clike_function_metrics_extracts_names_and_complexity() {
        let c_src = r#"
int* compute_item(int n) {
    if (n > 0) {
        for (int i = 0; i < n; i++) {
            if (i % 2 == 0) { return 0; }
        }
    }
    return 0;
}
"#;
        let thresh = crate::context::quality::QualityThresholds {
            max_cyclomatic: 1,
            ..Default::default()
        };
        let c_rep = crate::context::ast::metrics::analyze_file_quality_with_thresholds(
            c_src,
            "src/calc.c",
            thresh.clone(),
            None,
        );
        assert!(
            c_rep.flagged_functions.iter().any(|f| f.name == "compute_item" && f.cyclomatic > 1),
            "expected C function name and cyclomatic > 1: {:?}",
            c_rep.flagged_functions
        );

        let cpp_src = r#"
class Engine {
public:
    int run_loop(int* items) {
        int sum = 0;
        for (auto x : items) {
            sum += x > 0 ? x : 0;
        }
        return sum;
    }
};
"#;
        let cpp_rep = crate::context::ast::metrics::analyze_file_quality_with_thresholds(
            cpp_src,
            "src/engine.cpp",
            thresh.clone(),
            None,
        );
        assert!(
            cpp_rep.flagged_functions.iter().any(|f| f.name == "run_loop" && f.cyclomatic > 1),
            "expected C++ method name and range-for complexity > 1: {:?}",
            cpp_rep.flagged_functions
        );

        let java_src = r#"
public class OrderRunner {
    public OrderRunner(int[] ids) {
        for (int id : ids) {
            if (id > 0) { System.out.println(id); }
        }
    }
}
"#;
        let java_rep = crate::context::ast::metrics::analyze_file_quality_with_thresholds(
            java_src,
            "src/OrderRunner.java",
            thresh.clone(),
            None,
        );
        assert!(
            java_rep.flagged_functions.iter().any(|f| f.name == "OrderRunner" && f.cyclomatic > 1),
            "expected Java constructor and enhanced-for complexity > 1: {:?}",
            java_rep.flagged_functions
        );

        let cs_src = r#"
public class JobRunner {
    public JobRunner(int[] items) {
        foreach (var item in items) {
            if (item > 0) { Run(item); }
        }
    }
}
"#;
        let cs_rep = crate::context::ast::metrics::analyze_file_quality_with_thresholds(
            cs_src,
            "src/JobRunner.cs",
            thresh,
            None,
        );
        assert!(
            cs_rep.flagged_functions.iter().any(|f| f.name == "JobRunner" && f.cyclomatic > 1),
            "expected C# constructor and foreach complexity > 1: {:?}",
            cs_rep.flagged_functions
        );
    }
}
