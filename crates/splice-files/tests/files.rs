use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

use splice_files::{
    Action, FILE_BYTES_MAX, ReadFailure, Reason, Refusal, Root, SNAPSHOT_BYTES_MAX, StaleFile,
    StaleReason, WriteFailure,
};
use support::Scratch;

#[cfg(test)]
mod support {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use splice_files::{ReadFailure, Refusal, Root, Snapshot, StaleFile, WriteFailure};

    static NEXT_DIRECTORY: AtomicUsize = AtomicUsize::new(0);

    pub struct Scratch {
        pub root: PathBuf,
    }

    impl Scratch {
        pub fn new() -> Self {
            let index = NEXT_DIRECTORY.fetch_add(1, Ordering::SeqCst);
            let name = format!("splice-files-{}-{index}", std::process::id());
            let root = std::env::temp_dir().join(name);
            fs::create_dir_all(&root).unwrap();
            Self { root }
        }

        pub fn path(&self, name: &str) -> String {
            let path = self.root.join(name);
            path.to_str().unwrap().to_owned()
        }

        pub fn write(&self, name: &str, text: &str) -> String {
            let path = self.path(name);
            fs::write(&path, text).unwrap();
            path
        }

        pub fn directory(&self, name: &str) -> String {
            let path = self.path(name);
            fs::create_dir(&path).unwrap();
            path
        }

        pub fn link(&self, target: &str, name: &str) -> String {
            let path = self.path(name);
            symlink(self.path(target), &path).unwrap();
            path
        }

        pub fn mode(&self, name: &str, mode: u32) {
            let permissions = fs::Permissions::from_mode(mode);
            fs::set_permissions(self.path(name), permissions).unwrap();
        }

        pub fn sized(&self, name: &str, bytes: u64) {
            let file = fs::File::create(self.path(name)).unwrap();
            file.set_len(bytes).unwrap();
        }

        pub fn confined(&self, directory: &str) -> Root {
            Root::confined(self.path(directory)).unwrap()
        }

        pub fn read(&self, paths: &[&str]) -> Result<Snapshot, ReadFailure> {
            Root::unconfined(&self.root).read(paths.iter().copied())
        }

        pub fn names(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(&self.root)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            if let Err(error) = fs::remove_dir_all(&self.root) {
                eprintln!("could not remove {}: {error}", self.root.display());
            }
        }
    }

    pub fn refusals(read: Result<Snapshot, ReadFailure>) -> Vec<Refusal> {
        match read {
            Err(ReadFailure::Refused(refusals)) => refusals,
            other => panic!("the files are refused, not {other:?}"),
        }
    }

    pub fn stale(failure: WriteFailure) -> Vec<StaleFile> {
        match failure {
            WriteFailure::Stale {
                files,
                temporaries,
                directories,
            } => {
                assert!(temporaries.is_empty(), "{temporaries:?} remain");
                assert!(directories.is_empty(), "{directories:?} remain");
                files
            }
            other => panic!("the files changed since they were read, not {other:?}"),
        }
    }
}

mod given_files_that_cannot_be_edited {
    use super::*;

    #[test]
    fn when_read_as_a_new_file_spelled_as_a_directory_then_the_failure_names_its_path() {
        let scratch = Scratch::new();

        for path in ["new/", "new/."] {
            let failure = scratch.read(&[path]).unwrap_err();

            let ReadFailure::Unreadable(failure) = failure else {
                panic!("a path naming a directory names no new file: {failure:?}");
            };
            assert_eq!(failure.path.to_str(), Some(path));
            assert_eq!(failure.error.kind(), ErrorKind::NotADirectory);
        }
    }

    #[test]
    fn when_read_holding_bytes_that_are_not_utf_8_then_the_file_is_refused() {
        let scratch = Scratch::new();
        let path = scratch.path("a.bin");
        fs::write(&path, [0xff]).unwrap();

        assert_eq!(
            support::refusals(scratch.read(&[&path])),
            [Refusal {
                path,
                reason: Reason::NotText
            }]
        );
    }

    #[test]
    fn when_read_past_the_size_limit_then_the_file_is_refused_with_its_size() {
        let scratch = Scratch::new();
        let path = scratch.path("large.txt");
        let bytes = FILE_BYTES_MAX + 1;
        fs::File::create(&path).unwrap().set_len(bytes).unwrap();

        assert_eq!(
            support::refusals(scratch.read(&[&path])),
            [Refusal {
                path,
                reason: Reason::TooLarge { bytes }
            }]
        );
    }

    #[test]
    fn when_read_through_a_second_path_to_one_file_then_the_second_is_refused() {
        let scratch = Scratch::new();
        let path = scratch.write("a.txt", "x\n");
        let link = scratch.path("link.txt");
        std::os::unix::fs::symlink(&path, &link).unwrap();

        assert_eq!(
            support::refusals(scratch.read(&[&path, &link])),
            [Refusal {
                path: link,
                reason: Reason::SameFileAs { path }
            }]
        );
    }

    #[test]
    fn when_read_with_one_new_file_inside_another_then_the_second_is_refused_in_either_order() {
        let scratch = Scratch::new();
        let outer = scratch.path("made");
        let inner = scratch.path("made/new.txt");

        for (first, second) in [(&outer, &inner), (&inner, &outer)] {
            assert_eq!(
                support::refusals(scratch.read(&[first, second])),
                [Refusal {
                    path: second.clone(),
                    reason: Reason::NestedWith {
                        path: first.clone()
                    }
                }]
            );
        }
    }

    #[test]
    fn when_read_together_then_every_refusal_is_returned_in_order() {
        let scratch = Scratch::new();
        let first = scratch.path("first.bin");
        let sound = scratch.write("sound.txt", "x\n");
        let last = scratch.path("last.bin");
        fs::write(&first, [0xff]).unwrap();
        fs::write(&last, [0xfe]).unwrap();

        let refused: Vec<String> = support::refusals(scratch.read(&[&first, &sound, &last]))
            .into_iter()
            .map(|refusal| refusal.path)
            .collect();

        assert_eq!(refused, [first, last]);
    }

    #[test]
    fn when_read_and_not_a_regular_file_then_each_is_refused_unopened() {
        let scratch = Scratch::new();
        scratch.directory("directory");
        let made = Command::new("mkfifo").arg(scratch.path("pipe")).status();
        assert!(made.unwrap().success());
        scratch.mode("pipe", 0o000);
        let paths = ["directory", "pipe", "/dev/null"];

        let refused = support::refusals(scratch.read(&paths));

        let expected = paths.map(|path| Refusal {
            path: path.to_owned(),
            reason: Reason::NotRegular,
        });
        assert_eq!(refused, expected);
    }

    #[test]
    fn when_read_past_what_one_snapshot_holds_then_the_file_that_crosses_it_is_refused() {
        let scratch = Scratch::new();
        assert_eq!(FILE_BYTES_MAX * 4, SNAPSHOT_BYTES_MAX);
        for name in ["a", "b", "c", "d"] {
            scratch.sized(name, FILE_BYTES_MAX);
        }
        scratch.sized("crossing", 1);

        let refused = support::refusals(scratch.read(&["a", "b", "c", "d", "crossing"]));

        assert_eq!(
            refused,
            [Refusal {
                path: "crossing".to_owned(),
                reason: Reason::PastSnapshotLimit { bytes: 1 }
            }]
        );
    }

    #[test]
    fn when_read_through_a_dangling_link_then_it_is_refused() {
        let scratch = Scratch::new();
        scratch.link("missing/target.txt", "link.txt");

        assert_eq!(
            support::refusals(scratch.read(&["link.txt"])),
            [Refusal {
                path: "link.txt".to_owned(),
                reason: Reason::DanglingLink
            }]
        );
    }
}

mod given_an_existing_file {
    use super::*;

    #[test]
    fn when_read_then_its_text_stands_beside_its_path() {
        let scratch = Scratch::new();
        let path = scratch.write("a.txt", "x\n");

        let snapshot = scratch.read(&[&path]).unwrap();

        assert_eq!(
            snapshot.texts(),
            BTreeMap::from([(path.as_str(), Some("x\n"))])
        );
    }

    #[test]
    fn when_written_and_restored_then_its_text_changes_and_returns_and_its_mode_is_kept() {
        const MODE: u32 = 0o754;
        let scratch = Scratch::new();
        let path = scratch.write("run.sh", "x\n");
        fs::set_permissions(&path, fs::Permissions::from_mode(MODE)).unwrap();
        let mode = || fs::metadata(&path).unwrap().permissions().mode() & 0o777;

        let snapshot = scratch.read(&[&path]).unwrap();
        let written = snapshot
            .write(&BTreeMap::from([(path.as_str(), "y\n")]))
            .unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "y\n");
        assert_eq!(mode(), MODE);

        written.restore().unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "x\n");
        assert_eq!(mode(), MODE);
        assert_eq!(scratch.names(), ["run.sh"]);
    }

    #[test]
    fn when_written_through_a_symbolic_link_then_the_target_changes_and_the_link_stays() {
        let scratch = Scratch::new();
        let target = scratch.write("target.txt", "x\n");
        let link = scratch.path("link.txt");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let snapshot = scratch.read(&[&link]).unwrap();
        snapshot
            .write(&BTreeMap::from([(link.as_str(), "y\n")]))
            .unwrap();

        assert_eq!(fs::read_to_string(&target).unwrap(), "y\n");
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    }

    #[test]
    #[should_panic]
    fn when_written_with_no_text_for_it_then_it_panics() {
        let scratch = Scratch::new();
        let path = scratch.write("a.txt", "x\n");
        let snapshot = scratch.read(&[&path]).unwrap();

        let _ = snapshot.write(&BTreeMap::new());
    }

    #[test]
    #[should_panic]
    fn when_written_with_a_text_for_a_path_never_read_then_it_panics() {
        let scratch = Scratch::new();
        let path = scratch.write("a.txt", "x\n");
        let snapshot = scratch.read(&[&path]).unwrap();

        let _ = snapshot.write(&BTreeMap::from([(path.as_str(), "y\n"), ("other", "z\n")]));
    }
}

mod given_a_file_that_does_not_exist {
    use super::*;

    #[test]
    fn when_read_then_no_text_stands_beside_its_path() {
        let scratch = Scratch::new();
        let path = scratch.path("new.txt");

        let snapshot = scratch.read(&[&path]).unwrap();

        assert_eq!(snapshot.texts(), BTreeMap::from([(path.as_str(), None)]));
    }

    #[test]
    fn when_written_and_restored_then_it_and_its_directories_are_made_and_removed() {
        let scratch = Scratch::new();
        let path = scratch.path("made/deeper/new.txt");

        let snapshot = scratch.read(&[&path]).unwrap();
        let written = snapshot
            .write(&BTreeMap::from([(path.as_str(), "a\n")]))
            .unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "a\n");

        written.restore().unwrap();

        assert_eq!(scratch.names(), Vec::<String>::new());
    }

    #[test]
    fn when_written_and_removed_by_another_process_then_restoring_succeeds() {
        let scratch = Scratch::new();
        let path = scratch.path("new.txt");
        let snapshot = scratch.read(&[&path]).unwrap();
        let written = snapshot
            .write(&BTreeMap::from([(path.as_str(), "a\n")]))
            .unwrap();
        fs::remove_file(&path).unwrap();

        written.restore().unwrap();

        assert_eq!(scratch.names(), Vec::<String>::new());
    }

    #[test]
    fn when_another_process_makes_its_directory_first_then_restoring_leaves_that_directory() {
        let scratch = Scratch::new();
        let snapshot = scratch.read(&["theirs/ours/new.txt"]).unwrap();
        scratch.directory("theirs");
        let written = snapshot
            .write(&BTreeMap::from([("theirs/ours/new.txt", "a\n")]))
            .unwrap();

        written.restore().unwrap();

        assert_eq!(scratch.names(), ["theirs"]);
        assert!(!fs::exists(scratch.path("theirs/ours")).unwrap());
    }
}

mod given_a_path_relative_to_a_root {
    use super::*;

    #[test]
    fn when_read_and_written_then_the_file_under_that_directory_changes_and_keeps_its_given_path() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");

        let snapshot = scratch.read(&["a.txt"]).unwrap();
        assert_eq!(snapshot.texts(), BTreeMap::from([("a.txt", Some("x\n"))]));
        snapshot.write(&BTreeMap::from([("a.txt", "y\n")])).unwrap();

        assert_eq!(fs::read_to_string(scratch.path("a.txt")).unwrap(), "y\n");
    }

    #[test]
    fn when_read_and_it_cannot_be_then_the_failure_names_the_path_as_given() {
        let scratch = Scratch::new();
        scratch.write("locked.txt", "x\n");
        scratch.mode("locked.txt", 0o000);

        let failure = scratch.read(&["locked.txt"]).unwrap_err();

        let ReadFailure::Unreadable(failure) = failure else {
            panic!("a file its owner may not read is unreadable: {failure:?}");
        };
        assert_eq!(failure.path.to_str(), Some("locked.txt"));
        assert_eq!(failure.action, Action::Read);
    }

    #[test]
    #[should_panic]
    fn when_the_root_is_itself_relative_then_it_panics() {
        let _ = Root::unconfined("directory");
    }
}

mod given_a_file_whose_temporary_name_is_another_file_of_the_batch {
    use super::*;

    #[test]
    fn when_written_and_restored_then_both_are_written_and_the_original_returns() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");
        let snapshot = scratch.read(&[".a.txt.splice", "a.txt"]).unwrap();

        let texts = BTreeMap::from([(".a.txt.splice", "note\n"), ("a.txt", "y\n")]);
        let written = snapshot.write(&texts).unwrap();

        let text = |name: &str| fs::read_to_string(scratch.path(name)).unwrap();
        assert_eq!(text(".a.txt.splice"), "note\n");
        assert_eq!(text("a.txt"), "y\n");
        assert_eq!(scratch.names(), [".a.txt.splice", "a.txt"]);

        written.restore().unwrap();

        assert_eq!(text("a.txt"), "x\n");
        assert_eq!(scratch.names(), ["a.txt"]);
    }
}

mod given_two_spellings_of_one_new_file {
    use super::*;

    #[test]
    fn when_read_then_the_second_is_refused_as_the_same_file() {
        const SPELLINGS: [(&str, &str); 4] = [
            ("new.txt", "./new.txt"),
            ("directory/new.txt", "link/new.txt"),
            ("new.txt", "made/../new.txt"),
            ("directory/deeper/new.txt", "made/../link/deeper/new.txt"),
        ];
        let scratch = Scratch::new();
        scratch.directory("directory");
        scratch.link("directory", "link");

        for (first, second) in SPELLINGS {
            let refused = support::refusals(scratch.read(&[first, second]));

            assert_eq!(
                refused,
                [Refusal {
                    path: second.to_owned(),
                    reason: Reason::SameFileAs {
                        path: first.to_owned()
                    }
                }]
            );
        }
    }
}

mod given_a_path_climbing_out_of_a_directory_that_does_not_exist {
    use super::*;

    #[test]
    fn when_written_then_the_file_is_made_and_that_directory_is_not() {
        let scratch = Scratch::new();
        let snapshot = scratch.read(&["made/../new.txt"]).unwrap();

        snapshot
            .write(&BTreeMap::from([("made/../new.txt", "a\n")]))
            .unwrap();

        assert_eq!(scratch.names(), ["new.txt"]);
    }

    #[test]
    fn when_read_to_a_file_that_exists_then_its_text_is_read() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");

        let snapshot = scratch.read(&["made/../a.txt"]).unwrap();

        assert_eq!(
            snapshot.texts(),
            BTreeMap::from([("made/../a.txt", Some("x\n"))])
        );
    }
}

mod given_a_confined_root {
    use super::*;

    fn scratch_with_a_directory_inside_and_outside() -> Scratch {
        let scratch = Scratch::new();
        scratch.directory("work");
        scratch.directory("work/sub");
        scratch.write("work/a.txt", "x\n");
        scratch.directory("work-other");
        scratch.write("work-other/a.txt", "x\n");
        scratch.link("work-other/a.txt", "work/link.txt");
        scratch.link("work-other", "work/link");
        scratch.link("work/a.txt", "work/link-inside.txt");
        scratch.link("work", "work-link");
        scratch
    }

    #[test]
    fn when_read_through_each_way_out_then_every_path_is_refused() {
        let scratch = scratch_with_a_directory_inside_and_outside();
        let absolute = scratch.path("work-other/a.txt");
        let absolute_new = scratch.path("work-other/new.txt");
        let ways_out = [
            absolute.as_str(),
            "../work-other/a.txt",
            "sub/../../work-other/a.txt",
            "link.txt",
            "link/a.txt",
            "..",
            absolute_new.as_str(),
            "../work-other/new.txt",
            "../new.txt",
            "link/new.txt",
            "link/made/new.txt",
            "made/../../work-other/new.txt",
            "made/../link/new.txt",
            "made/../link.txt",
        ];

        let refused = support::refusals(scratch.confined("work").read(ways_out));

        let expected = ways_out.map(|path| Refusal {
            path: path.to_owned(),
            reason: Reason::OutsideRoot,
        });
        assert_eq!(refused, expected);
    }

    #[test]
    fn when_read_through_each_path_whose_file_lies_inside_then_it_is_read() {
        let scratch = scratch_with_a_directory_inside_and_outside();
        let absolute = scratch.path("work/a.txt");
        let absolute_through_link = scratch.path("work-link/a.txt");
        let absolute_new = scratch.path("work/new.txt");
        let allowed = [
            ("a.txt", Some("x\n")),
            (absolute.as_str(), Some("x\n")),
            (absolute_through_link.as_str(), Some("x\n")),
            ("sub/../a.txt", Some("x\n")),
            ("../work/a.txt", Some("x\n")),
            ("link/../work/a.txt", Some("x\n")),
            ("link-inside.txt", Some("x\n")),
            ("new.txt", None),
            (absolute_new.as_str(), None),
            ("sub/../new.txt", None),
            ("../work/new.txt", None),
            ("made/new.txt", None),
            ("made/../new.txt", None),
        ];

        for directory in ["work", "work-link"] {
            let root = scratch.confined(directory);
            for (path, text) in allowed {
                let snapshot = root.read([path]).unwrap();

                assert_eq!(snapshot.texts(), BTreeMap::from([(path, text)]));
            }
        }
    }

    #[test]
    fn when_a_directory_on_the_path_becomes_a_link_out_after_the_read_then_the_write_is_refused() {
        let scratch = scratch_with_a_directory_inside_and_outside();
        let snapshot = scratch
            .confined("work")
            .read(["a.txt", "sub/new.txt"])
            .unwrap();
        fs::remove_dir(scratch.path("work/sub")).unwrap();
        scratch.link("work-other", "work/sub");

        let texts = BTreeMap::from([("a.txt", "y\n"), ("sub/new.txt", "z\n")]);
        let stale = support::stale(snapshot.write(&texts).unwrap_err());

        assert_eq!(
            stale,
            [StaleFile {
                path: "sub/new.txt".to_owned(),
                reason: StaleReason::LocationMoved
            }]
        );
        assert_eq!(
            fs::read_to_string(scratch.path("work/a.txt")).unwrap(),
            "x\n"
        );
        assert!(!fs::exists(scratch.path("work-other/new.txt")).unwrap());
    }

    #[test]
    fn when_a_path_outside_cannot_be_resolved_then_it_is_refused_as_outside() {
        let scratch = scratch_with_a_directory_inside_and_outside();
        scratch.directory("closed");
        scratch.mode("closed", 0o000);
        let paths = [
            "../work-other/a.txt/below",
            "../work-other/missing/",
            "../closed/a.txt",
            "link/a.txt/below",
        ];

        let read = scratch.confined("work").read(paths);
        scratch.mode("closed", 0o755);

        let expected = paths.map(|path| Refusal {
            path: path.to_owned(),
            reason: Reason::OutsideRoot,
        });
        assert_eq!(support::refusals(read), expected);
    }

    #[test]
    fn when_a_path_inside_cannot_be_resolved_then_the_failure_names_it() {
        let scratch = scratch_with_a_directory_inside_and_outside();

        for path in ["a.txt/below", "missing/", "a\0b"] {
            let failure = scratch.confined("work").read([path]).unwrap_err();

            let ReadFailure::Unreadable(failure) = failure else {
                panic!("the path lies inside and names no file: {failure:?}");
            };
            assert_eq!(failure.path.to_str(), Some(path));
        }
    }

    #[test]
    fn when_a_directory_becomes_a_link_out_after_the_write_then_restoring_leaves_the_outside_alone()
    {
        const MOVED: &str = "the path leads to another place now";
        let scratch = scratch_with_a_directory_inside_and_outside();
        scratch.write("work/sub/a.txt", "x\n");
        scratch.directory("work-other/made");
        scratch.write("work-other/new.txt", "outside\n");
        let paths = ["a.txt", "sub/a.txt", "sub/new.txt", "sub/made/new.txt"];
        let snapshot = scratch.confined("work").read(paths).unwrap();
        let texts = BTreeMap::from(paths.map(|path| (path, "y\n")));
        let written = snapshot.write(&texts).unwrap();
        fs::rename(scratch.path("work/sub"), scratch.path("work/moved")).unwrap();
        scratch.link("work-other", "work/sub");

        let failure = written.restore().unwrap_err();

        let text = |name: &str| fs::read_to_string(scratch.path(name)).unwrap();
        assert_eq!(text("work-other/a.txt"), "x\n");
        assert_eq!(text("work-other/new.txt"), "outside\n");
        assert!(fs::exists(scratch.path("work-other/made")).unwrap());
        assert_eq!(text("work/a.txt"), "x\n");
        let named: Vec<&str> = failure
            .files
            .iter()
            .map(|file| file.path.to_str().unwrap())
            .collect();
        assert_eq!(named, ["sub/a.txt", "sub/new.txt", "sub/made/new.txt"]);
        assert_eq!(failure.directories.len(), 1);
        for fault in failure.files.iter().chain(&failure.directories) {
            assert!(fault.to_string().ends_with(MOVED), "{fault}");
        }
    }

    #[test]
    fn when_written_through_a_link_to_a_missing_file_outside_then_nothing_is_made_outside() {
        let scratch = scratch_with_a_directory_inside_and_outside();
        scratch.link("work-other/missing.txt", "work/dangling.txt");

        let read = scratch.confined("work").read(["dangling.txt"]);
        if let Ok(snapshot) = read {
            let _ = snapshot.write(&BTreeMap::from([("dangling.txt", "a\n")]));
        }

        assert!(!fs::exists(scratch.path("work-other/missing.txt")).unwrap());
    }

    #[test]
    fn when_made_over_a_directory_that_does_not_exist_then_the_failure_names_it() {
        let scratch = Scratch::new();
        let missing = scratch.path("missing");

        let failure = Root::confined(&missing).unwrap_err();

        assert_eq!(failure.path.to_str(), Some(missing.as_str()));
        assert_eq!(failure.action, Action::Read);
    }

    #[test]
    #[should_panic]
    fn when_made_over_a_relative_directory_then_it_panics() {
        let _ = Root::confined(".");
    }
}

mod given_files_changed_by_another_process_after_they_were_read {
    use super::*;

    #[test]
    fn when_written_then_every_changed_file_is_named_and_nothing_is_written() {
        let scratch = Scratch::new();
        for name in [
            "sound.txt",
            "edited.txt",
            "grown.txt",
            "removed.txt",
            "directory.txt",
            "linked.txt",
            "binary.txt",
        ] {
            scratch.write(name, "x\n");
        }
        let paths = [
            "sound.txt",
            "made/new.txt",
            "edited.txt",
            "grown.txt",
            "removed.txt",
            "directory.txt",
            "linked.txt",
            "binary.txt",
            "appeared.txt",
        ];
        let snapshot = scratch.read(&paths).unwrap();

        scratch.write("edited.txt", "z\n");
        scratch.write("grown.txt", "x\nz\n");
        fs::remove_file(scratch.path("removed.txt")).unwrap();
        fs::remove_file(scratch.path("directory.txt")).unwrap();
        scratch.directory("directory.txt");
        fs::remove_file(scratch.path("linked.txt")).unwrap();
        scratch.link("sound.txt", "linked.txt");
        fs::write(scratch.path("binary.txt"), [0xff]).unwrap();
        scratch.write("appeared.txt", "z\n");
        let names = scratch.names();

        let texts = paths.map(|path| (path, "y\n"));
        let failure = snapshot.write(&BTreeMap::from(texts)).unwrap_err();

        let expected = [
            ("edited.txt", StaleReason::TextChanged),
            ("grown.txt", StaleReason::TextChanged),
            ("removed.txt", StaleReason::TextChanged),
            ("directory.txt", StaleReason::TextChanged),
            ("linked.txt", StaleReason::LocationMoved),
            ("binary.txt", StaleReason::TextChanged),
            ("appeared.txt", StaleReason::TextChanged),
        ]
        .map(|(path, reason)| StaleFile {
            path: path.to_owned(),
            reason,
        });
        assert_eq!(support::stale(failure), expected);
        assert_eq!(scratch.names(), names);
        assert_eq!(
            fs::read_to_string(scratch.path("sound.txt")).unwrap(),
            "x\n"
        );
        assert_eq!(
            fs::read_to_string(scratch.path("edited.txt")).unwrap(),
            "z\n"
        );
    }

    #[test]
    fn when_a_directory_on_the_path_became_a_file_then_the_location_moved() {
        let scratch = Scratch::new();
        scratch.directory("directory");
        let snapshot = scratch.read(&["directory/new.txt"]).unwrap();
        fs::remove_dir(scratch.path("directory")).unwrap();
        scratch.write("directory", "z\n");

        let failure = snapshot
            .write(&BTreeMap::from([("directory/new.txt", "a\n")]))
            .unwrap_err();

        assert_eq!(
            support::stale(failure),
            [StaleFile {
                path: "directory/new.txt".to_owned(),
                reason: StaleReason::LocationMoved
            }]
        );
    }

    #[test]
    fn when_only_its_mode_changed_then_the_permissions_changed_and_the_mode_stays() {
        const MODES: [u32; 3] = [0o600, 0o000, 0o755];
        for mode in MODES {
            let scratch = Scratch::new();
            scratch.write("a.txt", "x\n");
            scratch.mode("a.txt", 0o644);
            let snapshot = scratch.read(&["a.txt"]).unwrap();
            scratch.mode("a.txt", mode);

            let failure = snapshot
                .write(&BTreeMap::from([("a.txt", "y\n")]))
                .unwrap_err();

            assert_eq!(
                support::stale(failure),
                [StaleFile {
                    path: "a.txt".to_owned(),
                    reason: StaleReason::PermissionsChanged
                }]
            );
            let metadata = fs::metadata(scratch.path("a.txt")).unwrap();
            assert_eq!(metadata.permissions().mode() & 0o777, mode);
        }
    }

    #[test]
    fn when_a_file_can_no_longer_be_read_then_the_failure_names_it_and_nothing_is_written() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");
        scratch.directory("closed");
        scratch.write("closed/b.txt", "x\n");
        let snapshot = scratch.read(&["a.txt", "closed/b.txt"]).unwrap();
        scratch.mode("closed", 0o000);

        let texts = BTreeMap::from([("a.txt", "y\n"), ("closed/b.txt", "y\n")]);
        let written = snapshot.write(&texts);
        scratch.mode("closed", 0o755);

        let Err(WriteFailure::NotWritten(undone)) = written else {
            panic!("a file that cannot be compared is not written: {written:?}");
        };
        assert_eq!(undone.failed.path.to_str(), Some("closed/b.txt"));
        assert_eq!(undone.failed.action, Action::Read);
        assert_eq!(fs::read_to_string(scratch.path("a.txt")).unwrap(), "x\n");
    }

    #[test]
    fn when_a_dangling_link_took_the_place_of_a_new_file_then_the_location_moved() {
        let scratch = Scratch::new();
        let snapshot = scratch.read(&["new.txt"]).unwrap();
        scratch.link("missing.txt", "new.txt");

        let failure = snapshot
            .write(&BTreeMap::from([("new.txt", "a\n")]))
            .unwrap_err();

        assert_eq!(
            support::stale(failure),
            [StaleFile {
                path: "new.txt".to_owned(),
                reason: StaleReason::LocationMoved
            }]
        );
    }

    #[test]
    fn when_rewritten_with_the_same_text_then_the_write_lands() {
        let scratch = Scratch::new();
        let path = scratch.write("a.txt", "x\n");
        let snapshot = scratch.read(&["a.txt"]).unwrap();
        fs::remove_file(&path).unwrap();
        scratch.write("a.txt", "x\n");

        snapshot.write(&BTreeMap::from([("a.txt", "y\n")])).unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "y\n");
    }

    #[test]
    fn when_changed_after_the_write_then_restoring_puts_the_original_back() {
        let scratch = Scratch::new();
        let path = scratch.write("a.txt", "x\n");
        let snapshot = scratch.read(&["a.txt"]).unwrap();
        let written = snapshot.write(&BTreeMap::from([("a.txt", "y\n")])).unwrap();
        scratch.write("a.txt", "z\n");

        written.restore().unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "x\n");
    }
}
