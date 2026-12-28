use std::io;
use std::num::NonZeroUsize;
use std::path::PathBuf;

use splice::plan::{self, FileRefusal};
use splice::script::Fault;
use splice_files::{Action, StaleReason};

use super::*;

fn failure(path: &str, action: Action) -> FileFailure {
    FileFailure {
        path: PathBuf::from(path),
        action,
        error: io::Error::other("cause"),
    }
}

mod given_a_refused_hunk {
    use super::*;

    #[test]
    fn when_rendered_then_it_names_the_file_under_the_splice_prefix_and_ends_its_line() {
        let refusal = plan::Refusal {
            hunk_line: 7,
            reason: plan::Reason::Missing,
        };
        let error = PlanError {
            refusals: vec![FileRefusal {
                path: "src/lib.rs".to_owned(),
                refusal,
            }],
        };

        let message = plan_error(&error);

        assert!(message.starts_with("splice: src/lib.rs: hunk at script line 7: "));
        assert!(message.ends_with('\n'));
    }
}

mod given_files_refused_at_reading {
    use super::*;

    #[test]
    fn when_rendered_then_each_line_names_its_file_and_the_last_says_nothing_was_written() {
        let refusals = [
            ("a", Reason::NotText),
            ("b", Reason::TooLarge { bytes: 9 }),
            (
                "c",
                Reason::SameFileAs {
                    path: "d".to_owned(),
                },
            ),
            ("e", Reason::NotRegular),
            ("f", Reason::DanglingLink),
            ("g", Reason::PastSnapshotLimit { bytes: 9 }),
        ]
        .map(|(path, reason)| Refusal {
            path: path.to_owned(),
            reason,
        });

        let message = read_failure(&ReadFailure::Refused(refusals.into()));

        assert_eq!(
            message,
            "splice: a: the file is not UTF-8 text\n\
             splice: b: the file holds 9 bytes, past the limit splice reads\n\
             splice: c: this path names the same file as `d`; give each file one section\n\
             splice: e: the path names something other than a file\n\
             splice: f: the path is a symbolic link to a file that does not exist\n\
             splice: g: the file holds 9 bytes, which takes the files read together past the 268435456 bytes splice holds\n\
             splice: nothing written\n"
        );
    }
}

mod given_a_write_that_failed {
    use super::*;

    #[test]
    fn when_rendered_over_files_that_changed_then_each_is_named_with_the_remedy() {
        let files = [
            ("a", StaleReason::TextChanged),
            ("b", StaleReason::LocationMoved),
            ("c", StaleReason::PermissionsChanged),
        ]
        .map(|(path, reason)| StaleFile {
            path: path.to_owned(),
            reason,
        });

        let message = write_failure(&WriteFailure::Stale {
            files: files.into(),
            temporaries: vec![failure(".a.splice", Action::RemoveTemporary)],
            directories: vec![failure("made", Action::RemoveDirectory)],
        });

        assert_eq!(
            message,
            "splice: a: the file changed after it was read; run the script again\n\
             splice: b: the path leads to another place than when it was read; run the script again\n\
             splice: c: the file's permissions changed after it was read; run the script again\n\
             splice: .a.splice: could not remove this temporary file: cause\n\
             splice: nothing written\n\
             splice: made: could not remove this directory splice made: cause\n"
        );
    }

    fn undone(unrestored: Vec<FileFailure>) -> WriteFailure {
        WriteFailure::NotWritten(NotWritten {
            failed: failure("a", Action::Write),
            temporaries: vec![failure(".a.splice", Action::RemoveTemporary)],
            unrestored,
            directories: vec![failure("made", Action::RemoveDirectory)],
        })
    }

    #[test]
    fn when_rendered_with_every_file_put_back_then_it_says_nothing_was_written() {
        let message = write_failure(&undone(Vec::new()));

        assert_eq!(
            message,
            "splice: a: could not write: cause\n\
             splice: .a.splice: could not remove this temporary file: cause\n\
             splice: nothing written\n\
             splice: made: could not remove this directory splice made: cause\n"
        );
    }

    #[test]
    fn when_rendered_with_a_file_left_changed_then_it_names_the_file_in_place_of_that() {
        let message = write_failure(&undone(vec![failure("b", Action::Restore)]));

        assert_eq!(
            message,
            "splice: a: could not write: cause\n\
             splice: .a.splice: could not remove this temporary file: cause\n\
             splice: b: could not restore the original, and the edit is still applied: cause\n\
             splice: made: could not remove this directory splice made: cause\n"
        );
    }
}

mod given_a_script_error {
    use super::*;

    #[test]
    fn when_rendered_then_it_names_the_script_line_under_the_splice_prefix_and_ends_its_line() {
        let error = ScriptError {
            line: 12,
            fault: Fault::UnexpectedLine,
        };

        let message = script_error(&error);

        assert!(message.starts_with("splice: script line 12: "));
        assert!(message.ends_with('\n'));
    }
}

mod given_a_denied_command {
    use super::*;

    #[test]
    fn when_rendered_then_it_carries_a_runnable_splice_example() {
        let message = guard_denial(Offense::SedInPlace);

        assert!(message.contains("splice <<'EOF'"));
        assert!(message.contains("`sed -i`"));
    }
}

mod given_an_argument_to_brief {
    use super::*;

    #[test]
    fn when_rendered_then_it_names_the_argument_to_drop() {
        let message = usage_fault(&UsageFault::BriefArgument("Explore".to_owned()));

        assert_eq!(
            message,
            "splice: `brief` takes no arguments; run `splice brief` without `Explore`; \
             `splice --help` prints the grammar\n"
        );
    }
}

mod given_a_script_that_landed {
    use super::*;

    fn landed_of(hunk_count: usize, file_count: usize) -> Landed {
        Landed {
            hunk_count: NonZeroUsize::new(hunk_count).unwrap(),
            file_count: NonZeroUsize::new(file_count).unwrap(),
        }
    }

    #[test]
    fn when_rendered_then_it_is_one_line_under_the_splice_prefix() {
        let message = landed(&landed_of(3, 2));

        assert!(message.starts_with("splice: "));
        assert_eq!(message.lines().count(), 1);
        assert!(message.ends_with('\n'));
    }

    #[test]
    fn when_rendered_then_it_counts_the_hunks_and_the_files_in_the_right_number() {
        let cases = [
            (1, 1, "1 hunk written", "to 1 file\n"),
            (3, 1, "3 hunks written", "to 1 file\n"),
            (1, 2, "1 hunk written", "to 2 files\n"),
        ];
        for (hunk_count, file_count, hunks, files) in cases {
            let message = landed(&landed_of(hunk_count, file_count));

            assert!(message.contains(hunks), "{message:?} lacks {hunks:?}");
            assert!(message.contains(files), "{message:?} lacks {files:?}");
        }
    }
}
