//! Document and structured data file classification and single-symbol representation.

use super::parsers::ExtractedSymbol;

/// Categorizes file format into document or structured data if applicable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileDocCategory {
    Document,
    Data,
}

impl FileDocCategory {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Document => "document",
            Self::Data => "data",
        }
    }
}

/// Checks if a file path is a documentation or structured data file.
pub fn classify_doc_or_data(rel_path: &str) -> Option<FileDocCategory> {
    let file_name = std::path::Path::new(rel_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(rel_path);
    let lower = file_name.to_ascii_lowercase();
    let (_, ext) = lower.rsplit_once('.')?;

    match ext {
        "md" | "markdown" | "mdown" | "mkdn" | "txt" | "rst" | "adoc" | "pdf" => {
            Some(FileDocCategory::Document)
        }
        "json" | "yaml" | "yml" | "toml" | "csv" | "tsv" | "xml" | "css" | "scss" | "sass"
        | "less" | "html" | "htm" | "svg" | "ini" | "env" | "lock" | "properties" | "conf" => {
            Some(FileDocCategory::Data)
        }
        _ => None,
    }
}

/// Emits a single file-level symbol for documentation and structured data files.
pub fn extract_doc_or_data_symbol(
    rel_path: &str,
    total_lines: usize,
    category: FileDocCategory,
) -> ExtractedSymbol {
    let file_name = std::path::Path::new(rel_path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| rel_path.to_string());

    let kind = category.as_str().to_string();
    let id = format!("{}::{}::{}::L1", rel_path, kind, file_name);

    ExtractedSymbol {
        id,
        name: file_name,
        kind,
        parent: None,
        start_line: 1,
        end_line: total_lines,
        signature: Some(format!("{} {}", category.as_str(), rel_path)),
        language: Some(category.as_str().to_string()),
        namespace: None,
        receiver: None,
        is_abstract: false,
        doc_comment: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_classify_and_single_symbol_extraction_for_doc_and_data() {
        for (p, expected) in [
            ("skills/foo/SKILL.md", Some(FileDocCategory::Document)),
            ("README.md", Some(FileDocCategory::Document)),
            ("Cargo.toml", Some(FileDocCategory::Data)),
            ("package.json", Some(FileDocCategory::Data)),
            ("dashboard.css", Some(FileDocCategory::Data)),
            (".env", Some(FileDocCategory::Data)),
            ("config/.env", Some(FileDocCategory::Data)),
            ("md", None),
            ("lock", None),
            ("dir.txt/Makefile", None),
            ("src/main.rs", None),
            ("scripts/instinct-cli.py", None),
        ] {
            assert_eq!(classify_doc_or_data(p), expected, "path={p}");
        }

        let md_content = "# Title\n```python\ndef dummy_func():\n    pass\n```\nclass DummyClass:\n    pass\n";
        let symbols = crate::context::indexer::parsers::extract_symbols_from_content("skills/sample/SKILL.md", md_content);
        assert_eq!(symbols.len(), 1);
        assert_eq!((symbols[0].kind.as_str(), symbols[0].name.as_str()), ("document", "SKILL.md"));
        assert!(crate::context::indexer::edge_parser::extract_edges_from_content("skills/sample/SKILL.md", md_content, &symbols).is_empty());

        let data_symbols = crate::context::indexer::parsers::extract_symbols_from_content("package.json", "{\n  \"name\": \"agent-guidance\",\n  \"version\": \"1.5.9\"\n}");
        assert_eq!(data_symbols.len(), 1);
        assert_eq!((data_symbols[0].kind.as_str(), data_symbols[0].name.as_str()), ("data", "package.json"));
    }
}
