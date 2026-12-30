# splice

`README.md` says what the tool does and how to install it, and `splice --help` prints the grammar of an edit script. This file states only what is specific to this repository.

## Running things

`just check` is the gate and must stay green, and CI runs the same recipe. It takes `claude` from the `PATH` and everything else from the flake, whose shell a recipe enters by itself where it needs it. `just format` writes the format that the gate checks, and `just run <arguments>` runs the program from the tree. Nix reads only files that git tracks, so `git add` a new file before running the gate. The package that Nix installs is built from the files `flake.nix` lists, `Cargo.toml`, `Cargo.lock`, and `crates`, so a file the build reads from anywhere else joins that list.

To try the plugin with a program from the tree, run `cargo build` in the flake's shell, then `PATH="$PWD/target/debug:$PATH" claude --plugin-dir claude-code/splice`.

`just bench` runs the benchmarks in each package's `benches/`. They stand outside the gate because timings vary between runs, though the gate still lints them. Each case checks the outcome it declares before it is timed, and the cases that measure scaling count throughput in lines, so linear work holds its lines per second as the input grows. To compare a change, record `just bench -- --save-baseline before` on the parent commit and run `just bench -- --baseline before` on the change. The recipe fixes glibc's malloc thresholds, so a case times its own work rather than page faults that come and go with the allocator's history, and the numbers of a bare `cargo bench` don't compare with it. `crates/splice-cli/benches/process.rs` starts the built program under the allocator's defaults, so its timings include starting the process, piping its input, and the edit's fsync.

`just profile <bench> <filter>` records the cases the filter matches under samply through [tally](https://github.com/Danglebary/tally), which prints each function's share of the samples. `just profile-view <bench>` opens the recording in the browser. Both enter the flake's `profile` shell, which alone holds the two tools, so the gate builds neither. On Linux samply needs `kernel.perf_event_paranoid` at 1 or lower, or it refuses to record. On a machine with many CPUs it needs `kernel.perf_event_mlock_kb` at 1028 or more, or it fails with `mmap failed`.

## The layers

Each layer knows only those below it, and the two libraries don't know each other: only paths and text pass between them, through the program using both. A new decision goes into a library, with a test.

| Layer | Where | What it does | What it may not do |
| --- | --- | --- | --- |
| Plugin | `claude-code/splice/` | Brings the program to the agent: a skill that says when to use it, and hooks that run it. | Repeat a decision a library makes. |
| Program | `crates/splice-cli/` | Reads the arguments, the script, and a hook's input, passes paths and texts between the libraries, runs the command under `try`, prints, and exits. | Decide what an edit does or which command is blocked. |
| Files | `crates/splice-files/` | Reads the files a script names, writes all of them or none, and puts them back. | Print, look at the environment or the working directory, or pick an exit code. |
| Planning | `crates/splice/` | Reads a script, plans it over a map from each path to its text, renders the diff, and judges a Bash command. | Read a file, print, or look at the environment, which the compiler refuses. |

A `Script` comes from `script::parse` alone, so no caller builds one the planner can't take. Each failure of a library is a type its caller matches on. Its text carries no `splice: ` prefix and no final line break, which the program adds.

### Files

A path resolves against the `Root` the caller hands in, an absolute directory, and texts and messages keep the path as given. Every path is resolved to its real location, a file that does not exist yet through its nearest existing directory, and that location decides which paths name one file and what is written. `Root::unconfined`, which the program makes from its working directory, reaches any location. `Root::confined` refuses a path whose location lies outside its directory with `Reason::OutsideRoot`, and does the same for a path that cannot be resolved when the part of it that was resolved lies outside. `Root::read` takes regular files alone, each up to `FILE_BYTES_MAX` and all of them together up to `SNAPSHOT_BYTES_MAX`, and refuses a symbolic link to a file that does not exist.

Before staging anything, and again once everything is staged, `Snapshot::write` resolves every path and reads every file again. It fails with `WriteFailure::Stale`, naming each file whose location, text, or permissions are no longer what was read. The second check and the renames are separate steps under no lock, so a change another process makes between them is not caught. `Written::restore` compares no text, since the command `try` runs may change the file it restores, and discards any later edit. It does require each location to still resolve to itself, as removing a temporary or a made directory does, and leaves alone and returns what a swapped directory would lead elsewhere.

### Ending a run

Every way a run ends stands in `Exit` with its code. Exit code 2 means only that `splice guard` blocks the call. Wrong arguments and a malformed script exit with 64, so a block always comes from a program that meant it, though `splice try` passes on its command's own code, 2 included. A run returns one reply, which `main` writes. The diff alone is printed earlier, before the edit, and where it can't be printed nothing is written. A message that can't be printed changes no exit code, since the code already says how the run ended.

## Talking to Claude Code

What each hook reads, answers, and does when it fails stands in `crates/splice-cli/src/hook/AGENTS.md`, with the documentation it rests on. The program accepts what the plugin of the previous release sends it, because the two don't arrive on a machine together and an open session keeps its old plugin. Each hook has a `timeout`, and the guard's says that the call goes ahead when the hook fails.

## Tests

A test is a function named `when_<operation>_then_<result>` in a module named `given_<input>`. It asserts on a returned value, a refusal's reason, or a file's contents. The tests of `error_text` and `report` read messages, because a message is what those modules produce.

- `crates/splice-files/tests/files.rs` and `crates/splice-cli/tests/cli.rs` work on real files, the second through the built program. The second also runs the example and the `splice try` command of the subagent briefing as they are written.
- `crates/splice-cli/tests/plugin.rs` holds the plugin's files to the workspace and runs each hook, which has to end within its `timeout`.
- `crates/splice-cli/tests/documents.rs` parses every script shown in the README, the skill, and the briefing. It also holds to the libraries what the briefing says of each header and of what the guard blocks and lets through.
- `crates/splice-cli/src/cli/tests.rs` finds every `splice` command in the `sh` and `bash` blocks of those three documents and fails where the program would refuse it. Output goes in a `text` block, which that test doesn't read.
- The Rust in `README.md` runs as a test of `splice`, so a block there that is not Rust names its language.

No test holds the rest of what those documents say, so read them again when what they describe changes.

When `guard` changes, give the old and the new program every Bash command in this machine's Claude Code transcripts, as hook JSON through `splice guard`, and read each verdict that differs. The unit tests alone don't show what a change blocks in real use.

The README's measured outcome comes from the same transcripts: every Bash call whose command runs `splice` with a script, joined to its result. Count refusals by the `splice:` lines in the result other than the `written to` line, never by the harness's error flag, which a trailing `echo $?` or a command after `;` hides them from. Count again when the README's number is touched.

## Releases

Raise the version in the root `Cargo.toml` and in `plugin.json` together, and run `just run --version` so that `Cargo.lock` follows. Merging a raised version to `main` releases it, so merge one only once the user has said so.

A release waits for the checks, then carries a ready-built program for each of the two Linux processors. The archives are named by target alone, which `install.sh` depends on.
