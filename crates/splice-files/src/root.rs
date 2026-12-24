use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use crate::{Action, FileFailure};

#[derive(Debug, Clone)]
pub struct Root {
    directory: PathBuf,
    confinement: Confinement,
}

#[derive(Debug, Clone, Copy)]
enum Confinement {
    Unconfined,
    Confined,
}

impl Root {
    /// # Panics
    ///
    /// Panics when `directory` is a relative path.
    pub fn unconfined(directory: impl Into<PathBuf>) -> Self {
        let directory = directory.into();
        assert!(
            directory.is_absolute(),
            "a root is an absolute path, so no path resolves against the working directory"
        );
        Self {
            directory,
            confinement: Confinement::Unconfined,
        }
    }

    /// # Errors
    ///
    /// Returns the failure when the real location of `directory` cannot be resolved, as
    /// when it does not exist.
    ///
    /// # Panics
    ///
    /// Panics when `directory` is a relative path.
    pub fn confined(directory: impl Into<PathBuf>) -> Result<Self, FileFailure> {
        let given = directory.into();
        assert!(
            given.is_absolute(),
            "a root is an absolute path, so no path resolves against the working directory"
        );
        match fs::canonicalize(&given) {
            Ok(directory) => Ok(Self {
                directory,
                confinement: Confinement::Confined,
            }),
            Err(error) => Err(FileFailure {
                path: given,
                action: Action::Read,
                error,
            }),
        }
    }

    pub(crate) fn join(&self, path: &str) -> PathBuf {
        self.directory.join(path)
    }

    pub(crate) fn admits(&self, location: &Path) -> bool {
        match self.confinement {
            Confinement::Unconfined => true,
            Confinement::Confined => location.starts_with(&self.directory),
        }
    }
}

#[derive(Debug)]
pub struct Unresolved {
    pub reached: PathBuf,
    pub error: io::Error,
}

pub fn resolve(given: &Path) -> Result<PathBuf, Unresolved> {
    assert!(given.is_absolute(), "a path is resolved from a root");
    let error = match fs::canonicalize(given) {
        Ok(location) => return Ok(location),
        Err(error) => error,
    };
    let walked = resolve_missing(given);
    if error.kind() != io::ErrorKind::NotFound {
        return Err(unresolved(walked, error));
    }
    if names_directory(given) {
        return Err(unresolved(walked, io::ErrorKind::NotADirectory.into()));
    }
    walked
}

fn unresolved(walked: Result<PathBuf, Unresolved>, error: io::Error) -> Unresolved {
    let reached = match walked {
        Ok(location) => location,
        Err(partial) => partial.reached,
    };
    Unresolved { reached, error }
}

fn resolve_missing(given: &Path) -> Result<PathBuf, Unresolved> {
    let mut location = PathBuf::new();
    for component in given.components() {
        if component == Component::ParentDir {
            location.pop();
            continue;
        }
        let next = location.join(component);
        match fs::canonicalize(&next) {
            Ok(existing) => location = existing,
            Err(error) if error.kind() == io::ErrorKind::NotFound => location = next,
            Err(error) => {
                return Err(Unresolved {
                    reached: location,
                    error,
                });
            }
        }
    }
    assert!(location.is_absolute(), "a resolved location is absolute");
    Ok(location)
}

pub fn leads_to(given: &Path, location: &Path) -> io::Result<bool> {
    match resolve(given) {
        Ok(resolved) if resolved == location => Ok(!is_symbolic_link(location)?),
        Ok(_) => Ok(false),
        Err(unresolved) if unresolved.error.kind() == io::ErrorKind::NotADirectory => Ok(false),
        Err(unresolved) => Err(unresolved.error),
    }
}

pub fn is_symbolic_link(location: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(location) {
        Ok(metadata) => Ok(metadata.is_symlink()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

pub fn require_unmoved(location: &Path) -> io::Result<()> {
    if leads_to(location, location)? {
        Ok(())
    } else {
        Err(io::Error::other("the path leads to another place now"))
    }
}

fn names_directory(path: &Path) -> bool {
    let bytes = path.as_os_str().as_encoded_bytes();
    bytes.ends_with(b"/") || bytes.ends_with(b"/.")
}
