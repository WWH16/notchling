//! Claude's exact usage limits from the account endpoint behind Claude Code's `/usage`
//! screen, signed in with the Claude desktop app's login or else Claude Code's own.
//!
//! The endpoint is unofficial. The desktop app's login comes first, so the notch
//! follows the account the app is signed in to; it is read, never refreshed. Claude
//! Code's login lives in `~/.claude/.credentials.json`, which only the Claude Code CLI
//! refreshes. So once that token expires, notchling refreshes it the way Claude Code does
//! and writes the new tokens back, and the CLI carries on with them.

use std::env;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, anyhow, ensure};
use chrono::{DateTime, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use ureq::Agent;

use super::claude_desktop::ClaudeDesktop;
use super::claude_local::WINDOW as SESSION_WINDOW;
use super::{Limit, Usage};
use crate::http;

const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";

/// HTTP's status for a client that asks too often.
const TOO_MANY_REQUESTS: u16 = 429;

/// Beta flag the endpoint requires for OAuth logins.
const OAUTH_BETA: &str = "oauth-2025-04-20";

/// Where Claude Code refreshes its login, as of Claude Code 2.1.
const TOKEN_URL: &str = "https://platform.claude.com/v1/oauth/token";

/// The OAuth client Claude Code signs in as; a refresh must name the same client.
const CLAUDE_CODE_CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";

/// A token this close to expiry is refreshed first, so it cannot lapse mid-request.
pub(super) const REFRESH_MARGIN_MS: i64 = 60_000;

/// The endpoint turned the login away because it was asked too often.
#[derive(Debug)]
pub struct Busy {
    /// How long it asked to be left alone, if it said.
    pub retry_after: Option<Duration>,
}

impl fmt::Display for Busy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the usage endpoint was asked too often")
    }
}

impl std::error::Error for Busy {}

/// Reads Claude's usage limits from the account endpoint.
#[derive(Debug)]
pub struct ClaudeAccount {
    desktop: ClaudeDesktop,
    credentials: PathBuf,
    agent: Agent,
}

impl ClaudeAccount {
    /// Uses the login of the current Windows user's Claude desktop app or Claude Code.
    ///
    /// # Errors
    ///
    /// Fails when `USERPROFILE` or `LOCALAPPDATA` is not set.
    pub fn try_new() -> anyhow::Result<Self> {
        let home = env::var_os("USERPROFILE").context("USERPROFILE is not set")?;
        Ok(Self {
            desktop: ClaudeDesktop::try_new()?,
            credentials: Path::new(&home).join(".claude").join(".credentials.json"),
            agent: http::agent(),
        })
    }

    /// The account the desktop app is signed in to, cheap enough to check on every
    /// poll; when it changes, the limits [`fetch`](Self::fetch) gave are another
    /// account's.
    pub fn signed_in(&self) -> Option<String> {
        self.desktop.account()
    }

    /// Asks the account endpoint for the current limits with the desktop app's login,
    /// or else with Claude Code's, refreshing that one first when it has expired.
    ///
    /// # Errors
    ///
    /// Fails when neither is signed in, when Claude Code's login cannot be refreshed,
    /// when the request fails, or when the response holds no limits. An endpoint that was
    /// asked too often fails with [`Busy`].
    pub fn fetch(&self) -> anyhow::Result<Usage> {
        let now = Utc::now();
        let token = match self.desktop.access_token(now) {
            Ok(token) => token,
            // Both reasons, since which login was meant to work is not known here.
            Err(desktop) => self.access_token(now).context(desktop)?,
        };
        let body = ask(&self.agent, USAGE_URL, &token)?;
        Ok(Usage {
            read_at: Some(now),
            ..parse_usage(&body)?
        })
    }

    /// A valid access token of Claude Code's login: the stored one, or a refreshed one
    /// once it has expired.
    /// A refresh is written back to the credentials file unless Claude Code changed
    /// the file meanwhile, in which case its tokens win.
    fn access_token(&self, now: DateTime<Utc>) -> anyhow::Result<Secret> {
        let path = &self.credentials;
        let read =
            || fs::read_to_string(path).with_context(|| format!("reading {}", path.display()));
        let text = read()?;
        let login = parse_login(&text)?;
        if !login.expires_by(now) {
            return Ok(login.access_token);
        }
        let refresh_token = login
            .refresh_token
            .context("the Claude Code login expired; run `claude` to sign in again")?;
        let refreshed = self.refresh(&refresh_token, &login.scopes)?;
        let updated = updated_credentials(&text, &refreshed, now)?;
        if read()? == text {
            write_atomically(path, &updated)?;
        }
        Ok(refreshed.access_token)
    }

    /// Trades the refresh token for new tokens, exactly as Claude Code does.
    fn refresh(&self, refresh_token: &Secret, scopes: &[String]) -> anyhow::Result<Refreshed> {
        let mut request = json!({
            "grant_type": "refresh_token",
            "refresh_token": refresh_token.0,
            "client_id": CLAUDE_CODE_CLIENT_ID,
        });
        if !scopes.is_empty() {
            request["scope"] = scopes.join(" ").into();
        }
        let reply = self
            .agent
            .post(TOKEN_URL)
            .header("Content-Type", "application/json")
            .send(request.to_string())
            .context("refreshing the Claude Code login; run `claude` once if this keeps failing")?
            .body_mut()
            .read_to_string()
            .context("reading the refreshed login")?;
        // serde_json errors can quote values from the reply, which holds tokens.
        serde_json::from_str(&reply)
            .map_err(|_| anyhow!("the refreshed login has an unexpected format"))
    }
}

/// What the usage endpoint at `url` answers, or [`Busy`] when it was asked too often.
fn ask(agent: &Agent, url: &str, token: &Secret) -> anyhow::Result<String> {
    let mut response = agent
        .get(url)
        .header("Authorization", &format!("Bearer {}", token.0))
        .header("anthropic-beta", OAUTH_BETA)
        .config()
        // As an error a status loses its headers, which say how long to wait.
        .http_status_as_error(false)
        .build()
        .call()
        .context("asking the usage endpoint")?;
    let status = response.status().as_u16();
    if status == TOO_MANY_REQUESTS {
        let retry_after = response.headers().get("retry-after");
        return Err(Busy {
            retry_after: retry_after.and_then(|value| seconds(value.to_str().ok()?)),
        }
        .into());
    }
    ensure!(status == 200, "the usage endpoint answered {status}");
    response
        .body_mut()
        .read_to_string()
        .context("reading the usage response")
}

/// A `Retry-After` header's seconds; its other form, a date, is not read.
fn seconds(value: &str) -> Option<Duration> {
    value.trim().parse().ok().map(Duration::from_secs)
}

/// An OAuth token. `Debug` hides it, so it never reaches a log or an error.
#[derive(Clone, Deserialize)]
#[serde(transparent)]
pub(super) struct Secret(pub(super) String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Credentials {
    claude_ai_oauth: Option<OAuth>,
}

/// The login fields notchling uses; everything else in the file is left as it is.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OAuth {
    access_token: Secret,
    refresh_token: Option<Secret>,
    /// Unix time in milliseconds.
    expires_at: Option<i64>,
    #[serde(default)]
    scopes: Vec<String>,
}

impl OAuth {
    /// Whether the access token has expired by `now`, or is about to.
    fn expires_by(&self, now: DateTime<Utc>) -> bool {
        self.expires_at.is_some_and(|expires| {
            expires.saturating_sub(REFRESH_MARGIN_MS) <= now.timestamp_millis()
        })
    }
}

/// The Claude Code login in a credentials file.
fn parse_login(text: &str) -> anyhow::Result<OAuth> {
    // serde_json errors can quote values from the file, so they are dropped.
    let credentials: Credentials = serde_json::from_str(text)
        .map_err(|_| anyhow!("the Claude Code credentials file has an unexpected format"))?;
    credentials
        .claude_ai_oauth
        .context("Claude Code is not signed in with a Claude account")
}

/// The token endpoint's reply to a refresh.
#[derive(Debug, Deserialize)]
struct Refreshed {
    access_token: Secret,
    /// Missing when the old refresh token stays valid.
    refresh_token: Option<Secret>,
    /// Seconds.
    expires_in: i64,
    /// Seconds.
    refresh_token_expires_in: Option<i64>,
    /// Space-separated.
    scope: Option<String>,
}

/// The credentials file with the refreshed tokens in place, every other field and the
/// key order unchanged, written compactly as Claude Code writes it.
fn updated_credentials(
    text: &str,
    refreshed: &Refreshed,
    now: DateTime<Utc>,
) -> anyhow::Result<String> {
    let mut root: Value = serde_json::from_str(text)
        .map_err(|_| anyhow!("the Claude Code credentials file has an unexpected format"))?;
    let oauth: &mut Map<String, Value> = root
        .get_mut("claudeAiOauth")
        .and_then(Value::as_object_mut)
        .context("Claude Code is not signed in with a Claude account")?;
    let in_ms = |secs: i64| {
        now.timestamp_millis()
            .saturating_add(secs.saturating_mul(1000))
    };
    // Copies of the tokens, deliberately: the caller still needs the access token.
    oauth.insert(
        "accessToken".into(),
        refreshed.access_token.0.clone().into(),
    );
    if let Some(refresh_token) = &refreshed.refresh_token {
        oauth.insert("refreshToken".into(), refresh_token.0.clone().into());
    }
    oauth.insert("expiresAt".into(), in_ms(refreshed.expires_in).into());
    if let Some(secs) = refreshed.refresh_token_expires_in {
        oauth.insert("refreshTokenExpiresAt".into(), in_ms(secs).into());
    }
    if let Some(scope) = &refreshed.scope {
        let scopes: Vec<&str> = scope.split_whitespace().collect();
        oauth.insert("scopes".into(), scopes.into());
    }
    serde_json::to_string(&root).context("writing the credentials as JSON")
}

/// Replaces `path` in one step, so a reader never sees a half-written login.
fn write_atomically(path: &Path, text: &str) -> anyhow::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".notchling-tmp");
    let temp = path.with_file_name(name);
    fs::write(&temp, text).with_context(|| format!("writing {}", temp.display()))?;
    if let Err(err) = fs::rename(&temp, path) {
        // Best effort; a leftover temp file is overwritten next time anyway.
        let _ = fs::remove_file(&temp);
        return Err(err).with_context(|| format!("replacing {}", path.display()));
    }
    Ok(())
}

/// One limit: an entry of `limits`, or the older `five_hour` and `seven_day` objects,
/// which call the percentage `utilization`.
#[derive(Debug, Deserialize)]
struct Entry {
    kind: Option<String>,
    #[serde(alias = "utilization")]
    percent: Option<f32>,
    resets_at: Option<String>,
}

/// Reads every limit from an endpoint response, in its order; the pill follows the
/// session limit. Every field is optional and entries that do not parse are skipped,
/// since the format is unofficial.
fn parse_usage(body: &str) -> anyhow::Result<Usage> {
    let response: Value = serde_json::from_str(body).context("the usage response is not JSON")?;
    let listed: Vec<Entry> = response["limits"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| Entry::deserialize(entry).ok())
        .filter(|entry| entry.percent.is_some())
        .collect();
    let entries = if listed.is_empty() {
        let older = |kind: &str, field: &str| {
            let entry = Entry::deserialize(&response[field]).ok()?;
            let kind = Some(kind.to_owned());
            entry.percent.is_some().then_some(Entry { kind, ..entry })
        };
        [
            older("session", "five_hour"),
            older("weekly_all", "seven_day"),
        ]
        .into_iter()
        .flatten()
        .collect()
    } else {
        listed
    };
    let main = entries
        .iter()
        .find(|entry| entry.kind.as_deref() == Some("session"))
        .or(entries.first())
        .context("the usage response holds no limits")?;
    Ok(Usage {
        used: Some(main.share()),
        resets_at: main.reset(),
        limits: entries
            .iter()
            .map(|entry| Limit {
                group: None,
                name: limit_name(entry.kind.as_deref()),
                used: entry.share(),
                resets_at: entry.reset(),
                window: entry.window(),
            })
            .collect(),
        ..Usage::default()
    })
}

impl Entry {
    /// The share used, from 0 to 1.
    fn share(&self) -> f32 {
        self.percent.unwrap_or(0.0) / 100.0
    }

    fn reset(&self) -> Option<DateTime<Utc>> {
        let at = DateTime::parse_from_rfc3339(self.resets_at.as_deref()?).ok()?;
        Some(at.to_utc())
    }

    /// How long the limit's window lasts; the endpoint says which kind it is, not this.
    fn window(&self) -> Option<TimeDelta> {
        match self.kind.as_deref()? {
            "session" => Some(SESSION_WINDOW),
            kind if kind.starts_with("weekly_") => Some(TimeDelta::weeks(1)),
            _ => None,
        }
    }
}

/// What claude.ai calls a limit: "Current session", "Weekly (all models)", and for a
/// per-model weekly limit such as `weekly_opus`, "Weekly (Opus)".
fn limit_name(kind: Option<&str>) -> String {
    let capitalized = |text: &str| {
        let mut chars = text.chars();
        chars.next().map_or_else(String::new, |first| {
            first.to_uppercase().chain(chars).collect()
        })
    };
    match kind {
        Some("session") => "Current session".to_owned(),
        Some("weekly_all") => "Weekly (all models)".to_owned(),
        Some(kind) => match kind.strip_prefix("weekly_") {
            Some(model) => format!("Weekly ({})", capitalized(&model.replace('_', " "))),
            None => capitalized(&kind.replace('_', " ")),
        },
        None => "Limit".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    const FIXTURE: &str = include_str!("../../tests/fixtures/usage/claude_oauth_usage.json");

    fn time(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text)
            .expect("valid test timestamp")
            .to_utc()
    }

    fn names_and_shares(usage: &Usage) -> Vec<(&str, f32)> {
        usage
            .limits
            .iter()
            .map(|limit| (limit.name.as_str(), limit.used))
            .collect()
    }

    #[test]
    fn fixture_gives_the_session_and_weekly_limits() {
        let usage = parse_usage(FIXTURE).expect("fixture parses");
        assert_eq!(usage.used, Some(0.0));
        // The session window is not open, so it has no reset time.
        assert_eq!(usage.resets_at, None);
        assert_eq!(
            names_and_shares(&usage),
            [("Current session", 0.0), ("Weekly (all models)", 0.02)]
        );
        assert_eq!(
            usage.limits[1].resets_at,
            Some(time("2026-10-29T23:00:00.114010Z"))
        );
        let windows = usage.limits.iter().map(|limit| limit.window);
        assert!(windows.eq([Some(TimeDelta::hours(5)), Some(TimeDelta::days(7))]));
        assert!(usage.limits.iter().all(|limit| limit.group.is_none()));
        assert!(!usage.estimated);
    }

    #[test]
    fn older_fields_are_the_fallback() {
        let body = r#"{
            "five_hour": { "utilization": 41.0, "resets_at": "2026-10-27T05:00:00.5+00:00" },
            "seven_day": { "utilization": 7.5, "resets_at": null }
        }"#;
        let usage = parse_usage(body).expect("older format parses");
        assert_eq!(usage.used, Some(0.41));
        assert_eq!(usage.resets_at, Some(time("2026-10-27T05:00:00.5Z")));
        assert_eq!(
            names_and_shares(&usage),
            [("Current session", 0.41), ("Weekly (all models)", 0.075)]
        );
    }

    #[test]
    fn per_model_limits_are_named_after_their_model() {
        let body = r#"{"limits": [
            { "kind": "weekly_all", "percent": 23 },
            { "kind": "weekly_opus", "percent": 40 },
            { "kind": "daily_cowork_runs", "percent": 5 }
        ]}"#;
        let usage = parse_usage(body).expect("limits parse");
        assert_eq!(
            names_and_shares(&usage),
            [
                ("Weekly (all models)", 0.23),
                ("Weekly (Opus)", 0.4),
                ("Daily cowork runs", 0.05)
            ]
        );
        assert_eq!(
            usage.used,
            Some(0.23),
            "without a session limit, the first leads"
        );
    }

    /// What [`ask`] makes of an endpoint on this PC that answers with `reply`.
    fn asked(reply: &'static str) -> anyhow::Result<String> {
        let server = TcpListener::bind("127.0.0.1:0").expect("a port is free");
        let url = format!("http://{}", server.local_addr().expect("the port is known"));
        let served = thread::spawn(move || {
            let (mut stream, _) = server.accept().expect("the request arrives");
            let mut request = [0; 4096];
            let _ = stream.read(&mut request).expect("the request is read");
            stream
                .write_all(reply.as_bytes())
                .expect("the reply is sent");
        });
        let token = Secret("synthetic-token".to_owned());
        let answer = ask(&Agent::new_with_defaults(), &url, &token);
        served.join().expect("the endpoint answered");
        answer
    }

    #[test]
    fn an_endpoint_asked_too_often_says_how_long_to_wait() {
        let err = asked(
            "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1800\r\nContent-Length: 0\r\n\r\n",
        )
        .expect_err("a 429 is an error");
        let busy = err.downcast_ref::<Busy>().expect("the endpoint is busy");
        assert_eq!(busy.retry_after, Some(Duration::from_secs(1800)));

        let err = asked("HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n")
            .expect_err("a 401 is an error");
        assert_eq!(err.to_string(), "the usage endpoint answered 401");

        let body = asked("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
        assert_eq!(body.expect("a 200 is an answer"), "{}");
    }

    #[test]
    fn retry_after_is_read_in_seconds() {
        assert_eq!(seconds(" 1800"), Some(Duration::from_secs(1800)));
        assert_eq!(seconds("Tue, 22 Dec 2026 11:40:00 GMT"), None);
        assert_eq!(seconds("-1"), None);
    }

    #[test]
    fn odd_entries_are_skipped_and_no_limits_is_an_error() {
        let body = r#"{"limits": [
            "not an object",
            { "kind": "session", "percent": "lots" },
            { "kind": "session", "percent": 12, "resets_at": "soon" }
        ]}"#;
        let usage = parse_usage(body).expect("one good entry is enough");
        assert_eq!(usage.used, Some(0.12));
        assert_eq!(usage.resets_at, None);
        assert_eq!(names_and_shares(&usage), [("Current session", 0.12)]);

        assert!(parse_usage(r#"{"five_hour": null, "limits": []}"#).is_err());
        assert!(parse_usage("<html>").is_err());
    }

    const CREDENTIALS: &str = r#"{"claudeAiOauth":{"accessToken":"synthetic-old-access","refreshToken":"synthetic-old-refresh","expiresAt":1793000000000,"refreshTokenExpiresAt":1794000000000,"scopes":["user:inference","user:profile"],"subscriptionType":"pro","rateLimitTier":"default"},"mcpOAuth":{"example":{"accessToken":"synthetic-mcp"}}}"#;

    #[test]
    fn login_needs_a_refresh_shortly_before_it_expires() {
        let login = parse_login(CREDENTIALS).expect("fixture parses");
        assert_eq!(login.scopes, ["user:inference", "user:profile"]);
        let at = |ms| DateTime::from_timestamp_millis(ms).expect("valid time");
        assert!(!login.expires_by(at(1_793_000_000_000 - 61_000)));
        assert!(login.expires_by(at(1_793_000_000_000 - 60_000)));
        assert!(login.expires_by(at(1_793_000_000_000)));
    }

    #[test]
    fn an_expiry_near_the_minimum_does_not_overflow() {
        let text = CREDENTIALS.replace(
            "\"expiresAt\":1793000000000",
            &format!("\"expiresAt\":{}", i64::MIN),
        );
        let login = parse_login(&text).expect("fixture parses");
        let epoch = DateTime::from_timestamp_millis(0).expect("valid time");
        assert!(login.expires_by(epoch));
    }

    #[test]
    fn refresh_replaces_only_the_token_fields() {
        let refreshed: Refreshed = serde_json::from_str(
            r#"{"token_type":"Bearer","access_token":"synthetic-new-access","refresh_token":"synthetic-new-refresh","expires_in":28800,"refresh_token_expires_in":2592000,"scope":"user:inference user:profile user:sessions:claude_code"}"#,
        )
        .expect("reply parses");
        let now = DateTime::from_timestamp_millis(1_793_100_000_000).expect("valid time");

        let text = updated_credentials(CREDENTIALS, &refreshed, now).expect("credentials update");

        assert!(
            !text.contains('\n'),
            "written compactly like Claude Code: {text}"
        );
        let root: Value = serde_json::from_str(&text).expect("written file is JSON");
        let oauth = &root["claudeAiOauth"];
        assert_eq!(oauth["accessToken"], "synthetic-new-access");
        assert_eq!(oauth["refreshToken"], "synthetic-new-refresh");
        assert_eq!(oauth["expiresAt"], 1_793_100_000_000_i64 + 28_800_000);
        assert_eq!(
            oauth["refreshTokenExpiresAt"],
            1_793_100_000_000_i64 + 2_592_000_000
        );
        assert_eq!(oauth["scopes"][2], "user:sessions:claude_code");
        assert_eq!(oauth["subscriptionType"], "pro");
        assert_eq!(oauth["rateLimitTier"], "default");
        assert_eq!(root["mcpOAuth"]["example"]["accessToken"], "synthetic-mcp");
        let keys: Vec<&String> = oauth.as_object().expect("object").keys().collect();
        assert_eq!(keys[0], "accessToken", "key order is kept");
    }

    #[test]
    fn refresh_without_a_new_refresh_token_keeps_the_old_one() {
        let refreshed: Refreshed =
            serde_json::from_str(r#"{"access_token":"synthetic-new-access","expires_in":3600}"#)
                .expect("reply parses");
        let now = DateTime::from_timestamp_millis(1_793_100_000_000).expect("valid time");
        let text = updated_credentials(CREDENTIALS, &refreshed, now).expect("credentials update");
        let root: Value = serde_json::from_str(&text).expect("written file is JSON");
        assert_eq!(
            root["claudeAiOauth"]["refreshToken"],
            "synthetic-old-refresh"
        );
        assert_eq!(
            root["claudeAiOauth"]["refreshTokenExpiresAt"],
            1_794_000_000_000_i64
        );
    }

    #[test]
    fn written_login_replaces_the_file() {
        let dir = env::temp_dir().join(format!("notchling-credentials-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir is writable");
        let path = dir.join(".credentials.json");
        fs::write(&path, CREDENTIALS).expect("temp file is writable");
        write_atomically(&path, "{}").expect("file is replaced");
        assert_eq!(fs::read_to_string(&path).expect("file exists"), "{}");
        assert_eq!(
            fs::read_dir(&dir).expect("dir lists").count(),
            1,
            "no temp file left"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn tokens_never_show_in_debug_or_errors() {
        let login = parse_login(CREDENTIALS).expect("fixture parses");
        let shown = format!("{login:?}");
        assert!(!shown.contains("synthetic"), "{shown}");

        for file in [
            r#"{"claudeAiOauth": "synthetic-secret"}"#,
            r#"{"claudeAiOauth": {"accessToken": "synthetic-secret", "expiresAt": "synthetic-secret"}}"#,
            r#"{"claudeAiOauth": {"accessToken": ["synthetic-secret"]}}"#,
        ] {
            let err = parse_login(file).expect_err("malformed credentials");
            assert!(!format!("{err:?}").contains("synthetic-secret"), "{err:?}");
        }
        assert!(parse_login("{}").is_err());
    }
}
