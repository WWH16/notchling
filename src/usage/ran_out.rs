//! Limits that ran out, so the notch can say once when one is back.

use std::collections::HashSet;

use super::{Provider, Usage};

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
                window: None,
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
}
