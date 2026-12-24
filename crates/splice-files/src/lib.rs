mod error_text;
mod failure;
mod read;
mod restore;
mod root;
mod stage;
mod stale;
mod write;

use std::fs;
use std::path::PathBuf;

pub use failure::{
    Action, FileFailure, NotWritten, ReadBackFault, ReadFailure, Reason, Refusal, RestoreFailure,
    StaleFile, StaleReason, WriteFailure,
};
pub use read::FILE_BYTES_MAX;
pub use root::Root;

#[derive(Debug)]
pub struct Snapshot {
    targets: Vec<Target>,
}

#[derive(Debug)]
pub struct Written {
    targets: Vec<Target>,
}

#[derive(Debug)]
struct Target {
    path: String,
    given: PathBuf,
    location: PathBuf,
    original: Option<String>,
    permissions: Option<fs::Permissions>,
    directories: Vec<PathBuf>,
}
