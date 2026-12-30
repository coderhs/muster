//! The [`AgentAdapter`] trait every CLI integration implements, and the inputs it takes.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::types::*;

/// Where the hook machinery lives. One value per daemon; the per-card part travels in
/// the environment (`MUSTER_CARD_ID`).
#[derive(Debug, Clone, PartialEq)]
pub struct HookConfig {
    /// Absolute path of the `muster-hook` binary.
    pub hook_bin: PathBuf,
    /// Where the receiver listens: a Unix socket, or on Windows a file naming a loopback
    /// port (see [`crate::HookReceiver::bind`]). (On Unix keep the path under ~100 bytes: macOS limits
    /// `sun_path` to 104).
    pub sock: PathBuf,
    /// A directory the adapter may write generated files into (e.g.
    /// `$MUSTER_HOME/agents`). Never an agent's own config directory.
    pub state_dir: PathBuf,
    /// How long a permission request is held open waiting for an answer from the board.
    /// The agent's own terminal prompt stays usable the whole time.
    pub approval_wait: Duration,
    /// Also capture the status line feed (Claude Code: context window and rate limits).
    /// The user's own status line keeps working through chaining.
    pub capture_statusline: bool,
}

impl HookConfig {
    pub fn new(hook_bin: impl Into<PathBuf>, sock: impl Into<PathBuf>, state_dir: impl Into<PathBuf>) -> Self {
        HookConfig {
            hook_bin: hook_bin.into(),
            sock: sock.into(),
            state_dir: state_dir.into(),
            approval_wait: Duration::from_secs(1800),
            capture_statusline: true,
        }
    }
}

/// Everything needed to start an agent for a card.
#[derive(Debug, Clone, PartialEq)]
pub struct LaunchSpec {
    pub card_id: String,
    pub cwd: PathBuf,
    /// The session id Muster chose (see [`AgentAdapter::new_session_id`]); `None` lets the
    /// agent pick and Muster learns it from the first event.
    pub session_id: Option<String>,
    /// First prompt, submitted as soon as the agent starts.
    pub prompt: Option<String>,
    /// Hooks; `None` launches without status integration.
    pub hooks: Option<HookConfig>,
    /// Extra arguments the user configured for this agent, placed before the prompt.
    pub extra_args: Vec<String>,
    /// Model to run instead of the agent's default, passed with
    /// [`AgentAdapter::model_flag`]. `None` keeps the agent's own default.
    pub model: Option<String>,
    /// Override for the agent executable (default: found on `PATH` by name).
    pub program: Option<String>,
    /// Markdown with standing instructions for the agent (e.g. how to use the `muster`
    /// CLI). Passed per launch, never written into the agent's or the repo's config.
    /// Claude Code: `--append-system-prompt-file`.
    pub instructions: Option<PathBuf>,
    /// Per-launch hook secret (see [`new_hook_secret`]). Passed to the agent only in the
    /// session environment (`MUSTER_HOOK_SECRET`); register the same value with
    /// [`crate::HookReceiver::set_card_secret`] before starting the session.
    pub hook_secret: Option<String>,
    /// A plugin directory (`<dir>/.claude-plugin/plugin.json`, `<dir>/skills/<name>/SKILL.md`)
    /// loaded for this session only. Claude Code: `--plugin-dir <dir>`. Unlike `--add-dir`,
    /// it does not ask the user to trust the directory.
    pub plugin_dir: Option<PathBuf>,
}

impl LaunchSpec {
    pub fn new(card_id: impl Into<String>, cwd: impl Into<PathBuf>) -> Self {
        LaunchSpec {
            card_id: card_id.into(),
            cwd: cwd.into(),
            session_id: None,
            prompt: None,
            hooks: None,
            extra_args: Vec::new(),
            model: None,
            program: None,
            instructions: None,
            plugin_dir: None,
            hook_secret: None,
        }
    }

    /// The model option (`[flag, model]`, when a model is set) followed by
    /// [`extra_args`](Self::extra_args): what adapters put before the prompt. Fails when a
    /// model is set and the agent has no model flag.
    pub fn launch_args(&self, model_flag: Option<&str>) -> io::Result<Vec<String>> {
        let mut args = Vec::new();
        if let Some(m) = self.model.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
            let flag = model_flag.ok_or_else(|| {
                io::Error::new(io::ErrorKind::Unsupported, "this agent has no option to choose a model")
            })?;
            args.extend([flag.to_string(), m.to_string()]);
        }
        args.extend(self.extra_args.iter().cloned());
        Ok(args)
    }
}

/// What an adapter can do; lets the daemon and UI hide features per agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Capabilities {
    /// Hook events give live status.
    pub hooks: bool,
    /// The launch command accepts a session id chosen by Muster.
    pub preset_session_id: bool,
    pub resume: bool,
    /// Permission requests can be answered through the hook.
    pub answer_permissions: bool,
    pub transcript: bool,
    pub context_usage: bool,
    pub rate_limits: bool,
    /// Where live status comes from.
    pub status_source: StatusSource,
}

/// How the daemon learns an agent's status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatusSource {
    /// Hook events through `muster-hook` and the [`crate::HookReceiver`].
    Hooks,
    /// The agent's own session log: call [`AgentAdapter::log_events`] when the file grows.
    SessionLog,
    /// Hooks for some events plus the session log for the rest.
    HooksAndLog,
    /// Nothing structured: terminal activity only (the daemon's fallback).
    #[default]
    Terminal,
}

/// A session found on disk.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRef {
    pub session_id: String,
    pub transcript: Option<PathBuf>,
}

fn unsupported<T>() -> io::Result<T> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "not supported by this agent"))
}

/// One agent CLI integration. Implementations are cheap, stateless values; all state
/// (status, session ids) belongs to the daemon or to [`crate::StatusTracker`].
pub trait AgentAdapter: Send + Sync {
    /// Agent id as used in `docs/PROTOCOL.md` (`claude`, `codex`, ...).
    fn id(&self) -> &'static str;
    fn label(&self) -> &'static str;
    fn capabilities(&self) -> Capabilities;

    /// Is the CLI installed (found on PATH or at the configured program path)?
    fn installed(&self) -> bool;

    /// The option that chooses the model (`--model`, `-m`), if the CLI has one. Muster
    /// passes it with the card's model before the user's extra arguments.
    fn model_flag(&self) -> Option<&'static str> {
        None
    }

    /// A fresh session id in the format the agent accepts, if it accepts one.
    fn new_session_id(&self) -> Option<String> {
        None
    }

    /// Like [`new_session_id`](Self::new_session_id) for agents that must create the
    /// session first (Cursor runs `create-chat` in `cwd`). Call this one when launching.
    fn prepare_session_id(&self, _cwd: &Path) -> Option<String> {
        self.new_session_id()
    }

    /// Command that starts a new session. May write generated hook files into
    /// `spec.hooks.state_dir` (never into the agent's own config).
    fn launch(&self, spec: &LaunchSpec) -> io::Result<CommandSpec>;

    /// Command that resumes `session_id`. `spec.prompt`, if any, is sent as the first new
    /// message.
    fn resume(&self, spec: &LaunchSpec, session_id: &str) -> io::Result<CommandSpec>;

    /// Translate one hook envelope into zero or more events.
    fn normalize(&self, _envelope: &HookEnvelope, _at_ms: u64) -> Vec<NormalizedEvent> {
        Vec::new()
    }

    /// Find the session a launch created when Muster could not choose its id: the newest
    /// session in `cwd` started at or after `started_after_ms`.
    fn find_session(&self, _cwd: &Path, _started_after_ms: u64) -> Option<SessionRef> {
        None
    }

    /// Events from the agent's own session log after byte offset `after` (start with 0,
    /// or with the file length to skip history). Returns the events and the next offset.
    /// Used when [`Capabilities::status_source`] includes the log.
    fn log_events(&self, _card_id: &str, _log: &Path, _after: u64) -> io::Result<(Vec<NormalizedEvent>, u64)> {
        Ok((Vec::new(), _after))
    }

    /// Does this event show that `request` (same card) was settled without our answer?
    /// The receiver then releases the waiting hook. Needed because an agent may keep a
    /// permission hook running after the user answered in the terminal (Claude Code does
    /// when the call is allowed there).
    fn settles_permission(&self, _envelope: &HookEnvelope, _request: &PermissionRequest) -> bool {
        false
    }

    /// The exact line the hook must print to stdout to apply `decision` to `request`.
    fn permission_reply(&self, _request: &PermissionRequest, _decision: &PermissionDecision) -> String {
        String::new()
    }

    /// Keys that answer the agent's own permission prompt in the terminal (fallback when
    /// the hook cannot answer). `None` if there is no reliable key sequence.
    fn permission_keys(&self, _decision: &PermissionDecision) -> Option<Vec<KeyInput>> {
        None
    }

    /// Directory every transcript of this agent lives under (Claude Code:
    /// `<config>/projects`). Used by [`AgentAdapter::validate_transcript_path`].
    fn transcript_root(&self) -> Option<PathBuf> {
        None
    }

    /// `Some(resolved path)` when `path` resolves (after following symlinks, also of a
    /// not-yet-existing file's parent directories) to a `.jsonl` file under
    /// [`transcript_root`](Self::transcript_root); `None` otherwise. Transcript paths
    /// arrive in hook payloads, which any local process could forge, so never read one
    /// without this check. The receiver already applies it to every event.
    fn validate_transcript_path(&self, path: &Path) -> Option<PathBuf> {
        resolve_under(&self.transcript_root()?, path).filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
    }

    /// Where the transcript for `session_id` lives, if it exists. Prefer the
    /// `transcript_path` from events; this is the fallback (e.g. after a reboot).
    fn transcript_path(&self, _session_id: &str, _cwd: &Path) -> Option<PathBuf> {
        None
    }

    /// The command that, typed at the agent's prompt between turns, makes it name its
    /// session from the conversation (Claude Code: `/rename`).
    fn rename_command(&self) -> Option<&'static str> {
        None
    }

    /// One-shot non-interactive command that prints a short title for `prompt`, using
    /// `model` (raw model id accepted by the CLI) when known. Used for agents without an
    /// in-session rename command (Antigravity, Pi).
    fn rename_prompt_command(&self, _prompt: &str, _model: Option<&str>) -> Option<CommandSpec> {
        None
    }

    /// Raw model id (as accepted by the CLI's `--model` option) from the transcript tail.
    fn transcript_model_id(&self, _transcript: &Path) -> io::Result<Option<String>> {
        Ok(None)
    }

    /// The newest session name the agent recorded in its transcript after byte offset
    /// `after`, if any.
    fn session_name_since(&self, _transcript: &Path, _after: u64) -> io::Result<Option<String>> {
        Ok(None)
    }

    /// Read a page of chat messages, newest last. `before` is a byte offset from a previous
    /// [`ChatPage::older`]; `None` starts at the end of the file. Reads at most about
    /// `max_messages` messages and never the whole file unless it is small.
    fn read_chat(&self, _transcript: &Path, _before: Option<u64>, _max_messages: usize) -> io::Result<ChatPage> {
        unsupported()
    }

    /// Messages appended after byte offset `after` (from [`ChatPage::end`]), for live
    /// updates of an open chat view.
    fn read_chat_since(&self, _transcript: &Path, _after: u64, _max_messages: usize) -> io::Result<ChatPage> {
        unsupported()
    }

    /// Context usage derived from the transcript tail (fallback when no status line feed).
    fn context_usage(&self, _transcript: &Path) -> io::Result<Option<ContextUsage>> {
        Ok(None)
    }

    /// State of the latest turn from the transcript tail.
    fn turn_state(&self, _transcript: &Path) -> io::Result<TurnState> {
        Ok(TurnState::Unknown)
    }
}

/// The set of adapters the receiver dispatches to, by agent id.
#[derive(Clone)]
pub struct AdapterRegistry {
    adapters: Vec<Arc<dyn AgentAdapter>>,
}

impl AdapterRegistry {
    pub fn empty() -> Self {
        AdapterRegistry { adapters: Vec::new() }
    }

    pub fn with(mut self, adapter: Arc<dyn AgentAdapter>) -> Self {
        self.adapters.retain(|a| a.id() != adapter.id());
        self.adapters.push(adapter);
        self
    }

    pub fn get(&self, id: &str) -> Option<&Arc<dyn AgentAdapter>> {
        self.adapters.iter().find(|a| a.id() == id)
    }

    pub fn all(&self) -> &[Arc<dyn AgentAdapter>] {
        &self.adapters
    }
}

impl Default for AdapterRegistry {
    /// All built-in adapters.
    fn default() -> Self {
        AdapterRegistry::empty()
            .with(Arc::new(crate::claude::ClaudeCode::default()))
            .with(Arc::new(crate::codex::Codex::default()))
            .with(Arc::new(crate::cursor::Cursor::default()))
            .with(Arc::new(crate::opencode::Opencode::default()))
            .with(Arc::new(crate::basic::Gemini::default()))
            .with(Arc::new(crate::antigravity::Antigravity::default()))
            .with(Arc::new(crate::basic::Qwen::default()))
            .with(Arc::new(crate::pi::Pi::default()))
    }
}

/// Look `name` up on `PATH`.
pub fn find_on_path(name: &str) -> Option<PathBuf> {
    if name.contains('/') || (cfg!(windows) && name.contains('\\')) {
        return runnable(PathBuf::from(name));
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find_map(|d| runnable(d.join(name)))
}

#[cfg(unix)]
fn runnable(p: PathBuf) -> Option<PathBuf> {
    is_executable(&p).then_some(p)
}

/// `p`, or `p` with one of the endings Windows runs. npm puts a `.cmd` beside an
/// extensionless script that only a Unix shell can run.
#[cfg(windows)]
fn runnable(p: PathBuf) -> Option<PathBuf> {
    const EXTS: [&str; 4] = ["exe", "com", "cmd", "bat"];
    if p.extension().is_some_and(|e| EXTS.iter().any(|x| e.eq_ignore_ascii_case(x))) {
        return p.is_file().then_some(p);
    }
    EXTS.iter().map(|e| PathBuf::from(format!("{}.{e}", p.display()))).find(|p| p.is_file())
}

/// The user's home folder: `$HOME`, or `%USERPROFILE%` on Windows, which is where the
/// agents look there whatever a Unix-like shell set `HOME` to.
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).filter(|h| !h.is_empty()).map(PathBuf::from)
}

/// `bin` as the first word of a hook command line. On Windows an agent may run it with
/// Git Bash, PowerShell or cmd.exe, which agree only on a path with `/` and no spaces;
/// a path with spaces is replaced by its short (8.3) form.
pub fn hook_command(bin: &str) -> String {
    #[cfg(unix)]
    return shell_quote(bin);
    #[cfg(windows)]
    {
        let plain = |s: &str| s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./\\:~".contains(&b));
        let short = if plain(bin) { None } else { short_path(bin) };
        let p = short.as_deref().unwrap_or(bin).replace('\\', "/");
        if plain(&p) {
            p
        } else {
            format!("\"{p}\"")
        }
    }
}

/// A program's path that needs no quotes in a shell command, where there is one.
pub fn plain_path(p: &str) -> String {
    if cfg!(windows) {
        hook_command(p).trim_matches('"').to_string()
    } else {
        p.to_string()
    }
}

#[cfg(windows)]
fn short_path(p: &str) -> Option<String> {
    let w: Vec<u16> = p.encode_utf16().chain([0]).collect();
    let mut buf = [0u16; 1024];
    let n = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetShortPathNameW(w.as_ptr(), buf.as_mut_ptr(), buf.len() as u32)
    } as usize;
    (n > 0 && n < buf.len()).then(|| String::from_utf16_lossy(&buf[..n]))
}

/// Fills `b` with random bytes from the system.
pub(crate) fn fill_random(b: &mut [u8]) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Read;
        std::fs::File::open("/dev/urandom")?.read_exact(b)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
        let n = b.len() as u32;
        let r = unsafe { BCryptGenRandom(std::ptr::null_mut(), b.as_mut_ptr(), n, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
        if r < 0 {
            return Err(io::Error::other("BCryptGenRandom failed"));
        }
        Ok(())
    }
}

#[cfg(unix)]
fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}

/// Current time in unix milliseconds.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// A new per-launch hook secret: 32 random bytes, hex.
pub fn new_hook_secret() -> String {
    let mut b = [0u8; 32];
    fill_random(&mut b).expect("random bytes");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Constant-time equality for secrets.
pub fn secret_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Resolves `path` with symlinks followed and returns it if it lies under `root`
/// (also resolved). For a path that does not exist yet, the deepest existing ancestor is
/// resolved and the rest must be plain names (no `..`, no `.`).
pub fn resolve_under(root: &Path, path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    if !path.is_absolute() {
        return None;
    }
    let root = std::fs::canonicalize(root).ok()?;
    let mut existing = path.to_path_buf();
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    let resolved = loop {
        match std::fs::canonicalize(&existing) {
            Ok(p) => break p,
            Err(_) => {
                let name = match existing.components().next_back()? {
                    Component::Normal(n) => n.to_os_string(),
                    _ => return None,
                };
                rest.push(name);
                if !existing.pop() {
                    return None;
                }
            }
        }
    };
    let mut full = resolved;
    for n in rest.into_iter().rev() {
        full.push(n);
    }
    (full.starts_with(&root) && full != root).then_some(full)
}
