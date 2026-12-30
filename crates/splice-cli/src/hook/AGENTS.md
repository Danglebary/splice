# How splice talks to Claude Code's hooks

`hook` reads what Claude Code sends a command hook and writes what it reads back. The plugin declares two hooks in `claude-code/splice/hooks/hooks.json` that run the program: `splice guard` before each Bash call, and `splice brief` as each subagent starts. A subagent may load no instruction files and list no skills, so the second is what tells every one of them about splice.

What Claude Code does with a hook is documented at <https://code.claude.com/docs/en/hooks>, where Code Mode differs at <https://code.claude.com/docs/en/code-mode>, and where a plugin declares hooks at <https://code.claude.com/docs/en/plugins-reference>, all read on 2026-12-30. Neither hook needs authentication or configuration, only a `splice` program on the `PATH`.

## `splice guard`, before each Bash call

- **Input:** one JSON object on standard input. `hook_input` reads `tool_name` and, for `Bash`, `tool_input.command`, and nothing else.
- **Answer:** exit code 0 lets the call go ahead. Exit code 2 blocks it, and Claude reads standard error as the reason. After any other code the call goes ahead and the user sees an error, so a change in what Claude Code sends never stops every Bash call.
- **Failure:** the call goes ahead where the program is missing or outlives the hook's `timeout`. In a session that uses Code Mode, a `PreToolUse` hook that runs out of time blocks the call unless its `onFailure` is `"continue"`, so the guard's is.
- **Verdict:** `splice::guard::verdict`, in the library, takes the command and decides. It is narrow on purpose: editors in place, file writes in an interpreter's own code (its quoted words, a heredoc fed to it, or a heredoc written to the file it runs), a heredoc that is a script carrying either, and a rewrite moved over a file the command line also names, unless `jq` or `yq` made it. Widen it only against real commands, as `AGENTS.md` at the root says.

## `splice brief`, as each subagent starts

- **When:** as a subagent is spawned, when one is resumed, and each time an in-process teammate handles a new message. On a repeat, Claude Code adds the context only where the subagent's own no longer holds it, so the same text is added once. For the built-in `web-fetch` subagent it runs this event's hooks from managed settings only, so that one gets no briefing.
- **Input:** one JSON object that names the subagent. It stays unread, since every subagent gets the same context.
- **Answer:** `{"hookSpecificOutput":{"hookEventName":"SubagentStart","additionalContext":"..."}}` alone on standard output, with exit code 0. Claude Code adds the context at the start of the subagent's conversation. It saves a context past 10,000 characters to a file and shows a preview, so `hook_output` crashes on a longer one.
- **Failure:** the subagent starts without the briefing. No exit code can stop it.

The page advises writing added context as statements of fact, since text that reads as a system's orders can set off Claude's defenses against prompt injection, so the briefing says what splice does and gives no orders. When `guard` starts blocking a new kind of edit, add it to the briefing and to the cases that hold the briefing's list to `guard::verdict`, because those tests can't see an edit it leaves out.

## `hooks/check-binary.sh`, as a session starts

The third hook runs no `splice` command of its own. It compares what `splice --version` prints with the plugin's version, and tells the user in a `systemMessage` when the program is missing, fails, or is older. It is a script because it has to run where the program can't.
