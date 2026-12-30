#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::path::PathBuf;

use clap::builder::{OsStringValueParser, TypedValueParser};
use clap::{Args, Parser, Subcommand};

use crate::report;

pub const TOOL: &str = "splice";

const STANDARD_INPUT: &str = "-";

#[derive(Debug, Parser)]
#[command(
    name = TOOL,
    version,
    about,
    after_help = report::GRAMMAR,
    args_conflicts_with_subcommands = true,
    args_override_self = true
)]
struct Arguments {
    #[command(flatten)]
    apply: Apply,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, PartialEq, Eq, Subcommand)]
pub enum Command {
    #[command(skip)]
    Apply(Apply),
    #[command(
        about = "Applies the script, runs COMMAND, and restores every file the script changed"
    )]
    Try(Try),
    #[command(
        about = "Claude Code's PreToolUse hook: reads its JSON on stdin and blocks a Bash command that edits a file through sed -i, perl -i, a Python or Node write, or a rewrite moved over the original"
    )]
    Guard,
    #[command(
        about = "Claude Code's SubagentStart hook: prints the JSON that tells a starting subagent how to edit files with splice"
    )]
    Brief,
}

#[derive(Debug, PartialEq, Eq, Args)]
pub struct Apply {
    #[command(flatten)]
    pub options: Options,
    #[arg(long, help = "Print the diff and write nothing")]
    pub dry_run: bool,
}

#[derive(Debug, PartialEq, Eq, Args)]
pub struct Try {
    #[command(flatten)]
    pub options: Options,
    #[arg(
        long,
        help = "Exit with 0 when COMMAND fails, for any reason, and with 4 when it passes"
    )]
    pub expect_fail: bool,
    #[arg(
        last = true,
        required = true,
        value_name = "COMMAND",
        help = "The command and its arguments, run as given rather than through a shell"
    )]
    pub program: Vec<OsString>,
}

#[derive(Debug, PartialEq, Eq, Args)]
pub struct Options {
    #[arg(long, help = "Print the diff of what is written")]
    pub diff: bool,
    #[arg(
        long,
        value_name = "PATH",
        default_value = STANDARD_INPUT,
        allow_hyphen_values = true,
        value_parser = OsStringValueParser::new().map(ScriptSource::from),
        help = "Read the script from PATH; `-` is stdin"
    )]
    pub script: ScriptSource,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptSource {
    StandardInput,
    File(PathBuf),
}

impl From<OsString> for ScriptSource {
    fn from(path: OsString) -> Self {
        if path == STANDARD_INPUT {
            Self::StandardInput
        } else {
            Self::File(PathBuf::from(path))
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    Display { text: String },
    Usage { text: String },
    Run { command: Command },
}

/// # Panics
///
/// Panics when `arguments` is empty, since the arguments a process receives begin with
/// the program's name.
#[must_use]
pub fn answer(arguments: &[OsString]) -> Answer {
    assert!(
        !arguments.is_empty(),
        "the arguments begin with the program's name"
    );
    let parsed = Arguments::try_parse_from(arguments);
    let answer = match parsed {
        Ok(Arguments { apply, command }) => Answer::Run {
            command: command.unwrap_or(Command::Apply(apply)),
        },
        Err(error) => {
            let text = error.render().to_string();
            if error.use_stderr() {
                Answer::Usage { text }
            } else {
                Answer::Display { text }
            }
        }
    };
    match &answer {
        Answer::Display { text } | Answer::Usage { text } => {
            assert!(!text.is_empty(), "every answer carries text");
        }
        Answer::Run { .. } => {}
    }
    answer
}
