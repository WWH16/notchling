//! Optional, local-only snapshots of provider usage. This file never stores prompts,
//! commands, session identifiers, or source log contents.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::PathBuf;

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::usage::{Provider, Usage};

const RETENTION_SECS: i64 = 7 * 24 * 60 * 60;
const SAMPLE_INTERVAL_SECS: i64 = 5 * 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Sample {
    at: i64,
    provider: Provider,
    usage_percent: Option<u8>,
    tokens: Option<u64>,
    estimated: bool,
}

/// A short-lived view of the readings retained for one provider.
#[derive(Debug, Clone, Copy, Default)]
pub struct Summary {
    pub count: usize,
    pub peak_percent: Option<u8>,
    pub latest_at: Option<i64>,
    pub available: bool,
}

/// Seven-day store. `writable` stays false for malformed or unreadable files so we
/// never replace user data we could not parse.
#[derive(Debug)]
pub struct UsageHistory {
    path: Option<PathBuf>,
    samples: Vec<Sample>,
    writable: bool,
    available: bool,
    last_pruned_at: i64,
}

impl UsageHistory {
    /// Loads existing history without making its use opt-in; recording is still gated
    /// by the separate setting.
    #[must_use]
    pub fn load() -> Self {
        let path = history_path();
        let Some(path_ref) = path.as_deref() else {
            return Self {
                path,
                samples: Vec::new(),
                writable: false,
                available: false,
                last_pruned_at: Utc::now().timestamp(),
            };
        };

        match fs::read(path_ref) {
            Ok(bytes) => match serde_json::from_slice::<Vec<Sample>>(&bytes) {
                Ok(samples) => {
                    let now = Utc::now().timestamp();
                    let original_len = samples.len();
                    let mut history = Self {
                        path,
                        samples: retain_recent(samples, now),
                        writable: true,
                        available: true,
                        last_pruned_at: now,
                    };
                    if history.samples.len() != original_len {
                        history.persist();
                    }
                    history
                }
                Err(_) => Self {
                    path,
                    samples: Vec::new(),
                    writable: false,
                    available: false,
                    last_pruned_at: Utc::now().timestamp(),
                },
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self {
                path,
                samples: Vec::new(),
                writable: true,
                available: true,
                last_pruned_at: Utc::now().timestamp(),
            },
            Err(_) => Self {
                path,
                samples: Vec::new(),
                writable: false,
                available: false,
                last_pruned_at: Utc::now().timestamp(),
            },
        }
    }

    /// Adds only a rounded usage percentage, token count and estimate marker, at most
    /// once per provider every five minutes.
    pub fn record(&mut self, provider: Provider, usage: &Usage) {
        let now = Utc::now().timestamp();
        let previous_len = self.samples.len();
        self.samples = retain_recent(std::mem::take(&mut self.samples), now);
        let pruned = self.samples.len() != previous_len;
        self.last_pruned_at = now;

        if self.samples.iter().any(|sample| {
            sample.provider == provider && now.saturating_sub(sample.at) < SAMPLE_INTERVAL_SECS
        }) {
            if pruned {
                self.persist();
            }
            return;
        }

        let usage_percent = usage.used.and_then(|used| {
            used.is_finite()
                .then(|| (used.clamp(0.0, 1.0) * 100.0).round() as u8)
        });
        if usage_percent.is_none() && usage.tokens.is_none() {
            return;
        }

        self.samples.push(Sample {
            at: now,
            provider,
            usage_percent,
            tokens: usage.tokens,
            estimated: usage.estimated,
        });
        self.persist();
    }

    /// Summarizes just the previous 24 hours for a settings row.
    #[must_use]
    pub fn summary(&self, provider: Provider) -> Summary {
        let since = Utc::now().timestamp().saturating_sub(24 * 60 * 60);
        let recent = self
            .samples
            .iter()
            .filter(|sample| sample.provider == provider && sample.at >= since);
        let mut summary = Summary {
            available: self.available,
            ..Summary::default()
        };
        for sample in recent {
            summary.count += 1;
            summary.latest_at = Some(summary.latest_at.map_or(sample.at, |at| at.max(sample.at)));
            if let Some(percent) = sample.usage_percent {
                summary.peak_percent = Some(
                    summary
                        .peak_percent
                        .map_or(percent, |peak| peak.max(percent)),
                );
            }
        }
        summary
    }

    /// Removes expired records at most once an hour while the app is running.
    pub fn prune(&mut self) {
        let now = Utc::now().timestamp();
        if now.saturating_sub(self.last_pruned_at) < 60 * 60 {
            return;
        }
        self.last_pruned_at = now;
        let previous_len = self.samples.len();
        let recent = retain_recent(std::mem::take(&mut self.samples), now);
        let pruned = recent.len() != previous_len;
        self.samples = recent;
        if pruned {
            self.persist();
        }
    }

    fn persist(&mut self) {
        let Some(path) = self.path.as_deref() else {
            self.available = false;
            return;
        };
        if !self.writable {
            self.available = false;
            return;
        }
        let Some(parent) = path.parent() else {
            self.available = false;
            return;
        };
        if fs::create_dir_all(parent).is_err() {
            self.available = false;
            return;
        }
        let Ok(bytes) = serde_json::to_vec(&self.samples) else {
            self.available = false;
            return;
        };
        self.available = crate::atomic_file::write(path, &bytes).is_ok();
    }
}

fn retain_recent(samples: Vec<Sample>, now: i64) -> Vec<Sample> {
    let cutoff = now.saturating_sub(RETENTION_SECS);
    let mut recent: Vec<_> = samples
        .into_iter()
        .filter(|sample| sample.at >= cutoff && sample.at <= now)
        .collect();
    recent.sort_by_key(|sample| sample.at);
    let mut last_by_provider = HashMap::new();
    recent
        .into_iter()
        .filter(|sample| {
            let keep = last_by_provider
                .get(&sample.provider)
                .is_none_or(|last| sample.at.saturating_sub(*last) >= SAMPLE_INTERVAL_SECS);
            if keep {
                last_by_provider.insert(sample.provider, sample.at);
            }
            keep
        })
        .collect()
}

fn history_path() -> Option<PathBuf> {
    Some(
        PathBuf::from(env::var_os("LOCALAPPDATA")?)
            .join("notchling")
            .join("usage-history.json"),
    )
}
