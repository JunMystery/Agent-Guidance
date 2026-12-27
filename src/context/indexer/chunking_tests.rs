//! Unit tests for dynamic semantic chunking and boundary windowing.

#[cfg(test)]
mod tests {
    use crate::context::indexer::chunking::build_semantic_chunks;
    use crate::context::indexer::parsers::ExtractedSymbol;

    #[test]
    fn test_semantic_chunking_atomic_oversized_and_fallback() {
        let code = "\n// File Header\nuse std::collections::HashMap;\nuse std::path::Path;\n\npub fn calculate_metrics(data: &[i32]) -> i32 {\n    let mut sum = 0;\n    for x in data {\n        sum += *x;\n    }\n    sum\n}\n\npub struct Config {\n    pub timeout: u64,\n}\n";
        let symbols = vec![
            ExtractedSymbol { id: "test::function::calculate_metrics::L6".into(), name: "calculate_metrics".into(), kind: "function".into(), parent: None, start_line: 6, end_line: 12, signature: Some("pub fn calculate_metrics(data: &[i32]) -> i32".into()), language: None, namespace: None, receiver: None, is_abstract: false, doc_comment: None },
            ExtractedSymbol { id: "test::struct::Config::L14".into(), name: "Config".into(), kind: "struct".into(), parent: None, start_line: 14, end_line: 16, signature: Some("pub struct Config".into()), language: None, namespace: None, receiver: None, is_abstract: false, doc_comment: None },
        ];
        let chunks = build_semantic_chunks("test.rs", code, &symbols, 50, 10);
        assert!(chunks.iter().any(|c| c.text.contains("use std::collections::HashMap;")));
        let fn_c = chunks.iter().find(|c| c.start_line == 6).expect("fn chunk");
        assert!(fn_c.end_line == 12 && fn_c.text.contains("pub fn calculate_metrics") && fn_c.text.contains("sum += *x;"));
        assert_eq!(chunks.iter().find(|c| c.start_line == 14).expect("struct chunk").end_line, 16);

        let mut lines = vec!["pub fn big_processor() {".to_string()];
        for i in 1..=100 {
            lines.push(format!("    let step_{} = {};", i, i));
        }
        lines.push("}".to_string());
        let big_syms = vec![ExtractedSymbol { id: "test::function::big_processor::L1".into(), name: "big_processor".into(), kind: "function".into(), parent: None, start_line: 1, end_line: 102, signature: Some("pub fn big_processor()".into()), language: None, namespace: None, receiver: None, is_abstract: false, doc_comment: None }];
        let big_chunks = build_semantic_chunks("test.rs", &lines.join("\n"), &big_syms, 50, 10);
        assert!(big_chunks.len() >= 2 && big_chunks[0].text.contains("pub fn big_processor") && big_chunks[1].text.contains("// Context: function big_processor (continued from L1)"));

        assert!(build_semantic_chunks("empty.rs", "", &[], 50, 10).is_empty());
        let plain = build_semantic_chunks("notes.txt", "line 1\nline 2\nline 3\nline 4\nline 5\n", &[], 50, 10);
        assert_eq!((plain.len(), plain[0].start_line, plain[0].end_line), (1, 1, 5));
    }
}
