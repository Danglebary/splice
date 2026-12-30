# splice

Applies a script of literal, count-checked edits to text files, all of them or none.

Coding agents edit files through one-off scripts: `sed -i`, `perl -0pi`, a `python3 - <<EOF` that reads, replaces, and writes, `jq > tmp && mv`. They do it to batch several edits into one call and to chain the edit with the test that checks it. The scripts fail in the same handful of ways: a `|` delimiter turned into regex alternation by Rust closures, a `\n` pattern `sed` never matches and never reports, an apostrophe workaround written into the source, a line number one off, a substitution that changed a line it was not meant to, and an interpreter missing from the machine. A review of about 1,100 such edits in real Claude Code sessions found about one in ten errored, did nothing, or changed the wrong thing.

splice is the tool those scripts were trying to be. It reads an edit script on stdin, matches literal text line by line, checks how many times each hunk matched, and writes every file or none. On success it prints one line counting the hunks and the files it wrote. A Claude Code plugin in this repository adds a skill that teaches agents the script, a hook that blocks the one-off editors, a hook that tells each subagent how to use splice, and a check that the program is there.

Measured the same way over the 211 splice calls in my personal homelab server's Claude Code sessions through 2026-10-10: 25 (12%) were refused, every refusal was correct and named the fix, every refused edit landed on the next attempt, and none of the 186 edits that landed changed text beyond what its hunk declared. The failure rate is the same; the failures are loud, happen before anything is written, and are the agent's to correct from the message.

## Use

```bash
splice <<'EOF' && cargo test
=== src/lib.rs
@@
 fn render(row: &Row) -> String {
-    format!("{}", row.label)
+    format!("{} ({})", row.label, row.id)
 }
=== src/main.rs
@@ line 212
-    let limit = 50;
+    let limit = LIMIT_ROWS_MAX;
EOF
```

Every hunk line opens with its marker: a space for a context line, `-` for a removed one, `+` for an added one, and `~` alone for any run of lines. A line holding only its marker is a blank line of that kind. The header after `@@` declares the match:

| Header | Meaning |
| --- | --- |
| `@@` | exactly one match |
| `@@ all` | one match or more, each one changed |
| `@@ count N` | exactly N matches |
| `@@ line N` | the match starts at line N |
| `@@ inline [all\|count N]` | `-` lines join into text found anywhere, mid-line included; `+` lines into what replaces it |
| `@@ regex [all\|count N]` | `-` lines join into one regex, `+` lines into its replacement (`$1`, `${name}`, `$$`) |
| `@@ append [jsonl]` | `+` lines added at the end; `jsonl` checks each line is JSON |
| `@@ create` | `+` lines written to a file that does not exist yet |
| `@@ final newline` | ends the last line of a file that lacks a final newline |

`splice try` applies a script, runs a command, and restores every file afterwards; `--expect-fail` turns a failing command into exit 0, for a mutation test. `splice --help` prints the whole grammar, and the Claude Code skill shows the patterns. The program runs on Linux.

## Install

The program, from the latest release (Linux, x86_64 and aarch64):

```sh
curl --proto '=https' --tlsv1.2 -sSf https://raw.githubusercontent.com/Danglebary/splice/main/install.sh | sh
```

It installs to `~/.local/bin`, or to `$SPLICE_INSTALL_DIR`. With Nix or with cargo:

```sh
nix profile install github:Danglebary/splice
cargo install --locked --git https://github.com/Danglebary/splice splice-cli
```

The Claude Code plugin, which needs the program on the `PATH`:

```text
/plugin marketplace add Danglebary/splice
/plugin install splice@splice
```

One hook runs `splice guard` before every Bash call. Another runs `splice brief` as each subagent starts and adds a short guide to the subagent's context, since a subagent may load neither the skill nor your instruction files. Where the program is missing or older than the plugin, a message at the start of a session says which version to install.

## Use it from Rust

The program is a thin layer over two libraries, and another program can call them the same way. `splice` parses a script and plans it against text, and does no IO. `splice-files` reads the files, writes all of them or none, and restores them. Neither knows of the other, so the planning is usable alone over text from anywhere.

Depend on them at the tag of the release you want:

```toml
[dependencies]
splice = { git = "https://github.com/Danglebary/splice", tag = "v…" }
splice-files = { git = "https://github.com/Danglebary/splice", tag = "v…" }
```

```rust
use std::error::Error;
use std::path::Path;

use splice::script;
use splice_files::Root;

fn edit(directory: &Path, text: &str) -> Result<String, Box<dyn Error>> {
    let root = Root::confined(directory)?;
    let script = script::parse(text)?;
    let snapshot = root.read(script.paths())?;
    let plan = script.plan(&snapshot.texts())?;
    snapshot.write(&plan.texts())?;
    Ok(plan.diff())
}
```

A confined root refuses every path whose real location lies outside the directory, symbolic links included; `Root::unconfined` takes any path. Both take an absolute directory. Every failure is a type to match on, and its text says what to correct, so it can go back to an agent as it stands. `write` returns a `Written`, whose `restore` puts every file back.

splice takes no lock. A file that changed after it was read is refused, up to the moment before the files are replaced; another process writing in that last moment can still lose its edit, and one swapping a directory for a link can still lead a write outside a confined root.

## Exit status

| Code | Meaning |
| --- | --- |
| 0 | every file written |
| 1 | a hunk did not match as declared, a path is no file splice edits, or a file changed while splice ran; nothing written |
| 2 | `splice guard` blocks the command |
| 3 | reading or writing a file failed, or the diff, the help, or the briefing could not be printed; stderr names any file left changed |
| 64 | the script or the arguments are malformed; nothing written |

`splice try` exits with the command's own status, or under `--expect-fail` with 0 when the command failed and 4 when it passed. An interrupted `splice try` exits with 128 plus the signal's number, whatever the command did.

`splice guard` exits with 0 when it lets the command through, and with 1 when it can't read what the hook sent, after which Claude Code runs the command.

## Development

`just check` runs every check: the format, the lints, the tests, Claude Code's plugin validator, and a build of the package. It needs `just`, Nix with flakes turned on, and `claude` on the `PATH`. Everything else comes from the flake, whose shell the recipes enter themselves where they need it.

## License

Licensed under either of the [Apache License, Version 2.0](LICENSE-APACHE) or the [MIT license](LICENSE-MIT), at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
