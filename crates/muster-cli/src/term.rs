//! `muster attach`: raw-mode passthrough between this terminal and a session.

use std::io::Write;

use muster_proto::*;

use crate::client::{Client, Incoming};

use sys::{term_size, Input, RawMode, Resizes};

const DETACH_KEY: u8 = 0x1d; // Ctrl-]

#[cfg(unix)]
mod sys {
    use tokio::io::AsyncReadExt;
    use tokio::signal::unix::{signal, Signal, SignalKind};

    pub struct RawMode {
        saved: Option<libc::termios>,
    }

    impl RawMode {
        pub fn enable() -> RawMode {
            unsafe {
                if libc::isatty(0) == 0 {
                    return RawMode { saved: None };
                }
                let mut t: libc::termios = std::mem::zeroed();
                if libc::tcgetattr(0, &mut t) != 0 {
                    return RawMode { saved: None };
                }
                let saved = t;
                libc::cfmakeraw(&mut t);
                libc::tcsetattr(0, libc::TCSANOW, &t);
                RawMode { saved: Some(saved) }
            }
        }
    }

    impl Drop for RawMode {
        fn drop(&mut self) {
            if let Some(t) = self.saved {
                unsafe {
                    libc::tcsetattr(0, libc::TCSANOW, &t);
                }
            }
        }
    }

    pub fn term_size() -> (u16, u16) {
        unsafe {
            let mut ws: libc::winsize = std::mem::zeroed();
            if libc::ioctl(1, libc::TIOCGWINSZ, &mut ws) == 0 && ws.ws_col > 0 && ws.ws_row > 0 {
                (ws.ws_col, ws.ws_row)
            } else {
                (80, 24)
            }
        }
    }

    pub struct Input(tokio::io::Stdin);

    impl Input {
        pub fn new() -> Input {
            Input(tokio::io::stdin())
        }

        /// 0 at the end of the input.
        pub async fn read(&mut self, buf: &mut [u8]) -> usize {
            self.0.read(buf).await.unwrap_or(0)
        }
    }

    pub struct Resizes(Signal);

    impl Resizes {
        pub fn new() -> Result<Resizes, String> {
            signal(SignalKind::window_change()).map(Resizes).map_err(|e| e.to_string())
        }

        pub async fn next(&mut self) {
            self.0.recv().await;
        }
    }
}

#[cfg(windows)]
mod sys {
    use std::io::Read;
    use std::time::Duration;

    use tokio::sync::mpsc;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::Console::*;

    fn std_handle(which: STD_HANDLE) -> HANDLE {
        unsafe { GetStdHandle(which) }
    }

    fn mode(h: HANDLE) -> Option<CONSOLE_MODE> {
        let mut m = 0;
        (unsafe { GetConsoleMode(h, &mut m) } != 0).then_some(m)
    }

    /// The console's modes before `attach` changed them.
    pub struct RawMode {
        input: Option<CONSOLE_MODE>,
        output: Option<CONSOLE_MODE>,
    }

    impl RawMode {
        pub fn enable() -> RawMode {
            let (i, o) = (std_handle(STD_INPUT_HANDLE), std_handle(STD_OUTPUT_HANDLE));
            let saved = RawMode { input: mode(i), output: mode(o) };
            unsafe {
                if let Some(m) = saved.input {
                    let off = ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT;
                    SetConsoleMode(i, (m & !off) | ENABLE_VIRTUAL_TERMINAL_INPUT);
                }
                if let Some(m) = saved.output {
                    let on = ENABLE_VIRTUAL_TERMINAL_PROCESSING | DISABLE_NEWLINE_AUTO_RETURN;
                    SetConsoleMode(o, m | on);
                }
            }
            saved
        }
    }

    impl Drop for RawMode {
        fn drop(&mut self) {
            unsafe {
                if let Some(m) = self.input {
                    SetConsoleMode(std_handle(STD_INPUT_HANDLE), m);
                }
                if let Some(m) = self.output {
                    SetConsoleMode(std_handle(STD_OUTPUT_HANDLE), m);
                }
            }
        }
    }

    pub fn term_size() -> (u16, u16) {
        let mut b: CONSOLE_SCREEN_BUFFER_INFO = unsafe { std::mem::zeroed() };
        if unsafe { GetConsoleScreenBufferInfo(std_handle(STD_OUTPUT_HANDLE), &mut b) } == 0 {
            return (80, 24);
        }
        let w = b.srWindow;
        ((w.Right - w.Left + 1).max(1) as u16, (w.Bottom - w.Top + 1).max(1) as u16)
    }

    /// Keyboard input, read on a thread of its own: a console read cannot be cancelled.
    pub struct Input(mpsc::UnboundedReceiver<Vec<u8>>);

    impl Input {
        pub fn new() -> Input {
            let (tx, rx) = mpsc::unbounded_channel();
            std::thread::spawn(move || {
                let h = std_handle(STD_INPUT_HANDLE) as usize;
                let console = mode(h as HANDLE).is_some();
                // The first half of a character outside the BMP.
                let mut half: Option<u16> = None;
                loop {
                    let data = if console {
                        // Not std's reader: it takes Ctrl+Z for the end of the input.
                        let mut w = [0u16; 1024];
                        let mut n = 0u32;
                        let ok = unsafe {
                            ReadConsoleW(h as HANDLE, w.as_mut_ptr().cast(), w.len() as u32, &mut n, std::ptr::null())
                        };
                        if ok == 0 {
                            return;
                        }
                        let mut units: Vec<u16> =
                            half.take().into_iter().chain(w[..n as usize].iter().copied()).collect();
                        half = units.pop_if(|u| (0xd800..0xdc00).contains(u));
                        String::from_utf16_lossy(&units).into_bytes()
                    } else {
                        let mut b = vec![0u8; 4096];
                        let n = std::io::stdin().read(&mut b).unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        b.truncate(n);
                        b
                    };
                    if !data.is_empty() && tx.send(data).is_err() {
                        return;
                    }
                }
            });
            Input(rx)
        }

        /// 0 at the end of the input. `buf` holds any chunk the thread sends.
        pub async fn read(&mut self, buf: &mut [u8]) -> usize {
            let Some(d) = self.0.recv().await else { return 0 };
            buf[..d.len()].copy_from_slice(&d);
            d.len()
        }
    }

    /// There is no signal for a new window size; it is looked at now and then.
    pub struct Resizes((u16, u16));

    impl Resizes {
        pub fn new() -> Result<Resizes, String> {
            Ok(Resizes(term_size()))
        }

        pub async fn next(&mut self) {
            loop {
                tokio::time::sleep(Duration::from_millis(250)).await;
                let now = term_size();
                if now != self.0 {
                    self.0 = now;
                    return;
                }
            }
        }
    }
}

/// Takes the longest valid UTF-8 prefix out of `buf`, leaving an incomplete
/// trailing sequence for the next read. Invalid bytes are replaced.
fn take_utf8(buf: &mut Vec<u8>) -> String {
    match std::str::from_utf8(buf) {
        Ok(s) => {
            let s = s.to_string();
            buf.clear();
            s
        }
        Err(e) if e.error_len().is_none() => {
            let n = e.valid_up_to();
            let s = String::from_utf8_lossy(&buf[..n]).into_owned();
            buf.drain(..n);
            s
        }
        Err(_) => {
            let s = String::from_utf8_lossy(buf).into_owned();
            buf.clear();
            s
        }
    }
}

pub async fn attach(mut c: Client, card_id: &str, watch: bool) -> Result<i32, String> {
    let (cols, rows) = term_size();
    let _: SizeResult =
        c.call(Method::SessionAttach(SessionAttachParams { card_id: card_id.to_string(), cols, rows, watch })).await?;
    let raw = RawMode::enable();
    let mut stdout = std::io::stdout();
    let mut stdin = Input::new();
    let mut resizes = Resizes::new()?;
    let mut buf = vec![0u8; 4096];
    let mut message = String::new();
    let mut code = 0;
    let mut carry: Vec<u8> = Vec::new();

    loop {
        tokio::select! {
            n = stdin.read(&mut buf) => {
                if n == 0 {
                    break;
                }
                let data = &buf[..n];
                if let Some(i) = data.iter().position(|&b| b == DETACH_KEY) {
                    if !watch && i > 0 {
                        let s = String::from_utf8_lossy(&data[..i]).into_owned();
                        c.send(Method::TermWrite(TermWriteParams { card_id: card_id.to_string(), data: s, raw: false })).await?;
                    }
                    message = "[detached]".into();
                    let _ = c.send(Method::SessionDetach(CardIdParams { card_id: card_id.to_string() })).await;
                    break;
                }
                if !watch {
                    carry.extend_from_slice(data);
                    let s = take_utf8(&mut carry);
                    c.send(Method::TermWrite(TermWriteParams { card_id: card_id.to_string(), data: s, raw: false })).await?;
                }
            }
            _ = resizes.next() => {
                let (cols, rows) = term_size();
                c.send(Method::TermResize(TermResizeParams { card_id: card_id.to_string(), cols, rows })).await?;
            }
            inc = c.next() => match inc {
                Incoming::Output(sid, data) if sid == card_id => {
                    let _ = stdout.write_all(&data);
                    let _ = stdout.flush();
                }
                Incoming::Event(e) if e.m == "session.exit" && e.p["cardId"] == card_id => {
                    message = match e.p["exitCode"].as_i64() {
                        Some(code) => format!("[session exited with code {code}]"),
                        None => "[session ended]".into(),
                    };
                    break;
                }
                Incoming::Response(r) if !r.ok => {
                    if let Some(e) = r.e {
                        message = format!("[error: {}]", e.msg);
                        code = 1;
                        if e.code != ErrorCode::Invalid {
                            break;
                        }
                    }
                }
                Incoming::Closed => {
                    message = "[daemon connection closed]".into();
                    code = 1;
                    break;
                }
                _ => {}
            }
        }
    }
    drop(raw);
    // Leave the alternate screen and reset attributes the session may have set.
    let _ = stdout.write_all(b"\x1b[?1049l\x1b[0m\x1b[?25h\x1b[?1000l\x1b[?1002l\x1b[?1006l\x1b[?2004l\r\n");
    if !message.is_empty() {
        let _ = writeln!(stdout, "{message}");
    }
    let _ = stdout.flush();
    Ok(code)
}
