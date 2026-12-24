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
        fs::remove_file(scratch.root.join("second.txt")).unwrap();
        fs::create_dir(scratch.root.join("second.txt")).unwrap();
        let texts = BTreeMap::from([(first, "X\n"), ("second.txt", "Y\n")]);
        let changes = pair(&snapshot.targets, &texts);
        replace_all(&changes).unwrap_err()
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
