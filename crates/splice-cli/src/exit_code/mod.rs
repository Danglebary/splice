use std::io;
use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;

pub const SUCCESS: u8 = 0;
pub const REFUSED: u8 = 1;
pub const USAGE: u8 = 2;
pub const IO: u8 = 3;
pub const SURVIVED: u8 = 4;
pub const PROGRAM_NOT_EXECUTABLE: u8 = 126;
pub const PROGRAM_NOT_FOUND: u8 = 127;
pub const SIGNAL_BASE: u8 = 128;

pub const HOOK_BLOCK: u8 = 2;
pub const HOOK_ERROR: u8 = 1;

/// # Panics
///
/// Panics when `status` holds neither an exit code nor a signal, which no ended command's
/// does.
#[must_use]
pub fn command_ended(status: ExitStatus, expect_failure: bool) -> u8 {
    if expect_failure {
        return if status.success() { SURVIVED } else { SUCCESS };
    }
    if let Some(code) = status.code() {
        return u8::try_from(code).unwrap_or(u8::MAX);
    }
    let Some(signal) = status.signal() else {
        unreachable!("a status with no exit code ended on a signal");
    };
    SIGNAL_BASE.saturating_add(u8::try_from(signal).unwrap_or(u8::MAX))
}

#[must_use]
pub fn command_not_started(error: io::ErrorKind) -> u8 {
    if error == io::ErrorKind::NotFound {
        PROGRAM_NOT_FOUND
    } else {
        PROGRAM_NOT_EXECUTABLE
    }
}

/// # Panics
///
/// Panics when `signal` is 128 or more, which no signal `try` handles is.
#[must_use]
pub fn interrupted(signal: usize) -> u8 {
    let Ok(number) = u8::try_from(signal) else {
        unreachable!("the signals `try` handles are numbered below 128");
    };
    let Some(code) = SIGNAL_BASE.checked_add(number) else {
        unreachable!("the signals `try` handles are numbered below 128");
    };
    code
}

#[cfg(test)]
mod tests;
