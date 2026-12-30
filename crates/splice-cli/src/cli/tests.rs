use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::path::Path;

use super::*;

const SHELL_LANGUAGES: [&str; 2] = ["sh", "bash"];
const COMMAND_SEPARATORS: [char; 6] = [';', '|', '&', '(', ')', '`'];
const REDIRECTIONS: [char; 2] = ['<', '>'];
const WORDS_BEFORE_A_COMMAND: [&str; 10] = [
    "$", "!", "do", "else", "env", "if", "then", "time", "while", "xargs",
];

fn parsed(words: &[&str]) -> Answer {
    let mut arguments = vec![OsString::from(TOOL)];
    arguments.extend(words.iter().map(OsString::from));
    answer(&arguments)
}

fn run(command: Command) -> Answer {
    Answer::Run { command }
}

fn refusal(words: &[&str]) -> String {
    match parsed(words) {
        Answer::Usage { text } => text,
        other => panic!("{words:?} is not refused: {other:?}"),
    }
}

fn help(words: &[&str]) -> String {
    match parsed(words) {
        Answer::Display { text } => text,
        other => panic!("{words:?} prints no help: {other:?}"),
    }
}

const fn from_stdin() -> Options {
    Options {
        diff: false,
        script: ScriptSource::StandardInput,
    }
}

fn from_file(path: &str) -> Options {
    Options {
        diff: false,
        script: ScriptSource::File(PathBuf::from(path)),
    }
}

const fn applied(options: Options) -> Command {
    Command::Apply(Apply {
        options,
        dry_run: false,
    })
}

fn tried(program: &[&str]) -> Command {
    Command::Try(Try {
        options: from_stdin(),
        expect_fail: false,
        program: program.iter().map(OsString::from).collect(),
    })
}

mod given_no_subcommand {
    use super::*;

    #[test]
    fn when_parsed_holding_no_argument_then_it_applies_from_stdin_quietly() {
        assert_eq!(parsed(&[]), run(applied(from_stdin())));
    }

    #[test]
    fn when_parsed_holding_diff_and_a_script_path_then_both_are_set() {
        let options = Options {
            diff: true,
            ..from_file("edits.splice")
        };

        assert_eq!(
            parsed(&["--diff", "--script", "edits.splice"]),
            run(applied(options))
        );
    }

    #[test]
    fn when_parsed_holding_script_without_a_path_then_it_is_refused() {
        assert!(refusal(&["--script"]).contains("--script"));
    }

    #[test]
    fn when_parsed_holding_a_dash_as_the_script_path_then_the_script_is_read_from_stdin() {
        assert_eq!(parsed(&["--script", "-"]), run(applied(from_stdin())));
    }

    #[test]
    fn when_parsed_holding_the_script_path_after_an_equals_sign_then_it_is_set() {
        assert_eq!(
            parsed(&["--script=edits.splice"]),
            run(applied(from_file("edits.splice")))
        );
    }

    #[test]
    fn when_parsed_holding_a_script_path_that_starts_with_a_hyphen_then_it_is_a_path() {
        assert_eq!(
            parsed(&["--script", "--diff"]),
            run(applied(from_file("--diff")))
        );
    }

    #[test]
    fn when_parsed_holding_an_option_twice_then_the_last_one_counts() {
        let options = Options {
            diff: true,
            ..from_file("last.splice")
        };

        assert_eq!(
            parsed(&[
                "--diff",
                "--script",
                "first.splice",
                "--diff",
                "--script",
                "last.splice"
            ]),
            run(applied(options))
        );
    }

    #[test]
    fn when_parsed_holding_an_unknown_flag_then_it_is_refused() {
        assert!(refusal(&["-i"]).contains("'-i'"));
    }

    #[test]
    fn when_parsed_holding_a_file_then_it_is_refused() {
        assert!(refusal(&["src/lib.rs"]).contains("'src/lib.rs'"));
    }

    #[test]
    fn when_parsed_holding_expect_fail_then_it_is_refused_outside_try() {
        assert!(refusal(&["--expect-fail"]).contains("--expect-fail"));
    }
}

mod given_the_try_subcommand {
    use super::*;

    #[test]
    fn when_parsed_with_a_program_after_the_separator_then_the_program_keeps_its_own_flags() {
        let command = parsed(&["try", "--expect-fail", "--", "cargo", "test", "--quiet"]);

        let expected = Command::Try(Try {
            options: from_stdin(),
            expect_fail: true,
            program: ["cargo", "test", "--quiet"].map(OsString::from).to_vec(),
        });
        assert_eq!(command, run(expected));
    }

    #[test]
    fn when_parsed_with_a_second_separator_then_the_program_keeps_it() {
        assert_eq!(
            parsed(&["try", "--", "cargo", "test", "--", "--nocapture"]),
            run(tried(&["cargo", "test", "--", "--nocapture"]))
        );
    }

    #[test]
    fn when_parsed_with_an_argument_that_is_not_utf_8_then_the_program_keeps_it() {
        let argument = OsString::from_vec(vec![b'f', 0xff]);
        let words = ["splice", "try", "--", "cat"].map(OsString::from);
        let mut arguments = words.to_vec();
        arguments.push(argument.clone());

        let expected = Command::Try(Try {
            options: from_stdin(),
            expect_fail: false,
            program: vec![OsString::from("cat"), argument],
        });
        assert_eq!(answer(&arguments), run(expected));
    }

    #[test]
    fn when_parsed_without_a_program_then_it_is_refused() {
        assert!(refusal(&["try", "--"]).contains("COMMAND"));
    }

    #[test]
    fn when_parsed_with_a_program_and_no_separator_then_it_is_refused() {
        assert!(refusal(&["try", "cargo", "test"]).contains("'cargo'"));
    }

    #[test]
    fn when_parsed_holding_dry_run_then_it_is_refused() {
        assert!(refusal(&["try", "--dry-run", "--", "true"]).contains("--dry-run"));
    }

    #[test]
    fn when_parsed_after_an_option_then_it_is_refused() {
        assert!(refusal(&["--diff", "try", "--", "true"]).contains("--diff"));
    }
}

mod given_a_hook_subcommand {
    use super::*;

    #[test]
    fn when_parsed_alone_then_it_is_the_command_of_its_hook() {
        assert_eq!(parsed(&["guard"]), run(Command::Guard));
        assert_eq!(parsed(&["brief"]), run(Command::Brief));
    }

    #[test]
    fn when_parsed_holding_an_argument_then_it_is_refused() {
        assert!(refusal(&["guard", "Bash"]).contains("'Bash'"));
        assert!(refusal(&["brief", "Explore"]).contains("'Explore'"));
    }
}

mod given_a_request_for_help {
    use super::*;

    #[test]
    fn when_parsed_at_the_root_then_the_grammar_stands_below_the_usage() {
        for words in [["--help"], ["-h"], ["help"]] {
            let text = help(&words);
            let (above, _) = text.split_once(report::GRAMMAR.trim_end()).unwrap();

            assert!(above.contains("Usage: splice"), "{words:?}: {above}");
        }
    }

    #[test]
    fn when_parsed_under_try_then_its_own_usage_is_printed() {
        for words in [["try", "--help"], ["help", "try"]] {
            let text = help(&words);

            assert!(text.contains("Usage: splice try"), "{words:?}: {text}");
            assert!(text.contains("--expect-fail"), "{words:?}: {text}");
        }
    }
}

mod given_the_plugin_hooks {
    use super::*;

    const HOOK_SECONDS_MAX: u64 = 10;
    const HOOKS: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../claude-code/splice/hooks/hooks.json"
    );

    fn hooks() -> serde_json::Value {
        let text = fs::read_to_string(HOOKS).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn when_read_then_each_event_runs_the_command_that_answers_it() {
        let file = hooks();
        let mut declared = Vec::new();
        for (event, groups) in file["hooks"].as_object().unwrap() {
            for group in groups.as_array().unwrap() {
                for hook in group["hooks"].as_array().unwrap() {
                    let line = hook["command"].as_str().unwrap();
                    let Some(arguments) = line.strip_prefix("splice ") else {
                        continue;
                    };
                    let words: Vec<&str> = arguments.split(' ').collect();
                    let command = parsed(&words);
                    declared.push((event.as_str(), group["matcher"].as_str(), command));
                }
            }
        }

        assert_eq!(
            declared,
            [
                ("PreToolUse", Some("Bash"), run(Command::Guard)),
                ("SubagentStart", None, run(Command::Brief)),
            ]
        );
    }

    #[test]
    fn when_the_guard_is_slow_or_missing_then_the_call_it_judges_goes_ahead() {
        let file = hooks();
        let guard = &file["hooks"]["PreToolUse"][0]["hooks"][0];

        assert_eq!(guard["onFailure"], "continue");
    }

    #[test]
    fn when_read_then_none_may_hold_a_session_up_for_long() {
        let file = hooks();
        for groups in file["hooks"].as_object().unwrap().values() {
            for group in groups.as_array().unwrap() {
                for hook in group["hooks"].as_array().unwrap() {
                    let seconds = hook["timeout"].as_u64().unwrap();
                    assert!(seconds <= HOOK_SECONDS_MAX, "{hook}");
                }
            }
        }
    }
}

fn documents() -> Vec<PathBuf> {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let mut documents = vec![
        root.join("README.md"),
        root.join("crates/splice-cli/src/hook/briefing.md"),
    ];
    let skills = root.join("claude-code").join(TOOL).join("skills");
    for entry in fs::read_dir(skills).unwrap() {
        let folder = entry.unwrap().path();
        documents.push(folder.join("SKILL.md"));
    }
    documents
}

fn shown_commands(markdown: &str) -> Vec<String> {
    let mut commands = Vec::new();
    for block in markdown.split("```").skip(1).step_by(2) {
        let (language, script) = block.split_once('\n').unwrap_or_default();
        if SHELL_LANGUAGES.contains(&language) {
            let joined = script.replace("\\\n", " ");
            for line in joined.lines() {
                commands.extend(commands_in(line));
            }
        }
    }
    commands
}

fn commands_in(line: &str) -> Vec<String> {
    let spaced = format!(" {line}");
    let code = match spaced.split_once(" #") {
        Some((code, _)) => code,
        None => &spaced,
    };
    let mut commands = Vec::new();
    for part in code.split(COMMAND_SEPARATORS) {
        let command = match part.split_once(REDIRECTIONS) {
            Some((before, _)) => before.trim_end_matches(|end: char| end.is_ascii_digit()),
            None => part,
        };
        let words = command.split_whitespace();
        let words: Vec<&str> = words
            .skip_while(|word| WORDS_BEFORE_A_COMMAND.contains(word) || word.contains('='))
            .collect();
        if words.first() == Some(&TOOL) {
            commands.push(words.join(" "));
        }
    }
    commands
}

mod given_the_readme_the_briefing_and_every_skill {
    use super::*;

    #[test]
    fn when_each_shown_command_is_parsed_then_none_is_a_usage_mistake() {
        for document in documents() {
            let markdown = fs::read_to_string(&document).unwrap();
            let commands = shown_commands(&markdown);
            assert!(!commands.is_empty(), "{document:?} shows no command");

            for command in commands {
                let arguments: Vec<OsString> =
                    command.split_whitespace().map(OsString::from).collect();
                let answer = answer(&arguments);
                assert!(
                    !matches!(answer, Answer::Usage { .. }),
                    "{document:?} shows `{command}`: {answer:?}"
                );
            }
        }
    }
}

mod given_a_line_of_a_shell_block {
    use super::shown_commands;

    #[test]
    fn when_read_then_each_command_of_the_tool_is_found_up_to_its_end() {
        let cases: [(&str, &[&str]); 19] = [
            ("splice a --b 80", &["splice a --b 80"]),
            ("  splice a", &["splice a"]),
            ("$ splice a", &["splice a"]),
            ("splice a < in.txt", &["splice a"]),
            ("splice a<in.txt", &["splice a"]),
            ("splice a 2> err.txt < in.txt", &["splice a"]),
            ("splice a --b 80 >> out.txt", &["splice a --b 80"]),
            ("splice a; echo done", &["splice a"]),
            ("splice a # b; splice c", &["splice a"]),
            ("# then; splice a", &[]),
            ("cat in.txt | splice a | wc", &["splice a"]),
            ("splice <<'EOF' && cargo test", &["splice"]),
            ("splice a || splice b", &["splice a", "splice b"]),
            ("line=\"$(splice a)\"", &["splice a"]),
            ("if B=1 splice a; then ls; fi", &["splice a"]),
            ("splice a \\\n  --b", &["splice a --b"]),
            ("cd crates/splice", &[]),
            ("-splice", &[]),
            ("cd splice", &[]),
        ];

        for (line, expected) in cases {
            let markdown = format!("```sh\n{line}\n```\n");
            assert_eq!(shown_commands(&markdown), expected, "{line}");
        }
    }
}

mod given_a_block_that_holds_no_shell {
    use super::shown_commands;

    #[test]
    fn when_read_then_no_command_is_found() {
        let markdown = "```text\nsplice 0.0.0\n```\n";

        let commands = shown_commands(markdown);

        assert!(commands.is_empty(), "{commands:?}");
    }
}
