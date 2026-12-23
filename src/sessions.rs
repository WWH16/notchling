//! The agent sessions the notch has heard from, for the panel's Sessions tab.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};

use crate::awake::{KeepAwake, Phase};
use crate::protocol::Event;
use crate::usage::Provider;

/// How long a session whose turn is over stays listed.
const ENDED_KEPT: Duration = Duration::from_secs(60 * 60);

/// What a session does between its tool calls.
const THINKING: &str = "Thinking";

/// A tool call, in the words the notch has for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    /// Such as "Editing main.rs".
    pub activity: String,
    /// The shell command it runs, such as "npm test"; empty for any other tool.
    pub command: String,
}

/// One session, as its hook events tell it.
#[derive(Debug)]
struct Session {
    provider: Provider,
    project: String,
    /// Process ids above the last hook that looked them up, by which the session's window
    /// is found.
    ancestors: Vec<u32>,
    first_heard: Instant,
    heard: Instant,
    /// The tool it runs; `None` between two.
    tool: Option<Tool>,
    /// When and how its last turn ended; `None` from the next one on, and while only its
    /// silence says so.
    ended: Option<(Instant, Status)>,
}

/// Where a listed session stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Working,
    /// It asked the user something in the middle of its turn.
    Waiting,
    Finished,
    /// Its turn ended early: the user interrupted it.
    Stopped,
    /// Its turn ended early: a usage limit was reached. It goes on by itself once that
    /// resets, when the notch knows at what time.
    Limited(Option<DateTime<Utc>>),
}

/// A session as the panel lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed<'a> {
    pub id: &'a str,
    pub provider: Provider,
    pub project: &'a str,
    pub status: Status,
    pub doing: &'a str,
    /// How long it has been working or waiting, or how long ago its turn ended.
    pub time: Duration,
    /// Whether the processes it runs in are known, so its window can be found.
    pub has_process: bool,
}

/// Every session heard from since the notch started, by its id, less those that ended.
// ponytail: a session that closes without its SessionEnd hook stays until the notch
// quits, some hundred bytes each; the list drops it after ENDED_KEPT.
#[derive(Debug, Default)]
pub struct Sessions(HashMap<String, Session>);

impl Sessions {
    /// Takes in what `event`, received at `now`, says about its session.
    pub fn take(&mut self, event: &Event, now: Instant) {
        let Some(origin) = event.origin() else {
            return;
        };
        if matches!(event, Event::SessionEnded { .. }) {
            self.0.remove(&origin.session_id);
            return;
        }
        let session = self
            .0
            .entry(origin.session_id.clone())
            .or_insert_with(|| Session {
                provider: origin.agent.into(),
                project: String::new(),
                ancestors: Vec::new(),
                first_heard: now,
                heard: now,
                tool: None,
                ended: None,
            });
        session.heard = now;
        session.project.clone_from(&origin.project);
        if !origin.ancestors.is_empty() {
            session.ancestors.clone_from(&origin.ancestors);
        }
        match event {
            Event::PromptSubmitted { .. } => session.think(),
            Event::ToolStarted {
                activity, command, ..
            } => {
                session.tool = Some(Tool {
                    activity: activity.clone(),
                    command: command.clone(),
                });
                session.ended = None;
            }
            Event::ToolSettled { .. } => session.tool = None,
            Event::TaskDone { .. } => session.ended = Some((now, Status::Finished)),
            Event::LimitReached { .. } => session.ended = Some((now, Status::Limited(None))),
            _ => {}
        }
    }

    /// Session `id`, which a usage limit stopped, goes on by itself after `resets_at`, or no
    /// longer does.
    pub fn goes_on(&mut self, id: &str, resets_at: Option<DateTime<Utc>>) {
        let ended = self
            .0
            .get_mut(id)
            .and_then(|session| session.ended.as_mut());
        if let Some((_, status @ Status::Limited(_))) = ended {
            *status = Status::Limited(resets_at);
        }
    }

    /// The user replied to session `id` on the notch, so it starts another turn.
    pub fn replied(&mut self, id: &str, now: Instant) {
        if let Some(session) = self.0.get_mut(id) {
            session.heard = now;
            session.think();
        }
    }

    /// Forgets session `id`, such as once its window is gone.
    pub fn forget(&mut self, id: &str) {
        self.0.remove(id);
    }

    /// The tool session `id` runs; `None` between two, or when the session is unknown.
    #[must_use]
    pub fn tool(&self, id: &str) -> Option<&Tool> {
        self.0.get(id)?.tool.as_ref()
    }

    /// Whose session `id` is; `None` when it is unknown.
    #[must_use]
    pub fn provider(&self, id: &str) -> Option<Provider> {
        Some(self.0.get(id)?.provider)
    }

    /// The processes above session `id`; empty when unknown.
    #[must_use]
    pub fn ancestors(&self, id: &str) -> &[u32] {
        self.0.get(id).map_or(&[], |session| &session.ancestors)
    }

    /// The processes above the session of `provider` heard from last, when it has any.
    #[must_use]
    pub fn latest_ancestors(&self, provider: Provider) -> Option<&[u32]> {
        self.0
            .values()
            .filter(|session| session.provider == provider && !session.ancestors.is_empty())
            .max_by_key(|session| session.heard)
            .map(|session| session.ancestors.as_slice())
    }

    /// The sessions to list at `now`: those in a turn, as `awake` knows them, in the order
    /// they were first heard from, then those whose turn is over, the latest first.
    #[must_use]
    pub fn listed(&self, awake: &KeepAwake, now: Instant) -> Vec<Listed<'_>> {
        let mut running = Vec::new();
        let mut ended = Vec::new();
        for (id, session) in &self.0 {
            let (status, since) = match (awake.phase(id), session.ended) {
                (Some(Phase::Working(since)), _) => (Status::Working, since),
                // Claude Code also says it waits once a session whose turn is over rests a
                // minute.
                (Some(Phase::Waiting(since)), None) => (Status::Waiting, since),
                (_, Some((at, how))) => (how, at),
                (None, None) => (Status::Stopped, session.heard),
            };
            let time = now.saturating_duration_since(since);
            let listed = Listed {
                id,
                provider: session.provider,
                project: &session.project,
                status,
                doing: session
                    .tool
                    .as_ref()
                    .map_or(THINKING, |tool| tool.activity.as_str()),
                time,
                has_process: !session.ancestors.is_empty(),
            };
            match status {
                Status::Working | Status::Waiting => running.push((session.first_heard, listed)),
                // It is not over yet.
                Status::Limited(Some(_)) => ended.push(listed),
                Status::Finished | Status::Stopped | Status::Limited(None) => {
                    if time < ENDED_KEPT {
                        ended.push(listed);
                    }
                }
            }
        }
        // Ids settle a tie, so rows never swap from one second to the next.
        running.sort_by_key(|&(first_heard, ref listed)| (first_heard, listed.id));
        ended.sort_by_key(|listed| (listed.time, listed.id));
        running
            .into_iter()
            .map(|(_, listed)| listed)
            .chain(ended)
            .collect()
    }
}

impl Session {
    /// A turn starts: nothing is known yet of what it will do.
    fn think(&mut self) {
        self.tool = None;
        self.ended = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Agent, Origin};

    fn origin(session_id: &str, agent: Agent, ancestors: &[u32]) -> Origin {
        Origin {
            agent,
            session_id: session_id.to_owned(),
            project: "notchling".to_owned(),
            ancestors: ancestors.to_vec(),
            transcript: None,
        }
    }

    fn prompt(session_id: &str, agent: Agent, ancestors: &[u32]) -> Event {
        Event::PromptSubmitted {
            origin: origin(session_id, agent, ancestors),
        }
    }

    fn tool(session_id: &str, activity: &str) -> Event {
        Event::ToolStarted {
            origin: origin(session_id, Agent::Claude, &[]),
            activity: activity.to_owned(),
            command: String::new(),
        }
    }

    fn done(session_id: &str) -> Event {
        Event::TaskDone {
            origin: origin(session_id, Agent::Claude, &[7]),
            message: String::new(),
        }
    }

    #[test]
    fn the_latest_session_of_a_provider_is_the_one_to_open() {
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let mut sessions = Sessions::default();
        assert_eq!(sessions.latest_ancestors(Provider::Claude), None);
        sessions.take(&prompt("a", Agent::Claude, &[1, 2]), at(0));
        sessions.take(&prompt("b", Agent::Claude, &[3]), at(1));
        sessions.take(&prompt("g", Agent::Gemini, &[9]), at(2));
        assert_eq!(sessions.latest_ancestors(Provider::Claude), Some(&[3][..]));

        // A tool call carries no processes, and the ones already known stay.
        sessions.take(&tool("a", "Editing main.rs"), at(3));
        assert_eq!(
            sessions.latest_ancestors(Provider::Claude),
            Some(&[1, 2][..])
        );
        sessions.take(&tool("c", "Editing main.rs"), at(4));
        assert_eq!(
            sessions.latest_ancestors(Provider::Claude),
            Some(&[1, 2][..]),
            "c has no window to open"
        );
        assert_eq!(sessions.latest_ancestors(Provider::ChatGpt), None);
    }

    #[test]
    fn sessions_in_a_turn_come_first_and_the_rest_by_when_they_ended() {
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let mut sessions = Sessions::default();
        let mut awake = KeepAwake::default();
        for (secs, id) in ["works", "waits", "early", "late", "cut"]
            .into_iter()
            .enumerate()
        {
            let now = at(secs as u64);
            sessions.take(&prompt(id, Agent::Claude, &[]), now);
            awake.started(id.to_owned(), None, now);
        }
        sessions.take(&tool("works", "Editing main.rs"), at(10));
        sessions.take(&done("early"), at(20));
        awake.stopped("early", at(20));
        sessions.take(&done("late"), at(30));
        awake.stopped("late", at(30));
        awake.needs_input("waits", at(40));
        awake.stopped("cut", at(50));
        // A finished session that rests a minute says it waits; its turn is still over.
        awake.needs_input("late", at(90));

        let rows = |sessions: &Sessions, awake: &KeepAwake, now| -> Vec<(String, Status, u64)> {
            let listed = sessions.listed(awake, now);
            let row = |one: &Listed| (one.id.to_owned(), one.status, one.time.as_secs());
            listed.iter().map(row).collect()
        };
        let row = |id: &str, status, secs| (id.to_owned(), status, secs);
        assert_eq!(
            rows(&sessions, &awake, at(100)),
            [
                row("works", Status::Working, 100),
                row("waits", Status::Waiting, 60),
                row("late", Status::Finished, 70),
                row("early", Status::Finished, 80),
                row("cut", Status::Stopped, 96),
            ]
        );
        assert_eq!(sessions.listed(&awake, at(100))[0].doing, "Editing main.rs");

        // A reply starts the next turn; one that ended an hour ago is no longer listed.
        sessions.replied("early", at(100));
        awake.started("early".to_owned(), None, at(100));
        let now = at(30) + ENDED_KEPT;
        let ids: Vec<String> = rows(&sessions, &awake, now)
            .into_iter()
            .map(|(id, ..)| id)
            .collect();
        assert_eq!(ids, ["works", "waits", "early"]);
        assert_eq!(sessions.listed(&awake, now)[2].doing, THINKING);
    }

    #[test]
    fn a_limit_stops_a_session_until_its_next_turn() {
        let now = Instant::now();
        let mut sessions = Sessions::default();
        let mut awake = KeepAwake::default();
        let status = |sessions: &Sessions, awake: &KeepAwake| sessions.listed(awake, now)[0].status;
        sessions.take(&prompt("a", Agent::Claude, &[]), now);
        awake.started("a".to_owned(), None, now);
        let origin = origin("a", Agent::Claude, &[]);
        sessions.take(&Event::LimitReached { origin }, now);
        awake.stopped("a", now);
        assert_eq!(status(&sessions, &awake), Status::Limited(None));
        awake.needs_input("a", now);
        let resets_at = Some(DateTime::UNIX_EPOCH);
        sessions.goes_on("a", resets_at);
        let limited = Status::Limited(resets_at);
        assert_eq!(status(&sessions, &awake), limited, "after a minute");
        let later = now + 5 * ENDED_KEPT;
        assert_eq!(sessions.listed(&awake, later).len(), 1, "until it goes on");
        sessions.goes_on("a", None);
        assert!(sessions.listed(&awake, later).is_empty());

        sessions.take(&prompt("a", Agent::Claude, &[]), now);
        awake.started("a".to_owned(), None, now);
        sessions.goes_on("a", resets_at);
        assert_eq!(status(&sessions, &awake), Status::Working);
    }

    #[test]
    fn each_session_keeps_its_own_tool() {
        let now = Instant::now();
        let mut sessions = Sessions::default();
        sessions.take(&tool("a", "Editing main.rs"), now);
        sessions.take(&tool("b", "Running npm test"), now);
        let activity = |sessions: &Sessions, id| sessions.tool(id).map(|t| t.activity.clone());
        assert_eq!(activity(&sessions, "a").as_deref(), Some("Editing main.rs"));
        let settled = Event::ToolSettled {
            origin: origin("b", Agent::Claude, &[]),
            tool: "Bash".to_owned(),
            detail: String::new(),
            step: None,
        };
        sessions.take(&settled, now);
        assert_eq!(activity(&sessions, "b"), None, "between tools");
        assert_eq!(activity(&sessions, "a").as_deref(), Some("Editing main.rs"));
    }

    #[test]
    fn a_closed_session_is_forgotten() {
        let now = Instant::now();
        let mut sessions = Sessions::default();
        sessions.take(&done("a"), now);
        assert_eq!(sessions.ancestors("a"), [7]);
        let origin = origin("a", Agent::Claude, &[]);
        sessions.take(&Event::SessionEnded { origin }, now);
        assert!(sessions.listed(&KeepAwake::default(), now).is_empty());
        assert!(sessions.ancestors("a").is_empty());
    }
}
