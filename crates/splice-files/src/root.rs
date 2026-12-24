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

pub fn resolve(given: &Path) -> io::Result<PathBuf> {
    assert!(given.is_absolute(), "a path is resolved from a root");
    match fs::canonicalize(given) {
        Ok(location) => Ok(location),
        Err(error) if error.kind() == io::ErrorKind::NotFound => resolve_missing(given),
        Err(error) => Err(error),
    }
}

fn resolve_missing(given: &Path) -> io::Result<PathBuf> {
    if names_directory(given) {
        return Err(io::Error::from(io::ErrorKind::NotADirectory));
    }
    let mut location = PathBuf::new();
    for component in given.components() {
        if component == Component::ParentDir {
            location.pop();
            continue;
        }
        location.push(component);
        match fs::canonicalize(&location) {
            Ok(existing) => location = existing,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    assert!(location.is_absolute(), "a resolved location is absolute");
    Ok(location)
}

fn names_directory(path: &Path) -> bool {
    let bytes = path.as_os_str().as_encoded_bytes();
    bytes.ends_with(b"/") || bytes.ends_with(b"/.")
}
