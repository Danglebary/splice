mod cli;
mod exit;
mod hook;
mod report;

use std::fs;
use std::io::{self, Read};
use std::num::NonZeroUsize;
use std::process::{self, ExitCode, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use cli::{Command, Options};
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

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let exit = match cli::parse_arguments(&arguments) {
        Ok(Command::Help) => {
            print!("{}", report::HELP);
            Exit::Done
        }
        Ok(Command::Version) => {
            println!("splice {}", env!("CARGO_PKG_VERSION"));
            Exit::Done
        }
        Ok(Command::Guard) => run_guard(),
        Ok(Command::Brief) => run_brief(),
        Ok(Command::Apply(options)) => run_apply(&options),
        Ok(Command::Try {
            options,
            expect_failure,
            program,
        }) => run_try(&options, expect_failure, &program),
        Err(fault) => {
            eprint!("{}", report::usage_fault(&fault));
            Exit::Usage
        }
    };
    ExitCode::from(exit)
}

struct Edit {
    script: Script,
    snapshot: Snapshot,
    plan: Plan,
}

fn run_apply(options: &Options) -> Exit {
    let edit = match load_edit(options) {
        Ok(edit) => edit,
        Err(failed) => return failed,
    };
    if options.diff || options.dry_run {
        print!("{}", edit.plan.diff());
    }
    if options.dry_run {
        return Exit::Done;
    }
    match edit.snapshot.write(&edit.plan.texts()) {
        Ok(_) => {
            let landed = landed_of(&edit.script);
            eprint!("{}", report::landed(&landed));
            Exit::Done
        }
        Err(failure) => {
            eprint!("{}", report::write_failure(&failure));
            write_failure_code(&failure)
        }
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

fn run_try(options: &Options, expect_failure: bool, program: &[String]) -> Exit {
    let edit = match load_edit(options) {
        Ok(edit) => edit,
        Err(failed) => return failed,
    };
    let Some((name, arguments)) = program.split_first() else {
        unreachable!("the grammar refuses `try` without a program");
    };
    let interruption = match register_interruption() {
        Ok(interruption) => interruption,
        Err(failed) => return failed,
    };
    if options.diff {
        print!("{}", edit.plan.diff());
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
    if let Err(failed) = restore(written) {
        return failed;
    }
    let signal = interruption.load(Ordering::SeqCst);
    if signal != NO_SIGNAL {
        eprint!("{}", report::INTERRUPTED);
        return exit::interrupted(signal);
    }
    let Some(status) = status else {
        unreachable!("the command runs unless an interrupt came before it");
    };
    command_outcome(name, status, expect_failure)
}

fn abandon(failure: WriteFailure) -> Exit {
    match failure {
        WriteFailure::Stale { .. } | WriteFailure::NotWritten(_) => {
            eprint!("{}", report::write_failure(&failure));
            write_failure_code(&failure)
        }
        WriteFailure::NotVerified { written, fault } => {
            let restored = written.restore();
            eprint!("{}", report::read_back_fault(&fault));
            if let Err(failure) = restored {
                eprint!("{}", report::restore_failure(&failure));
            }
            Exit::Fault
        }
    }
}

const fn write_failure_code(failure: &WriteFailure) -> Exit {
    match failure {
        WriteFailure::Stale { .. } => Exit::Refused,
        WriteFailure::NotWritten(_) | WriteFailure::NotVerified { .. } => Exit::Fault,
    }
}

fn restore(written: Written) -> Result<(), Exit> {
    written.restore().map_err(|failure| {
        eprint!("{}", report::restore_failure(&failure));
        Exit::Fault
    })
}

fn register_interruption() -> Result<Arc<AtomicUsize>, Exit> {
    let interruption = Arc::new(AtomicUsize::new(NO_SIGNAL));
    for signal in [SIGINT, SIGTERM, SIGHUP] {
        let Ok(number) = usize::try_from(signal) else {
            unreachable!("a signal's number is positive");
        };
        assert_ne!(number, NO_SIGNAL, "no signal is numbered 0");
        let registered =
            signal_hook::flag::register_usize(signal, Arc::clone(&interruption), number);
        if let Err(error) = registered {
            eprint!("{}", report::signal_handler_failure(&error));
            return Err(Exit::Fault);
        }
    }
    Ok(interruption)
}

fn command_outcome(name: &str, status: io::Result<ExitStatus>, expect_failure: bool) -> Exit {
    match status {
        Ok(status) => exit::command_ended(status, expect_failure),
        Err(error) => {
            eprint!("{}", report::program_failure(name, &error));
            exit::command_not_started(error.kind())
        }
    }
}

fn run_guard() -> Exit {
    let input = match read_bounded(io::stdin().lock(), HOOK_INPUT_BYTES_MAX) {
        Ok(Some(input)) => input,
        Ok(None) => {
            eprint!(
                "{}",
                report::hook_input_unreadable("it is past the size splice reads")
            );
            return Exit::HookError;
        }
        Err(error) => {
            eprint!("{}", report::hook_input_unreadable(&error.to_string()));
            return Exit::HookError;
        }
    };
    let command = match hook::hook_input(&input) {
        Ok(HookInput::Bash(command)) => command,
        Ok(HookInput::OtherTool) => return Exit::Done,
        Err(fault) => {
            eprint!("{}", report::hook_input_fault(&fault));
            return Exit::HookError;
        }
    };
    match guard::verdict(&command) {
        Verdict::Allow => Exit::Done,
        Verdict::Deny(offense) => {
            eprint!("{}", report::guard_denial(offense));
            Exit::HookBlock
        }
    }
}

fn run_brief() -> Exit {
    let output = hook::hook_output(hook::BRIEFING);
    print!("{output}");
    Exit::Done
}

fn load_edit(options: &Options) -> Result<Edit, Exit> {
    let script = read_script(options)?;
    let directory = std::env::current_dir().map_err(|error| {
        eprint!("{}", report::working_directory_unreadable(&error));
        Exit::Fault
    })?;
    let root = Root::unconfined(directory);
    let snapshot = root.read(script.paths()).map_err(|failure| {
        eprint!("{}", report::read_failure(&failure));
        match failure {
            ReadFailure::Refused(_) => Exit::Refused,
            ReadFailure::Unreadable(_) => Exit::Fault,
        }
    })?;
    let plan = script.plan(&snapshot.texts()).map_err(|error| {
        eprint!("{}", report::plan_error(&error));
        Exit::Refused
    })?;
    Ok(Edit {
        script,
        snapshot,
        plan,
    })
}

fn read_script(options: &Options) -> Result<Script, Exit> {
    let read = match &options.script {
        Some(path) => fs::File::open(path).and_then(|file| read_bounded(file, SCRIPT_BYTES_MAX)),
        None => read_bounded(io::stdin().lock(), SCRIPT_BYTES_MAX),
    };
    let bytes = match read {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            eprint!(
                "{}",
                report::script_unreadable(&format!("it is past {SCRIPT_BYTES_MAX} bytes"))
            );
            return Err(Exit::Usage);
        }
        Err(error) => {
            let detail = match &options.script {
                Some(path) => format!("{path}: {error}"),
                None => error.to_string(),
            };
            eprint!("{}", report::script_unreadable(&detail));
            return Err(Exit::Fault);
        }
    };
    let Ok(text) = String::from_utf8(bytes) else {
        eprint!("{}", report::script_unreadable("it is not UTF-8 text"));
        return Err(Exit::Usage);
    };
    script::parse(&text).map_err(|error| {
        eprint!("{}", report::script_error(&error));
        Exit::Usage
    })
}

fn read_bounded(reader: impl Read, limit: u64) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    reader
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)?;
    let within = u64::try_from(bytes.len()).is_ok_and(|length| length <= limit);
    Ok(within.then_some(bytes))
}
