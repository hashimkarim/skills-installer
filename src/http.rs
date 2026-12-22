//! HTTP GET as `fetch` does it: up to 20 redirects followed, and credentials
//! dropped for good at the first one that leaves the origin they were for.

use std::time::{Duration, Instant};

use url::Url;

use crate::fs::text_of;

pub struct Response { pub status: u16, headers: Vec<(String, String)>, pub body: Vec<u8>, /** Where the answer came from, after redirects. */ pub url: String }
impl Response {
    pub fn ok(&self) -> bool { (200..300).contains(&self.status) }
    pub fn header(&self, name: &str) -> Option<&str> { self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()) }
    /// The body as text, without a byte order mark.
    pub fn text(&self) -> String { let t = text_of(self.body.clone()); t.strip_prefix('\u{feff}').map_or(t.clone(), String::from) }
}
/// Why there was no answer.
#[derive(Debug, PartialEq)]
pub enum Failed { Unreachable, TooLarge }

pub struct Ask<'a> {
    pub accept: &'a str,
    pub token: Option<&'a str>,
    pub limit: Duration,
    /// More than this many bytes of body is refused.
    pub max: u64,
    /// Sends a public address somewhere else, for tests.
    pub route: &'a dyn Fn(&Url) -> Url,
}

pub fn get(url: &str, ask: &Ask) -> Result<Response, Failed> {
    let start = Instant::now();
    let mut at = Url::parse(url).map_err(|_| Failed::Unreachable)?;
    let mut token = ask.token;
    for _ in 0..=20 {
        if !matches!(at.scheme(), "http" | "https") { return Err(Failed::Unreachable) }
        let left = ask.limit.checked_sub(start.elapsed()).filter(|d| !d.is_zero()).ok_or(Failed::Unreachable)?;
        let agent: ureq::Agent = ureq::Agent::config_builder().max_redirects(0).http_status_as_error(false).proxy(None).timeout_global(Some(left)).user_agent("skill-stack").build().into();
        let to = (ask.route)(&at);
        let mut req = agent.get(to.as_str()).header("accept", ask.accept);
        if let Some(t) = token { req = req.header("authorization", format!("Bearer {t}")) }
        let mut res = req.call().map_err(|_| Failed::Unreachable)?;
        let status = res.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) && let Some(next) = res.headers().get("location").and_then(|l| l.to_str().ok()) {
            let next = to.join(next).map_err(|_| Failed::Unreachable)?;
            if next.origin() != to.origin() && next.origin() != at.origin() { token = None }
            at = next;
            continue;
        }
        let headers = res.headers().iter().map(|(k, v)| (k.as_str().to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned())).collect();
        let body = res.body_mut().with_config().limit(ask.max).read_to_vec().map_err(|e| if matches!(e, ureq::Error::BodyExceedsLimit(_)) { Failed::TooLarge } else { Failed::Unreachable })?;
        return Ok(Response { status, headers, body, url: at.to_string() });
    }
    Err(Failed::Unreachable)
}
