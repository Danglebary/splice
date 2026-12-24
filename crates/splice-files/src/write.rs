use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use crate::restore::{remove_directories, restore_texts};
use crate::stage::{discard, stage};
use crate::stale::stale_files;
use crate::{
    Action, FileFailure, NotWritten, ReadBackFault, Snapshot, Target, WriteFailure, Written,
};

struct Change<'a> {
    target: &'a Target,
    text: &'a str,
}

impl Snapshot {
    /// # Errors
    ///
    /// Returns `WriteFailure::Stale` naming every file whose text or location is no longer
    /// what was read; nothing is written then.
    /// Returns `WriteFailure::NotWritten` when a file cannot be read again to compare it,
    /// staged, or replaced; every file already replaced is put back then, and what could
    /// not be undone is listed.
    /// Returns `WriteFailure::NotVerified` when every file is replaced and one cannot be
    /// read back or reads back different; the files stay as written, and the `Written` it
    /// carries restores them.
    ///
    /// # Panics
    ///
    /// Panics when `texts` names a path that was not read, or lacks one that was.
    pub fn write(self, texts: &BTreeMap<&str, &str>) -> Result<Written, WriteFailure> {
        let changes = pair(&self.targets, texts);
        check_current(&self.targets)?;
        replace_all(&changes).map_err(WriteFailure::NotWritten)?;
        let verified = read_back(&changes);
        let written = Written {
            targets: self.targets,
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

fn check_current(targets: &[Target]) -> Result<(), WriteFailure> {
    match stale_files(targets) {
        Ok(stale) if stale.is_empty() => Ok(()),
        Ok(stale) => Err(WriteFailure::Stale(stale)),
        Err(failed) => Err(WriteFailure::NotWritten(NotWritten {
            failed,
            temporaries: Vec::new(),
            unrestored: Vec::new(),
            directories: Vec::new(),
        })),
    }
}

fn replace_all(changes: &[Change<'_>]) -> Result<(), NotWritten> {
    let staged = stage_all(changes)?;
    assert_eq!(
        staged.len(),
        changes.len(),
        "every change is staged before any file is replaced"
    );
    rename_all(changes, &staged)
}

fn stage_all(changes: &[Change<'_>]) -> Result<Vec<PathBuf>, NotWritten> {
    let mut staged: Vec<PathBuf> = Vec::with_capacity(changes.len());
    for change in changes {
        match stage(change.target, change.text) {
            Ok(temporary) => staged.push(temporary),
            Err(error) => {
                let temporaries = discard(&staged);
                let directories = remove_directories(targets_of(changes));
                return Err(NotWritten {
                    failed: write_failure(change.target, error),
                    temporaries,
                    unrestored: Vec::new(),
                    directories,
                });
            }
        }
    }
    Ok(staged)
}

fn rename_all(changes: &[Change<'_>], staged: &[PathBuf]) -> Result<(), NotWritten> {
    for (index, (change, temporary)) in changes.iter().zip(staged).enumerate() {
        let Err(error) = fs::rename(temporary, &change.target.location) else {
            continue;
        };
        let Some(unrenamed) = staged.get(index..) else {
            unreachable!("a failed rename's index lies inside the staged temporaries");
        };
        let temporaries = discard(unrenamed);
        let replaced = targets_of(changes).take(index);
        let unrestored = restore_texts(replaced);
        let directories = remove_directories(targets_of(changes));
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
        match fs::read_to_string(&change.target.location) {
            Ok(text) if text == change.text => {}
            Ok(_) => return Err(ReadBackFault::Differs { path: path.clone() }),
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

fn targets_of<'a>(changes: &'a [Change<'_>]) -> impl Iterator<Item = &'a Target> {
    changes.iter().map(|change| change.target)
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
