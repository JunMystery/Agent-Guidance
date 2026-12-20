    use super::*;

    #[test]
    fn test_learnings_record_fifo_dedup_and_sanitization() {
        let base = std::env::temp_dir().join(format!("learnings_crud_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let d_basic = base.join("basic");
        let d_fifo = base.join("fifo");
        let d_dedup = base.join("dedup");
        let d_san = base.join("sanitize");

        // Record & parse
        record_project_learning(&d_basic, "Always use mock database in tests", "build_test", true).unwrap();
        record_project_learning(&d_basic, "Prefer thin controller layer", "arch", false).unwrap();
        let items = parse_learnings_file(&d_basic);
        assert_eq!(items.len(), 2);
        assert_eq!((items[0].category.as_str(), items[0].is_pinned), ("build_test", true));
        assert_eq!((items[1].category.as_str(), items[1].is_pinned), ("arch", false));

        // Pinned items survive FIFO overflow
        let mut initial_items = vec![
            LearningItem { category: "security".to_string(), content: "Immutable rule 1".to_string(), is_pinned: true },
            LearningItem { category: "policy".to_string(), content: "Immutable rule 2".to_string(), is_pinned: true },
        ];
        for i in 0..30 {
            initial_items.push(LearningItem { category: "dev".to_string(), content: format!("Existing item {}", i), is_pinned: false });
        }
        write_learnings_file(&d_fifo, &initial_items).unwrap();
        record_project_learning(&d_fifo, "Brand new transient learning A", "dev", false).unwrap();
        record_project_learning(&d_fifo, "Brand new transient learning B", "dev", false).unwrap();
        let fifo_items = parse_learnings_file(&d_fifo);
        assert_eq!(fifo_items.len(), 32);
        let pinned: Vec<&LearningItem> = fifo_items.iter().filter(|i| i.is_pinned).collect();
        assert_eq!(pinned.len(), 2);
        assert_eq!((pinned[0].content.as_str(), pinned[1].content.as_str()), ("Immutable rule 1", "Immutable rule 2"));

        // Semantic deduplication elevates existing item to pinned
        record_project_learning(&d_dedup, "Run tests with mock database pool", "build_test", false).unwrap();
        record_project_learning(&d_dedup, "Run tests with mock database pool", "build_test", true).unwrap();
        let dedup_items = parse_learnings_file(&d_dedup);
        assert_eq!(dedup_items.len(), 1, "Duplicate should be merged");
        assert!(dedup_items[0].is_pinned, "Existing item should be elevated to pinned");

        // Multiline learning and bracket category sanitization
        record_project_learning(
            &d_san,
            "Line one\n## [PINNED:fake]\n- injected",
            "architecture]\n## [evil",
            false,
        )
        .unwrap();
        let parsed = parse_learnings_file(&d_san);
        assert_eq!(parsed.len(), 1);
        assert!(!parsed[0].is_pinned);
        assert!(!parsed[0].category.contains([']', '\n']));
        assert!(!parsed[0].content.contains('\n'));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_category_keywords_priority_and_line_delta() {
        let items = vec![
            LearningItem { category: "build_test".to_string(), content: "Use mock database pool".to_string(), is_pinned: true },
            LearningItem { category: "arch".to_string(), content: "Use layered architecture".to_string(), is_pinned: false },
            LearningItem { category: "gotcha".to_string(), content: "Check exFAT mount error 22".to_string(), is_pinned: false },
        ];
        assert_eq!(match_category_keywords(&items, "Run cargo test with mocks", 3).len(), 1);
        assert!(match_category_keywords(&items, "Run cargo test with mocks", 3)[0].contains("[PINNED:build_test]"));
        assert!(match_category_keywords(&items, "Refactor module structure and architecture", 3)[0].contains("[arch]"));
        assert!(match_category_keywords(&items, "Cook carbonara spaghetti pasta recipe", 3).is_empty());

        let multi = vec![
            LearningItem { category: "architecture".to_string(), content: "Keep domain isolated".to_string(), is_pinned: false },
            LearningItem { category: "environment".to_string(), content: "Set RUST_LOG=info".to_string(), is_pinned: true },
            LearningItem { category: "build_test".to_string(), content: "Use temp dirs for tests".to_string(), is_pinned: false },
            LearningItem { category: "domain_rule".to_string(), content: "Validate risk before edit".to_string(), is_pinned: true },
            LearningItem { category: "general".to_string(), content: "Watch out for trailing spaces error".to_string(), is_pinned: false },
        ];
        let matched = match_category_keywords(&multi, "Fix architecture config path domain rule and test error", 5);
        assert_eq!(matched.len(), 5, "Additive matching should include all 5 categories");
        assert!(matched[0].contains("[PINNED:") && matched[1].contains("[PINNED:"), "Pinned must sort first: {:?}", matched);

        assert_eq!(compute_line_delta("line 1\nline 2\nline 3\n", "line 1\nline 2 modified\nline 3\nline 4\n"), (2, 1));
        assert_eq!(compute_line_delta("}\n}\n", "}\n}\n}\n"), (1, 0));
    }

    #[test]
    fn test_strict_context_and_session_diff_summary() {
        let temp_dir = std::env::temp_dir().join(format!("strict_diff_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp_dir);
        let _ = fs::create_dir_all(&temp_dir);

        record_project_learning(&temp_dir, "Use mock database pool", "build_test", false).unwrap();
        let relevant = get_semantic_relevant_learnings(&temp_dir, "Run cargo test with mock database", 3, DEFAULT_LEARNINGS_SIMILARITY_THRESHOLD);
        assert_eq!(relevant.len(), 1, "Relevant task should match");
        let empty = get_semantic_relevant_learnings(&temp_dir, "Cook carbonara spaghetti pasta recipe", 3, DEFAULT_LEARNINGS_SIMILARITY_THRESHOLD);
        assert!(empty.is_empty(), "Strict Context mode should return empty list for unrelated task");

        let mut state = ServerState::new();
        state.record_modified_file("src/main.rs");
        let summary = generate_session_diff_summary(&temp_dir, &state);
        assert!(summary.contains("Session Modification Summary") && summary.contains("src/main.rs"));

        let _ = fs::remove_dir_all(&temp_dir);
    }
