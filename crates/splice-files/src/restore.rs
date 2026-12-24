use std::fs;
use std::io;
use std::path::PathBuf;

use crate::stage::write_atomically;
use crate::{Action, FileFailure, RestoreFailure, Target, Written};

impl Written {
    /// # Errors
    ///
    /// Returns the files that could not be put back and the directories made for new
    /// files that could not be removed. Every other file is restored. A directory that
    /// has come to hold something else stays, which is no failure.
    pub fn restore(self) -> Result<(), RestoreFailure> {
        let files = restore_texts(&self.targets);
        let directories = remove_directories(&self.targets);
        if files.is_empty() && directories.is_empty() {
            Ok(())
        } else {
            Err(RestoreFailure { files, directories })
        }
    }
}

pub fn restore_texts<'a>(targets: impl IntoIterator<Item = &'a Target>) -> Vec<FileFailure> {
    let mut failures = Vec::new();
    for target in targets {
        if let Err(error) = restore_text(target) {
            failures.push(FileFailure {
                path: PathBuf::from(&target.path),
                action: Action::Restore,
                error,
            });
        }
    }
    failures
}

fn restore_text(target: &Target) -> io::Result<()> {
    let Some(original) = &target.original else {
        return fs::remove_file(&target.location);
    };
    write_atomically(target, original)?;
    let text = fs::read_to_string(&target.location)?;
    if &text == original {
        Ok(())
    } else {
        Err(io::Error::other("the file read back differs"))
    }
}

pub fn remove_directories<'a>(targets: impl IntoIterator<Item = &'a Target>) -> Vec<FileFailure> {
    let mut failures = Vec::new();
    for target in targets {
        for directory in &target.directories {
            match fs::remove_dir(directory) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => break,
                Err(error) => {
                    failures.push(FileFailure {
                        path: directory.clone(),
                        action: Action::RemoveDirectory,
                        error,
                    });
                    break;
                }
            }
        }
    }
    failures
}
