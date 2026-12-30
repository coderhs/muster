//! `muster doctor`: a report on the machine, the daemon and Muster's tmux server, for
//! someone debugging a problem on a Mac they cannot see. It only reads; it never
//! changes a setting. Tokens are never printed, and the home folder is shown as `~`.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use muster_proto::*;

use crate::client::{home_dir, muster_home, Client};

const LOG_LINES: usize = 40;

/// The agent CLIs Muster can run (kept in step with `muster_core::agents::AGENTS`,
/// which the CLI does not link).
const AGENT_COMMANDS: &[(&str, &str)] = &[
    ("Claude Code", "claude"),
    ("Codex", "codex"),
    ("Cursor", "cursor-agent"),
    ("opencode", "opencode"),
    ("Antigravity", "agy"),
    ("Gemini", "gemini"),
    ("GitHub Copilot", "copilot"),
    ("Grok", "grok"),
    ("Qwen Code", "qwen"),
    ("Pi", "pi"),
];

/// What the report found on the tmux server, kept apart from the text so the
/// checks can be tested.
#[derive(Default, Debug)]
pub struct Facts {
    pub daemon_running: bool,
    /// Sessions run in Muster's own hosts, not in tmux (Windows).
    pub own_hosts: bool,
    /// The daemon answered `daemon.status`.
    pub daemon_answered: bool,
    /// Asked from inside a card, where the card token cannot read the daemon status.
    pub in_card: bool,
    /// Commit of the running daemon and of the one in the installed app.
    pub running_commit: Option<String>,
    pub bundled_commit: Option<String>,
    /// The daemon's own notices: (level, message).
    pub notices: Vec<(String, String)>,
    /// Used to write the fix commands.
    pub tmux_path: Option<String>,
    pub socket: String,
    pub config_path: String,
    pub server_running: bool,
    /// "3.5a", "next-3.6", ...
    pub tmux_version: Option<String>,
    pub mouse: Option<String>,
    /// Seconds since the epoch.
    pub server_started: Option<u64>,
    pub config_modified: Option<u64>,
    pub config_error: Option<String>,
    pub copy_mode_wheel: bool,
    pub panes: Vec<Pane>,
}

#[derive(Default, Debug, Clone)]
pub struct Pane {
    pub session: String,
    pub command: String,
    pub mouse_any: bool,
    pub in_mode: bool,
}

pub async fn run() -> i32 {
    let home = muster_home();
    let mut facts = Facts { own_hosts: cfg!(windows), ..Default::default() };
    let mut out = String::new();
    let _ = writeln!(out, "Muster doctor report, {}", now_utc());
    let _ = writeln!(out, "Check it before sharing: it holds no tokens, and your home folder is shown as ~.");

    section(&mut out, "System");
    let arch = cmd("uname", &["-m"]).filter(|_| !cfg!(windows)).unwrap_or_else(|| std::env::consts::ARCH.into());
    match cmd("sw_vers", &["-productVersion"]) {
        Some(os) => {
            let build = cmd("sw_vers", &["-buildVersion"]).unwrap_or_else(|| "?".into());
            let _ = writeln!(out, "macOS {os} ({build}) {arch}");
        }
        None if cfg!(windows) => {
            let _ = writeln!(out, "{} {arch}", cmd("cmd", &["/d", "/c", "ver"]).unwrap_or_else(|| "Windows".into()));
        }
        None => {
            let name = std::fs::read_to_string("/etc/os-release")
                .ok()
                .and_then(|t| {
                    t.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|v| v.trim_matches('"').to_string()))
                })
                .unwrap_or_else(|| cmd("uname", &["-sr"]).unwrap_or_else(|| "?".into()));
            let _ = writeln!(out, "{name} {arch}");
        }
    }
    let _ = writeln!(out, "muster CLI {} ({})", env!("CARGO_PKG_VERSION"), env!("MUSTER_BUILD_COMMIT"));
    let exe = std::env::current_exe().ok();
    let _ = writeln!(out, "CLI path: {}", exe.as_deref().map(|p| p.display().to_string()).unwrap_or_default());
    let app = app_bundle(exe.as_deref());
    match app.as_deref().and_then(app_version) {
        Some(v) => {
            let _ = writeln!(out, "app: {} {v}", app.as_deref().unwrap().display());
        }
        None => {
            let _ = writeln!(out, "app: not found");
        }
    }
    if let Some(app) = &app {
        let d = app.join("Contents/MacOS/musterd");
        if let Some(v) = cmd(&d.to_string_lossy(), &["--version"]) {
            let _ = writeln!(out, "bundled daemon: {v}");
            // "musterd 0.1.0 (abc1234)"
            facts.bundled_commit = v.split('(').nth(1).map(|s| s.trim_end_matches(')').to_string());
        }
    }
    let _ = writeln!(out, "MUSTER_HOME: {}", home.display());
    for k in ["MUSTER_TMUX", "MUSTER_TMUX_SOCKET", "MUSTER_CARD_ID", "TERM_PROGRAM"] {
        if let Some(v) = std::env::var_os(k).filter(|v| !v.is_empty()) {
            let _ = writeln!(out, "{k}={}", v.to_string_lossy());
        }
    }

    section(&mut out, "Daemon");
    let mut socket =
        std::env::var("MUSTER_TMUX_SOCKET").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "muster".into());
    match std::fs::read_to_string(home.join("daemon.json")) {
        Err(_) => {
            let _ = writeln!(out, "daemon.json: missing (the daemon is not running)");
        }
        Ok(text) => {
            let info: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
            let pid = info["pid"].as_u64().unwrap_or(0);
            let alive = pid > 0 && pid_alive(pid as u32);
            let ver = info["version"].as_str().unwrap_or("unknown");
            let _ = writeln!(
                out,
                "daemon.json: pid {pid} ({}), port {}, version {ver}",
                if alive { "running" } else { "not running" },
                info["port"]
            );
            facts.daemon_running = alive;
        }
    }
    let _ = writeln!(out, "musterd processes: {}", daemon_pids());
    match tokio::time::timeout(Duration::from_secs(5), daemon_status()).await {
        Ok(Ok(s)) => {
            let _ = writeln!(
                out,
                "connected: musterd {} ({} {}), pid {}",
                s.version,
                s.commit.as_deref().unwrap_or("?"),
                s.commit_date.as_deref().unwrap_or(""),
                s.pid
            );
            let _ =
                writeln!(out, "sessions: {}, hooks: {}", s.tmux_socket, if s.hooks_available { "yes" } else { "no" });
            for n in &s.notices {
                let _ = writeln!(out, "notice ({}, {}): {}", n.level, n.id, n.message);
                facts.notices.push((n.level.clone(), n.message.clone()));
            }
            facts.daemon_answered = true;
            facts.running_commit = s.commit.clone();
            socket = s.tmux_socket;
        }
        Ok(Err(e)) => {
            let _ = writeln!(out, "could not ask the daemon: {e}");
            if std::env::var_os("MUSTER_CARD_ID").is_some() {
                facts.in_card = true;
                let _ = writeln!(out, "(this ran inside a card; run it in Terminal for the daemon's details)");
            }
        }
        Err(_) => {
            let _ = writeln!(out, "could not ask the daemon: no answer in 5 s");
        }
    }

    if facts.own_hosts {
        section(&mut out, "Sessions");
        sessions(&mut out, &home);
        agents(&mut out);
        finish(&mut out, &facts, &home);
        return 0;
    }

    section(&mut out, "tmux");
    let mut seen = vec![];
    let path = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path)
        .chain(["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin", "/usr/bin"].iter().map(PathBuf::from))
    {
        let p = dir.join("tmux");
        if p.is_file() && !seen.contains(&p) {
            let v = cmd(&p.to_string_lossy(), &["-V"]).unwrap_or_else(|| "?".into());
            let _ = writeln!(out, "found: {} ({v})", p.display());
            seen.push(p);
        }
    }
    if seen.is_empty() {
        let _ = writeln!(out, "found: none (brew install tmux)");
    }
    let config = home.join("tmux.conf");
    facts.socket = socket.clone();
    facts.config_path = shell_path(&config.display().to_string(), &home_text());
    let tmux = server_binary(&socket).or_else(|| config_tmux(&config)).or_else(|| seen.first().cloned());
    facts.tmux_path = tmux.as_ref().map(|p| p.display().to_string());
    let Some(tmux) = tmux else {
        finish(&mut out, &facts, &home);
        return 0;
    };
    let t = |args: &[&str]| -> Option<String> {
        let mut all = vec!["-L", &socket];
        all.extend_from_slice(args);
        cmd(&tmux.to_string_lossy(), &all)
    };
    let _ = writeln!(out, "tmux used by Muster: {}", tmux.display());
    facts.tmux_version = cmd(&tmux.to_string_lossy(), &["-V"]).map(|v| v.trim_start_matches("tmux ").to_string());
    facts.config_modified = std::fs::metadata(&config).and_then(|m| m.modified()).ok().map(epoch);
    let _ = writeln!(
        out,
        "tmux.conf: {}",
        facts.config_modified.map(|s| format!("modified {}", utc(s))).unwrap_or_else(|| "missing".into())
    );
    let server_pid = t(&["display-message", "-p", "#{pid}"]);
    facts.server_running = server_pid.is_some();
    match &server_pid {
        None => {
            let _ = writeln!(out, "server on socket {socket}: not running");
        }
        Some(pid) => {
            let start = t(&["display-message", "-p", "#{start_time}"]).and_then(|s| s.parse().ok());
            facts.server_started = start;
            let _ = writeln!(
                out,
                "server on socket {socket}: pid {pid}, started {}",
                start.map(utc).unwrap_or_else(|| "?".into())
            );
            if config.is_file() {
                // -n parses without running anything (tmux 3.2 and later).
                let c = config.to_string_lossy();
                match cmd_status(&tmux.to_string_lossy(), &["-L", &socket, "source-file", "-n", &c]) {
                    Ok(_) => {
                        let _ = writeln!(out, "tmux.conf parses: yes");
                    }
                    Err(e) => {
                        let _ = writeln!(out, "tmux.conf parses: no: {e}");
                        facts.config_error = Some(e);
                    }
                }
            }
            for opt in ["mouse", "default-terminal", "history-limit", "escape-time", "focus-events", "window-size"] {
                let v = t(&["show-options", "-gv", opt]).unwrap_or_else(|| "?".into());
                let _ = writeln!(out, "option {opt}: {v}");
                if opt == "mouse" {
                    facts.mouse = Some(v);
                }
            }
            for table in ["root", "copy-mode", "copy-mode-vi"] {
                let keys = t(&["list-keys", "-T", table]).unwrap_or_default();
                let wheel: Vec<&str> = keys.lines().filter(|l| l.contains("Wheel")).collect();
                if table == "copy-mode" {
                    facts.copy_mode_wheel = wheel.iter().any(|l| l.contains("WheelUpPane"));
                }
                let _ = writeln!(out, "wheel keys in {table}:");
                if wheel.is_empty() {
                    let _ = writeln!(out, "  (none)");
                }
                for l in wheel {
                    let _ = writeln!(out, "  {}", squeeze(l));
                }
            }
            let _ = writeln!(out, "clients:");
            let clients = t(&[
                "list-clients",
                "-F",
                "  #{client_session} term=#{client_termname} features=#{client_termfeatures} size=#{client_width}x#{client_height}",
            ])
            .unwrap_or_default();
            let _ = writeln!(out, "{}", if clients.is_empty() { "  (none attached)" } else { &clients });
            let _ = writeln!(out, "panes:");
            let panes = t(&[
                "list-panes",
                "-a",
                "-F",
                "#{session_name}\t#{pane_current_command}\t#{alternate_on}\t#{mouse_any_flag}\t#{mouse_sgr_flag}\t#{pane_in_mode}\t#{pane_mode}\t#{pane_width}x#{pane_height}\t#{history_size}\t#{pane_dead}",
            ])
            .unwrap_or_default();
            facts.panes = parse_panes(&panes);
            for l in panes.lines() {
                let f: Vec<&str> = l.split('\t').collect();
                if f.len() < 10 {
                    continue;
                }
                let _ = writeln!(
                    out,
                    "  {} cmd={} alt={} mouse_any={} mouse_sgr={} in_mode={}{} size={} history={} dead={}",
                    f[0],
                    f[1],
                    f[2],
                    f[3],
                    f[4],
                    f[5],
                    if f[6].is_empty() { String::new() } else { format!(" ({})", f[6]) },
                    f[7],
                    f[8],
                    f[9]
                );
            }
        }
    }

    agents(&mut out);
    finish(&mut out, &facts, &home);
    0
}

fn agents(out: &mut String) {
    section(out, "Agents");
    let whose = if cfg!(windows) { "the one it was started with" } else { "your login shell's" };
    let _ = writeln!(out, "(looked up on this shell's PATH; Muster uses {whose}, which is usually the same)");
    for (label, command) in AGENT_COMMANDS {
        match which(command) {
            None => {
                let _ = writeln!(out, "{label} ({command}): not found");
            }
            Some(p) => {
                let v = cmd(&p.to_string_lossy(), &["--version"]).unwrap_or_else(|| "version unknown".into());
                let _ = writeln!(out, "{label}: {} ({})", p.display(), v.lines().next().unwrap_or(""));
            }
        }
    }
}

fn home_text() -> String {
    home_dir().map(|h| h.to_string_lossy().into_owned()).unwrap_or_default()
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

#[cfg(windows)]
fn pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return false;
        }
        let running = WaitForSingleObject(h, 0) == WAIT_TIMEOUT;
        CloseHandle(h);
        running
    }
}

fn daemon_pids() -> String {
    if cfg!(windows) {
        let csv = cmd("tasklist", &["/nh", "/fo", "csv", "/fi", "imagename eq musterd.exe"]).unwrap_or_default();
        return csv.lines().filter_map(|l| l.split("\",\"").nth(1)).collect::<Vec<_>>().join(" ");
    }
    cmd("pgrep", &["-x", "musterd"]).unwrap_or_default().replace('\n', " ")
}

/// The session hosts, from the files they keep (whose tokens are left out).
fn sessions(out: &mut String, home: &Path) {
    let mut n = 0;
    for e in std::fs::read_dir(home.join("host")).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(name) = name.strip_suffix(".json") else { continue };
        let text = std::fs::read_to_string(e.path()).unwrap_or_default();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let pid = v["pid"].as_u64().unwrap_or(0) as u32;
        let state = if pid > 0 && pid_alive(pid) { "running" } else { "not running" };
        let _ = writeln!(out, "{name}: host pid {pid} ({state}), port {}, program pid {}", v["port"], v["child"]);
        n += 1;
    }
    if n == 0 {
        let _ = writeln!(out, "none");
    }
}

fn finish(out: &mut String, facts: &Facts, home: &Path) {
    section(out, "Findings");
    let found = findings(facts);
    if found.is_empty() {
        let _ = writeln!(out, "nothing known to be wrong");
    }
    for f in found {
        let _ = writeln!(out, "- {f}");
    }
    let noted = notes(facts);
    if !noted.is_empty() {
        section(out, "Notes (not problems by themselves)");
        for n in noted {
            let _ = writeln!(out, "- {n}");
        }
    }

    section(out, &format!("musterd.log (last {LOG_LINES} lines)"));
    let log = std::fs::read_to_string(home.join("musterd.log")).unwrap_or_default();
    // Stats sampling starts and stops whenever a window opens; it only crowds out the rest.
    let lines: Vec<&str> = log.lines().filter(|l| !l.contains("stats sampling")).collect();
    for l in &lines[lines.len().saturating_sub(LOG_LINES)..] {
        let _ = writeln!(out, "{l}");
    }

    let home_dir = home_text();
    print!("{}", redact_home(out, &home_dir));
}

/// How to restart the daemon; sessions keep running in tmux.
#[cfg(unix)]
const RESTART: &str = "Quit Muster, run `pkill -x musterd` in Terminal, then open Muster again. \
                       Running sessions survive.";
#[cfg(windows)]
const RESTART: &str = "Quit Muster, run `taskkill /f /im musterd.exe` in a terminal, then open Muster again. \
                       Running sessions survive.";

/// Known problems, each with what to do about it.
pub fn findings(f: &Facts) -> Vec<String> {
    let mut v = vec![];
    if !f.daemon_running {
        v.push(
            "The daemon is not running. Open Muster; it starts the daemon. If it still does not start, \
             include this whole report in your issue."
                .into(),
        );
    } else if !f.daemon_answered && !f.in_card {
        v.push(format!("The daemon is running but did not answer. {RESTART}"));
    }
    if let (Some(running), Some(bundled)) = (&f.running_commit, &f.bundled_commit) {
        if !same_commit(running, bundled) {
            v.push(format!(
                "The running daemon ({running}) is not the one in the installed app ({bundled}), \
                 usually left over from before an update. {RESTART}"
            ));
        }
    }
    for (level, message) in f.notices.iter().filter(|(l, _)| l != "info") {
        v.push(format!("The daemon reports ({level}): {message}"));
    }
    if f.own_hosts {
        return v;
    }
    if f.tmux_version.is_none() {
        v.push(format!("tmux was not found. Run `brew install tmux`, then: {RESTART}"));
        return v;
    }
    if let Some(ver) = &f.tmux_version {
        if parse_version(ver).is_some_and(|mv| mv < (3, 2)) {
            v.push(format!(
                "tmux {ver} is older than 3.2, which Muster needs. Run `brew upgrade tmux`, then: {RESTART}"
            ));
        }
    }
    if !f.server_running {
        return v;
    }
    // Loads Muster's configuration into the running tmux server; sessions keep running.
    let reload =
        format!("`'{}' -L {} source-file \"{}\"`", f.tmux_path.as_deref().unwrap_or("tmux"), f.socket, f.config_path);
    if let Some(e) = &f.config_error {
        v.push(format!(
            "tmux could not read Muster's tmux.conf: {e}. {RESTART} Muster writes the file again when it starts."
        ));
    }
    let mut needs_reload = false;
    if let (Some(start), Some(modified)) = (f.server_started, f.config_modified) {
        if modified > start + 5 {
            v.push(
                "The tmux server started before Muster last wrote its tmux.conf, so it may run an older configuration."
                    .into(),
            );
            needs_reload = true;
        }
    }
    if f.mouse.as_deref() != Some("on") {
        v.push(
            "Mouse support is off on Muster's tmux server, so the wheel does not scroll. \
             Muster's configuration was not applied."
                .into(),
        );
        needs_reload = true;
    }
    if !f.copy_mode_wheel {
        v.push("No wheel key binding in copy-mode, so scrolling back stops after the first step.".into());
        needs_reload = true;
    }
    if needs_reload && f.config_error.is_none() {
        v.push(format!("Fix for the above: load Muster's configuration into the running server with {reload}"));
    }
    v
}

/// Things worth knowing that are not problems by themselves.
pub fn notes(f: &Facts) -> Vec<String> {
    let mut v: Vec<String> =
        f.notices.iter().filter(|(l, _)| l == "info").map(|(_, m)| format!("The daemon notes: {m}")).collect();
    let grabbing: Vec<String> =
        f.panes.iter().filter(|p| p.mouse_any).map(|p| format!("{} ({})", p.session, p.command)).collect();
    if !grabbing.is_empty() {
        v.push(format!(
            "These sessions run a program that asked for the mouse, so the wheel goes to that program instead of \
             tmux. Normal for Claude Code, whose full-screen view scrolls itself; if one of them does not scroll, \
             update that agent: {}",
            grabbing.join(", ")
        ));
    }
    let scrolled: Vec<&str> = f.panes.iter().filter(|p| p.in_mode).map(|p| p.session.as_str()).collect();
    if !scrolled.is_empty() {
        v.push(format!(
            "These sessions are scrolled back in tmux's copy mode (q or Esc leaves): {}",
            scrolled.join(", ")
        ));
    }
    v
}

pub fn parse_panes(text: &str) -> Vec<Pane> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() >= 6).then(|| Pane {
                session: f[0].to_string(),
                command: f[1].to_string(),
                mouse_any: f[3] == "1",
                in_mode: f[5] == "1",
            })
        })
        .collect()
}

/// "3.5a" → (3, 5); "next-3.6" → (3, 6); "master" → None.
pub fn parse_version(v: &str) -> Option<(u32, u32)> {
    let start = v.find(|c: char| c.is_ascii_digit())?;
    let mut parts = v[start..].split('.');
    let major = parts.next()?.parse().ok()?;
    let minor: String = parts.next()?.chars().take_while(|c| c.is_ascii_digit()).collect();
    Some((major, minor.parse().ok()?))
}

/// Short commits of different lengths, with a trailing "+" for uncommitted changes.
pub fn same_commit(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim_end_matches('+'), b.trim_end_matches('+'));
    let n = a.len().min(b.len());
    n >= 7 && a[..n] == b[..n]
}

/// A path for a command the user pastes into a shell, inside double quotes: the home
/// folder becomes `$HOME` (the report shows it as `~`, which would not expand in quotes).
pub fn shell_path(path: &str, home: &str) -> String {
    let p = match path.strip_prefix(home) {
        Some(rest) if home.len() >= 2 && (rest.is_empty() || rest.starts_with('/')) => format!("$HOME{rest}"),
        _ => path.to_string(),
    };
    p.replace('\\', "\\\\").replace('"', "\\\"").replace('`', "\\`")
}

/// The first `name` on PATH that is a file.
fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let names: Vec<String> = if cfg!(windows) {
        ["exe", "cmd", "bat"].iter().map(|e| format!("{name}.{e}")).collect()
    } else {
        vec![name.to_string()]
    };
    std::env::split_paths(&path).find_map(|d| names.iter().map(|n| d.join(n)).find(|p| p.is_file()))
}

pub fn redact_home(text: &str, home: &str) -> String {
    if home.len() < 2 {
        return text.to_string();
    }
    text.replace(home, "~")
}

async fn daemon_status() -> Result<DaemonStatus, String> {
    let mut c = Client::connect().await?;
    c.call(Method::DaemonStatus(Empty {})).await
}

/// The binary the running tmux server was started from.
fn server_binary(socket: &str) -> Option<PathBuf> {
    // Any tmux can ask for the server's pid; the server's own binary is then exact.
    let probe = ["/opt/homebrew/bin/tmux", "/usr/local/bin/tmux", "/opt/local/bin/tmux", "tmux"]
        .into_iter()
        .find(|p| !p.starts_with('/') || Path::new(p).is_file())?;
    let pid = cmd(probe, &["-L", socket, "display-message", "-p", "#{pid}"])?;
    let comm = cmd("ps", &["-o", "comm=", "-p", &pid])?;
    let p = PathBuf::from(comm);
    p.is_absolute().then_some(p)
}

/// The tmux path the daemon wrote into the hook commands of its tmux.conf.
fn config_tmux(config: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(config).ok()?;
    let rest = text.split("run-shell -b \"'").nth(1)?;
    let p = PathBuf::from(&rest[..rest.find('\'')?]);
    p.is_file().then_some(p)
}

/// The .app the CLI runs from, else the one in /Applications.
fn app_bundle(exe: Option<&Path>) -> Option<PathBuf> {
    exe.and_then(|e| e.ancestors().find(|a| a.extension().is_some_and(|x| x == "app")).map(Path::to_path_buf))
        .or_else(|| Some(PathBuf::from("/Applications/Muster.app")))
        .filter(|p| p.is_dir())
}

fn app_version(app: &Path) -> Option<String> {
    let plist = app.join("Contents/Info.plist");
    let p = plist.to_string_lossy();
    let v = cmd("plutil", &["-extract", "CFBundleShortVersionString", "raw", &p])?;
    let b = cmd("plutil", &["-extract", "CFBundleVersion", "raw", &p]).unwrap_or_default();
    Some(if b.is_empty() || b == v { v } else { format!("{v} ({b})") })
}

fn section(out: &mut String, name: &str) {
    let _ = writeln!(out, "\n== {name}");
}

fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Runs a program for at most 5 seconds; its trimmed stdout when it succeeds.
fn cmd(prog: &str, args: &[&str]) -> Option<String> {
    cmd_status(prog, args).ok()
}

fn cmd_status(prog: &str, args: &[&str]) -> Result<String, String> {
    let mut child = Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("timed out".into());
            }
        }
    }
    let o = child.wait_with_output().map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&o.stdout).trim().to_string();
    if o.status.success() {
        Ok(stdout)
    } else {
        let stderr = String::from_utf8_lossy(&o.stderr).trim().to_string();
        Err(if stderr.is_empty() { format!("exit {}", o.status) } else { stderr })
    }
}

fn epoch(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn now_utc() -> String {
    utc(epoch(SystemTime::now()))
}

/// Seconds since the epoch as `YYYY-MM-DD HH:MM:SS UTC`.
pub fn utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02} UTC", rem / 3600, rem % 3600 / 60, rem % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn healthy() -> Facts {
        Facts {
            daemon_running: true,
            daemon_answered: true,
            running_commit: Some("abc1234".into()),
            bundled_commit: Some("abc1234ef".into()),
            socket: "muster".into(),
            config_path: "$HOME/Library/Application Support/Muster/tmux.conf".into(),
            tmux_path: Some("/opt/homebrew/bin/tmux".into()),
            server_running: true,
            tmux_version: Some("3.5a".into()),
            mouse: Some("on".into()),
            server_started: Some(1_000),
            config_modified: Some(900),
            config_error: None,
            copy_mode_wheel: true,
            panes: vec![],
            ..Facts::default()
        }
    }

    #[test]
    fn a_healthy_setup_has_no_findings() {
        assert!(findings(&healthy()).is_empty());
    }

    #[test]
    fn mouse_off_is_reported() {
        let f = Facts { mouse: Some("off".into()), ..healthy() };
        assert!(findings(&f).iter().any(|s| s.contains("Mouse support is off")));
    }

    #[test]
    fn a_server_older_than_its_config_is_reported() {
        let f = Facts { server_started: Some(1_000), config_modified: Some(2_000), ..healthy() };
        assert!(findings(&f).iter().any(|s| s.contains("started before")));
    }

    #[test]
    fn mouse_off_comes_with_the_reload_command() {
        let f = Facts { mouse: Some("off".into()), ..healthy() };
        let found = findings(&f);
        let fix = found.iter().find(|s| s.starts_with("Fix for the above")).expect("a fix line");
        assert!(fix.contains(
            "`'/opt/homebrew/bin/tmux' -L muster source-file \"$HOME/Library/Application Support/Muster/tmux.conf\"`"
        ));
    }

    #[test]
    fn an_old_daemon_after_an_update_is_reported_with_the_restart() {
        let f = Facts { running_commit: Some("1111111".into()), ..healthy() };
        let found = findings(&f);
        assert!(found.iter().any(|s| s.contains("not the one in the installed app") && s.contains(RESTART)));
        let dev = Facts { running_commit: Some("abc1234ef+".into()), ..healthy() };
        assert!(findings(&dev).is_empty(), "same commit, different length");
    }

    #[test]
    fn a_silent_daemon_and_daemon_notices_are_reported() {
        let f = Facts { daemon_answered: false, running_commit: None, ..healthy() };
        assert!(findings(&f).iter().any(|s| s.contains("did not answer")));
        let card = Facts { daemon_answered: false, in_card: true, running_commit: None, ..healthy() };
        assert!(findings(&card).is_empty(), "a card token cannot ask; not a problem");
        let n = Facts {
            notices: vec![("warning".into(), "tmux is missing".into()), ("info".into(), "just so you know".into())],
            ..healthy()
        };
        assert_eq!(findings(&n).len(), 1);
        assert!(findings(&n)[0].contains("(warning): tmux is missing"));
        assert!(notes(&n).iter().any(|s| s.contains("just so you know")));
    }

    #[test]
    fn paths_for_pasting() {
        assert_eq!(shell_path("/home/someone/a b/c", "/home/someone"), "$HOME/a b/c");
        assert_eq!(shell_path("/home/someone2/x", "/home/someone"), "/home/someone2/x");
        assert_eq!(shell_path("/x/\"q\"", ""), "/x/\\\"q\\\"");
    }

    #[test]
    fn old_tmux_is_reported() {
        let f = Facts { tmux_version: Some("2.9".into()), ..healthy() };
        assert!(findings(&f).iter().any(|s| s.contains("older than 3.2")));
    }

    #[test]
    fn a_program_holding_the_mouse_is_named() {
        let panes = parse_panes(
            "m-abc\tsome-agent\t1\t1\t1\t0\t\t80x24\t10\t0\nm-def\tzsh\t0\t0\t0\t1\tcopy-mode\t80x24\t5\t0\n",
        );
        let f = Facts { panes, ..healthy() };
        assert!(findings(&f).is_empty(), "notes, not problems");
        let noted = notes(&f);
        assert!(noted.iter().any(|s| s.contains("m-abc (some-agent)") && !s.contains("m-def")));
        assert!(noted.iter().any(|s| s.contains("copy mode") && s.contains("m-def")));
    }

    #[test]
    fn a_stopped_server_skips_server_checks() {
        let f = Facts { server_running: false, mouse: None, copy_mode_wheel: false, ..healthy() };
        assert!(findings(&f).is_empty());
    }

    #[test]
    fn versions_parse() {
        assert_eq!(parse_version("3.5a"), Some((3, 5)));
        assert_eq!(parse_version("next-3.6"), Some((3, 6)));
        assert_eq!(parse_version("3.10"), Some((3, 10)));
        assert_eq!(parse_version("master"), None);
    }

    #[test]
    fn home_is_redacted() {
        assert_eq!(redact_home("/Users/someone/x and /Users/someone", "/Users/someone"), "~/x and ~");
        assert_eq!(redact_home("/x", ""), "/x");
    }

    #[test]
    fn utc_formats() {
        assert_eq!(utc(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(utc(951_782_400), "2000-02-29 00:00:00 UTC");
    }
}
