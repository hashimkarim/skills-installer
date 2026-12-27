//! What a command prints, laid out as the tool lays it out (picocolors, and
//! the parts of @clack/prompts it uses). Where it goes is kept here too: to
//! this terminal, to stderr under `--json`, or into a caller's hands.

use std::cell::{Cell, RefCell};
use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::fs::Error;
use crate::run::Env;

thread_local! {
    static QUIET: Cell<bool> = const { Cell::new(false) };
    /// `--json`: what would go to stdout goes to stderr.
    static ASIDE: Cell<bool> = const { Cell::new(false) };
    /// Kept rather than printed, for a caller of the library: whether it is for stderr, and the text.
    static KEPT: RefCell<Option<Vec<(bool, String)>>> = const { RefCell::new(None) };
    /// Who is told of warnings instead of stderr (`withWarnings`).
    static HEARS: RefCell<Option<Hears>> = const { RefCell::new(None) };
    /// Inside a command laid out with clack's signs, where warnings get one too (`isInClackFlow`).
    static FLOW: Cell<bool> = const { Cell::new(false) };
    static EXIT: Cell<i32> = const { Cell::new(0) };
}
/// Takes a warning.
pub type Hears = Arc<dyn Fn(&Error) + Send + Sync>;
static COLOR: AtomicBool = AtomicBool::new(false);
static STYLE: AtomicBool = AtomicBool::new(false);
static CI: AtomicBool = AtomicBool::new(false);
/// `ACCESSIBLE`: a spinner's words on lines of their own.
static PLAIN: AtomicBool = AtomicBool::new(false);
/// A terminal without the signs clack draws with.
static ASCII: AtomicBool = AtomicBool::new(false);
/// Held while a spinner draws, so nothing lands in the middle of its line.
static PEN: Mutex<()> = Mutex::new(());

/// Decides colours, once, as the tool does at start.
pub fn init(env: &Env, args: &[String]) {
    let has = |f: &str| args.iter().any(|a| a == f);
    let tty = std::io::stdout().is_terminal();
    let no = env.some("NO_COLOR").is_some();
    COLOR.store(!(no || has("--no-color")) && (env.some("FORCE_COLOR").is_some() || has("--color") || env.some("CI").is_some() || (tty && env.get("TERM") != Some("dumb"))), Ordering::Relaxed);
    STYLE.store(match env.get("FORCE_COLOR") { Some(f) => matches!(f, "" | "1" | "true" | "2" | "3"), None => tty && colours(env) }, Ordering::Relaxed);
    CI.store(env.get("CI") == Some("true"), Ordering::Relaxed);
    PLAIN.store(env.get("ACCESSIBLE").is_some_and(|v| !matches!(v, "" | "0" | "false")), Ordering::Relaxed);
    let is = |k: &str, v: &str| env.get(k) == Some(v);
    ASCII.store(if cfg!(windows) { !(["CI", "WT_SESSION", "TERMINUS_SUBLIME"].iter().any(|k| env.some(k).is_some()) || is("ConEmuTask", "{cmd::Cmder}") || is("TERM_PROGRAM", "Terminus-Sublime") || is("TERM_PROGRAM", "vscode") || is("TERM", "xterm-256color") || is("TERM", "alacritty") || is("TERMINAL_EMULATOR", "JetBrains-JediTerm")) } else { is("TERM", "linux") }, Ordering::Relaxed);
}
/// Whether Node takes this terminal to have more than two colours (`getColorDepth`).
fn colours(env: &Env) -> bool {
    let there = |k: &str| env.get(k).is_some();
    let term = env.get("TERM").unwrap_or("").to_lowercase();
    if env.some("NODE_DISABLE_COLORS").is_some() || env.some("NO_COLOR").is_some() || env.get("TERM") == Some("dumb") { return false }
    if cfg!(windows) || env.some("TMUX").is_some() || (there("TF_BUILD") && there("AGENT_NAME")) { return true }
    if there("CI") { return ["APPVEYOR", "BUILDKITE", "CIRCLECI", "DRONE", "GITEA_ACTIONS", "GITHUB_ACTIONS", "GITLAB_CI", "TRAVIS"].iter().any(|k| there(k)) || env.get("CI_NAME") == Some("codeship") }
    if let Some(v) = env.get("TEAMCITY_VERSION") { return crate::re!(r"^(9\.(0*[1-9]\d*)\.|\d{2,}\.)").is_match(v) }
    matches!(env.get("TERM_PROGRAM"), Some("iTerm.app" | "HyperTerm" | "MacTerm" | "Apple_Terminal")) || env.some("COLORTERM").is_some()
        || matches!(term.as_str(), "eterm" | "cons25" | "console" | "cygwin" | "dtterm" | "gnome" | "hurd" | "jfbterm" | "konsole" | "kterm" | "mlterm" | "mosh" | "putty" | "st" | "terminator")
        || crate::re!(r"ansi|color|linux|direct|^con[0-9]*x[0-9]|^rxvt|^screen|^xterm|^vt100|^vt220").is_match(&term)
}
/// `process.exitCode = 1`.
pub fn fail() { exit_with(1) }
pub fn exit_with(code: i32) { EXIT.with(|e| e.set(code)) }
pub fn exit_code() -> i32 { EXIT.with(Cell::get) }

pub fn quiet() -> bool { QUIET.with(Cell::get) }
/// Runs `f` with informational output left out (`withQuietOutput`).
pub fn quietly<T>(f: impl FnOnce() -> T) -> T { let was = QUIET.with(|q| q.replace(true)); let r = f(); QUIET.with(|q| q.set(was)); r }
pub fn aside(on: bool) { ASIDE.with(|a| a.set(on)) }
/// Runs `f`, keeping what it prints and whether it failed without an error.
pub fn keep<T>(f: impl FnOnce() -> T) -> (T, String, i32) {
    let (r, said, code) = parts(f);
    (r, said.into_iter().map(|(_, t)| t).collect(), code)
}
fn parts<T>(f: impl FnOnce() -> T) -> (T, Vec<(bool, String)>, i32) {
    let was = KEPT.with(|k| k.replace(Some(Vec::new())));
    let code = EXIT.with(|e| e.replace(0));
    let r = f();
    let said = KEPT.with(|k| k.replace(was)).unwrap_or_default();
    (r, said, EXIT.with(|e| e.replace(code)))
}
/// `Promise.all(list.map(…))`, a few at a time.
pub fn each<T: Sync, U: Send>(list: &[T], ask: impl Fn(&T) -> U + Sync) -> Vec<U> { each_of(16, list, ask) }
/// `mapConcurrent`: at most `most` at a time. What each prints comes out in the list's order.
pub fn each_of<T: Sync, U: Send>(most: usize, list: &[T], ask: impl Fn(&T) -> U + Sync) -> Vec<U> {
    if let [one] = list { return vec![ask(one)] }
    let (quiet, aside, flow, hears) = (quiet(), ASIDE.with(Cell::get), in_flow(), HEARS.with(|h| h.borrow().clone()));
    let hears = &hears;
    let next = AtomicUsize::new(0);
    let worker = || {
        QUIET.with(|q| q.set(quiet)); ASIDE.with(|a| a.set(aside)); FLOW.with(|f| f.set(flow)); HEARS.with(|h| h.replace(hears.clone()));
        std::iter::from_fn(|| { let i = next.fetch_add(1, Ordering::Relaxed); let x = list.get(i)?; Some((i, parts(|| ask(x)))) }).collect::<Vec<_>>()
    };
    let mut done: Vec<_> = std::thread::scope(|s| {
        let jobs: Vec<_> = (0..most.min(list.len())).map(|_| s.spawn(worker)).collect();
        jobs.into_iter().flat_map(|j| j.join().expect("no panic")).collect()
    });
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, (r, said, code))| {
        for (to_err, t) in said { if to_err { err(&t) } else { self::out(&t) } }
        if code != 0 { fail() }
        r
    }).collect()
}

fn kept(to_err: bool, s: &str) -> bool { KEPT.with(|k| k.borrow_mut().as_mut().map(|b| b.push((to_err, s.into()))).is_some()) }
/// Writes to stdout as it is.
pub fn out(s: &str) {
    if kept(false, s) { return }
    let _pen = PEN.lock();
    if ASIDE.with(Cell::get) { let _ = std::io::stderr().write_all(s.as_bytes()); } else { let mut o = std::io::stdout().lock(); let _ = o.write_all(s.as_bytes()); let _ = o.flush(); }
}
pub fn err(s: &str) { if !kept(true, s) { let _pen = PEN.lock(); let _ = std::io::stderr().write_all(s.as_bytes()); } }
/// `console.log`.
pub fn line(s: &str) { out(&format!("{s}\n")) }
/// `console.log`, unless quiet (`logInfo`).
pub fn info_line(s: &str) { if !quiet() { line(s) } }
pub fn err_line(s: &str) { err(&format!("{s}\n")) }
/// `warn(diagnostic)`: straight to stderr, unless somebody listens.
pub fn warn(e: &Error) { match HEARS.with(|h| h.borrow().clone()) { Some(h) => h(e), None => err_line(&format_error(e)) } }
/// `withWarnings`: runs `f`, telling `hears` what it warns of. Nothing it says is printed.
pub fn heard<T>(hears: Hears, f: impl FnOnce() -> T) -> T { let was = HEARS.with(|h| h.replace(Some(hears))); let r = keep(f).0; HEARS.with(|h| h.replace(was)); r }

pub fn in_flow() -> bool { FLOW.with(Cell::get) }
/// `withClackWarnings`: runs `f` with warnings shown as clack's, on stderr.
pub fn flow<T>(f: impl FnOnce() -> T) -> T {
    if in_flow() { return f() }
    FLOW.with(|x| x.set(true));
    let was = HEARS.with(|h| h.replace(Some(Arc::new(|e: &Error| err(&clack(Log::Warn, &format_error(e)))))));
    let r = f();
    HEARS.with(|h| h.replace(was));
    FLOW.with(|x| x.set(false));
    r
}
/// More of a warning just given (`clackWarnDetail`, or plain lines outside a flow).
pub fn warn_more(m: &str) { if in_flow() { err(&clack(Log::Message, m)) } else { err_line(m) } }

fn paint(on: bool, open: &str, close: &str, replace: &str, s: &str) -> String {
    if !on { return s.into() }
    format!("{open}{}{close}", if s.contains(close) { s.replace(close, replace) } else { s.into() })
}
macro_rules! colors {
    ($($name:ident $open:literal $close:literal),* $(,)?) => {
        /// The tool's own colours (picocolors).
        pub mod pc { $(#[allow(dead_code)] pub fn $name(s: impl AsRef<str>) -> String { super::paint(super::COLOR.load(super::Ordering::Relaxed), concat!("\x1b[", $open, "m"), concat!("\x1b[", $close, "m"), concat!("\x1b[", $open, "m"), s.as_ref()) })* }
        /// The prompt library's colours (Node's `styleText`).
        pub mod st { $(#[allow(dead_code)] pub fn $name(s: impl AsRef<str>) -> String { super::paint(super::STYLE.load(super::Ordering::Relaxed), concat!("\x1b[", $open, "m"), concat!("\x1b[", $close, "m"), concat!("\x1b[", $open, "m"), s.as_ref()) })* }
    };
}
colors! {
    bold "1" "22", dim "2" "22", underline "4" "24", inverse "7" "27", strike "9" "29", hidden "8" "28",
    black "30" "39", red "31" "39", green "32" "39", yellow "33" "39", blue "34" "39", magenta "35" "39", cyan "36" "39", white "37" "39", gray "90" "39",
    bg_red "41" "49", bg_cyan "46" "49", bg_white "47" "49", reset "0" "0",
}
/// A raw SGR code, only in colour (`sgr`).
pub fn sgr(code: &str) -> String { if COLOR.load(Ordering::Relaxed) { format!("\x1b[{code}m") } else { String::new() } }

pub const BAR: &str = "│";
/// `unicodeOr`.
pub fn or(sign: &'static str, plain: &'static str) -> &'static str { if ASCII.load(Ordering::Relaxed) { plain } else { sign } }
pub fn bar() -> &'static str { or(BAR, "|") }

/// `formatError`: a coded error with its fix, else the message.
pub fn format_error(e: &Error) -> String {
    if !e.code.starts_with("SKILLS_") { return e.msg.clone() }
    let e = &Error { msg: crate::host::named(&e.msg), fix: crate::host::named(&e.fix), ..e.clone() };
    let head = format!("{} {}", pc::bold(pc::red(format!("[{}]", e.code))), e.msg);
    if e.fix.is_empty() { head } else { format!("{head}\n{} {} {}", pc::dim("╰▶"), pc::dim("fix:"), e.fix) }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Log { Message, Info, Success, Step, Warn, Error }
fn clack(kind: Log, msg: &str) -> String {
    let bar = st::gray(bar());
    let sym = match kind { Log::Message => bar.clone(), Log::Info => st::blue(or("●", "•")), Log::Success => st::green(or("◆", "*")), Log::Step => st::green(or("◇", "o")), Log::Warn => st::yellow(or("▲", "!")), Log::Error => st::red(or("■", "x")) };
    let mut t = vec![bar.clone()];
    for (i, l) in msg.split('\n').enumerate() {
        let lead = if i == 0 { &sym } else { &bar };
        t.push(if l.is_empty() { lead.clone() } else { format!("{lead}  {l}") });
    }
    t.join("\n") + "\n"
}
/// `p.log.*`: quiet keeps warnings and errors, on stderr.
pub fn log(kind: Log, msg: impl AsRef<str>) {
    let t = clack(kind, msg.as_ref());
    if !quiet() { out(&t) } else if matches!(kind, Log::Warn | Log::Error) { err(&t) }
}
pub fn message(m: impl AsRef<str>) { log(Log::Message, m) }
pub fn info(m: impl AsRef<str>) { log(Log::Info, m) }
pub fn step(m: impl AsRef<str>) { log(Log::Step, m) }
pub fn success(m: impl AsRef<str>) { log(Log::Success, m) }
pub fn warning(m: impl AsRef<str>) { log(Log::Warn, m) }
pub fn error(m: impl AsRef<str>) { log(Log::Error, m) }
/// `diagnosticDetail`: said even when quiet.
pub fn detail(m: impl AsRef<str>) { let t = clack(Log::Message, m.as_ref()); if quiet() { err(&t) } else { out(&t) } }
pub fn intro(m: impl AsRef<str>) { if !quiet() { out(&format!("{}  {}\n", st::gray(or("┌", "T")), m.as_ref())) } }
/// `indentOutro`: what follows the first line, under it.
fn under(m: &str) -> String { m.split('\n').enumerate().map(|(i, l)| if i == 0 || l.is_empty() { l.into() } else { format!("   {l}") }).collect::<Vec<_>>().join("\n") }
pub fn outro(m: impl AsRef<str>) { if !quiet() { out(&format!("{}\n{}  {}\n\n", st::gray(bar()), st::gray(or("└", "—")), under(m.as_ref()))) } }
pub fn error_outro(m: impl AsRef<str>) { if quiet() { err_line(m.as_ref()) } else { outro(m) } }
pub fn cancel(m: impl AsRef<str>) { let t = format!("{}  {}\n\n", st::gray(or("└", "—")), st::red(m.as_ref())); if quiet() { err(&t) } else { out(&t) } }
fn boxed(body: &str, title: &str) -> String {
    let wrapped = wrap(body, columns().saturating_sub(6).max(1));
    let lines: Vec<&str> = std::iter::once("").chain(wrapped.split('\n')).chain(std::iter::once("")).collect();
    let n = width(title);
    let t = lines.iter().map(|l| width(l)).max().unwrap_or(0).max(n) + 2;
    let bar = st::gray(bar());
    let rows: Vec<String> = lines.iter().map(|l| format!("{bar}  {l}{}{bar}", " ".repeat(t - width(l)))).collect();
    format!("{bar}\n{}  {} {}\n{}\n{}\n", st::green(or("◇", "o")), st::reset(title), st::gray(format!("{}{}", or("─", "-").repeat((t - n).saturating_sub(1).max(1)), or("╮", "+"))), rows.join("\n"), st::gray(format!("{}{}{}", or("├", "+"), or("─", "-").repeat(t + 2), or("╯", "+"))))
}
pub fn note(body: &str, title: &str) { if !quiet() { out(&boxed(body, title)) } }
/// `formatRailSection`: a title with its lines under it.
pub fn section(title: &str, body: &str) -> String { format!("{title}\n{}", body.split('\n').map(|l| if l.is_empty() { String::new() } else { format!("  {l}") }).collect::<Vec<_>>().join("\n")) }
/// Shown even when quiet, on stderr then (`securityNote`).
pub fn loud_note(body: &str, title: &str) { let t = clack(Log::Step, &section(title, body)); if quiet() { err(&t) } else { out(&t) } }
/// What a question depends on, shown when `required` (`confirmationNote`).
pub fn needed_note(body: &str, title: &str, required: bool) { if !quiet() || required { out(&clack(Log::Step, &section(title, body))) } }

/// What takes a spinner's last words off the screen.
fn wiped(was: Option<&str>) -> String {
    let Some(was) = was else { return String::new() };
    let above = wrap(was, columns()).matches('\n').count();
    format!("{}{}\r\x1b[J", if CI.load(Ordering::Relaxed) { "\n" } else { "" }, if above > 0 { format!("\x1b[{above}A") } else { String::new() })
}
/// `p.spinner()`: animated in a terminal; its last words stay.
pub struct Spinner { stop: Option<Arc<AtomicBool>>, words: Arc<Mutex<String>>, hand: Option<std::thread::JoinHandle<()>>, silent: bool, /** What was last on screen. */ drew: Arc<Mutex<Option<String>>> }
impl Spinner {
    pub fn new() -> Self { Spinner { stop: None, words: Arc::default(), hand: None, silent: quiet(), drew: Arc::default() } }
    pub fn silent() -> Self { let mut s = Spinner::new(); s.silent = true; s }
    pub fn start(&mut self, m: &str) {
        self.halt();
        if self.silent { return }
        self.message(m);
        let plain = PLAIN.load(Ordering::Relaxed);
        if plain { let w = self.words.lock().map(|w| w.clone()).unwrap_or_default(); if !w.is_empty() { out(&format!("{w}\n")) } } else { out(&format!("{}\n", st::gray(bar()))) }
        let stop = Arc::new(AtomicBool::new(false));
        self.stop = Some(stop.clone());
        let aside = ASIDE.with(Cell::get);
        if !(if aside { std::io::stderr().is_terminal() } else { std::io::stdout().is_terminal() }) || KEPT.with(|k| k.borrow().is_some()) || plain { return }
        let (words, drew) = (self.words.clone(), self.drew.clone());
        self.hand = Some(std::thread::spawn(move || {
            let (ci, signs) = (CI.load(Ordering::Relaxed), if ASCII.load(Ordering::Relaxed) { ["•", "o", "O", "0"] } else { ["◒", "◐", "◓", "◑"] });
            let mut i = 0usize;
            loop {
                std::thread::sleep(Duration::from_millis(if signs[0] == "•" { 120 } else { 80 }));
                let _pen = PEN.lock();
                if stop.load(Ordering::Relaxed) { return }
                let w = words.lock().map(|w| w.clone()).unwrap_or_default();
                let Ok(mut was) = drew.lock() else { return };
                // A CI job's log isn't redrawn: a line for each thing said.
                if ci && was.as_ref() == Some(&w) { continue }
                let frame = format!("{}  {w}{}", st::magenta(signs[i % 4]), ".".repeat(if ci { 3 } else { (i / 8 % 5).min(3) }));
                let mut o: Box<dyn Write> = if aside { Box::new(std::io::stderr()) } else { Box::new(std::io::stdout()) };
                let _ = write!(o, "\x1b[?25l{}{}", wiped(was.as_deref()), wrap(&frame, columns()));
                let _ = o.flush();
                *was = Some(w);
                i += 1;
            }
        }));
    }
    pub fn message(&self, m: &str) { if let Ok(mut w) = self.words.lock() { *w = m.trim_end_matches(['.']).into() } }
    /// Whether it was running.
    fn halt(&mut self) -> bool {
        let Some(s) = self.stop.take() else { return false };
        { let _pen = PEN.lock(); s.store(true, Ordering::Relaxed); }
        if let Some(h) = self.hand.take() { let _ = h.join(); out(&format!("{}\x1b[?25h", wiped(self.drew.lock().ok().and_then(|w| w.clone()).as_deref()))) }
        true
    }
    pub fn stop(&mut self, m: impl AsRef<str>) { if self.halt() { self.last(&st::green(or("◇", "o")), m.as_ref()) } }
    fn last(&self, sign: &str, m: &str) { if PLAIN.load(Ordering::Relaxed) { out(&format!("{}\n", if m.is_empty() { "Done" } else { m })) } else { out(&format!("{sign}  {m}\n")) } }
    pub fn clear(&mut self) { self.halt(); }
    /// The command ends while it runs.
    pub fn canceled(&mut self) { if self.halt() { self.last(&st::red(or("■", "x")), "Canceled") } }
}
impl Drop for Spinner { fn drop(&mut self) { self.halt(); } }

/// The terminal's size, when stdout is one.
pub fn size() -> Option<(usize, usize)> {
    #[cfg(unix)]
    {
        // SAFETY: `winsize` is plain numbers, and the call only writes into it.
        let mut w: libc::winsize = unsafe { std::mem::zeroed() };
        let r = unsafe { libc::ioctl(1, libc::TIOCGWINSZ, &mut w) };
        (r == 0 && w.ws_col > 0).then(|| (w.ws_col.into(), w.ws_row.into()))
    }
    #[cfg(windows)]
    crate::term::size()
}
pub fn columns() -> usize { size().map_or(80, |s| s.0) }

pub fn wide(c: char) -> bool {
    let n = c as u32;
    matches!(n, 0x1100..=0x115f | 0x231a..=0x231b | 0x2329..=0x232a | 0x23e9..=0x23ec | 0x23f0 | 0x23f3 | 0x25fd..=0x25fe | 0x2614..=0x2615 | 0x2648..=0x2653 | 0x267f | 0x2693 | 0x26a1 | 0x26aa..=0x26ab | 0x26bd..=0x26be | 0x26c4..=0x26c5 | 0x26ce | 0x26d4 | 0x26ea | 0x26f2..=0x26f3 | 0x26f5 | 0x26fa | 0x26fd | 0x2705 | 0x270a..=0x270b | 0x2728 | 0x274c | 0x274e | 0x2753..=0x2755 | 0x2757 | 0x2795..=0x2797 | 0x27b0 | 0x27bf | 0x2b1b..=0x2b1c | 0x2b50 | 0x2b55 | 0x2e80..=0xa4cf | 0xa960..=0xa97c | 0xac00..=0xd7a3 | 0xf900..=0xfaff | 0xfe10..=0xfe19 | 0xfe30..=0xfe6f | 0xff00..=0xff60 | 0xffe0..=0xffe6 | 0x1f000..=0x1faff | 0x20000..=0x3fffd) && n != 0x303f
}
/// Columns `s` takes, colours not counted (`fastStringWidth`).
pub fn width(s: &str) -> usize {
    use unicode_segmentation::UnicodeSegmentation;
    strip(s).graphemes(true).map(|g| {
        if g.contains('\u{fe0f}') && g.chars().next().is_some_and(|c| c as u32 > 0xff) { return 2 }
        g.chars().find(|c| !unicode_normalization::char::is_combining_mark(*c)).map_or(0, |c| if c == '\t' { 8 } else if c.is_control() { 0 } else if wide(c) { 2 } else { 1 })
    }).sum()
}
/// Without colour codes.
pub fn strip(s: &str) -> String {
    if !s.contains('\x1b') { return s.into() }
    crate::re!(r"\x1b\[[0-9;?]*[A-Za-z]|\x1b\]8;[^;]*;[^\x07]*\x07").replace_all(s, "").into_owned()
}

/// `wrapAnsi(s, columns, { hard: true, trim: false })`.
pub fn wrap(s: &str, columns: usize) -> String {
    use unicode_normalization::UnicodeNormalization;
    let s: String = s.nfc().collect();
    s.split('\n').map(|l| wrap_line(l.strip_suffix('\r').unwrap_or(l), columns)).collect::<Vec<_>>().join("\n")
}
fn wrap_line(s: &str, columns: usize) -> String {
    let mut rows = vec![String::new()];
    let mut len = 0;
    for (i, word) in s.split(' ').enumerate() {
        if i != 0 {
            if len >= columns { rows.push(String::new()); len = 0 }
            rows.last_mut().expect("a row").push(' ');
            len += 1;
        }
        let w = width(word);
        if w > columns {
            let left = columns as i64 - len as i64;
            let starting = 1 + (w as i64 - left - 1).div_euclid(columns as i64);
            if (((w - 1) / columns) as i64) < starting { rows.push(String::new()) }
            break_word(&mut rows, word, columns);
            len = width(rows.last().expect("a row"));
            continue;
        }
        if len + w > columns && len > 0 && w > 0 { rows.push(String::new()); len = 0 }
        rows.last_mut().expect("a row").push_str(word);
        len += w;
    }
    if rows.len() == 1 { return rows.remove(0) }
    // A colour open at a row's end is closed there and opened again on the next.
    let mut open: Vec<String> = Vec::new();
    let mut done = Vec::new();
    for r in rows {
        let mut t = open.concat() + &r;
        for m in crate::re!(r"\x1b\[(\d+)m").captures_iter(&r) {
            match &m[1] { "0" | "39" | "49" | "22" | "24" | "27" | "29" => { open.pop(); } _ => open.push(m[0].to_string()) }
        }
        for o in open.iter().rev() { t.push_str(match o.trim_start_matches("\x1b[").trim_end_matches('m') { "1" | "2" => "\x1b[22m", "4" => "\x1b[24m", "7" => "\x1b[27m", "9" => "\x1b[29m", c if c.starts_with('4') => "\x1b[49m", _ => "\x1b[39m" }) }
        done.push(t);
    }
    done.join("\n")
}
fn break_word(rows: &mut Vec<String>, word: &str, columns: usize) {
    use unicode_segmentation::UnicodeSegmentation;
    let mut visible = width(rows.last().expect("a row"));
    let mut escape = false;
    let mut it = word.graphemes(true).peekable();
    while let Some(g) = it.next() {
        let w = if escape { 0 } else { width(g) };
        if visible + w <= columns { rows.last_mut().expect("a row").push_str(g) } else { rows.push(g.into()); visible = 0 }
        if g == "\x1b" { escape = true }
        if escape { if g.starts_with('m') { escape = false } continue }
        visible += w;
        if visible == columns && it.peek().is_some() { rows.push(String::new()); visible = 0 }
    }
    if visible == 0 && rows.len() > 1 && rows.last().is_some_and(|r| !r.is_empty()) { let last = rows.pop().expect("a row"); rows.last_mut().expect("a row").push_str(&last) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_and_wrapping_are_the_prompt_librarys() {
        assert_eq!([width("abc"), width("日本"), width("\x1b[31mx\x1b[39m"), width("✓ e\u{301}"), width("⚠\u{fe0f}")], [3, 4, 1, 3, 2]);
        assert_eq!(wrap("aaa bbb ccc", 7), "aaa bbb\n ccc");
        assert_eq!(wrap("abcdefgh", 3), "abc\ndef\ngh");
        assert_eq!(wrap("a\n\nb", 7), "a\n\nb");
    }
    #[test]
    fn a_note_is_as_wide_as_its_longest_line() {
        let (_, said, _) = keep(|| note("a\nlonger", "Title"));
        assert_eq!(said, "│\n◇  Title ──╮\n│          │\n│  a       │\n│  longer  │\n│          │\n├──────────╯\n");
    }
}
