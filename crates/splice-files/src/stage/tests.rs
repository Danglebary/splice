use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::Original;

struct Scratch {
    root: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        let name = format!("splice-files-stage-{}", std::process::id());
        let root = std::env::temp_dir().join(name);
        fs::create_dir_all(&root).unwrap();
        Self { root }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.root) {
            eprintln!("could not remove {}: {error}", self.root.display());
        }
    }
}

mod given_an_existing_file {
    use super::*;

    #[test]
    fn when_its_temporary_is_created_then_only_its_owner_may_open_it() {
        let scratch = Scratch::new();
        let location = scratch.root.join("a.txt");
        let original = Original {
            text: "x\n".to_owned(),
            permissions: fs::Permissions::from_mode(0o644),
        };
        let target = Target {
            path: "a.txt".to_owned(),
            given: location.clone(),
            location,
            original: Some(original),
        };

        let (_, file) = create_temporary(&target, &BTreeSet::new()).unwrap();

        let mode = file.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0);
    }
}
