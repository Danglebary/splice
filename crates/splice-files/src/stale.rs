use std::fs::{self, File};
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};

use crate::root::resolve;
use crate::{Action, FILE_BYTES_MAX, FileFailure, StaleFile, StaleReason, Target};

pub fn stale_files(targets: &[Target]) -> Result<Vec<StaleFile>, FileFailure> {
    let mut stale = Vec::new();
    for target in targets {
        match stale_reason(target) {
            Ok(None) => {}
            Ok(Some(reason)) => stale.push(StaleFile {
                path: target.path.clone(),
                reason,
            }),
            Err(error) => {
                return Err(FileFailure {
                    path: PathBuf::from(&target.path),
                    action: Action::Read,
                    error,
                });
            }
        }
    }
    Ok(stale)
}

fn stale_reason(target: &Target) -> io::Result<Option<StaleReason>> {
    if location_moved(target)? {
        return Ok(Some(StaleReason::LocationMoved));
    }
    let current = match &target.original {
        Some(original) => holds(&target.location, original)?,
        None => !fs::exists(&target.location)?,
    };
    if current {
        Ok(None)
    } else {
        Ok(Some(StaleReason::TextChanged))
    }
}

fn location_moved(target: &Target) -> io::Result<bool> {
    match resolve(&target.given) {
        Ok(location) => Ok(location != target.location),
        Err(error) if error.kind() == ErrorKind::NotADirectory => Ok(true),
        Err(error) => Err(error),
    }
}

fn holds(location: &Path, original: &str) -> io::Result<bool> {
    match read_bounded(location) {
        Ok(bytes) => Ok(bytes == original.as_bytes()),
        Err(error) => match error.kind() {
            ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::IsADirectory => Ok(false),
            _ => Err(error),
        },
    }
}

fn read_bounded(location: &Path) -> io::Result<Vec<u8>> {
    let file = File::open(location)?;
    let mut bytes = Vec::new();
    file.take(FILE_BYTES_MAX.saturating_add(1))
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}
