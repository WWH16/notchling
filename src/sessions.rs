//! The agent sessions the notch has heard from.

use std::collections::HashMap;
use std::time::Instant;

use crate::protocol::Origin;
use crate::usage::Provider;

/// One session, as its latest hook event tells it.
#[derive(Debug)]
struct Session {
    provider: Provider,
    /// Process ids above the last hook that looked them up, by which the session's window
    /// is found.
    ancestors: Vec<u32>,
    heard: Instant,
}

/// Every session heard from since the notch started, by its id.
#[derive(Debug, Default)]
pub struct Sessions(HashMap<String, Session>);

impl Sessions {
    /// An event came from `origin` at `now`.
    pub fn heard(&mut self, origin: &Origin, now: Instant) {
        let session = self
            .0
            .entry(origin.session_id.clone())
            .or_insert_with(|| Session {
                provider: origin.agent.into(),
                ancestors: Vec::new(),
                heard: now,
            });
        session.heard = now;
        if !origin.ancestors.is_empty() {
            session.ancestors.clone_from(&origin.ancestors);
        }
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
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::protocol::Agent;

    fn origin(session_id: &str, agent: Agent, ancestors: &[u32]) -> Origin {
        Origin {
            agent,
            session_id: session_id.to_owned(),
            project: "notchling".to_owned(),
            ancestors: ancestors.to_vec(),
            transcript: None,
        }
    }

    #[test]
    fn the_latest_session_of_a_provider_is_the_one_to_open() {
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let mut sessions = Sessions::default();
        assert_eq!(sessions.latest_ancestors(Provider::Claude), None);
        sessions.heard(&origin("a", Agent::Claude, &[1, 2]), at(0));
        sessions.heard(&origin("b", Agent::Claude, &[3]), at(1));
        sessions.heard(&origin("g", Agent::Gemini, &[9]), at(2));
        assert_eq!(sessions.latest_ancestors(Provider::Claude), Some(&[3][..]));

        // A tool call carries no processes, and the ones already known stay.
        sessions.heard(&origin("a", Agent::Claude, &[]), at(3));
        assert_eq!(
            sessions.latest_ancestors(Provider::Claude),
            Some(&[1, 2][..])
        );
        sessions.heard(&origin("c", Agent::Claude, &[]), at(4));
        assert_eq!(
            sessions.latest_ancestors(Provider::Claude),
            Some(&[1, 2][..]),
            "c has no window to open"
        );
        assert_eq!(sessions.latest_ancestors(Provider::ChatGpt), None);
    }
}
