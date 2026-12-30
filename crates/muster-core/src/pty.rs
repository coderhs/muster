//! The daemon's end of a terminal client: a pseudo-terminal with tmux in it, or on
//! Windows a connection to the session's host.

#[cfg(unix)]
#[path = "pty_unix.rs"]
mod imp;
#[cfg(windows)]
#[path = "pty_windows.rs"]
mod imp;

pub use imp::{ClientHandle, Pty};
