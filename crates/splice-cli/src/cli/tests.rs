use super::*;

fn parsed(words: &[&str]) -> Result<Command, UsageFault> {
    let arguments: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    parse_arguments(&arguments)
}

mod given_no_subcommand {
    use super::*;

    #[test]
    fn when_parsed_holding_no_argument_then_it_applies_from_stdin_quietly() {
        assert_eq!(parsed(&[]), Ok(Command::Apply(Options::default())));
    }

    #[test]
    fn when_parsed_holding_diff_and_a_script_path_then_both_are_set() {
        let options = Options {
            diff: true,
            dry_run: false,
            script: Some("edits.splice".to_owned()),
        };

        assert_eq!(
            parsed(&["--diff", "--script", "edits.splice"]),
            Ok(Command::Apply(options))
        );
    }

    #[test]
    fn when_parsed_holding_script_without_a_path_then_it_is_refused() {
        assert_eq!(
            parsed(&["--script"]),
            Err(UsageFault::MissingValue("--script".to_owned()))
        );
    }

    #[test]
    fn when_parsed_holding_a_dash_as_the_script_path_then_the_script_is_read_from_stdin() {
        assert_eq!(
            parsed(&["--script", "-"]),
            Ok(Command::Apply(Options::default()))
        );
    }

    #[test]
    fn when_parsed_holding_an_unknown_flag_then_it_is_refused() {
        assert_eq!(
            parsed(&["-i"]),
            Err(UsageFault::UnknownArgument("-i".to_owned()))
        );
    }

    #[test]
    fn when_parsed_holding_expect_fail_then_it_is_refused_outside_try() {
        assert_eq!(
            parsed(&["--expect-fail"]),
            Err(UsageFault::ExpectFailureOutsideTry)
        );
    }
}

mod given_the_try_subcommand {
    use super::*;

    #[test]
    fn when_parsed_with_a_program_after_the_separator_then_the_program_keeps_its_own_flags() {
        let command = parsed(&["try", "--expect-fail", "--", "cargo", "test", "--quiet"]);

        assert_eq!(
            command,
            Ok(Command::Try {
                options: Options::default(),
                expect_failure: true,
                program: vec!["cargo".to_owned(), "test".to_owned(), "--quiet".to_owned()],
            })
        );
    }

    #[test]
    fn when_parsed_without_a_program_then_it_is_refused() {
        assert_eq!(parsed(&["try", "--"]), Err(UsageFault::MissingProgram));
    }

    #[test]
    fn when_parsed_holding_dry_run_then_it_is_refused() {
        assert_eq!(
            parsed(&["try", "--dry-run", "--", "true"]),
            Err(UsageFault::DryRunUnderTry)
        );
    }
}

mod given_the_brief_subcommand {
    use super::*;

    #[test]
    fn when_parsed_alone_then_it_is_the_subagent_hook_command() {
        assert_eq!(parsed(&["brief"]), Ok(Command::Brief));
    }

    #[test]
    fn when_parsed_holding_an_argument_then_it_is_refused() {
        assert_eq!(
            parsed(&["brief", "Explore"]),
            Err(UsageFault::BriefArgument("Explore".to_owned()))
        );
    }
}

mod given_the_plugin_hooks {
    use super::*;

    const HOOKS: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../claude-code/splice/hooks/hooks.json"
    );

    #[test]
    fn when_read_then_each_event_runs_the_command_that_answers_it() {
        let text = std::fs::read_to_string(HOOKS).unwrap();
        let file: serde_json::Value = serde_json::from_str(&text).unwrap();
        let mut declared = Vec::new();
        for (event, groups) in file["hooks"].as_object().unwrap() {
            for group in groups.as_array().unwrap() {
                for hook in group["hooks"].as_array().unwrap() {
                    let line = hook["command"].as_str().unwrap();
                    let arguments = line.strip_prefix("splice ").unwrap();
                    let words: Vec<&str> = arguments.split(' ').collect();
                    let command = parsed(&words);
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
