# The Claude Code `SubagentStart` hook contract

`brief` integrates with Claude Code's command hooks: `splice brief` is the `SubagentStart` hook the plugin declares in `claude-code/splice/hooks/hooks.json`, with no matcher, so it runs for every agent type. A subagent may load no instruction files and list no skills, so this hook is what tells every one of them about splice.

## The API

- Documentation: <https://code.claude.com/docs/en/hooks> (the `SubagentStart` event, its input, `hookSpecificOutput.additionalContext`, the cap on that string, and exit codes) — checked 2026-12-28.
- When it runs: as a subagent is spawned, when one is resumed, and each time an in-process teammate handles a new message. On a repeat, Claude Code adds the context only where the subagent's own no longer holds it, so the same text every time is added once. For the built-in `web-fetch` subagent, Claude Code runs this event's hooks from managed settings only, so that one gets no briefing.
- Input: one JSON object on stdin, naming the subagent in `agent_id` and `agent_type`. `splice brief` leaves it unread, since every subagent gets the same context.
- Output: on exit 0, stdout holding nothing but `{"hookSpecificOutput":{"hookEventName":"SubagentStart","additionalContext":"..."}}`, whose context Claude Code adds at the start of the subagent's conversation, before its first prompt. A context past 10,000 characters is saved to a file and replaced by its path and a preview of up to 2,000 characters, so `hook_output` crashes on one longer than `ADDITIONAL_CONTEXT_CHARACTERS_MAX`.
- Failure: the hook cannot block a subagent's start. On any failure the subagent goes on without the briefing, and exit 2 shows its stderr to the user alone, in the subagent's transcript.
- Auth and configuration: none. The hook needs a `splice` binary on `PATH` that has the `brief` command; an older one refuses `brief` as an unknown argument with exit 2.

## Using it from the rest of the code

`hook_output` is pure and takes the context; `report::SUBAGENT_BRIEF` is that context; `main.rs` prints the one made from the other and exits 0. The hooks page advises writing added context as statements of fact, since text that reads as a system's orders can set off Claude's defenses against prompt injection, so the briefing says what splice does and gives no orders. When `guard` starts blocking a new kind of edit, add it to the briefing and to the cases in `crates/splice-cli/tests/documents.rs`: they hold each edit the briefing lists to `guard::verdict`, and can't see one it leaves out.
