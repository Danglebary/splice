use std::num::NonZeroUsize;

use splice::plan::Reason;
use splice::script::Fault;

use super::*;

mod given_a_refusal {
    use super::*;

    #[test]
    fn when_rendered_then_it_names_the_file_under_the_splice_prefix_and_ends_its_line() {
        let refusal = Refusal {
            hunk_line: 7,
            reason: Reason::Missing,
        };

        let message = super::refusal("src/lib.rs", &refusal);

        assert!(message.starts_with("splice: src/lib.rs: hunk at script line 7: "));
        assert!(message.ends_with('\n'));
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
