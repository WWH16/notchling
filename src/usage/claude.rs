//! Claude usage from both sources: the account's exact limits first, Claude Code's
//! local logs for token details, and the local estimate when the account fails.

use std::time::{Duration, Instant};

use chrono::{DateTime, TimeDelta, Utc};

use super::claude_account::{Busy, ClaudeAccount};
use super::claude_local::ClaudeLocal;
use super::{Provider, Source, Usage};

/// How often the account endpoint is asked. It allows a login only a few requests, which
/// Claude Code's own `/usage` shares, and turns it away for up to an hour after that; the
/// local logs keep the token details current in between.
pub const ACCOUNT_INTERVAL: Duration = Duration::from_secs(5 * 60);

/// The longest the endpoint is left alone, however long it asks for. Claude Code stops
/// waiting after an hour too.
const LONGEST_WAIT: Duration = Duration::from_secs(60 * 60);

/// How long past its window's reset an answer still shows: until a healthy endpoint has been
/// asked again.
const RESET_GRACE: TimeDelta = TimeDelta::minutes(5);

/// Reads the local logs on every poll and the account endpoint every
/// [`ACCOUNT_INTERVAL`], or at once after the user switches accounts.
#[derive(Debug)]
pub struct Claude {
    local: ClaudeLocal,
    account: ClaudeAccount,
    account_checked: Option<AccountCheck>,
}

/// The last time the account endpoint was asked.
#[derive(Debug)]
struct AccountCheck {
    at: Instant,
    /// Who was signed in then, per [`ClaudeAccount::signed_in`].
    signed_in: Option<String>,
    /// How long to leave the endpoint alone from then on.
    wait: Duration,
    /// The account's latest numbers: this answer, or an earlier one when it failed.
    usage: Option<Usage>,
    /// Why this request failed, if it did.
    failed: Option<String>,
}

impl AccountCheck {
    /// Takes in what the endpoint said just now. A failed request keeps the numbers from
    /// `before`, if they are the same account's and their window had opened.
    fn new(before: Option<Self>, signed_in: Option<String>, answer: anyhow::Result<Usage>) -> Self {
        // No error of the account source holds a token, so all of it can be shown.
        let failed = answer.as_ref().err().map(|err| format!("{err:#}"));
        let (usage, wait) = match answer {
            Ok(usage) => (Some(usage), ACCOUNT_INTERVAL),
            Err(err) => {
                let usage = before
                    .filter(|before| before.signed_in == signed_in)
                    .and_then(|before| before.usage)
                    .filter(|usage| usage.resets_at.is_some());
                (usage, wait_after(&err))
            }
        };
        Self {
            at: Instant::now(),
            signed_in,
            wait,
            usage,
            failed,
        }
    }

    /// Whether to ask again `elapsed` after this check: once the wait is over, or someone
    /// else has signed in.
    fn is_stale(&self, elapsed: Duration, signed_in: Option<&str>) -> bool {
        elapsed >= self.wait || self.signed_in.as_deref() != signed_in
    }

    /// The numbers to show at `now`, unless their window has reset since.
    fn current(&self, now: DateTime<Utc>) -> Option<&Usage> {
        self.usage
            .as_ref()
            .filter(|usage| usage.resets_at.is_none_or(|at| now < at + RESET_GRACE))
    }
}

/// How long to leave the endpoint alone after a failed request: as long as it asked for, but
/// never less than usual.
fn wait_after(err: &anyhow::Error) -> Duration {
    err.downcast_ref::<Busy>()
        .and_then(|busy| busy.retry_after)
        .unwrap_or(ACCOUNT_INTERVAL)
        .clamp(ACCOUNT_INTERVAL, LONGEST_WAIT)
}

impl Claude {
    /// Reads the current Windows user's Claude Code logs and login.
    ///
    /// # Errors
    ///
    /// Fails when `USERPROFILE` is not set.
    pub fn try_new() -> anyhow::Result<Self> {
        Ok(Self {
            local: ClaudeLocal::try_new()?,
            account: ClaudeAccount::try_new()?,
            account_checked: None,
        })
    }

    /// The account's latest limits, asked again when [`AccountCheck::is_stale`] says so.
    fn account(&mut self) -> Option<&Usage> {
        let signed_in = self.account.signed_in();
        let due = self
            .account_checked
            .as_ref()
            .is_none_or(|checked| checked.is_stale(checked.at.elapsed(), signed_in.as_deref()));
        if due {
            let answer = self.account.fetch();
            let before = self.account_checked.take();
            self.account_checked = Some(AccountCheck::new(before, signed_in, answer));
        }
        self.account_checked.as_ref()?.current(Utc::now())
    }
}

impl Source for Claude {
    fn provider(&self) -> Provider {
        Provider::Claude
    }

    fn read(&mut self) -> anyhow::Result<Usage> {
        let local = self.local.read();
        let usage = merge(self.account(), local)?;
        let checked = self.account_checked.as_ref();
        Ok(Usage {
            failed: checked.and_then(|checked| checked.failed.clone()),
            ..usage
        })
    }
}

/// The account's limits with whatever token details the local logs gave, or the local
/// estimate alone when the account gave no answer.
fn merge(account: Option<&Usage>, local: anyhow::Result<Usage>) -> anyhow::Result<Usage> {
    let Some(account) = account else {
        return local;
    };
    let local = local.unwrap_or_default();
    Ok(Usage {
        tokens: local.tokens,
        tokens_by_model: local.tokens_by_model,
        burn_rate: local.burn_rate,
        ..account.clone()
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::usage::Limit;

    fn time(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text)
            .expect("valid test timestamp")
            .to_utc()
    }

    fn local() -> Usage {
        Usage {
            used: None,
            resets_at: Some(time("2026-10-27T06:00:00Z")),
            limits: Vec::new(),
            via: None,
            tokens: Some(2100),
            tokens_by_model: BTreeMap::from([("claude-opus-5-5".to_owned(), 2100)]),
            burn_rate: Some(35.0),
            estimated: true,
            read_at: None,
            failed: None,
        }
    }

    fn weekly() -> Limit {
        Limit {
            group: None,
            name: "Weekly (all models)".to_owned(),
            used: 0.07,
            resets_at: None,
            window: None,
        }
    }

    fn account() -> Usage {
        Usage {
            used: Some(0.41),
            resets_at: Some(time("2026-10-27T05:00:00Z")),
            limits: vec![weekly()],
            ..Usage::default()
        }
    }

    fn busy(secs: u64) -> anyhow::Error {
        Busy {
            retry_after: Some(Duration::from_secs(secs)),
        }
        .into()
    }

    fn check(before: Option<AccountCheck>, answer: anyhow::Result<Usage>) -> AccountCheck {
        AccountCheck::new(before, Some("me".to_owned()), answer)
    }

    #[test]
    fn the_account_is_asked_again_once_its_wait_is_over() {
        let answered = check(None, Ok(account()));
        assert!(!answered.is_stale(Duration::from_secs(4 * 60), Some("me")));
        assert!(answered.is_stale(ACCOUNT_INTERVAL, Some("me")));
        assert!(
            answered.is_stale(Duration::ZERO, Some("you")),
            "another account"
        );
    }

    #[test]
    fn a_busy_endpoint_is_left_alone_as_long_as_it_asks() {
        let wait = |err| check(None, Err(err)).wait;
        assert_eq!(wait(busy(20 * 60)), Duration::from_secs(20 * 60));
        assert_eq!(wait(busy(0)), ACCOUNT_INTERVAL, "never sooner than usual");
        assert_eq!(wait(busy(86_400)), LONGEST_WAIT);
        assert_eq!(wait(Busy { retry_after: None }.into()), ACCOUNT_INTERVAL);
        assert_eq!(wait(anyhow::anyhow!("no network")), ACCOUNT_INTERVAL);
    }

    #[test]
    fn a_failed_request_says_why() {
        let err = anyhow::anyhow!("no network").context("asking the usage endpoint");
        assert_eq!(
            check(None, Err(err)).failed.as_deref(),
            Some("asking the usage endpoint: no network")
        );
        let answered = check(Some(check(None, Err(busy(0)))), Ok(account()));
        assert_eq!(answered.failed, None, "the next answer clears it");
    }

    #[test]
    fn a_failed_request_keeps_the_last_numbers_until_their_window_resets() {
        let before_reset = time("2026-10-27T04:30:00Z");
        let failed = check(Some(check(None, Ok(account()))), Err(busy(3600)));
        assert_eq!(failed.current(before_reset), Some(&account()));
        let again = check(Some(failed), Err(anyhow::anyhow!("no network")));
        assert_eq!(again.current(before_reset), Some(&account()), "twice");
        assert_eq!(again.current(time("2026-10-27T05:05:00Z")), None, "reset");

        let first = check(None, Err(busy(3600)));
        assert_eq!(first.current(before_reset), None, "nothing to keep");
        let not_started = Usage {
            resets_at: None,
            ..account()
        };
        let failed = check(Some(check(None, Ok(not_started))), Err(busy(3600)));
        assert_eq!(failed.current(before_reset), None, "it may have started");
        let switched = AccountCheck::new(
            Some(check(None, Ok(account()))),
            Some("you".to_owned()),
            Err(busy(3600)),
        );
        assert_eq!(switched.current(before_reset), None, "another account's");
    }

    #[test]
    fn account_limits_come_first_with_local_token_details() {
        let merged = merge(Some(&account()), Ok(local())).expect("both sources worked");

        assert_eq!(merged.used, Some(0.41));
        assert_eq!(merged.resets_at, Some(time("2026-10-27T05:00:00Z")));
        assert_eq!(merged.limits, [weekly()]);
        assert_eq!(merged.tokens, Some(2100));
        assert_eq!(merged.tokens_by_model, local().tokens_by_model);
        assert_eq!(merged.burn_rate, Some(35.0));
        assert!(!merged.estimated, "exact limits carry no badge");
    }

    #[test]
    fn without_the_account_the_local_estimate_shows() {
        let merged = merge(None, Ok(local())).expect("the local source worked");
        assert_eq!(merged, local());
        assert!(merged.estimated, "the fallback carries the badge");
    }

    #[test]
    fn either_source_alone_is_enough() {
        let merged =
            merge(Some(&account()), Err(anyhow::anyhow!("no logs"))).expect("the account worked");
        assert_eq!(merged, account());

        let err = merge(None, Err(anyhow::anyhow!("no logs"))).expect_err("both failed");
        assert_eq!(err.to_string(), "no logs");
    }
}
