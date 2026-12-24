use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;

use splice_files::{
    Action, FILE_BYTES_MAX, ReadBackFault, ReadFailure, Reason, Refusal, WriteFailure,
};
use support::Scratch;

#[cfg(test)]
mod support {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use splice_files::{ReadFailure, Refusal};

    static NEXT_DIRECTORY: AtomicUsize = AtomicUsize::new(0);

    pub struct Scratch {
        root: PathBuf,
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

    pub fn refusals(paths: &[&str]) -> Vec<Refusal> {
        match splice_files::read(paths.iter().copied()) {
            Err(ReadFailure::Refused(refusals)) => refusals,
            other => panic!("the files are refused, not {other:?}"),
        }
    }
}

mod given_files_that_cannot_be_edited {
    use super::*;

    #[test]
    fn when_read_holding_bytes_that_are_not_utf_8_then_the_file_is_refused() {
        let scratch = Scratch::new();
        let path = scratch.path("a.bin");
        fs::write(&path, [0xff]).unwrap();

        assert_eq!(
            support::refusals(&[&path]),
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
            support::refusals(&[&path]),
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
            support::refusals(&[&path, &link]),
            [Refusal {
                path: link,
                reason: Reason::SameFileAs { path }
            }]
        );
    }

    #[test]
    fn when_read_together_then_every_refusal_is_returned_in_order() {
        let scratch = Scratch::new();
        let first = scratch.path("first.bin");
        let sound = scratch.write("sound.txt", "x\n");
        let last = scratch.path("last.bin");
        fs::write(&first, [0xff]).unwrap();
        fs::write(&last, [0xfe]).unwrap();

        let refused: Vec<String> = support::refusals(&[&first, &sound, &last])
            .into_iter()
            .map(|refusal| refusal.path)
            .collect();

        assert_eq!(refused, [first, last]);
    }

    #[test]
    fn when_read_over_a_directory_then_the_failure_names_its_path() {
        let scratch = Scratch::new();
        let path = scratch.path("directory");
        fs::create_dir(&path).unwrap();

        let failure = splice_files::read([path.as_str()]).unwrap_err();

        let ReadFailure::Unreadable(failure) = failure else {
            panic!("a directory cannot be read as a file: {failure:?}");
        };
        assert_eq!(failure.path.to_str(), Some(path.as_str()));
        assert_eq!(failure.action, Action::Read);
    }
}

mod given_an_existing_file {
    use super::*;

    #[test]
    fn when_read_then_its_text_stands_beside_its_path() {
        let scratch = Scratch::new();
        let path = scratch.write("a.txt", "x\n");

        let snapshot = splice_files::read([path.as_str()]).unwrap();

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

        let snapshot = splice_files::read([path.as_str()]).unwrap();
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

        let snapshot = splice_files::read([link.as_str()]).unwrap();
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
        let snapshot = splice_files::read([path.as_str()]).unwrap();

        let _ = snapshot.write(&BTreeMap::new());
    }

    #[test]
    #[should_panic]
    fn when_written_with_a_text_for_a_path_never_read_then_it_panics() {
        let scratch = Scratch::new();
        let path = scratch.write("a.txt", "x\n");
        let snapshot = splice_files::read([path.as_str()]).unwrap();

        let _ = snapshot.write(&BTreeMap::from([(path.as_str(), "y\n"), ("other", "z\n")]));
    }
}

mod given_a_file_that_does_not_exist {
    use super::*;

    #[test]
    fn when_read_then_no_text_stands_beside_its_path() {
        let scratch = Scratch::new();
        let path = scratch.path("new.txt");

        let snapshot = splice_files::read([path.as_str()]).unwrap();

        assert_eq!(snapshot.texts(), BTreeMap::from([(path.as_str(), None)]));
    }

    #[test]
    fn when_written_and_restored_then_it_and_its_directories_are_made_and_removed() {
        let scratch = Scratch::new();
        let path = scratch.path("made/deeper/new.txt");

        let snapshot = splice_files::read([path.as_str()]).unwrap();
        let written = snapshot
            .write(&BTreeMap::from([(path.as_str(), "a\n")]))
            .unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "a\n");

        written.restore().unwrap();

        assert_eq!(scratch.names(), Vec::<String>::new());
    }

    #[test]
    fn when_written_and_removed_by_another_process_then_restoring_names_it() {
        let scratch = Scratch::new();
        let path = scratch.path("new.txt");
        let snapshot = splice_files::read([path.as_str()]).unwrap();
        let written = snapshot
            .write(&BTreeMap::from([(path.as_str(), "a\n")]))
            .unwrap();
        fs::remove_file(&path).unwrap();

        let failure = written.restore().unwrap_err();

        assert_eq!(failure.files.len(), 1);
        assert_eq!(failure.files[0].path.to_str(), Some(path.as_str()));
        assert_eq!(failure.files[0].action, Action::Restore);
        assert!(failure.directories.is_empty());
    }
}

mod given_a_file_replaced_by_a_directory_after_it_was_read {
    use super::*;

    #[test]
    fn when_written_after_an_existing_file_then_that_file_holds_its_original_text() {
        let scratch = Scratch::new();
        let first = scratch.write("first.txt", "x\n");
        let second = scratch.write("second.txt", "y\n");
        let snapshot = splice_files::read([first.as_str(), second.as_str()]).unwrap();
        fs::remove_file(&second).unwrap();
        fs::create_dir(&second).unwrap();

        let texts = BTreeMap::from([(first.as_str(), "X\n"), (second.as_str(), "Y\n")]);
        let failure = snapshot.write(&texts).unwrap_err();

        assert_eq!(fs::read_to_string(&first).unwrap(), "x\n");
        assert_eq!(scratch.names(), ["first.txt", "second.txt"]);
        let WriteFailure::NotWritten(undone) = failure else {
            panic!("a rename over a directory fails: {failure:?}");
        };
        assert_eq!(undone.failed.path.to_str(), Some(second.as_str()));
        assert_eq!(undone.failed.action, Action::Write);
        assert!(undone.temporaries.is_empty());
        assert!(undone.unrestored.is_empty());
        assert!(undone.directories.is_empty());
    }

    #[test]
    fn when_written_after_a_new_file_then_that_file_and_its_directory_are_removed() {
        let scratch = Scratch::new();
        let first = scratch.path("made/new.txt");
        let second = scratch.write("second.txt", "y\n");
        let snapshot = splice_files::read([first.as_str(), second.as_str()]).unwrap();
        fs::remove_file(&second).unwrap();
        fs::create_dir(&second).unwrap();

        let texts = BTreeMap::from([(first.as_str(), "X\n"), (second.as_str(), "Y\n")]);
        snapshot.write(&texts).unwrap_err();

        assert_eq!(scratch.names(), ["second.txt"]);
    }
}

mod given_one_new_file_named_through_a_directory_and_a_link_to_it {
    use super::*;

    #[test]
    fn when_written_with_two_texts_then_the_failure_names_the_mismatch_and_can_restore() {
        let scratch = Scratch::new();
        let directory = scratch.path("directory");
        fs::create_dir(&directory).unwrap();
        std::os::unix::fs::symlink(&directory, scratch.path("link")).unwrap();
        let direct = scratch.path("directory/new.txt");
        let linked = scratch.path("link/new.txt");
        let snapshot = splice_files::read([direct.as_str(), linked.as_str()]).unwrap();

        let texts = BTreeMap::from([(direct.as_str(), "a\n"), (linked.as_str(), "b\n")]);
        let failure = snapshot.write(&texts).unwrap_err();

        let WriteFailure::NotVerified { written, fault } = failure else {
            panic!("the first path reads back the second's text: {failure:?}");
        };
        let ReadBackFault::Differs { path } = fault else {
            panic!("the file can be read back: {fault:?}");
        };
        assert_eq!(path, direct);

        written.restore().unwrap_err();

        assert!(!fs::exists(&direct).unwrap());
    }
}
