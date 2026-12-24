use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::contents::holds;
use crate::root::require_unmoved;
use crate::stage::write_atomically;
use crate::{Action, FileFailure, RestoreFailure, Target, Written, locations_of};

impl Written {
    /// # Errors
    ///
    /// Returns the files that could not be put back and the directories made for new
    /// files that could not be removed. Every other file is restored, and any edit made
    /// to it after the write is discarded. A file or directory whose path leads to
    /// another place now is left alone and returned. A created file that is already gone
    /// is no failure, and neither is a directory that has come to hold something else,
    /// which stays.
    pub fn restore(self) -> Result<(), RestoreFailure> {
        let files = restore_texts(&self.targets, &locations_of(&self.targets));
        let directories = remove_directories(&self.directories);
        if files.is_empty() && directories.is_empty() {
            Ok(())
        } else {
            Err(RestoreFailure { files, directories })
        }
    }
}

pub fn restore_texts<'a>(
    targets: impl IntoIterator<Item = &'a Target>,
    locations: &BTreeSet<&Path>,
) -> Vec<FileFailure> {
    let mut failures = Vec::new();
    for target in targets {
        if let Err(error) = restore_text(target, locations) {
            failures.push(FileFailure {
                path: PathBuf::from(&target.path),
                action: Action::Restore,
                error,
            });
        }
    }
    failures
}

fn restore_text(target: &Target, locations: &BTreeSet<&Path>) -> io::Result<()> {
    let location = &target.location;
    require_unmoved(location)?;
    let Some(original) = &target.original else {
        return remove_created(location);
    };
    write_atomically(target, &original.text, locations)?;
    if holds(location, &original.text)? {
        Ok(())
    } else {
        Err(io::Error::other("the file read back differs"))
    }
}

fn remove_created(location: &Path) -> io::Result<()> {
    match fs::remove_file(location) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

pub fn remove_directories(made: &[PathBuf]) -> Vec<FileFailure> {
    let mut failures = Vec::new();
    for directory in made.iter().rev() {
        if let Err(error) = remove_directory(directory) {
            failures.push(FileFailure {
                path: directory.clone(),
                action: Action::RemoveDirectory,
                error,
            });
        }
    }
    failures
}

fn remove_directory(directory: &Path) -> io::Result<()> {
    require_unmoved(directory)?;
    match fs::remove_dir(directory) {
        Err(error) => match error.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty => Ok(()),
            _ => Err(error),
        },
        Ok(()) => Ok(()),
    }
}
