use super::super::types::AstLanguage;
use super::*;

#[test]
fn test_rust_python_and_skeleton_zoom_slice() {
    let rs = "pub struct Config { pub timeout: u32 }\npub fn add(a: i32, b: i32) -> i32 {\n    let res = a + b;\n    println!(\"adding numbers\");\n    res\n}\npub fn multiply(a: i32, b: i32) -> i32 {\n    let mut prod = 0;\n    for _ in 0..b { prod += a; }\n    prod\n}\npub fn divide(a: i32, b: i32) -> i32 {\n    if b == 0 { panic!(\"zero division\"); }\n    a / b\n}\n";
    let res = generate_zoom_slice(rs, AstLanguage::Rust, "math.rs", "multiply").expect("should generate zoom slice");
    assert!(res.target_found && res.folded_functions_count == 2 && res.savings_percent > 0);
    assert!(res.sliced_content.contains("pub struct Config") && res.sliced_content.contains("ZOOM FOCUS: multiply") && res.sliced_content.contains("for _ in 0..b"));
    assert!(res.sliced_content.contains("add(a: i32, b: i32) -> i32 { /*") && res.sliced_content.contains("divide(a: i32, b: i32) -> i32 { /*"));
    assert!(!res.sliced_content.contains("println!(\"adding numbers\")") && !res.sliced_content.contains("panic!(\"zero division\")"));

    let py = "class Service:\n    name: str\n\ndef helper_one():\n    step1 = 10\n    step2 = 20\n    return step1 + step2\n\ndef main_worker():\n    msg = \"working\"\n    print(msg)\n    return True\n";
    let py_res = generate_zoom_slice(py, AstLanguage::Python, "service.py", "main_worker").expect("python zoom slice");
    assert!(py_res.target_found && py_res.folded_functions_count == 1);
    assert!(py_res.sliced_content.contains("class Service:") && py_res.sliced_content.contains("ZOOM FOCUS: main_worker") && py_res.sliced_content.contains("print(msg)"));
    assert!(!py_res.sliced_content.contains("step1 = 10"));

    assert!(generate_zoom_slice("pub fn foo() {}", AstLanguage::Rust, "test.rs", "non_existent").is_none());

    let skel_code = "pub struct User { id: u64 }\npub fn alpha() {\n    let a = 1;\n    let _ = a;\n}\npub fn beta() {\n    let b = 2;\n    println!(\"focus\");\n}\npub fn gamma() {\n    let c = 3;\n    let _ = c;\n}\n";
    let skel_res = crate::optimizer::skeleton::generate_zoom_slice(skel_code, "test.rs", "beta").expect("skeleton zoom slice");
    assert!(skel_res.target_found && skel_res.folded_functions_count == 2);
    assert!(skel_res.sliced_content.contains("pub struct User") && skel_res.sliced_content.contains("ZOOM FOCUS: beta") && skel_res.sliced_content.contains("println!(\"focus\")"));
    assert!(skel_res.sliced_content.contains("alpha() { /*") && skel_res.sliced_content.contains("gamma() { /*"));
}
