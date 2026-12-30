use super::*;

const SIGNAL_KILL: i32 = 9;

fn exited(code: i32) -> ExitStatus {
    ExitStatus::from_raw(code << 8)
}

mod given_every_way_a_run_ends {
    use super::*;

    #[test]
    fn when_its_code_is_taken_then_2_belongs_to_a_blocking_hook_alone() {
        let codes = [
            (Exit::Done, 0),
            (Exit::Refused, 1),
            (Exit::HookError, 1),
            (Exit::HookBlock, 2),
            (Exit::Fault, 3),
            (Exit::Survived, 4),
            (Exit::Usage, 64),
            (Exit::CommandNotExecutable, 126),
            (Exit::CommandNotFound, 127),
        ];

        for (exit, code) in codes {
            assert_eq!(u8::from(exit), code, "{exit:?}");
        }
    }
}

mod given_a_command_that_ended {
    use super::*;

    #[test]
    fn when_mapped_then_its_own_exit_code_passes_through() {
        for code in [0, 7, 255] {
            let ended = command_ended(exited(code), false);
            assert_eq!(i32::from(u8::from(ended)), code);
        }
    }

    #[test]
    fn when_mapped_after_a_signal_then_the_code_is_the_signal_above_the_base() {
        let killed = ExitStatus::from_raw(SIGNAL_KILL);

        assert_eq!(u8::from(command_ended(killed, false)), 137);
    }

    #[test]
    fn when_mapped_expecting_failure_then_a_failure_of_any_kind_succeeds() {
        let killed = ExitStatus::from_raw(SIGNAL_KILL);

        assert_eq!(command_ended(exited(7), true), Exit::Done);
        assert_eq!(command_ended(killed, true), Exit::Done);
    }

    #[test]
    fn when_mapped_expecting_failure_then_a_pass_survived() {
        assert_eq!(command_ended(exited(0), true), Exit::Survived);
    }
}

mod given_a_command_that_did_not_start {
    use super::*;

    #[test]
    fn when_mapped_then_an_absent_program_is_told_from_one_that_cannot_run() {
        let absent = command_not_started(io::ErrorKind::NotFound);
        let forbidden = command_not_started(io::ErrorKind::PermissionDenied);

        assert_eq!(u8::from(absent), 127);
        assert_eq!(u8::from(forbidden), 126);
    }
}

mod given_an_interrupting_signal {
    use super::*;

    #[test]
    fn when_mapped_then_the_code_is_the_signal_above_the_base() {
        assert_eq!(u8::from(interrupted(2)), 130);
    }

    #[test]
    #[should_panic]
    fn when_mapped_past_the_signals_try_handles_then_it_panics() {
        let _ = interrupted(128);
    }
}
