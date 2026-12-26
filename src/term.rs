//! Keys as the terminal sends them, one at a time, named as Node's `readline`
//! names them.

use std::collections::VecDeque;
use std::time::Duration;

/// A key press. `text` is what was typed, when it was typed plainly.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Key { pub text: Option<String>, pub name: String, pub seq: String, pub ctrl: bool, pub meta: bool, pub shift: bool }
pub enum Event { Key(Key), /** The terminal changed size. */ Resized, /** Nothing more will come. */ End }

/// The keyboard in raw mode, put back when dropped.
pub struct Keys { raw: Option<sys::Mode>, waiting: VecDeque<Key>, size: Option<(usize, usize)>, /** How long an escape may be the start of something longer. */ escape: Duration }
impl Keys {
    pub fn new(escape: Duration) -> Self { Keys { raw: sys::raw(), waiting: VecDeque::new(), size: crate::ui::size(), escape } }
    pub fn next(&mut self) -> Event { loop { if let Some(e) = self.within(Duration::from_millis(150)) { return e } } }
    /// What comes in that time, if anything does.
    pub fn within(&mut self, time: Duration) -> Option<Event> {
        loop {
            if let Some(k) = self.waiting.pop_front() { return Some(Event::Key(k)) }
            if !sys::ready(time) {
                let now = crate::ui::size();
                if now != self.size { self.size = now; return Some(Event::Resized) }
                return None;
            }
            let Some(mut bytes) = sys::read() else { return Some(Event::End) };
            // The rest of a sequence, or of a letter, that is still on its way.
            while unfinished(&bytes) && sys::ready(self.escape) { match sys::read() { Some(more) => bytes.extend(more), None => break } }
            self.waiting = parse(&String::from_utf8_lossy(&bytes)).into();
        }
    }
}
impl Keys {
    /// Whether there is nobody to ask: input that isn't a terminal, and has already run out.
    pub fn ended(&mut self) -> bool {
        // A pipe whose owner is only about to close it is as good as closed: the tool is never there this soon.
        if self.raw.is_some() || !self.waiting.is_empty() || !sys::ready(Duration::from_millis(150)) { return false }
        match sys::read() { None => true, Some(b) => { self.waiting = parse(&String::from_utf8_lossy(&b)).into(); false } }
    }
}
impl Drop for Keys { fn drop(&mut self) { if let Some(m) = &self.raw { sys::restore(m) } } }

fn unfinished(b: &[u8]) -> bool {
    if let Err(e) = std::str::from_utf8(b) && e.error_len().is_none() { return true }
    let Some(at) = b.iter().rposition(|c| *c == 0x1b) else { return false };
    match &b[at + 1..] { [] => true, [b'O'] => true, [b'[', rest @ ..] => !rest.iter().any(|c| (0x40..0x7f).contains(c) && *c != b'['), _ => false }
}

/// Node's `emitKeys`.
pub fn parse(s: &str) -> Vec<Key> {
    let c: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let start = i;
        let mut k = Key::default();
        let mut escaped = false;
        while i < c.len() && c[i] == '\x1b' && i - start < 2 { escaped = true; i += 1 }
        let Some(&ch) = c.get(i) else {
            out.push(Key { name: "escape".into(), seq: c[start..i].iter().collect(), meta: true, ..k });
            continue;
        };
        i += 1;
        if escaped && matches!(ch, 'O' | '[') {
            let mut code = String::from(ch);
            let mut modifier = 0u32;
            if ch == 'O' {
                if c.get(i).is_some_and(char::is_ascii_digit) { modifier = c[i].to_digit(10).unwrap_or(1).saturating_sub(1); i += 1 }
                if let Some(x) = c.get(i) { code.push(*x); i += 1 }
            } else {
                if c.get(i) == Some(&'[') { code.push('['); i += 1 }
                let from = i;
                while c.get(i).is_some_and(|x| x.is_ascii_digit() || *x == ';') { i += 1 }
                let digits: String = c[from..i].iter().collect();
                let last = c.get(i).copied();
                i += usize::from(last.is_some());
                let (first, m) = digits.split_once(';').unwrap_or((&digits, ""));
                modifier = m.parse::<u32>().unwrap_or(1).saturating_sub(1);
                if matches!(last, Some('~' | '^' | '$')) || first.len() > 1 { code.push_str(first) }
                code.extend(last);
            }
            k.ctrl = modifier & 4 != 0;
            k.meta = modifier & 10 != 0;
            k.shift = modifier & 1 != 0;
            k.name = match code.as_str() {
                "OA" | "[A" => "up", "OB" | "[B" => "down", "OC" | "[C" => "right", "OD" | "[D" => "left",
                "OH" | "[H" | "[1~" | "[7~" => "home", "OF" | "[F" | "[4~" | "[8~" => "end",
                "[2~" => "insert", "[3~" => "delete", "[5~" | "[[5~" => "pageup", "[6~" | "[[6~" => "pagedown",
                "[a" => { k.shift = true; "up" } "[b" => { k.shift = true; "down" } "[c" => { k.shift = true; "right" } "[d" => { k.shift = true; "left" }
                "Oa" => { k.ctrl = true; "up" } "Ob" => { k.ctrl = true; "down" } "Oc" => { k.ctrl = true; "right" } "Od" => { k.ctrl = true; "left" }
                "[Z" => { k.shift = true; "tab" }
                _ => "undefined",
            }.into();
        } else {
            match ch {
                '\r' => k.name = "return".into(),
                '\n' => k.name = "enter".into(),
                '\t' => k.name = "tab".into(),
                '\x08' | '\x7f' => k.name = "backspace".into(),
                ' ' => k.name = "space".into(),
                c if !escaped && c <= '\x1a' => { k.name = char::from(c as u8 + b'a' - 1).to_string(); k.ctrl = true }
                c if c.is_ascii_alphanumeric() => { k.name = c.to_ascii_lowercase().to_string(); k.shift = c.is_ascii_uppercase() }
                _ => {}
            }
            k.meta = escaped;
        }
        k.seq = c[start..i].iter().collect();
        if !escaped { k.text = Some(k.seq.clone()) }
        out.push(k);
    }
    out
}

#[cfg(unix)]
mod sys {
    use std::time::Duration;
    pub type Mode = libc::termios;
    pub fn raw() -> Option<Mode> {
        // SAFETY: `termios` is plain data that tcgetattr fills in; it is only used when that worked.
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(0, &mut t) != 0 { return None }
            let was = t;
            t.c_iflag &= !(libc::BRKINT | libc::ICRNL | libc::INPCK | libc::ISTRIP | libc::IXON);
            t.c_oflag |= libc::ONLCR;
            t.c_cflag |= libc::CS8;
            t.c_lflag &= !(libc::ECHO | libc::ICANON | libc::IEXTEN | libc::ISIG);
            t.c_cc[libc::VMIN] = 1;
            t.c_cc[libc::VTIME] = 0;
            libc::tcsetattr(0, libc::TCSADRAIN, &t);
            Some(was)
        }
    }
    // SAFETY: the mode is one tcgetattr gave.
    pub fn restore(m: &Mode) { unsafe { libc::tcsetattr(0, libc::TCSADRAIN, m); } }
    pub fn ready(d: Duration) -> bool {
        let mut p = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
        // SAFETY: one pollfd, and a count of one.
        unsafe { libc::poll(&mut p, 1, d.as_millis() as i32) > 0 }
    }
    pub fn read() -> Option<Vec<u8>> {
        let mut b = vec![0u8; 4096];
        // SAFETY: the buffer is as long as the call is told.
        let n = unsafe { libc::read(0, b.as_mut_ptr().cast(), b.len()) };
        if n <= 0 { return None }
        b.truncate(n as usize);
        Some(b)
    }
}
#[cfg(windows)]
pub use sys::{follow_escapes, size};
#[cfg(windows)]
mod sys {
    use std::io::Read;
    use std::os::windows::io::{AsRawHandle, RawHandle};
    use std::time::Duration;
    pub type Mode = u32;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetConsoleMode(h: RawHandle, mode: *mut u32) -> i32;
        fn SetConsoleMode(h: RawHandle, mode: u32) -> i32;
        fn WaitForSingleObject(h: RawHandle, ms: u32) -> u32;
        fn GetConsoleScreenBufferInfo(h: RawHandle, info: *mut Screen) -> i32;
    }
    /// `CONSOLE_SCREEN_BUFFER_INFO`.
    #[repr(C)]
    #[derive(Default)]
    struct Screen { size: [i16; 2], cursor: [i16; 2], colours: u16, /** Left, top, right, bottom. */ window: [i16; 4], most: [i16; 2] }
    /// The columns and rows of the window stdout is in.
    pub fn size() -> Option<(usize, usize)> {
        let mut s = Screen::default();
        // SAFETY: the handle is this process's own, and the call only fills in `s`.
        if unsafe { GetConsoleScreenBufferInfo(std::io::stdout().as_raw_handle(), &mut s) } == 0 { return None }
        Some((usize::try_from(s.size[0]).ok().filter(|c| *c > 0)?, usize::try_from(s.window[3] - s.window[1] + 1).ok()?))
    }
    /// Has the window follow colours and cursor moves, which older ones print as text until they are told.
    pub fn follow_escapes() {
        for h in [std::io::stdout().as_raw_handle(), std::io::stderr().as_raw_handle()] {
            let mut was = 0;
            // SAFETY: as above.
            unsafe { if GetConsoleMode(h, &mut was) != 0 { SetConsoleMode(h, was | 4); } }
        }
    }
    fn stdin() -> RawHandle { std::io::stdin().as_raw_handle() }
    pub fn raw() -> Option<Mode> {
        let mut was = 0;
        // SAFETY: the handle is this process's own, and `was` outlives the call. 0x200: keys come as escape sequences.
        unsafe { if GetConsoleMode(stdin(), &mut was) == 0 { return None } SetConsoleMode(stdin(), 0x200); }
        Some(was)
    }
    // SAFETY: as above.
    pub fn restore(m: &Mode) { unsafe { SetConsoleMode(stdin(), *m); } }
    pub fn ready(d: Duration) -> bool { /* SAFETY: as above. */ unsafe { WaitForSingleObject(stdin(), d.as_millis() as u32) == 0 } }
    pub fn read() -> Option<Vec<u8>> { let mut b = vec![0u8; 4096]; let n = std::io::stdin().read(&mut b).ok()?; if n == 0 { return None } b.truncate(n); Some(b) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_named_as_node_names_them() {
        let names = |s: &str| parse(s).into_iter().map(|k| format!("{}{}{}{}", if k.ctrl { "C-" } else { "" }, if k.meta { "M-" } else { "" }, if k.shift { "S-" } else { "" }, k.name)).collect::<Vec<_>>();
        assert_eq!(names("a \rB\x03\x7f\x1b[A\x1b[1;5C\x1bOD\x1b"), ["a", "space", "return", "S-b", "C-c", "backspace", "up", "C-right", "left", "M-escape"]);
        assert_eq!(names("é\x1bx\x1b[3~"), ["", "M-x", "delete"]);
        assert!(unfinished(b"\x1b[1;5") && unfinished(&[0xc3]) && !unfinished(b"\x1b[A") && !unfinished(b"ab"));
    }
}
