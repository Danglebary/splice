use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::contents::{byte_count, read_bounded};
use crate::root::{is_symbolic_link, resolve};
use crate::{Action, FileFailure, Original, ReadFailure, Reason, Refusal, Root, Snapshot, Target};

pub const FILE_BYTES_MAX: u64 = 67_108_864;
pub const SNAPSHOT_BYTES_MAX: u64 = 268_435_456;

impl Root {
    /// # Errors
    ///
    /// Returns every refusal when a path names something other than a regular file, is a
    /// symbolic link to a file that does not exist, names the same file as an earlier
    /// path, lies inside an earlier path or holds it, or lies outside a confined root,
    /// and when a file is not UTF-8 text, holds more than `FILE_BYTES_MAX` bytes, or
    /// takes the files read together past `SNAPSHOT_BYTES_MAX` bytes. Returns the failure
    /// of the first file that cannot be read, whatever was refused before it.
    pub fn read<'a>(
        &self,
        paths: impl IntoIterator<Item = &'a str>,
    ) -> Result<Snapshot, ReadFailure> {
        let mut targets: Vec<Target> = Vec::new();
        let mut refusals: Vec<Refusal> = Vec::new();
        let mut bytes_held: u64 = 0;
        for path in paths {
            match load(self, path, &targets, bytes_held) {
                Ok(Ok(target)) => {
                    bytes_held = bytes_held.saturating_add(target_bytes(&target));
                    targets.push(target);
                }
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
            .map(|target| {
                let original = target.original.as_ref();
                let text = original.map(|original| original.text.as_str());
                (target.path.as_str(), text)
            })
            .collect()
    }
}

fn target_bytes(target: &Target) -> u64 {
    match &target.original {
        Some(original) => byte_count(original.text.as_bytes()),
        None => 0,
    }
}

fn load(
    root: &Root,
    path: &str,
    earlier: &[Target],
    bytes_held: u64,
) -> io::Result<Result<Target, Reason>> {
    let given = root.join(path);
    let location = match resolve(&given) {
        Ok(location) => location,
        Err(unresolved) if root.admits(&unresolved.reached) => return Err(unresolved.error),
        Err(_) => return Ok(Err(Reason::OutsideRoot)),
    };
    if !root.admits(&location) {
        return Ok(Err(Reason::OutsideRoot));
    }
    let same = earlier.iter().find(|other| other.location == location);
    if let Some(other) = same {
        return Ok(Err(Reason::SameFileAs {
            path: other.path.clone(),
        }));
    }
    let nested = earlier
        .iter()
        .find(|other| nest(&other.location, &location));
    if let Some(other) = nested {
        return Ok(Err(Reason::NestedWith {
            path: other.path.clone(),
        }));
    }
    let original = match find_original(&location, bytes_held)? {
        Ok(original) => original,
        Err(reason) => return Ok(Err(reason)),
    };
    Ok(Ok(Target {
        path: path.to_owned(),
        given,
        location,
        original,
    }))
}

fn nest(one: &Path, other: &Path) -> bool {
    one.starts_with(other) || other.starts_with(one)
}

fn find_original(location: &Path, bytes_held: u64) -> io::Result<Result<Option<Original>, Reason>> {
    match fs::metadata(location) {
        Ok(metadata) => {
            let original = read_original(location, &metadata, bytes_held)?;
            Ok(original.map(Some))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if is_symbolic_link(location)? {
                Ok(Err(Reason::DanglingLink))
            } else {
                Ok(Ok(None))
            }
        }
        Err(error) => Err(error),
    }
}

fn read_original(
    location: &Path,
    metadata: &fs::Metadata,
    bytes_held: u64,
) -> io::Result<Result<Original, Reason>> {
    if !metadata.is_file() {
        return Ok(Err(Reason::NotRegular));
    }
    if let Some(reason) = size_refusal(metadata.len(), bytes_held) {
        return Ok(Err(reason));
    }
    let bytes = read_bounded(location, FILE_BYTES_MAX)?;
    if let Some(reason) = size_refusal(byte_count(&bytes), bytes_held) {
        return Ok(Err(reason));
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return Ok(Err(Reason::NotText));
    };
    Ok(Ok(Original {
        text,
        permissions: metadata.permissions(),
    }))
}

fn size_refusal(bytes: u64, bytes_held: u64) -> Option<Reason> {
    let Some(remaining) = SNAPSHOT_BYTES_MAX.checked_sub(bytes_held) else {
        unreachable!("a snapshot holds no more than its limit");
    };
    if bytes > FILE_BYTES_MAX {
        Some(Reason::TooLarge { bytes })
    } else if bytes > remaining {
        Some(Reason::PastSnapshotLimit { bytes })
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
