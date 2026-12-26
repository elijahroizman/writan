//! Living Documents asks Claude Haiku which statements in a document report which cells, and how each
//! reads for other values (`src/links/haiku.ts`). It goes through the person's own Claude Code,
//! signed in as they are.
//!
//! The page sends only the text and numbers. The instructions, the shape of the answer and the
//! command line are fixed here: no tools, no MCP servers, none of their settings, hooks or
//! CLAUDE.md, and no saved session. So text in a document that reads like an instruction can at worst
//! give a bad answer, which the page checks before using it.

use std::time::Duration;

const PROMPT: &str = include_str!("living/prompt.md");
const SCHEMA: &str = include_str!("living/schema.json");

/// More than the largest question the page puts together.
const MAX_INPUT: usize = 1024 * 1024;

/// The links Haiku found, as JSON (`living/schema.json`). An error is `not-installed` or what
/// Claude Code said, such as that it isn't signed in.
#[tauri::command]
pub async fn living_connect(input: String) -> Result<String, String> {
    if input.len() > MAX_INPUT {
        return Err("That's too much text at once.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let args = [
            "-p",
            "--safe-mode",
            "--strict-mcp-config",
            "--no-session-persistence",
            "--model",
            "haiku",
            "--effort",
            "medium",
            "--output-format",
            "json",
            "--system-prompt",
            PROMPT,
            "--json-schema",
            SCHEMA,
            "--tools",
            "",
        ];
        read(&crate::agent_launch::answer(
            "claude",
            &args,
            input,
            Duration::from_secs(180),
        )?)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The answer in what `claude --output-format json` printed.
fn read(out: &[u8]) -> Result<String, String> {
    let reply: serde_json::Value =
        serde_json::from_slice(out).map_err(|_| "Claude Code gave no answer.".to_owned())?;
    let failed = reply["is_error"].as_bool().unwrap_or(false);
    match reply.get("structured_output") {
        Some(answer) if !failed => Ok(answer.to_string()),
        _ => Err(reply["result"]
            .as_str()
            .filter(|r| !r.is_empty())
            .unwrap_or("Claude Code gave no answer.")
            .to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_an_answer_and_says_what_went_wrong() {
        let ok = br#"{"is_error":false,"result":"","structured_output":{"links":[]}}"#;
        assert_eq!(read(ok).unwrap(), r#"{"links":[]}"#);
        let signed_out = br#"{"is_error":true,"result":"Not logged in"}"#;
        assert_eq!(read(signed_out).unwrap_err(), "Not logged in");
        assert!(read(b"").is_err());
    }

    #[test]
    fn the_schema_is_json() {
        serde_json::from_str::<serde_json::Value>(SCHEMA).unwrap();
    }
}
