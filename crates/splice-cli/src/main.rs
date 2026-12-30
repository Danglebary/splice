use std::fs;
use std::io::{self, Read};
use std::num::NonZeroUsize;
use std::process::{self, ExitCode, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use splice::plan::Plan;
use splice::script::{self, Script};
use splice_cli::cli::{self, Command, Options};
use splice_cli::guard::{self, Verdict};
use splice_cli::hook::{self, HookInput};
use splice_cli::{exit_code, report};
use splice_files::{ReadFailure, Root, Snapshot, WriteFailure, Written};

const SCRIPT_BYTES_MAX: u64 = 16_777_216;
const HOOK_INPUT_BYTES_MAX: u64 = 4_194_304;
const NO_SIGNAL: usize = 0;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let code = match cli::parse_arguments(&arguments) {
        Ok(Command::Help) => {
            print!("{}", report::HELP);
            exit_code::SUCCESS
        }
        Ok(Command::Version) => {
            println!("splice {}", env!("CARGO_PKG_VERSION"));
            exit_code::SUCCESS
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
            exit_code::USAGE
        }
    };
    ExitCode::from(code)
}

struct Edit {
    script: Script,
    snapshot: Snapshot,
    plan: Plan,
}

fn run_apply(options: &Options) -> u8 {
    let edit = match load_edit(options) {
        Ok(edit) => edit,
        Err(code) => return code,
    };
    if options.diff || options.dry_run {
        print!("{}", edit.plan.diff());
    }
    if options.dry_run {
        return exit_code::SUCCESS;
    }
    match edit.snapshot.write(&edit.plan.texts()) {
        Ok(_) => {
            let landed = landed_of(&edit.script);
            eprint!("{}", report::landed(&landed));
            exit_code::SUCCESS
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

fn run_try(options: &Options, expect_failure: bool, program: &[String]) -> u8 {
    let edit = match load_edit(options) {
        Ok(edit) => edit,
        Err(code) => return code,
    };
    let Some((name, arguments)) = program.split_first() else {
        unreachable!("the grammar refuses `try` without a program");
    };
    let interruption = match register_interruption() {
        Ok(interruption) => interruption,
        Err(code) => return code,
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
    if let Err(code) = restore(written) {
        return code;
    }
    let signal = interruption.load(Ordering::SeqCst);
    if signal != NO_SIGNAL {
        eprint!("{}", report::INTERRUPTED);
        return exit_code::interrupted(signal);
    }
    let Some(status) = status else {
        unreachable!("the command runs unless an interrupt came before it");
    };
    command_outcome(name, status, expect_failure)
}

fn abandon(failure: WriteFailure) -> u8 {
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
            exit_code::IO
        }
    }
}

const fn write_failure_code(failure: &WriteFailure) -> u8 {
    match failure {
        WriteFailure::Stale { .. } => exit_code::REFUSED,
        WriteFailure::NotWritten(_) | WriteFailure::NotVerified { .. } => exit_code::IO,
    }
}

fn restore(written: Written) -> Result<(), u8> {
    written.restore().map_err(|failure| {
        eprint!("{}", report::restore_failure(&failure));
        exit_code::IO
    })
}

fn register_interruption() -> Result<Arc<AtomicUsize>, u8> {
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
            return Err(exit_code::IO);
        }
    }
    Ok(interruption)
}

fn command_outcome(name: &str, status: io::Result<ExitStatus>, expect_failure: bool) -> u8 {
    match status {
        Ok(status) => exit_code::command_ended(status, expect_failure),
        Err(error) => {
            eprint!("{}", report::program_failure(name, &error));
            exit_code::command_not_started(error.kind())
        }
    }
}

fn run_guard() -> u8 {
    let input = match read_bounded(io::stdin().lock(), HOOK_INPUT_BYTES_MAX) {
        Ok(Some(input)) => input,
        Ok(None) => {
            eprint!(
                "{}",
                report::hook_input_unreadable("it is past the size splice reads")
            );
            return exit_code::HOOK_ERROR;
        }
        Err(error) => {
            eprint!("{}", report::hook_input_unreadable(&error.to_string()));
            return exit_code::HOOK_ERROR;
        }
    };
    let command = match hook::hook_input(&input) {
        Ok(HookInput::Bash(command)) => command,
        Ok(HookInput::OtherTool) => return exit_code::SUCCESS,
        Err(fault) => {
            eprint!("{}", report::hook_input_fault(&fault));
            return exit_code::HOOK_ERROR;
        }
    };
    match guard::verdict(&command) {
        Verdict::Allow => exit_code::SUCCESS,
        Verdict::Deny(offense) => {
            eprint!("{}", report::guard_denial(offense));
            exit_code::HOOK_BLOCK
        }
    }
}

fn run_brief() -> u8 {
    let output = hook::hook_output(report::SUBAGENT_BRIEF);
    print!("{output}");
    exit_code::SUCCESS
}

fn load_edit(options: &Options) -> Result<Edit, u8> {
    let script = read_script(options)?;
    let directory = std::env::current_dir().map_err(|error| {
        eprint!("{}", report::working_directory_unreadable(&error));
        exit_code::IO
    })?;
    let root = Root::unconfined(directory);
    let snapshot = root.read(script.paths()).map_err(|failure| {
        eprint!("{}", report::read_failure(&failure));
        match failure {
            ReadFailure::Refused(_) => exit_code::REFUSED,
            ReadFailure::Unreadable(_) => exit_code::IO,
        }
    })?;
    let plan = script.plan(&snapshot.texts()).map_err(|error| {
        eprint!("{}", report::plan_error(&error));
        exit_code::REFUSED
    })?;
    Ok(Edit {
        script,
        snapshot,
        plan,
    })
}

fn read_script(options: &Options) -> Result<Script, u8> {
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
            return Err(exit_code::USAGE);
        }
        Err(error) => {
            let detail = match &options.script {
                Some(path) => format!("{path}: {error}"),
                None => error.to_string(),
            };
            eprint!("{}", report::script_unreadable(&detail));
            return Err(exit_code::IO);
        }
    };
    let Ok(text) = String::from_utf8(bytes) else {
        eprint!("{}", report::script_unreadable("it is not UTF-8 text"));
        return Err(exit_code::USAGE);
    };
    script::parse(&text).map_err(|error| {
        eprint!("{}", report::script_error(&error));
        exit_code::USAGE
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
