//! `--install-hooks` / `--uninstall-hooks`: adds or removes notchling's entries in
//! `~/.claude/settings.json`, leaving every other setting and hook untouched. The same for
//! Codex CLI and Gemini CLI, each in its own file.

use std::env;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail};
use serde_json::{Map, Value, json};

use crate::config::{Config, HOOK_ENTRY_MARGIN_SECS, MAX_HOOK_TIMEOUT_SECS};

/// Hook events the notch listens to.
const EVENTS: [&str; 10] = [
    "PermissionRequest",
    "PreToolUse",
    "Notification",
    "Stop",
    "UserPromptSubmit",
    "PostToolUse",
    "PostToolUseFailure",
    "PermissionDenied",
    "StopFailure",
    "SessionEnd",
];

/// Gemini CLI events notchling uses for tool approvals and end-of-turn replies.
const GEMINI_EVENTS: [&str; 3] = ["BeforeTool", "AfterTool", "AfterAgent"];

/// How long Gemini CLI waits for a hook that waits for the user, in milliseconds. Gemini runs
/// the tool once that time is over, so the hook has to give up first: with the longest wait
/// the settings allow, and when PowerShell takes long to start it.
const GEMINI_WAIT_MS: u64 = (MAX_HOOK_TIMEOUT_SECS + 60) * 1_000;

/// Codex CLI events. Codex runs every one past its user for review before first use.
const CODEX_EVENTS: [&str; 7] = [
    "PermissionRequest",
    "PreToolUse",
    "PostToolUse",
    "UserPromptSubmit",
    "Stop",
    "Interrupt",
    "SessionEnd",
];

/// Events that only tell the notch a tool call was settled. They fire on every tool
/// call, so Claude Code runs them in the background instead of waiting for them.
const BACKGROUND_EVENTS: [&str; 3] = ["PostToolUse", "PostToolUseFailure", "PermissionDenied"];

/// Events that wait for the user to answer on the notch, so they get the permission
/// wait as their timeout. Stop waits for a reply to Claude, or only a few seconds when
/// the user leaves the card alone.
const WAITING_EVENTS: [&str; 3] = ["PermissionRequest", "PreToolUse", "Stop"];

/// The only tool the notch hooks before it runs: Claude's multiple-choice questions,
/// which the notch can answer. Every other tool call passes PreToolUse untouched.
const PRE_TOOL_USE_MATCHER: &str = "AskUserQuestion";

/// The only errors the notch hears of when one ends a turn: a usage limit, or the server
/// turning requests away for a moment.
const STOP_FAILURE_MATCHER: &str = "rate_limit";

/// Hook mode flag of every entry but the one below.
const HOOK_FLAG: &str = "--hook";

/// Hook mode flag of the background PreToolUse entry that tells the notch what Claude is
/// doing; it runs for every tool and never decides anything.
const ACTIVITY_FLAG: &str = "--activity-hook";

/// Claude Code timeout for events that do not wait for the user; the hook returns at once.
const QUICK_EVENT_TIMEOUT_SECS: u64 = 10;

/// How long Claude Code lets the hook of a session wait that a usage limit stopped: a day
/// more than the longest limit takes to reset.
const LIMIT_TIMEOUT_SECS: u64 = 8 * 24 * 60 * 60;

/// The longest Codex lets a hook run once its turn or session is over.
const CODEX_END_TIMEOUT_SECS: u64 = 3;

/// What a successful install or uninstall did, for the confirmation message.
#[derive(Debug)]
pub struct Outcome {
    pub settings: PathBuf,
    /// `None` when there was no settings file to back up.
    pub backup: Option<PathBuf>,
}

/// Adds the notch's hooks, pointing at the running exe.
///
/// # Errors
///
/// Fails when the settings file is not valid JSON, or cannot be backed up or written.
pub fn install_hooks() -> anyhow::Result<Outcome> {
    let exe = env::current_exe().context("locating notchling.exe")?;
    let exe = exe.display().to_string();
    let permission_timeout = Config::load().hook_timeout().as_secs() + HOOK_ENTRY_MARGIN_SECS;
    update_settings(|settings| install(settings, &exe, permission_timeout))
}

/// Adds Gemini CLI hooks to the current user's `.gemini/settings.json`.
///
/// # Errors
///
/// Fails when the settings file is not valid JSON, or cannot be backed up or written.
pub fn install_gemini_hooks() -> anyhow::Result<Outcome> {
    let exe = env::current_exe().context("locating notchling.exe")?;
    let command = powershell_command(&exe, "--gemini-hook");
    update_settings_at(gemini_settings_path()?, |settings| {
        install_gemini(settings, &command)
    })
}

/// Adds Codex CLI hooks to the current user's `.codex/hooks.json`.
///
/// # Errors
///
/// Fails when the hooks file is not valid JSON, or cannot be backed up or written.
pub fn install_codex_hooks() -> anyhow::Result<Outcome> {
    let exe = env::current_exe().context("locating notchling.exe")?;
    let command = powershell_command(&exe, "--codex-hook");
    let permission_timeout = Config::load().hook_timeout().as_secs() + HOOK_ENTRY_MARGIN_SECS;
    update_settings_at(codex_hooks_path()?, |settings| {
        install_codex(settings, &command, permission_timeout)
    })
}

/// Whether every notch hook in `settings.json` runs the running exe. `false` when the
/// hooks are missing, come from an earlier version that needed a shell, or name another
/// copy, such as one that has since been moved.
///
/// # Errors
///
/// Fails when the settings file cannot be read or is not valid JSON.
pub fn hooks_point_here() -> anyhow::Result<bool> {
    let exe = env::current_exe().context("locating notchling.exe")?;
    let path = settings_path()?;
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err).with_context(|| format!("reading {}", path.display())),
    };
    let settings: Value = serde_json::from_str(&text)
        .with_context(|| format!("{} is not valid JSON", path.display()))?;
    Ok(runs_everywhere(&settings, &exe.display().to_string()))
}

/// Removes the notch's hooks.
///
/// # Errors
///
/// Fails when the settings file is not valid JSON, or cannot be backed up or written.
pub fn uninstall_hooks() -> anyhow::Result<Outcome> {
    update_settings(uninstall)
}

/// Removes notchling's Gemini CLI hooks from the current user's settings.
///
/// # Errors
///
/// Fails when the settings file is not valid JSON, or cannot be backed up or written.
pub fn uninstall_gemini_hooks() -> anyhow::Result<Outcome> {
    update_settings_at(gemini_settings_path()?, uninstall_gemini)
}

/// Removes notchling's Codex CLI hooks from the current user's hooks file.
///
/// # Errors
///
/// Fails when the hooks file is not valid JSON, or cannot be backed up or written.
pub fn uninstall_codex_hooks() -> anyhow::Result<Outcome> {
    update_settings_at(codex_hooks_path()?, |settings| {
        uninstall_events(settings, &CODEX_EVENTS)
    })
}

fn update_settings(
    change: impl FnOnce(&mut Value) -> anyhow::Result<()>,
) -> anyhow::Result<Outcome> {
    update_settings_at(settings_path()?, change)
}

fn update_settings_at(
    path: PathBuf,
    change: impl FnOnce(&mut Value) -> anyhow::Result<()>,
) -> anyhow::Result<Outcome> {
    let (mut settings, backup) = match fs::read_to_string(&path) {
        Ok(text) => {
            let settings: Value = serde_json::from_str(&text)
                .with_context(|| format!("{} is not valid JSON; fix it first", path.display()))?;
            (settings, Some(back_up(&path, &text)?))
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => (json!({}), None),
        Err(err) => return Err(err).with_context(|| format!("reading {}", path.display())),
    };
    change(&mut settings).with_context(|| format!("changing {}", path.display()))?;

    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let mut text = serde_json::to_string_pretty(&settings)?;
    text.push('\n');
    crate::atomic_file::write(&path, text.as_bytes())
        .with_context(|| format!("writing {}", path.display()))?;
    Ok(Outcome {
        settings: path,
        backup,
    })
}

/// `%USERPROFILE%\.claude\settings.json`.
fn settings_path() -> anyhow::Result<PathBuf> {
    let home = env::var_os("USERPROFILE").context("USERPROFILE is not set")?;
    Ok(Path::new(&home).join(".claude").join("settings.json"))
}

/// `%USERPROFILE%\.gemini\settings.json`.
fn gemini_settings_path() -> anyhow::Result<PathBuf> {
    let home = env::var_os("USERPROFILE").context("USERPROFILE is not set")?;
    Ok(Path::new(&home).join(".gemini").join("settings.json"))
}

/// `hooks.json` in `CODEX_HOME`, or in `%USERPROFILE%\.codex` without one.
fn codex_hooks_path() -> anyhow::Result<PathBuf> {
    let home = match env::var_os("CODEX_HOME").filter(|home| !home.is_empty()) {
        Some(home) => PathBuf::from(home),
        None => {
            let home = env::var_os("USERPROFILE").context("USERPROFILE is not set")?;
            Path::new(&home).join(".codex")
        }
    };
    Ok(home.join("hooks.json"))
}

/// Copies the settings next to themselves as `settings.json.notchling-backup-<unix time>`.
fn back_up(path: &Path, text: &str) -> anyhow::Result<PathBuf> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default();
    let original_name = path.file_name().unwrap_or_default();
    let mut suffix = 0u64;
    loop {
        let mut name = original_name.to_os_string();
        if suffix == 0 {
            name.push(format!(".notchling-backup-{stamp}"));
        } else {
            name.push(format!(".notchling-backup-{stamp}-{suffix}"));
        }
        let backup = path.with_file_name(name);
        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&backup)
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                suffix = suffix
                    .checked_add(1)
                    .context("too many backup files with the same timestamp")?;
                continue;
            }
            Err(error) => {
                return Err(error).with_context(|| format!("creating backup {}", backup.display()));
            }
        };
        if let Err(error) = file
            .write_all(text.as_bytes())
            .and_then(|()| file.sync_all())
        {
            drop(file);
            let _ = fs::remove_file(&backup);
            return Err(error).with_context(|| format!("writing backup {}", backup.display()));
        }
        return Ok(backup);
    }
}

/// The command that runs `exe` in PowerShell, to which Codex and Gemini CLI hand their hooks
/// on Windows. It runs a quoted path only behind an `&`.
fn powershell_command(exe: &Path, flag: &str) -> String {
    let exe = exe.display().to_string().replace('\'', "''");
    format!("& '{exe}' {flag}")
}

/// Whether a hook handler is one of ours. Claude Code's have the exe's flag in `args`;
/// Codex's and Gemini's, and Claude Code's from earlier versions, are one shell command.
fn is_ours(handler: &Value) -> bool {
    let Some(command) = handler.get("command").and_then(Value::as_str) else {
        return false;
    };
    match handler.get("args").and_then(Value::as_array) {
        Some(args) => {
            is_our_exe(command)
                && matches!(&args[..], [flag] if *flag == HOOK_FLAG || *flag == ACTIVITY_FLAG)
        }
        None => is_our_command(command),
    }
}

/// Whether a command for a shell runs our exe as a hook.
fn is_our_command(command: &str) -> bool {
    let quoted = |flag: &str, open: &str, close: &str| {
        command
            .strip_suffix(flag)?
            .strip_prefix(open)?
            .strip_suffix(close)
    };
    quoted(" --codex-hook", "& '", "'")
        .or_else(|| quoted(" --gemini-hook", "& '", "'"))
        // Gemini's and Claude Code's from earlier versions.
        .or_else(|| quoted(" --gemini-hook", "\"", "\""))
        .or_else(|| quoted(" --activity-hook", "\"", "\""))
        .or_else(|| quoted(" --hook", "\"", "\""))
        .is_some_and(is_our_exe)
}

/// Whether `path` names our exe, also as `ai-notch.exe`, its name before the rename.
fn is_our_exe(path: &str) -> bool {
    Path::new(path)
        .file_stem()
        .and_then(OsStr::to_str)
        .is_some_and(|name| {
            name.eq_ignore_ascii_case("notchling") || name.eq_ignore_ascii_case("ai-notch")
        })
}

/// Whether each event the notch listens to has a handler that starts `exe`, and
/// PreToolUse also runs the activity hook.
fn runs_everywhere(settings: &Value, exe: &str) -> bool {
    let runs = |event: &str, flag: &str| {
        settings["hooks"][event]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|group| group["hooks"].as_array())
            .flatten()
            .any(|handler| handler["command"] == exe && handler["args"] == json!([flag]))
    };
    EVENTS.iter().all(|event| runs(event, HOOK_FLAG)) && runs("PreToolUse", ACTIVITY_FLAG)
}

/// Adds one notchling entry per event, replacing any earlier ones. `args` has Claude Code
/// start `exe` itself: as a command it would go to Git Bash or, without that, to PowerShell,
/// and the two do not agree on how to run a quoted path.
fn install(settings: &mut Value, exe: &str, permission_timeout: u64) -> anyhow::Result<()> {
    uninstall(settings)?;
    let hooks = hooks_object(settings)?;
    for event in EVENTS {
        let timeout = match event {
            "StopFailure" => LIMIT_TIMEOUT_SECS,
            _ if WAITING_EVENTS.contains(&event) => permission_timeout,
            _ => QUICK_EVENT_TIMEOUT_SECS,
        };
        let mut handler = json!({
            "type": "command",
            "command": exe,
            "args": [HOOK_FLAG],
            "timeout": timeout,
        });
        if BACKGROUND_EVENTS.contains(&event) {
            handler["async"] = true.into();
        }
        if event == "StopFailure" {
            // In the background as well, and it can wake the session when it ends.
            handler["asyncRewake"] = true.into();
        }
        let mut entry = json!({ "hooks": [handler] });
        match event {
            "PreToolUse" => entry["matcher"] = PRE_TOOL_USE_MATCHER.into(),
            "StopFailure" => entry["matcher"] = STOP_FAILURE_MATCHER.into(),
            _ => {}
        }
        push_group(hooks, event, entry)?;
        if event == "PreToolUse" {
            let activity = json!({
                "matcher": "*",
                "hooks": [{
                    "type": "command",
                    "command": exe,
                    "args": [ACTIVITY_FLAG],
                    "timeout": QUICK_EVENT_TIMEOUT_SECS,
                    "async": true,
                }],
            });
            push_group(hooks, event, activity)?;
        }
    }
    Ok(())
}

/// Adds `group` behind the user's own hooks for `event`.
fn push_group(hooks: &mut Map<String, Value>, event: &str, group: Value) -> anyhow::Result<()> {
    hooks
        .entry(event)
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .with_context(|| format!("hooks.{event} is not a list"))?
        .push(group);
    Ok(())
}

/// Adds one entry per Codex event. The ones about a tool call run in the background, so
/// Codex never waits on them.
fn install_codex(
    settings: &mut Value,
    command: &str,
    permission_timeout: u64,
) -> anyhow::Result<()> {
    uninstall_events(settings, &CODEX_EVENTS)?;
    let hooks = hooks_object(settings)?;
    for event in CODEX_EVENTS {
        let timeout = match event {
            "PermissionRequest" | "Stop" => permission_timeout,
            "Interrupt" | "SessionEnd" => CODEX_END_TIMEOUT_SECS,
            _ => QUICK_EVENT_TIMEOUT_SECS,
        };
        let mut handler = json!({ "type": "command", "command": command, "timeout": timeout });
        if matches!(event, "PreToolUse" | "PostToolUse") {
            handler["async"] = true.into();
        }
        push_group(hooks, event, json!({ "hooks": [handler] }))?;
    }
    Ok(())
}

/// Installs Gemini's synchronous tool approval and final-answer hooks.
fn install_gemini(settings: &mut Value, command: &str) -> anyhow::Result<()> {
    uninstall_gemini(settings)?;
    let hooks = hooks_object(settings)?;
    for event in GEMINI_EVENTS {
        let timeout = if event == "AfterTool" {
            QUICK_EVENT_TIMEOUT_SECS.saturating_mul(1_000)
        } else {
            GEMINI_WAIT_MS
        };
        let handler = json!({
            "name": "notchling",
            "type": "command",
            "command": command,
            "timeout": timeout,
        });
        let mut entry = json!({ "hooks": [handler] });
        if event == "BeforeTool" {
            entry["matcher"] = "*".into();
        }
        push_group(hooks, event, entry)?;
    }
    Ok(())
}

/// Removes every notchling handler, and any group or event list left empty by that.
fn uninstall(settings: &mut Value) -> anyhow::Result<()> {
    uninstall_events(settings, &EVENTS)
}

fn uninstall_gemini(settings: &mut Value) -> anyhow::Result<()> {
    uninstall_events(settings, &GEMINI_EVENTS)
}

fn uninstall_events(settings: &mut Value, events: &[&str]) -> anyhow::Result<()> {
    let hooks = hooks_object(settings)?;
    for &event in events {
        let Some(groups) = hooks.get_mut(event).and_then(Value::as_array_mut) else {
            continue;
        };
        for group in groups.iter_mut() {
            if let Some(handlers) = group.get_mut("hooks").and_then(Value::as_array_mut) {
                handlers.retain(|handler| !is_ours(handler));
            }
        }
        groups.retain(|group| {
            group
                .get("hooks")
                .and_then(Value::as_array)
                .is_none_or(|handlers| !handlers.is_empty())
        });
        if groups.is_empty() {
            hooks.remove(event);
        }
    }
    let now_empty = hooks.is_empty();
    if now_empty && let Some(root) = settings.as_object_mut() {
        root.remove("hooks");
    }
    Ok(())
}

/// The `hooks` object, created if missing.
fn hooks_object(settings: &mut Value) -> anyhow::Result<&mut Map<String, Value>> {
    let Some(root) = settings.as_object_mut() else {
        bail!("the file is not a JSON object");
    };
    let hooks = root.entry("hooks").or_insert_with(|| json!({}));
    hooks.as_object_mut().context("\"hooks\" is not an object")
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r"C:\my tools\notchling.exe";

    /// Entries as earlier versions wrote them, for a shell to run `exe`.
    fn shell_hooks(exe: &str) -> Value {
        let hook = format!("\"{exe}\" --hook");
        let activity = format!("\"{exe}\" --activity-hook");
        json!({ "hooks": {
            "Stop": [{ "hooks": [{ "type": "command", "command": hook }] }],
            "PreToolUse": [
                { "matcher": "AskUserQuestion", "hooks": [{ "type": "command", "command": hook }] },
                { "matcher": "*", "hooks": [{ "type": "command", "command": activity }] },
            ],
        } })
    }

    #[test]
    fn install_adds_all_events_with_their_timeouts() {
        let mut settings = json!({ "model": "opus" });
        install(&mut settings, EXE, 130).expect("valid settings");
        for event in EVENTS {
            let handler = &settings["hooks"][event][0]["hooks"][0];
            assert_eq!(handler["command"], EXE, "{event} starts the exe itself");
            assert_eq!(handler["args"], json!(["--hook"]), "{event}");
        }
        assert_eq!(
            settings["hooks"]["PermissionRequest"][0]["hooks"][0]["timeout"],
            130
        );
        let questions = &settings["hooks"]["PreToolUse"][0];
        assert_eq!(questions["matcher"], "AskUserQuestion");
        assert_eq!(
            questions["hooks"][0]["timeout"], 130,
            "a question waits too"
        );
        let activity = &settings["hooks"]["PreToolUse"][1];
        assert_eq!(activity["matcher"], "*", "every tool");
        assert_eq!(activity["hooks"][0]["command"], EXE);
        assert_eq!(activity["hooks"][0]["args"], json!(["--activity-hook"]));
        assert_eq!(activity["hooks"][0]["async"], true, "never waited for");
        assert!(settings["hooks"]["Stop"][0].get("matcher").is_none());
        let limit = &settings["hooks"]["StopFailure"][0];
        assert_eq!(limit["matcher"], "rate_limit");
        assert_eq!(limit["hooks"][0]["asyncRewake"], true, "wakes the session");
        assert_eq!(limit["hooks"][0]["timeout"], 691_200, "outlasts a week");
        assert_eq!(
            settings["hooks"]["Stop"][0]["hooks"][0]["timeout"], 130,
            "a reply to Claude waits too"
        );
        assert_eq!(
            settings["hooks"]["Notification"][0]["hooks"][0]["timeout"],
            10
        );
        assert_eq!(
            settings["hooks"]["PostToolUse"][0]["hooks"][0]["async"],
            true
        );
        assert!(
            settings["hooks"]["PermissionRequest"][0]["hooks"][0]
                .get("async")
                .is_none(),
            "a permission request must be waited for"
        );
        assert_eq!(settings["model"], "opus");
    }

    #[test]
    fn install_twice_is_the_same_as_once() {
        let mut once = json!({});
        install(&mut once, EXE, 130).expect("valid settings");
        let mut twice = once.clone();
        install(&mut twice, EXE, 130).expect("valid settings");
        assert_eq!(once, twice);
    }

    #[test]
    fn other_hooks_survive_install_and_uninstall() {
        let original = json!({
            "hooks": {
                "Stop": [{ "hooks": [{ "type": "command", "command": "say done" }] }],
                "PreToolUse": [{ "matcher": "Bash", "hooks": [{ "type": "command", "command": "lint" }] }]
            },
            "theme": "dark"
        });
        let mut settings = original.clone();
        install(&mut settings, EXE, 130).expect("valid settings");
        assert_eq!(settings["hooks"]["Stop"].as_array().map(Vec::len), Some(2));
        assert_eq!(
            settings["hooks"]["PreToolUse"].as_array().map(Vec::len),
            Some(3),
            "the user's, the questions' and the activity's"
        );
        uninstall(&mut settings).expect("valid settings");
        assert_eq!(settings, original);
    }

    #[test]
    fn codex_hooks_go_behind_the_users_own() {
        let exe = Path::new(r"C:\O'Brien\my tools\notchling.exe");
        let command = powershell_command(exe, "--codex-hook");
        assert_eq!(
            command,
            r"& 'C:\O''Brien\my tools\notchling.exe' --codex-hook"
        );
        let original = json!({
            "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "say done" }] }] }
        });
        let mut settings = original.clone();
        install_codex(&mut settings, &command, 130).expect("valid hooks");
        install_codex(&mut settings, &command, 130).expect("valid hooks");
        let stop = settings["hooks"]["Stop"].as_array().expect("a list");
        // Codex remembers which hooks the user trusts by their place in the list.
        assert_eq!(stop[0]["hooks"][0]["command"], "say done");
        assert_eq!(stop.len(), 2);
        assert_eq!(stop[1]["hooks"][0]["timeout"], 130, "waits for a reply");
        assert_eq!(settings["hooks"]["Interrupt"][0]["hooks"][0]["timeout"], 3);
        let before_tool = &settings["hooks"]["PreToolUse"][0]["hooks"][0];
        assert_eq!(before_tool["async"], true, "never waited for");
        uninstall_events(&mut settings, &CODEX_EVENTS).expect("valid hooks");
        assert_eq!(settings, original);
    }

    #[test]
    fn gemini_hooks_run_in_powershell_and_replace_earlier_ones() {
        let exe = Path::new(r"C:\O'Brien\my tools\notchling.exe");
        let command = powershell_command(exe, "--gemini-hook");
        assert_eq!(
            command,
            r"& 'C:\O''Brien\my tools\notchling.exe' --gemini-hook"
        );
        let mut fresh = json!({});
        install_gemini(&mut fresh, &command).expect("valid settings");
        let wait = fresh["hooks"]["BeforeTool"][0]["hooks"][0]["timeout"].as_u64();
        assert!(
            wait > Some((MAX_HOOK_TIMEOUT_SECS + 30) * 1_000),
            "Gemini runs the tool when its own wait ends before the hook's: {wait:?}"
        );
        // Earlier versions wrote a command that PowerShell refuses.
        let refused = "\"C:/my tools/notchling.exe\" --gemini-hook";
        for earlier in [refused, &command] {
            let mut settings = json!({});
            install_gemini(&mut settings, earlier).expect("valid settings");
            install_gemini(&mut settings, &command).expect("valid settings");
            assert_eq!(settings, fresh, "{earlier} leaves nothing behind");
        }
        uninstall_gemini(&mut fresh).expect("valid settings");
        assert_eq!(fresh, json!({}));
    }

    #[test]
    fn uninstall_removes_the_hooks_key_it_created() {
        let original = json!({ "theme": "dark" });
        let mut settings = original.clone();
        install(&mut settings, EXE, 130).expect("valid settings");
        uninstall(&mut settings).expect("valid settings");
        assert_eq!(settings, original);
    }

    #[test]
    fn hooks_of_earlier_versions_are_replaced_and_removed() {
        let mut fresh = json!({});
        install(&mut fresh, EXE, 130).expect("valid settings");
        for exe in ["C:/my tools/notchling.exe", "C:/tools/ai-notch.exe"] {
            let mut settings = shell_hooks(exe);
            install(&mut settings, EXE, 130).expect("valid settings");
            assert_eq!(settings, fresh, "{exe} leaves nothing behind");
            let mut settings = shell_hooks(exe);
            uninstall(&mut settings).expect("valid settings");
            assert_eq!(settings, json!({}), "{exe}");
        }
    }

    #[test]
    fn hooks_count_only_when_every_event_runs_this_exe() {
        let mut settings = json!({});
        assert!(!runs_everywhere(&settings, EXE), "nothing installed");
        install(&mut settings, r"D:\old\notchling.exe", 130).expect("valid settings");
        assert!(!runs_everywhere(&settings, EXE), "another copy");
        install(&mut settings, EXE, 130).expect("valid settings");
        assert!(runs_everywhere(&settings, EXE));
        let mut without_activity = settings.clone();
        without_activity["hooks"]["PreToolUse"]
            .as_array_mut()
            .expect("PreToolUse list")
            .truncate(1);
        assert!(
            !runs_everywhere(&without_activity, EXE),
            "hooks from before the activity hook"
        );
        let mut with_a_shell = settings.clone();
        with_a_shell["hooks"]["Stop"] =
            shell_hooks("C:/my tools/notchling.exe")["hooks"]["Stop"].take();
        assert!(
            !runs_everywhere(&with_a_shell, EXE),
            "a hook that needs a shell"
        );
        settings["hooks"]
            .as_object_mut()
            .expect("hooks object")
            .remove("Stop");
        assert!(!runs_everywhere(&settings, EXE), "an event is missing");
    }

    #[test]
    fn only_notchling_run_as_a_hook_counts_as_ours() {
        for (command, args) in [
            (EXE, json!(["--hook"])),
            (EXE, json!(["--activity-hook"])),
            ("C:/tools/NOTCHLING.EXE", json!(["--hook"])),
        ] {
            let handler = json!({ "command": command, "args": args });
            assert!(is_ours(&handler), "{handler}");
        }
        for (command, args) in [
            ("node", json!(["--hook"])),
            (r"C:\notchling\other.exe", json!(["--hook"])),
            (EXE, json!(["--hook", "--verbose"])),
            (EXE, json!(["--uninstall-hooks"])),
            (EXE, json!([])),
            (EXE, Value::Null),
        ] {
            let handler = json!({ "command": command, "args": args });
            assert!(!is_ours(&handler), "{handler}");
        }
    }

    #[test]
    fn only_quoted_notchling_executables_count_as_our_shell_commands() {
        for command in [
            "\"C:/tools/notchling.exe\" --hook",
            "\"C:/tools/NOTCHLING.EXE\" --hook",
            "\"C:/old/ai-notch.exe\" --hook",
            "\"C:/tools/notchling.exe\" --gemini-hook",
            r"& 'C:\my tools\notchling.exe' --gemini-hook",
            r"& 'C:\my tools\notchling.exe' --codex-hook",
            "\"C:/tools/notchling.exe\" --activity-hook",
        ] {
            assert!(is_our_command(command), "{command}");
        }
        for command in [
            "\"C:/notchling/other.exe\" --hook",
            "\"C:/tools/not-notchling.exe\" --hook",
            "C:/tools/notchling.exe --hook",
            "\"C:/tools/notchling.exe\" --hook --verbose",
            "\"C:/tools/notchling.exe\"",
        ] {
            assert!(!is_our_command(command), "{command}");
        }
    }

    #[test]
    fn backups_never_overwrite_each_other() {
        let dir = env::temp_dir().join(format!("notchling-backup-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("temp dir is created");
        let settings = dir.join("settings.json");
        let first = back_up(&settings, "first").expect("first backup");
        let second = back_up(&settings, "second").expect("second backup");
        assert_ne!(first, second);
        assert_eq!(
            fs::read_to_string(&first).expect("first backup exists"),
            "first"
        );
        assert_eq!(
            fs::read_to_string(&second).expect("second backup exists"),
            "second"
        );
        fs::remove_dir_all(&dir).expect("temp dir is removed");
    }

    #[test]
    fn malformed_settings_are_refused() {
        assert!(install(&mut json!([]), EXE, 130).is_err());
        assert!(install(&mut json!({ "hooks": [] }), EXE, 130).is_err());
        assert!(install(&mut json!({ "hooks": { "Stop": {} } }), EXE, 130).is_err());
    }
}
