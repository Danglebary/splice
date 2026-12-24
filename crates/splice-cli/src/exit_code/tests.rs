use super::*;

const SIGNAL_KILL: i32 = 9;

fn exited(code: i32) -> ExitStatus {
    ExitStatus::from_raw(code << 8)
}

mod given_a_command_that_ended {
    use super::*;

    #[test]
    fn when_mapped_then_its_own_exit_code_passes_through() {
        for code in [0, 7, 255] {
            assert_eq!(i32::from(command_ended(exited(code), false)), code);
        }
    }

    #[test]
    fn when_mapped_after_a_signal_then_the_code_is_the_signal_above_the_base() {
        let killed = ExitStatus::from_raw(SIGNAL_KILL);

        assert_eq!(command_ended(killed, false), 137);
    }

    #[test]
    fn when_mapped_expecting_failure_then_a_failure_of_any_kind_succeeds() {
        let killed = ExitStatus::from_raw(SIGNAL_KILL);

        assert_eq!(command_ended(exited(7), true), SUCCESS);
        assert_eq!(command_ended(killed, true), SUCCESS);
    }

    #[test]
    fn when_mapped_expecting_failure_then_a_pass_survived() {
        assert_eq!(command_ended(exited(0), true), SURVIVED);
    }
}

mod given_a_command_that_did_not_start {
    use super::*;

    #[test]
    fn when_mapped_then_an_absent_program_is_told_from_one_that_cannot_run() {
        let absent = command_not_started(io::ErrorKind::NotFound);
        let forbidden = command_not_started(io::ErrorKind::PermissionDenied);

        assert_eq!(absent, PROGRAM_NOT_FOUND);
        assert_eq!(forbidden, PROGRAM_NOT_EXECUTABLE);
    }
}

mod given_an_interrupting_signal {
    use super::*;

    #[test]
    fn when_mapped_then_the_code_is_the_signal_above_the_base() {
        assert_eq!(interrupted(2), 130);
    }

    #[test]
    #[should_panic]
    fn when_mapped_past_the_signals_try_handles_then_it_panics() {
        let _ = interrupted(128);
    }
}
