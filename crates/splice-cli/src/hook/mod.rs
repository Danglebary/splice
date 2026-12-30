pub const BRIEFING: &str = include_str!("briefing.md");

pub const ADDITIONAL_CONTEXT_CHARACTERS_MAX: usize = 10_000;

const SUBAGENT_START_EVENT: &str = "SubagentStart";

#[derive(Debug, PartialEq, Eq)]
pub enum HookInput {
    Bash(String),
    OtherTool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum HookInputFault {
    NotJson(String),
    NoToolName,
    NoCommand,
}

/// # Errors
///
/// Returns the fault when the input is not JSON or lacks the fields a Bash call carries.
pub fn hook_input(input: &[u8]) -> Result<HookInput, HookInputFault> {
    let value: serde_json::Value = serde_json::from_slice(input)
        .map_err(|error| HookInputFault::NotJson(error.to_string()))?;
    let Some(tool) = value.get("tool_name").and_then(serde_json::Value::as_str) else {
        return Err(HookInputFault::NoToolName);
    };
    if tool != "Bash" {
        return Ok(HookInput::OtherTool);
    }
    let command = value
        .get("tool_input")
        .and_then(|tool_input| tool_input.get("command"));
    match command.and_then(serde_json::Value::as_str) {
        Some(command) => Ok(HookInput::Bash(command.to_owned())),
        None => Err(HookInputFault::NoCommand),
    }
}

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
