//! The agent's pictures on the phone (docs/REMOTE.md, "Pictures the agent shows"): what its `show` calls showed, and the
//! last screenshot its device tools took in a turn that showed nothing.
//!
//! The phone gets keys, never paths, and `get_image` serves only a key an item of that chat holds. A key is the hash of
//! the picture's own bytes, so what is served is the picture as it was shown: from the scaled copy made at that moment
//! (kept in memory), else from the file if it is still the same. A path comes from the agent: it is checked as the
//! Mac's own rendering checks it (`coool_core::media::allowed`), a link counts only where it leads into the chat's
//! folder or coool's stores, the file is read through one open handle, and its bytes must be a picture's.

use coool_core::attach::MAX_IMAGE_SOURCE_BYTES;
use coool_core::chat::{ChatEvent, ChatEventKind};
use coool_core::media::{self, MediaKind};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const EDGE: u32 = 1024;
const MAX_JPEG: usize = 600_000;
/// Scaled copies kept in memory, all chats together (about 200 pictures).
const MAX_KEPT: usize = 32 * 1024 * 1024;
/// Pictures remembered by key; past it, all are worked out again from their files.
const MAX_REFS: usize = 4000;
/// A movie on another volume is copied to take its still: at most this large.
const MAX_MOVIE_COPY: u64 = 200 * 1024 * 1024;

/// What one tool call put in the chat.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Shown {
    pub paths: Vec<String>,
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

/// The path in the last `Screenshot saved: …` line of a device tool's result (`keep_screenshots` puts it last).
fn saved_shot(output: &str) -> Option<&str> {
    output.lines().rev().find_map(|l| l.trim_end().strip_prefix("Screenshot saved: "))
}

/// The pictures of a chat by tool call, from its events: each successful `show` of the main agent, and for a finished
/// turn that showed no picture, the last screenshot it took.
pub(super) fn pictures(events: &[ChatEvent]) -> HashMap<String, Shown> {
    let mut out = HashMap::new();
    let mut shows: HashMap<&str, media::Shown> = HashMap::new();
    let mut devices: Vec<&str> = Vec::new();
    let mut last: Option<(&str, &str)> = None;
    let mut showed = false;
    for e in events {
        match &e.kind {
            ChatEventKind::UserMessage { steer: false, .. } => {
                last = None;
                showed = false;
            }
            ChatEventKind::ToolStart { id, name, input, parent_tool_id: None, .. } => {
                if media::is_show_tool(name) {
                    if let Some(s) = media::shown(input) {
                        shows.insert(id, s);
                    }
                } else if device_tool(name) {
                    devices.push(id);
                }
            }
            ChatEventKind::ToolEnd { id, ok: true, output, .. } => {
                if let Some(s) = shows.remove(id.as_str()) {
                    let paths: Vec<String> = s.paths.into_iter().filter(|p| matches!(media::kind_by_name(p), Some(MediaKind::Image | MediaKind::Video))).collect();
                    showed |= !paths.is_empty();
                    out.insert(id.clone(), Shown { paths, caption: s.caption, own: false, seq: e.seq });
                } else if devices.contains(&id.as_str())
                    && let Some(p) = saved_shot(output)
                {
                    last = Some((id, p));
                }
            }
            ChatEventKind::TurnEnd { .. } => {
                if let Some((id, p)) = last.take().filter(|_| !showed) {
                    out.insert(id.to_string(), Shown { paths: vec![p.to_string()], caption: None, own: true, seq: e.seq });
                }
                showed = false;
                devices.clear();
            }
            _ => {}
        }
    }
    out
}

/// A picture whose key was given out.
#[derive(Clone, Debug, PartialEq)]
struct Ref {
    key: String,
    name: String,
    /// The file itself, links resolved.
    real: PathBuf,
    video: bool,
}

#[derive(Default)]
struct Store {
    /// By (chat, tool call, path as named); None: not a picture the phone gets.
    refs: HashMap<(usize, String, String), Option<Ref>>,
    jpegs: VecDeque<(String, Arc<Vec<u8>>)>,
}

static STORE: Mutex<Option<Store>> = Mutex::new(None);

fn store<T>(f: impl FnOnce(&mut Store) -> T) -> T {
    f(STORE.lock().unwrap().get_or_insert_with(Store::default))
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

/// An open file's key, and a picture's bytes with their type. A movie's key is its identity on disk (it may be huge).
fn read(real: &Path, name: &str) -> Option<(String, Option<(Vec<u8>, &'static str)>)> {
    let (mut f, m) = open(real)?;
    let mut bytes = vec![0u8; media::HEAD.min(m.len() as usize)];
    f.read_exact(&mut bytes).ok()?;
    match media::sniff(name, &bytes)? {
        (MediaKind::Image, mime) => {
            f.take(MAX_IMAGE_SOURCE_BYTES + 1 - bytes.len() as u64).read_to_end(&mut bytes).ok()?;
            (bytes.len() as u64 <= MAX_IMAGE_SOURCE_BYTES).then(|| (hex16(&[&bytes]), Some((bytes, mime))))
        }
        (MediaKind::Video, _) => {
            let id = format!("{} {} {} {} {}", m.dev(), m.ino(), m.len(), m.mtime(), m.mtime_nsec());
            Some((hex16(&[b"movie", real.as_os_str().as_encoded_bytes(), id.as_bytes()]), None))
        }
        _ => None,
    }
}

/// The checks on a path the agent named (see the module comment).
fn check(path: &str, own: bool, cwd: &Path, stores: &[PathBuf], captures: Option<&Path>) -> Option<Ref> {
    let p = crate::media::expand(path, Some(cwd));
    if !p.is_absolute() {
        return None;
    }
    let link = std::fs::symlink_metadata(&p).ok()?.file_type().is_symlink();
    let name = p.file_name()?.to_string_lossy().into_owned();
    if own {
        // Only a file coool's device tools saved.
        if link || !name.starts_with("shot-") || !captures.is_some_and(|c| media::inside(&p, c)) {
            return None;
        }
    } else {
        let named = if link { vec![] } else { vec![p.clone()] };
        media::allowed(&p, Some(cwd), &named, stores)?;
    }
    let real = std::fs::canonicalize(&p).ok()?;
    let (key, image) = read(&real, &name)?;
    let video = image.is_none();
    if own && video {
        return None;
    }
    Some(Ref { key, name, real, video })
}

fn resolve(chat: usize, tool: &str, path: &str, own: bool, cwd: &Path) -> Option<Ref> {
    let at = (chat, tool.to_string(), path.to_string());
    if let Some(r) = store(|s| s.refs.get(&at).cloned()) {
        return r;
    }
    let r = check(path, own, cwd, &crate::media::stores(), media::capture_dir().as_deref());
    store(|s| {
        if s.refs.len() >= MAX_REFS {
            s.refs.clear();
        }
        s.refs.entry(at).or_insert(r).clone()
    })
}

/// The `images` of an item, as the phone gets them: `{key, name}`, plus `video` for a movie's still.
pub(super) fn images(chat: usize, tool: &str, s: &Shown, cwd: &Path) -> Vec<Value> {
    s.paths
        .iter()
        .filter_map(|p| resolve(chat, tool, p, s.own, cwd))
        .map(|r| if r.video { json!({"key": r.key, "name": r.name, "video": true}) } else { json!({"key": r.key, "name": r.name}) })
        .collect()
}

/// The picture of `key`, if one of these items of this chat holds it: a JPEG scaled for the phone.
pub(super) fn image(chat: usize, key: &str, shown: &HashMap<String, Shown>) -> Option<Result<Vec<u8>, String>> {
    let r = store(|s| shown.iter().flat_map(|(tool, x)| x.paths.iter().map(move |p| (chat, tool.clone(), p.clone()))).find_map(|at| s.refs.get(&at).cloned().flatten().filter(|r| r.key == key)))?;
    Some(jpeg(&r).map(|b| b.to_vec()))
}

/// A private copy to scale from, gone when dropped: what was checked is what gets read.
struct Temp(PathBuf);

impl Temp {
    fn new(ext: &str) -> Temp {
        Temp(std::env::temp_dir().join(format!("coool-shot-{}.{ext}", crate::device::mcp::random_token())))
    }
    fn write(ext: &str, bytes: &[u8]) -> Option<Temp> {
        let t = Temp::new(ext);
        std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&t.0).ok()?.write_all(bytes).ok()?;
        Some(t)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn jpeg(r: &Ref) -> Result<Arc<Vec<u8>>, String> {
    if let Some(b) = store(|s| s.jpegs.iter().find(|(k, _)| *k == r.key).map(|(_, b)| b.clone())) {
        return Ok(b);
    }
    let (key, image) = read(&r.real, &r.name).ok_or("that picture is gone")?;
    if key != r.key {
        return Err("that picture has changed since it was shown".into());
    }
    let src = match image {
        Some((bytes, mime)) => Temp::write(mime.trim_start_matches("image/"), &bytes),
        None => still(r).and_then(|b| Temp::write("jpg", &b)),
    };
    let b = Arc::new(super::phone_jpeg(&src.ok_or("couldn't read that picture")?.0, EDGE, MAX_JPEG)?);
    store(|s| {
        s.jpegs.push_back((r.key.clone(), b.clone()));
        while s.jpegs.iter().map(|(_, b)| b.len()).sum::<usize>() > MAX_KEPT {
            s.jpegs.pop_front();
        }
    });
    Ok(b)
}

/// A frame a little way into a movie (the first is often black), as the Mac's thumbnail takes it. From a copy, which on
/// one volume is a clone and costs nothing.
fn still(r: &Ref) -> Option<Vec<u8>> {
    let m = std::fs::metadata(&r.real).ok()?;
    if m.dev() != std::fs::metadata(std::env::temp_dir()).ok()?.dev() && m.len() > MAX_MOVIE_COPY {
        return None;
    }
    let t = Temp::new(&r.real.extension()?.to_string_lossy());
    std::fs::copy(&r.real, &t.0).ok()?;
    // Still the movie the key stands for, so that is what was copied.
    if read(&r.real, &r.name)?.0 != r.key {
        return None;
    }
    let d = crate::media::native::video_info(&t.0).map_or(0.0, |i| i.duration);
    crate::media::native::frames_at(&t.0, &[(d * 0.1).min(1.0)], EDGE, 0.8, false).into_iter().next().map(|(_, b)| b)
}

// ---------- the copy made when a picture is shown ----------

/// `show` calls: running, and finished but not yet copied.
#[derive(Default)]
struct Queue {
    running: HashMap<(usize, String), Vec<String>>,
    done: VecDeque<(usize, String, Vec<String>)>,
    busy: bool,
}

static QUEUE: Mutex<Option<Queue>> = Mutex::new(None);

/// From the chat pump, with its locks held: only notes the call. True when [`copy_shown`] has something to do.
pub(super) fn on_event(chat: usize, ev: &ChatEventKind) -> bool {
    match ev {
        ChatEventKind::ToolStart { id, name, input, parent_tool_id: None, .. } if media::is_show_tool(name) => {
            if let Some(s) = media::shown(input) {
                QUEUE.lock().unwrap().get_or_insert_with(Queue::default).running.insert((chat, id.clone()), s.paths);
            }
            false
        }
        ChatEventKind::ToolEnd { id, ok, .. } => {
            let mut g = QUEUE.lock().unwrap();
            let Some(q) = g.as_mut() else { return false };
            let Some(paths) = q.running.remove(&(chat, id.clone())).filter(|_| *ok) else { return false };
            q.done.push_back((chat, id.clone(), paths));
            if q.done.len() > 24 {
                q.done.pop_front();
            }
            true
        }
        ChatEventKind::TurnEnd { .. } | ChatEventKind::Exited { .. } => {
            if let Some(q) = QUEUE.lock().unwrap().as_mut() {
                q.running.retain(|(c, _), _| *c != chat);
            }
            false
        }
        _ => false,
    }
}

/// Makes the phone's copies of what was just shown, on a thread of its own (one at a time), so a file the agent writes
/// over later still reads as it was shown. `on`: a phone is paired and Remote runs; `cwd`: a chat's folder.
pub(super) fn copy_shown(on: impl Fn() -> bool + Send + 'static, cwd: impl Fn(usize) -> Option<PathBuf> + Send + 'static) {
    {
        let mut g = QUEUE.lock().unwrap();
        let q = g.get_or_insert_with(Queue::default);
        if q.busy || q.done.is_empty() {
            return;
        }
        q.busy = true;
    }
    let spawned = std::thread::Builder::new().name("coool-remote-shots".into()).spawn(move || {
        let on = on();
        loop {
            let next = {
                let mut g = QUEUE.lock().unwrap();
                let q = g.get_or_insert_with(Queue::default);
                let n = q.done.pop_front();
                q.busy = n.is_some();
                n
            };
            let Some((chat, tool, paths)) = next else { return };
            let Some(cwd) = on.then(|| cwd(chat)).flatten() else { continue };
            for r in paths.iter().filter_map(|p| resolve(chat, &tool, p, false, &cwd)) {
                let _ = jpeg(&r);
            }
        }
    });
    if spawned.is_err() {
        QUEUE.lock().unwrap().get_or_insert_with(Queue::default).busy = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    /// A 1x1 PNG.
    fn png() -> Vec<u8> {
        base64::engine::general_purpose::STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==").unwrap()
    }

    struct Dir(PathBuf);
    impl Dir {
        fn new() -> Dir {
            let d = std::env::temp_dir().join(format!("coool-shots-test-{}", crate::device::mcp::random_token()));
            std::fs::create_dir_all(d.join("p")).unwrap();
            Dir(std::fs::canonicalize(d).unwrap())
        }
        fn put(&self, name: &str, b: &[u8]) -> String {
            let p = self.0.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b).unwrap();
            p.to_string_lossy().into_owned()
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn ev(seq: u64, kind: ChatEventKind) -> ChatEvent {
        ChatEvent { seq, ts: seq, kind }
    }
    fn start(id: &str, name: &str, input: Value, parent: Option<&str>) -> ChatEventKind {
        ChatEventKind::ToolStart { id: id.into(), name: name.into(), summary: "s".into(), input, parent_tool_id: parent.map(str::to_string) }
    }
    fn end(id: &str, ok: bool, output: &str) -> ChatEventKind {
        ChatEventKind::ToolEnd { id: id.into(), ok, output: output.into(), artifact: None }
    }
    fn said(id: &str) -> ChatEventKind {
        ChatEventKind::UserMessage { id: id.into(), text: "go".into(), steer: false, note_id: None, attachments: vec![] }
    }
    fn chat(kinds: Vec<ChatEventKind>) -> Vec<ChatEvent> {
        kinds.into_iter().enumerate().map(|(i, k)| ev(i as u64 + 1, k)).collect()
    }
    const SHOW: &str = "mcp__coool-device__show";
    const SHOT: &str = "mcp__coool-device__browser_screenshot";
    fn turn_end() -> ChatEventKind {
        ChatEventKind::TurnEnd { duration_ms: 1, ok: true }
    }

    #[test]
    fn what_a_chat_shows() {
        let p = pictures(&chat(vec![
            said("u1"),
            start("a", SHOW, json!({"paths": ["a.png", "b.mp4", "c.html"], "caption": "After"}), None),
            end("a", true, "Shown"),
            start("b", SHOW, json!({"paths": ["gone.png"]}), None),
            end("b", false, "Nothing shown"),
            start("c", SHOW, json!({"paths": ["sub.png"]}), Some("agent")),
            end("c", true, "Shown"),
            start("d", "mcp__other__show", json!({"paths": ["other.png"]}), None),
            end("d", true, "Screenshot saved: /x/shot-1.png"),
            start("e", SHOW, json!({"paths": ["running.png"]}), None),
        ]));
        assert_eq!(p.len(), 1, "{p:?}");
        assert_eq!(p["a"], Shown { paths: vec!["a.png".into(), "b.mp4".into()], caption: Some("After".into()), own: false, seq: 3 });
    }

    #[test]
    fn its_own_screenshots_only_the_last_of_a_turn_that_showed_none() {
        let shot = |id: &str, n: u32| vec![start(id, SHOT, json!({}), None), end(id, true, &format!("Page text\nScreenshot saved: /c/shot-0.png\nmore\nScreenshot saved: /c/shot-{n}.png"))];
        let mut k = vec![said("u1")];
        k.extend(shot("a", 1));
        k.extend(shot("b", 2));
        assert!(pictures(&chat(k.clone())).is_empty(), "not while the turn runs");
        k.push(turn_end());
        let p = pictures(&chat(k.clone()));
        assert_eq!(p.len(), 1);
        assert_eq!(p["b"], Shown { paths: vec!["/c/shot-2.png".into()], caption: None, own: true, seq: 6 }, "sent again when the turn ends");
        // The next turn shows one itself: its own shots stay out.
        k.push(said("u2"));
        k.extend(shot("c", 3));
        k.extend([start("d", SHOW, json!({"path": "/c/shot-3.png"}), None), end("d", true, "Shown"), turn_end()]);
        let p = pictures(&chat(k));
        assert!(p.contains_key("b") && p.contains_key("d") && !p.contains_key("c"));
    }

    #[test]
    fn only_real_pictures_and_no_links_out() {
        let d = Dir::new();
        let cwd = d.0.join("p");
        let caps = d.0.join("captures");
        d.put("p/a.png", &png());
        d.put("p/fake.png", b"root:x:0:0");
        d.put("p/page.svg", b"<svg></svg>");
        d.put("p/empty.png", b"");
        let out = d.put("out.png", &png());
        let secret = d.put("elsewhere/private.png", &png());
        std::os::unix::fs::symlink(&secret, cwd.join("link.png")).unwrap();
        std::os::unix::fs::symlink("a.png", cwd.join("inner.png")).unwrap();
        std::fs::create_dir_all(cwd.join("dir.png")).unwrap();
        let shot = d.put("captures/shot-1.png", &png());
        let other = d.put("captures/notes.png", &png());
        std::os::unix::fs::symlink(&secret, caps.join("shot-2.png")).unwrap();
        let c = |p: &str, own| check(p, own, &cwd, &[], Some(&caps));
        let a = c("a.png", false).unwrap();
        assert!(coool_core::attach::valid_key(&a.key) && a.name == "a.png" && !a.video);
        assert!(c("inner.png", false).is_some(), "a link inside the folder");
        assert!(c(&out, false).is_some(), "a file elsewhere that `show` named, as on the Mac");
        for no in ["fake.png", "page.svg", "empty.png", "link.png", "dir.png", "gone.png"] {
            assert!(c(no, false).is_none(), "{no}");
        }
        assert!(c(&shot, true).is_some());
        for no in [other.as_str(), out.as_str(), &caps.join("shot-2.png").to_string_lossy()] {
            assert!(c(no, true).is_none(), "{no}");
        }
        // A file that became a link after the check isn't followed.
        let real = cwd.join("a.png");
        std::fs::remove_file(&real).unwrap();
        std::os::unix::fs::symlink(&secret, &real).unwrap();
        assert!(read(&real, "a.png").is_none());
    }

    #[test]
    fn served_only_by_a_key_the_chat_holds_and_as_it_was_shown() {
        let d = Dir::new();
        let cwd = d.0.join("p");
        // Its own bytes: a copy is kept by content, and other tests copy the plain one.
        let pic = [png(), b"served".to_vec()].concat();
        let a = d.put("p/a.png", &pic);
        // Chat numbers no other test uses.
        let (one, two) = (980_001, 980_002);
        let shown = pictures(&chat(vec![start("t", SHOW, json!({"paths": ["a.png"]}), None), end("t", true, "")]));
        let got = images(one, "t", &shown["t"], &cwd);
        let key = got[0]["key"].as_str().unwrap().to_string();
        assert_eq!(got, [json!({"key": key, "name": "a.png"})]);
        assert!(image(two, &key, &shown).is_none(), "another chat");
        assert!(image(one, "0123456789abcdef", &shown).is_none(), "another key");
        assert!(image(one, &a, &shown).is_none(), "a path");
        assert!(image(one, &key, &HashMap::new()).is_none(), "no item holds it");
        // Written over before any copy was made: refused rather than swapped.
        let mut other = pic.clone();
        other.extend(b"x");
        std::fs::write(&a, &other).unwrap();
        assert_eq!(image(one, &key, &shown), Some(Err("that picture has changed since it was shown".into())));
        std::fs::write(&a, &pic).unwrap();
        let first = image(one, &key, &shown).unwrap().unwrap();
        assert!(first.starts_with(&[0xff, 0xd8, 0xff]));
        // A copy was made: written over or deleted, the phone still gets what was shown, and the item keeps its key.
        std::fs::remove_file(&a).unwrap();
        assert_eq!(image(one, &key, &shown).unwrap().unwrap(), first);
        assert_eq!(images(one, "t", &shown["t"], &cwd)[0]["key"], json!(key));
    }

    #[test]
    fn copied_when_shown_and_only_with_a_phone() {
        let d = Dir::new();
        let cwd = d.0.join("p");
        let a = d.put("p/a.png", &png());
        let (with, without) = (980_003, 980_004);
        for (chat, on) in [(without, false), (with, true)] {
            assert!(!on_event(chat, &start("t", SHOW, json!({"paths": ["a.png"]}), None)));
            assert!(on_event(chat, &end("t", true, "")) && !on_event(chat, &end("t", true, "")));
            let dir = cwd.clone();
            copy_shown(move || on, move |_| Some(dir.clone()));
            let t0 = std::time::Instant::now();
            while QUEUE.lock().unwrap().as_ref().is_some_and(|q| q.busy) && t0.elapsed().as_secs() < 20 {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        let refs = |c: usize| store(|s| s.refs.get(&(c, "t".to_string(), "a.png".to_string())).cloned());
        assert!(refs(without).is_none());
        let key = refs(with).flatten().unwrap().key;
        std::fs::remove_file(&a).unwrap();
        let shown = pictures(&chat(vec![start("t", SHOW, json!({"paths": ["a.png"]}), None), end("t", true, "")]));
        assert!(image(with, &key, &shown).unwrap().is_ok());
    }

    #[test]
    fn a_movie_goes_as_a_still() {
        let d = Dir::new();
        let cwd = d.0.join("p");
        let a = d.put("p/run.mp4", include_bytes!("../capprobe/probe.mp4"));
        let chat_id = 980_005;
        let shown = pictures(&chat(vec![start("t", SHOW, json!({"paths": ["run.mp4"]}), None), end("t", true, "")]));
        let got = images(chat_id, "t", &shown["t"], &cwd);
        let key = got[0]["key"].as_str().unwrap().to_string();
        assert_eq!(got, [json!({"key": key, "name": "run.mp4", "video": true})]);
        // Written over before a still was taken: refused.
        std::fs::write(&a, [include_bytes!("../capprobe/probe.mp4").as_slice(), b"more"].concat()).unwrap();
        assert_eq!(image(chat_id, &key, &shown), Some(Err("that picture has changed since it was shown".into())));
        // Shown again: a still of what it is now.
        let again = pictures(&chat(vec![start("t2", SHOW, json!({"paths": ["run.mp4"]}), None), end("t2", true, "")]));
        let key = images(chat_id, "t2", &again["t2"], &cwd)[0]["key"].as_str().unwrap().to_string();
        assert!(image(chat_id, &key, &again).unwrap().unwrap().starts_with(&[0xff, 0xd8, 0xff]));
    }
}
