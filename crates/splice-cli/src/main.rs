mod cli;
mod exit;
mod hook;
mod report;
#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::fs;
use std::io::{self, ErrorKind, Read, Write};
use std::num::NonZeroUsize;
use std::process::{self, ExitCode, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use cli::{Answer, Apply, Command, ScriptSource, Try};
use exit::Exit;
use hook::HookInput;
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use splice::guard::{self, Verdict};
use splice::plan::Plan;
use splice::script::{self, Script};
use splice_files::{ReadFailure, Root, Snapshot, WriteFailure, Written};

const SCRIPT_BYTES_MAX: u64 = 16_777_216;
const HOOK_INPUT_BYTES_MAX: u64 = 4_194_304;
const NO_SIGNAL: usize = 0;

enum Reply {
    Answer(String),
    Message(String, Exit),
    Silent(Exit),
}

enum Drained {
    Whole(Vec<u8>),
    PastCeiling,
}

struct Edit {
    script: Script,
    snapshot: Snapshot,
    plan: Plan,
}

fn main() -> ExitCode {
    let arguments: Vec<OsString> = std::env::args_os().collect();
    let answer = cli::answer(&arguments);
    let reply = match answer {
        Answer::Display { text } => Reply::Answer(text),
        Answer::Usage { text } => Reply::Message(text, Exit::Usage),
        Answer::Run { command } => run(&command),
    };
    let exit = emit(reply);
    ExitCode::from(exit)
}

fn run(command: &Command) -> Reply {
    match command {
        Command::Apply(apply) => run_apply(apply),
        Command::Try(attempt) => run_try(attempt),
        Command::Guard => run_guard(),
        Command::Brief => Reply::Answer(hook::hook_output(hook::BRIEFING)),
    }
}

fn run_apply(apply: &Apply) -> Reply {
    let edit = match load_edit(&apply.options.script) {
        Ok(edit) => edit,
        Err(reply) => return reply,
    };
    if apply.options.diff || apply.dry_run {
        if let Err(reply) = print_diff(&edit.plan) {
            return reply;
        }
    }
    if apply.dry_run {
        return Reply::Silent(Exit::Done);
    }
    match edit.snapshot.write(&edit.plan.texts()) {
        Ok(_) => {
            let landed = landed_of(&edit.script);
            Reply::Message(report::landed(&landed), Exit::Done)
        }
        Err(failure) => write_failed(&failure),
    }
}

fn landed_of(script: &Script) -> report::Landed {
    let Some(hunk_count) = NonZeroUsize::new(script.hunk_count()) else {
        unreachable!("the parser refuses a script without hunks");
    };
    let Some(file_count) = NonZeroUsize::new(script.paths().count()) else {
        unreachable!("the parser refuses a script naming no file");
    };
    report::Landed {
        hunk_count,
        file_count,
    }
}

fn run_try(attempt: &Try) -> Reply {
    let edit = match load_edit(&attempt.options.script) {
        Ok(edit) => edit,
        Err(reply) => return reply,
    };
    let Some((name, arguments)) = attempt.program.split_first() else {
        unreachable!("the grammar refuses `try` without a program");
    };
    let interruption = match register_interruption() {
        Ok(interruption) => interruption,
        Err(reply) => return reply,
    };
    if attempt.options.diff {
        if let Err(reply) = print_diff(&edit.plan) {
            return reply;
        }
    }
    let written = match edit.snapshot.write(&edit.plan.texts()) {
        Ok(written) => written,
        Err(failure) => return abandon(failure),
    };
    let status = if interruption.load(Ordering::SeqCst) == NO_SIGNAL {
        let command = process::Command::new(name)
            .args(arguments)
            .stdin(Stdio::null())
            .status();
        Some(command)
    } else {
        None
    };
    if let Err(reply) = restore(written) {
        return reply;
    }
    let signal = interruption.load(Ordering::SeqCst);
    if signal != NO_SIGNAL {
        return Reply::Message(report::INTERRUPTED.to_owned(), exit::interrupted(signal));
    }
    let Some(status) = status else {
        unreachable!("the command runs unless an interrupt came before it");
    };
    match status {
        Ok(status) => Reply::Silent(exit::command_ended(status, attempt.expect_fail)),
        Err(error) => {
            let text = report::program_failure(name, &error);
            Reply::Message(text, exit::command_not_started(error.kind()))
        }
    }
}

fn print_diff(plan: &Plan) -> Result<(), Reply> {
    let diff = plan.diff();
    deliver(io::stdout(), &diff)
        .map_err(|error| Reply::Message(report::diff_unprinted(&error), Exit::Fault))
}

fn abandon(failure: WriteFailure) -> Reply {
    match failure {
        WriteFailure::Stale { .. } | WriteFailure::NotWritten(_) => write_failed(&failure),
        WriteFailure::NotVerified { written, fault } => {
            let restored = written.restore();
            let mut text = report::read_back_fault(&fault);
            if let Err(failure) = restored {
                let unrestored = report::restore_failure(&failure);
                text.push_str(&unrestored);
            }
            Reply::Message(text, Exit::Fault)
        }
    }
}

fn write_failed(failure: &WriteFailure) -> Reply {
    let exit = match failure {
        WriteFailure::Stale { .. } => Exit::Refused,
        WriteFailure::NotWritten(_) | WriteFailure::NotVerified { .. } => Exit::Fault,
    };
    Reply::Message(report::write_failure(failure), exit)
}

fn restore(written: Written) -> Result<(), Reply> {
    written
        .restore()
        .map_err(|failure| Reply::Message(report::restore_failure(&failure), Exit::Fault))
}

fn register_interruption() -> Result<Arc<AtomicUsize>, Reply> {
    let interruption = Arc::new(AtomicUsize::new(NO_SIGNAL));
    for signal in [SIGINT, SIGTERM, SIGHUP] {
        let Ok(number) = usize::try_from(signal) else {
            unreachable!("a signal's number is positive");
        };
        assert_ne!(number, NO_SIGNAL, "no signal is numbered 0");
        let registered =
            signal_hook::flag::register_usize(signal, Arc::clone(&interruption), number);
        if let Err(error) = registered {
            let text = report::signal_handler_failure(&error);
            return Err(Reply::Message(text, Exit::Fault));
        }
    }
    Ok(interruption)
}

fn run_guard() -> Reply {
    let input = match read_bounded(io::stdin().lock(), HOOK_INPUT_BYTES_MAX) {
        Ok(Drained::Whole(input)) => input,
        Ok(Drained::PastCeiling) => {
            let text = report::hook_input_unreadable("it is past the size splice reads");
            return Reply::Message(text, Exit::HookError);
        }
        Err(error) => {
            let text = report::hook_input_unreadable(&error.to_string());
            return Reply::Message(text, Exit::HookError);
        }
    };
    let command = match hook::hook_input(&input) {
        Ok(HookInput::Bash(command)) => command,
        Ok(HookInput::OtherTool) => return Reply::Silent(Exit::Done),
        Err(fault) => return Reply::Message(report::hook_input_fault(&fault), Exit::HookError),
    };
    match guard::verdict(&command) {
        Verdict::Allow => Reply::Silent(Exit::Done),
        Verdict::Deny(offense) => Reply::Message(report::guard_denial(offense), Exit::HookBlock),
    }
}

fn load_edit(source: &ScriptSource) -> Result<Edit, Reply> {
    let script = read_script(source)?;
    let directory = std::env::current_dir().map_err(|error| {
        let text = report::working_directory_unreadable(&error);
        Reply::Message(text, Exit::Fault)
    })?;
    let root = Root::unconfined(directory);
    let snapshot = root.read(script.paths()).map_err(|failure| {
        let exit = match failure {
            ReadFailure::Refused(_) => Exit::Refused,
            ReadFailure::Unreadable(_) => Exit::Fault,
        };
        Reply::Message(report::read_failure(&failure), exit)
    })?;
    let plan = script
        .plan(&snapshot.texts())
        .map_err(|error| Reply::Message(report::plan_error(&error), Exit::Refused))?;
    Ok(Edit {
        script,
        snapshot,
        plan,
    })
}

fn read_script(source: &ScriptSource) -> Result<Script, Reply> {
    let read = match source {
        ScriptSource::File(path) => {
            fs::File::open(path).and_then(|file| read_bounded(file, SCRIPT_BYTES_MAX))
        }
        ScriptSource::StandardInput => read_bounded(io::stdin().lock(), SCRIPT_BYTES_MAX),
    };
    let bytes = match read {
        Ok(Drained::Whole(bytes)) => bytes,
        Ok(Drained::PastCeiling) => {
            let detail = format!("it is past {SCRIPT_BYTES_MAX} bytes");
            let text = report::script_unreadable(&detail);
            return Err(Reply::Message(text, Exit::Usage));
        }
        Err(error) => {
            let detail = match source {
                ScriptSource::File(path) => format!("{}: {error}", path.display()),
                ScriptSource::StandardInput => error.to_string(),
            };
            let text = report::script_unreadable(&detail);
            return Err(Reply::Message(text, Exit::Fault));
        }
    };
    let Ok(text) = String::from_utf8(bytes) else {
        let text = report::script_unreadable("it is not UTF-8 text");
        return Err(Reply::Message(text, Exit::Usage));
    };
    script::parse(&text).map_err(|error| Reply::Message(report::script_error(&error), Exit::Usage))
}

fn read_bounded(reader: impl Read, bytes_max: u64) -> io::Result<Drained> {
    let Some(limit) = bytes_max.checked_add(1) else {
        unreachable!("a byte ceiling stands below the integer's range");
    };
    let mut bytes = Vec::new();
    reader.take(limit).read_to_end(&mut bytes)?;
    let within = u64::try_from(bytes.len()).is_ok_and(|length| length <= bytes_max);
    if within {
        Ok(Drained::Whole(bytes))
    } else {
        Ok(Drained::PastCeiling)
    }
}

fn emit(reply: Reply) -> Exit {
    let (message, exit) = match reply {
        Reply::Silent(exit) => return exit,
        Reply::Message(message, exit) => (message, exit),
        Reply::Answer(text) => match deliver(io::stdout(), &text) {
            Ok(()) => return Exit::Done,
            Err(error) if error.kind() == ErrorKind::BrokenPipe => return Exit::Done,
            Err(error) => (report::answer_unprinted(&error), Exit::Fault),
        },
    };
    match deliver(io::stderr(), &message) {
        Ok(()) | Err(_) => exit,
    }
}

fn deliver(mut stream: impl Write, text: &str) -> io::Result<()> {
    stream.write_all(text.as_bytes())?;
    stream.flush()
}
