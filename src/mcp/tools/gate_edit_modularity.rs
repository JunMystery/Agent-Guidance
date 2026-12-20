use std::path::Path;

use crate::context::db::CodeGraphDb;

/// Checks whether a new file name or justification suggests cross-domain bundling,
/// respecting established sibling conventions in the target directory.
pub(crate) fn validate_new_file_modularity_in_project(
    proj_path: &Path,
    rel_path: &str,
    justification: &str,
    db: Option<&CodeGraphDb>,
) -> Option<String> {
    if crate::context::ast::metrics::is_test_file_path(rel_path) {
        return None;
    }

    let file_path = Path::new(rel_path);
    let file_name = file_path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let file_stem = file_path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
    let clean_stem = file_stem.replace('-', "_");

    for suffix in COMPOUND_SUFFIXES {
        if clean_stem == *suffix
            || clean_stem.ends_with(&format!("_{}", suffix))
            || (clean_stem.len() > suffix.len() && clean_stem.ends_with(suffix))
        {
            if crate::context::quality::topology::parent_dir_uses_plural_convention(
                proj_path,
                rel_path,
                suffix,
                db,
            ) {
                continue;
            }
            let rec = crate::context::quality::topology::infer_split_recommendation(
                proj_path,
                rel_path,
                db,
                "Auto",
            );
            return Some(format!(
                "**DOMAIN_COHESION_ADVISORY**: New file `{}` (`{}`) uses container suffix `*{}`. Verify it serves ONE cohesive domain/use case (repo sibling convention: `{}` -> `{}`).",
                rel_path, file_name, suffix, rec.sibling_style, rec.suggested_target_pattern
            ));
        }
    }

    check_multi_component_justification(rel_path, justification)
}

const COMPOUND_SUFFIXES: &[&str] = &[
    "modals", "dialogs", "drawers", "forms", "tables", "cards", "panels", "widgets",
    "components", "views", "screens", "pages",
    "services", "handlers", "controllers", "managers", "repositories", "endpoints",
    "routes", "actions", "mutations", "queries", "reducers",
    "helpers", "utils", "utilities", "models", "entities", "adapters", "transformers", "listeners",
    "providers", "subscribers", "factories", "builders", "validators", "converters",
    "processors", "resolvers", "types",
];

/// Checks whether a new file name or justification suggests cross-domain bundling,
/// returning a soft domain/feature cohesion advisory instead of a hard block.
pub(crate) fn validate_new_file_modularity(rel_path: &str, justification: &str) -> Option<String> {
    if crate::context::ast::metrics::is_test_file_path(rel_path) {
        return None;
    }

    let file_path = Path::new(rel_path);
    let file_name = file_path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let file_stem = file_path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
    let clean_stem = file_stem.replace('-', "_");

    for suffix in COMPOUND_SUFFIXES {
        if clean_stem == *suffix
            || clean_stem.ends_with(&format!("_{}", suffix))
            || (clean_stem.len() > suffix.len() && clean_stem.ends_with(suffix))
        {
            return Some(format!(
                "**DOMAIN_COHESION_ADVISORY**: New file `{}` (`{}`) uses container suffix `*{}`. Verify it serves ONE cohesive domain/use case (e.g., `orders/` or `auth/`) rather than bundling unrelated utilities across modules.",
                rel_path, file_name, suffix
            ));
        }
    }

    check_multi_component_justification(rel_path, justification)
}

fn check_multi_component_justification(rel_path: &str, justification: &str) -> Option<String> {
    let j_lower = justification.to_lowercase();
    let has_conjunction = j_lower.contains(" and ") || j_lower.contains(" & ") || j_lower.contains(" cùng ") || j_lower.contains(" và ") || j_lower.contains(",");
    let has_action = j_lower.contains("create") || j_lower.contains("add") || j_lower.contains("implement") || j_lower.contains("build") || j_lower.contains("introduce");

    if has_conjunction && has_action {
        let words: Vec<&str> = justification.split(|c: char| c.is_whitespace() || c == ',' || c == '&').filter(|s| !s.trim().is_empty()).collect();
        let entity_count = words.iter().filter(|w| {
            let clean = w.trim_matches(|c: char| !c.is_alphanumeric());
            (clean.ends_with("Modal") || clean.ends_with("Dialog") || clean.ends_with("View") || clean.ends_with("Component")
                || clean.ends_with("Service") || clean.ends_with("Handler") || clean.ends_with("Controller")
                || clean.ends_with("Repo") || clean.ends_with("Repository") || clean.ends_with("Screen")
                || clean.ends_with("Manager") || clean.ends_with("Router") || clean.ends_with("Adapter"))
                && clean.len() > 6
        }).count();

        if entity_count >= 2 {
            return Some(format!(
                "**DOMAIN_COHESION_ADVISORY**: Justification for `{}` lists {} distinct components. Ensure they belong to the same feature/domain and keep each function small (15-40 LOC).",
                rel_path, entity_count
            ));
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_new_file_modularity_cases() {
        for (path, justification) in [
            ("src/components/InventoryModals.tsx", "Modals"),
            ("src/views/DashboardWidgets.vue", "Widgets"),
            ("internal/services/order_services.go", "Order services"),
            ("internal/handlers/auth_handlers.go", "Auth handlers"),
            ("src/controllers/user_controllers.rs", "User controllers"),
            ("src/utils/general_helpers.rs", "Helpers"),
            ("app/api/item_endpoints.py", "Endpoints"),
            ("app/core/user_validators.py", "Validators"),
            ("app/common/data_types.py", "Types"),
            ("src/utils.rs", "Shared helpers"),
            ("src/helpers.rs", "Helpers"),
            ("src/components/InventoryDialog.tsx", "Add CreateItemModal and AdjustStockModal for inventory"),
        ] {
            let adv = validate_new_file_modularity(path, justification);
            assert!(
                adv.as_deref().is_some_and(|s| s.contains("DOMAIN_COHESION_ADVISORY")),
                "expected advisory for {path} ({justification}), got {adv:?}"
            );
        }

        for (path, justification) in [
            ("src/components/CreateItemModal.tsx", "Create item modal"),
            ("internal/service/order_service.go", "Order service"),
            ("src/mcp/tools/gate_edit.rs", "Edit gate handler"),
            ("app/api/item_router.py", "Item router"),
            ("tests/test_helpers.rs", "Test helpers"),
            ("tests/integration_utils.rs", "Add modal and service helpers"),
        ] {
            assert!(
                validate_new_file_modularity(path, justification).is_none(),
                "expected no advisory for {path} ({justification})"
            );
        }
    }
}
