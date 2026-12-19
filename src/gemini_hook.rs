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

/// The Gemini CLI hook events notchling installs a hook for.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
enum HookEvent {
    BeforeTool,
    AfterTool,
    AfterAgent,
    /// Any other event, which notchling ignores.
    #[default]
    #[serde(other)]
    Other,
}

/// The fields of a Gemini CLI hook payload that the notch uses.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct HookInput {
    hook_event_name: HookEvent,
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
    let event = to_event(&input, process::ancestors)?;
    decision_output(input.hook_event_name, hook::ask_notch(&event))
}

/// Turns a Gemini hook payload into a notch event, or `None` for events the notch
/// ignores.
///
/// `ancestors` reads the whole process table, so only the events with an alert or a card
/// call it: each has to find the session's window, to bring it up or to see it in front.
fn to_event(input: &HookInput, ancestors: impl FnOnce() -> Vec<u32>) -> Option<Event> {
    let origin = Origin {
        agent: Agent::Gemini,
        session_id: input.session_id.clone(),
        project: hook::project_name(&input.cwd),
        ancestors: Vec::new(),
        transcript: None,
    };
    let with_window = |origin| Origin {
        ancestors: ancestors(),
        ..origin
    };
    match input.hook_event_name {
        HookEvent::BeforeTool => Some(Event::PermissionRequest {
            origin: with_window(origin),
            tool: if input.tool_name.is_empty() {
                "Tool".to_owned()
            } else {
                input.tool_name.clone()
            },
            description: hook::tool_description(&input.tool_input),
            detail: hook::tool_detail(&input.tool_input),
            always: String::new(),
        }),
        HookEvent::AfterTool => Some(Event::ToolSettled {
            origin,
            tool: input.tool_name.clone(),
            detail: hook::tool_detail(&input.tool_input),
            step: None,
        }),
        HookEvent::AfterAgent => Some(Event::TaskDone {
            origin: with_window(origin),
            message: input.prompt_response.trim().to_owned(),
        }),
        HookEvent::Other => None,
    }
}

/// The JSON Gemini expects for the notch's `decision`, where `None` means the notch
/// gave none. A tool request without an answer is denied, because Gemini would
/// otherwise run it.
fn decision_output(event: HookEvent, decision: Option<Decision>) -> Option<String> {
    match (event, decision) {
        (HookEvent::BeforeTool, Some(Decision::Allow | Decision::AllowAlways)) => {
            Some(json!({}).to_string())
        }
        (HookEvent::BeforeTool, Some(Decision::Deny)) => {
            Some(deny("The user denied this tool request."))
        }
        (HookEvent::BeforeTool, Some(Decision::AskInApp)) => Some(deny(
            "The user returned to Gemini CLI. Retry there to handle this request.",
        )),
        (HookEvent::BeforeTool, _) => Some(deny(UNAVAILABLE)),
        (HookEvent::AfterAgent, Some(Decision::Replied { message })) => Some(deny(&format!(
            "The user replied from the Notchling overlay: {}",
            message.trim()
        ))),
        (HookEvent::AfterAgent, Some(_)) => Some(json!({}).to_string()),
        _ => None,
    }
}

fn deny(reason: &str) -> String {
    json!({ "decision": "deny", "reason": reason }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(json: &str) -> HookInput {
        serde_json::from_str(json).expect("fixture is valid JSON")
    }

    /// Whether `decision_output` denies the tool request for `decision`.
    fn denies(decision: Option<Decision>) -> bool {
        let output = decision_output(HookEvent::BeforeTool, decision)
            .expect("a tool request always gets an answer");
        let output: Value = serde_json::from_str(&output).expect("output is JSON");
        output["decision"] == "deny"
    }

    #[test]
    fn before_tool_becomes_a_permission_request() {
        let input = input(
            r#"{"hook_event_name":"BeforeTool","session_id":"s1","cwd":"C:/work/site",
                "tool_name":"run_shell_command",
                "tool_input":{"command":"npm test","description":" Run the tests "}}"#,
        );
        let event = to_event(&input, || vec![7]).expect("BeforeTool is handled");
        assert!(event.awaits_decision());
        assert_eq!(
            event,
            Event::PermissionRequest {
                origin: Origin {
                    agent: Agent::Gemini,
                    session_id: "s1".to_owned(),
                    project: "site".to_owned(),
                    ancestors: vec![7],
                    transcript: None,
                },
                tool: "run_shell_command".to_owned(),
                description: "Run the tests".to_owned(),
                detail: "npm test".to_owned(),
                always: String::new(),
            }
        );
    }

    #[test]
    fn after_tool_settles_and_after_agent_waits_for_a_reply() {
        let settled = to_event(
            &input(r#"{"hook_event_name":"AfterTool","tool_name":"read_file"}"#),
            || vec![7],
        )
        .expect("AfterTool is handled");
        assert!(matches!(settled, Event::ToolSettled { .. }));
        assert!(!settled.awaits_decision());

        let done = to_event(
            &input(r#"{"hook_event_name":"AfterAgent","prompt_response":" Done. "}"#),
            || vec![7],
        )
        .expect("AfterAgent is handled");
        assert!(matches!(
            &done,
            Event::TaskDone { origin, message } if message == "Done." && origin.ancestors == [7]
        ));
        assert!(done.awaits_decision());
    }

    #[test]
    fn other_events_are_ignored() {
        for json in [r#"{"hook_event_name":"SessionStart"}"#, "{}"] {
            assert!(to_event(&input(json), Vec::new).is_none(), "{json}");
        }
    }

    #[test]
    fn a_tool_request_is_allowed_only_by_an_allow() {
        assert!(!denies(Some(Decision::Allow)));
        assert!(!denies(Some(Decision::AllowAlways)));
        assert!(denies(Some(Decision::Deny)));
        assert!(denies(Some(Decision::AskInApp)));
        assert!(denies(None), "no notch, or the wait passed");
        assert!(
            denies(Some(Decision::Replied {
                message: "yes".to_owned()
            })),
            "an answer meant for another card"
        );
    }

    #[test]
    fn a_reply_after_a_turn_asks_gemini_to_continue() {
        let output = decision_output(
            HookEvent::AfterAgent,
            Some(Decision::Replied {
                message: " add tests ".to_owned(),
            }),
        )
        .expect("a reply gets an answer");
        let output: Value = serde_json::from_str(&output).expect("output is JSON");
        assert_eq!(output["decision"], "deny");
        assert_eq!(
            output["reason"],
            "The user replied from the Notchling overlay: add tests"
        );
        assert_eq!(
            decision_output(HookEvent::AfterAgent, Some(Decision::AskInApp)).as_deref(),
            Some("{}")
        );
        assert_eq!(decision_output(HookEvent::AfterAgent, None), None);
        assert_eq!(decision_output(HookEvent::AfterTool, None), None);
    }
}
