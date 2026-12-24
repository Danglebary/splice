use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::{Action, FileFailure, Target};

const TEMPORARY_NAMES_MAX: usize = 16;
const PRIVATE_FILE_MODE: u32 = 0o600;
const NEW_FILE_MODE: u32 = 0o666;

pub fn write_atomically(target: &Target, text: &str) -> io::Result<()> {
    let temporary = stage(target, text)?;
    fs::rename(&temporary, &target.location).map_err(|error| without_temporary(&temporary, error))
}

pub fn stage(target: &Target, text: &str) -> io::Result<PathBuf> {
    let location = &target.location;
    let permissions = target.permissions.as_ref();
    let directory = match location.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    fs::create_dir_all(directory)?;
    let Some(name) = location.file_name() else {
        return Err(io::Error::other("the path names no file"));
    };
    let mode = permissions.map_or(NEW_FILE_MODE, |_| PRIVATE_FILE_MODE);
    let (temporary, file) = create_temporary(directory, name, mode)?;
    match write_synced(file, text, permissions) {
        Ok(()) => Ok(temporary),
        Err(error) => Err(without_temporary(&temporary, error)),
    }
}

pub fn discard(temporaries: &[PathBuf]) -> Vec<FileFailure> {
    let mut failures = Vec::new();
    for temporary in temporaries {
        if let Err(error) = fs::remove_file(temporary) {
            failures.push(FileFailure {
                path: temporary.clone(),
                action: Action::RemoveTemporary,
                error,
            });
        }
    }
    failures
}

fn create_temporary(directory: &Path, name: &OsStr, mode: u32) -> io::Result<(PathBuf, fs::File)> {
    for attempt in 0..TEMPORARY_NAMES_MAX {
        let temporary = directory.join(temporary_name(name, attempt));
        let opened = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&temporary);
        match opened {
            Ok(file) => return Ok((temporary, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!("all {TEMPORARY_NAMES_MAX} temporary names beside the file are taken"),
    ))
}

fn temporary_name(name: &OsStr, attempt: usize) -> OsString {
    let mut temporary = OsString::from(".");
    temporary.push(name);
    temporary.push(".splice");
    if attempt > 0 {
        temporary.push(format!("-{attempt}"));
    }
    temporary
}

fn without_temporary(temporary: &Path, error: io::Error) -> io::Error {
    match fs::remove_file(temporary) {
        Ok(()) => error,
        Err(cleanup) if cleanup.kind() == io::ErrorKind::NotFound => error,
        Err(cleanup) => io::Error::other(format!(
            "{error}; the temporary {} remains: {cleanup}",
            temporary.display()
        )),
    }
}

fn write_synced(
    mut file: fs::File,
    text: &str,
    permissions: Option<&fs::Permissions>,
) -> io::Result<()> {
    file.write_all(text.as_bytes())?;
    if let Some(permissions) = permissions {
        file.set_permissions(permissions.clone())?;
    }
    file.sync_all()
}
