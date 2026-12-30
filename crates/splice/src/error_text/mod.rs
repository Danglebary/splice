use alloc::borrow::ToOwned;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::error::Error;
use core::fmt::{self, Display, Formatter};

use crate::plan::{FileRefusal, NearMiss, PlanError, Reason, Refusal};
use crate::script::{Expectation, Fault, ScriptError};

impl Error for ScriptError {}

impl Display for ScriptError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let fault = fault(&self.fault);
        write!(formatter, "script line {}: {fault}", self.line)
    }
}

impl Error for PlanError {}

impl Display for PlanError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        for (index, refused) in self.refusals.iter().enumerate() {
            if index > 0 {
                writeln!(formatter)?;
            }
            write!(formatter, "{refused}")?;
        }
        Ok(())
    }
}

impl Error for FileRefusal {}

impl Display for FileRefusal {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.path, self.refusal)
    }
}

impl Error for Refusal {}

impl Display for Refusal {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let reason = reason(&self.reason);
        write!(
            formatter,
            "hunk at script line {}: {reason}",
            self.hunk_line
        )?;
        if let Reason::Count {
            near_miss: Some(near),
            ..
        } = &self.reason
        {
            let near = near_miss(near);
            write!(formatter, "\n{near}")?;
        }
        Ok(())
    }
}

fn fault(fault: &Fault) -> String {
    match fault {
        Fault::EmptyScript => "the script names no file; it starts with `=== PATH`".to_owned(),
        Fault::LineBeforeFirstFile => "text before the first `=== PATH` line".to_owned(),
        Fault::LineBeforeFirstHunk => "a line between `=== PATH` and the first `@@` header".to_owned(),
        Fault::EmptyPath => "`===` names no path".to_owned(),
        Fault::PathRepeated { first_line } => {
            format!("this path is already named at script line {first_line}; give each file one section")
        }
        Fault::FileWithoutHunks => "no `@@` hunk follows this file".to_owned(),
        Fault::UnknownHeader { header } => format!(
            "unknown header `@@ {header}`; expected `@@`, `@@ all`, `@@ count N`, `@@ line N`, \
             `@@ inline [all|count N]`, `@@ regex [all|count N]`, `@@ append [jsonl]`, \
             `@@ create`, or `@@ final newline`"
        ),
        Fault::InvalidNumber { word } => format!("`{word}` is not a whole number of 1 or more"),
        Fault::UnexpectedLine => {
            "a hunk line starts with ' ' (context), '-' (removed), or '+' (added), or is `~` alone".to_owned()
        }
        Fault::NoAnchor => {
            "the hunk has no context or removed line to match; `@@ append` and `@@ create` add without matching"
                .to_owned()
        }
        Fault::OnlyContextLines => {
            "the hunk holds context lines alone, so it changes nothing; lines added after an \
             anchor are written as `+` lines directly under it, in the same hunk"
                .to_owned()
        }
        Fault::ChangesNothing => "the replacement equals the text, so the hunk changes nothing".to_owned(),
        Fault::ElisionWithoutLineAbove => {
            "`~` goes directly under a context or removed line, never under a `+` line; the `+` \
             lines follow the `~`"
                .to_owned()
        }
        Fault::ElisionWithoutLineBelow => "`~` needs a context or removed line below it to end the run".to_owned(),
        Fault::RegexWithoutPattern => "a regex hunk needs '-' lines holding its pattern".to_owned(),
        Fault::RegexWithContext => "a regex hunk holds '-' pattern lines and '+' replacement lines alone".to_owned(),
        Fault::RegexInvalid { message } => format!("the pattern does not compile: {message}"),
        Fault::InlineWithoutText => {
            "an inline hunk needs '-' lines holding the text to find".to_owned()
        }
        Fault::InlineWithContext => {
            "an inline hunk holds '-' text lines and '+' replacement lines alone".to_owned()
        }
        Fault::OnlyAddedLines => "this hunk holds '+' lines alone".to_owned(),
        Fault::AppendEmpty => "the append adds no line".to_owned(),
        Fault::JsonlInvalid { message } => format!("the line is not JSON: {message}"),
        Fault::CreateNotAlone => "`@@ create` is the only hunk for its file".to_owned(),
        Fault::FinalNewlineWithLines => "`@@ final newline` holds no lines".to_owned(),
    }
}

fn reason(reason: &Reason) -> String {
    match reason {
        Reason::Missing => "the file does not exist; `@@ create` writes a new file".to_owned(),
        Reason::Exists => "`@@ create` found the file already there".to_owned(),
        Reason::Count {
            expected,
            found,
            found_lines,
            ..
        } => {
            format!(
                "expected {}, found {found}{}",
                expectation(*expected),
                at_lines(*found, found_lines)
            )
        }
        Reason::Overlap { other_hunk_line } => {
            format!(
                "it changes lines the hunk at script line {other_hunk_line} also changes; merge the two hunks"
            )
        }
        Reason::Unchanged => {
            "the replacement equals the matched text, so the hunk changes nothing".to_owned()
        }
        Reason::FinalNewlinePresent => {
            "the file already ends in a newline, so `@@ final newline` changes nothing".to_owned()
        }
        Reason::OnlyAddsFinalNewline => {
            "the hunks change only the file's missing final newline, which splice keeps \
             missing; `@@ final newline` adds one"
                .to_owned()
        }
        Reason::CancelsOut => {
            "the file's hunks each change it, and together leave it as it was".to_owned()
        }
    }
}

fn expectation(expectation: Expectation) -> String {
    match expectation {
        Expectation::Once => "exactly 1 match".to_owned(),
        Expectation::All => "at least 1 match".to_owned(),
        Expectation::Exactly(declared) => format!("exactly {declared} matches"),
        Expectation::AtLine(line) => format!("a match starting at line {line}"),
    }
}

fn at_lines(found: usize, found_lines: &[usize]) -> String {
    let listed: Vec<String> = found_lines.iter().map(ToString::to_string).collect();
    let more = if found > found_lines.len() {
        ", and more"
    } else {
        ""
    };
    match listed.as_slice() {
        [] => String::new(),
        [only] => format!(" at line {only}{more}"),
        _ => format!(" at lines {}{more}", listed.join(", ")),
    }
}

fn near_miss(near: &NearMiss) -> String {
    match near {
        NearMiss::Differs {
            file_line,
            expected,
            found,
        } => {
            let found = found
                .as_ref()
                .map_or_else(|| "<end of file>".to_owned(), |text| format!("{text:?}"));
            format!(
                "  closest: file line {file_line} differs from the hunk\n    hunk: {expected:?}\n    file: {found}"
            )
        }
        NearMiss::Whitespace { file_line } => {
            format!(
                "  closest: file line {file_line} matches the hunk's first line except for surrounding whitespace"
            )
        }
        NearMiss::Inside { file_line } => {
            format!(
                "  closest: file line {file_line} holds the hunk's first line inside it; `@@ inline` matches text mid-line"
            )
        }
        NearMiss::AfterElision { file_line } => format!(
            "  closest: the lines above `~` match from file line {file_line}, and the lines below it are not found after them"
        ),
        NearMiss::CarriageReturn { file_line } => format!(
            "  closest: file line {file_line} holds the hunk's line and then a carriage return; the file mixes CRLF and LF line endings, so the `\\r` is part of the line, which a hunk line cannot hold, and `@@ inline` matches the text before it"
        ),
        NearMiss::Diverges {
            file_line,
            expected,
            found,
        } => format!(
            "  closest: the hunk's text matches the file up to line {file_line}, where they part\n    hunk: {expected:?}\n    file: {found:?}"
        ),
    }
}

#[cfg(test)]
mod tests;
