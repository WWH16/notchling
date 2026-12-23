//! The notch side of the pipe: accepts hook connections and routes their events.

use std::fs::File;
use std::io::BufReader;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};

use crate::config::Config;
use crate::limit;
use crate::pipe::{self, Listener};
use crate::plan::Plan;
use crate::protocol::{self, Agent, Decision, Event, Origin};
use crate::requests::{Ask, Request, RequestId, Requests};
use crate::turns::Turns;

/// How often a waiting request checks whether its hook process is still there.
const DISCONNECT_CHECK: Duration = Duration::from_millis(250);

/// Pause after a failed accept, so a persistent error cannot spin a core.
const ACCEPT_RETRY: Duration = Duration::from_millis(100);

/// Something the UI should react to.
#[derive(Debug)]
pub enum Update {
    /// A second launch asked the running app to open and pin the detail panel.
    ShowPanel,
    /// The request queue changed; redraw the request card.
    Requests,
    /// A session event other than a permission request.
    Session(Event),
    /// A session that a usage limit stopped goes on by itself after `resets_at`, or no
    /// longer does.
    GoesOn {
        session_id: String,
        resets_at: Option<DateTime<Utc>>,
    },
}

/// Serves hook connections on background threads until the process exits.
///
/// `notify` runs on those threads, so it should hand the update to the UI thread.
pub fn spawn(
    mut listener: Listener,
    requests: Arc<Mutex<Requests>>,
    notify: impl Fn(Update) + Send + Clone + 'static,
) {
    let turns = Arc::new(Mutex::new(Turns::default()));
    thread::spawn(move || {
        loop {
            match listener.accept() {
                Ok(connection) => {
                    let requests = Arc::clone(&requests);
                    let turns = Arc::clone(&turns);
                    let notify = notify.clone();
                    thread::spawn(move || {
                        handle(&connection, &requests, &turns, &notify, &Config::load());
                    });
                }
                Err(_) => thread::sleep(ACCEPT_RETRY),
            }
        }
    });
}

fn handle(
    connection: &File,
    requests: &Mutex<Requests>,
    turns: &Mutex<Turns>,
    notify: &impl Fn(Update),
    config: &Config,
) {
    let Ok(Some(event)) = protocol::read_line::<Event>(&mut BufReader::new(connection)) else {
        return;
    };
    match event {
        Event::ShowPanel => notify(Update::ShowPanel),
        Event::PermissionRequest {
            origin,
            tool,
            description,
            detail,
            always,
        } => {
            // Codex asks only to leave its sandbox, which is the user's to decide.
            if origin.agent != Agent::Codex && config.auto_accept_tool_requests() {
                // Auto-accept is one Allow for this call, never a persistent rule.
                let _ = protocol::write_line(&mut &*connection, &Decision::Allow);
                return;
            }
            let ask = Ask::Permission {
                tool,
                description,
                detail,
                always,
            };
            wait_for_answer(connection, requests, notify, origin, ask);
        }
        Event::Question { origin, questions } => {
            wait_for_answer(
                connection,
                requests,
                notify,
                origin,
                Ask::Questions(questions),
            );
        }
        // Approving a plan is the user's, even while tool requests are allowed by
        // themselves.
        Event::Plan { origin, plan } => {
            let ask = Ask::Plan(Plan::parse(&plan));
            wait_for_answer(connection, requests, notify, origin, ask);
        }
        Event::ToolSettled {
            origin,
            tool,
            detail,
            step,
        } => {
            if let Some(step) = step.clone() {
                lock_turns(turns).took(&origin.session_id, step);
            }
            if lock(requests).settle(&origin.session_id, &tool, &detail) > 0 {
                notify(Update::Requests);
            }
            // A tool that ran also says its session is at work.
            notify(Update::Session(Event::ToolSettled {
                origin,
                tool,
                detail,
                step,
            }));
        }
        Event::TaskDone { origin, message } => {
            // The turn is over, so nothing else from it can still be waiting for an
            // answer; what is left is the user's chance to reply.
            lock(requests).settle_session(&origin.session_id);
            let ask = Ask::Reply {
                message: message.clone(),
                tally: lock_turns(turns).summary(&origin.session_id, Instant::now()),
            };
            let session_id = origin.session_id.clone();
            let (id, decision) = queue(requests, origin.clone(), ask);
            notify(Update::Requests);
            // After queueing, so the UI finds the card, such as to drop it while the
            // notch hides behind a fullscreen app.
            notify(Update::Session(Event::TaskDone { origin, message }));
            let answer = wait(connection, requests, notify, id, &decision);
            // Claude goes on with the reply as its next turn, with no prompt to say so.
            if matches!(answer, Some(Decision::Replied { .. })) {
                lock_turns(turns).started(session_id, Instant::now());
            }
        }
        Event::PromptSubmitted { ref origin } => {
            lock_turns(turns).started(origin.session_id.clone(), Instant::now());
            // A prompt typed in Claude Code answers the session's reply card.
            if lock(requests).settle_session(&origin.session_id) > 0 {
                notify(Update::Requests);
            }
            notify(Update::Session(event));
        }
        Event::Interrupted { ref origin } => {
            // Codex ends the shell that runs the hook, not the hook itself.
            if lock(requests).settle_session(&origin.session_id) > 0 {
                notify(Update::Requests);
            }
            notify(Update::Session(event));
        }
        Event::LimitReached { ref origin } => {
            let gone_on = lock_turns(turns).limited(origin.session_id.clone());
            let session_id = origin.session_id.clone();
            let transcript = origin.transcript.clone();
            notify(Update::Session(event));
            if let Some(transcript) = transcript {
                limit::wait(connection, &transcript, &gone_on, |resets_at| {
                    notify(Update::GoesOn {
                        session_id: session_id.clone(),
                        resets_at,
                    });
                });
            }
        }
        Event::SessionEnded { ref origin } => {
            lock_turns(turns).closed(&origin.session_id);
            notify(Update::Session(event));
        }
        other => notify(Update::Session(other)),
    }
}

/// Queues `ask` on the notch and writes the answer back to its hook, or drops it once
/// the hook goes away.
fn wait_for_answer(
    connection: &File,
    requests: &Mutex<Requests>,
    notify: &impl Fn(Update),
    origin: Origin,
    ask: Ask,
) {
    let (id, decision) = queue(requests, origin, ask);
    notify(Update::Requests);
    wait(connection, requests, notify, id, &decision);
}

/// Queues `ask`, returning its id and where its answer arrives.
fn queue(requests: &Mutex<Requests>, origin: Origin, ask: Ask) -> (RequestId, Receiver<Decision>) {
    let (reply, decision) = mpsc::channel();
    let request = Request {
        agent: origin.agent,
        session_id: origin.session_id,
        project: origin.project,
        ancestors: origin.ancestors,
        ask,
    };
    // The hook reads the same setting once its event is sent, so it waits as long.
    let expires = Instant::now() + Config::load().hook_timeout();
    (lock(requests).push(request, expires, reply), decision)
}

/// Writes the answer to request `id` back to its hook and returns it, or drops the request
/// once the hook goes away.
fn wait(
    connection: &File,
    requests: &Mutex<Requests>,
    notify: &impl Fn(Update),
    id: RequestId,
    decision: &Receiver<Decision>,
) -> Option<Decision> {
    loop {
        match decision.recv_timeout(DISCONNECT_CHECK) {
            Ok(decision) => {
                // A write failure means the hook already gave up; nothing to do.
                let _ = protocol::write_line(&mut &*connection, &decision);
                return Some(decision);
            }
            Err(RecvTimeoutError::Timeout) if pipe::peer_closed(connection) => {
                // The hook timed out or Claude Code cancelled it.
                lock(requests).remove(id);
                notify(Update::Requests);
                return None;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return None,
        }
    }
}

fn lock_turns(turns: &Mutex<Turns>) -> std::sync::MutexGuard<'_, Turns> {
    turns.lock().expect("turns lock poisoned")
}

fn lock(requests: &Mutex<Requests>) -> std::sync::MutexGuard<'_, Requests> {
    requests.lock().expect("requests lock poisoned")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_claude_and_gemini_tool_requests_are_allowed_unasked() {
        let name = format!(r"\\.\pipe\notchling-test-{}-auto", std::process::id());
        let mut listener = Listener::bind(&name).expect("fresh pipe name");
        let mut answer = |event: &Event, config: &Config| {
            let client = pipe::connect(&name).expect("listener is bound");
            let connection = listener.accept().expect("client is connected");
            protocol::write_line(&mut &client, event).expect("event is sent");
            let requests = Mutex::new(Requests::default());
            // The user denies every card, so an Allow is the notch's own.
            let deny_card = |_| {
                let mut requests = lock(&requests);
                if let Some(id) = requests.front().map(|card| card.id) {
                    requests.decide(id, Decision::Deny);
                }
            };
            handle(
                &connection,
                &requests,
                &Mutex::default(),
                &deny_card,
                config,
            );
            protocol::read_line::<Decision>(&mut BufReader::new(client))
                .expect("valid line")
                .expect("the hook gets an answer")
        };

        let origin = |agent| Origin {
            agent,
            session_id: "s".to_owned(),
            project: "p".to_owned(),
            ancestors: Vec::new(),
            transcript: None,
        };
        let tool_request = |agent| Event::PermissionRequest {
            origin: origin(agent),
            tool: "Bash".to_owned(),
            description: String::new(),
            detail: "npm test".to_owned(),
            always: String::new(),
        };
        let review = Config::default();
        let mut auto = Config::default();
        auto.set_auto_accept_tool_requests(true);

        for agent in [Agent::Claude, Agent::Gemini] {
            let request = tool_request(agent);
            assert_eq!(answer(&request, &auto), Decision::Allow, "{agent:?}, on");
            assert_eq!(answer(&request, &review), Decision::Deny, "{agent:?}, off");
        }
        for event in [
            tool_request(Agent::Codex),
            Event::Question {
                origin: origin(Agent::Claude),
                questions: Vec::new(),
            },
            Event::Plan {
                origin: origin(Agent::Claude),
                plan: "1. One".to_owned(),
            },
            Event::TaskDone {
                origin: origin(Agent::Claude),
                message: String::new(),
            },
        ] {
            assert_eq!(answer(&event, &auto), Decision::Deny, "{event:?}");
        }
    }
}
