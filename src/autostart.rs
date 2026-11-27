//! Starting notchling when the user signs in to Windows: a value named `notchling`
//! under the current user's `Run` key, holding this exe's quoted path. The registry is
//! the only record, so Settings always shows what Windows will do.

use std::env;
use std::mem;
use std::path::Path;

use anyhow::{Context, bail};
use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::core::w;

/// The longest Run value read back, in UTF-16 units; a longer one reads as not ours.
const MAX_COMMAND: usize = 1024;

/// The Run value for `exe`: its path in quotes, since it may hold spaces.
fn command(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

/// Whether notchling starts with Windows from this exe. A value left by a copy that has
/// since moved does not count, so turning it on again points it here.
#[must_use]
pub fn enabled() -> bool {
    let Ok(exe) = env::current_exe() else {
        return false;
    };
    read().is_some_and(|value| value.eq_ignore_ascii_case(&command(&exe)))
}

/// The `notchling` Run value, if there is one.
fn read() -> Option<String> {
    let mut buffer = [0u16; MAX_COMMAND];
    let mut size = u32::try_from(mem::size_of_val(&buffer)).ok()?;
    // SAFETY: the key and value names are static wide strings; RRF_RT_REG_SZ makes the
    // call write at most `size` bytes into `buffer`, which outlives it.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Run"),
            w!("notchling"),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status.is_err() {
        return None;
    }
    let end = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(MAX_COMMAND);
    Some(String::from_utf16_lossy(&buffer[..end]))
}

/// Turns starting with Windows on, from this exe, or off.
///
/// # Errors
///
/// Fails when the exe cannot be located or the Run key cannot be changed.
pub fn set(on: bool) -> anyhow::Result<()> {
    if !on {
        // SAFETY: the key and value names are static wide strings.
        let status = unsafe {
            RegDeleteKeyValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Windows\CurrentVersion\Run"),
                w!("notchling"),
            )
        };
        // A value that was never there is already off.
        if status.is_err() && status != ERROR_FILE_NOT_FOUND {
            bail!("removing notchling from the Windows Run key: {status:?}");
        }
        return Ok(());
    }
    let exe = env::current_exe().context("locating notchling.exe")?;
    let wide: Vec<u16> = command(&exe).encode_utf16().chain([0]).collect();
    let bytes = u32::try_from(mem::size_of_val(wide.as_slice())).context("exe path too long")?;
    // SAFETY: the key and value names are static wide strings, and `wide` is a
    // nul-terminated UTF-16 string of `bytes` bytes that outlives the call.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Run"),
            w!("notchling"),
            REG_SZ.0,
            Some(wide.as_ptr().cast()),
            bytes,
        )
    };
    status
        .ok()
        .context("adding notchling to the Windows Run key")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_quotes_a_path_with_spaces() {
        let exe = Path::new(r"C:\Program Files\notchling\notchling.exe");
        assert_eq!(
            command(exe),
            r#""C:\Program Files\notchling\notchling.exe""#
        );
    }
}
