//! The settings window: shows the config file's values and saves the edits.

use std::cell::RefCell;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use windows::Win32::Foundation::RECT;

use crate::autostart;
use crate::config::Config;
use crate::install;
use crate::start_menu;
use crate::ui::{ConnectionInfo, Contrast, Settings};
use crate::usage::Provider;
use crate::window::{self, ContrastTheme};

/// Opens the settings window filled from the config file, or brings it back if it is
/// already open. `saved` runs with the new config after each successful save.
///
/// # Errors
///
/// Fails when Slint cannot create or show the window.
pub fn open(
    slot: &RefCell<Option<Settings>>,
    connections: Vec<ConnectionInfo>,
    saved: impl Fn(&Config) + 'static,
) -> anyhow::Result<()> {
    let settings = {
        let mut slot = slot.borrow_mut();
        match slot.as_ref() {
            Some(settings) => settings.clone_strong(),
            None => slot.insert(Settings::new()?).clone_strong(),
        }
    };

    let config = Config::load();
    let monitors = window::monitors();
    let labels: Vec<SharedString> = monitors.iter().map(|m| m.label().into()).collect();
    let selected = monitors
        .iter()
        .position(|monitor| Some(monitor.device.as_str()) == config.monitor())
        .or_else(|| monitors.iter().position(|monitor| monitor.primary))
        .unwrap_or(0);
    // The notch's display, where the window opens.
    let work = monitors.get(selected).map(|monitor| monitor.work);
    let alerts = config.usage_alerts();
    let alert = |index: usize| alerts.get(index).map_or(0, |&percent| int(percent));
    settings.set_monitors(ModelRc::new(VecModel::from(labels)));
    settings.set_monitor_index(int(selected));
    settings.set_first_alert(alert(0));
    settings.set_second_alert(alert(1));
    settings.set_permission_wait(int(config.hook_timeout().as_secs()));
    settings.set_reply_wait(int(config.reply_wait_secs()));
    settings.set_gemini_limit(int(config.gemini_daily_requests()));
    settings.set_request_shortcuts(config.request_shortcuts());
    settings.set_panel_shortcut(config.panel_shortcut());
    settings.set_request_sound(config.request_sound());
    settings.set_auto_accept_tool_requests(config.auto_accept_tool_requests());
    settings.set_usage_history(config.usage_history());
    settings.set_tuck(config.tuck());
    settings.set_start_with_windows(autostart::enabled());
    settings.set_in_start_menu(start_menu::listed());
    settings.set_show_cpu(config.show_cpu());
    settings.set_show_gpu(config.show_gpu());
    settings.set_agent_motion(config.agent_motion());
    settings.set_track_claude(config.tracks(Provider::Claude));
    settings.set_track_chatgpt(config.tracks(Provider::ChatGpt));
    settings.set_track_gemini(config.tracks(Provider::Gemini));
    follow_system(&settings);
    set_connections(&settings, connections);
    show_hooks(&settings);
    settings.set_error(SharedString::new());

    let weak = settings.as_weak();
    settings.on_add_to_start_menu(move || {
        let Some(settings) = weak.upgrade() else {
            return;
        };
        match start_menu::add() {
            Ok(()) => settings.set_error(SharedString::new()),
            Err(err) => settings.set_error(format!("Not added to Start: {err:#}").into()),
        }
        settings.set_in_start_menu(start_menu::listed());
    });

    let weak = settings.as_weak();
    settings.on_install_hooks(move || {
        let Some(settings) = weak.upgrade() else {
            return;
        };
        match install::install_hooks() {
            Ok(_) => settings.set_error(SharedString::new()),
            Err(err) => settings.set_error(format!("Hooks not installed: {err:#}").into()),
        }
        show_hooks(&settings);
    });

    let weak = settings.as_weak();
    settings.on_cancel(move || {
        if let Some(settings) = weak.upgrade() {
            // Only fails when the window is already gone.
            let _ = settings.hide();
        }
    });

    let previous_wait = config.hook_timeout();
    let weak = settings.as_weak();
    settings.on_save(move || {
        let Some(settings) = weak.upgrade() else {
            return;
        };
        let monitor = usize::try_from(settings.get_monitor_index())
            .ok()
            .and_then(|index| monitors.get(index))
            .map(|monitor| monitor.device.clone());
        let alerts: Vec<u32> = [settings.get_first_alert(), settings.get_second_alert()]
            .into_iter()
            .filter_map(|percent| u32::try_from(percent).ok())
            .filter(|&percent| percent > 0)
            .collect();
        let wait = u64::try_from(settings.get_permission_wait()).unwrap_or(0);
        let reply_wait = u32::try_from(settings.get_reply_wait()).unwrap_or(0);
        let gemini = u32::try_from(settings.get_gemini_limit()).unwrap_or(1);
        let shortcuts = settings.get_request_shortcuts();
        let panel_shortcut = settings.get_panel_shortcut();
        let request_sound = settings.get_request_sound();
        let auto_accept_tool_requests = settings.get_auto_accept_tool_requests();
        let usage_history = settings.get_usage_history();
        let tuck = settings.get_tuck();
        let (show_cpu, show_gpu) = (settings.get_show_cpu(), settings.get_show_gpu());
        let agent_motion = settings.get_agent_motion();
        // Not in the config: the Run key is the only record of it.
        let start_with_windows = settings.get_start_with_windows();
        if start_with_windows != autostart::enabled()
            && let Err(err) = autostart::set(start_with_windows)
        {
            settings.set_error(format!("Not saved: {err:#}").into());
            return;
        }
        let tracked = [
            settings.get_track_claude(),
            settings.get_track_chatgpt(),
            settings.get_track_gemini(),
        ];
        let providers: Vec<Provider> = Provider::ALL
            .into_iter()
            .zip(tracked)
            .filter_map(|(provider, tracked)| tracked.then_some(provider))
            .collect();
        let updated = Config::update(|config| {
            config.set_monitor(monitor);
            config.set_usage_alerts(alerts);
            config.set_hook_timeout_secs(wait);
            config.set_reply_wait_secs(reply_wait);
            config.set_gemini_daily_requests(gemini);
            config.set_request_shortcuts(shortcuts);
            config.set_panel_shortcut(panel_shortcut);
            config.set_request_sound(request_sound);
            config.set_auto_accept_tool_requests(auto_accept_tool_requests);
            config.set_usage_history(usage_history);
            config.set_tuck(tuck);
            config.set_show_cpu(show_cpu);
            config.set_show_gpu(show_gpu);
            config.set_agent_motion(agent_motion);
            config.set_providers(providers);
        });
        match updated {
            Ok(config) => {
                saved(&config);
                // The hooks carry the wait time, so ours are rewritten with the new one.
                if config.hook_timeout() != previous_wait
                    && install::hooks_point_here().unwrap_or(false)
                    && let Err(err) = install::install_hooks()
                {
                    settings.set_error(
                        format!("Saved, but the hooks still have the old wait time: {err:#}")
                            .into(),
                    );
                    show_hooks(&settings);
                    return;
                }
                let _ = settings.hide();
            }
            Err(err) => settings.set_error(format!("Not saved: {err:#}").into()),
        }
    });

    settings.show()?;
    window::tint_frame(settings.window(), settings.get_light());
    if let Some(work) = work {
        center_in(&settings, work);
    }
    Ok(())
}

/// Room left around the window inside the work area, in physical pixels, for its frame
/// and title bar, which the window's own size leaves out.
const FRAME_ROOM: i32 = 64;

/// Sizes the window to its opening size, or the work area `area` less its frame if that
/// is smaller, and places it in the middle of `area`, clear of the notch on its edge.
/// Done once shown, since until then Windows reports only its minimum size.
fn center_in(settings: &Settings, area: RECT) {
    let window = settings.window();
    let wanted = slint::LogicalSize::new(settings.get_open_width(), settings.get_open_height())
        .to_physical(window.scale_factor());
    let fit = |span: i32, length: u32| {
        let room = u32::try_from(span - FRAME_ROOM).unwrap_or(length);
        length.min(room)
    };
    let (span_x, span_y) = (area.right - area.left, area.bottom - area.top);
    let size = slint::PhysicalSize::new(fit(span_x, wanted.width), fit(span_y, wanted.height));
    let offset = |span: i32, length: u32| (span - i32::try_from(length).unwrap_or(span)).max(0) / 2;
    window.set_size(size);
    window.set_position(slint::PhysicalPosition::new(
        area.left + offset(span_x, size.width),
        area.top + offset(span_y, size.height),
    ));
}

/// Shows whether Claude Code's hooks run this notchling.
fn show_hooks(settings: &Settings) {
    let (ok, status) = match install::hooks_point_here() {
        Ok(true) => (true, "Claude Code sends its requests to this notchling.".to_owned()),
        Ok(false) => (
            false,
            "Claude Code's hooks are missing or point to another copy, so requests stay in Claude Code."
                .to_owned(),
        ),
        Err(err) => (false, format!("Claude Code's settings could not be read: {err:#}")),
    };
    settings.set_hooks_ok(ok);
    settings.set_hooks_status(status.into());
}

/// Puts the Windows contrast theme in use, if one is, in a window's colours.
pub fn follow_contrast(colors: &Contrast<'_>) {
    let theme = ContrastTheme::current();
    if let Some(theme) = theme {
        colors.set_page(theme.page);
        colors.set_ink(theme.ink);
        colors.set_highlight(theme.highlight);
        colors.set_highlight_ink(theme.highlight_ink);
    }
    colors.set_on(theme.is_some());
}

/// Matches the window to Windows' app mode, contrast theme, text size and "Show
/// animations", repainting its frame when its colours change.
pub fn follow_system(settings: &Settings) {
    let light = window::light_theme();
    let colors = settings.global::<Contrast>();
    let was = (settings.get_light(), colors.get_on());
    settings.set_light(light);
    follow_contrast(&colors);
    settings.set_reduce_motion(!window::animations_enabled());
    settings.set_text_scale(window::text_scale());
    if was != (light, colors.get_on()) {
        window::tint_frame(settings.window(), light);
    }
}

/// Updates the health rows while Settings is open; a closed window needs no redraw.
pub fn refresh_connections(slot: &RefCell<Option<Settings>>, connections: Vec<ConnectionInfo>) {
    if let Some(settings) = slot.borrow().as_ref() {
        set_connections(settings, connections);
    }
}

fn set_connections(settings: &Settings, connections: Vec<ConnectionInfo>) {
    settings.set_connections(ModelRc::new(VecModel::from(connections)));
}

/// A count or setting for a Slint `int`; none of them come near `i32::MAX`.
fn int(value: impl TryInto<i32>) -> i32 {
    value.try_into().unwrap_or(i32::MAX)
}
