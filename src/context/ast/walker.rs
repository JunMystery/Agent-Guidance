//! AST tree-walking and node extraction for symbols and function calls.

use tree_sitter::Node;
use super::types::{AstCall, AstLanguage, AstSymbol};
use super::walker_clike::{clike_caller_name, extract_clike_call, match_clike_symbol_node};

/// Extracts all top-level and nested symbols from an AST root.
pub fn extract_symbols(root: Node, source: &[u8], lang: AstLanguage) -> Vec<AstSymbol> {
    let mut symbols = Vec::new();
    let package = if lang == AstLanguage::Go {
        let mut cur = root.walk();
        root.children(&mut cur)
            .find(|c| c.kind() == "package_clause")
            .and_then(|c| {
                let mut cur2 = c.walk();
                c.children(&mut cur2)
                    .find(|ch| ch.kind() == "package_identifier")
            })
            .map(|n| node_text(&n, source).to_string())
    } else {
        None
    };
    collect_symbols(root, source, lang, None, package.as_deref(), &mut symbols);
    symbols
}

/// Extracts all call expressions with caller-callee relationships from an AST root.
pub fn extract_calls(root: Node, source: &[u8], lang: AstLanguage) -> Vec<AstCall> {
    let mut calls = Vec::new();
    collect_calls(root, source, lang, None, &mut calls);
    calls
}

fn node_text<'a>(node: &Node, source: &'a [u8]) -> &'a str {
    std::str::from_utf8(&source[node.start_byte()..node.end_byte()]).unwrap_or("")
}

fn extract_go_receiver_type(node: Node, source: &[u8]) -> Option<String> {
    let rec = node.child_by_field_name("receiver")?;
    let mut cursor = rec.walk();
    for child in rec.children(&mut cursor) {
        if child.kind() == "parameter_declaration"
            && let Some(ty) = child.child_by_field_name("type")
        {
            let raw = node_text(&ty, source)
                .trim()
                .trim_start_matches('*')
                .split('[')
                .next()
                .unwrap_or("");
            let leaf = raw.rsplit('.').next().unwrap_or(raw).trim();
            if !leaf.is_empty() {
                return Some(leaf.to_string());
            }
        }
    }
    None
}

fn clean_doc_comment(raw: &str) -> Option<String> {
    let mut parts = Vec::new();
    for line in raw.lines() {
        let mut t = line.trim();
        t = t
            .strip_prefix("///")
            .or_else(|| t.strip_prefix("//!"))
            .or_else(|| t.strip_prefix("/**"))
            .or_else(|| t.strip_prefix("/*!"))
            .or_else(|| t.strip_prefix("/*"))
            .or_else(|| t.strip_prefix("//"))
            .or_else(|| t.strip_prefix('#'))
            .unwrap_or(t);
        t = t.trim();
        t = t.strip_suffix("*/").unwrap_or(t).trim();
        t = t.strip_prefix('*').unwrap_or(t).trim();
        t = t
            .strip_prefix("\"\"\"")
            .or_else(|| t.strip_prefix("'''"))
            .unwrap_or(t);
        t = t
            .strip_suffix("\"\"\"")
            .or_else(|| t.strip_suffix("'''"))
            .unwrap_or(t)
            .trim();
        if !t.is_empty() {
            parts.push(t);
        }
    }
    if parts.is_empty() {
        return None;
    }
    let joined = parts.join(" ");
    let truncated: String = joined.chars().take(400).collect();
    let trimmed = truncated.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn extract_doc_comment(
    node: Node,
    source: &[u8],
    lang: AstLanguage,
    body_node: Option<Node>,
) -> Option<String> {
    if lang == AstLanguage::Python
        && let Some(body) = body_node
    {
        let mut cur = body.walk();
        if let Some(first) = body.named_children(&mut cur).next()
            && first.kind() == "expression_statement"
            && let Some(expr) = first.named_child(0)
            && matches!(expr.kind(), "string" | "concatenated_string")
            && let Some(cleaned) = clean_doc_comment(node_text(&expr, source))
        {
            return Some(cleaned);
        }
    }

    let mut lines: Vec<String> = Vec::new();
    let mut prev_start_row = node.start_position().row;
    let mut curr = node.prev_sibling();
    while let Some(sib) = curr {
        let kind = sib.kind();
        let is_attr = matches!(
            kind,
            "attribute_item" | "inner_attribute_item" | "decorator" | "decorators" | "annotation"
        );
        let is_comment = kind.contains("comment");
        if is_attr {
            prev_start_row = sib.start_position().row;
            curr = sib.prev_sibling();
            continue;
        }
        if !is_comment {
            break;
        }
        if prev_start_row > sib.end_position().row + 1 {
            break;
        }
        let raw = node_text(&sib, source);
        let keep = match lang {
            AstLanguage::Rust => {
                raw.starts_with("///") || raw.starts_with("//!") || raw.starts_with("/**")
            }
            AstLanguage::Go => raw.starts_with("//"),
            _ => raw.starts_with("/**") || raw.starts_with("///") || raw.starts_with("//"),
        };
        if !keep {
            break;
        }
        if let Some(c) = clean_doc_comment(raw) {
            lines.push(c);
        }
        prev_start_row = sib.start_position().row;
        curr = sib.prev_sibling();
    }
    if lines.is_empty() {
        return None;
    }
    lines.reverse();
    let joined = lines.join(" ");
    let truncated: String = joined.chars().take(400).collect();
    let trimmed = truncated.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn collect_symbols(
    node: Node,
    source: &[u8],
    lang: AstLanguage,
    parent_sym: Option<&str>,
    package: Option<&str>,
    symbols: &mut Vec<AstSymbol>,
) {
    if let Some((name, kind, body_node)) = match_symbol_node(node, source, lang, parent_sym) {
        let start_pos = node.start_position();
        let end_pos = node.end_position();
        let sig_end = body_node
            .map(|b| b.start_byte())
            .unwrap_or_else(|| node.end_byte());
        let sig = std::str::from_utf8(&source[node.start_byte()..sig_end])
            .unwrap_or("")
            .trim()
            .to_string();
        let effective_parent = if lang == AstLanguage::Go && node.kind() == "method_declaration" {
            extract_go_receiver_type(node, source).or_else(|| parent_sym.map(|s| s.to_string()))
        } else {
            parent_sym.map(|s| s.to_string())
        };

        let doc_comment = extract_doc_comment(node, source, lang, body_node);
        let sym = AstSymbol {
            name: name.clone(),
            kind,
            start_line: start_pos.row + 1,
            end_line: end_pos.row + 1,
            start_byte: node.start_byte(),
            end_byte: node.end_byte(),
            signature: sig,
            body_start_line: body_node.map(|b| b.start_position().row + 1),
            body_end_line: body_node.map(|b| b.end_position().row + 1),
            parent_symbol: effective_parent,
            package: package.map(|p| p.to_string()),
            language: lang.as_str().to_string(),
            doc_comment,
        };
        symbols.push(sym);

        // Recurse into children with this symbol as parent
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            collect_symbols(child, source, lang, Some(&name), package, symbols);
        }
        return;
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_symbols(child, source, lang, parent_sym, package, symbols);
    }
}

fn match_symbol_node<'a>(
    node: Node<'a>,
    source: &'a [u8],
    lang: AstLanguage,
    _parent_sym: Option<&str>,
) -> Option<(String, String, Option<Node<'a>>)> {
    let k = node.kind();
    match lang {
        AstLanguage::Rust => match k {
            "function_item" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "function".to_string(), node.child_by_field_name("body")))
            }
            "struct_item" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "struct".to_string(), node.child_by_field_name("body")))
            }
            "enum_item" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "enum".to_string(), node.child_by_field_name("body")))
            }
            "trait_item" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "trait".to_string(), node.child_by_field_name("body")))
            }
            "impl_item" => {
                let type_node = node.child_by_field_name("type")?;
                Some((node_text(&type_node, source).to_string(), "impl".to_string(), node.child_by_field_name("body")))
            }
            _ => None,
        },
        AstLanguage::Python => match k {
            "function_definition" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "function".to_string(), node.child_by_field_name("body")))
            }
            "class_definition" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "class".to_string(), node.child_by_field_name("body")))
            }
            _ => None,
        },
        AstLanguage::TypeScript | AstLanguage::Tsx | AstLanguage::JavaScript => match k {
            "function_declaration" | "generator_function_declaration" | "method_definition" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "function".to_string(), node.child_by_field_name("body")))
            }
            "class_declaration" | "abstract_class_declaration" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "class".to_string(), node.child_by_field_name("body")))
            }
            "interface_declaration" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "interface".to_string(), node.child_by_field_name("body")))
            }
            "type_alias_declaration" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "type_alias".to_string(), None))
            }
            _ => None,
        },
        AstLanguage::Go => match k {
            "function_declaration" | "method_declaration" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "function".to_string(), node.child_by_field_name("body")))
            }
            "type_spec" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "type".to_string(), None))
            }
            _ => None,
        },
        AstLanguage::Java | AstLanguage::C | AstLanguage::Cpp | AstLanguage::CSharp => {
            match_clike_symbol_node(node, source, lang)
        }
        _ => None,
    }
}

fn collect_calls(
    node: Node,
    source: &[u8],
    lang: AstLanguage,
    current_caller: Option<&str>,
    calls: &mut Vec<AstCall>,
) {
    let k = node.kind();
    let caller = match k {
        "function_item" | "function_definition" | "function_declaration"
        | "method_definition" | "method_declaration" => {
            if matches!(lang, AstLanguage::Java | AstLanguage::C | AstLanguage::Cpp | AstLanguage::CSharp) {
                clike_caller_name(node, source, lang)
            } else {
                node.child_by_field_name("name").map(|n| node_text(&n, source))
            }
        }
        _ => clike_caller_name(node, source, lang),
    };
    let active_caller = caller.or(current_caller);

    if let Some((callee_name, receiver, namespace)) = extract_clike_call(node, source, lang) {
        if !callee_name.is_empty() {
            calls.push(AstCall {
                caller_name: active_caller.map(|s| s.to_string()),
                callee_name,
                line: node.start_position().row + 1,
                receiver,
                namespace,
            });
        }
    } else {
        let is_call = match lang {
            AstLanguage::Python => k == "call",
            AstLanguage::Rust | AstLanguage::TypeScript | AstLanguage::Tsx | AstLanguage::JavaScript | AstLanguage::Go => {
                k == "call_expression"
            }
            _ => false,
        };

        if is_call
            && let Some(func_node) = node.child_by_field_name("function")
        {
            let (callee_name, receiver, namespace) = extract_callee_details(func_node, source);
            if !callee_name.is_empty() {
                calls.push(AstCall {
                    caller_name: active_caller.map(|s| s.to_string()),
                    callee_name,
                    line: node.start_position().row + 1,
                    receiver,
                    namespace,
                });
            }
        }
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_calls(child, source, lang, active_caller, calls);
    }
}

fn extract_callee_details(func_node: Node, source: &[u8]) -> (String, Option<String>, Option<String>) {
    // If it's a field / attribute access (e.g. obj.foo() or obj->foo()), extract property name & receiver
    if let Some(field) = func_node.child_by_field_name("field") {
        let rec = func_node.child_by_field_name("value").or_else(|| func_node.child_by_field_name("operand")).map(|v| node_text(&v, source).to_string());
        return (node_text(&field, source).to_string(), rec, None);
    }
    if let Some(attr) = func_node.child_by_field_name("attribute") {
        let rec = func_node.child_by_field_name("value").map(|v| node_text(&v, source).to_string());
        return (node_text(&attr, source).to_string(), rec, None);
    }
    if let Some(prop) = func_node.child_by_field_name("property") {
        let rec = func_node.child_by_field_name("object").map(|o| node_text(&o, source).to_string());
        return (node_text(&prop, source).to_string(), rec, None);
    }
    if func_node.kind() == "scoped_identifier"
        && let Some(name_node) = func_node.child_by_field_name("name")
    {
        let path_node = func_node.child_by_field_name("path").map(|p| node_text(&p, source).to_string());
        return (node_text(&name_node, source).to_string(), path_node.clone(), path_node);
    }
    (node_text(&func_node, source).to_string(), None, None)
}
