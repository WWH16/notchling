//! `notchling --gemini-hook`: Gemini CLI's stdin/stdout hook bridge.
//!
//! Gemini defaults to continuing when a hook fails. A tool request therefore gets an
//! explicit denial if the notch is unavailable, the user times out, or the pipe fails.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::hook;
use crate::process;
use crate::protocol::{Agent, Decision, Event, Origin};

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
    let input: HookInput = hook::read_stdin()?;
    let event = to_event(&input)?;
    decision_output(&input, hook::ask_notch(&event))
}

/// Turns a Gemini hook payload into a notch event, or `None` for events the notch
/// ignores.
fn to_event(input: &HookInput) -> Option<Event> {
    let origin = Origin {
        agent: Agent::Gemini,
        session_id: input.session_id.clone(),
        project: hook::project_name(&input.cwd),
        ancestors: process::ancestors(),
    };
    match input.hook_event_name.as_str() {
        "BeforeTool" => Some(Event::PermissionRequest {
            origin,
            tool: if input.tool_name.is_empty() {
                "Tool".to_owned()
            } else {
                input.tool_name.clone()
            },
            description: hook::tool_description(&input.tool_input),
            detail: hook::tool_detail(&input.tool_input),
            always: String::new(),
        }),
        "AfterTool" => Some(Event::ToolSettled {
            origin,
            tool: input.tool_name.clone(),
            detail: hook::tool_detail(&input.tool_input),
        }),
        "AfterAgent" => Some(Event::TaskDone {
            origin,
            message: input.prompt_response.trim().to_owned(),
        }),
        _ => None,
    }
}

/// The JSON Gemini expects for the notch's `decision`, where `None` means the notch
/// gave none. A tool request without an answer is denied, because Gemini would
/// otherwise run it.
fn decision_output(input: &HookInput, decision: Option<Decision>) -> Option<String> {
    match (input.hook_event_name.as_str(), decision) {
        ("BeforeTool", Some(Decision::Allow | Decision::AllowAlways)) => {
            Some(json!({}).to_string())
        }
        ("BeforeTool", Some(Decision::Deny)) => Some(deny("The user denied this tool request.")),
        ("BeforeTool", Some(Decision::AskInApp)) => Some(deny(
            "The user returned to Gemini CLI. Retry there to handle this request.",
        )),
        ("BeforeTool", _) => Some(deny(UNAVAILABLE)),
        ("AfterAgent", Some(Decision::Replied { message })) => Some(deny(&format!(
            "The user replied from the Notchling overlay: {}",
            message.trim()
        ))),
        ("AfterAgent", Some(_)) => Some(json!({}).to_string()),
        _ => None,
    }
}

fn deny(reason: &str) -> String {
    json!({ "decision": "deny", "reason": reason }).to_string()
}
