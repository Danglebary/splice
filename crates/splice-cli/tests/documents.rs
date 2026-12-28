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

mod given_the_subagent_briefing {
    use super::support::scripts;

    #[test]
    fn when_its_example_is_parsed_then_it_is_a_valid_script() {
        let examples = scripts(splice_cli::report::SUBAGENT_BRIEF);

        assert_eq!(examples.len(), 1, "the briefing shows one script");
        for example in &examples {
            assert!(splice::script::parse(example).is_ok(), "{example}");
        }
    }
}
