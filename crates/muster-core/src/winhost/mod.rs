//! The Windows session backend. Windows has no tmux; each card's session is held by a
//! small process of its own ([`host`]) that owns a pseudo-console (ConPTY), keeps the
//! screen and history, and carries on when the daemon stops or is updated.

pub mod conpty;
mod filter;
pub mod host;
pub mod launch;

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use muster_proto::ErrorCode;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

use crate::pty::{ClientHandle, Pty};
pub use crate::session::*;
use crate::util::{err, internal, Result};

pub(crate) const FRAME_INPUT: u8 = 0;
pub(crate) const FRAME_RESIZE: u8 = 1;

const TIMEOUT: Duration = Duration::from_secs(10);

/// `host/<session>.json`: where a session's host listens. It exists exactly as long as
/// the session.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HostFile {
    pub pid: u32,
    /// When that process was created, so that a reused pid is not taken for it.
    pub created: u64,
    pub port: u16,
    pub token: String,
    /// The program in the console.
    pub child: Option<u32>,
}

impl HostFile {
    fn read(path: &Path) -> Option<HostFile> {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
        Some(HostFile {
            pid: v["pid"].as_u64()? as u32,
            created: v["created"].as_u64()?,
            port: v["port"].as_u64()? as u16,
            token: v["token"].as_str()?.to_string(),
            child: v["child"].as_u64().map(|p| p as u32),
        })
    }

    pub(crate) fn write(&self, path: &Path) -> io::Result<()> {
        let v = json!({
            "pid": self.pid, "created": self.created, "port": self.port, "token": self.token, "child": self.child,
        });
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, v.to_string())?;
        std::fs::rename(&tmp, path)
    }

    fn alive(&self) -> bool {
        crate::win::created(self.pid) == Some(self.created)
    }

    fn request(&self, mut op: Value) -> String {
        op["token"] = json!(self.token);
        format!("{op}\n")
    }
}

/// Session id to the task following it, while a watch is on.
struct Following {
    tx: mpsc::UnboundedSender<WatchEvent>,
    tasks: HashMap<String, tokio::task::AbortHandle>,
}

pub struct HostBackend {
    dir: PathBuf,
    exit_dir: PathBuf,
    shell: String,
    clipboard: AtomicBool,
    following: Arc<Mutex<Option<Following>>>,
}

impl HostBackend {
    pub fn new(home: &Path, _socket: &str) -> Result<HostBackend> {
        let dir = home.join("host");
        let exit_dir = home.join("exit");
        std::fs::create_dir_all(&dir).map_err(internal)?;
        std::fs::create_dir_all(&exit_dir).map_err(internal)?;
        Ok(HostBackend {
            dir,
            exit_dir,
            shell: launch::shell(),
            clipboard: AtomicBool::new(false),
            following: Arc::default(),
        })
    }

    pub fn available(&self) -> bool {
        true
    }

    /// Shown in the daemon's status in place of tmux's socket name.
    pub fn socket(&self) -> &str {
        "conpty"
    }

    pub fn shell(&self) -> &str {
        &self.shell
    }

    fn file(&self, card_id: &str) -> PathBuf {
        self.dir.join(format!("{}.json", session_name(card_id)))
    }

    /// The host of a live session.
    fn host(&self, card_id: &str) -> Option<HostFile> {
        HostFile::read(&self.file(card_id)).filter(HostFile::alive)
    }

    fn sessions(&self) -> Vec<(String, HostFile)> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(id) = name.strip_suffix(".json").and_then(|n| n.strip_prefix(SESSION_PREFIX)) else { continue };
            let Some(h) = HostFile::read(&e.path()) else { continue };
            if h.alive() {
                out.push((id.to_string(), h));
            } else {
                // Its host died (a restart, a crash).
                let _ = std::fs::remove_file(e.path());
            }
        }
        out
    }

    /// Sends one request and returns the whole answer.
    async fn ask(h: &HostFile, op: Value, data: &[u8]) -> io::Result<Vec<u8>> {
        let talk = async {
            let mut s = TcpStream::connect(("127.0.0.1", h.port)).await?;
            s.write_all(h.request(op).as_bytes()).await?;
            s.write_all(data).await?;
            let mut out = Vec::new();
            s.read_to_end(&mut out).await?;
            Ok(out)
        };
        tokio::time::timeout(TIMEOUT, talk).await.unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
    }

    async fn ask_card(&self, card_id: &str, op: Value, data: &[u8]) -> Result<Vec<u8>> {
        let gone = || err(ErrorCode::Unavailable, format!("card {card_id} has no live session"));
        let h = self.host(card_id).ok_or_else(gone)?;
        let out = Self::ask(&h, op, data)
            .await
            .map_err(|e| err(ErrorCode::Unavailable, format!("the session of card {card_id} did not answer: {e}")))?;
        if out.is_empty() {
            return Err(gone());
        }
        Ok(out)
    }

    async fn statuses(&self) -> Vec<(String, Value)> {
        let mut out = Vec::new();
        for (id, h) in self.sessions() {
            if let Ok(b) = Self::ask(&h, json!({ "op": "status" }), b"").await {
                if let Ok(v) = serde_json::from_slice(&b) {
                    out.push((id, v));
                }
            }
        }
        out
    }

    /// Lets programs in cards set the viewer's clipboard (OSC 52) or not.
    pub async fn set_clipboard(&self, on: bool) {
        self.clipboard.store(on, Ordering::Relaxed);
        for (_, h) in self.sessions() {
            let _ = Self::ask(&h, json!({ "op": "clipboard", "on": on }), b"").await;
        }
    }

    pub async fn reload_config(&self) {}

    pub async fn stop_control_clients(&self) {}

    /// Last output time (unix ms) per card session.
    pub async fn activity_times(&self) -> HashMap<String, i64> {
        self.statuses().await.into_iter().filter_map(|(id, v)| Some((id, v["activity"].as_i64()?))).collect()
    }

    /// Exit codes of the setups that finished, also while nobody was watching.
    pub async fn setup_marks(&self) -> HashMap<String, i32> {
        self.statuses().await.into_iter().filter_map(|(id, v)| Some((id, v["setup"].as_i64()? as i32))).collect()
    }

    /// Arms a one-shot silence alert: the watch reports `Silence` once the session has
    /// been quiet for `secs`.
    pub async fn watch_silence(&self, card_id: &str, secs: u64) {
        self.monitor(card_id, secs.max(1), false).await;
    }

    /// Arms a one-shot activity alert: the watch reports `Activity` on the next output.
    pub async fn watch_activity(&self, card_id: &str) {
        self.monitor(card_id, 0, true).await;
    }

    pub async fn unwatch_quiet(&self, card_id: &str) {
        self.monitor(card_id, 0, false).await;
    }

    async fn monitor(&self, card_id: &str, silence: u64, activity: bool) {
        let _ = self.ask_card(card_id, json!({ "op": "monitor", "silence": silence, "activity": activity }), b"").await;
    }

    /// The pid of the program in each session.
    pub async fn pane_pids(&self) -> HashMap<String, i32> {
        self.sessions().into_iter().filter_map(|(id, h)| Some((id, h.child? as i32))).collect()
    }

    /// The session's history and screen, with escape sequences, joined lines.
    pub async fn capture(&self, card_id: &str, lines: u32, escapes: bool) -> Option<String> {
        let out =
            self.ask_card(card_id, json!({ "op": "capture", "lines": lines, "escapes": escapes }), b"").await.ok()?;
        Some(String::from_utf8_lossy(&out).into_owned())
    }

    /// The program that hosts sessions: a copy of this executable. Windows locks the
    /// file of a running program, so sessions started from the installed file would stop
    /// it from being updated.
    fn host_exe(&self) -> io::Result<PathBuf> {
        let exe = match std::env::var_os("MUSTER_HOST_BIN").filter(|p| !p.is_empty()) {
            Some(p) => PathBuf::from(p),
            None => std::env::current_exe()?,
        };
        let meta = std::fs::metadata(&exe)?;
        let modified = meta.modified()?.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let copy = self.dir.join(format!("muster-session-{:x}-{modified:x}.exe", meta.len()));
        if copy.is_file() {
            return Ok(copy);
        }
        // Copies of earlier versions; one that still runs a session cannot be removed.
        for e in std::fs::read_dir(&self.dir)?.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with("muster-session-") && n.ends_with(".exe") {
                let _ = std::fs::remove_file(e.path());
            }
        }
        let tmp = copy.with_extension(format!("tmp{}", std::process::id()));
        std::fs::copy(&exe, &tmp)?;
        std::fs::rename(&tmp, &copy)?;
        Ok(copy)
    }

    fn follow(&self, card_id: &str) {
        let mut guard = self.following.lock().unwrap();
        let Some(f) = guard.as_mut() else { return };
        if f.tasks.get(card_id).is_some_and(|t| !t.is_finished()) {
            return;
        }
        let task = tokio::spawn(follow(self.file(card_id), card_id.to_string(), f.tx.clone()));
        f.tasks.insert(card_id.to_string(), task.abort_handle());
    }
}

/// Reports what a session's host tells, then that it is gone.
async fn follow(file: PathBuf, card_id: String, tx: mpsc::UnboundedSender<WatchEvent>) {
    while let Some(h) = HostFile::read(&file).filter(HostFile::alive) {
        if let Ok(mut s) = TcpStream::connect(("127.0.0.1", h.port)).await {
            if s.write_all(h.request(json!({ "op": "watch" })).as_bytes()).await.is_ok() {
                let mut lines = BufReader::new(s).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let v: Value = serde_json::from_str(&line).unwrap_or_default();
                    let card_id = card_id.clone();
                    let ev = match v["event"].as_str() {
                        Some("silence") => WatchEvent::Silence { card_id },
                        Some("activity") => WatchEvent::Activity { card_id },
                        Some("setup") => {
                            WatchEvent::SetupDone { card_id, code: v["code"].as_i64().unwrap_or(1) as i32 }
                        }
                        _ => continue,
                    };
                    let _ = tx.send(ev);
                }
            }
        }
        if tx.send(WatchEvent::Sessions).is_err() {
            return;
        }
        // Normally the file is gone by now and the loop ends.
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let _ = tx.send(WatchEvent::Sessions);
}

impl SessionBackend for HostBackend {
    type Watch = HostWatch;

    async fn create(&self, spec: &SessionSpec) -> Result<()> {
        use windows_sys::Win32::System::Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW};
        if !Path::new(&spec.cwd).is_dir() {
            return Err(err(ErrorCode::Invalid, format!("cwd {} is not a directory", spec.cwd)));
        }
        if self.host(&spec.card_id).is_some() {
            return Err(err(ErrorCode::Conflict, format!("card {} already has a session", spec.card_id)));
        }
        let exit = self.exit_dir.join(session_name(&spec.card_id));
        let _ = std::fs::remove_file(&exit);
        let _ = std::fs::remove_file(exit.with_extension("out"));
        let env: serde_json::Map<String, Value> = spec.env.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
        let text = json!({
            "file": self.file(&spec.card_id),
            "exit": exit,
            "cwd": spec.cwd,
            "argv": spec.argv,
            "env": env,
            "cols": spec.cols,
            "rows": spec.rows,
            "shell": self.shell,
            "setup": spec.setup,
            "replay": spec.replay,
            "clipboard": self.clipboard.load(Ordering::Relaxed),
        })
        .to_string();
        let exe = self.host_exe().map_err(|e| internal(format!("preparing the session host: {e}")))?;
        let spawn = |flags: u32| {
            let mut c = tokio::process::Command::new(&exe);
            c.arg("session-host").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
            // MUSTER_HOME would point the card at the master token. The others would make
            // programs believe they run in the terminal the daemon was started from.
            for (name, _) in std::env::vars_os() {
                let n = name.to_string_lossy();
                if is_agent_session_var(&n)
                    || matches!(&*n, "MUSTER_HOME" | "WT_SESSION" | "WT_PROFILE_ID" | "TERM_PROGRAM")
                {
                    c.env_remove(&name);
                }
            }
            // The host must not keep the daemon's folder in use.
            c.current_dir(&self.dir).creation_flags(flags).spawn()
        };
        // Out of the job the daemon may be in, which could end with it. Not every job
        // allows that.
        let mut child = spawn(CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB)
            .or_else(|_| spawn(CREATE_NO_WINDOW))
            .map_err(|e| internal(format!("starting the session host: {e}")))?;
        let mut stdin = child.stdin.take().ok_or_else(|| internal("no host stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| internal("no host stdout"))?;
        let up = async {
            stdin.write_all(text.as_bytes()).await?;
            stdin.shutdown().await?;
            drop(stdin);
            let mut line = String::new();
            BufReader::new(stdout).read_line(&mut line).await?;
            Ok::<_, io::Error>(line)
        };
        let answer = match tokio::time::timeout(TIMEOUT, up).await {
            Ok(Ok(line)) if line.trim() == "ok" => Ok(()),
            Ok(Ok(line)) => Err(internal(format!("the session host failed: {}", line.trim()))),
            Ok(Err(e)) => Err(internal(format!("the session host failed: {e}"))),
            Err(_) => Err(internal("the session host did not start in time")),
        };
        if answer.is_err() {
            let _ = child.start_kill();
            return answer;
        }
        self.follow(&spec.card_id);
        if let Some(f) = self.following.lock().unwrap().as_ref() {
            let _ = f.tx.send(WatchEvent::Sessions);
        }
        Ok(())
    }

    async fn kill(&self, card_id: &str) -> Result<()> {
        self.ask_card(card_id, json!({ "op": "kill" }), b"").await.map(|_| ())
    }

    async fn exists(&self, card_id: &str) -> bool {
        self.host(card_id).is_some()
    }

    async fn list(&self) -> Result<HashSet<String>> {
        Ok(self.sessions().into_iter().map(|(id, _)| id).collect())
    }

    async fn window_size(&self, card_id: &str) -> Option<(u16, u16)> {
        let out = self.ask_card(card_id, json!({ "op": "status" }), b"").await.ok()?;
        let v: Value = serde_json::from_slice(&out).ok()?;
        Some((v["cols"].as_u64()? as u16, v["rows"].as_u64()? as u16))
    }

    async fn send_input(&self, card_id: &str, data: &[u8]) -> Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        self.ask_card(card_id, json!({ "op": "input", "len": data.len() }), data).await.map(|_| ())
    }

    fn open_client(&self, card_id: &str, cols: u16, rows: u16) -> io::Result<(Pty, ClientHandle)> {
        let h = self.host(card_id).ok_or(io::ErrorKind::NotFound)?;
        Pty::connect(h.port, &h.request(json!({ "op": "attach", "cols": cols, "rows": rows })))
    }

    fn take_exit_code(&self, card_id: &str) -> Option<i32> {
        let path = self.exit_dir.join(session_name(card_id));
        let text = std::fs::read_to_string(&path).ok()?;
        let _ = std::fs::remove_file(&path);
        text.trim().split(':').next().and_then(|s| s.parse().ok())
    }

    fn take_exit_output(&self, card_id: &str) -> Option<String> {
        let path = self.exit_dir.join(session_name(card_id)).with_extension("out");
        let text = std::fs::read_to_string(&path).ok()?;
        let _ = std::fs::remove_file(&path);
        Some(text)
    }

    async fn watch(&self) -> Result<HostWatch> {
        let (tx, rx) = mpsc::unbounded_channel();
        *self.following.lock().unwrap() = Some(Following { tx, tasks: HashMap::new() });
        for (id, _) in self.sessions() {
            self.follow(&id);
        }
        Ok(HostWatch { rx, following: self.following.clone() })
    }

    async fn unwatch(&self) {}
}

/// The events of all sessions; no polling, each host is waited on.
pub struct HostWatch {
    rx: mpsc::UnboundedReceiver<WatchEvent>,
    following: Arc<Mutex<Option<Following>>>,
}

impl SessionWatch for HostWatch {
    async fn next(&mut self) -> Option<WatchEvent> {
        self.rx.recv().await
    }
}

impl Drop for HostWatch {
    fn drop(&mut self) {
        if let Some(f) = self.following.lock().unwrap().take() {
            for t in f.tasks.into_values() {
                t.abort();
            }
        }
    }
}
