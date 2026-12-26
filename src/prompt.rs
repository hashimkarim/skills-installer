//! Questions asked in the terminal: yes or no, one of a list, several of a
//! list (@clack/prompts' own), and the tool's searchable list. Each gives
//! None when it is cancelled.

use std::io::IsTerminal;
use std::time::Duration;

use crate::term::{Event, Key, Keys};
use crate::output::some_of;
use crate::ui::{self, or, pc, st, BAR};

/// `process.stdin.isTTY`.
pub fn tty() -> bool { std::io::stdin().is_terminal() }

#[derive(Clone, Copy, PartialEq)]
enum State { Active, Error, Submit, Cancel }
fn symbol(s: State) -> String { match s { State::Active => st::cyan(or("◆", "*")), State::Cancel => st::red(or("■", "x")), State::Error => st::yellow(or("▲", "x")), State::Submit => st::green(or("◇", "o")) } }
fn bar(s: State) -> String { match s { State::Active => st::cyan(ui::bar()), State::Cancel => st::red(ui::bar()), State::Error => st::yellow(ui::bar()), State::Submit => st::green(ui::bar()) } }

/// `wrapTextWithPrefix`.
fn prefixed(text: &str, prefix: &str, first: &str) -> String {
    ui::wrap(text, ui::columns().saturating_sub(ui::width(prefix)).max(1)).split('\n').enumerate().map(|(i, l)| format!("{}{l}", if i == 0 { first } else { prefix })).collect::<Vec<_>>().join("\n")
}
fn footer(parts: &[&str]) -> Vec<String> {
    let mut l: Vec<String> = { let p = format!("{}  ", st::cyan(ui::bar())); prefixed(&parts.join(" • "), &p, &p) }.split('\n').map(String::from).collect();
    l.push(st::cyan(or("└", "—")));
    l
}
fn lines(s: &str) -> usize { s.split('\n').count() }

/// `limitOptions`: as many choices as fit, around the one pointed at.
fn window(count: usize, at: usize, column_padding: usize, row_padding: usize, style: &dyn Fn(usize, bool) -> String) -> Vec<String> {
    let columns = ui::columns().saturating_sub(column_padding).max(1);
    let room = rows().saturating_sub(row_padding);
    let most = room.max(5);
    let (at_i, n, m) = (at as i64, count as i64, most as i64);
    let from = if at_i >= m - 3 { (at_i - m + 3).min(n - m).max(0) } else { 0 } as usize;
    let mut above = most < count && from > 0;
    let mut below = most < count && from + most < count;
    let end = (from + most).min(count);
    let (first, last) = (from + usize::from(above), end - usize::from(below));
    let mut shown: Vec<Vec<String>> = (first..last).map(|i| ui::wrap(&style(i, i == at), columns).split('\n').map(String::from).collect()).collect();
    let mut total = shown.iter().map(Vec::len).sum::<usize>() + usize::from(above) + usize::from(below);
    if total > room {
        let here = at - first;
        let mut limit = room as i64;
        let trim = |total: &mut usize, order: &mut dyn Iterator<Item = usize>, limit: i64| { let mut gone = 0; for i in order { *total -= shown[i].len(); gone += 1; if *total as i64 <= limit { break } } gone };
        let count = shown.len();
        let (mut top, mut bottom) = (0, 0);
        if above {
            top = trim(&mut total, &mut (0..here), limit);
            if total as i64 > limit { if !below { limit -= 1 } bottom = trim(&mut total, &mut (here + 1..count).rev(), limit) }
        } else {
            if !below { limit -= 1 }
            bottom = trim(&mut total, &mut (here + 1..count).rev(), limit);
            if total as i64 > limit { limit -= 1; top = trim(&mut total, &mut (0..here), limit) }
        }
        if bottom > 0 { below = true; shown.truncate(count - bottom) }
        if top > 0 { above = true; shown.drain(..top); }
    }
    let dots = || st::dim("...");
    above.then(dots).into_iter().chain(shown.into_iter().flatten()).chain(below.then(dots)).collect()
}
fn rows() -> usize { ui::size().map_or(20, |s| s.1) }

fn to(x: i64, y: i64) -> String {
    let part = |n: i64, back: char, on: char| match n { 0 => String::new(), n if n < 0 => format!("\x1b[{}{back}", -n), n => format!("\x1b[{n}{on}") };
    part(x, 'D', 'C') + &part(y, 'A', 'B')
}

/// One question on screen: drawn whole, then only where it changes (`Prompt.render`).
struct Screen { shown: Option<String> }
impl Screen {
    fn draw(&mut self, frame: &str) {
        let columns = ui::columns();
        let next = ui::wrap(frame, columns);
        let Some(was) = &self.shown else { ui::out(&format!("\x1b[?25l{next}")); self.shown = Some(next); return };
        if *was == next { return }
        let (a, b): (Vec<&str>, Vec<&str>) = (was.split('\n').collect(), next.split('\n').collect());
        let changed: Vec<usize> = (0..a.len().max(b.len())).filter(|i| a.get(*i) != b.get(*i)).collect();
        let mut out = to(-999, 1 - lines(&ui::wrap(was, columns)) as i64);
        let (after, before) = (b.len().saturating_sub(rows()), a.len().saturating_sub(rows()));
        if let Some(mut n) = changed.iter().copied().find(|i| *i >= after) {
            if changed.len() == 1 {
                out += &format!("{}\x1b[2K\x1b[G{}{}", to(0, n as i64 - before as i64), b.get(n).unwrap_or(&""), to(0, b.len() as i64 - n as i64 - 1));
            } else {
                if after < before { n = after } else if n > before { out += &to(0, (n - before) as i64) }
                out += &format!("\x1b[J{}", b.get(n..).unwrap_or(&[]).join("\n"));
            }
        }
        ui::out(&out);
        self.shown = Some(next);
    }
}

/// What a key does to a question.
trait Question {
    /// A cursor key or its letter: `up`, `down`, `left`, `right`, `space`, `enter`, `cancel`.
    fn moved(&mut self, way: &str);
    fn key(&mut self, _: &Key) {}
    /// Yes or no by letter: whether that answers it.
    fn letter(&mut self, _: bool) -> bool { false }
    fn wrong(&self) -> Option<String> { None }
    fn frame(&self, s: State, why: &str) -> String;
}
/// Thrown when input runs out before an answer: the tool just stops there, and so does `cli::run`.
pub struct NobodyThere;
/// Asks until it is answered. False: cancelled.
fn ask(q: &mut dyn Question) -> bool {
    let mut keys = Keys::new(Duration::from_millis(50));
    let mut screen = Screen { shown: None };
    let mut state = State::Active;
    let mut why = String::new();
    screen.draw(&q.frame(state, ""));
    loop {
        let mut k = match keys.next() {
            Event::Key(k) => k,
            Event::Resized => { screen.draw(&q.frame(state, &why)); continue }
            Event::End => { drop(keys); ui::out("\x1b[?25h"); std::panic::resume_unwind(Box::new(NobodyThere)) }
        };
        if k.ctrl && !k.meta && !k.shift && matches!(k.name.as_str(), "n" | "p") { k.name = if k.name == "n" { "down" } else { "up" }.into(); k.seq.clear(); k.ctrl = false }
        if state == State::Error { state = State::Active }
        let way = match k.name.as_str() { "k" => "up", "j" => "down", "h" => "left", "l" => "right", "escape" => "cancel", w @ ("up" | "down" | "left" | "right" | "space" | "enter") => w, _ => "" };
        if !way.is_empty() { q.moved(way) }
        let typed = k.text.as_deref().unwrap_or("");
        if matches!(typed, "y" | "Y" | "n" | "N") && q.letter(typed.eq_ignore_ascii_case("y")) { ui::out("\x1b[1A\n\x1b[?25h"); state = State::Submit }
        q.key(&k);
        if k.name == "return" { match q.wrong() { Some(w) => { why = w; state = State::Error } None => state = State::Submit } }
        if typed == "\x03" || k.seq == "\x03" || k.name == "escape" { state = State::Cancel }
        screen.draw(&q.frame(state, &why));
        if matches!(state, State::Submit | State::Cancel) { drop(keys); ui::out("\n\x1b[?25h"); return state == State::Submit }
    }
}
fn head(s: State, message: &str, bar: &str) -> String { format!("{}\n{}\n", st::gray(ui::bar()), prefixed(message, bar, &format!("{}  ", symbol(s)))) }

struct Confirm<'a> { message: &'a str, yes: bool }
impl Question for Confirm<'_> {
    fn moved(&mut self, _: &str) { self.yes = !self.yes }
    fn letter(&mut self, yes: bool) -> bool { self.yes = yes; true }
    fn frame(&self, s: State, _: &str) -> String {
        let gray = format!("{}  ", st::gray(ui::bar()));
        let top = head(s, self.message, &gray);
        let word = if self.yes { "Yes" } else { "No" };
        let choice = |on: bool, t: &str| if on { format!("{} {t}", st::green(or("●", ">"))) } else { format!("{} {}", st::dim(or("○", " ")), st::dim(t)) };
        match s {
            State::Submit => format!("{top}{gray}{}", st::dim(word)),
            State::Cancel => format!("{top}{gray}{}\n{}", st::strike(st::dim(word)), st::gray(ui::bar())),
            _ => format!("{top}{}  {} {} {}\n{}\n", st::cyan(ui::bar()), choice(self.yes, "Yes"), st::dim("/"), choice(!self.yes, "No"), st::cyan(or("└", "—"))),
        }
    }
}
/// `p.confirm`.
pub fn confirm(message: &str, initial: bool) -> Option<bool> { let mut q = Confirm { message, yes: initial }; ask(&mut q).then_some(q.yes) }

/// One choice of a list.
#[derive(Clone, Default)]
pub struct Item {
    pub label: String,
    /// What a search also matches.
    pub value: String,
    pub hint: Option<String>,
    pub detail: Option<String>,
    pub group: Option<String>,
}
impl Item {
    pub fn new(label: impl Into<String>) -> Self { Item { label: label.into(), ..Item::default() } }
    pub fn of(label: impl Into<String>, value: impl Into<String>) -> Self { Item { value: value.into(), ..Item::new(label) } }
    fn hinted(&self) -> String { self.hint.as_ref().filter(|h| !h.is_empty()).map_or(String::new(), |h| format!(" {}", st::dim(format!("({h})")))) }
}
fn each_line(s: &str, paint: impl Fn(&str) -> String) -> String { s.split('\n').map(paint).collect::<Vec<_>>().join("\n") }
fn step(at: usize, way: &str, n: usize) -> usize { match way { "up" | "left" => if at == 0 { n - 1 } else { at - 1 }, "down" | "right" => (at + 1) % n, _ => at } }
fn units(s: &str) -> usize { s.encode_utf16().count() }

struct Select<'a> { message: &'a str, items: &'a [Item], at: usize }
impl Question for Select<'_> {
    fn moved(&mut self, way: &str) { self.at = step(self.at, way, self.items.len()) }
    fn frame(&self, s: State, _: &str) -> String {
        let gray = format!("{}  ", st::gray(ui::bar()));
        let top = head(s, self.message, &format!("{}  ", bar(s)));
        let label = &self.items[self.at].label;
        match s {
            State::Submit => format!("{top}{}", prefixed(&each_line(label, |s| st::dim(s)), &gray, &gray)),
            State::Cancel => format!("{top}{}\n{}", prefixed(&each_line(label, |l| st::strike(st::dim(l))), &gray, &gray), st::gray(ui::bar())),
            _ => {
                let side = format!("{}  ", st::cyan(ui::bar()));
                let foot = footer(&[&format!("{} to navigate", st::dim("↑/↓")), &format!("{} confirm", st::dim("Enter:"))]);
                let list = window(self.items.len(), self.at, units(&side), lines(&top) + foot.len() + 1, &|i, here| { let x = &self.items[i]; if here { format!("{} {}{}", st::green(or("●", ">")), x.label, x.hinted()) } else { format!("{} {}", st::dim(or("○", " ")), each_line(&x.label, |s| st::dim(s))) } });
                format!("{top}{side}{}\n{}\n", list.join(&format!("\n{side}")), foot.join("\n"))
            }
        }
    }
}
/// `p.select`: the position of the one chosen.
pub fn select(message: &str, items: &[Item], initial: usize) -> Option<usize> { let mut q = Select { message, items, at: initial }; ask(&mut q).then_some(q.at) }

struct Multi<'a> { message: &'a str, items: &'a [Item], at: usize, on: Vec<usize>, required: bool }
impl Question for Multi<'_> {
    fn moved(&mut self, way: &str) {
        self.at = step(self.at, way, self.items.len());
        if way == "space" { if self.on.contains(&self.at) { self.on.retain(|i| *i != self.at) } else { self.on.push(self.at) } }
    }
    fn key(&mut self, k: &Key) {
        match k.name.as_str() {
            "a" => self.on = if self.on.len() == self.items.len() { vec![] } else { (0..self.items.len()).collect() },
            "i" => self.on = (0..self.items.len()).filter(|i| !self.on.contains(i)).collect(),
            _ => {}
        }
    }
    fn wrong(&self) -> Option<String> {
        (self.required && self.on.is_empty()).then(|| format!("Please select at least one option.\n{}", st::reset(st::dim(format!("Press {} to select, {} to submit", st::gray(st::bg_white(st::inverse(" space "))), st::gray(st::bg_white(st::inverse(" enter "))))))))
    }
    fn frame(&self, s: State, why: &str) -> String {
        let gray = format!("{}  ", st::gray(ui::bar()));
        let top = head(s, self.message, &format!("{}  ", bar(s)));
        let chosen = |paint: &dyn Fn(&str) -> String| (0..self.items.len()).filter(|i| self.on.contains(i)).map(|i| each_line(&self.items[i].label, paint)).collect::<Vec<_>>().join(&st::dim(", "));
        let style = |i: usize, here: bool| {
            let x = &self.items[i];
            match (self.on.contains(&i), here) {
                (true, true) => format!("{} {}{}", st::green(or("◼", "[+]")), x.label, x.hinted()),
                (true, false) => format!("{} {}{}", st::green(or("◼", "[+]")), each_line(&x.label, |s| st::dim(s)), x.hinted()),
                (false, true) => format!("{} {}{}", st::cyan(or("◻", "[•]")), x.label, x.hinted()),
                (false, false) => format!("{} {}", st::dim(or("◻", "[ ]")), each_line(&x.label, |s| st::dim(s))),
            }
        };
        let list = |side: &str, below: usize| window(self.items.len(), self.at, units(side), lines(&top) + below, &style).join(&format!("\n{side}"));
        match s {
            State::Submit => { let t = chosen(&|l| st::dim(l)); format!("{top}{}", prefixed(&if t.is_empty() { st::dim("none") } else { t }, &gray, &gray)) }
            State::Cancel => { let t = chosen(&|l| st::strike(st::dim(l))); if t.trim().is_empty() { format!("{top}{}", st::gray(ui::bar())) } else { format!("{top}{}\n{}", prefixed(&t, &gray, &gray), st::gray(ui::bar())) } }
            State::Error => {
                let side = format!("{}  ", st::yellow(ui::bar()));
                let foot = why.split('\n').enumerate().map(|(i, l)| if i == 0 { format!("{}  {}", st::yellow(or("└", "—")), st::yellow(l)) } else { format!("   {l}") }).collect::<Vec<_>>().join("\n");
                format!("{top}{side}{}\n{foot}\n", list(&side, lines(&foot) + 1))
            }
            State::Active => {
                let side = format!("{}  ", st::cyan(ui::bar()));
                let foot = footer(&[&format!("{} to navigate", st::dim("↑/↓")), &format!("{} select", st::dim("Space:")), &format!("{} confirm", st::dim("Enter:"))]);
                format!("{top}{side}{}\n{}\n", list(&side, foot.len() + 1), foot.join("\n"))
            }
        }
    }
}
/// `p.multiselect`: the positions chosen, in the order they were.
pub fn multiselect(message: &str, items: &[Item], initial: Vec<usize>, required: bool) -> Option<Vec<usize>> { let mut q = Multi { message, items, at: 0, on: initial, required }; ask(&mut q).then_some(q.on) }

/// What is always chosen, shown above the list.
pub struct Locked { pub title: String, pub items: Vec<Item>, pub hidden: usize }
/// `searchMultiselect`'s options.
pub struct Search {
    pub message: String,
    pub items: Vec<Item>,
    /// What each item stands for, when some are the same one twice: chosen together, and given back once.
    pub same: Vec<usize>,
    pub max_visible: usize,
    pub initial: Vec<usize>,
    pub required: bool,
    pub locked: Option<Locked>,
    pub searchable: bool,
    pub detail: bool,
    pub summary: bool,
    pub groups: bool,
    pub select_all: bool,
}
impl Default for Search { fn default() -> Self { Search { message: String::new(), items: vec![], same: vec![], max_visible: 8, initial: vec![], required: false, locked: None, searchable: true, detail: false, summary: true, groups: false, select_all: false } } }

fn approx(s: &str) -> usize { s.chars().filter(|c| *c != '\0').map(|c| if (c as u32) < 0x20000 && ui::wide(c) { 2 } else { 1 }).sum() }
fn frame_rows(lines: &[String], columns: usize) -> usize { lines.iter().map(|l| approx(&ui::strip(l)).div_ceil(columns.max(1)).max(1)).sum() }
fn cut(s: &str, width: usize) -> &str { let mut w = 0; for (i, c) in s.char_indices() { w += approx(c.encode_utf8(&mut [0; 4])); if w > width { return &s[..i] } } s }
/// `formatDetailLines`.
fn detail_lines(detail: &str, width: usize, most: usize) -> Vec<String> {
    let text = crate::re!(r"\s+").replace_all(detail, " ").trim().to_string();
    let mut left = text.as_str();
    let mut out: Vec<String> = Vec::new();
    while !left.is_empty() && out.len() < most {
        if approx(left) <= width { out.push(left.into()); left = ""; break }
        let part = cut(left, width);
        match part.rfind(' ').filter(|i| *i > 0) {
            Some(i) => { out.push(part[..i].trim_end().into()); left = left[i..].trim_start() }
            None => { out.push(part.into()); left = left[part.len()..].trim_start() }
        }
    }
    if !left.is_empty() && let Some(l) = out.last_mut() { *l = format!("{}…", cut(l, width.saturating_sub(1)).trim_end()) }
    out.resize(most.max(out.len()), String::new());
    out
}

/// A row of the list: a group's, or an item's.
#[derive(Clone)]
enum Row { Group { name: String, items: Vec<usize>, collapsed: bool }, Item(usize) }

struct List { o: Search, query: String, at: usize, on: Vec<usize>, collapsed: Vec<String>, height: usize, wrong: bool }
impl List {
    fn hits<'a>(&self, items: &'a [Item]) -> Vec<(usize, &'a Item)> {
        let q = self.query.to_lowercase();
        items.iter().enumerate().filter(|(_, i)| q.is_empty() || i.label.to_lowercase().contains(&q) || i.value.to_lowercase().contains(&q)).collect()
    }
    fn rows(&self) -> Vec<Row> {
        let hits = self.hits(&self.o.items);
        let mut out = Vec::new();
        let mut i = 0;
        while i < hits.len() {
            let Some(name) = hits[i].1.group.as_ref().filter(|g| self.o.groups && !g.is_empty()) else { out.push(Row::Item(hits[i].0)); i += 1; continue };
            let from = i;
            while i < hits.len() && hits[i].1.group.as_ref() == Some(name) { i += 1 }
            let items: Vec<usize> = hits[from..i].iter().map(|h| h.0).collect();
            let collapsed = self.query.is_empty() && self.collapsed.contains(name);
            out.push(Row::Group { name: name.clone(), items: items.clone(), collapsed });
            if !collapsed { out.extend(items.into_iter().map(Row::Item)) }
        }
        out
    }
    fn all_row(&self) -> usize { usize::from(self.o.select_all && !self.o.items.is_empty()) }
    fn folds(&self) -> bool { self.o.groups && self.query.is_empty() }
    fn id(&self, i: usize) -> usize { self.o.same.get(i).copied().unwrap_or(i) }
    fn has(&self, i: usize) -> bool { self.on.contains(&self.id(i)) }
    /// `distinctItems`.
    fn distinct(&self) -> Vec<usize> { let mut seen = Vec::new(); (0..self.o.items.len()).filter(|i| { let id = self.id(*i); let new = !seen.contains(&id); if new { seen.push(id) } new }).collect() }
    /// All of them turned on, or off when they already were.
    fn flip(&mut self, items: &[usize]) { let off = items.iter().all(|i| self.has(*i)); for i in items { let id = self.id(*i); if off { self.on.retain(|x| *x != id) } else if !self.on.contains(&id) { self.on.push(id) } } }
    fn labels(&self) -> Vec<String> { self.distinct().into_iter().filter(|i| self.has(*i)).map(|i| self.o.items[i].label.clone()).collect() }
    fn locked(&self) -> Option<&Locked> { self.o.locked.as_ref().filter(|l| !l.items.is_empty()) }
    /// `formatSelectionSummary`.
    fn chosen(&self) -> String {
        let more = some_of(&self.labels(), 5);
        let Some(l) = self.locked() else { return more };
        let always = if l.hidden > 0 { format!("{} ({})", crate::re!(r"\s*\([^)]*\)\s*$").replace(&l.title, ""), l.items.len() + l.hidden) } else { some_of(&l.items.iter().map(|i| i.label.clone()).collect::<Vec<_>>(), 3) };
        if more.is_empty() { always } else { format!("{always} + {more}") }
    }
    fn mark(&self, items: &[usize]) -> String { match items.iter().filter(|i| self.has(**i)).count() { n if n == items.len() => pc::green("●"), 0 => pc::dim("○"), _ => pc::yellow("◐") } }

    fn body(&self, side: &str, rows: &[Row], limit: usize) -> Vec<String> {
        let hits = self.hits(&self.o.items);
        if hits.is_empty() {
            let have: Vec<&str> = self.o.locked.iter().filter(|_| !self.query.is_empty()).flat_map(|l| self.hits(&l.items)).map(|h| h.1.label.as_str()).collect();
            return vec![format!("{side}  {}", pc::dim(if have.is_empty() { "No matches found".into() } else { format!("Already included: {}", have.join(", ")) }))];
        }
        let at = self.at as i64 - self.all_row() as i64;
        let from = (at - limit as i64 / 2).min(rows.len() as i64 - limit as i64).max(0) as usize;
        let end = rows.len().min(from + limit);
        let labels: Vec<&Item> = rows[from..end].iter().filter_map(|r| if let Row::Item(n) = r { Some(&self.o.items[*n]) } else { None }).collect();
        let hinted = |x: &Item| x.hint.clone().filter(|h| !h.is_empty());
        let column = if labels.iter().any(|x| hinted(x).is_some()) { labels.iter().map(|x| approx(&x.label)).max().unwrap_or(0).min(32) } else { 0 };
        let mut out = Vec::new();
        for (i, row) in rows.iter().enumerate().take(end).skip(from) {
            let here = i as i64 == at;
            let arrow = if here { pc::cyan("❯") } else { " ".into() };
            match row {
                Row::Group { name, items, collapsed } => out.push(format!("{side} {arrow} {} {} {}", pc::dim(if *collapsed { "▸" } else { "▾" }), self.mark(items), if here { pc::underline(pc::bold(name)) } else { pc::bold(name) })),
                Row::Item(n) => {
                    let x = &self.o.items[*n];
                    let last = |g: &String| hits.iter().rfind(|h| h.1.group.as_ref() == Some(g)).is_some_and(|h| h.0 == *n);
                    let tree = x.group.as_ref().filter(|g| self.o.groups && !g.is_empty()).map_or(String::new(), |g| format!("{} ", pc::dim(if last(g) { "└─" } else { "├─" })));
                    let hint = hinted(x).map_or(String::new(), |h| format!("{}{}", " ".repeat((column + 2).saturating_sub(approx(&x.label)).max(2)), pc::dim(h)));
                    out.push(format!("{side} {arrow} {tree}{} {}{hint}", if self.has(*n) { pc::green("●") } else { pc::dim("○") }, if here { pc::underline(&x.label) } else { x.label.clone() }));
                }
            }
        }
        let more: Vec<String> = [(from, "↑"), (rows.len() - end, "↓")].iter().filter(|(n, _)| *n > 0).map(|(n, a)| format!("{a} {n} more")).collect();
        if !more.is_empty() { out.push(format!("{side}  {}", pc::dim(more.join("  ")))) }
        out
    }
    fn foot(&self, side: &str, rows: &[Row], columns: usize, detail: bool, summary: bool) -> Vec<String> {
        let mut out = Vec::new();
        if detail {
            let text = if self.all_row() == 1 && self.at == 0 { format!("Select or clear all {} skills.", self.distinct().len()) } else {
                match rows.get(self.at.wrapping_sub(self.all_row())) { Some(Row::Group { name, items, .. }) => format!("Select all {} skills in {name}.", items.len()), Some(Row::Item(i)) => self.o.items[*i].detail.clone().unwrap_or_default(), None => String::new() }
            };
            out.push(side.into());
            out.extend(detail_lines(&text, columns.saturating_sub(5).max(1), 2).into_iter().map(|l| format!("{side}  {}", pc::dim(l))));
        }
        if summary {
            let l = self.labels();
            if let Some(k) = self.locked() {
                let more = if l.is_empty() { String::new() } else { format!(" + {} selected", l.len()) };
                out.extend([side.to_string(), format!("{side}  {}", pc::dim(format!("{} universal{more}", k.items.len() + k.hidden)))]);
            } else if !l.is_empty() { out.extend([side.to_string(), format!("{side}  {} {}", pc::green("Selected:"), some_of(&l, 3))]) }
        }
        out.push(if self.wrong { format!("{}  {}", pc::yellow("└"), pc::yellow("Select at least one option")) } else {
            let (fold, all) = (if !self.o.searchable || self.folds() { "←→ collapse/expand · " } else { "" }, if self.o.searchable { "ctrl+a all · " } else { "" });
            format!("{}  {}", pc::cyan("└"), pc::dim(format!("↑↓ move · {fold}space toggle · {all}enter confirm")))
        });
        out
    }
    fn draw(&mut self, state: State) {
        let live = matches!(state, State::Active | State::Error);
        let (side, rule) = (if !live { pc::dim(BAR) } else if self.wrong { pc::yellow(BAR) } else { pc::cyan(BAR) }, pc::dim("─"));
        let columns = ui::columns();
        let mut out = vec![format!("{}  {}", match state { _ if live && self.wrong => pc::yellow("▲"), State::Active | State::Error => pc::cyan("◆"), State::Cancel => pc::red("■"), State::Submit => pc::green("◇") }, pc::bold(&self.o.message))];
        match state {
            State::Submit => out.push(format!("{side}  {}", pc::dim(self.chosen()))),
            State::Cancel => out.push(format!("{side}  {}", pc::strike(pc::dim("Cancelled")))),
            _ => {
                if let Some(l) = self.locked() {
                    let shown: Vec<&str> = l.items.iter().take(2).map(|i| i.label.as_str()).collect();
                    let more = l.items.len() + l.hidden - shown.len();
                    out.push(format!("{side}  {} {} {}", pc::green("●"), pc::dim(&l.title), pc::dim(format!("· {}{}", shown.join(", "), if more > 0 { format!(" +{more} more") } else { String::new() }))));
                }
                if self.o.searchable {
                    out.push(format!("{side}  {} {}", pc::dim("Search:"), if self.query.is_empty() { format!("{}{}", pc::inverse("T"), pc::dim("ype to filter…")) } else { format!("{}{}", self.query, pc::inverse(" ")) }));
                    out.push(side.clone());
                }
                if self.all_row() == 1 {
                    let every = self.distinct();
                    let here = self.at == 0;
                    out.push(format!("{side} {} {} {} {}", if here { pc::cyan("❯") } else { " ".into() }, self.mark(&every), if here { pc::underline(pc::bold("Select All")) } else { pc::bold("Select All") }, pc::dim(format!("({}/{})", self.labels().len(), every.len()))));
                    out.push(format!("{side}   {}", rule.repeat(36)));
                }
                let rows = self.rows();
                let most = ui::size().map(|s| s.1).filter(|r| *r > 0).map_or(usize::MAX, |r| r.saturating_sub(1).max(1));
                let fit = |detail: bool, summary: bool| {
                    let mut limit = self.o.max_visible.max(1);
                    loop {
                        let all: Vec<String> = out.iter().cloned().chain(self.body(&side, &rows, limit)).chain(self.foot(&side, &rows, columns, detail, summary)).collect();
                        let fits = frame_rows(&all, columns) <= most;
                        if fits || limit == 1 { return (all, fits) }
                        limit -= 1;
                    }
                };
                let (mut detail, mut fitted) = (self.o.detail, fit(self.o.detail, self.o.summary));
                if !fitted.1 && detail { detail = false; fitted = fit(false, self.o.summary) }
                if !fitted.1 && self.o.summary { fitted = fit(detail, false) }
                out = fitted.0;
            }
        }
        let clear = if self.height > 0 { format!("\x1b[{}A\x1b[J", self.height) } else { String::new() };
        ui::out(&format!("{clear}{}\n", out.join("\n")));
        self.height = frame_rows(&out, columns);
    }
}
/// `searchMultiselect`: the positions chosen, or what `same` calls them, in the order they were.
pub fn search(o: Search) -> Option<Vec<usize>> {
    let mut keys = Keys::new(Duration::from_millis(500));
    let mut l = List { on: o.initial.clone(), o, query: String::new(), at: 0, collapsed: vec![], height: 0, wrong: false };
    if keys.ended() { l.draw(State::Cancel); return None }
    l.draw(State::Active);
    loop {
        let k = match keys.next() { Event::Key(k) => k, Event::Resized => continue, Event::End => { l.draw(State::Cancel); return None } };
        let rows = l.rows();
        let row = rows.get(l.at.wrapping_sub(l.all_row()));
        l.wrong = k.name == "return" && l.o.required && l.on.is_empty() && l.locked().is_none();
        match k.name.as_str() {
            "return" => {
                if l.wrong { l.draw(State::Error); continue }
                l.draw(State::Submit);
                return Some(l.on);
            }
            "escape" => { l.draw(State::Cancel); return None }
            "c" if k.ctrl => { l.draw(State::Cancel); return None }
            "up" => l.at = l.at.saturating_sub(1),
            "p" if k.ctrl => l.at = l.at.saturating_sub(1),
            "down" => l.at = (l.at + 1).min((rows.len() + l.all_row()).saturating_sub(1)),
            "n" if k.ctrl => l.at = (l.at + 1).min((rows.len() + l.all_row()).saturating_sub(1)),
            "right" if l.folds() => { let Some(Row::Group { name, collapsed: true, .. }) = row else { continue }; l.collapsed.retain(|c| c != name) }
            "left" if l.folds() => {
                let group = match row { Some(Row::Group { name, .. }) => Some(name.clone()), Some(Row::Item(i)) => l.o.items[*i].group.clone(), None => None };
                let Some(group) = group.filter(|g| !g.is_empty()) else { continue };
                if !l.collapsed.contains(&group) { l.collapsed.push(group.clone()) }
                l.at = l.rows().iter().position(|r| matches!(r, Row::Group { name, .. } if *name == group)).unwrap_or(0) + l.all_row();
            }
            "space" => match row {
                _ if l.all_row() == 1 && l.at == 0 => { let every: Vec<usize> = (0..l.o.items.len()).collect(); l.flip(&every) }
                Some(Row::Group { items, .. }) => l.flip(items),
                Some(Row::Item(i)) => l.flip(&[*i]),
                None => {}
            },
            "a" if k.ctrl => { let every: Vec<usize> = l.hits(&l.o.items).iter().map(|h| h.0).collect(); l.flip(&every) }
            "backspace" => { l.query.pop(); l.at = 0 }
            _ if l.o.searchable && !k.ctrl && !k.meta && !k.seq.is_empty() && !k.seq.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) => { l.query.push_str(&k.seq); l.at = 0 }
            _ => continue,
        }
        l.draw(State::Active);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_fill_two_lines_and_say_there_is_more() {
        assert_eq!(detail_lines("one two  three four", 8, 2), ["one two", "three…"]);
        assert_eq!(detail_lines("abcdefghij", 4, 2), ["abcd", "efg…"]);
        assert_eq!(detail_lines("", 4, 2), ["", ""]);
    }
    #[test]
    fn a_long_list_shows_the_part_around_the_cursor() {
        let show = |n, at| window(n, at, 0, 12, &|i, here| if here { format!("[{i}]") } else { i.to_string() });
        assert_eq!(show(3, 1), ["0", "[1]", "2"]);
        assert_eq!(show(20, 10), ["...", "6", "7", "8", "9", "[10]", "11", "..."]);
    }
}
