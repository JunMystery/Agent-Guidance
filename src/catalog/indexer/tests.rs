use super::document::SkillSemanticDocument;

#[test]
fn test_extract_semantic_doc_cheatsheet_and_false_positive_guards() {
    let sample = r#"---
name: agent-eval
description: Head-to-head comparison of coding agents with pass rate, cost, time, and consistency metrics. Use when choosing between coding agents.
license: MIT
tools: Read, Write, Edit, Bash
---

# Agent Eval Skill

A lightweight CLI tool for comparing coding agents.

## When to Activate

- Comparing coding agents (Claude Code, Aider, Codex) on custom tasks
- Measuring agent performance before adopting a new model
- Running regression checks on agent setups

## Core Concepts

### YAML Task Definitions
Define tasks declaratively with judge criteria.
"#;
    let doc = SkillSemanticDocument::extract("agent-eval", sample);
    assert_eq!(doc.name, "agent-eval");
    assert!(doc.intent.contains("Head-to-head comparison") && !doc.triggers.is_empty() && !doc.micro_rules.is_empty());
    assert!(doc.action_triggers.contains(&"eval".to_string()) || doc.action_triggers.contains(&"agent".to_string()));
    let passage = doc.to_passage(1500);
    assert!(passage.contains("Skill: agent-eval") && passage.contains("Intent:") && passage.contains("Key Rules:"));

    let cs = SkillSemanticDocument::extract(
        "sql-injection-prevention-cheat-sheet",
        "# SQL Injection Prevention Cheat Sheet\n\nDefense in depth against SQL injection attacks in web applications.\n\n## Primary Defenses\n- Use Parameterized Queries\n- Use Stored Procedures\n- Allow-list Input Validation\n",
    );
    assert_eq!(cs.name, "sql-injection-prevention-cheat-sheet");
    assert!(cs.file_patterns.contains(&"*.sql".to_string()) && !cs.micro_rules.is_empty());
    assert!(cs.action_triggers.contains(&"query".to_string()) || cs.action_triggers.contains(&"database".to_string()));

    let fp = SkillSemanticDocument::extract(
        "django-catalog-format",
        "---\nname: django-catalog-format\ndescription: Improve format and logic feedback for rapid catalog views.\n---\n# Django Catalog\n",
    );
    assert!(fp.file_patterns.contains(&"*.py".to_string()) && !fp.file_patterns.contains(&"*.go".to_string()));
    for bad in ["orm", "telemetry", "database", "endpoint"] {
        assert!(!fp.action_triggers.contains(&bad.to_string()), "false positive trigger: {bad}");
    }
    let go_doc = SkillSemanticDocument::extract(
        "go-orm-logging",
        "---\nname: go-orm-logging\ndescription: Structured logging and ORM db queries for API endpoints.\n---\n",
    );
    assert!(go_doc.file_patterns.contains(&"*.go".to_string()));
    for ok in ["orm", "telemetry", "database", "endpoint"] {
        assert!(go_doc.action_triggers.contains(&ok.to_string()), "missing trigger: {ok}");
    }
}
