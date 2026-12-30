use alloc::vec;
use core::num::NonZeroUsize;

use super::*;

mod given_a_refusal_naming_where_the_hunk_matched {
    use super::*;

    #[test]
    fn when_rendered_then_it_names_the_hunk_and_every_matched_line() {
        let refusal = Refusal {
            hunk_line: 7,
            reason: Reason::Count {
                expected: Expectation::Once,
                found: 2,
                found_lines: vec![3, 9],
                near_miss: None,
            },
        };

        let message = refusal.to_string();

        assert!(message.starts_with("hunk at script line 7: "));
        assert!(message.contains("at lines 3, 9"));
    }

    #[test]
    fn when_rendered_with_more_matches_than_listed_then_it_says_there_are_more() {
        let found_lines: Vec<usize> = (1..=10).collect();
        let expected = Expectation::Exactly(NonZeroUsize::new(2).unwrap());
        let refusal = Refusal {
            hunk_line: 1,
            reason: Reason::Count {
                expected,
                found: 40,
                found_lines,
                near_miss: None,
            },
        };

        assert!(refusal.to_string().contains(", and more"));
    }
}

mod given_a_near_miss_differing_in_whitespace {
    use super::*;

    fn refusal() -> Refusal {
        let near_miss = NearMiss::Differs {
            file_line: 2,
            expected: "    body();".to_owned(),
            found: Some("\tbody();".to_owned()),
        };
        Refusal {
            hunk_line: 2,
            reason: Reason::Count {
                expected: Expectation::Once,
                found: 0,
                found_lines: Vec::new(),
                near_miss: Some(near_miss),
            },
        }
    }

    #[test]
    fn when_rendered_then_a_tab_shows_as_an_escape_beside_the_spaces_the_hunk_held() {
        let message = refusal().to_string();

        assert!(message.contains("\"    body();\""));
        assert!(message.contains("\"\\tbody();\""));
    }

    #[test]
    fn when_rendered_then_the_near_miss_stands_under_the_reason_and_no_newline_ends_it() {
        let message = refusal().to_string();

        assert!(message.contains("found 0\n  closest: "));
        assert!(!message.ends_with('\n'));
    }
}

mod given_a_refusal_whose_hunks_only_add_a_final_newline {
    use super::*;

    #[test]
    fn when_rendered_then_it_names_the_header_that_adds_one() {
        let refusal = Refusal {
            hunk_line: 2,
            reason: Reason::OnlyAddsFinalNewline,
        };

        assert!(refusal.to_string().contains("`@@ final newline`"));
    }
}

mod given_a_near_miss_at_a_line_ending_in_a_carriage_return {
    use super::*;

    #[test]
    fn when_rendered_then_it_names_the_header_that_matches_the_text_before_it() {
        let refusal = Refusal {
            hunk_line: 2,
            reason: Reason::Count {
                expected: Expectation::Once,
                found: 0,
                found_lines: Vec::new(),
                near_miss: Some(NearMiss::CarriageReturn { file_line: 1 }),
            },
        };

        assert!(refusal.to_string().contains("`@@ inline`"));
    }
}

mod given_a_script_error {
    use super::*;

    #[test]
    fn when_rendered_then_it_names_the_script_line() {
        let error = ScriptError {
            line: 12,
            fault: Fault::UnexpectedLine,
        };

        assert!(error.to_string().starts_with("script line 12: "));
    }
}

mod given_a_fault_an_agent_fixes_by_moving_its_added_lines {
    use super::*;

    #[test]
    fn when_a_context_only_hunk_is_rendered_then_it_says_where_the_added_lines_go() {
        let error = ScriptError {
            line: 4,
            fault: Fault::OnlyContextLines,
        };

        let message = error.to_string();

        assert!(message.contains("script line 4"));
        assert!(message.contains("`+` lines directly under"));
    }

    #[test]
    fn when_an_elision_under_an_added_line_is_rendered_then_it_names_the_added_line() {
        let error = ScriptError {
            line: 4,
            fault: Fault::ElisionWithoutLineAbove,
        };

        let message = error.to_string();

        assert!(message.contains("never under a `+` line"));
    }
}

mod given_a_near_miss_found_inside_a_line {
    use super::*;

    #[test]
    fn when_rendered_then_it_names_the_line_and_the_inline_header() {
        let refusal = Refusal {
            hunk_line: 2,
            reason: Reason::Count {
                expected: Expectation::Once,
                found: 0,
                found_lines: Vec::new(),
                near_miss: Some(NearMiss::Inside { file_line: 7 }),
            },
        };

        let message = refusal.to_string();

        assert!(message.contains("file line 7"));
        assert!(message.contains("`@@ inline`"));
    }
}
