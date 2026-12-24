mod contents;
mod error_text;
mod failure;
mod read;
mod restore;
mod root;
mod stage;
mod stale;
mod write;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

pub use failure::{
    Action, FileFailure, NotWritten, ReadBackFault, ReadFailure, Reason, Refusal, RestoreFailure,
    StaleFile, StaleReason, WriteFailure,
};
pub use read::{FILE_BYTES_MAX, SNAPSHOT_BYTES_MAX};
pub use root::Root;

#[derive(Debug)]
pub struct Snapshot {
    targets: Vec<Target>,
}

#[derive(Debug)]
pub struct Written {
    targets: Vec<Target>,
    directories: Vec<PathBuf>,
}

impl Written {
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.targets.iter().map(|target| target.path.as_str())
    }
}

#[derive(Debug)]
struct Target {
    path: String,
    given: PathBuf,
    location: PathBuf,
    original: Option<Original>,
}

#[derive(Debug)]
struct Original {
    text: String,
    permissions: fs::Permissions,
}

fn locations_of(targets: &[Target]) -> BTreeSet<&Path> {
    targets
        .iter()
        .map(|target| target.location.as_path())
        .collect()
}
