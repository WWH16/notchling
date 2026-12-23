//! Process lookups: the window a Claude Code session runs in, and when a session has ended.

use std::collections::HashMap;
use std::mem;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::process;

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetForegroundWindow, GetShellWindow, GetWindow, GetWindowTextLengthW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, SW_RESTORE, SetForegroundWindow,
    ShowWindow,
};
use windows::core::BOOL;

/// How far up the tree to walk. Claude Code sits a few levels above the hook, and
/// the terminal or desktop app a few more.
const MAX_ANCESTORS: usize = 16;

/// Process ids from this process's parent upward, nearest first. Empty when the
/// process table cannot be read.
#[must_use]
pub fn ancestors() -> Vec<u32> {
    let parents = parent_map().unwrap_or_default();
    ancestors_of(process::id(), &parents)
}

/// Walks `parents` upward from `pid`, stopping at the root, a cycle, or the limit.
fn ancestors_of(pid: u32, parents: &HashMap<u32, u32>) -> Vec<u32> {
    let mut chain = Vec::new();
    let mut current = pid;
    while let Some(&parent) = parents.get(&current) {
        // Pid 0 is the idle process; a repeat means a reused pid formed a loop.
        if parent == 0 || parent == pid || chain.contains(&parent) || chain.len() == MAX_ANCESTORS {
            break;
        }
        chain.push(parent);
        current = parent;
    }
    chain
}

/// Blocks until process `pid` has ended. Returns at once when it already has.
pub fn wait_for_end(pid: u32) {
    // SAFETY: the fresh handle is owned by `OwnedHandle`, which outlives the wait on it.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
            return;
        };
        let process = OwnedHandle::from_raw_handle(process.0);
        WaitForSingleObject(HANDLE(process.as_raw_handle()), INFINITE);
    }
}

/// Brings the window of the nearest process in `pids` to the front, e.g. the terminal
/// or desktop app a Claude Code session runs in. Returns whether a window was found.
pub fn focus_first_window(pids: &[u32]) -> bool {
    let Some((hwnd, _)) = session_window(pids) else {
        return false;
    };
    // SAFETY: `hwnd` came from EnumWindows a moment ago; a window that closed since
    // only makes these calls fail, which is harmless.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd).as_bool()
    }
}

/// Whether the session under `pids` still has a window to bring to the front.
#[must_use]
pub fn has_window(pids: &[u32]) -> bool {
    session_window(pids).is_some()
}

/// Whether the window the session under `pids` runs in is the one in front, so the user
/// is already looking at it. An app with several sessions, such as the Claude desktop
/// app, counts for each of them: which one it shows cannot be told from outside.
#[must_use]
pub fn window_in_front(pids: &[u32]) -> bool {
    // SAFETY: GetForegroundWindow has no preconditions.
    let active = owner(unsafe { GetForegroundWindow() });
    let front = front_process(active, &app_windows(), process::id());
    session_window(pids).is_some_and(|(_, pid)| Some(pid) == front)
}

/// The process whose window the user looks at: the `active` one, or the frontmost of
/// `windows` beneath the notch while that is active, as after a click on it. `own` is the
/// notch's process.
fn front_process(active: Option<u32>, windows: &[(HWND, u32)], own: u32) -> Option<u32> {
    active.filter(|&pid| pid != own).or_else(|| {
        let mut owners = windows.iter().map(|&(_, pid)| pid);
        owners.find(|&pid| pid != own)
    })
}

/// The window of the nearest process in `pids` that has one, and that process's id.
fn session_window(pids: &[u32]) -> Option<(HWND, u32)> {
    // SAFETY: GetShellWindow has no preconditions.
    let shell = owner(unsafe { GetShellWindow() });
    nearest_window(pids, &app_windows(), shell)
}

/// The first of `windows` that belongs to the nearest process in `pids` with any. `shell`
/// started most apps, but an open folder, its window, is never the one a session runs in.
fn nearest_window(
    pids: &[u32],
    windows: &[(HWND, u32)],
    shell: Option<u32>,
) -> Option<(HWND, u32)> {
    pids.iter()
        .filter(|&&pid| Some(pid) != shell)
        .find_map(|pid| windows.iter().find(|(_, owner)| owner == pid).copied())
}

/// The process `hwnd` belongs to; `None` for no window, or one that closed.
fn owner(hwnd: HWND) -> Option<u32> {
    let mut pid = 0;
    // SAFETY: a null or dead handle only makes the call return 0.
    let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    (thread != 0).then_some(pid)
}

/// Visible, titled, unowned top-level windows with their process ids, front to back.
fn app_windows() -> Vec<(HWND, u32)> {
    unsafe extern "system" fn collect(hwnd: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the Vec passed to EnumWindows below, alive for the call.
        let found = unsafe { &mut *(found.0 as *mut Vec<(HWND, u32)>) };
        // SAFETY: EnumWindows passes live top-level window handles.
        unsafe {
            let is_app_window = IsWindowVisible(hwnd).as_bool()
                && GetWindowTextLengthW(hwnd) > 0
                && GetWindow(hwnd, GW_OWNER).is_err();
            if is_app_window {
                let mut pid = 0;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                found.push((hwnd, pid));
            }
        }
        true.into()
    }

    let mut found: Vec<(HWND, u32)> = Vec::new();
    // SAFETY: the callback only touches `found` through the pointer, during the call.
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut found as isize)) };
    found
}

/// Every running process's parent id, keyed by process id. An id can outlive its
/// process: a parent that ended may have left its id to a newer process.
pub fn parent_map() -> windows::core::Result<HashMap<u32, u32>> {
    // SAFETY: the snapshot handle is owned by `OwnedHandle` and closed on drop; the
    // entry struct is correctly sized for each call.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?;
        let snapshot = OwnedHandle::from_raw_handle(snapshot.0);
        let snapshot = HANDLE(snapshot.as_raw_handle());

        let mut entry = PROCESSENTRY32W {
            dwSize: mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut parents = HashMap::new();
        Process32FirstW(snapshot, &mut entry)?;
        loop {
            parents.insert(entry.th32ProcessID, entry.th32ParentProcessID);
            if Process32NextW(snapshot, &mut entry).is_err() {
                break;
            }
        }
        Ok(parents)
    }
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};
    use std::thread;
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_wait_lasts_as_long_as_its_process() {
        // Ends once its input closes.
        let mut child = Command::new("cmd")
            .args(["/c", "set /p line="])
            .stdin(Stdio::piped())
            .spawn()
            .expect("cmd starts");
        let pid = child.id();
        let wait = thread::spawn(move || wait_for_end(pid));
        thread::sleep(Duration::from_millis(100));
        assert!(!wait.is_finished());
        drop(child.stdin.take());
        wait.join().expect("the wait ends");
        child.wait().expect("cmd ends");
    }

    #[test]
    fn walks_up_to_the_root() {
        let parents = HashMap::from([(5, 4), (4, 3), (3, 0)]);
        assert_eq!(ancestors_of(5, &parents), vec![4, 3]);
    }

    #[test]
    fn stops_on_cycles() {
        let parents = HashMap::from([(5, 4), (4, 3), (3, 4)]);
        assert_eq!(ancestors_of(5, &parents), vec![4, 3]);
    }

    /// A window that exists only as a number, of process `pid`.
    fn window(id: usize, pid: u32) -> (HWND, u32) {
        (HWND(std::ptr::without_provenance_mut(id)), pid)
    }

    #[test]
    fn the_window_beneath_an_active_notch_is_in_front() {
        let windows = [window(1, 5), window(2, 30), window(3, 90)];
        assert_eq!(front_process(Some(90), &windows, 5), Some(90));
        assert_eq!(front_process(Some(5), &windows, 5), Some(30));
        assert_eq!(front_process(Some(5), &windows[..1], 5), None);
    }

    #[test]
    fn a_session_runs_in_its_nearest_window_but_never_in_a_folder() {
        let windows = [window(1, 40), window(2, 30), window(3, 30), window(4, 90)];
        let found = |pids: &[u32]| nearest_window(pids, &windows, Some(40)).map(|(_, pid)| pid);
        assert_eq!(found(&[10, 20, 30, 40]), Some(30), "the app, not the shell");
        assert_eq!(found(&[10, 20, 40]), None, "only the shell has a window");
        assert_eq!(found(&[]), None, "nothing known about the session");
        assert_eq!(
            nearest_window(&[30], &windows, None),
            Some(windows[1]),
            "its frontmost window"
        );
    }

    #[test]
    fn live_parent_is_first() {
        let chain = ancestors();
        assert!(!chain.is_empty(), "the test runner has a parent");
        assert!(!chain.contains(&process::id()), "{chain:?}");
    }
}
