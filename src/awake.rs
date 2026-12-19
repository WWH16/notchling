//! Keeps the PC from sleeping while any Claude Code session is working, says how long
//! they have been at it, and whether any waits on the user.
//!
//! The display may still turn off; only system sleep is blocked. Windows ties the
//! request to the calling thread, so every method must run on the UI thread.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};

/// A working session that has been silent for this long is dropped. Every tool call
/// reports once it has run, so this has to outlast the longest single call.
pub const SAFETY_RELEASE: Duration = Duration::from_secs(2 * 60 * 60);

/// How long after a session stops a tool call's report is taken as a straggler from the
/// turn that just ended. Those reports run in the background, so one can arrive late.
const STRAGGLER_WINDOW: Duration = Duration::from_secs(5);

/// When a working session started its turn, when it was last heard from, and where
/// its transcript is.
#[derive(Debug, Clone)]
struct Work {
    since: Instant,
    heard: Instant,
    /// Read for an interrupt, which no hook of Claude Code's reports. `None` for other
    /// agents, and after a reply from the notch until the session's next tool call says where it is.
    transcript: Option<PathBuf>,
}

/// What a session in the middle of a turn is at, and since when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Working(Instant),
    /// It waits on the user.
    Waiting(Instant),
}

/// The sessions at work, in what the notch says of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AtWork<'a> {
    /// The one that has been at it the longest.
    pub longest: &'a str,
    /// For how long that one has.
    pub time: Duration,
    /// How many there are.
    pub sessions: usize,
}

/// Sessions currently working, and whether sleep is being blocked for them.
#[derive(Debug, Default)]
pub struct KeepAwake {
    working: HashMap<String, Work>,
    /// When each session last stopped, kept for [`STRAGGLER_WINDOW`].
    stopped: HashMap<String, Instant>,
    /// Sessions that asked for the user, and when.
    waiting: HashMap<String, Instant>,
    holding: bool,
}

impl KeepAwake {
    /// A session started working, e.g. the user sent a prompt.
    pub fn started(&mut self, session_id: String, transcript: Option<PathBuf>, now: Instant) {
        self.stopped.remove(&session_id);
        self.waiting.remove(&session_id);
        let work = Work {
            since: now,
            heard: now,
            transcript,
        };
        self.working.insert(session_id, work);
        self.apply();
    }

    /// A session ran a tool, so it is working even if no prompt was seen: the notch
    /// started mid-turn, or Claude went on after the user answered it. Its working time
    /// keeps counting from where it began.
    pub fn active(&mut self, session_id: &str, transcript: Option<PathBuf>, now: Instant) {
        let straggler = self
            .stopped
            .get(session_id)
            .is_some_and(|at| now.saturating_duration_since(*at) < STRAGGLER_WINDOW);
        if straggler {
            return;
        }
        self.waiting.remove(session_id);
        match self.working.get_mut(session_id) {
            Some(work) => {
                work.heard = now;
                if transcript.is_some() {
                    work.transcript = transcript;
                }
            }
            None => {
                let work = Work {
                    since: now,
                    heard: now,
                    transcript,
                };
                self.working.insert(session_id.to_owned(), work);
            }
        }
        self.apply();
    }

    /// A session stopped working at `now`: it finished its turn, or was interrupted.
    pub fn stopped(&mut self, session_id: &str, now: Instant) {
        self.working.remove(session_id);
        self.waiting.remove(session_id);
        self.stopped.insert(session_id.to_owned(), now);
        self.apply();
    }

    /// A session stopped at `now` to wait on the user: for an answer, or, idle, for the
    /// next prompt. It waits until it goes on or ends its turn.
    pub fn needs_input(&mut self, session_id: &str, now: Instant) {
        self.stopped(session_id, now);
        self.waiting.insert(session_id.to_owned(), now);
    }

    /// What the session is at; `None` while it rests or is not known.
    #[must_use]
    pub fn phase(&self, session_id: &str) -> Option<Phase> {
        let working = self.working.get(session_id);
        working
            .map(|work| Phase::Working(work.since))
            .or_else(|| self.waiting.get(session_id).copied().map(Phase::Waiting))
    }

    /// Whether any session waits on the user.
    #[must_use]
    pub fn any_waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// Stops the sessions whose turn the user interrupted, which no hook reports.
    /// `interrupted_ago` reads a transcript and says how long ago its last turn was
    /// interrupted, if it was; an interrupt from before a turn began ended an earlier one.
    pub fn end_interrupted(
        &mut self,
        now: Instant,
        interrupted_ago: impl Fn(&Path) -> Option<Duration>,
    ) {
        let interrupted: Vec<String> = self
            .working
            .iter()
            .filter(|(_, work)| {
                work.transcript
                    .as_deref()
                    .and_then(&interrupted_ago)
                    .is_some_and(|ago| ago < now.saturating_duration_since(work.since))
            })
            .map(|(session_id, _)| session_id.clone())
            .collect();
        for session_id in interrupted {
            self.stopped(&session_id, now);
        }
    }

    /// Those of the sessions working at `now` that `counts` takes in, or `None` while
    /// there are none.
    #[must_use]
    pub fn at_work(&self, now: Instant, counts: impl Fn(&str) -> bool) -> Option<AtWork<'_>> {
        let working = || self.working.iter().filter(|(id, _)| counts(id));
        // Ids settle a tie, so the notch does not swap between two sessions.
        let (longest, work) = working().min_by_key(|(id, work)| (work.since, id.as_str()))?;
        Some(AtWork {
            longest,
            time: now.saturating_duration_since(work.since),
            sessions: working().count(),
        })
    }

    /// Forgets sessions not heard from for longer than [`SAFETY_RELEASE`].
    pub fn expire(&mut self, now: Instant) {
        self.working
            .retain(|_, work| now.saturating_duration_since(work.heard) < SAFETY_RELEASE);
        self.waiting
            .retain(|_, at| now.saturating_duration_since(*at) < SAFETY_RELEASE);
        self.stopped
            .retain(|_, at| now.saturating_duration_since(*at) < STRAGGLER_WINDOW);
        self.apply();
    }

    fn apply(&mut self) {
        let wanted = !self.working.is_empty();
        if wanted == self.holding {
            return;
        }
        let flags = if wanted {
            ES_CONTINUOUS | ES_SYSTEM_REQUIRED
        } else {
            ES_CONTINUOUS
        };
        // SAFETY: SetThreadExecutionState only changes this thread's power request.
        unsafe { SetThreadExecutionState(flags) };
        self.holding = wanted;
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        self.working.clear();
        self.apply();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The longest-working session, its seconds, and how many work.
    fn at_work(awake: &KeepAwake, now: Instant) -> Option<(&str, u64, usize)> {
        awake
            .at_work(now, |_| true)
            .map(|at_work| (at_work.longest, at_work.time.as_secs(), at_work.sessions))
    }

    #[test]
    fn holds_while_any_session_works() {
        let now = Instant::now();
        let mut awake = KeepAwake::default();
        awake.started("a".to_owned(), None, now);
        awake.started("b".to_owned(), None, now);
        assert!(awake.holding);
        awake.stopped("a", now);
        assert!(awake.holding, "b is still working");
        awake.stopped("b", now);
        assert!(!awake.holding);
    }

    #[test]
    fn a_tool_call_marks_its_session_working_and_keeps_its_start() {
        let start = Instant::now();
        let mut awake = KeepAwake::default();
        awake.active("a", None, start);
        assert!(awake.holding, "seen mid-turn, with no prompt");
        let later = start + Duration::from_secs(120);
        awake.active("a", None, later);
        assert_eq!(at_work(&awake, later), Some(("a", 120, 1)));

        // Heard from at `later`, so the safety window runs from there.
        awake.expire(start + SAFETY_RELEASE);
        assert!(awake.holding);
        awake.expire(later + SAFETY_RELEASE);
        assert!(!awake.holding);
    }

    #[test]
    fn a_late_report_from_a_finished_turn_does_not_restart_it() {
        let start = Instant::now();
        let mut awake = KeepAwake::default();
        awake.started("a".to_owned(), None, start);
        awake.stopped("a", start);
        awake.active("a", None, start + Duration::from_secs(1));
        assert!(!awake.holding, "a straggler");
        awake.active("a", None, start + STRAGGLER_WINDOW);
        assert!(awake.holding, "a new turn's tool call");
    }

    #[test]
    fn activity_counts_sessions_and_times_the_longest() {
        let start = Instant::now();
        let mut awake = KeepAwake::default();
        assert_eq!(at_work(&awake, start), None);
        awake.started("a".to_owned(), None, start);
        awake.started("b".to_owned(), None, start + Duration::from_secs(60));
        let later = start + Duration::from_secs(300);
        assert_eq!(at_work(&awake, later), Some(("a", 300, 2)));
        let other = awake.at_work(later, |id| id != "a");
        assert_eq!(
            other.map(|at_work| (at_work.longest, at_work.sessions)),
            Some(("b", 1)),
            "a does not count"
        );
        awake.stopped("a", later);
        assert_eq!(at_work(&awake, later), Some(("b", 240, 1)));
    }

    #[test]
    fn silent_sessions_are_released_after_the_safety_window() {
        let start = Instant::now();
        let mut awake = KeepAwake::default();
        awake.started("a".to_owned(), None, start);
        awake.expire(start + SAFETY_RELEASE - Duration::from_secs(1));
        assert!(awake.holding, "still inside the window");
        awake.expire(start + SAFETY_RELEASE);
        assert!(!awake.holding);
    }

    #[test]
    fn an_interrupt_ends_its_turn_but_not_the_next_one() {
        let start = Instant::now();
        let mut awake = KeepAwake::default();
        let transcript = PathBuf::from("a.jsonl");
        awake.started("a".to_owned(), Some(transcript.clone()), start);
        let later = start + Duration::from_secs(10);
        awake.end_interrupted(later, |_| Some(Duration::from_secs(20)));
        assert!(awake.holding, "interrupted before this turn began");
        awake.end_interrupted(later, |_| None);
        assert!(awake.holding, "not interrupted");
        awake.end_interrupted(later, |path| {
            (path == transcript).then_some(Duration::from_secs(3))
        });
        assert_eq!(at_work(&awake, later), None);
        assert!(!awake.holding);
    }

    #[test]
    fn a_session_waits_on_the_user_until_it_goes_on_or_ends() {
        let start = Instant::now();
        let mut awake = KeepAwake::default();
        awake.started("a".to_owned(), None, start);
        awake.needs_input("a", start);
        assert!(awake.any_waiting());
        assert!(!awake.holding, "a session that waits does not work");
        awake.active("a", None, start + Duration::from_secs(1));
        assert!(awake.any_waiting(), "a straggler from the turn that asked");
        awake.active("a", None, start + STRAGGLER_WINDOW);
        assert!(!awake.any_waiting(), "the user answered and it went on");

        awake.needs_input("a", start);
        awake.started("a".to_owned(), None, start);
        assert!(!awake.any_waiting(), "a new prompt");
        awake.needs_input("a", start);
        awake.stopped("a", start);
        assert!(!awake.any_waiting(), "it ended its turn");
    }

    #[test]
    fn a_silent_wait_is_forgotten_after_the_safety_window() {
        let start = Instant::now();
        let mut awake = KeepAwake::default();
        awake.needs_input("a", start);
        awake.expire(start + SAFETY_RELEASE - Duration::from_secs(1));
        assert!(awake.any_waiting(), "still inside the window");
        awake.expire(start + SAFETY_RELEASE);
        assert!(!awake.any_waiting());
    }

    #[test]
    fn stopping_an_unknown_session_is_harmless() {
        let mut awake = KeepAwake::default();
        awake.stopped("never-started", Instant::now());
        assert!(!awake.holding);
    }
}
