use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::Root;

static NEXT_DIRECTORY: AtomicUsize = AtomicUsize::new(0);

struct Scratch {
    root: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        let index = NEXT_DIRECTORY.fetch_add(1, Ordering::SeqCst);
        let name = format!("splice-files-write-{}-{index}", std::process::id());
        let root = std::env::temp_dir().join(name);
        fs::create_dir_all(&root).unwrap();
        Self { root }
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.root.join(name), text).unwrap();
    }

    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.root.join(name)).unwrap()
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn read(&self, paths: &[&str]) -> Snapshot {
        Root::unconfined(&self.root)
            .read(paths.iter().copied())
            .unwrap()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.root) {
            eprintln!("could not remove {}: {error}", self.root.display());
        }
    }
}

mod given_a_second_file_that_became_a_directory {
    use super::*;

    fn replace_both(scratch: &Scratch, first: &str) -> NotWritten {
        let snapshot = scratch.read(&[first, "second.txt"]);
        let texts = BTreeMap::from([(first, "X\n"), ("second.txt", "Y\n")]);
        let changes = pair(&snapshot.targets, &texts);
        let staged = stage_all(&snapshot.targets, &changes).unwrap();
        fs::remove_file(scratch.root.join("second.txt")).unwrap();
        fs::create_dir(scratch.root.join("second.txt")).unwrap();
        rename_all(&snapshot.targets, &changes, &staged).unwrap_err()
    }

    #[test]
    fn when_replaced_after_an_existing_file_then_that_file_holds_its_original_text() {
        let scratch = Scratch::new();
        scratch.write("first.txt", "x\n");
        scratch.write("second.txt", "y\n");

        let undone = replace_both(&scratch, "first.txt");

        assert_eq!(scratch.text("first.txt"), "x\n");
        assert_eq!(scratch.names(), ["first.txt", "second.txt"]);
        assert_eq!(undone.failed.path.to_str(), Some("second.txt"));
        assert_eq!(undone.failed.action, Action::Write);
        assert!(undone.temporaries.is_empty());
        assert!(undone.unrestored.is_empty());
        assert!(undone.directories.is_empty());
    }

    #[test]
    fn when_replaced_after_a_new_file_then_that_file_and_its_directory_are_removed() {
        let scratch = Scratch::new();
        scratch.write("second.txt", "y\n");

        replace_both(&scratch, "made/new.txt");

        assert_eq!(scratch.names(), ["second.txt"]);
    }
}

mod given_a_file_changed_after_every_file_was_staged {
    use super::*;

    struct Outdated {
        files: Vec<String>,
        remaining: Vec<PathBuf>,
    }

    fn replace_after(scratch: &Scratch, change: impl FnOnce()) -> Outdated {
        let snapshot = scratch.read(&["a.txt", "made/new.txt"]);
        let texts = BTreeMap::from([("a.txt", "y\n"), ("made/new.txt", "y\n")]);
        let changes = pair(&snapshot.targets, &texts);
        let staged = stage_all(&snapshot.targets, &changes).unwrap();
        change();
        match replace_all(&snapshot.targets, &changes, &staged) {
            Err(WriteFailure::Stale {
                files,
                temporaries,
                directories,
            }) => Outdated {
                files: files.into_iter().map(|file| file.path).collect(),
                remaining: temporaries
                    .into_iter()
                    .chain(directories)
                    .map(|failure| failure.path)
                    .collect(),
            },
            other => panic!("a file changed since it was read, not {other:?}"),
        }
    }

    #[test]
    fn when_replaced_then_it_is_stale_and_everything_staged_is_removed() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");

        let outdated = replace_after(&scratch, || scratch.write("a.txt", "z\n"));

        assert_eq!(outdated.files, ["a.txt"]);
        assert_eq!(outdated.remaining, Vec::<PathBuf>::new());
        assert_eq!(scratch.text("a.txt"), "z\n");
        assert_eq!(scratch.names(), ["a.txt"]);
    }

    #[test]
    fn when_a_made_directory_became_a_link_then_nothing_is_removed_through_the_link() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");
        let root = fs::canonicalize(&scratch.root).unwrap();
        fs::create_dir(root.join("other")).unwrap();
        scratch.write("other/.new.txt.splice", "theirs\n");

        let outdated = replace_after(&scratch, || {
            fs::rename(root.join("made"), root.join("moved")).unwrap();
            std::os::unix::fs::symlink(root.join("other"), root.join("made")).unwrap();
        });

        assert_eq!(outdated.files, ["made/new.txt"]);
        assert_eq!(
            outdated.remaining,
            [root.join("made/.new.txt.splice"), root.join("made")]
        );
        assert_eq!(scratch.text("other/.new.txt.splice"), "theirs\n");
        assert_eq!(scratch.text("a.txt"), "x\n");
    }
}

mod given_written_files_that_failed_verification {
    use super::*;

    #[test]
    fn when_displayed_then_every_file_that_stays_as_written_is_named() {
        let scratch = Scratch::new();
        let snapshot = scratch.read(&["a.txt", "b.txt"]);
        let written = Written {
            targets: snapshot.targets,
            directories: Vec::new(),
        };
        let fault = ReadBackFault::Differs {
            path: "b.txt".to_owned(),
        };
        let first = fault.to_string();

        let text = WriteFailure::NotVerified { written, fault }.to_string();

        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines,
            [
                first.as_str(),
                "a.txt: the file stays as written",
                "b.txt: the file stays as written"
            ]
        );
    }
}

mod given_a_file_whose_mode_lets_nobody_read_it {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn when_written_with_its_mode_unchanged_then_the_failure_names_it_and_nothing_is_written() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");
        let mut snapshot = scratch.read(&["a.txt"]);
        let path = scratch.root.join("a.txt");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        let original = snapshot.targets[0].original.as_mut().unwrap();
        original.permissions = fs::metadata(&path).unwrap().permissions();

        let written = snapshot.write(&BTreeMap::from([("a.txt", "y\n")]));
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();

        let Err(WriteFailure::NotWritten(undone)) = written else {
            panic!("a file that cannot be compared is not written: {written:?}");
        };
        assert_eq!(undone.failed.path.to_str(), Some("a.txt"));
        assert_eq!(undone.failed.action, Action::Read);
        assert_eq!(scratch.text("a.txt"), "x\n");
    }

    #[test]
    fn when_restored_to_that_mode_then_the_failed_read_back_names_it() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");
        let mut snapshot = scratch.read(&["a.txt"]);
        let original = snapshot.targets[0].original.as_mut().unwrap();
        original.permissions = fs::Permissions::from_mode(0o000);
        let written = Written {
            targets: snapshot.targets,
            directories: Vec::new(),
        };

        let failure = written.restore().unwrap_err();

        assert_eq!(failure.files.len(), 1);
        assert_eq!(failure.files[0].path.to_str(), Some("a.txt"));
        assert_eq!(failure.files[0].action, Action::Restore);
    }
}

mod given_a_file_holding_another_text_than_was_written {
    use super::*;

    #[test]
    fn when_read_back_then_the_fault_names_the_first_file_that_differs() {
        let scratch = Scratch::new();
        scratch.write("sound.txt", "x\n");
        scratch.write("other.txt", "x\n");
        let snapshot = scratch.read(&["sound.txt", "other.txt"]);
        let texts = BTreeMap::from([("sound.txt", "x\n"), ("other.txt", "y\n")]);

        let fault = read_back(&pair(&snapshot.targets, &texts)).unwrap_err();

        let ReadBackFault::Differs { path } = fault else {
            panic!("the file can be read back: {fault:?}");
        };
        assert_eq!(path, "other.txt");
    }

    #[test]
    fn when_read_back_after_it_was_removed_then_the_fault_names_it_as_unreadable() {
        let scratch = Scratch::new();
        let snapshot = scratch.read(&["new.txt"]);
        let texts = BTreeMap::from([("new.txt", "a\n")]);

        let fault = read_back(&pair(&snapshot.targets, &texts)).unwrap_err();

        let ReadBackFault::Unreadable(failure) = fault else {
            panic!("a missing file cannot be read back: {fault:?}");
        };
        assert_eq!(failure.path.to_str(), Some("new.txt"));
        assert_eq!(failure.action, Action::Read);
    }
}
