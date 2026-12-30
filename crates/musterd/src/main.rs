//! musterd: owns Muster's state and serves the WebSocket API.

mod accounts;
mod agents;
mod context;
mod docs;
mod files;
mod idle;
#[cfg(target_os = "macos")]
mod launchd;
mod remote;
mod rename;
mod scrollback;
mod server;
mod state;
mod stats;
mod summarize;
mod sys;
mod usage;

use std::io::Write;
use std::path::{Path, PathBuf};

use muster_core::session::SessionBackend;
use muster_core::store::Store;
use muster_core::util::{hex, random_bytes};
use muster_core::Backend;
use tokio::net::TcpListener;

#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => {
        $crate::log_line(&format!($($arg)*))
    };
}

/// Lines written since the last size check of the log file.
static LOG_LINES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn log_line(msg: &str) {
    eprintln!("[musterd {}] {msg}", timestamp());
    if LOG_LINES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 200 == 199 {
        rotate_log();
    }
}

fn log_max_bytes() -> u64 {
    std::env::var("MUSTER_LOG_MAX_BYTES").ok().and_then(|v| v.parse().ok()).unwrap_or(5 * 1024 * 1024)
}

/// When stderr is a regular file (launchd or the app redirect it) larger than the
/// limit, it is renamed to `<name>.1` (replacing an older one) and a fresh file takes
/// its place, so the log never grows without bound.
pub fn rotate_log() {
    sys::rotate_stderr(log_max_bytes());
}

pub fn timestamp() -> String {
    let ms = muster_core::util::now_ms();
    let secs = ms / 1000;
    format!("{:02}:{:02}:{:02}.{:03}Z", (secs / 3600) % 24, (secs / 60) % 60, secs % 60, ms % 1000)
}

const USAGE: &str = "usage: musterd [run | install-agent | uninstall-agent | print-plist | --version]

Environment:
  MUSTER_HOME          data directory (default ~/Library/Application Support/Muster,
                       ~/.local/share/muster on Linux,
                       %LOCALAPPDATA%\\MusterData on Windows)
  MUSTER_PORT          fixed port to listen on (default: ephemeral)
  MUSTER_TMUX_SOCKET   tmux socket name, must start with \"muster\" (default muster)
  MUSTER_TMUX          path to the tmux binary";

/// The `muster` CLI: `MUSTER_CLI_BIN`, else next to this executable.
pub fn cli_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("MUSTER_CLI_BIN").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    let p = std::env::current_exe().ok()?.parent()?.join(format!("muster{}", std::env::consts::EXE_SUFFIX));
    p.is_file().then_some(p)
}

pub fn muster_home() -> PathBuf {
    if let Some(h) = std::env::var_os("MUSTER_HOME").filter(|h| !h.is_empty()) {
        return PathBuf::from(h);
    }
    let home = muster_core::util::home_dir().unwrap_or_else(std::env::temp_dir);
    default_home(&home)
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

fn main() {
    #[cfg(windows)]
    sys::extend_path();
    let arg = std::env::args().nth(1);
    let result = match arg.as_deref() {
        None | Some("run") => run(),
        Some("install-agent" | "uninstall-agent" | "print-plist") if !cfg!(target_os = "macos") => {
            Err("this command manages a launchd agent, which is macOS only; the app starts the daemon itself".into())
        }
        // A card's session, started by the daemon (see `muster_core::winhost`).
        #[cfg(windows)]
        Some("session-host") => muster_core::winhost::host::run(),
        #[cfg(windows)]
        Some("stop") => stop(),
        #[cfg(target_os = "macos")]
        Some("install-agent") => launchd::install(),
        #[cfg(target_os = "macos")]
        Some("uninstall-agent") => launchd::uninstall(),
        #[cfg(target_os = "macos")]
        Some("print-plist") => {
            print!("{}", launchd::plist());
            Ok(())
        }
        Some("--version" | "-V") => {
            println!("musterd {} ({})", env!("CARGO_PKG_VERSION"), env!("MUSTER_BUILD_COMMIT"));
            Ok(())
        }
        Some("--help" | "-h" | "help") => {
            println!("{USAGE}");
            Ok(())
        }
        Some(other) => Err(format!("unknown command {other:?}\n{USAGE}")),
    };
    if let Err(e) = result {
        eprintln!("musterd: {e}");
        std::process::exit(1);
    }
}

/// `musterd stop`, for the installer: asks the running daemon to stop and waits for it.
/// Sessions keep running.
#[cfg(windows)]
fn stop() -> Result<(), String> {
    use muster_core::win::{created, request_stop};
    let text = std::fs::read_to_string(muster_home().join("daemon.json")).unwrap_or_default();
    let info: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let Some(pid) = info["pid"].as_u64().map(|p| p as u32) else { return Ok(()) };
    let Some(at) = created(pid) else { return Ok(()) };
    if !request_stop(pid) {
        return Ok(()); // No daemon: another program has its pid now.
    }
    for _ in 0..200 {
        if created(pid) != Some(at) {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Err(format!("the daemon (pid {pid}) did not stop"))
}

/// Takes an exclusive lock on `daemon.lock`; held for the life of the process.
fn lock_home(home: &Path) -> Result<std::fs::File, String> {
    let path = home.join("daemon.lock");
    let f = sys::private_file()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if !sys::try_lock(&f) {
        let owner = std::fs::read_to_string(home.join("daemon.json")).unwrap_or_default();
        return Err(format!("another musterd is already running for {} {}", home.display(), owner.trim()));
    }
    Ok(f)
}

/// `exposed`: others may have read the data folder, so its token is replaced.
fn ensure_token(home: &Path, exposed: bool) -> Result<String, String> {
    let path = home.join("token");
    match std::fs::read_to_string(&path) {
        Ok(t) if !t.trim().is_empty() && !exposed => {
            let private = sys::make_private(&path, 0o600);
            if cfg!(windows) {
                private.map_err(|e| format!("cannot make {} private: {e}", path.display()))?;
            }
            return Ok(t.trim().to_string());
        }
        _ => {}
    }
    if exposed {
        // It may be a link to another file, which must not be written to.
        let _ = std::fs::remove_file(&path);
    }
    let token = hex(&random_bytes(32));
    let mut f = sys::private_file()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    f.write_all(token.as_bytes()).map_err(|e| e.to_string())?;
    sys::make_private(&path, 0o600).map_err(|e| e.to_string())?;
    Ok(token)
}

fn write_daemon_json(home: &Path, port: u16) -> Result<(), String> {
    let body = serde_json::json!({
        "pid": std::process::id(),
        "port": port,
        "version": env!("CARGO_PKG_VERSION"),
    })
    .to_string();
    let tmp = home.join("daemon.json.tmp");
    std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, home.join("daemon.json")).map_err(|e| e.to_string())
}

fn run() -> Result<(), String> {
    let home = muster_home();
    std::fs::create_dir_all(&home).map_err(|e| format!("{}: {e}", home.display()))?;
    let exposed = sys::close_home(&home).map_err(|e| format!("cannot make {} private: {e}", home.display()))?;
    rotate_log();
    let _lock = lock_home(&home)?;
    let token = ensure_token(&home, exposed)?;
    if exposed {
        sys::home_closed(&home);
    }
    let mut store = Store::open(&home.join("muster.db")).map_err(|e| e.to_string())?;
    let _ = store.prune_activity();
    let socket = std::env::var("MUSTER_TMUX_SOCKET").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "muster".into());
    let backend = Backend::new(&home, &socket).map_err(|e| e.to_string())?;
    let port: u16 = match std::env::var("MUSTER_PORT") {
        Ok(p) if !p.is_empty() => p.parse().map_err(|_| format!("bad MUSTER_PORT {p:?}"))?,
        _ => 0,
    };

    // Two workers: file reads (transcripts) run in `block_in_place` on one while the
    // other keeps terminals and pings flowing.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(512 * 1024)
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async move {
        let listener =
            TcpListener::bind(("127.0.0.1", port)).await.map_err(|e| format!("bind 127.0.0.1:{port}: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let (agents, hook_events) = agents::Agents::new(&home);
        agents.load_usage(
            store.meta_get(usage::META_KEY).ok().flatten(),
            store.meta_get(usage::LEGACY_META_KEY).ok().flatten(),
        );
        let (state, output_rx) = state::State::new(home.clone(), token, store, backend, agents);
        state.backend.reload_config().await;
        state.backend.stop_control_clients().await;
        state.backend.set_clipboard(state.settings().clipboard_passthrough).await;
        // Sessions outlive the daemon: pick up whatever is still running.
        state.reconcile().await;
        state.agents.restore_all(&state);
        if let Some(rx) = hook_events {
            tokio::spawn(agents::run(state.clone(), rx));
        }
        tokio::spawn(state.clone().output_activity(output_rx));
        tokio::spawn(stats::run(state.clone()));
        tokio::spawn(scrollback::run(state.clone()));
        tokio::spawn(idle::run(state.clone()));
        match cli_path().map(|cli| context::write_guidance(&home, &cli)) {
            Some(Ok(g)) => state.agents.set_guidance(g),
            Some(Err(e)) => log!("writing agent instructions: {e}"),
            None => log!("muster CLI not found next to musterd (set MUSTER_CLI_BIN); agents get no CLI instructions"),
        }
        state.update_keep_awake();
        if state.settings().auto_restore {
            let cards = state.store.lock().unwrap().all_cards().unwrap_or_default();
            for card in cards.into_iter().filter(|c| c.restorable) {
                log!("restoring card {}", card.id);
                match server::start_card(&state, card).await {
                    Ok(c) => state.emit_card(c),
                    Err(e) => log!("restore failed: {e}"),
                }
            }
        }
        log!(
            "listening on 127.0.0.1:{port}, home {}, tmux socket {}, {} live session(s)",
            home.display(),
            socket,
            state.live_count()
        );
        write_daemon_json(&home, port)?;
        tokio::spawn(state.clone().watch_sessions());
        tokio::spawn(server::serve(state.clone(), listener));
        remote::init(&state).await;

        sys::stop_requested().await?;
        log!("shutting down; sessions keep running");
        state.scrollback.save_changed(&state).await;
        // Leave nothing of ours behind in tmux but the card sessions themselves.
        state.backend.stop_control_clients().await;
        if state.live_count() == 0 {
            state.backend.unwatch().await;
        }
        state.agents.close();
        let _ = std::fs::remove_file(home.join("daemon.json"));
        Ok::<(), String>(())
    })?;
    // Leave without running destructors for the runtime: terminal clients in
    // PTYs exit on their own when their masters close with the process.
    std::process::exit(0);
}
