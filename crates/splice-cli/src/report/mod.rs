use std::error::Error;
use std::num::NonZeroUsize;

use splice::guard::Offense;
use splice::plan::PlanError;
use splice::script::ScriptError;
use splice_files::{
    FileFailure, NotWritten, ReadBackFault, ReadFailure, Reason, Refusal, RestoreFailure,
    StaleFile, WriteFailure,
};

use crate::cli::UsageFault;
use crate::hook::HookInputFault;

pub const HELP: &str = "\
splice: apply literal, count-checked edits to text files, all of them or none.

Usage:
  splice [--diff] [--dry-run] [--script PATH]
      Apply the script read from stdin, or from PATH; `-` is stdin.
  splice try [--expect-fail] [--diff] [--script PATH] -- COMMAND [ARGS...]
      Apply the script, run COMMAND, then restore every file it touched. --expect-fail
      exits 0 when COMMAND fails, for any reason, and 4 when it passes.
  splice guard
      Claude Code PreToolUse hook: reads the hook's JSON on stdin and blocks a Bash
      command that edits a file through sed -i, perl -i, a Python or Node write, or a
      rewrite moved over the original.
  splice brief
      Claude Code SubagentStart hook: prints the JSON that tells a starting subagent how
      to edit files with splice.

A script that lands prints one line on stderr counting its hunks and the files they
were written to; --dry-run and try, which leave every file as it was, print none.
--diff prints the diff of what was written; --dry-run prints the diff and writes
nothing.

Script, best passed as a quoted heredoc so nothing in it is ever escaped:

  splice <<'EOF' && cargo test
  === src/lib.rs
  @@
   fn render(row: &Row) -> String {
  -    format!(\"{}\", row.label)
  +    format!(\"{} ({})\", row.label, row.id)
   }
  EOF

  === PATH       Starts the hunks for one file. Consecutive === lines share the hunks below.
  @@ [HEADER]    Starts a hunk. Every hunk line begins with one marker:
   text          a context line: matched and kept
  -text          a removed line: matched and removed
  +text          an added line
  ~              any run of lines, ending where the next matched line matches; kept
                 under a context line, removed under a removed line

Headers:
  @@                     exactly one match
  @@ all                 one match or more, each one changed
  @@ count N             exactly N matches
  @@ line N              the match starts at line N of the file
  @@ inline [all|count N]
                         '-' lines join into text found anywhere, mid-line included,
                         and '+' lines into what replaces it; a phrase in a long line
  @@ regex [all|count N] '-' lines join into one regex, '+' lines into its replacement
                         ($1, ${name}; $$ for a literal $)
  @@ append [jsonl]      '+' lines added at the end; jsonl checks each line is JSON
  @@ create              '+' lines written to a file that does not exist yet
  @@ final newline       ends the last line of a file that lacks a final newline

Matching is literal and by whole lines, except under inline, which matches text
anywhere and joins its lines at the file's own line break, and regex, whose '+' lines
join at that line break too. Every hunk matches the file as it was before any hunk
applied, so line numbers stay valid across a batch and hunks must not overlap. A hunk
that would leave its file unchanged is refused, and so are hunks that together would.
A file that lacks a final newline keeps lacking one unless `@@ final newline` adds it.
A line holding only its marker is a blank line of that kind: a lone space is a blank
context line, `-` a blank removed line, `+` a blank added line. A line with no marker
at all is dropped at a hunk's edges and is a blank context line inside it.

Exit status:
  0  every file written
  1  refused: a hunk did not match as declared, a path is no file splice edits, or a
     file changed while splice ran, and nothing was written
  2  the script or the arguments are malformed, and nothing was written
  3  reading or writing a file failed; stderr names any file left changed
  Under try: the command's own status; with --expect-fail, 0 when the command failed
  and 4 when it passed. Interrupted, 128 plus the signal's number, whatever the
  command did.
";

pub const NOTHING_WRITTEN: &str = "splice: nothing written\n";

pub const SUBAGENT_BRIEF: &str = "\
splice changes existing files from Bash. It reads an edit script on stdin, passed as a quoted heredoc so nothing in it is escaped, and the check of the edit chains after it with `&&`:

```bash
splice <<'EOF' && cargo test
=== src/rows.rs
@@
 pub fn rows_max() -> usize {
-    50
+    100
 }
=== src/fetch.rs
@@ count 2
-    retry();
+    retry(rows_max());
EOF
```

`=== PATH` starts the hunks for one file. Each line of a hunk opens with one marker: a space for a context line, matched and kept; `-` for a removed line; `+` for an added line. The rest is literal text, matched by whole lines, indentation included. A hunk's header says how often it must match, and every match changes:

- `@@`: exactly once
- `@@ count N`: exactly N times
- `@@ all`: at least once

Nothing is written unless every hunk in the script matches as its header says. The line `splice: N hunks written to M files` means the whole edit landed, whatever the check after it did, so the files need no reading back.

For a mutation test, `splice try --expect-fail -- COMMAND` applies the script on stdin, runs COMMAND, and restores the files the script changed, leaving any other file COMMAND wrote. It exits 0 when COMMAND fails, 4 when COMMAND passes, and 1 when a hunk doesn't match.

The splice plugin's hook blocks a Bash command that edits a file through `sed -i`, `perl -i`, `awk -i inplace`, `sponge`, Python or Node code in the command or in a script it writes and runs, or a rewrite moved over the original. It lets `sponge` and the move through where `jq` or `yq` makes the text.

`splice --help` prints the whole grammar, with hunks matched by line number, inside a line, or by regex, and lines appended.
";

pub const INTERRUPTED: &str = "splice: interrupted; the files are restored\n";

pub struct Landed {
    pub hunk_count: NonZeroUsize,
    pub file_count: NonZeroUsize,
}

#[must_use]
pub fn landed(counts: &Landed) -> String {
    let hunks = quantity(counts.hunk_count, "hunk");
    let files = quantity(counts.file_count, "file");
    format!("splice: {hunks} written to {files}\n")
}

fn quantity(count: NonZeroUsize, noun: &str) -> String {
    if count.get() == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

#[must_use]
pub fn script_error(error: &ScriptError) -> String {
    line(error)
}

#[must_use]
pub fn plan_error(error: &PlanError) -> String {
    let refusals: String = error.refusals.iter().map(line).collect();
    format!("{refusals}{NOTHING_WRITTEN}")
}

#[must_use]
pub fn read_failure(failure: &ReadFailure) -> String {
    let faults = match failure {
        ReadFailure::Refused(refusals) => refusals.iter().map(file_refusal).collect(),
        ReadFailure::Unreadable(failure) => line(failure),
    };
    format!("{faults}{NOTHING_WRITTEN}")
}

fn file_refusal(refusal: &Refusal) -> String {
    match refusal.reason {
        Reason::SameFileAs { .. } => {
            format!("splice: {refusal}; give each file one section\n")
        }
        Reason::NotText
        | Reason::NotRegular
        | Reason::DanglingLink
        | Reason::TooLarge { .. }
        | Reason::PastSnapshotLimit { .. }
        | Reason::NestedWith { .. }
        | Reason::OutsideRoot => line(refusal),
    }
}

#[must_use]
pub fn write_failure(failure: &WriteFailure) -> String {
    match failure {
        WriteFailure::Stale {
            files,
            temporaries,
            directories,
        } => {
            let named: String = files.iter().map(stale_file).collect();
            let temporaries = lines(temporaries);
            let directories = lines(directories);
            format!("{named}{temporaries}{NOTHING_WRITTEN}{directories}")
        }
        WriteFailure::NotWritten(undone) => not_written(undone),
        WriteFailure::NotVerified { written, fault } => {
            let fault = read_back_fault(fault);
            let changed: String = written.paths().map(left_changed).collect();
            format!("{fault}{changed}")
        }
    }
}

fn left_changed(path: &str) -> String {
    format!("splice: {path}: the file stays as written\n")
}

#[must_use]
pub fn read_back_fault(fault: &ReadBackFault) -> String {
    line(fault)
}

fn stale_file(file: &StaleFile) -> String {
    format!("splice: {file}; run the script again\n")
}

fn not_written(undone: &NotWritten) -> String {
    let failed = line(&undone.failed);
    let temporaries = lines(&undone.temporaries);
    let restored = if undone.unrestored.is_empty() {
        NOTHING_WRITTEN.to_owned()
    } else {
        lines(&undone.unrestored)
    };
    let directories = lines(&undone.directories);
    format!("{failed}{temporaries}{restored}{directories}")
}

#[must_use]
pub fn restore_failure(failure: &RestoreFailure) -> String {
    let files = lines(&failure.files);
    let directories = lines(&failure.directories);
    format!("{files}{directories}")
}

fn lines(failures: &[FileFailure]) -> String {
    failures.iter().map(line).collect()
}

fn line(error: &impl Error) -> String {
    format!("splice: {error}\n")
}

#[must_use]
pub fn usage_fault(fault: &UsageFault) -> String {
    let detail = match fault {
        UsageFault::UnknownArgument(argument) => format!("unknown argument `{argument}`"),
        UsageFault::MissingValue(flag) => format!("`{flag}` needs a value"),
        UsageFault::MissingProgram => "`try` needs a command after `--`".to_owned(),
        UsageFault::DryRunUnderTry => {
            "`--dry-run` does not combine with `try`, which runs the command".to_owned()
        }
        UsageFault::ExpectFailureOutsideTry => "`--expect-fail` belongs to `try`".to_owned(),
        UsageFault::BriefArgument(argument) => {
            format!("`brief` takes no arguments; run `splice brief` without `{argument}`")
        }
    };
    format!("splice: {detail}; `splice --help` prints the grammar\n")
}

#[must_use]
pub fn script_unreadable(detail: &str) -> String {
    format!("splice: could not read the script: {detail}\n")
}

#[must_use]
pub fn working_directory_unreadable(error: &std::io::Error) -> String {
    format!("splice: could not read the working directory: {error}\n{NOTHING_WRITTEN}")
}

#[must_use]
pub fn signal_handler_failure(error: &std::io::Error) -> String {
    format!("splice: signal handler: {error}\n")
}

#[must_use]
pub fn program_failure(program: &str, error: &std::io::Error) -> String {
    format!("splice: could not run `{program}`: {error}; the files are restored\n")
}

#[must_use]
pub fn hook_input_unreadable(detail: &str) -> String {
    format!("splice guard: could not read the hook input: {detail}\n")
}

#[must_use]
pub fn hook_input_fault(fault: &HookInputFault) -> String {
    let detail = match fault {
        HookInputFault::NotJson(message) => format!("it is not JSON: {message}"),
        HookInputFault::NoToolName => "it holds no `tool_name`".to_owned(),
        HookInputFault::NoCommand => "a Bash call holds no `tool_input.command`".to_owned(),
    };
    format!("splice guard: the hook input is not what Claude Code sends: {detail}\n")
}

#[must_use]
pub fn guard_denial(offense: Offense) -> String {
    let blocked = match offense {
        Offense::SedInPlace => "`sed -i`",
        Offense::PerlInPlace => "`perl -i`",
        Offense::AwkInPlace => "`awk -i inplace`",
        Offense::PythonWrite => "a Python script writing a file",
        Offense::NodeWrite => "a Node script writing a file",
        Offense::MoveOverOriginal => "a rewrite into a second file moved over the original",
        Offense::Sponge => "`sponge`",
    };
    format!(
        "splice guard: blocked an edit through {blocked}.\n\
         Edit files with splice: it matches literal text, checks each hunk's match count, \
         and writes every file or none.\n\
         \n\
         \x20 splice <<'EOF' && <the check you would chain>\n\
         \x20 === path/to/file\n\
         \x20 @@\n\
         \x20  context line\n\
         \x20 -removed line\n\
         \x20 +added line\n\
         \x20 EOF\n\
         \n\
         `splice --help` prints the whole grammar: counts, line anchors, `~` for a run of \
         lines, regex, append, create, and `splice try` for an edit that is restored after \
         a command runs.\n"
    )
}

#[cfg(test)]
mod tests;
