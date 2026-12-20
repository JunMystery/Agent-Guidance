use super::super::community::{Community, CommunityHierarchy, CommunityLevel, CommunitySummary, GraphEdge};
use super::*;

#[test]
fn test_mermaid_sanitization_architecture_and_blast_radius() {
    assert_eq!(sanitize_mermaid_id("crate::service::User-Service"), "crate__service__User_Service");
    assert_eq!(sanitize_mermaid_id("123node"), "node_123node");
    assert_eq!(sanitize_mermaid_label("User<T>[Auth] (v1)"), "User T  Auth   v1");

    let empty = generate_architecture_mermaid(&CommunityHierarchy::new("sample_proj", "Clean_Architecture"), &[]);
    assert!(empty.starts_with("graph TD\n") && empty.contains("subgraph Architecture") && empty.contains("Clean_Architecture"));

    let mut hierarchy = CommunityHierarchy::new("sample_proj", "Clean_Architecture");
    hierarchy.communities = vec![
        Community {
            id: "comm_ui".into(),
            level: CommunityLevel::MacroSubsystem,
            parent_id: None,
            member_entity_ids: vec!["sym_view".into()],
            member_files: vec!["src/ui/view.rs".into()],
            summary: CommunitySummary { title: "UI Views".into(), description: "Presentation controllers".into(), layer: "Presentation".into(), key_entities: vec!["sym_view".into()], export_interfaces: vec![], dependencies: vec![] },
        },
        Community {
            id: "comm_repo".into(),
            level: CommunityLevel::MacroSubsystem,
            parent_id: None,
            member_entity_ids: vec!["sym_db".into()],
            member_files: vec!["src/db/repo.rs".into()],
            summary: CommunitySummary { title: "Repository Layer".into(), description: "Database adapters".into(), layer: "Infrastructure".into(), key_entities: vec!["sym_db".into()], export_interfaces: vec![], dependencies: vec![] },
        },
    ];
    let arch = generate_architecture_mermaid(&hierarchy, &[GraphEdge { source_id: "sym_view".into(), target_id: "sym_db".into(), edge_type: "CALLS".into(), weight: 1.0 }]);
    assert!(arch.contains("subgraph Presentation [\"Presentation Layer\"]") && arch.contains("subgraph Infrastructure [\"Infrastructure Layer\"]") && arch.contains("comm_ui --> comm_repo"));

    let blast = generate_blast_radius_mermaid("UserService", &["handle_request".into(), "api_endpoint".into()], &["query_db".into(), "log_event".into()]);
    assert!(blast.starts_with("graph LR\n") && blast.contains("[\"UserService\"]") && blast.contains("handle_request[\"handle_request\"] --> UserService") && blast.contains("UserService --> query_db[\"query_db\"]") && blast.contains("style UserService fill:#4a3b2b"));
}
