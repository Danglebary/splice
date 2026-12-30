use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Stdio;

use support::{Scratch, stderr, stdout};

const BRIEFING: &str = include_str!("../src/hook/briefing.md");

#[cfg(test)]
mod support {
    use std::fs;
    use std::fs::Permissions;
    use std::io::{Read, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::process::{Child, Command, Output, Stdio};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_DIRECTORY: AtomicUsize = AtomicUsize::new(0);

    const PROGRAM: &str = env!("CARGO_BIN_EXE_splice");

    fn after(setup: &str, arguments: &[&str]) -> Command {
        let mut command = Command::new("sh");
        let line = format!("{setup} && exec \"$0\" \"$@\"");
        command.args(["-c", &line, PROGRAM]).args(arguments);
        command
    }

    pub struct Scratch {
        pub root: PathBuf,
    }

    pub struct Streams {
        pub stdout: Stdio,
        pub stderr: Stdio,
    }

    pub fn closed_pipe() -> Stdio {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        Stdio::from(writer)
    }

    #[cfg(target_os = "linux")]
    pub fn full_disk() -> Stdio {
        let full = fs::OpenOptions::new().write(true).open("/dev/full");
        Stdio::from(full.unwrap())
    }

    impl Scratch {
        pub fn new() -> Self {
            let index = NEXT_DIRECTORY.fetch_add(1, Ordering::SeqCst);
            let name = format!("splice-cli-{}-{index}", std::process::id());
            let root = std::env::temp_dir().join(name);
            fs::create_dir_all(&root).unwrap();
            Self { root }
        }

        pub fn write(&self, name: &str, text: &str) -> PathBuf {
            let path = self.root.join(name);
            fs::write(&path, text).unwrap();
            path
        }

        pub fn read(&self, name: &str) -> String {
            fs::read_to_string(self.root.join(name)).unwrap()
        }

        pub fn exists(&self, name: &str) -> bool {
            self.root.join(name).exists()
        }

        pub fn names(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(&self.root)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }

        pub fn directory(&self, name: &str) {
            fs::create_dir(self.root.join(name)).unwrap();
        }

        pub fn lock(&self, name: &str) {
            let directory = self.root.join(name);
            fs::set_permissions(&directory, Permissions::from_mode(0o555)).unwrap();
            assert!(
                fs::write(directory.join("probe"), "").is_err(),
                "a locked directory refuses a new file, which a root user is never refused"
            );
        }

        pub fn unlock(&self, name: &str) {
            let directory = self.root.join(name);
            fs::set_permissions(&directory, Permissions::from_mode(0o755)).unwrap();
        }

        pub fn run(&self, arguments: &[&str], stdin: &str) -> Output {
            let child = self.start(arguments, stdin);
            child.wait_with_output().unwrap()
        }

        pub fn run_while_changed_by(
            &self,
            arguments: &[&str],
            stdin: &str,
            change: impl FnOnce(),
        ) -> Output {
            let mut child = self.start(arguments, stdin);
            let mut printed = child.stdout.take().unwrap();
            printed.read_exact(&mut [0]).unwrap();
            change();
            printed.read_to_end(&mut Vec::new()).unwrap();
            child.wait_with_output().unwrap()
        }

        fn start(&self, arguments: &[&str], stdin: &str) -> Child {
            let mut command = Command::new(PROGRAM);
            command.args(arguments).stderr(Stdio::piped());
            self.spawn(&mut command, stdin)
        }

        pub fn run_printing_to(&self, streams: Streams, arguments: &[&str], stdin: &str) -> Output {
            let mut child = Command::new(PROGRAM)
                .args(arguments)
                .current_dir(&self.root)
                .stdin(Stdio::piped())
                .stdout(streams.stdout)
                .stderr(streams.stderr)
                .spawn()
                .unwrap();
            let mut input = child.stdin.take().unwrap();
            input.write_all(stdin.as_bytes()).unwrap();
            drop(input);
            child.wait_with_output().unwrap()
        }

        pub fn run_after(&self, setup: &str, arguments: &[&str], stdin: &str) -> Output {
            let mut command = after(setup, arguments);
            command.stderr(Stdio::piped());
            let child = self.spawn(&mut command, stdin);
            child.wait_with_output().unwrap()
        }

        pub fn run_after_with_a_broken_stderr(&self, setup: &str, arguments: &[&str], stdin: &str) {
            let (reader, writer) = std::io::pipe().unwrap();
            drop(reader);
            let mut command = after(setup, arguments);
            command.stderr(writer);
            let child = self.spawn(&mut command, stdin);
            child.wait_with_output().unwrap();
        }

        fn spawn(&self, command: &mut Command, stdin: &str) -> Child {
            let mut child = command
                .current_dir(&self.root)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let mut input = child.stdin.take().unwrap();
            input.write_all(stdin.as_bytes()).unwrap();
            drop(input);
            child
        }

        pub fn run_shell_text(&self, text: &str) -> Output {
            let splice = format!("splice() {{ '{PROGRAM}' \"$@\"; }}");
            let mut command = Command::new("sh");
            command
                .args(["-c", &format!("{splice}\n{text}")])
                .stderr(Stdio::piped());
            let child = self.spawn(&mut command, "");
            child.wait_with_output().unwrap()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            if let Err(error) = fs::remove_dir_all(&self.root) {
                eprintln!("could not remove {}: {error}", self.root.display());
            }
        }
    }

    pub fn stdout(output: &Output) -> String {
        String::from_utf8(output.stdout.clone()).unwrap()
    }

    pub fn stderr(output: &Output) -> String {
        String::from_utf8(output.stderr.clone()).unwrap()
    }
}

mod given_a_script_whose_hunks_all_match {
    use super::*;

    #[test]
    fn when_applied_then_every_file_is_written_and_one_line_on_stderr_counts_it() {
        let scratch = Scratch::new();
        scratch.write("a.rs", "fn a() {\n    old();\n}\n\nfn b() {}\n");
        scratch.write("b.md", "# Title\n");

        let output = scratch.run(
            &[],
            "=== a.rs\n@@\n-    old();\n+    new();\n@@\n-fn b() {}\n+fn b() { new(); }\n=== b.md\n@@ append\n+Body.\n",
        );

        assert_eq!(output.status.code(), Some(0));
        assert_eq!(stdout(&output), "");
        assert_eq!(stderr(&output), "splice: 3 hunks written to 2 files\n");
        assert_eq!(
            scratch.read("a.rs"),
            "fn a() {\n    new();\n}\n\nfn b() { new(); }\n"
        );
        assert_eq!(scratch.read("b.md"), "# Title\nBody.\n");
    }

    #[test]
    fn when_applied_with_diff_then_the_diff_is_printed_and_the_file_written() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");

        let output = scratch.run(&["--diff"], "=== a.txt\n@@\n-x\n+y\n");

        assert_eq!(output.status.code(), Some(0));
        assert!(stdout(&output).contains("-x\n+y\n"));
        assert_eq!(scratch.read("a.txt"), "y\n");
    }

    #[test]
    fn when_applied_with_dry_run_then_the_diff_is_printed_and_nothing_written() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");

        let output = scratch.run(&["--dry-run"], "=== a.txt\n@@\n-x\n+y\n");

        assert_eq!(output.status.code(), Some(0));
        assert!(stdout(&output).contains("+y\n"));
        assert_eq!(scratch.read("a.txt"), "x\n");
    }

    #[test]
    fn when_applied_with_dry_run_then_no_line_reports_a_write() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");

        let output = scratch.run(&["--dry-run"], "=== a.txt\n@@\n-x\n+y\n");

        assert_eq!(output.status.code(), Some(0));
        assert_eq!(stderr(&output), "");
    }

    #[test]
    fn when_applied_to_an_executable_then_its_mode_is_kept() {
        let scratch = Scratch::new();
        let path = scratch.write("run.sh", "echo old\n");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();

        scratch.run(&[], "=== run.sh\n@@\n-echo old\n+echo new\n");

        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }

    #[test]
    fn when_applied_through_a_symbolic_link_then_the_target_changes_and_the_link_stays() {
        let scratch = Scratch::new();
        scratch.write("target.txt", "x\n");
        std::os::unix::fs::symlink("target.txt", scratch.root.join("link.txt")).unwrap();

        scratch.run(&[], "=== link.txt\n@@\n-x\n+y\n");

        assert_eq!(scratch.read("target.txt"), "y\n");
        assert!(
            fs::symlink_metadata(scratch.root.join("link.txt"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn when_applied_with_create_then_the_file_takes_the_mode_a_new_file_gets() {
        let scratch = Scratch::new();
        let reference = scratch.write("reference.txt", "");

        scratch.run(&[], "=== new.txt\n@@ create\n+a\n");

        let mode_of = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode_of(&scratch.root.join("new.txt")), mode_of(&reference));
    }

    #[test]
    fn when_applied_with_create_under_a_new_directory_then_the_directory_and_file_are_made() {
        let scratch = Scratch::new();

        let output = scratch.run(&[], "=== deep/new.txt\n@@ create\n+hello\n");

        assert_eq!(output.status.code(), Some(0));
        assert_eq!(scratch.read("deep/new.txt"), "hello\n");
    }

    #[test]
    fn when_applied_from_a_script_file_then_stdin_is_not_read() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");
        scratch.write("edit.splice", "=== a.txt\n@@\n-x\n+y\n");

        let output = scratch.run(&["--script", "edit.splice"], "");

        assert_eq!(output.status.code(), Some(0));
        assert_eq!(scratch.read("a.txt"), "y\n");
    }

    #[test]
    fn when_applied_from_a_dash_script_path_then_the_script_is_read_from_stdin() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");

        let output = scratch.run(&["--script", "-"], "=== a.txt\n@@\n-x\n+y\n");

        assert_eq!(output.status.code(), Some(0));
        assert_eq!(scratch.read("a.txt"), "y\n");
    }
}

mod given_a_script_with_one_hunk_that_does_not_match {
    use super::*;

    #[test]
    fn when_applied_then_no_file_is_written_and_it_exits_refused() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");
        scratch.write("b.txt", "y\n");

        let output = scratch.run(
            &[],
            "=== a.txt\n@@\n-x\n+changed\n=== b.txt\n@@\n-missing\n+z\n",
        );

        assert_eq!(output.status.code(), Some(1));
        assert_eq!(scratch.read("a.txt"), "x\n");
        assert_eq!(scratch.read("b.txt"), "y\n");
        assert!(stderr(&output).contains("b.txt"));
    }

    #[test]
    fn when_applied_creating_one_file_by_two_spellings_then_it_is_refused() {
        let scratch = Scratch::new();

        let output = scratch.run(
            &[],
            "=== new.txt\n@@ create\n+a\n=== ./new.txt\n@@ create\n+b\n",
        );

        assert_eq!(output.status.code(), Some(1));
        assert!(!scratch.exists("new.txt"));
    }

    #[test]
    fn when_applied_naming_one_file_by_two_spellings_then_it_is_refused() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\ny\n");

        let output = scratch.run(&[], "=== a.txt\n@@\n-x\n+1\n=== ./a.txt\n@@\n-y\n+2\n");

        assert_eq!(output.status.code(), Some(1));
        assert_eq!(scratch.read("a.txt"), "x\ny\n");
    }
}

mod given_a_script_naming_a_file_that_cannot_be_read_as_text {
    use super::*;

    #[test]
    fn when_applied_then_the_refusal_names_the_file_and_no_hunk_line() {
        let scratch = Scratch::new();
        fs::write(scratch.root.join("a.bin"), [0xff]).unwrap();

        let output = scratch.run(&[], "=== a.bin\n@@\n-x\n+y\n");

        assert_eq!(output.status.code(), Some(1));
        assert_eq!(
            stderr(&output),
            "splice: a.bin: the file is not UTF-8 text\nsplice: nothing written\n"
        );
    }

    #[test]
    fn when_applied_beside_a_hunk_that_does_not_match_then_the_file_alone_is_refused() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");
        fs::write(scratch.root.join("b.bin"), [0xff]).unwrap();

        let output = scratch.run(&[], "=== a.txt\n@@\n-missing\n+y\n=== b.bin\n@@\n-x\n+y\n");

        assert_eq!(output.status.code(), Some(1));
        assert!(stderr(&output).contains("b.bin"));
        assert!(!stderr(&output).contains("a.txt"));
    }
}

mod given_a_file_that_cannot_be_read {
    use super::*;

    #[test]
    fn when_applied_then_it_exits_with_the_io_code_naming_the_file() {
        let scratch = Scratch::new();
        let path = scratch.write("a.txt", "x\n");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();

        let output = scratch.run(&[], "=== a.txt\n@@\n-x\n+y\n");

        assert_eq!(output.status.code(), Some(3));
        assert!(stderr(&output).starts_with("splice: a.txt: "));
        assert!(stderr(&output).ends_with("splice: nothing written\n"));
    }
}

mod given_a_path_that_is_no_regular_file {
    use super::*;

    #[test]
    fn when_applied_then_it_exits_refused_naming_the_path() {
        let scratch = Scratch::new();
        scratch.directory("directory");

        let output = scratch.run(&[], "=== directory\n@@\n-x\n+y\n");

        assert_eq!(output.status.code(), Some(1));
        assert_eq!(
            stderr(&output),
            "splice: directory: the path names something other than a file\n\
             splice: nothing written\n"
        );
    }
}

mod given_a_working_directory_that_was_deleted {
    use super::*;

    #[test]
    fn when_applied_then_it_exits_with_the_io_code() {
        let scratch = Scratch::new();
        let setup = "mkdir gone && cd gone && rmdir ../gone";

        let output = scratch.run_after(setup, &[], "=== a.txt\n@@ create\n+a\n");

        assert_eq!(output.status.code(), Some(3));
        assert!(stderr(&output).starts_with("splice: "));
    }
}

mod given_a_disk_that_takes_only_part_of_a_file {
    use super::*;

    #[test]
    fn when_applied_then_no_file_is_written_and_no_temporary_is_left() {
        const PAST_ONE_BLOCK: usize = 4096;
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");
        scratch.write("b.txt", "x\n");
        let long = "y".repeat(PAST_ONE_BLOCK);
        let script = format!("=== a.txt\n@@\n-x\n+y\n=== b.txt\n@@\n-x\n+{long}\n");

        let output = scratch.run_after("trap '' XFSZ && ulimit -f 1", &[], &script);

        assert_eq!(output.status.code(), Some(3));
        assert!(stderr(&output).starts_with("splice: b.txt: could not write: "));
        assert_eq!(scratch.names(), ["a.txt", "b.txt"]);
        assert_eq!(scratch.read("a.txt"), "x\n");
        assert_eq!(scratch.read("b.txt"), "x\n");
    }
}

mod given_a_created_file_that_cannot_be_read_back {
    use super::*;

    const NEW_FILES_UNREADABLE: &str = "umask 0444";
    const SCRIPT: &str = "=== a.txt\n@@\n-x\n+y\n=== new.txt\n@@ create\n+b\n";

    #[test]
    fn when_applied_then_every_file_left_changed_is_named() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");

        let output = scratch.run_after(NEW_FILES_UNREADABLE, &[], SCRIPT);

        assert_eq!(output.status.code(), Some(3));
        let message = stderr(&output);
        assert!(message.starts_with("splice: new.txt: "), "{message}");
        assert!(message.ends_with(
            "splice: a.txt: the file stays as written\n\
             splice: new.txt: the file stays as written\n"
        ));
        assert_eq!(scratch.read("a.txt"), "y\n");
        assert!(scratch.exists("new.txt"));
    }

    #[test]
    fn when_tried_then_the_files_are_restored_and_none_is_said_to_stay() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");

        let arguments = ["try", "--", "touch", "ran"];
        let output = scratch.run_after(NEW_FILES_UNREADABLE, &arguments, SCRIPT);

        assert_eq!(output.status.code(), Some(3));
        let message = stderr(&output);
        assert!(message.starts_with("splice: new.txt: "), "{message}");
        assert_eq!(message.lines().count(), 1, "{message}");
        assert_eq!(scratch.names(), ["a.txt"]);
        assert_eq!(scratch.read("a.txt"), "x\n");
    }

    #[test]
    fn when_tried_with_a_broken_stderr_then_the_files_are_restored() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");

        let arguments = ["try", "--", "touch", "ran"];
        scratch.run_after_with_a_broken_stderr(NEW_FILES_UNREADABLE, &arguments, SCRIPT);

        assert_eq!(scratch.names(), ["a.txt"]);
        assert_eq!(scratch.read("a.txt"), "x\n");
    }
}

mod given_a_script_path_that_does_not_exist {
    use super::*;

    #[test]
    fn when_applied_then_it_exits_with_the_io_code_naming_the_path() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");

        let output = scratch.run(&["--script", "missing.splice"], "");

        assert_eq!(output.status.code(), Some(3));
        assert!(stderr(&output).contains("missing.splice"));
        assert_eq!(scratch.read("a.txt"), "x\n");
    }
}

mod given_a_malformed_script {
    use super::*;

    #[test]
    fn when_applied_then_it_exits_with_the_usage_code_naming_the_line() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");

        let output = scratch.run(&[], "=== a.txt\n@@ -1,2 +1,2 @@\n-x\n+y\n");

        assert_eq!(output.status.code(), Some(64));
        assert!(stderr(&output).contains("script line 2"));
        assert_eq!(scratch.read("a.txt"), "x\n");
    }
}

mod given_a_script_that_cannot_be_read_as_one {
    use super::*;

    const SCRIPT_BYTES_MAX: usize = 16_777_216;

    #[test]
    fn when_applied_holding_bytes_that_are_not_utf_8_then_it_exits_with_the_usage_code() {
        let scratch = Scratch::new();
        fs::write(scratch.root.join("edit.splice"), b"=== a.txt\n@@\n-\xff\n").unwrap();

        let output = scratch.run(&["--script", "edit.splice"], "");

        assert_eq!(output.status.code(), Some(64));
        assert!(stderr(&output).contains("UTF-8"));
    }

    #[test]
    fn when_applied_one_byte_past_the_limit_then_it_exits_with_the_usage_code() {
        let scratch = Scratch::new();
        scratch.write("edit.splice", &" ".repeat(SCRIPT_BYTES_MAX + 1));

        let output = scratch.run(&["--script", "edit.splice"], "");

        assert_eq!(output.status.code(), Some(64));
        assert!(stderr(&output).contains("16777216"));
    }
}

mod given_a_script_naming_a_file_that_cannot_be_written {
    use super::*;

    const SCRIPT: &str = "=== first.txt\n@@\n-x\n+X\n=== locked/second.txt\n@@\n-y\n+Y\n";

    fn scratch_with_a_locked_second_file() -> Scratch {
        let scratch = Scratch::new();
        scratch.write("first.txt", "x\n");
        scratch.directory("locked");
        scratch.write("locked/second.txt", "y\n");
        scratch.lock("locked");
        scratch
    }

    #[test]
    fn when_applied_then_no_file_is_written_and_it_exits_with_the_io_code() {
        let scratch = scratch_with_a_locked_second_file();

        let output = scratch.run(&[], SCRIPT);
        scratch.unlock("locked");

        assert_eq!(output.status.code(), Some(3));
        assert_eq!(scratch.read("first.txt"), "x\n");
        assert_eq!(scratch.read("locked/second.txt"), "y\n");
    }

    #[test]
    fn when_tried_then_the_command_never_runs_and_no_file_is_written() {
        let scratch = scratch_with_a_locked_second_file();

        let output = scratch.run(&["try", "--", "touch", "ran"], SCRIPT);
        scratch.unlock("locked");

        assert_eq!(output.status.code(), Some(3));
        assert!(!scratch.exists("ran"));
        assert_eq!(scratch.read("first.txt"), "x\n");
    }

    #[test]
    fn when_applied_beside_a_create_under_a_new_directory_then_that_directory_is_removed() {
        let scratch = Scratch::new();
        scratch.directory("locked");
        scratch.write("locked/second.txt", "y\n");
        scratch.lock("locked");

        let output = scratch.run(
            &[],
            "=== made/new.txt\n@@ create\n+a\n=== locked/second.txt\n@@\n-y\n+Y\n",
        );
        scratch.unlock("locked");

        assert_eq!(output.status.code(), Some(3));
        assert!(!scratch.exists("made"));
    }
}

mod given_a_temporary_name_already_taken {
    use super::*;

    const TEMPORARY_NAMES_MAX: usize = 16;

    #[test]
    fn when_applied_with_a_link_at_the_temporary_name_then_the_link_target_is_left_alone() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");
        scratch.write("victim.txt", "v\n");
        std::os::unix::fs::symlink("victim.txt", scratch.root.join(".a.txt.splice")).unwrap();

        let output = scratch.run(&[], "=== a.txt\n@@\n-x\n+y\n");

        assert_eq!(output.status.code(), Some(0));
        assert_eq!(scratch.read("victim.txt"), "v\n");
        assert_eq!(scratch.read("a.txt"), "y\n");
    }

    #[test]
    fn when_applied_with_every_temporary_name_taken_then_nothing_is_written() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");
        scratch.write(".a.txt.splice", "");
        for attempt in 1..TEMPORARY_NAMES_MAX {
            scratch.write(&format!(".a.txt.splice-{attempt}"), "");
        }

        let output = scratch.run(&[], "=== a.txt\n@@\n-x\n+y\n");

        assert_eq!(output.status.code(), Some(3));
        assert_eq!(scratch.read("a.txt"), "x\n");
    }
}

mod given_the_try_subcommand {
    use super::*;

    #[test]
    fn when_run_then_the_command_sees_the_edit_and_the_file_is_restored_after() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");

        let output = scratch.run(
            &["try", "--", "grep", "-q", "mutated", "a.txt"],
            "=== a.txt\n@@\n-x\n+mutated\n",
        );

        assert_eq!(output.status.code(), Some(0));
        assert_eq!(scratch.read("a.txt"), "x\n");
    }

    #[test]
    fn when_run_then_no_line_reports_a_write_it_restored() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");

        let output = scratch.run(&["try", "--", "true"], "=== a.txt\n@@\n-x\n+y\n");

        assert_eq!(output.status.code(), Some(0));
        assert_eq!(stderr(&output), "");
    }

    #[test]
    fn when_run_then_a_created_file_is_removed_after() {
        let scratch = Scratch::new();

        let output = scratch.run(
            &["try", "--", "test", "-f", "new.txt"],
            "=== new.txt\n@@ create\n+a\n",
        );

        assert_eq!(output.status.code(), Some(0));
        assert!(!scratch.exists("new.txt"));
    }

    #[test]
    fn when_run_then_directories_made_for_a_created_file_are_removed_after() {
        let scratch = Scratch::new();

        let output = scratch.run(
            &["try", "--", "test", "-f", "made/deeper/new.txt"],
            "=== made/deeper/new.txt\n@@ create\n+a\n",
        );

        assert_eq!(output.status.code(), Some(0));
        assert!(!scratch.exists("made"));
    }

    #[test]
    fn when_run_with_a_command_writing_into_a_made_directory_then_that_directory_stays() {
        let scratch = Scratch::new();

        let output = scratch.run(
            &["try", "--", "touch", "made/output.txt"],
            "=== made/new.txt\n@@ create\n+a\n",
        );

        assert_eq!(output.status.code(), Some(0));
        assert!(!scratch.exists("made/new.txt"));
        assert!(scratch.exists("made/output.txt"));
    }

    #[test]
    fn when_run_with_a_failing_command_then_its_exit_code_passes_through() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");

        let output = scratch.run(
            &["try", "--", "sh", "-c", "exit 7"],
            "=== a.txt\n@@\n-x\n+y\n",
        );

        assert_eq!(output.status.code(), Some(7));
        assert_eq!(scratch.read("a.txt"), "x\n");
    }

    #[test]
    fn when_run_expecting_failure_over_a_failing_command_then_it_succeeds() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");

        let output = scratch.run(
            &["try", "--expect-fail", "--", "false"],
            "=== a.txt\n@@\n-x\n+y\n",
        );

        assert_eq!(output.status.code(), Some(0));
    }

    #[test]
    fn when_run_expecting_failure_over_a_passing_command_then_it_exits_survived() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");

        let output = scratch.run(
            &["try", "--expect-fail", "--", "true"],
            "=== a.txt\n@@\n-x\n+y\n",
        );

        assert_eq!(output.status.code(), Some(4));
    }

    #[test]
    fn when_run_with_a_hunk_that_does_not_match_then_the_command_never_runs() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");

        let output = scratch.run(
            &["try", "--", "touch", "ran"],
            "=== a.txt\n@@\n-missing\n+y\n",
        );

        assert_eq!(output.status.code(), Some(1));
        assert!(!scratch.exists("ran"));
    }

    #[test]
    fn when_run_expecting_failure_and_interrupted_then_it_exits_with_the_signal_code() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");

        let output = scratch.run(
            &[
                "try",
                "--expect-fail",
                "--",
                "sh",
                "-c",
                "kill -INT $PPID; exit 1",
            ],
            "=== a.txt\n@@\n-x\n+y\n",
        );

        assert_eq!(output.status.code(), Some(130));
    }

    #[test]
    fn when_run_and_told_to_end_then_the_file_is_restored_and_it_exits_with_the_signal_code() {
        for (signal, code) in [("TERM", 143), ("HUP", 129)] {
            let scratch = Scratch::new();
            scratch.write("a.txt", "x\n");
            let command = format!("kill -{signal} $PPID; exit 0");

            let output = scratch.run(
                &["try", "--", "sh", "-c", &command],
                "=== a.txt\n@@\n-x\n+y\n",
            );

            assert_eq!(output.status.code(), Some(code), "{signal}");
            assert_eq!(scratch.read("a.txt"), "x\n", "{signal}");
        }
    }

    #[test]
    fn when_run_with_a_command_that_locks_the_directory_then_the_failed_restore_is_told() {
        let scratch = Scratch::new();
        scratch.directory("locked");
        scratch.write("locked/a.txt", "x\n");

        let output = scratch.run(
            &["try", "--", "chmod", "555", "locked"],
            "=== locked/a.txt\n@@\n-x\n+y\n",
        );
        scratch.unlock("locked");

        assert_eq!(output.status.code(), Some(3));
        assert!(stderr(&output).contains("locked/a.txt"));
    }
}

mod given_a_file_changed_by_another_process_while_the_diff_is_printed {
    use super::*;

    const LINUX_PIPE_BYTES: usize = 65_536;

    fn script_whose_diff_outgrows_a_pipe() -> String {
        let line = "y".repeat(LINUX_PIPE_BYTES * 2);
        format!("=== a.txt\n@@\n-x\n+{line}\n=== made/new.txt\n@@ create\n+a\n")
    }

    #[test]
    fn when_applied_then_it_exits_refused_naming_the_file_and_nothing_is_written() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");
        let script = script_whose_diff_outgrows_a_pipe();

        let output = scratch.run_while_changed_by(&["--diff"], &script, || {
            scratch.write("a.txt", "z\n");
        });

        assert_eq!(output.status.code(), Some(1));
        assert_eq!(
            stderr(&output),
            "splice: a.txt: the file changed after it was read; run the script again\n\
             splice: nothing written\n"
        );
        assert_eq!(scratch.read("a.txt"), "z\n");
        assert!(!scratch.exists("made"));
    }

    #[test]
    fn when_tried_then_it_exits_refused_and_the_command_never_runs() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");
        let script = script_whose_diff_outgrows_a_pipe();

        let arguments = ["try", "--diff", "--", "touch", "ran"];
        let output = scratch.run_while_changed_by(&arguments, &script, || {
            scratch.write("a.txt", "z\n");
        });

        assert_eq!(output.status.code(), Some(1));
        assert!(!scratch.exists("ran"));
        assert_eq!(scratch.read("a.txt"), "z\n");
    }
}

mod given_the_guard_subcommand {
    use super::*;

    const HOOK_INPUT_BYTES_MAX: usize = 4_194_304;
    const LONG_COMMAND_LINES: usize = 100_000;

    pub fn hook_input(command: &str) -> String {
        let input = serde_json::json!({
            "hook_event_name": "PreToolUse",
            "tool_name": "Bash",
            "tool_input": { "command": command, "description": "x" },
        });
        input.to_string()
    }

    #[test]
    fn when_run_over_sed_dash_i_then_it_blocks_with_the_splice_example_on_stderr() {
        let scratch = Scratch::new();

        let output = scratch.run(&["guard"], &hook_input("sed -i 's/a/b/' f"));

        assert_eq!(output.status.code(), Some(2));
        assert!(stderr(&output).contains("splice <<'EOF'"));
    }

    #[test]
    fn when_run_over_a_read_then_it_allows_silently() {
        let scratch = Scratch::new();

        let output = scratch.run(&["guard"], &hook_input("sed -n '1,5p' f"));

        assert_eq!(output.status.code(), Some(0));
        assert_eq!(stderr(&output), "");
    }

    #[test]
    fn when_run_over_input_that_is_not_json_then_it_reports_a_non_blocking_error() {
        let scratch = Scratch::new();

        let output = scratch.run(&["guard"], "not json");

        assert_eq!(output.status.code(), Some(1));
    }

    #[test]
    fn when_run_over_input_past_the_limit_then_it_reports_a_non_blocking_error() {
        let scratch = Scratch::new();
        scratch.write("input", &" ".repeat(HOOK_INPUT_BYTES_MAX + 1));

        let output = scratch.run_after("exec < input", &["guard"], "");

        assert_eq!(output.status.code(), Some(1));
    }

    #[test]
    fn when_run_with_a_stdin_that_cannot_be_read_then_it_reports_a_non_blocking_error() {
        let scratch = Scratch::new();

        let output = scratch.run_after("exec < .", &["guard"], "");

        assert_eq!(output.status.code(), Some(1));
    }

    #[test]
    fn when_run_over_a_long_command_that_ends_in_sed_dash_i_then_it_blocks() {
        let scratch = Scratch::new();
        let padding = "echo padding\n".repeat(LONG_COMMAND_LINES);
        let command = format!("{padding}sed -i 's/a/b/' f");
        scratch.write("input", &hook_input(&command));

        let output = scratch.run_after("exec < input", &["guard"], "");

        assert_eq!(output.status.code(), Some(2));
    }
}

mod given_the_help_flag {
    use super::*;

    #[test]
    fn when_run_then_the_grammar_is_printed() {
        let scratch = Scratch::new();

        let output = scratch.run(&["--help"], "");

        assert_eq!(output.status.code(), Some(0));
        assert!(stdout(&output).contains("@@ regex"));
    }
}

mod given_an_output_whose_reader_has_left {
    use super::support::{Streams, closed_pipe};
    use super::*;

    const SCRIPT: &str = "=== a.txt\n@@\n-x\n+y\n";

    fn without_a_reader() -> Streams {
        Streams {
            stdout: closed_pipe(),
            stderr: Stdio::piped(),
        }
    }

    #[test]
    fn when_a_diff_is_to_be_printed_then_nothing_is_written_and_it_exits_with_the_io_code() {
        for argument in ["--diff", "--dry-run"] {
            let scratch = Scratch::new();
            scratch.write("a.txt", "x\n");

            let output = scratch.run_printing_to(without_a_reader(), &[argument], SCRIPT);

            assert_eq!(output.status.code(), Some(3), "{argument}");
            let message = stderr(&output);
            assert!(message.starts_with("splice: could not print the diff: "));
            assert!(message.ends_with("splice: nothing written\n"), "{message}");
            assert_eq!(scratch.read("a.txt"), "x\n", "{argument}");
        }
    }

    #[test]
    fn when_a_tried_diff_is_to_be_printed_then_the_command_never_runs() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");

        let arguments = ["try", "--diff", "--", "touch", "ran"];
        let output = scratch.run_printing_to(without_a_reader(), &arguments, SCRIPT);

        assert_eq!(output.status.code(), Some(3));
        assert!(!scratch.exists("ran"));
        assert_eq!(scratch.read("a.txt"), "x\n");
    }

    #[test]
    fn when_an_answer_is_printed_then_nothing_is_told_and_it_exits_0() {
        for argument in ["--help", "--version", "brief"] {
            let scratch = Scratch::new();

            let output = scratch.run_printing_to(without_a_reader(), &[argument], "");

            assert_eq!(output.status.code(), Some(0), "{argument}");
            assert_eq!(stderr(&output), "", "{argument}");
        }
    }

    #[test]
    fn when_the_line_after_a_landed_edit_is_printed_then_it_exits_0_over_the_written_file() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");
        let streams = Streams {
            stdout: Stdio::piped(),
            stderr: closed_pipe(),
        };

        let output = scratch.run_printing_to(streams, &[], SCRIPT);

        assert_eq!(output.status.code(), Some(0));
        assert_eq!(scratch.read("a.txt"), "y\n");
    }
}

#[cfg(target_os = "linux")]
mod given_an_output_with_no_room_left {
    use super::support::{Streams, full_disk};
    use super::*;

    const SCRIPT: &str = "=== a.txt\n@@\n-x\n+y\n";

    fn full_stdout() -> Streams {
        Streams {
            stdout: full_disk(),
            stderr: Stdio::piped(),
        }
    }

    fn full_stderr() -> Streams {
        Streams {
            stdout: Stdio::piped(),
            stderr: full_disk(),
        }
    }

    #[test]
    fn when_a_diff_is_to_be_printed_then_nothing_is_written_and_it_exits_with_the_io_code() {
        let scratch = Scratch::new();
        scratch.write("a.txt", "x\n");

        let output = scratch.run_printing_to(full_stdout(), &["--diff"], SCRIPT);

        assert_eq!(output.status.code(), Some(3));
        assert!(stderr(&output).starts_with("splice: could not print the diff: "));
        assert_eq!(scratch.read("a.txt"), "x\n");
    }

    #[test]
    fn when_an_answer_is_printed_then_the_failed_write_is_told_and_it_exits_with_the_io_code() {
        for argument in ["--help", "--version", "brief"] {
            let scratch = Scratch::new();

            let output = scratch.run_printing_to(full_stdout(), &[argument], "");

            assert_eq!(output.status.code(), Some(3), "{argument}");
            let message = stderr(&output);
            assert!(message.starts_with("splice: could not print the answer: "));
        }
    }

    #[test]
    fn when_a_message_is_printed_then_the_code_still_says_how_the_run_ended() {
        let blocked = given_the_guard_subcommand::hook_input("sed -i s/a/b/ f");
        let cases: [(&[&str], &str, i32); 5] = [
            (&[], SCRIPT, 0),
            (&[], "=== a.txt\n@@\n-missing\n+y\n", 1),
            (&["guard"], &blocked, 2),
            (&["--script", "missing"], "", 3),
            (&["--unknown"], "", 64),
        ];

        for (arguments, stdin, code) in cases {
            let scratch = Scratch::new();
            scratch.write("a.txt", "x\n");

            let output = scratch.run_printing_to(full_stderr(), arguments, stdin);

            assert_eq!(output.status.code(), Some(code), "{arguments:?} {stdin}");
        }
    }
}

mod given_the_brief_subcommand {
    use super::*;

    #[test]
    fn when_run_then_stdout_holds_the_briefing_as_the_hook_output_alone() {
        let scratch = Scratch::new();

        let output = scratch.run(&["brief"], "");

        let printed: serde_json::Value = serde_json::from_str(&stdout(&output)).unwrap();
        let expected = serde_json::json!({
            "hookSpecificOutput": {
                "hookEventName": "SubagentStart",
                "additionalContext": BRIEFING,
            },
        });
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(printed, expected);
        assert_eq!(stderr(&output), "");
    }

    #[test]
    fn when_run_with_a_stdin_that_cannot_be_read_then_it_still_prints_the_briefing() {
        let scratch = Scratch::new();
        let stdin_as_a_directory = "exec < .";

        let output = scratch.run_after(stdin_as_a_directory, &["brief"], "");

        assert_eq!(output.status.code(), Some(0));
        assert!(stdout(&output).contains("SubagentStart"));
        assert_eq!(stderr(&output), "");
    }

    #[test]
    fn when_run_holding_an_argument_then_it_exits_with_the_usage_code_and_prints_no_output() {
        let scratch = Scratch::new();

        let output = scratch.run(&["brief", "Explore"], "");

        assert_eq!(output.status.code(), Some(64));
        assert_eq!(stdout(&output), "");
        assert!(stderr(&output).contains("Explore"));
    }
}

#[cfg(test)]
mod given_the_subagent_briefing {
    use super::*;

    const ROWS: &str = "pub fn rows_max() -> usize {\n    50\n}\n";
    const FETCH: &str = "    retry();\n    wait();\n    retry();\n";

    fn example() -> &'static str {
        let (_, after_fence) = BRIEFING.split_once("```bash\n").unwrap();
        let (block, _) = after_fence.split_once("```").unwrap();
        block
    }

    fn code_starting(start: &str) -> &'static str {
        let mut spans = BRIEFING.split('`');
        spans.find(|span| span.starts_with(start)).unwrap()
    }

    fn status_when(case: &str) -> i32 {
        let (before, _) = BRIEFING.split_once(&format!(" when {case}")).unwrap();
        let status = before.rsplit(' ').next().unwrap();
        status.parse().unwrap()
    }

    fn scratch_of(rows: &str) -> Scratch {
        let scratch = Scratch::new();
        scratch.directory("src");
        scratch.write("src/rows.rs", rows);
        scratch.write("src/fetch.rs", FETCH);
        scratch
    }

    #[test]
    fn when_its_example_is_run_with_a_failing_check_then_the_line_it_names_says_the_edit_landed() {
        let scratch = scratch_of(ROWS);
        let failing_check = "cargo() { return 7; }";

        let output = scratch.run_shell_text(&format!("{failing_check}\n{}", example()));

        let landed_line = code_starting("splice: ").replace(['N', 'M'], "2");
        assert_eq!(stderr(&output), format!("{landed_line}\n"));
        assert_eq!(output.status.code(), Some(7));
        assert_eq!(
            scratch.read("src/rows.rs"),
            "pub fn rows_max() -> usize {\n    100\n}\n"
        );
        assert_eq!(
            scratch.read("src/fetch.rs"),
            "    retry(rows_max());\n    wait();\n    retry(rows_max());\n"
        );
    }

    #[test]
    fn when_its_try_command_is_run_then_it_exits_as_the_briefing_says_and_restores_the_files() {
        let changed_rows = "pub fn rows_max() -> usize {\n    70\n}\n";
        let cases = [
            ("COMMAND fails", ROWS, "false"),
            ("COMMAND passes", ROWS, "true"),
            ("a hunk doesn't match", changed_rows, "false"),
        ];
        let (_, script) = example().split_once('\n').unwrap();
        for (case, rows, command) in cases {
            let scratch = scratch_of(rows);
            let attempt = code_starting("splice try ").replace("COMMAND", command);

            let output = scratch.run_shell_text(&format!("{attempt} <<'EOF'\n{script}"));

            assert_eq!(output.status.code(), Some(status_when(case)), "{case}");
            assert_eq!(scratch.read("src/rows.rs"), rows, "{case}");
            assert_eq!(scratch.read("src/fetch.rs"), FETCH, "{case}");
        }
    }
}

#[test]
fn scratch_directories_are_distinct() {
    let first = Scratch::new();
    let second = Scratch::new();

    assert_ne!(first.root, second.root);
    assert!(Path::new(&first.root).is_dir());
}
