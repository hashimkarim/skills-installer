//! The shapes of names that go into URLs, checked before they do.

fn plain(s: &str) -> bool { !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b)) }
/// A full lowercase commit.
pub fn commit(s: &str) -> bool { s.len() == 40 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) }
/// `owner/name`, each a real path segment.
pub fn repo(s: &str) -> bool { s.split_once('/').is_some_and(|(a, b)| [a, b].iter().all(|p| plain(p) && *p != "." && *p != "..")) }
