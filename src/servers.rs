//! Dev servers: the user's own processes that listen on a TCP port, such as a Vite or
//! uvicorn server left running after its terminal closed.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::env;
use std::mem;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::slice;
use std::time::{Duration, Instant};

use sysinfo::{Pid, Process, ProcessRefreshKind, ProcessesToUpdate, System, Uid, UpdateKind};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, FILETIME, HANDLE, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_OWNER_PID,
    MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    TerminateProcess,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

use crate::process::parent_map;

/// Programs that run a developer's code, matched on their name without trailing digits,
/// so "python3.12" counts as "python".
const RUNTIMES: [&str; 11] = [
    "node", "bun", "deno", "python", "pythonw", "java", "javaw", "dotnet", "ruby", "php", "perl",
];

/// Words after a runtime that say what it does rather than what it runs, as in
/// `deno run main.ts`; the script after them names the server.
const SUBCOMMANDS: [&str; 5] = ["run", "x", "exec", "serve", "task"];

/// Folders apps install to, by environment variable. A program run from one is an app,
/// unless it is a runtime.
const INSTALL_DIRS: [&str; 6] = [
    "SystemRoot",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramData",
    "LOCALAPPDATA",
    "APPDATA",
];

/// `AF_INET` and `AF_INET6` from ws2def.h.
const AF_INET: u32 = 2;
const AF_INET6: u32 = 23;

/// One dev server: a process and the ports it listens on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub pid: u32,
    /// Sorted, without repeats; a server on both IPv4 and IPv6 lists its port once.
    pub ports: Vec<u16>,
    /// What it runs, such as "vite" or "uvicorn".
    pub name: String,
    /// Its working folder's name, such as "notchling"; empty when unknown.
    pub project: String,
    /// When the process was created, in 100 ns ticks, which tells it from a later
    /// process that takes its id.
    started: u64,
}

/// Finds the signed-in user's dev servers.
#[derive(Debug)]
pub struct Servers {
    /// `None` when this process's own user cannot be read; then nothing is listed.
    user: Option<Uid>,
    installed: Vec<PathBuf>,
    temp: Option<PathBuf>,
    /// The sockets of the last scan, by process id and port, and the servers behind them.
    sockets: Vec<(u32, u16)>,
    found: Vec<Server>,
}

impl Servers {
    #[must_use]
    pub fn new() -> Self {
        let mut system = System::new();
        let user = sysinfo::get_current_pid().ok().and_then(|pid| {
            let refresh = ProcessRefreshKind::nothing().with_user(UpdateKind::Always);
            system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), false, refresh);
            system.process(pid)?.user_id().cloned()
        });
        Self {
            user,
            installed: INSTALL_DIRS
                .into_iter()
                .filter_map(env::var_os)
                .map(PathBuf::from)
                .collect(),
            temp: env::var_os("TEMP").map(PathBuf::from),
            sockets: Vec::new(),
            found: Vec::new(),
        }
    }

    /// The dev servers listening now, ordered by port. Empty when the socket table
    /// cannot be read.
    #[must_use]
    pub fn scan(&mut self) -> Vec<Server> {
        self.behind(listeners())
    }

    /// The dev servers behind `sockets`, given by process id and port. Looking processes
    /// up lists every process on the PC, by far the costlier part, so while the same
    /// sockets listen the last scan's servers stand.
    fn behind(&mut self, mut sockets: Vec<(u32, u16)>) -> Vec<Server> {
        // Windows gives them in no set order.
        sockets.sort_unstable();
        // A server can end and leave its socket to a process it started.
        let runs = |server: &Server| created(server.pid) == Some(server.started);
        if sockets != self.sockets || !self.found.iter().all(runs) {
            self.found = self.look_up(&sockets);
            self.sockets = sockets;
        }
        self.found.clone()
    }

    fn look_up(&self, sockets: &[(u32, u16)]) -> Vec<Server> {
        let mut ports: BTreeMap<u32, BTreeSet<u16>> = BTreeMap::new();
        for &(pid, port) in sockets {
            ports.entry(pid).or_default().insert(port);
        }
        let pids: Vec<Pid> = ports.keys().map(|&pid| Pid::from_u32(pid)).collect();
        // A fresh table each time, so processes that stopped listening are not kept.
        let mut system = System::new();
        let refresh = ProcessRefreshKind::nothing()
            .with_exe(UpdateKind::Always)
            .with_cmd(UpdateKind::Always)
            .with_cwd(UpdateKind::Always)
            .with_user(UpdateKind::Always);
        system.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), false, refresh);

        let mut servers: Vec<Server> = ports
            .into_iter()
            .filter_map(|(pid, ports)| {
                let process = system.process(Pid::from_u32(pid))?;
                let exe = process.exe()?;
                let mine = self.user.is_some() && process.user_id() == self.user.as_ref();
                let dev = is_dev(exe, process.cwd(), &self.installed, self.temp.as_deref());
                if !mine || !dev {
                    return None;
                }
                // A process this one cannot query could not be stopped either.
                let started = created(pid)?;
                Some(describe(pid, process, ports.into_iter().collect(), started))
            })
            .collect();
        servers.sort_by_key(|server| server.ports.first().copied());
        servers
    }
}

impl Default for Servers {
    fn default() -> Self {
        Self::new()
    }
}

/// Windows hands out ports from here up to programs that ask for any, such as a test
/// run's throwaway server. Nobody opens those, so their coming up is no news.
const FIRST_RANDOM_PORT: u16 = 49152;

/// How long a port may go quiet and still be the same server to the user: one that
/// restarts by itself on each save gets a new process every time.
const RESTART: Duration = Duration::from_secs(60);

/// Tells a server that just came up from one that was there before or only restarted.
#[derive(Debug, Default)]
pub struct Arrivals {
    /// The servers of the last scan, by process id and creation time; `None` before the
    /// first one, whose servers were all there already.
    running: Option<Vec<(u32, u64)>>,
    /// When each port was last listened on.
    ports: HashMap<u16, Instant>,
}

impl Arrivals {
    /// The servers of the scan `found` at `now` that came up since the last one.
    pub fn new_among(&mut self, found: &[Server], now: Instant) -> Vec<Server> {
        let process = |server: &Server| (server.pid, server.started);
        let running = self.running.replace(found.iter().map(process).collect());
        let recent = |port: &u16| {
            let last = self.ports.get(port);
            last.is_some_and(|&at| now.saturating_duration_since(at) < RESTART)
        };
        let new = running.map_or_else(Vec::new, |running| {
            found
                .iter()
                .filter(|server| !running.contains(&process(server)))
                .filter(|server| server.ports.first() < Some(&FIRST_RANDOM_PORT))
                .filter(|server| !server.ports.iter().any(recent))
                .cloned()
                .collect()
        });
        let listening = found.iter().flat_map(|server| &server.ports);
        self.ports.extend(listening.map(|&port| (port, now)));
        self.ports
            .retain(|_, &mut at| now.saturating_duration_since(at) < RESTART);
        new
    }
}

/// The server process `pid` is, listening on `ports`, created at `started`.
fn describe(pid: u32, process: &Process, ports: Vec<u16>, started: u64) -> Server {
    let exe = process.exe().unwrap_or(Path::new(""));
    let args: Vec<String> = process
        .cmd()
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    Server {
        pid,
        ports,
        name: label(exe, &args),
        project: project(process.cwd()),
        started,
    }
}

/// Ends `server` and every process it started, unless its id now names a process created
/// at another time than the scan saw. Returns whether the server was ended.
#[must_use]
pub fn stop(server: &Server) -> bool {
    let parents = parent_map().unwrap_or_default();
    let children = descendants(server.pid, server.started, &parents, created);
    // The server first, so it starts no new workers while they end. Were its id taken
    // since, the children found are that process's, and stay.
    if !end(server.pid, server.started) {
        return false;
    }
    for (pid, started) in children {
        end(pid, started);
    }
    true
}

/// The processes `root` started, and the ones they started, with their creation times,
/// from every process's parent id. A process created before its parent is not its
/// child: its real parent ended, and the id was taken later. `created` reads a process's
/// creation time; one it cannot read is left out, and so is this process.
fn descendants(
    root: u32,
    root_created: u64,
    parents: &HashMap<u32, u32>,
    created: impl Fn(u32) -> Option<u64>,
) -> Vec<(u32, u64)> {
    let mut found: Vec<(u32, u64)> = Vec::new();
    let mut pending = vec![(root, root_created)];
    while let Some((parent, parent_created)) = pending.pop() {
        for (&pid, &of) in parents {
            let known = pid == root
                || pid == std::process::id()
                || found.iter().any(|&(seen, _)| seen == pid);
            if of != parent || known {
                continue;
            }
            if let Some(started) = created(pid).filter(|&started| started >= parent_created) {
                found.push((pid, started));
                pending.push((pid, started));
            }
        }
    }
    found
}

/// When process `pid` was created, in 100 ns ticks since 1601; `None` when it is gone or
/// cannot be queried. One that ended still reads until every handle to it is closed.
fn created(pid: u32) -> Option<u64> {
    // SAFETY: the handle is owned by `OwnedHandle` and closed on drop.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let owned = OwnedHandle::from_raw_handle(handle.0);
        creation_ticks(HANDLE(owned.as_raw_handle()))
    }
}

/// Ends process `pid` if it was still created at `started`. Checks and ends through one
/// handle, so a process that takes the id in between is never ended.
fn end(pid: u32, started: u64) -> bool {
    // SAFETY: the handle is owned by `OwnedHandle` and closed on drop, after the last
    // call that uses it.
    unsafe {
        let access = PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION;
        let Ok(handle) = OpenProcess(access, false, pid) else {
            return false;
        };
        let owned = OwnedHandle::from_raw_handle(handle.0);
        let handle = HANDLE(owned.as_raw_handle());
        creation_ticks(handle) == Some(started) && TerminateProcess(handle, 1).is_ok()
    }
}

/// A process's creation time in 100 ns ticks since 1601.
///
/// # Safety
///
/// `handle` must be an open process handle with query access.
unsafe fn creation_ticks(handle: HANDLE) -> Option<u64> {
    let mut created = FILETIME::default();
    let (mut exited, mut kernel, mut user) = Default::default();
    // SAFETY: the caller promises a live handle; the times outlive the call.
    unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
    Some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

/// Opens `http://localhost:<port>/` in the default browser.
pub fn open(port: u16) {
    let url = HSTRING::from(format!("http://localhost:{port}/"));
    // SAFETY: every string is NUL-terminated and outlives the call.
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &url,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Every listening TCP socket on IPv4 and IPv6, as its process id and port.
fn listeners() -> Vec<(u32, u16)> {
    let mut found = Vec::new();
    if let Some(table) = tcp_table(AF_INET) {
        let offset = mem::offset_of!(MIB_TCPTABLE_OWNER_PID, table);
        // SAFETY: an IPv4 table holds IPv4 rows, plain integers aligned to 4.
        let rows = unsafe { rows::<MIB_TCPROW_OWNER_PID>(&table, offset) };
        found.extend(
            rows.iter()
                .map(|row| (row.dwOwningPid, port(row.dwLocalPort))),
        );
    }
    if let Some(table) = tcp_table(AF_INET6) {
        let offset = mem::offset_of!(MIB_TCP6TABLE_OWNER_PID, table);
        // SAFETY: an IPv6 table holds IPv6 rows, plain integers and bytes aligned to 4.
        let rows = unsafe { rows::<MIB_TCP6ROW_OWNER_PID>(&table, offset) };
        found.extend(
            rows.iter()
                .map(|row| (row.dwOwningPid, port(row.dwLocalPort))),
        );
    }
    found
}

/// The listening sockets of one address family, as `GetExtendedTcpTable` writes them, in
/// a buffer of `u32`s so its rows are aligned. `None` when the table cannot be read.
fn tcp_table(family: u32) -> Option<Vec<u32>> {
    let mut size = 0u32;
    // The table can grow between asking for its size and reading it; a few tries do.
    for _ in 0..4 {
        let mut buffer = vec![0u32; (size as usize).div_ceil(mem::size_of::<u32>())];
        let into = (!buffer.is_empty()).then(|| buffer.as_mut_ptr().cast());
        // SAFETY: `buffer` holds at least `size` bytes, the size the call is given, and
        // lives through the call.
        let status = unsafe {
            GetExtendedTcpTable(
                into,
                &mut size,
                false,
                family,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if status == NO_ERROR.0 {
            return Some(buffer);
        }
        if status != ERROR_INSUFFICIENT_BUFFER.0 {
            return None;
        }
    }
    None
}

/// The rows of a TCP table: a `u32` count, then that many `R`s from `offset` bytes in.
/// Rows past the end of `buffer` are left out, whatever the count says.
///
/// # Safety
///
/// `R` must be plain data, valid for any bytes, aligned to at most 4, and `offset` a
/// multiple of its alignment.
unsafe fn rows<R>(buffer: &[u32], offset: usize) -> &[R] {
    let count = buffer.first().map_or(0, |&count| count as usize);
    let room = (mem::size_of_val(buffer).saturating_sub(offset)) / mem::size_of::<R>();
    if room == 0 {
        return &[];
    }
    // SAFETY: the slice ends inside `buffer`, which a `u32` aligns for `R`, and the caller
    // promises any bytes there are a valid `R`.
    unsafe {
        let first = buffer.as_ptr().cast::<u8>().add(offset).cast::<R>();
        slice::from_raw_parts(first, count.min(room))
    }
}

/// A table's port field: the port in network byte order in its low 16 bits.
fn port(raw: u32) -> u16 {
    u16::from_be(raw as u16)
}

/// Whether `exe`, run in `cwd`, is a dev server's program: any program run from outside
/// the folders apps install to, or a dev runtime run in a folder outside them, as a
/// project is. A runtime an app runs for itself, such as Adobe's own node.exe, works in
/// the app's folder. `temp` counts as outside, though it sits in AppData, since `go run`
/// builds there. Paths compare in any case, as Windows does.
fn is_dev(exe: &Path, cwd: Option<&Path>, installed: &[PathBuf], temp: Option<&Path>) -> bool {
    let outside = |path: &Path| {
        let path = lowercase(path);
        temp.is_some_and(|temp| path.starts_with(lowercase(temp)))
            || !installed.iter().any(|dir| path.starts_with(lowercase(dir)))
    };
    outside(exe) || (is_runtime(exe) && cwd.is_some_and(outside))
}

fn is_runtime(exe: &Path) -> bool {
    let name = exe
        .file_stem()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    RUNTIMES.contains(&name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.'))
}

fn lowercase(path: &Path) -> PathBuf {
    PathBuf::from(path.to_string_lossy().to_lowercase())
}

/// What a server runs: for a runtime, the script or module it started, as in `node
/// vite.js` or `python -m uvicorn`; else, or when it names none, the program's name.
fn label(exe: &Path, args: &[String]) -> String {
    let program = exe
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !is_runtime(exe) {
        return program;
    }
    // The first argument is the program itself.
    let mut rest = args.iter().skip(1);
    while let Some(arg) = rest.next() {
        if arg == "-m" {
            return rest.next().cloned().unwrap_or(program);
        }
        if arg.starts_with('-') || SUBCOMMANDS.contains(&arg.as_str()) {
            continue;
        }
        return Path::new(arg)
            .file_stem()
            .map_or(program, |name| name.to_string_lossy().into_owned());
    }
    program
}

/// The name of a working folder, or empty for a drive root or an unknown folder.
fn project(cwd: Option<&Path>) -> String {
    cwd.and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::process::{self, Command};
    use std::thread;

    use super::*;

    fn installed() -> Vec<PathBuf> {
        [
            r"C:\Windows",
            r"C:\Program Files",
            r"C:\Users\me\AppData\Local",
            r"C:\Users\me\AppData\Roaming",
        ]
        .map(PathBuf::from)
        .to_vec()
    }

    /// Whether `exe`, run in `cwd`, counts as a dev server's program.
    fn dev_in(exe: &str, cwd: Option<&str>) -> bool {
        let temp = Path::new(r"C:\Users\me\AppData\Local\Temp");
        is_dev(Path::new(exe), cwd.map(Path::new), &installed(), Some(temp))
    }

    /// Whether `exe`, run in a project folder, counts as a dev server's program.
    fn dev(exe: &str) -> bool {
        dev_in(exe, Some(r"S:\code\app"))
    }

    fn args(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn only_a_server_that_just_came_up_is_news() {
        let server = |pid, ports: &[u16]| Server {
            pid,
            ports: ports.to_vec(),
            name: "vite".to_owned(),
            project: "shop-api".to_owned(),
            started: u64::from(pid),
        };
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let mut arrivals = Arrivals::default();
        let mut new = |found: &[Server], secs| -> Vec<u32> {
            let new = arrivals.new_among(found, at(secs));
            new.iter().map(|server| server.pid).collect()
        };
        let old = server(1, &[5173]);
        assert!(
            new(slice::from_ref(&old), 0).is_empty(),
            "there before the notch"
        );
        assert_eq!(new(&[old.clone(), server(2, &[3000])], 3), [2]);
        assert!(new(&[old.clone(), server(2, &[3000, 9229])], 6).is_empty());
        assert!(new(slice::from_ref(&old), 9).is_empty());
        let saved = [old.clone(), server(3, &[3000])];
        assert!(new(&saved, 20).is_empty(), "restarted by a save");
        let test_run = [old.clone(), server(4, &[FIRST_RANDOM_PORT])];
        assert!(new(&test_run, 23).is_empty(), "a throwaway server");
        assert!(new(slice::from_ref(&old), 1000).is_empty(), "the PC slept");
        assert_eq!(new(&[old, server(5, &[3000])], 1003), [5], "started again");
    }

    #[test]
    fn runtimes_count_in_a_project_wherever_they_are_installed() {
        assert!(dev(r"C:\Program Files\nodejs\node.exe"));
        assert!(dev(
            r"C:\Users\me\AppData\Local\Programs\Python\Python312\python.exe"
        ));
        assert!(dev(
            r"C:\Program Files\WindowsApps\Python.3.12\python3.12.exe"
        ));
        assert!(dev(r"C:\Users\me\.bun\bin\bun.exe"));
        assert!(dev_in(
            r"C:\Program Files\nodejs\node.exe",
            Some(r"C:\Users\me")
        ));
    }

    #[test]
    fn runtimes_apps_run_for_themselves_do_not_count() {
        let adobe = r"C:\Program Files\Common Files\Adobe\Creative Cloud Libraries\libs\node.exe";
        assert!(!dev_in(
            adobe,
            Some(r"C:\Program Files\Common Files\Adobe\CCXProcess")
        ));
        assert!(!dev_in(
            r"C:\Program Files\nodejs\node.exe",
            Some(r"C:\Windows\System32")
        ));
        assert!(
            !dev_in(r"C:\Program Files\nodejs\node.exe", None),
            "unknown folder"
        );
    }

    #[test]
    fn installed_apps_do_not_count() {
        assert!(!dev(r"C:\Program Files\PostgreSQL\16\bin\postgres.exe"));
        assert!(!dev(
            r"C:\Users\me\AppData\Local\Discord\app-1.0\Discord.exe"
        ));
        assert!(!dev(r"C:\Windows\System32\svchost.exe"));
        assert!(
            !dev(r"c:\program files\Adobe\Adobe Desktop Service.exe"),
            "any case"
        );
    }

    #[test]
    fn builds_in_a_project_or_temp_count() {
        assert!(dev(r"S:\code\api\target\debug\api.exe"));
        assert!(dev_in(
            r"C:\Users\me\AppData\Local\Temp\go-build123\b001\exe\main.exe",
            None
        ));
    }

    #[test]
    fn labels_name_the_script_or_module() {
        let node = Path::new(r"C:\Program Files\nodejs\node.exe");
        let python = Path::new(r"C:\Python312\python.exe");
        let vite = args(r"node S:\app\node_modules\vite\bin\vite.js");
        assert_eq!(label(node, &vite), "vite");
        let next = args(r"node --inspect S:\app\node_modules\next\dist\bin\next dev");
        assert_eq!(label(node, &next), "next");
        let uvicorn = args("python -m uvicorn main:app --reload");
        assert_eq!(label(python, &uvicorn), "uvicorn");
        let deno = args("deno run -A main.ts");
        assert_eq!(label(Path::new("deno.exe"), &deno), "main");
    }

    #[test]
    fn labels_fall_back_to_the_program() {
        let api = Path::new(r"S:\code\api\target\debug\api.exe");
        assert_eq!(
            label(api, &args(r"S:\code\api\target\debug\api.exe --port 8080")),
            "api"
        );
        assert_eq!(label(Path::new("node.exe"), &[]), "node");
        assert_eq!(label(Path::new("node.exe"), &args("node --watch")), "node");
    }

    #[test]
    fn project_is_the_working_folder() {
        assert_eq!(
            project(Some(Path::new(r"S:\PERSONAL PROJECTS\notchling\"))),
            "notchling"
        );
        assert_eq!(project(Some(Path::new(r"C:\"))), "");
        assert_eq!(project(None), "");
    }

    #[test]
    fn finds_a_listener_of_this_process_until_it_closes() {
        let mut servers = Servers::new();
        // Neither this scan nor the next may stand for one after a port opens or closes.
        let _ = servers.scan();
        let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
        let port = listener.local_addr().expect("bound").port();
        let listed = servers.scan();
        let found = listed.iter().find(|server| server.pid == process::id());
        let found = found.unwrap_or_else(|| panic!("this test is not listed: {listed:?}"));
        assert!(found.ports.contains(&port), "{found:?} lacks {port}");

        drop(listener);
        let waited = Instant::now();
        while servers.scan().iter().any(|s| s.ports.contains(&port)) {
            assert!(
                waited.elapsed() < Duration::from_secs(5),
                "{port} stays listed"
            );
        }
    }

    #[test]
    fn processes_are_looked_up_again_only_for_other_sockets() {
        // With nothing installed, any program counts as a dev server's.
        let mut servers = Servers {
            installed: Vec::new(),
            temp: None,
            ..Servers::new()
        };
        let one = vec![(process::id(), 5173)];
        let found = servers.behind(one.clone());
        assert_eq!(found.len(), 1, "{found:?}");
        // With every folder an install folder, none does once it is looked up again.
        servers.installed = vec![PathBuf::new()];
        assert_eq!(servers.behind(one), found);
        let other = vec![(process::id(), 3000)];
        assert_eq!(servers.behind(other), Vec::new());
    }

    #[test]
    fn a_server_that_ended_is_not_kept_for_the_socket_it_left() {
        let mut servers = Servers {
            installed: Vec::new(),
            ..Servers::new()
        };
        let socket = vec![(process::id(), 5173)];
        let found = servers.behind(socket.clone());
        // As if this process had taken the id of the server that was listed.
        servers.found[0].started -= 1;
        assert_eq!(servers.behind(socket), found);
    }

    /// What a scan would list for process `pid`, listening nowhere.
    fn listed(pid: u32) -> Server {
        let mut system = System::new();
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[Pid::from_u32(pid)]),
            false,
            ProcessRefreshKind::nothing(),
        );
        let process = system
            .process(Pid::from_u32(pid))
            .expect("the process runs");
        let started = created(pid).expect("its creation time reads");
        describe(pid, process, Vec::new(), started)
    }

    #[test]
    fn descendants_take_in_grandchildren_but_not_older_strangers() {
        let parents = HashMap::from([(10, 1), (11, 10), (12, 11), (13, 10), (14, 1), (15, 10)]);
        // Creation times in 100 ns ticks. 13 is 30 ms older than 10, in the same second,
        // so its parent was an older process that had id 10. 15's cannot be read.
        let created = HashMap::from([
            (10, 1_000_000),
            (11, 1_000_001),
            (12, 1_000_002),
            (13, 700_000),
        ]);
        let mut found = descendants(10, 1_000_000, &parents, |pid| created.get(&pid).copied());
        found.sort_unstable();
        assert_eq!(found, vec![(11, 1_000_001), (12, 1_000_002)]);
    }

    #[test]
    fn descendants_leave_out_this_process() {
        let parents = HashMap::from([(process::id(), 10)]);
        let found = descendants(10, 0, &parents, |_| Some(1));
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn stop_spares_a_process_that_took_a_listed_id() {
        let mut server = listed(process::id());
        server.started -= 1;
        assert!(!stop(&server), "a reused id must not be ended");
    }

    #[test]
    fn stop_ends_a_server_and_what_it_started() {
        let mut shell = Command::new("cmd")
            .args(["/c", "ping -n 30 127.0.0.1 > nul"])
            .spawn()
            .expect("cmd starts");
        let shell_created = created(shell.id()).expect("cmd's creation time reads");
        let waited = Instant::now();
        let (child, child_created) = loop {
            let parents = parent_map().expect("the process table reads");
            if let Some(&child) = descendants(shell.id(), shell_created, &parents, created).first()
            {
                break child;
            }
            assert!(
                waited.elapsed() < Duration::from_secs(5),
                "ping never started"
            );
            thread::sleep(Duration::from_millis(50));
        };

        let timer = Instant::now();
        assert!(stop(&listed(shell.id())));
        eprintln!("stop took {:?}", timer.elapsed());
        assert!(!shell.wait().expect("cmd ends").success());
        // Windows takes a few milliseconds to clear away a process that was ended.
        let waited = Instant::now();
        while created(child) == Some(child_created) {
            assert!(
                waited.elapsed() < Duration::from_secs(5),
                "ping outlived the shell that started it"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
}
