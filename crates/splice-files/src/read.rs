use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::root::resolve;
use crate::{Action, FileFailure, ReadFailure, Reason, Refusal, Root, Snapshot, Target};

pub const FILE_BYTES_MAX: u64 = 67_108_864;

impl Root {
    /// # Errors
    ///
    /// Returns every refusal when a file is not UTF-8 text, holds more than
    /// `FILE_BYTES_MAX` bytes, is the same file as an earlier path, or lies outside a
    /// confined root. Returns the failure of the first file that cannot be read, whatever
    /// was refused before it.
    pub fn read<'a>(
        &self,
        paths: impl IntoIterator<Item = &'a str>,
    ) -> Result<Snapshot, ReadFailure> {
        let mut targets: Vec<Target> = Vec::new();
        let mut refusals: Vec<Refusal> = Vec::new();
        for path in paths {
            match load(self, path, &targets) {
                Ok(Ok(target)) => targets.push(target),
                Ok(Err(reason)) => refusals.push(Refusal {
                    path: path.to_owned(),
                    reason,
                }),
                Err(error) => {
                    return Err(ReadFailure::Unreadable(FileFailure {
                        path: PathBuf::from(path),
                        action: Action::Read,
                        error,
                    }));
                }
            }
        }
        if refusals.is_empty() {
            Ok(Snapshot { targets })
        } else {
            Err(ReadFailure::Refused(refusals))
        }
    }
}

impl Snapshot {
    #[must_use]
    pub fn texts(&self) -> BTreeMap<&str, Option<&str>> {
        self.targets
            .iter()
            .map(|target| (target.path.as_str(), target.original.as_deref()))
            .collect()
    }
}

fn load(root: &Root, path: &str, earlier: &[Target]) -> io::Result<Result<Target, Reason>> {
    let target = match open(root, path)? {
        Ok(target) => target,
        Err(reason) => return Ok(Err(reason)),
    };
    let same = earlier
        .iter()
        .find(|other| other.location == target.location);
    match same {
        Some(other) => Ok(Err(Reason::SameFileAs {
            path: other.path.clone(),
        })),
        None => Ok(Ok(target)),
    }
}

fn open(root: &Root, path: &str) -> io::Result<Result<Target, Reason>> {
    let given = root.join(path);
    let location = resolve(&given)?;
    if !root.admits(&location) {
        return Ok(Err(Reason::OutsideRoot));
    }
    let metadata = match fs::metadata(&location) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let directories = missing_directories(&location)?;
            return Ok(Ok(Target {
                path: path.to_owned(),
                given,
                location,
                original: None,
                permissions: None,
                directories,
            }));
        }
        Err(error) => return Err(error),
    };
    if metadata.len() > FILE_BYTES_MAX {
        return Ok(Err(Reason::TooLarge {
            bytes: metadata.len(),
        }));
    }
    let bytes = fs::read(&location)?;
    let Ok(original) = String::from_utf8(bytes) else {
        return Ok(Err(Reason::NotText));
    };
    Ok(Ok(Target {
        path: path.to_owned(),
        given,
        location,
        original: Some(original),
        permissions: Some(metadata.permissions()),
        directories: Vec::new(),
    }))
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
