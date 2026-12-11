//! A Codex thread's history across its rollout files. Every reader of a Codex rollout goes through here.
//!
//! codex-cli 0.177 (seen on real files): `thread/revert` and `thread/fork` leave the earlier rollout as it is and
//! write a new file whose first line, its `session_meta`, names where its history starts:
//!
//! ```text
//! rollout-<ts>-<thread>.jsonl                 the thread as started
//! rollout-<ts>-<thread>_<segment>.jsonl       after a revert: same `id`, and
//!     "history_base": {"thread_id": "<thread or an earlier segment>", "end_ordinal_exclusive": 45, "end_byte_offset": 143737}
//! rollout-<ts>-<fork>.jsonl                   a fork: a new `id`, `forked_from_id`, and a `history_base` into the
//!                                              source's file that holds the fork point
//! ```
//!
//! `history_base.thread_id` names a file by the last id in its name (a thread id, or a segment id after `_`); its
//! bytes before `end_byte_offset` are the history (whole lines; a revert's dropped turns all lie after it), and a
//! base can have a base of its own. A plain resume writes no new file.
//!
//! The logical transcript of a rollout is its [`Head`] (one `session_meta`, then every base's prefix, oldest first,
//! without their `session_meta` lines) followed by the file's own lines after its own `session_meta`. For a rollout
//! without a `history_base` it is the file itself. A thread is shown by its newest file ([`superseded`]).

use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

/// How many bases deep a history is followed (each revert or fork adds one).
const MAX_DEPTH: usize = 256;
/// A `session_meta` line is read up to this size (they carry the base instructions: some 20 KB).
const META_MAX: u64 = 4 << 20;

/// The beginning of a rollout's logical transcript, when the file continues an earlier one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Head {
    /// The thread's `session_meta` (the first file's for a revert, so the thread keeps its start; the file's own
    /// for a fork), then the bases' lines.
    pub bytes: Vec<u8>,
    /// Where the file's own lines start (after its own `session_meta`).
    pub own_from: u64,
    /// What couldn't be read (a base file missing or shorter than the offset): what is there is shown.
    pub notes: Vec<String>,
}

fn uuid_like(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36 && b.iter().enumerate().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { *c == b'-' } else { c.is_ascii_hexdigit() })
}

/// `rollout-<ts>-<thread>.jsonl` -> (thread, None); `rollout-<ts>-<thread>_<segment>.jsonl` -> (thread, Some(segment)).
pub fn ids(path: &Path) -> Option<(String, Option<String>)> {
    let stem = path.file_stem()?.to_str()?;
    if let Some((a, seg)) = stem.rsplit_once('_')
        && uuid_like(seg)
    {
        let t = a.get(a.len().checked_sub(36)?..)?;
        return uuid_like(t).then(|| (t.to_string(), Some(seg.to_string())));
    }
    let t = stem.get(stem.len().checked_sub(36)?..)?;
    uuid_like(t).then(|| (t.to_string(), None))
}

/// The thread id a rollout's name gives (the thread's, also for a segment).
pub fn thread_of(path: &Path) -> Option<String> {
    ids(path).map(|(t, _)| t)
}

/// Order of a thread's files: the first one, then its segments by id (UUIDv7: time ordered).
fn order(path: &Path) -> (bool, String) {
    match ids(path) {
        Some((_, Some(s))) => (true, s),
        _ => (false, String::new()),
    }
}

/// The files of `paths` that a newer file of the same thread replaces (its history goes on there).
pub fn superseded<'a>(paths: impl IntoIterator<Item = &'a PathBuf>) -> HashSet<PathBuf> {
    let mut newest: HashMap<String, &PathBuf> = HashMap::new();
    let mut all = Vec::new();
    for p in paths {
        let Some(t) = thread_of(p) else { continue };
        all.push((t.clone(), p));
        match newest.get(&t) {
            Some(q) if order(q) >= order(p) => {}
            _ => {
                newest.insert(t, p);
            }
        }
    }
    all.into_iter().filter(|(t, p)| newest.get(t).is_some_and(|n| n != p)).map(|(_, p)| p.clone()).collect()
}

/// Of these files of one thread, the newest.
pub fn newest<'a>(paths: impl IntoIterator<Item = &'a PathBuf>) -> Option<&'a PathBuf> {
    paths.into_iter().max_by_key(|p| order(p))
}

/// The file's first line (complete), its length with the newline.
fn first_line(path: &Path) -> Option<(Vec<u8>, u64)> {
    let f = File::open(path).ok()?;
    let mut line = Vec::new();
    BufReader::new(f).take(META_MAX).read_until(b'\n', &mut line).ok()?;
    if line.last() != Some(&b'\n') {
        return None;
    }
    let n = line.len() as u64;
    line.pop();
    Some((line, n))
}

fn meta(line: &[u8]) -> Option<Value> {
    let v: Value = serde_json::from_slice(line).ok()?;
    (v["type"] == "session_meta").then_some(v)
}

/// A file named for `id` (a thread or a segment), looked for next to `near`, then in every day folder of the
/// sessions folder it is in, then in `archived_sessions`.
fn find_store(near: &Path, id: &str) -> Option<PathBuf> {
    static FOUND: LazyLock<Mutex<HashMap<(PathBuf, String), PathBuf>>> = LazyLock::new(Mutex::default);
    let named = |p: &Path| {
        let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        n.starts_with("rollout-") && n.strip_suffix(".jsonl").is_some_and(|s| s.ends_with(&format!("-{id}")) || s.ends_with(&format!("_{id}")))
    };
    let dir = near.parent()?.to_path_buf();
    let key = (dir.clone(), id.to_string());
    if let Some(p) = FOUND.lock().unwrap().get(&key).filter(|p| p.is_file()) {
        return Some(p.clone());
    }
    let in_dir = |d: &Path| -> Option<PathBuf> { std::fs::read_dir(d).ok()?.flatten().map(|e| e.path()).find(|p| named(p)) };
    let sub = |p: &Path| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(p).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default();
        v.sort();
        v.reverse();
        v
    };
    let found = in_dir(&dir).or_else(|| {
        // sessions/YYYY/MM/DD/<file> or archived_sessions/<file>: the folder above both.
        let root = dir.ancestors().find(|a| a.file_name().is_some_and(|n| n == "sessions" || n == "archived_sessions"))?.parent()?.to_path_buf();
        for y in sub(&root.join("sessions")) {
            for m in sub(&y) {
                for d in sub(&m) {
                    if d != dir
                        && let Some(p) = in_dir(&d)
                    {
                        return Some(p);
                    }
                }
            }
        }
        in_dir(&root.join("archived_sessions")).filter(|_| dir != root.join("archived_sessions"))
    })?;
    FOUND.lock().unwrap().insert(key, found.clone());
    Some(found)
}

/// The base a `session_meta` names: (store id, end byte offset).
fn base_of(v: &Value) -> Option<(String, u64)> {
    let b = &v["payload"]["history_base"];
    Some((b["thread_id"].as_str()?.to_string(), b["end_byte_offset"].as_u64()?))
}

/// `bytes` without its `session_meta` lines, cut to whole lines.
fn without_meta(bytes: &[u8]) -> Vec<u8> {
    let end = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    let mut out = Vec::with_capacity(end);
    for l in bytes[..end].split_inclusive(|&b| b == b'\n') {
        let probe = &l[..l.len().min(160)];
        const META: &[u8] = b"\"type\":\"session_meta\"";
        if probe.windows(META.len()).any(|w| w == META) {
            continue;
        }
        out.extend_from_slice(l);
    }
    out
}

/// The first `end` bytes of `path` (fewer when it is shorter).
fn prefix_of(path: &Path, end: u64) -> std::io::Result<Vec<u8>> {
    let mut v = Vec::new();
    File::open(path)?.take(end).read_to_end(&mut v)?;
    Ok(v)
}

fn short(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

/// The head of `path`'s logical transcript; None for a rollout that continues nothing (or that isn't one).
pub fn head(path: &Path) -> Option<Head> {
    let (own_line, own_from) = first_line(path)?;
    let own = meta(&own_line)?;
    let mut next = base_of(&own)?;
    let own_id = own["payload"]["id"].as_str().unwrap_or("").to_string();
    let mut notes = Vec::new();
    // Newest base first.
    let mut parts: Vec<(PathBuf, u64)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut first_meta: Option<Vec<u8>> = None;
    loop {
        let (store, end) = next;
        if !seen.insert(store.clone()) || parts.len() >= MAX_DEPTH {
            notes.push("Codex's history for this conversation loops back on itself; coool shows what it read before that.".into());
            break;
        }
        let Some(file) = find_store(path, &store) else {
            notes.push(format!("The earlier part of this conversation (Codex file …{}) is missing: only what comes after it is shown.", short(&store)));
            break;
        };
        parts.push((file.clone(), end));
        let line = first_line(&file).and_then(|(l, _)| meta(&l).map(|v| (l, v)));
        match line.as_ref().and_then(|(_, v)| base_of(v)) {
            Some(b) => next = b,
            None => {
                first_meta = line.map(|(l, _)| l);
                break;
            }
        }
    }
    // A revert keeps the thread's own start; a fork is a thread of its own.
    let root = first_meta.filter(|l| meta(l).is_some_and(|v| v["payload"]["id"].as_str() == Some(own_id.as_str())));
    let ts = own["timestamp"].as_str().unwrap_or("").to_string();
    let mut bytes = root.unwrap_or(own_line);
    bytes.push(b'\n');
    // What's missing is said where it is missing (the timeline shows it as an error row).
    let say = |bytes: &mut Vec<u8>, text: &str| {
        bytes.extend_from_slice(serde_json::json!({"timestamp": ts, "type": NOTE, "payload": {"message": text}}).to_string().as_bytes());
        bytes.push(b'\n');
    };
    for n in &notes {
        say(&mut bytes, n);
    }
    for (file, end) in parts.iter().rev() {
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match prefix_of(file, *end) {
            Ok(b) => {
                bytes.extend_from_slice(&without_meta(&b));
                if (b.len() as u64) < *end {
                    let n = format!("Codex's file {name} is shorter than this conversation's history says ({} of {end} bytes): what it holds is shown.", b.len());
                    say(&mut bytes, &n);
                    notes.push(n);
                }
            }
            Err(e) => {
                let n = format!("Codex's file {name} can't be read ({e}): the part of this conversation it holds is left out.");
                say(&mut bytes, &n);
                notes.push(n);
            }
        }
    }
    Some(Head { bytes, own_from, notes })
}

/// The line type of a note coool puts in a logical transcript (`payload.message`: what couldn't be read).
pub const NOTE: &str = "coool_history_note";

/// What a rollout's logical transcript is made of, for readers that go on from an offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shape {
    head_len: u64,
    own_from: u64,
}

/// [`Shape`] of `path`, remembered while the file is the same one (bases never change).
fn shape(path: &Path) -> Shape {
    static SHAPES: LazyLock<Mutex<HashMap<PathBuf, ((u64, u64), Shape)>>> = LazyLock::new(Mutex::default);
    let id = ident(path);
    if let Some(id) = id
        && let Some((i, s)) = SHAPES.lock().unwrap().get(path)
        && *i == id
    {
        return *s;
    }
    let s = match head(path) {
        Some(h) => Shape { head_len: h.bytes.len() as u64, own_from: h.own_from },
        None => Shape { head_len: 0, own_from: 0 },
    };
    // A file whose first line isn't complete yet is asked again next time.
    if let Some(id) = id
        && (s.head_len > 0 || first_line(path).is_some())
    {
        let mut m = SHAPES.lock().unwrap();
        if m.len() > 4096 {
            m.clear();
        }
        m.insert(path.to_path_buf(), (id, s));
    }
    s
}

#[cfg(unix)]
fn ident(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(path).ok()?;
    Some((m.dev(), m.ino()))
}

#[cfg(not(unix))]
fn ident(_: &Path) -> Option<(u64, u64)> {
    None
}

/// Length of `path`'s logical transcript.
pub fn len(path: &Path) -> u64 {
    let n = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let s = shape(path);
    if s.head_len == 0 { n } else { s.head_len + n.saturating_sub(s.own_from) }
}

/// `path`'s logical transcript from logical offset `from` on, as a stream (only the head is held in memory).
pub fn open_from(path: &Path, from: u64) -> std::io::Result<Box<dyn Read + Send>> {
    let s = shape(path);
    let mut f = File::open(path)?;
    if s.head_len == 0 {
        f.seek(SeekFrom::Start(from))?;
        return Ok(Box::new(f));
    }
    if from < s.head_len {
        let mut h = head(path).map(|h| h.bytes).unwrap_or_default();
        h.drain(..(from as usize).min(h.len()));
        f.seek(SeekFrom::Start(s.own_from))?;
        return Ok(Box::new(std::io::Cursor::new(h).chain(f)));
    }
    f.seek(SeekFrom::Start(from - s.head_len + s.own_from))?;
    Ok(Box::new(f))
}

/// `path`'s logical transcript as a stream.
pub fn open(path: &Path) -> std::io::Result<Box<dyn Read + Send>> {
    open_from(path, 0)
}

/// `path`'s logical transcript from logical offset `from` to its end.
pub fn read_from(path: &Path, from: u64) -> std::io::Result<Vec<u8>> {
    let mut v = Vec::new();
    open_from(path, from)?.read_to_end(&mut v)?;
    Ok(v)
}

/// `path`'s whole logical transcript.
pub fn read(path: &Path) -> std::io::Result<Vec<u8>> {
    read_from(path, 0)
}

/// What of `path`'s history couldn't be read, if anything (see [`Head::notes`]).
pub fn notes(path: &Path) -> Vec<String> {
    if shape(path).head_len == 0 {
        return Vec::new();
    }
    head(path).map(|h| h.notes).unwrap_or_default()
}

#[cfg(test)]
mod tests;
