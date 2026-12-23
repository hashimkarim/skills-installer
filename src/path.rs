//! `node:path` for this platform, on strings: `join` normalises, and
//! `relative` and `resolve` work on the text alone.

pub const WIN: bool = cfg!(windows);
pub const SEP: &str = if WIN { "\\" } else { "/" };

fn is_sep(c: char) -> bool { c == '/' || (WIN && c == '\\') }

/// The root a path starts with (`/`, `C:\`, `C:`, `\\host\share\`), and the rest.
fn split_root(p: &str) -> (String, &str) {
    if !WIN { return if p.starts_with('/') { ("/".into(), p.trim_start_matches('/')) } else { (String::new(), p) } }
    let b = p.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        let rest = &p[2..];
        let cut = rest.trim_start_matches(is_sep);
        return (format!("{}{}", &p[..2], if cut.len() < rest.len() { "\\" } else { "" }), cut);
    }
    if b.len() > 2 && is_sep(b[0] as char) && is_sep(b[1] as char) {
        let mut parts = p[2..].splitn(3, is_sep);
        if let (Some(host), Some(share)) = (parts.next(), parts.next()) && !host.is_empty() && !share.is_empty() {
            return (format!("\\\\{host}\\{share}\\"), parts.next().unwrap_or("").trim_start_matches(is_sep));
        }
    }
    let cut = p.trim_start_matches(is_sep);
    (if cut.len() < p.len() { "\\".into() } else { String::new() }, cut)
}

pub fn is_absolute(p: &str) -> bool { split_root(p).0.ends_with(SEP) }

pub fn normalize(p: &str) -> String {
    if p.is_empty() { return ".".into() }
    let (root, rest) = split_root(p);
    let absolute = root.ends_with(SEP);
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split(is_sep) {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|l| *l != "..") => { parts.pop(); }
            ".." if absolute => {}
            part => parts.push(part),
        }
    }
    let body = parts.join(SEP);
    let tail = if rest.ends_with(is_sep) && !body.is_empty() { SEP } else { "" };
    if root.is_empty() && body.is_empty() { return if rest.ends_with(is_sep) { format!(".{SEP}") } else { ".".into() } }
    format!("{root}{body}{tail}")
}

pub fn join(parts: &[&str]) -> String {
    let all: Vec<&str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
    if all.is_empty() { ".".into() } else { normalize(&all.join(SEP)) }
}
/// `join(a, b, …)`.
#[macro_export]
macro_rules! join { ($($p:expr),+ $(,)?) => { $crate::path::join(&[$(AsRef::<str>::as_ref(&$p)),+]) } }

pub fn dirname(p: &str) -> String {
    let (root, rest) = split_root(p);
    let rest = rest.trim_end_matches(is_sep);
    match rest.rfind(is_sep) {
        Some(i) => format!("{root}{}", rest[..i].trim_end_matches(is_sep)),
        None if root.is_empty() => ".".into(),
        None => root,
    }
}

pub fn basename(p: &str) -> String {
    let rest = split_root(p).1.trim_end_matches(is_sep);
    rest[rest.rfind(is_sep).map_or(0, |i| i + 1)..].into()
}

pub fn resolve(parts: &[&str]) -> String {
    let mut at = String::new();
    for p in parts.iter().rev().filter(|p| !p.is_empty()) {
        at = if at.is_empty() { (*p).into() } else { format!("{p}{SEP}{at}") };
        if is_absolute(&at) { break }
    }
    if !is_absolute(&at) {
        let cwd = std::env::current_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
        at = format!("{cwd}{SEP}{at}");
    }
    // A Windows path from the root of no drive is on the one we are on.
    if WIN && split_root(&at).0 == SEP { at = format!("{}{at}", std::env::current_dir().map(|d| split_root(&d.to_string_lossy()).0.trim_end_matches(is_sep).to_string()).unwrap_or_default()) }
    let n = normalize(&at);
    let root = split_root(&n).0;
    if n.len() > root.len() { n.trim_end_matches(is_sep).into() } else { n }
}

pub fn relative(from: &str, to: &str) -> String {
    let (from, to) = (resolve(&[from]), resolve(&[to]));
    let same = |a: &str, b: &str| if WIN { a.to_lowercase() == b.to_lowercase() } else { a == b };
    let ((ra, a), (rb, b)) = (split_root(&from), split_root(&to));
    if !same(&ra, &rb) { return to }
    let split = |p: &str| p.split(is_sep).filter(|x| !x.is_empty()).map(String::from).collect::<Vec<_>>();
    let (a, b) = (split(a), split(b));
    let shared = a.iter().zip(&b).take_while(|(x, y)| same(x, y)).count();
    let mut out = vec!["..".to_string(); a.len() - shared];
    out.extend_from_slice(&b[shared..]);
    out.join(SEP)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn paths_read_as_node_path_does() {
        assert_eq!(join(&["/a", "./b//c/", "../d"]), "/a/b/d");
        assert_eq!(join(&["/a", "b/"]), "/a/b/");
        assert_eq!(join(&["", ""]), ".");
        assert_eq!(join(&["/", "..", "x"]), "/x");
        assert_eq!(join(&["..", "../x"]), "../../x");
        assert_eq!([dirname("/a/b/"), dirname("/a"), dirname("a"), dirname("/"), dirname("/a//b")], ["/a", "/", ".", "/", "/a"]);
        assert_eq!([basename("/a/b/"), basename("b"), basename("/")], ["b", "b", ""]);
        assert_eq!(resolve(&["/a/b", "../c/"]), "/a/c");
        assert_eq!(resolve(&["/a", "/b"]), "/b");
        assert_eq!(relative("/a/b", "/a/c/d"), "../c/d");
        assert_eq!(relative("/a", "/a/"), "");
        assert_eq!(relative("/", "/a"), "a");
    }
}
