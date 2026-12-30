//! The session host: `musterd session-host`, one process per card.
//!
//! It owns the card's pseudo-console and an emulator of its screen, and outlives the
//! daemon. The daemon reaches it on a loopback port named, with a random token, in
//! `host/<card>.json`. Every connection starts with one line of JSON holding the token
//! and an `op`; see [`Host::serve`].

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::conpty::ConPty;
use super::filter::{Filter, Query};
use super::{launch, HostFile, FRAME_INPUT, FRAME_RESIZE};
use crate::session::{exit_output, EXIT_OUTPUT_LINES};
use crate::util::{hex, now_ms, random_bytes};

/// Lines of history kept per session; the viewers keep as many.
const HISTORY: usize = 5000;
/// Chunks waiting for a viewer before it is dropped (it then attaches afresh).
const VIEWER_QUEUE: usize = 1024;
/// How long a program may take to end after its console closed.
const CLOSE_GRACE: Duration = Duration::from_secs(3);

struct Screen {
    parser: vt100::Parser,
    filter: Filter,
    viewers: Vec<(u64, SyncSender<Arc<[u8]>>)>,
    watchers: Vec<SyncSender<Arc<[u8]>>>,
    next_viewer: u64,
    last_output: i64,
    /// Report once when nothing was printed for this long.
    silence: Option<Duration>,
    quiet_since: Instant,
    /// Report the next output once.
    activity: bool,
    setup: Option<i32>,
    /// The daemon ended the session: leave no exit status.
    killed: bool,
}

struct Host {
    screen: Mutex<Screen>,
    changed: Condvar,
    input: Mutex<File>,
    pty: ConPty,
    file: PathBuf,
    /// Without the child's pid; rewritten when a program starts.
    info: Mutex<HostFile>,
}

impl Screen {
    fn emit(&mut self, event: Value) {
        let line: Arc<[u8]> = format!("{event}\n").into_bytes().into();
        self.watchers.retain(|w| w.try_send(line.clone()).is_ok());
    }

    fn show(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        self.parser.process(data);
        let chunk: Arc<[u8]> = data.into();
        // Dropping the sender ends the viewer's connection.
        self.viewers.retain(|(_, v)| v.try_send(chunk.clone()).is_ok());
    }

    /// The last `history` lines above the screen, then the screen: each row's bytes and
    /// whether it runs on into the next.
    fn rows(&mut self, history: usize, escapes: bool) -> Vec<(Vec<u8>, bool)> {
        let screen = self.parser.screen_mut();
        let (height, cols) = screen.size();
        let height = height as usize;
        screen.set_scrollback(usize::MAX);
        let mut above = screen.scrollback().min(history);
        let mut out = Vec::with_capacity(above + height);
        loop {
            screen.set_scrollback(above);
            // The rows on view from here down; those below the history come last.
            let take = if above == 0 { height } else { above.min(height) };
            let wrapped: Vec<bool> = (0..take as u16).map(|r| screen.row_wrapped(r)).collect();
            if escapes {
                out.extend(screen.rows_formatted(0, cols).take(take).zip(wrapped));
            } else {
                out.extend(screen.rows(0, cols).take(take).map(String::into_bytes).zip(wrapped));
            }
            if above == 0 {
                break;
            }
            above -= take;
        }
        out
    }

    /// The history and screen as text, wrapped lines joined.
    fn capture(&mut self, history: usize, escapes: bool) -> Vec<u8> {
        let mut out = Vec::new();
        for (row, wrapped) in self.rows(history, escapes) {
            out.extend_from_slice(&row);
            if escapes && !row.is_empty() {
                out.extend_from_slice(b"\x1b[m");
            }
            if !wrapped {
                out.push(b'\n');
            }
        }
        out
    }

    /// What brings a blank or used terminal to exactly this state: reset, the history
    /// scrolled off the top, the screen, and the modes the program set.
    fn snapshot(&mut self) -> Vec<u8> {
        let height = self.parser.screen().size().0 as usize;
        let mut rows = self.rows(HISTORY, true);
        rows.truncate(rows.len() - height);
        let mut out = b"\x1bc".to_vec();
        for (row, wrapped) in &rows {
            out.extend_from_slice(row);
            out.extend_from_slice(if *wrapped { b"\x1b[m" } else { b"\x1b[m\r\n" });
        }
        if !rows.is_empty() {
            out.extend(std::iter::repeat_n(b"\r\n", height - 1).flatten());
        }
        let screen = self.parser.screen();
        if screen.alternate_screen() {
            out.extend_from_slice(b"\x1b[?1049h");
        }
        out.extend(screen.state_formatted());
        if self.filter.focus_events {
            out.extend_from_slice(b"\x1b[?1004h");
        }
        out
    }
}

/// Runs the host. The session's description is read from stdin (it holds secrets, which
/// a command line would show); one line on stdout says whether the session is up.
pub fn run() -> Result<(), String> {
    // Ctrl+C may be switched off in this process by whoever started the daemon, and the
    // programs in the console would inherit that.
    unsafe { windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 0) };
    let mut text = String::new();
    io::stdin().read_to_string(&mut text).map_err(|e| e.to_string())?;
    let spec: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    drop(text);
    match start(&spec) {
        Ok(host) => {
            println!("ok");
            host.run(&spec);
            Ok(())
        }
        Err(e) => {
            println!("{e}");
            Err(e.to_string())
        }
    }
}

fn str_of<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}

fn argv_of(v: &Value) -> Option<Vec<String>> {
    let a: Vec<String> = v.as_array()?.iter().filter_map(|s| s.as_str().map(str::to_string)).collect();
    (!a.is_empty()).then_some(a)
}

fn start(spec: &Value) -> io::Result<Arc<Host>> {
    let size = |k: &str, d: u16| spec[k].as_u64().map_or(d, |n| n.clamp(2, 1000) as u16);
    let (cols, rows) = (size("cols", 120), size("rows", 36));
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let (pty, input, output) = ConPty::new(cols, rows)?;
    let mut filter = Filter::default();
    filter.allow_clipboard = spec["clipboard"] == true;
    let mut screen = Screen {
        parser: vt100::Parser::new(rows, cols, HISTORY),
        filter,
        viewers: vec![],
        watchers: vec![],
        next_viewer: 1,
        last_output: now_ms(),
        silence: None,
        quiet_since: Instant::now(),
        activity: false,
        setup: None,
        killed: false,
    };
    if let Ok(saved) = std::fs::read(str_of(spec, "replay")) {
        screen.parser.process(&saved);
        screen.parser.process(b"\x1b[m\r\n\x1b[2m[muster] restored after the session was lost\x1b[0m\r\n");
        // The console starts by clearing the screen: move the old text above it.
        let blank = b"\r\n".repeat(rows as usize);
        screen.parser.process(&blank);
    }
    let info = HostFile {
        pid: std::process::id(),
        created: crate::win::created(std::process::id()).unwrap_or(0),
        port: listener.local_addr()?.port(),
        token: hex(&random_bytes(32)),
        child: None,
    };
    let host = Arc::new(Host {
        screen: Mutex::new(screen),
        changed: Condvar::new(),
        input: Mutex::new(input),
        pty,
        file: PathBuf::from(str_of(spec, "file")),
        info: Mutex::new(info),
    });
    host.info.lock().unwrap().write(&host.file)?;
    let h = host.clone();
    thread("output", move || h.pump(output))?;
    let h = host.clone();
    thread("timer", move || h.watch_silence())?;
    let h = host.clone();
    thread("accept", move || {
        for conn in listener.incoming().flatten() {
            let h = h.clone();
            let _ = thread("conn", move || {
                let _ = h.serve(conn);
            });
        }
    })?;
    Ok(host)
}

fn thread(name: &str, f: impl FnOnce() + Send + 'static) -> io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new().name(name.into()).stack_size(256 * 1024).spawn(f)
}

impl Host {
    /// Runs the setup script, if any, then the program, and records how it ended.
    fn run(&self, spec: &Value) {
        let cwd = str_of(spec, "cwd");
        let shell = str_of(spec, "shell");
        let mut env: Vec<(String, String)> =
            std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect();
        for (k, v) in spec["env"].as_object().into_iter().flatten() {
            env.retain(|(e, _)| !e.eq_ignore_ascii_case(k));
            env.push((k.clone(), v.as_str().unwrap_or_default().to_string()));
        }
        let mut argv = argv_of(&spec["argv"]).unwrap_or_else(|| launch::shell_argv(shell, None));
        if let Some(setup) = argv_of(&spec["setup"]) {
            let code = self.program(&setup, cwd, &env);
            let mut s = self.screen.lock().unwrap();
            if s.killed {
                return self.hold();
            }
            s.setup = Some(code);
            s.emit(json!({ "event": "setup", "code": code }));
            if code != 0 {
                let note = format!(
                    "[muster] worktree setup failed (exit {code}). Fix it in this shell, then start the card again."
                );
                argv = launch::shell_argv(shell, Some(&note));
            }
        }
        let code = self.program(&argv, cwd, &env);
        // Ends whatever still uses the console, and lets the last output through.
        self.pty.close();
        std::thread::sleep(Duration::from_millis(50));
        let mut s = self.screen.lock().unwrap();
        if s.killed {
            return self.hold();
        }
        let text = s.capture(EXIT_OUTPUT_LINES as usize, false);
        let exit = PathBuf::from(str_of(spec, "exit"));
        let _ = std::fs::write(exit.with_extension("out"), exit_output(&String::from_utf8_lossy(&text)));
        let _ = std::fs::write(&exit, format!("{code}:"));
        // Last: without this file the session counts as over.
        let _ = std::fs::remove_file(&self.file);
        drop(s);
        // Viewers get what is still queued for them.
        self.screen.lock().unwrap().viewers.clear();
        std::thread::sleep(Duration::from_millis(100));
    }

    /// The thread that serves the kill ends the process.
    fn hold(&self) {
        std::thread::sleep(CLOSE_GRACE * 2);
    }

    /// Runs one program in the console and returns its exit code; 127 when it cannot be
    /// started, with the reason on the screen, as a shell would do.
    fn program(&self, argv: &[String], cwd: &str, env: &[(String, String)]) -> i32 {
        let started = launch::resolve(argv)
            .and_then(|line| self.pty.spawn(&line, cwd, env).map_err(|e| format!("{}: {e}", argv[0])));
        match started {
            Ok(p) => {
                {
                    let s = self.screen.lock().unwrap();
                    if !s.killed {
                        let mut info = self.info.lock().unwrap();
                        info.child = Some(p.pid);
                        let _ = info.write(&self.file);
                    }
                }
                p.wait()
            }
            Err(e) => {
                self.screen.lock().unwrap().show(format!("\r\n[muster] {e}\r\n").as_bytes());
                127
            }
        }
    }

    /// Moves the console's output to the emulator and the viewers.
    fn pump(&self, mut output: File) {
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = match output.read(&mut buf) {
                Ok(0) | Err(_) => return,
                Ok(n) => n,
            };
            let mut s = self.screen.lock().unwrap();
            let (data, queries) = s.filter.feed(&buf[..n]);
            s.show(&data);
            let mut answers = Vec::new();
            for q in queries {
                match q {
                    Query::DeviceAttributes => answers.extend_from_slice(b"\x1b[?62;22c"),
                    Query::CursorPosition => {
                        let (r, c) = s.parser.screen().cursor_position();
                        answers.extend(format!("\x1b[{};{}R", r + 1, c + 1).bytes());
                    }
                }
            }
            if !data.is_empty() {
                s.last_output = now_ms();
                s.quiet_since = Instant::now();
                if std::mem::take(&mut s.activity) {
                    s.emit(json!({ "event": "activity" }));
                }
            }
            drop(s);
            if !answers.is_empty() {
                let _ = self.write_input(&answers);
            }
        }
    }

    fn write_input(&self, data: &[u8]) -> io::Result<()> {
        self.input.lock().unwrap().write_all(data)
    }

    /// Reports the silence that was asked for. Sleeps without a timer otherwise.
    fn watch_silence(&self) {
        let mut s = self.screen.lock().unwrap();
        loop {
            let Some(want) = s.silence else {
                s = self.changed.wait(s).unwrap();
                continue;
            };
            let quiet = s.quiet_since.elapsed();
            if quiet >= want {
                s.silence = None;
                s.emit(json!({ "event": "silence" }));
            } else {
                s = self.changed.wait_timeout(s, want - quiet).unwrap().0;
            }
        }
    }

    fn resize(&self, s: &mut Screen, cols: u16, rows: u16) {
        let (cols, rows) = (cols.clamp(2, 1000), rows.clamp(2, 1000));
        if s.parser.screen().size() != (rows, cols) {
            s.parser.screen_mut().set_size(rows, cols);
            self.pty.resize(cols, rows);
        }
    }

    fn serve(&self, conn: TcpStream) -> io::Result<()> {
        conn.set_nodelay(true)?;
        conn.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut reader = BufReader::new(conn.try_clone()?);
        let mut line = String::new();
        (&mut reader).take(4096).read_line(&mut line)?;
        let req: Value = serde_json::from_str(&line)?;
        if !same(str_of(&req, "token"), &self.info.lock().unwrap().token) {
            return Ok(());
        }
        let num = |k: &str| req[k].as_u64().unwrap_or(0);
        let mut out = &conn;
        match str_of(&req, "op") {
            "attach" => {
                let (rx, id) = {
                    let mut s = self.screen.lock().unwrap();
                    self.resize(&mut s, num("cols") as u16, num("rows") as u16);
                    let (tx, rx) = sync_channel::<Arc<[u8]>>(VIEWER_QUEUE);
                    let _ = tx.try_send(s.snapshot().into());
                    let id = s.next_viewer;
                    s.next_viewer += 1;
                    s.viewers.push((id, tx));
                    (rx, id)
                };
                let w = conn.try_clone()?;
                thread("viewer", move || forward(rx, w))?;
                conn.set_read_timeout(None)?;
                let r = self.frames(&mut reader);
                self.screen.lock().unwrap().viewers.retain(|(v, _)| *v != id);
                let _ = conn.shutdown(Shutdown::Both);
                r
            }
            "watch" => {
                let (tx, rx) = sync_channel(256);
                self.screen.lock().unwrap().watchers.push(tx);
                out.write_all(b"ok\n")?;
                forward(rx, conn);
                Ok(())
            }
            "input" => {
                let mut data = vec![0u8; num("len").min(16 * 1024 * 1024) as usize];
                reader.read_exact(&mut data)?;
                self.write_input(&data)?;
                out.write_all(b"ok\n")
            }
            "capture" => {
                let text = self.screen.lock().unwrap().capture(num("lines") as usize, req["escapes"] == true);
                out.write_all(&text)
            }
            "status" => {
                let s = self.screen.lock().unwrap();
                let (rows, cols) = s.parser.screen().size();
                let v = json!({ "cols": cols, "rows": rows, "activity": s.last_output, "setup": s.setup });
                drop(s);
                out.write_all(format!("{v}\n").as_bytes())
            }
            "monitor" => {
                let mut s = self.screen.lock().unwrap();
                let secs = num("silence");
                s.silence = (secs > 0).then(|| Duration::from_secs(secs));
                s.quiet_since = Instant::now();
                s.activity = req["activity"] == true;
                self.changed.notify_all();
                drop(s);
                out.write_all(b"ok\n")
            }
            "clipboard" => {
                self.screen.lock().unwrap().filter.allow_clipboard = req["on"] == true;
                out.write_all(b"ok\n")
            }
            "kill" => {
                let child = {
                    let mut s = self.screen.lock().unwrap();
                    s.killed = true;
                    let _ = std::fs::remove_file(&self.file);
                    self.info.lock().unwrap().child
                };
                // The programs are told the console closes and get a moment to save. On
                // some Windows versions closing waits for them, hence the thread.
                std::thread::scope(|scope| {
                    scope.spawn(|| self.pty.close());
                    let end = Instant::now() + CLOSE_GRACE;
                    while child.is_some_and(|c| crate::win::created(c).is_some()) && Instant::now() < end {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    self.pty.terminate();
                });
                let _ = out.write_all(b"ok\n");
                let _ = conn.shutdown(Shutdown::Write);
                std::process::exit(0);
            }
            _ => Ok(()),
        }
    }

    /// A viewer's frames: a type byte, a length (u32, big endian) and that many bytes.
    fn frames(&self, r: &mut impl Read) -> io::Result<()> {
        loop {
            let mut head = [0u8; 5];
            r.read_exact(&mut head)?;
            let len = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
            if len > 16 * 1024 * 1024 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let mut data = vec![0u8; len];
            r.read_exact(&mut data)?;
            match (head[0], data.as_slice()) {
                (FRAME_INPUT, d) => self.write_input(d)?,
                (FRAME_RESIZE, &[a, b, c, d]) => {
                    let mut s = self.screen.lock().unwrap();
                    self.resize(&mut s, u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d]));
                }
                _ => {}
            }
        }
    }
}

fn forward(rx: Receiver<Arc<[u8]>>, mut to: TcpStream) {
    while let Ok(chunk) = rx.recv() {
        if to.write_all(&chunk).is_err() {
            break;
        }
    }
    let _ = to.shutdown(Shutdown::Both);
}

/// Equality in constant time.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(rows: u16, cols: u16) -> Screen {
        Screen {
            parser: vt100::Parser::new(rows, cols, HISTORY),
            filter: Filter::default(),
            viewers: vec![],
            watchers: vec![],
            next_viewer: 1,
            last_output: 0,
            silence: None,
            quiet_since: Instant::now(),
            activity: false,
            setup: None,
            killed: false,
        }
    }

    fn numbered(n: usize) -> String {
        (1..=n).map(|i| format!("line {i}\r\n")).collect()
    }

    #[test]
    fn capture_has_history_then_screen() {
        for n in [2, 5, 6, 11, 40] {
            let mut s = screen(6, 20);
            s.show(numbered(n).as_bytes());
            let all = String::from_utf8(s.capture(HISTORY, false)).unwrap();
            let want: String = (1..=n).map(|i| format!("line {i}\n")).collect();
            assert_eq!(all.trim_end(), want.trim_end(), "{n} lines");
        }
        let mut s = screen(6, 20);
        s.show(numbered(40).as_bytes());
        assert_eq!(String::from_utf8(s.capture(1, false)).unwrap().lines().next(), Some("line 35"));
        assert_eq!(String::from_utf8(s.capture(0, false)).unwrap().lines().next(), Some("line 36"));
    }

    #[test]
    fn wrapped_lines_are_joined() {
        let mut s = screen(4, 10);
        s.show(b"abcdefghijklmnop\r\nx");
        assert_eq!(String::from_utf8(s.capture(0, false)).unwrap().trim_end(), "abcdefghijklmnop\nx");
    }

    #[test]
    fn a_snapshot_reproduces_history_screen_and_modes() {
        for n in [0, 3, 6, 7, 30] {
            let mut a = screen(6, 20);
            a.show(numbered(n).as_bytes());
            a.show(b"\x1b[31mred\x1b[1mbold\x1b[?2004h\x1b[?1000h\x1b[?1006h");
            let mut b = screen(6, 20);
            b.show(b"old rubbish\r\nin the terminal\x1b[?1049h");
            b.show(&a.snapshot());
            assert_eq!(a.capture(HISTORY, true), b.capture(HISTORY, true), "{n} lines");
            assert_eq!(a.parser.screen().state_formatted(), b.parser.screen().state_formatted());
        }
    }

    #[test]
    fn a_snapshot_keeps_the_alternate_screen() {
        let mut a = screen(6, 20);
        a.show(b"below\x1b[?1049h\x1b[2;3Hfull");
        let mut b = screen(6, 20);
        b.show(&a.snapshot());
        assert!(b.parser.screen().alternate_screen());
        assert_eq!(a.parser.screen().contents(), b.parser.screen().contents());
    }
}
