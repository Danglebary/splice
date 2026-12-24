use std::io;
use std::path::PathBuf;

use crate::Written;

#[derive(Debug)]
pub enum ReadFailure {
    Refused(Vec<Refusal>),
    Unreadable(FileFailure),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Refusal {
    pub path: String,
    pub reason: Reason,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Reason {
    NotText,
    NotRegular,
    DanglingLink,
    TooLarge { bytes: u64 },
    PastSnapshotLimit { bytes: u64 },
    SameFileAs { path: String },
    NestedWith { path: String },
    OutsideRoot,
}

#[derive(Debug)]
pub enum WriteFailure {
    Stale {
        files: Vec<StaleFile>,
        temporaries: Vec<FileFailure>,
        directories: Vec<FileFailure>,
    },
    NotWritten(NotWritten),
    NotVerified {
        written: Written,
        fault: ReadBackFault,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub struct StaleFile {
    pub path: String,
    pub reason: StaleReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaleReason {
    TextChanged,
    PermissionsChanged,
    LocationMoved,
}

#[derive(Debug)]
pub struct NotWritten {
    pub failed: FileFailure,
    pub temporaries: Vec<FileFailure>,
    pub unrestored: Vec<FileFailure>,
    pub directories: Vec<FileFailure>,
}

#[derive(Debug)]
pub enum ReadBackFault {
    Differs { path: String },
    Unreadable(FileFailure),
}

#[derive(Debug)]
pub struct RestoreFailure {
    pub files: Vec<FileFailure>,
    pub directories: Vec<FileFailure>,
}

#[derive(Debug)]
pub struct FileFailure {
    pub path: PathBuf,
    pub action: Action,
    pub error: io::Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Read,
    Write,
    Restore,
    RemoveTemporary,
    RemoveDirectory,
}
