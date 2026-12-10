    use super::*;
    use crate::catalog::store::SkillSource;

    #[test]
    fn test_keyword_fallback() {
        let selector = LLMSelector::new();
        let candidates = vec![
            (
                0.5,
                SkillItem {
                    name: "rust-testing".to_string(),
                    relative_path: "rust-testing/SKILL.md".to_string(),
                    source: SkillSource::Embedded,
                    content: "Testing in Rust.".to_string(),
                },
            ),
            (
                0.8,
                SkillItem {
                    name: "rust-async".to_string(),
                    relative_path: "rust-async/SKILL.md".to_string(),
                    source: SkillSource::Embedded,
                    content: "Async programming in Rust.".to_string(),
                },
            ),
        ];
        let ranked = selector.keyword_fallback("rust async programming", candidates, 2);
        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked[0].1.name, "rust-async");
    }

    #[test]
    fn test_language_aware_filtering() {
        use crate::catalog::language_detector::ProjectLanguageProfile;

        let selector = LLMSelector::new();
        let candidates = vec![
            (
                0.8,
                SkillItem {
                    name: "python-fastapi-guide".to_string(),
                    relative_path: "skills/python-fastapi/SKILL.md".to_string(),
                    content: "FastAPI guidelines".to_string(),
                    source: SkillSource::Embedded,
                },
            ),
            (
                0.8,
                SkillItem {
                    name: "rust-best-practices".to_string(),
                    relative_path: "skills/rust-best-practices/SKILL.md".to_string(),
                    content: "Rust coding guidelines to optimize code and performance.".to_string(),
                    source: SkillSource::Embedded,
                },
            ),
        ];

        let mut rust_profile = ProjectLanguageProfile::default();
        rust_profile.primary_languages.insert("rust".to_string());

        let results = selector.rerank("optimize code", candidates, &rust_profile, 5);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].1.name, "rust-best-practices");
    }

    #[test]
    fn test_generic_maintenance_task_yields_zero_skills() {
        let selector = LLMSelector::new();
        let candidates = vec![
            (
                0.4,
                SkillItem {
                    name: "prisma-patterns".to_string(),
                    relative_path: "prisma-patterns/SKILL.md".to_string(),
                    source: SkillSource::Embedded,
                    content: "---\nname: prisma-patterns\ndescription: Prisma ORM patterns\n---\nPrisma ORM guidelines".to_string(),
                },
            ),
            (
                0.4,
                SkillItem {
                    name: "hermes-imports".to_string(),
                    relative_path: "hermes-imports/SKILL.md".to_string(),
                    source: SkillSource::Embedded,
                    content: "---\nname: hermes-imports\ndescription: Hermes operator workflows\n---\nHermes workflows".to_string(),
                },
            ),
        ];

        // All keywords (bump, version, update, release, changelog) are stopped -> returns 0 skills
        let results = selector.keyword_fallback("bump version to 1.6.2 and update changelog", candidates, 5);
        assert!(results.is_empty(), "Generic maintenance task must not return irrelevant skills");
    }

    #[test]
    fn test_domain_task_preserves_relevant_skill() {
        let selector = LLMSelector::new();
        let candidates = vec![
            (
                0.6,
                SkillItem {
                    name: "git-advanced-workflows".to_string(),
                    relative_path: "git-advanced-workflows/SKILL.md".to_string(),
                    source: SkillSource::Embedded,
                    content: "---\nname: git-advanced-workflows\ndescription: Git workflow and branching\nactions: [rebase, merge, branch]\n---\nGit branching and rebase guidelines".to_string(),
                },
            ),
        ];

        let results = selector.keyword_fallback("git rebase branch workflow", candidates, 5);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].1.name, "git-advanced-workflows");
    }

    #[test]
    fn test_query_contains_non_ascii_alpha() {
        assert!(!query_contains_non_ascii_alpha("optimize rust async code 123"));
        assert!(!query_contains_non_ascii_alpha("src/main.rs -> cargo test --all"));
        assert!(query_contains_non_ascii_alpha("tối ưu hiệu năng rust"));
        assert!(query_contains_non_ascii_alpha("fix bug đăng nhập"));
        assert!(query_contains_non_ascii_alpha("認証フローを修正"));
    }

    #[test]
    fn test_rerank_non_ascii_stopword_query_returns_empty_even_with_inflated_score() {
        use crate::catalog::language_detector::ProjectLanguageProfile;

        let selector = LLMSelector::new();
        let candidates = vec![(
            0.97,
            SkillItem {
                name: "skill-stocktake".to_string(),
                relative_path: "skill-stocktake/SKILL.md".to_string(),
                source: SkillSource::Embedded,
                content: "---\nname: skill-stocktake\ndescription: Audit installed skills.\n---\nAudit skills.".to_string(),
            },
        )];
        let profile = ProjectLanguageProfile::default();
        let res = selector.rerank(
            "Sửa lại đề xuất của 'select_skill' nếu không có skill nào liên quan đến action thì hoàn toàn không gợi ý lên, tránh làm phiền user.",
            candidates,
            &profile,
            5,
        );
        assert!(
            res.is_empty(),
            "Stopword-only non-ASCII query must not trigger skill proposals even if base score was boosted: {:?}",
            res.iter().map(|(s, i)| (&i.name, s)).collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_rerank_does_not_bypass_cross_encoder_or_accept_inflated_irrelevant_candidate() {
        use crate::catalog::language_detector::ProjectLanguageProfile;

        let selector = LLMSelector::new();
        let candidates = vec![
            (
                0.96,
                SkillItem {
                    name: "codehealth-mcp".to_string(),
                    relative_path: "codehealth-mcp/SKILL.md".to_string(),
                    source: SkillSource::Embedded,
                    content: "---\nname: codehealth-mcp\ndescription: Real-time structural Code Health via CodeScene.\n---\nCodeScene diagnostics.".to_string(),
                },
            ),
            (
                0.93,
                SkillItem {
                    name: "blueprint".to_string(),
                    relative_path: "blueprint/SKILL.md".to_string(),
                    source: SkillSource::Embedded,
                    content: "---\nname: blueprint\ndescription: Turn an objective into a step-by-step execution plan.\n---\nPlan objective.".to_string(),
                },
            ),
            (
                0.92,
                SkillItem {
                    name: "planning-and-task-breakdown".to_string(),
                    relative_path: "planning-and-task-breakdown/SKILL.md".to_string(),
                    source: SkillSource::Embedded,
                    content: "---\nname: planning-and-task-breakdown\ndescription: Breaks work into ordered tasks.\n---\nTask breakdown.".to_string(),
                },
            ),
        ];

        let profile = ProjectLanguageProfile::default();
        let res = selector.rerank("Fix skill proposal", candidates, &profile, 6);
        assert!(
            res.is_empty(),
            "Irrelevant candidates with inflated base scores must not bypass reranking or pass for 'Fix skill proposal': {:?}",
            res.iter().map(|(s, i)| (&i.name, s)).collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_language_and_domain_filter_avoids_universal_and_substring_bypasses() {
        use super::super::llm_selector_filter::is_skill_candidate_compatible;
        use crate::catalog::language_detector::ProjectLanguageProfile;

        let mut rust_db_profile = ProjectLanguageProfile::default();
        rust_db_profile.primary_languages.insert("rust".to_string());
        rust_db_profile.secondary_tech.insert("database".to_string());

        let docker = SkillItem {
            name: "docker-patterns".to_string(),
            relative_path: "docker-patterns/SKILL.md".to_string(),
            source: SkillSource::Embedded,
            content: String::new(),
        };
        assert!(
            !is_skill_candidate_compatible(&docker, "optimize query", &rust_db_profile),
            "docker-patterns must not bypass domain filter via 'doc' substring"
        );

        let py_test = SkillItem {
            name: "python-testing-patterns".to_string(),
            relative_path: "python-testing-patterns/SKILL.md".to_string(),
            source: SkillSource::Embedded,
            content: String::new(),
        };
        assert!(
            !is_skill_candidate_compatible(&py_test, "write unit tests", &rust_db_profile),
            "python-testing-patterns must not bypass Rust filter via 'test' substring"
        );

        let mut java_profile = ProjectLanguageProfile::default();
        java_profile.primary_languages.insert("java".to_string());
        let js = SkillItem {
            name: "javascript-patterns".to_string(),
            relative_path: "javascript-patterns/SKILL.md".to_string(),
            source: SkillSource::Embedded,
            content: String::new(),
        };
        assert!(
            !is_skill_candidate_compatible(&js, "refactor class", &java_profile),
            "javascript-patterns must not match 'java' substring"
        );

        let django = SkillItem {
            name: "django-rest".to_string(),
            relative_path: "django-rest/SKILL.md".to_string(),
            source: SkillSource::Embedded,
            content: String::new(),
        };
        let mongo = SkillItem {
            name: "mongodb-guide".to_string(),
            relative_path: "mongodb-guide/SKILL.md".to_string(),
            source: SkillSource::Embedded,
            content: String::new(),
        };
        let mut python_profile = ProjectLanguageProfile::default();
        python_profile.primary_languages.insert("python".to_string());
        assert!(
            !is_skill_candidate_compatible(&django, "add endpoint", &rust_db_profile),
            "django-rest is a Python framework and should be rejected on a Rust repo"
        );
        assert!(
            is_skill_candidate_compatible(&django, "add endpoint", &python_profile),
            "django-rest should be allowed on a Python repo"
        );
        assert!(is_skill_candidate_compatible(&mongo, "query collection", &rust_db_profile));

        let quarkus = SkillItem {
            name: "quarkus-security".to_string(),
            relative_path: "quarkus-security/SKILL.md".to_string(),
            source: SkillSource::Embedded,
            content: String::new(),
        };
        let springboot = SkillItem {
            name: "springboot-security".to_string(),
            relative_path: "springboot-security/SKILL.md".to_string(),
            source: SkillSource::Embedded,
            content: String::new(),
        };
        assert!(
            !is_skill_candidate_compatible(
                &quarkus,
                "implement jwt authentication middleware",
                &rust_db_profile
            ),
            "quarkus-security must be rejected on a Rust repo"
        );
        assert!(
            !is_skill_candidate_compatible(
                &springboot,
                "implement jwt authentication middleware",
                &rust_db_profile
            ),
            "springboot-security must be rejected on a Rust repo"
        );
        assert!(
            is_skill_candidate_compatible(
                &springboot,
                "optimize springboot jwt filter",
                &rust_db_profile
            ),
            "springboot-security should be allowed when springboot is explicitly mentioned"
        );
        assert!(is_skill_candidate_compatible(
            &quarkus,
            "implement jwt authentication middleware",
            &java_profile
        ));
        assert!(is_skill_candidate_compatible(
            &springboot,
            "implement jwt authentication middleware",
            &java_profile
        ));

        let axios = SkillItem {
            name: "axios-client".to_string(),
            relative_path: "axios-client/SKILL.md".to_string(),
            source: SkillSource::Embedded,
            content: String::new(),
        };
        assert!(
            is_skill_candidate_compatible(&axios, "fetch api", &ProjectLanguageProfile::default()),
            "axios-client must not be rejected as an iOS skill"
        );

        let jwt = SkillItem {
            name: "json-web-token-cheat-sheet".to_string(),
            relative_path: "json-web-token-cheat-sheet/SKILL.md".to_string(),
            source: SkillSource::Embedded,
            content: String::new(),
        };
        assert!(
            is_skill_candidate_compatible(
                &jwt,
                "implement jwt authentication middleware",
                &rust_db_profile
            ),
            "json-web-token-cheat-sheet must be compatible with rust_db_profile"
        );

        let dotnet = SkillItem {
            name: "dotnet-security-cheat-sheet".to_string(),
            relative_path: "dotnet-security-cheat-sheet/SKILL.md".to_string(),
            source: SkillSource::Embedded,
            content: String::new(),
        };
        let nodejs = SkillItem {
            name: "nodejs-security-cheat-sheet".to_string(),
            relative_path: "nodejs-security-cheat-sheet/SKILL.md".to_string(),
            source: SkillSource::Embedded,
            content: String::new(),
        };
        assert!(
            !is_skill_candidate_compatible(
                &dotnet,
                "implement jwt authentication middleware",
                &rust_db_profile
            ),
            "dotnet-security-cheat-sheet must be rejected on rust_db_profile"
        );
        assert!(
            !is_skill_candidate_compatible(
                &nodejs,
                "implement jwt authentication middleware",
                &rust_db_profile
            ),
            "nodejs-security-cheat-sheet must be rejected on rust_db_profile"
        );
    }

    #[test]
    fn test_keyword_fallback_ignores_english_skill_proposal_meta_queries() {
        let selector = LLMSelector::new();
        let candidates = vec![(
            0.95,
            SkillItem {
                name: "doc-coauthoring".to_string(),
                relative_path: "doc-coauthoring/SKILL.md".to_string(),
                source: SkillSource::Embedded,
                content: "---\nname: doc-coauthoring\ndescription: Structured workflow proposal and suggestion guide\nactions: [proposal, suggestion, recommendation]\nintent: Recommend workflow proposal\n---\nProposal recommendation workflow."
                    .to_string(),
            },
        )];

        for query in [
            "Fix skill proposal",
            "/goal Fix skill proposal",
            "improve skill suggestions",
            "fix skill recommendation",
        ] {
            let results = selector.keyword_fallback(query, candidates.clone(), 5);
            assert!(
                results.is_empty(),
                "Skill-proposal meta query '{}' must return empty in keyword_fallback: {:?}",
                query,
                results.iter().map(|(s, i)| (&i.name, s)).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn test_keyword_fallback_rejects_single_incidental_keyword_in_multi_term_query() {
        let selector = LLMSelector::new();
        let candidates = vec![(
            0.95,
            SkillItem {
                name: "token-card".to_string(),
                relative_path: "token-card/SKILL.md".to_string(),
                source: SkillSource::Embedded,
                content: "---\nname: token-card\ndescription: Render a token-usage stat card from local session logs and reference it in a README.\n---\nWrite a usage figure into README."
                    .to_string(),
            },
        )];

        let results = selector.keyword_fallback("Fix typo in README", candidates, 5);
        assert!(
            results.is_empty(),
            "Single incidental keyword ('README') must not trigger unrelated skills on multi-term query 'Fix typo in README': {:?}",
            results.iter().map(|(s, i)| (&i.name, s)).collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_short_tech_token_fix_ui_preserved() {
        let selector = LLMSelector::new();
        let candidates = vec![(
            0.85,
            SkillItem {
                name: "frontend-ui-design".to_string(),
                relative_path: "frontend-ui-design/SKILL.md".to_string(),
                source: SkillSource::Embedded,
                content: "---\nname: frontend-ui-design\ndescription: UI layout and component patterns\nactions: [design ui]\nintent: Build ui interfaces\n---\nUI patterns."
                    .to_string(),
            },
        )];

        let ui_results = selector.keyword_fallback("fix ui", candidates.clone(), 5);
        assert!(
            !ui_results.is_empty() && ui_results[0].1.name == "frontend-ui-design",
            "2-char tech token 'ui' in 'fix ui' must match UI skill: {:?}",
            ui_results.iter().map(|(s, i)| (&i.name, s)).collect::<Vec<_>>()
        );

        let profile = crate::catalog::language_detector::ProjectLanguageProfile::default();
        assert!(selector.rerank("Fix skill proposal", candidates, &profile, 5).is_empty());
    }

    #[test]
    fn test_frontend_domain_prompt_cues_compatible_with_backend_secondary_tech() {
        use super::super::llm_selector_filter::is_skill_candidate_compatible;
        use crate::catalog::language_detector::ProjectLanguageProfile;

        let mut rust_db_profile = ProjectLanguageProfile::default();
        rust_db_profile.primary_languages.insert("rust".to_string());
        rust_db_profile.secondary_tech.insert("database".to_string());

        let frontend_design = SkillItem {
            name: "frontend-design".to_string(),
            relative_path: "frontend-design/SKILL.md".to_string(),
            source: SkillSource::Embedded,
            content: String::new(),
        };

        assert!(is_skill_candidate_compatible(
            &frontend_design,
            "design responsive dashboard layout with dark mode",
            &rust_db_profile
        ));
        assert!(is_skill_candidate_compatible(
            &frontend_design,
            "build login page with form validation",
            &rust_db_profile
        ));
        assert!(!is_skill_candidate_compatible(
            &frontend_design,
            "optimize database index",
            &rust_db_profile
        ));
    }

    #[test]
    fn test_keyword_fallback_mixed_non_ascii_with_single_english_tech_keyword() {
        let selector = LLMSelector::new();
        let auth_candidates = vec![(
            0.80,
            SkillItem {
                name: "auth-patterns".to_string(),
                relative_path: "auth-patterns/SKILL.md".to_string(),
                source: SkillSource::Embedded,
                content: "---\nname: auth-patterns\ndescription: Authentication and login workflows\nactions: [login]\nintent: Implement login flow\n---\nLogin form and session patterns."
                    .to_string(),
            },
        )];

        let vn_results = selector.keyword_fallback(
            "xây dựng trang login cho ứng dụng",
            auth_candidates.clone(),
            5,
        );
        assert!(
            !vn_results.is_empty() && vn_results[0].1.name == "auth-patterns",
            "Mixed Vietnamese + single English tech keyword must match in keyword_fallback: {:?}",
            vn_results.iter().map(|(s, i)| (&i.name, s)).collect::<Vec<_>>()
        );

        let unrelated = vec![(
            0.95,
            SkillItem {
                name: "token-card".to_string(),
                relative_path: "token-card/SKILL.md".to_string(),
                source: SkillSource::Embedded,
                content: "---\nname: token-card\ndescription: Reference usage in README.\n---\nREADME."
                    .to_string(),
            },
        )];
        assert!(selector.keyword_fallback("Fix typo in README", unrelated, 5).is_empty());
    }
