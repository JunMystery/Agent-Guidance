//! Declarative OOP inheritance, interface, mixin, and protocol extraction for Tier-2 languages.

use regex::Regex;
use std::sync::LazyLock;

use super::trait_def::{TraitBinding, TraitSpec};
use super::types::AstLanguage;

static KT_HERITAGE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^[ \t]*(?:(?:public|private|protected|internal|abstract|sealed|open|data|final|enum|inner|fun)[ \t]+)*(class|interface|object)[ \t]+([A-Za-z_]\w*)(?:\s*<[^>{};]*>)?(?:\s*\((?:[^();]|\([^();]*\))*\))?\s*:\s*([^\{\n;]+)"#).unwrap()
});
static KT_SPEC_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^\s*(?:(?:public|private|protected|internal|final|inner)\s+)*(abstract\s+class|sealed\s+(?:class|interface)|fun\s+interface|open\s+class|interface)\s+([A-Za-z_]\w*)"#).unwrap()
});
static DART_HERITAGE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^[ \t]*(?:(?:abstract|base|interface|final|sealed|mixin)[ \t]+)*(class|mixin)[ \t]+([A-Za-z_]\w*)(?:\s*<[^>{};]*>)?\s+((?:extends|with|implements|on)\b[^\{\n;]+)"#).unwrap()
});
static DART_SPEC_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^\s*(?:(?:base|final|sealed)\s+)*(abstract\s+(?:(?:base|final|interface|mixin)\s+)*class|sealed\s+class|interface\s+class|mixin(?:\s+class)?)\s+([A-Za-z_]\w*)"#).unwrap()
});
static DART_CLAUSE_SEP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\s+(?:extends|with|implements|on)\s+"#).unwrap()
});
static DART_CLAUSE_HEAD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^(?:extends|with|implements|on)\s+"#).unwrap()
});
static PHP_HERITAGE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^\s*(?:(?:abstract|final|readonly)\s+)*(class|interface|trait)\s+([A-Za-z_]\w*)(?:\s+extends\s+([A-Za-z0-9_\\,\s]+?))?(?:\s+implements\s+([A-Za-z0-9_\\,\s]+?))?(?:\s*(?:/\*[^*]*\*+(?:[^/*][^*]*\*+)*/\s*)*\{|\s*(?://.*|/\*.*)?$)"#).unwrap()
});
static PHP_CLASS_OPEN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s*(?:(?:abstract|final|readonly)\s+)*(class|trait)\s+([A-Za-z_]\w*)\b"#).unwrap()
});
static PHP_TRAIT_USE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s*use\s+([A-Za-z0-9_\\,\s]+?)(?:\s*\{|\s*;)"#).unwrap()
});
static SWIFT_HERITAGE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^\s*(?:(?:public|internal|private|fileprivate|open|final|indirect)\s+)*(class|struct|enum|actor|protocol|extension)\s+([A-Za-z_]\w*(?:\.[A-Za-z_]\w*)*)(?:\s*<[^>{}\n]*>)?\s*:\s*([^\{\n;]+)"#).unwrap()
});
static SWIFT_SPEC_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^\s*(?:(?:public|internal|private|fileprivate|open)\s+)*protocol\s+([A-Za-z_]\w*)"#).unwrap()
});
static RUBY_HERITAGE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^\s*class\s+([A-Za-z_]\w*(?:::[A-Za-z_]\w*)*)\s*<\s*([A-Za-z_]\w*(?:::[A-Za-z_]\w*)*)"#).unwrap()
});
static RUBY_OWNER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s*(?:class|module)\s+([A-Za-z_]\w*(?:::[A-Za-z_]\w*)*)"#).unwrap()
});
static RUBY_MIXIN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s*(?:include|extend|prepend)\s+([A-Za-z_][A-Za-z0-9_:,\s]+)"#).unwrap()
});
static RUBY_BLOCK_HEAD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s*(?:def|if|unless|while|until|for|case|begin)\b|\bdo(?:\s*\|[^|]*\|)?\s*(?:#.*)?$"#).unwrap()
});

pub(crate) const NOISE_SUPERTYPES: &[&str] = &[
    "Any", "Object", "Error", "Exception", "Equatable", "Hashable", "Codable",
    "Decodable", "Encodable", "Sendable", "Comparable", "Serializable",
    "Cloneable", "IDisposable", "StandardError", "BasicObject", "RuntimeError",
];

fn strip_inline_comment(raw: &str) -> &str {
    let before_line = raw.split("//").next().unwrap_or(raw);
    before_line.split("/*").next().unwrap_or(before_line).trim()
}

fn line_at(content: &str, byte_idx: usize) -> usize {
    content[..byte_idx].bytes().filter(|&b| b == b'\n').count() + 1
}

fn leaf_type(raw: &str) -> String {
    let before_by = raw.split(" by ").next().unwrap_or(raw);
    let before_generic = before_by.split('<').next().unwrap_or(before_by);
    let before_call = before_generic.split('(').next().unwrap_or(before_generic);
    let trimmed = before_call.trim().trim_end_matches(['?', ',', '{', ';']);
    let leaf = trimmed
        .rsplit("::")
        .next()
        .unwrap_or(trimmed)
        .rsplit('\\')
        .next()
        .unwrap_or(trimmed)
        .rsplit('.')
        .next()
        .unwrap_or(trimmed);
    leaf.trim().to_string()
}

fn is_valid_parent(name: &str) -> bool {
    !name.is_empty()
        && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !NOISE_SUPERTYPES.contains(&name)
}

fn split_top_level_commas(list: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut angle = 0usize;
    let mut paren = 0usize;
    for (idx, ch) in list.char_indices() {
        match ch {
            '<' => angle += 1,
            '>' => angle = angle.saturating_sub(1),
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            ',' if angle == 0 && paren == 0 => {
                parts.push(list[start..idx].trim());
                start = idx + 1;
            }
            _ => {}
        }
    }
    let tail = list[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts
}

fn push_binding(
    bindings: &mut Vec<TraitBinding>,
    trait_name: String,
    implementor_name: &str,
    line: usize,
    lang: &str,
) {
    if is_valid_parent(&trait_name) && trait_name != implementor_name {
        bindings.push(TraitBinding {
            trait_name,
            implementor_name: implementor_name.to_string(),
            line,
            methods: Vec::new(),
            language: lang.to_string(),
            is_inferred: false,
        });
    }
}

fn collect_multiline_heritage_clause(content: &str, first: &str, after_byte: usize, dart_mode: bool) -> String {
    let mut joined = strip_inline_comment(first).to_string();
    let rest = content.get(after_byte..).unwrap_or("");
    for line in rest.lines().skip(1) {
        let stripped = strip_inline_comment(line);
        if stripped.is_empty() || stripped.starts_with('{') || stripped.starts_with(';') {
            break;
        }
        let prev_ends_comma = joined.trim_end().ends_with(',');
        let is_dart_cont = dart_mode && DART_CLAUSE_HEAD_RE.is_match(stripped);
        let is_comma_cont = prev_ends_comma || stripped.starts_with(',');
        if !is_dart_cont && !is_comma_cont {
            break;
        }
        let seg = stripped.split(['{', ';']).next().unwrap_or(stripped).trim();
        if !seg.is_empty() {
            joined.push(' ');
            joined.push_str(seg);
        }
        if stripped.contains('{') || stripped.contains(';') {
            break;
        }
    }
    joined
}

fn extract_kotlin(content: &str, specs: &mut Vec<TraitSpec>, bindings: &mut Vec<TraitBinding>) {
    for cap in KT_SPEC_RE.captures_iter(content) {
        let kw = cap.get(1).map_or("", |m| m.as_str());
        if let Some(name_m) = cap.get(2) {
            let kind = if kw.contains("interface") { "interface" } else { "abstract_class" };
            specs.push(TraitSpec {
                name: name_m.as_str().to_string(),
                method_signatures: Vec::new(),
                line: line_at(content, name_m.start()),
                kind: kind.to_string(),
            });
        }
    }
    for cap in KT_HERITAGE_RE.captures_iter(content) {
        let (Some(name_m), Some(parents_m)) = (cap.get(2), cap.get(3)) else {
            continue;
        };
        let impl_name = name_m.as_str();
        let line = line_at(content, name_m.start());
        let raw_clause = collect_multiline_heritage_clause(content, parents_m.as_str(), parents_m.start(), false);
        let clause = raw_clause.split(" where ").next().unwrap_or(&raw_clause);
        for parent in split_top_level_commas(clause) {
            push_binding(bindings, leaf_type(parent), impl_name, line, "kotlin");
        }
    }
}

fn extract_dart(content: &str, specs: &mut Vec<TraitSpec>, bindings: &mut Vec<TraitBinding>) {
    for cap in DART_SPEC_RE.captures_iter(content) {
        let kw = cap.get(1).map_or("", |m| m.as_str());
        if let Some(name_m) = cap.get(2) {
            let kind = if kw.contains("interface") {
                "interface"
            } else if kw.contains("abstract") {
                "abstract_class"
            } else if kw.contains("mixin") {
                "trait"
            } else {
                "abstract_class"
            };
            specs.push(TraitSpec {
                name: name_m.as_str().to_string(),
                method_signatures: Vec::new(),
                line: line_at(content, name_m.start()),
                kind: kind.to_string(),
            });
        }
    }
    for cap in DART_HERITAGE_RE.captures_iter(content) {
        let (Some(name_m), Some(clause_m)) = (cap.get(2), cap.get(3)) else {
            continue;
        };
        let impl_name = name_m.as_str();
        let line = line_at(content, name_m.start());
        let clause = collect_multiline_heritage_clause(content, clause_m.as_str(), clause_m.start(), true);
        let without_head = DART_CLAUSE_HEAD_RE.replace(&clause, "");
        let normalized = DART_CLAUSE_SEP_RE.replace_all(&without_head, ",");
        for parent in split_top_level_commas(&normalized) {
            push_binding(bindings, leaf_type(parent), impl_name, line, "dart");
        }
    }
}

fn count_brace_delta_outside_literals(line: &str, in_block_comment: &mut bool) -> isize {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut delta = 0isize;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        if *in_block_comment {
            if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                *in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if let Some(q) = quote {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            break;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            *in_block_comment = true;
            i += 2;
            continue;
        }
        match bytes[i] {
            b'\'' | b'"' => quote = Some(bytes[i]),
            b'{' => delta += 1,
            b'}' => delta -= 1,
            _ => {}
        }
        i += 1;
    }
    delta
}

fn extract_php_trait_uses(content: &str, bindings: &mut Vec<TraitBinding>) {
    let mut depth = 0isize;
    let mut in_block_comment = false;
    let mut pending_owner: Option<String> = None;
    let mut owner_stack: Vec<(String, isize)> = Vec::new();
    for (idx, line) in content.lines().enumerate() {
        if let Some(cap) = PHP_CLASS_OPEN_RE.captures(line)
            && let Some(name_m) = cap.get(2)
        {
            pending_owner = Some(name_m.as_str().to_string());
        }
        let delta = count_brace_delta_outside_literals(line, &mut in_block_comment);
        if let Some((owner, target_depth)) = owner_stack.last()
            && depth == *target_depth
            && !line.contains('(')
            && !line.contains('$')
            && let Some(cap) = PHP_TRAIT_USE_RE.captures(line)
            && let Some(list_m) = cap.get(1)
        {
            for raw in list_m.as_str().split(',') {
                let no_alias = raw.split(" as ").next().unwrap_or(raw);
                push_binding(bindings, leaf_type(no_alias), owner, idx + 1, "php");
            }
        }
        let prev_depth = depth;
        depth = (depth + delta).max(0);
        if delta > 0 && let Some(owner) = pending_owner.take() {
            owner_stack.push((owner, prev_depth + 1));
        }
        while let Some((_, target_depth)) = owner_stack.last() {
            if depth < *target_depth {
                owner_stack.pop();
            } else {
                break;
            }
        }
    }
}

fn extract_php(content: &str, specs: &mut Vec<TraitSpec>, bindings: &mut Vec<TraitBinding>) {
    for cap in PHP_HERITAGE_RE.captures_iter(content) {
        let (Some(full_m), Some(kind_m), Some(name_m)) = (cap.get(0), cap.get(1), cap.get(2)) else {
            continue;
        };
        let full = full_m.as_str();
        let kind_kw = kind_m.as_str();
        let name = name_m.as_str();
        let line = line_at(content, name_m.start());
        let mods = &full[..kind_m.start().saturating_sub(full_m.start())];
        let is_abstract = mods.split_whitespace().any(|w| w == "abstract");
        if kind_kw == "interface" || kind_kw == "trait" || is_abstract {
            let kind = if kind_kw == "class" { "abstract_class" } else { kind_kw };
            specs.push(TraitSpec {
                name: name.to_string(),
                method_signatures: Vec::new(),
                line,
                kind: kind.to_string(),
            });
        }
        for group in [cap.get(3), cap.get(4)].into_iter().flatten() {
            for parent in group.as_str().split(',') {
                push_binding(bindings, leaf_type(parent), name, line, "php");
            }
        }
    }
    extract_php_trait_uses(content, bindings);
}

fn extract_swift(content: &str, specs: &mut Vec<TraitSpec>, bindings: &mut Vec<TraitBinding>) {
    for cap in SWIFT_SPEC_RE.captures_iter(content) {
        if let Some(name_m) = cap.get(1) {
            specs.push(TraitSpec {
                name: name_m.as_str().to_string(),
                method_signatures: Vec::new(),
                line: line_at(content, name_m.start()),
                kind: "protocol".to_string(),
            });
        }
    }
    for cap in SWIFT_HERITAGE_RE.captures_iter(content) {
        let (Some(name_m), Some(parents_m)) = (cap.get(2), cap.get(3)) else {
            continue;
        };
        let impl_name = name_m
            .as_str()
            .rsplit('.')
            .next()
            .unwrap_or(name_m.as_str());
        let line = line_at(content, name_m.start());
        let raw_clause = strip_inline_comment(parents_m.as_str());
        let clause = raw_clause.split(" where ").next().unwrap_or(raw_clause);
        for parent in split_top_level_commas(clause) {
            push_binding(bindings, leaf_type(parent), impl_name, line, "swift");
        }
    }
}

fn extract_ruby_mixins(content: &str, bindings: &mut Vec<TraitBinding>) {
    let mut stack: Vec<Option<String>> = Vec::new();
    for (idx, raw_line) in content.lines().enumerate() {
        let code = raw_line.split('#').next().unwrap_or(raw_line);
        let trimmed = code.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed == "end" || trimmed.starts_with("end ") {
            stack.pop();
            continue;
        }
        if let Some(cap) = RUBY_OWNER_RE.captures(code)
            && let Some(name_m) = cap.get(1)
        {
            stack.push(Some(leaf_type(name_m.as_str())));
            continue;
        }
        if let Some(Some(owner)) = stack.last()
            && let Some(cap) = RUBY_MIXIN_RE.captures(code)
            && let Some(list_m) = cap.get(1)
        {
            for part in list_m.as_str().split(',') {
                push_binding(bindings, leaf_type(part), owner, idx + 1, "ruby");
            }
            continue;
        }
        if RUBY_BLOCK_HEAD_RE.is_match(code) {
            stack.push(None);
        }
    }
}

fn extract_ruby(content: &str, bindings: &mut Vec<TraitBinding>) {
    for cap in RUBY_HERITAGE_RE.captures_iter(content) {
        let (Some(child_m), Some(parent_m)) = (cap.get(1), cap.get(2)) else {
            continue;
        };
        let child = leaf_type(child_m.as_str());
        let parent = leaf_type(parent_m.as_str());
        let line = line_at(content, child_m.start());
        push_binding(bindings, parent, &child, line, "ruby");
    }
    extract_ruby_mixins(content, bindings);
}

/// Extracts inheritance, interface, mixin, and protocol bindings for Tier-2 OOP languages.
pub fn extract_polyglot_trait_bindings(
    content: &str,
    lang: AstLanguage,
) -> (Vec<TraitSpec>, Vec<TraitBinding>) {
    let mut specs = Vec::new();
    let mut bindings = Vec::new();
    match lang {
        AstLanguage::Kotlin => extract_kotlin(content, &mut specs, &mut bindings),
        AstLanguage::Dart => extract_dart(content, &mut specs, &mut bindings),
        AstLanguage::Php => extract_php(content, &mut specs, &mut bindings),
        AstLanguage::Swift => extract_swift(content, &mut specs, &mut bindings),
        AstLanguage::Ruby => extract_ruby(content, &mut bindings),
        _ => {}
    }
    (specs, bindings)
}
