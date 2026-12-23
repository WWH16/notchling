//! `notchling --hook`: the command Claude Code runs for each hook event, and with
//! `--codex-hook` Codex CLI, whose hooks have the same shape.
//!
//! It reads the event from stdin, forwards it to the notch, and for permission
//! requests prints the notch's decision. Whenever anything goes wrong (no notch, a
//! timeout, bad input) it prints nothing and exits 0, so the agent falls back to
//! its own dialog. It never approves anything on its own. When a usage limit stops
//! Claude Code, it waits until the notch says that the session is to go on.

use std::env;
use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::config::Config;
use crate::pipe;
use crate::process;
use crate::protocol::{self, Agent, Decision, Event, Origin, Question, Step};
use crate::shell::Shell;

/// Largest stdin payload accepted from an agent.
const MAX_INPUT_BYTES: u64 = 4 * 1024 * 1024;

/// Message the agent sees when a request is denied from the notch.
const DENY_MESSAGE: &str = "The user denied this from the notchling overlay.";

/// What Claude reads when the user turns down its plan on the notch.
const KEEP_PLANNING_MESSAGE: &str = "The user read this plan on the notchling overlay and \
    wants to keep planning. Do not carry it out yet; ask what they would like to change.";

/// The tool Claude uses to ask the user to pick among options.
const ASK_USER_QUESTION: &str = "AskUserQuestion";

/// The tool Claude presents a plan with, to leave plan mode once the user approves it.
pub const EXIT_PLAN_MODE: &str = "ExitPlanMode";

/// The tool Codex edits files with; its whole input is a patch.
const APPLY_PATCH: &str = "apply_patch";

/// Put in front of a reply typed on the notch, so Claude takes it as the user's next
/// message rather than as a note from a hook.
const REPLY_PREFIX: &str =
    "The user replied from the notchling overlay. Treat this as their next message: ";

/// What Claude reads once the usage limit that stopped it has reset.
const GO_ON_MESSAGE: &str = "The usage limit that stopped your last turn has reset. The user has \
    notchling continue stopped sessions, so this is their go-ahead: carry on with the task you \
    were working on, from where it stopped. Do not start over, and do not repeat steps that are \
    already done. The same goes for any subagent of yours that the limit stopped.";

/// Where Claude Code tells its hooks its own process id.
const SESSION_PID: &str = "CLAUDE_PID";

/// The exit code by which a hook in the background wakes its session, and Claude reads what
/// the hook wrote to stderr.
const WAKE_EXIT_CODE: i32 = 2;

/// The fields of a Claude Code or Codex hook payload that the notch uses.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct HookInput {
    /// Whose hook this is; the payload does not say.
    #[serde(skip)]
    agent: Agent,
    hook_event_name: String,
    session_id: String,
    cwd: String,
    tool_name: String,
    tool_input: Value,
    message: String,
    notification_type: String,
    /// The agent's final reply of the turn, sent with Stop.
    last_assistant_message: Option<String>,
    /// The permission updates Claude Code suggests for a request, such as an allow rule.
    permission_suggestions: Vec<Value>,
    transcript_path: Option<PathBuf>,
    /// The subagent the hook ran in; `None` for the session itself.
    agent_id: Option<String>,
}

/// Runs the background activity hook: tells the notch which tool Claude is about to use.
/// Prints nothing, so Claude Code never waits on it or takes a decision from it.
pub fn run_activity() {
    let Some(input) = read_stdin::<HookInput>() else {
        return;
    };
    if input.hook_event_name != "PreToolUse" {
        return;
    }
    if let Some(event) = tool_started(&input) {
        // Nothing waits for an answer; a notch that is not running just misses the update.
        let _ = ask_notch(&event);
    }
}

/// What the agent is about to do, or `None` when there are no words for it.
fn tool_started(input: &HookInput) -> Option<Event> {
    let command = Shell::of(input.agent, &input.tool_name)
        .zip(input.tool_input["command"].as_str())
        .and_then(|(shell, command)| shell.gist(command))
        .map(shortened)
        .unwrap_or_default();
    Some(Event::ToolStarted {
        origin: origin(input),
        activity: activity_text(&input.tool_name, &input.tool_input)?,
        command,
    })
}

/// Where a payload came from, without the processes above the hook.
fn origin(input: &HookInput) -> Origin {
    Origin {
        agent: input.agent,
        session_id: input.session_id.clone(),
        project: project_name(&input.cwd),
        ancestors: Vec::new(),
        // Read only for what Claude Code writes there.
        transcript: input
            .transcript_path
            .clone()
            .filter(|_| input.agent == Agent::Claude),
    }
}

/// Longest activity text sent to the notch; the notch elides it further to fit.
const MAX_ACTIVITY_CHARS: usize = 60;

/// What Claude is doing in a few words, as its own status line would put it: the to-do
/// it is working on, a shell command's description or the command itself, or the file,
/// pattern or site a tool works on. `None` for a question, which gets its own card, and
/// for a to-do list with nothing in progress.
fn activity_text(tool: &str, input: &Value) -> Option<String> {
    let text = |key: &str| {
        input
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let file = |key: &str| {
        text(key).map(|path| {
            Path::new(path).file_name().map_or_else(
                || path.to_owned(),
                |name| name.to_string_lossy().into_owned(),
            )
        })
    };
    let activity = match tool {
        ASK_USER_QUESTION | EXIT_PLAN_MODE => return None,
        "TodoWrite" => input
            .get("todos")?
            .as_array()?
            .iter()
            .find(|todo| todo["status"] == "in_progress")
            .and_then(|todo| todo["activeForm"].as_str().or(todo["content"].as_str()))?
            .to_owned(),
        "Bash" | "PowerShell" => match text("description") {
            Some(description) => description.to_owned(),
            None => format!("Running {}", text("command")?.lines().next()?),
        },
        APPLY_PATCH => match patched_files(text("command")?)[..] {
            [] => return None,
            [path] => format!("Editing {}", Path::new(path).file_name()?.to_string_lossy()),
            ref paths => format!("Editing {} files", paths.len()),
        },
        "Read" => format!("Reading {}", file("file_path")?),
        "Edit" | "MultiEdit" => format!("Editing {}", file("file_path")?),
        "Write" => format!("Writing {}", file("file_path")?),
        "NotebookEdit" => format!("Editing {}", file("notebook_path")?),
        "Grep" => format!("Searching for {}", text("pattern")?),
        "Glob" => format!("Finding {}", text("pattern")?),
        "WebFetch" => {
            let url = text("url")?;
            let host = url.split("://").nth(1).unwrap_or(url);
            format!("Reading {}", host.split('/').next().unwrap_or(host))
        }
        "WebSearch" => format!("Searching the web for {}", text("query")?),
        "Task" | "Agent" => text("description").unwrap_or("Running an agent").to_owned(),
        "Skill" => format!(
            "Using {}",
            text("skill").or(text("command")).unwrap_or("a skill")
        ),
        _ => {
            // An MCP tool is `mcp__server__tool`; its own name says most.
            let name = tool.rsplit("__").next().unwrap_or(tool).replace('_', " ");
            format!("Using {name}")
        }
    };
    Some(shortened(&activity))
}

/// `text` cut to [`MAX_ACTIVITY_CHARS`].
fn shortened(text: &str) -> String {
    let mut short: String = text.chars().take(MAX_ACTIVITY_CHARS).collect();
    if short.chars().count() == MAX_ACTIVITY_CHARS {
        short.push('…');
    }
    short
}

/// The files a Codex patch adds, changes or deletes.
fn patched_files(patch: &str) -> Vec<&str> {
    patch
        .lines()
        .filter_map(|line| {
            let line = line.strip_prefix("*** ")?;
            ["Add File: ", "Update File: ", "Delete File: "]
                .iter()
                .find_map(|mark| line.strip_prefix(mark))
        })
        .collect()
}

/// Runs hook mode for `agent` to completion. Prints the decision JSON when there is one.
pub fn run(agent: Agent) {
    if let Some(output) = handle_stdin(agent) {
        println!("{output}");
    }
}

fn handle_stdin(agent: Agent) -> Option<String> {
    let input = HookInput {
        agent,
        ..read_stdin()?
    };
    let event = to_event(&input, process::ancestors)?;
    if matches!(event, Event::LimitReached { .. }) {
        end_with_session();
    }
    let decision = ask_notch(&event)?;
    if decision == Decision::Continue {
        wake_session();
    }
    decision_output(&input, decision)
}

/// Has this hook end along with its session. A hook in the background is left behind when
/// the session's process is stopped from outside, as the desktop app may do.
fn end_with_session() {
    let Some(pid) = env::var(SESSION_PID).ok().and_then(|pid| pid.parse().ok()) else {
        return;
    };
    thread::spawn(move || {
        process::wait_for_end(pid);
        std::process::exit(0);
    });
}

/// Ends this hook in the way that has the stopped session it belongs to go on.
fn wake_session() -> ! {
    // A session that was closed meanwhile no longer reads this, and nothing is woken.
    let _ = writeln!(io::stderr(), "{GO_ON_MESSAGE}");
    std::process::exit(WAKE_EXIT_CODE)
}

/// The hook payload on stdin, or `None` when it is too large or not the expected JSON.
pub(crate) fn read_stdin<T: DeserializeOwned>() -> Option<T> {
    let mut text = String::new();
    io::stdin()
        .take(MAX_INPUT_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    serde_json::from_str(&text).ok()
}

/// Sends `event` to the notch and, when the event waits for one, returns its
/// [`Decision`]. `None` when the notch cannot be reached or hangs up, the configured wait
/// passes, or the event waits for nothing.
pub(crate) fn ask_notch(event: &Event) -> Option<Decision> {
    let connection = pipe::connect(&pipe::pipe_name().ok()?).ok()?;
    protocol::write_line(&mut &connection, event).ok()?;
    if !event.awaits_decision() {
        return None;
    }

    // Reads cannot time out on a synchronous pipe, so read on a thread and stop
    // waiting when the timeout passes; exiting the process ends that thread.
    let reader = connection.try_clone().ok()?;
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let reply = protocol::read_line::<Decision>(&mut BufReader::new(reader));
        // The receiver is gone only after a timeout, when nobody needs the reply.
        let _ = sender.send(reply);
    });
    let timeout = match event {
        // A limit can take a week to reset. The notch hangs up when it stops waiting.
        Event::LimitReached { .. } => Duration::MAX,
        _ => Config::load().hook_timeout(),
    };
    receiver.recv_timeout(timeout).ok()?.ok()?
}

/// Turns a hook payload into a notch event, or `None` for events the notch ignores.
///
/// `ancestors` reads the whole process table, so only a prompt and the events with an
/// alert or a card call it, never a tool call: each has to find the session's window, to
/// bring it up or to see it in front.
fn to_event(input: &HookInput, ancestors: impl FnOnce() -> Vec<u32>) -> Option<Event> {
    let origin = origin(input);
    let with_window = |origin| Origin {
        ancestors: ancestors(),
        ..origin
    };
    match input.hook_event_name.as_str() {
        // A question is answered before it runs, through PreToolUse; a permission card
        // could only allow it without an answer, so Claude Code's own dialog takes it.
        "PermissionRequest" if input.tool_name == ASK_USER_QUESTION => None,
        "PreToolUse" if input.tool_name == ASK_USER_QUESTION => {
            let questions: Vec<Question> =
                serde_json::from_value(input.tool_input.get("questions")?.clone()).ok()?;
            let answerable = !questions.is_empty()
                && questions
                    .iter()
                    .all(|question| !question.options.is_empty());
            answerable.then(|| Event::Question {
                origin: with_window(origin),
                questions,
            })
        }
        // Without its text, which Claude Code adds from the plan's file, there is nothing
        // to show, and Claude Code's own dialog asks.
        "PermissionRequest" if input.tool_name == EXIT_PLAN_MODE => {
            let plan = input.tool_input["plan"].as_str()?.trim();
            (!plan.is_empty()).then(|| Event::Plan {
                origin: with_window(origin),
                plan: plan.to_owned(),
            })
        }
        "PermissionRequest" => Some(Event::PermissionRequest {
            origin: with_window(origin),
            tool: input.tool_name.clone(),
            description: tool_description(&input.tool_input),
            detail: tool_detail(&input.tool_input),
            always: always_allow(&input.permission_suggestions)
                .map(|(_, label)| label)
                .unwrap_or_default(),
        }),
        // `permission_prompt` duplicates the PermissionRequest that came just before.
        "Notification" => match input.notification_type.as_str() {
            "idle_prompt"
            | "agent_needs_input"
            | "elicitation_dialog"
            | "elicitation_url_dialog" => Some(Event::NeedsInput {
                origin: with_window(origin),
                message: input.message.clone(),
            }),
            _ => None,
        },
        "Stop" => Some(Event::TaskDone {
            origin: with_window(origin),
            message: input
                .last_assistant_message
                .as_deref()
                .unwrap_or_default()
                .trim()
                .to_owned(),
        }),
        "UserPromptSubmit" => Some(Event::PromptSubmitted {
            origin: with_window(origin),
        }),
        // Claude Code runs an entry of its own for this, see `run_activity`.
        "PreToolUse" if input.agent == Agent::Codex => tool_started(input),
        "Interrupt" => Some(Event::Interrupted { origin }),
        // The entry's matcher lets only limits through. A subagent reports its own stop, and
        // the session above it goes on from there.
        "StopFailure" if input.agent_id.is_none() => Some(Event::LimitReached {
            origin: with_window(origin),
        }),
        "SessionEnd" => Some(Event::SessionEnded { origin }),
        // Claude Code does not cancel a waiting PermissionRequest hook when the user
        // answers in its own dialog; these tell the notch the call was settled.
        "PostToolUse" | "PostToolUseFailure" | "PermissionDenied" => Some(Event::ToolSettled {
            origin,
            tool: input.tool_name.clone(),
            detail: tool_detail(&input.tool_input),
            step: step(&input.hook_event_name, &input.tool_name, &input.tool_input),
        }),
        _ => None,
    }
}

/// What a settled call of `tool` adds to its turn: the files it edited, or a command it
/// ran.
fn step(event: &str, tool: &str, input: &Value) -> Option<Step> {
    let edited = |key: &str| {
        let path = input[key].as_str().filter(|_| event == "PostToolUse")?;
        Some(Step::Files(vec![path.to_owned()]))
    };
    match tool {
        "Edit" | "MultiEdit" | "Write" => edited("file_path"),
        "NotebookEdit" => edited("notebook_path"),
        APPLY_PATCH => {
            let files = patched_files(input["command"].as_str()?);
            Some(Step::Files(files.into_iter().map(str::to_owned).collect()))
        }
        "Bash" | "PowerShell" if event != "PermissionDenied" => Some(Step::Command),
        _ => None,
    }
}

/// What Claude reads for a reply typed on the notch. Claude Code expands a slash
/// command only in a prompt typed in the app, so a reply such as
/// `/beautiful-rust:rust-best-practices tidy this` becomes an instruction to load that
/// skill with the Skill tool and then act on the rest.
fn reply_context(message: &str) -> String {
    let command = message
        .strip_prefix('/')
        .map(|rest| rest.split_once(char::is_whitespace).unwrap_or((rest, "")))
        .filter(|(name, _)| !name.is_empty());
    let Some((name, arguments)) = command else {
        return format!("{REPLY_PREFIX}{message}");
    };
    let arguments = arguments.trim();
    let then = if arguments.is_empty() {
        "then follow it".to_owned()
    } else {
        format!("with these arguments, then follow it: {arguments}")
    };
    format!(
        "The user replied from the notchling overlay with the slash command /{name}. \
         Treat it as their next message: invoke the skill \"{name}\" with the Skill tool, \
         {then}. If no skill has that name, say so."
    )
}

/// What Claude says a call does, from the tool input's `description`, as Claude Code
/// shows it above the command; empty when there is none.
pub(crate) fn tool_description(tool_input: &Value) -> String {
    tool_input
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_owned()
}

/// What a call would do, for its card: a shell command as it is, an edit as the lines it
/// takes out and puts in, a file as it would be written, and any other tool's whole input
/// as indented JSON. Equal inputs give equal text, by which a settled call finds its card.
pub(crate) fn tool_detail(tool_input: &Value) -> String {
    let text = |key: &str| tool_input.get(key).and_then(Value::as_str);
    if let Some(command) = text("command") {
        return command.to_owned();
    }
    if let Some(path) = text("file_path") {
        if let (Some(old), Some(new)) = (text("old_string"), text("new_string")) {
            let shown = ["file_path", "old_string", "new_string"];
            return file_detail(path, &changed_lines(old, new), tool_input, &shown);
        }
        if let Some(content) = text("content") {
            return file_detail(path, content, tool_input, &["file_path", "content"]);
        }
    }
    serde_json::to_string_pretty(tool_input).unwrap_or_default()
}

/// A file's path, every field of `tool_input` not already `shown`, then `body`.
fn file_detail(path: &str, body: &str, tool_input: &Value, shown: &[&str]) -> String {
    // One line, so nothing in the path passes for a part of the body.
    let mut detail = path.replace(char::is_control, "\u{fffd}");
    for (key, value) in tool_input.as_object().into_iter().flatten() {
        if !shown.contains(&key.as_str()) {
            detail.push_str(&format!("\n{key}: {value}"));
        }
    }
    detail.push_str("\n\n");
    detail.push_str(body);
    detail
}

/// Unchanged lines kept on each side of a change, to place it.
const CONTEXT_LINES: usize = 3;

/// The lines `old` and `new` differ in, `-` for those taken out and `+` for those put in,
/// between a few they share at either end.
// ponytail: one changed block from the first difference to the last, so two far apart
// repeat the lines between them; a real diff would split those if they turn up often.
fn changed_lines(old: &str, new: &str) -> String {
    // Not `str::lines`, which would hide a change to the line breaks themselves.
    let [old, new] = [old, new].map(|text| -> Vec<&str> {
        match text {
            "" => Vec::new(),
            _ => text.split('\n').collect(),
        }
    });
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let rest = old[head..].iter().rev().zip(new[head..].iter().rev());
    let tail = rest.take_while(|(a, b)| a == b).count();
    let (old_end, new_end) = (old.len() - tail, new.len() - tail);

    let mut shown = Vec::new();
    let mut push = |mark: &str, lines: &[&str]| {
        shown.extend(lines.iter().map(|line| format!("{mark} {line}")));
    };
    push(" ", &old[head.saturating_sub(CONTEXT_LINES)..head]);
    push("-", &old[head..old_end]);
    push("+", &new[head..new_end]);
    push(" ", &old[old_end..old.len().min(old_end + CONTEXT_LINES)]);
    shown.join("\n")
}

/// The first suggestion that adds allow rules, with the words the card puts on it:
/// where Claude Code keeps the rules and the rules as it writes them, such as "Always
/// allow in this project: Bash(cargo build:*)". `None` when there is no such suggestion or it
/// has a shape this does not know, so the card never offers a rule it cannot name.
fn always_allow(suggestions: &[Value]) -> Option<(&Value, String)> {
    suggestions.iter().find_map(|suggestion| {
        if suggestion["type"] != "addRules" || suggestion["behavior"] != "allow" {
            return None;
        }
        let rules: Vec<String> = suggestion["rules"]
            .as_array()?
            .iter()
            .map(|rule| {
                let tool = rule["toolName"].as_str()?;
                Some(match rule["ruleContent"].as_str() {
                    Some(content) => format!("{tool}({content})"),
                    None => tool.to_owned(),
                })
            })
            .collect::<Option<_>>()?;
        let kept = match suggestion["destination"].as_str()? {
            "session" => "for this session",
            "localSettings" | "projectSettings" => "in this project",
            "userSettings" => "in every project",
            _ => return None,
        };
        (!rules.is_empty()).then(|| {
            (
                suggestion,
                format!("Always allow {kept}: {}", rules.join(", ")),
            )
        })
    })
}

/// The last component of the session's working directory, e.g. `notchling`.
pub(crate) fn project_name(cwd: &str) -> String {
    Path::new(cwd)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Keeps Claude planning, with `message` as the reason it reads.
fn plan_denied(message: &str) -> Value {
    json!({
        "hookSpecificOutput": {
            "hookEventName": "PermissionRequest",
            "decision": { "behavior": "deny", "message": message },
        }
    })
}

/// What Claude reads when the user took `steps` out of its plan on the notch.
fn without_steps(steps: &[String]) -> String {
    let named: Vec<String> = steps.iter().map(|step| format!("\"{step}\"")).collect();
    let (these, them) = match steps.len() {
        1 => ("this step", "it"),
        _ => ("these steps", "them"),
    };
    format!(
        "The user read this plan on the notchling overlay and wants it without {these}: {}. \
         Take {them} out of the plan, then present it again.",
        named.join(", ")
    )
}

/// The JSON the agent expects for the notch's reply to `input`, or `None` to show its
/// own dialog. A question's answers echo the tool input, as `updatedInput` replaces it.
fn decision_output(input: &HookInput, decision: Decision) -> Option<String> {
    let is_plan = input.tool_name == EXIT_PLAN_MODE;
    let output = match (input.hook_event_name.as_str(), decision) {
        // Claude Code takes a plan as approved only along with its input.
        ("PermissionRequest", Decision::Allow) if is_plan => json!({
            "hookSpecificOutput": {
                "hookEventName": "PermissionRequest",
                "decision": { "behavior": "allow", "updatedInput": input.tool_input },
            }
        }),
        ("PermissionRequest", Decision::Deny) if is_plan => plan_denied(KEEP_PLANNING_MESSAGE),
        ("PermissionRequest", Decision::WithoutSteps { steps }) if is_plan => {
            plan_denied(&without_steps(&steps))
        }
        ("PermissionRequest", Decision::Allow) => json!({
            "hookSpecificOutput": {
                "hookEventName": "PermissionRequest",
                "decision": { "behavior": "allow" },
            }
        }),
        // Echoes Claude Code's own suggestion back, so Claude Code keeps the rule and
        // the notch holds none. Without a suggestion its dialog takes the request.
        ("PermissionRequest", Decision::AllowAlways) => {
            let (rule, _) = always_allow(&input.permission_suggestions)?;
            json!({
                "hookSpecificOutput": {
                    "hookEventName": "PermissionRequest",
                    "decision": { "behavior": "allow", "updatedPermissions": [rule] },
                }
            })
        }
        ("PermissionRequest", Decision::Deny) => json!({
            "hookSpecificOutput": {
                "hookEventName": "PermissionRequest",
                "decision": { "behavior": "deny", "message": DENY_MESSAGE },
            }
        }),
        // Codex takes the reason as the user's next prompt.
        ("Stop", Decision::Replied { message }) if input.agent == Agent::Codex => {
            json!({ "decision": "block", "reason": message })
        }
        ("Stop", Decision::Replied { message }) => json!({
            "hookSpecificOutput": {
                "hookEventName": "Stop",
                "additionalContext": reply_context(&message),
            }
        }),
        ("PreToolUse", Decision::Answered { answers }) => {
            let mut updated = input.tool_input.clone();
            updated
                .as_object_mut()?
                .insert("answers".into(), json!(answers));
            json!({
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "allow",
                    "updatedInput": updated,
                }
            })
        }
        _ => return None,
    };
    Some(output.to_string())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn fixture(json: &str) -> HookInput {
        serde_json::from_str(json).expect("fixture is valid JSON")
    }

    fn event_for(json: &str) -> Option<Event> {
        to_event(&fixture(json), || vec![42])
    }

    fn codex(payload: &Value) -> HookInput {
        HookInput {
            agent: Agent::Codex,
            ..fixture(&payload.to_string())
        }
    }

    #[test]
    fn codex_asks_and_is_answered_like_claude() {
        let request = codex(&json!({
            "hook_event_name": "PermissionRequest",
            "session_id": "thr_1",
            "turn_id": "turn_1",
            "transcript_path": "C:/codex/rollout.jsonl",
            "cwd": "C:/work/shop-api",
            "tool_name": "Bash",
            "tool_input": { "command": "npm publish", "description": "Needs the network" },
        }));
        let event = to_event(&request, || vec![42]).expect("a card");
        assert!(event.awaits_decision());
        assert_eq!(
            event,
            Event::PermissionRequest {
                origin: Origin {
                    agent: Agent::Codex,
                    session_id: "thr_1".to_owned(),
                    project: "shop-api".to_owned(),
                    ancestors: vec![42],
                    transcript: None,
                },
                tool: "Bash".to_owned(),
                description: "Needs the network".to_owned(),
                detail: "npm publish".to_owned(),
                always: String::new(),
            }
        );
        let decision = |decision| -> Value {
            let output = decision_output(&request, decision).expect("answered");
            let output: Value = serde_json::from_str(&output).expect("valid JSON");
            output["hookSpecificOutput"]["decision"].clone()
        };
        assert_eq!(decision(Decision::Allow), json!({ "behavior": "allow" }));
        assert_eq!(decision(Decision::Deny)["behavior"], "deny");
        assert_eq!(
            decision_output(&request, Decision::AskInApp),
            None,
            "Codex asks itself"
        );

        let stop = codex(&json!({
            "hook_event_name": "Stop",
            "session_id": "thr_1",
            "cwd": "C:/work/shop-api",
            "stop_hook_active": false,
            "last_assistant_message": null,
        }));
        let done = to_event(&stop, || vec![42]).expect("a card, with nothing said");
        assert!(matches!(done, Event::TaskDone { message, .. } if message.is_empty()));
        let message = "now add a test".to_owned();
        let output = decision_output(&stop, Decision::Replied { message }).expect("answered");
        assert_eq!(
            serde_json::from_str::<Value>(&output).expect("valid JSON"),
            json!({ "decision": "block", "reason": "now add a test" })
        );
    }

    #[test]
    fn codex_says_what_it_does_and_when_it_is_stopped() {
        let event = |name: &str, tool: &str, command: &str| {
            let input = codex(&json!({
                "hook_event_name": name,
                "session_id": "thr_1",
                "tool_name": tool,
                "tool_input": { "command": command },
            }));
            to_event(&input, Vec::new).expect("known event")
        };
        let patch = "*** Begin Patch\n*** Update File: src/main.rs\n@@\n-a\n+*** Add File: no\n\
                     *** End Patch";
        let two = "*** Begin Patch\n*** Add File: a.rs\n+x\n*** Delete File: b.rs\n*** End Patch";
        for (tool, command, said) in [
            ("Bash", "npm test", "Running npm test"),
            (APPLY_PATCH, patch, "Editing main.rs"),
            (APPLY_PATCH, two, "Editing 2 files"),
        ] {
            let started = event("PreToolUse", tool, command);
            assert!(
                matches!(&started, Event::ToolStarted { activity, .. } if activity == said),
                "{started:?}"
            );
        }
        let settled = event("PostToolUse", APPLY_PATCH, two);
        let files = vec!["a.rs".to_owned(), "b.rs".to_owned()];
        assert!(
            matches!(&settled, Event::ToolSettled { step: Some(step), .. } if *step == Step::Files(files)),
            "{settled:?}"
        );
        let stopped = event("Interrupt", "", "");
        assert!(matches!(stopped, Event::Interrupted { .. }));
    }

    #[test]
    fn a_plan_is_asked_about_and_answered() {
        let request = |plan: &str| {
            fixture(
                &json!({
                    "hook_event_name": "PermissionRequest",
                    "session_id": "s",
                    "cwd": "C:/work/shop-api",
                    "tool_name": "ExitPlanMode",
                    "tool_input": { "plan": plan, "planFilePath": "C:/plans/dark.md" },
                })
                .to_string(),
            )
        };
        assert!(to_event(&request(" "), || vec![42]).is_none(), "no text");
        let input = request("1. One\n2. Two");
        let Some(Event::Plan { origin, plan }) = to_event(&input, || vec![42]) else {
            panic!("a plan gets its own card");
        };
        assert_eq!(plan, "1. One\n2. Two");
        assert_eq!(origin.ancestors, [42]);

        let output = |decision| -> Value {
            let text = decision_output(&input, decision).expect("answered");
            let output: Value = serde_json::from_str(&text).expect("valid JSON");
            output["hookSpecificOutput"]["decision"].clone()
        };
        let approved = output(Decision::Allow);
        assert_eq!(approved["behavior"], "allow");
        assert_eq!(approved["updatedInput"], input.tool_input, "echoed whole");
        let denied = output(Decision::Deny);
        assert_eq!(denied["behavior"], "deny");
        assert_eq!(denied["message"], KEEP_PLANNING_MESSAGE);
        let steps = vec!["Two".to_owned()];
        let sent_back = output(Decision::WithoutSteps { steps });
        assert_eq!(sent_back["behavior"], "deny");
        assert_eq!(
            sent_back["message"],
            "The user read this plan on the notchling overlay and wants it without this \
             step: \"Two\". Take it out of the plan, then present it again."
        );
        assert_eq!(decision_output(&input, Decision::AskInApp), None);
    }

    #[test]
    fn activity_says_what_claude_is_doing() {
        let activity = |tool: &str, input: Value| activity_text(tool, &input);
        assert_eq!(
            activity("Bash", json!({ "command": "cargo test\necho done" })).as_deref(),
            Some("Running cargo test")
        );
        assert_eq!(
            activity(
                "Bash",
                json!({ "command": "cargo build", "description": "Build release binary" })
            )
            .as_deref(),
            Some("Build release binary")
        );
        assert_eq!(
            activity("Edit", json!({ "file_path": "C:/work/src/main.rs" })).as_deref(),
            Some("Editing main.rs")
        );
        assert_eq!(
            activity(
                "WebFetch",
                json!({ "url": "https://docs.slint.dev/latest/" })
            )
            .as_deref(),
            Some("Reading docs.slint.dev")
        );
        assert_eq!(
            activity(
                "TodoWrite",
                json!({ "todos": [
                    { "content": "Write tests", "status": "completed", "activeForm": "Writing tests" },
                    { "content": "Run tests", "status": "in_progress", "activeForm": "Running tests" },
                ] })
            )
            .as_deref(),
            Some("Running tests")
        );
        assert_eq!(
            activity("mcp__github__create_pull_request", json!({})).as_deref(),
            Some("Using create pull request")
        );
        assert_eq!(
            activity("AskUserQuestion", json!({})),
            None,
            "a card asks instead"
        );
        assert_eq!(activity("Read", json!({})), None, "nothing to name");
        let long = activity("Grep", json!({ "pattern": "x".repeat(200) })).expect("named");
        assert_eq!(
            long.chars().count(),
            MAX_ACTIVITY_CHARS + 1,
            "cut, with an ellipsis"
        );
    }

    #[test]
    fn permission_request_carries_the_full_command() {
        let event = event_for(include_str!(
            "../tests/fixtures/hooks/permission_request.json"
        ));
        let Some(Event::PermissionRequest {
            origin,
            tool,
            description,
            detail,
            always,
        }) = event
        else {
            panic!("expected a permission request, got {event:?}");
        };
        assert_eq!(always, "Always allow in this project: Bash(cargo build:*)");
        assert_eq!(tool, "Bash");
        assert_eq!(description, "Build release binary");
        assert_eq!(detail, "cargo build --release");
        assert_eq!(origin.project, "example");
        assert_eq!(origin.ancestors, vec![42], "a window that may be in front");
    }

    #[test]
    fn other_tools_show_their_whole_input() {
        let detail = tool_detail(&json!({ "url": "https://example.com", "depth": 2 }));
        assert!(
            detail.contains("\"url\": \"https://example.com\""),
            "{detail}"
        );
        assert!(detail.contains("\"depth\": 2"), "{detail}");
    }

    #[test]
    fn edits_show_the_lines_they_change() {
        let edit = json!({
            "file_path": "src/main.rs",
            "old_string": "one\ntwo\nthree\nfour\nold\nlast",
            "new_string": "one\ntwo\nthree\nfour\nnew\nnewer\nlast",
            "replace_all": true,
        });
        assert_eq!(
            tool_detail(&edit),
            "src/main.rs\nreplace_all: true\n\n  two\n  three\n  four\n- old\n+ new\n+ newer\n  last"
        );
    }

    #[test]
    fn every_edit_shows_a_change() {
        for (old, new, want) in [
            ("", "a\nb", "+ a\n+ b"),
            ("a\nb", "", "- a\n- b"),
            ("a", "a\na", "  a\n+ a"),
            ("a\n", "a", "  a\n- "),
            ("a\r\nb", "a\nb", "- a\r\n+ a\n  b"),
        ] {
            assert_eq!(changed_lines(old, new), want, "{old:?} to {new:?}");
        }
    }

    #[test]
    fn writes_show_the_file_and_a_path_stays_on_one_line() {
        let write = json!({ "file_path": "a.txt\n+ b.txt", "content": "x\ny" });
        assert_eq!(tool_detail(&write), "a.txt\u{fffd}+ b.txt\n\nx\ny");
    }

    #[test]
    fn duplicate_permission_notifications_are_ignored() {
        assert_eq!(
            event_for(include_str!("../tests/fixtures/hooks/notification.json")),
            None
        );
    }

    #[test]
    fn idle_notifications_become_needs_input() {
        let json = r#"{"hook_event_name":"Notification","session_id":"s","cwd":"C:\\w\\p",
            "message":"Claude is waiting for your input","notification_type":"idle_prompt"}"#;
        let event = event_for(json);
        let Some(Event::NeedsInput { origin, .. }) = event else {
            panic!("expected a call for input, got {event:?}");
        };
        assert_eq!(origin.ancestors, vec![42], "an alert to click");
    }

    #[test]
    fn stop_and_prompt_map_to_their_events() {
        let stop = event_for(include_str!("../tests/fixtures/hooks/stop.json"));
        let Some(Event::TaskDone { origin, message }) = stop else {
            panic!("expected a finished turn, got {stop:?}");
        };
        assert_eq!(message, "Done. All tests pass.");
        assert_eq!(origin.ancestors, vec![42], "a card to open its window from");
        let prompt = event_for(include_str!(
            "../tests/fixtures/hooks/user_prompt_submit.json"
        ));
        assert!(
            matches!(prompt, Some(Event::PromptSubmitted { ref origin }) if origin.ancestors == [42]),
            "{prompt:?}"
        );
    }

    #[test]
    fn a_limit_stops_a_session_but_not_through_its_subagent() {
        let stop = json!({
            "hook_event_name": "StopFailure",
            "session_id": "s1",
            "cwd": "C:/work/shop-api",
            "error": "rate_limit",
            "last_assistant_message": "You've hit your 5-hour limit",
        });
        let event = event_for(&stop.to_string());
        assert!(
            matches!(&event, Some(Event::LimitReached { origin }) if origin.ancestors == [42]),
            "{event:?}"
        );
        let mut inside = stop;
        inside["agent_id"] = "a1b2".into();
        assert_eq!(event_for(&inside.to_string()), None);
    }

    #[test]
    fn settled_tool_calls_match_their_request() {
        let request = event_for(include_str!(
            "../tests/fixtures/hooks/permission_request.json"
        ));
        let Some(Event::PermissionRequest {
            tool: asked_tool,
            detail: asked_detail,
            ..
        }) = request
        else {
            panic!("expected a permission request, got {request:?}");
        };
        for event_name in ["PostToolUse", "PostToolUseFailure", "PermissionDenied"] {
            let json = json!({
                "hook_event_name": event_name,
                "session_id": "s",
                "cwd": "C:\\w\\example",
                "tool_name": "Bash",
                "tool_input": { "command": "cargo build --release", "description": "Build" },
                "tool_use_id": "toolu_example",
            });
            let settled = event_for(&json.to_string());
            let Some(Event::ToolSettled { tool, detail, .. }) = settled else {
                panic!("expected a settled call for {event_name}, got {settled:?}");
            };
            assert_eq!(
                (tool.as_str(), detail.as_str()),
                (asked_tool.as_str(), asked_detail.as_str())
            );
        }
    }

    #[test]
    fn only_edits_that_worked_and_commands_that_ran_count() {
        let edit = json!({ "file_path": "C:/w/main.rs", "old_string": "a", "new_string": "b" });
        let file = Some(Step::Files(vec!["C:/w/main.rs".to_owned()]));
        assert_eq!(step("PostToolUse", "Edit", &edit), file);
        assert_eq!(step("PostToolUse", "Write", &edit), file);
        assert_eq!(step("PostToolUseFailure", "Edit", &edit), None);
        assert_eq!(step("PostToolUse", "Read", &edit), None, "only looked at");

        let run = json!({ "command": "npm test" });
        assert_eq!(step("PostToolUse", "Bash", &run), Some(Step::Command));
        assert_eq!(
            step("PostToolUseFailure", "PowerShell", &run),
            Some(Step::Command)
        );
        assert_eq!(step("PermissionDenied", "Bash", &run), None, "it never ran");
    }

    #[test]
    fn always_allow_echoes_claude_codes_own_suggestion() {
        let permission = fixture(include_str!(
            "../tests/fixtures/hooks/permission_request.json"
        ));
        let text = decision_output(&permission, Decision::AllowAlways).expect("allowed");
        let output: Value = serde_json::from_str(&text).expect("valid JSON");
        let decision = &output["hookSpecificOutput"]["decision"];
        assert_eq!(decision["behavior"], "allow");
        assert_eq!(
            decision["updatedPermissions"],
            json!(permission.permission_suggestions)
        );

        let mut bare = permission;
        bare.permission_suggestions.clear();
        assert_eq!(
            decision_output(&bare, Decision::AllowAlways),
            None,
            "no suggestion leaves the request to Claude Code's dialog"
        );
    }

    #[test]
    fn only_nameable_allow_rules_are_offered() {
        let label = |suggestions: Value| {
            let suggestions: Vec<Value> = serde_json::from_value(suggestions).expect("a list");
            always_allow(&suggestions).map(|(_, label)| label)
        };
        assert_eq!(
            label(json!([
                {"type": "setMode", "mode": "acceptEdits", "destination": "session"},
                {"type": "addRules", "behavior": "allow", "destination": "session",
                 "rules": [{"toolName": "Read"}, {"toolName": "Bash", "ruleContent": "ls:*"}]},
            ])),
            Some("Always allow for this session: Read, Bash(ls:*)".to_owned())
        );
        assert_eq!(
            label(json!([{"type": "addRules", "behavior": "allow",
                "destination": "userSettings", "rules": [{"toolName": "WebFetch"}]}])),
            Some("Always allow in every project: WebFetch".to_owned())
        );
        for unknown in [
            json!([]),
            json!(["not an object"]),
            json!([{"type": "addRules", "behavior": "deny", "destination": "session",
                "rules": [{"toolName": "Bash"}]}]),
            json!([{"type": "addRules", "behavior": "allow", "destination": "session",
                "rules": []}]),
            json!([{"type": "addRules", "behavior": "allow", "destination": "elsewhere",
                "rules": [{"toolName": "Bash"}]}]),
            json!([{"type": "addRules", "behavior": "allow", "destination": "session",
                "rules": [{"ruleContent": "ls"}]}]),
        ] {
            assert_eq!(label(unknown.clone()), None, "{unknown}");
        }
    }

    #[test]
    fn unknown_events_are_ignored() {
        assert_eq!(event_for(r#"{"hook_event_name":"PreCompact"}"#), None);
    }

    #[test]
    fn decisions_match_the_documented_format() {
        let permission = fixture(include_str!(
            "../tests/fixtures/hooks/permission_request.json"
        ));
        let output = |decision| {
            let text = decision_output(&permission, decision)?;
            Some(serde_json::from_str::<Value>(&text).expect("valid JSON"))
        };
        assert_eq!(
            output(Decision::Allow).expect("allow"),
            json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest",
                "decision": {"behavior": "allow"}}})
        );
        let deny = output(Decision::Deny).expect("deny");
        assert_eq!(deny["hookSpecificOutput"]["decision"]["behavior"], "deny");
        assert_eq!(
            deny["hookSpecificOutput"]["decision"]["message"],
            DENY_MESSAGE
        );
        assert_eq!(output(Decision::AskInApp), None);
        let answers = BTreeMap::from([("Q".to_owned(), "A".to_owned())]);
        assert_eq!(
            output(Decision::Answered { answers }),
            None,
            "answers only fit a question"
        );
    }

    const QUESTION: &str = r#"{"hook_event_name":"PreToolUse","session_id":"s",
        "cwd":"C:\\w\\example","tool_name":"AskUserQuestion","tool_use_id":"toolu_example",
        "tool_input":{"questions":[{"question":"Which framework?","header":"Framework",
            "options":[{"label":"React","description":"Component library"},
                       {"label":"Vue","description":"Progressive framework"}],
            "multiSelect":false}]}}"#;

    #[test]
    fn questions_become_question_events() {
        let event = event_for(QUESTION);
        let Some(Event::Question { questions, origin }) = event else {
            panic!("expected a question, got {event:?}");
        };
        assert_eq!(origin.project, "example");
        assert_eq!(questions[0].question, "Which framework?");
        assert_eq!(questions[0].options[1].label, "Vue");
        assert!(!questions[0].multi_select);

        let other_tool = QUESTION.replace("AskUserQuestion", "Bash");
        assert_eq!(
            event_for(&other_tool),
            None,
            "only questions use PreToolUse"
        );
        let permission = QUESTION.replace("PreToolUse", "PermissionRequest");
        assert_eq!(
            event_for(&permission),
            None,
            "Claude Code's dialog takes it"
        );
    }

    #[test]
    fn answers_echo_the_questions_as_documented() {
        let input = fixture(QUESTION);
        let answers = BTreeMap::from([("Which framework?".to_owned(), "React".to_owned())]);
        let text = decision_output(&input, Decision::Answered { answers }).expect("answered");
        let output: Value = serde_json::from_str(&text).expect("valid JSON");
        let specific = &output["hookSpecificOutput"];
        assert_eq!(specific["hookEventName"], "PreToolUse");
        assert_eq!(specific["permissionDecision"], "allow");
        assert_eq!(
            specific["updatedInput"]["answers"],
            json!({"Which framework?": "React"})
        );
        assert_eq!(
            specific["updatedInput"]["questions"],
            input.tool_input["questions"]
        );
        assert_eq!(decision_output(&input, Decision::AskInApp), None);
        assert_eq!(decision_output(&input, Decision::Allow), None);
    }

    #[test]
    fn a_reply_keeps_the_conversation_going() {
        let stop = fixture(include_str!("../tests/fixtures/hooks/stop.json"));
        let reply = Decision::Replied {
            message: "Now add a test for it.".to_owned(),
        };
        let text = decision_output(&stop, reply).expect("replied");
        let output: Value = serde_json::from_str(&text).expect("valid JSON");
        let specific = &output["hookSpecificOutput"];
        assert_eq!(specific["hookEventName"], "Stop");
        let context = specific["additionalContext"]
            .as_str()
            .expect("context is text");
        assert!(context.ends_with("Now add a test for it."), "{context}");
        assert!(output.get("decision").is_none(), "not a hook error");
        assert_eq!(
            decision_output(&stop, Decision::AskInApp),
            None,
            "no reply lets Claude stop"
        );
    }

    #[test]
    fn slash_replies_load_their_skill() {
        let with_arguments = reply_context("/beautiful-rust:rust-best-practices  tidy main.rs ");
        assert!(
            with_arguments.contains("invoke the skill \"beautiful-rust:rust-best-practices\""),
            "{with_arguments}"
        );
        assert!(
            with_arguments
                .ends_with("then follow it: tidy main.rs. If no skill has that name, say so."),
            "{with_arguments}"
        );

        let bare = reply_context("/simplify");
        assert!(bare.contains("invoke the skill \"simplify\""), "{bare}");
        assert!(bare.contains("then follow it."), "{bare}");

        for plain in ["Now add a test", "/ not a command", "path /tmp is fine"] {
            assert_eq!(
                reply_context(plain),
                format!("{REPLY_PREFIX}{plain}"),
                "{plain:?}"
            );
        }
    }

    #[test]
    fn project_name_is_the_last_folder() {
        assert_eq!(project_name(r"S:\PERSONAL PROJECTS\notchling"), "notchling");
        assert_eq!(project_name(""), "");
    }
}
