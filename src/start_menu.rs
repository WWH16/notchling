//! notchling's entry in the Start menu: a shortcut to this exe in the current user's
//! Programs folder. From there it shows in Start's search, and Start's own menu can pin
//! it to the taskbar, which Windows lets no app do for itself.

use std::env;
use std::path::PathBuf;

use anyhow::Context;
use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize, IPersistFile,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{HSTRING, Interface};

/// Where the shortcut lives: `notchling.lnk` in the current user's Start menu Programs.
fn path() -> anyhow::Result<PathBuf> {
    let roaming = env::var_os("APPDATA").context("APPDATA is not set")?;
    Ok(PathBuf::from(roaming)
        .join(r"Microsoft\Windows\Start Menu\Programs")
        .join("notchling.lnk"))
}

/// Whether the Start menu has a notchling shortcut.
#[must_use]
pub fn listed() -> bool {
    path().is_ok_and(|path| path.exists())
}

/// Adds the shortcut to this exe, or points an existing one here.
///
/// # Errors
///
/// Fails when the exe or the Start menu folder cannot be located, or when Windows
/// cannot create or save the shortcut.
pub fn add() -> anyhow::Result<()> {
    let exe = env::current_exe().context("locating notchling.exe")?;
    let link = path()?;
    // SAFETY: COM is initialised on this thread for the calls below and released after
    // them, unless the thread already uses another apartment, which COM serves as is.
    let initialised = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let release = initialised.is_ok();
    if initialised.is_err() && initialised != RPC_E_CHANGED_MODE {
        return Err(windows::core::Error::from(initialised)).context("starting COM");
    }
    // SAFETY: every string outlives the call it is passed to; the interfaces are
    // dropped before COM is released.
    let saved = unsafe {
        (|| -> windows::core::Result<()> {
            let shortcut: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            shortcut.SetPath(&HSTRING::from(exe.as_path()))?;
            if let Some(folder) = exe.parent() {
                shortcut.SetWorkingDirectory(&HSTRING::from(folder))?;
            }
            shortcut.SetDescription(&HSTRING::from(
                "A notch for AI usage and Claude Code requests",
            ))?;
            shortcut
                .cast::<IPersistFile>()?
                .Save(&HSTRING::from(link.as_path()), true)
        })()
    };
    if release {
        // SAFETY: balances the successful CoInitializeEx above, on the same thread.
        unsafe { CoUninitialize() };
    }
    saved.with_context(|| format!("saving {}", link.display()))
}
