    use super::*;
    use crate::catalog::language_detector::ProjectLanguageProfile;
    use crate::catalog::store::SkillSource;
    use super::super::llm_selector_filter::is_skill_candidate_compatible;

    fn mk_skill(name: &str, rel: &str, content: &str) -> SkillItem {
        SkillItem {
            name: name.to_string(),
            relative_path: rel.to_string(),
            source: SkillSource::Embedded,
            content: content.to_string(),
        }
    }

    #[test]
    fn test_keyword_fallback_ranking_filtering_and_meta_queries() {
        let selector = LLMSelector::new();

        // Ranking async > testing
        let ranked = selector.keyword_fallback(
            "rust async programming",
            vec![
                (0.5, mk_skill("rust-testing", "rust-testing/SKILL.md", "Testing in Rust.")),
                (0.8, mk_skill("rust-async", "rust-async/SKILL.md", "Async programming in Rust.")),
            ],
            2,
        );
        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked[0].1.name, "rust-async");

        // Generic maintenance yields 0 skills
        let maint = selector.keyword_fallback(
            "bump version to 1.6.2 and update changelog",
            vec![
                (0.4, mk_skill("prisma-patterns", "prisma-patterns/SKILL.md", "---\nname: prisma-patterns\ndescription: Prisma ORM patterns\n---\nPrisma ORM guidelines")),
                (0.4, mk_skill("hermes-imports", "hermes-imports/SKILL.md", "---\nname: hermes-imports\ndescription: Hermes operator workflows\n---\nHermes workflows")),
            ],
            5,
        );
        assert!(maint.is_empty(), "Generic maintenance task must not return irrelevant skills");

        // Domain task preserves relevant skill
        let domain = selector.keyword_fallback(
            "git rebase branch workflow",
            vec![(0.6, mk_skill("git-advanced-workflows", "git-advanced-workflows/SKILL.md", "---\nname: git-advanced-workflows\ndescription: Git workflow and branching\nactions: [rebase, merge, branch]\n---\nGit branching and rebase guidelines"))],
            5,
        );
        assert_eq!(domain.len(), 1);
        assert_eq!(domain[0].1.name, "git-advanced-workflows");

        // English skill-proposal meta queries ignored
        let proposal_cands = vec![(0.95, mk_skill("doc-coauthoring", "doc-coauthoring/SKILL.md", "---\nname: doc-coauthoring\ndescription: Structured workflow proposal and suggestion guide\nactions: [proposal, suggestion, recommendation]\nintent: Recommend workflow proposal\n---\nProposal recommendation workflow."))];
        for query in ["Fix skill proposal", "/goal Fix skill proposal", "improve skill suggestions", "fix skill recommendation"] {
            assert!(selector.keyword_fallback(query, proposal_cands.clone(), 5).is_empty(), "Meta query '{query}' must return empty");
        }

        // Single incidental keyword rejected in multi-term query
        let readme_cand = vec![(0.95, mk_skill("token-card", "token-card/SKILL.md", "---\nname: token-card\ndescription: Render a token-usage stat card from local session logs and reference it in a README.\n---\nWrite a usage figure into README."))];
        assert!(selector.keyword_fallback("Fix typo in README", readme_cand, 5).is_empty());

        // Cross-Encoder blend rejects low CE unless rescued by strong vector cosine
        assert!(blend_ce_and_cosine(0.24, 0.61).is_none());
        assert!(blend_ce_and_cosine(0.11, 1.0).is_none());
        assert!(blend_ce_and_cosine(0.01, 0.99).is_none());
        assert!(blend_ce_and_cosine(f32::NAN, 0.99).is_none());
        assert!(blend_ce_and_cosine(0.15, f32::NAN).is_none());
        assert!(blend_ce_and_cosine(0.15, 0.45).is_none());
        assert!((blend_ce_and_cosine(0.15, 0.65).unwrap() - 0.30).abs() < 1e-5);
        assert!((blend_ce_and_cosine(0.24, 1.0).unwrap() - 0.468).abs() < 1e-5);
        assert!((blend_ce_and_cosine(0.30, 0.10).unwrap() - 0.24).abs() < 1e-5);
        assert!((blend_ce_and_cosine(0.50, 0.80).unwrap() - 0.59).abs() < 1e-5);
        assert!((blend_ce_and_cosine(0.80, 0.90).unwrap() - 0.83).abs() < 1e-5);

        // Keyword fallback calibration stays strictly monotonic and below 1.0
        let s1 = calibrate_keyword_score(0.90);
        let s2 = calibrate_keyword_score(1.50);
        let s3 = calibrate_keyword_score(2.80);
        assert!(0.70 < s1 && s1 < s2 && s2 < s3 && s3 < 1.0, "got {s1}, {s2}, {s3}");
        assert_eq!(calibrate_keyword_score(f32::NAN), 0.0);

        // Word-prefix boundary in keyword_fallback rejects mid-word substring matches (e.g. "token" inside "subtokenizer")
        let substr_cand = vec![(0.80, mk_skill("subtokenizer-ops", "subtokenizer-ops/SKILL.md", "---\nname: subtokenizer-ops\nactions: [subtokenizer]\nintent: subtokenizer pipeline\n---\nSubtokenizer ops."))];
        assert!(selector.keyword_fallback("validate token", substr_cand, 5).is_empty());

        // Short 2-char tech token 'ui' preserved
        let ui_cands = vec![(0.85, mk_skill("frontend-ui-design", "frontend-ui-design/SKILL.md", "---\nname: frontend-ui-design\ndescription: UI layout and component patterns\nactions: [design ui]\nintent: Build ui interfaces\n---\nUI patterns."))];
        let ui_res = selector.keyword_fallback("fix ui", ui_cands.clone(), 5);
        assert!(!ui_res.is_empty() && ui_res[0].1.name == "frontend-ui-design");
        assert!(selector.rerank("Fix skill proposal", ui_cands, &ProjectLanguageProfile::default(), 5).is_empty());

        // Mixed non-ASCII with single English tech keyword preserved
        let auth_cands = vec![(0.80, mk_skill("auth-patterns", "auth-patterns/SKILL.md", "---\nname: auth-patterns\ndescription: Authentication and login workflows\nactions: [login]\nintent: Implement login flow\n---\nLogin form and session patterns."))];
        let vn_res = selector.keyword_fallback("xây dựng trang login cho ứng dụng", auth_cands, 5);
        assert!(!vn_res.is_empty() && vn_res[0].1.name == "auth-patterns");
    }

    #[test]
    fn test_rerank_non_ascii_language_filter_and_inflated_score_guards() {
        let selector = LLMSelector::new();

        assert!(!query_contains_non_ascii_alpha("optimize rust async code 123"));
        assert!(!query_contains_non_ascii_alpha("src/main.rs -> cargo test --all"));
        assert!(query_contains_non_ascii_alpha("tối ưu hiệu năng rust"));
        assert!(query_contains_non_ascii_alpha("fix bug đăng nhập"));
        assert!(query_contains_non_ascii_alpha("認証フローを修正"));

        // Language-aware filtering
        let mut rust_profile = ProjectLanguageProfile::default();
        rust_profile.primary_languages.insert("rust".to_string());
        let lang_res = selector.rerank(
            "optimize code",
            vec![
                (0.8, mk_skill("python-fastapi-guide", "skills/python-fastapi/SKILL.md", "FastAPI guidelines")),
                (0.8, mk_skill("rust-best-practices", "skills/rust-best-practices/SKILL.md", "Rust coding guidelines to optimize code and performance.")),
            ],
            &rust_profile,
            5,
        );
        assert_eq!(lang_res.len(), 1);
        assert_eq!(lang_res[0].1.name, "rust-best-practices");

        // Non-ASCII stopword query returns empty even with inflated score
        let empty_prof = ProjectLanguageProfile::default();
        let vn_stop = selector.rerank(
            "Sửa lại đề xuất của 'select_skill' nếu không có skill nào liên quan đến action thì hoàn toàn không gợi ý lên, tránh làm phiền user.",
            vec![(0.97, mk_skill("skill-stocktake", "skill-stocktake/SKILL.md", "---\nname: skill-stocktake\ndescription: Audit installed skills.\n---\nAudit skills."))],
            &empty_prof,
            5,
        );
        assert!(vn_stop.is_empty());

        // Inflated irrelevant candidates must not bypass reranking
        let inflated = selector.rerank(
            "Fix skill proposal",
            vec![
                (0.96, mk_skill("codehealth-mcp", "codehealth-mcp/SKILL.md", "---\nname: codehealth-mcp\ndescription: Real-time structural Code Health via CodeScene.\n---\nCodeScene diagnostics.")),
                (0.93, mk_skill("blueprint", "blueprint/SKILL.md", "---\nname: blueprint\ndescription: Turn an objective into a step-by-step execution plan.\n---\nPlan objective.")),
                (0.92, mk_skill("planning-and-task-breakdown", "planning-and-task-breakdown/SKILL.md", "---\nname: planning-and-task-breakdown\ndescription: Breaks work into ordered tasks.\n---\nTask breakdown.")),
            ],
            &empty_prof,
            6,
        );
        assert!(inflated.is_empty());
    }

    #[test]
    fn test_language_domain_and_frontend_cue_compatibility() {
        let mut rust_db = ProjectLanguageProfile::default();
        rust_db.primary_languages.insert("rust".to_string());
        rust_db.secondary_tech.insert("database".to_string());
        let mut java = ProjectLanguageProfile::default();
        java.primary_languages.insert("java".to_string());
        let mut python = ProjectLanguageProfile::default();
        python.primary_languages.insert("python".to_string());
        let empty = ProjectLanguageProfile::default();

        let skill = |n: &str| mk_skill(n, &format!("{n}/SKILL.md"), "");
        assert!(!is_skill_candidate_compatible(&skill("docker-patterns"), "optimize query", &rust_db));
        assert!(!is_skill_candidate_compatible(&skill("python-testing-patterns"), "write unit tests", &rust_db));
        assert!(!is_skill_candidate_compatible(&skill("javascript-patterns"), "refactor class", &java));
        assert!(!is_skill_candidate_compatible(&skill("django-rest"), "add endpoint", &rust_db));
        assert!(is_skill_candidate_compatible(&skill("django-rest"), "add endpoint", &python));
        assert!(is_skill_candidate_compatible(&skill("mongodb-guide"), "query collection", &rust_db));
        assert!(!is_skill_candidate_compatible(&skill("quarkus-security"), "implement jwt authentication middleware", &rust_db));
        assert!(!is_skill_candidate_compatible(&skill("springboot-security"), "implement jwt authentication middleware", &rust_db));
        assert!(is_skill_candidate_compatible(&skill("springboot-security"), "optimize springboot jwt filter", &rust_db));
        assert!(is_skill_candidate_compatible(&skill("quarkus-security"), "implement jwt authentication middleware", &java));
        assert!(is_skill_candidate_compatible(&skill("springboot-security"), "implement jwt authentication middleware", &java));
        assert!(is_skill_candidate_compatible(&skill("axios-client"), "fetch api", &empty));
        assert!(is_skill_candidate_compatible(&skill("json-web-token-cheat-sheet"), "implement jwt authentication middleware", &rust_db));
        assert!(!is_skill_candidate_compatible(&skill("dotnet-security-cheat-sheet"), "implement jwt authentication middleware", &rust_db));
        assert!(!is_skill_candidate_compatible(&skill("nodejs-security-cheat-sheet"), "implement jwt authentication middleware", &rust_db));

        // Frontend prompt cues compatible with backend secondary tech
        let fe = skill("frontend-design");
        assert!(is_skill_candidate_compatible(&fe, "design responsive dashboard layout with dark mode", &rust_db));
        assert!(is_skill_candidate_compatible(&fe, "build login page with form validation", &rust_db));
        assert!(!is_skill_candidate_compatible(&fe, "optimize database index", &rust_db));
    }

    #[test]
    fn test_skill_rerank_logit_shift_preserves_int8_and_blocks_noise() {
        // Positive-regime logits stay untouched (0.0).
        assert_eq!(
            compute_skill_rerank_logit_shift(&[1.5, -4.0, -9.0], &[0.55, 0.40, 0.25]),
            0.0
        );
        assert_eq!(
            compute_skill_rerank_logit_shift(&[0.0, -5.0, -9.0], &[0.55, 0.40, 0.25]),
            0.0
        );

        // Negative-regime real hit (e.g. bge-reranker-large on accessibility): shifts max to 0.0.
        let shift = compute_skill_rerank_logit_shift(
            &[-3.91, -9.10, -9.48],
            &[0.55, 0.35, 0.22],
        );
        assert!((shift - (-3.91)).abs() < 1e-5, "got {shift}");

        // Irrelevant maintenance noise stays below floor and/or cosine guard.
        assert_eq!(
            compute_skill_rerank_logit_shift(&[-6.23, -9.40, -9.48], &[0.48, 0.30, 0.20]),
            0.0
        );
        // Low cosine (< 0.50) blocks shift even when logit is above floor.
        assert_eq!(
            compute_skill_rerank_logit_shift(&[-3.0, -8.5, -9.2], &[0.49, 0.30, 0.20]),
            0.0
        );
        // Narrow median gap (< 3.5) blocks shift.
        assert_eq!(
            compute_skill_rerank_logit_shift(&[-3.0, -6.0, -7.5], &[0.60, 0.50, 0.40]),
            0.0
        );
        // Mismatched lengths, too short, and non-finite guards return 0.0.
        assert_eq!(compute_skill_rerank_logit_shift(&[-3.0, -9.0], &[0.60, 0.30]), 0.0);
        assert_eq!(compute_skill_rerank_logit_shift(&[-3.0, -9.0, -9.5], &[0.60, 0.30]), 0.0);
        assert_eq!(
            compute_skill_rerank_logit_shift(&[f32::NAN, -3.5, -9.2], &[0.60, 0.55, 0.20]),
            0.0
        );
        assert_eq!(
            compute_skill_rerank_logit_shift(&[-3.5, -9.2, -9.5], &[f32::NAN, 0.30, 0.20]),
            0.0
        );
    }
