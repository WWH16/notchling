//! Win32 window tweaks that Slint does not expose: taskbar styles and placement.

use std::cell::{Cell, RefCell};
use std::env;
use std::ffi::c_void;
use std::mem;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{Context, bail};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::Color;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_CLOAKED_APP, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_CLOAK, DWMWA_CLOAKED,
    DWMWA_COLOR_DEFAULT, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWINDOWATTRIBUTE,
    DwmGetWindowAttribute, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT, CombineRgn,
    CreateRectRgn, DeleteObject, EnumDisplayMonitors, GetMonitorInfoW, GetSysColor, HDC, HMONITOR,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MONITORINFOEXW, MonitorFromPoint, RGN_OR,
    SYS_COLOR_INDEX, SetWindowRgn,
};
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, SetFocus, UnregisterHotKey, VIRTUAL_KEY,
    VK_N, VK_P, VK_Y,
};
use windows::Win32::UI::Shell::{
    QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CallWindowProcW, CheckMenuRadioItem, CreatePopupMenu, CreateWindowExW,
    DestroyMenu, DestroyWindow, GWL_EXSTYLE, GWL_STYLE, GWLP_WNDPROC, GetCursorPos,
    GetForegroundWindow, GetSystemMetrics, GetWindowLongPtrW, HMENU, IDYES, MB_ICONERROR,
    MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_YESNO, MF_BYPOSITION, MF_SEPARATOR, MF_STRING,
    MONITORINFOF_PRIMARY, MessageBoxW, PostMessageW, SM_CXDRAG, SM_CYDRAG,
    SPI_GETCLIENTAREAANIMATION, SPI_GETHIGHCONTRAST, SW_HIDE, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_HOTKEY, WM_NCACTIVATE, WM_NCPAINT, WM_NULL,
    WM_PAINT, WNDPROC, WS_CAPTION, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_WINDOWEDGE, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SIZEBOX, WS_SYSMENU,
};
use windows::core::{BOOL, HSTRING, PCWSTR, w};

use crate::usage::{Clock, Provider};

/// DPI that Windows treats as 100% scaling.
const BASE_DPI: f32 = 96.0;

/// The largest text size Windows offers, 225%.
const MAX_TEXT_SCALE: f32 = 2.25;

/// winit's window procedure for the notch, which [`notch_procedure`] hands every other
/// message to.
static WINIT_WNDPROC: OnceLock<WNDPROC> = OnceLock::new();

/// What the notch does when one of its [`Shortcut`]s is pressed.
type ShortcutHandler = Box<dyn Fn(Shortcut)>;

thread_local! {
    static ON_SHORTCUT: RefCell<Option<ShortcutHandler>> = const { RefCell::new(None) };
    /// Where the notch window goes once its next frame is painted.
    static MOVE_AFTER_PAINT: Cell<Option<POINT>> = const { Cell::new(None) };
}

/// Moves the notch window to `to`, in screen pixels, right after its next paint, so a
/// layout change and the move show in the same frame. The caller requests the paint.
pub fn move_after_paint(to: POINT) {
    MOVE_AFTER_PAINT.set(Some(to));
}

/// Drops a move that [`move_after_paint`] has not made yet.
pub fn cancel_move_after_paint() {
    MOVE_AFTER_PAINT.set(None);
}

/// A global shortcut for a permission request or the panel: Ctrl+Alt and a letter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortcut {
    /// Ctrl+Alt+Y.
    Allow,
    /// Ctrl+Alt+N.
    Deny,
    /// Ctrl+Alt+P.
    OpenPanel,
}

impl Shortcut {
    const REQUEST: [Self; 2] = [Self::Allow, Self::Deny];
    const ALL: [Self; 3] = [Self::Allow, Self::Deny, Self::OpenPanel];

    /// The hotkey id, unique within the notch window.
    fn id(self) -> i32 {
        match self {
            Self::Allow => 1,
            Self::Deny => 2,
            Self::OpenPanel => 3,
        }
    }

    fn key(self) -> VIRTUAL_KEY {
        match self {
            Self::Allow => VK_Y,
            Self::Deny => VK_N,
            Self::OpenPanel => VK_P,
        }
    }

    fn from_id(id: usize) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|shortcut| usize::try_from(shortcut.id()) == Ok(id))
    }
}

/// Menu command id for [`MenuChoice::Quit`]; 0 is reserved for "dismissed".
const MENU_QUIT: usize = 1;

/// Menu command id for [`MenuChoice::Settings`].
const MENU_SETTINGS: usize = 2;

/// Menu command id for [`MenuChoice::AddHooks`].
const MENU_ADD_HOOKS: usize = 3;

/// Menu command id for [`MenuChoice::PauseAlerts`] and, while they are paused,
/// [`MenuChoice::ResumeAlerts`].
const MENU_PAUSE: usize = 4;

/// Menu command id of the first provider; the others follow in [`Provider::ALL`] order.
const MENU_FIRST_PROVIDER: usize = 10;

/// The icon of a [`message_box`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
    Info,
    Error,
}

/// Shows a modal Windows message box and waits until it is closed.
pub fn message_box(title: &str, text: &str, kind: MessageKind) {
    let icon = match kind {
        MessageKind::Info => MB_ICONINFORMATION,
        MessageKind::Error => MB_ICONERROR,
    };
    // SAFETY: both strings are valid wide strings for the duration of the call.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            &HSTRING::from(title),
            MB_OK | icon,
        )
    };
}

/// Shows a modal Yes/No question and waits for the answer; `true` means Yes.
pub fn ask(title: &str, text: &str) -> bool {
    // SAFETY: both strings are valid wide strings for the duration of the call.
    let answer = unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            &HSTRING::from(title),
            MB_YESNO | MB_ICONQUESTION,
        )
    };
    answer == IDYES
}

/// Plays Windows' notification chime in the background when a request card arrives.
pub fn play_request_sound() {
    // SAFETY: MessageBeep has no preconditions and queues the sound asynchronously.
    let _ = unsafe { MessageBeep(MB_ICONINFORMATION) };
}

/// An item picked from the notch's right-click menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuChoice {
    /// Show this provider's usage on the notch.
    Show(Provider),
    /// Add the Claude Code hooks that send requests and alerts to the notch.
    AddHooks,
    /// Keep alerts quiet for an hour.
    PauseAlerts,
    ResumeAlerts,
    Settings,
    Quit,
}

/// What the right-click menu offers besides Settings and Quit.
#[derive(Debug)]
pub struct MenuItems<'a> {
    /// The provider on the notch, marked among the `tracked` ones.
    pub shown: Option<Provider>,
    pub tracked: &'a [Provider],
    /// Claude Code has no hooks for this exe, so the menu offers to add them.
    pub hooks_missing: bool,
    /// How long alerts stay paused, while they are.
    pub pause_left: Option<Duration>,
}

/// The cursor's screen position in physical pixels, if Windows reports it.
#[must_use]
pub fn cursor() -> Option<POINT> {
    let mut cursor = POINT::default();
    // SAFETY: `cursor` is a live POINT the call writes into.
    unsafe { GetCursorPos(&mut cursor) }.ok()?;
    Some(cursor)
}

/// Whether the cursor has moved from `start` to `now` far enough to start a drag, by
/// Windows' own threshold, so a click with a shaky hand stays a click.
#[must_use]
pub fn past_drag_threshold(start: POINT, now: POINT) -> bool {
    // SAFETY: GetSystemMetrics has no preconditions.
    let (width, height) = unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
    (now.x - start.x).abs() >= width || (now.y - start.y).abs() >= height
}

/// Whether Windows' "Show animations" setting is on. Assumed on when it cannot be read.
#[must_use]
pub fn animations_enabled() -> bool {
    let mut enabled = BOOL(1);
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL into `enabled`, which outlives
    // the call.
    let _ = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut enabled).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    enabled.as_bool()
}

/// Paints a framed window's title bar, its text and its border in the window's own ink
/// or paper, so the frame reads as part of the window instead of Windows' chrome; a
/// contrast theme keeps its own. Does nothing before the native window exists. Windows 10
/// keeps its own caption colours and only takes the dark mode.
pub fn tint_frame(window: &slint::Window, light: bool) {
    let Ok(native) = NotchWindow::attach(window) else {
        return;
    };
    // COLORREF is 0x00BBGGRR: paper #f5f5f7, ink #0b0b0d and the light text #1c1c1e.
    let (caption, text) = if ContrastTheme::current().is_some() {
        (COLORREF(DWMWA_COLOR_DEFAULT), COLORREF(DWMWA_COLOR_DEFAULT))
    } else if light {
        (COLORREF(0x00f7_f5f5), COLORREF(0x001e_1c1c))
    } else {
        (COLORREF(0x000d_0b0b), COLORREF(0x00f7_f5f5))
    };
    // Each attribute stands alone; one an older Windows rejects leaves the rest.
    let _ = set_frame_attribute(
        native.hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        &BOOL::from(!light),
    );
    let _ = set_frame_attribute(native.hwnd, DWMWA_CAPTION_COLOR, &caption);
    let _ = set_frame_attribute(native.hwnd, DWMWA_TEXT_COLOR, &text);
    let _ = set_frame_attribute(native.hwnd, DWMWA_BORDER_COLOR, &caption);
}

fn set_frame_attribute<T>(
    hwnd: HWND,
    attribute: DWMWINDOWATTRIBUTE,
    value: &T,
) -> windows::core::Result<()> {
    // SAFETY: `value` points to a live `T` for the whole call, and its size is passed,
    // which is what each attribute set in this module reads.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            attribute,
            std::ptr::from_ref(value).cast(),
            mem::size_of::<T>() as u32,
        )
    }
}

/// Whether [`NotchWindow::hide`] hides this window. Windows itself cloaks the windows on
/// other virtual desktops, which does not count.
fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: `cloaked` is a live u32 for the whole call, which writes at most its size.
    let read = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            mem::size_of::<u32>() as u32,
        )
    };
    read.is_ok() && cloaked & DWM_CLOAKED_APP != 0
}

/// Whether Windows' "Choose your default app mode" is Light. Assumed Dark when unset.
#[must_use]
pub fn light_theme() -> bool {
    let mut light = 0u32;
    let mut size = mem::size_of::<u32>() as u32;
    // SAFETY: the key and value names are static wide strings; RRF_RT_REG_DWORD makes the
    // call write at most `size` bytes, one u32, into `light`, which outlives it.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut light).cast()),
            Some(&mut size),
        )
    };
    status.is_ok() && light != 0
}

/// The colours of the Windows contrast theme in use.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContrastTheme {
    /// Behind everything.
    pub page: Color,
    /// Text and outlines.
    pub ink: Color,
    /// What is selected or stands out, and the text on it.
    pub highlight: Color,
    pub highlight_ink: Color,
}

impl ContrastTheme {
    /// The theme in use, if one is: Settings, Accessibility, Contrast themes.
    #[must_use]
    pub fn current() -> Option<Self> {
        let mut contrast = HIGHCONTRASTW {
            cbSize: mem::size_of::<HIGHCONTRASTW>() as u32,
            ..HIGHCONTRASTW::default()
        };
        // SAFETY: SPI_GETHIGHCONTRAST fills in `contrast`, whose size is set and which
        // outlives the call.
        let read = unsafe {
            SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                contrast.cbSize,
                Some((&raw mut contrast).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        (read.is_ok() && contrast.dwFlags.contains(HCF_HIGHCONTRASTON)).then(|| Self {
            page: system_color(COLOR_WINDOW),
            ink: system_color(COLOR_WINDOWTEXT),
            highlight: system_color(COLOR_HIGHLIGHT),
            highlight_ink: system_color(COLOR_HIGHLIGHTTEXT),
        })
    }
}

fn system_color(index: SYS_COLOR_INDEX) -> Color {
    // SAFETY: the call only reads a table, and answers 0 for an index it does not know.
    let [red, green, blue, _] = unsafe { GetSysColor(index) }.to_le_bytes();
    Color::from_rgb_u8(red, green, blue)
}

/// Windows' text size (Settings, Accessibility, Text size) as a factor, 1 at 100%.
#[must_use]
pub fn text_scale() -> f32 {
    let mut percent = 100u32;
    let mut size = mem::size_of::<u32>() as u32;
    // SAFETY: the key and value names are static wide strings; RRF_RT_REG_DWORD makes the
    // call write at most `size` bytes, one u32, into `percent`, which outlives it.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"SOFTWARE\Microsoft\Accessibility"),
            w!("TextScaleFactor"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut percent).cast()),
            Some(&mut size),
        )
    };
    // Unset until the user first changes it, which means 100%.
    if status.is_err() {
        return 1.0;
    }
    // A percentage is far inside f32's exact range.
    (percent as f32 / 100.0).clamp(1.0, MAX_TEXT_SCALE)
}

/// Whether Windows' short time, the one on the taskbar, is a 12-hour or a 24-hour clock.
#[must_use]
pub fn clock() -> Clock {
    // Windows caps the format at 80 characters.
    let mut format = [0u16; 81];
    let mut size = mem::size_of_val(&format) as u32;
    // SAFETY: the key and value names are static wide strings; the call writes at most
    // `size` bytes into `format`, which outlives it.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Control Panel\International"),
            w!("sShortTime"),
            RRF_RT_REG_SZ,
            None,
            Some((&raw mut format).cast()),
            Some(&mut size),
        )
    };
    if status.is_ok() && format.contains(&u16::from(b'H')) {
        Clock::TwentyFourHour
    } else {
        Clock::TwelveHour
    }
}

/// The monospaced font for commands: Cascadia Mono where it is installed for everyone
/// or for this user, else Consolas, which every Windows has.
#[must_use]
pub fn mono_font() -> &'static str {
    let font_dirs = [
        env::var_os("WINDIR").map(|dir| PathBuf::from(dir).join("Fonts")),
        env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join(r"Microsoft\Windows\Fonts")),
    ];
    let installed = font_dirs
        .into_iter()
        .flatten()
        .any(|dir| dir.join("CascadiaMono.ttf").exists());
    if installed {
        "Cascadia Mono"
    } else {
        "Consolas"
    }
}

/// Whether a fullscreen app, game or presentation is in front, so the notch should
/// stay out of the way.
#[must_use]
pub fn fullscreen_app_in_front() -> bool {
    // SAFETY: SHQueryUserNotificationState has no preconditions.
    let state = unsafe { SHQueryUserNotificationState() };
    state.is_ok_and(|state| {
        matches!(
            state,
            QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE
        )
    })
}

/// A display connected to the PC.
#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    /// Windows' device name, such as `\\.\DISPLAY1`; what the config stores.
    pub device: String,
    pub primary: bool,
    /// The whole display in physical pixels, taskbar included.
    pub bounds: RECT,
    /// The display without the taskbar and docked bars.
    pub work: RECT,
    handle: HMONITOR,
}

impl Monitor {
    /// How the settings window lists the display, e.g. "DISPLAY1 · 2560 × 1440 · primary".
    #[must_use]
    pub fn label(&self) -> String {
        let name = self.device.trim_start_matches(r"\\.\");
        let width = self.bounds.right - self.bounds.left;
        let height = self.bounds.bottom - self.bounds.top;
        let primary = if self.primary { " · primary" } else { "" };
        format!("{name} · {width} × {height}{primary}")
    }
}

/// Every display connected to the PC, in Windows' order.
#[must_use]
pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        found: LPARAM,
    ) -> BOOL {
        // SAFETY: `found` is the `Vec` below, which outlives the enumeration.
        let found = unsafe { &mut *(found.0 as *mut Vec<HMONITOR>) };
        found.push(monitor);
        true.into()
    }
    let mut handles: Vec<HMONITOR> = Vec::new();
    // SAFETY: `collect` only runs during this call, while `handles` is alive and not
    // otherwise borrowed.
    let _ = unsafe {
        EnumDisplayMonitors(None, None, Some(collect), LPARAM(&raw mut handles as isize))
    };
    handles
        .into_iter()
        .filter_map(|handle| monitor_info(handle).ok())
        .collect()
}

fn monitor_info(handle: HMONITOR) -> anyhow::Result<Monitor> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = mem::size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `info` is a MONITORINFOEXW whose cbSize says so, and the pointer covers
    // the whole struct the call writes into.
    if !unsafe { GetMonitorInfoW(handle, (&raw mut info).cast::<MONITORINFO>()) }.as_bool() {
        bail!("GetMonitorInfoW failed for monitor {handle:?}");
    }
    let name_len = info
        .szDevice
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(info.szDevice.len());
    Ok(Monitor {
        device: String::from_utf16_lossy(&info.szDevice[..name_len]),
        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        bounds: info.monitorInfo.rcMonitor,
        work: info.monitorInfo.rcWork,
        handle,
    })
}

/// The screen edge the notch sticks to, flat side against it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    #[default]
    Top,
    Bottom,
    Left,
    Right,
}

/// Where the notch sits: a display, the edge it sticks to, and how far along that edge
/// its middle is, from 0 to 1 (left to right on the top and bottom edges, top to
/// bottom on the side edges).
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    /// Windows' device name; the primary display when `None` or disconnected.
    pub device: Option<String>,
    pub edge: Edge,
    pub position: f32,
}

impl Placement {
    /// Moves the window there at once. Before the first `show()` this keeps the window
    /// from appearing anywhere else first.
    ///
    /// # Errors
    ///
    /// Fails when Windows reports no display, or not its DPI.
    pub fn apply(
        &mut self,
        window: &slint::Window,
        size: slint::LogicalSize,
    ) -> anyhow::Result<()> {
        window.set_position(self.origin(size)?);
        Ok(())
    }

    /// The window's top-left corner for this placement, keeping the window on its
    /// display; the position is clamped to match. `size` is the window size in logical
    /// pixels, since Slint reports no size before the window exists.
    ///
    /// # Errors
    ///
    /// Fails when Windows reports no display, or not its DPI.
    pub fn origin(&mut self, size: slint::LogicalSize) -> anyhow::Result<slint::PhysicalPosition> {
        let area = Area::of(&self.monitor()?)?;
        let (x, y, position) = area.origin(size, self.edge, self.position);
        self.position = position;
        Ok(slint::PhysicalPosition::new(x, y))
    }

    /// Sticks the notch to whichever edge of whichever display is nearest `point`, in
    /// screen pixels, at the spot along that edge closest to it; where a drag lets go.
    /// Returns where the window belongs, leaving the move to the caller.
    ///
    /// # Errors
    ///
    /// Fails when Windows reports no display, or not its DPI.
    pub fn stick_near(
        &mut self,
        size: slint::LogicalSize,
        point: POINT,
    ) -> anyhow::Result<slint::PhysicalPosition> {
        // SAFETY: MonitorFromPoint has no preconditions; with DEFAULTTONEAREST it always
        // returns a display.
        let monitor = monitor_info(unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) })?;
        // Pixel counts are far inside f32's exact range.
        (self.edge, self.position) = Area::of(&monitor)?.nearest(point.x as f32, point.y as f32);
        self.device = Some(monitor.device);
        self.origin(size)
    }

    /// Puts the notch back where a new one starts, in the middle of the top edge, on the
    /// display it is on. Returns where the window belongs, as [`Placement::stick_near`] does.
    ///
    /// # Errors
    ///
    /// Fails when Windows reports no display, or not its DPI.
    pub fn reset(&mut self, size: slint::LogicalSize) -> anyhow::Result<slint::PhysicalPosition> {
        (self.edge, self.position) = (Edge::Top, 0.5);
        self.origin(size)
    }

    fn monitor(&self) -> anyhow::Result<Monitor> {
        let mut monitors = monitors();
        let index = monitors
            .iter()
            .position(|monitor| Some(monitor.device.as_str()) == self.device.as_deref())
            .or_else(|| monitors.iter().position(|monitor| monitor.primary))
            .context("Windows reports no display")?;
        Ok(monitors.swap_remove(index))
    }
}

/// A display as the notch uses it, in physical pixels: from the top of the display down
/// to the bottom of its work area, and across its work area, so the notch never covers a
/// taskbar.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Area {
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
    scale: f32,
}

impl Area {
    fn of(monitor: &Monitor) -> anyhow::Result<Self> {
        // Pixel counts are far inside f32's exact range.
        Ok(Self {
            left: monitor.work.left as f32,
            right: monitor.work.right as f32,
            top: monitor.bounds.top as f32,
            bottom: monitor.work.bottom as f32,
            scale: monitor_scale(monitor.handle)?,
        })
    }

    /// The window's top-left corner for a placement, keeping the whole window on the
    /// display, and the position that leaves.
    fn origin(self, size: slint::LogicalSize, edge: Edge, position: f32) -> (i32, i32, f32) {
        let (width, height) = (size.width * self.scale, size.height * self.scale);
        // The window's middle along the edge, kept far enough in for the whole window.
        let along = |start: f32, end: f32, length: f32| {
            let half = length / 2.0;
            let middle = (start + position * (end - start))
                .clamp(start + half, (end - half).max(start + half));
            (middle - half, (middle - start) / (end - start))
        };
        let (x, y, position) = match edge {
            Edge::Top | Edge::Bottom => {
                let (x, position) = along(self.left, self.right, width);
                let y = if edge == Edge::Top {
                    self.top
                } else {
                    self.bottom - height
                };
                (x, y, position)
            }
            Edge::Left | Edge::Right => {
                let (y, position) = along(self.top, self.bottom, height);
                let x = if edge == Edge::Left {
                    self.left
                } else {
                    self.right - width
                };
                (x, y, position)
            }
        };
        // Rounding to whole pixels is intended.
        (x.round() as i32, y.round() as i32, position)
    }

    /// The edge nearest `(x, y)` and the spot along it closest to that point.
    fn nearest(self, x: f32, y: f32) -> (Edge, f32) {
        let distances = [
            (Edge::Top, y - self.top),
            (Edge::Bottom, self.bottom - y),
            (Edge::Left, x - self.left),
            (Edge::Right, self.right - x),
        ];
        let (edge, _) = distances
            .into_iter()
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
            .expect("there are four edges");
        let position = match edge {
            Edge::Top | Edge::Bottom => (x - self.left) / (self.right - self.left),
            Edge::Left | Edge::Right => (y - self.top) / (self.bottom - self.top),
        };
        (edge, position.clamp(0.0, 1.0))
    }
}

fn monitor_scale(monitor: HMONITOR) -> anyhow::Result<f32> {
    let (mut dpi_x, mut dpi_y) = (0u32, 0u32);
    // SAFETY: both out-pointers point at live u32 locals.
    unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }
        .with_context(|| format!("GetDpiForMonitor failed for monitor {monitor:?}"))?;
    // DPI values are small integers, so the f32 conversion is exact.
    Ok(dpi_x as f32 / BASE_DPI)
}

/// The native window behind the Slint notch window.
#[derive(Debug)]
pub struct NotchWindow {
    hwnd: HWND,
    /// The window that had the keyboard before the notch took it.
    came_from: Cell<Option<HWND>>,
}

impl NotchWindow {
    /// Finds the native handle of a Slint window.
    ///
    /// # Errors
    ///
    /// Fails until Slint has created the native window, which happens after the event
    /// loop starts, and for any non-Win32 window.
    pub fn attach(window: &slint::Window) -> anyhow::Result<Self> {
        let handle = window.window_handle();
        let raw = handle
            .window_handle()
            .context("slint has not created the native window yet")?
            .as_raw();
        let RawWindowHandle::Win32(win32) = raw else {
            bail!("expected a Win32 window handle, got {raw:?}");
        };
        let hwnd = HWND(win32.hwnd.get() as *mut c_void);
        Ok(Self {
            hwnd,
            came_from: Cell::new(None),
        })
    }

    /// Shows the window on the taskbar, keeps clicks from stealing focus, and drops the
    /// caption and frame styles.
    ///
    /// winit keeps a caption on frameless windows and hides it in `WM_NCCALCSIZE`. Once
    /// the window has a region, Windows paints that caption over the notch whenever the
    /// window is activated, as it is for the right-click menu; a plain popup has none.
    pub fn apply_tool_styles(&self) {
        let frame = WS_CAPTION | WS_SYSMENU | WS_SIZEBOX | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;
        // SAFETY: `hwnd` is a live window owned by this thread's Slint event loop.
        unsafe {
            let style = GetWindowLongPtrW(self.hwnd, GWL_STYLE);
            let style = (style & !(frame.0 as isize)) | WS_POPUP.0 as isize;
            let ex_style = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let ex_style = (ex_style & !((WS_EX_TOOLWINDOW | WS_EX_WINDOWEDGE).0 as isize))
                | WS_EX_APPWINDOW.0 as isize
                | WS_EX_NOACTIVATE.0 as isize;
            // The taskbar only re-reads the style when the window is shown again.
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            SetWindowLongPtrW(self.hwnd, GWL_STYLE, style);
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex_style);
            // Style changes to the frame apply only after this.
            let _ = SetWindowPos(
                self.hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        self.take_over_procedure();
    }

    /// Puts [`notch_procedure`] in front of winit's window procedure.
    fn take_over_procedure(&self) {
        // SAFETY: `hwnd` is a live window of this thread. The previous procedure is saved
        // before the new one can run, and the new one only forwards to it.
        unsafe {
            let ours = notch_procedure as unsafe extern "system" fn(_, _, _, _) -> _;
            let previous = SetWindowLongPtrW(self.hwnd, GWLP_WNDPROC, ours as usize as isize);
            // SAFETY: a window procedure address read back as an integer is that
            // procedure; 0 would mean none, which `WNDPROC` models as `None`.
            let previous = mem::transmute::<isize, WNDPROC>(previous);
            if WINIT_WNDPROC.set(previous).is_err() {
                // Installed twice; put the first one back rather than forward to ourselves.
                SetWindowLongPtrW(
                    self.hwnd,
                    GWLP_WNDPROC,
                    previous.map_or(0, |p| p as usize as isize),
                );
            }
        }
    }

    /// Hides the window behind Slint's back: hiding Slint's last window would end the
    /// event loop.
    ///
    /// Cloaked, it takes no clicks but still paints. A window hidden with `ShowWindow`
    /// never paints, so Slint would ask for its next frame at every screen refresh.
    pub fn hide(&self) {
        let _ = set_frame_attribute(self.hwnd, DWMWA_CLOAK, &BOOL::from(true));
        // A cloaked window would keep the keyboard.
        self.deactivate();
    }

    /// Shows the window again after [`NotchWindow::hide`], without taking focus.
    pub fn show(&self) {
        let _ = set_frame_attribute(self.hwnd, DWMWA_CLOAK, &BOOL::from(false));
    }

    /// Whether the window shows, which it does not after [`NotchWindow::hide`].
    #[must_use]
    pub fn is_visible(&self) -> bool {
        !is_cloaked(self.hwnd)
    }

    /// Runs `handler` on the UI thread whenever a claimed [`Shortcut`] is pressed while the
    /// notch is visible. It runs inside the window procedure, so it should defer any work
    /// that changes the window.
    pub fn on_shortcut(&self, handler: impl Fn(Shortcut) + 'static) {
        ON_SHORTCUT.with_borrow_mut(|slot| *slot = Some(Box::new(handler)));
    }

    /// Claims the [`Shortcut`]s from every other app. A key another app already holds
    /// stays with it.
    pub fn claim_shortcuts(&self) {
        for shortcut in Shortcut::REQUEST {
            let modifiers = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
            // SAFETY: `hwnd` is a live window of this thread, which receives WM_HOTKEY.
            let _ = unsafe {
                RegisterHotKey(
                    Some(self.hwnd),
                    shortcut.id(),
                    modifiers,
                    shortcut.key().0.into(),
                )
            };
        }
    }

    /// Gives the [`Shortcut`]s back to other apps; harmless when they were not claimed.
    pub fn release_shortcuts(&self) {
        for shortcut in Shortcut::REQUEST {
            // SAFETY: `hwnd` is a live window of this thread.
            let _ = unsafe { UnregisterHotKey(Some(self.hwnd), shortcut.id()) };
        }
    }

    /// Registers or releases the opt-in shortcut that opens and pins the panel.
    pub fn set_panel_shortcut(&self, enabled: bool) {
        let shortcut = Shortcut::OpenPanel;
        if enabled {
            let modifiers = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
            // SAFETY: `hwnd` is a live window of this thread, which receives WM_HOTKEY.
            let _ = unsafe {
                RegisterHotKey(
                    Some(self.hwnd),
                    shortcut.id(),
                    modifiers,
                    shortcut.key().0.into(),
                )
            };
        } else {
            // SAFETY: `hwnd` is a live window of this thread.
            let _ = unsafe { UnregisterHotKey(Some(self.hwnd), shortcut.id()) };
        }
    }

    /// Makes the notch the foreground window with the keyboard focus, so it takes typing.
    /// Clicks never do this, because the window does not activate on its own; call it from
    /// a click on the notch or one of its [`Shortcut`]s, which Windows then allows.
    pub fn activate(&self) {
        if !self.has_keyboard() {
            // SAFETY: the call takes no arguments.
            let front = unsafe { GetForegroundWindow() };
            self.came_from.set(Some(front));
        }
        // SAFETY: `hwnd` is a live window of this thread, the one SetFocus requires.
        unsafe {
            let _ = SetForegroundWindow(self.hwnd);
            let _ = SetFocus(Some(self.hwnd));
        }
    }

    /// Whether the notch is the foreground window, which the keyboard goes to.
    #[must_use]
    pub fn has_keyboard(&self) -> bool {
        // SAFETY: the call takes no arguments.
        unsafe { GetForegroundWindow() == self.hwnd }
    }

    /// Gives the keyboard back to the window [`NotchWindow::activate`] took it from, unless
    /// another window has taken it since.
    pub fn deactivate(&self) {
        if let Some(came_from) = self.came_from.take().filter(|_| self.has_keyboard()) {
            // SAFETY: the call refuses a handle whose window is gone.
            let _ = unsafe { SetForegroundWindow(came_from) };
        }
    }

    /// Limits drawing and mouse input to `outline`; clicks outside it reach the windows
    /// below.
    pub fn clip_to(&self, outline: Outline) {
        let Outline { body, shoulders } = outline;
        // SAFETY: `hwnd` is live. CombineRgn copies `part`, which we then delete. On
        // success the system owns `region`; on failure we still own it and delete it.
        unsafe {
            let region = CreateRectRgn(body.left, body.top, body.right, body.bottom);
            let part = CreateRectRgn(
                shoulders.left,
                shoulders.top,
                shoulders.right,
                shoulders.bottom,
            );
            CombineRgn(Some(region), Some(region), Some(part), RGN_OR);
            let _ = DeleteObject(part.into());
            if SetWindowRgn(self.hwnd, Some(region), true) == 0 {
                let _ = DeleteObject(region.into());
            }
        }
    }
}

/// The notch's window procedure: drops the frame painting Windows does on activation,
/// answers [`Shortcut`]s, and passes everything else to winit.
///
/// Even without caption styles, Windows paints a title bar over a window that has a
/// region when it is activated or deactivated, which clicking the notch and opening its
/// menu do.
unsafe extern "system" fn notch_procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        // Activation still changes; only the repaint is skipped. TRUE lets it deactivate.
        WM_NCACTIVATE => LRESULT(1),
        // The notch has no frame to paint.
        WM_NCPAINT => LRESULT(0),
        WM_HOTKEY => {
            // A notch hidden behind a fullscreen app shows no request to answer.
            if let (false, Some(shortcut)) = (is_cloaked(hwnd), Shortcut::from_id(wparam.0)) {
                ON_SHORTCUT.with_borrow(|handler| {
                    if let Some(handler) = handler {
                        handler(shortcut);
                    }
                });
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let winit = WINIT_WNDPROC.get().copied().flatten();
            // SAFETY: as below; winit paints the frame through Slint before returning.
            let result = unsafe { CallWindowProcW(winit, hwnd, message, wparam, lparam) };
            if let Some(to) = MOVE_AFTER_PAINT.take() {
                let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
                // SAFETY: `hwnd` is the live window this procedure belongs to.
                let _ = unsafe { SetWindowPos(hwnd, None, to.x, to.y, 0, 0, flags) };
            }
            result
        }
        _ => {
            let winit = WINIT_WNDPROC.get().copied().flatten();
            // SAFETY: `winit` is the procedure this window had before ours, and these are
            // the arguments Windows passed us for it.
            unsafe { CallWindowProcW(winit, hwnd, message, wparam, lparam) }
        }
    }
}

/// Shows the right-click menu with `items` at `at` on the screen, and waits for a pick.
///
/// The menu belongs to a hidden helper window, not the notch. A menu's owner has to be
/// the foreground window, and activating the notch makes Windows paint a caption over
/// it, whatever its styles say.
///
/// Returns `None` when the menu is dismissed or cannot be shown.
#[must_use]
pub fn show_menu(at: POINT, items: &MenuItems) -> Option<MenuChoice> {
    // SAFETY: the helper window and the menu are created, used and destroyed here on
    // this thread; the helper owns the menu while it tracks.
    let picked = unsafe {
        let owner = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )
        .ok()?;
        let picked = CreatePopupMenu().ok().and_then(|menu| {
            let picked = fill_menu(menu, items).ok().and_then(|()| {
                // Without this the menu does not close when clicking elsewhere.
                let _ = SetForegroundWindow(owner);
                let flags = TPM_RETURNCMD | TPM_RIGHTBUTTON;
                let id = TrackPopupMenu(menu, flags, at.x, at.y, None, owner, None);
                // The TrackPopupMenu docs advise this, so the next menu closes properly.
                let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
                usize::try_from(id.0).ok()
            });
            let _ = DestroyMenu(menu);
            picked
        });
        let _ = DestroyWindow(owner);
        picked?
    };
    match picked {
        MENU_QUIT => Some(MenuChoice::Quit),
        MENU_SETTINGS => Some(MenuChoice::Settings),
        MENU_ADD_HOOKS => Some(MenuChoice::AddHooks),
        MENU_PAUSE if items.pause_left.is_some() => Some(MenuChoice::ResumeAlerts),
        MENU_PAUSE => Some(MenuChoice::PauseAlerts),
        id => id
            .checked_sub(MENU_FIRST_PROVIDER)
            .and_then(|index| Provider::ALL.get(index))
            .map(|&provider| MenuChoice::Show(provider)),
    }
}

/// "Pause alerts for 1 hour", or "Resume alerts (42m left)" with the minutes rounded up,
/// so the item never offers to end a pause that is over.
fn pause_label(left: Option<Duration>) -> String {
    left.map_or_else(
        || "Pause alerts for 1 hour".to_owned(),
        |left| {
            format!(
                "Resume alerts ({}m left)",
                left.as_secs().div_ceil(60).max(1)
            )
        },
    )
}

/// Adds `items`, Settings and Quit to an empty popup menu.
///
/// # Safety
///
/// `menu` must be a live menu handle.
unsafe fn fill_menu(menu: HMENU, items: &MenuItems) -> windows::core::Result<()> {
    // Each choice keeps its `Provider::ALL` index in its id, so a pick maps back.
    let listed: Vec<(usize, Provider)> = Provider::ALL
        .into_iter()
        .enumerate()
        .filter(|(_, provider)| items.tracked.contains(provider))
        .collect();
    let position = |index: usize| u32::try_from(index).expect("menu positions are small");
    // SAFETY: the caller guarantees `menu` is live; every string outlives its call.
    unsafe {
        for &(index, provider) in &listed {
            let id = MENU_FIRST_PROVIDER + index;
            AppendMenuW(menu, MF_STRING, id, &HSTRING::from(provider.name()))?;
        }
        if let Some(checked) = listed.iter().position(|&(_, p)| Some(p) == items.shown) {
            let last = position(listed.len() - 1);
            CheckMenuRadioItem(menu, 0, last, position(checked), MF_BYPOSITION.0)?;
        }
        if !listed.is_empty() {
            AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null())?;
        }
        if items.hooks_missing {
            AppendMenuW(menu, MF_STRING, MENU_ADD_HOOKS, w!("Add Claude Code hooks"))?;
        }
        let pause = HSTRING::from(pause_label(items.pause_left));
        AppendMenuW(menu, MF_STRING, MENU_PAUSE, &pause)?;
        AppendMenuW(menu, MF_STRING, MENU_SETTINGS, w!("Settings…"))?;
        AppendMenuW(menu, MF_STRING, MENU_QUIT, w!("Quit notchling"))
    }
}

/// The middle of `rect`.
#[must_use]
pub fn center(rect: RECT) -> POINT {
    POINT {
        x: (rect.left + rect.right) / 2,
        y: (rect.top + rect.bottom) / 2,
    }
}

/// The smallest rectangle holding both `a` and `b`.
#[must_use]
pub fn union(a: RECT, b: RECT) -> RECT {
    RECT {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

/// The rectangle, in physical pixels, that holds a shape of the given logical size
/// inside a window of the given logical size: against the window side that faces
/// `edge`, and centered the other way.
///
/// Rounds outward so anti-aliased edges are never cut off.
#[must_use]
pub fn shape_rect(
    window: slint::LogicalSize,
    shape: slint::LogicalSize,
    scale: f32,
    edge: Edge,
) -> RECT {
    let centered = |window: f32, shape: f32| (window - shape) / 2.0;
    let left = match edge {
        Edge::Top | Edge::Bottom => centered(window.width, shape.width),
        Edge::Left => 0.0,
        Edge::Right => window.width - shape.width,
    };
    let top = match edge {
        Edge::Left | Edge::Right => centered(window.height, shape.height),
        Edge::Top => 0.0,
        Edge::Bottom => window.height - shape.height,
    };
    // Pixel coordinates are far inside i32 range; truncation after floor/ceil is intended.
    RECT {
        left: (left * scale).floor() as i32,
        top: (top * scale).floor() as i32,
        right: ((left + shape.width) * scale).ceil() as i32,
        bottom: ((top + shape.height) * scale).ceil() as i32,
    }
}

/// The notch's outline in physical pixels: its body, and the strip along its screen edge
/// that holds the shoulders. The space beside the body, past the shoulders, is left out,
/// so clicks there reach the windows below.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outline {
    pub body: RECT,
    pub shoulders: RECT,
}

impl Outline {
    /// The outline of a shape as [`shape_rect`] places it, whose shoulders reach `reach`
    /// logical pixels along the edge and `depth` out from it.
    #[must_use]
    pub fn new(
        window: slint::LogicalSize,
        shape: slint::LogicalSize,
        reach: f32,
        depth: f32,
        scale: f32,
        edge: Edge,
    ) -> Self {
        let outer = shape_rect(window, shape, scale, edge);
        // Rounded so both parts err outward. Truncation after floor/ceil is intended.
        let inset = (reach * scale).floor() as i32;
        let depth = (depth * scale).ceil() as i32;
        let (body, shoulders) = match edge {
            Edge::Top | Edge::Bottom => (
                RECT {
                    left: outer.left + inset,
                    right: outer.right - inset,
                    ..outer
                },
                if edge == Edge::Top {
                    RECT {
                        bottom: outer.top + depth,
                        ..outer
                    }
                } else {
                    RECT {
                        top: outer.bottom - depth,
                        ..outer
                    }
                },
            ),
            Edge::Left | Edge::Right => (
                RECT {
                    top: outer.top + inset,
                    bottom: outer.bottom - inset,
                    ..outer
                },
                if edge == Edge::Left {
                    RECT {
                        right: outer.left + depth,
                        ..outer
                    }
                } else {
                    RECT {
                        left: outer.right - depth,
                        ..outer
                    }
                },
            ),
        };
        Self { body, shoulders }
    }

    /// An outline holding both `self` and `other`.
    #[must_use]
    pub fn union(self, other: Self) -> Self {
        Self {
            body: union(self.body, other.body),
            shoulders: union(self.shoulders, other.shoulders),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use windows::Win32::Graphics::Gdi::{RDW_INTERNALPAINT, RedrawWindow};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetMenuItemCount, GetMenuItemID, MSG, PM_REMOVE, PeekMessageW, WS_VISIBLE,
    };

    use super::*;

    /// A visible window of one pixel, which Windows destroys with the test's thread.
    fn popup() -> NotchWindow {
        // SAFETY: the class is one of Windows' own and every pointer is null.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                PCWSTR::null(),
                WS_POPUP | WS_VISIBLE,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )
        };
        NotchWindow {
            hwnd: hwnd.expect("a popup needs no parent"),
            came_from: Cell::new(None),
        }
    }

    #[test]
    fn a_hidden_window_still_paints() {
        let native = popup();
        assert!(native.is_visible());
        native.hide();
        assert!(!native.is_visible());
        // SAFETY: the window is this thread's, and the message is written to a live value.
        let paints = unsafe {
            // What winit does when Slint asks for a frame.
            let _ = RedrawWindow(Some(native.hwnd), None, None, RDW_INTERNALPAINT);
            let mut message = MSG::default();
            PeekMessageW(
                &mut message,
                Some(native.hwnd),
                WM_PAINT,
                WM_PAINT,
                PM_REMOVE,
            )
        };
        assert!(
            paints.as_bool(),
            "Slint would ask again at every screen refresh"
        );
        native.show();
        assert!(native.is_visible());
    }

    #[test]
    fn a_hidden_notch_ignores_its_shortcuts() {
        let native = popup();
        let pressed = Rc::new(Cell::new(0));
        let count = Rc::clone(&pressed);
        native.on_shortcut(move |_| count.set(count.get() + 1));
        let press = || {
            let id = WPARAM(Shortcut::OpenPanel.id() as usize);
            // SAFETY: the window is this thread's, and WM_HOTKEY carries no pointers.
            unsafe { notch_procedure(native.hwnd, WM_HOTKEY, id, LPARAM(0)) };
            pressed.get()
        };
        assert_eq!(press(), 1);
        native.hide();
        assert_eq!(press(), 1, "a game in front keeps its keys");
        native.show();
        assert_eq!(press(), 2);
    }

    #[test]
    fn the_menu_offers_missing_hooks_above_settings() {
        let ids = |hooks_missing| {
            let items = MenuItems {
                shown: Some(Provider::Claude),
                tracked: &[Provider::Claude],
                hooks_missing,
                pause_left: None,
            };
            // SAFETY: the menu is created, read and destroyed here, and never shown.
            unsafe {
                let menu = CreatePopupMenu().expect("a menu needs no window");
                fill_menu(menu, &items).expect("the menu is live");
                let count = GetMenuItemCount(Some(menu));
                let ids: Vec<u32> = (0..count).map(|at| GetMenuItemID(menu, at)).collect();
                DestroyMenu(menu).expect("the menu is live");
                ids
            }
        };
        assert_eq!(ids(false), [10, 0, 4, 2, 1]);
        assert_eq!(ids(true), [10, 0, 3, 4, 2, 1]);
    }

    #[test]
    fn the_pause_item_counts_down_in_minutes_rounded_up() {
        assert_eq!(pause_label(None), "Pause alerts for 1 hour");
        let label = |secs| pause_label(Some(Duration::from_secs(secs)));
        assert_eq!(label(3600), "Resume alerts (60m left)");
        assert_eq!(label(41 * 60 + 1), "Resume alerts (42m left)");
        assert_eq!(label(0), "Resume alerts (1m left)");
    }

    #[test]
    fn outline_leaves_out_the_space_beside_the_body() {
        let window = slint::LogicalSize::new(520.0, 280.0);
        let shape = slint::LogicalSize::new(190.0, 30.0);
        let parts = |edge| {
            let Outline { body, shoulders } = Outline::new(window, shape, 14.0, 14.0, 1.0, edge);
            let sides = |rect: RECT| (rect.left, rect.top, rect.right, rect.bottom);
            (sides(body), sides(shoulders))
        };
        assert_eq!(parts(Edge::Top), ((179, 0, 341, 30), (165, 0, 355, 14)));
        assert_eq!(
            parts(Edge::Bottom),
            ((179, 250, 341, 280), (165, 266, 355, 280))
        );
        let tall = slint::LogicalSize::new(30.0, 190.0);
        let Outline { body, shoulders } = Outline::new(window, tall, 14.0, 14.0, 1.0, Edge::Right);
        assert_eq!((body.top, body.bottom), (59, 221));
        assert_eq!((shoulders.left, shoulders.right), (506, 520));
    }

    #[test]
    fn long_shoulders_narrow_the_body_and_keep_their_depth() {
        let window = slint::LogicalSize::new(520.0, 280.0);
        let shape = slint::LogicalSize::new(242.0, 32.0);
        let Outline { body, shoulders } = Outline::new(window, shape, 26.0, 14.0, 1.0, Edge::Top);
        assert_eq!((body.left, body.right, body.bottom), (165, 355, 32));
        assert_eq!(
            (shoulders.left, shoulders.right, shoulders.bottom),
            (139, 381, 14)
        );
    }

    #[test]
    fn union_holds_both_rectangles() {
        let wide = RECT {
            left: 0,
            top: 0,
            right: 460,
            bottom: 30,
        };
        let tall = RECT {
            left: 100,
            top: 0,
            right: 360,
            bottom: 196,
        };
        let both = RECT {
            left: 0,
            top: 0,
            right: 460,
            bottom: 196,
        };
        assert_eq!(union(wide, tall), both);
        assert_eq!(union(both, wide), both);
    }

    #[test]
    fn there_is_one_primary_monitor() {
        let monitors = monitors();
        let primaries = monitors.iter().filter(|monitor| monitor.primary).count();
        assert_eq!(primaries, 1, "{monitors:?}");
        assert!(monitors.iter().all(|monitor| !monitor.device.is_empty()));
    }

    #[test]
    fn shape_rect_sits_against_its_edge() {
        let window = slint::LogicalSize::new(520.0, 280.0);
        let shape = slint::LogicalSize::new(190.0, 30.0);
        let at = |edge| {
            let rect = shape_rect(window, shape, 1.0, edge);
            (rect.left, rect.top, rect.right, rect.bottom)
        };
        assert_eq!(at(Edge::Top), (165, 0, 355, 30));
        assert_eq!(at(Edge::Bottom), (165, 250, 355, 280));
        assert_eq!(at(Edge::Left), (0, 125, 190, 155));
        assert_eq!(at(Edge::Right), (330, 125, 520, 155));
    }

    #[test]
    fn shape_rect_rounds_outward_when_scaled() {
        let window = slint::LogicalSize::new(520.0, 280.0);
        let rect = shape_rect(
            window,
            slint::LogicalSize::new(191.0, 30.5),
            1.25,
            Edge::Top,
        );
        // Unrounded: left 205.625, right 444.375, bottom 38.125.
        assert_eq!(
            (rect.left, rect.right, rect.bottom),
            (205, 445, 39),
            "{rect:?}"
        );
    }

    /// A 1920x1080 display at 125% with a 48-pixel taskbar along the bottom.
    fn area() -> Area {
        Area {
            left: 0.0,
            right: 1920.0,
            top: 0.0,
            bottom: 1032.0,
            scale: 1.25,
        }
    }

    #[test]
    fn notch_sits_against_its_edge() {
        // 520 x 280 logical is 650 x 350 physical.
        let size = slint::LogicalSize::new(520.0, 280.0);
        assert_eq!(area().origin(size, Edge::Top, 0.5), (635, 0, 0.5));
        assert_eq!(area().origin(size, Edge::Bottom, 0.5), (635, 682, 0.5));
        assert_eq!(area().origin(size, Edge::Left, 0.5), (0, 341, 0.5));
        assert_eq!(area().origin(size, Edge::Right, 0.5), (1270, 341, 0.5));
        let (x, _, position) = area().origin(size, Edge::Top, 0.0);
        assert_eq!((x, position), (0, 325.0 / 1920.0), "kept on the display");
    }

    #[test]
    fn dropped_notch_sticks_to_the_nearest_edge() {
        assert_eq!(area().nearest(960.0, 100.0), (Edge::Top, 0.5));
        assert_eq!(area().nearest(960.0, 1000.0), (Edge::Bottom, 0.5));
        assert_eq!(area().nearest(50.0, 516.0), (Edge::Left, 0.5));
        assert_eq!(area().nearest(1900.0, 258.0), (Edge::Right, 0.25));
        let (edge, _) = area().nearest(-40.0, 5000.0);
        assert_eq!(
            edge,
            Edge::Bottom,
            "points off the display still find an edge"
        );
    }
}
