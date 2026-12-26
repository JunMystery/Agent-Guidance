// Modular Polyglot Import Path & Symbol Resolver
use std::collections::HashMap;
use std::path::Path;

/// Extracts the target import file or module path from an import/include line.
pub fn extract_import_path(line: &str) -> Option<String> {
    if let Some(idx) = line.find("@import ") {
        let rest = line[idx + 8..].trim();
        let part = rest.split_whitespace().next().unwrap_or("").trim_matches(|c| c == '\'' || c == '"' || c == ';');
        if !part.is_empty() {
            return Some(part.to_string());
        }
    }
    if let Some(idx) = line.find("@use ") {
        let rest = line[idx + 5..].trim();
        let part = rest.split_whitespace().next().unwrap_or("").trim_matches(|c| c == '\'' || c == '"' || c == ';');
        if !part.is_empty() {
            return Some(part.to_string());
        }
    }
    if let Some(idx) = line.find("from ") {
        let rest = line[idx + 5..].trim();
        let part = rest.split_whitespace().next().unwrap_or("").trim_matches(|c| c == '\'' || c == '"' || c == ';');
        if !part.is_empty() {
            if !part.starts_with('.') && !part.contains('/') && part.contains('.') {
                return Some(part.replace('.', "/"));
            }
            return Some(part.to_string());
        }
    }
    if let Some(idx) = line.find("#include") {
        let part = &line[idx + 8..].trim();
        return Some(part.trim_matches(|c| c == '<' || c == '>' || c == '"').to_string());
    }
    if let Some(idx) = line.find("import ") {
        let rest = line[idx + 7..].trim();
        // Quoted import: import "./styles.css" or import "fmt"
        if rest.starts_with('"') || rest.starts_with('\'') {
            return Some(rest.trim_matches(|c| c == '\'' || c == '"' || c == ';').to_string());
        }
        // Dotted package: import com.example.app.Service
        let token = rest.split_whitespace().next().unwrap_or("").trim_end_matches(';');
        if token.contains('.') && !token.contains('{') && !token.contains('*') {
            return Some(token.replace('.', "/"));
        }
    }
    if let Some(idx) = line.find("use ") {
        let rest = line[idx + 4..].trim();
        if let Some(crate_path) = rest.strip_prefix("crate::") {
            let token = crate_path.split("::").take(2).collect::<Vec<_>>().join("/");
            let token = token.split('{').next().unwrap_or("").trim_matches(|c| c == ';' || c == ' ');
            if !token.is_empty() {
                return Some(format!("src/{}", token));
            }
        }
    }
    None
}

/// Extracts symbol identifiers imported in an import line.
pub fn extract_imported_symbol_names(line: &str) -> Vec<String> {
    line.split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|s| !s.is_empty() && *s != "use" && *s != "import" && *s != "from" && *s != "crate" && *s != "super")
        .map(|s| s.to_string())
        .collect()
}

fn normalize_relative_path(path: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    for comp in path.components() {
        match comp {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                parts.pop();
            }
            std::path::Component::Normal(seg) => {
                parts.push(seg.to_string_lossy().into_owned());
            }
            _ => {}
        }
    }
    parts.join("/")
}

/// Resolves an import path into an exact tracked relative project file path.
pub fn resolve_relative_import_path(
    from_file: &str,
    import_path: &str,
    file_modules: &HashMap<String, String>,
) -> Option<String> {
    let clean = import_path.trim_matches(|c| c == '\'' || c == '"' || c == ';' || c == '<' || c == '>');
    let clean = clean.strip_prefix("./").unwrap_or(clean);
    let clean = if clean.starts_with('.') && !clean.starts_with("..") {
        clean.strip_prefix('.').unwrap_or(clean)
    } else {
        clean
    };
    let clean_slash = clean.replace('\\', "/");
    let parent = Path::new(from_file).parent().unwrap_or(Path::new(""));
    let target = parent.join(&clean_slash);
    let normalized = normalize_relative_path(&target);

    let mut candidates = vec![
        normalized.clone(),
        format!("{}.ts", normalized),
        format!("{}.tsx", normalized),
        format!("{}.js", normalized),
        format!("{}.jsx", normalized),
        format!("{}.rs", normalized),
        format!("{}.py", normalized),
        format!("{}.kt", normalized),
        format!("{}.java", normalized),
        format!("{}.go", normalized),
        format!("{}.c", normalized),
        format!("{}.cpp", normalized),
        format!("{}.h", normalized),
        format!("{}.hpp", normalized),
        format!("{}.cs", normalized),
        format!("{}.vue", normalized),
        format!("{}.svelte", normalized),
        format!("{}.astro", normalized),
        format!("{}.css", normalized),
        format!("{}.scss", normalized),
        format!("{}.sql", normalized),
        format!("{}.prisma", normalized),
        format!("{}.graphql", normalized),
        format!("{}/index.ts", normalized),
        format!("{}/index.js", normalized),
        format!("{}/mod.rs", normalized),
        format!("{}/__init__.py", normalized),
        clean.to_string(),
        format!("{}.py", clean),
        format!("{}.rs", clean),
        format!("{}/mod.rs", clean),
        format!("{}/__init__.py", clean),
    ];
    if !clean_slash.contains('/') && clean_slash.contains('.') {
        let py_dotted = clean_slash.replace('.', "/");
        let py_rel = normalize_relative_path(&parent.join(&py_dotted));
        candidates.push(format!("{}.py", py_rel));
        candidates.push(format!("{}/__init__.py", py_rel));
        candidates.push(format!("{}.py", py_dotted));
        candidates.push(format!("{}/__init__.py", py_dotted));
    }
    if let Some((parent_clean, _)) = clean.rsplit_once('/')
        && !parent_clean.is_empty()
        && parent_clean != "src"
    {
        candidates.push(format!("{}.rs", parent_clean));
        candidates.push(format!("{}/mod.rs", parent_clean));
        candidates.push(format!("{}.py", parent_clean));
        candidates.push(format!("{}/__init__.py", parent_clean));
    }

    for cand in &candidates {
        if file_modules.contains_key(cand) {
            return Some(cand.clone());
        }
    }

    // Direct suffix match on tracked file paths
    file_modules
        .keys()
        .find(|k| k.ends_with(&format!("/{}.kt", clean)) || k.ends_with(&format!("/{}.java", clean)))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_and_resolve_polyglot_and_parent_import_paths() {
        assert_eq!(extract_import_path("from .models import User"), Some(".models".to_string()));
        assert_eq!(extract_import_path("#include <vector>"), Some("vector".to_string()));
        assert_eq!(extract_import_path("import \"./styles.css\";"), Some("./styles.css".to_string()));
        assert_eq!(extract_import_path("import com.example.Service;"), Some("com/example/Service".to_string()));
        assert_eq!(extract_import_path("use crate::catalog::store;"), Some("src/catalog/store".to_string()));

        let mut py_kt = HashMap::new();
        py_kt.insert("src/utils.py".to_string(), "m1".to_string());
        py_kt.insert("app/src/main/java/com/example/Service.kt".to_string(), "m2".to_string());
        assert_eq!(resolve_relative_import_path("src/main.py", ".utils", &py_kt), Some("src/utils.py".to_string()));
        assert_eq!(resolve_relative_import_path("app/Main.kt", "Service", &py_kt), Some("app/src/main/java/com/example/Service.kt".to_string()));

        let mut parent_mods = HashMap::new();
        parent_mods.insert("src/utils.ts".to_string(), "m3".to_string());
        parent_mods.insert("src/common/helper.rs".to_string(), "m4".to_string());
        assert_eq!(resolve_relative_import_path("src/features/auth.ts", "../utils", &parent_mods), Some("src/utils.ts".to_string()));
        assert_eq!(resolve_relative_import_path("src/a/b/mod.rs", "../../common/helper", &parent_mods), Some("src/common/helper.rs".to_string()));
    }
}
