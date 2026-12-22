//! The shapes of names that go into URLs, checked before they do.

fn plain(s: &str) -> bool { !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b)) }
/// A full lowercase commit.
pub fn commit(s: &str) -> bool { s.len() == 40 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) }
/// `isCommitSha`: a full commit in either case.
pub fn sha(s: &str) -> bool { s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()) }
/// `owner/name`, each a real path segment.
pub fn repo(s: &str) -> bool { s.split_once('/').is_some_and(|(a, b)| [a, b].iter().all(|p| plain(p) && *p != "." && *p != "..")) }
/// `GITHUB_FULL_NAME`: the repos the tool asks GitHub's API about. An owner has no `_` or `.`.
pub fn api_repo(s: &str) -> bool { repo(s) && s.split_once('/').is_some_and(|(o, _)| !o.contains(['_', '.'])) }

/// A pattern compiled once, where it is used.
#[macro_export]
macro_rules! re {
    ($p:expr) => {{
        static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new($p).expect("fixed pattern"));
        &*RE
    }};
}
