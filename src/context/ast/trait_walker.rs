//! AST walker for extracting traits, interfaces, and implementation bindings.

use tree_sitter::Node;
use super::trait_def::{TraitBinding, TraitSpec};
use super::types::AstLanguage;

pub(super) fn node_text<'a>(node: &Node, source: &'a [u8]) -> &'a str {
    source
        .get(node.start_byte()..node.end_byte())
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .unwrap_or("")
}

/// Extract trait definitions and implementation bindings from an AST root.
pub fn extract_trait_bindings(root: Node, source: &[u8], lang: AstLanguage) -> (Vec<TraitSpec>, Vec<TraitBinding>) {
    let mut specs = Vec::new();
    let mut bindings = Vec::new();
    collect_traits(root, source, lang, &mut specs, &mut bindings);
    bindings.retain(|b| !is_noise_supertype(&b.trait_name));
    (specs, bindings)
}

pub(super) fn is_noise_supertype(raw: &str) -> bool {
    let head = raw.split('<').next().unwrap_or(raw).split('[').next().unwrap_or(raw).trim();
    let leaf = head
        .rsplit("::")
        .next()
        .unwrap_or(head)
        .rsplit('.')
        .next()
        .unwrap_or(head);
    super::polyglot_traits::NOISE_SUPERTYPES.contains(&leaf)
}

fn collect_traits(
    node: Node,
    source: &[u8],
    lang: AstLanguage,
    specs: &mut Vec<TraitSpec>,
    bindings: &mut Vec<TraitBinding>,
) {
    let k = node.kind();
    match lang {
        AstLanguage::Rust => match k {
            "trait_item" => {
                if let Some(name_node) = node.child_by_field_name("name") {
                    let name = node_text(&name_node, source).to_string();
                    let methods = extract_methods_by_field(node, "body", source, &["function_signature_item", "function_item"]);
                    specs.push(TraitSpec {
                        name,
                        method_signatures: methods,
                        line: node.start_position().row + 1,
                        kind: "trait".to_string(),
                    });
                }
            }
            "impl_item" => {
                if let (Some(trait_node), Some(type_node)) = (
                    node.child_by_field_name("trait"),
                    node.child_by_field_name("type"),
                ) {
                    let trait_name = clean_rust_type(node_text(&trait_node, source));
                    let implementor_name = clean_rust_type(node_text(&type_node, source));
                    let methods = extract_methods_by_field(node, "body", source, &["function_item"]);
                    bindings.push(TraitBinding {
                        trait_name,
                        implementor_name,
                        line: node.start_position().row + 1,
                        methods,
                        language: "rust".to_string(),
                        is_inferred: false,
                    });
                }
            }
            _ => {}
        },
        AstLanguage::TypeScript | AstLanguage::Tsx | AstLanguage::JavaScript => {
            collect_ts_traits(node, source, specs, bindings);
        }
        AstLanguage::Python if k == "class_definition" => {
            collect_py_traits(node, source, specs, bindings);
        }
        AstLanguage::Go => match k {
            "type_spec" => {
                if let (Some(name_node), Some(type_node)) = (
                    node.child_by_field_name("name"),
                    node.child_by_field_name("type"),
                )
                    && type_node.kind() == "interface_type" {
                        let iface_name = node_text(&name_node, source).to_string();
                        let methods = extract_direct_child_methods(type_node, source, &["method_elem"]);
                        specs.push(TraitSpec {
                            name: iface_name,
                            method_signatures: methods,
                            line: node.start_position().row + 1,
                            kind: "interface".to_string(),
                        });
                    }
            }
            "var_declaration" => {
                extract_go_var_declaration_bindings(node, source, bindings);
            }
            _ => {}
        },
        AstLanguage::Java => super::trait_walker_clike::collect_java_traits(node, source, specs, bindings),
        AstLanguage::CSharp => super::trait_walker_clike::collect_csharp_traits(node, source, specs, bindings),
        AstLanguage::Cpp => super::trait_walker_clike::collect_cpp_traits(node, source, specs, bindings),
        _ => {}
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_traits(child, source, lang, specs, bindings);
    }
}

pub(super) fn clean_type_name(raw: &str) -> String {
    let mut s = raw.trim();
    for kw in ["public ", "private ", "protected ", "virtual ", "override "] {
        if let Some(rest) = s.strip_prefix(kw) {
            s = rest.trim();
        }
    }
    let no_gen = s.split('<').next().unwrap_or(s);
    let no_call = no_gen.split('(').next().unwrap_or(no_gen);
    no_call
        .trim()
        .rsplit("::")
        .next()
        .unwrap_or(no_call)
        .rsplit('.')
        .next()
        .unwrap_or(no_call)
        .trim()
        .to_string()
}

fn collect_ts_traits(
    node: Node,
    source: &[u8],
    specs: &mut Vec<TraitSpec>,
    bindings: &mut Vec<TraitBinding>,
) {
    match node.kind() {
        "interface_declaration" => {
            if let Some(name_node) = node.child_by_field_name("name") {
                let name = node_text(&name_node, source).to_string();
                let methods = extract_methods_by_field(node, "body", source, &["method_signature", "property_signature"]);
                let line = node.start_position().row + 1;
                specs.push(TraitSpec {
                    name: name.clone(),
                    method_signatures: methods.clone(),
                    line,
                    kind: "interface".to_string(),
                });
                for parent in extract_ts_heritage_types(node, source) {
                    bindings.push(TraitBinding {
                        trait_name: parent,
                        implementor_name: name.clone(),
                        line,
                        methods: methods.clone(),
                        language: "typescript".to_string(),
                        is_inferred: false,
                    });
                }
            }
        }
        "class_declaration" | "abstract_class_declaration" => {
            if let Some(name_node) = node.child_by_field_name("name") {
                let class_name = node_text(&name_node, source).to_string();
                let methods = extract_methods_by_field(node, "body", source, &["method_definition"]);
                let line = node.start_position().row + 1;
                if node.kind() == "abstract_class_declaration" {
                    specs.push(TraitSpec {
                        name: class_name.clone(),
                        method_signatures: methods.clone(),
                        line,
                        kind: "abstract_class".to_string(),
                    });
                }
                for iface in extract_ts_heritage_types(node, source) {
                    bindings.push(TraitBinding {
                        trait_name: iface,
                        implementor_name: class_name.clone(),
                        line,
                        methods: methods.clone(),
                        language: "typescript".to_string(),
                        is_inferred: false,
                    });
                }
            }
        }
        _ => {}
    }
}

fn collect_py_traits(
    node: Node,
    source: &[u8],
    specs: &mut Vec<TraitSpec>,
    bindings: &mut Vec<TraitBinding>,
) {
    let Some(name_node) = node.child_by_field_name("name") else {
        return;
    };
    let class_name = node_text(&name_node, source).to_string();
    let methods = extract_methods_by_field(node, "body", source, &["function_definition"]);
    let line = node.start_position().row + 1;
    let superclasses = extract_py_superclasses(node, source);
    let is_protocol = superclasses.iter().any(|s| {
        matches!(
            s.as_str(),
            "Protocol" | "typing.Protocol" | "typing_extensions.Protocol"
        )
    });
    let is_abc = superclasses
        .iter()
        .any(|s| matches!(s.as_str(), "ABC" | "ABCMeta" | "abc.ABC" | "abc.ABCMeta"));
    if is_protocol || is_abc {
        specs.push(TraitSpec {
            name: class_name.clone(),
            method_signatures: methods.clone(),
            line,
            kind: if is_protocol { "protocol" } else { "abstract_class" }.to_string(),
        });
    }
    for sc in superclasses {
        bindings.push(TraitBinding {
            trait_name: sc,
            implementor_name: class_name.clone(),
            line,
            methods: methods.clone(),
            language: "python".to_string(),
            is_inferred: false,
        });
    }
}

fn clean_rust_type(raw: &str) -> String {
    raw.split('<').next().unwrap_or(raw).trim().to_string()
}

pub(super) fn extract_methods_by_field(node: Node, field: &str, source: &[u8], kinds: &[&str]) -> Vec<String> {
    node.child_by_field_name(field)
        .map(|b| extract_direct_child_methods(b, source, kinds))
        .unwrap_or_default()
}

fn extract_direct_child_methods(parent: Node, source: &[u8], kinds: &[&str]) -> Vec<String> {
    let mut methods = Vec::new();
    let mut cur = parent.walk();
    for ch in parent.children(&mut cur) {
        if kinds.contains(&ch.kind())
            && let Some(n) = ch.child_by_field_name("name") {
                methods.push(node_text(&n, source).to_string());
            }
    }
    methods
}

fn collect_ts_clause_types(clause: Node, source: &[u8], out: &mut Vec<String>) {
    let mut icur = clause.walk();
    for item in clause.children(&mut icur) {
        match item.kind() {
            "type_identifier" | "identifier" | "nested_type_identifier" | "member_expression" => {
                let cleaned = clean_type_name(node_text(&item, source));
                if !cleaned.is_empty() {
                    out.push(cleaned);
                }
            }
            "generic_type" => {
                let name_node = item.child_by_field_name("name").or_else(|| item.named_child(0));
                if let Some(n) = name_node {
                    let cleaned = clean_type_name(node_text(&n, source));
                    if !cleaned.is_empty() {
                        out.push(cleaned);
                    }
                }
            }
            "expression_with_type_arguments" => collect_ts_clause_types(item, source, out),
            _ => {}
        }
    }
}

fn extract_ts_heritage_types(node: Node, source: &[u8]) -> Vec<String> {
    let mut ifaces = Vec::new();
    let mut cur = node.walk();
    for ch in node.children(&mut cur) {
        match ch.kind() {
            "class_heritage" => {
                let mut hcur = ch.walk();
                for clause in ch.children(&mut hcur) {
                    if matches!(clause.kind(), "implements_clause" | "extends_clause") {
                        collect_ts_clause_types(clause, source, &mut ifaces);
                    }
                }
            }
            "extends_type_clause" => collect_ts_clause_types(ch, source, &mut ifaces),
            _ => {}
        }
    }
    ifaces
}

fn extract_py_superclasses(node: Node, source: &[u8]) -> Vec<String> {
    let mut supers = Vec::new();
    if let Some(args) = node.child_by_field_name("superclasses") {
        let mut cur = args.walk();
        for ch in args.children(&mut cur) {
            let raw = match ch.kind() {
                "identifier" | "attribute" => Some(node_text(&ch, source)),
                "subscript" => ch.child_by_field_name("value").map(|v| node_text(&v, source)),
                "keyword_argument" => {
                    let is_metaclass = ch
                        .child_by_field_name("name")
                        .is_some_and(|n| node_text(&n, source) == "metaclass");
                    is_metaclass
                        .then(|| ch.child_by_field_name("value").map(|v| node_text(&v, source)))
                        .flatten()
                }
                _ => None,
            };
            if let Some(name) = raw.map(str::trim)
                && !name.is_empty()
                && name != "object"
            {
                supers.push(name.to_string());
            }
        }
    }
    supers
}

fn strip_go_generic_and_ns(raw: &str) -> String {
    let trimmed = raw.trim().trim_start_matches('(').trim_start_matches('*').trim_start_matches('&').trim();
    let before_paren = trimmed.split(')').next().unwrap_or(trimmed);
    let before_brace = before_paren.split('{').next().unwrap_or(before_paren);
    let before_bracket = before_brace.split('[').next().unwrap_or(before_brace);
    before_bracket.trim().to_string()
}

fn extract_go_var_spec_binding(spec: Node, source: &[u8]) -> Option<TraitBinding> {
    let name_node = spec.child_by_field_name("name")?;
    if node_text(&name_node, source).trim() != "_" {
        return None;
    }
    let type_node = spec.child_by_field_name("type")?;
    let val_node = spec.child_by_field_name("value")?;
    let iface_name = strip_go_generic_and_ns(node_text(&type_node, source));
    let val_text = node_text(&val_node, source);
    let first_val = val_text.split(',').next().unwrap_or(val_text);
    let struct_name = strip_go_generic_and_ns(first_val);
    if iface_name.is_empty() || struct_name.is_empty() {
        return None;
    }
    Some(TraitBinding {
        trait_name: iface_name,
        implementor_name: struct_name,
        line: spec.start_position().row + 1,
        methods: Vec::new(),
        language: "go".to_string(),
        is_inferred: false,
    })
}

fn extract_go_var_declaration_bindings(node: Node, source: &[u8], bindings: &mut Vec<TraitBinding>) {
    let mut found_spec = false;
    let mut cur = node.walk();
    for ch in node.children(&mut cur) {
        if ch.kind() == "var_spec" {
            found_spec = true;
            if let Some(binding) = extract_go_var_spec_binding(ch, source) {
                bindings.push(binding);
            }
        } else if ch.kind() == "var_spec_list" {
            let mut lcur = ch.walk();
            for spec in ch.children(&mut lcur) {
                if spec.kind() == "var_spec" {
                    found_spec = true;
                    if let Some(binding) = extract_go_var_spec_binding(spec, source) {
                        bindings.push(binding);
                    }
                }
            }
        }
    }
    if !found_spec && let Some(binding) = extract_go_type_assertion_binding(node, source) {
        bindings.push(binding);
    }
}

fn extract_go_type_assertion_binding(node: Node, source: &[u8]) -> Option<TraitBinding> {
    let text = node_text(&node, source);
    let after_var = text.trim_start().strip_prefix("var")?.trim_start();
    let after_blank = after_var.strip_prefix('_')?.trim_start();
    let (lhs, rhs) = after_blank.split_once('=')?;
    let iface_name = strip_go_generic_and_ns(lhs.split_whitespace().next()?);
    let struct_name = strip_go_generic_and_ns(rhs.trim().trim_end_matches(';'));
    if iface_name.is_empty() || struct_name.is_empty() {
        return None;
    }
    Some(TraitBinding {
        trait_name: iface_name,
        implementor_name: struct_name,
        line: node.start_position().row + 1,
        methods: Vec::new(),
        language: "go".to_string(),
        is_inferred: false,
    })
}
