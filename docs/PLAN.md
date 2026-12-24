# notchling build plan

Implementation plan for [SPEC.md](SPEC.md). Each numbered step ends in one commit.

Status: `[x]` done, `[ ]` not done. Updated at the end of every step.

## Rules for every step

- Load the `/beautiful-rust:rust-best-practices` skill before writing or changing any
  Rust code, and follow it. Its final checklist must pass before each commit.
- `cargo fmt`, `cargo clippy --all-targets -- -D warnings` and `cargo test` pass before
  each commit.
- One commit per step, Conventional Commits messages.
- Author is the repository owner only. No `Co-Authored-By` trailers, no "Generated
  with" lines.
- Local git only. No remote.

## Phase 0: Setup (done)

- [x] **0.1** Install Rust (rustup, `stable-x86_64-pc-windows-msvc`). No commit.
- [x] **0.2** Git identity: global config (John Ansley Rocel). No commit.
- [x] **0.3** `cargo new`, own git repo, `.gitignore`, `docs/SPEC.md`, `docs/PLAN.md`.
  Commit `chore: scaffold notchling project`.

## Phase 0.5: Early checks (done, see [FINDINGS.md](FINDINGS.md))

Run before any UI work. If a check fails, update Phases 2-5 before writing their code.

- [x] **V1** Hooks in the desktop app's Code tab. Back up `~/.claude/settings.json`, add a
  temporary hook that appends each event to a log file, trigger a permission prompt, a
  finished task and a "needs input" notification, save the payload formats as synthetic
  test fixtures, then remove the temporary hook.
- [x] **V2** Codex: run one Codex prompt and check the session file for `rate_limits` fields.
  At planning time `~/.codex/sessions` existed but held no session files.
- [x] **V3** Gemini: map where `~/.gemini/tmp` stores sessions and token counts.
- [x] **V4** Claude account usage: one request to the endpoint behind Claude Code's
  `/usage` screen, using the token in `~/.claude/.credentials.json`. Read the token
  only; never print, log or refresh it (a refresh could sign Claude Code out).

Record results in `docs/FINDINGS.md`. Commit
`docs: record hook payloads and data source findings`.

## Phase 1: Notch window and system stats (done)

- [x] **1.1** Slint, `build.rs`, lints table in `Cargo.toml`, release profile (LTO, strip).
  Commit `chore: add slint and build setup`.
- [x] **1.2** Moved to Phase 2 (step 2.0): no Phase 1 feature has a setting yet. The
  first setting is the hook timeout.
- [x] **1.3** `ui/notch.slint`: black notch hanging from the top edge, idle and hover
  states, ~200 ms ease-out morph, color tokens. Request and alert states are built in
  2.4 and 2.5 with their data. No embedded font: Segoe UI digits are already tabular.
  Commit `feat: notch pill ui with morph states`.
- [x] **1.4** `window.rs`: no frame, transparent, topmost, hidden from taskbar and Alt+Tab,
  never steals focus, top-center placement, DPI-correct.
  Commit `feat: notch window placement and styles`.
- [x] **1.5** Window region follows the shape (Slint `changed` handlers, no polling); hover
  comes from Slint; clicks outside the shape pass through to the windows below.
  Commit `feat: hover detection and click-through`.
- [x] **1.6** `system.rs`: CPU and RAM via `sysinfo`, every second.
  Commit `feat: cpu and ram stats`.
- [x] **1.7** `gpu.rs`: GPU % and VRAM via PDH, Task Manager aggregation rule, unit test.
  Commit `feat: gpu usage via pdh`.
- [x] **1.8** Wire stats into the UI: CPU and GPU when idle, RAM and VRAM on hover.
  Right-click menu with Quit, software renderer.
  Commit `feat: right-click quit menu and software renderer`.

Phase check: release build uses about 40 MB RAM or less and under 1% CPU when idle.
Result: 27 MB working set, 10.5 MB private, 0.12% CPU, 9.2 MB exe, with Slint's
software renderer. The OpenGL renderer used 95 MB and 0.94% CPU for the same look.

## Phase 2: Claude Code hooks (built; live test pending)

- [x] **2.0** `config.rs`: TOML at `%APPDATA%\notchling\config.toml`, defaults when
  missing; first field is the hook timeout. Commit `feat: config file`.
- [x] **2.1** `protocol.rs`: pipe messages (permission request, stop, notification, prompt
  submitted) as JSON lines, round-trip tests. Capture a real `Stop` payload first. Commit `feat: hook pipe protocol`.
- [x] **2.2** `pipe.rs`: named pipe restricted to the current Windows user, rejects remote
  clients, first-instance only. Integration test.
  Commit `feat: secure named pipe server and client`.
- [x] **2.3** `--hook` mode: read the event from stdin, send it to the notch, wait for a
  click up to a configurable timeout (default 120 s), print the exact JSON format from
  V1. If the notch is not running or time runs out, exit with no decision so the normal
  dialog appears. Commit `feat: hook mode`.
- [x] **2.4** Request card: queue across sessions, full command with scrolling, Allow and
  Deny. Commit `feat: permission request card`.
- [x] **2.5** Done and needs-input pulses; click focuses the source window, found by walking
  the hook's parent processes. Commit `feat: task alerts with click-to-focus`.
- [x] **2.6** `awake.rs`: keep the PC awake from prompt submitted until stop or "needs input",
  2-hour safety release (tool calls without permission prompts send no events, so long
  autonomous runs are silent). Commit `feat: keep pc awake while claude works`.
- [x] **2.7** `--install-hooks` / `--uninstall-hooks`: back up `settings.json`, merge or
  remove only our entries, idempotent, tests on the merge.
  Commit `feat: install and uninstall hooks`.

Manual tests: notch closed, timeout, deny, two sessions at once. Every failure case
must show the normal dialog.
Done with the release exe and synthetic payloads: allow, deny, open in app, queue of
two, hook killed mid-wait, 120 s timeout, alerts, click-to-focus, installer on a copy
of settings.json. Still to do: install for real and try it in live Claude Code
sessions (needs the user, since it changes the global settings).

## Phase 3: Claude usage, local source

- [x] **3.1** `usage/mod.rs`: shared `Usage` struct, `Provider` enum, background poller. A
  broken source returns an error and never crashes the app.
  Commit `feat: usage model and poller`.
- [x] **3.2** `claude_local.rs`: incremental reads (per-file offsets), message dedupe,
  tokens per model, 5-hour window, burn rate. Synthetic fixtures only, never real logs.
  Commit `feat: claude code log parser`.
- [x] **3.3** UI: reset countdown, tokens, burn rate, "estimated" badge.
  Commit `feat: show claude local usage`.

## Phase 4: Claude usage, account source

- [x] **4.1** Read the OAuth token, parse 5-hour and weekly % and reset times. Token never
  appears in logs or `Debug` output. Commit `feat: claude account usage`.
- [x] **4.2** Dropped: the account source works with Claude Code's own login (V4), so
  no pasted claude.ai session token and no Credential Manager. When that login is
  expired the local estimate covers it. No commit of its own.
- [x] **4.3** Merge sources: account % first, local for details, estimated badge on
  fallback, with a test. Commit `feat: merge claude usage sources`.

## Phase 5: ChatGPT, Gemini, provider selector

- [x] **5.1** Codex parser, per V2. Commit `feat: codex usage source`.
- [x] **5.2** Gemini parser: requests per day against a configured daily limit, always
  estimated. The day runs midnight to midnight Pacific time, when Google's daily quotas
  reset; the limit is `gemini_daily_requests` in the config (default 1000). Commit `feat: gemini usage source`.
- [x] **5.3** Provider selector in the right-click menu and config, accent color per
  provider. Commit `feat: provider selector`.

## Phase 6: Extras

- [x] **6.0** Panic hook, added after an unexplained exit in a Phase 5 screen test: every
  panic goes to `%LOCALAPPDATA%\notchling\crash.log`, and a panic that stops the notch
  also shows a message box. Hook mode writes the note only, so it never blocks Claude
  Code. Commit `feat: show and record panics`.
- [x] **6.1** Status dot from each provider's public status JSON every 5 minutes; verify
  URLs at this step. Only the shown provider is checked, and right away on a switch.
  The hover row shows an amber "Degraded" or red "Outage" dot; a healthy status shows
  nothing. URLs are in FINDINGS. Commit `feat: provider status dot`.
- [x] **6.2** Alerts at 80% and 95%, once per usage window.
  Any provider with a known share alerts, shown or not; amber below the last threshold,
  red at it. Thresholds are `usage_alerts` in the config. Only the main window (5-hour,
  30-day or daily) alerts, not the weekly one. Commit `feat: usage threshold alerts`.
- [x] **6.3** Hide during fullscreen apps via `SHQueryUserNotificationState`.
  Checked every second; busy, D3D fullscreen and presentation mode hide the window
  natively, since hiding Slint's last window would end its event loop.
  Commit `feat: hide during fullscreen`.
- [x] **6.4** Settings window: monitor picker, thresholds, hook timeout, account source
  toggle. Opened from the right-click menu; also edits the Gemini daily limit. Saving
  moves the notch and resets the alerts at once; the usage sources read their settings
  from the config on every poll. A longer hook timeout needs `--install-hooks` again.
  Commit `feat: settings window`.
- [x] **6.5** Windows toast only while the notch is hidden.
  Done, needs-input and usage alerts become toasts while a fullscreen app hides the
  notch. Toasts need an app identity, so the first one registers
  `HKCU\Software\Classes\AppUserModelId\notchling` (remove it on uninstall). Windows'
  own "do not disturb during games" may send them straight to the notification centre.
  Commit `feat: toast fallback when hidden`.

## Phase 7: Release

- [x] **7.1** README (install, hooks, uninstall), release build, size and RAM check, local
  tag `v0.1.0`. Commit `docs: readme and v0.1.0`.
  Result: 12.97 MB exe; 35.1 MB working set and 13.6 MB private when idle, 0.18% CPU
  over 30 s. Startup peaks at 97.9 MB while the first scan reads the last day of Claude
  Code logs whole. The live hook test from Phase 2 is still open.
- [x] **7.2** Read Claude Code logs line by line instead of whole files. Startup peak
  97.9 MB to 35.2 MB working set; idle unchanged at about 35 MB, and the first scan
  went from 174 ms to 96 ms. Commit `fix: read claude logs line by line`.
- [x] **7.3** Feedback round after v0.1.0: Claude shows a % instead of tokens (the
  account source refreshes Claude Code's expired login, see FINDINGS); reset times as
  clock times, the weekly reset too; rings for each limit; hover opens and closes
  after a short delay and the window region changes once per morph, not every frame;
  drag the notch along the top edge, remembered as `position`.
  Commit `feat: rings, reset times, drag and login refresh`.
- [x] **7.4** Fixes from live use: a request answered in Claude Code's own dialog no
  longer stays on the notch (background `PostToolUse`, `PostToolUseFailure` and
  `PermissionDenied` hooks settle it, and `Stop` clears the session); a Windows caption
  no longer appears over the notch after the right-click menu. Needs
  `--install-hooks` again. Commit `fix: settle requests answered in claude code`.
- [x] **7.5** The title bar still showed after the right-click menu: Windows paints it
  on activation whatever the styles say. The notch now skips that painting in its own
  window procedure, and the menu belongs to a hidden helper window. Checked on the live
  notch with the menu open and after it closed.
  Commit `fix: stop windows painting a title bar over the notch`.
- [x] **7.6** Drag the notch anywhere, onto any display. Dropped within 32 px of the
  top or bottom edge it sticks there with its flat side against the edge; elsewhere it
  floats as a fully rounded pill. In the lower half it grows upward. Saved as
  `monitor`, `position` and `position_y`. Commit `feat: drag the notch anywhere`.
- [x] **7.7** No floating: let go, the notch sticks to the edge nearest the cursor,
  top, bottom, left or right, flat side against it, and grows away from it. While
  dragged it is a round pill. Saved as `edge` and `position`; an old `position_y` is
  read once to pick top or bottom. Commit `feat: stick the notch to the nearest edge`.
- [x] **7.8** Let go, the notch glides onto the edge (260 ms, easing out) from where it
  was dropped, morphing its shape and corners on the way. On the left or right edge it
  stands upright: CPU, GPU and the usage ring stacked in the idle pill, and a tall hover
  panel. Requests and alerts stay wide. Commit `feat: glide onto the edge, upright on
  the sides`.
- [x] **7.9** Follow the account the Claude desktop app is signed in to. Switching
  accounts there left `.credentials.json` alone, so the notch kept showing the old
  account. The account source now reads the desktop app's own login first (read only,
  never refreshed) and falls back to Claude Code's; a switch is noticed on the next
  30 s poll instead of after 5 minutes. Checked live after a switch: 9% on the new
  account. Commit `fix: follow the claude desktop app's account`.

## Phase 8: Audit fixes and features (see [AUDIT.md](AUDIT.md))

- [x] **8.1** Harden the permission card: an arming delay on Allow and Deny, the
  overflow fade with "+N lines", accessible roles and labels, and a global shortcut.
  Allow and Deny wait 500 ms, filling up meanwhile. Ctrl+Alt+Y and Ctrl+Alt+N are
  opt-in (`request_shortcuts`), claimed only while a card shows and ignored while the
  notch hides. Checked offscreen with the software renderer: the sweep, the armed
  buttons and "+7 lines" on a 14-line command. Commit `feat: harden the permission
  card`.
- [x] **8.2** Click the pill to toggle the hover panel, and a longer hover delay.
  A click opens the panel and keeps it open; the next click closes it until the
  pointer leaves. Hover opens after 300 ms instead of 120 ms. A drag now starts past
  Windows' drag threshold, so a click with a shaky hand stays a click. Commit
  `feat: click the notch to open its panel`.
- [x] **8.3** Follow Windows "Show animations". Read through
  `SPI_GETCLIENTAREAANIMATION` every 2 s. Off, the morphs, corner easing, bar growth,
  alert pulse and glide stop; the fades stay. Checked offscreen: 400 ms into a hover
  the panel is mid-morph with animations and full size without. Commit
  `feat: follow windows' show animations setting`.
- [x] **8.4** Tuck mode on the side edges; check and fix the upright panel width.
  Opt-in `tuck`: on a side edge the idle notch is a 6 x 96 px sliver with a mark in
  the ring's colour, and unfolds while pointed at. The upright panel is 230 px wide
  instead of 210; offscreen, "Claude · Degraded" and the ESTIMATED badge now fit with
  room to spare. Commit `feat: tuck the notch into side edges`.
- [x] **8.5** Polish: colours into `Theme`, "2 more", the Consolas fallback, label sizes.
  Every colour and type size is a `Theme` token; nothing is below 10 px (labels 10 to
  11 px, the badge 9 to 10 px). Commands use Cascadia Mono where it is installed, else
  Consolas. Windows' text size (`HKCU\SOFTWARE\Microsoft\Accessibility`,
  `TextScaleFactor`) scales the text and the shapes holding it, and the window is
  placed again when its size changes. A short command now starts at the top of its
  box instead of the middle. Checked offscreen at 100% and 150%. Commit
  `feat: theme tokens and windows text size`.
- [x] **8.6** Live Claude activity in the idle pill. From the keep-awake tracker:
  while sessions work, the pill grows by a dot and the longest session's time ("12m",
  "2 · 1h 05m"); upright, the count stacks under the time as "×2". Ticks every 15 s.
  Commit `feat: show claude's working time on the notch`.
- [x] **8.7** Dropped: a limit forecast in the hover panel. Claude already shows one.
- [x] **8.8** "Start at sign-in" toggle in Settings. Done in 11.17.
- [x] **8.9** Investigate "Always allow" through the hook API: supported, see 10.1 and
  FINDINGS. Building it is 10.3.
- [x] **8.10** Double-click to reset placement: the panel closes and the notch glides to the
  middle of the top edge, on the display it is on. A single click does not wait for a
  second one, since pointing at the notch opens the panel anyway. The providers half
  shipped as 10.18. Commit `feat: double-click the notch to reset its place`.
- [x] **8.11** Redesign the notch, austere: a tinted near-black body that flows out of
  its edge in concave shoulders (14 px, folding away while dragged, included in the
  window region); the provider's logo inside the ring of its limit as the mark; usage
  leads the panel, system readings sit under a hairline. No pulsing or decorative
  dots, no capitals badge ("estimated" instead) and no middle-dot strings, so tokens
  and burn rate, alert texts and the card header are separate pieces. Logos are the
  publishers' paths: Simple Icons 16.36.0 (Claude, Gemini) and LobeHub Icons 1.101.0
  (OpenAI). Checked offscreen in every state and edge. Commit
  `feat: redesign the notch with provider logos`.
- [x] **8.12** The hover panel follows each provider's own limits. `Usage` carries a
  list of named limits, grouped by model where the provider groups them: Claude every
  limit its endpoint reports ("Current session", "Weekly (all models)", per-model
  weekly ones); Codex each window named by its length (5-hour, weekly, monthly);
  Gemini the Antigravity CLI's `/usage` (each model group's 5-hour and weekly limits,
  every 5 minutes), with the Gemini CLI estimate as the fallback. Each limit is a bar,
  green below 80% used, amber to 95%, red above, with its share used and left and its
  reset; the idle ring uses the same colours. The panel sizes to its content, wide
  lines pair limits up. Hover opens the panel at once; a click pins it. Checked
  offscreen for all three providers on the top and left edges. Commit
  `feat: per-provider limits in the hover panel`.
- [x] **8.13** The request card shows what Claude says a call does, the tool input's
  `description` that Claude Code puts above the command ("Read hook fixtures and
  install config"), on its own line under the title. Commit
  `feat: show claude's description on the request card`.
- [x] **8.14** Answer Claude's multiple-choice questions on the notch. A `PreToolUse`
  hook, matched to `AskUserQuestion` only, sends the questions; the card shows one at
  a time ("1 of 2") with its options as buttons, ticks for a multiple-choice one and
  Done. The answers go back as `permissionDecision: "allow"` with `updatedInput`
  echoing the questions plus `answers` (labels joined with ", "), as the hooks docs
  describe. "Open in app", a timeout or no notch leave the question to Claude Code;
  free-text "Other" answers stay there too. Options share the 500 ms arming delay.
  Needs `--install-hooks` again. Commit `feat: answer claude's questions on the notch`.
- [x] **8.15** Reply to Claude from the notch. The Stop hook forwards
  `last_assistant_message` and waits; the card shows Claude's last message, scrolling
  when long, with a reply box. Enter or Send returns the reply as
  `hookSpecificOutput.additionalContext`, which keeps the conversation going without a
  hook error; Claude Code's 8-continuation cap still applies. A card nobody touches
  closes after 8 s and Claude stops as before; Dismiss does the same, and "Open in app"
  also brings that Claude window to the front. A prompt typed in Claude Code closes the
  card. Behind a fullscreen app, Claude stops at once and a toast says so. Clicking the
  box activates the notch window, which otherwise never takes the keyboard.
  Permission requests and questions from other sessions go ahead of waiting reply
  cards. Stop now has the permission wait as its timeout, so this needs
  `--install-hooks` again. Commit `feat: reply to claude from the notch`.
- [x] **8.16** A reply that starts with a slash command runs that skill. Claude Code
  expands slash commands only in prompts typed in the app, so the hook turns
  `/name arguments` into an instruction to invoke skill `name` with the Skill tool,
  then follow it with the arguments, or say no skill has that name. Commit
  `feat: run skills from notch replies`.
- [x] **8.17** CPU and GPU are optional: `show_cpu` (CPU, and RAM in the panel) and
  `show_gpu` (GPU and VRAM), both on by default, as checkboxes in Settings. The idle
  pill sizes itself to what it shows instead of fixed widths, so turning readings off
  shrinks it; the panel drops the hairline when neither shows, and upright it pairs
  CPU with RAM and GPU with VRAM. GPU counters are not read while the GPU is hidden.
  Commit `feat: optional cpu and gpu readings`.
- [x] **8.18** Choose which AI providers to track: `providers`, all three by default, as
  one checkbox each in Settings. An untracked provider is never read, so Antigravity
  stops running while Gemini is off, and it leaves the right-click menu. Unchecking the
  shown provider moves the notch to the next tracked one; with none tracked, the ring
  and limits leave the notch and no status page is checked. Commit
  `feat: choose which ai providers to track`.
- [x] **8.19** Drop the "Exact Claude usage" toggle: tracking Claude is enough, so the
  account endpoint is always asked while Claude is tracked. An old `claude_account` key
  still loads and is dropped on the next save. Commit
  `refactor: drop the exact claude usage toggle`.
- [x] **8.20** Rename to Notchling: crate and exe, pipe, window titles, menu, toast id,
  `%APPDATA%` and `%LOCALAPPDATA%` folders. The old `%APPDATA%\ai-notch\config.toml` is
  copied over the first time, and `--install-hooks` replaces hooks that still name
  `ai-notch.exe`. Commit `refactor: rename to notchling`.

## Phase 9: Ship it on GitHub

Local setup after the rename:

- [x] **9.1** Build `target\release\notchling.exe`, run `--install-hooks` (the Claude Code
  hooks still name the old `ai-notch.exe`), start it, then delete `%APPDATA%\ai-notch`,
  `%LOCALAPPDATA%\ai-notch` and the old `ai-notch.exe`. No commit.

The exe:

- [x] **9.2** Icon and file details: a `notchling.ico` (256×256), embedded with
  `winresource` in `build.rs` along with product name, version and copyright. Commit
  `feat: app icon and file details`.
- [x] **9.3** Link the C runtime statically (`.cargo/config.toml`,
  `target-feature=+crt-static`), so the exe starts on a fresh Windows without the Visual
  C++ runtime. Commit `build: static c runtime`.
- [ ] **9.4** README: say that Windows SmartScreen warns about the unsigned exe and how to
  run it anyway. Commit `docs: smartscreen note`.
- [x] **9.8** Offer the hooks on start: when `settings.json` lacks a hook for any event,
  or the hooks name another exe, a Yes/No box asks to add them. Yes runs the same
  install as `--install-hooks`; No sets `offer_hooks = false` so it never asks again.
  Commit `feat: offer the claude code hooks on start`.

Releases:

- [x] **9.5** CI workflow: `cargo fmt --check`, `clippy -D warnings` and `test` on
  `windows-latest` for every push and pull request. The release workflow runs the
  same checks before it builds. Commit `ci: check every push`.
- [x] **9.6** Release workflow: a `v*` tag builds `notchling.exe` and attaches it to a
  GitHub Release as a versioned ZIP with its SHA-256 checksum. Commit
  `ci: publish versioned Windows releases`.
- [ ] **9.7** First release: bump the version, tag `v0.1.0`, push the tag, write the
  release notes. Commit `chore: release 0.1.0`.

The GitHub page:

- [ ] **9.8** Repo About box: description and topics (`windows`, `rust`, `slint`,
  `claude-code`, `dynamic-island`, `system-monitor`). Done on GitHub, no commit.
- [ ] **9.9** README top: one-line pitch, badges (license, release, CI), download link,
  and a demo GIF recorded with ScreenToGif in `docs/`. Commit `docs: readme showcase`.
- [ ] **9.10** Pin the repo on the GitHub profile. No commit.

Getting it seen (never buy or swap stars):

- [ ] **9.11** Post with the GIF: r/ClaudeAI, r/rust, r/Windows11, a Show HN, and Slint's
  showcase. Read each community's self-promotion rules first.
- [ ] **9.12** Pull requests to awesome lists (Claude Code, Slint).
- [ ] **9.13** Label a few "good first issue"s and answer issues quickly.

Later:

- [ ] **9.14** Code signing (Azure Trusted Signing or a certificate) to end the
  SmartScreen warning.
- [ ] **9.15** Installer (Inno Setup) with a Start menu entry and uninstaller, then a
  `winget` listing.

## Phase 10: Agent requests and motion, after Crest's demo

Answering requests:

- [x] **10.1** What the `PermissionRequest` hook can return: `allow` may carry
  `updatedPermissions`, the same entries as the `permission_suggestions` it received,
  with a `destination` of `session`, `localSettings`, `projectSettings` or
  `userSettings`. From the hooks docs (see FINDINGS); a live check is part of 10.3.
- [x] **10.2** Dropped, folded into 10.3. The notch must not keep its own list of
  requests to allow without a card: SPEC says never auto-approve. A session rule is
  Claude Code's to hold, through `updatedPermissions` with `destination: "session"`.
- [x] **10.3** "Always allow" beside Allow, shown only when the request carries
  `permission_suggestions`: it echoes the first `addRules` suggestion back as
  `updatedPermissions`, and the button names where the rule goes ("Allow for this
  session", "Always allow in this project"). Claude Code keeps and applies the rule;
  the notch never answers a request by itself. Same arming delay as Allow; an optional
  shortcut. Check live that the rule lands and the next matching call asks nothing.
  Built as a green line under the command that names the rule and where it is kept
  ("Always allow Bash(cargo build:*) in this project"). The hook words it and echoes
  the suggestion; a suggestion of a shape it does not know offers nothing. No shortcut
  yet. Checked with tests and offscreen; the live check is still open. Commit
  `feat: always allow from the request card`.
- [x] **10.4** Show the outcome: after a click or shortcut on the card, the notch shows
  "Allowed" or "Denied" for 1.5 s over the command, or the tool's name, beside the
  agent's ring with a green tick or a red cross. It is an alert without a button, so it
  sits on all four edges as alerts do. A card or an alert that was waiting goes first. A
  timeout or an answer in the terminal says nothing: that user is not on the notch.
  Picked from four designs. Commit `feat: say allowed or denied after an answer`.
- [x] **10.5** Live command in the pill: "Running npm test" takes the verb's place beside the
  timer while a shell command runs, on the top and bottom edges. Picked from four designs.
  Other tools keep the verb, and the panel still names them all. The hook sends the line
  from the first real command on (`Shell::gist`), past comments, `cd` and variables, which
  may hold a secret. It comes and goes 0.4 s late, so quick commands do not flicker, and
  the time glides with the pill. Commit `feat: show the running command in the notch`.
- [x] **10.6** Coloured command in the code box: commands orange, flags blue, quoted text
  green, picked from four palettes. `shell.rs` knows Bash and PowerShell quoting,
  here-documents and here-strings, and leaves keywords, variables and comments alone.
  Slint's `StyledText` draws it, pixel for pixel as the plain text did. The text goes in
  with every sign escaped, so a command cannot pass markup, and stays plain if it would
  not read the same. A contrast theme keeps one colour. Gemini's shell gets the prompt
  sign too. Commit `feat: colour the command on a permission card`.
- [x] **10.7** Diff preview for Edit and Write requests: the file and the changed lines,
  added and removed, in the code box. Done in 13.20.
- [x] **10.8** Dropped: a second rule engine beside Claude Code's `permissions.allow`
  and `permissions.deny` would match differently and approve without a card, against
  SPEC. Rules live in Claude Code's settings; 10.3 writes them there.
- [x] **10.9** Deferred while the focus is Claude: approval hooks for Codex CLI. Done in
  21.3; Gemini CLI's in 11.9.
- [x] **10.24** Type sizes from the Phase 10 audit: nothing below 12 px (labels,
  hints and the command 12, values 13, titles and questions 14), up from a 10 px floor.
  The permission card is a few pixels taller to hold it. Checked offscreen in every
  state, both edges, light mode and 150% text.
- [x] **10.25** Cards that lead with their content, after CodeIsland: Deny in red
  outline and Allow in green; a `$` prompt before a shell command; question options
  as numbered, filled rows with the question in weight. Buttons fade in while arming
  instead of the sweep, which drew a square block and hid the shortcut hint. Checked
  offscreen: permission, both question kinds, reply.
- [x] **10.21** "Add Claude Code hooks" in the right-click menu, above Settings, when they
  are missing or name another exe, so a No on the start-up question is not final without
  the command line; that question now says so. Picked from two places. Commit
  `feat: add claude code hooks from the right-click menu`.
- [x] **10.22** A global shortcut to open and pin the panel, opt-in like the request
  shortcuts: the notch never takes the keyboard, so today the panel is mouse-only.
  Done in 11.4.
- [x] **10.23** No card sound and no alert or toast for a session whose window is already
  in front. Permission and question hooks now list the PC's processes too, about 7 ms
  each, to find that window; a click on the notch does not count as leaving it. The
  Windows shell starts most apps, so an open folder is no longer taken for a session's
  window, nor brought up by "Open in app". The cards themselves still show. Subagent
  stops have no hook, so they never alert. Checked against this PC's own windows.
  Commit `feat: stay quiet while a session's window is in front`.

Motion (each follows Windows "Show animations", and the agent motion has its own
`agent_motion` setting, on by default, as a checkbox in Settings):

- [x] **10.10** Working glow: while an agent works, a soft light circles the notch's
  outline and breathes, brightening and fading over about 2 s, in the provider's
  colour. Stops when the agent stops; a still outline when motion is off. Checked
  offscreen with motion on and off. Commit `feat: working glow around the notch`.
  Changed after the Phase 10 audit: the circling light is gone. A 1 px outline
  breathes on the idle pill only, open on the side against the screen edge; an open
  panel or a card shows no colour around it.
- [x] **10.11** Moving logo: while working, the agent's logo slides along the pill to the
  right and back, or nudges right on each new tool call; it settles when the agent
  stops. Commit `feat: slide the working agent logo along the pill`.
  Changed after live use (five commits, `b760890` to `2e14189`): the logo stays in
  place and its twelve rays drift a few degrees instead, since a mark that travels
  reads as progress it does not measure. With motion off it is the publisher's mark,
  still. Open: the drift moves a ray's tip under half a pixel at 14 px, and the drawn
  rays are not Claude's own path, so the working mark and the ring's mark differ.
- [x] **10.12** Request pulse: when Claude asks for something (a permission, a
  question, a reply), the pill gives two or three quick pulses, brighter outline and a
  slight swell, in under half a second, then grows into the card. Follows
  `agent_motion` and "Show animations"; with motion off the card just appears. Commit
  `feat: pulse the pill before opening a request card`.
- [x] **10.13** Card transitions: the pill grows into the request card and shrinks back
  into the outcome pill (10.4) with one spring-like motion instead of a cut. Commit
  `feat: spring transitions for the request card`.
  It shrinks into the outcome since 10.4.

Suggested UI polish:

- [x] **10.14** The usage ring fills smoothly to a new value instead of jumping. Commit
  `feat: ease the usage ring to each new reading`.
- [x] **10.15** A pulse on the ring when a usage alert fires, amber or red as the alert.
  Commit `feat: pulse the usage ring on a usage alert`.
- [x] **10.16** Several pending requests: small dots under the card, one per request,
  instead of only "2 more". Commit `feat: queue dots under the request card`.
- [x] **10.17** Keyboard hints on the buttons when shortcuts are on (Ctrl+Alt+Y,
  Ctrl+Alt+N). Commit `feat: show keyboard shortcuts on the request buttons`.
- [x] **10.18** Hover shows each provider's ring side by side in the panel, so all
  tracked limits are visible at once (overlaps 8.10). Commit
  `feat: show all tracked providers' rings in the panel`.
- [x] **10.19** Optional sound when a request arrives, off by default. Commit
  `feat: optional sound when a request arrives`.
- [x] **10.20** Light theme for the panel and Settings, following Windows' app mode.
  Commit `feat: follow windows light mode in the panel and settings`.

## Phase 11: Fixes from live use

- [x] **11.1** The working outline, missed requests and stale usage. The outline is one
  1.5 px line along the whole silhouette, shoulders included, in Claude's colour, and
  any tool call lights it, not only a typed prompt. A permission request that arrives
  while the notch hides behind a fullscreen app raises a toast. A reply card's 8 s
  countdown starts over for each card and holds for one that arrives under the pointer.
  Claude's account limits are asked every minute while tokens are being spent. Limit
  bars are 6 px and system bars 3 px, "always allow" is a 24 px target, and the reply
  box shows its focus. Checked with tests and offscreen on all four edges; the live
  check is still open. Commit `fix: working outline, missed requests and stale usage`.
- [x] **11.2** Settings hierarchy: group display, usage tracking, and Claude Code
  request controls, with clearer field labels and helper text. Commit
  `style: refine settings hierarchy`.
- [x] **11.3** Give hover intent time to settle before expanding the panel (250 ms).
  Commit `fix: delay hover panel expansion`.
- [x] **11.4** Add opt-in Ctrl+Alt+P to open and pin the detail panel. Commit
  `feat: add a shortcut to pin the panel`.
- [x] **11.5** Show the age of the last successful usage read and mark it stale after
  two polling intervals. Commit `feat: show usage data freshness`.
- [x] **11.6** Settings and credential hardening: hooks count as notchling's only when
  their quoted exe is `notchling.exe` or `ai-notch.exe`; config and settings files are
  replaced atomically; backups never overwrite each other; a login expiry near
  `i64::MIN` cannot overflow. Commits `fix: match owned hook executable exactly`,
  `fix: atomically replace user settings`, `fix: keep settings backups collision-safe`,
  `fix: saturate credential expiry arithmetic`.
- [x] **11.7** Taskbar button while notchling runs; launching it again opens and pins
  the detail panel in the running instance. Commit `feat: add taskbar quick access`.
- [x] **11.8** Connection health in Settings: each provider's usage source, its last
  check, and the status page result. Commit `feat: show provider connection health`.
- [x] **11.9** Gemini CLI hooks: `BeforeTool` approvals, `AfterTool` settles and
  `AfterAgent` replies, installed with `--install-gemini-hooks`. A tool request the
  notch cannot answer is denied. Commit `feat: add Gemini CLI hook approvals`.
- [x] **11.10** Opt-in local usage history: rounded usage snapshots, at most one per
  provider every 5 minutes, kept for 7 days. Commit `feat: add opt-in local usage history`.
- [x] **11.11** Native-feeling motion. Every morph rides an interruptible spring
  (`spring(0.16)` growing, `spring(0)` settling), content slides 6 px out of the screen
  edge as it fades in, and the idle pill leans toward a resting pointer and gives under
  a press. While Claude works, its mark and time split off into a bubble beside the
  notch on a neck that pinches and snaps, and merge back when the notch opens, takes a
  card or tucks; the window region includes the bubble's room. The breathing outline is
  gone; a tucked sliver turns Claude's colour instead. Checked live on the left edge:
  merge into a reply card and split back out with the neck. Commit
  `feat: spring motion and a detached working bubble`.
- [x] **11.12** While Claude works, the whole idle notch detaches: its shoulders fold,
  its edge corners round and it floats 8 px off the edge as an island, with the bubble
  beside it. It docks again to open, take a card or tuck. Checked live on the left
  edge. Commit `feat: float the notch off its edge while Claude works`.
- [x] **11.13** Wide ears instead of detaching (style 4 of the ten proposed): the notch
  stays on its edge and, while Claude works, widens with Claude's turning mark leading
  (inside the ring when it shows Claude) and the working time trailing, each riding
  its end of the pill. Shoulders become long cubic flares, 26 px along the edge and
  14 px out. On a side edge the idle notch is a flat tab, not an upright column. The
  request pulse and its outline are gone; the mark bursts for the beat before a card.
  The bubble, its neck and the floating island are removed. Checked live on the left
  edge. Commit `feat: wide ears and soft shoulders for the notch`.
- [x] **11.14** The detach returns on top of the ears: while Claude works the idle
  notch folds its shoulders, rounds its edge corners and floats 8 px off the edge as a
  full capsule, staying adrift through a request's beat and docking as a card, alert
  or panel grows. The ears sit just outside the readings, so the widening pill
  uncovers them instead of sliding them over the readings. Checked live on the left
  edge. Commit `feat: float the notch with its ears while Claude works`.
- [x] **11.15** A working sheen: while Claude works, a soft band of Claude's colour
  sweeps across the idle notch every 2.6 s, under the readings. It is drawn as thin
  strips, each trimmed to the pill's outline where it stands, so it keeps to a capsule,
  a notch or a tab; off with motion. The provider's mark fills more of its ring (24 px
  ring, mark at 64%). Checked live on the left and top edges. Commit
  `feat: sweep a working sheen and enlarge the provider mark`.
- [x] **11.16** Settings fits the screen: it was about 1,300 px tall, taller than any
  work area, so Save and Cancel sat below it. The sections now scroll between a fixed
  header and the Save and Cancel row, and the window opens at 520 x 700, shrunk to the
  work area if needed and centred on the notch's display, clear of the notch. Checked
  live. Commit `fix: keep settings in reach and centred`.
- [x] **11.17** Start with Windows: a Settings checkbox adds the running exe to the
  current user's `Run` key, or removes it. The registry is the only record, so the box
  shows what Windows will do; a value left by a moved copy reads as off. Checked with a
  live round trip on the Run key. Commit `feat: start notchling with Windows`.
- [x] **11.18** Hooks from Settings: the Claude Code requests section says whether
  Claude Code's hooks run this notchling, with an Install or Reinstall button, and
  saving a new permission wait rewrites our hooks with it, so the
  `--install-hooks` step after a wait change is gone. Built on `hooks_point_here` and
  `install_hooks`; not yet seen on screen. Commit `feat: install and repair hooks from
  settings`.
- [x] **11.19** A session that has not started no longer reads as 0%. After a break
  Claude reports the session at 0% with no reset time until the next message opens a
  window, which looked like a lost connection. A limit with nothing used and no reset
  time now reads "Ready" on the pill and rings, and "Not started", "100% left" and
  "Starts with your next message" in the panel. Failed reads still show "-". Found by
  reading the live endpoint (session 92%, parsed correctly) and ruling out the two
  logins, which are one account. Commit `fix: say ready when a usage window has not
  started`.
- [x] **11.20** Start menu entry: Windows lets no app pin itself to the taskbar, and on
  Windows 11 26H2 an exe's own menu offers only Pin to Start. Settings adds a
  shortcut to the current user's Start menu, from which Start can pin it, and says
  how to pin from the running app's taskbar button. Checked by saving and removing a
  live shortcut. Commit `feat: add notchling to the start menu from settings`.
- [x] **12.1** Optional phone alerts: publish generic permission, question, completion,
  needs-input and usage-threshold alerts to an unguessable ntfy topic over HTTPS. The ntfy
  apps deliver standard notifications to iPhone and Android; request payloads and
  project names stay on the PC.
- [x] **12.2** Add an off-by-default Settings toggle to allow each Claude or Gemini tool
  permission once without review. Questions and replies still wait for the user; no
  persistent allow rules are created. While it is on, the hover panel says so in amber.
- [x] **12.3** Premium polish that does not feel like Windows. Settings drops
  std-widgets and draws its own controls in the logo's ink and paper: grouped rows on
  rounded cards, monochrome switches (amber for automatic approval), steppers with − and
  + that also take typing, a display picker, pill buttons, keycaps, a thin draggable
  scrollbar and the notchling mark in the header. Rows flip from a click, Space or
  Enter; focus rings and accessible roles are set; it follows Windows' app mode and
  "Show animations". Its title bar and border take the window's own colour through DWM
  (Windows 11; Windows 10 only takes dark mode). On the notch: the tool on a mono chip
  in the request header, tinted Deny and a rimmed Allow, command and reply boxes with a
  hairline edge, numbered discs and Claude-tinted picks on question options, and status
  and "Estimated" as chips. No gradient touches a round corner and no shape relies on
  even-odd holes, since the software renderer squares off the first and fills the
  second. Checked offscreen in dark, light and at 150% text (`snapshot settings`).
- [x] **12.4** Bundle Inter 4.1 (SIL OFL 1.1) for the notch and Settings, so the UI
  reads the same on every PC instead of falling back to Segoe UI. Inter's digits are
  proportional, so the idle readings sit in a `Reading` that keeps the width of "00%"
  and right-aligns its text: the pill no longer jitters as the numbers tick.
- [x] **12.5** Live status: the working notch says what Claude is doing, as Claude
  Code's own status line does, ahead of the time. A background `PreToolUse` entry for
  every tool (`--activity-hook`) sends `ToolStarted` with a few words: the to-do in
  progress, a command's description or the command, or the file, pattern or site a
  tool works on. A prompt or a settled tool sets "Thinking". Hooks installed before
  this count as out of date, so Settings and the start-up check offer to reinstall.
- [x] **12.6** Upright on the sides: on a left or right edge the idle notch stands along
  the edge as a tab, its readings stacked and the working time under them (the status
  words have no room there), instead of a flat pill poking into the screen. It no
  longer floats off a side edge while Claude works, and the side panel is 250 px, so
  "Weekly (all models)" fits beside its share. Checked live on the left and right
  edges, idle, working and open. Commit `fix: stand the notch upright on side edges`.
- [x] **12.7** An interrupted turn stops the working notch. Esc runs no hook, not even
  `Stop`, so the notch kept counting until the two-hour safety release. Hook messages
  now carry the session's `transcript_path`, and every second the notch reads the end
  of each working session's transcript: a last message of `[Request interrupted by
  user` logged after the turn began ends that turn. See FINDINGS.md. Commit
  `fix: end the working notch when a turn is interrupted`.
- [x] **12.8** A resting notch wears the notchling mark, not a provider: the usage ring
  and its share ride the idle notch only while an agent works or a request arrives.
  With nothing running it shows the mark (shared with Settings' header) before any
  system readings; the hover panel keeps the usage. An unknown share leaves the pill's
  reading out instead of a "-"; the panel's provider chips still say "-". Checked live
  on the left and top edges. Commit `fix: rest the notch on its own mark`.
- [x] **12.9** Drop phone alerts (12.1): notchling no longer pushes anything to ntfy's
  phone apps, so it has no mobile side. An old `ntfy_topic` key still loads and is
  dropped on the next save. Commit `refactor: drop phone alerts`.

## Phase 13: Fixes from the UI audit

- [x] **13.1** The usage history line in Settings read "latest 12s ago ago": the age
  already ends in "ago". Commit `fix: drop the doubled ago from the history line`.
- [x] **13.2** On a side edge the readings and the working time sit centred under
  their labels. They sat 3 to 6 px right of them, since a reading holds the width of
  "00%" with its text against the right edge, which only suits the flat pill. Commit
  `fix: centre the readings on a side edge`.
- [x] **13.3** The working status keeps the same 16 px from the last reading as the
  readings keep from each other. At 10 px, "1% Editing main.rs" read as one phrase.
  Commit `fix: set the working status apart from the readings`.
- [x] **13.4** The working pill never outgrows its 520 px window. With both readings,
  a long status, an hour of work and a second session it reached 554 px and lost both
  ends; now the status elides to what the rest of the pill leaves. Commit `fix: keep
  the working pill inside its window`.
- [x] **13.5** On a side edge the working time stacks, seconds under minutes and the
  session count under those, so the tab keeps close to its resting width. An hour with
  two sessions took it from 47 px to 108 px. Commit `fix: keep the side tab narrow
  while claude works`.
- [x] **13.6** The tucked sliver lost the spikes at its ends: its 14 px shoulders
  reached past its 6 px body. A shoulder now goes no deeper than half the body. Commit
  `fix: smooth the ends of the tucked sliver`.
- [x] **13.7** On a side edge the working glow runs down the tab. It swept across it,
  a band wider than the tab, so the whole tab only blinked. Commit `fix: run the
  working glow along a side tab`.
- [x] **13.8** The working animation steps 30 times a second instead of with every
  frame of the screen, which kept a sixth of a processor core busy for as long as
  Claude worked. Commit `perf: step the working animation 30 times a second`.
- [x] **13.9** The bars side by side in the panel are equally wide. A longer name or
  value took width from its neighbours, so equal shares drew bars of unequal length.
  Commit `fix: make the bars in the panel equally wide`.
- [x] **13.10** How old the numbers are moved into the panel's header, on one line
  with the tokens and the source, which saves the panel a row. Commit `feat: move the
  usage age into the panel header`.
- [x] **13.11** The panel's header carries two buttons: one keeps the panel open and
  shows whether it is kept, the other opens Settings. Both were hidden behind a click
  on the panel and a right-click. Commit `feat: put pin and settings buttons in the
  panel`.
- [x] **13.12** With every provider and reading off, the panel says so and where to
  turn them on. It opened empty. Commit `fix: say why the panel is empty`.
- [x] **13.13** While Claude works the panel says what it is doing, for how long and
  in how many sessions. On a side edge nothing did: the tab only has room for the
  time. Commit `feat: show what claude is doing in the panel`.
- [x] **13.14** A panel taller than its window scrolls with the wheel and shows how
  far. Upright, several of Gemini's limits and every system reading fell off its end,
  and the automatic-approval notice with them, so that notice now leads the panel.
  Commit `fix: scroll a panel taller than its window`.
- [x] **13.15** While tool requests are allowed automatically the resting notch wears
  an amber "Auto". Only the open panel said so, and at its very end. Commit `feat:
  flag automatic approval on the resting notch`.
- [x] **13.16** "Always allow" names where the rule is kept before the rule, and
  wraps. Its end was cut off, which hid whether a long rule counts for this project or
  for all of them. A card is now as tall as what it shows. Commit `fix: show all of
  what always allow grants`.
- [x] **13.17** The name of the tool a request is for is always shown in full: a long
  one, as a tool server's often is, gets a line of its own. It was cut off beside the
  project, which now gives way instead. Commit `fix: show the whole name of the tool`.
- [x] **13.18** A question's options wrap instead of being cut off, and scroll when
  they are taller than the window. A long option could not be read before it was
  picked, and the last of many could not be reached. Commit `fix: show every option of
  a question in full`.
- [x] **13.19** The command box on a request card is as tall as the command, up to
  sixteen lines, and breaks lines between words. It was always six lines tall, so a
  one-line command sat in an empty box and a longer one scrolled, and it broke words
  in two. Commit `fix: fit the command box to the command`.
- [x] **13.20** A request to edit a file shows the lines it takes out and puts in, and
  one to write a file shows the file. Both came as one line of JSON, every line break
  and quote in it escaped. Commit `feat: show edits as changed lines`.
- [x] **13.21** "Back to Gemini" on a tool request now reads "Deny, retry in Gemini",
  since that is what it does: Gemini has no dialog of its own to go back to. The links
  on a card wait out the first half second like its buttons, so a click meant for the
  window behind cannot settle a card unread. Commit `fix: say that going back to
  gemini denies the call`.
- [x] **13.22** Request and question cards count down the time left to answer, in
  amber for its last 15 seconds. A card used to vanish without warning when its hook
  gave up, and Gemini's calls were denied with it. Commit `feat: show the time left to
  answer a card`.
- [x] **13.23** Settings sets how long an untouched reply card stays, with 0 for as
  long as a request waits. It was always 8 seconds, too short to read a long reply in
  or to notice one from across the room. Commit `feat: set how long a reply card
  stays`.
- [x] **13.24** The notch works from the keyboard: Ctrl+Alt+P moves the keyboard to it
  and back, Tab reaches every button with a ring around the one it is on, Space and
  Enter press it, digits pick an option of a question, arrows scroll, Escape gives the
  keyboard back and the menu key opens the menu. Only the reply box could be reached
  before. A key held down, or meant for the last card, never answers the next one.
  Commit `feat: use the notch from the keyboard`.
- [x] **13.25** The Display list in Settings takes keys once it is open: Up and Down
  move a ring, Enter or Space picks what it is on and Escape closes it. The keyboard
  could open it, but only the mouse could then pick. Commit `fix: pick from an open
  list with the keyboard`.
- [x] **13.26** More contrast where there was too little: a switch that is off in
  Settings (1.3:1, now over 3:1), the shortcuts on Allow and Deny, a status chip on
  the light panel, an option's description under the pointer, and a keycap in light
  mode (3.2 to 4.5:1, now all over 4.5:1). Commit `fix: raise the contrast of switches
  and small text`.
- [x] **13.27** The Settings window grows with Windows' text size, as the notch always
  has. Commit `fix: grow the settings window with the text size`.
- [x] **13.28** Reset times follow Windows' 12 or 24-hour clock. They were always
  12-hour. Commit `feat: follow the 24-hour clock`.
- [x] **13.29** The notch and the Settings window take the colours of a Windows
  contrast theme while one is on, with outlines around the pill, the cards and the
  switches. They kept their own colours, dim greys among them. Commit `feat: wear a
  windows contrast theme`.

## Phase 14: Efficiency

- [x] **14.1** A debug build, as `cargo run` starts, draws as fast as a release build. A
  frame of the working notch took 3.4 ms unoptimized, measured offscreen; now 0.5 ms.
  Commit `perf: optimize the drawing code in debug builds`.
- [x] **14.2** The working glow is drawn in 40 strips instead of 64, so a frame of it
  takes a fifth to a third less time. At 16 strips the glow showed bands. Commit
  `perf: draw the working glow in fewer strips`.
- [x] **14.3** A hook lists the PC's processes only for the events that can bring the
  session's window to the front: a finished turn and a call for input. It did so for
  every event, after each tool call too, at about 10 ms each. Commit `perf: list
  processes only to focus a window`.

## Phase 15: Fixes from the edge audit

An audit of the notch on all four edges: at rest and working, with each mix of CPU, GPU,
Auto, provider, share, time and session count, the panel, the alerts and the cards, at
100%, 150% and 225% text, in dark, light and a contrast theme. 250 states, rendered
offscreen. P1 breaks the layout, P2 reads badly, P3 is polish.

- [x] **15.1** (P1) On a side edge the working time breaks over two lines, "3m" over
  "07s". It now runs as a clock, "3:07", on one. Commit `fix: keep the working time on one line on a side edge`.
- [x] **15.2** (P1) Upright, three provider chips that read "Ready" or "100%" are wider
  than the panel, and push every bar and button to its edge. They lost a second
  padding, and no line can widen the others. Commit `fix: fit three
  provider chips in the side panel`.
- [x] **15.3** (P1) An alert cuts off its end, which is what it is about: "my-project
  need...", "resets Wed 10:...". It is now as wide as its message. Commit `fix: make an alert as wide as its message`.
- [x] **15.4** (P2) A reading that reaches 100% widens the notch, so a busy PC makes it
  pulse; "1%" stands nearer the next label than its own. A reading now keeps room for
  100% and stands next to its label. Commit `fix: hold the width of
  readings up to 100%`.
- [x] **15.5** (P2) A full working pill leaves its window when pointed at, and what Claude
  is doing is cut to "Run...". With that little room it now goes; the panel still has
  it. Commit `fix: drop the status where it has no room`.
- [x] **15.6** (P2) With no readings a gap opens between Claude's mark and the time.
  Commit `fix: close the gap in a notch with no readings`.
- [x] **15.7** (P2) At a large text size the gaps stay small, so the status runs into the
  time. Commit `fix: grow the gaps of the idle notch with the text size`.
- [x] **15.8** (P2) A limit not started yet reads "Starts with your next ...", and on
  the wide panel the name beside "100% used" is cut to "Weekly (all mod...". Commit
  `fix: show the name and start of a limit in full`.
- [x] **15.9** (P2) The label of a question is cut to "Fr..." while the project's name
  keeps its room. Commit `fix: show the label of a question in full`.
- [x] **15.10** (P2) On the light panel and in a contrast theme a line cuts the shoulders
  off the notch. Commit `fix: run the outline around the shoulders`.
- [x] **15.11** (P3) When the notch lands back on its edge, its shoulders wait there
  without it. Commit `fix: grow the shoulders as the notch lands`.
- [x] **15.12** (P3) In the panel "VRAM 24.0 GB" runs past its bar. Commit `fix: fit large
  memory readings in the panel`.

## Phase 16: Spinner verbs

- [x] **16.1** The working notch says one of Claude Code's spinner verbs, such as
  "Pondering", picked anew each time Claude starts. No hook or transcript tells which
  one Claude Code shows, so the notch picks its own from the same list. What a tool is
  doing (12.5) stays in the panel, where the verb replaces "Thinking" between tools.
  Commit `feat: show claude's spinner verbs on the working notch`.

## Phase 17: Codenotch's side notch, with an iOS finish

On a side edge the notch takes codenotch's layout: a ring for each tracked provider in a
70 px tab, and a card beside it for the ring the pointer is on. Its finish is iOS's:
Apple's system green, amber and red on tracks of their own colour, pure black, Inter.
The top and bottom edges, the request cards and the alerts stay as they are.

- [x] **17.1** Rings and bars turn amber and red where the user's usage alerts fire,
  not at a fixed 80% and 95%: red from the highest alert, amber from the lower one when
  both are on. An alert set to 0 adds no step. Commit `feat: colour limits at the user's
  alert levels`.
- [x] **17.2** On a side edge the tab is 70 px wide, pure black with a hairline round
  it. Each tracked provider has a 44 px ring there: a round-capped arc in the colour of
  its share on a track of that colour, round the provider's mark in white, with the
  share under it. Auto, CPU and GPU follow under a hairline. While Claude works, its
  rays turn, a white arc runs round inside its ring and the time shows under its share,
  in place of the ears. Commit `feat: stack a ring per provider on a side edge`.
- [x] **17.3** While a session waits on the user, an amber ring breathes inside
  Claude's ring, until the session goes on or ends, or after two silent hours. Commit
  `feat: breathe an amber ring while a session waits on you`.
- [x] **17.4** Pointing at a ring opens that provider's card beside the tab, its tail
  at the ring; pointing at CPU or GPU opens a card with CPU, GPU, RAM and VRAM. The cards
  replace the 250 px side panel and keep what it showed but the provider chips: pin and
  Settings, the status and estimate chips, when it was read, auto-allow on Claude's and
  Gemini's, what Claude is doing on Claude's, and every limit. A click keeps a card open,
  and the window region takes it in. Commit `feat: open a card beside the ring under the
  pointer`.

## Phase 18: Dev servers

A dev server started from a terminal or a Claude Code session keeps running after the
terminal closes, holding its port with nothing on screen to show it. The panel lists
every dev server listening on this PC, so a forgotten one can be found and stopped from
the notch.

A dev server is a process of the signed-in user that listens on a TCP port, on any
address, and is a dev runtime (node, bun, deno, python, pythonw, java, javaw, dotnet,
ruby, php, perl) or runs from outside Windows, Program Files and AppData. The temp
folder counts as outside, for `go run` builds; `cargo run` builds sit in the project.
Services, databases run as services, and the helpers of installed apps (Adobe, Discord,
Spotify, the Claude app) stay off the list. Listing every listener of the user was
dropped: those helpers clutter it, and one click could close Discord.

- [x] **18.1** List dev servers. `src/servers.rs` reads the listening ports with
  `GetExtendedTcpTable`, IPv4 and IPv6, every 3 s, and keeps the processes that pass the
  rule above, read with `sysinfo`. One row per process: its ports, what it runs (the
  script or module a runtime started, such as "vite" or "uvicorn", else the exe's name)
  and its project (its working folder's name). On the top and bottom edges the panel
  lists them under the system readings, below a hairline; on a side edge, the This PC
  card does. With none running there is no section. Commit `feat: list dev servers in
  the panel`.
- [x] **18.2** Each row has a stop button. It ends the process and every process it
  started, once the pid is checked to still name the same process (exe name and start
  time), so a reused pid is never ended. A click on the row opens
  `http://localhost:<port>` in the default browser. Commit `feat: stop a dev server from
  the panel`.
- [x] **18.3** Stop tells a process from a later one by its creation time to 100 ns,
  not to the second, so a leftover process whose dead parent's id a server took within
  the same second is never ended as the server's child. Parent ids come from a process
  snapshot instead of opening every process, and notchling never ends itself. Commit
  `fix: tell processes apart to the tick when stopping a server`.
- [x] **18.4** A runtime installed with an app, such as Adobe's own `node.exe`, counts
  only when it runs in a folder outside the folders apps install to, as a server
  started in a project does. Commit `fix: leave apps' own runtimes off the server list`.
- [x] **18.5** On a side edge with CPU and GPU off, the tab shows how many dev servers
  run, under a hairline, and pointing at it opens the This PC card with them; before,
  that card and the servers could not be reached. Commit `fix: reach dev servers on a
  side edge without system readings`.
- [x] **18.6** The stop test waits for the ended child to go, up to 5 s. Windows keeps a
  process readable for a few milliseconds after it ends, so the test failed about one run
  in four; Stop itself was right. Commit `test: wait for a stopped server's child to go`.

## Phase 19: One look on every edge

Chosen from ten live motions drawn side by side on the top and side notch.

- [x] **19.1** While Claude works its mark twinkles: the publisher's own shape, each ray
  drawing in by up to 45% and stretching out in its own time, with nothing turning. It
  replaces the twelve drawn rays that turned and rippled, so the working mark and the
  ring's mark are now the same (the open point of 10.11). Rust draws the shape
  (`src/mark.rs`). A short light runs along the used part of Claude's ring every 1.8 s,
  and only there; with no share known there is none. On a side edge the tab is 38 px
  wide, not 70, with the top edge's ring (20 px), coloured marks, surface and type, no
  hairline round it and no second arc; it widens by a few pixels for "100%" or "Ready".
  The amber ring of a waiting session breathes round Claude's ring, where there is room
  for it, the session count sits under the time, and past an hour the time drops its
  seconds ("1h05"). Checked offscreen on the top, left and right edges, with motion on
  and off. Commit `feat: twinkle claude's mark and slim the side tab`.
- [x] **19.2** An alert is a small card, alike on every edge: the provider's ring (32 px)
  with its real share, what happened over the project or the reset time, and a button.
  "Open" brings the session's window to the front; "Details" opens the panel on the
  provider whose limit runs out, where a click did nothing before. On a side edge the
  button sits under the text, so the alert reaches some 170 px into the screen, not up to
  323. Toasts keep their sentences. Checked offscreen on all four edges. Commit `feat:
  give alerts a ring and a button`.
- [x] **19.3** The permission card is 300 px wide, not 460, with one full-width button per
  choice: Allow, the rule Claude Code suggested, spelt out in full, and Deny. Its head is
  the alert's: the agent's ring, with an amber "?" on its corner, beside what it wants
  over the project and the time left. A tool's name that does not fit the first line gets
  its own, measured now instead of counted in letters, and a one-line command gets a
  one-line box. Checked offscreen on all four edges. Commit `feat: stack the choices on a
  permission card`.
- [x] **19.4** The question and reply cards match it: 300 px wide under the same head, with
  a green tick on the ring of a finished turn. "Send answers" fills the card, the links
  sit at its foot, and the reply card shows up to 200 px of the message, since it wraps
  sooner. Checked offscreen on all four edges. Commit `feat: match the question and reply
  cards to the permission card`.
- [x] **19.5** Packages updated, Slint from 1.18 to 1.19 among them. Every card, alert and
  working notch on all four edges was drawn with both: the same sizes and clicks, and
  only the round corners differ, a little smoother. Slint's new accessibility check found
  that a stepper in Settings said its number twice. Commit `build: update dependencies`.
- [x] **19.6** The side tab floats too: while Claude works it peels 8 px off its edge as a
  capsule, as the notch does along the top and bottom since 11.14, and docks again as an
  alert or a card grows or as it tucks. Its card moves with it. The gap to the edge now
  counts as the notch on every edge, so a pointer thrown against the edge of the screen
  still opens a floating notch, where it did nothing on the top and bottom before, and a
  tucked tab does not close again as it floats off. Checked offscreen on all four edges,
  by pointing at the edge for four seconds among others. Commit `feat: float the side tab
  off its edge while claude works`.

## Phase 20: Six features, picked from thirty designs

Each one had five designs, drawn on all four edges.

- [x] **20.1** Pause alerts: "Pause alerts for 1 hour" in the right-click menu, which
  becomes "Resume alerts (42m left)", and a crossed-out bell on the notch meanwhile, after
  the share or under the ring on a side edge. Nothing chimes, alerts or turns into a
  Windows notification, and a finished turn lets Claude stop without its reply card.
  Permission requests and questions still show, since Claude waits on them, and so does
  "Allowed" after an answer. A restart ends the pause. Checked offscreen on all four
  edges. Commit `feat: pause alerts for an hour`.
- [x] **20.2** What a turn came to, as chips on the finished card: "12 min", "3 files",
  "14 commands". The hook that reports a settled call says whether it edited a file or ran
  a command, and `turns.rs` counts from the prompt on, each file once. A count of zero
  has no chip, and a turn whose start the notch did not see has none at all. Gemini sends
  no prompt event, so its card has none either. Checked offscreen on all four edges.
  Commit `feat: sum up the turn on the finished card`.
- [x] **20.3** "Claude limit is back" over "Session 0%, week 62%", once, when a limit that
  had run out has room again, with "Open Claude" for the session heard from last, or
  "Details" when none has a window. Only the limits that hold up all work count, the
  short window and the long one, and both need room. `sessions.rs` starts here: which
  sessions there are and the processes above them, which a prompt's hook now looks up
  too. Checked offscreen on all four edges. Commit `feat: say when a limit is back`.
- [x] **20.4** A dev server that comes up is an alert: a globe, "localhost:3000 is up" over
  "Vite in shop-api", and two buttons, Open and Stop, side by side under the text on a side
  edge. Quiet for the servers that ran before the notch, for a port that was in use within
  the last minute, so a server that restarts on each save says it once, and for ports from
  49152 up, which Windows hands to throwaway servers. It never takes the place of another
  alert. Checked offscreen on all four edges, with clicks on both buttons. Commit
  `feat: say when a dev server comes up`.
- [x] **20.5** Two tabs in the panel and in the card beside a side-edge notch, "Limits" and
  "Sessions"; it opens on the sessions when more than one runs. A row has the session's
  state (Claude's working mark, an amber "?", a green tick, or a grey mark once
  interrupted), its project over what it is doing, and for how long; a click brings its
  window to the front. Sessions in a turn come first, then those that ended within the
  hour. A new `SessionEnd` hook takes a closed session off the list, so the hooks have to
  be added once more. Checked offscreen on all four edges, in light mode, with large text
  and in a contrast theme. Commit `feat: list every session in the panel`.
- [x] **20.6** Claude's plan on a card, with a tick box per step. All ticked, the button says
  "Approve"; with a step unticked it says "Send back without step 4", and the hook denies
  the plan with a message that names the steps to leave out. "Keep planning" denies it
  too. `plan.rs` reads the steps from the plan's Markdown: numbered headings, then a
  numbered list, then bullets under a heading such as "Changes"; a plan without any is
  shown whole. It comes through the `PermissionRequest` hook that is there already, since
  naming `ExitPlanMode` in a matcher would turn off Claude Code's `/plan` sidebar. Steps
  change in place, so the keyboard stays on the one just ticked. Checked offscreen on all
  four edges, with clicks and keys, with large text and in a contrast theme. Commit
  `feat: approve a plan step by step`.

## Phase 21: What the six features left open

- [x] **21.1** With several sessions at work, the notch and the panel say what the one whose
  time they show is doing: the one at it the longest. Until now the latest event of any
  session won, so the status jumped between them. `sessions.rs` keeps each session's
  tool. Commit `fix: say what the session on the clock is doing`.
- [x] **21.2** A question on screen when a fullscreen app comes to the front goes back to
  Claude Code at once, like one that arrives meanwhile, instead of holding Claude until
  the hook gives up. Commit `fix: hand a question back when the notch hides`.
- [x] **21.3** Codex CLI on the same cards: `--install-codex-hooks` adds `--codex-hook` to
  its `hooks.json`, whose events have the shape of Claude Code's, so `hook.rs` serves
  both. Allow and Deny, "Open in app" for its own prompt, a reply after a turn, and its
  sessions in the list. Automatic approval leaves Codex out, since it asks only to leave
  its sandbox. Codex runs hooks through PowerShell, hence the `&` before the path. Checked
  with codex-cli 0.173.0 in a home of its own against a local stand-in for the model:
  allowed, denied, unanswered, replied to, interrupted and closed. Commit
  `feat: answer Codex on the notch`.
- [x] **21.4** Pointing at a side-edge notch opens the panel of the top and bottom edges,
  grown out of the tab, instead of a smaller card beside it with one provider's numbers.
  From a ring it opens on that provider. The card, its tail, its place in the window
  region and the tab's "Dev" count, which stood in for a card, are gone. The panel now
  comes up right under the pointer there, so until a double-click's time has passed a
  click on it counts as one on the notch, and cannot stop a server by accident. Checked
  offscreen: the panel is pixel for pixel the same on all four edges, and 288 quick
  double-clicks on a side tab pressed nothing. Commit
  `fix: open the same panel on every edge`.
- [x] **21.5** The plan card (20.6) with real plans: Claude Code 2.1.341 in plan mode, in a
  home of its own against a local stand-in for the model, on the running notch. Its
  `PermissionRequest` payload holds the plan's Markdown as `plan.rs` reads it. Approve
  ends plan mode; "Send back without step 4" and "Keep planning" reach Claude as the
  reason for the denial, and each takes back Claude Code's own prompt. No code changed.
  Commit `docs: record the plan card's live trial`.

## Phase 22: Alerts that leave the notch usable

- [x] **22.1** An alert no longer takes the notch over. Resting the pointer on it, beside its
  buttons, opens the panel in its place, on the tab and provider its news is about;
  right-click and dragging work; and a dev server opens in the browser only by its Open
  button, not by a click anywhere. Until now a layer over the whole alert took every
  click, for up to 15 seconds. An alert stays while a button of it is pointed at, even
  past its time, and one that comes up under a resting pointer can be read first. A dev
  server's alert lasts 5 seconds instead of 10, and stays away while the panel is open,
  which lists the server anyway. Checked offscreen: 88 trials of pointing, clicking,
  right-clicking, double-clicking and dragging on all four edges. Commit
  `fix: let the panel take an alert's place`.
- [x] **22.2** A dev server's row in the panel looks like its alert: the globe, the address
  over "Vite in shop-api", and Open and Stop, so both are there for as long as it runs and
  not only as it comes up. A click on the row no longer opens the browser, and the cross
  is gone. Checked offscreen: every button on all four edges, long names, light, a
  contrast theme and large text. Commit `feat: open or stop a dev server from its row`.
- [x] **22.3** A test holds automatic tool approval to its rule: on, it allows Claude's and
  Gemini's tool requests without a card, while Codex, questions, plans and replies still
  wait for the user; off, every request does. It sends each event through a real pipe, so
  the connection handler now takes the config instead of loading it. Commit
  `test: cover automatic tool approval`.

## Phase 23: No alerts on the way to a limit

- [x] **23.1** "First alert" and "Second alert" leave Settings, and `usage_alerts` the
  config file: an older file with the key still loads, and the next save drops it. The
  alerts come at 80% and 95% until 23.2 removes them. A limit's ring and bars turn amber
  at 80% and red at 95% for good. Commit `refactor: drop the usage alert settings`.
- [x] **23.2** The alerts at 80% and 95% go, and with them the pulse of the usage ring,
  which nothing else used. "Claude limit is back" stays as it was, and so do the alerts
  about sessions, answers and dev servers. Commit `refactor: drop the usage alerts`.

## Phase 24: Motion without a switch

- [x] **24.1** "Motion for activity and requests" leaves Settings, and `agent_motion` the
  config file: an older file with the key still loads, and the next save drops it. The
  notch always animates, unless Windows' "Show animations" is off. Commit
  `refactor: drop the motion setting`.

## Phase 25: Claude's own numbers

- [x] **25.1** Claude's limits stay on the panel when its usage endpoint turns the notch
  away. The notch asks it every 5 minutes, no longer every minute while tokens are spent,
  and leaves it alone for as long as a 429 asks, up to an hour. Meanwhile the last numbers
  stay, with their true age, until their session resets. Commit
  `fix: keep claude's numbers when its endpoint is busy`.
- [x] **25.2** "Connections" in Settings says why Claude gave no new limits, such as "the
  usage endpoint was asked too often" or a login that expired. The reason used to be
  dropped. Commit `feat: say why claude gave no new limits`.
- [x] **25.3** Each of Claude's limits has the mark of claude.ai's usage page: how far its
  5 hours or 7 days have run, on the bar and in words under it, "Now: 4 hr 2 min of 5 hr"
  or "Now: day 5 of 7". It is worked out from the reset time Claude gives, so an estimate
  from the logs has none. Commit `feat: mark how far a claude limit's time has run`.
- [x] **25.4** A test asks a stand-in endpoint on this PC: a 429 gives how long it asks to
  be left alone, any other failure its status, and a 200 its body. Commit
  `test: cover a busy usage endpoint`.

## Phase 26: Fixes from the performance audit

Measured with a release build on a 100 Hz display, as CPU time per second.

- [x] **26.1** A notch hidden behind a fullscreen app rests. It used to cost more than one
  in plain sight: a window hidden with `ShowWindow` never paints, so Slint asked for its
  next frame at every screen refresh. Now the window is cloaked: it still paints, takes no
  clicks, and keeps its taskbar button. Its animation and the system readings stop
  meanwhile. The UI thread went from 8.1 ms and 125 wake-ups to 0.8 ms and 4. Commit
  `perf: let a hidden notch rest`.
- [x] **26.2** The dev-server scan looks processes up only once a listening port opens or
  closes, or a listed server ends. It used to list every process on the PC every 3 s. The
  notch's background threads went from 5.4 ms to 0.2 ms. Commit
  `perf: look up dev servers only when ports change`.
- [x] **26.3** Codex's limits keep up with a session that stays open. Windows brings a
  folder's listing up to date only when a file is closed, so after a pause in a session
  its limits stood still until Codex quit. Now the 50 newest sessions are asked for their
  own last change. A session without limits is read again only once it changes: with 1,020
  of them, 60 KB each, a check takes 8 ms instead of 119. Commit
  `fix: follow codex's limits while a session stays open`.

## Phase 27: Closed means closed

- [x] **27.1** Closing the notch from the taskbar always quits the app. With Settings open
  it only hid the notch: the app went on out of sight, and with automatic approval on it
  went on allowing requests, until Settings was closed too. Commit
  `fix: quit when the notch is closed`.

## Phase 28: Going on after a usage limit

- [x] **28.1** A setting for it, "Continue after a usage limit", on by default. Commit
  `feat: add a setting to continue after a usage limit`.
- [x] **28.2** The notch notices when a usage limit stops Claude. No hook said so before: the
  session went on showing as working, and keeping the PC awake, for up to two hours. Claude
  Code's `StopFailure` hook tells now, and the Sessions tab says "Usage limit reached".
  Commit `fix: notice when a usage limit stops claude`.
- [x] **28.3** The stopped session goes on once its limit has reset. The `StopFailure` hook
  stays beside it, and the notch reads the reset time from the end of the transcript. Five
  minutes past it, which leaves Claude Code and the desktop app time to do so themselves, the
  hook ends with code 2. That wakes the session where it stopped, with all it did before, and
  tells Claude to carry on and repeat nothing. A new prompt, Esc in a terminal, closing the
  session or the setting ends the wait. A limit that is still out ten minutes past its reset
  is left alone. Checked with real sessions and a made-up limit: partway through a task, with
  a subagent, in a one-shot run, and with the notch closed while they waited. Commit
  `feat: have stopped sessions go on after a usage limit`.
- [x] **28.4** The Sessions tab says when it goes on: "Limit reached, continues after
  2:20 PM". Such a session stays listed until then, however long ago it stopped. Commit
  `feat: show when a stopped session goes on`.
- [x] **28.5** A stop without a reset time reads "Stopped by a limit". Claude Code reports a
  server that is only busy through the same hook, and that is no usage limit. Commit
  `fix: do not call a busy server a usage limit`.
- [x] **28.6** The wait leaves scripts and closed sessions alone. A session run through the
  Agent SDK did not end while the hook waited, so a script that hit a limit would have hung
  until the reset. The notch does not wait for those. The desktop app stops such a process
  from outside, which left the hook behind and the tab promising that the session goes on.
  The hook ends along with its session now. Commit
  `fix: leave scripts and closed sessions alone at a usage limit`.
- [x] **28.7** The README, the spec and the findings tell about it. Commit
  `docs: tell how sessions go on after a usage limit`.

## Phase 29: Hooks without Git Bash

- [x] **29.1** Claude Code starts notchling itself, without a shell. Its hooks were a quoted
  path for Git Bash. On a PC without Git for Windows they went to PowerShell, which refuses
  such a command, so nothing from Claude Code reached the notch there. Now `command` is the
  exe and `args` its flag, which Claude Code knows since 2.1.139. The old entries still count
  as notchling's: installing replaces them, uninstalling removes them, and an install that
  has them counts as outdated, so the notch asks at start to add the hooks again. Codex CLI
  and Gemini CLI have no such form and keep their commands. Checked in real sessions with a
  `bash.exe` that only fails and with PowerShell as the hooks' shell: allowing a request,
  Claude Code's own dialog without the notch, both hooks of a question, and going on after a
  usage limit.
  Commit `fix: run claude code's hooks without a shell`.
- [x] **29.2** Gemini CLI's hooks run. It hands them to PowerShell as well, which refused each
  one, and to Gemini CLI a failed hook is only a warning: its tools ran without asking the
  notch. The command has the `&` that Codex's has, and installing replaces the earlier one.
  Checked with Gemini CLI 0.49.0 against a local stand-in for the model, headless and in a
  terminal, with both PowerShells: allowed, denied, without the notch, replied to, and
  answered on the real card. Commit `fix: have gemini cli run its hooks`.
- [x] **29.3** A Gemini request nobody answers is always denied. Gemini CLI has a time limit
  of its own for a hook, and runs the tool once that is over. It was the wait from the
  settings at the time of installing, plus 10 seconds that also had to cover PowerShell's
  start. Raising the wait later would have let unanswered calls through. The limit is longer
  than any wait the settings allow now. Commit
  `fix: never let an unanswered gemini request through`.

## Deviations from SPEC.md

- No `nvml-wrapper`: PDH provides VRAM, and the design shows no GPU temperature.
- `ureq` instead of `reqwest` + `tokio`: a few blocking HTTP calls need no async runtime.
  It uses Windows' own TLS (SChannel) and certificate store, not rustls and ring, with
  gzip for Google's incident feed.
- No `keyring`: step 4.2 was dropped, so notchling stores no secrets of its own.
- The Claude account source refreshes Claude Code's expired login and writes it back
  (step 7.3), instead of only reading it: the desktop app never refreshes that file.
- `chrono` for timestamps: Slint already builds it, so it adds no crate.
- `ruzstd` instead of `zstd` for Codex logs: a pure-Rust decoder, no C build.
- Right-click menu added: needed to quit and switch providers.
- `--install-hooks` added: edits `settings.json` safely with a backup.
- One exe for app and `--hook` mode. If V1 shows stdin/stdout problems with the GUI
  subsystem, split the hook into a second binary in the same crate.
- Start with Windows: a Settings checkbox (11.17), off by default.
- Motion beyond "~200 ms ease-out, no bounce" (Phase 10, 11.11): every morph rides an
  interruptible spring with a slight overshoot when it grows, the request card with
  `spring(0.2)`, Claude's mark bursts before a card, and while Claude works the notch
  grows ears with its twinkling mark and working time. Windows "Show animations" off
  stops all of it. The 500 ms arming delay starts after the spring's start, so the buttons
  have settled before they take a click.
- Slint software renderer instead of OpenGL (femtovg): same look, a third of the RAM.
- Taskbar button (11.7): the notch uses `WS_EX_APPWINDOW` instead of
  `WS_EX_TOOLWINDOW`, so it shows on the taskbar and in Alt+Tab. A second launch opens
  the panel instead of failing.
- Gemini CLI approvals (11.9) beside Claude Code's. Unlike Claude Code, Gemini continues
  when a hook gives no answer, so the Gemini hook denies a tool call it cannot settle.
- Right-click menu is a native Win32 popup: a Slint popup would be clipped by the
  window region.
- Side edges (Phases 17, 19 and 21) follow codenotch instead of the spec's upright panel:
  a ring per provider in a 38 px tab drawn as the top edge is. It opens into the panel of
  the top and bottom edges; pointing at a ring opens it on that provider.
- No alerts at 80% and 95% (Phase 23): built in 6.2, then removed. The ring and the bars
  still turn amber and red there.
- Dev servers (Phase 18) are not in the spec: the panel lists the user's dev servers
  listening on this PC and stops them.
