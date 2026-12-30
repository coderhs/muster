//! Finding and, when needed, starting (or restarting on upgrade) the Muster daemon.
//!
//! The shell starts `musterd run` when no live daemon owns `$MUSTER_HOME`, detaches it
//! into its own process group so it outlives the app, and replaces an outdated daemon
//! gracefully (`SIGTERM`, on Windows an event; sessions survive) when the running version differs
//! from the app's version. The daemon's own lock on `daemon.lock` is the final guard
//! against two daemons.

use serde::Deserialize;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub fn muster_home() -> Result<PathBuf, String> {
    if let Some(h) = std::env::var_os("MUSTER_HOME").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(h));
    }
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let home = std::env::var_os(var).ok_or_else(|| format!("{var} is not set"))?;
    Ok(default_home(Path::new(&home)))
}

#[cfg(target_os = "macos")]
fn default_home(home: &Path) -> PathBuf {
    home.join("Library/Application Support/Muster")
}

/// The same rule in the daemon, the CLI and the app. (`%LOCALAPPDATA%\\Muster` is where
/// the installer puts the program.)
#[cfg(windows)]
fn default_home(home: &Path) -> PathBuf {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|p| p.is_absolute());
    local.unwrap_or_else(|| home.join("AppData").join("Local")).join("MusterData")
}

/// The same rule in the daemon, the CLI and the app.
#[cfg(not(any(target_os = "macos", windows)))]
fn default_home(home: &Path) -> PathBuf {
    let xdg = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    xdg.unwrap_or_else(|| home.join(".local/share")).join("muster")
}

#[derive(Deserialize, Clone)]
pub struct DaemonJson {
    pub pid: Option<i32>,
    pub port: u16,
    #[serde(default)]
    pub version: Option<String>,
}

pub fn read_daemon_json(home: &Path) -> Result<DaemonJson, String> {
    let path = home.join("daemon.json");
    let raw = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    serde_json::from_str(&raw).map_err(|e| format!("invalid {}: {e}", path.display()))
}

pub fn read_token(home: &Path) -> Result<String, String> {
    let path = home.join("token");
    Ok(std::fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?.trim().to_string())
}

#[cfg(windows)]
use crate::win::pid_alive;

#[cfg(unix)]
fn pid_alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    // Signal 0 checks existence; EPERM still means the process exists.
    let r = unsafe { libc::kill(pid, 0) };
    r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// A daemon is live when daemon.json names a running `musterd` process. (No TCP probe:
/// the daemon would log every half-open connection.)
#[cfg(test)]
pub fn is_live(home: &Path) -> bool {
    let Ok(dj) = read_daemon_json(home) else { return false };
    is_live_json(&dj)
}

fn is_live_json(dj: &DaemonJson) -> bool {
    match dj.pid {
        Some(pid) => pid_alive(pid) && is_musterd(pid),
        None => {
            let addr = SocketAddr::from(([127, 0, 0, 1], dj.port));
            TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok()
        }
    }
}

fn is_current_version(dj: &DaemonJson) -> bool {
    dj.version.as_deref() == Some(env!("CARGO_PKG_VERSION"))
}

/// Gracefully stops a verified `musterd` process and waits up to 5 s
/// for it to finish saving scrollback, remove `daemon.json`, and release `daemon.lock`.
fn stop_musterd(pid: i32) -> bool {
    if !pid_alive(pid) || !is_musterd(pid) {
        return true;
    }
    #[cfg(unix)]
    unsafe {
        libc::kill(pid, libc::SIGTERM);
    }
    #[cfg(windows)]
    crate::win::request_stop(pid);
    for _ in 0..100 {
        if !pid_alive(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    !pid_alive(pid)
}

/// Guards against a stale daemon.json whose pid now belongs to another program.
#[cfg(target_os = "linux")]
fn is_musterd(pid: i32) -> bool {
    // Not allowed to look (other user): trust the pid.
    let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe")) else { return true };
    // An upgrade replaces the file under a running daemon: "musterd (deleted)".
    exe.file_name().is_some_and(|f| f == "musterd" || f == "musterd (deleted)")
}

/// Guards against a stale daemon.json whose pid now belongs to another program.
#[cfg(windows)]
fn is_musterd(pid: i32) -> bool {
    crate::win::program_name(pid).is_some_and(|n| n.eq_ignore_ascii_case("musterd.exe"))
}

/// Guards against a stale daemon.json whose pid now belongs to another program.
#[cfg(target_os = "macos")]
fn is_musterd(pid: i32) -> bool {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n <= 0 {
        // Not allowed to look (other user): trust the pid.
        return true;
    }
    buf.truncate(n as usize);
    Path::new(std::str::from_utf8(&buf).unwrap_or("")).file_name().is_some_and(|f| f == "musterd")
}

/// Locates a Muster binary: `$MUSTER_BIN_DIR`, then beside the app executable (the
/// bundled copies in Contents/MacOS), then, in debug builds, the repository's `target/`.
pub fn find_binary(name: &str) -> Option<PathBuf> {
    let name = &format!("{name}{}", std::env::consts::EXE_SUFFIX);
    if let Some(dir) = std::env::var_os("MUSTER_BIN_DIR").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(dir).join(name);
        return p.is_file().then_some(p);
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        let p = dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    #[cfg(debug_assertions)]
    {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for profile in ["debug", "release"] {
            let p = repo.join("target").join(profile).join(name);
            if p.is_file() {
                // Windows would answer with a `\\?\` path.
                return if cfg!(windows) { Some(p) } else { p.canonicalize().ok() };
            }
        }
    }
    None
}

static LAST_SPAWN: Mutex<Option<Instant>> = Mutex::new(None);

#[derive(Debug, PartialEq)]
pub enum Ensure {
    AlreadyRunning,
    Started(PathBuf),
    /// Started recently; give it time to write daemon.json.
    Starting,
}

/// Starts the daemon unless one of the current version is live. If a live `musterd`
/// from a different version (or an older release without `version` in `daemon.json`) is
/// running, stops it gracefully with `SIGTERM` (leaving tmux sessions untouched) and
/// starts the bundled binary. Rate-limited so a slow start is not doubled.
/// `explicit` is a user request ("Start daemon"); it ignores MUSTER_NO_DAEMON_START.
pub fn ensure_running(explicit: bool) -> Result<Ensure, String> {
    let home = muster_home()?;
    // MUSTER_NO_DAEMON_START=1: never start or restart one at launch (e.g. while using the mock).
    if !explicit && std::env::var_os("MUSTER_NO_DAEMON_START").is_some_and(|v| v == "1") {
        return Ok(Ensure::AlreadyRunning);
    }
    let mut last = LAST_SPAWN.lock().unwrap();
    if let Ok(dj) = read_daemon_json(&home) {
        if is_live_json(&dj) {
            if is_current_version(&dj) {
                return Ok(Ensure::AlreadyRunning);
            }
            if last.is_some_and(|t| t.elapsed() < Duration::from_secs(10)) {
                return Ok(Ensure::Starting);
            }
            let Some(pid) = dj.pid.filter(|&p| pid_alive(p) && is_musterd(p)) else {
                return Ok(Ensure::AlreadyRunning);
            };
            if find_binary("musterd").is_none() {
                return Ok(Ensure::AlreadyRunning);
            }
            eprintln!(
                "muster-app: restarting outdated musterd (pid {pid}, version {} -> {})",
                dj.version.as_deref().unwrap_or("unknown"),
                env!("CARGO_PKG_VERSION"),
            );
            if !stop_musterd(pid) {
                return Err(format!("timed out waiting for outdated musterd (pid {pid}) to stop"));
            }
        }
    }
    if last.is_some_and(|t| t.elapsed() < Duration::from_secs(10)) {
        return Ok(Ensure::Starting);
    }
    let bin = find_binary("musterd")
        .ok_or("musterd not found (set MUSTER_BIN_DIR, or build it with `cargo build -p musterd`)")?;
    std::fs::create_dir_all(&home).map_err(|e| format!("cannot create {}: {e}", home.display()))?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(home.join("musterd.log"))
        .map_err(|e| format!("cannot open musterd.log: {e}"))?;

    let mut cmd = Command::new(&bin);
    cmd.arg("run").env("MUSTER_HOME", &home).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::from(log));
    if let Some(dir) = bin.parent() {
        // Lets the daemon find muster-hook beside itself however it looks it up.
        let hook = dir.join(format!("muster-hook{}", std::env::consts::EXE_SUFFIX));
        if hook.is_file() {
            cmd.env("MUSTER_HOOK_BIN", hook);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Own session (and so own process group, no controlling terminal): signals to the
        // app's group, a closing terminal, or the app exiting never reach the daemon.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    #[cfg(unix)]
    let child = cmd.spawn();
    // A console without a window: the programs the daemon runs share it and open none.
    // Out of the app's job, if it is in one, so that it outlives the app.
    #[cfg(windows)]
    let child = {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW};
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB)
            .spawn()
            .or_else(|_| cmd.creation_flags(CREATE_NO_WINDOW).spawn())
    };
    let mut child = child.map_err(|e| format!("cannot start {}: {e}", bin.display()))?;
    *last = Some(Instant::now());
    // Reap it if it exits while we are alive, so it never lingers as a zombie.
    std::thread::Builder::new()
        .name("musterd-reaper".into())
        .spawn(move || {
            let _ = child.wait();
        })
        .ok();
    Ok(Ensure::Started(bin))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daemon_json_version_check() {
        let old: DaemonJson = serde_json::from_str(r#"{"pid":123,"port":9000}"#).unwrap();
        assert_eq!(old.version, None);
        assert!(!is_current_version(&old));

        let mismatch: DaemonJson = serde_json::from_str(r#"{"pid":123,"port":9000,"version":"0.0.1"}"#).unwrap();
        assert!(!is_current_version(&mismatch));

        let current: DaemonJson =
            serde_json::from_str(&format!(r#"{{"pid":123,"port":9000,"version":"{}"}}"#, env!("CARGO_PKG_VERSION")))
                .unwrap();
        assert!(is_current_version(&current));
    }

    /// Starts a real daemon in `$MUSTER_HOME` and returns; the caller checks that it
    /// outlives this process. Needs MUSTER_HOME and MUSTER_TMUX_SOCKET set.
    /// `cargo test spawn_detached -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn spawn_detached() {
        assert!(std::env::var("MUSTER_HOME").is_ok(), "set MUSTER_HOME to a temp dir");
        assert!(std::env::var("MUSTER_TMUX_SOCKET").is_ok_and(|s| s.starts_with("muster-test")));
        let r = ensure_running(true).expect("start");
        assert!(matches!(r, Ensure::Started(_)), "{r:?}");
        let home = muster_home().unwrap();
        for _ in 0..50 {
            if is_live(&home) {
                println!("daemon live: {:?}", read_daemon_json(&home).map(|d| d.pid));
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("daemon did not come up");
    }
}
