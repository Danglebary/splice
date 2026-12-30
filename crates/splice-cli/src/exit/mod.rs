use std::io;
use std::os::unix::process::ExitStatusExt;
use std::process::{ExitCode, ExitStatus};

const SIGNAL_BASE: u8 = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    Done,
    Refused,
    HookError,
    HookBlock,
    Fault,
    Survived,
    Usage,
    CommandNotExecutable,
    CommandNotFound,
    CommandEnded(u8),
    Signaled(u8),
}

impl From<Exit> for u8 {
    fn from(exit: Exit) -> Self {
        match exit {
            Exit::Done => 0,
            Exit::Refused | Exit::HookError => 1,
            Exit::HookBlock => 2,
            Exit::Fault => 3,
            Exit::Survived => 4,
            Exit::Usage => 64,
            Exit::CommandNotExecutable => 126,
            Exit::CommandNotFound => 127,
            Exit::CommandEnded(code) => code,
            Exit::Signaled(signal) => SIGNAL_BASE.saturating_add(signal),
        }
    }
}

impl From<Exit> for ExitCode {
    fn from(exit: Exit) -> Self {
        let code = u8::from(exit);
        Self::from(code)
    }
}

/// # Panics
///
/// Panics when `status` holds neither an exit code nor a signal, which no ended command's
/// does.
#[must_use]
pub fn command_ended(status: ExitStatus, expect_failure: bool) -> Exit {
    if expect_failure {
        return if status.success() {
            Exit::Survived
        } else {
            Exit::Done
        };
    }
    if let Some(code) = status.code() {
        let code = u8::try_from(code).unwrap_or(u8::MAX);
        return Exit::CommandEnded(code);
    }
    let Some(signal) = status.signal() else {
        unreachable!("a status with no exit code ended on a signal");
    };
    let signal = u8::try_from(signal).unwrap_or(u8::MAX);
    Exit::Signaled(signal)
}

#[must_use]
pub fn command_not_started(error: io::ErrorKind) -> Exit {
    if error == io::ErrorKind::NotFound {
        Exit::CommandNotFound
    } else {
        Exit::CommandNotExecutable
    }
}

/// # Panics
///
/// Panics when `signal` is 128 or more, which no signal `try` handles is.
#[must_use]
pub fn interrupted(signal: usize) -> Exit {
    let Ok(number) = u8::try_from(signal) else {
        unreachable!("the signals `try` handles are numbered below 128");
    };
    assert!(
        number < SIGNAL_BASE,
        "the signals `try` handles are numbered below 128"
    );
    Exit::Signaled(number)
}

#[cfg(test)]
mod tests;
