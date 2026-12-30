//! Core of the Muster daemon: the SQLite store, the session backends,
//! terminal attachment and git worktrees.

pub mod agents;
pub mod attach;
pub mod changes;
pub mod power;
pub mod procstats;
pub mod pty;
pub mod rank;
pub mod session;
pub mod store;
pub mod summary;
#[cfg(unix)]
pub mod tmux;
pub mod util;
#[cfg(windows)]
pub mod win;
#[cfg(windows)]
pub mod winhost;
pub mod worktree;

/// What runs the sessions on this system.
#[cfg(unix)]
pub type Backend = tmux::TmuxBackend;
#[cfg(windows)]
pub type Backend = winhost::HostBackend;

pub use util::Result;
