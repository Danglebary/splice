pub const ADDITIONAL_CONTEXT_CHARACTERS_MAX: usize = 10_000;

const SUBAGENT_START_EVENT: &str = "SubagentStart";

/// # Panics
///
/// When `context` is empty, or longer than `ADDITIONAL_CONTEXT_CHARACTERS_MAX`.
#[must_use]
pub fn hook_output(context: &str) -> String {
    assert!(
        !context.is_empty(),
        "a SubagentStart hook adds some context"
    );
    let characters = context.chars().count();
    assert!(
        characters <= ADDITIONAL_CONTEXT_CHARACTERS_MAX,
        "the context runs to {characters} characters, past what Claude Code adds whole"
    );
    let output = serde_json::json!({
        "hookSpecificOutput": {
            "hookEventName": SUBAGENT_START_EVENT,
            "additionalContext": context,
        }
    });
    let line = output.to_string();
    assert!(!line.contains('\n'), "the output is one line of JSON");
    format!("{line}\n")
}

#[cfg(test)]
mod tests;
