//! Has a Claude Code session that a usage limit stopped go on once that limit has reset.
//!
//! Claude Code and the Claude desktop app mean to do so themselves, but not every session
//! goes on: one whose limit takes more than a day to reset does not, nor does one whose PC
//! slept through the reset. So the notch gives them a head start, and steps in only for a
//! session that still stands where the limit stopped it.

use std::convert::Infallible;
use std::fs::File;
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use chrono::{DateTime, TimeDelta, Utc};

use crate::config::Config;
use crate::pipe;
use crate::protocol::{self, Decision};
use crate::transcript;

/// How often a stopped session is looked at.
const CHECK: Duration = Duration::from_secs(5);

/// How long after the reset a session may still go on without the notch. In a terminal that
/// takes up to a minute and a half. The desktop app starts then too, and leaves 45 seconds
/// between one session and the next, so this lasts for five of them.
const HEAD_START: Duration = Duration::from_secs(5 * 60);

/// How long after its reset a limit may stop a session that the notch then still has go on.
/// Past that the limit is not back when it said, and trying again would never end.
const STILL_OUT: TimeDelta = TimeDelta::minutes(10);

/// Waits beside the hook of a stopped session, at the other end of `connection`, and tells
/// it once the session is due to go on. Returns without a word when `gone_on` hangs up, and
/// when there is nothing left to wait for: `transcript` says the session went on or the user
/// wants it to rest, the setting is off, or the hook is gone. `show` hears when the limit
/// resets that this waits for, and `None` once it no longer waits.
pub fn wait(
    connection: &File,
    transcript: &Path,
    gone_on: &Receiver<Infallible>,
    show: impl Fn(Option<DateTime<Utc>>),
) {
    let mut watch = Watch::default();
    let mut shown = None;
    // The first look comes after a pause too, since Claude Code may write the stop down a
    // moment after it runs the hook.
    while gone_on.recv_timeout(CHECK) == Err(RecvTimeoutError::Timeout) {
        let resets_at = transcript::limit_resets_at(transcript)
            .filter(|_| Config::load().continue_after_limit() && !pipe::peer_closed(connection));
        let next = resets_at.map_or(Next::GiveUp, |resets_at| {
            watch.next(resets_at, Utc::now(), Instant::now())
        });
        let waits_for = resets_at.filter(|_| next == Next::Wait);
        if waits_for != shown {
            show(waits_for);
            shown = waits_for;
        }
        match next {
            Next::Wait => {}
            Next::GoOn => {
                // A write failure means the hook is gone, and its session with it.
                let _ = protocol::write_line(&mut &*connection, &Decision::Continue);
                return;
            }
            Next::GiveUp => return,
        }
    }
}

/// What to do about a stopped session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    Wait,
    GoOn,
    /// Such as when the limit is still out although it should have reset.
    GiveUp,
}

/// What earlier looks at a stopped session found.
#[derive(Debug, Default)]
struct Watch {
    looked: bool,
    /// When the limit was first seen to have reset.
    back: Option<Instant>,
}

impl Watch {
    /// Looks at the session at `now`, when the clock on the wall says `time`. The head start
    /// counts from the first look past the reset rather than from the reset itself, so a PC
    /// that slept through it gives one too.
    fn next(&mut self, resets_at: DateTime<Utc>, time: DateTime<Utc>, now: Instant) -> Next {
        let since_reset = time - resets_at;
        if !self.looked && since_reset > STILL_OUT {
            return Next::GiveUp;
        }
        self.looked = true;
        if since_reset < TimeDelta::zero() {
            self.back = None;
            return Next::Wait;
        }
        let back = *self.back.get_or_insert(now);
        if now.saturating_duration_since(back) < HEAD_START {
            Next::Wait
        } else {
            Next::GoOn
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Looks at a session whose limit resets at minute 60, at each of `minutes`.
    fn looks(minutes: &[u32]) -> Vec<Next> {
        let (time, now) = (DateTime::UNIX_EPOCH, Instant::now());
        let mut watch = Watch::default();
        let mut look = |&minute: &u32| {
            let resets_at = time + TimeDelta::minutes(60);
            let at = Duration::from_secs(60) * minute;
            watch.next(resets_at, time + at, now + at)
        };
        minutes.iter().map(&mut look).collect()
    }

    #[test]
    fn a_session_goes_on_a_head_start_after_its_reset() {
        use Next::{GoOn, Wait};
        assert_eq!(
            looks(&[0, 59, 60, 64, 65]),
            [Wait, Wait, Wait, Wait, GoOn],
            "a PC that stays awake"
        );
        assert_eq!(
            looks(&[0, 300, 304, 305]),
            [Wait, Wait, Wait, GoOn],
            "a PC that slept through the reset"
        );
    }

    #[test]
    fn a_limit_that_is_still_out_after_its_reset_is_not_tried_forever() {
        // The session went on at 65 and at 70, and was stopped again at once.
        assert_eq!(looks(&[65, 70]), [Next::Wait, Next::GoOn]);
        assert_eq!(looks(&[71]), [Next::GiveUp]);
    }
}
