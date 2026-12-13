//! Dev servers: the user's own processes that listen on a TCP port, such as a Vite or
//! uvicorn server left running after its terminal closed.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::mem;
use std::path::{Path, PathBuf};
use std::slice;

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, Uid, UpdateKind};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_OWNER_PID,
    MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
};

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
}

/// Finds the signed-in user's dev servers.
#[derive(Debug)]
pub struct Servers {
    /// `None` when this process's own user cannot be read; then nothing is listed.
    user: Option<Uid>,
    installed: Vec<PathBuf>,
    temp: Option<PathBuf>,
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
        }
    }

    /// The dev servers listening now, ordered by port. Empty when the socket table
    /// cannot be read.
    #[must_use]
    pub fn scan(&self) -> Vec<Server> {
        let mut ports: BTreeMap<u32, BTreeSet<u16>> = BTreeMap::new();
        for (pid, port) in listeners() {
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
                if !mine || !is_dev(exe, &self.installed, self.temp.as_deref()) {
                    return None;
                }
                let args: Vec<String> = process
                    .cmd()
                    .iter()
                    .map(|arg| arg.to_string_lossy().into_owned())
                    .collect();
                Some(Server {
                    pid,
                    ports: ports.into_iter().collect(),
                    name: label(exe, &args),
                    project: project(process.cwd()),
                })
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

/// Whether `exe` is a dev server's program: a dev runtime anywhere, or any program run
/// from outside the folders apps install to. `temp` counts as outside, though it sits in
/// AppData, since `go run` builds there. Paths compare in any case, as Windows does.
fn is_dev(exe: &Path, installed: &[PathBuf], temp: Option<&Path>) -> bool {
    if is_runtime(exe) {
        return true;
    }
    let exe = lowercase(exe);
    if temp.is_some_and(|temp| exe.starts_with(lowercase(temp))) {
        return true;
    }
    !installed.iter().any(|dir| exe.starts_with(lowercase(dir)))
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
    use std::process;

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

    fn dev(exe: &str) -> bool {
        let temp = Path::new(r"C:\Users\me\AppData\Local\Temp");
        is_dev(Path::new(exe), &installed(), Some(temp))
    }

    fn args(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn runtimes_count_wherever_they_are_installed() {
        assert!(dev(r"C:\Program Files\nodejs\node.exe"));
        assert!(dev(
            r"C:\Users\me\AppData\Local\Programs\Python\Python312\python.exe"
        ));
        assert!(dev(
            r"C:\Program Files\WindowsApps\Python.3.12\python3.12.exe"
        ));
        assert!(dev(r"C:\Users\me\.bun\bin\bun.exe"));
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
        assert!(dev(
            r"C:\Users\me\AppData\Local\Temp\go-build123\b001\exe\main.exe"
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
    fn finds_a_listener_of_this_process() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
        let port = listener.local_addr().expect("bound").port();
        let servers = Servers::new().scan();
        let found = servers.iter().find(|server| server.pid == process::id());
        let found = found.unwrap_or_else(|| panic!("this test is not listed: {servers:?}"));
        assert!(found.ports.contains(&port), "{found:?} lacks {port}");
    }
}
