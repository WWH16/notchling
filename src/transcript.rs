//! Reads the end of a Claude Code session's transcript to see a turn the user
//! interrupted. Claude Code runs no hook then, not even Stop.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{Duration, SystemTime};

use chrono::DateTime;
use serde::Deserialize;
use serde_json::Value;

/// How much of a transcript's end is read. After an interrupt, only a few small
/// bookkeeping rows follow its marker until the next prompt.
const TAIL_BYTES: u64 = 64 * 1024;

/// The start of the message Claude Code logs when the user interrupts a turn; " for tool
/// use" follows when a tool was running.
const INTERRUPT_MARKER: &str = "[Request interrupted by user";

/// One transcript row, with the fields read here.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Row {
    #[serde(rename = "type")]
    kind: String,
    is_sidechain: bool,
    timestamp: String,
    message: Value,
}

/// How long ago the user interrupted the turn the transcript at `path` ends with, or
/// `None` when it ends otherwise or cannot be read.
pub fn interrupted_ago(path: &Path) -> Option<Duration> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES)))
        .ok()?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).ok()?;
    let at = interrupted_at(&tail)?;
    // A timestamp ahead of the clock counts as just now.
    Some(SystemTime::now().duration_since(at).unwrap_or_default())
}

/// When the last message in `tail` was logged, if it is an interrupt. A first line cut
/// short by the seek does not parse and is skipped.
fn interrupted_at(tail: &[u8]) -> Option<SystemTime> {
    let last = tail
        .split(|&byte| byte == b'\n')
        .rev()
        .filter_map(|line| serde_json::from_slice::<Row>(line).ok())
        .find(|row| matches!(row.kind.as_str(), "user" | "assistant") && !row.is_sidechain)?;
    if last.kind != "user" || !is_interrupt(&last.message["content"]) {
        return None;
    }
    DateTime::parse_from_rfc3339(&last.timestamp)
        .ok()
        .map(SystemTime::from)
}

fn is_interrupt(content: &Value) -> bool {
    let marked = |text: &str| text.starts_with(INTERRUPT_MARKER);
    match content {
        Value::String(text) => marked(text),
        Value::Array(items) => items
            .iter()
            .any(|item| item["text"].as_str().is_some_and(marked)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASSISTANT: &str = r#"{"type":"assistant","isSidechain":false,"timestamp":"2026-01-02T03:04:00Z","message":{"role":"assistant","content":[{"type":"text","text":"Working on it"}]}}"#;
    const INTERRUPT: &str = r#"{"type":"user","isSidechain":false,"timestamp":"2026-01-02T03:04:05Z","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]}}"#;
    const TOOL_INTERRUPT: &str = r#"{"type":"user","isSidechain":false,"timestamp":"2026-01-02T03:04:05Z","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]}}"#;
    const PROMPT: &str = r#"{"type":"user","isSidechain":false,"timestamp":"2026-01-02T03:05:00Z","message":{"role":"user","content":"carry on"}}"#;
    const SIDECHAIN: &str = r#"{"type":"assistant","isSidechain":true,"timestamp":"2026-01-02T03:04:06Z","message":{"role":"assistant","content":[{"type":"text","text":"Subagent"}]}}"#;
    const BOOKKEEPING: &str = r#"{"type":"queue-operation","timestamp":"2026-01-02T03:04:07Z"}"#;

    fn read(rows: &[&str]) -> Option<SystemTime> {
        interrupted_at(rows.join("\n").as_bytes())
    }

    #[test]
    fn an_interrupt_is_the_last_message_past_bookkeeping_rows() {
        let at = DateTime::parse_from_rfc3339("2026-01-02T03:04:05Z").map(SystemTime::from);
        let cut = r#"ssistant","content":[]}}"#;
        for interrupt in [INTERRUPT, TOOL_INTERRUPT] {
            let rows = [cut, ASSISTANT, interrupt, SIDECHAIN, BOOKKEEPING, ""];
            assert_eq!(read(&rows), at.ok(), "{interrupt}");
        }
    }

    #[test]
    fn a_turn_that_went_on_is_not_interrupted() {
        assert_eq!(read(&[INTERRUPT, BOOKKEEPING, PROMPT, BOOKKEEPING]), None);
        assert_eq!(read(&[PROMPT, ASSISTANT]), None);
        assert_eq!(read(&[BOOKKEEPING]), None);
    }
}
