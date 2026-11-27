//! `notchling --gemini-hook`: Gemini CLI's stdin/stdout hook bridge.
//!
//! Gemini defaults to continuing when a hook fails. A tool request therefore gets an
//! explicit denial if the notch is unavailable, the user times out, or the pipe fails.

use std::io::{self, BufReader, Read};
use std::path::Path;
use std::sync::mpsc;
use std::thread;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::config::Config;
use crate::pipe;
use crate::process;
use crate::protocol::{self, Agent, Decision, Event, Origin};

/// Largest stdin payload accepted from Gemini CLI.
const MAX_INPUT_BYTES: u64 = 4 * 1024 * 1024;

/// Message Gemini receives when a tool request could not be answered on the notch.
const UNAVAILABLE: &str = "Notchling did not respond. Run Notchling and retry this tool.";

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct HookInput {
    hook_event_name: String,
    session_id: String,
    cwd: String,
    tool_name: String,
    tool_input: Value,
    prompt_response: String,
}

/// Runs Gemini hook mode and writes only the JSON output Gemini expects.
pub fn run() {
    if let Some(output) = handle_stdin() {
        println!("{output}");
    }
}

fn handle_stdin() -> Option<String> {
    let mut text = String::new();
    io::stdin()
        .take(MAX_INPUT_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    let input: HookInput = serde_json::from_str(&text).ok()?;
    let (event, wants_reply) = to_event(&input)?;
    let is_tool_request = matches!(event, Event::PermissionRequest { .. });

    let Some(name) = pipe::pipe_name().ok() else {
        return is_tool_request.then(|| deny(UNAVAILABLE));
    };
    let connection = match pipe::connect(&name) {
        Ok(connection) => connection,
        Err(_) => return is_tool_request.then(|| deny(UNAVAILABLE)),
    };
    if protocol::write_line(&mut &connection, &event).is_err() {
        return is_tool_request.then(|| deny(UNAVAILABLE));
    }
    if !wants_reply {
        return None;
    }

    // Synchronous Windows pipes cannot time out a read; leave the reader thread behind
    // only until this process exits if Gemini's configured wait expires first.
    let reader = match connection.try_clone() {
        Ok(reader) => reader,
        Err(_) => return is_tool_request.then(|| deny(UNAVAILABLE)),
    };
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let reply = protocol::read_line::<Decision>(&mut BufReader::new(reader));
        let _ = sender.send(reply);
    });
    let decision = receiver
        .recv_timeout(Config::load().hook_timeout())
        .ok()
        .and_then(Result::ok)
        .flatten();
    match decision {
        Some(decision) => decision_output(&input, decision),
        None if is_tool_request => Some(deny(UNAVAILABLE)),
        None => None,
    }
}

fn to_event(input: &HookInput) -> Option<(Event, bool)> {
    let origin = Origin {
        agent: Agent::Gemini,
        session_id: input.session_id.clone(),
        project: project_name(&input.cwd),
        ancestors: process::ancestors(),
    };
    match input.hook_event_name.as_str() {
        "BeforeTool" => Some((
            Event::PermissionRequest {
                origin,
                tool: if input.tool_name.is_empty() {
                    "Tool".to_owned()
                } else {
                    input.tool_name.clone()
                },
                description: input
                    .tool_input
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                detail: tool_detail(&input.tool_input),
                always: String::new(),
            },
            true,
        )),
        "AfterTool" => Some((
            Event::ToolSettled {
                origin,
                tool: input.tool_name.clone(),
                detail: tool_detail(&input.tool_input),
            },
            false,
        )),
        "AfterAgent" => Some((
            Event::TaskDone {
                origin,
                message: input.prompt_response.trim().to_owned(),
            },
            true,
        )),
        _ => None,
    }
}

fn decision_output(input: &HookInput, decision: Decision) -> Option<String> {
    match (input.hook_event_name.as_str(), decision) {
        ("BeforeTool", Decision::Deny) => Some(deny("The user denied this tool request.")),
        ("BeforeTool", Decision::AskInApp) => Some(deny(
            "The user returned to Gemini CLI. Retry there to handle this request.",
        )),
        ("BeforeTool", Decision::Allow | Decision::AllowAlways) => Some(json!({}).to_string()),
        ("AfterAgent", Decision::Replied { message }) => Some(deny(&format!(
            "The user replied from the Notchling overlay: {}",
            message.trim()
        ))),
        ("AfterAgent", _) => Some(json!({}).to_string()),
        ("BeforeTool", _) => Some(deny(UNAVAILABLE)),
        _ => None,
    }
}

fn deny(reason: &str) -> String {
    json!({ "decision": "deny", "reason": reason }).to_string()
}

fn tool_detail(tool_input: &Value) -> String {
    match tool_input.get("command").and_then(Value::as_str) {
        Some(command) => command.to_owned(),
        None => serde_json::to_string_pretty(tool_input).unwrap_or_default(),
    }
}

fn project_name(cwd: &str) -> String {
    Path::new(cwd)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}
