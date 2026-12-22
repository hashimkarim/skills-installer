//! Command lines read as the tool reads them: Node's `parseArgs` in its loose
//! mode, then the rules `parseCliArgs` adds.

use crate::coded;
use crate::fs::Error;

#[derive(Clone, Copy, PartialEq)]
pub enum Takes {
    Nothing,
    /// A value; `--x a --x b` gives both.
    One(&'static str),
    /// A value given at most once.
    Single(&'static str),
    /// Every word up to the next option.
    List(&'static str),
}
pub struct Opt { pub name: &'static str, pub short: Option<char>, pub takes: Takes }
pub const fn flag(name: &'static str) -> Opt { Opt { name, short: None, takes: Takes::Nothing } }
pub const fn flag_s(name: &'static str, short: char) -> Opt { Opt { name, short: Some(short), takes: Takes::Nothing } }
pub const fn opt(name: &'static str, takes: Takes) -> Opt { Opt { name, short: None, takes } }
pub const fn opt_s(name: &'static str, short: char, takes: Takes) -> Opt { Opt { name, short: Some(short), takes } }

#[derive(Default)]
pub struct Parsed { flags: Vec<&'static str>, values: Vec<(&'static str, Vec<String>)>, pub words: Vec<String>, pub unknown: Vec<String>, pub errors: Vec<Error> }
impl Parsed {
    pub fn has(&self, name: &str) -> bool { self.flags.contains(&name) }
    /// Every value given, or None when the option wasn't.
    pub fn list(&self, name: &str) -> Option<Vec<String>> { self.values.iter().find(|(n, _)| *n == name).map(|(_, v)| v.clone()) }
    pub fn last(&self, name: &str) -> Option<String> { self.list(name).and_then(|v| v.last().cloned()) }
    /// `values.a ? true : values.b ? false : undefined`.
    pub fn either(&self, yes: &str, no: &str) -> Option<bool> { if self.has(yes) { Some(true) } else if self.has(no) { Some(false) } else { None } }
    /// Fails with the first thing wrong.
    pub fn check(self) -> Result<Self, Error> { match self.errors.first() { Some(e) => Err(e.clone()), None => Ok(self) } }
}

enum Token { Word(String), Option { name: String, raw: String, value: Option<String>, inline: bool } }

fn tokens(args: &[String], find: &dyn Fn(&str) -> Option<bool>, long: &dyn Fn(char) -> String) -> Vec<Token> {
    let mut out = Vec::new();
    let mut left: std::collections::VecDeque<String> = args.iter().cloned().collect();
    let is_string = |n: &str| find(n) == Some(true);
    while let Some(a) = left.pop_front() {
        let c: Vec<char> = a.chars().collect();
        if a == "--" { out.extend(left.drain(..).map(Token::Word)); break }
        let dash = c.first() == Some(&'-');
        if dash && c.len() == 2 {
            let name = long(c[1]);
            let value = if is_string(&name) { left.pop_front() } else { None };
            out.push(Token::Option { name, raw: a, value, inline: false });
        } else if dash && c.len() > 2 && c[1] != '-' {
            if is_string(&long(c[1])) { out.push(Token::Option { name: long(c[1]), raw: format!("-{}", c[1]), value: Some(c[2..].iter().collect()), inline: true }); continue }
            // `-gy` is `-g -y`; an option with a value takes the rest.
            let mut each = Vec::new();
            for i in 1..c.len() {
                if !is_string(&long(c[i])) || i == c.len() - 1 { each.push(format!("-{}", c[i])) } else { each.push(format!("-{}", c[i..].iter().collect::<String>())); break }
            }
            for e in each.into_iter().rev() { left.push_front(e) }
        } else if a.starts_with("--") {
            match a[2..].char_indices().skip(1).find(|(_, ch)| *ch == '=') {
                Some((i, _)) => out.push(Token::Option { name: a[2..2 + i].into(), raw: a[..2 + i].into(), value: Some(a[3 + i..].into()), inline: true }),
                None => { let name = a[2..].to_string(); let value = if is_string(&name) { left.pop_front() } else { None }; out.push(Token::Option { name, raw: a, value, inline: false }) }
            }
        } else { out.push(Token::Word(a)) }
    }
    out
}

/// `parseCliArgs`. `loose`: options it doesn't know are listed, not errors.
pub fn parse(args: &[String], spec: &[Opt], loose: bool) -> Parsed {
    let find = |n: &str| spec.iter().find(|o| o.name == n);
    let kind = |n: &str| if matches!(n, "color" | "no-color") && find(n).is_none() { Some(false) } else { find(n).map(|o| o.takes != Takes::Nothing) };
    let long = |c: char| spec.iter().find(|o| o.short == Some(c)).map_or_else(|| c.to_string(), |o| o.name.into());
    let mut p = Parsed::default();
    let mut doubled: Vec<&str> = Vec::new();
    let mut it = tokens(args, &kind, &long).into_iter().peekable();
    while let Some(t) = it.next() {
        let (name, raw, value, inline) = match t { Token::Word(w) => { if !w.is_empty() { p.words.push(w) } continue } Token::Option { name, raw, value, inline } => (name, raw, value, inline) };
        let Some(o) = find(&name) else {
            if kind(&name).is_none() { p.unknown.push(raw.clone()); if !loose { p.errors.push(coded!(SKILLS_UNKNOWN_OPTION, "Unknown option: {raw}")) } }
            else if value.is_some() { p.errors.push(coded!(SKILLS_OPTION_TAKES_NO_VALUE, "{raw} does not take a value")) }
            continue;
        };
        let what = match o.takes {
            Takes::Nothing => { if value.is_some() { p.errors.push(coded!(SKILLS_OPTION_TAKES_NO_VALUE, "{raw} does not take a value")) } else { p.flags.push(o.name) } continue }
            Takes::One(w) | Takes::Single(w) | Takes::List(w) => w,
        };
        let value = if inline && !raw.starts_with("--") { value.map(|v| v.strip_prefix('=').map_or(v.clone(), String::from)) } else { value };
        let Some(value) = value.filter(|v| !v.is_empty() && (inline || !v.starts_with('-'))) else { p.errors.push(coded!(SKILLS_OPTION_REQUIRES_VALUE, "{raw} requires {what}")); continue };
        let at = p.values.iter().position(|(n, _)| *n == o.name);
        if matches!(o.takes, Takes::Single(_)) && at.is_some() {
            if !doubled.contains(&o.name) { doubled.push(o.name); p.errors.push(coded!(SKILLS_DUPLICATE_OPTION, "Only one --{} value can be provided", o.name)) }
            continue;
        }
        let at = at.unwrap_or_else(|| { p.values.push((o.name, vec![])); p.values.len() - 1 });
        p.values[at].1.push(value);
        if matches!(o.takes, Takes::List(_)) && !inline {
            while let Some(Token::Word(w)) = it.next_if(|t| matches!(t, Token::Word(_))) { if !w.is_empty() { p.values[at].1.push(w) } }
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: [Opt; 5] = [flag_s("global", 'g'), flag_s("yes", 'y'), opt_s("skill", 's', Takes::List("a skill name")), opt("rename", Takes::One("a skill name")), opt("owner", Takes::Single("an owner"))];
    fn read(line: &str) -> Parsed { parse(&line.split(' ').map(String::from).collect::<Vec<_>>(), &SPEC, false) }

    #[test]
    fn options_lists_and_words_come_apart() {
        let p = read("o/r -gy -s a b --rename=c -sd -- -z");
        assert!(p.has("global") && p.has("yes") && p.errors.is_empty());
        assert_eq!((p.words.join(" "), p.list("skill").unwrap(), p.last("rename").unwrap()), ("o/r -z".into(), vec!["a".into(), "b".into(), "d".into()], "c".into()));
    }
    #[test]
    fn what_is_wrong_is_said_in_order() {
        let said: Vec<String> = read("--nope --yes=1 -s -y --owner a --owner b --owner c --no-color").errors.into_iter().map(|e| e.msg).collect();
        assert_eq!(said, ["Unknown option: --nope", "--yes does not take a value", "-s requires a skill name", "Only one --owner value can be provided"]);
    }
}
