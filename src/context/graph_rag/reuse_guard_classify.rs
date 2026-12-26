//! Pure symbol/identifier tokenization and OOP abstraction classification helpers for `reuse_guard`.

use std::collections::HashSet;

const STOP_TOKENS: &[&str] = &[
    "mod", "lib", "index", "main", "init", "app", "src", "new", "impl", "default",
    "base", "abstract", "common", "shared", "utils", "util", "helpers", "helper",
    "types", "type", "test", "tests", "spec",
];

const ROLE_TOKENS: &[&str] = &[
    "service", "handler", "controller", "repository", "repo", "gateway", "provider",
    "adapter", "client", "worker", "processor", "validator", "parser", "formatter",
    "builder", "factory", "manager", "store", "cache", "strategy",
];

const SIG_ABSTRACTION_MARKERS: &[&str] = &[
    "abstract class", "abstract ", "open class", "sealed class", "protocol ", "abcmeta",
];

const NAME_ABSTRACTION_SUFFIXES: &[&str] = &[
    "Base", "Interface", "Trait", "Protocol", "Mixin", "Contract", "Abstract",
];

/// Splits `snake_case`, `kebab-case`, `camelCase`, `PascalCase`, and acronyms into lowercase tokens.
pub fn split_identifier_tokens(raw: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = raw.chars().collect();
    let mut cur = String::new();
    for i in 0..chars.len() {
        let ch = chars[i];
        if !ch.is_alphanumeric() {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur).to_ascii_lowercase());
            }
            continue;
        }
        let prev_lower = i > 0 && chars[i - 1].is_ascii_lowercase();
        let prev_upper = i > 0 && chars[i - 1].is_ascii_uppercase();
        let next_lower = i + 1 < chars.len() && chars[i + 1].is_ascii_lowercase();
        if !cur.is_empty() && ch.is_ascii_uppercase() && (prev_lower || (prev_upper && next_lower)) {
            tokens.push(std::mem::take(&mut cur).to_ascii_lowercase());
        }
        cur.push(ch);
    }
    if !cur.is_empty() {
        tokens.push(cur.to_ascii_lowercase());
    }
    tokens
}

pub(super) fn normalize_stem(stem: &str) -> String {
    stem.to_ascii_lowercase().replace('-', "_")
}

fn is_interface_i_prefix(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() >= 4
        && bytes[0] == b'I'
        && bytes[1].is_ascii_uppercase()
        && bytes[2].is_ascii_lowercase()
}

fn looks_like_abstraction_name(name: &str) -> bool {
    if let Some(rest) = name.strip_prefix("Base").or_else(|| name.strip_prefix("Abstract"))
        && rest.chars().next().is_some_and(|c| c.is_ascii_uppercase())
    {
        return true;
    }
    if NAME_ABSTRACTION_SUFFIXES
        .iter()
        .any(|sfx| name.len() > sfx.len() && name.ends_with(sfx))
    {
        return true;
    }
    is_interface_i_prefix(name)
}

pub(super) fn looks_like_abstraction_stem(stem: &str) -> bool {
    let low = normalize_stem(stem);
    low.starts_with("base_")
        || low.starts_with("abstract_")
        || low.ends_with("_base")
        || low.ends_with("_interface")
        || low.ends_with("_trait")
        || low.ends_with("_protocol")
        || looks_like_abstraction_name(stem)
}

fn has_python_abstraction_base(sig_low: &str) -> bool {
    let trimmed = sig_low.trim_start();
    if !trimmed.starts_with("class ") {
        return false;
    }
    let Some(open) = trimmed.find('(') else {
        return false;
    };
    let rest = &trimmed[open + 1..];
    let bases = rest.split(')').next().unwrap_or("");
    bases.split(',').any(|entry| {
        let base = entry.split('=').next_back().unwrap_or(entry);
        let head = base.split('[').next().unwrap_or(base).trim();
        matches!(
            head,
            "abc"
                | "abc.abc"
                | "abcmeta"
                | "abc.abcmeta"
                | "protocol"
                | "typing.protocol"
                | "typing_extensions.protocol"
        )
    })
}

fn go_type_rhs_token(sig_low: &str) -> Option<&str> {
    let header = sig_low.lines().next().map(str::trim)?;
    if header.starts_with("typedef ") {
        return None;
    }
    let rest = header.strip_prefix("type ").unwrap_or(header).trim_start();
    let after_name = rest
        .trim_start_matches(|c: char| c.is_alphanumeric() || c == '_')
        .trim_start();
    let after_type_params = if let Some(inner) = after_name.strip_prefix('[') {
        let mut depth = 1usize;
        let mut end = None;
        for (i, ch) in inner.char_indices() {
            match ch {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(i + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        end.map_or(after_name, |i| inner[i..].trim_start())
    } else {
        after_name
    };
    let after_eq = after_type_params
        .strip_prefix('=')
        .map(str::trim_start)
        .unwrap_or(after_type_params);
    after_eq
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .next()
}

pub(super) fn is_go_interface_sig(sig_low: &str) -> bool {
    go_type_rhs_token(sig_low) == Some("interface")
}

pub(super) fn is_go_struct_sig(sig_low: &str) -> bool {
    go_type_rhs_token(sig_low) == Some("struct")
}

pub(super) fn is_concrete_type_sym(kind: &str, signature: &str) -> bool {
    matches!(kind, "class" | "struct" | "record")
        || (kind == "type" && is_go_struct_sig(&signature.to_ascii_lowercase()))
}

/// Classifies whether a symbol represents a base class, abstract class, interface, trait, or protocol.
pub fn is_abstraction_symbol(
    name: &str,
    kind: &str,
    signature: Option<&str>,
    implementor_count: usize,
) -> bool {
    if matches!(kind, "trait" | "interface" | "protocol") {
        return true;
    }
    if !matches!(kind, "class" | "struct" | "record" | "type" | "type_alias") {
        return false;
    }
    if implementor_count >= 1 {
        return true;
    }
    let sig_low = signature.unwrap_or("").to_ascii_lowercase();
    if kind == "type" && is_go_interface_sig(&sig_low) {
        return true;
    }
    if SIG_ABSTRACTION_MARKERS.iter().any(|m| sig_low.contains(m))
        || has_python_abstraction_base(&sig_low)
    {
        return true;
    }
    looks_like_abstraction_name(name)
}

pub(super) fn domain_and_role(tokens: &[String]) -> (HashSet<String>, Option<String>) {
    let role = tokens
        .iter()
        .rev()
        .find(|t| ROLE_TOKENS.contains(&t.as_str()))
        .cloned();
    let domain = tokens
        .iter()
        .filter(|t| {
            t.len() >= 2
                && !STOP_TOKENS.contains(&t.as_str())
                && role.as_deref() != Some(t.as_str())
        })
        .cloned()
        .collect();
    (domain, role)
}
