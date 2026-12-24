<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/logo/notchling-horizontal-white.svg">
  <img alt="notchling" src="assets/logo/notchling-horizontal.svg" width="360">
</picture>

**A Dynamic Island for Windows that watches your AI agents.**
Review Claude Code, Codex CLI and Gemini CLI tool calls, follow your usage limits and see your
system load from a small notch at the edge of the screen.

[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
![Windows 11](https://img.shields.io/badge/Windows-11-0078d4)
![Rust](https://img.shields.io/badge/Rust-2024-b7410e)
[![Slint](https://img.shields.io/badge/UI-Slint-2379f4)](https://slint.dev)

[Features](#features) · [Install](#install) · [Use](#use) ·
[Claude Code hooks](#claude-code-hooks) · [Codex CLI hooks](#codex-cli-hooks) · [Gemini CLI hooks](#gemini-cli-hooks) · [Settings](#settings) ·
[Privacy](#network-and-files) · [Uninstall](#uninstall)

</div>

## Features

A small black pill sits against an edge of the screen, the top one to start with,
and shows:

- **Claude Code requests.** Review and allow or deny tool calls, answer Claude's
  multiple-choice questions, or reply when it finishes a turn. An opt-in setting can
  automatically allow tool requests.
- **Going on after a usage limit.** When a limit stops a Claude Code session partway, the
  session carries on once the limit has reset, from where it stopped.
- **Codex CLI approvals.** Allow or deny what Codex wants to do outside its sandbox, and
  send a reply back after a turn.
- **Gemini CLI approvals.** Review each tool call on the notch or turn on automatic
  one-time approval, and send a reply back to Gemini after a turn.
- **AI usage limits.** How much of your Claude, ChatGPT (Codex) or Gemini limit is
  used, when it resets, tokens, burn rate and the provider's status.
- **Agent activity.** A verb from Claude Code's spinner, such as "Pondering", or the
  command it runs, such as "Running npm test", what Claude is doing right now, such as "Editing main.rs", how long it has been working, and a short alert when it finishes or needs
  your input.
- **System load.** CPU and GPU load, plus RAM and VRAM on hover.
- **Taskbar access.** Keep a familiar Windows taskbar button while notchling runs;
  launch it again to open the detail panel in the existing instance.
- **Provider diagnostics.** Settings shows whether usage readings are available, which
  local source supplied them, and the latest public service-status check.
- **Optional usage history.** Keep a local seven-day record of sanitized usage
  snapshots, with a 24-hour summary in Settings. Off by default.

One `.exe`: no installer, no background service, no telemetry. About 35 MB of RAM and
under 0.2% CPU when idle. Written in Rust with [Slint](https://slint.dev).

## Requirements

- Windows 11 (Windows 10 is untested).
- [Claude Code](https://docs.anthropic.com/en/docs/claude-code) for requests and
  alerts; the usage readings work without it.
- To build: the Rust toolchain for Windows (`stable-x86_64-pc-windows-msvc`).

## Install

Download the latest [Windows x64 release](https://github.com/WWH16/notchling/releases/latest),
extract the ZIP and compare its SHA-256 checksum with the `.sha256` file on the release.
The ZIP is named `notchling-vX.Y.Z-windows-x86_64.zip` and contains the executable,
README and license. Pushing a `vX.Y.Z` tag builds and publishes the ZIP and checksum.
Or build it from source:

```powershell
git clone https://github.com/WWH16/notchling.git
cd notchling
cargo build --locked --release
```

The exe is at the root of the extracted ZIP, or at `target\release\notchling.exe`
after a source build. Copy it to a folder where it will stay, for example
`%LOCALAPPDATA%\Programs\notchling\`. The Claude Code hooks point at the exe's path,
so moving it later means installing the hooks again.

## Use

Start `notchling.exe`. Only one copy runs at a time; launching it again opens and pins
the detail panel in the running instance.

The notch flows out of its screen edge in long, soft curves. At rest it shows the
notchling mark, then CPU and GPU if you turned them on. While an agent works, the mark
gives way to the selected provider's logo inside a ring with the share of its limit;
the hover panel always has the usage. The ring is green, turns amber at 80% and red at
95%, and stays empty while the share is unknown. After a break, until your next message
opens a new 5-hour window, Claude reports the session at 0%; the notch says "Ready"
and the panel "Not started" instead. While Claude Code is working, the notch peels
off its edge, whichever it is on, and floats just clear of it as an island. On the top or
bottom edge it also grows ears, like an iPhone's island for a live activity: Claude's
mark twinkles, each ray in its own time, a short light runs along the used part of its
ring, and one of Claude Code's spinner verbs and the working time, such as "Pondering 12m", with "×2"
when two sessions are working, sit at the far end; time, verb and command are those of the
session that has been at it the longest. Each turn gets a verb at random; Claude
Code does not say which one its own spinner shows. While a shell command runs, "Running"
and the command take the verb's place, from its first real command on, so a `cd` or a
variable before it is left out. One done within 0.4 seconds is not shown, and a side edge
has no room for it. The panel names the to-do in progress,
the command's description, or the file, search or site a tool works on. A soft band of
Claude's colour sweeps across the notch, keeping to its shape. It
docks again when a request or alert arrives. When the ring shows another provider, Claude's mark gets the
leading ear instead. Before a request card opens, the mark bursts once. On a side edge
the notch is a slim 38 px tab with the same ring and mark, and shows only the working time,
under the ring.

Every change of shape rides a spring that keeps its speed when interrupted, so a
pointer that leaves mid-morph turns the notch around smoothly. The pill leans toward a
pointer resting on it and gives a little under a press, and content slides out of the
screen edge as it fades in.

- **Hover** the pill and, after a moment's rest, the panel opens with every limit the
  provider has, each as a bar in the same green, amber and red, with how much is used
  and left and the clock time it resets ("Resets at 10:59 PM", "Resets Fri 6:59 AM"),
  on a 12 or 24-hour clock as set in Windows. On Claude's bars a mark shows how far the
  limit's time has run, as on claude.ai: "Now: 4 hr 2 min of 5 hr", "Now: day 5 of 7".
  It is the same panel on every edge. With more than one provider tracked, a ring for
  each sits at the top; click one to switch. On the left or right edge, pointing at a
  provider's ring opens the panel on that one. Claude shows
  its current session and weekly limits; ChatGPT its Codex windows (5-hour, weekly or
  monthly, as your plan has them); Gemini, through Antigravity, each model group's
  5-hour and weekly limits. Below them: tokens, burn rate, any incident on the status
  page, and CPU, GPU, RAM and VRAM. **Click** to keep the panel open, and again to
  close it. The pin at its top right keeps it open too, and the sliders beside the pin
  open Settings.
  With agents at work, or done within the last hour, the panel has a second tab,
  **Sessions**: each session's project, what it is doing ("Editing cart.ts", "Needs your
  input", "Finished") and for how long. Click one to bring its window to the front. The
  panel opens on this tab when more than one session runs.
- **Drag** it with the left button anywhere, on any display. Let go and it glides
  onto the screen edge nearest the cursor (top, bottom, left or right), flat side
  against it, and expands away from that edge. On the left or right edge it stands
  upright along it, its readings stacked. It stays put next time. **Double-click** it to
  send it back to the middle of the top edge. Turn on tucking in the
  settings and, on a side edge, it waits as a thin sliver until you point at it.
- **Right-click** it to pick the provider shown (Claude, ChatGPT or Gemini, as many as
  you track), open the settings, or quit. While Claude Code has no hooks for this
  notchling, "Add Claude Code hooks" is there too. "Pause alerts for 1 hour" keeps the
  notch quiet: no alerts, sounds, notifications or finished-turn cards, only the requests
  and questions Claude waits on. A crossed-out bell shows on the notch meanwhile, and the
  item becomes "Resume alerts" with the minutes left. While notchling runs, its button also appears
  on the Windows taskbar, where you can pin it for quick access.
- A dev server that starts listening comes up as an alert, such as "localhost:3000 is up"
  over "Vite in shop-api": **Open** shows it in your browser, **Stop** ends it. It goes
  after 5 seconds. One that only restarts, as on each save, or that listens on a random
  port, as in a test run, stays quiet. The panel lists them all for as long as they run,
  each with its own **Open** and **Stop**.
- **Open** on a "Needs your input" alert, or a click anywhere on it, brings that Claude
  Code window to the front.
- An alert never holds the notch: rest the pointer on it, beside its buttons, and the
  panel opens in its place. Right-click and dragging work as always.

The keyboard works too. With the panel shortcut turned on in the settings, Ctrl+Alt+P
moves it to the notch and opens the panel; Ctrl+Alt+P or Escape gives it back. There, Tab
moves between the buttons, Space or Enter presses one, 1 to 9 pick an option of a
question, the arrow keys scroll, and the menu key opens the right-click menu.

The notch and the Settings window grow with Windows' text size (Settings,
Accessibility, Text size), and the hover panel and Settings window follow Windows' Light
or Dark app mode (Settings, Personalization, Colors). With a Windows contrast theme on
(Settings, Accessibility, Contrast themes), both take its colours.

With Windows' "Show animations" turned off (Settings, Accessibility, Visual effects),
the notch changes shape at once instead of morphing and gliding, and Claude's working mark
rests still.

The notch hides while a fullscreen app, game or presentation is in front. Alerts
then arrive as Windows notifications instead. A question from Claude goes back to Claude
Code, where you can answer it, also when its card was already showing.

To start it when you sign in, tick **Start notchling when you sign in to Windows** in
Settings. That adds the running exe to your user's `Run` key; untick it to remove it.

## Claude Code hooks

Permission requests and task alerts come from Claude Code hooks. When they are missing,
outdated or name another copy of the exe, notchling asks at start whether to add them;
answer No and it stops asking. The notch's right-click menu offers them for as long as they
are missing, and Settings shows whether they run this copy, with a button to
install or reinstall them, and saving a new permission wait updates them. Or add them
yourself:

```powershell
notchling.exe --install-hooks
```

This backs up `%USERPROFILE%\.claude\settings.json` to
`settings.json.notchling-backup-<time>` in the same folder, then adds notchling to the
`PermissionRequest`, `Notification`, `Stop` and `UserPromptSubmit` events, to
`PreToolUse` for Claude's multiple-choice questions (`AskUserQuestion`), plus
`PostToolUse`, `PostToolUseFailure` and `PermissionDenied`, and a `PreToolUse` entry
for every tool (`--activity-hook`) that tells the notch what Claude is doing. Those last
ones run in the background and never slow a tool call down or decide anything.
`SessionEnd` takes a closed session off the list, and `StopFailure`, for usage limits
only, has a stopped session [go on](#after-a-usage-limit). Your other settings and hooks are left as they are, and
running it twice adds nothing twice. Claude Code picks up the change without a
restart. After updating notchling, run it again, or answer Yes when notchling asks at
start, to bring its hooks up to date.

Claude Code starts `notchling.exe` itself, without a shell, so the hooks do not need Git for
Windows. They need Claude Code 2.1.139 or newer.

How a permission request works:

- The notch shows the tool, what Claude says the call does (the line Claude Code shows
  above the command) and the **full** command or input over one button per choice,
  Allow and Deny, and "Open in app". An edit shows the lines it takes out and puts in. A command too long
  for the card fades out at the bottom with "+N lines"; scroll to read the rest.
- In a shell command, each command is orange, its flags are blue and quoted text is
  green. The colours are a reading aid: the text is always exactly what will run.
- When Claude Code suggests an allow rule for the call, a button offers it by name,
  such as "Always allow in this project: Bash(cargo build:*)". Clicking it allows the
  call and has Claude Code keep that rule; notchling keeps no rules of its own.
- **Automatically allow Claude and Gemini tool requests** is off by default in
  Settings. When on, each tool permission request is allowed once without review. Codex
  still asks, since it only does so to leave its sandbox. The setting does not add a
  permanent allow rule, and it does not auto-answer questions or replies. While it is on
  the resting notch shows an amber "Auto", and the hover panel says "Tool requests are
  allowed automatically".
- Allow and deny requests carefully: with automatic approval on, both agents can run
  requested commands without your review. Use it only for trusted projects.
- Allow and Deny ignore clicks for half a second after a card appears, fading in
  meanwhile, so a click meant for the window behind cannot answer it.
- With the shortcuts turned on in the settings, Ctrl+Alt+Y allows and Ctrl+Alt+N
  denies the request on the notch. The keys are only taken while a card shows.
- When Claude asks you to pick among options, the notch shows the question with its
  options as buttons, one question at a time; tick several and press Send answers
  where Claude allows more than one. "Open in app" hands the question back to Claude Code, which is
  also where you type an answer of your own.
- When Claude has a plan and asks to carry it out, the notch lists its steps with a tick
  each. "Approve" lets Claude start. Untick a step, with a click or its number key, and
  the button becomes "Send back without step 4": Claude takes that step out and presents
  the plan again. "Keep planning" turns the plan down, and Claude asks what to change. A
  plan that is not written as a list of steps is shown whole. Plans always ask, even with
  automatic approval on. A plan you work on in the sidebar that `/plan` opens is approved
  there and never reaches the notch.
- When Claude finishes a turn, the notch shows its last message with a reply box, under
  what the turn came to: "12 min", "3 files", "14 commands". Files are those Claude edited
  itself; what its commands changed is not known. A turn that began before notchling
  started has no counts.
  Type and press Enter, and Claude carries on with your reply as its next message,
  without you switching to Claude Code. Start the reply with a slash command, such as
  `/simplify` or `/beautiful-rust:rust-best-practices tidy main.rs`, and Claude loads
  that skill first. Built-in commands such as `/clear` only work in the app. Leave the
  card alone and it closes after 8 seconds, or the time set in Settings, as a thin line
  along its foot runs out;
  pointing at the card keeps it. "Open in app" brings that Claude window to the front
  instead, and "Dismiss" closes the card.
- With automatic approval off, notchling never approves a request by itself. If the
  notch is not running, if you do not answer within the permission wait (120 s by
  default), or if anything goes wrong, Claude Code shows its normal dialog. The card
  counts down the time left.
- After you answer, the notch says "Allowed" or "Denied" over the command, or the tool,
  for a second and a half. Not when another card or an alert is waiting, and not for an
  answer given in Claude Code.
- Requests from several sessions queue up on the notch.
- While a session's window is already in front, its cards come without the chime and its
  "Needs your input" alerts and toasts stay away, since you are looking at it. The
  Claude desktop app counts as one window, whichever session it shows.
- If you answer in Claude Code instead, the card goes away by itself once the tool has
  run, failed or been denied, or when that session's turn ends.

The notch talks to the hooks over a named pipe that only your Windows user can open.

While Claude Code is working, notchling keeps the PC from going to sleep. It lets go
when Claude finishes, waits for you or reaches a usage limit, and after two hours at the
latest.

### After a usage limit

When a usage limit stops a Claude Code session partway, notchling has it go on once the
limit has reset:

- Claude carries on where it stopped, with all it did before. It is told not to start over
  and not to repeat what is done.
- Claude Code and the Claude desktop app continue some sessions themselves. notchling gives
  them five minutes after the reset, then continues the sessions that have not gone on by
  then, such as those whose limit took more than a day to reset.
- Until then the panel's Sessions tab says "Limit reached, continues after 2:20 PM".
  notchling does not continue one that says "Stopped by a limit".
- Send the session a message, close it, or press Esc in a terminal while Claude Code itself
  waits for the reset, and notchling leaves it alone. To turn it off for every session,
  untick **Continue after a usage limit** in the settings. Turning off what Claude Code or
  the desktop app has for this does not stop notchling.
- notchling has to keep running, and the session has to stay open: one whose window or
  process is gone cannot be woken. The PC may sleep meanwhile; the session then goes on
  five minutes after the PC wakes up.
- In a terminal, Claude Code opens a menu when the limit is more than a day from its reset.
  The session goes on only once you close that menu.
- Its permission requests still ask you, so a session that goes on while you are away stops
  at the first one.
- A limit that is still out ten minutes after it should have reset is left alone.

Scripts built on the Claude Agent SDK, and Codex CLI and Gemini CLI sessions, do not go on by
themselves.

## Codex CLI hooks

Install these hooks separately when you want Codex on the notch:

```powershell
notchling.exe --install-codex-hooks
```

This backs up `%USERPROFILE%\.codex\hooks.json`, or the one in `CODEX_HOME`, then adds
notchling behind the hooks that are there. Codex runs a new hook only once you trust it:
start `codex`, type `/hooks` and trust the ones that run `notchling.exe`. The same goes
for a copy of notchling at another path.

- When Codex wants to do something its sandbox does not let it, the notch shows the same
  card as for Claude. **Open in app** hands the request back, and so does a card nobody
  answers: Codex then asks in its own window.
- The panel lists Codex's sessions with what each one is doing. The verb and the working
  time on the resting notch stay Claude's.
- A reply typed after Codex finishes becomes its next prompt.

See [Codex's hooks reference](https://developers.openai.com/codex/hooks) for its input
and output rules. Remove the hooks with:

```powershell
notchling.exe --uninstall-codex-hooks
```

## Gemini CLI hooks

Install these hooks separately when you want Gemini tool calls and replies on the notch:

```powershell
notchling.exe --install-gemini-hooks
```

This backs up `%USERPROFILE%\.gemini\settings.json`, then adds notchling to Gemini's
`BeforeTool`, `AfterTool` and `AfterAgent` hooks. Existing settings and hooks are kept.
If you added these hooks with a build from before 24 December 2026, run the command again
with a newer one: the earlier hooks never ran, and Gemini CLI used its tools without asking
the notch.

The `BeforeTool` hook matches every tool. By default, each call pauses for your
decision. With automatic approval enabled, each gets a one-time Allow without a card.
Otherwise, if notchling is unavailable or the request times out, the hook denies the
tool call; Gemini's hook system otherwise continues when a hook does not return output.
Choosing **Deny, retry in Gemini** denies the current call, which Gemini may then retry.
A reply typed after Gemini finishes asks Gemini to retry with that reply. See
[Gemini CLI's hooks reference](https://github.com/google-gemini/gemini-cli/blob/main/docs/hooks/reference.md)
for its input and output rules.

What to expect from Gemini CLI with these hooks:

- Allow on the notch does not replace Gemini CLI's own question. In an approval mode that
  asks you before a tool call, such as the default one, it still asks in the terminal.
- A hook it cannot start is only a warning to Gemini CLI, and the tool runs. So install
  these hooks again after moving `notchling.exe`, and remove them before deleting it.
- While the notch shows the reply card of a finished turn, Gemini CLI holds back the next
  prompt you type. Esc in the terminal ends that wait.
- Each tool call takes longer, since Gemini CLI starts PowerShell for every hook. On the PC
  this was measured on, that added 0.5 to 1.5 seconds with PowerShell 7, and 2 to 5.5
  seconds with the Windows PowerShell that comes with Windows.

Remove the hooks with:

```powershell
notchling.exe --uninstall-gemini-hooks
```

## Usage data

| Provider | Source | Exact or estimated |
|---|---|---|
| Claude | The usage endpoint behind Claude Code's `/usage` screen, signed in with the Claude desktop app's login or Claude Code's own | Exact: every limit it reports (current session, weekly, any per-model weekly), with reset times |
| Claude | Claude Code's logs in `%USERPROFILE%\.claude\projects` | Tokens and burn rate; an estimated reset time when the endpoint is unavailable |
| ChatGPT | Codex CLI sessions in `%USERPROFILE%\.codex\sessions` | Exact, as of your last Codex turn: each window, named by its length |
| Gemini | The Antigravity CLI's `/usage` command (`agy`, in `%LOCALAPPDATA%\agy\bin`), every 5 minutes | Exact: 5-hour and weekly limits for each model group |
| Gemini | Gemini CLI sessions in `%USERPROFILE%\.gemini\tmp`, when Antigravity is not installed or fails | Estimated: requests today against the daily limit you set |

About the Claude account source:

- It follows the account the Claude desktop app is signed in to: it reads the app's
  login, which Windows keeps encrypted for your user, and never refreshes or writes
  it. Switch accounts in the app and the notch follows within 30 seconds.
- Without the desktop app it uses the login in `%USERPROFILE%\.claude\.credentials.json`.
  Only the Claude Code CLI refreshes that file. So when the stored token has expired,
  notchling refreshes it the same way Claude Code does (`platform.claude.com`, Claude
  Code's client id) and writes the new tokens back, leaving every other field as it
  was. The CLI then carries on with them.
- If the CLI refreshes at the very same moment, the CLI may ask you to sign in once
  (`claude /login`). The desktop app is not affected.
- Tokens are never logged or shown in errors.
- The endpoint is unofficial and may change. It is asked every 5 minutes: asked more
  often, it turns your login away for up to an hour, and Claude Code's `/usage` with it.
- When it fails, the last numbers stay, with their age beside them, until their session
  resets. Without any, the notch falls back to the local logs: the ring stays empty,
  tokens and burn rate still show, and "estimated" appears beside the provider's name.
  Either way, **Connections** in the settings says why the endpoint gave no new limits.
- You can turn this source off in the settings.

When a limit you ran out of is back, the notch says so once, such as "Claude limit is
back", with what is used of the session and the week. **Open Claude** brings your last
Claude Code session to the front; with no session to open, **Details** opens the panel. A
weekly limit that is still used up holds the alert back, and a limit on a single model
has none.

## Settings

Right-click the notch and choose **Settings…**, or edit
`%APPDATA%\notchling\config.toml`. Every key is optional:

| Key | Default | Meaning |
|---|---|---|
| `provider` | `"claude"` | Usage shown on the notch: `"claude"`, `"chatgpt"` or `"gemini"` |
| `providers` | `["claude", "chatgpt", "gemini"]` | Providers whose usage is read and offered in the menu. The others are never read; with none, the ring and limits leave the notch |
| `usage_history` | `false` | Keep sanitized usage snapshots locally for up to seven days |
| `hook_timeout_secs` | `120` | How long a permission request waits for you (5 to 580) |
| `reply_wait_secs` | `8` | How long a reply card nobody touches stays; `0` keeps it as long as a request waits |
| `gemini_daily_requests` | `1000` | Your Gemini CLI daily request limit |
| `request_shortcuts` | `false` | Ctrl+Alt+Y allows and Ctrl+Alt+N denies the request on the notch |
| `panel_shortcut` | `false` | Ctrl+Alt+P moves the keyboard to the notch, opening the panel, and back |
| `request_sound` | `false` | Play a notification chime when Claude asks for a permission, question or reply |
| `auto_accept_tool_requests` | `false` | Allow each Claude and Gemini tool permission once without review; does not add permanent rules |
| `continue_after_limit` | `true` | Have a Claude Code session that a usage limit stopped go on once the limit has reset |
| `tuck` | `false` | On the left or right edge, the notch waits as a thin sliver until you point at it |
| `show_cpu` | `true` | Show CPU load on the pill, and RAM in the panel |
| `show_gpu` | `true` | Show GPU load on the pill, and VRAM in the panel |
| `edge` | `"top"` | The screen edge the notch sticks to: `"top"`, `"bottom"`, `"left"` or `"right"`; set by dragging |
| `position` | `0.5` | Where along that edge it sits, from 0 to 1 (left to right, or top to bottom on a side edge); set by dragging |
| `offer_hooks` | `true` | Ask at start to add the Claude Code hooks when they are missing; turned off when you answer No |
| `monitor` | primary display | Display the notch sits on, as Windows names it: `monitor = '\\.\DISPLAY2'` (single quotes, so the backslashes stay as they are) |

Settings also shows **Connection health** for each provider: the usage source's last
result and freshness, plus the provider's public status-page result. Providers you
have not selected are not polled for public status.

A longer permission wait reaches Claude Code only after running `--install-hooks`
again, since the hook entry carries its own timeout. A config file with a typo is
ignored, and the settings window will not overwrite it.

When enabled, Settings shows the number of readings from the previous 24 hours, their
peak usage and the latest reading age. Turning history off pauses new recordings and
keeps existing entries until their seven-day expiry.

## Network and files

notchling sends no telemetry. It connects to:

- `api.anthropic.com`, for the Claude account usage, and `platform.claude.com`, to
  refresh Claude Code's login when it has expired (only while Claude is tracked);
- the public status pages `status.claude.com`, `status.openai.com` and
  `status.cloud.google.com`, for the provider shown, every 5 minutes.

It also runs `agy -p /usage` every 5 minutes when the Antigravity CLI is installed and
Gemini is tracked. The
CLI asks Google for your quota with its own login, in an empty folder of notchling's
own, `%LOCALAPPDATA%\notchling\antigravity`, so it never touches a project.

It writes:

- `%APPDATA%\notchling\config.toml`, when you save settings, pick a provider or move
  the notch;
- `%USERPROFILE%\.claude\.credentials.json`, the new tokens only, when it refreshes
  Claude Code's expired login;
- `%LOCALAPPDATA%\notchling\crash.log`, only if it crashes;
- `%LOCALAPPDATA%\notchling\usage-history.json`, only when usage history is enabled;
- `%USERPROFILE%\.claude\settings.json` and its backups, when you install or remove
  the hooks;
- `%USERPROFILE%\.codex\hooks.json` and its backups, when you install or remove the Codex
  CLI hooks;
- `%USERPROFILE%\.gemini\settings.json` and its backups, when you install or remove
  the Gemini CLI hooks;
- the registry key `HKCU\Software\Classes\AppUserModelId\notchling`, the first time it
  shows a Windows notification. Windows only shows notifications from apps it knows.

## Credits

The provider logos are their publishers' own paths, unchanged: Claude and Google
Gemini from [Simple Icons](https://simpleicons.org) 16.36.0 (CC0), OpenAI from
[LobeHub Icons](https://github.com/lobehub/lobe-icons) 1.101.0 (MIT), since Simple
Icons no longer carries it. The marks are trademarks of Anthropic, OpenAI and Google,
shown only to name whose usage is on the notch.

notchling's own logo and icons are in [assets/logo](assets/logo), with how to use them.

The UI is set in [Inter](https://github.com/rsms/inter) 4.1 by Rasmus Andersson,
bundled in the exe under the SIL Open Font License 1.1
([ui/fonts/Inter-OFL.txt](ui/fonts/Inter-OFL.txt)).

## Uninstall

1. Remove the hooks while the exe is still there:

   ```powershell
   notchling.exe --uninstall-hooks
   ```

   If you installed the hooks of the other two, also run
   `notchling.exe --uninstall-codex-hooks` or `notchling.exe --uninstall-gemini-hooks`.

2. Quit notchling (right-click, **Quit notchling**) and delete the exe, plus its
   shortcut in `shell:startup` if you made one.
3. Delete the settings, optional local usage history and crash log:

   ```powershell
   Remove-Item -Recurse -ErrorAction SilentlyContinue "$env:APPDATA\notchling", "$env:LOCALAPPDATA\notchling"
   ```

4. Remove the notification registration:

   ```powershell
   reg delete "HKCU\Software\Classes\AppUserModelId\notchling" /f
   ```

5. Optionally delete the `settings.json.notchling-backup-*` files in
   `%USERPROFILE%\.claude`.

## Footprint

Release build on the development machine: a 16 MB exe, about 35 MB of RAM (14 MB
private) and under 0.2% CPU when idle, startup included. Slint's software renderer is
used, since the OpenGL renderer took three times the memory for the same look.

## Contributing

Bug reports and pull requests are welcome. Before you open a pull request, make sure
these pass:

```powershell
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
```

Commit messages follow [Conventional Commits](https://www.conventionalcommits.org).
Never commit real logs, tokens, prompts or hook payloads; test fixtures in
`tests/fixtures/` are synthetic.

Design notes live in `docs/`: [SPEC.md](docs/SPEC.md) is the original brief,
[PLAN.md](docs/PLAN.md) the build plan, progress and deviations, and
[FINDINGS.md](docs/FINDINGS.md) what the data sources and hooks actually look like.

## License

[MIT](LICENSE) © 2026 John Ansley Rocel
