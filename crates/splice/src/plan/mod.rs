use std::collections::BTreeMap;
use std::ops::Range;

use crate::diff;
use crate::script::{BlockLine, Expectation, Hunk, Operation, Pattern, Script};

pub const FOUND_LINES_SHOWN_MAX: usize = 10;

#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    files: Vec<PlannedFile>,
}

#[derive(Debug, PartialEq, Eq)]
struct PlannedFile {
    path: String,
    original: Option<String>,
    planned: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct PlanError {
    pub refusals: Vec<FileRefusal>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct FileRefusal {
    pub path: String,
    pub refusal: Refusal,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Refusal {
    pub hunk_line: usize,
    pub reason: Reason,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Reason {
    Missing,
    Exists,
    Count {
        expected: Expectation,
        found: usize,
        found_lines: Vec<usize>,
        near_miss: Option<NearMiss>,
    },
    Overlap {
        other_hunk_line: usize,
    },
    Unchanged,
    FinalNewlinePresent,
    OnlyAddsFinalNewline,
    CancelsOut,
}

#[derive(Debug, PartialEq, Eq)]
pub enum NearMiss {
    Differs {
        file_line: usize,
        expected: String,
        found: Option<String>,
    },
    Whitespace {
        file_line: usize,
    },
    Inside {
        file_line: usize,
    },
    AfterElision {
        file_line: usize,
    },
    CarriageReturn {
        file_line: usize,
    },
    Diverges {
        file_line: usize,
        expected: String,
        found: String,
    },
}

const NEAR_MISS_PREFIX_CHARS_MIN: usize = 8;

const NEAR_MISS_SNIPPET_CHARS_MAX: usize = 40;

impl Script {
    /// # Errors
    ///
    /// Returns every refusal of every file beside its path, in the script's order, when
    /// any hunk cannot apply as declared; no file is planned then.
    ///
    /// # Panics
    ///
    /// Panics when `texts` lacks a path the script names, or a section holds no hunk,
    /// which no parsed script does.
    pub fn plan(&self, texts: &BTreeMap<&str, Option<&str>>) -> Result<Plan, PlanError> {
        let mut files: Vec<PlannedFile> = Vec::new();
        let mut refusals: Vec<FileRefusal> = Vec::new();
        for section in &self.sections {
            for path in &section.paths {
                let Some(original) = texts.get(path.as_str()) else {
                    unreachable!("no text is given for {path}, which the script names");
                };
                match plan(*original, &section.hunks) {
                    Ok(planned) => files.push(PlannedFile {
                        path: path.clone(),
                        original: original.map(str::to_owned),
                        planned,
                    }),
                    Err(refused) => {
                        let beside_path = refused.into_iter().map(|refusal| FileRefusal {
                            path: path.clone(),
                            refusal,
                        });
                        refusals.extend(beside_path);
                    }
                }
            }
        }
        if refusals.is_empty() {
            Ok(Plan { files })
        } else {
            Err(PlanError { refusals })
        }
    }
}

impl Plan {
    #[must_use]
    pub fn texts(&self) -> BTreeMap<&str, &str> {
        self.files
            .iter()
            .map(|file| (file.path.as_str(), file.planned.as_str()))
            .collect()
    }

    #[must_use]
    pub fn diff(&self) -> String {
        self.files
            .iter()
            .map(|file| diff::unified(&file.path, file.original.as_deref(), &file.planned))
            .collect()
    }
}

/// # Errors
///
/// Returns every refusal when any hunk cannot apply as declared, or when the hunks
/// together would leave the text as it was; nothing is applied then.
///
/// # Panics
///
/// Panics when `hunks` is empty, which no parsed script produces.
pub fn plan(original: Option<&str>, hunks: &[Hunk]) -> Result<String, Vec<Refusal>> {
    let Some(first) = hunks.first() else {
        unreachable!("a file is planned with at least one hunk");
    };
    let Some(text) = original else {
        return plan_missing(hunks);
    };
    let document = Document::new(text);
    let mut edits: Vec<Edit> = Vec::new();
    let mut appended: Vec<&str> = Vec::new();
    let mut final_newline = false;
    let mut refusals: Vec<Refusal> = Vec::new();
    for hunk in hunks {
        match contribution(&document, &hunk.operation) {
            Ok(Contribution::Replacements(replacements)) => {
                let tagged = replacements.into_iter().map(|replacement| Edit {
                    hunk_line: hunk.line,
                    replacement,
                });
                edits.extend(tagged);
            }
            Ok(Contribution::Appended(lines)) => {
                appended.extend(lines.iter().map(String::as_str));
            }
            Ok(Contribution::FinalNewline) => final_newline = true,
            Err(reason) => refusals.push(Refusal {
                hunk_line: hunk.line,
                reason,
            }),
        }
    }
    edits.sort_by_key(|edit| {
        (
            edit.replacement.range.start,
            edit.replacement.range.end,
            edit.hunk_line,
        )
    });
    refusals.extend(overlaps(&edits));
    if !refusals.is_empty() {
        return Err(refusals);
    }
    let spliced = assemble(&document, &edits, &appended);
    let spliced_unchanged = spliced == text;
    let planned = end_as_declared(&document, spliced, final_newline);
    if planned == text {
        assert!(
            !final_newline,
            "a final newline hunk changes a file that lacks one"
        );
        let reason = if spliced_unchanged {
            Reason::CancelsOut
        } else {
            Reason::OnlyAddsFinalNewline
        };
        return Err(vec![Refusal {
            hunk_line: first.line,
            reason,
        }]);
    }
    Ok(planned)
}

enum Contribution<'h> {
    Replacements(Vec<Replacement>),
    Appended(&'h [String]),
    FinalNewline,
}

fn contribution<'h>(
    document: &Document<'_>,
    operation: &'h Operation,
) -> Result<Contribution<'h>, Reason> {
    let replacements = match operation {
        Operation::Create { .. } => return Err(Reason::Exists),
        Operation::Append { lines } => return Ok(Contribution::Appended(lines)),
        Operation::FinalNewline => {
            if document.text.ends_with('\n') {
                return Err(Reason::FinalNewlinePresent);
            }
            return Ok(Contribution::FinalNewline);
        }
        Operation::Literal { block, expectation } => literal_edits(document, block, *expectation)?,
        Operation::Regex {
            pattern,
            replacement,
            expectation,
        } => {
            let substitution = Substitution {
                pattern,
                replacement,
                expectation: *expectation,
            };
            regex_edits(document, &substitution)?
        }
        Operation::Inline {
            old,
            new,
            expectation,
        } => inline_edits(document, old, new, *expectation)?,
    };
    assert!(
        !replacements.is_empty(),
        "a matched hunk replaces at least one span"
    );
    if unchanged(document.text, &replacements) {
        return Err(Reason::Unchanged);
    }
    Ok(Contribution::Replacements(replacements))
}

struct Document<'t> {
    text: &'t str,
    lines: Vec<LineSpan>,
    eol: &'static str,
}

#[derive(Clone, Copy)]
struct LineSpan {
    start: usize,
    content_end: usize,
    end: usize,
}

struct Replacement {
    range: Range<usize>,
    text: String,
}

struct Edit {
    hunk_line: usize,
    replacement: Replacement,
}

struct Substitution<'o> {
    pattern: &'o Pattern,
    replacement: &'o [String],
    expectation: Expectation,
}

impl<'t> Document<'t> {
    fn new(text: &'t str) -> Self {
        let bytes = text.as_bytes();
        let mut lines = Vec::new();
        let mut every_ending_crlf = true;
        let mut start = 0;
        for (index, _) in text.match_indices('\n') {
            let Some(content) = bytes.get(start..index) else {
                unreachable!("a newline lies at or after the start of its line");
            };
            every_ending_crlf = every_ending_crlf && content.ends_with(b"\r");
            let end = after(index);
            lines.push(LineSpan {
                start,
                content_end: index,
                end,
            });
            start = end;
        }
        let crlf = every_ending_crlf && !lines.is_empty();
        if crlf {
            for span in &mut lines {
                span.content_end = before(span.content_end);
                assert_eq!(
                    bytes.get(span.content_end),
                    Some(&b'\r'),
                    "a CRLF line's content ends at its carriage return"
                );
            }
        }
        let eol = if crlf { "\r\n" } else { "\n" };
        if start < text.len() {
            lines.push(LineSpan {
                start,
                content_end: text.len(),
                end: text.len(),
            });
        }
        assert!(
            lines.last().is_none_or(|last| last.end == text.len()),
            "the lines cover the whole text"
        );
        Self { text, lines, eol }
    }

    fn content(&self, index: usize) -> Option<&'t str> {
        let span = self.lines.get(index)?;
        let content = self.text.get(span.start..span.content_end);
        assert!(
            content.is_some(),
            "a line's content ends before its terminator, on a character boundary"
        );
        content
    }

    const fn line_count(&self) -> usize {
        self.lines.len()
    }

    fn line_number_of_byte(&self, byte: usize) -> usize {
        assert!(byte <= self.text.len(), "a match starts inside the text");
        let index = self.lines.partition_point(|span| span.end <= byte);
        let last = self.lines.len().saturating_sub(1);
        after(index.min(last))
    }

    fn span(&self, index: usize) -> LineSpan {
        let Some(span) = self.lines.get(index) else {
            unreachable!("a matched line index lies inside the document");
        };
        *span
    }

    fn lacks_final_newline(&self) -> bool {
        !self.text.is_empty() && !self.text.ends_with('\n')
    }
}

fn after(index: usize) -> usize {
    let Some(next) = index.checked_add(1) else {
        unreachable!("an index into a text is below usize::MAX");
    };
    next
}

fn before(index: usize) -> usize {
    let Some(previous) = index.checked_sub(1) else {
        unreachable!("a CRLF newline has its carriage return before it");
    };
    previous
}

fn offset(start: usize, by: usize) -> usize {
    let Some(sum) = start.checked_add(by) else {
        unreachable!("an index into a text plus a length inside it fits a usize");
    };
    sum
}

fn plan_missing(hunks: &[Hunk]) -> Result<String, Vec<Refusal>> {
    match hunks {
        [
            Hunk {
                operation: Operation::Create { lines },
                ..
            },
        ] => {
            let mut text = String::new();
            for line in lines {
                text.push_str(line);
                text.push('\n');
            }
            Ok(text)
        }
        [first, ..] => Err(vec![Refusal {
            hunk_line: first.line,
            reason: Reason::Missing,
        }]),
        [] => unreachable!("a file is planned with at least one hunk"),
    }
}

fn unchanged(text: &str, replacements: &[Replacement]) -> bool {
    replacements
        .iter()
        .all(|replacement| text.get(replacement.range.clone()) == Some(replacement.text.as_str()))
}

fn overlaps(edits: &[Edit]) -> Vec<Refusal> {
    let mut refusals = Vec::new();
    for pair in edits.windows(2) {
        let [previous, next] = pair else {
            unreachable!("a window of two holds two edits");
        };
        if next.replacement.range.start < previous.replacement.range.end {
            let reason = Reason::Overlap {
                other_hunk_line: previous.hunk_line,
            };
            refusals.push(Refusal {
                hunk_line: next.hunk_line,
                reason,
            });
        }
    }
    refusals
}

fn assemble(document: &Document<'_>, edits: &[Edit], appended: &[&str]) -> String {
    let text = document.text;
    let mut output = String::with_capacity(text.len());
    let mut cursor = 0;
    for edit in edits {
        let range = &edit.replacement.range;
        assert!(cursor <= range.start, "edits are sorted and do not overlap");
        let Some(kept) = text.get(cursor..range.start) else {
            unreachable!("an edit's range lies on character boundaries inside the text");
        };
        output.push_str(kept);
        output.push_str(&edit.replacement.text);
        cursor = range.end;
    }
    let Some(rest) = text.get(cursor..) else {
        unreachable!("the last edit ends inside the text");
    };
    output.push_str(rest);
    if !appended.is_empty() {
        if !output.is_empty() && !output.ends_with('\n') {
            output.push_str(document.eol);
        }
        for line in appended {
            output.push_str(line);
            output.push_str(document.eol);
        }
    }
    output
}

fn end_as_declared(document: &Document<'_>, spliced: String, final_newline: bool) -> String {
    let mut output = spliced;
    if final_newline {
        if !output.ends_with('\n') {
            output.push_str(document.eol);
        }
        assert!(output.ends_with('\n'), "a final newline ends the text");
    } else if document.lacks_final_newline() {
        if let Some(kept) = output.strip_suffix(document.eol) {
            output.truncate(kept.len());
        }
    }
    output
}

fn segments(block: &[BlockLine]) -> Vec<Vec<&str>> {
    let mut segments: Vec<Vec<&str>> = vec![Vec::new()];
    for line in block {
        match line {
            BlockLine::Context(text) | BlockLine::Remove(text) => {
                let Some(current) = segments.last_mut() else {
                    unreachable!("segments start with one and only grow");
                };
                current.push(text);
            }
            BlockLine::ElideKeep | BlockLine::ElideRemove => segments.push(Vec::new()),
            BlockLine::Add(_) => {}
        }
    }
    assert!(
        segments.iter().all(|segment| !segment.is_empty()),
        "the parser puts a matched line on both sides of an elision"
    );
    segments
}

fn segment_at(document: &Document<'_>, segment: &[&str], start: usize) -> bool {
    segment
        .iter()
        .enumerate()
        .all(|(position, expected)| document.content(offset(start, position)) == Some(*expected))
}

#[derive(Clone, Copy)]
struct Search {
    from: usize,
    found: Option<usize>,
}

struct BlockMatcher<'m, 't> {
    document: &'m Document<'t>,
    segments: &'m [Vec<&'m str>],
    searches: Vec<Option<Search>>,
}

impl<'m, 't> BlockMatcher<'m, 't> {
    fn new(document: &'m Document<'t>, segments: &'m [Vec<&'m str>]) -> Self {
        assert!(!segments.is_empty(), "a block holds at least one segment");
        Self {
            document,
            segments,
            searches: vec![None; segments.len()],
        }
    }

    fn match_at(&mut self, start: usize) -> Option<Vec<Range<usize>>> {
        let segments = self.segments;
        let Some((leading, following)) = segments.split_first() else {
            unreachable!("a block holds at least one segment");
        };
        if !segment_at(self.document, leading, start) {
            return None;
        }
        let mut ranges = Vec::with_capacity(segments.len());
        let mut position = offset(start, leading.len());
        ranges.push(start..position);
        for (index, segment) in following.iter().enumerate() {
            let begin = self.first_from(after(index), position)?;
            let end = offset(begin, segment.len());
            ranges.push(begin..end);
            position = end;
        }
        assert_eq!(ranges.len(), segments.len(), "a match places every segment");
        Some(ranges)
    }

    fn first_from(&mut self, index: usize, position: usize) -> Option<usize> {
        let Some(last) = self.searches.get_mut(index) else {
            unreachable!("a search is kept for every segment");
        };
        if let Some(search) = *last {
            assert!(
                search.from <= position,
                "a segment is never searched from above its last search"
            );
            match search.found {
                None => return None,
                Some(found) if found >= position => return Some(found),
                Some(_) => {}
            }
        }
        let Some(segment) = self.segments.get(index) else {
            unreachable!("a searched segment lies inside the block");
        };
        let found = (position..self.document.line_count())
            .find(|candidate| segment_at(self.document, segment, *candidate));
        *last = Some(Search {
            from: position,
            found,
        });
        found
    }
}

fn choose<T>(
    matches: Vec<(usize, T)>,
    expectation: Expectation,
) -> Result<Vec<T>, (usize, Vec<usize>)> {
    let found = matches.len();
    let satisfied = match expectation {
        Expectation::Once => found == 1,
        Expectation::All => found > 0,
        Expectation::Exactly(declared) => found == declared.get(),
        Expectation::AtLine(line) => matches.iter().any(|(at, _)| *at == line.get()),
    };
    if !satisfied {
        let found_lines = matches
            .iter()
            .map(|(line, _)| *line)
            .take(FOUND_LINES_SHOWN_MAX)
            .collect();
        return Err((found, found_lines));
    }
    let chosen: Vec<T> = match expectation {
        Expectation::AtLine(line) => matches
            .into_iter()
            .filter(|(at, _)| *at == line.get())
            .map(|(_, item)| item)
            .collect(),
        Expectation::Once | Expectation::All | Expectation::Exactly(_) => {
            matches.into_iter().map(|(_, item)| item).collect()
        }
    };
    assert!(
        !chosen.is_empty(),
        "a satisfied expectation chooses at least one match"
    );
    Ok(chosen)
}

fn literal_edits(
    document: &Document<'_>,
    block: &[BlockLine],
    expectation: Expectation,
) -> Result<Vec<Replacement>, Reason> {
    let segments = segments(block);
    let mut block_matcher = BlockMatcher::new(document, &segments);
    let mut matches: Vec<(usize, Vec<Range<usize>>)> = Vec::new();
    let mut claimed_until = 0;
    for start in 0..document.line_count() {
        if matches!(expectation, Expectation::All) {
            if start < claimed_until {
                continue;
            }
        }
        let Some(ranges) = block_matcher.match_at(start) else {
            continue;
        };
        let Some(end) = ranges.last().map(|range| range.end) else {
            unreachable!("a match holds a range per segment");
        };
        claimed_until = end;
        matches.push((after(start), ranges));
    }
    match choose(matches, expectation) {
        Ok(chosen) => Ok(chosen
            .iter()
            .map(|ranges| literal_replacement(document, block, ranges))
            .collect()),
        Err((found, found_lines)) => {
            let near_miss = if found == 0 {
                near_miss(document, &segments)
            } else {
                None
            };
            Err(Reason::Count {
                expected: expectation,
                found,
                found_lines,
                near_miss,
            })
        }
    }
}

fn literal_replacement(
    document: &Document<'_>,
    block: &[BlockLine],
    ranges: &[Range<usize>],
) -> Replacement {
    let (Some(first), Some(last)) = (ranges.first(), ranges.last()) else {
        unreachable!("a match holds a range per segment");
    };
    let mut text = String::new();
    let mut cursor = first.start;
    let mut following = ranges.iter().skip(1);
    for line in block {
        match line {
            BlockLine::Context(_) => {
                push_line(&mut text, document, cursor);
                cursor = after(cursor);
            }
            BlockLine::Remove(_) => cursor = after(cursor),
            BlockLine::Add(added) => {
                text.push_str(added);
                text.push_str(document.eol);
            }
            BlockLine::ElideKeep | BlockLine::ElideRemove => {
                let Some(next) = following.next() else {
                    unreachable!("every elision is followed by a segment");
                };
                if matches!(line, BlockLine::ElideKeep) {
                    for index in cursor..next.start {
                        push_line(&mut text, document, index);
                    }
                }
                cursor = next.start;
            }
        }
    }
    assert_eq!(
        cursor, last.end,
        "the block walks exactly the matched lines"
    );
    let range = document.span(first.start).start..document.span(before(last.end)).end;
    Replacement { range, text }
}

fn push_line(text: &mut String, document: &Document<'_>, index: usize) {
    let Some(content) = document.content(index) else {
        unreachable!("a matched line lies inside the document");
    };
    text.push_str(content);
    text.push_str(document.eol);
}

fn regex_edits(
    document: &Document<'_>,
    substitution: &Substitution<'_>,
) -> Result<Vec<Replacement>, Reason> {
    let regex = substitution.pattern.regex();
    let replacement = substitution.replacement.join(document.eol);
    let mut matches = Vec::new();
    for captures in regex.captures_iter(document.text) {
        let Some(whole) = captures.get(0) else {
            unreachable!("a match holds its whole span as group zero");
        };
        let mut expanded = String::new();
        captures.expand(&replacement, &mut expanded);
        let line = document.line_number_of_byte(whole.start());
        matches.push((
            line,
            Replacement {
                range: whole.range(),
                text: expanded,
            },
        ));
    }
    let expected = substitution.expectation;
    choose(matches, expected).map_err(|(found, found_lines)| Reason::Count {
        expected,
        found,
        found_lines,
        near_miss: None,
    })
}

fn inline_edits(
    document: &Document<'_>,
    old: &[String],
    new: &[String],
    expectation: Expectation,
) -> Result<Vec<Replacement>, Reason> {
    let pattern = old.join(document.eol);
    let replacement = new.join(document.eol);
    let Some(first) = pattern.chars().next() else {
        unreachable!("the parser refuses an inline hunk without text");
    };
    let step = if matches!(expectation, Expectation::All) {
        pattern.len()
    } else {
        first.len_utf8()
    };
    let mut matches = Vec::new();
    let mut from = 0;
    while let Some(found) = document
        .text
        .get(from..)
        .and_then(|rest| rest.find(pattern.as_str()))
    {
        let start = offset(from, found);
        let range = start..offset(start, pattern.len());
        let line = document.line_number_of_byte(start);
        let text = replacement.clone();
        matches.push((line, Replacement { range, text }));
        from = offset(start, step);
    }
    choose(matches, expectation).map_err(|(found, found_lines)| {
        let near_miss = if found == 0 {
            inline_near_miss(document, &pattern)
        } else {
            None
        };
        Reason::Count {
            expected: expectation,
            found,
            found_lines,
            near_miss,
        }
    })
}

fn inline_near_miss(document: &Document<'_>, pattern: &str) -> Option<NearMiss> {
    let ends: Vec<usize> = pattern
        .char_indices()
        .map(|(index, character)| offset(index, character.len_utf8()))
        .collect();
    let prefix = |characters: usize| -> &str {
        let end = characters
            .checked_sub(1)
            .and_then(|last| ends.get(last))
            .copied()
            .unwrap_or_default();
        pattern.get(..end).unwrap_or_default()
    };
    let mut low = 0;
    let mut high = ends.len();
    while low < high {
        let middle = after(low.midpoint(high));
        if document.text.contains(prefix(middle)) {
            low = middle;
        } else {
            high = before(middle);
        }
    }
    assert!(low < ends.len(), "a pattern found whole is no near miss");
    if low < NEAR_MISS_PREFIX_CHARS_MIN.min(ends.len()) {
        return None;
    }
    let shared = prefix(low);
    let start = document.text.find(shared)?;
    let parted = offset(start, shared.len());
    let expected = pattern.get(shared.len()..)?;
    let found = document.text.get(parted..)?;
    Some(NearMiss::Diverges {
        file_line: document.line_number_of_byte(parted),
        expected: expected.chars().take(NEAR_MISS_SNIPPET_CHARS_MAX).collect(),
        found: found.chars().take(NEAR_MISS_SNIPPET_CHARS_MAX).collect(),
    })
}

fn near_miss(document: &Document<'_>, segments: &[Vec<&str>]) -> Option<NearMiss> {
    let leading = segments.first()?;
    let mut best: Option<(usize, usize)> = None;
    for start in 0..document.line_count() {
        let matched = leading
            .iter()
            .enumerate()
            .take_while(|(position, expected)| {
                document.content(offset(start, *position)) == Some(**expected)
            })
            .count();
        if matched > best.map_or(0, |(_, most)| most) {
            best = Some((start, matched));
        }
    }
    if let Some((start, matched)) = best {
        if matched == leading.len() {
            return Some(NearMiss::AfterElision {
                file_line: after(start),
            });
        }
        let differing = offset(start, matched);
        let Some(expected) = leading.get(matched) else {
            unreachable!("a partial match stops inside the segment");
        };
        let found = document.content(differing);
        if carriage_return_after(found, expected) {
            return Some(NearMiss::CarriageReturn {
                file_line: after(differing),
            });
        }
        return Some(NearMiss::Differs {
            file_line: after(differing),
            expected: (*expected).to_owned(),
            found: found.map(str::to_owned),
        });
    }
    let first = leading.first()?;
    let returned = (0..document.line_count())
        .find(|index| carriage_return_after(document.content(*index), first));
    if let Some(index) = returned {
        return Some(NearMiss::CarriageReturn {
            file_line: after(index),
        });
    }
    let target = first.trim();
    if target.is_empty() {
        return None;
    }
    let similar = (0..document.line_count()).find(|index| {
        document
            .content(*index)
            .is_some_and(|content| content.trim() == target)
    });
    if let Some(index) = similar {
        return Some(NearMiss::Whitespace {
            file_line: after(index),
        });
    }
    if target.chars().count() < NEAR_MISS_PREFIX_CHARS_MIN {
        return None;
    }
    let holding = (0..document.line_count()).find(|index| {
        document
            .content(*index)
            .is_some_and(|content| content.contains(target))
    });
    holding.map(|index| NearMiss::Inside {
        file_line: after(index),
    })
}

fn carriage_return_after(content: Option<&str>, expected: &str) -> bool {
    content.and_then(|text| text.strip_suffix('\r')) == Some(expected)
}

#[cfg(test)]
mod tests;
