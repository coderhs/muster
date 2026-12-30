//! What a session backend is: the trait, and what every implementation shares. tmux
//! runs the sessions on macOS and Linux (`tmux.rs`), a host process per card on
//! Windows (`winhost`).

use std::collections::HashSet;
use std::future::Future;
use std::io;

use crate::pty::{ClientHandle, Pty};
use crate::util::Result;

pub const SESSION_PREFIX: &str = "m-";

pub fn session_name(card_id: &str) -> String {
    format!("{SESSION_PREFIX}{card_id}")
}

/// Everything needed to start a card's session.
#[derive(Debug, Clone)]
pub struct SessionSpec {
    pub card_id: String,
    pub cwd: String,
    /// Argv run inside the login shell, or `None` for an interactive shell.
    pub argv: Option<Vec<String>>,
    pub env: Vec<(String, String)>,
    pub cols: u16,
    pub rows: u16,
    /// Argv of the worktree setup to run first; the session goes on to `argv` when it
    /// succeeds and to a shell when not. (tmux sessions do this with a wrapper script.)
    #[cfg(windows)]
    pub setup: Option<Vec<String>>,
    /// Saved scrollback to show above the new session.
    #[cfg(windows)]
    pub replay: Option<String>,
}

/// What a [`SessionWatch`] reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchEvent {
    /// Sessions may have been created or destroyed.
    Sessions,
    /// A card session finished its worktree setup with this exit code.
    SetupDone { card_id: String, code: i32 },
    /// A session armed with `watch_silence` produced no output for the
    /// configured time.
    Silence { card_id: String },
    /// A session armed with `watch_activity` produced output.
    Activity { card_id: String },
}

/// Paste-buffer names the alert hooks set (and delete at once) so the control client
/// hears about silence and activity in a session.
pub const SILENCE_MARK: &str = "muster-silence:";
pub const ACTIVITY_MARK: &str = "muster-activity:";

/// Window name a setup wrapper sets when it finishes: `muster-setup:<exit code>`.
pub const SETUP_MARK: &str = "muster-setup:";

/// Notifications that the set of live sessions may have changed.
pub trait SessionWatch: Send {
    /// Resolves with the next event, or `None` when the watch has ended, after which
    /// it must be recreated.
    fn next(&mut self) -> impl Future<Output = Option<WatchEvent>> + Send;
}

pub trait SessionBackend: Send + Sync + 'static {
    type Watch: SessionWatch;

    fn create(&self, spec: &SessionSpec) -> impl Future<Output = Result<()>> + Send;
    fn kill(&self, card_id: &str) -> impl Future<Output = Result<()>> + Send;
    fn exists(&self, card_id: &str) -> impl Future<Output = bool> + Send;
    /// Card ids that currently have a session.
    fn list(&self) -> impl Future<Output = Result<HashSet<String>>> + Send;
    fn window_size(&self, card_id: &str) -> impl Future<Output = Option<(u16, u16)>> + Send;
    /// Sends input to a session nobody is attached to.
    fn send_input(&self, card_id: &str, data: &[u8]) -> impl Future<Output = Result<()>> + Send;
    /// Starts a terminal client of this session, which first draws the whole screen.
    fn open_client(&self, card_id: &str, cols: u16, rows: u16) -> io::Result<(Pty, ClientHandle)>;
    /// The exit code recorded for an ended session, consumed on read.
    fn take_exit_code(&self, card_id: &str) -> Option<i32>;
    /// The last lines an ended session showed, as plain text, consumed on read.
    fn take_exit_output(&self, _card_id: &str) -> Option<String> {
        None
    }
    fn watch(&self) -> impl Future<Output = Result<Self::Watch>> + Send;
    /// Stops whatever `watch` started (called when no sessions remain).
    fn unwatch(&self) -> impl Future<Output = ()> + Send;
}

/// Variables an agent CLI sets for the programs it starts. When the daemon is itself
/// started from inside such a session (a terminal in Claude Code, say), they must not
/// reach the cards: Claude Code that finds them takes itself for a child of that
/// session and keeps no transcript or prompt history of its own.
pub fn is_agent_session_var(name: &str) -> bool {
    // The user's own setting: where Git Bash is on Windows.
    if name == "CLAUDE_CODE_GIT_BASH_PATH" {
        return false;
    }
    name == "CLAUDECODE"
        || name == "CLAUDE_PID"
        || name == "CLAUDE_EFFORT"
        || name == "AI_AGENT"
        || name.starts_with("CLAUDE_CODE_")
}

/// How many lines of a dead pane the pane-died hook keeps.
pub(crate) const EXIT_OUTPUT_LINES: u32 = 200;

/// The end of a dead pane's text as the user should see it: no trailing spaces, no
/// blank lines at either end, at most 40 lines and 4 KiB.
pub fn exit_output(text: &str) -> String {
    const MAX_LINES: usize = 40;
    const MAX_BYTES: usize = 4096;
    let mut lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    // `remain-on-exit` adds its own notice below the program's output.
    if let Some(i) = lines.iter().rposition(|l| !l.is_empty()) {
        if lines[i].starts_with("Pane is dead (") {
            lines.truncate(i);
        }
    }
    let end = lines.iter().rposition(|l| !l.is_empty()).map_or(0, |i| i + 1);
    let mut start = end.saturating_sub(MAX_LINES);
    while start < end && lines[start].is_empty() {
        start += 1;
    }
    let mut out = lines[start..end].join("\n");
    while out.len() > MAX_BYTES {
        match out.find('\n') {
            Some(i) => out.drain(..=i),
            None => {
                let mut cut = out.len() - MAX_BYTES;
                while !out.is_char_boundary(cut) {
                    cut += 1;
                }
                out.drain(..cut)
            }
        };
    }
    out
}
