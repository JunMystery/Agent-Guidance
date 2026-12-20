#[cfg(test)]
mod tests {
    use crate::mcp::templates::{TargetClient, get_client_enforcer_skill, get_client_rules};

    #[test]
    fn test_client_rules_isolation() {
        let cases: &[(TargetClient, &[&str], &[&str], Option<(&[&str], &[&str])>)] = &[
            (
                TargetClient::VSCodeCopilot,
                &["textSearch", "readFile"],
                &["view_file", "codebase_search"],
                Some((&["textSearch"], &["view_file"])),
            ),
            (
                TargetClient::Cursor,
                &["codebase_search", "read_file"],
                &["textSearch", "view_file"],
                Some((&["codebase_search"], &["textSearch"])),
            ),
            (
                TargetClient::ChatGptCodex,
                &["python scripts"],
                &["textSearch", "view_file", "codebase_search"],
                None,
            ),
            (
                TargetClient::Antigravity,
                &["view_file", "grep_search"],
                &["textSearch", "codebase_search"],
                None,
            ),
        ];

        for (client, must_have, must_not, skill_check) in cases {
            let rules = get_client_rules(*client);
            for pat in *must_have {
                assert!(rules.contains(pat), "{client:?} rules missing {pat:?}");
            }
            for pat in *must_not {
                assert!(!rules.contains(pat), "{client:?} rules leaked {pat:?}");
            }
            if let Some((s_have, s_not)) = skill_check {
                let skill = get_client_enforcer_skill(*client);
                for pat in *s_have {
                    assert!(skill.contains(pat), "{client:?} skill missing {pat:?}");
                }
                for pat in *s_not {
                    assert!(!skill.contains(pat), "{client:?} skill leaked {pat:?}");
                }
            }
        }
    }
}
