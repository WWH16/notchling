#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod atomic_file;
mod autostart;
mod awake;
mod config;
mod crash;
mod gemini_hook;
mod gpu;
mod hook;
mod http;
mod install;
mod limit;
mod mark;
mod pipe;
mod plan;
mod process;
mod protocol;
mod requests;
mod server;
mod servers;
mod sessions;
mod settings;
mod shell;
mod spinner;
mod start_menu;
mod status;
mod system;
mod toast;
mod transcript;
mod turns;
mod usage;
mod usage_history;
mod window;

#[allow(missing_debug_implementations, reason = "slint-generated types")]
mod ui {
    slint::include_modules!();
}

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::env;
use std::iter;
use std::mem;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context;
use awake::KeepAwake;
use chrono::{DateTime, Local, Utc};
use config::Config;
use gpu::GpuLoad;
use pipe::Listener;
use protocol::{Agent, Decision, Event, Question};
use requests::{Answering, Ask, Pending, Request, RequestId, Requests};
use server::Update;
use servers::{Arrivals, Server, Servers};
use sessions::{Listed, Sessions, Status};
use shell::Shell;
use slint::{
    CloseRequestResponse, ComponentHandle, Model, ModelRc, SharedString, StyledText, Timer,
    TimerMode, VecModel, Weak,
};
use status::Health;
use system::SystemLoad;
use ui::{AlertKind, Choice, Notch, RequestKind, SessionStatus};
use usage::{Claude, Codex, Gemini, Provider, RanOut, Reading, Usage};
use usage_history::UsageHistory;
use window::{Edge, MenuChoice, MenuItems, MessageKind, NotchWindow, Outline, Placement, Shortcut};
use windows::Win32::Foundation::POINT;

/// One frame at 60 Hz; how often to check whether the native window exists yet.
const FRAME: Duration = Duration::from_millis(16);

/// About one second of frames before giving up on the native window.
const NATIVE_WINDOW_ATTEMPTS: u32 = 60;

/// How often the CPU, GPU and RAM readings refresh, matching Task Manager's default.
const STATS_INTERVAL: Duration = Duration::from_secs(1);

/// How often the list of dev servers refreshes: soon enough that a server shows up
/// while its terminal is still in mind.
const SERVERS_INTERVAL: Duration = Duration::from_secs(3);

/// How long a shrinking shape keeps its old window region: just past the longest morph
/// animation, 240 ms, since the region left behind takes clicks while nothing shows there.
/// Updating the region on every animation frame made the notch flicker.
const SHRINK_DELAY: Duration = Duration::from_millis(260);

/// How long after a move to another display the notch re-clips its window, once
/// Windows has applied that display's scale.
const MONITOR_MOVE_SETTLE: Duration = Duration::from_millis(200);

/// How long the notch takes to glide a short way onto an edge once let go.
const GLIDE: Duration = Duration::from_millis(200);

/// The longest a glide takes, however far the edge is.
const GLIDE_MAX: Duration = Duration::from_millis(400);

/// Extra glide time for each physical pixel travelled; 800 px reach `GLIDE_MAX`.
const GLIDE_PER_PIXEL: Duration = Duration::from_micros(250);

/// How often the notch checks for a fullscreen app to hide from.
const FULLSCREEN_CHECK: Duration = Duration::from_secs(1);

/// How often the notch re-reads Windows settings it follows, such as "Show animations".
const SYSTEM_SETTINGS_CHECK: Duration = Duration::from_secs(2);

/// How long "task done" stays on the notch.
const DONE_ALERT: Duration = Duration::from_secs(5);

/// How long "needs your input" stays; longer, since it waits on the user.
const NEEDS_INPUT_ALERT: Duration = Duration::from_secs(15);

/// How long "Claude limit is back" stays on the notch.
const LIMIT_BACK_ALERT: Duration = Duration::from_secs(10);

/// How long the menu's "Pause alerts" keeps them quiet.
const ALERT_PAUSE: Duration = Duration::from_secs(60 * 60);

/// How long a dev server that came up stays on the notch. The panel lists it afterwards.
const SERVER_ALERT: Duration = Duration::from_secs(5);

/// How soon after its time an alert goes once the pointer leaves its buttons.
const HELD_ALERT: Duration = Duration::from_secs(1);

/// How long "Allowed" or "Denied" stays after a click: long enough to read one word.
const ANSWER_ALERT: Duration = Duration::from_millis(1500);

/// How often silent sessions are checked against the keep-awake safety window and for an
/// interrupt, and the working time on the notch ticks; it shows seconds.
const AWAKE_CHECK: Duration = Duration::from_secs(1);

/// How often Claude Code's logs are checked; each check parses only appended lines.
/// Also how often Claude's reset countdown ticks, which shows whole minutes. The account
/// endpoint is asked less often; see `usage::Claude`.
const CLAUDE_INTERVAL: Duration = Duration::from_secs(30);

/// How often the Codex and Gemini CLI logs are checked. Their limits reset over days,
/// so a minute is fresh enough.
const CLI_LOG_INTERVAL: Duration = Duration::from_secs(60);

/// How often the panel's last-success age advances.
const USAGE_FRESHNESS_INTERVAL: Duration = Duration::from_secs(15);

fn main() -> anyhow::Result<()> {
    match env::args().nth(1).as_deref() {
        Some("--hook") => {
            crash::install(crash::Report::NoteOnly);
            hook::run(Agent::Claude);
            return Ok(());
        }
        Some("--codex-hook") => {
            crash::install(crash::Report::NoteOnly);
            hook::run(Agent::Codex);
            return Ok(());
        }
        Some("--activity-hook") => {
            crash::install(crash::Report::NoteOnly);
            hook::run_activity();
            return Ok(());
        }
        Some("--gemini-hook") => {
            crash::install(crash::Report::NoteOnly);
            gemini_hook::run();
            return Ok(());
        }
        Some("--install-hooks") => {
            report_settings_change("Claude Code", "added to", install::install_hooks());
            return Ok(());
        }
        Some("--uninstall-hooks") => {
            report_settings_change("Claude Code", "removed from", install::uninstall_hooks());
            return Ok(());
        }
        Some("--install-codex-hooks") => {
            report_settings_change("Codex CLI", "added to", install::install_codex_hooks());
            return Ok(());
        }
        Some("--uninstall-codex-hooks") => {
            report_settings_change(
                "Codex CLI",
                "removed from",
                install::uninstall_codex_hooks(),
            );
            return Ok(());
        }
        Some("--install-gemini-hooks") => {
            report_settings_change("Gemini CLI", "added to", install::install_gemini_hooks());
            return Ok(());
        }
        Some("--uninstall-gemini-hooks") => {
            report_settings_change(
                "Gemini CLI",
                "removed from",
                install::uninstall_gemini_hooks(),
            );
            return Ok(());
        }
        _ => {}
    }

    crash::install(crash::Report::NoteAndDialog);

    // Claiming the pipe first also stops a second notch from starting. A taskbar
    // launch forwards to the running instance and opens its detail panel instead.
    let pipe_name = pipe::pipe_name()?;
    let listener = match Listener::bind(&pipe_name) {
        Ok(listener) => listener,
        Err(error) if error.downcast_ref::<pipe::AlreadyRunning>().is_some() => {
            let connection = pipe::connect(&pipe_name)
                .map_err(anyhow::Error::from)
                .context("connecting to the running notchling instance")?;
            protocol::write_line(&mut &connection, &Event::ShowPanel)
                .context("asking the running notchling to open its detail panel")?;
            return Ok(());
        }
        Err(error) => return Err(error),
    };

    let config = Config::load();
    offer_hooks(&config);
    let shown = config.shown_provider();
    let history_enabled = Arc::new(AtomicBool::new(config.usage_history()));
    let history = Arc::new(Mutex::new(UsageHistory::load()));
    let usages = Arc::new(Mutex::new(Usages::new(shown, config.providers())));
    // Known before any source runs, so an alert at startup during a game becomes a toast.
    let alert = Arc::new(Mutex::new(Alert {
        hidden: window::fullscreen_app_in_front(),
        ..Alert::default()
    }));

    let notch = Notch::new()?;
    notch.global::<ui::Theme>().on_twinkle(|beat, burst| {
        // Slint counts in milliseconds; the beat starts at 0 and only grows.
        let beat = Duration::from_millis(u64::try_from(beat).unwrap_or_default());
        mark::twinkle(beat, burst).into()
    });
    let placement = Rc::new(RefCell::new(Placement {
        device: config.monitor().map(str::to_owned),
        edge: config.edge(),
        position: config.position(),
    }));
    placement
        .borrow_mut()
        .apply(notch.window(), window_size(&notch))?;
    show_placement(&notch, &placement.borrow());
    show_preferences(&notch, &config);
    if let Some(provider) = shown {
        show_usage(&notch, provider, None, None);
    }
    show_provider_rings(&notch, &lock_usages(&usages));
    // Hiding the notch, Slint's answer to a close from the taskbar, ends the app only while
    // no other window is open. Behind an open Settings it would go on allowing requests.
    notch.window().on_close_requested(|| {
        // Only fails when the loop already stopped, which is what we want anyway.
        let _ = slint::quit_event_loop();
        CloseRequestResponse::HideWindow
    });
    notch.show()?;
    let settings = Rc::new(RefCell::new(None));
    let status_switch = start_status(&notch, &usages);
    {
        let weak = notch.as_weak();
        let usages = Arc::clone(&usages);
        let status_switch = status_switch.clone();
        notch.on_provider_picked(move |provider| {
            if let Some(notch) = weak.upgrade() {
                select_provider(&notch, &usages, &status_switch, Some(provider.into()));
            }
        });
    }

    let menu_usages = Arc::clone(&usages);
    let menu_history = Arc::clone(&history);
    let menu_history_enabled = Arc::clone(&history_enabled);
    let menu_settings = Rc::clone(&settings);
    let fullscreen_check = Rc::new(Timer::default());
    let fullscreen_timer = Rc::clone(&fullscreen_check);
    let fullscreen_alert = Arc::clone(&alert);
    let requests = Arc::new(Mutex::new(Requests::default()));
    let fullscreen_requests = Arc::clone(&requests);
    let paused_alert = Arc::clone(&alert);
    on_native_window(
        notch.as_weak(),
        NATIVE_WINDOW_ATTEMPTS,
        move |notch, native| {
            native.apply_tool_styles();
            let native = Rc::new(native);
            hide_during_fullscreen(
                &fullscreen_timer,
                notch.as_weak(),
                Rc::clone(&native),
                fullscreen_alert,
                fullscreen_requests,
            );

            let clip = clip_to_shape(&notch, Rc::clone(&native));
            clip();
            let shape_clip = Rc::clone(&clip);
            notch.on_shape_changed(move || shape_clip());
            drag_and_stick(&notch, &placement, &clip);
            install_shortcuts(&notch, &native);
            let typing = Rc::clone(&native);
            notch.on_reply_focus_requested(move || typing.activate());
            let typed = Rc::clone(&native);
            notch.on_keyboard_done(move || typed.deactivate());
            let menu_window = Rc::clone(&native);
            let menu_placement = Rc::clone(&placement);
            let weak = notch.as_weak();
            let resized = Rc::clone(&placement);
            let settled = Rc::clone(&clip);
            notch.on_size_changed(move || {
                if let Some(notch) = weak.upgrade() {
                    replace(&notch, &mut resized.borrow_mut(), &settled);
                }
            });

            let open_settings: Rc<dyn Fn(&Notch)> = {
                let usages = Arc::clone(&menu_usages);
                let status_switch = status_switch.clone();
                Rc::new(move |notch| {
                    let saved = apply_settings(
                        notch,
                        &usages,
                        &status_switch,
                        &placement,
                        &clip,
                        &native,
                        &menu_history_enabled,
                    );
                    let rows = connection_rows(
                        &lock_usages(&usages),
                        &menu_history.lock().expect("history lock poisoned"),
                        menu_history_enabled.load(Ordering::Relaxed),
                    );
                    // A window that cannot open leaves everything as it is.
                    let _ = settings::open(&menu_settings, rows, saved);
                })
            };
            let weak = notch.as_weak();
            let button_settings = Rc::clone(&open_settings);
            notch.on_settings_requested(move || {
                if let Some(notch) = weak.upgrade() {
                    button_settings(&notch);
                }
            });

            let weak = notch.as_weak();
            notch.on_menu_requested(move |by_key| {
                let Some(notch) = weak.upgrade() else {
                    return;
                };
                // Copied out: the menu waits for a pick, and sources check `tracked` meanwhile.
                let (shown, tracked) = {
                    let usages = lock_usages(&menu_usages);
                    (usages.shown, usages.tracked.clone())
                };
                let pointer = window::cursor().filter(|_| !by_key);
                let at =
                    pointer.unwrap_or_else(|| notch_center(&notch, menu_placement.borrow().edge));
                let items = MenuItems {
                    shown,
                    tracked: &tracked,
                    // A settings file that cannot be read counts too: the pick says why.
                    hooks_missing: !install::hooks_point_here().unwrap_or(false),
                    pause_left: lock_alert(&paused_alert).pause_left(Instant::now()),
                };
                let picked = window::show_menu(at, &items);
                if by_key && matches!(picked, None | Some(MenuChoice::Show(_))) {
                    menu_window.activate();
                }
                match picked {
                    Some(MenuChoice::Quit) => {
                        // Only fails when the loop already stopped, which is what we want anyway.
                        let _ = slint::quit_event_loop();
                    }
                    Some(MenuChoice::Show(provider)) => {
                        select_provider(&notch, &menu_usages, &status_switch, Some(provider));
                    }
                    Some(MenuChoice::AddHooks) => {
                        report_settings_change("Claude Code", "added to", install::install_hooks());
                    }
                    Some(MenuChoice::PauseAlerts) => {
                        lock_alert(&paused_alert).paused_until = Some(Instant::now() + ALERT_PAUSE);
                        notch.set_paused(true);
                        notch.set_alert_active(false);
                    }
                    Some(MenuChoice::ResumeAlerts) => {
                        lock_alert(&paused_alert).paused_until = None;
                        notch.set_paused(false);
                    }
                    Some(MenuChoice::Settings) => open_settings(&notch),
                    None => {}
                }
            });
        },
    );

    let _stats = start_stats(&notch);
    start_servers(&notch, &alert);
    let _system_settings = follow_system_settings(&notch, &settings);
    let sessions = Arc::new(Mutex::new(Sessions::default()));
    start_usage(
        &notch,
        &usages,
        &alert,
        &sessions,
        &history,
        &history_enabled,
    );
    let _usage_freshness =
        start_usage_freshness(&notch, &usages, &settings, &history, &history_enabled);
    let _awake_check = serve_hooks(&notch, listener, &requests, &alert, &sessions);

    slint::run_event_loop()?;
    Ok(())
}

/// Asks to add the Claude Code hooks when they are missing, outdated or name another exe,
/// until the user says no. Without them, requests and alerts never reach the notch.
fn offer_hooks(config: &Config) {
    // An unreadable settings file is reported by `--install-hooks`, not on every start.
    if !config.offer_hooks() || install::hooks_point_here().unwrap_or(true) {
        return;
    }
    let question = "Show Claude Code's permission requests, questions and alerts on the notch, and \
        have its sessions go on after a usage limit?\n\n\
        This adds notchling's hooks to %USERPROFILE%\\.claude\\settings.json, after backing \
        it up. Your other settings and hooks are kept.\n\n\
        Choose No to not be asked again; the notch's right-click menu adds them later.";
    if window::ask("notchling", question) {
        report_settings_change("Claude Code", "added to", install::install_hooks());
    } else {
        // Failing to save only means the question comes back next start.
        let _ = Config::update(|config| config.set_offer_hooks(false));
    }
}

/// Tells the user what a hook install or uninstall did. A message box, because the
/// release exe has no console to print to.
fn report_settings_change(product: &str, verb: &str, outcome: anyhow::Result<install::Outcome>) {
    match outcome {
        Ok(outcome) => {
            let backup = outcome.backup.map_or_else(
                || "There was no settings file before, so nothing was backed up.".to_owned(),
                |path| format!("The previous file was backed up to:\n{}", path.display()),
            );
            let next = match (product, verb) {
                ("Codex CLI", "added to") => {
                    "Codex runs new hooks only once you trust them: start codex, type /hooks and \
                     trust the ones that run notchling.exe."
                        .to_owned()
                }
                _ => format!("{product} picks up the change automatically."),
            };
            let text = format!(
                "The notchling hooks were {verb} {product} settings:\n{}\n\n{backup}\n\n{next}",
                outcome.settings.display()
            );
            window::message_box("notchling", &text, MessageKind::Info);
        }
        Err(err) => {
            let text = format!("Nothing was changed.\n\n{err:#}");
            window::message_box("notchling", &text, MessageKind::Error);
        }
    }
}

/// Hides the notch while a fullscreen app, game or presentation is in front, checking
/// until `timer` is dropped. Meanwhile alerts become toasts, the questions on its cards
/// go back to their agents, and the request shortcuts to the app in front.
fn hide_during_fullscreen(
    timer: &Timer,
    notch: Weak<Notch>,
    native: Rc<NotchWindow>,
    alert: Arc<Mutex<Alert>>,
    requests: Arc<Mutex<Requests>>,
) {
    let hidden = Cell::new(false);
    let check = move || {
        let hide = window::fullscreen_app_in_front();
        if hide != hidden.replace(hide) {
            lock_alert(&alert).hidden = hide;
            if hide {
                native.hide();
            } else {
                native.show();
            }
            if let Some(notch) = notch.upgrade() {
                notch.set_covered(hide);
                if hide {
                    let mut requests = requests.lock().expect("requests lock poisoned");
                    hand_back_unseen(&notch, &mut requests, &alert);
                    show_requests(&notch, &mut requests);
                }
                notch.invoke_request_shown_changed();
            }
        }
    };
    // Right away too, so a notch started during a game never shows.
    check();
    timer.start(TimerMode::Repeated, FULLSCREEN_CHECK, check);
}

/// Keeps the window's clickable region on the notch's shape, returning the function
/// that updates it. A growing shape gets its room at once, so the morph is never cut
/// off; a shrinking one keeps the old room until the morph has finished.
fn clip_to_shape(notch: &Notch, native: Rc<NotchWindow>) -> Rc<dyn Fn()> {
    let weak = notch.as_weak();
    // Both the size the shape heads to and the size it has now, against its edge: when
    // the notch sticks to another edge, the morph starts from the old size.
    let target = Rc::new(move || {
        let notch = weak.upgrade()?;
        let scale = notch.window().scale_factor();
        let outline = |width, height, reach, depth| {
            Outline::new(
                window_size(&notch),
                slint::LogicalSize::new(width, height),
                reach,
                depth,
                scale,
                Edge::from(notch.get_edge()),
            )
        };
        let heading = outline(
            notch.get_shape_width(),
            notch.get_shape_height(),
            notch.get_target_shoulder_reach(),
            notch.get_target_shoulder(),
        );
        let drawn = outline(
            notch.get_drawn_width(),
            notch.get_drawn_height(),
            notch.get_shoulder_reach(),
            notch.get_shoulder(),
        );
        Some((heading, heading.union(drawn)))
    });
    let applied = Rc::new(Cell::new(None));
    let shrink = Rc::new(Timer::default());
    let weak_repaint = notch.as_weak();
    Rc::new(move || {
        let Some((heading, wanted)) = target() else {
            return;
        };
        let room = applied
            .get()
            .map_or(wanted, |current: Outline| current.union(wanted));
        if applied.get() != Some(room) {
            native.clip_to(room);
            applied.set(Some(room));
            repaint_all(&weak_repaint);
        }
        // Compared with where the shape is heading, not with where it is: a morph that
        // has not moved yet still fills its old room, which must shrink all the same.
        if room == heading {
            shrink.stop();
            return;
        }
        let (native, applied, target) =
            (Rc::clone(&native), Rc::clone(&applied), Rc::clone(&target));
        let weak_repaint = weak_repaint.clone();
        let own = Rc::downgrade(&shrink);
        // Repeats until the morph has ended, however long it takes.
        shrink.start(TimerMode::Repeated, SHRINK_DELAY, move || {
            let Some((heading, wanted)) = target() else {
                return;
            };
            if applied.get() != Some(wanted) {
                native.clip_to(wanted);
                applied.set(Some(wanted));
                repaint_all(&weak_repaint);
            }
            if wanted == heading
                && let Some(timer) = own.upgrade()
            {
                timer.stop();
            }
        });
    })
}

/// Makes Slint repaint the whole window on its next frame. Only changed areas are copied
/// to the screen, and only inside the window region, so after the region grows the area
/// it took in would otherwise show whatever was drawn there before: the black trail.
fn repaint_all(notch: &Weak<Notch>) {
    if let Some(notch) = notch.upgrade() {
        notch.set_repaint_all(!notch.get_repaint_all());
    }
}

/// Installs Ctrl+Alt+P, which moves the keyboard to the notch and back, and Ctrl+Alt+Y/N
/// for permission requests.
/// Request keys are claimed only while a permission card is visible and answer that card.
fn install_shortcuts(notch: &Notch, native: &Rc<NotchWindow>) {
    native.set_panel_shortcut(Config::load().panel_shortcut());
    let weak = notch.as_weak();
    let keyboard = Rc::clone(native);
    native.on_shortcut(move |shortcut| {
        let weak = weak.clone();
        let keyboard = Rc::clone(&keyboard);
        // Answered once the window procedure has returned, not inside it.
        Timer::single_shot(Duration::ZERO, move || {
            if let Some(notch) = weak.upgrade() {
                match shortcut {
                    Shortcut::Allow => notch.invoke_answer(Choice::Allow),
                    Shortcut::Deny => notch.invoke_answer(Choice::Deny),
                    Shortcut::OpenPanel if keyboard.has_keyboard() => {
                        notch.invoke_leave_keyboard();
                    }
                    Shortcut::OpenPanel => {
                        keyboard.activate();
                        notch.invoke_take_keyboard();
                    }
                }
            }
        });
    });

    let weak = notch.as_weak();
    let native = Rc::clone(native);
    notch.on_request_shown_changed(move || {
        let Some(notch) = weak.upgrade() else {
            return;
        };
        let enabled = native.is_visible()
            && notch.get_has_request()
            && notch.get_request_kind() == RequestKind::Permission
            && Config::load().request_shortcuts();
        if enabled {
            native.claim_shortcuts();
        } else {
            native.release_shortcuts();
        }
        notch.set_shortcuts(enabled);
    });
}

/// The notch window's fixed size in logical pixels.
fn window_size(notch: &Notch) -> slint::LogicalSize {
    slint::LogicalSize::new(notch.get_fixed_width(), notch.get_fixed_height())
}

/// The middle of the notch as drawn, on the screen.
fn notch_center(notch: &Notch, edge: Edge) -> POINT {
    let drawn = slint::LogicalSize::new(notch.get_drawn_width(), notch.get_drawn_height());
    let window = notch.window();
    let shape = window::shape_rect(window_size(notch), drawn, window.scale_factor(), edge);
    let (center, position) = (window::center(shape), window.position());
    POINT {
        x: position.x + center.x,
        y: position.y + center.y,
    }
}

/// Tells the notch which edge it sticks to.
fn show_placement(notch: &Notch, placement: &Placement) {
    notch.set_edge(placement.edge.into());
}

/// Lets the user drag the notch anywhere, onto any display. While dragged it floats
/// with the cursor; let go, it glides onto the screen edge nearest the cursor, and that
/// spot is remembered. A double-click sends it back to the middle of the top edge.
fn drag_and_stick(notch: &Notch, placement: &Rc<RefCell<Placement>>, clip: &Rc<dyn Fn()>) {
    // Where the cursor and the window were when the button went down. The drag follows
    // the cursor on screen, so the pill resizing under it does not matter.
    let start: Rc<Cell<Option<(POINT, slint::PhysicalPosition)>>> = Rc::new(Cell::new(None));
    let glide = Rc::new(Timer::default());
    let started = Rc::clone(&start);
    let weak = notch.as_weak();
    notch.on_drag_started(move || {
        let window = weak.upgrade().map(|notch| notch.window().position());
        started.set(window::cursor().zip(window));
    });

    let weak = notch.as_weak();
    let dragging = Rc::clone(&start);
    let caught = Rc::clone(&glide);
    notch.on_dragged(move || {
        let (Some(notch), Some((cursor_start, window_start)), Some(cursor)) =
            (weak.upgrade(), dragging.get(), window::cursor())
        else {
            return;
        };
        if !notch.get_floating() && !window::past_drag_threshold(cursor_start, cursor) {
            return;
        }
        // Picked up mid-glide, it stays in the hand; a mere click lets the glide finish.
        caught.stop();
        window::cancel_move_after_paint();
        notch.set_floating(true);
        notch.window().set_position(slint::PhysicalPosition::new(
            window_start.x + cursor.x - cursor_start.x,
            window_start.y + cursor.y - cursor_start.y,
        ));
    });

    let weak = notch.as_weak();
    let placed = Rc::clone(placement);
    let clipped = Rc::clone(clip);
    let returning = Rc::clone(&glide);
    notch.on_placement_reset(move || {
        if let Some(notch) = weak.upgrade() {
            glide_to(&notch, &placed, &clipped, &returning, Placement::reset);
        }
    });

    let weak = notch.as_weak();
    let placement = Rc::clone(placement);
    let clip = Rc::clone(clip);
    notch.on_drag_ended(move || {
        // A click without a drag leaves the notch where it is.
        let (Some(notch), Some(cursor)) = (weak.upgrade(), window::cursor()) else {
            return;
        };
        if !notch.get_floating() {
            return;
        }
        notch.set_floating(false);
        glide_to(&notch, &placement, &clip, &glide, |placement, size| {
            placement.stick_near(size, cursor)
        });
    });
}

/// Glides the notch from where it is to the spot `place` picks for a window of the size it
/// is given, and remembers that spot.
fn glide_to(
    notch: &Notch,
    placement: &RefCell<Placement>,
    clip: &Rc<dyn Fn()>,
    glide: &Rc<Timer>,
    place: impl FnOnce(&mut Placement, slint::LogicalSize) -> anyhow::Result<slint::PhysicalPosition>,
) {
    let window = notch.window();
    let size = window_size(notch);
    let mut placement = placement.borrow_mut();
    let from_edge = placement.edge;
    // Fails only when Windows reports no display; the notch then stays where it is.
    let Ok(target) = place(&mut placement, size) else {
        return;
    };
    // The pill moves within the window when the edge changes, so shift the window to keep
    // the pill where it is; from there it glides and morphs onto the edge.
    let drawn = slint::LogicalSize::new(notch.get_drawn_width(), notch.get_drawn_height());
    let scale = window.scale_factor();
    let was = window::center(window::shape_rect(size, drawn, scale, from_edge));
    let will_be = window::center(window::shape_rect(size, drawn, scale, placement.edge));
    let position = window.position();
    let from = slint::PhysicalPosition::new(
        position.x + was.x - will_be.x,
        position.y + was.y - will_be.y,
    );
    // Moved once the new layout is painted, so the pill never flashes at the old spot.
    move_after_paint(notch, from);
    show_placement(notch, &placement);
    clip();
    glide_window(notch, glide, from, target);
    // A move to a display with another scale resizes the window a moment later.
    let settled = Rc::clone(clip);
    Timer::single_shot(GLIDE_MAX + MONITOR_MOVE_SETTLE, move || settled());
    let spot = placement.clone();
    // On failure the spot only lasts until the notch restarts.
    let _ = Config::update(|config| {
        config.set_monitor(spot.device);
        config.set_edge(spot.edge);
        config.set_position(spot.position);
    });
}

/// How far past its end a glide overshoots before settling; 1.70 is the classic back ease.
const GLIDE_OVERSHOOT: f32 = 1.2;

/// Back ease-out from 0 to 1, overshooting slightly near the end.
fn back_out(t: f32) -> f32 {
    let u = t - 1.0;
    1.0 + (GLIDE_OVERSHOOT + 1.0) * u.powi(3) + GLIDE_OVERSHOOT * u.powi(2)
}

/// Moves the notch window to `to` right after Slint paints its next frame, so a layout
/// change and the move reach the screen together.
fn move_after_paint(notch: &Notch, to: slint::PhysicalPosition) {
    window::move_after_paint(POINT { x: to.x, y: to.y });
    notch.window().request_redraw();
}

/// How long a glide from `from` to `to` takes: longer the farther it goes, so a long one
/// does not flash across the screen.
fn glide_duration(from: slint::PhysicalPosition, to: slint::PhysicalPosition) -> Duration {
    let distance = f64::from(to.x - from.x).hypot(f64::from(to.y - from.y));
    (GLIDE + GLIDE_PER_PIXEL.mul_f64(distance)).min(GLIDE_MAX)
}

/// Moves the notch window from `from` to `to`, easing out, unless `timer` is stopped or
/// restarted first. With Windows' animations off it jumps there.
fn glide_window(
    notch: &Notch,
    timer: &Rc<Timer>,
    from: slint::PhysicalPosition,
    to: slint::PhysicalPosition,
) {
    if notch.global::<ui::Theme>().get_reduce_motion() {
        timer.stop();
        move_after_paint(notch, to);
        return;
    }
    let weak = notch.as_weak();
    let own = Rc::downgrade(timer);
    let started = Instant::now();
    let duration = glide_duration(from, to);
    timer.start(TimerMode::Repeated, FRAME, move || {
        let progress = (started.elapsed().as_secs_f32() / duration.as_secs_f32()).min(1.0);
        // Back ease-out: quick off the hand, a touch past the edge spot, then settling onto
        // it, so the landing reads as a soft snap. The window region keeps it on screen.
        let eased = back_out(progress);
        // Screen pixels are far inside f32's exact range; rounding to whole ones is intended.
        let step = |from: i32, to: i32| from + ((to - from) as f32 * eased).round() as i32;
        if let Some(notch) = weak.upgrade() {
            let position = slint::PhysicalPosition::new(step(from.x, to.x), step(from.y, to.y));
            move_after_paint(&notch, position);
        }
        if progress >= 1.0
            && let Some(timer) = own.upgrade()
        {
            timer.stop();
        }
    });
}

/// Applies saved settings to the running notch: its display, tucking, the readings it
/// shows and the tracked providers. The usage sources and hook mode read the rest from the
/// config file themselves.
fn apply_settings(
    notch: &Notch,
    usages: &Arc<Mutex<Usages>>,
    status_switch: &Sender<Option<Provider>>,
    placement: &Rc<RefCell<Placement>>,
    clip: &Rc<dyn Fn()>,
    native: &Rc<NotchWindow>,
    history_enabled: &Arc<AtomicBool>,
) -> impl Fn(&Config) + 'static {
    let weak = notch.as_weak();
    let usages = Arc::clone(usages);
    let status_switch = status_switch.clone();
    let placement = Rc::clone(placement);
    let clip = Rc::clone(clip);
    let native = Rc::clone(native);
    let history_enabled = Arc::clone(history_enabled);
    move |config| {
        history_enabled.store(config.usage_history(), Ordering::Relaxed);
        let shown = {
            let mut usages = lock_usages(&usages);
            usages.tracked = config.providers();
            // An untracked provider's last numbers would go stale, so they go.
            usages.latest.retain(|&provider, _| config.tracks(provider));
            usages
                .last_success
                .retain(|&provider, _| config.tracks(provider));
            usages.shown
        };
        let Some(notch) = weak.upgrade() else {
            return;
        };
        native.set_panel_shortcut(config.panel_shortcut());
        show_preferences(&notch, config);
        let next = config.shown_provider();
        if next != shown {
            select_provider(&notch, &usages, &status_switch, next);
        } else {
            show_provider_rings(&notch, &lock_usages(&usages));
        }
        let mut placement = placement.borrow_mut();
        placement.device = config.monitor().map(str::to_owned);
        replace(&notch, &mut placement, &clip);
    }
}

/// Moves the notch to its placement again, after its display or size changed, and
/// re-clips it once Windows has settled the move.
fn replace(notch: &Notch, placement: &mut Placement, clip: &Rc<dyn Fn()>) {
    // Fails only when Windows reports no display; the notch then stays put.
    let _ = placement.apply(notch.window(), window_size(notch));
    show_placement(notch, placement);
    let clip = Rc::clone(clip);
    Timer::single_shot(MONITOR_MOVE_SETTLE, move || clip());
}

/// Keeps the notch in line with Windows' "Show animations", text size, app mode and
/// contrast theme until the returned timer is dropped.
fn follow_system_settings(notch: &Notch, settings: &Rc<RefCell<Option<ui::Settings>>>) -> Timer {
    notch
        .global::<ui::Theme>()
        .set_mono(window::mono_font().into());
    let apply = |notch: &Notch, settings: &RefCell<Option<ui::Settings>>| {
        let light = window::light_theme();
        let theme = notch.global::<ui::Theme>();
        theme.set_light(light);
        theme.set_reduce_motion(!window::animations_enabled());
        theme.set_text_scale(window::text_scale());
        crate::settings::follow_contrast(&notch.global());
        if let Some(settings) = settings.borrow().as_ref() {
            crate::settings::follow_system(settings);
        }
    };
    apply(notch, settings);
    let timer = Timer::default();
    let weak = notch.as_weak();
    let settings = Rc::clone(settings);
    timer.start(TimerMode::Repeated, SYSTEM_SETTINGS_CHECK, move || {
        if let Some(notch) = weak.upgrade() {
            apply(&notch, &settings);
        }
    });
    timer
}

/// Applies the settings the notch reads directly: tucking, which readings show, how long a
/// reply card stays and whether tool requests are allowed automatically.
fn show_preferences(notch: &Notch, config: &Config) {
    notch.set_tuck(config.tuck());
    notch.set_auto_accept(config.auto_accept_tool_requests());
    notch.set_reply_patience(i32::try_from(config.reply_wait_secs()).unwrap_or(i32::MAX));
    notch.set_show_usage(config.shown_provider().is_some());
    notch.set_show_cpu(config.show_cpu());
    notch.set_show_gpu(config.show_gpu());
}

/// Refreshes the CPU, GPU and RAM readings until the returned timer is dropped.
fn start_stats(notch: &Notch) -> Timer {
    let timer = Timer::default();
    let mut load = SystemLoad::new();
    // Without GPU counters the GPU and VRAM stats stay at their placeholders.
    let mut gpu = GpuLoad::open().ok();
    let weak = notch.as_weak();
    timer.start(TimerMode::Repeated, STATS_INTERVAL, move || {
        let Some(notch) = weak.upgrade().filter(|notch| !notch.get_covered()) else {
            return;
        };
        let reading = load.sample();
        notch.set_cpu(reading.cpu);
        notch.set_ram(reading.ram_fraction());
        notch.set_ram_text(system::gigabytes(reading.ram_used_bytes).into());

        // GPU counters are the costlier read, so they rest while the GPU is hidden.
        if let Some(gpu) = gpu.as_mut().filter(|_| notch.get_show_gpu()) {
            let reading = gpu.sample();
            notch.set_gpu(reading.utilization);
            if let Some(used) = reading.vram_used_bytes {
                let total = reading.vram_total_bytes.unwrap_or(0);
                notch.set_vram(system::fraction(used, total));
                notch.set_vram_text(system::gigabytes(used).into());
            }
        }
    });
    timer
}

/// Lists the user's dev servers on the notch, read in the background, since reading
/// their command lines takes a few milliseconds, and stops or opens one on a click.
fn start_servers(notch: &Notch, alert: &Arc<Mutex<Alert>>) {
    let listed: Arc<Mutex<Vec<Server>>> = Arc::default();
    notch.on_server_opened(|port| {
        if let Ok(port) = u16::try_from(port) {
            servers::open(port);
        }
    });
    {
        let listed = Arc::clone(&listed);
        let weak = notch.as_weak();
        notch.on_server_stopped(move |pid| {
            let mut listed = lock_servers(&listed);
            let Some(index) = u32::try_from(pid)
                .ok()
                .and_then(|pid| listed.iter().position(|server| server.pid == pid))
            else {
                return;
            };
            // A server that would not end stays listed, as it still runs.
            if servers::stop(&listed[index])
                && let Some(notch) = weak.upgrade()
            {
                listed.remove(index);
                show_servers(&notch, &listed);
            }
        });
    }
    let weak = notch.as_weak();
    let alert = Arc::clone(alert);
    thread::spawn(move || {
        let mut servers = Servers::new();
        let mut arrivals = Arrivals::default();
        loop {
            let found = servers.scan();
            let new = arrivals.new_among(&found, Instant::now());
            let mut listed = lock_servers(&listed);
            if *listed != found {
                let shown = found.clone();
                let alert = Arc::clone(&alert);
                let set = weak.upgrade_in_event_loop(move |notch| {
                    show_servers(&notch, &shown);
                    for server in &new {
                        show_alert(&notch, &alert, Notice::server_up(server));
                    }
                });
                // Fails only once the event loop has quit, when nothing needs drawing.
                if set.is_err() {
                    return;
                }
                *listed = found;
            }
            drop(listed);
            thread::sleep(SERVERS_INTERVAL);
        }
    });
}

fn lock_servers(listed: &Mutex<Vec<Server>>) -> std::sync::MutexGuard<'_, Vec<Server>> {
    listed.lock().expect("servers lock poisoned")
}

fn show_servers(notch: &Notch, servers: &[Server]) {
    let views: Vec<ui::ServerView> = servers.iter().map(server_view).collect();
    notch.set_servers(ModelRc::new(VecModel::from(views)));
}

fn server_view(server: &Server) -> ui::ServerView {
    let ports: Vec<String> = server.ports.iter().map(u16::to_string).collect();
    let ports = ports.join(", ");
    ui::ServerView {
        // Windows' process ids fit; one that did not would stop nothing.
        pid: i32::try_from(server.pid).unwrap_or(-1),
        port: server.ports.first().map_or(0, |&port| i32::from(port)),
        address: format!("localhost:{ports}").into(),
        detail: server_text(&server.name, &server.project).into(),
    }
}

/// "Vite in shop-api", or "Vite" when the folder is unknown. A dotted name, such as the
/// module "http.server", keeps its small letters.
fn server_text(name: &str, project: &str) -> String {
    let mut text = name.to_owned();
    if !name.contains('.')
        && let Some(first) = text.get_mut(..1)
    {
        first.make_ascii_uppercase();
    }
    if !project.is_empty() {
        text.push_str(" in ");
        text.push_str(project);
    }
    text
}

/// The latest good usage reading of each provider, which one the notch shows, which
/// ones are tracked, and whose limit ran out.
#[derive(Debug)]
struct Usages {
    /// `None` when no provider is tracked.
    shown: Option<Provider>,
    tracked: Vec<Provider>,
    latest: HashMap<Provider, Usage>,
    last_success: HashMap<Provider, Instant>,
    last_attempt: HashMap<Provider, (bool, Instant)>,
    status_check: HashMap<Provider, (Option<Health>, Instant)>,
    ran_out: RanOut,
}

impl Usages {
    fn new(shown: Option<Provider>, tracked: Vec<Provider>) -> Self {
        Self {
            shown,
            tracked,
            latest: HashMap::new(),
            last_success: HashMap::new(),
            last_attempt: HashMap::new(),
            status_check: HashMap::new(),
            ran_out: RanOut::default(),
        }
    }
}

fn lock_usages(usages: &Mutex<Usages>) -> std::sync::MutexGuard<'_, Usages> {
    usages.lock().expect("usages lock poisoned")
}

/// Polls every tracked provider's usage in the background and keeps the notch showing
/// the selected one. A provider whose source cannot start shows as "no data".
fn start_usage(
    notch: &Notch,
    usages: &Arc<Mutex<Usages>>,
    alert: &Arc<Mutex<Alert>>,
    sessions: &Arc<Mutex<Sessions>>,
    history: &Arc<Mutex<UsageHistory>>,
    history_enabled: &Arc<AtomicBool>,
) {
    let weak = notch.as_weak();
    let tracked = {
        let usages = Arc::clone(usages);
        move |provider| lock_usages(&usages).tracked.contains(&provider)
    };
    let usages = Arc::clone(usages);
    let alert = Arc::clone(alert);
    let sessions = Arc::clone(sessions);
    let history = Arc::clone(history);
    let history_enabled = Arc::clone(history_enabled);
    let notify = move |reading: Reading| {
        if history_enabled.load(Ordering::Relaxed)
            && let Ok(usage) = &reading.usage
        {
            history
                .lock()
                .expect("history lock poisoned")
                .record(reading.provider, usage);
        }
        let usages = Arc::clone(&usages);
        let alert = Arc::clone(&alert);
        let sessions = Arc::clone(&sessions);
        // Fails only once the event loop has quit, when nothing needs drawing.
        let _ = weak.upgrade_in_event_loop(move |notch| {
            let mut usages = lock_usages(&usages);
            // A read that was under way when its provider was unchecked.
            if !usages.tracked.contains(&reading.provider) {
                return;
            }
            let succeeded = reading.usage.is_ok();
            usages
                .last_attempt
                .insert(reading.provider, (succeeded, Instant::now()));
            // A failed read drops the old numbers instead of leaving them up as current.
            match reading.usage {
                Ok(usage) => {
                    if usages.ran_out.is_back(reading.provider, &usage) {
                        let session = lock_sessions(&sessions)
                            .latest_ancestors(reading.provider)
                            .filter(|ancestors| process::has_window(ancestors))
                            .map(<[u32]>::to_vec)
                            .unwrap_or_default();
                        let notice = Notice::limit_back(reading.provider, &usage, session);
                        show_alert(&notch, &alert, notice);
                    }
                    // Numbers kept from an earlier answer are as old as that answer.
                    let age = usage.read_at.and_then(|at| (Utc::now() - at).to_std().ok());
                    let read = Instant::now()
                        .checked_sub(age.unwrap_or_default())
                        .unwrap_or_else(Instant::now);
                    usages.latest.insert(reading.provider, usage);
                    usages.last_success.insert(reading.provider, read);
                }
                Err(_) => {
                    usages.latest.remove(&reading.provider);
                }
            }
            show_provider_rings(&notch, &usages);
            if Some(reading.provider) == usages.shown {
                show_usage(
                    &notch,
                    reading.provider,
                    usages.latest.get(&reading.provider),
                    usages.last_success.get(&reading.provider).copied(),
                );
            }
        });
    };
    if let Ok(source) = Claude::try_new() {
        usage::spawn(source, CLAUDE_INTERVAL, tracked.clone(), notify.clone());
    }
    if let Ok(source) = Codex::try_new() {
        usage::spawn(source, CLI_LOG_INTERVAL, tracked.clone(), notify.clone());
    }
    if let Ok(source) = Gemini::try_new() {
        usage::spawn(source, CLI_LOG_INTERVAL, tracked, notify);
    }
}

/// Advances the shown provider's freshness label without re-reading usage sources.
fn start_usage_freshness(
    notch: &Notch,
    usages: &Arc<Mutex<Usages>>,
    settings: &Rc<RefCell<Option<ui::Settings>>>,
    history: &Arc<Mutex<UsageHistory>>,
    history_enabled: &Arc<AtomicBool>,
) -> Timer {
    let timer = Timer::default();
    let weak = notch.as_weak();
    let usages = Arc::clone(usages);
    let settings = Rc::clone(settings);
    let history = Arc::clone(history);
    let history_enabled = Arc::clone(history_enabled);
    timer.start(TimerMode::Repeated, USAGE_FRESHNESS_INTERVAL, move || {
        let Some(notch) = weak.upgrade() else {
            return;
        };
        let usages = lock_usages(&usages);
        let mut history = history.lock().expect("history lock poisoned");
        history.prune();
        settings::refresh_connections(
            &settings,
            connection_rows(&usages, &history, history_enabled.load(Ordering::Relaxed)),
        );
        if let Some(provider) = usages.shown {
            set_usage_freshness(
                &notch,
                provider,
                usages.last_success.get(&provider).copied(),
            );
        } else {
            notch.set_usage_freshness("".into());
        }
    });
    timer
}

/// Checks the shown provider's status page in the background and shows incidents on
/// the notch. Returns where to send the provider whenever the selection changes.
fn start_status(notch: &Notch, usages: &Arc<Mutex<Usages>>) -> Sender<Option<Provider>> {
    let weak = notch.as_weak();
    let usages = Arc::clone(usages);
    let shown = lock_usages(&usages).shown;
    status::spawn(shown, move |provider, health| {
        let usages = Arc::clone(&usages);
        // Fails only once the event loop has quit, when nothing needs drawing.
        let _ = weak.upgrade_in_event_loop(move |notch| {
            let mut usages = lock_usages(&usages);
            usages
                .status_check
                .insert(provider, (health.as_ref().ok().copied(), Instant::now()));
            // A status that arrives after a switch belongs to the old provider.
            if usages.shown == Some(provider) {
                notch.set_status(health.map_or(ui::Health::Unknown, ui::Health::from));
            }
        });
    })
}

/// The usage reader and provider status page for each provider, with local freshness.
fn connection_rows(
    usages: &Usages,
    history: &UsageHistory,
    history_enabled: bool,
) -> Vec<ui::ConnectionInfo> {
    Provider::ALL
        .into_iter()
        .map(|provider| {
            let usage = if !usages.tracked.contains(&provider) {
                "Not tracked".to_owned()
            } else if let Some((false, checked)) = usages.last_attempt.get(&provider) {
                format!(
                    "Unavailable · check failed {}",
                    format_usage_age(checked.elapsed())
                )
            } else if let Some(usage) = usages.latest.get(&provider) {
                let source = usage.via.unwrap_or(match provider {
                    Provider::Claude if usage.estimated => "Claude Code logs",
                    Provider::Claude => "Claude usage API",
                    Provider::ChatGpt => "Codex CLI",
                    Provider::Gemini => "Gemini CLI",
                });
                let estimated = if usage.estimated { " · estimated" } else { "" };
                let checked = usages
                    .last_attempt
                    .get(&provider)
                    .map(|(_, at)| format_usage_age(at.elapsed()))
                    .unwrap_or_else(|| "unknown".to_owned());
                let failed = usage
                    .failed
                    .as_deref()
                    .map_or_else(String::new, |why| format!(" · no new limits: {why}"));
                format!("{source}{estimated} · checked {checked}{failed}")
            } else {
                "Waiting for the first reading".to_owned()
            };

            let service = if !usages.tracked.contains(&provider) {
                "Not checked · provider is not tracked".to_owned()
            } else if let Some((health, checked)) = usages.status_check.get(&provider) {
                let label = match health {
                    Some(Health::Operational) => "Operational",
                    Some(Health::Degraded) => "Degraded",
                    Some(Health::Down) => "Outage reported",
                    None => "Status page unavailable",
                };
                format!("{label} · checked {}", format_usage_age(checked.elapsed()))
            } else if usages.shown == Some(provider) {
                "Checking provider status".to_owned()
            } else {
                "Not checked · select this provider".to_owned()
            };

            let summary = history.summary(provider);
            let history_text = if !summary.available {
                "Unavailable · local history could not be read or written".to_owned()
            } else if !history_enabled {
                if summary.count == 0 {
                    "Off".to_owned()
                } else {
                    format!("Paused · {} readings / 24h", summary.count)
                }
            } else if summary.count == 0 {
                "Recording · waiting for first reading".to_owned()
            } else {
                let peak = summary.peak_percent.map_or_else(
                    || "usage unavailable".to_owned(),
                    |value| format!("peak {value}%"),
                );
                let latest = summary.latest_at.map_or_else(
                    || "latest time unknown".to_owned(),
                    |at| {
                        let age = Utc::now().timestamp().saturating_sub(at).max(0) as u64;
                        format_usage_age(Duration::from_secs(age))
                    },
                );
                format!(
                    "Recording · {} readings / 24h · {peak} · latest {latest}",
                    summary.count
                )
            };

            ui::ConnectionInfo {
                provider: provider.name().into(),
                usage: usage.into(),
                service: service.into(),
                history: history_text.into(),
            }
        })
        .collect()
}

/// Shows `provider` on the notch from now on, and remembers the choice in the config.
/// `None`, when no provider is tracked, keeps the old choice for when one is again.
fn select_provider(
    notch: &Notch,
    usages: &Mutex<Usages>,
    status_switch: &Sender<Option<Provider>>,
    provider: Option<Provider>,
) {
    let mut usages = lock_usages(usages);
    usages.shown = provider;
    show_provider_rings(notch, &usages);
    notch.set_status(ui::Health::Unknown);
    // Fails only if the status thread is gone, which leaves the status unknown.
    let _ = status_switch.send(provider);
    let Some(provider) = provider else {
        return;
    };
    show_usage(
        notch,
        provider,
        usages.latest.get(&provider),
        usages.last_success.get(&provider).copied(),
    );
    // On failure the choice only lasts until the notch restarts.
    let _ = Config::update(|config| config.set_provider(provider));
}

/// What the pill and a provider's ring say: "85%", or "Ready" when the limit's window has
/// not opened, so 0% does not pass for a failed read; `None` when the share is unknown.
fn short_text(usage: Option<&Usage>) -> Option<String> {
    let usage = usage?;
    if usage::not_started(usage.used, usage.resets_at) {
        return Some("Ready".to_owned());
    }
    usage.used.map(|used| format!("{:.0}%", used * 100.0))
}

/// Each tracked provider's ring for the hover panel, in their tracked order.
fn provider_rings(usages: &Usages) -> Vec<ui::ProviderRing> {
    usages
        .tracked
        .iter()
        .map(|&provider| {
            let latest = usages.latest.get(&provider);
            ui::ProviderRing {
                provider: provider.into(),
                name: provider.name().into(),
                fraction: latest.and_then(|usage| usage.used).unwrap_or(-1.0),
                short: short_text(latest).unwrap_or_else(|| "-".to_owned()).into(),
                selected: usages.shown == Some(provider),
            }
        })
        .collect()
}

fn show_provider_rings(notch: &Notch, usages: &Usages) {
    let rings = provider_rings(usages);
    notch.set_provider_rings(ModelRc::new(VecModel::from(rings)));
}

/// The name of the one limit a source knows when it reports no list of them: Claude's
/// 5-hour session from the local logs, the Codex plan, and Gemini CLI's day.
fn window_label(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Current session",
        Provider::ChatGpt => "Plan limit",
        Provider::Gemini => "Today",
    }
}

/// The limits the hover panel lists: every one the provider reported, or the one the
/// pill follows when the source knows no others. Without a reading, one empty limit.
fn panel_limits(provider: Provider, usage: Option<&Usage>) -> Vec<usage::Limit> {
    match usage {
        Some(usage) if !usage.limits.is_empty() => usage.limits.clone(),
        _ => vec![usage::Limit {
            group: None,
            name: window_label(provider).to_owned(),
            used: usage.and_then(|usage| usage.used).unwrap_or(-1.0),
            resets_at: usage.and_then(|usage| usage.resets_at),
            window: None,
        }],
    }
}

/// The panel's lines: each model group's title on a line of its own, then its limits two
/// at a time.
fn limit_lines(
    limits: &[usage::Limit],
    no_data: bool,
    now: &DateTime<Local>,
    clock: usage::Clock,
) -> Vec<ui::LimitLine> {
    let view = |limit: &usage::Limit| {
        // A window not opened yet has its whole allowance and no reset to count down to.
        let not_started = !no_data && usage::not_started(Some(limit.used), limit.resets_at);
        // What is left goes unsaid, so when it starts has the whole line.
        let (used_text, left_text) = if not_started {
            ("Not started".to_owned(), String::new())
        } else {
            limit_texts(limit.used, no_data)
        };
        let reset = if not_started {
            "Starts with your next message".to_owned()
        } else {
            limit
                .resets_at
                .map(|at| usage::reset_label(at.with_timezone(&Local), now, clock))
                .unwrap_or_default()
        };
        let (elapsed, elapsed_text) = limit.elapsed(now.to_utc()).unwrap_or_default();
        ui::LimitView {
            name: limit.name.as_str().into(),
            used: limit.used,
            reset: reset.into(),
            used_text: used_text.into(),
            left_text: left_text.into(),
            elapsed,
            elapsed_text: elapsed_text.into(),
        }
    };
    let mut lines = Vec::new();
    for group in limits.chunk_by(|a, b| a.group == b.group) {
        if let Some(title) = &group[0].group {
            lines.push(ui::LimitLine {
                title: title.as_str().into(),
                ..ui::LimitLine::default()
            });
        }
        for chunk in group.chunks(2) {
            lines.push(ui::LimitLine {
                left: view(&chunk[0]),
                right: chunk.get(1).map(view).unwrap_or_default(),
                paired: chunk.len() > 1,
                ..ui::LimitLine::default()
            });
        }
    }
    lines
}

/// "23% used" and "77% left", or nothing used and why the share is missing.
fn limit_texts(used: f32, no_data: bool) -> (String, String) {
    if no_data {
        return (String::new(), "No data".to_owned());
    }
    if used < 0.0 {
        return (String::new(), "Share unknown".to_owned());
    }
    // A share in 0..=1, so the percentage fits easily; rounding is intended.
    let used = (used * 100.0).round().clamp(0.0, 100.0) as u32;
    (format!("{used}% used"), format!("{}% left", 100 - used))
}

fn lock_sessions(sessions: &Mutex<Sessions>) -> std::sync::MutexGuard<'_, Sessions> {
    sessions.lock().expect("sessions lock poisoned")
}

/// "Session 0%, week 62%", or "5-hour 0%, week 62%": the limits that hold up all work.
fn main_shares_text(usage: &Usage) -> String {
    let short = |name: &str| match name.split(' ').next().unwrap_or(name) {
        "Current" => "session".to_owned(),
        "Weekly" => "week".to_owned(),
        "Monthly" => "month".to_owned(),
        first => first.to_lowercase(),
    };
    let shares = usage.main_shares();
    let shares: Vec<String> = shares
        .iter()
        .map(|&(name, used)| format!("{} {:.0}%", short(name), used * 100.0))
        .collect();
    let mut text = shares.join(", ");
    // Names are ASCII, so the first letter is one byte.
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    text
}

/// Puts a provider's usage on the notch, or "no data" when there is no good reading.
/// The pill shows one share; the hover panel lists every limit, with tokens and burn
/// rate when the source counts them.
fn show_usage(
    notch: &Notch,
    provider: Provider,
    usage: Option<&Usage>,
    last_success: Option<Instant>,
) {
    notch.set_usage_provider(provider.into());
    set_usage_freshness(notch, provider, last_success);
    let limits = panel_limits(provider, usage);
    let (now, clock) = (Local::now(), window::clock());
    let lines = limit_lines(&limits, usage.is_none(), &now, clock);
    notch.set_limit_lines(ModelRc::new(VecModel::from(lines)));
    let Some(usage) = usage else {
        notch.set_usage_fraction(-1.0);
        // An unknown share leaves the pill's reading out rather than showing a dash.
        notch.set_usage_short("".into());
        notch.set_usage_tokens("".into());
        notch.set_usage_rate("".into());
        notch.set_usage_via("".into());
        notch.set_usage_estimated(false);
        return;
    };
    notch.set_usage_fraction(usage.used.unwrap_or(-1.0));
    notch.set_usage_short(short_text(Some(usage)).unwrap_or_default().into());
    let via = usage.via.map(|via| format!("via {via}"));
    notch.set_usage_via(via.unwrap_or_default().into());

    let tokens = usage
        .tokens
        .map(|tokens| format!("{} tokens", usage::compact(tokens)));
    // Float to integer casts saturate; display only.
    let rate = usage
        .burn_rate
        .map(|rate| format!("{}/min", usage::compact(rate.round() as u64)));
    notch.set_usage_tokens(tokens.unwrap_or_default().into());
    notch.set_usage_rate(rate.unwrap_or_default().into());
    notch.set_usage_estimated(usage.estimated);
}

/// Shows the last successful read age and calls it stale after two polling intervals.
fn set_usage_freshness(notch: &Notch, provider: Provider, last_success: Option<Instant>) {
    let Some(last_success) = last_success else {
        notch.set_usage_freshness("".into());
        return;
    };
    let age = last_success.elapsed();
    let interval = if provider == Provider::Claude {
        usage::CLAUDE_ACCOUNT_INTERVAL
    } else {
        CLI_LOG_INTERVAL
    };
    let stale_after = interval.saturating_mul(2);
    let age_text = format_usage_age(age);
    let text = if age >= stale_after {
        format!("Stale, last read {age_text}")
    } else {
        format!("Updated {age_text}")
    };
    notch.set_usage_freshness(text.into());
}

/// Formats an elapsed usage age compactly enough for the narrow upright panel.
fn format_usage_age(age: Duration) -> String {
    let seconds = age.as_secs();
    if seconds < 5 {
        "just now".to_owned()
    } else if seconds < 60 {
        format!("{seconds}s ago")
    } else if seconds < 3_600 {
        format!("{}m ago", seconds / 60)
    } else if seconds < 86_400 {
        format!("{}h ago", seconds / 3_600)
    } else {
        format!("{}d ago", seconds / 86_400)
    }
}

/// Accepts hook connections and reacts to their events on the notch. Returns the
/// timer that releases keep-awake for silent sessions; it runs until dropped.
fn serve_hooks(
    notch: &Notch,
    listener: Listener,
    requests: &Arc<Mutex<Requests>>,
    alert: &Arc<Mutex<Alert>>,
    sessions: &Arc<Mutex<Sessions>>,
) -> Timer {
    // Only ever locked on the UI thread, which owns the Windows power request.
    let awake = Arc::new(Mutex::new(KeepAwake::default()));

    let weak = notch.as_weak();
    let decided = Arc::clone(requests);
    let outcome = Arc::clone(alert);
    notch.on_decide(move |id, choice| {
        let Some(notch) = weak.upgrade() else {
            return;
        };
        let id = RequestId::from_ui(id);
        let mut requests = decided.lock().expect("requests lock poisoned");
        let front = requests.front().filter(|front| front.id == id);
        let answer = front.and_then(|front| Notice::answer(choice, &front.request));
        let decided = requests.decide(id, Decision::from(choice));
        show_requests(&notch, &mut requests);
        // The next card, or an alert that waited under this one, says more.
        if let Some(answer) = answer
            && decided
            && requests.front().is_none()
            && !notch.get_alert_active()
        {
            show_alert(&notch, &outcome, answer);
        }
    });

    let weak = notch.as_weak();
    let picked = Arc::clone(requests);
    notch.on_option_picked(move |id, option| {
        if let (Some(notch), Ok(option)) = (weak.upgrade(), usize::try_from(option)) {
            answer_question(&notch, &picked, RequestId::from_ui(id), Some(option));
        }
    });
    let weak = notch.as_weak();
    let confirmed = Arc::clone(requests);
    notch.on_question_confirmed(move |id| {
        if let Some(notch) = weak.upgrade() {
            answer_question(&notch, &confirmed, RequestId::from_ui(id), None);
        }
    });

    let weak = notch.as_weak();
    let planned = Arc::clone(requests);
    notch.on_step_toggled(move |id, step| {
        let (Some(notch), Ok(step)) = (weak.upgrade(), usize::try_from(step)) else {
            return;
        };
        let mut requests = planned.lock().expect("requests lock poisoned");
        if let Some(plan) = requests.plan_mut(RequestId::from_ui(id)) {
            plan.toggle(step);
        }
        show_requests(&notch, &mut requests);
    });
    let weak = notch.as_weak();
    let planned = Arc::clone(requests);
    notch.on_plan_answered(move |id| {
        let Some(notch) = weak.upgrade() else {
            return;
        };
        let id = RequestId::from_ui(id);
        let mut requests = planned.lock().expect("requests lock poisoned");
        if let Some(answer) = requests.plan_mut(id).map(|plan| plan.answer()) {
            requests.decide(id, answer);
        }
        show_requests(&notch, &mut requests);
    });

    let weak = notch.as_weak();
    let replied = Arc::clone(requests);
    let working = Arc::clone(&awake);
    let replied_to = Arc::clone(sessions);
    notch.on_reply_sent(move |id, text| {
        let message = text.trim();
        let Some(notch) = weak.upgrade().filter(|_| !message.is_empty()) else {
            return;
        };
        let id = RequestId::from_ui(id);
        let mut requests = replied.lock().expect("requests lock poisoned");
        let session_id = requests
            .front()
            .filter(|front| front.id == id)
            .map(|front| front.request.session_id.clone());
        let decision = Decision::Replied {
            message: message.to_owned(),
        };
        if requests.decide(id, decision)
            && let Some(session_id) = session_id
        {
            // Claude goes back to work on the reply, with no prompt event to say so.
            let mut awake = lock_awake(&working);
            let now = Instant::now();
            lock_sessions(&replied_to).replied(&session_id, now);
            awake.started(session_id, None, now);
            show_activity(&notch, &awake, &replied_to);
        }
        show_requests(&notch, &mut requests);
    });
    let weak = notch.as_weak();
    let opened = Arc::clone(requests);
    notch.on_reply_opened(move |id| {
        let Some(notch) = weak.upgrade() else {
            return;
        };
        let mut requests = opened.lock().expect("requests lock poisoned");
        let ancestors = match requests.front() {
            Some(front) if front.id == RequestId::from_ui(id) => front.request.ancestors.clone(),
            _ => Vec::new(),
        };
        requests.decide(RequestId::from_ui(id), Decision::AskInApp);
        show_requests(&notch, &mut requests);
        drop(requests);
        process::focus_first_window(&ancestors);
    });

    let clicked = Arc::clone(alert);
    let weak = notch.as_weak();
    notch.on_alert_clicked(move || {
        let ancestors = mem::take(&mut lock_alert(&clicked).ancestors);
        if let Some(notch) = weak.upgrade() {
            notch.set_alert_active(false);
        }
        process::focus_first_window(&ancestors);
    });

    let weak = notch.as_weak();
    let running = Arc::clone(&awake);
    let opened = Arc::clone(sessions);
    notch.on_session_opened(move |id| {
        let ancestors = lock_sessions(&opened).ancestors(&id).to_vec();
        if process::has_window(&ancestors) {
            process::focus_first_window(&ancestors);
        } else if let Some(notch) = weak.upgrade() {
            // Its window is gone, so the session is too. A hook brings it back if not.
            lock_sessions(&opened).forget(&id);
            show_activity(&notch, &lock_awake(&running), &opened);
        }
    });

    let awake_check = Timer::default();
    let expiring = Arc::clone(&awake);
    let timed = Arc::clone(sessions);
    let waiting = Arc::clone(requests);
    let resuming = Arc::clone(alert);
    let weak = notch.as_weak();
    awake_check.start(TimerMode::Repeated, AWAKE_CHECK, move || {
        let mut awake = lock_awake(&expiring);
        let now = Instant::now();
        // ponytail: reads a transcript's last 64 KB per working session every tick on the
        // UI thread; check only when the file grew if that ever stalls the notch.
        awake.end_interrupted(now, transcript::interrupted_ago);
        awake.expire(now);
        if let Some(notch) = weak.upgrade() {
            show_activity(&notch, &awake, &timed);
            notch.set_paused(lock_alert(&resuming).pause_left(now).is_some());
            if let Some(front) = waiting.lock().expect("requests lock poisoned").front() {
                show_time_left(&notch, front);
            }
        }
    });

    let weak = notch.as_weak();
    let shown = Arc::clone(requests);
    let alert = Arc::clone(alert);
    let sessions = Arc::clone(sessions);
    server::spawn(listener, Arc::clone(requests), move |update| {
        match &update {
            Update::Session(event) => lock_sessions(&sessions).take(event, Instant::now()),
            Update::GoesOn {
                session_id,
                resets_at,
            } => lock_sessions(&sessions).goes_on(session_id, *resets_at),
            Update::ShowPanel | Update::Requests => {}
        }
        let sessions = Arc::clone(&sessions);
        let requests = Arc::clone(&shown);
        let alert = Arc::clone(&alert);
        let awake = Arc::clone(&awake);
        // Fails only once the event loop has quit, when nothing needs drawing.
        let _ = weak.upgrade_in_event_loop(move |notch| match update {
            Update::ShowPanel => {
                if !window::fullscreen_app_in_front() {
                    notch.invoke_pin_panel();
                }
            }
            Update::Requests => {
                let mut requests = requests.lock().expect("requests lock poisoned");
                let hidden = lock_alert(&alert).hidden;
                // A finished turn is news, not a request, so a pause lets Claude stop
                // without a card.
                if notch.get_paused() {
                    let shown = RequestId::from_ui(notch.get_request_id());
                    requests.settle_replies(notch.get_has_request().then_some(shown));
                }
                if hidden {
                    hand_back_unseen(&notch, &mut requests, &alert);
                }
                show_requests(&notch, &mut requests);
            }
            Update::Session(Event::TaskDone { origin, .. }) => {
                let mut awake = lock_awake(&awake);
                awake.stopped(&origin.session_id, Instant::now());
                show_activity(&notch, &awake, &sessions);
                // The reply card says it is done; behind a fullscreen app nobody can
                // reply, so the agent stops at once and a toast says so instead.
                let hidden = lock_alert(&alert).hidden;
                if hidden {
                    let mut requests = requests.lock().expect("requests lock poisoned");
                    requests.settle_session(&origin.session_id);
                    show_requests(&notch, &mut requests);
                    let notice = Notice::session(
                        AlertKind::Done,
                        origin.agent.into(),
                        origin.project,
                        origin.ancestors,
                    );
                    show_alert(&notch, &alert, notice);
                }
            }
            Update::Session(Event::NeedsInput { origin, .. }) => {
                let mut awake = lock_awake(&awake);
                awake.needs_input(&origin.session_id, Instant::now());
                show_activity(&notch, &awake, &sessions);
                let notice = Notice::session(
                    AlertKind::NeedsInput,
                    origin.agent.into(),
                    origin.project,
                    origin.ancestors,
                );
                show_alert(&notch, &alert, notice);
            }
            Update::Session(Event::PromptSubmitted { origin }) => {
                let mut awake = lock_awake(&awake);
                awake.started(origin.session_id, origin.transcript, Instant::now());
                show_activity(&notch, &awake, &sessions);
            }
            Update::Session(
                Event::ToolStarted { origin, .. } | Event::ToolSettled { origin, .. },
            ) => {
                let mut awake = lock_awake(&awake);
                awake.active(&origin.session_id, origin.transcript, Instant::now());
                show_activity(&notch, &awake, &sessions);
            }
            Update::Session(
                Event::SessionEnded { origin }
                | Event::Interrupted { origin }
                | Event::LimitReached { origin },
            ) => {
                let mut awake = lock_awake(&awake);
                awake.stopped(&origin.session_id, Instant::now());
                show_activity(&notch, &awake, &sessions);
            }
            Update::GoesOn { .. } => show_activity(&notch, &lock_awake(&awake), &sessions),
            // The server turns these into `Update::Requests`.
            Update::Session(
                Event::PermissionRequest { .. }
                | Event::Question { .. }
                | Event::Plan { .. }
                | Event::ShowPanel,
            ) => {}
        });
    });
    awake_check
}

fn lock_awake(awake: &Mutex<KeepAwake>) -> std::sync::MutexGuard<'_, KeepAwake> {
    awake.lock().expect("keep-awake lock poisoned")
}

/// Shows how long Claude has been working on the idle notch, or nothing while it rests,
/// whether a session waits on the user, and what each session is at. Each time Claude
/// starts, the notch picks a new spinner verb, which it says between tools. Of several
/// sessions at work, the notch says what the one whose time it shows is doing. The mark,
/// the verb and the time are Claude's, so other agents at work show only in the list.
fn show_activity(notch: &Notch, awake: &KeepAwake, all: &Mutex<Sessions>) {
    let now = Instant::now();
    let all = lock_sessions(all);
    let at_work = awake.at_work(now, |id| all.provider(id) == Some(Provider::Claude));
    let (sessions, time, clock) = at_work.map_or_else(Default::default, |at_work| {
        let time = at_work.time;
        (at_work.sessions, working_time(time), working_clock(time))
    });
    if notch.get_activity().is_empty() && !time.is_empty() {
        notch.set_activity_verb(spinner::random_verb().into());
    }
    notch.set_activity_widest(widest_digits(&time).into());
    notch.set_activity_clock_widest(widest_digits(&clock).into());
    notch.set_activity_clock(clock.into());
    notch.set_activity(time.into());
    notch.set_activity_sessions(i32::try_from(sessions).unwrap_or(i32::MAX));
    notch.set_waiting(awake.any_waiting());
    let tool = at_work.and_then(|at_work| all.tool(at_work.longest));
    let (status, command) = tool.map_or_else(
        || (notch.get_activity_verb(), SharedString::default()),
        |tool| (tool.activity.as_str().into(), tool.command.as_str().into()),
    );
    notch.set_activity_status(status);
    notch.set_activity_command(command);
    show_sessions(notch, &all.listed(awake, now));
}

/// `shown` with `views` put into its rows one by one. A row that changes so keeps its place
/// on screen, with the pointer's light and the keyboard on it.
fn updated_rows<T: Clone + PartialEq + 'static>(shown: ModelRc<T>, views: Vec<T>) -> ModelRc<T> {
    let Some(model) = shown.as_any().downcast_ref::<VecModel<T>>() else {
        // Slint starts with an empty model of its own.
        return ModelRc::new(VecModel::from(views));
    };
    while model.row_count() > views.len() {
        model.remove(model.row_count() - 1);
    }
    for (row, view) in views.into_iter().enumerate() {
        match model.row_data(row) {
            Some(old) if old == view => {}
            Some(_) => model.set_row_data(row, view),
            None => model.push(view),
        }
    }
    shown
}

/// Lists `sessions` in the panel.
fn show_sessions(notch: &Notch, sessions: &[Listed]) {
    let running = sessions
        .iter()
        .filter(|session| matches!(session.status, Status::Working | Status::Waiting))
        .count();
    notch.set_sessions_running(i32::try_from(running).unwrap_or(i32::MAX));

    let views = sessions.iter().map(session_view).collect();
    notch.set_sessions(updated_rows(notch.get_sessions(), views));
}

fn session_view(session: &Listed) -> ui::SessionView {
    let (status, doing) = match session.status {
        Status::Working => (SessionStatus::Working, session.doing.into()),
        Status::Waiting => (SessionStatus::Waiting, "Needs your input".into()),
        Status::Finished => (SessionStatus::Finished, "Finished".into()),
        Status::Stopped => (SessionStatus::Stopped, "Interrupted".into()),
        // Also said of a server that was only busy, which the same hook reports.
        Status::Limited(None) => (SessionStatus::Stopped, "Stopped by a limit".into()),
        Status::Limited(Some(resets_at)) => {
            let resets_at = resets_at.with_timezone(&Local);
            let time = usage::reset_time(resets_at, &Local::now(), window::clock());
            let goes_on = slint::format!("Limit reached, continues after {time}");
            (SessionStatus::Stopped, goes_on)
        }
    };
    let time = match session.status {
        Status::Working | Status::Waiting => short_time(session.time),
        Status::Finished | Status::Stopped | Status::Limited(_) => format_usage_age(session.time),
    };
    ui::SessionView {
        id: session.id.into(),
        provider: session.provider.into(),
        project: session.project.into(),
        status,
        doing,
        time: time.into(),
        opens: session.has_process,
    }
}

/// "45s", "3m" or "1h 05m": how long a session has been at it, without the seconds that
/// would tick on every row of the list.
fn short_time(elapsed: Duration) -> String {
    let minutes = elapsed.as_secs() / 60;
    match minutes {
        0 => format!("{}s", elapsed.as_secs()),
        1..60 => format!("{minutes}m"),
        _ => format!("{}h {:02}m", minutes / 60, minutes % 60),
    }
}

/// "45s", "3m 07s" or "1h 05m 12s": how long a session has worked, to the second.
fn working_time(elapsed: Duration) -> String {
    let secs = elapsed.as_secs();
    let (hours, minutes, secs) = (secs / 3600, secs / 60 % 60, secs % 60);
    match (hours, minutes) {
        (0, 0) => format!("{secs}s"),
        (0, _) => format!("{minutes}m {secs:02}s"),
        _ => format!("{hours}h {minutes:02}m {secs:02}s"),
    }
}

/// "0:45", "3:07" or "1h05": [`working_time`] short enough for one line of the narrow tab
/// on a side edge, which has no room for the seconds past an hour.
fn working_clock(elapsed: Duration) -> String {
    let secs = elapsed.as_secs();
    let (hours, minutes, secs) = (secs / 3600, secs / 60 % 60, secs % 60);
    if hours == 0 {
        format!("{minutes}:{secs:02}")
    } else {
        format!("{hours}h{minutes:02}")
    }
}

/// `time` with every digit made a "4", Inter's widest, so a label sized to it keeps the
/// pill still as the seconds tick; Inter's digits differ in width.
fn widest_digits(time: &str) -> String {
    time.chars()
        .map(|c| if c.is_ascii_digit() { '4' } else { c })
        .collect()
}

/// The alert on screen: which one it is, and the session a click focuses, if any.
#[derive(Debug, Default)]
struct Alert {
    /// Bumped per alert, so an old alert's timer cannot hide a newer one.
    serial: u64,
    ancestors: Vec<u32>,
    /// The notch hides behind a fullscreen app, so alerts go to toasts instead.
    hidden: bool,
    /// The user paused alerts until then.
    // ponytail: kept in memory only, so a restart ends the pause; store it in the config
    // if an hour ever has to outlive one.
    paused_until: Option<Instant>,
}

impl Alert {
    /// How long alerts stay paused, or `None` when they are not.
    fn pause_left(&self, now: Instant) -> Option<Duration> {
        self.paused_until?
            .checked_duration_since(now)
            .filter(|left| !left.is_zero())
    }
}

fn lock_alert(alert: &Mutex<Alert>) -> std::sync::MutexGuard<'_, Alert> {
    alert.lock().expect("alert lock poisoned")
}

/// What an alert says, and what a click on it opens.
#[derive(Debug)]
struct Notice {
    kind: AlertKind,
    provider: Provider,
    /// All of it as one sentence, for a toast and for screen readers.
    text: String,
    /// What happened, such as "Needs your input" or "Claude limit is back".
    title: String,
    /// The project, or "Session 0%, week 62%"; empty when unknown.
    detail: String,
    /// The processes above a Claude Code hook. A click focuses the first window among them.
    ancestors: Vec<u32>,
    /// The dev server that came up, which the alert's buttons open and stop.
    server: Option<ui::ServerView>,
}

impl Notice {
    /// A dev server that came up. Its text reads "localhost:3000 is up, Vite in shop-api".
    fn server_up(server: &Server) -> Self {
        let view = server_view(server);
        let title = format!("localhost:{} is up", view.port);
        let detail = view.detail.to_string();
        Self {
            kind: AlertKind::ServerUp,
            // An alert has a provider, but this one's picture is a globe.
            provider: Provider::default(),
            text: format!("{title}, {detail}"),
            title,
            detail,
            ancestors: Vec::new(),
            server: Some(view),
        }
    }

    /// A session of `provider` that finished or waits on the user. Its text reads "Done in
    /// notchling" or "notchling needs your input".
    fn session(kind: AlertKind, provider: Provider, project: String, ancestors: Vec<u32>) -> Self {
        let title = match kind {
            AlertKind::NeedsInput => "Needs your input",
            _ => "Done",
        };
        let text = match (kind, project.is_empty()) {
            (_, true) => title.to_owned(),
            (AlertKind::NeedsInput, false) => format!("{project} needs your input"),
            (_, false) => format!("Done in {project}"),
        };
        Self {
            kind,
            provider,
            text,
            title: title.to_owned(),
            detail: project,
            ancestors,
            server: None,
        }
    }

    /// What the user just answered `request` on its card, such as "Allowed" over
    /// "npm test"; `None` for a choice or a request with no such answer.
    fn answer(choice: Choice, request: &Request) -> Option<Self> {
        let (kind, title) = match choice {
            Choice::Allow | Choice::AllowAlways => (AlertKind::Allowed, "Allowed"),
            Choice::Deny => (AlertKind::Denied, "Denied"),
            Choice::AskInApp => return None,
        };
        let Ask::Permission { tool, detail, .. } = &request.ask else {
            return None;
        };
        // Only a shell command says in one line what it does; the rest go by their tool.
        let what = match detail.lines().find(|line| !line.trim().is_empty()) {
            Some(command) if Shell::of(request.agent, tool).is_some() => command.trim(),
            _ => tool,
        };
        Some(Self {
            kind,
            provider: request.agent.into(),
            text: format!("{title}: {what}"),
            title: title.to_owned(),
            detail: what.to_owned(),
            ancestors: Vec::new(),
            server: None,
        })
    }

    /// A limit of `provider` that had run out is back; a click opens the session above
    /// `ancestors`, or the panel when there is none.
    fn limit_back(provider: Provider, usage: &Usage, ancestors: Vec<u32>) -> Self {
        let title = format!("{} limit is back", provider.name());
        let detail = main_shares_text(usage);
        Self {
            kind: AlertKind::LimitBack,
            provider,
            text: format!("{title}. {detail}"),
            title,
            detail,
            ancestors,
            server: None,
        }
    }
}

/// Shows an attention message until it times out or is clicked. While the notch hides
/// behind a fullscreen app, the message becomes a Windows toast. A session whose window is
/// already in front gets neither: the user is looking at what it would say. Nor does
/// anything while alerts are paused, but for the answer the user just gave. A limit that
/// is back shows even then, since no window says so.
fn show_alert(notch: &Notch, alert: &Arc<Mutex<Alert>>, notice: Notice) {
    if notice.kind != AlertKind::LimitBack && process::window_in_front(&notice.ancestors) {
        return;
    }
    // A server that came up can wait in the panel; what is on the notch may not, be it
    // another alert or that panel.
    let is_busy = notch.get_panel_open()
        || (notch.get_alert_active() && notch.get_alert_kind() != AlertKind::ServerUp);
    if notice.kind == AlertKind::ServerUp && is_busy {
        return;
    }
    let is_answer = matches!(notice.kind, AlertKind::Allowed | AlertKind::Denied);
    let serial = {
        let mut current = lock_alert(alert);
        if !is_answer && current.pause_left(Instant::now()).is_some() {
            return;
        }
        if current.hidden {
            // What the user just did is no news to them, even where they cannot see it.
            if !is_answer {
                // A toast that fails to show is lost; the notch has nowhere to put it either.
                let _ = toast::show(&notice.text);
            }
            return;
        }
        notch.set_alert_session(!notice.ancestors.is_empty());
        current.serial += 1;
        current.ancestors = notice.ancestors;
        current.serial
    };
    let duration = match notice.kind {
        AlertKind::Done => DONE_ALERT,
        AlertKind::NeedsInput => NEEDS_INPUT_ALERT,
        AlertKind::LimitBack => LIMIT_BACK_ALERT,
        AlertKind::ServerUp => SERVER_ALERT,
        AlertKind::Allowed | AlertKind::Denied => ANSWER_ALERT,
    };
    if let Some(server) = notice.server {
        notch.set_alert_server(server);
    }
    notch.set_alert_kind(notice.kind);
    notch.set_alert_provider(notice.provider.into());
    notch.set_alert_text(notice.text.into());
    notch.set_alert_title(notice.title.into());
    notch.set_alert_detail(notice.detail.into());
    notch.set_alert_active(true);
    end_alert(notch.as_weak(), Arc::clone(alert), serial, duration);
}

/// Takes the alert `serial` off the notch after `delay`, unless a newer one took its place.
/// One whose button is pointed at stays until the pointer leaves it, so it never goes from
/// under a click.
fn end_alert(notch: slint::Weak<Notch>, alert: Arc<Mutex<Alert>>, serial: u64, delay: Duration) {
    Timer::single_shot(delay, move || {
        let Some(shown) = notch.upgrade() else {
            return;
        };
        if lock_alert(&alert).serial != serial {
            return;
        }
        if shown.get_alert_active() && shown.get_alert_held() {
            end_alert(notch, alert, serial, HELD_ALERT);
        } else {
            shown.set_alert_active(false);
        }
    });
}

/// Deals with the cards nobody sees behind a fullscreen app. A question, or a request of
/// Codex's, holds its agent until the hook returns, so each goes back to the agent's own
/// UI, with an alert. Any other permission request stays, since Claude Code's own dialog
/// asks too; a toast says which agent is asking, once per request.
fn hand_back_unseen(notch: &Notch, requests: &mut Requests, alert: &Arc<Mutex<Alert>>) {
    for request in requests.settle_unseen() {
        let notice = Notice::session(
            AlertKind::NeedsInput,
            request.agent.into(),
            request.project,
            request.ancestors,
        );
        show_alert(notch, alert, notice);
    }
    if !notch.get_paused()
        && let Some(text) = unseen_permission_text(notch, requests)
    {
        // A toast that fails to show is lost; the card still waits.
        let _ = toast::show(&text);
    }
}

/// "Claude wants to use Bash in notchling", when the front request is a permission the
/// notch has not put on its card yet, from a session that is not in front of the user;
/// `None` otherwise.
fn unseen_permission_text(notch: &Notch, requests: &Requests) -> Option<String> {
    let front = requests.front()?;
    let wants = match &front.request.ask {
        Ask::Permission { tool, .. } => format!("wants to use {tool}"),
        Ask::Plan(_) => "has a plan".to_owned(),
        Ask::Questions(_) | Ask::Reply { .. } => return None,
    };
    let shown = notch.get_has_request() && notch.get_request_id() == front.id.to_ui();
    (!shown && !process::window_in_front(&front.request.ancestors))
        .then(|| permission_toast_text(front.request.agent, &wants, &front.request.project))
}

/// "Claude wants to use Bash in shop-api", for an agent that `wants` something.
fn permission_toast_text(agent: Agent, wants: &str, project: &str) -> String {
    let name = agent.name();
    if project.is_empty() {
        format!("{name} {wants}")
    } else {
        format!("{name} {wants} in {project}")
    }
}

/// Puts the front request on the notch, or hides the request card when none is left.
/// A request with questions shows the one its answering has reached.
fn show_requests(notch: &Notch, requests: &mut Requests) {
    let progress = requests.answering.take();
    let Some(front) = requests.front() else {
        // The texts stay so the card can fade out with its content.
        notch.set_has_request(false);
        return;
    };
    let next_id = front.id.to_ui();
    let new_request = !notch.get_has_request() || notch.get_request_id() != next_id;
    notch.set_request_agent(front.request.agent.into());
    notch.set_request_id(next_id);
    notch.set_request_project(front.request.project.as_str().into());
    notch.set_request_more(i32::try_from(requests.behind_front()).unwrap_or(i32::MAX));
    show_time_left(notch, front);
    let progress = match &front.request.ask {
        Ask::Permission {
            tool,
            description,
            detail,
            always,
        } => {
            notch.set_request_kind(RequestKind::Permission);
            notch.set_request_tool(tool.as_str().into());
            notch.set_request_description(description.as_str().into());
            notch.set_request_detail(detail.as_str().into());
            // Styled text would break a Windows line ending into two.
            let code = detail.replace("\r\n", "\n");
            let plain = StyledText::from_plain_text(&code);
            let shell = Shell::of(front.request.agent, tool);
            notch.set_request_shell(shell.is_some());
            notch.set_request_code(shell.map_or_else(|| plain.clone(), |s| s.colored(&code)));
            notch.set_request_code_plain(plain);
            // The rule goes on a line of its own, so it reads whole.
            notch.set_request_always(always.replacen(": ", ":\n", 1).into());
            None
        }
        Ask::Questions(questions) => {
            let progress = progress
                .filter(|progress| progress.id == front.id)
                .unwrap_or_else(|| Answering::new(front.id, questions));
            show_question(notch, questions, &progress);
            notch.set_request_kind(RequestKind::Question);
            Some(progress)
        }
        Ask::Plan(plan) => {
            let steps: Vec<ui::StepView> = plan
                .steps
                .iter()
                .map(|step| ui::StepView {
                    label: step.label.as_str().into(),
                    styled: if step.wanted {
                        StyledText::from_plain_text(&step.label)
                    } else {
                        shell::struck(&step.label)
                    },
                    wanted: step.wanted,
                })
                .collect();
            notch.set_plan_title(plan.title.as_str().into());
            notch.set_plan_steps(updated_rows(notch.get_plan_steps(), steps));
            notch.set_plan_text(plan.text.as_str().into());
            notch.set_plan_answer(plan.answer_label().into());
            notch.set_plan_whole(plan.answer() == Decision::Allow);
            notch.set_request_kind(RequestKind::Plan);
            None
        }
        Ask::Reply { message, tally } => {
            notch.set_reply_message(message.as_str().into());
            let chips: Vec<SharedString> = tally.iter().map(SharedString::from).collect();
            notch.set_reply_chips(ModelRc::new(VecModel::from(chips)));
            notch.set_request_kind(RequestKind::Reply);
            None
        }
    };
    notch.set_has_request(true);
    // The chime is for a session the user is not already looking at.
    if new_request
        && !notch.get_paused()
        && Config::load().request_sound()
        && !process::window_in_front(&front.request.ancestors)
    {
        window::play_request_sound();
    }
    requests.answering = progress;
}

/// Shows how long the hook behind the card on screen still waits, in whole seconds
/// rounded up, so it reads 0 only once the time is over.
fn show_time_left(notch: &Notch, front: &Pending) {
    let seconds = front.time_left(Instant::now()).as_millis().div_ceil(1000);
    notch.set_request_left(i32::try_from(seconds).unwrap_or(i32::MAX));
}

/// Puts the question `progress` has reached on the question card.
fn show_question(notch: &Notch, questions: &[Question], progress: &Answering) {
    let Some(question) = questions.get(progress.index) else {
        return;
    };
    let options: Vec<ui::OptionView> = question
        .options
        .iter()
        .zip(progress.picked.iter().chain(iter::repeat(&false)))
        .map(|(option, picked)| ui::OptionView {
            label: option.label.as_str().into(),
            description: option.description.as_str().into(),
            picked: *picked,
        })
        .collect();
    notch.set_question_text(question.question.as_str().into());
    notch.set_question_header(question.header.as_str().into());
    let step = if questions.len() > 1 {
        format!("{} of {}", progress.index + 1, questions.len())
    } else {
        String::new()
    };
    notch.set_question_step(step.into());
    notch.set_question_multi(question.multi_select);
    notch.set_question_options(updated_rows(notch.get_question_options(), options));
}

/// Picks option `option` of the question on request `id`'s card, or with no option,
/// confirms the ticked options of a multiple-choice question. Sends the answers once
/// every question has one.
fn answer_question(
    notch: &Notch,
    requests: &Mutex<Requests>,
    id: RequestId,
    option: Option<usize>,
) {
    let mut requests = requests.lock().expect("requests lock poisoned");
    let questions = match requests.front() {
        Some(front) if front.id == id => match &front.request.ask {
            // Cloned so the progress can change while the questions are read.
            Ask::Questions(questions) => questions.clone(),
            Ask::Permission { .. } | Ask::Plan(_) | Ask::Reply { .. } => return,
        },
        _ => return,
    };
    let Some(progress) = requests
        .answering
        .as_mut()
        .filter(|progress| progress.id == id)
    else {
        return;
    };
    let finished = match option {
        Some(option) => progress.pick(&questions, option),
        None => progress.confirm(&questions),
    };
    if let Some(answers) = finished {
        requests.decide(id, answers);
    }
    show_requests(notch, &mut requests);
}

impl From<usage::Provider> for ui::Provider {
    fn from(provider: usage::Provider) -> Self {
        match provider {
            usage::Provider::Claude => Self::Claude,
            usage::Provider::ChatGpt => Self::Chatgpt,
            usage::Provider::Gemini => Self::Gemini,
        }
    }
}

impl From<Agent> for ui::Provider {
    fn from(agent: Agent) -> Self {
        match agent {
            Agent::Claude => Self::Claude,
            Agent::Codex => Self::Chatgpt,
            Agent::Gemini => Self::Gemini,
        }
    }
}

impl From<Agent> for usage::Provider {
    fn from(agent: Agent) -> Self {
        match agent {
            Agent::Claude => Self::Claude,
            Agent::Codex => Self::ChatGpt,
            Agent::Gemini => Self::Gemini,
        }
    }
}

impl From<ui::Provider> for usage::Provider {
    fn from(provider: ui::Provider) -> Self {
        match provider {
            ui::Provider::Claude => Self::Claude,
            ui::Provider::Chatgpt => Self::ChatGpt,
            ui::Provider::Gemini => Self::Gemini,
        }
    }
}

impl From<Edge> for ui::NotchEdge {
    fn from(edge: Edge) -> Self {
        match edge {
            Edge::Top => Self::Top,
            Edge::Bottom => Self::Bottom,
            Edge::Left => Self::Left,
            Edge::Right => Self::Right,
        }
    }
}

impl From<ui::NotchEdge> for Edge {
    fn from(edge: ui::NotchEdge) -> Self {
        match edge {
            ui::NotchEdge::Top => Self::Top,
            ui::NotchEdge::Bottom => Self::Bottom,
            ui::NotchEdge::Left => Self::Left,
            ui::NotchEdge::Right => Self::Right,
        }
    }
}

impl From<Health> for ui::Health {
    fn from(health: Health) -> Self {
        match health {
            Health::Operational => Self::Operational,
            Health::Degraded => Self::Degraded,
            Health::Down => Self::Down,
        }
    }
}

impl From<Choice> for Decision {
    fn from(choice: Choice) -> Self {
        match choice {
            Choice::Allow => Self::Allow,
            Choice::AllowAlways => Self::AllowAlways,
            Choice::Deny => Self::Deny,
            Choice::AskInApp => Self::AskInApp,
        }
    }
}

/// Calls `ready` once Slint has created the native window, checking once per frame.
fn on_native_window(
    notch: Weak<Notch>,
    attempts_left: u32,
    ready: impl FnOnce(Notch, NotchWindow) + 'static,
) {
    Timer::single_shot(FRAME, move || {
        let Some(strong) = notch.upgrade() else {
            return;
        };
        match NotchWindow::attach(strong.window()) {
            Ok(native) => ready(strong, native),
            Err(err) if attempts_left == 0 => {
                panic!("slint never created a Win32 window: {err:#}")
            }
            Err(_) => on_native_window(notch, attempts_left - 1, ready),
        }
    });
}

#[cfg(test)]
mod tests {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use slint::platform::{self, Platform, WindowAdapter};

    use super::*;

    /// Slint without a display, by a clock the test moves on.
    struct Offscreen {
        window: Rc<MinimalSoftwareWindow>,
        clock: Rc<Cell<Duration>>,
    }

    impl Platform for Offscreen {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
            Ok(self.window.clone())
        }

        fn duration_since_start(&self) -> Duration {
            self.clock.get()
        }
    }

    #[test]
    fn the_notch_rests_while_a_fullscreen_app_hides_it() {
        let clock = Rc::new(Cell::new(Duration::ZERO));
        let offscreen = Offscreen {
            window: MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer),
            clock: Rc::clone(&clock),
        };
        platform::set_platform(Box::new(offscreen)).expect("set once in this thread");
        let notch = Notch::new().expect("no display is needed");
        let _stats = start_stats(&notch);
        notch.set_activity("3s".into());
        // Whether Claude's mark moves, and whether the readings refresh, in two seconds.
        let moves = |covered| {
            notch.set_covered(covered);
            platform::update_timers_and_animations();
            notch.set_ram_text(SharedString::default());
            let beat = notch.global::<ui::Theme>().get_beat();
            for _ in 0..20 {
                clock.set(clock.get() + Duration::from_millis(100));
                platform::update_timers_and_animations();
            }
            let moved = notch.global::<ui::Theme>().get_beat() > beat;
            (moved, !notch.get_ram_text().is_empty())
        };
        assert_eq!(moves(false), (true, true));
        assert_eq!(moves(true), (false, false));
        assert_eq!(moves(false), (true, true), "once it shows again");
    }

    #[test]
    fn working_time_shows_seconds() {
        let cases = [
            (0, "0s"),
            (59, "59s"),
            (187, "3m 07s"),
            (3599, "59m 59s"),
            (3912, "1h 05m 12s"),
            (7200, "2h 00m 00s"),
        ];
        for (secs, want) in cases {
            assert_eq!(working_time(Duration::from_secs(secs)), want, "{secs} s");
        }
        assert_eq!(widest_digits("1h 05m 12s"), "4h 44m 44s");
    }

    #[test]
    fn working_clock_fits_one_short_line() {
        let cases = [
            (0, "0:00"),
            (45, "0:45"),
            (187, "3:07"),
            (3599, "59:59"),
            (3912, "1h05"),
        ];
        for (secs, want) in cases {
            assert_eq!(working_clock(Duration::from_secs(secs)), want, "{secs} s");
        }
        assert_eq!(widest_digits("1h05"), "4h44");
    }

    #[test]
    fn glide_takes_longer_the_farther_it_goes() {
        let at = |x, y| slint::PhysicalPosition::new(x, y);
        let cases = [
            (at(0, 0), GLIDE),
            (at(300, 400), Duration::from_millis(325)),
            (at(-3000, 0), GLIDE_MAX),
        ];
        for (to, want) in cases {
            assert_eq!(glide_duration(at(0, 0), to), want, "to {to:?}");
        }
    }

    fn limit(group: Option<&str>, name: &str, used: f32) -> usage::Limit {
        usage::Limit {
            group: group.map(str::to_owned),
            name: name.to_owned(),
            used,
            resets_at: None,
            window: None,
        }
    }

    /// Each line as text: a group's title, or its limits' names joined by "|", with "_"
    /// for the empty half of a line.
    fn layout(lines: &[ui::LimitLine]) -> Vec<String> {
        lines
            .iter()
            .map(|line| {
                if !line.title.is_empty() {
                    return format!("# {}", line.title);
                }
                let mut names = vec![line.left.name.to_string()];
                if line.paired {
                    names.push(line.right.name.to_string());
                }
                if !line.paired {
                    names.push("_".to_owned());
                }
                names.join("|")
            })
            .collect()
    }

    #[test]
    fn grouped_limits_get_titles_and_pair_up() {
        let limits = [
            limit(Some("Gemini Models"), "5-hour limit", 0.6),
            limit(Some("Gemini Models"), "Weekly limit", 0.2),
            limit(Some("Gemini 4 Argon"), "Weekly limit", 0.0),
        ];
        let now = Local::now();
        assert_eq!(
            layout(&limit_lines(&limits, false, &now, usage::Clock::TwelveHour)),
            [
                "# Gemini Models",
                "5-hour limit|Weekly limit",
                "# Gemini 4 Argon",
                "Weekly limit|_"
            ]
        );
    }

    #[test]
    fn a_session_row_says_what_it_is_at_and_for_how_long() {
        let row = |status, secs| {
            let view = session_view(&Listed {
                id: "a",
                provider: Provider::Claude,
                project: "shop-api",
                status,
                doing: "Editing cart.ts",
                time: Duration::from_secs(secs),
                has_process: true,
            });
            format!("{}, {}", view.doing, view.time)
        };
        assert_eq!(row(Status::Working, 45), "Editing cart.ts, 45s");
        assert_eq!(row(Status::Working, 3 * 60 + 7), "Editing cart.ts, 3m");
        assert_eq!(row(Status::Waiting, 65 * 60), "Needs your input, 1h 05m");
        assert_eq!(row(Status::Finished, 4 * 60), "Finished, 4m ago");
        assert_eq!(row(Status::Stopped, 2), "Interrupted, just now");
        let limited = row(Status::Limited(None), 4 * 60);
        assert_eq!(limited, "Stopped by a limit, 4m ago");
        let goes_on = row(Status::Limited(Some(Utc::now())), 4 * 60);
        assert!(
            goes_on.starts_with("Limit reached, continues after "),
            "{goes_on}"
        );
    }

    #[test]
    fn a_server_that_came_up_is_named_after_its_program_and_folder() {
        assert_eq!(server_text("vite", "shop-api"), "Vite in shop-api");
        assert_eq!(server_text("http.server", "blog"), "http.server in blog");
        assert_eq!(server_text("node", ""), "Node");
    }

    #[test]
    fn a_limit_that_is_back_says_the_shares_that_hold_up_work() {
        let usage = |limits| Usage {
            limits,
            ..Usage::default()
        };
        let claude = usage(vec![
            limit(None, "Current session", 0.0),
            limit(None, "Weekly (all models)", 0.62),
            limit(None, "Weekly (Opus)", 0.9),
        ]);
        let notice = Notice::limit_back(Provider::Claude, &claude, Vec::new());
        assert_eq!(notice.title, "Claude limit is back");
        assert_eq!(notice.detail, "Session 0%, week 62%");
        let codex = usage(vec![limit(None, "5-hour limit", 0.0)]);
        assert_eq!(main_shares_text(&codex), "5-hour 0%");
        assert_eq!(main_shares_text(&Usage::default()), "");
    }

    #[test]
    fn ungrouped_limits_have_no_title() {
        let limits = [
            limit(None, "Current session", 1.0),
            limit(None, "Weekly (all models)", 0.23),
        ];
        let lines = limit_lines(&limits, false, &Local::now(), usage::Clock::TwelveHour);
        assert_eq!(layout(&lines), ["Current session|Weekly (all models)"]);
        assert_eq!(
            (
                lines[0].left.used_text.as_str(),
                lines[0].left.left_text.as_str()
            ),
            ("100% used", "0% left")
        );
        assert_eq!(
            (
                lines[0].right.used_text.as_str(),
                lines[0].right.left_text.as_str()
            ),
            ("23% used", "77% left")
        );
    }

    #[test]
    fn a_source_without_a_list_shows_its_one_limit() {
        let estimate = Usage {
            used: None,
            ..Usage::default()
        };
        let limits = panel_limits(Provider::Claude, Some(&estimate));
        assert_eq!(limits, [limit(None, "Current session", -1.0)]);
        assert_eq!(limit_texts(-1.0, false).1, "Share unknown");
        assert_eq!(
            limit_texts(-1.0, true),
            (String::new(), "No data".to_owned())
        );
        assert_eq!(panel_limits(Provider::Gemini, None)[0].name, "Today");
    }

    #[test]
    fn a_window_that_has_not_opened_reads_as_not_started_not_zero() {
        // After a break, Claude reports the session at 0% with no reset time until the
        // next message opens a new window.
        let idle = Usage {
            used: Some(0.0),
            resets_at: None,
            limits: vec![limit(None, "Current session", 0.0)],
            ..Usage::default()
        };
        assert_eq!(short_text(Some(&idle)).as_deref(), Some("Ready"));
        let now = Local::now();
        let lines = limit_lines(&idle.limits, false, &now, usage::Clock::TwelveHour);
        assert_eq!(lines[0].left.used_text, "Not started");
        assert_eq!(lines[0].left.left_text, "");
        assert_eq!(lines[0].left.reset, "Starts with your next message");

        // An open window at 0%, and an unknown share, read as before.
        let open = Usage {
            resets_at: Some(Utc::now() + chrono::TimeDelta::hours(3)),
            ..idle.clone()
        };
        assert_eq!(short_text(Some(&open)).as_deref(), Some("0%"));
        assert_eq!(short_text(None), None);
        assert_eq!(short_text(Some(&Usage { used: None, ..idle })), None);
    }

    #[test]
    fn provider_rings_follow_tracked_order_and_mark_selected() {
        let mut usages = Usages::new(
            Some(Provider::ChatGpt),
            vec![Provider::Claude, Provider::ChatGpt],
        );
        usages.latest.insert(
            Provider::Claude,
            Usage {
                used: Some(0.42),
                ..Usage::default()
            },
        );
        let rings = provider_rings(&usages);
        assert_eq!(rings.len(), 2);
        assert_eq!(rings[0].name.as_str(), "Claude");
        assert_eq!(rings[0].short.as_str(), "42%");
        assert!(!rings[0].selected);
        assert_eq!(rings[1].name.as_str(), "ChatGPT");
        assert_eq!(rings[1].short.as_str(), "-");
        assert!(rings[1].selected);
    }

    #[test]
    fn permission_toasts_name_the_tool_and_project() {
        assert_eq!(
            permission_toast_text(Agent::Claude, "wants to use Bash", "notchling"),
            "Claude wants to use Bash in notchling"
        );
        assert_eq!(
            permission_toast_text(Agent::Claude, "wants to use Edit", ""),
            "Claude wants to use Edit"
        );
    }

    #[test]
    fn session_alerts_split_into_a_title_and_a_project() {
        let cases = [
            (AlertKind::Done, "notchling", "Done", "Done in notchling"),
            (AlertKind::Done, "", "Done", "Done"),
            (
                AlertKind::NeedsInput,
                "notchling",
                "Needs your input",
                "notchling needs your input",
            ),
            (
                AlertKind::NeedsInput,
                "",
                "Needs your input",
                "Needs your input",
            ),
        ];
        for (kind, project, title, text) in cases {
            let notice = Notice::session(kind, Provider::Claude, project.to_owned(), vec![7]);
            assert_eq!(notice.title, title, "{project:?}");
            assert_eq!(notice.detail, project);
            assert_eq!(notice.text, text, "{project:?}");
            assert_eq!(notice.ancestors, [7]);
        }
    }

    #[test]
    fn an_answer_names_the_command_or_else_the_tool() {
        let request = |tool: &str, detail: &str| Request {
            agent: Agent::Claude,
            session_id: "s1".to_owned(),
            project: "notchling".to_owned(),
            ancestors: vec![7],
            ask: Ask::Permission {
                tool: tool.to_owned(),
                description: String::new(),
                detail: detail.to_owned(),
                always: String::new(),
            },
        };
        let cases = [
            (
                Choice::Allow,
                "Bash",
                "\n npm test\nnpm run lint",
                "Allowed: npm test",
            ),
            (
                Choice::AllowAlways,
                "PowerShell",
                "Get-Date",
                "Allowed: Get-Date",
            ),
            (
                Choice::Deny,
                "Edit",
                "C:/work/site/main.rs\n\n- a",
                "Denied: Edit",
            ),
            (Choice::Deny, "Bash", "", "Denied: Bash"),
        ];
        for (choice, tool, detail, text) in cases {
            let notice = Notice::answer(choice, &request(tool, detail)).expect("an answer");
            assert_eq!(notice.text, text);
            assert!(notice.ancestors.is_empty(), "nothing to open");
        }
        assert!(Notice::answer(Choice::AskInApp, &request("Bash", "npm test")).is_none());
    }
}
