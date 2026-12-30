//! What the daemon asks of the system in different words on Unix and Windows: private
//! files, the lock on its folder, its log file, and being told to stop.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

pub use imp::*;

/// Options for writing a file only this user may read. On Windows a file
/// inherits that from the data folder (`make_private`).
pub fn private_file() -> OpenOptions {
    #[allow(unused_mut)]
    let mut o = OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o
}

/// Renames the log at `path` to `<name>.1`, replacing an older one, and opens a new one.
fn fresh_log(path: &Path) -> io::Result<File> {
    let mut old = path.to_path_buf().into_os_string();
    old.push(".1");
    std::fs::rename(path, &old)?;
    private_file().create(true).append(true).open(path)
}

#[cfg(unix)]
mod imp {
    use super::*;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    pub fn make_private(path: &Path, mode: u32) -> io::Result<()> {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
    }

    /// Whether this process got the lock; it is held as long as the file is open.
    pub fn try_lock(f: &File) -> bool {
        unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
    }

    /// The file stderr goes to.
    #[cfg(target_os = "macos")]
    fn stderr_path() -> Option<PathBuf> {
        let mut buf = vec![0u8; libc::PATH_MAX as usize];
        if unsafe { libc::fcntl(2, libc::F_GETPATH, buf.as_mut_ptr()) } != 0 {
            return None;
        }
        let len = buf.iter().position(|&b| b == 0).unwrap_or(0);
        Some(PathBuf::from(String::from_utf8_lossy(&buf[..len]).into_owned()))
    }

    #[cfg(not(target_os = "macos"))]
    fn stderr_path() -> Option<PathBuf> {
        std::fs::read_link("/proc/self/fd/2").ok()
    }

    /// When stderr is a regular file larger than `max`, starts a new one.
    pub fn rotate_stderr(max: u64) {
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(2, &mut st) } != 0 || (st.st_mode & libc::S_IFMT) != libc::S_IFREG {
            return;
        }
        if (st.st_size as u64) <= max {
            return;
        }
        let Some(path) = stderr_path() else { return };
        if let Ok(f) = fresh_log(&path) {
            unsafe {
                libc::dup2(f.as_raw_fd(), 2);
            }
        }
    }

    /// Resolves when the daemon should stop.
    pub async fn stop_requested() -> Result<(), String> {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
        let mut int = signal(SignalKind::interrupt()).map_err(|e| e.to_string())?;
        let mut hup = signal(SignalKind::hangup()).map_err(|e| e.to_string())?;
        tokio::select! {
            _ = term.recv() => {}
            _ = int.recv() => {}
            _ = hup.recv() => {}
        }
        Ok(())
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::io::{AsRawHandle, IntoRawHandle};
    use std::path::PathBuf;
    use windows_sys::Win32::Storage::FileSystem::{GetFileType, GetFinalPathNameByHandleW, FILE_TYPE_DISK};
    use windows_sys::Win32::System::Console::{SetStdHandle, STD_ERROR_HANDLE};

    pub fn make_private(path: &Path, _mode: u32) -> io::Result<()> {
        muster_core::win::make_private(path)
    }

    pub fn try_lock(f: &File) -> bool {
        f.try_lock().is_ok()
    }

    /// When stderr is a file larger than `max`, starts a new one.
    pub fn rotate_stderr(max: u64) {
        let h = io::stderr().as_raw_handle();
        if h.is_null() || unsafe { GetFileType(h) } != FILE_TYPE_DISK {
            return;
        }
        let mut buf = [0u16; 2048];
        let n = unsafe { GetFinalPathNameByHandleW(h, buf.as_mut_ptr(), buf.len() as u32, 0) } as usize;
        if n == 0 || n >= buf.len() {
            return;
        }
        let path = PathBuf::from(String::from_utf16_lossy(&buf[..n]));
        if std::fs::metadata(&path).map_or(0, |m| m.len()) <= max {
            return;
        }
        if let Ok(f) = fresh_log(&path) {
            // Kept open for good: it is stderr now.
            unsafe { SetStdHandle(STD_ERROR_HANDLE, f.into_raw_handle()) };
        }
    }

    /// Resolves when the daemon should stop: Ctrl+C, the end of the Windows session, or
    /// the app asking for it.
    pub async fn stop_requested() -> Result<(), String> {
        use tokio::signal::windows;
        let mut brk = windows::ctrl_break().map_err(|e| e.to_string())?;
        let mut close = windows::ctrl_close().map_err(|e| e.to_string())?;
        let mut shutdown = windows::ctrl_shutdown().map_err(|e| e.to_string())?;
        let (tx, rx) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            if muster_core::win::wait_for_stop().is_ok() {
                let _ = tx.send(());
            }
        });
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = brk.recv() => {}
            _ = close.recv() => {}
            _ = shutdown.recv() => {}
            Ok(()) = rx => {}
        }
        Ok(())
    }

    /// Adds the folders agent CLIs install themselves into when `PATH` lacks them: the
    /// app may have been started before they were installed. Call before any thread runs.
    pub fn extend_path() {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
        let home = muster_core::util::home_dir();
        let more = [
            home.as_ref().map(|h| h.join(".local").join("bin")),
            std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("npm")),
            home.map(|h| h.join(".bun").join("bin")),
        ];
        for d in more.into_iter().flatten() {
            if d.is_dir() && !dirs.iter().any(|x| x.as_os_str().eq_ignore_ascii_case(d.as_os_str())) {
                dirs.push(d);
            }
        }
        if let Ok(p) = std::env::join_paths(dirs) {
            std::env::set_var("PATH", p);
        }
    }
}

/// Makes a link for a test. False where Windows does not let this user make links to
/// files (without developer mode); links to folders (junctions) always work.
#[cfg(test)]
pub fn test_link(target: &Path, at: &Path) -> bool {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, at).unwrap();
    #[cfg(windows)]
    if target.is_dir() {
        let out = std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).arg(at).arg(target).output();
        assert!(out.unwrap().status.success());
    } else {
        return std::os::windows::fs::symlink_file(target, at).is_ok();
    }
    true
}
