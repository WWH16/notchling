//! Reads the end of a Claude Code session's transcript to see how its last turn ended: the
//! user interrupted it, for which Claude Code runs no hook, not even Stop, or a usage limit
//! stopped it, for which the hook does not say when the limit resets.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::Value;

/// How much of a transcript's end is read. Once a turn is over, only a few small
/// bookkeeping rows follow its last message until the next prompt.
const TAIL_BYTES: u64 = 64 * 1024;

/// The start of the message Claude Code logs when the user interrupts a turn; " for tool
/// use" follows when a tool was running.
const INTERRUPT_MARKER: &str = "[Request interrupted by user";

/// The start of the notice Claude Code logs in a terminal when the user cancels its own wait
/// for a limit to reset. Nothing goes on then until the user says so.
const CANCEL_MARKER: &str = "Automatic continue cancelled";

/// How [`Row::entrypoint`] starts for a session that a script runs, such as "sdk-cli".
const SCRIPT_PREFIX: &str = "sdk";

/// One transcript row, with the fields read here.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Row {
    #[serde(rename = "type")]
    kind: String,
    is_sidechain: bool,
    timestamp: String,
    message: Value,
    /// The text of a notice; a message has its own in `message`.
    content: Value,
    is_api_error_message: bool,
    /// The usage limit an API error is about.
    quota_limits: Value,
    /// What runs the session, such as "cli" or "claude-desktop".
    entrypoint: String,
}

impl Row {
    /// Whether this is a message of the session itself rather than of a subagent.
    fn is_message(&self) -> bool {
        matches!(self.kind.as_str(), "user" | "assistant") && !self.is_sidechain
    }

    fn is_cancel(&self) -> bool {
        let text = self.content.as_str().unwrap_or_default();
        self.kind == "system" && text.starts_with(CANCEL_MARKER)
    }
}

/// How long ago the user interrupted the turn the transcript at `path` ends with, or
/// `None` when it ends otherwise or cannot be read.
pub fn interrupted_ago(path: &Path) -> Option<Duration> {
    let at = interrupted_at(&read_tail(path)?)?;
    // A timestamp ahead of the clock counts as just now.
    Some(SystemTime::now().duration_since(at).unwrap_or_default())
}

/// When the usage limit resets that stopped the turn the transcript at `path` ends with.
/// `None` when it ends otherwise or cannot be read, when nobody knows, as for a server that
/// is only busy, and once the user cancelled Claude Code's own wait for it. `None` too for
/// a script's session: a hook that waits would keep it, and so the script, from ending.
pub fn limit_resets_at(path: &Path) -> Option<DateTime<Utc>> {
    resets_at(&read_tail(path)?)
}

fn read_tail(path: &Path) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES)))
        .ok()?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).ok()?;
    Some(tail)
}

/// The rows of `tail`, the last one first. A first line cut short by the seek does not
/// parse and is skipped.
fn rows(tail: &[u8]) -> impl Iterator<Item = Row> {
    tail.split(|&byte| byte == b'\n')
        .rev()
        .filter_map(|line| serde_json::from_slice(line).ok())
}

/// [`limit_resets_at`] for the transcript that ends with `tail`.
fn resets_at(tail: &[u8]) -> Option<DateTime<Utc>> {
    let last = rows(tail).find(|row| row.is_message() || row.is_cancel())?;
    let seconds = last.quota_limits["resetsAt"]
        .as_i64()
        .filter(|_| last.is_api_error_message && !last.entrypoint.starts_with(SCRIPT_PREFIX))?;
    DateTime::from_timestamp(seconds, 0)
}

/// When the last message in `tail` was logged, if it is an interrupt.
fn interrupted_at(tail: &[u8]) -> Option<SystemTime> {
    let last = rows(tail).find(Row::is_message)?;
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
    const LIMIT: &str = r#"{"type":"assistant","isSidechain":false,"timestamp":"2026-01-02T03:06:00Z","message":{"role":"assistant","content":[{"type":"text","text":"You've hit your 5-hour limit"}]},"error":"rate_limit","isApiErrorMessage":true,"quotaLimits":{"status":"rejected","resetsAt":1767330000,"rateLimitType":"five_hour"}}"#;
    const BUSY: &str = r#"{"type":"assistant","isSidechain":false,"timestamp":"2026-01-02T03:06:00Z","message":{"role":"assistant","content":[{"type":"text","text":"Try again in a moment"}]},"error":"rate_limit","isApiErrorMessage":true}"#;
    const OWN_WAIT: &str = r#"{"type":"system","subtype":"informational","content":"Usage limit reached \u00b7 set to continue automatically at 5:00am"}"#;
    const CANCEL: &str = r#"{"type":"system","subtype":"informational","content":"Automatic continue cancelled \u00b7 /rate-limit-options to wait again"}"#;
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
    fn a_limit_says_when_it_resets_until_the_session_goes_on_or_is_to_rest() {
        let read = |rows: &[&str]| resets_at(rows.join("\n").as_bytes());
        let at = DateTime::from_timestamp(1_767_330_000, 0);
        assert_eq!(read(&[PROMPT, LIMIT]), at);
        assert_eq!(read(&[LIMIT, OWN_WAIT, BOOKKEEPING, SIDECHAIN, ""]), at);

        assert_eq!(read(&[LIMIT, OWN_WAIT, BOOKKEEPING, CANCEL]), None);
        assert_eq!(read(&[LIMIT, OWN_WAIT, CANCEL, PROMPT, LIMIT]), at, "anew");
        assert_eq!(read(&[LIMIT, BOOKKEEPING, PROMPT]), None, "went on");
        assert_eq!(read(&[LIMIT, PROMPT, ASSISTANT]), None, "went on");
        assert_eq!(read(&[PROMPT, BUSY]), None, "no usage limit");
        let run_by =
            |entrypoint| LIMIT.replacen('{', &format!(r#"{{"entrypoint":"{entrypoint}","#), 1);
        assert_eq!(read(&[&run_by("claude-desktop")]), at);
        assert_eq!(read(&[&run_by("sdk-cli")]), None, "a script");
        assert_eq!(read(&[BOOKKEEPING]), None);
    }

    #[test]
    fn a_turn_that_went_on_is_not_interrupted() {
        assert_eq!(read(&[INTERRUPT, BOOKKEEPING, PROMPT, BOOKKEEPING]), None);
        assert_eq!(read(&[PROMPT, ASSISTANT]), None);
        assert_eq!(read(&[BOOKKEEPING]), None);
    }
}
