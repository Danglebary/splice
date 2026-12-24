use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::root::require_unmoved;
use crate::{Action, FileFailure, Target};

const TEMPORARY_NAMES_MAX: usize = 16;
const PRIVATE_FILE_MODE: u32 = 0o600;
const NEW_FILE_MODE: u32 = 0o666;

#[derive(Debug, Default)]
pub struct Staged {
    pub temporaries: Vec<PathBuf>,
    pub directories: Vec<PathBuf>,
}

impl Staged {
    pub fn add(
        &mut self,
        target: &Target,
        text: &str,
        locations: &BTreeSet<&Path>,
    ) -> io::Result<()> {
        self.make_directories(&target.location)?;
        let temporary = stage(target, text, locations)?;
        self.temporaries.push(temporary);
        Ok(())
    }

    fn make_directories(&mut self, location: &Path) -> io::Result<()> {
        let missing = missing_directories(location)?;
        for directory in missing.into_iter().rev() {
            match fs::create_dir(&directory) {
                Ok(()) => self.directories.push(directory),
                Err(_) if directory.is_dir() => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

pub fn write_atomically(
    target: &Target,
    text: &str,
    locations: &BTreeSet<&Path>,
) -> io::Result<()> {
    fs::create_dir_all(directory_of(&target.location))?;
    let temporary = stage(target, text, locations)?;
    fs::rename(&temporary, &target.location).map_err(|error| without_temporary(&temporary, error))
}

fn stage(target: &Target, text: &str, locations: &BTreeSet<&Path>) -> io::Result<PathBuf> {
    let (temporary, file) = create_temporary(target, locations)?;
    let permissions = target
        .original
        .as_ref()
        .map(|original| &original.permissions);
    match write_synced(file, text, permissions) {
        Ok(()) => Ok(temporary),
        Err(error) => Err(without_temporary(&temporary, error)),
    }
}

pub fn discard(temporaries: &[PathBuf]) -> Vec<FileFailure> {
    let mut failures = Vec::new();
    for temporary in temporaries {
        if let Err(error) = remove_temporary(temporary) {
            failures.push(FileFailure {
                path: temporary.clone(),
                action: Action::RemoveTemporary,
                error,
            });
        }
    }
    failures
}

fn missing_directories(location: &Path) -> io::Result<Vec<PathBuf>> {
    let mut missing = Vec::new();
    for directory in location.ancestors().skip(1) {
        match fs::symlink_metadata(directory) {
            Ok(_) => break,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                missing.push(directory.to_path_buf());
            }
            Err(error) => return Err(error),
        }
    }
    Ok(missing)
}

fn directory_of(location: &Path) -> &Path {
    let Some(directory) = location.parent() else {
        unreachable!("a file's location lies inside a directory");
    };
    directory
}

fn create_temporary(
    target: &Target,
    locations: &BTreeSet<&Path>,
) -> io::Result<(PathBuf, fs::File)> {
    let location = &target.location;
    let directory = directory_of(location);
    let Some(name) = location.file_name() else {
        unreachable!("a resolved location ends in the file's name");
    };
    let mode = match &target.original {
        Some(_) => PRIVATE_FILE_MODE,
        None => NEW_FILE_MODE,
    };
    for attempt in 0..TEMPORARY_NAMES_MAX {
        let temporary = directory.join(temporary_name(name, attempt));
        if locations.contains(temporary.as_path()) {
            continue;
        }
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
    match remove_temporary(temporary) {
        Ok(()) => error,
        Err(cleanup) => io::Error::other(format!(
            "{error}; the temporary {} remains: {cleanup}",
            temporary.display()
        )),
    }
}

fn remove_temporary(temporary: &Path) -> io::Result<()> {
    require_unmoved(temporary)?;
    match fs::remove_file(temporary) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        removed => removed,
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

#[cfg(test)]
mod tests;
