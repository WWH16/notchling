//! Usage alerts: each threshold fires once per usage window, and once more when a limit
//! that ran out is back.

use std::collections::{HashMap, HashSet};

use super::{Provider, Usage};

/// A threshold a provider's usage just crossed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crossing {
    pub percent: u32,
    /// The highest configured threshold, the one that warrants the loudest alert.
    pub last: bool,
}

/// The shares, as percents, from which a limit's ring and bar turn amber and red. They are
/// the alert thresholds, so the colour says which alert a share has passed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ColourSteps {
    /// The lowest threshold, when a higher one follows: its alert is the quiet one.
    pub amber: Option<u32>,
    /// The highest threshold, whose alert is the loud one.
    pub red: Option<u32>,
}

/// Remembers which thresholds already alerted in each provider's current window.
// ponytail: kept in memory only, so a restart alerts again for the current window;
// store it in the config if that turns out to annoy.
#[derive(Debug)]
pub struct Thresholds {
    /// Ascending, each in 1..=100.
    percents: Vec<u32>,
    /// Per provider: the window, keyed by its nearest reset minute, and the highest threshold
    /// already alerted in it.
    alerted: HashMap<Provider, (Option<i64>, u32)>,
}

impl Thresholds {
    /// Alerts at each of `percents`; values outside 1..=100 are ignored.
    #[must_use]
    pub fn new(percents: &[u32]) -> Self {
        let mut thresholds = Self {
            percents: Vec::new(),
            alerted: HashMap::new(),
        };
        thresholds.set_percents(percents);
        thresholds
    }

    /// Alerts at each of `percents` from now on. What already alerted in each window
    /// is kept, so saving the settings does not repeat an alert.
    pub fn set_percents(&mut self, percents: &[u32]) {
        self.percents = percents
            .iter()
            .copied()
            .filter(|percent| (1..=100).contains(percent))
            .collect();
        self.percents.sort_unstable();
        self.percents.dedup();
    }

    /// Where a limit's colour steps up, matching the alerts: red from the threshold whose
    /// alert is the loud one, amber from a lower one.
    #[must_use]
    pub fn colour_steps(&self) -> ColourSteps {
        ColourSteps {
            amber: self
                .percents
                .first()
                .copied()
                .filter(|_| self.percents.len() > 1),
            red: self.percents.last().copied(),
        }
    }

    /// The highest threshold `usage` has reached, if it has not alerted yet in this
    /// window. A new reset time means a new window, so every threshold can fire again.
    pub fn crossed(&mut self, provider: Provider, usage: &Usage) -> Option<Crossing> {
        let used_percent = usage.used? * 100.0;
        // The nearest minute, because the account's reset times jitter by fractions of a
        // second, to either side of the minute.
        let window = usage
            .resets_at
            .map(|at| (at.timestamp_millis() + 30_000).div_euclid(60_000));
        let (alerted_window, alerted) = self.alerted.entry(provider).or_insert((window, 0));
        if *alerted_window != window {
            (*alerted_window, *alerted) = (window, 0);
        }
        // Thresholds are at most 100, so the float conversion is exact.
        let percent = *self
            .percents
            .iter()
            .rev()
            .find(|&&percent| used_percent >= percent as f32)?;
        if percent <= *alerted {
            return None;
        }
        *alerted = percent;
        Some(Crossing {
            percent,
            last: self.percents.last() == Some(&percent),
        })
    }
}

/// The share from which a limit has run out; it reads 100% from here.
const RAN_OUT: f32 = 0.995;

/// The providers whose limit has run out, to say so once it is back.
// ponytail: kept in memory only, so a limit that comes back while the notch is closed
// passes in silence.
#[derive(Debug, Default)]
pub struct RanOut(HashSet<Provider>);

impl RanOut {
    /// Whether `provider` just got its limit back: one of its main limits had run out, and
    /// now none has. An unknown share says nothing either way.
    pub fn is_back(&mut self, provider: Provider, usage: &Usage) -> bool {
        let shares = usage.main_shares();
        if shares.is_empty() {
            return false;
        }
        if shares.iter().any(|&(_, used)| used >= RAN_OUT) {
            self.0.insert(provider);
            return false;
        }
        self.0.remove(&provider)
    }
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, Utc};

    use super::super::Limit;
    use super::*;

    #[test]
    fn a_limit_is_back_once_none_that_holds_up_work_is_out() {
        let limits = |session, week, opus| {
            let limit = |name: &str, used| Limit {
                group: None,
                name: name.to_owned(),
                used,
                resets_at: None,
            };
            Usage {
                used: Some(session),
                limits: vec![
                    limit("Current session", session),
                    limit("Weekly (all models)", week),
                    limit("Weekly (Opus)", opus),
                ],
                ..Usage::default()
            }
        };
        let claude = Provider::Claude;
        let mut ran_out = RanOut::default();
        assert!(
            !ran_out.is_back(claude, &limits(0.4, 0.6, 1.0)),
            "never out"
        );
        assert!(!ran_out.is_back(claude, &limits(1.0, 0.62, 1.0)));
        assert!(!ran_out.is_back(claude, &Usage::default()), "a failed read");
        assert!(ran_out.is_back(claude, &limits(0.0, 0.62, 1.0)));
        assert!(!ran_out.is_back(claude, &limits(0.1, 0.62, 1.0)), "once");

        assert!(!ran_out.is_back(claude, &limits(1.0, 1.0, 0.0)));
        assert!(!ran_out.is_back(claude, &limits(0.0, 1.0, 0.0)), "the week");
        assert!(ran_out.is_back(claude, &limits(0.0, 0.0, 0.0)));

        let codex = |used| Usage {
            used: Some(used),
            ..Usage::default()
        };
        assert!(!ran_out.is_back(Provider::ChatGpt, &codex(1.0)));
        assert!(ran_out.is_back(Provider::ChatGpt, &codex(0.0)));
    }

    fn usage(used: f32, resets_at: &str) -> Usage {
        let resets_at: DateTime<Utc> = DateTime::parse_from_rfc3339(resets_at)
            .expect("valid test timestamp")
            .to_utc();
        Usage {
            used: Some(used),
            resets_at: Some(resets_at),
            ..Usage::default()
        }
    }

    #[test]
    fn each_threshold_fires_once_per_window() {
        let mut thresholds = Thresholds::new(&[95, 80, 80, 0, 150]);
        let claude = Provider::Claude;
        let window = "2026-10-27T05:00:00.114010Z";
        let crossed =
            |thresholds: &mut Thresholds, used, at| thresholds.crossed(claude, &usage(used, at));

        assert_eq!(crossed(&mut thresholds, 0.5, window), None);
        let first = Some(Crossing {
            percent: 80,
            last: false,
        });
        assert_eq!(crossed(&mut thresholds, 0.81, window), first);
        assert_eq!(crossed(&mut thresholds, 0.85, window), None);
        // Sub-second jitter in the reset time is the same window.
        assert_eq!(
            crossed(&mut thresholds, 0.9, "2026-10-27T05:00:00.120000Z"),
            None
        );
        // So is a reset reported just short of the minute.
        assert_eq!(
            crossed(&mut thresholds, 0.9, "2026-10-27T04:59:59.904791Z"),
            None
        );
        let last = Some(Crossing {
            percent: 95,
            last: true,
        });
        assert_eq!(crossed(&mut thresholds, 0.97, window), last);
        assert_eq!(crossed(&mut thresholds, 0.99, window), None);

        // The next window starts over, and a jump straight past both alerts once.
        assert_eq!(crossed(&mut thresholds, 0.96, "2026-10-27T10:00:00Z"), last);
    }

    #[test]
    fn changed_percents_keep_what_already_alerted() {
        let mut thresholds = Thresholds::new(&[80, 95]);
        let window = "2026-10-27T05:00:00Z";
        let at_85 = usage(0.85, window);
        assert!(thresholds.crossed(Provider::Claude, &at_85).is_some());
        thresholds.set_percents(&[80, 95]);
        assert_eq!(thresholds.crossed(Provider::Claude, &at_85), None);
        thresholds.set_percents(&[85, 99]);
        let crossed = thresholds.crossed(Provider::Claude, &at_85);
        assert_eq!(crossed.map(|crossing| crossing.percent), Some(85));
    }

    #[test]
    fn colours_step_where_the_alerts_fire() {
        let steps = |percents: &[u32]| Thresholds::new(percents).colour_steps();
        let both = ColourSteps {
            amber: Some(80),
            red: Some(95),
        };
        assert_eq!(steps(&[80, 95]), both);
        assert_eq!(steps(&[95, 80]), both, "in any order");
        // One alert is the loud one, so it turns red and nothing turns amber.
        let one = ColourSteps {
            amber: None,
            red: Some(80),
        };
        assert_eq!(steps(&[80, 0]), one, "0 turns an alert off");
        assert_eq!(steps(&[80, 80]), one);
        assert_eq!(steps(&[0, 0]), ColourSteps::default());
    }

    #[test]
    fn providers_and_unknown_shares_are_separate() {
        let mut thresholds = Thresholds::new(&[80, 95]);
        let window = "2026-10-27T05:00:00Z";
        assert!(
            thresholds
                .crossed(Provider::Claude, &usage(0.9, window))
                .is_some()
        );
        assert!(
            thresholds
                .crossed(Provider::ChatGpt, &usage(0.9, window))
                .is_some()
        );
        assert_eq!(
            thresholds.crossed(Provider::Gemini, &Usage::default()),
            None
        );
    }
}
