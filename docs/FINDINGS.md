# Phase 0.5 findings

Checked on 2026-10-26 on the development machine. Synthetic samples of every format
live in `tests/fixtures/`. No real payloads, tokens or prompts are committed.

## V1: Claude Code hooks in the desktop app (confirmed)

- Hooks from `.claude/settings.local.json` fire inside the Claude desktop app's Code
  tab. The file watcher picked up the new hooks mid-session; no restart was needed.
- Hook commands run through Git Bash on this machine (Git is installed). Quote the
  exe path, since the user profile path contains spaces. Since 2026-12-24 notchling's
  need no shell, see "Hooks without a shell" below.
- `PermissionRequest` fires before the dialog. Each one is followed by a
  `Notification` with `notification_type: "permission_prompt"`, which arrives only
  after the `PermissionRequest` hook returns. The notch must ignore that duplicate
  notification type and show its own request card instead.
- The temporary probe was a PowerShell script and blocked each prompt for about 5 to 6
  seconds, because of PowerShell startup. The real hook is a native exe, which keeps
  this delay small.
- Exiting 0 with no output gave the normal permission flow every time.

### Input fields seen

Common to every event: `session_id`, `transcript_path`, `cwd`, `hook_event_name`,
`prompt_id`, `scratchpad_dir`.

- `PermissionRequest`: `tool_name` (`Bash`, `PowerShell`, ...), `tool_input`
  (`command`, `description` for shell tools; other tools carry their own fields),
  `permission_mode`, `effort` (`{"level": ...}`), `permission_suggestions` (list of
  `{type: "addRules", rules, behavior, destination}`).
- `Notification`: `message`, `notification_type` (`permission_prompt`,
  `idle_prompt`, `agent_needs_input`, ...), optional `title`.
- `UserPromptSubmit`: `prompt`, `permission_mode`, `session_title`. It also fires
  for messages the user sends while Claude is mid-turn.
- `Stop`: `stop_hook_active`, `last_assistant_message`, `permission_mode`, `effort`,
  `background_tasks`, `session_crons` (captured in step 2.1).

### Output (from the hooks docs)

Allow:

```json
{"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": {"behavior": "allow"}}}
```

Deny, with a reason shown to Claude:

```json
{"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": {"behavior": "deny", "message": "Denied from notchling"}}}
```

No decision: exit 0 with no stdout. Exit code 2 is not a deny on this event.

Hook `timeout` is in seconds; command hooks default to 600. The installer sets an
explicit timeout slightly above the notch's own wait, so the notch always gives up first.

### Live use (2026-10-27, Claude Code 2.1.307 in the desktop app)

- When the user answers in Claude Code's own dialog, or auto mode decides, Claude Code
  goes on without the `PermissionRequest` hook and does not end it: the hook and its
  `bash.exe` parent keep running until the hook gives up. The notch therefore showed
  such requests until its 120 s wait ran out.
- No hook event fires at the moment of approval. The closest are `PostToolUse`,
  `PostToolUseFailure` and `PermissionDenied`, whose payloads carry `tool_name` and
  `tool_input` (and `tool_use_id`, which `PermissionRequest` lacks). The notch matches
  them to a waiting request by session, tool and command, and `Stop` clears anything
  left in that session.
- Command hooks accept `"async": true` and then run in the background without blocking
  the tool call; the installer uses it for those three events, which fire on every
  tool call.
- winit keeps `WS_CAPTION` on frameless windows and hides it in `WM_NCCALCSIZE`. With a
  window region set, activating or deactivating the window (a click on the notch, or
  `SetForegroundWindow` for the right-click menu) made Windows paint a classic title
  bar, title text and all, across the top of the window, even outside its region.
  Dropping the caption styles (plain `WS_POPUP`) was not enough: the bar still came
  with the menu. What stopped it: the notch's own window procedure, put in front of
  winit's, answers `WM_NCACTIVATE` and `WM_NCPAINT` without the default painting, and
  the menu now belongs to a hidden helper window, so opening it no longer activates
  the notch.

### Permission updates (step 10.1, hooks docs read 2026-11-10)

- An `allow` decision may carry `updatedPermissions`, a list of the same entries as
  `permission_suggestions`: `addRules`, `replaceRules`, `removeRules` (`rules` of
  `{toolName, ruleContent?}`, `behavior`, `destination`), `setMode` and
  `addDirectories` / `removeDirectories`.
- `destination` is `session` (in memory, gone when the session ends), `localSettings`
  (`.claude/settings.local.json`), `projectSettings` or `userSettings`.
- The docs say a hook can echo a suggestion it received as its own
  `updatedPermissions`. That is "Always allow" without the notch holding any rule.
- `permission_suggestions` is optional and is not the list of options the dialog shows:
  the file-edit dialog builds its own. With no suggestion, offer only Allow and Deny.
- Deny and ask rules still win over a hook's `allow`. A `deny` may set `interrupt: true`
  to stop Claude.
- The docs put the `permission_prompt` notification about six seconds into the wait,
  not after the hook returns as V1 read it; the notch ignores that type either way.
- Not tried live yet: step 10.3 checks that a `session` rule stops the next prompt.

### Interrupted turns (2026-12-06, Claude Code 2.1.335, hooks docs read the same day)

- The docs say `Stop` "does not run if the stoppage occurred due to a user interrupt",
  and no other hook fires for one. Esc also cancels pending `PostToolUse` hooks.
- Every payload carries `transcript_path`. On an interrupt Claude Code logs a user
  message whose text is `[Request interrupted by user]`, or `... for tool use]` when a
  tool was running. Until the next prompt only bookkeeping rows follow it
  (`queue-operation`, `data-flow-records`, `last-prompt`), never another `user` or
  `assistant` row.
- The transcript is written asynchronously, so a new prompt's row can land after its
  `UserPromptSubmit`. The notch counts an interrupt only if its timestamp falls after
  the turn began.
- Not handled: a turn that another API error ended. `StopFailure` is hooked for limits only
  (see below), so such a turn still ends at the two-hour safety release.

### Usage limits (2026-12-24, Claude Code 2.1.341 and 2.1.355, hooks docs read the same day)

Tried with real sessions against a local stand-in for the API that answers like one whose
limit is reached. No real limit was reached, and the desktop app itself was not tried.

- `StopFailure` runs instead of `Stop` when an API error ends the turn. Its matcher is the
  error's type, `rate_limit` for a limit. The payload names the limit and its reset only as
  text: "You've hit your 5-hour limit · resets 1:18am (Asia/Manila)". A subagent's own stop
  has an `agent_id`.
- The transcript has the time. The stop is an `assistant` row with `isApiErrorMessage` and
  `quotaLimits.resetsAt` in Unix seconds. It can land a moment after the hook starts.
- A server that only limits requests for a moment ("not your usage limit") gives the same
  `rate_limit`, but its row has no `quotaLimits`.
- The hook's output is ignored, unless its entry sets `asyncRewake`: it then runs in the
  background, and exit code 2 starts a new turn in the same session, with the hook's stderr
  as a system reminder. The session keeps its history, finished tool calls included. Any
  other exit code starts nothing. A session at work reads the text in its running turn.
- An `asyncRewake` hook keeps to its `timeout`, and 8 days work. It does not hold up the
  end of a terminal session or of a one-shot `claude -p "..."`.
- It does hold up a session that gets its messages through a pipe, as the Agent SDK and the
  desktop app run it: with its input closed, that ends in 0.2 seconds without the hook, and
  only after the hook with it. Transcript rows name what runs the session in `entrypoint`:
  `cli`, `claude-desktop`, or `sdk-cli` and the like for a script. The notch does not wait
  for a script.
- Claude Code tells its hooks its process id as `CLAUDE_PID` (since 2.1.214). A process
  stopped from outside runs no `SessionEnd` and leaves its background hooks running, so the
  hook watches that process and ends with it.
- After two or three woken turns in a row that fail at once, Claude Code drops the next one,
  so waking a session while the limit is still out can lose the wake that matters.
- In a terminal Claude Code continues by itself (`autoContinueAtUsageLimit`): here 52, 69 and
  84 seconds after the reset. The docs leave out resets more than a day away, among others.
  Its wait shows in the transcript as `system` rows: "Usage limit reached · set to continue
  automatically at 1:28am", and "Automatic continue cancelled · ..." after Esc. A wake after
  that would still start a turn, so the notch has to respect the row itself.
- For a limit days away a terminal opens the `/rate-limit-options` menu instead. A wake waits
  behind it until the user closes it.

### Hooks without a shell (2026-12-24, Claude Code 2.1.355, hooks docs read the same day)

Tried in real sessions against the same stand-in for the API. No PC without Git for Windows
was at hand.

- With a list in `args`, Claude Code starts the program in `command` itself. Nothing needs
  quotes, and the entry's `shell` is ignored. Claude Code's changelog names
  2.1.139 as the first version with it.
- Without `args`, `command` goes to Git Bash, or to PowerShell where Git for Windows is
  missing. PowerShell refuses a command that starts with a quoted path, so none of the hooks
  notchling installed until now ran there.
- Entries with `args` run with Git Bash, with `"shell": "powershell"`, and with
  `CLAUDE_CODE_GIT_BASH_PATH` naming a `bash.exe` that only fails. The old entries failed in
  the last two.
- Standard input, a decision on standard output, `async`, and `asyncRewake` with exit code 2
  and its message on stderr work as they do through a shell.
- Two entries for one event that differ only in `args` both run, so `--hook` and
  `--activity-hook` can share `PreToolUse`.
- The hook's parent is `claude.exe` now, not `bash.exe`. Claude Code waits 49 ms for the hook
  of a prompt or a finished turn instead of 86 (medians of 24, with no notch running).

### Compared with CodeIsland (2026-11-10)

CodeIsland (macOS, Swift, 30+ agents) is the same idea. For Claude Code it does what
notchling does: hooks in `settings.json` forwarded over a local socket, approve and
deny, answers to questions, usage limits, opt-in approve and deny shortcuts shown on
the card, sounds, hiding in fullscreen. What it has for Claude that notchling lacks:
always-allow (10.3), a hooks status and repair screen (10.21), a toggle shortcut
(10.22), no ping for the session in front (10.23), a per-session list with the current
tool (10.5) and the agent's checklist as progress. Its other agents are out of scope
for now.

## V2: Codex CLI (confirmed, exact %)

- Sessions: `~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl.zst`. The files are
  **zstd-compressed**, so the parser needs the `zstd` crate.
- `event_msg` lines with `payload.type == "token_count"` carry `payload.rate_limits`:
  `primary` / `secondary` objects with `used_percent`, `window_minutes` and
  `resets_at` (Unix seconds), plus `plan_type`.
- This account reports `plan_type: "go"` (ChatGPT Go, not Pro) with a single
  43200-minute (30-day) primary window and no secondary window.
- Latest session on this machine: 2026-10-15. The notch shows the last known value
  with its age.
- Codex holds a session's log open until the session ends
  (`codex-rs/rollout/src/recorder.rs`), and Windows updates the time and size in a
  folder's listing only when a file is closed. They can be old; ask the file itself.
- Codex 0.173 hands a hook's command to PowerShell (`-NoProfile -Command`), not to `cmd`:
  a quoted path needs an `&` in front, or the hook fails without running. Standard input
  and output pass through byte for byte. Trust is kept per place in the list, so a hook
  added in front of others makes the user trust those again.
- `~/.codex/hooks.json` exists, so Codex has its own hook system. That matters for
  the later ChatGPT approval-forwarding idea and is out of scope for now.

## V3: Gemini CLI (confirmed, estimate only)

- Sessions: `~/.gemini/tmp/<project>/chats/session-*.jsonl`.
- Lines with `type: "gemini"` carry `model`, `timestamp` and
  `tokens: {input, output, cached, thoughts, tool, total}`.
- `~/.gemini/tmp/<project>/logs.json` lists user prompts (`sessionId`, `messageId`,
  `type`, `message`, `timestamp`).
- No quota or limit field exists anywhere, so the Gemini % stays an estimate against a
  configured daily request limit.
- Latest CLI session on this machine: 2026-06-18.
- `~/.gemini` also holds Antigravity data, which is out of scope.
- Revisited 2026-10-27: the Antigravity CLI (`agy`, installed in
  `%LOCALAPPDATA%\agy\bin`) has a `/usage` slash command. `agy -p /usage` prints one
  limit per line, tab-separated: model group, limit name, share **remaining** and the
  reset time (RFC 3339), such as `Gemini Models`, `Five Hour Limit Remaining`, `100%`,
  `2026-10-27T18:40:20Z`. Groups seen: `Gemini Models` and `Claude and GPT models`
  (5-hour and weekly each), and `Gemini 4 Argon` (weekly only). A run takes about
  7 seconds; the CLI fetches `retrieveUserQuotaSummary` from
  `daily-cloudcode-pa.googleapis.com` with its own login. Another app on this machine
  (codenotch) already reads Antigravity's quota this way, from a workspace folder of its
  own. notchling now does the same and keeps the Gemini CLI estimate as the fallback.

### Gemini CLI hooks (2026-12-24, Gemini CLI 0.49.0)

Tried with the real CLI, headless and in a terminal, in a home of its own against a local
stand-in for the API.

- On Windows it hands a hook's command to PowerShell: to `pwsh` when it finds one, else to
  `powershell.exe`. As with Codex, a quoted path needs an `&` in front, and text outside
  ASCII comes through intact both ways. A program cannot be named apart from its arguments.
- A hook that fails, or runs longer than its `timeout`, is only a warning: the tool runs. So
  the hooks notchling installed until now, which PowerShell refused, let every call through.
  The entry's `timeout` counts PowerShell's start too, so it has to stay above any wait the
  settings allow.
- `BeforeTool` comes before the CLI's own question. A hook that allows does not answer that
  question. One that denies ends the call, and its reason goes to the model.
- `deny` from `AfterAgent` starts a new turn with the reason as its prompt. A prompt typed
  while that hook runs is held back until it ends, or until Esc.
- Esc during `BeforeTool` cancels the call, but the hook runs on, so its card stays on the
  notch. Allowing it then runs nothing.
- A tool call took 0.1 to 0.3 s without hooks, 0.7 to 1.7 s with them and `pwsh`, and 2.0
  to 5.6 s with `powershell.exe` (4 runs each, after one to warm up).

## V4: Claude account usage (confirmed, exact %)

- `GET https://api.anthropic.com/api/oauth/usage` with
  `Authorization: Bearer <claudeAiOauth.accessToken>` and
  `anthropic-beta: oauth-2025-04-20` returned 200.
- Token source: `~/.claude/.credentials.json`, key `claudeAiOauth`. It also holds
  `expiresAt` (ms), `subscriptionType` (`pro` here) and a `refreshToken`. notchling
  never uses the refresh token. An expired token means "estimated" until Claude Code
  refreshes it.
- Use the `limits` array: `kind` (`session`, `weekly_all`), `percent`, `resets_at`
  (ISO 8601 or null), `is_active`. `five_hour` and `seven_day` carry the same data as
  `utilization` and are the fallback.
- `seven_day_breakdown.rows` splits weekly usage by `claude_code`, `chat`, `cowork`
  and `other`, which works for the hover view.
- Many other keys are internal codenames. Ignore them, and parse with every field
  optional.
- The claude.ai session-token fallback (step 4.2) may be unnecessary. Revisit before
  building it.
- Checked again at step 4.1 (2026-10-27): the token in `.credentials.json` had expired
  hours earlier while Claude Code kept working in the desktop app's Code tab. The
  desktop app does not seem to refresh that file; the terminal CLI does. So the exact %
  is only there while the CLI login is fresh, and the local estimate covers the rest.
  Without a token the endpoint answers 401.
- Confirmed later the same day: desktop Code sessions get
  `CLAUDE_CODE_SDK_HAS_HOST_AUTH_REFRESH=1` and no token in their environment; the
  desktop app handles their login. `claude auth status` does not refresh the file
  either. Claude Code 2.1.307 refreshes with a JSON `POST` to
  `https://platform.claude.com/v1/oauth/token`: `grant_type: "refresh_token"`,
  `refresh_token`, `client_id: "9d1c250a-e61b-44d9-88ed-5944d1962f5e"` and `scope` (the
  stored scopes joined by spaces). The reply has `access_token`, optionally a new
  `refresh_token`, `expires_in` and `refresh_token_expires_in` (seconds) and `scope`.
  The file is one line of compact JSON. With the user's approval, notchling now
  refreshes an expired login this way and writes the new tokens back; the first live
  refresh worked and kept every other field. The local 5-hour estimate had been 17
  minutes off the account's reset time (2:03 PM against 2:20 PM), because the logs do
  not see usage from claude.ai.
- Account switch (2026-10-27, evening): switching accounts in the desktop app left
  `.credentials.json` as it was, so the notch kept the old account's limits. The app
  (Microsoft Store package) keeps its data in
  `%LOCALAPPDATA%\Claude-Data\claude_pzs8sxrjxfjjc`; it moved there around 2026-10-20.
  `config.json` names the signed-in account in `lastKnownAccountUuid` and holds the
  tokens in `oauth:tokenCacheV2`: base64 of `v10`, a 12-byte nonce, AES-256-GCM
  ciphertext and a 16-byte tag (Chromium `os_crypt`). The key is
  `os_crypt.encrypted_key` in `Local State`: base64 of `DPAPI` and a DPAPI blob for the
  current user. The opened cache is a JSON object keyed
  `acct:<account>|<client>:<org>:https://api.anthropic.com:<scopes>`, each value with
  `token`, `refreshToken` and `expiresAt` (ms). After the switch it held only the new
  account: two Claude Code client logins and one `user:profile`-only login, and all
  three read the usage endpoint. With the user's approval, notchling reads this login
  first and never refreshes or writes it. Claude Code also copies the account into
  `~/.claude.json` (`oauthAccount`) when the desktop app starts a session.
- Asked too often (2026-12-22): the endpoint allows a login only a few requests, shared
  with Claude Code's own `/usage`, then answers 429 with a `Retry-After` of 15 minutes to
  over an hour
  ([claude-code#30930](https://github.com/anthropics/claude-code/issues/30930),
  [dms-claudecode#50](https://github.com/titeya/dms-claudecode/pull/50)). Claude Code
  waits that long, at most an hour, and shows its last numbers meanwhile
  ([bb#6669](https://github.com/get-bb/bb/issues/6669)). These are other projects'
  reports. notchling asked every minute while tokens were spent and dropped its numbers on
  the first failure, which fits a panel that showed the estimate while claude.ai knew the
  share, but the answer it got then was not recorded.

## Status pages (checked at step 6.1, 2026-10-27)

- Claude: `https://status.claude.com/api/v2/status.json` (Statuspage;
  `status.anthropic.com` redirects there). `status.indicator` is `none`, `minor`,
  `major` or `critical`.
- OpenAI: `https://status.openai.com/api/v2/status.json`, the same format.
- Google has no Gemini status JSON (`aistudio.google.com/status` is a web app). The
  Cloud feed `https://status.cloud.google.com/incidents.json` lists incidents with
  `end` (null while ongoing), `severity`, `status_impact` and `affected_products`. The
  Gemini CLI depends on "Gemini Code Assist" and "Vertex Gemini API". The feed is
  224 KB, 36 KB gzipped, and its `Last-Modified` changes every minute, so conditional
  requests save nothing.

## Plan changes

- 2.3: the hook output format is confirmed as above.
- 2.5: ignore `Notification` events whose type is `permission_prompt`.
- 4.2: dropped at Phase 4.
- 5.1: add the `zstd` dependency; Codex gives an exact %, not an estimate.
- Plans: Claude Pro, ChatGPT Go. SPEC.md updated at Phase 5.
