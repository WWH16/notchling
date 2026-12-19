//! What each session did in its current turn, summed up once the turn is over.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use crate::protocol::Step;

/// One turn, from the prompt that began it.
#[derive(Debug)]
struct Turn {
    began: Instant,
    /// Files the agent edited itself, each once however often it did.
    files: HashSet<String>,
    commands: usize,
}

/// The latest turn of every session whose prompt the notch saw. A turn already under way
/// when the notch started is left out, since its time and counts would fall short.
#[derive(Debug, Default)]
pub struct Turns(HashMap<String, Turn>);

impl Turns {
    /// The user sent `session_id` a prompt, which begins a new turn.
    pub fn started(&mut self, session_id: String, now: Instant) {
        let turn = Turn {
            began: now,
            files: HashSet::new(),
            commands: 0,
        };
        self.0.insert(session_id, turn);
    }

    /// A tool call of `session_id` took `step`.
    pub fn took(&mut self, session_id: &str, step: Step) {
        let Some(turn) = self.0.get_mut(session_id) else {
            return;
        };
        match step {
            // Windows paths name the same file in any case and with either slash.
            Step::Files(paths) => turn.files.extend(
                paths
                    .iter()
                    .map(|path| path.replace('/', "\\").to_lowercase()),
            ),
            Step::Command => turn.commands += 1,
        }
    }

    /// The turn of `session_id` as of `now`, such as "12 min", "3 files" and "14
    /// commands", without the counts that are zero. Empty when its start was not seen.
    #[must_use]
    pub fn summary(&self, session_id: &str, now: Instant) -> Vec<String> {
        let Some(turn) = self.0.get(session_id) else {
            return Vec::new();
        };
        let counted = |count: usize, what: &str| match count {
            0 => None,
            1 => Some(format!("1 {what}")),
            _ => Some(format!("{count} {what}s")),
        };
        [
            Some(took(now.saturating_duration_since(turn.began))),
            counted(turn.files.len(), "file"),
            counted(turn.commands, "command"),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// "45 sec", "12 min" or "1 h 5 min".
fn took(elapsed: Duration) -> String {
    let minutes = elapsed.as_secs() / 60;
    match (minutes / 60, minutes % 60) {
        (0, 0) => format!("{} sec", elapsed.as_secs()),
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_counts_each_file_once_and_every_command() {
        let start = Instant::now();
        let mut turns = Turns::default();
        turns.started("a".to_owned(), start);
        for paths in [
            &["C:/work/site/main.rs"][..],
            &[r"c:\work\site\Main.rs", "C:/work/b.rs"],
        ] {
            let paths = paths.iter().map(|&path| path.to_owned()).collect();
            turns.took("a", Step::Files(paths));
        }
        turns.took("a", Step::Command);
        let later = start + Duration::from_secs(12 * 60 + 40);
        assert_eq!(
            turns.summary("a", later),
            ["12 min", "2 files", "1 command"]
        );

        turns.started("a".to_owned(), later);
        assert_eq!(turns.summary("a", later), ["0 sec"], "a new turn");
    }

    #[test]
    fn a_turn_seen_only_halfway_is_not_summed_up() {
        let mut turns = Turns::default();
        turns.took("a", Step::Command);
        assert!(turns.summary("a", Instant::now()).is_empty());
    }

    #[test]
    fn the_time_drops_what_is_too_small_to_matter() {
        let text = |secs| took(Duration::from_secs(secs));
        assert_eq!(text(45), "45 sec");
        assert_eq!(text(119), "1 min");
        assert_eq!(text(3600), "1 h");
        assert_eq!(text(65 * 60), "1 h 5 min");
    }
}
