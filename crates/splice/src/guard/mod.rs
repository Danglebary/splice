use alloc::borrow::ToOwned;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::LazyCell;

use regex::Regex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Deny(Offense),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offense {
    SedInPlace,
    PerlInPlace,
    AwkInPlace,
    PythonWrite,
    NodeWrite,
    MoveOverOriginal,
    Sponge,
}

const COMMAND_PREFIXES: [&str; 16] = [
    "!", "builtin", "command", "do", "elif", "else", "env", "exec", "if", "nice", "nohup", "sudo",
    "then", "time", "until", "while",
];

const SHELLS: [&str; 4] = ["bash", "dash", "sh", "zsh"];

const STRUCTURED_EDITORS: [&str; 4] = ["gojq", "jaq", "jq", "yq"];

#[derive(Clone, Copy)]
enum Interpreter {
    Python,
    Node,
}

const SCRIPT_DEPTH_MAX: usize = 2;

const COMMAND_SEPARATORS: [char; 9] = [';', '&', '|', '\n', '(', ')', '{', '}', '`'];

const XARGS_OPTIONS_WITH_VALUE: [&str; 9] = ["-I", "-n", "-L", "-P", "-d", "-a", "-s", "-E", "-e"];

const PYTHON_WRITE: &str = concat!(
    r#"open\([^)]*?,\s*(?:mode\s*=\s*)?['"][rbt]*[wax+]"#,
    r#"|\.open\(\s*['"][rbt]*[wax+]"#,
    r"|\.write_(?:text|bytes)\(",
    r"|\bos\.(?:replace|rename)\(",
    r"|\bshutil\.(?:move|copy|copy2|copyfile)\(",
    r"|\bfileinput\.(?:input|FileInput)\([^)]*inplace\s*=\s*True",
);

const NODE_WRITE: &str = r"\b(?:writeFileSync|writeFile|appendFileSync|appendFile|renameSync|copyFileSync|createWriteStream)\(";

const REDIRECT_TARGET: &str = r"(?:^|[^0-9&>])>{1,2}\s*([^\s;&|<>()]+)";

const SCRIPT_TARGET: &str =
    r#"(?i)(?:^|[^0-9&>])>{1,2}\s*["']?[^\s;&|<>()"']*\.sh["']?(?:[\s;&|)]|$)"#;

fn compiled(pattern: &str) -> Regex {
    match Regex::new(pattern) {
        Ok(regex) => regex,
        Err(error) => unreachable!("a pattern written in this file compiles: {error}"),
    }
}

#[must_use]
pub fn verdict(command: &str) -> Verdict {
    let patterns = Patterns::new();
    patterns.judge(command, 0)
}

struct Patterns {
    python_write: LazyCell<Regex>,
    node_write: LazyCell<Regex>,
    redirect_target: LazyCell<Regex>,
    script_target: LazyCell<Regex>,
}

impl Patterns {
    fn new() -> Self {
        Self {
            python_write: LazyCell::new(|| compiled(PYTHON_WRITE)),
            node_write: LazyCell::new(|| compiled(NODE_WRITE)),
            redirect_target: LazyCell::new(|| compiled(REDIRECT_TARGET)),
            script_target: LazyCell::new(|| compiled(SCRIPT_TARGET)),
        }
    }

    fn judge(&self, command: &str, depth: usize) -> Verdict {
        assert!(
            depth <= SCRIPT_DEPTH_MAX,
            "a nested script is read to a bounded depth"
        );
        let lexed = lex(command);
        let line = Line::of(&lexed);
        let structured = line.runs_any(&STRUCTURED_EDITORS);
        for words in &line.commands {
            match self.editor_offense(words, line.quoted) {
                Some(Offense::Sponge) if structured => {}
                Some(offense) => return Verdict::Deny(offense),
                None => {}
            }
        }
        if !structured && self.moves_over_original(&line) {
            return Verdict::Deny(Offense::MoveOverOriginal);
        }
        for heredoc in &lexed.heredocs {
            if let Some(offense) = self.heredoc_write(heredoc, &line) {
                return Verdict::Deny(offense);
            }
        }
        if depth < SCRIPT_DEPTH_MAX {
            for heredoc in &lexed.heredocs {
                if !self.runs_as_script(&heredoc.opener) {
                    continue;
                }
                if let Verdict::Deny(offense) = self.judge(&heredoc.body, after(depth)) {
                    return Verdict::Deny(offense);
                }
            }
        }
        Verdict::Allow
    }

    fn runs_as_script(&self, opener: &str) -> bool {
        let lexed = lex(opener);
        let fed_to_shell = Line::of(&lexed).runs_any(&SHELLS);
        fed_to_shell || self.script_target.is_match(opener)
    }

    fn editor_offense(&self, words: &[&str], quoted: &[String]) -> Option<Offense> {
        let (name, arguments) = program(words)?;
        match name {
            "sed" | "gsed" => sed_in_place(arguments).then_some(Offense::SedInPlace),
            "perl" => perl_in_place(arguments).then_some(Offense::PerlInPlace),
            "awk" | "gawk" => awk_in_place(arguments).then_some(Offense::AwkInPlace),
            "sponge" => Some(Offense::Sponge),
            _ => {
                let language = interpreter(name)?;
                let code: Vec<String> = arguments.iter().map(|word| expand(word, quoted)).collect();
                code.iter()
                    .find_map(|text| self.interpreter_write(language, text))
            }
        }
    }

    fn interpreter_write(&self, language: Interpreter, code: &str) -> Option<Offense> {
        match language {
            Interpreter::Python => self
                .python_write
                .is_match(code)
                .then_some(Offense::PythonWrite),
            Interpreter::Node => self.node_write.is_match(code).then_some(Offense::NodeWrite),
        }
    }

    fn heredoc_write(&self, heredoc: &Heredoc, line: &Line<'_>) -> Option<Offense> {
        let language = self.heredoc_interpreter(heredoc, line)?;
        self.interpreter_write(language, &heredoc.body)
    }

    fn heredoc_interpreter(&self, heredoc: &Heredoc, line: &Line<'_>) -> Option<Interpreter> {
        let opener = lex(&heredoc.opener);
        let opener_commands = simple_commands(&opener.outer);
        let fed = opener_commands
            .iter()
            .find_map(|words| fed_interpreter(words));
        if fed.is_some() {
            return fed;
        }
        let written = self.written_script(&opener)?;
        line.commands.iter().find_map(|words| {
            let (language, script) = script_run(words, line.quoted)?;
            (script == written).then_some(language)
        })
    }

    fn written_script(&self, opener: &Lexed) -> Option<String> {
        let captures = self.redirect_target.captures(&opener.outer)?;
        let Some(target) = captures.get(1) else {
            unreachable!("the pattern's one group takes part in every match");
        };
        Some(expand(target.as_str(), &opener.quoted))
    }

    fn moves_over_original(&self, line: &Line<'_>) -> bool {
        let mut targets: Vec<&str> = Vec::new();
        if line.outer.contains('>') {
            for captures in self.redirect_target.captures_iter(line.outer) {
                let Some(target) = captures.get(1) else {
                    unreachable!("the pattern's one group takes part in every match");
                };
                if target.as_str() != "/dev/null" {
                    targets.push(target.as_str());
                }
            }
        }
        if targets.is_empty() {
            return false;
        }
        line.commands.iter().enumerate().any(|(index, words)| {
            let Some(("mv", arguments)) = program(words) else {
                return false;
            };
            let operands = skip_options(arguments);
            let [source, .., destination] = operands else {
                return false;
            };
            if targets.contains(source) {
                named_elsewhere(&line.commands, index, destination)
            } else {
                false
            }
        })
    }
}

fn after(depth: usize) -> usize {
    let Some(next) = depth.checked_add(1) else {
        unreachable!("the depth stays at or under its bound");
    };
    next
}

struct Lexed {
    outer: String,
    quoted: Vec<String>,
    heredocs: Vec<Heredoc>,
}

struct Line<'l> {
    outer: &'l str,
    quoted: &'l [String],
    commands: Vec<Vec<&'l str>>,
}

impl<'l> Line<'l> {
    fn of(lexed: &'l Lexed) -> Self {
        Self {
            outer: &lexed.outer,
            quoted: &lexed.quoted,
            commands: simple_commands(&lexed.outer),
        }
    }

    fn runs_any(&self, names: &[&str]) -> bool {
        self.commands
            .iter()
            .any(|words| program(words).is_some_and(|(name, _)| names.contains(&name)))
    }
}

struct Heredoc {
    opener: String,
    body: String,
}

fn lex(command: &str) -> Lexed {
    let mut outer = String::with_capacity(command.len());
    let mut quoted: Vec<String> = Vec::new();
    let mut indices: BTreeMap<String, usize> = BTreeMap::new();
    let mut line = String::new();
    let mut heredocs: Vec<Heredoc> = Vec::new();
    let mut pending: Vec<String> = Vec::new();
    let mut characters = command.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\'' | '"' => {
                let text = quoted_text(&mut characters, character);
                line.push(character);
                line.push_str(&text);
                line.push(character);
                let index = intern(&mut quoted, &mut indices, text);
                outer.push(character);
                outer.push_str(&index.to_string());
                outer.push(character);
            }
            '\\' => {
                outer.push(character);
                line.push(character);
                if let Some(escaped) = characters.next() {
                    outer.push(escaped);
                    line.push(escaped);
                }
            }
            '#' if starts_word(&outer) => {
                while characters.next_if(|next| *next != '\n').is_some() {}
            }
            '<' if characters.peek() == Some(&'<') => {
                characters.next();
                let operator = if characters.next_if_eq(&'<').is_some() {
                    "<<<".to_owned()
                } else {
                    let terminator = heredoc_terminator(&mut characters);
                    pending.push(terminator.clone());
                    let unquoted: String = terminator
                        .chars()
                        .filter(|next| !matches!(next, '\'' | '"'))
                        .collect();
                    format!("<<{unquoted}")
                };
                outer.push_str(&operator);
                line.push_str(&operator);
            }
            '\n' => {
                for terminator in core::mem::take(&mut pending) {
                    let body = heredoc_body(&mut characters, &terminator);
                    heredocs.push(Heredoc {
                        opener: line.clone(),
                        body,
                    });
                }
                outer.push('\n');
                line.clear();
            }
            _ => {
                outer.push(character);
                line.push(character);
            }
        }
    }
    Lexed {
        outer,
        quoted,
        heredocs,
    }
}

fn intern(quoted: &mut Vec<String>, indices: &mut BTreeMap<String, usize>, text: String) -> usize {
    if let Some(index) = indices.get(&text) {
        return *index;
    }
    let index = quoted.len();
    indices.insert(text.clone(), index);
    quoted.push(text);
    assert_eq!(
        quoted.len(),
        indices.len(),
        "every quoted string has one index"
    );
    index
}

fn expand(word: &str, quoted: &[String]) -> String {
    let mut text = String::with_capacity(word.len());
    let mut characters = word.chars();
    while let Some(character) = characters.next() {
        match character {
            '\\' => {
                text.push(character);
                if let Some(escaped) = characters.next() {
                    text.push(escaped);
                }
            }
            '\'' | '"' => {
                let digits: String = characters
                    .by_ref()
                    .take_while(|next| *next != character)
                    .collect();
                let found = digits
                    .parse::<usize>()
                    .ok()
                    .and_then(|index| quoted.get(index));
                let Some(string) = found else {
                    unreachable!("an unescaped quote mark in a lexed word opens a token");
                };
                text.push_str(string);
            }
            _ => text.push(character),
        }
    }
    text
}

type Characters<'c> = core::iter::Peekable<core::str::Chars<'c>>;

fn quoted_text(characters: &mut Characters<'_>, quote: char) -> String {
    let mut text = String::new();
    while let Some(character) = characters.next() {
        if character == quote {
            break;
        }
        text.push(character);
        if quote == '"' && character == '\\' {
            if let Some(escaped) = characters.next() {
                text.push(escaped);
            }
        }
    }
    text
}

fn starts_word(outer: &str) -> bool {
    outer
        .chars()
        .last()
        .is_none_or(|last| last.is_whitespace() || matches!(last, ';' | '&' | '|' | '('))
}

fn heredoc_terminator(characters: &mut Characters<'_>) -> String {
    characters.next_if_eq(&'-');
    while characters
        .next_if(|next| *next == ' ' || *next == '\t')
        .is_some()
    {}
    let mut terminator = String::new();
    let quote = characters.next_if(|next| *next == '\'' || *next == '"');
    while let Some(next) = characters.peek() {
        let ends = match quote {
            Some(quote) => *next == quote,
            None => next.is_whitespace() || matches!(next, ';' | '&' | '|' | '<' | '>' | '(' | ')'),
        };
        if ends {
            break;
        }
        if *next != '\\' {
            terminator.push(*next);
        }
        characters.next();
    }
    if quote.is_some() {
        characters.next();
    }
    terminator
}

fn heredoc_body(characters: &mut Characters<'_>, terminator: &str) -> String {
    let mut body = String::new();
    let mut line = String::new();
    for character in characters.by_ref() {
        if character != '\n' {
            line.push(character);
            continue;
        }
        if line.trim() == terminator {
            return body;
        }
        body.push_str(&line);
        body.push('\n');
        line.clear();
    }
    if line.trim() != terminator {
        body.push_str(&line);
    }
    body
}

fn simple_commands(outer: &str) -> Vec<Vec<&str>> {
    outer
        .split(COMMAND_SEPARATORS)
        .map(|piece| piece.split_whitespace().collect::<Vec<&str>>())
        .filter(|words| !words.is_empty())
        .collect()
}

fn program<'w>(words: &'w [&'w str]) -> Option<(&'w str, &'w [&'w str])> {
    let mut rest = words;
    for _ in 0..=words.len() {
        let (first, tail) = rest.split_first()?;
        if is_assignment(first) || COMMAND_PREFIXES.contains(first) {
            rest = tail;
        } else if *first == "xargs" {
            rest = skip_xargs_options(tail);
        } else if *first == "timeout" {
            let options_skipped = skip_options(tail);
            rest = options_skipped
                .split_first()
                .map_or(options_skipped, |(_, after_duration)| after_duration);
        } else {
            let name = first.rsplit('/').next().unwrap_or(first);
            return Some((name, tail));
        }
    }
    unreachable!("every pass consumes at least one word, so the words run out first");
}

fn is_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    let mut characters = name.chars();
    let starts = characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_');
    starts && characters.all(|next| next.is_ascii_alphanumeric() || next == '_')
}

fn skip_options<'w>(words: &'w [&'w str]) -> &'w [&'w str] {
    let position = words
        .iter()
        .position(|word| !word.starts_with('-'))
        .unwrap_or(words.len());
    words.get(position..).unwrap_or_default()
}

fn skip_xargs_options<'w>(words: &'w [&'w str]) -> &'w [&'w str] {
    let mut rest = words;
    while let Some((first, tail)) = rest.split_first() {
        if !first.starts_with('-') {
            break;
        }
        rest = if XARGS_OPTIONS_WITH_VALUE.contains(first) {
            tail.split_first().map_or(tail, |(_, after)| after)
        } else {
            tail
        };
    }
    rest
}

fn interpreter(name: &str) -> Option<Interpreter> {
    if matches!(name, "node" | "deno" | "bun") {
        return Some(Interpreter::Node);
    }
    if name.starts_with("python") || name.starts_with("pypy") {
        return Some(Interpreter::Python);
    }
    None
}

fn fed_interpreter(words: &[&str]) -> Option<Interpreter> {
    let (name, arguments) = program(words)?;
    let language = interpreter(name)?;
    let feeds = arguments
        .iter()
        .any(|word| word.contains("<<") && !word.contains("<<<"));
    feeds.then_some(language)
}

fn script_run(words: &[&str], quoted: &[String]) -> Option<(Interpreter, String)> {
    let (name, arguments) = program(words)?;
    let language = interpreter(name)?;
    let operand = skip_options(arguments).first()?;
    let script = expand(operand, quoted);
    Some((language, script))
}

fn sed_in_place(arguments: &[&str]) -> bool {
    arguments.iter().any(|argument| {
        if *argument == "--in-place" || argument.starts_with("--in-place=") {
            return true;
        }
        let Some(cluster) = short_cluster(argument) else {
            return false;
        };
        for flag in cluster.chars() {
            match flag {
                'i' => return true,
                'e' | 'f' | 'l' => return false,
                _ => {}
            }
        }
        false
    })
}

fn perl_in_place(arguments: &[&str]) -> bool {
    arguments.iter().any(|argument| {
        let Some(cluster) = short_cluster(argument) else {
            return false;
        };
        let mut flags = cluster.chars().peekable();
        while let Some(flag) = flags.next() {
            match flag {
                'i' => return true,
                'e' | 'E' | 'M' | 'm' | 'I' | 'D' | 'd' | 'F' | 'x' | 'C' => return false,
                '0' | 'l' => while flags.next_if(char::is_ascii_hexdigit).is_some() {},
                _ => {}
            }
        }
        false
    })
}

fn short_cluster(argument: &str) -> Option<&str> {
    if argument.starts_with("--") {
        return None;
    }
    argument.strip_prefix('-')
}

fn awk_in_place(arguments: &[&str]) -> bool {
    let attached = arguments
        .iter()
        .any(|argument| *argument == "-iinplace" || *argument == "--include=inplace");
    let separate = arguments
        .windows(2)
        .any(|pair| matches!(pair, ["-i" | "--include", "inplace"]));
    attached || separate
}

fn named_elsewhere(commands: &[Vec<&str>], skipped: usize, path: &str) -> bool {
    commands
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != skipped)
        .flat_map(|(_, words)| words.iter())
        .any(|word| word.trim_start_matches('<') == path)
}

#[cfg(test)]
mod tests;
