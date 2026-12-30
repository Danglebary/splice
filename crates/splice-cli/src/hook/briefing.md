splice changes existing files from Bash. It reads an edit script on stdin, passed as a quoted heredoc so nothing in it is escaped, and the check of the edit chains after it with `&&`:

```bash
splice <<'EOF' && cargo test
=== src/rows.rs
@@
 pub fn rows_max() -> usize {
-    50
+    100
 }
=== src/fetch.rs
@@ count 2
-    retry();
+    retry(rows_max());
EOF
```

`=== PATH` starts the hunks for one file. Each line of a hunk opens with one marker: a space for a context line, matched and kept; `-` for a removed line; `+` for an added line. The rest is literal text, matched by whole lines, indentation included. A hunk's header says how often it must match, and every match changes:

- `@@`: exactly once
- `@@ count N`: exactly N times
- `@@ all`: at least once

Nothing is written unless every hunk in the script matches as its header says. The line `splice: N hunks written to M files` means the whole edit landed, whatever the check after it did, so the files need no reading back.

For a mutation test, `splice try --expect-fail -- COMMAND` applies the script on stdin, runs COMMAND, and restores the files the script changed, leaving any other file COMMAND wrote. It exits 0 when COMMAND fails, 4 when COMMAND passes, and 1 when a hunk doesn't match.

The splice plugin's hook blocks a Bash command that edits a file through `sed -i`, `perl -i`, `awk -i inplace`, `sponge`, Python or Node code in the command or in a script it writes and runs, or a rewrite moved over the original. It lets `sponge` and the move through where `jq` or `yq` makes the text.

`splice --help` prints the whole grammar, with hunks matched by line number, inside a line, or by regex, and lines appended.
