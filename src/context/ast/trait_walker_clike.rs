//! Tree-sitter trait, interface, and inheritance walkers for C-like Tier-1 languages (Java, C#, C++).

use tree_sitter::Node;

use super::trait_def::{TraitBinding, TraitSpec};
use super::trait_walker::{clean_type_name, extract_methods_by_field, node_text};

fn collect_java_type_list(node: Node, source: &[u8], out: &mut Vec<String>) {
    let mut cur = node.walk();
    for ch in node.children(&mut cur) {
        match ch.kind() {
            "type_identifier" | "scoped_type_identifier" | "generic_type" => {
                let name = clean_type_name(node_text(&ch, source));
                if !name.is_empty() {
                    out.push(name);
                }
            }
            "type_list" => collect_java_type_list(ch, source, out),
            _ => {}
        }
    }
}

pub(super) fn collect_java_traits(
    node: Node,
    source: &[u8],
    specs: &mut Vec<TraitSpec>,
    bindings: &mut Vec<TraitBinding>,
) {
    let k = node.kind();
    if !matches!(k, "interface_declaration" | "class_declaration" | "record_declaration") {
        return;
    }
    let Some(name_node) = node.child_by_field_name("name") else {
        return;
    };
    let name = node_text(&name_node, source).to_string();
    let methods = extract_methods_by_field(node, "body", source, &["method_declaration"]);
    let line = node.start_position().row + 1;
    let mut parents = Vec::new();
    let mut is_abstract = false;
    let mut cur = node.walk();
    for ch in node.children(&mut cur) {
        match ch.kind() {
            "modifiers" => {
                let mut mcur = ch.walk();
                if ch.children(&mut mcur).any(|m| {
                    m.kind() == "abstract" || node_text(&m, source).trim() == "abstract"
                }) {
                    is_abstract = true;
                }
            }
            "superclass" | "super_interfaces" | "extends_interfaces" => {
                collect_java_type_list(ch, source, &mut parents);
            }
            _ => {}
        }
    }
    if k == "interface_declaration" || is_abstract {
        specs.push(TraitSpec {
            name: name.clone(),
            method_signatures: methods.clone(),
            line,
            kind: if k == "interface_declaration" {
                "interface"
            } else {
                "abstract_class"
            }
            .to_string(),
        });
    }
    for parent in parents {
        bindings.push(TraitBinding {
            trait_name: parent,
            implementor_name: name.clone(),
            line,
            methods: methods.clone(),
            language: "java".to_string(),
            is_inferred: false,
        });
    }
}

fn collect_csharp_base_types(node: Node, source: &[u8], out: &mut Vec<String>) {
    match node.kind() {
        "identifier" => {
            let name = node_text(&node, source).trim();
            if !name.is_empty() {
                out.push(name.to_string());
            }
        }
        "generic_name" => {
            if let Some(first_id) = node.child_by_field_name("name").or_else(|| {
                let mut cur = node.walk();
                node.children(&mut cur).find(|c| c.kind() == "identifier")
            }) {
                let name = node_text(&first_id, source).trim();
                if !name.is_empty() {
                    out.push(name.to_string());
                }
            }
        }
        "qualified_name" | "alias_qualified_name" => {
            if let Some(right) = node.child_by_field_name("name") {
                collect_csharp_base_types(right, source, out);
            } else {
                let cleaned = clean_type_name(node_text(&node, source));
                if !cleaned.is_empty() {
                    out.push(cleaned);
                }
            }
        }
        // Skip generic type args and C# 12 primary constructor base arguments.
        "type_argument_list" | "argument_list" => {}
        _ => {
            let mut cur = node.walk();
            for ch in node.children(&mut cur) {
                collect_csharp_base_types(ch, source, out);
            }
        }
    }
}

pub(super) fn collect_csharp_traits(
    node: Node,
    source: &[u8],
    specs: &mut Vec<TraitSpec>,
    bindings: &mut Vec<TraitBinding>,
) {
    let k = node.kind();
    if !matches!(
        k,
        "interface_declaration" | "class_declaration" | "struct_declaration" | "record_declaration"
    ) {
        return;
    }
    let Some(name_node) = node.child_by_field_name("name") else {
        return;
    };
    let name = node_text(&name_node, source).to_string();
    let methods = extract_methods_by_field(node, "body", source, &["method_declaration"]);
    let line = node.start_position().row + 1;
    let mut parents = Vec::new();
    let mut is_abstract = false;
    let mut cur = node.walk();
    for ch in node.children(&mut cur) {
        match ch.kind() {
            "modifier" if node_text(&ch, source).trim() == "abstract" => is_abstract = true,
            "base_list" => collect_csharp_base_types(ch, source, &mut parents),
            _ => {}
        }
    }
    if k == "interface_declaration" || is_abstract {
        specs.push(TraitSpec {
            name: name.clone(),
            method_signatures: methods.clone(),
            line,
            kind: if k == "interface_declaration" {
                "interface"
            } else {
                "abstract_class"
            }
            .to_string(),
        });
    }
    for parent in parents {
        bindings.push(TraitBinding {
            trait_name: parent,
            implementor_name: name.clone(),
            line,
            methods: methods.clone(),
            language: "csharp".to_string(),
            is_inferred: false,
        });
    }
}

fn collect_cpp_base_types(node: Node, source: &[u8], out: &mut Vec<String>) {
    let mut cur = node.walk();
    for ch in node.children(&mut cur) {
        match ch.kind() {
            "type_identifier" => {
                let name = node_text(&ch, source).trim();
                if !name.is_empty() {
                    out.push(name.to_string());
                }
            }
            "template_type" | "qualified_identifier" => {
                if let Some(name_node) = ch.child_by_field_name("name") {
                    let cleaned = clean_type_name(node_text(&name_node, source));
                    if !cleaned.is_empty() {
                        out.push(cleaned);
                    }
                }
            }
            "template_argument_list" | "access_specifier" => {}
            _ => {}
        }
    }
}

fn is_cpp_pure_virtual_member(member: Node, source: &[u8]) -> bool {
    if member.kind() != "field_declaration" {
        return false;
    }
    let has_fn = member
        .child_by_field_name("declarator")
        .is_some_and(super::walker_clike::contains_function_declarator);
    if !has_fn {
        return false;
    }
    let txt = node_text(&member, source);
    if !txt.contains("virtual") {
        return false;
    }
    txt.split('=')
        .next_back()
        .is_some_and(|rhs| rhs.trim().trim_end_matches(';').trim() == "0")
}

pub(super) fn collect_cpp_traits(
    node: Node,
    source: &[u8],
    specs: &mut Vec<TraitSpec>,
    bindings: &mut Vec<TraitBinding>,
) {
    let k = node.kind();
    if k != "class_specifier" && k != "struct_specifier" {
        return;
    }
    let Some(name_node) = node.child_by_field_name("name") else {
        return;
    };
    let name = clean_type_name(node_text(&name_node, source));
    let line = node.start_position().row + 1;
    let mut parents = Vec::new();
    let mut cur = node.walk();
    for ch in node.children(&mut cur) {
        if ch.kind() == "base_class_clause" {
            collect_cpp_base_types(ch, source, &mut parents);
        }
    }
    let mut methods = Vec::new();
    let mut has_pure_virtual = false;
    if let Some(body) = node.child_by_field_name("body") {
        let mut bcur = body.walk();
        for m in body.children(&mut bcur) {
            if is_cpp_pure_virtual_member(m, source) {
                has_pure_virtual = true;
            }
            let is_method = m.kind() == "function_definition"
                || (m.kind() == "field_declaration"
                    && m.child_by_field_name("declarator")
                        .is_some_and(super::walker_clike::contains_function_declarator));
            if is_method
                && let Some(decl) = m.child_by_field_name("declarator")
                && let Some(mname) = super::walker_clike::extract_c_declarator_name(decl, source)
            {
                methods.push(mname.to_string());
            }
        }
    }
    if has_pure_virtual {
        specs.push(TraitSpec {
            name: name.clone(),
            method_signatures: methods.clone(),
            line,
            kind: "abstract_class".to_string(),
        });
    }
    for parent in parents {
        bindings.push(TraitBinding {
            trait_name: parent,
            implementor_name: name.clone(),
            line,
            methods: methods.clone(),
            language: "cpp".to_string(),
            is_inferred: false,
        });
    }
}
