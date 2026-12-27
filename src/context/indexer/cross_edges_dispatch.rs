//! Cross-file dynamic dispatch and trait implementation edge resolver.

use anyhow::Result;
use rusqlite::{Connection, params};
use std::collections::HashMap;
use std::path::Path;
use crate::context::ast::trait_def::{TraitBinding, TraitSpec};
use crate::context::ast::{AstEngine, AstLanguage, extract_trait_bindings};
use crate::context::graph_rag::reuse_guard::{normalize_cmp, parent_dir_of};
use super::cross_edges::SymbolMeta;

const GENERIC_VERBS: &[&str] = &[
    "new", "run", "init", "get", "set", "build", "create", "update", "delete",
    "start", "stop", "handle", "process", "execute", "call", "apply", "main",
    "test", "load", "save", "parse", "read", "write", "check", "add", "remove", "default", "clone", "string", "error", "len"
];

type ScannedTraits = (Vec<(String, TraitSpec)>, Vec<(String, TraitBinding)>);
type MethodArityMap = HashMap<String, (String, Option<usize>)>;
type PkgStructMethodMap = HashMap<(String, String), (String, MethodArityMap)>;

/// Collects all file-scoped trait definitions and bindings from all files in the project.
pub fn scan_project_traits_with_files(
    files: &[String],
    project_path: &Path,
) -> ScannedTraits {
    let mut all_specs = Vec::new();
    let mut all_bindings = Vec::new();

    for rel_path in files {
        let full_path = project_path.join(rel_path);
        let content = match std::fs::read_to_string(&full_path) {
            Ok(c) => c,
            Err(_) => continue,
        };
        let lang = AstLanguage::from_path(rel_path);
        if lang.supports_trait_dispatch() {
            if let Some(tree) = AstEngine::parse(&content, lang) {
                let (specs, bindings) = extract_trait_bindings(tree.root_node(), content.as_bytes(), lang);
                all_specs.extend(specs.into_iter().map(|s| (rel_path.clone(), s)));
                all_bindings.extend(bindings.into_iter().map(|b| (rel_path.clone(), b)));
            } else if lang.is_tier2() {
                let (specs, bindings) = crate::context::ast::extract_polyglot_trait_bindings(&content, lang);
                all_specs.extend(specs.into_iter().map(|s| (rel_path.clone(), s)));
                all_bindings.extend(bindings.into_iter().map(|b| (rel_path.clone(), b)));
            }
        }
    }
    (all_specs, all_bindings)
}

#[cfg(test)]
#[allow(dead_code)]
pub fn scan_project_traits(
    files: &[String],
    project_path: &Path,
) -> (Vec<TraitSpec>, Vec<TraitBinding>) {
    let (specs, bindings) = scan_project_traits_with_files(files, project_path);
    (
        specs.into_iter().map(|(_, s)| s).collect(),
        bindings.into_iter().map(|(_, b)| b).collect(),
    )
}

fn is_dispatch_type_kind(kind: &str) -> bool {
    matches!(
        kind,
        "class" | "struct" | "record" | "interface" | "trait" | "protocol" | "enum" | "type" | "type_alias"
    )
}

fn parent_matches_type(parent: Option<&str>, type_name: &str) -> bool {
    let Some(p) = parent else { return false };
    let head = p.split('<').next().unwrap_or(p).trim();
    let leaf = head
        .rsplit("::")
        .next()
        .unwrap_or(head)
        .rsplit('.')
        .next()
        .unwrap_or(head);
    leaf == type_name
}

fn imported_target_for<'a>(
    imports: Option<&'a HashMap<String, Option<String>>>,
    qualified: &str,
    leaf: &str,
) -> Option<&'a str> {
    let map = imports?;
    map.get(qualified)
        .and_then(|opt| opt.as_deref())
        .or_else(|| map.get(leaf).and_then(|opt| opt.as_deref()))
}

fn scope_type_candidates<'a>(
    syms: &'a [SymbolMeta],
    src_norm: &str,
    src_dir: &str,
    imported_target: Option<&str>,
    allow_same_dir: bool,
) -> Vec<&'a SymbolMeta> {
    let type_syms: Vec<&SymbolMeta> = syms
        .iter()
        .filter(|s| is_dispatch_type_kind(&s.kind))
        .collect();
    let in_src: Vec<&SymbolMeta> = type_syms
        .iter()
        .copied()
        .filter(|s| normalize_cmp(&s.file_path) == src_norm)
        .collect();
    if !in_src.is_empty() {
        return in_src;
    }
    if let Some(target_file) = imported_target {
        let target_cmp = normalize_cmp(target_file);
        let in_import: Vec<&SymbolMeta> = type_syms
            .iter()
            .copied()
            .filter(|s| normalize_cmp(&s.file_path) == target_cmp)
            .collect();
        if !in_import.is_empty() {
            return in_import;
        }
    }
    if !allow_same_dir {
        return Vec::new();
    }
    let in_dir: Vec<&SymbolMeta> = type_syms
        .iter()
        .copied()
        .filter(|s| {
            let s_cmp = normalize_cmp(&s.file_path);
            parent_dir_of(&s_cmp) == src_dir
        })
        .collect();
    if in_dir.len() == 1 { in_dir } else { Vec::new() }
}

type DispatchEdge = (String, String, String, f64, f64, String, Option<usize>, Option<String>);

fn is_generic_go_interface_methods(methods: &[String]) -> bool {
    const GENERIC: &[&str] = &["open", "close", "read", "write", "get", "set", "start", "stop"];
    !methods.is_empty()
        && methods
            .iter()
            .all(|m| GENERIC.contains(&m.to_ascii_lowercase().as_str()))
}

/// Counts Go parameter arity inside the first `(...)` after `method_name`, handling grouped params (`a, b string` => 2).
fn count_go_params_in_parens(params: &str) -> Option<usize> {
    let trimmed = params.trim();
    if trimmed.is_empty() {
        return Some(0);
    }
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (i, ch) in trimmed.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(trimmed[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(trimmed[start..].trim());
    // Go permits either all-named grouped params (`a, b int`) or all-unnamed types (`int, string`).
    // If a trailing segment contains whitespace (name + type), earlier bare identifiers share its type;
    // either way, counting comma-separated parameter slots equals the true parameter arity!
    Some(parts.iter().filter(|p| !p.is_empty()).count())
}

fn parse_go_method_arity(sig: &str, method_name: &str) -> Option<usize> {
    let needle = format!("{}(", method_name);
    let idx = sig.find(&needle)?;
    let rest = &sig[idx + needle.len()..];
    let mut depth = 1usize;
    for (i, ch) in rest.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return count_go_params_in_parens(&rest[..i]);
                }
            }
            _ => {}
        }
    }
    None
}

fn extract_go_interface_method_arities(
    content: &str,
    iface_name: &str,
    methods: &[String],
) -> HashMap<String, Option<usize>> {
    let mut map = HashMap::new();
    let header_needle = format!("type {} interface", iface_name);
    let section = content
        .find(&header_needle)
        .map(|i| &content[i..])
        .unwrap_or(content);
    let block = section
        .find('{')
        .map(|s| &section[s + 1..])
        .and_then(|rest| {
            let mut depth = 1usize;
            for (i, ch) in rest.char_indices() {
                match ch {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(&rest[..i]);
                        }
                    }
                    _ => {}
                }
            }
            None
        })
        .unwrap_or("");
    for m in methods {
        let arity = block.lines().find_map(|line| {
            let t = line.trim();
            if t.starts_with(m) && t[m.len()..].starts_with('(') {
                parse_go_method_arity(t, m)
            } else {
                None
            }
        });
        map.insert(m.clone(), arity);
    }
    map
}

fn infer_go_implicit_interfaces(
    conn: &Connection,
    project_path: &Path,
    specs_with_files: &[(String, TraitSpec)],
    name_to_syms: &HashMap<String, Vec<SymbolMeta>>,
    explicit_pairs: &std::collections::HashSet<(String, String)>,
    edges: &mut Vec<DispatchEdge>,
    trait_method_to_impls: &mut HashMap<String, Vec<String>>,
) {
    let go_ifaces: Vec<(&str, &TraitSpec)> = specs_with_files
        .iter()
        .filter(|(rel, spec)| {
            rel.ends_with(".go")
                && spec.kind == "interface"
                && spec.method_signatures.len() >= 2
                && !is_generic_go_interface_methods(&spec.method_signatures)
        })
        .map(|(rel, spec)| (rel.as_str(), spec))
        .collect();
    if go_ifaces.is_empty() {
        return;
    }

    // Load Go concrete type symbols and their receiver methods (with optional signatures).
    let mut type_methods: HashMap<(String, String), MethodArityMap> = HashMap::new();
    let mut type_ids: HashMap<(String, String), String> = HashMap::new();
    let mut iface_ids: HashMap<(String, String), String> = HashMap::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, name, kind, file_path, parent, signature FROM symbols WHERE file_path LIKE '%.go'",
    ) && let Ok(rows) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            normalize_cmp(&row.get::<_, String>(3)?),
            row.get::<_, Option<String>>(4)?,
            row.get::<_, Option<String>>(5)?,
        ))
    }) {
        for (id, name, kind, file_cmp, parent, sig) in rows.flatten() {
            let sig_low = sig.as_deref().unwrap_or("").to_ascii_lowercase();
            let is_iface_sym = kind == "interface" || (kind == "type" && sig_low.contains("interface"));
            if is_iface_sym {
                iface_ids.entry((file_cmp, name)).or_insert(id);
            } else if is_dispatch_type_kind(&kind) {
                type_ids.entry((file_cmp, name)).or_insert(id);
            } else if matches!(kind.as_str(), "method" | "function")
                && let Some(p) = parent
                && !p.is_empty()
            {
                let p_leaf = p
                    .rsplit('.')
                    .next()
                    .unwrap_or(&p)
                    .trim_matches(|c: char| c == '(' || c == ')' || c == '*' || c.is_whitespace())
                    .to_string();
                let arity = sig.as_deref().and_then(|s| parse_go_method_arity(s, &name));
                type_methods
                    .entry((file_cmp, p_leaf))
                    .or_default()
                    .insert(name, (id, arity));
            }
        }
    }

    // Aggregate receiver methods per struct name (Go allows methods across multiple files in same package).
    let mut pkg_struct_methods: PkgStructMethodMap = HashMap::new();
    for ((file_cmp, sname), sid) in type_ids {
        let dir = parent_dir_of(&file_cmp);
        let entry = pkg_struct_methods
            .entry((dir, sname))
            .or_insert_with(|| (sid, HashMap::new()));
        let _ = entry;
    }
    for ((file_cmp, sname), m_map) in type_methods {
        let dir = parent_dir_of(&file_cmp);
        if let Some((_, existing)) = pkg_struct_methods.get_mut(&(dir, sname)) {
            existing.extend(m_map);
        }
    }

    for (iface_rel, spec) in go_ifaces {
        let iface_cmp = normalize_cmp(iface_rel);
        let Some(iface_id) = iface_ids.get(&(iface_cmp.clone(), spec.name.clone())) else {
            continue;
        };
        let iface_name = &spec.name;
        let content = std::fs::read_to_string(project_path.join(iface_rel)).unwrap_or_default();
        let req_arities = extract_go_interface_method_arities(&content, iface_name, &spec.method_signatures);

        for ((_sdir, _sname), (struct_id, s_methods)) in &pkg_struct_methods {
            if struct_id == iface_id || explicit_pairs.contains(&(struct_id.clone(), iface_id.clone())) {
                continue;
            }
            let mut matched = Vec::with_capacity(spec.method_signatures.len());
            let mut all_match = true;
            for req_m in &spec.method_signatures {
                let Some((conc_id, conc_arity)) = s_methods.get(req_m) else {
                    all_match = false;
                    break;
                };
                if let (Some(want), Some(got)) = (req_arities.get(req_m).copied().flatten(), *conc_arity)
                    && want != got
                {
                    all_match = false;
                    break;
                }
                matched.push((req_m, conc_id));
            }
            if !all_match {
                continue;
            }
            edges.push((
                struct_id.clone(),
                iface_id.clone(),
                "implements_trait".to_string(),
                0.85,
                0.85,
                "inferred".to_string(),
                Some(spec.line),
                Some(iface_rel.to_string()),
            ));
            for (req_m, conc_id) in matched {
                if let Some(m_syms) = name_to_syms.get(req_m)
                    && let Some(t_m) = m_syms.iter().find(|m| {
                        normalize_cmp(&m.file_path) == iface_cmp
                            && parent_matches_type(m.parent.as_deref(), iface_name)
                    })
                    && conc_id != &t_m.id
                {
                    edges.push((
                        conc_id.clone(),
                        t_m.id.clone(),
                        "implements_method".to_string(),
                        0.85,
                        0.85,
                        "inferred".to_string(),
                        Some(spec.line),
                        Some(iface_rel.to_string()),
                    ));
                    trait_method_to_impls
                        .entry(t_m.id.clone())
                        .or_default()
                        .push(conc_id.clone());
                }
            }
        }
    }
}

/// Resolves and commits trait implementations and dynamic dispatch edges to SQLite.
pub fn resolve_dispatch_edges(
    conn: &mut Connection,
    files: &[String],
    project_path: &Path,
    name_to_syms: &HashMap<String, Vec<SymbolMeta>>,
    file_imports_map: &HashMap<String, HashMap<String, Option<String>>>,
) -> Result<usize> {
    let (specs_with_files, bindings) = scan_project_traits_with_files(files, project_path);
    let mut edges: Vec<DispatchEdge> = Vec::new();
    let mut explicit_pairs: std::collections::HashSet<(String, String)> = std::collections::HashSet::new();
    let mut trait_method_to_impls: HashMap<String, Vec<String>> = HashMap::new();

    // 1. Resolve struct -> trait and concrete method -> trait method bindings
    for (src_rel_path, binding) in &bindings {
        let src_norm = normalize_cmp(src_rel_path);
        let src_dir = parent_dir_of(&src_norm);
        let trait_leaf = binding.trait_name.split("::").last()
            .and_then(|s| s.split('.').next_back())
            .unwrap_or(&binding.trait_name);
        if crate::context::ast::polyglot_traits::NOISE_SUPERTYPES.contains(&trait_leaf) {
            continue;
        }
        let struct_leaf = binding.implementor_name.split("::").last()
            .and_then(|s| s.split('.').next_back())
            .unwrap_or(&binding.implementor_name);

        let trait_matches = name_to_syms.get(&binding.trait_name).or_else(|| name_to_syms.get(trait_leaf));
        let struct_matches = name_to_syms.get(&binding.implementor_name).or_else(|| name_to_syms.get(struct_leaf));
        let imports = file_imports_map.get(src_rel_path);
        let allow_cross_dir_impl = matches!(binding.language.as_str(), "rust" | "go" | "swift" | "csharp");

        if let (Some(t_syms), Some(s_syms)) = (trait_matches, struct_matches) {
            let trait_import = imported_target_for(imports, &binding.trait_name, trait_leaf);
            let struct_import = imported_target_for(imports, &binding.implementor_name, struct_leaf);
            let scoped_t_syms = scope_type_candidates(t_syms, &src_norm, &src_dir, trait_import, true);
            let scoped_s_syms = if allow_cross_dir_impl {
                scope_type_candidates(s_syms, &src_norm, &src_dir, struct_import, true)
            } else {
                scope_type_candidates(s_syms, &src_norm, &src_dir, None, false)
            };
            for t_sym in scoped_t_syms {
                for s_sym in &scoped_s_syms {
                    if s_sym.id == t_sym.id {
                        continue;
                    }
                    // Struct implements Trait
                    explicit_pairs.insert((s_sym.id.clone(), t_sym.id.clone()));
                    edges.push((
                        s_sym.id.clone(),
                        t_sym.id.clone(),
                        "implements_trait".to_string(),
                        1.0,
                        1.0,
                        "structural".to_string(),
                        Some(binding.line),
                        Some(src_rel_path.clone()),
                    ));

                    // Concrete methods implement Trait methods (prefer explicit parent match to prevent self-edges).
                    let s_file_cmp = normalize_cmp(&s_sym.file_path);
                    let t_file_cmp = normalize_cmp(&t_sym.file_path);
                    for method in &binding.methods {
                        if let Some(method_syms) = name_to_syms.get(method) {
                            let concrete_opt = method_syms
                                .iter()
                                .find(|m| {
                                    normalize_cmp(&m.file_path) == src_norm
                                        && parent_matches_type(m.parent.as_deref(), &s_sym.name)
                                })
                                .or_else(|| {
                                    method_syms.iter().find(|m| {
                                        normalize_cmp(&m.file_path) == s_file_cmp
                                            && parent_matches_type(m.parent.as_deref(), &s_sym.name)
                                    })
                                })
                                .or_else(|| {
                                    method_syms.iter().find(|m| {
                                        let m_cmp = normalize_cmp(&m.file_path);
                                        (m_cmp == src_norm || m_cmp == s_file_cmp) && m.parent.is_none()
                                    })
                                });
                            let trait_method_opt = method_syms
                                .iter()
                                .find(|m| {
                                    normalize_cmp(&m.file_path) == t_file_cmp
                                        && parent_matches_type(m.parent.as_deref(), &t_sym.name)
                                })
                                .or_else(|| {
                                    method_syms.iter().find(|m| {
                                        normalize_cmp(&m.file_path) == t_file_cmp && m.parent.is_none()
                                    })
                                });

                            if let (Some(c_m), Some(t_m)) = (concrete_opt, trait_method_opt)
                                && c_m.id != t_m.id
                            {
                                edges.push((
                                    c_m.id.clone(),
                                    t_m.id.clone(),
                                    "implements_method".to_string(),
                                    0.95,
                                    0.95,
                                    "symbol".to_string(),
                                    Some(binding.line),
                                    Some(src_rel_path.clone()),
                                ));
                                trait_method_to_impls.entry(t_m.id.clone()).or_default().push(c_m.id.clone());
                            }
                        }
                    }
                }
            }
        }
    }

    // 1b. Infer Go implicit interfaces (>= 2 methods, arity-matched, excluding generic pairs)
    infer_go_implicit_interfaces(
        conn,
        project_path,
        &specs_with_files,
        name_to_syms,
        &explicit_pairs,
        &mut edges,
        &mut trait_method_to_impls,
    );

    // 2. Synthesize dynamic_dispatch edges from callers of trait methods to concrete implementations
    if !trait_method_to_impls.is_empty() {
        let mut call_stmt = conn.prepare(
            "SELECT source_id, target_id, call_line FROM symbol_edges WHERE edge_type = 'calls'"
        )?;
        let call_rows = call_stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<i64>>(2)?.map(|v| v as usize),
            ))
        })?;

        for r in call_rows.flatten() {
            let (caller_id, target_id, call_line) = r;
            if let Some(impls) = trait_method_to_impls.get(&target_id) {
                let method_name = target_id
                    .split("::function::")
                    .nth(1)
                    .and_then(|s| s.split("::").next())
                    .unwrap_or("");
                if GENERIC_VERBS.contains(&method_name.to_lowercase().as_str()) {
                    continue;
                }

                let n = impls.len() as f64;
                let conf = (0.95 / n.sqrt()).clamp(0.65, 0.95);

                for impl_id in impls {
                    if impl_id != &caller_id {
                        edges.push((
                            caller_id.clone(),
                            impl_id.clone(),
                            "dynamic_dispatch".to_string(),
                            conf,
                            conf,
                            "dispatch".to_string(),
                            call_line,
                            None,
                        ));
                    }
                }
            }
        }
    }

    let count = edges.len();
    if count > 0 {
        let tx = conn.transaction()?;
        {
            let mut insert_stmt = tx.prepare(
                "INSERT OR REPLACE INTO symbol_edges (source_id, target_id, edge_type, weight, confidence, category, call_line, origin_file)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)"
            )?;
            for (src, tgt, etype, weight, conf, cat, call_line, origin_file) in edges {
                let _ = insert_stmt.execute(params![src, tgt, etype, weight, conf, cat, call_line.map(|l| l as i64), origin_file]);
            }
        }
        tx.commit()?;
    }

    Ok(count)
}

#[cfg(test)]
mod tests {
    use crate::context::indexer::IncrementalIndexer;

    #[test]
    fn test_go_implicit_interface_inference_arity_and_generic_filters() {
        let dir = std::env::temp_dir().join(format!("ag_go_implicit_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pkg")).unwrap();

        std::fs::write(
            dir.join("pkg/iface.go"),
            r#"package pkg

type Repository interface {
	FindByID(id string) error
	SaveRecord(id string, body string) error
}

type SingleMethod interface {
	FindByID(id string) error
}

type GenericPair interface {
	Open(name string) error
	Close() error
}

type WrongArity interface {
	FindByID(id string, extra int) error
	SaveRecord(id string, body string) error
}
"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("pkg/impl.go"),
            r#"package pkg

type UserRepo struct{}

func (u *UserRepo) FindByID(id string) error { return nil }
func (u *UserRepo) SaveRecord(id string, body string) error { return nil }
func (u *UserRepo) Open(name string) error { return nil }
func (u *UserRepo) Close() error { return nil }
"#,
        )
        .unwrap();

        let mut indexer = IncrementalIndexer::new(&dir).unwrap();
        indexer.full_index().unwrap();
        let db = crate::context::db::CodeGraphDb::open_for_project(&dir).unwrap();
        let mut stmt = db
            .conn
            .prepare(
                "SELECT s.name, t.name, e.category, e.confidence
                 FROM symbol_edges e
                 JOIN symbols s ON e.source_id = s.id
                 JOIN symbols t ON e.target_id = t.id
                 WHERE e.edge_type = 'implements_trait'",
            )
            .unwrap();
        let edges: Vec<(String, String, String, f64)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .filter_map(|r| r.ok())
            .collect();

        assert!(
            edges.iter().any(|(s, t, cat, conf)| {
                s == "UserRepo" && t == "Repository" && cat == "inferred" && (*conf - 0.85).abs() < 1e-6
            }),
            "expected inferred UserRepo -> Repository, got: {edges:?}"
        );
        for forbidden in ["SingleMethod", "GenericPair", "WrongArity"] {
            assert!(
                !edges.iter().any(|(_, t, _, _)| t == forbidden),
                "unexpectedly inferred interface {forbidden}: {edges:?}"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
