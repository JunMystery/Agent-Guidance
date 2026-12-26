//! Native Tree-Sitter symbol and call extraction for C-like Tier-1 languages (Java, C, C++, C#).

use tree_sitter::Node;

use super::types::AstLanguage;

#[inline]
fn node_text<'a>(node: &Node, source: &'a [u8]) -> &'a str {
    source
        .get(node.start_byte()..node.end_byte())
        .and_then(|b| std::str::from_utf8(b).ok())
        .unwrap_or("")
}

pub(super) fn contains_function_declarator(node: Node<'_>) -> bool {
    if node.kind() == "function_declarator" {
        return true;
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if contains_function_declarator(child) {
            return true;
        }
    }
    false
}

pub(super) fn extract_c_declarator_name<'a>(node: Node<'a>, source: &'a [u8]) -> Option<&'a str> {
    match node.kind() {
        "identifier" | "field_identifier" | "type_identifier" | "destructor_name"
        | "operator_name" => Some(node_text(&node, source)),
        "qualified_identifier" => node
            .child_by_field_name("name")
            .and_then(|n| extract_c_declarator_name(n, source)),
        "function_declarator"
        | "pointer_declarator"
        | "reference_declarator"
        | "array_declarator"
        | "parenthesized_declarator"
        | "attributed_declarator" => node
            .child_by_field_name("declarator")
            .and_then(|d| extract_c_declarator_name(d, source)),
        _ => {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if let Some(found) = extract_c_declarator_name(child, source) {
                    return Some(found);
                }
            }
            None
        }
    }
}

pub(super) fn match_clike_symbol_node<'a>(
    node: Node<'a>,
    source: &'a [u8],
    lang: AstLanguage,
) -> Option<(String, String, Option<Node<'a>>)> {
    let k = node.kind();
    match lang {
        AstLanguage::Java => match k {
            "class_declaration" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "class".to_string(), node.child_by_field_name("body")))
            }
            "interface_declaration" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "interface".to_string(), node.child_by_field_name("body")))
            }
            "enum_declaration" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "enum".to_string(), node.child_by_field_name("body")))
            }
            "record_declaration" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "record".to_string(), node.child_by_field_name("body")))
            }
            "method_declaration" | "constructor_declaration" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "function".to_string(), node.child_by_field_name("body")))
            }
            _ => None,
        },
        AstLanguage::C | AstLanguage::Cpp => match k {
            "function_definition" => {
                let decl = node.child_by_field_name("declarator")?;
                let name = extract_c_declarator_name(decl, source)?;
                Some((name.to_string(), "function".to_string(), node.child_by_field_name("body")))
            }
            "declaration" => {
                let decl = node.child_by_field_name("declarator")?;
                if !contains_function_declarator(decl) {
                    return None;
                }
                let name = extract_c_declarator_name(decl, source)?;
                Some((name.to_string(), "function".to_string(), None))
            }
            "struct_specifier" => {
                let body = node.child_by_field_name("body")?;
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "struct".to_string(), Some(body)))
            }
            "enum_specifier" => {
                let body = node.child_by_field_name("body")?;
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "enum".to_string(), Some(body)))
            }
            "class_specifier" if lang == AstLanguage::Cpp => {
                let body = node.child_by_field_name("body")?;
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "class".to_string(), Some(body)))
            }
            "namespace_definition" if lang == AstLanguage::Cpp => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "namespace".to_string(), node.child_by_field_name("body")))
            }
            "type_definition" => {
                let decl = node.child_by_field_name("declarator")?;
                let name = extract_c_declarator_name(decl, source)?;
                Some((name.to_string(), "type".to_string(), None))
            }
            _ => None,
        },
        AstLanguage::CSharp => match k {
            "class_declaration" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "class".to_string(), node.child_by_field_name("body")))
            }
            "struct_declaration" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "struct".to_string(), node.child_by_field_name("body")))
            }
            "interface_declaration" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "interface".to_string(), node.child_by_field_name("body")))
            }
            "enum_declaration" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "enum".to_string(), node.child_by_field_name("body")))
            }
            "record_declaration" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "record".to_string(), node.child_by_field_name("body")))
            }
            "namespace_declaration" | "file_scoped_namespace_declaration" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "namespace".to_string(), node.child_by_field_name("body")))
            }
            "method_declaration" | "constructor_declaration" | "local_function_statement" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "function".to_string(), node.child_by_field_name("body")))
            }
            "property_declaration" => {
                let name = node.child_by_field_name("name").map(|n| node_text(&n, source))?;
                Some((name.to_string(), "property".to_string(), node.child_by_field_name("accessors")))
            }
            _ => None,
        },
        _ => None,
    }
}

pub(super) fn clike_caller_name<'a>(
    node: Node<'a>,
    source: &'a [u8],
    lang: AstLanguage,
) -> Option<&'a str> {
    let k = node.kind();
    match lang {
        AstLanguage::Java => match k {
            "method_declaration" | "constructor_declaration" => {
                node.child_by_field_name("name").map(|n| node_text(&n, source))
            }
            _ => None,
        },
        AstLanguage::C | AstLanguage::Cpp => {
            if k == "function_definition" {
                node.child_by_field_name("declarator")
                    .and_then(|d| extract_c_declarator_name(d, source))
            } else {
                None
            }
        }
        AstLanguage::CSharp => match k {
            "method_declaration" | "constructor_declaration" | "local_function_statement" => {
                node.child_by_field_name("name").map(|n| node_text(&n, source))
            }
            _ => None,
        },
        _ => None,
    }
}

pub(super) fn extract_clike_call(
    node: Node<'_>,
    source: &[u8],
    lang: AstLanguage,
) -> Option<(String, Option<String>, Option<String>)> {
    let k = node.kind();
    match lang {
        AstLanguage::Java => match k {
            "method_invocation" => {
                let callee = node
                    .child_by_field_name("name")
                    .map(|n| node_text(&n, source).trim().to_string())?;
                let rec = node
                    .child_by_field_name("object")
                    .map(|o| node_text(&o, source).trim().to_string());
                Some((callee, rec, None))
            }
            "object_creation_expression" => {
                let ty = node
                    .child_by_field_name("type")
                    .map(|t| node_text(&t, source).trim().to_string())?;
                Some((ty, None, None))
            }
            _ => None,
        },
        AstLanguage::C | AstLanguage::Cpp => {
            if k != "call_expression" {
                return None;
            }
            let func = node.child_by_field_name("function")?;
            match func.kind() {
                "field_expression" => {
                    let callee = func
                        .child_by_field_name("field")
                        .map(|n| node_text(&n, source).trim().to_string())?;
                    let rec = func
                        .child_by_field_name("argument")
                        .map(|a| node_text(&a, source).trim().to_string());
                    Some((callee, rec, None))
                }
                "qualified_identifier" => {
                    let callee = func
                        .child_by_field_name("name")
                        .map(|n| node_text(&n, source).trim().to_string())?;
                    let scope = func
                        .child_by_field_name("scope")
                        .map(|s| node_text(&s, source).trim().to_string());
                    Some((callee, scope.clone(), scope))
                }
                _ => {
                    let callee = node_text(&func, source).trim().to_string();
                    if callee.is_empty() {
                        None
                    } else {
                        Some((callee, None, None))
                    }
                }
            }
        }
        AstLanguage::CSharp => match k {
            "invocation_expression" => {
                let func = node.child_by_field_name("function")?;
                if func.kind() == "member_access_expression" {
                    let callee = func
                        .child_by_field_name("name")
                        .map(|n| node_text(&n, source).trim().to_string())?;
                    let rec = func
                        .child_by_field_name("expression")
                        .map(|e| node_text(&e, source).trim().to_string());
                    Some((callee, rec, None))
                } else {
                    let callee = node_text(&func, source).trim().to_string();
                    if callee.is_empty() {
                        None
                    } else {
                        Some((callee, None, None))
                    }
                }
            }
            "object_creation_expression" => {
                let ty = node
                    .child_by_field_name("type")
                    .map(|t| node_text(&t, source).trim().to_string())?;
                Some((ty, None, None))
            }
            _ => None,
        },
        _ => None,
    }
}
