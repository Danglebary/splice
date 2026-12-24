use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

static NEXT_FILE: AtomicUsize = AtomicUsize::new(0);

struct Scratch {
    location: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        let index = NEXT_FILE.fetch_add(1, Ordering::SeqCst);
        let name = format!("splice-files-read-{}-{index}", std::process::id());
        let location = std::env::temp_dir().join(name);
        fs::write(&location, "x\n").unwrap();
        Self { location }
    }

    fn grow(&self, bytes: u64) {
        let file = fs::OpenOptions::new().write(true).open(&self.location);
        file.unwrap().set_len(bytes).unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_file(&self.location) {
            eprintln!("could not remove {}: {error}", self.location.display());
        }
    }
}

mod given_a_file_that_grew_after_its_size_was_taken {
    use super::*;

    #[test]
    fn when_read_past_the_file_limit_then_it_is_refused_after_one_byte_more() {
        let scratch = Scratch::new();
        let metadata = fs::metadata(&scratch.location).unwrap();
        scratch.grow(FILE_BYTES_MAX * 2);

        let read = read_original(&scratch.location, &metadata, 0).unwrap();

        let bytes = FILE_BYTES_MAX + 1;
        assert_eq!(read.unwrap_err(), Reason::TooLarge { bytes });
    }

    #[test]
    fn when_read_past_what_the_snapshot_has_left_then_it_is_refused() {
        let scratch = Scratch::new();
        let metadata = fs::metadata(&scratch.location).unwrap();
        scratch.grow(3);

        let bytes_held = SNAPSHOT_BYTES_MAX - 2;
        let read = read_original(&scratch.location, &metadata, bytes_held).unwrap();

        assert_eq!(read.unwrap_err(), Reason::PastSnapshotLimit { bytes: 3 });
    }
}
