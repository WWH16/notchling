//! Messages between the hook process and the notch: one JSON object per line.

use std::collections::BTreeMap;
use std::io::{self, BufRead, Read, Write};
use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Longest line either side accepts. Commands and file edits fit easily; anything
/// longer is refused instead of filling memory.
pub const MAX_LINE_BYTES: u64 = 1024 * 1024;

/// Where an event came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    /// Which CLI sent this event. Missing on messages from older notchling hooks.
    #[serde(default)]
    pub agent: Agent,
    pub session_id: String,
    /// Project folder name, for display.
    pub project: String,
    /// Process ids from the hook's parent upward, used to find the window to focus.
    /// Empty on events that never focus it.
    pub ancestors: Vec<u32>,
    /// Claude Code's transcript of the session, read to see a turn the user interrupted.
    /// `None` for Codex and Gemini, and on messages from older notchling hooks.
    #[serde(default)]
    pub transcript: Option<PathBuf>,
}

/// An AI coding CLI whose activity can arrive through hooks.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    #[default]
    Claude,
    Codex,
    Gemini,
}

impl Agent {
    /// The name shown on a permission or completion card.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Gemini => "Gemini",
        }
    }
}

/// Something that happened in a supported coding-agent session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// A second launch asks the running instance to open the detail panel.
    ShowPanel,
    /// An agent wants to use a tool; the hook waits for a [`Decision`].
    PermissionRequest {
        origin: Origin,
        tool: String,
        /// What Claude says the call does, as Claude Code shows it above the command,
        /// such as "Build release binary"; empty when Claude gave none.
        #[serde(default)]
        description: String,
        /// The full command, or the full tool input for non-shell tools.
        detail: String,
        /// What [`Decision::AllowAlways`] would grant, such as "Always allow in
        /// this project: Bash(cargo build:*)"; empty when Claude Code suggested no
        /// allow rule.
        #[serde(default)]
        always: String,
    },
    /// Claude asks the user to pick among options, through its `AskUserQuestion` tool;
    /// the hook waits for a [`Decision::Answered`].
    Question {
        origin: Origin,
        questions: Vec<Question>,
    },
    /// Claude has a plan and asks to carry it out, through its `ExitPlanMode` tool; the
    /// hook waits for a [`Decision`].
    Plan {
        origin: Origin,
        /// The whole plan, in Markdown.
        plan: String,
    },
    /// Claude is waiting for the user, e.g. idle or asking a question.
    NeedsInput { origin: Origin, message: String },
    /// The agent finished its turn; the hook waits for a [`Decision::Replied`] that
    /// keeps the conversation going, or anything else to let it stop.
    TaskDone {
        origin: Origin,
        /// Claude's final reply of the turn; empty when Claude Code sent none.
        #[serde(default)]
        message: String,
    },
    /// The user sent a prompt, so Claude is now working.
    PromptSubmitted { origin: Origin },
    /// Claude Code ran a tool, saw it fail, or denied it. A request for that call was
    /// answered somewhere else, such as Claude Code's own dialog, and is no longer open.
    ToolSettled {
        origin: Origin,
        tool: String,
        /// Built the same way as a request's detail, so the two can be matched.
        detail: String,
        /// What the call adds to its turn's tally; `None` for a call that adds nothing,
        /// and from a hook older than this field.
        #[serde(default)]
        step: Option<Step>,
    },
    /// Claude Code is about to run a tool; `activity` says what it is doing in a few
    /// words, such as "Editing main.rs", for the panel to show.
    ToolStarted {
        origin: Origin,
        activity: String,
        /// The shell command it runs, such as "npm test", for the working notch; empty for
        /// any other tool, and from a hook older than this field.
        #[serde(default)]
        command: String,
    },
    /// The user interrupted Codex's turn. Claude Code has no hook for it; its transcript
    /// tells instead.
    Interrupted { origin: Origin },
    /// A usage limit stopped Claude in the middle of its turn; the hook waits for a
    /// [`Decision::Continue`], for as long as the notch keeps the connection open.
    LimitReached { origin: Origin },
    /// The session was closed, or its window went on to another one.
    SessionEnded { origin: Origin },
}

impl Event {
    /// The session the event came from; `None` for one no session sent.
    #[must_use]
    pub fn origin(&self) -> Option<&Origin> {
        match self {
            Self::ShowPanel => None,
            Self::PermissionRequest { origin, .. }
            | Self::Question { origin, .. }
            | Self::Plan { origin, .. }
            | Self::NeedsInput { origin, .. }
            | Self::TaskDone { origin, .. }
            | Self::PromptSubmitted { origin }
            | Self::ToolSettled { origin, .. }
            | Self::ToolStarted { origin, .. }
            | Self::Interrupted { origin }
            | Self::LimitReached { origin }
            | Self::SessionEnded { origin } => Some(origin),
        }
    }

    /// Whether the hook that sent this event waits for a [`Decision`] on the same
    /// connection.
    #[must_use]
    pub fn awaits_decision(&self) -> bool {
        matches!(
            self,
            Self::PermissionRequest { .. }
                | Self::Question { .. }
                | Self::Plan { .. }
                | Self::TaskDone { .. }
                | Self::LimitReached { .. }
        )
    }
}

/// What a tool call adds to the tally of its turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// The agent edited these files itself; what a command changes is not known.
    Files(Vec<String>),
    /// The agent ran a shell command, whether or not it succeeded.
    Command,
}

/// One question of an `AskUserQuestion` call, in the tool input's own shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    /// The question itself; the answer is keyed by this text.
    pub question: String,
    /// A short label for the question, such as "Framework".
    #[serde(default)]
    pub header: String,
    pub options: Vec<QuestionOption>,
    /// Whether more than one option may be picked.
    #[serde(default)]
    pub multi_select: bool,
}

/// One option Claude offers for a [`Question`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionOption {
    pub label: String,
    #[serde(default)]
    pub description: String,
}

/// The notch's answer to an event whose hook waits for one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allow,
    /// Allow, and have Claude Code keep the allow rule it suggested for this request.
    AllowAlways,
    Deny,
    /// Hand the request back to Claude Code's own dialog.
    AskInApp,
    /// The options picked, keyed by each question's text; several picks for one
    /// question are joined with ", ", as Claude Code expects.
    Answered {
        answers: BTreeMap<String, String>,
    },
    /// The plan goes back to Claude, to be presented again without these steps.
    WithoutSteps {
        steps: Vec<String>,
    },
    /// The user's reply to a finished turn, which Claude takes as its next message.
    Replied {
        message: String,
    },
    /// The usage limit that stopped the session has reset, and Claude is to go on.
    Continue,
}

/// Writes `message` as one JSON line and flushes.
///
/// # Errors
///
/// Fails when the writer fails.
pub fn write_line(writer: &mut impl Write, message: &impl Serialize) -> io::Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    writer.write_all(&line)?;
    writer.flush()
}

/// Reads one JSON line. Returns `Ok(None)` when the other side closed the connection.
///
/// # Errors
///
/// Fails on I/O errors, lines over [`MAX_LINE_BYTES`], and malformed JSON.
pub fn read_line<T: DeserializeOwned>(reader: &mut impl BufRead) -> io::Result<Option<T>> {
    let mut line = String::new();
    let read = reader.take(MAX_LINE_BYTES + 1).read_line(&mut line)?;
    if read == 0 {
        return Ok(None);
    }
    // Read::take caps at MAX_LINE_BYTES + 1, so the conversion cannot truncate.
    if read as u64 > MAX_LINE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "message too long",
        ));
    }
    Ok(Some(serde_json::from_str(&line)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin() -> Origin {
        Origin {
            agent: Agent::Claude,
            session_id: "s1".to_owned(),
            project: "notchling".to_owned(),
            ancestors: vec![10, 20],
            transcript: None,
        }
    }

    #[test]
    fn events_round_trip_through_lines() {
        let events = [
            Event::PermissionRequest {
                origin: origin(),
                tool: "Bash".to_owned(),
                description: "Build release binary".to_owned(),
                detail: "cargo build\n--release".to_owned(),
                always: "Always allow in this project: Bash(cargo build:*)".to_owned(),
            },
            Event::Question {
                origin: origin(),
                questions: vec![Question {
                    question: "Which framework?".to_owned(),
                    header: "Framework".to_owned(),
                    options: vec![QuestionOption {
                        label: "React".to_owned(),
                        description: "Component library".to_owned(),
                    }],
                    multi_select: true,
                }],
            },
            Event::NeedsInput {
                origin: origin(),
                message: "Claude is waiting".to_owned(),
            },
            Event::TaskDone {
                origin: origin(),
                message: "Done. All tests pass.".to_owned(),
            },
            Event::PromptSubmitted { origin: origin() },
            Event::ToolStarted {
                origin: origin(),
                activity: "Run the tests".to_owned(),
                command: "npm test".to_owned(),
            },
            Event::ToolSettled {
                origin: origin(),
                tool: "Bash".to_owned(),
                detail: "cargo build".to_owned(),
                step: Some(Step::Command),
            },
        ];
        let mut wire = Vec::new();
        for event in &events {
            write_line(&mut wire, event).expect("writing to a Vec succeeds");
        }
        let mut reader = wire.as_slice();
        for event in &events {
            let got: Event = read_line(&mut reader)
                .expect("valid line")
                .expect("not at end");
            assert_eq!(&got, event);
        }
        assert_eq!(read_line::<Event>(&mut reader).expect("clean end"), None);
    }

    #[test]
    fn decisions_use_snake_case_names() {
        let mut wire = Vec::new();
        write_line(&mut wire, &Decision::AskInApp).expect("writing to a Vec succeeds");
        assert_eq!(wire, b"\"ask_in_app\"\n");

        let answered = Decision::Answered {
            answers: BTreeMap::from([("Which framework?".to_owned(), "React".to_owned())]),
        };
        let mut wire = Vec::new();
        write_line(&mut wire, &answered).expect("writing to a Vec succeeds");
        let got: Decision = read_line(&mut wire.as_slice())
            .expect("valid line")
            .expect("not at end");
        assert_eq!(got, answered);
    }

    #[test]
    fn questions_read_claude_codes_camel_case_input() {
        let question: Question = serde_json::from_str(
            r#"{"question":"Which?","header":"Pick","options":[{"label":"A"}],"multiSelect":true}"#,
        )
        .expect("tool input parses");
        assert!(question.multi_select);
        assert_eq!(question.options[0].description, "");
    }

    #[test]
    fn oversized_and_malformed_lines_are_errors() {
        // Exactly MAX_LINE_BYTES + 1 bytes without a newline.
        let huge = vec![b'x'; usize::try_from(MAX_LINE_BYTES + 1).expect("fits in usize")];
        assert!(read_line::<Decision>(&mut huge.as_slice()).is_err());
        assert!(read_line::<Decision>(&mut b"{not json}\n".as_slice()).is_err());
    }
}
