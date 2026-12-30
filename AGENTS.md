# splice

A static Rust binary that applies literal, count-checked edit scripts to text files, and a Claude Code plugin (a skill and two hooks) that routes agents to it. `README.md` says what it is for; `splice --help`, generated from `crates/splice-cli/src/report/mod.rs`, is the grammar.

This file states only what is specific to this repository.

## Running things

`just check` is the gate and must stay green: the format, the lints, the tests, Claude Code's plugin validator, and a build of the package that Nix installs. It takes `claude` from the `PATH` and everything else from the flake, whose shell a recipe enters by itself where it needs it. `just run <arguments>` runs the binary from the tree, and `just format` writes the format that the gate checks. Nix reads only files that git tracks, so `git add` a new file before running the gate.

`just bench` runs the criterion benchmarks in each package's `benches/`, which stand outside the gate because wall-clock timings vary between runs; `cargo clippy --all-targets` compiles them, so the gate still holds them to the lint table. Each case checks the outcome it declares before it is timed, and the cases that measure scaling count throughput in lines, so linear work holds its lines per second as the input grows. To compare a change, record `just bench -- --save-baseline before` on the parent commit and run `just bench -- --baseline before` on the change. The recipe fixes glibc's malloc thresholds, so an in-process case times its own work rather than page faults that come and go with the allocator's history; a bare `cargo bench` leaves them adjusting, and its numbers do not compare with the recipe's. `crates/splice-cli/benches/process.rs` spawns the built binary under the allocator's defaults, so its timings include starting the process, piping stdin, and the edit's fsync, which the in-process benches leave out.

`just profile <bench> <filter>` records the cases the filter matches under samply through [tally](https://github.com/Danglebary/tally), which prints each function's share of the samples as the leaf of the stack and anywhere on it; the bench is built with the `profiling` profile so frames carry names, and linked with a GNU build-id on Linux so samply finds them. `just profile-view <bench>` opens the recording in the browser. Both run in the flake's `profile` shell, which alone holds samply and tally, so the gate builds neither. On Linux samply needs `kernel.perf_event_paranoid` at 1 or lower, and on a host of many CPUs `kernel.perf_event_mlock_kb` at 1028 or more, because it maps a 1,028 KiB ring buffer per CPU and the kernel counts what exceeds that setting against the user's mlock limit; short of the first it refuses to record, and short of the second it fails with `mmap failed`.

The toolchain is pinned once, in `rust-toolchain.toml`, which the flake reads, and rustup where CI builds the released programs.

CI runs `just check` too. The flake's package compiles from the file set `flake.nix` lists, `Cargo.toml`, `Cargo.lock`, and `crates`, so a file the build reads from anywhere else joins that set.

## Shape

The repository is a cargo workspace of three packages. The root `Cargo.toml` holds what they share: the version, the dependencies, the lint table, and the profiles.

`crates/splice` is the library `splice`, which does no IO, since the compiler gives its own code no standard library: the script grammar (`script`), matching and splicing one file's text and planning a whole script over a map from each path to its text (`plan`), the diff (`diff`, inside the crate), the verdict on a Bash command that may edit a file another way (`guard`), and the text of its errors, their `Display` (`error_text`). A `Script` comes from `script::parse` alone, so no caller builds one the planner cannot take.

`crates/splice-files` is the library `splice_files`, on the standard library alone: `Root::read` takes paths and returns a `Snapshot` or what stopped it, `Snapshot::write` replaces every file or none and reads each back, and `Written::restore` puts every file back and removes the files and directories the write made. It prints nothing, reads neither the environment nor the working directory, and picks no exit code; each failure is a type a caller matches on, its `Display` in `error_text`.

A path resolves against the `Root` the caller hands in, an absolute directory, and texts and messages keep the path as given. Every path is resolved to its real location, a file that does not exist yet through its nearest existing directory, and that location decides which paths name one file and what is written. `Root::unconfined`, which the program makes from its working directory, reaches any location; `Root::confined` refuses a path whose location lies outside its directory with `Reason::OutsideRoot`, and does the same for a path that cannot be resolved when the part of it that was resolved lies outside. `Root::read` takes regular files alone, each up to `FILE_BYTES_MAX` and all of them together up to `SNAPSHOT_BYTES_MAX`, and refuses a symbolic link to a file that does not exist.

Before staging anything, and again once everything is staged, `Snapshot::write` resolves every path and reads every file again, and fails with `WriteFailure::Stale`, naming each file whose location, text, or permissions are no longer what was read, which the program exits 1 for. The second check and the renames are separate steps under no lock, so a change another process makes between them is not caught. `Written::restore` compares no text, since the command `try` runs may change the file it restores, and discards any later edit; it does require each location to still resolve to itself, as removing a temporary or a made directory does, and leaves alone and returns what a swapped directory would lead elsewhere.

`splice` and `splice-files` know nothing of each other: only paths and text pass between them, through the program using both. The text of either's errors carries no `splice: ` prefix and no trailing newline.

`crates/splice-cli` is the program: the library `splice_cli`, which its tests and benches import, and the binary `splice`. The library does no IO: the argument grammar (`cli`), what Claude Code's hooks send and are answered (`hook`), the messages the program prints (`report`), which wrap the text of both libraries' errors and hold the briefing `hook` carries, and the exit codes with the mapping from a command's end to one (`exit_code`). `src/main.rs` is the shell: it reads the script, hands the paths and texts between the two libraries, prints, runs the command under `try`, and picks the exit code.

A new decision goes in a library with a unit test; `main.rs` holds wiring, which `crates/splice-cli/tests/cli.rs` covers against real files, as `crates/splice-files/tests/files.rs` covers `splice_files`.

The lint table denies `unwrap`, `expect`, `panic!`, indexing, slicing, string slicing, `as` casts, and unchecked arithmetic. A programmer error crashes through `assert!` or `unreachable!` with a message; arithmetic goes through `checked_*` with a `let ... else { unreachable!(..) }`, and slicing through `.get(..)`.

## Tests

A test is a function named `when_<operation>_then_<result>` in a module named `given_<input>`. Each case asserts on a returned value, a refusal's reason, or a file's contents; the `error_text` and `report` tests read messages because a message is what those modules produce.

`crates/splice-cli/tests/documents.rs` holds the plugin manifest's version equal to the workspace's, parses every script example in the skill, the README, and the subagent briefing, and checks that each event in the plugin's `hooks.json` runs the command that answers it. It also reads three things out of the briefing's text and holds them to the libraries: how often each header it lists must match, the edits it says the guard blocks, and those it says the guard lets through. `crates/splice-cli/tests/cli.rs` runs the briefing's example and its `splice try` command as written, and checks the line and the exit codes it names. The rest of the briefing's prose, and all of the skill's and the README's, no test holds, so read it again when what it describes changes. The Rust in `README.md` compiles as a doctest of `splice_cli`, so a block there that is not Rust names its language.

The guard's verdict was checked against every Bash command in this machine's Claude Code transcripts; when `guard` changes, rerun that check rather than trusting the unit rows alone: feed each command through `splice guard` as hook JSON and read what it blocks.

The README's measured outcome comes from the same transcripts: every Bash call whose command runs `splice` with a script, joined to its result. Count refusals by the `splice:` lines in the result text other than the `written to` line a script that landed prints, never by the harness's error flag, which a trailing `echo $?` or a `;`-chained command hides them from. Redo the count when the README's number is touched.

## Releases

Raise `version` under `[workspace.package]` in `Cargo.toml` and in `claude-code/splice/.claude-plugin/plugin.json` together and merge to `main`. Once the checks pass on `main`, `.github/workflows/ci.yml` publishes a release when the version has none yet, and builds nothing otherwise. Archives are named by target alone, which `install.sh` depends on.
