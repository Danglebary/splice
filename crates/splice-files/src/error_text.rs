use std::error::Error;
use std::fmt::{self, Display, Formatter};

use crate::{
    Action, FileFailure, NotWritten, ReadBackFault, ReadFailure, Reason, Refusal, RestoreFailure,
    SNAPSHOT_BYTES_MAX, StaleFile, StaleReason, WriteFailure,
};

impl Error for ReadFailure {}

impl Display for ReadFailure {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(refusals) => write_lines(formatter, refusals),
            Self::Unreadable(failure) => write!(formatter, "{failure}"),
        }
    }
}

impl Error for Refusal {}

impl Display for Refusal {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: ", self.path)?;
        match &self.reason {
            Reason::NotText => write!(formatter, "the file is not UTF-8 text"),
            Reason::NotRegular => write!(formatter, "the path names something other than a file"),
            Reason::DanglingLink => write!(
                formatter,
                "the path is a symbolic link to a file that does not exist"
            ),
            Reason::TooLarge { bytes } => write!(
                formatter,
                "the file holds {bytes} bytes, past the limit splice reads"
            ),
            Reason::PastSnapshotLimit { bytes } => write!(
                formatter,
                "the file holds {bytes} bytes, which takes the files read together past the {SNAPSHOT_BYTES_MAX} bytes splice holds"
            ),
            Reason::SameFileAs { path } => {
                write!(formatter, "this path names the same file as `{path}`")
            }
            Reason::NestedWith { path } => write!(
                formatter,
                "this path and `{path}` cannot both be files, since one lies inside the other"
            ),
            Reason::OutsideRoot => write!(
                formatter,
                "the file lies outside the directory edits are confined to"
            ),
        }
    }
}

impl Error for WriteFailure {}

impl Display for WriteFailure {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stale {
                files,
                temporaries,
                directories,
            } => {
                write_lines(formatter, files)?;
                for failure in temporaries.iter().chain(directories) {
                    write!(formatter, "\n{failure}")?;
                }
                Ok(())
            }
            Self::NotWritten(undone) => write!(formatter, "{undone}"),
            Self::NotVerified { written, fault } => {
                write!(formatter, "{fault}")?;
                for path in written.paths() {
                    write!(formatter, "\n{path}: the file stays as written")?;
                }
                Ok(())
            }
        }
    }
}

impl Error for StaleFile {}

impl Display for StaleFile {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: ", self.path)?;
        match self.reason {
            StaleReason::TextChanged => write!(formatter, "the file changed after it was read"),
            StaleReason::PermissionsChanged => write!(
                formatter,
                "the file's permissions changed after it was read"
            ),
            StaleReason::LocationMoved => write!(
                formatter,
                "the path leads to another place than when it was read"
            ),
        }
    }
}

impl Error for NotWritten {}

impl Display for NotWritten {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let failures = std::iter::once(&self.failed)
            .chain(&self.temporaries)
            .chain(&self.unrestored)
            .chain(&self.directories);
        write_lines(formatter, failures)
    }
}

impl Error for ReadBackFault {}

impl Display for ReadBackFault {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Differs { path } => write!(
                formatter,
                "{path}: the file read back differs from what was written; another process may be writing it"
            ),
            Self::Unreadable(failure) => write!(formatter, "{failure}"),
        }
    }
}

impl Error for RestoreFailure {}

impl Display for RestoreFailure {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let failures = self.files.iter().chain(&self.directories);
        write_lines(formatter, failures)
    }
}

impl Error for FileFailure {}

impl Display for FileFailure {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: ", self.path.display())?;
        match self.action {
            Action::Read => {}
            Action::Write => write!(formatter, "could not write: ")?,
            Action::Restore => write!(
                formatter,
                "could not restore the original, and the edit is still applied: "
            )?,
            Action::RemoveTemporary => {
                write!(formatter, "could not remove this temporary file: ")?;
            }
            Action::RemoveDirectory => {
                write!(formatter, "could not remove this directory splice made: ")?;
            }
        }
        write!(formatter, "{}", self.error)
    }
}

fn write_lines(
    formatter: &mut Formatter<'_>,
    entries: impl IntoIterator<Item = impl Display>,
) -> fmt::Result {
    for (index, entry) in entries.into_iter().enumerate() {
        if index > 0 {
            writeln!(formatter)?;
        }
        write!(formatter, "{entry}")?;
    }
    Ok(())
}
