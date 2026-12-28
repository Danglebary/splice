#[cfg(test)]
mod support {
    use std::path::Path;

    pub fn read(relative: &str) -> String {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let path = root.join(relative);
        std::fs::read_to_string(path).unwrap()
    }

    pub fn scripts(markdown: &str) -> Vec<String> {
        let mut scripts = Vec::new();
        for block in markdown.split("```").skip(1).step_by(2) {
            let body = block.split_once('\n').map_or("", |(_, rest)| rest);
            if let Some((_, after_opener)) = body.split_once("<<'EOF'") {
                let after_opener_line = after_opener.split_once('\n').map_or("", |(_, rest)| rest);
                let script = after_opener_line.split("\nEOF").next().unwrap();
                scripts.push(format!("{script}\n"));
            } else if body.starts_with("===") {
                scripts.push(body.to_owned());
            } else if body.starts_with("@@") {
                scripts.push(format!("=== example\n{body}"));
            }
        }
        scripts
    }
}

mod given_the_plugin_manifest {
    use super::support::read;

    #[test]
    fn when_read_then_its_version_is_the_crate_version() {
        let manifest: serde_json::Value =
            serde_json::from_str(&read("claude-code/splice/.claude-plugin/plugin.json")).unwrap();

        assert_eq!(manifest["version"], env!("CARGO_PKG_VERSION"));
    }
}

mod given_the_skill {
    use super::support::{read, scripts};

    #[test]
    fn when_its_examples_are_parsed_then_every_one_is_a_valid_script() {
        let examples = scripts(&read("claude-code/splice/skills/splice/SKILL.md"));

        assert!(
            examples.len() >= 6,
            "the skill shows its patterns as scripts"
        );
        for example in &examples {
            assert!(splice::script::parse(example).is_ok(), "{example}");
        }
    }
}

mod given_the_readme {
    use super::support::{read, scripts};

    #[test]
    fn when_its_examples_are_parsed_then_every_one_is_a_valid_script() {
        let examples = scripts(&read("README.md"));

        assert!(!examples.is_empty(), "the README shows a script");
        for example in &examples {
            assert!(splice::script::parse(example).is_ok(), "{example}");
        }
    }
}

#[cfg(test)]
mod given_the_subagent_briefing {
    use std::collections::BTreeMap;

    use splice_cli::guard::{self, Verdict};
    use splice_cli::report::SUBAGENT_BRIEF;

    use super::support::scripts;

    fn briefed_between(start: &str, end: &str) -> &'static str {
        let (_, after_start) = SUBAGENT_BRIEF.split_once(start).unwrap();
        let (between, _) = after_start.split_once(end).unwrap();
        between
    }

    fn accepts(claim: &str, match_count: usize, declared_count: usize) -> bool {
        match claim {
            "exactly once" => match_count == 1,
            "exactly N times" => match_count == declared_count,
            "at least once" => match_count >= 1,
            other => panic!("the briefing says a hunk matches {other:?}"),
        }
    }

    #[test]
    fn when_its_example_is_parsed_then_it_is_a_valid_script() {
        let examples = scripts(SUBAGENT_BRIEF);

        assert_eq!(examples.len(), 1, "the briefing shows one script");
        for example in &examples {
            assert!(splice::script::parse(example).is_ok(), "{example}");
        }
    }

    #[test]
    fn when_each_header_it_lists_is_planned_then_it_takes_the_match_counts_the_briefing_says() {
        let declared_count = 2;
        let listed: Vec<(&str, &str)> = SUBAGENT_BRIEF
            .lines()
            .filter_map(|line| line.strip_prefix("- `@@"))
            .map(|rest| rest.split_once("`: ").unwrap())
            .collect();
        let headers: Vec<&str> = listed.iter().map(|(header, _)| *header).collect();

        assert_eq!(headers, ["", " count N", " all"]);
        for (header, claim) in listed {
            let filled = header.replace('N', &declared_count.to_string());
            let text = format!("=== f\n@@{filled}\n-old\n+new\n");
            let script = splice::script::parse(&text).unwrap();
            for match_count in 0..=3 {
                let original = format!("kept\n{}", "old\n".repeat(match_count));
                let changed = format!("kept\n{}", "new\n".repeat(match_count));
                let texts = BTreeMap::from([("f", Some(original.as_str()))]);

                let planned = script.plan(&texts);

                let accepted = accepts(claim, match_count, declared_count);
                assert_eq!(planned.is_ok(), accepted, "`@@{header}` over {match_count}");
                if let Ok(plan) = planned {
                    assert_eq!(plan.texts()["f"], changed);
                }
            }
        }
    }

    #[test]
    fn when_the_edits_it_says_are_blocked_are_judged_then_each_is_denied() {
        let cases: [(&str, &[&str]); 6] = [
            ("`sed -i`", &["sed -i s/a/b/ f"]),
            ("`perl -i`", &["perl -i -pe s/a/b/ f"]),
            ("`awk -i inplace`", &["awk -i inplace 1 f"]),
            ("`sponge`", &["sort f | sponge f"]),
            (
                "Python or Node code in the command or in a script it writes and runs",
                &[
                    "python3 -c 'open(\"f\", \"w\").write(\"x\")'",
                    "node -e 'fs.writeFileSync(\"f\", \"x\")'",
                    "cat > e.py <<'END'\nopen(\"f\", \"w\").write(\"x\")\nEND\npython3 e.py",
                    "cat > e.js <<'END'\nfs.writeFileSync(\"f\", \"x\")\nEND\nnode e.js",
                ],
            ),
            (
                "a rewrite moved over the original",
                &["sort f > g && mv g f"],
            ),
        ];
        let briefed: Vec<&str> = briefed_between("edits a file through ", ". ")
            .split(", ")
            .map(|form| form.strip_prefix("or ").unwrap_or(form))
            .collect();
        let covered: Vec<&str> = cases.iter().map(|(form, _)| *form).collect();

        assert_eq!(briefed, covered);
        for (form, commands) in cases {
            for command in commands {
                let verdict = guard::verdict(command);
                assert!(matches!(verdict, Verdict::Deny(_)), "{form}: {command}");
            }
        }
    }

    #[test]
    fn when_the_edits_it_says_are_let_through_are_judged_then_each_is_allowed() {
        let forms: Vec<&str> = briefed_between("It lets ", " through where ")
            .split(" and ")
            .collect();
        let tools: Vec<&str> = briefed_between(" through where ", " makes the text")
            .split(" or ")
            .collect();

        assert_eq!(forms, ["`sponge`", "the move"]);
        assert_eq!(tools, ["`jq`", "`yq`"]);
        for tool in tools {
            let program = tool.trim_matches('`');
            let sponged = format!("{program} .a f | sponge f");
            let moved = format!("{program} .a f > g && mv g f");

            assert_eq!(guard::verdict(&sponged), Verdict::Allow, "{sponged}");
            assert_eq!(guard::verdict(&moved), Verdict::Allow, "{moved}");
        }
    }
}

#[cfg(test)]
mod given_the_plugin_hooks {
    use splice_cli::cli::{self, Command};

    use super::support::read;

    #[test]
    fn when_read_then_each_event_runs_the_command_that_answers_it() {
        let file: serde_json::Value =
            serde_json::from_str(&read("claude-code/splice/hooks/hooks.json")).unwrap();
        let mut declared = Vec::new();
        for (event, groups) in file["hooks"].as_object().unwrap() {
            for group in groups.as_array().unwrap() {
                for hook in group["hooks"].as_array().unwrap() {
                    let line = hook["command"].as_str().unwrap();
                    let arguments = line.strip_prefix("splice ").unwrap();
                    let words: Vec<String> = arguments.split(' ').map(str::to_owned).collect();
                    let command = cli::parse_arguments(&words);
                    declared.push((event.as_str(), group["matcher"].as_str(), command));
                }
            }
        }

        assert_eq!(
            declared,
            [
                ("PreToolUse", Some("Bash"), Ok(Command::Guard)),
                ("SubagentStart", None, Ok(Command::Brief)),
            ]
        );
    }
}
