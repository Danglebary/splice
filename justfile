set positional-arguments

tool := "splice"
in_shell := if env("TOOL_SHELL", "") == tool { "" } else { "nix develop --command" }
in_profile_shell := "nix develop .#profile --command"
profile_seconds := "5"
malloc_tunables := "glibc.malloc.mmap_threshold=33554432:glibc.malloc.trim_threshold=268435456"

# Run every check, as CI does.
check: check-rust check-plugin check-package

# Check the format, the lints, and the tests.
check-rust:
    {{in_shell}} cargo fmt --all --check
    {{in_shell}} cargo clippy --locked --all-targets -- -D warnings
    {{in_shell}} cargo test --locked

# Validate the marketplace and the plugin, with the `claude` on PATH.
check-plugin:
    claude plugin validate --strict .
    claude plugin validate --strict claude-code/{{tool}}

# Build the package that Nix installs, and run it.
check-package:
    nix run . -- --version

# Run the binary from the tree.
run *ARGS:
    @{{in_shell}} cargo run --quiet -- "$@"

# Write the format that the gate checks.
format:
    {{in_shell}} cargo fmt --all

# Time the benchmarks: `just bench -- --save-baseline before`.
bench *ARGS:
    @{{in_shell}} env "GLIBC_TUNABLES={{malloc_tunables}}" cargo bench --locked "$@"

# Print where the time of one benchmark goes: `just profile plan elision-to-absent-line/120001`.
profile BENCH FILTER:
    {{in_profile_shell}} env "GLIBC_TUNABLES={{malloc_tunables}}" cargo bench --locked --profile profiling --bench "$1" --config "target.'cfg(target_os = \"linux\")'.rustflags = ['-C', 'link-arg=-Wl,--build-id']" --config "target.'cfg(all())'.runner = ['tally', 'record', '--output', '{{justfile_directory()}}/target/profiling/$1.json', '--']" -- --profile-time {{profile_seconds}} "$2"

# Open the last recording of a benchmark in the browser.
profile-view BENCH:
    {{in_profile_shell}} samply load "target/profiling/$1.json"
