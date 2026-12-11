//! OpenCode Go's plan limits (its 5-hour, weekly and monthly meters), read from opencode.ai's documented usage endpoint
//! (https://opencode.ai/docs/go/): `GET https://opencode.ai/inference/go/v1/usage` with `Authorization: Bearer <Go
//! API key>`. The OpenCode CLI has no usage command, so this is the only way to know them.
//!
//! The one place coool reads a CLI's credential: the person allowed it, it can be turned off (Settings > Usage), and
//! it stays this narrow:
//! - Only the `opencode-go` entry of OpenCode's own `~/.local/share/opencode/auth.json`, and only its `key` when its
//!   `type` is `api`. No other entry is kept (serde skips them without copying), no other file is opened.
//! - The key lives in a [`GoKey`] (a zeroizing buffer, no `Debug`, `Clone` or `Serialize`), is dropped right after the
//!   one request, and is only ever put in that request's `Authorization` header (marked sensitive).
//! - Only to [`USAGE_URL`]: HTTPS only, no redirect followed (a 3xx is a failure), no proxy (none is taken from the
//!   environment), certificate checks on (ureq's rustls with the webpki roots), a short timeout.
//! - Nothing that leaves here carries it: a [`Failure`] is built from fixed words and the server's status (any text
//!   from the network library or the server has the key removed first).
//!
//! The app decides when (app/src-tauri/src/ladder.rs): only when the person presses refresh or on the Ladder status's
//! refresh cadence, rate-limited, never from a lane or the lane wall.

use crate::usage::UsageWindow;
use serde::Deserialize;
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;
use zeroize::Zeroizing;

/// The only address the key is ever sent to.
pub const USAGE_URL: &str = "https://opencode.ai/inference/go/v1/usage";
/// OpenCode Go's entry in OpenCode's auth file (the provider id `opencode auth login` writes).
pub const PROVIDER_ID: &str = "opencode-go";
/// The whole request (connect, TLS, answer) gives up after this long.
const TIMEOUT: Duration = Duration::from_secs(8);
/// OpenCode's auth file is a few hundred bytes; anything far bigger isn't it.
const AUTH_MAX: u64 = 256 * 1024;
/// The usage answer is a few hundred bytes.
const BODY_MAX: u64 = 64 * 1024;

/// Why the limits couldn't be read. Never carries the key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// OpenCode's auth file isn't there.
    NoAuthFile,
    /// It is there but can't be read as OpenCode's auth file.
    Unreadable,
    /// It has no `opencode-go` entry.
    NoGoEntry,
    /// The `opencode-go` entry isn't an API key (`type` other than `api`, or no key).
    NotApiKey,
    /// opencode.ai answered 401: the key was refused.
    Refused,
    /// opencode.ai answered 403: the key has no Go plan (its own message, clipped).
    NotCovered(String),
    /// opencode.ai answered with a redirect, which is never followed.
    Redirect(u16),
    /// Any other status.
    Status(u16),
    /// The request didn't get an answer (no network, DNS, TLS, timeout).
    Network(String),
    /// An answer that isn't the documented shape.
    Malformed(String),
}

impl Failure {
    /// One plain line for the usage views and `budget` (no key, ever).
    pub fn line(&self) -> String {
        match self {
            Failure::NoAuthFile => "OpenCode's sign-in file isn't there; run `opencode auth login` and choose OpenCode Go".into(),
            Failure::Unreadable => "OpenCode's sign-in file couldn't be read".into(),
            Failure::NoGoEntry => "OpenCode has no OpenCode Go key; run `opencode auth login` and choose OpenCode Go".into(),
            Failure::NotApiKey => "OpenCode's OpenCode Go sign-in isn't an API key; run `opencode auth login` and choose OpenCode Go".into(),
            Failure::Refused => "opencode.ai refused the OpenCode Go key; run `opencode auth login` and sign in to OpenCode Go again".into(),
            Failure::NotCovered(m) if m.is_empty() => "opencode.ai says this key has no OpenCode Go plan".into(),
            Failure::NotCovered(m) => format!("opencode.ai says: {m}"),
            Failure::Redirect(s) => format!("opencode.ai answered with a redirect ({s}), which coool doesn't follow"),
            Failure::Status(s) => format!("opencode.ai answered {s}"),
            Failure::Network(e) => format!("couldn't reach opencode.ai ({e})"),
            Failure::Malformed(why) => format!("opencode.ai's answer isn't the documented shape ({why})"),
        }
    }
}

/// OpenCode Go's API key, only between reading it and sending its one request. Zeroed when dropped; deliberately no
/// `Debug`, `Clone`, `Serialize` or `Display`.
struct GoKey(Zeroizing<String>);

/// OpenCode's auth file: `~/.local/share/opencode/auth.json` (where `opencode auth login` writes it).
pub fn auth_path() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".local").join("share").join("opencode").join("auth.json"))
}

/// Only the `opencode-go` entry is looked at: the others are skipped by serde (borrowed and ignored, never copied).
#[derive(Deserialize)]
struct AuthFile<'a> {
    #[serde(rename = "opencode-go", borrow, default)]
    go: Option<&'a serde_json::value::RawValue>,
}

/// The entry's `type` and `key`; anything else in it (an OAuth entry's tokens) is skipped.
#[derive(Deserialize)]
struct GoEntry {
    #[serde(rename = "type", default)]
    kind: Option<String>,
    #[serde(default)]
    key: Option<Zeroizing<String>>,
}

/// The `opencode-go` API key from OpenCode's auth file at `path`.
fn read_key(path: &Path) -> Result<GoKey, Failure> {
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Failure::NoAuthFile),
        Err(_) => return Err(Failure::Unreadable),
    };
    let mut buf = Zeroizing::new(Vec::new());
    file.take(AUTH_MAX + 1).read_to_end(&mut buf).map_err(|_| Failure::Unreadable)?;
    if buf.len() as u64 > AUTH_MAX {
        return Err(Failure::Unreadable);
    }
    let auth: AuthFile = serde_json::from_slice(&buf).map_err(|_| Failure::Unreadable)?;
    let raw = auth.go.ok_or(Failure::NoGoEntry)?;
    let entry: GoEntry = serde_json::from_str(raw.get()).map_err(|_| Failure::NotApiKey)?;
    match (entry.kind.as_deref(), entry.key) {
        (Some("api"), Some(k)) if !k.trim().is_empty() && k.bytes().all(|b| b.is_ascii_graphic()) => Ok(GoKey(k)),
        _ => Err(Failure::NotApiKey),
    }
}

/// `s` without the key (for any text that came from the network library or the server), on one line, clipped.
fn clean(s: &str, key: &GoKey) -> String {
    let s = if key.0.is_empty() { s.to_string() } else { s.replace(key.0.as_str(), "[redacted]") };
    let one: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let one = one.trim();
    match one.char_indices().nth(160) {
        Some((i, _)) => format!("{}…", &one[..i]),
        None => one.to_string(),
    }
}

/// The one request: GET `url` with the key as the Bearer header. `https_only` is false only in the tests' local server.
fn fetch_at(url: &str, key: &GoKey, https_only: bool) -> Result<String, Failure> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(https_only)
        // A 3xx comes back as itself: the key is never sent on to another address.
        .max_redirects(0)
        // No proxy from the environment (or anywhere).
        .proxy(None)
        // ureq's default TLS: rustls, the webpki roots, certificate and host name checked.
        .tls_config(ureq::tls::TlsConfig::builder().build())
        .timeout_global(Some(TIMEOUT))
        .http_status_as_error(false)
        .user_agent("coool")
        .build()
        .into();
    let mut auth = {
        let v = Zeroizing::new(format!("Bearer {}", key.0.as_str()));
        ureq::http::HeaderValue::from_str(&v).map_err(|_| Failure::NotApiKey)?
    };
    auth.set_sensitive(true);
    let mut resp = agent.get(url).header(ureq::http::header::AUTHORIZATION, auth).header("Accept", "application/json").call().map_err(|e| Failure::Network(clean(&e.to_string(), key)))?;
    let status = resp.status().as_u16();
    let body = resp.body_mut().with_config().limit(BODY_MAX).read_to_string();
    match status {
        200 => body.map_err(|e| Failure::Network(clean(&e.to_string(), key))),
        300..=399 => Err(Failure::Redirect(status)),
        401 => Err(Failure::Refused),
        403 => {
            let msg = body.ok().and_then(|b| serde_json::from_str::<Value>(&b).ok()).and_then(|v| v.pointer("/error/message").and_then(Value::as_str).map(|m| clean(m, key))).unwrap_or_default();
            Err(Failure::NotCovered(msg))
        }
        s => Err(Failure::Status(s)),
    }
}

/// The meters as the docs name them: (field, label, kind, length in minutes). The monthly one follows the billing
/// cycle; 30 days stands in for its length.
const METERS: &[(&str, &str, &str, u64)] = &[("rolling", "5-hour", "session", 300), ("weekly", "Weekly", "weekly", 7 * 24 * 60), ("monthly", "Monthly", "monthly", 30 * 24 * 60)];

/// The usage answer as windows: `{"usage": {"rolling"|"weekly"|"monthly": {"status", "percent", "resetsAt"}}}` (the
/// meters may also sit at the top level). `status` is documented as `ok` or `rate-limited` (used up): a rate-limited
/// meter counts as 100% used whatever its percent; any other status is kept and shown as the server's word. A meter
/// without a 0-100 percent or a readable reset time, or no meter at all, is not the documented shape.
pub fn parse_usage(body: &str, now_ms: u64) -> Result<Vec<UsageWindow>, Failure> {
    let v: Value = serde_json::from_str(body.trim()).map_err(|_| Failure::Malformed("not JSON".into()))?;
    let meters = match v.get("usage") {
        Some(u) if u.is_object() => u,
        _ => &v,
    };
    let mut out = Vec::new();
    for (field, label, kind, minutes) in METERS {
        let Some(m) = meters.get(*field) else { continue };
        let Some(percent) = m.get("percent").and_then(Value::as_f64).filter(|p| (0.0..=100.0).contains(p)) else {
            return Err(Failure::Malformed(format!("{field} has no 0-100 percent")));
        };
        let Some(resets) = m.get("resetsAt").and_then(Value::as_str).and_then(crate::util::parse_rfc3339_ms) else {
            return Err(Failure::Malformed(format!("{field} has no reset time")));
        };
        let status: Option<String> = m.get("status").and_then(Value::as_str).map(|s| s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(40).collect());
        let (used, severity, detail) = match status.as_deref() {
            None => (percent, None, None),
            Some("ok") => (percent, Some("normal".to_string()), None),
            Some("rate-limited") => (100.0, Some("limited".to_string()), Some("Limit reached".to_string())),
            Some(other) => (percent, Some(other.to_string()), Some(format!("opencode.ai says “{other}”"))),
        };
        out.push(UsageWindow {
            id: format!("opencode-go:{field}"),
            label: label.to_string(),
            kind: kind.to_string(),
            used_percent: Some(used),
            resets_ms: Some(resets),
            window_minutes: Some(*minutes),
            model: None,
            severity,
            binding: None,
            as_of_ms: now_ms,
            detail,
        });
    }
    if out.is_empty() {
        return Err(Failure::Malformed("no rolling, weekly or monthly meter".into()));
    }
    Ok(out)
}

/// The windows as of `now_ms`: one whose reset time has passed since the reading has no number any more.
pub fn current(windows: &[UsageWindow], now_ms: u64) -> Vec<UsageWindow> {
    windows
        .iter()
        .map(|w| {
            let mut w = w.clone();
            if w.resets_ms.is_some_and(|r| r <= now_ms) {
                w.used_percent = None;
                w.severity = None;
                w.detail = None;
            }
            w
        })
        .collect()
}

/// Reads the key at `path`, asks `url` once, drops the key, parses the answer.
fn read_limits_at(path: &Path, url: &str, https_only: bool, now_ms: u64) -> Result<Vec<UsageWindow>, Failure> {
    let body = {
        let key = read_key(path)?;
        fetch_at(url, &key, https_only)?
        // `key` is dropped (and zeroed) here, before the answer is even parsed.
    };
    parse_usage(&body, now_ms)
}

/// OpenCode Go's limits now: OpenCode's own auth file, its `opencode-go` key, one request to [`USAGE_URL`].
pub fn read_limits(now_ms: u64) -> Result<Vec<UsageWindow>, Failure> {
    let path = auth_path().ok_or(Failure::NoAuthFile)?;
    read_limits_at(&path, USAGE_URL, true, now_ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;

    /// A made-up key for the tests (never a real one).
    const FAKE: &str = "test-go-key-0123456789abcdefghijklmnopqrstuvwxyz";

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("coool-opencode-go-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn auth(name: &str, body: &str) -> PathBuf {
        let p = dir(name).join("auth.json");
        std::fs::write(&p, body).unwrap();
        p
    }

    fn good_auth(name: &str) -> PathBuf {
        auth(name, &format!(r#"{{"opencode-go":{{"type":"api","key":"{FAKE}"}},"opencode":{{"type":"api","key":"zen-other-key"}}}}"#))
    }

    /// The documented example answer (https://opencode.ai/docs/go/).
    const DOC: &str = r#"{"usage":{
        "rolling": { "status": "ok", "percent": 30, "resetsAt": "2026-11-21T15:00:00.000Z" },
        "weekly": { "status": "rate-limited", "percent": 100, "resetsAt": "2026-11-23T00:00:00.000Z" },
        "monthly": { "status": "ok", "percent": 50, "resetsAt": "2026-12-01T00:00:00.000Z" }
    }}"#;

    /// A one-shot local HTTP server answering `reply` (status line, headers, body) once; sends the request it got.
    fn serve(reply: String) -> (String, mpsc::Receiver<String>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/inference/go/v1/usage", l.local_addr().unwrap());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let Ok((s, _)) = l.accept() else { return };
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut req = String::new();
            loop {
                let mut line = String::new();
                if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                req.push_str(&line);
            }
            let mut s = s;
            let _ = s.write_all(reply.as_bytes());
            let _ = tx.send(req);
        });
        (url, rx)
    }

    fn http(status: &str, extra: &str, body: &str) -> String {
        format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n{body}", body.len())
    }

    const NOW: u64 = 1_763_700_000_000;

    #[test]
    fn parses_the_documented_answer() {
        let w = parse_usage(DOC, NOW).unwrap();
        let rows: Vec<(&str, &str, Option<f64>, Option<&str>)> = w.iter().map(|w| (w.id.as_str(), w.label.as_str(), w.used_percent, w.severity.as_deref())).collect();
        assert_eq!(rows, [("opencode-go:rolling", "5-hour", Some(30.0), Some("normal")), ("opencode-go:weekly", "Weekly", Some(100.0), Some("limited")), ("opencode-go:monthly", "Monthly", Some(50.0), Some("normal"))]);
        assert_eq!(w[0].resets_ms, crate::util::parse_rfc3339_ms("2026-11-21T15:00:00.000Z"));
        assert_eq!(w[0].window_minutes, Some(300));
        assert_eq!(w[1].detail.as_deref(), Some("Limit reached"));
        assert!(w.iter().all(|x| x.as_of_ms == NOW));
    }

    #[test]
    fn status_values_map_honestly() {
        // Rate-limited is used up whatever the percent says; an unknown status is kept and shown as the server's word.
        let w = parse_usage(r#"{"usage":{"rolling":{"status":"rate-limited","percent":97,"resetsAt":"2026-11-21T15:00:00Z"},"weekly":{"status":"paused","percent":10,"resetsAt":"2026-11-23T00:00:00Z"}}}"#, NOW).unwrap();
        assert_eq!((w[0].used_percent, w[0].severity.as_deref()), (Some(100.0), Some("limited")));
        assert_eq!((w[1].used_percent, w[1].severity.as_deref(), w[1].detail.as_deref()), (Some(10.0), Some("paused"), Some("opencode.ai says “paused”")));
        // No status at all: the percent alone; the meters at the top level are read too.
        let w = parse_usage(r#"{"monthly":{"percent":5,"resetsAt":"2026-12-01T00:00:00Z"}}"#, NOW).unwrap();
        assert_eq!((w.len(), w[0].label.as_str(), w[0].severity.clone()), (1, "Monthly", None));
    }

    #[test]
    fn an_answer_of_another_shape_is_refused_with_the_reason() {
        assert_eq!(parse_usage("<html>", NOW), Err(Failure::Malformed("not JSON".into())));
        assert_eq!(parse_usage(r#"{"usage":{}}"#, NOW), Err(Failure::Malformed("no rolling, weekly or monthly meter".into())));
        assert_eq!(parse_usage(r#"{"usage":{"rolling":{"percent":"30%","resetsAt":"2026-11-21T15:00:00Z"}}}"#, NOW), Err(Failure::Malformed("rolling has no 0-100 percent".into())));
        assert_eq!(parse_usage(r#"{"usage":{"weekly":{"percent":130,"resetsAt":"2026-11-21T15:00:00Z"}}}"#, NOW), Err(Failure::Malformed("weekly has no 0-100 percent".into())));
        assert_eq!(parse_usage(r#"{"usage":{"monthly":{"percent":3,"resetsAt":"soon"}}}"#, NOW), Err(Failure::Malformed("monthly has no reset time".into())));
        assert!(Failure::Malformed("not JSON".into()).line().contains("isn't the documented shape (not JSON)"));
    }

    #[test]
    fn a_window_past_its_reset_has_no_number() {
        let w = parse_usage(DOC, NOW).unwrap();
        let after = crate::util::parse_rfc3339_ms("2026-11-22T00:00:00Z").unwrap();
        let c = current(&w, after);
        assert_eq!(c.iter().map(|w| w.used_percent).collect::<Vec<_>>(), [None, Some(100.0), Some(50.0)]);
    }

    #[test]
    fn no_auth_file() {
        let p = dir("none").join("auth.json");
        assert_eq!(read_limits_at(&p, "http://127.0.0.1:9/", false, NOW), Err(Failure::NoAuthFile));
        assert!(Failure::NoAuthFile.line().contains("opencode auth login"));
    }

    #[test]
    fn no_go_entry_and_other_entries_are_never_used() {
        let p = auth("nogo", r#"{"opencode":{"type":"api","key":"zen-key"},"anthropic":{"type":"oauth","access":"a","refresh":"r"}}"#);
        assert_eq!(read_limits_at(&p, "http://127.0.0.1:9/", false, NOW), Err(Failure::NoGoEntry));
        // Not OpenCode's file at all.
        let p = auth("garbage", "not json");
        assert_eq!(read_limits_at(&p, "http://127.0.0.1:9/", false, NOW), Err(Failure::Unreadable));
    }

    #[test]
    fn an_entry_that_isnt_an_api_key() {
        for (name, body) in [
            ("oauth", r#"{"opencode-go":{"type":"oauth","access":"a","refresh":"r","key":"x"}}"#),
            ("nokey", r#"{"opencode-go":{"type":"api"}}"#),
            ("string", r#"{"opencode-go":"just-a-string"}"#),
            ("empty", r#"{"opencode-go":{"type":"api","key":"  "}}"#),
        ] {
            let p = auth(name, body);
            assert_eq!(read_limits_at(&p, "http://127.0.0.1:9/", false, NOW), Err(Failure::NotApiKey), "{name}");
        }
    }

    #[test]
    fn sends_only_the_go_key_as_bearer_and_reads_the_answer() {
        let (url, rx) = serve(http("200 OK", "", DOC));
        let w = read_limits_at(&good_auth("ok"), &url, false, NOW).unwrap();
        assert_eq!(w.len(), 3);
        let req = rx.recv().unwrap();
        assert!(req.starts_with("GET /inference/go/v1/usage HTTP/1.1\r\n"), "{req}");
        assert!(req.lines().any(|l| l.eq_ignore_ascii_case(&format!("authorization: Bearer {FAKE}"))), "{req}");
        assert!(!req.contains("zen-other-key"), "never the other entry's key");
    }

    #[test]
    fn a_401_says_the_key_was_refused() {
        let (url, _rx) = serve(http("401 Unauthorized", "", r#"{"type":"error"}"#));
        let e = read_limits_at(&good_auth("401"), &url, false, NOW).unwrap_err();
        assert_eq!(e, Failure::Refused);
        assert!(e.line().contains("refused") && e.line().contains("opencode auth login"));
    }

    #[test]
    fn a_403_gives_the_servers_reason_without_the_key() {
        let body = format!(r#"{{"type":"error","error":{{"type":"EntitlementError","message":"OpenCode Go subscription required for {FAKE}."}}}}"#);
        let (url, _rx) = serve(http("403 Forbidden", "", &body));
        let e = read_limits_at(&good_auth("403"), &url, false, NOW).unwrap_err();
        assert_eq!(e, Failure::NotCovered("OpenCode Go subscription required for [redacted].".into()));
        assert!(!e.line().contains(FAKE));
    }

    #[test]
    fn a_network_error_never_carries_the_key() {
        // A port nothing listens on.
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/inference/go/v1/usage", l.local_addr().unwrap());
        drop(l);
        let e = read_limits_at(&good_auth("net"), &url, false, NOW).unwrap_err();
        assert!(matches!(e, Failure::Network(_)), "{e:?}");
        assert!(!format!("{e:?}").contains(FAKE) && !e.line().contains(FAKE));
    }

    #[test]
    fn malformed_json_falls_back_with_the_reason() {
        let (url, _rx) = serve(http("200 OK", "", "{\"usage\": [1, 2"));
        assert_eq!(read_limits_at(&good_auth("bad"), &url, false, NOW), Err(Failure::Malformed("not JSON".into())));
    }

    #[test]
    fn a_redirect_is_never_followed() {
        // Where the redirect points: it must never be asked anything.
        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        other.set_nonblocking(true).unwrap();
        let to = format!("http://{}/steal", other.local_addr().unwrap());
        let (url, _rx) = serve(http("302 Found", &format!("Location: {to}\r\n"), ""));
        let e = read_limits_at(&good_auth("302"), &url, false, NOW).unwrap_err();
        assert_eq!(e, Failure::Redirect(302));
        std::thread::sleep(Duration::from_millis(200));
        assert!(other.accept().is_err(), "the redirect's target was contacted");
    }

    #[test]
    fn https_only_in_the_app() {
        // The app's request refuses plain http even if the address were ever changed.
        let (url, _rx) = serve(http("200 OK", "", DOC));
        let e = read_limits_at(&good_auth("https"), &url, true, NOW).unwrap_err();
        assert!(matches!(e, Failure::Network(_)), "{e:?}");
        assert!(USAGE_URL.starts_with("https://opencode.ai/"));
    }

    /// The real request with the owner's real key: prints only the meters' names, percents and reset times.
    /// `cargo test -p coool-core real_opencode_go_usage -- --ignored --nocapture`
    #[test]
    #[ignore = "reads the real OpenCode Go key and asks opencode.ai"]
    fn real_opencode_go_usage() {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
        match read_limits(now) {
            Ok(ws) => {
                for w in ws {
                    let r = w.resets_ms.unwrap_or(0);
                    println!("{} ({}): {:?}% used, status {:?}, resets at {r} ms ({})", w.label, w.id, w.used_percent, w.severity, crate::ladder::budget::until(now, r));
                }
            }
            Err(e) => println!("couldn't read the limits: {}", e.line()),
        }
    }
}
