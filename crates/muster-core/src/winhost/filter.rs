//! What is taken out of a session's output before it reaches the emulator and the
//! viewers. Sequences are recognised across chunk borders.
//!
//! * Questions to the terminal that need exactly one answer (`CSI c`, `CSI 6n`). The
//!   host answers them itself: with no viewer nobody would, with two there would be two.
//! * Win32 input mode (`CSI ?9001h`): the viewers are plain xterm terminals.
//! * Setting the clipboard (OSC 52), unless the user allowed it in Settings.

/// A clipboard text longer than this (base64) is dropped rather than held in memory.
const MAX_OSC52: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Query {
    DeviceAttributes,
    CursorPosition,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum State {
    #[default]
    Ground,
    /// After ESC. This and the next two keep what came so far in `held`.
    Escape,
    Csi,
    /// In the number of an OSC command.
    OscNumber,
    /// In the text of a permitted OSC 52, also in `held`.
    Clipboard,
    /// In a string that is left out.
    Dropping,
    /// In a string that passes through.
    Passing,
}

/// Follows the state machine of the viewers' terminal (xterm.js), so that a program cannot
/// disguise a clipboard command: ESC starts a new sequence wherever it comes, CAN and SUB
/// end one, and control characters inside a sequence are not part of it. What a terminal
/// might read either way is left out.
#[derive(Default)]
pub struct Filter {
    state: State,
    held: Vec<u8>,
    /// The last byte was 0xC2, which starts the two-byte form of a C1 control.
    c2: bool,
    /// A string was left out up to its ESC; a `\\` after that belongs to it.
    dropped: bool,
    pub allow_clipboard: bool,
    /// The program asked to be told about focus (`CSI ?1004h`), which the emulator does
    /// not keep.
    pub focus_events: bool,
}

impl Filter {
    /// The bytes of `data` to pass on, and the questions in it.
    pub fn feed(&mut self, data: &[u8]) -> (Vec<u8>, Vec<Query>) {
        let mut out = Vec::with_capacity(data.len() + self.held.len());
        let mut queries = Vec::new();
        for &b in data {
            if std::mem::take(&mut self.c2) {
                if (0x80..=0x9f).contains(&b) {
                    // A C1 control means the same as ESC and a letter.
                    self.byte(0x1b, &mut out, &mut queries);
                    self.byte(b - 0x40, &mut out, &mut queries);
                    continue;
                }
                self.byte(0xc2, &mut out, &mut queries);
            }
            if b == 0xc2 {
                self.c2 = true;
            } else {
                self.byte(b, &mut out, &mut queries);
            }
        }
        (out, queries)
    }

    fn byte(&mut self, b: u8, out: &mut Vec<u8>, queries: &mut Vec<Query>) {
        match b {
            0x1b => {
                let clipboard = self.state == State::OscNumber && self.is_clipboard();
                self.dropped = clipboard || self.state == State::Dropping;
                // ESC ends a string; any other sequence it breaks off.
                if matches!(self.state, State::OscNumber | State::Clipboard) && !clipboard {
                    out.append(&mut self.held);
                }
                self.held.clear();
                self.held.push(b);
                self.state = State::Escape;
                return;
            }
            0x18 | 0x1a => {
                if matches!(self.state, State::Ground | State::Passing) {
                    out.push(b);
                }
                return self.drop_held(State::Ground);
            }
            _ => {}
        }
        let control = b < 0x20 || b == 0x7f;
        match self.state {
            State::Ground => out.push(b),
            State::Passing => {
                out.push(b);
                if b == 0x07 {
                    self.state = State::Ground;
                }
            }
            State::Dropping => {
                if b == 0x07 {
                    self.state = State::Ground;
                }
            }
            // The terminal acts on a control character at once and carries on.
            State::Escape | State::Csi if control => out.push(b),
            // It may skip this byte as broken text, or end the sequence.
            State::Escape | State::Csi if b >= 0x80 => {
                self.drop_held(State::Ground);
                out.push(b);
            }
            State::Escape => {
                self.held.push(b);
                match b {
                    b'\\' if self.dropped => self.drop_held(State::Ground),
                    b'[' => self.state = State::Csi,
                    b']' => self.state = State::OscNumber,
                    // Other strings (DCS, SOS, PM, APC) run to their terminator.
                    b'P' | b'X' | b'^' | b'_' => self.release(State::Passing, out),
                    _ => self.release(State::Ground, out),
                }
            }
            State::Csi => {
                self.held.push(b);
                if (0x40..=0x7e).contains(&b) {
                    self.csi(out, queries);
                } else if self.held.len() > 256 {
                    self.release(State::Ground, out);
                }
            }
            State::OscNumber => match b {
                0x07 if self.is_clipboard() => self.drop_held(State::Ground),
                0x07 => {
                    self.held.push(b);
                    self.release(State::Ground, out);
                }
                _ if b < 0x20 => {}
                b'0'..=b'9' if self.held.len() < 32 => self.held.push(b),
                b';' if self.is_clipboard() => {
                    self.held.push(b);
                    if self.allow_clipboard {
                        self.state = State::Clipboard;
                    } else {
                        self.drop_held(State::Dropping);
                    }
                }
                b'0'..=b'9' | 0x7f.. => self.drop_held(State::Dropping),
                _ => {
                    self.held.push(b);
                    self.release(State::Passing, out);
                }
            },
            State::Clipboard => {
                self.held.push(b);
                if b == 0x07 {
                    self.release(State::Ground, out);
                } else if self.held.len() > MAX_OSC52 {
                    self.drop_held(State::Dropping);
                }
            }
        }
    }

    fn csi(&mut self, out: &mut Vec<u8>, queries: &mut Vec<Query>) {
        match self.held.as_slice() {
            b"\x1b[c" | b"\x1b[0c" => queries.push(Query::DeviceAttributes),
            b"\x1b[6n" => queries.push(Query::CursorPosition),
            b"\x1b[?9001h" | b"\x1b[?9001l" => {}
            seq => {
                match seq {
                    b"\x1b[?1004h" => self.focus_events = true,
                    b"\x1b[?1004l" => self.focus_events = false,
                    _ => {}
                }
                out.extend_from_slice(seq);
            }
        }
        self.drop_held(State::Ground);
    }

    /// Whether the held OSC number is 52, however it is written.
    fn is_clipboard(&self) -> bool {
        let digits = &self.held[2..];
        let zeros = digits.iter().take_while(|&&d| d == b'0').count();
        &digits[zeros..] == b"52"
    }

    fn release(&mut self, next: State, out: &mut Vec<u8>) {
        out.append(&mut self.held);
        self.state = next;
    }

    fn drop_held(&mut self, next: State) {
        self.held.clear();
        self.state = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(f: &mut Filter, s: &[u8]) -> (String, Vec<Query>) {
        let (o, q) = f.feed(s);
        (String::from_utf8(o).unwrap(), q)
    }

    #[test]
    fn questions_are_taken_out_also_across_chunks() {
        let mut f = Filter::default();
        assert_eq!(
            run(&mut f, b"a\x1b[cb\x1b[6nc"),
            ("abc".into(), vec![Query::DeviceAttributes, Query::CursorPosition])
        );
        assert_eq!(run(&mut f, b"x\x1b["), ("x".into(), vec![]));
        assert_eq!(run(&mut f, b"0cy"), ("y".into(), vec![Query::DeviceAttributes]));
        assert_eq!(run(&mut f, b"\x1b[31mred\x1b[m\x1b7"), ("\x1b[31mred\x1b[m\x1b7".into(), vec![]));
    }

    #[test]
    fn modes() {
        let mut f = Filter::default();
        assert_eq!(run(&mut f, b"\x1b[?9001h\x1b[?1004h").0, "\x1b[?1004h");
        assert!(f.focus_events);
    }

    #[test]
    fn the_clipboard_needs_permission() {
        let set = b"a\x1b]52;c;aGk=\x07b\x1b]52;c;aGk=\x1b\\c";
        let mut f = Filter::default();
        assert_eq!(run(&mut f, set).0, "abc");
        f.allow_clipboard = true;
        assert_eq!(run(&mut f, set).0.as_bytes(), set);
        // Titles and links are not touched.
        f.allow_clipboard = false;
        let other = b"\x1b]0;title\x07x\x1b]8;;http://a\x1b\\l\x1b]8;;\x1b\\\x1b]5;x\x07z";
        assert_eq!(run(&mut f, other).0.as_bytes(), other);
        assert_eq!(run(&mut f, b"\x1b]5").0 + &run(&mut f, b"2;c;x\x07!").0, "!");
    }

    #[test]
    fn a_disguised_clipboard_command_needs_permission_too() {
        for start in [
            &b"\x1bP\x1b]52;"[..],
            b"\x1b_x\x1b]52;",
            b"\x1b\x1b]52;",
            b"\x1b[\x1b]52;",
            b"\x1b[1\x18\x1b]52;",
            b"\x1b]0;t\x1b]52;",
            b"\x1b]0;t\x18\x1b]52;",
            b"\x1b]052;",
            b"\x1b]0000000000000000000000000000000000000052;",
            b"\x1b\0]52;",
            b"\x1b\x7f]52;",
            b"\x1b]5\x002;",
            b"\x1b\xff]52;",
            b"\x1b]5\xff2;",
            b"\xc2\x9d52;",
            b"\xc2\xc2\x9d52;",
            b"\x1b]\x1b]52;",
        ] {
            let seq = [start, b"c;aGk=\x07"].concat();
            for split in 0..seq.len() {
                let mut f = Filter::default();
                let mut out = f.feed(&seq[..split]).0;
                out.extend(f.feed(&seq[split..]).0);
                // Without its introducer the rest is plain text.
                let text = String::from_utf8_lossy(&out).into_owned();
                assert!(
                    !text.contains("]52") && !text.contains("]052") && !out.contains(&0x9d) || !text.contains('\x1b'),
                    "{seq:?} -> {text:?}"
                );
            }
        }
    }
}
