use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use crate::contents::holds;
use crate::root::leads_to;
use crate::{Action, FileFailure, Original, StaleFile, StaleReason, Target};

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
    if !leads_to(&target.given, &target.location)? {
        return Ok(Some(StaleReason::LocationMoved));
    }
    match &target.original {
        Some(original) => match change_since(&target.location, original) {
            Err(error) if names_no_file(&error) => Ok(Some(StaleReason::TextChanged)),
            compared => compared,
        },
        None if fs::exists(&target.location)? => Ok(Some(StaleReason::TextChanged)),
        None => Ok(None),
    }
}

fn change_since(location: &Path, original: &Original) -> io::Result<Option<StaleReason>> {
    let metadata = fs::metadata(location)?;
    if !metadata.is_file() {
        return Ok(Some(StaleReason::TextChanged));
    }
    if metadata.permissions() != original.permissions {
        return Ok(Some(StaleReason::PermissionsChanged));
    }
    if holds(location, &original.text)? {
        Ok(None)
    } else {
        Ok(Some(StaleReason::TextChanged))
    }
}

fn names_no_file(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::IsADirectory
    )
}
