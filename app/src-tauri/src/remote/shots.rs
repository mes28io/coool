//! The agent's pictures on the phone (docs/REMOTE.md, "Pictures the agent shows"): what its `show` calls showed, and the
//! last screenshot its device tools took in a turn that showed nothing.
//!
//! coool's device server records each picture when the call runs ([`shown`], [`taken`]): the file it opened and a key,
//! the hash of the picture's own bytes. The record travels with the call's result as data
//! (`coool_core::media::PICTURES_META`), so it stays with that call and that chat, through a restart too. Nothing is
//! ever worked out later from a call's input or its words; a call without a record has no pictures.
//!
//! The phone gets keys, never paths, and `get_image` serves only a key an item of that chat holds: from the scaled copy
//! made when it was shown (kept in memory), else from the file if its key is still the same. A file is read through one
//! open handle, and its bytes must be a picture's. A path that goes through a link counts only where it leads into the
//! chat's folder or coool's stores.

use coool_core::attach::MAX_IMAGE_SOURCE_BYTES;
use coool_core::chat::{ChatEvent, ChatEventKind};
use coool_core::media::{self, MediaKind, ToolPicture};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Seek, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const EDGE: u32 = 1024;
const MAX_JPEG: usize = 600_000;
/// Scaled copies kept in memory, all chats together (about 200 pictures).
const MAX_KEPT: usize = 32 * 1024 * 1024;
/// A movie on another volume is copied to take its still: at most this large.
const MAX_MOVIE_COPY: u64 = 200 * 1024 * 1024;
/// All the copies of one `show` together; those left out are made when the phone asks.
const COPY: Duration = Duration::from_secs(30);
const SLOW: &str = "that picture takes too long to read";

/// What one tool call put in the chat.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Shown {
    pub list: Vec<ToolPicture>,
    pub caption: Option<String>,
    /// A screenshot the agent took for itself, not one it showed.
    pub own: bool,
    /// The event that made it so (the item is sent again then).
    pub seq: u64,
}

/// Whether a tool is one of coool's device server's, as [`media::is_show_tool`] names it.
fn device_tool(name: &str) -> bool {
    ["mcp__coool-device__", "mcp__coool_device__", "coool-device.", "coool-device__", "coool-device/"].iter().any(|p| name.starts_with(p))
}

/// The pictures of a chat by tool call, from its events: each successful `show` of the main agent, and for a finished
/// turn that showed no picture, the last screenshot it took.
pub(super) fn pictures(events: &[ChatEvent]) -> HashMap<String, Shown> {
    let mut out = HashMap::new();
    let mut shows: HashMap<&str, Option<String>> = HashMap::new();
    let mut devices: Vec<&str> = Vec::new();
    let mut last: Option<(&str, &ToolPicture)> = None;
    let mut showed = false;
    for e in events {
        match &e.kind {
            ChatEventKind::UserMessage { steer: false, .. } => {
                last = None;
                showed = false;
            }
            ChatEventKind::ToolStart { id, name, input, parent_tool_id: None, .. } => {
                if media::is_show_tool(name) {
                    shows.insert(id, media::shown(input).and_then(|s| s.caption));
                } else if device_tool(name) {
                    devices.push(id);
                }
            }
            ChatEventKind::ToolEnd { id, ok: true, pictures, .. } => {
                if let Some(caption) = shows.remove(id.as_str()) {
                    let list = pictures.as_ref().filter(|p| !p.own).map(|p| p.list.clone()).unwrap_or_default();
                    showed |= !list.is_empty();
                    out.insert(id.clone(), Shown { list, caption, own: false, seq: e.seq });
                } else if devices.contains(&id.as_str())
                    && let Some(p) = pictures.as_ref().filter(|p| p.own).and_then(|p| p.list.last())
                {
                    last = Some((id, p));
                }
            }
            ChatEventKind::TurnEnd { .. } => {
                if let Some((id, p)) = last.take().filter(|_| !showed) {
                    out.insert(id.to_string(), Shown { list: vec![p.clone()], caption: None, own: true, seq: e.seq });
                }
                showed = false;
                devices.clear();
            }
            _ => {}
        }
    }
    out
}

/// Opens the file `real` (already resolved) and nothing a link put in its place since.
fn open(real: &Path) -> Option<(std::fs::File, std::fs::Metadata)> {
    // Not blocking: a pipe under a picture's name would otherwise hang here.
    let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(real).ok()?;
    let m = f.metadata().ok()?;
    let now = std::fs::symlink_metadata(real).ok()?;
    (m.is_file() && std::fs::canonicalize(real).ok()? == real && (now.dev(), now.ino()) == (m.dev(), m.ino())).then_some((f, m))
}

fn hex16(parts: &[&[u8]]) -> String {
    let mut h = Sha256::new();
    parts.iter().for_each(|p| h.update(p));
    h.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// A movie's key: which file it is and its state on disk (it may be huge). The change time can't be set back.
fn movie_key(real: &Path, m: &std::fs::Metadata) -> String {
    let id = format!("{} {} {} {} {} {} {}", m.dev(), m.ino(), m.len(), m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec());
    hex16(&[b"movie", real.as_os_str().as_bytes(), id.as_bytes()])
}

enum Content {
    Image(Vec<u8>, &'static str),
    /// The open file.
    Movie(std::fs::File),
}

/// A file's key and content, through one open handle.
fn read(real: &Path, name: &str) -> Option<(String, Content)> {
    let (mut f, m) = open(real)?;
    let mut bytes = vec![0u8; media::HEAD.min(m.len() as usize)];
    f.read_exact(&mut bytes).ok()?;
    match media::sniff(name, &bytes)? {
        (MediaKind::Image, mime) => {
            f.take(MAX_IMAGE_SOURCE_BYTES + 1 - bytes.len() as u64).read_to_end(&mut bytes).ok()?;
            (bytes.len() as u64 <= MAX_IMAGE_SOURCE_BYTES).then(|| (hex16(&[&bytes]), Content::Image(bytes, mime)))
        }
        (MediaKind::Video, _) => Some((movie_key(real, &m), Content::Movie(f))),
        _ => None,
    }
}

/// Whether any part of `p`, a parent folder included, is a link (but for macOS's own `/tmp`, `/var` and `/etc`).
fn linked(p: &Path) -> bool {
    let mut at = PathBuf::new();
    for c in p.components() {
        at.push(c);
        let system = ["/tmp", "/var", "/etc"].iter().any(|s| at == Path::new(s));
        if matches!(c, Component::Normal(_)) && !system && std::fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink()) {
            return true;
        }
    }
    false
}

/// The record of a picture or movie `show` just showed; None: not one the phone gets.
pub(crate) fn shown(path: &Path, cwd: Option<&Path>) -> Option<ToolPicture> {
    shown_in(path, cwd, &crate::media::stores())
}

fn shown_in(path: &Path, cwd: Option<&Path>, stores: &[PathBuf]) -> Option<ToolPicture> {
    if !path.is_absolute() {
        return None;
    }
    let real = std::fs::canonicalize(path).ok()?;
    let name = path.file_name()?.to_string_lossy().into_owned();
    let (key, content) = read(&real, &name)?;
    // After the open, so what these say is about the file that was read.
    if linked(path) && !cwd.into_iter().chain(stores.iter().map(PathBuf::as_path)).any(|root| media::inside(&real, root)) {
        return None;
    }
    if std::fs::canonicalize(path).ok()? != real {
        return None;
    }
    Some(ToolPicture { key, name, path: real.to_str()?.into(), video: matches!(content, Content::Movie(_)) })
}

/// The record of a screenshot coool just saved in its capture folder.
pub(crate) fn taken(path: &Path) -> Option<ToolPicture> {
    let real = std::fs::canonicalize(path).ok()?;
    let name = path.file_name()?.to_string_lossy().into_owned();
    let (key, Content::Image(..)) = read(&real, &name)? else { return None };
    Some(ToolPicture { key, name, path: real.to_str()?.into(), video: false })
}

/// The `images` of an item, as the phone gets them: `{key, name}`, plus `video` for a movie's still.
pub(super) fn images(s: &Shown) -> Vec<Value> {
    s.list.iter().map(|r| if r.video { json!({"key": r.key, "name": r.name, "video": true}) } else { json!({"key": r.key, "name": r.name}) }).collect()
}

/// The picture of `key`, if one of these items (a chat's own) holds it: a JPEG scaled for the phone.
pub(super) fn image(key: &str, shown: &HashMap<String, Shown>) -> Option<Result<Vec<u8>, String>> {
    let p = shown.values().flat_map(|s| &s.list).find(|p| p.key == key)?;
    Some(jpeg(p).map(|b| b.to_vec()))
}

/// Scaled copies by key, the oldest first. Dropping one loses only the copy: which picture an item has is in its event.
static JPEGS: Mutex<VecDeque<(String, Arc<Vec<u8>>)>> = Mutex::new(VecDeque::new());

/// A private copy to scale from, gone when dropped: what was checked is what gets read.
struct Temp(PathBuf);

impl Temp {
    fn new(ext: &str) -> Temp {
        Temp(std::env::temp_dir().join(format!("coool-shot-{}.{ext}", crate::device::mcp::random_token())))
    }
    fn file(&self) -> Option<std::fs::File> {
        std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&self.0).ok()
    }
    fn write(ext: &str, bytes: &[u8]) -> Option<Temp> {
        let t = Temp::new(ext);
        t.file()?.write_all(bytes).ok()?;
        Some(t)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Keys whose decoder ran out of time: not tried again.
static TOO_SLOW: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

fn jpeg(p: &ToolPicture) -> Result<Arc<Vec<u8>>, String> {
    jpeg_within(p, super::DECODE)
}

fn jpeg_within(p: &ToolPicture, limit: Duration) -> Result<Arc<Vec<u8>>, String> {
    if let Some((_, b)) = JPEGS.lock().unwrap().iter().find(|(k, _)| *k == p.key) {
        return Ok(b.clone());
    }
    if TOO_SLOW.lock().unwrap().contains(&p.key) {
        return Err(SLOW.into());
    }
    let real = Path::new(&p.path);
    let (key, content) = read(real, &p.name).ok_or("that picture is gone")?;
    if key != p.key {
        return Err("that picture has changed since it was shown".into());
    }
    let until = Instant::now() + limit;
    let slow = |e: String| {
        if Instant::now() < until {
            return e;
        }
        let mut s = TOO_SLOW.lock().unwrap();
        s.push_back(p.key.clone());
        if s.len() > 500 {
            s.pop_front();
        }
        SLOW.to_string()
    };
    let src = match content {
        Content::Image(bytes, mime) => Temp::write(mime.trim_start_matches("image/"), &bytes),
        Content::Movie(f) => still(real, f, &key, until)?,
    };
    let src = src.ok_or_else(|| slow("couldn't read that picture".into()))?;
    let b = Arc::new(super::phone_jpeg(&src.0, EDGE, MAX_JPEG, until).map_err(slow)?);
    let mut kept = JPEGS.lock().unwrap();
    kept.push_back((p.key.clone(), b.clone()));
    while kept.iter().map(|(_, b)| b.len()).sum::<usize>() > MAX_KEPT {
        kept.pop_front();
    }
    Ok(b)
}

/// A frame a little way into a movie (the first is often black), as the Mac's thumbnail takes it. From a private copy
/// of the open file: on one volume a clone, which is instant and costs nothing. Decoded in a process of its own.
fn still(real: &Path, f: std::fs::File, key: &str, until: Instant) -> Result<Option<Temp>, String> {
    let Some(t) = copy_movie(real, f, key)? else { return Ok(None) };
    let out = Temp::new("jpg");
    Ok(super::run_until(&mut still_command(&t.0, &out.0), until).then_some(out))
}

#[cfg(not(test))]
fn still_command(movie: &Path, out: &Path) -> std::process::Command {
    let mut c = std::process::Command::new(std::env::current_exe().unwrap_or_default());
    c.arg(crate::MOVIE_STILL_FLAG).arg(movie).arg(out);
    c
}

/// What [`still_command`] runs: `<movie> <jpeg>`. The exit code.
pub(super) fn movie_still(args: &[String]) -> i32 {
    let [movie, out] = args else { return 2 };
    let movie = Path::new(movie);
    let d = crate::media::native::video_info(movie).map_or(0.0, |i| i.duration);
    let Some((_, b)) = crate::media::native::frames_at(movie, &[(d * 0.1).min(1.0)], EDGE, 0.8, false).into_iter().next() else { return 1 };
    let f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(out);
    if f.and_then(|mut f| f.write_all(&b)).is_ok() { 0 } else { 1 }
}

fn copy_movie(real: &Path, mut f: std::fs::File, key: &str) -> Result<Option<Temp>, String> {
    let ext = real.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_else(|| "mov".into());
    let t = Temp::new(&ext);
    let to = std::ffi::CString::new(t.0.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    // By the handle, not the path: whatever is under that name now, this is the file that was checked.
    if unsafe { libc::fclonefileat(f.as_raw_fd(), libc::AT_FDCWD, to.as_ptr(), 0) } != 0 {
        if f.metadata().map_err(|e| e.to_string())?.len() > MAX_MOVIE_COPY {
            return Ok(None);
        }
        f.rewind().map_err(|e| e.to_string())?;
        let Some(mut out) = t.file() else { return Ok(None) };
        std::io::copy(&mut (&mut f).take(MAX_MOVIE_COPY), &mut out).map_err(|e| e.to_string())?;
    }
    // Written to meanwhile: the copy may be of something else.
    if f.metadata().map(|m| movie_key(real, &m)).ok().as_deref() != Some(key) {
        return Err("that picture has changed since it was shown".into());
    }
    Ok(Some(t))
}

// ---------- the copy made when a picture is shown ----------

#[derive(Default)]
struct Queue {
    waiting: VecDeque<Vec<ToolPicture>>,
    busy: bool,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue { waiting: VecDeque::new(), busy: false });

/// From the chat pump, with its locks held: only notes what a call showed. True when [`copy_shown`] has something to do.
pub(super) fn on_event(ev: &ChatEventKind) -> bool {
    let ChatEventKind::ToolEnd { ok: true, pictures: Some(p), .. } = ev else { return false };
    if p.own {
        return false;
    }
    let mut q = QUEUE.lock().unwrap();
    q.waiting.push_back(p.list.clone());
    if q.waiting.len() > 24 {
        q.waiting.pop_front();
    }
    true
}

/// Makes the phone's copies of what was just shown, on a thread of its own (one at a time), so a file the agent writes
/// over later still reads as it was shown. `on`: a phone is paired and Remote runs.
pub(super) fn copy_shown(on: impl Fn() -> bool + Send + 'static) {
    {
        let mut q = QUEUE.lock().unwrap();
        if q.busy || q.waiting.is_empty() {
            return;
        }
        q.busy = true;
    }
    let spawned = std::thread::Builder::new().name("coool-remote-shots".into()).spawn(move || {
        let on = on();
        loop {
            let next = {
                let mut q = QUEUE.lock().unwrap();
                let n = q.waiting.pop_front();
                q.busy = n.is_some();
                n
            };
            let Some(list) = next else { return };
            let t0 = Instant::now();
            for p in list.iter().take_while(|_| on && t0.elapsed() < COPY) {
                let _ = jpeg(p);
            }
        }
    });
    if spawned.is_err() {
        QUEUE.lock().unwrap().busy = false;
    }
}

#[cfg(test)]
use tests::still_command;

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use coool_core::media::ToolPictures;

    /// The test binary stands in for coool's own: it runs [`still_child`].
    pub(super) fn still_command(movie: &Path, out: &Path) -> std::process::Command {
        let mut c = std::process::Command::new(std::env::current_exe().unwrap());
        c.args(["--exact", "remote::shots::tests::still_child"]).env("COOOL_TEST_STILL", format!("{}\n{}", movie.display(), out.display()));
        c
    }

    #[test]
    fn still_child() {
        if let Ok(v) = std::env::var("COOOL_TEST_STILL") {
            assert_eq!(movie_still(&v.lines().map(str::to_string).collect::<Vec<_>>()), 0);
        }
    }

    #[test]
    fn a_picture_that_takes_too_long_is_given_up_once() {
        let d = Dir::new();
        for (name, b) in [("slow.png", png("slow")), ("slow.mp4", include_bytes!("../capprobe/probe.mp4").to_vec())] {
            let p = shown_in(&d.put(name, &b), None, &[]).unwrap();
            assert_eq!(jpeg_within(&p, Duration::ZERO), Err(SLOW.into()));
            // Asked again, it isn't decoded again.
            assert_eq!(jpeg(&p), Err(SLOW.into()));
        }
    }

    /// A 1x1 PNG, with `tail` after it so each test has a picture (and so a key) of its own.
    fn png(tail: &str) -> Vec<u8> {
        let mut b = base64::engine::general_purpose::STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==").unwrap();
        b.extend(tail.as_bytes());
        b
    }

    struct Dir(PathBuf);
    impl Dir {
        fn new() -> Dir {
            let d = std::env::temp_dir().join(format!("coool-shots-test-{}", crate::device::mcp::random_token()));
            std::fs::create_dir_all(d.join("p")).unwrap();
            Dir(std::fs::canonicalize(d).unwrap())
        }
        fn put(&self, name: &str, b: &[u8]) -> PathBuf {
            let p = self.0.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b).unwrap();
            p
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn start(id: &str, name: &str, input: Value, parent: Option<&str>) -> ChatEventKind {
        ChatEventKind::ToolStart { id: id.into(), name: name.into(), summary: "s".into(), input, parent_tool_id: parent.map(str::to_string) }
    }
    fn end(id: &str, ok: bool, output: &str, pictures: Option<(bool, Vec<ToolPicture>)>) -> ChatEventKind {
        ChatEventKind::ToolEnd { id: id.into(), ok, output: output.into(), artifact: None, pictures: pictures.map(|(own, list)| Box::new(ToolPictures { own, list })) }
    }
    fn pic(name: &str) -> ToolPicture {
        ToolPicture { key: hex16(&[name.as_bytes()]), name: name.into(), path: format!("/p/{name}"), video: false }
    }
    fn said(id: &str) -> ChatEventKind {
        ChatEventKind::UserMessage { id: id.into(), text: "go".into(), steer: false, note_id: None, attachments: vec![] }
    }
    fn chat(kinds: Vec<ChatEventKind>) -> Vec<ChatEvent> {
        kinds.into_iter().enumerate().map(|(i, kind)| ChatEvent { seq: i as u64 + 1, ts: i as u64 + 1, kind }).collect()
    }
    /// A chat that showed these, as one item `t`.
    fn one(list: Vec<ToolPicture>) -> HashMap<String, Shown> {
        pictures(&chat(vec![start("t", SHOW, json!({}), None), end("t", true, "", Some((false, list)))]))
    }
    const SHOW: &str = "mcp__coool-device__show";
    const SHOT: &str = "mcp__coool-device__browser_screenshot";
    fn turn_end() -> ChatEventKind {
        ChatEventKind::TurnEnd { duration_ms: 1, ok: true }
    }
    const CHANGED: &str = "that picture has changed since it was shown";

    #[test]
    fn only_what_the_server_recorded_is_shown() {
        let p = pictures(&chat(vec![
            said("u1"),
            // Partly shown: the record has the one that worked, the input names both.
            start("a", SHOW, json!({"paths": ["a.png", "gone.png"], "caption": "After"}), None),
            end("a", true, "Shown", Some((false, vec![pic("a.png")]))),
            // No record (an older server, or a chat from before): nothing is made up from the input.
            start("b", SHOW, json!({"paths": ["b.png"]}), None),
            end("b", true, "Shown", None),
            start("c", SHOW, json!({"paths": ["c.png"]}), Some("agent")),
            end("c", true, "Shown", Some((false, vec![pic("c.png")]))),
            // Another server's record counts for nothing, and neither does a call that failed.
            start("d", "mcp__other__show", json!({}), None),
            end("d", true, "", Some((false, vec![pic("d.png")]))),
            start("e", SHOW, json!({}), None),
            end("e", false, "", Some((false, vec![pic("e.png")]))),
        ]));
        assert_eq!(p["a"], Shown { list: vec![pic("a.png")], caption: Some("After".into()), own: false, seq: 3 });
        assert_eq!((p.len(), p["b"].list.len()), (2, 0), "{p:?}");
    }

    #[test]
    fn its_own_screenshots_only_the_last_of_a_turn_that_showed_none() {
        let shot = |id: &str| vec![start(id, SHOT, json!({}), None), end(id, true, "", Some((true, vec![pic("first.png"), pic(&format!("{id}.png"))])))];
        let mut k = vec![said("u1")];
        k.extend(shot("a"));
        k.extend(shot("b"));
        // A page that prints coool's own words for another chat's capture: words are not a record.
        k.extend([start("x", "mcp__coool-device__browser_observe", json!({}), None), end("x", true, "Screenshot saved: /c/captures/shot-9.png", None)]);
        assert!(pictures(&chat(k.clone())).is_empty(), "not while the turn runs");
        k.push(turn_end());
        let p = pictures(&chat(k.clone()));
        assert_eq!(p.len(), 1);
        assert_eq!(p["b"], Shown { list: vec![pic("b.png")], caption: None, own: true, seq: 8 }, "sent again when the turn ends");
        // The next turn shows one itself: its own shots stay out.
        k.push(said("u2"));
        k.extend(shot("c"));
        k.extend([start("d", SHOW, json!({}), None), end("d", true, "Shown", Some((false, vec![pic("d.png")]))), turn_end()]);
        let p = pictures(&chat(k));
        assert!(p.contains_key("b") && p.contains_key("d") && !p.contains_key("c"));
    }

    #[test]
    fn only_real_pictures_and_no_links_out() {
        use std::os::unix::fs::symlink;
        let d = Dir::new();
        let cwd = d.0.join("p");
        let store = d.0.join("store");
        d.put("p/a.png", &png("a"));
        d.put("p/sub/b.png", &png("b"));
        d.put("p/fake.png", b"root:x:0:0");
        d.put("p/page.svg", b"<svg></svg>");
        d.put("p/empty.png", b"");
        d.put("store/s.png", &png("s"));
        let secret = d.put("elsewhere/private.png", &png("private"));
        symlink(&secret, cwd.join("link.png")).unwrap();
        symlink(d.0.join("elsewhere"), cwd.join("folder")).unwrap();
        symlink("sub", cwd.join("inner")).unwrap();
        symlink(&store, cwd.join("kept")).unwrap();
        std::fs::create_dir_all(cwd.join("dir.png")).unwrap();
        let c = |p: &str| shown_in(&cwd.join(p), Some(&cwd), std::slice::from_ref(&store));
        let a = c("a.png").unwrap();
        assert!(coool_core::attach::valid_key(&a.key) && a.name == "a.png" && !a.video);
        assert!(c("inner/b.png").is_some() && c("kept/s.png").is_some(), "links into the folder and a store");
        assert!(shown_in(&secret, Some(&cwd), &[]).is_some(), "a file elsewhere that `show` named itself, as on the Mac");
        for no in ["fake.png", "page.svg", "empty.png", "link.png", "folder/private.png", "folder/../elsewhere/private.png", "dir.png", "gone.png"] {
            assert!(c(no).is_none(), "{no}");
        }
        assert!(!linked(Path::new("/tmp/x.png")), "macOS's own link");
        // A file that became a link after the check isn't followed.
        let real = cwd.join("a.png");
        std::fs::remove_file(&real).unwrap();
        symlink(&secret, &real).unwrap();
        assert!(read(&real, "a.png").is_none());
    }

    #[test]
    fn served_only_by_a_key_the_chat_holds_and_as_it_was_shown() {
        let d = Dir::new();
        let was = png("served");
        let a = d.put("p/a.png", &was);
        let shown = one(vec![shown_in(&a, None, &[]).unwrap()]);
        let got = images(&shown["t"]);
        let key = got[0]["key"].as_str().unwrap().to_string();
        assert_eq!(got, [json!({"key": key, "name": "a.png"})]);
        assert!(image(&key, &one(vec![pic("other.png")])).is_none(), "another chat");
        assert!(image("0123456789abcdef", &shown).is_none() && image(&a.to_string_lossy(), &shown).is_none());
        // Written over before any copy was made: refused rather than swapped, and the item keeps its key. (After a
        // restart or when the copies are dropped, all there is to go by is the event, and this is what happens.)
        std::fs::write(&a, png("a later result")).unwrap();
        assert_eq!(image(&key, &shown), Some(Err(CHANGED.into())));
        assert_eq!(images(&shown["t"]), got);
        std::fs::write(&a, &was).unwrap();
        let first = image(&key, &shown).unwrap().unwrap();
        assert!(first.starts_with(&[0xff, 0xd8, 0xff]));
        // A copy was made: written over or deleted, the phone still gets what was shown.
        std::fs::remove_file(&a).unwrap();
        assert_eq!(image(&key, &shown).unwrap().unwrap(), first);
    }

    #[test]
    fn copied_when_shown_and_only_with_a_phone() {
        let d = Dir::new();
        for (name, on) in [("without", false), ("with", true)] {
            let a = d.put(&format!("p/{name}.png"), &png(name));
            let p = shown_in(&a, None, &[]).unwrap();
            assert!(!on_event(&end("t", true, "", None)) && !on_event(&end("t", true, "", Some((true, vec![p.clone()])))));
            assert!(on_event(&end("t", true, "", Some((false, vec![p.clone()])))));
            copy_shown(move || on);
            let t0 = std::time::Instant::now();
            while QUEUE.lock().unwrap().busy && t0.elapsed().as_secs() < 20 {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            std::fs::remove_file(&a).unwrap();
            assert_eq!(image(&p.key, &one(vec![p.clone()])).unwrap().is_ok(), on);
        }
    }

    #[test]
    fn a_movie_goes_as_a_still() {
        let d = Dir::new();
        let movie = include_bytes!("../capprobe/probe.mp4");
        let a = d.put("p/run.mp4", movie);
        let p = shown_in(&a, None, &[]).unwrap();
        let shown = one(vec![p.clone()]);
        assert_eq!(images(&shown["t"]), [json!({"key": p.key, "name": "run.mp4", "video": true})]);
        // The same bytes written again, its times put back: still not the file that was shown.
        let was = std::fs::metadata(&a).unwrap().modified().unwrap();
        std::fs::write(&a, movie).unwrap();
        std::fs::File::options().write(true).open(&a).unwrap().set_modified(was).unwrap();
        assert_eq!(image(&p.key, &shown), Some(Err(CHANGED.into())));
        let p = shown_in(&a, None, &[]).unwrap();
        assert!(image(&p.key, &one(vec![p.clone()])).unwrap().unwrap().starts_with(&[0xff, 0xd8, 0xff]));
    }

    /// The still comes from the file that was opened and checked, whatever its name leads to by then.
    #[test]
    fn a_movie_is_copied_from_the_open_file() {
        let d = Dir::new();
        let movie = include_bytes!("../capprobe/probe.mp4");
        let a = d.put("p/run.mp4", movie);
        let (key, Content::Movie(f)) = read(&a, "run.mp4").unwrap() else { panic!() };
        let other = d.put("elsewhere/other.mp4", b"another movie");
        std::fs::remove_file(d.0.join("p/keep.mp4")).ok();
        // Its name leads elsewhere now. (A rename changes the file's change time, so the copy may also be refused:
        // never the other file's content.)
        std::fs::rename(&a, d.0.join("p/keep.mp4")).unwrap();
        std::os::unix::fs::symlink(&other, &a).unwrap();
        match copy_movie(&a, f, &key) {
            Ok(t) => assert_eq!(std::fs::read(&t.unwrap().0).unwrap(), movie),
            Err(e) => assert_eq!(e, CHANGED),
        }
        // Untouched: a copy of exactly it.
        let b = d.put("p/b.mp4", movie);
        let (key, Content::Movie(f)) = read(&b, "b.mp4").unwrap() else { panic!() };
        assert_eq!(std::fs::read(&copy_movie(&b, f, &key).unwrap().unwrap().0).unwrap(), movie);
        // Written to since it was opened: refused.
        let (key, Content::Movie(f)) = read(&b, "b.mp4").unwrap() else { panic!() };
        std::fs::File::options().append(true).open(&b).unwrap().write_all(b"more").unwrap();
        assert!(copy_movie(&b, f, &key).is_err_and(|e| e == CHANGED));
    }
}
