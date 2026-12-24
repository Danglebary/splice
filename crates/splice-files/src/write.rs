use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use crate::contents::holds;
use crate::restore::{remove_directories, restore_texts};
use crate::stage::{Staged, discard};
use crate::stale::stale_files;
use crate::{
    Action, FileFailure, NotWritten, ReadBackFault, Snapshot, Target, WriteFailure, Written,
    locations_of,
};

struct Change<'a> {
    target: &'a Target,
    text: &'a str,
}

impl Snapshot {
    /// # Errors
    ///
    /// Returns `WriteFailure::Stale` naming every file whose text, permissions, or
    /// location is no longer what was read, checked before anything is staged and again
    /// before the first file is replaced; no file is written then, and a temporary or a
    /// directory that could not be removed is listed.
    /// Returns `WriteFailure::NotWritten` when a file cannot be read again to compare it,
    /// staged, or replaced; every file already replaced is put back then, and what could
    /// not be undone is listed.
    /// Returns `WriteFailure::NotVerified` when every file is replaced and one cannot be
    /// read back or reads back different; the files stay as written, and the `Written` it
    /// carries names them and restores them.
    ///
    /// # Panics
    ///
    /// Panics when `texts` names a path that was not read, or lacks one that was.
    pub fn write(self, texts: &BTreeMap<&str, &str>) -> Result<Written, WriteFailure> {
        let changes = pair(&self.targets, texts);
        check_current(&self.targets, &Staged::default())?;
        let staged = stage_all(&self.targets, &changes).map_err(WriteFailure::NotWritten)?;
        replace_all(&self.targets, &changes, &staged)?;
        let verified = read_back(&changes);
        let written = Written {
            targets: self.targets,
            directories: staged.directories,
        };
        match verified {
            Ok(()) => Ok(written),
            Err(fault) => Err(WriteFailure::NotVerified { written, fault }),
        }
    }
}

fn pair<'a>(targets: &'a [Target], texts: &BTreeMap<&str, &'a str>) -> Vec<Change<'a>> {
    assert_eq!(
        texts.len(),
        targets.len(),
        "the texts name exactly the paths that were read"
    );
    let mut changes = Vec::with_capacity(targets.len());
    for target in targets {
        let Some(text) = texts.get(target.path.as_str()) else {
            unreachable!("no text is given for {}, which was read", target.path);
        };
        changes.push(Change { target, text });
    }
    changes
}

fn check_current(targets: &[Target], staged: &Staged) -> Result<(), WriteFailure> {
    let checked = stale_files(targets);
    if matches!(&checked, Ok(files) if files.is_empty()) {
        return Ok(());
    }
    let temporaries = discard(&staged.temporaries);
    let directories = remove_directories(&staged.directories);
    match checked {
        Ok(files) => Err(WriteFailure::Stale {
            files,
            temporaries,
            directories,
        }),
        Err(failed) => Err(WriteFailure::NotWritten(NotWritten {
            failed,
            temporaries,
            unrestored: Vec::new(),
            directories,
        })),
    }
}

fn stage_all(targets: &[Target], changes: &[Change<'_>]) -> Result<Staged, NotWritten> {
    let locations = locations_of(targets);
    let mut staged = Staged::default();
    for change in changes {
        if let Err(error) = staged.add(change.target, change.text, &locations) {
            let temporaries = discard(&staged.temporaries);
            let directories = remove_directories(&staged.directories);
            return Err(NotWritten {
                failed: write_failure(change.target, error),
                temporaries,
                unrestored: Vec::new(),
                directories,
            });
        }
    }
    Ok(staged)
}

fn replace_all(
    targets: &[Target],
    changes: &[Change<'_>],
    staged: &Staged,
) -> Result<(), WriteFailure> {
    assert_eq!(
        staged.temporaries.len(),
        changes.len(),
        "every change is staged before any file is replaced"
    );
    check_current(targets, staged)?;
    rename_all(targets, changes, staged).map_err(WriteFailure::NotWritten)
}

fn rename_all(
    targets: &[Target],
    changes: &[Change<'_>],
    staged: &Staged,
) -> Result<(), NotWritten> {
    for (index, (change, temporary)) in changes.iter().zip(&staged.temporaries).enumerate() {
        let Err(error) = fs::rename(temporary, &change.target.location) else {
            continue;
        };
        let Some(unrenamed) = staged.temporaries.get(index..) else {
            unreachable!("a failed rename's index lies inside the staged temporaries");
        };
        let temporaries = discard(unrenamed);
        let replaced = targets.iter().take(index);
        let unrestored = restore_texts(replaced, &locations_of(targets));
        let directories = remove_directories(&staged.directories);
        return Err(NotWritten {
            failed: write_failure(change.target, error),
            temporaries,
            unrestored,
            directories,
        });
    }
    Ok(())
}

fn read_back(changes: &[Change<'_>]) -> Result<(), ReadBackFault> {
    for change in changes {
        let path = &change.target.path;
        match holds(&change.target.location, change.text) {
            Ok(true) => {}
            Ok(false) => return Err(ReadBackFault::Differs { path: path.clone() }),
            Err(error) => {
                return Err(ReadBackFault::Unreadable(FileFailure {
                    path: PathBuf::from(path),
                    action: Action::Read,
                    error,
                }));
            }
        }
    }
    Ok(())
}

fn write_failure(target: &Target, error: std::io::Error) -> FileFailure {
    FileFailure {
        path: PathBuf::from(&target.path),
        action: Action::Write,
        error,
    }
}

#[cfg(test)]
mod tests;
