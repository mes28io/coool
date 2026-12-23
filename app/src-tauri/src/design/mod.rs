//! The Design panel's backend (APP_SPEC "Design panel"): design files of a project (`design/*.coool-design.json`),
//! kept open here with their undo history, changed only through [`coool_core::design::ops`] by the person (the panel's
//! commands) and agents (the `design_*` tools in `coool-device`, [`tools`]). Every step is written to disk at once
//! (a temporary file and a rename) and sent to the window as `design-changed`.
//!
//! Paths: a document lives in the project's `design/` folder; names and paths given by the panel or an agent are
//! resolved there and refused when they would leave it (`..`, absolute paths, symlinks out of the project).

pub mod fonts;
pub mod tools;

use coool_core::design::{self, Change, Doc, model::SUFFIX, ops};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};

use crate::device::Devices;

/// Largest design file coool opens.
const MAX_FILE: u64 = 40 * 1024 * 1024;
/// Undo steps kept per document.
const UNDO_DEPTH: usize = 200;
/// A write over another author's change within this long is noted.
const CONFLICT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Author {
    /// "person" or "agent"
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub chat: Option<usize>,
    #[serde(default)]
    pub provider: Option<String>,
    /// The tool call that did it, by the id the chat's events have (when the CLI sends it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<String>,
}

impl Author {
    pub fn person() -> Author {
        Author { kind: "person".into(), name: "You".into(), chat: None, provider: None, call: None }
    }
    /// The same person or the same chat (two chats of one provider are two authors), whatever the call.
    fn same(&self, o: &Author) -> bool {
        self.kind == o.kind && self.chat == o.chat
    }
}

struct Entry {
    label: String,
    before: Change,
    after: Change,
    touched: Vec<String>,
}

struct DocState {
    doc: Doc,
    version: u64,
    /// The file as coool last wrote or read it: its stamp and its content's hash.
    disk: Option<Stamp>,
    hash: Option<[u8; 32]>,
    undo: Vec<Entry>,
    redo: Vec<Entry>,
    /// (node, property) → who wrote it last, and when.
    writers: HashMap<(String, String), (Author, Instant)>,
}

/// What the person's panel shows in a chat (`design_sync`), for `design_context` and the tools' default file.
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct View {
    pub chat: usize,
    pub cwd: String,
    pub rel: String,
    #[serde(default)]
    pub page: String,
    #[serde(default)]
    pub selection: Vec<String>,
    #[serde(default)]
    pub pins: Vec<Pin>,
    #[serde(default)]
    pub viewport: Viewport,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Pin {
    pub n: u32,
    #[serde(default)]
    pub node: Option<String>,
    pub x: f64,
    pub y: f64,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Viewport {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub zoom: f64,
}

#[derive(Default)]
pub struct Designs {
    docs: Mutex<HashMap<PathBuf, Arc<Mutex<DocState>>>>,
    views: Mutex<HashMap<usize, View>>,
    renders: Mutex<HashMap<u64, mpsc::Sender<Result<String, String>>>>,
    next: AtomicU64,
    /// Chats whose panel an agent's call asked to open, and when.
    asked: Mutex<HashMap<usize, Instant>>,
}

/// What a step did, for the agent's answer.
pub struct Stepped {
    pub version: u64,
    pub applied: ops::Applied,
    pub notes: Vec<String>,
    pub rel: String,
}

/// What a write by `author` over `who`'s change of `what`, `secs` s before, says: (to the person, to `author`'s agent).
fn conflict(author: &Author, who: &Author, what: &str, secs: u64) -> (String, String) {
    if author.kind != "agent" {
        let t = format!("You changed {what} {secs} s after {}; yours is kept (last change wins).", who.name);
        return (t.clone(), t);
    }
    if who.kind != "agent" {
        return (
            format!("{} changed {what} {secs} s after you; theirs is kept (last change wins).", author.name),
            format!("You changed {what} {secs} s after the person did; your value replaced theirs (last change wins)."),
        );
    }
    let other = if who.name == author.name { format!("another {}", who.name) } else { who.name.clone() };
    let chat = who.chat.map(|c| format!(" (chat {c})")).unwrap_or_default();
    (
        format!("{} changed {what} {secs} s after {other}; the last change is kept.", author.name),
        format!("You changed {what} {secs} s after {other}{chat} did; your value replaced theirs (last change wins)."),
    )
}

// ---- paths ----

/// The project folder, canonical.
pub fn project_root(cwd: &str) -> Result<PathBuf, String> {
    if cwd.trim().is_empty() {
        return Err("this chat has no project folder".into());
    }
    let p = std::fs::canonicalize(cwd).map_err(|e| format!("the project folder {cwd} isn't there ({e})"))?;
    if !p.is_dir() {
        return Err(format!("{cwd} isn't a folder"));
    }
    Ok(p)
}

/// A name (`home`) or project-relative path (`design/home.coool-design.json`) as the file's project-relative path.
pub fn rel_of(name: &str) -> Result<String, String> {
    let t = name.trim().trim_start_matches("./");
    if t.is_empty() {
        return Err("give a design file name".into());
    }
    if t.starts_with('/') || t.starts_with('~') || t.split(['/', '\\']).any(|c| c == "..") || t.contains('\0') {
        return Err(format!("{name:?}: a design file is a name, or a path inside the project's design/ folder"));
    }
    if t.contains('/') {
        if !t.starts_with("design/") || !t.ends_with(SUFFIX) {
            return Err(format!("{name:?}: design files live in the project's design/ folder and end in {SUFFIX}"));
        }
        let stem = &t["design/".len()..t.len() - SUFFIX.len()];
        if stem.is_empty() || stem.contains('/') {
            return Err(format!("{name:?}: one file directly in design/"));
        }
        return Ok(t.to_string());
    }
    let stem = t.strip_suffix(SUFFIX).unwrap_or(t);
    let clean: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c.to_ascii_lowercase() } else { '-' }).collect();
    let clean = clean.trim_matches('-').to_string();
    if clean.is_empty() {
        return Err(format!("{name:?}: use letters, digits, - and _"));
    }
    Ok(format!("design/{clean}{SUFFIX}"))
}

/// `rel` inside `root`, checked: the `design/` folder (and the file, when it exists) are real places inside the
/// project, not symlinks out of it.
pub fn inside(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let path = root.join(rel);
    let mut at = root.to_path_buf();
    let parts: Vec<&str> = rel.split('/').collect();
    for (i, part) in parts.iter().enumerate() {
        at.push(part);
        match std::fs::symlink_metadata(&at) {
            Ok(m) if m.file_type().is_symlink() => return Err(format!("{} is a symlink; coool doesn't follow it", parts[..=i].join("/"))),
            Ok(m) if i + 1 < parts.len() && !m.is_dir() => return Err(format!("{} isn't a folder", parts[..=i].join("/"))),
            _ => {}
        }
    }
    Ok(path)
}

// ---- files: opened through the project folder, never following a symlink ----

/// What a file on disk looked like: any write changes it (`ctime` and the inode can't be set back by a program, so a
/// same-length rewrite in the same second still shows).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    len: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
    ino: u64,
}

impl Stamp {
    fn of(m: &std::fs::Metadata) -> Stamp {
        use std::os::unix::fs::MetadataExt;
        Stamp { len: m.len(), mtime: (m.mtime(), m.mtime_nsec()), ctime: (m.ctime(), m.ctime_nsec()), ino: m.ino() }
    }
}

fn cstr(s: &str) -> Result<std::ffi::CString, String> {
    std::ffi::CString::new(s).map_err(|_| format!("{s:?}: not a file name"))
}

fn os_err(what: &str) -> String {
    let e = std::io::Error::last_os_error();
    match e.raw_os_error() {
        Some(libc::ELOOP) | Some(libc::ENOTDIR) => format!("{what} is a symlink or not a folder; coool doesn't follow it"),
        _ => format!("{what}: {e}"),
    }
}

/// A folder of the project (`rel`, "" for the project itself) opened component by component without following a
/// symlink, so nothing swapped in later can send a write elsewhere. `create`: make missing folders.
fn open_dir(root: &Path, rel: &str, create: bool) -> Result<std::os::fd::OwnedFd, String> {
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    let r = std::ffi::CString::new(root.as_os_str().as_bytes()).map_err(|_| "bad project path".to_string())?;
    // SAFETY: plain open(2)/openat(2)/mkdirat(2) calls on valid C strings; each fd is owned right away.
    let mut fd = unsafe {
        let f = libc::open(r.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC);
        if f < 0 {
            return Err(os_err("the project folder"));
        }
        OwnedFd::from_raw_fd(f)
    };
    let mut so_far = String::new();
    for part in rel.split('/').filter(|p| !p.is_empty()) {
        if part == "." || part == ".." {
            return Err(format!("{rel}: a folder inside the project"));
        }
        if !so_far.is_empty() {
            so_far.push('/');
        }
        so_far.push_str(part);
        let c = cstr(part)?;
        use std::os::fd::AsRawFd;
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        let mut f = unsafe { libc::openat(fd.as_raw_fd(), c.as_ptr(), flags) };
        if f < 0 && create && std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT) {
            if unsafe { libc::mkdirat(fd.as_raw_fd(), c.as_ptr(), 0o755) } < 0 && std::io::Error::last_os_error().raw_os_error() != Some(libc::EEXIST) {
                return Err(os_err(&format!("can't make {so_far}")));
            }
            f = unsafe { libc::openat(fd.as_raw_fd(), c.as_ptr(), flags) };
        }
        if f < 0 {
            return Err(os_err(&so_far));
        }
        fd = unsafe { OwnedFd::from_raw_fd(f) };
    }
    Ok(fd)
}

fn split_rel(rel: &str) -> (&str, &str) {
    rel.rsplit_once('/').unwrap_or(("", rel))
}

/// Opens the file `name` in `dir` for reading, never through a symlink (and never blocking on a pipe).
fn open_in(dir: &std::os::fd::OwnedFd, name: &str) -> Result<Option<std::fs::File>, String> {
    use std::os::fd::{AsRawFd, FromRawFd};
    let c = cstr(name)?;
    let f = unsafe { libc::openat(dir.as_raw_fd(), c.as_ptr(), libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC) };
    if f < 0 {
        return match std::io::Error::last_os_error().raw_os_error() {
            Some(libc::ENOENT) => Ok(None),
            _ => Err(os_err(name)),
        };
    }
    let file = unsafe { std::fs::File::from_raw_fd(f) };
    let m = file.metadata().map_err(|e| e.to_string())?;
    if !m.is_file() {
        return Err(format!("{name} isn't a file"));
    }
    Ok(Some(file))
}

/// The stamp of project file `rel`, None when it isn't there.
pub fn stamp_in(root: &Path, rel: &str) -> Result<Option<Stamp>, String> {
    let (d, name) = split_rel(rel);
    let dir = match open_dir(root, d, false) {
        Ok(x) => x,
        Err(_) if !root.join(d).exists() => return Ok(None),
        Err(e) => return Err(e),
    };
    Ok(match open_in(&dir, name)? {
        Some(f) => Some(Stamp::of(&f.metadata().map_err(|e| e.to_string())?)),
        None => None,
    })
}

/// Project file `rel`'s bytes (at most `max`) and stamp; None when it isn't there.
pub fn read_in(root: &Path, rel: &str, max: u64) -> Result<Option<(Vec<u8>, Stamp)>, String> {
    use std::io::Read;
    let (d, name) = split_rel(rel);
    let dir = match open_dir(root, d, false) {
        Ok(x) => x,
        Err(_) if !root.join(d).exists() => return Ok(None),
        Err(e) => return Err(e),
    };
    let Some(mut f) = open_in(&dir, name)? else { return Ok(None) };
    let st = Stamp::of(&f.metadata().map_err(|e| e.to_string())?);
    if st.len > max {
        return Err(format!("{rel} is {} MB; coool opens files up to {} MB", st.len / 1_048_576, max / 1_048_576));
    }
    let mut b = Vec::with_capacity(st.len as usize);
    f.read_to_end(&mut b).map_err(|e| format!("can't read {rel}: {e}"))?;
    Ok(Some((b, st)))
}

/// What a write expects to replace.
#[derive(Clone, Copy, Debug)]
pub enum Expect {
    /// Whatever is there.
    Any,
    /// Exactly this (or nothing, with None): anything else is an outside change and nothing is written.
    Is(Option<Stamp>),
}

/// The write found the file changed by someone else just before it would have replaced it.
pub const CHANGED_OUTSIDE: &str = "changed on disk outside coool just now";

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Writes project file `rel` through a new temporary file in the same folder (created exclusively, never through a
/// symlink, its name unguessable) and a rename inside that one opened folder. Answers the new file's stamp.
pub fn write_in(root: &Path, rel: &str, bytes: &[u8], expect: Expect) -> Result<Stamp, String> {
    use std::io::Write;
    use std::os::fd::{AsRawFd, FromRawFd};
    let (d, name) = split_rel(rel);
    if name.is_empty() || name.starts_with(".tmp-") {
        return Err(format!("{rel}: not a file name"));
    }
    let dir = open_dir(root, d, true)?;
    let dfd = dir.as_raw_fd();
    let mut tmp = String::new();
    let mut file = None;
    for _ in 0..8 {
        let salt = format!("{:?}{}{}{:?}", Instant::now(), std::process::id(), TMP_SEQ.fetch_add(1, Ordering::Relaxed), std::thread::current().id());
        let h = sha2::Digest::finalize(sha2::Digest::chain_update(<sha2::Sha256 as sha2::Digest>::new(), salt.as_bytes()));
        tmp = format!(".{name}.tmp-{}", h.iter().take(8).map(|b| format!("{b:02x}")).collect::<String>());
        let c = cstr(&tmp)?;
        let f = unsafe { libc::openat(dfd, c.as_ptr(), libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC, 0o644 as libc::c_uint) };
        if f >= 0 {
            file = Some(unsafe { std::fs::File::from_raw_fd(f) });
            break;
        }
        if std::io::Error::last_os_error().raw_os_error() != Some(libc::EEXIST) {
            return Err(os_err(&format!("can't write {rel}")));
        }
    }
    let mut file = file.ok_or_else(|| format!("can't write {rel}: no free temporary name"))?;
    let ctmp = cstr(&tmp)?;
    let cname = cstr(name)?;
    let drop_tmp = || unsafe {
        libc::unlinkat(dfd, ctmp.as_ptr(), 0);
    };
    if let Err(e) = file.write_all(bytes).and_then(|_| file.sync_all()) {
        drop_tmp();
        return Err(format!("can't write {rel}: {e}"));
    }
    drop(file);
    if let Expect::Is(want) = expect {
        let now = match open_in(&dir, name) {
            Ok(f) => f.map(|f| f.metadata().map(|m| Stamp::of(&m))).transpose().map_err(|e| e.to_string()),
            Err(e) => Err(e),
        };
        if now.as_ref().ok() != Some(&want) {
            drop_tmp();
            return Err(match now {
                Err(e) => e,
                Ok(_) => format!("{rel} {CHANGED_OUTSIDE}; nothing was written (coool reads it again on the next call)"),
            });
        }
    }
    if unsafe { libc::renameat(dfd, ctmp.as_ptr(), dfd, cname.as_ptr()) } < 0 {
        let e = os_err(&format!("can't write {rel}"));
        drop_tmp();
        return Err(e);
    }
    let f = open_in(&dir, name)?.ok_or_else(|| format!("{rel} vanished right after it was written"))?;
    Ok(Stamp::of(&f.metadata().map_err(|e| e.to_string())?))
}

fn hash(b: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(b).into()
}

/// The project's design files, newest first: (rel, name, modified ms).
pub fn list(root: &Path) -> Vec<(String, String, u64)> {
    let mut out = Vec::new();
    let Ok(dir) = inside(root, "design") else { return out };
    if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_symlink()) {
        return out;
    }
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        let Some(stem) = n.strip_suffix(SUFFIX) else { continue };
        if stem.is_empty() || stem.starts_with('.') || e.file_type().map(|t| !t.is_file()).unwrap_or(true) {
            continue;
        }
        let ms = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0);
        out.push((format!("design/{n}"), stem.to_string(), ms));
    }
    out.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
    out
}

/// Project file `rel` as a document, with its stamp and content hash; None when it isn't there.
fn read_doc(root: &Path, rel: &str) -> Result<Option<(Doc, Stamp, [u8; 32])>, String> {
    let Some((b, st)) = read_in(root, rel, MAX_FILE)? else { return Ok(None) };
    let text = String::from_utf8(b).map_err(|_| format!("{rel}: not a design file (not text)"))?;
    let doc = Doc::parse(&text).map_err(|e| format!("{}: {e}", rel.rsplit('/').next().unwrap_or(rel)))?;
    Ok(Some((doc, st, hash(text.as_bytes()))))
}

impl Designs {
    pub(crate) fn emit(app: Option<&AppHandle>, event: &str, payload: Value) {
        if let Some(a) = app {
            let _ = a.emit_to("main", event, payload);
        }
    }

    /// The open document for `rel` in project `root` (read from disk, or made when `create`), refreshed when the file
    /// changed on disk since coool last wrote or read it. One state per file, however many calls race to open it.
    fn state(&self, app: Option<&AppHandle>, root: &Path, rel: &str, create: bool) -> Result<Arc<Mutex<DocState>>, String> {
        let path = inside(root, rel)?;
        let s = {
            let mut docs = self.docs.lock().unwrap();
            match docs.get(&path) {
                Some(s) => s.clone(),
                None => {
                    // First use, under the map's lock: two first calls can't make two states (one would lose its step).
                    let (doc, disk, h) = match read_doc(root, rel)? {
                        Some((d, st, h)) => (d, Some(st), Some(h)),
                        None if create => {
                            let d = Doc::default();
                            let text = d.to_text();
                            let st = write_in(root, rel, text.as_bytes(), Expect::Is(None))?;
                            (d, Some(st), Some(hash(text.as_bytes())))
                        }
                        None => {
                            return Err(format!("no design file {rel} in this project{}", {
                                let l = list(root);
                                if l.is_empty() { String::new() } else { format!(" (it has: {})", l.iter().map(|f| f.0.as_str()).collect::<Vec<_>>().join(", ")) }
                            }));
                        }
                    };
                    let st = Arc::new(Mutex::new(DocState { doc, version: 1, disk, hash: h, undo: vec![], redo: vec![], writers: HashMap::new() }));
                    docs.insert(path, st.clone());
                    return Ok(st);
                }
            }
        };
        let mut st = s.lock().unwrap();
        let now = stamp_in(root, rel)?;
        match now {
            Some(n) if Some(n) != st.disk => {
                // Something touched the file outside coool (an agent's file tools, git). The same bytes: nothing to do;
                // else read it again, and the history no longer applies.
                let (doc, stamp, h) = read_doc(root, rel)?.ok_or_else(|| format!("{rel} is gone from the project"))?;
                if Some(h) == st.hash {
                    st.disk = Some(stamp);
                } else {
                    st.doc = doc;
                    st.disk = Some(stamp);
                    st.hash = Some(h);
                    st.version += 1;
                    st.undo.clear();
                    st.redo.clear();
                    Self::emit(app, "design-changed", json!({ "path": path, "version": st.version, "change": { "nodes": {} }, "doc": st.doc, "kind": "reload", "canUndo": false, "canRedo": false }));
                }
            }
            None => {
                if !create {
                    return Err(format!("{rel} is gone from the project"));
                }
                let text = st.doc.to_text();
                st.disk = Some(write_in(root, rel, text.as_bytes(), Expect::Is(None))?);
                st.hash = Some(hash(text.as_bytes()));
            }
            _ => {}
        }
        drop(st);
        Ok(s)
    }

    /// Writes `doc` as `rel` over exactly what coool last saw there (an outside change in between is refused, and read
    /// on the next call).
    fn save(st: &mut DocState, root: &Path, rel: &str, doc: &Doc) -> Result<(), String> {
        let text = doc.to_text();
        match write_in(root, rel, text.as_bytes(), Expect::Is(st.disk)) {
            Ok(stamp) => {
                st.disk = Some(stamp);
                st.hash = Some(hash(text.as_bytes()));
                Ok(())
            }
            Err(e) => {
                if e.contains(CHANGED_OUTSIDE) {
                    // Make the next call read it.
                    st.disk = None;
                    st.hash = None;
                }
                Err(e)
            }
        }
    }

    /// The opened document: (real path, rel, doc, version, can undo, can redo).
    pub fn open(&self, app: Option<&AppHandle>, cwd: &str, rel: Option<&str>, create: bool) -> Result<Value, String> {
        let root = project_root(cwd)?;
        let rel = match rel {
            Some(r) => rel_of(r)?,
            None => match list(&root).first() {
                Some(f) => f.0.clone(),
                None if create => "design/main.coool-design.json".into(),
                None => return Err("this project has no design file yet".into()),
            },
        };
        let s = self.state(app, &root, &rel, create)?;
        let st = s.lock().unwrap();
        Ok(json!({ "path": root.join(&rel), "rel": rel, "doc": st.doc, "version": st.version, "canUndo": !st.undo.is_empty(), "canRedo": !st.redo.is_empty() }))
    }

    /// The watch on an open file (the panel asks every ~300 ms while the file is open): a stamp compare, and only
    /// when it moved a hash compare. Something outside coool wrote it (an agent's file tools, git, an editor):
    /// the document is read again, the history is cut there (the person's undo never reverts across the reload) and
    /// `design-changed` carries the whole document (`kind: "reload"`). coool's own writes carry the stamp and hash
    /// it just wrote, so they never count. Returns false when the file is gone (deleted or renamed), true otherwise;
    /// a file that doesn't parse is an error, with the open document untouched.
    pub fn check(&self, app: Option<&AppHandle>, cwd: &str, rel: &str) -> Result<bool, String> {
        let root = project_root(cwd)?;
        match self.state(app, &root, rel, false) {
            Ok(_) => Ok(true),
            Err(e) if e.contains("is gone from the project") => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// A read of the current document: (doc, version).
    pub fn read(&self, app: Option<&AppHandle>, cwd: &str, rel: &str) -> Result<(Doc, u64), String> {
        let root = project_root(cwd)?;
        let s = self.state(app, &root, rel, false)?;
        let st = s.lock().unwrap();
        Ok((st.doc.clone(), st.version))
    }

    /// What `ops`, a batch an agent may still be writing, would draw on `rel` as it is now (an empty document when the
    /// file isn't there): [`design::preview`]. Nothing is written, sent or remembered, and the document is free for
    /// everyone else while it is worked out.
    pub fn preview(&self, cwd: &str, rel: &str, ops_: &[Value], page: Option<&str>) -> Result<design::preview::Preview, String> {
        let root = project_root(cwd)?;
        let path = inside(&root, rel)?;
        // Not through `state`: that one opens the file for good and takes in an outside change.
        let open = self.docs.lock().unwrap().get(&path).cloned();
        let doc = match open {
            Some(s) => s.lock().unwrap().doc.clone(),
            None => read_doc(&root, rel)?.map(|(d, ..)| d).unwrap_or_default(),
        };
        Ok(design::preview::preview(&doc, ops_, page))
    }

    /// Applies `ops` as one undo step by `author`. `page`: where top-level creations go.
    pub fn apply(&self, app: Option<&AppHandle>, cwd: &str, rel: &str, ops_: &[Value], label: &str, author: &Author, page: Option<&str>, create: bool) -> Result<Stepped, String> {
        let root = project_root(cwd)?;
        let s = self.state(app, &root, rel, create)?;
        let mut st = s.lock().unwrap();
        let applied = ops::apply_by(&st.doc, ops_, page, &author.name)?;
        let path = root.join(rel);
        if applied.after.is_empty() {
            return Ok(Stepped { version: st.version, applied, notes: vec!["Nothing changed (the document already looked like that).".into()], rel: rel.to_string() });
        }
        // Who changed what: a write over another author's change of the last few seconds is noted on both sides.
        let now = Instant::now();
        let (mut notes, mut agent_notes) = (Vec::new(), Vec::new());
        let mut seen = std::collections::BTreeSet::new();
        for (id, prop) in &applied.writes {
            let key = (id.clone(), prop.clone());
            if let Some((who, at)) = st.writers.get(&key)
                && !who.same(author)
                && now.duration_since(*at) < CONFLICT
                && seen.insert(key.clone())
            {
                let name = st.doc.nodes.get(id).map(|n| n.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| id.clone());
                let secs = now.duration_since(*at).as_secs().max(1);
                let (note, agent_note) = conflict(author, who, &format!("{prop} on “{name}”"), secs);
                notes.push(note);
                agent_notes.push(agent_note);
            }
            st.writers.insert(key, (author.clone(), now));
        }
        st.writers.retain(|_, (_, at)| now.duration_since(*at) < CONFLICT);
        Self::save(&mut st, &root, rel, &applied.doc)?;
        st.doc = applied.doc.clone();
        st.version += 1;
        let mut touched = applied.created.clone();
        touched.extend(applied.updated().into_iter().filter(|u| !u.contains('.')));
        touched.truncate(400);
        st.undo.push(Entry { label: label.to_string(), before: applied.before.clone(), after: applied.after.clone(), touched: touched.clone() });
        if st.undo.len() > UNDO_DEPTH {
            st.undo.remove(0);
        }
        st.redo.clear();
        Self::emit(
            app,
            "design-changed",
            json!({ "path": path, "version": st.version, "change": applied.after, "author": author, "label": label, "kind": "step", "canUndo": true, "canRedo": false, "touched": touched }),
        );
        for n in &notes {
            Self::emit(app, "design-note", json!({ "path": path, "text": n }));
        }
        Ok(Stepped { version: st.version, applied, notes: agent_notes, rel: rel.to_string() })
    }

    /// Undo (`redo` false) or redo the document's last step, whoever made it: (version, label).
    pub fn undo(&self, app: Option<&AppHandle>, cwd: &str, rel: &str, redo: bool) -> Result<Option<(u64, String)>, String> {
        let root = project_root(cwd)?;
        let s = self.state(app, &root, rel, false)?;
        let mut st = s.lock().unwrap();
        // Taken off its list only once the file has it: a failed write keeps the step.
        let Some(e) = (if redo { st.redo.last() } else { st.undo.last() }) else { return Ok(None) };
        let change = (if redo { &e.after } else { &e.before }).clone();
        let label = e.label.clone();
        let touched = e.touched.clone();
        let mut doc = st.doc.clone();
        change.apply(&mut doc);
        if let Err(err) = doc.check() {
            // A history that no longer fits (shouldn't happen): keep the document, drop the history.
            st.undo.clear();
            st.redo.clear();
            return Err(format!("couldn't {} that step ({err}); the history was cleared", if redo { "redo" } else { "undo" }));
        }
        let path = root.join(rel);
        Self::save(&mut st, &root, rel, &doc)?;
        st.doc = doc;
        st.version += 1;
        let payload = json!({ "path": path, "version": st.version, "change": change, "label": label, "kind": if redo { "redo" } else { "undo" }, "touched": touched });
        if redo {
            let e = st.redo.pop().unwrap();
            st.undo.push(e);
        } else {
            let e = st.undo.pop().unwrap();
            st.redo.push(e);
        }
        let mut p = payload;
        p["canUndo"] = json!(!st.undo.is_empty());
        p["canRedo"] = json!(!st.redo.is_empty());
        Self::emit(app, "design-changed", p);
        Ok(Some((st.version, label)))
    }

    /// The panel's measured text boxes.
    pub fn measure(&self, app: Option<&AppHandle>, cwd: &str, rel: &str, sizes: &BTreeMap<String, (f64, f64)>) -> Result<(), String> {
        let root = project_root(cwd)?;
        let s = self.state(app, &root, rel, false)?;
        let mut st = s.lock().unwrap();
        let Some(m) = ops::measure(&st.doc, sizes) else { return Ok(()) };
        // In memory only: drawing or reading a design never writes its file. The sizes reach the file with the
        // next step (anyone's), which writes the whole document.
        let path = root.join(rel);
        st.doc = m.doc;
        st.version += 1;
        Self::emit(app, "design-changed", json!({ "path": path, "version": st.version, "change": m.after, "kind": "measure", "canUndo": !st.undo.is_empty(), "canRedo": !st.redo.is_empty() }));
        Ok(())
    }

    pub fn sync(&self, v: View) {
        self.views.lock().unwrap().insert(v.chat, v);
    }
    pub fn unsync(&self, chat: usize) {
        self.views.lock().unwrap().remove(&chat);
    }
    pub fn view(&self, chat: usize) -> Option<View> {
        self.views.lock().unwrap().get(&chat).cloned()
    }

    /// Asks the window to open `chat`'s Design panel (an agent's design call while it isn't showing; at most every 30 s).
    pub fn ask_open(&self, app: Option<&AppHandle>, chat: usize, rel: &str) {
        if self.views.lock().unwrap().contains_key(&chat) {
            return;
        }
        let mut asked = self.asked.lock().unwrap();
        if asked.get(&chat).is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
            return;
        }
        asked.insert(chat, Instant::now());
        Self::emit(app, "design-open", json!({ "chat": chat, "rel": rel }));
    }

    /// A PNG (base64) of `node` drawn by the panel's renderer (the same one the person sees).
    pub fn render(&self, app: Option<&AppHandle>, cwd: &str, rel: &str, node: &str, scale: f64, max: f64) -> Result<String, String> {
        self.render_as(app, cwd, rel, node, scale, max, "png")
    }

    /// `render` as `format` (png or jpeg), base64.
    #[allow(clippy::too_many_arguments)]
    pub fn render_as(&self, app: Option<&AppHandle>, cwd: &str, rel: &str, node: &str, scale: f64, max: f64, format: &str) -> Result<String, String> {
        let app = app.ok_or("rendering needs the coool app's window")?;
        let req = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx, rx) = mpsc::channel();
        self.renders.lock().unwrap().insert(req, tx);
        let _ = app.emit_to("main", "design-render", json!({ "req": req, "cwd": cwd, "rel": rel, "node": node, "scale": scale, "max": max, "format": format }));
        let r = rx.recv_timeout(Duration::from_secs(20));
        self.renders.lock().unwrap().remove(&req);
        match r {
            Ok(r) => r,
            Err(_) => Err("the window didn't draw it within 20 s (is coool's window open?); try again".into()),
        }
    }

    pub fn render_done(&self, req: u64, r: Result<String, String>) {
        if let Some(tx) = self.renders.lock().unwrap().remove(&req) {
            let _ = tx.send(r);
        }
    }
}

// ---- exports and assets ----

/// A file name for a node ("Sign up" → "SignUp"), as the code exporters name components.
fn file_stem(doc: &Doc, node: &str) -> String {
    let name = doc.nodes.get(node).map(|n| n.name.clone()).unwrap_or_default();
    let s: String = name.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).map(|w| {
        let mut c = w.chars();
        c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default()
    }).collect();
    if s.is_empty() { "Design".into() } else if s.starts_with(|c: char| c.is_ascii_digit()) { format!("View{s}") } else { s }
}

/// Writes `node` as `format` into `out` (project-relative folder, default `design/exports`). `png`: the renderer's
/// base64 picture for the png (PNG), jpg and pdf (JPEG) formats. Answers the files written (project-relative).
/// The project-relative files an export of `node` as `format` into `out` would write, without writing anything.
pub fn export_names(doc: &Doc, node: &str, format: &str, out: Option<&str>) -> Result<Vec<String>, String> {
    if !doc.nodes.contains_key(node) {
        return Err(format!("no node [{node}]"));
    }
    let folder = export_folder(out);
    let stem = file_stem(doc, node);
    let names = match format {
        "svg" | "png" | "jpg" | "pdf" => vec![format!("{stem}.{format}")],
        "react" => {
            let (name, _, _) = design::code::react(doc, node)?;
            vec![format!("{name}.tsx"), format!("{name}.css")]
        }
        "swiftui" => vec![format!("{}.swift", design::code::swiftui(doc, node)?.0)],
        f => return Err(format!("format is png, jpg, pdf, svg, react or swiftui, not {f:?}")),
    };
    Ok(names.into_iter().map(|n| format!("{folder}/{n}")).collect())
}

fn export_folder(out: Option<&str>) -> String {
    out.unwrap_or("design/exports").trim().trim_start_matches("./").trim_end_matches('/').to_string()
}

/// Where coool lists the files its design exports wrote (project-relative), so it can tell them from the person's.
const EXPORTS_MANIFEST: &str = "design/.exports.json";

fn export_manifest(root: &Path) -> Vec<String> {
    let Ok(dir) = open_dir(root, "design", false) else { return vec![] };
    let Ok(Some(mut f)) = open_in(&dir, ".exports.json") else { return vec![] };
    let mut s = String::new();
    let _ = std::io::Read::read_to_string(&mut f, &mut s);
    serde_json::from_str(&s).unwrap_or_default()
}

/// The files among `names` that exist and weren't written by a design export (design/exports is design's own).
pub fn export_conflicts(root: &Path, names: &[String]) -> Vec<String> {
    let made = export_manifest(root);
    names
        .iter()
        .filter(|rel| !rel.starts_with("design/exports/") && !made.contains(rel))
        .filter(|rel| {
            let (d, name) = split_rel(rel);
            open_dir(root, d, false).ok().is_some_and(|dir| !matches!(open_in(&dir, name), Ok(None)))
        })
        .cloned()
        .collect()
}

/// Writes `node` as `format` (see `export_names`). A file there that a design export didn't make is only replaced
/// with `overwrite`.
#[allow(clippy::too_many_arguments)]
pub fn export_to(root: &Path, rel: &str, doc: &Doc, node: &str, format: &str, out: Option<&str>, png: Option<&str>, overwrite: bool) -> Result<Vec<String>, String> {
    if !overwrite {
        let names = export_names(doc, node, format, out)?;
        let taken = export_conflicts(root, &names);
        if !taken.is_empty() {
            return Err(format!("{} already exists and wasn't made by a design export; export somewhere else (default design/exports), or pass overwrite: true to replace it", taken.join(" and ")));
        }
    }
    let written = export(root, rel, doc, node, format, out, png)?;
    let mut made = export_manifest(root);
    let before = made.len();
    for w in &written {
        if !w.starts_with("design/exports/") && !made.contains(w) {
            made.push(w.clone());
        }
    }
    if made.len() > before {
        let text = serde_json::to_string_pretty(&made).unwrap_or_default() + "\n";
        write_in(root, EXPORTS_MANIFEST, text.as_bytes(), Expect::Any)?;
    }
    Ok(written)
}

fn export(root: &Path, rel: &str, doc: &Doc, node: &str, format: &str, out: Option<&str>, png: Option<&str>) -> Result<Vec<String>, String> {
    if !doc.nodes.contains_key(node) {
        return Err(format!("no node [{node}] in {rel}"));
    }
    let folder = export_folder(out);
    export_folder_ok(&folder)?;
    let stem = file_stem(doc, node);
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    match format {
        "svg" => {
            let depth = folder.split('/').count();
            let up = "../".repeat(depth);
            let svg = design::svg::export(doc, node, &|p| format!("{up}{p}"))?;
            files.push((format!("{stem}.svg"), svg.into_bytes()));
        }
        "react" => {
            let (name, tsx, css) = design::code::react(doc, node)?;
            files.push((format!("{name}.tsx"), tsx.into_bytes()));
            files.push((format!("{name}.css"), css.into_bytes()));
        }
        "swiftui" => {
            let (name, swift) = design::code::swiftui(doc, node)?;
            files.push((format!("{name}.swift"), swift.into_bytes()));
        }
        "png" => {
            use base64::Engine;
            let b = base64::engine::general_purpose::STANDARD.decode(png.ok_or("no picture to write")?.trim()).map_err(|e| format!("bad PNG data: {e}"))?;
            if !b.starts_with(b"\x89PNG") {
                return Err("bad PNG data".into());
            }
            files.push((format!("{stem}.png"), b));
        }
        "jpg" | "pdf" => {
            use base64::Engine;
            let b = base64::engine::general_purpose::STANDARD.decode(png.ok_or("no picture to write")?.trim()).map_err(|e| format!("bad JPEG data: {e}"))?;
            let (pw, ph) = jpeg_size(&b).ok_or("bad JPEG data")?;
            if format == "jpg" {
                files.push((format!("{stem}.jpg"), b));
            } else {
                // The page is the layer's size in points (its turned box when turned), the picture filling it.
                let n = &doc.nodes[node];
                let (x0, _, x1, _) = design::model::turned_box(n.x, n.y, n.w, n.h, n.rotation);
                let w = (x1 - x0).max(1.0);
                let h = w * ph as f64 / pw as f64;
                files.push((format!("{stem}.pdf"), pdf_of_jpeg(&b, pw, ph, w, h)));
            }
        }
        f => return Err(format!("format is png, jpg, pdf, svg, react or swiftui, not {f:?}")),
    }
    // Every file checked before any is written (a React export is two files: both or neither).
    let dir = open_dir(root, &folder, true)?;
    for (name, _) in &files {
        if let Err(e) = open_in(&dir, name) {
            return Err(format!("{folder}/{name}: {e}"));
        }
    }
    drop(dir);
    let mut written = Vec::new();
    for (name, bytes) in files {
        let rel = format!("{folder}/{name}");
        write_in(root, &rel, &bytes, Expect::Any)?;
        written.push(rel);
    }
    Ok(written)
}

/// A baseline or progressive JPEG's pixel size, from its frame header.
pub(crate) fn jpeg_size(b: &[u8]) -> Option<(u32, u32)> {
    if !b.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut i = 2;
    while i + 9 < b.len() {
        if b[i] != 0xFF {
            return None;
        }
        let m = b[i + 1];
        if m == 0xFF {
            i += 1;
            continue;
        }
        let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        // SOF0..SOF15 except DHT (C4), JPG (C8) and DAC (CC).
        if (0xC0..=0xCF).contains(&m) && !matches!(m, 0xC4 | 0xC8 | 0xCC) {
            let h = u16::from_be_bytes([b[i + 5], b[i + 6]]) as u32;
            let w = u16::from_be_bytes([b[i + 7], b[i + 8]]) as u32;
            return (w > 0 && h > 0).then_some((w, h));
        }
        i += 2 + len;
    }
    None
}

/// A one-page PDF (`w` × `h` points) whose page is the JPEG `jpg` (`pw` × `ph` pixels, RGB), stretched to fill it.
pub(crate) fn pdf_of_jpeg(jpg: &[u8], pw: u32, ph: u32, w: f64, h: f64) -> Vec<u8> {
    let f = |v: f64| format!("{:.3}", v).trim_end_matches('0').trim_end_matches('.').to_string();
    let content = format!("q {} 0 0 {} 0 0 cm /Im0 Do Q\n", f(w), f(h));
    let mut out: Vec<u8> = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offs = Vec::new();
    let mut obj = |out: &mut Vec<u8>, head: String, stream: Option<&[u8]>| {
        offs.push(out.len());
        out.extend_from_slice(head.as_bytes());
        if let Some(st) = stream {
            out.extend_from_slice(b"stream\n");
            out.extend_from_slice(st);
            out.extend_from_slice(b"\nendstream\n");
        }
        out.extend_from_slice(b"endobj\n");
    };
    obj(&mut out, "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\n".into(), None);
    obj(&mut out, "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\n".into(), None);
    obj(&mut out, format!("3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources << /XObject << /Im0 4 0 R >> >> /Contents 5 0 R >>\n", f(w), f(h)), None);
    obj(&mut out, format!("4 0 obj\n<< /Type /XObject /Subtype /Image /Width {pw} /Height {ph} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\n", jpg.len()), Some(jpg));
    obj(&mut out, format!("5 0 obj\n<< /Length {} >>\n", content.len()), Some(content.as_bytes()));
    let xref = out.len();
    let mut tail = format!("xref\n0 {}\n0000000000 65535 f \n", offs.len() + 1);
    for o in &offs {
        tail.push_str(&format!("{o:010} 00000 n \n"));
    }
    tail.push_str(&format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offs.len() + 1));
    out.extend_from_slice(tail.as_bytes());
    out
}

/// Repository and tool metadata folders an export never writes into (any letter case: macOS folders ignore it).
const METADATA: &[&str] = &[".git", ".hg", ".svn", ".jj", ".bzr", "_darcs", ".fossil", ".pijul", ".coool", ".claude", ".codex", ".vscode", ".idea", "node_modules"];

/// `folder` (project-relative) is a plain folder of the project an export may write into.
pub fn export_folder_ok(folder: &str) -> Result<(), String> {
    let bad = folder.is_empty()
        || folder.starts_with('/')
        || folder.starts_with('~')
        || folder.contains('\\')
        || folder.contains('\0')
        || folder.split('/').any(|c| c.is_empty() || c == "." || c == ".." || METADATA.iter().any(|m| c.eq_ignore_ascii_case(m)));
    if bad {
        return Err(format!("out {folder:?}: a folder inside the project, like design/exports or src/components (not repository or tool folders)"));
    }
    Ok(())
}

const IMAGE_EXT: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "svg", "heic"];

fn mime(ext: &str) -> &'static str {
    match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "heic" => "image/heic",
        _ => "application/octet-stream",
    }
}

/// A project image as a data URL (the canvas draws it).
pub fn asset(root: &Path, rel: &str) -> Result<String, String> {
    use base64::Engine;
    let t = rel.trim();
    if t.starts_with('/') || t.split('/').any(|c| c == ".." || c.is_empty()) {
        return Err(format!("{rel}: a path inside the project"));
    }
    let p = inside(root, t)?;
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if !IMAGE_EXT.contains(&ext.as_str()) {
        return Err(format!("{rel} isn't a picture"));
    }
    let m = std::fs::metadata(&p).map_err(|e| format!("{rel}: {e}"))?;
    if m.len() > 30 * 1024 * 1024 {
        return Err(format!("{rel} is over 30 MB"));
    }
    let b = std::fs::read(&p).map_err(|e| format!("{rel}: {e}"))?;
    Ok(format!("data:{};base64,{}", mime(&ext), base64::engine::general_purpose::STANDARD.encode(b)))
}

/// Pixel size from a PNG, GIF or JPEG header.
pub fn image_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() > 24 && b.starts_with(b"\x89PNG") {
        return Some((u32::from_be_bytes(b[16..20].try_into().ok()?), u32::from_be_bytes(b[20..24].try_into().ok()?)));
    }
    if b.len() > 10 && b.starts_with(b"GIF") {
        return Some((u16::from_le_bytes([b[6], b[7]]) as u32, u16::from_le_bytes([b[8], b[9]]) as u32));
    }
    if b.len() > 4 && b[0] == 0xFF && b[1] == 0xD8 {
        let mut i = 2;
        while i + 9 < b.len() {
            if b[i] != 0xFF {
                i += 1;
                continue;
            }
            let m = b[i + 1];
            let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
            if (0xC0..=0xCF).contains(&m) && m != 0xC4 && m != 0xC8 && m != 0xCC {
                return Some((u16::from_be_bytes([b[i + 7], b[i + 8]]) as u32, u16::from_be_bytes([b[i + 5], b[i + 6]]) as u32));
            }
            i += 2 + len;
        }
    }
    None
}

/// Copies a picture the person picked into `design/assets/` (a new name when one is taken): (rel, w, h).
pub fn import_image(root: &Path, from: &Path) -> Result<(String, u32, u32), String> {
    let ext = from.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if !IMAGE_EXT.contains(&ext.as_str()) {
        return Err("pick a PNG, JPEG, GIF, WebP, HEIC or SVG picture".into());
    }
    let m = std::fs::metadata(from).map_err(|e| format!("can't read the picture: {e}"))?;
    if !m.is_file() || m.len() > 30 * 1024 * 1024 {
        return Err("pick a picture file of at most 30 MB".into());
    }
    let b = std::fs::read(from).map_err(|e| format!("can't read the picture: {e}"))?;
    let stem: String = from.file_stem().and_then(|s| s.to_str()).unwrap_or("image").chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c.to_ascii_lowercase() } else { '-' }).collect();
    let stem = stem.trim_matches('-').chars().take(40).collect::<String>();
    let stem = if stem.is_empty() { "image".to_string() } else { stem };
    let dir = inside(root, "design/assets")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut name = format!("{stem}.{ext}");
    let mut i = 2;
    while dir.join(&name).exists() {
        if std::fs::read(dir.join(&name)).is_ok_and(|x| x == b) {
            break; // the same picture: reuse it
        }
        name = format!("{stem}-{i}.{ext}");
        i += 1;
    }
    let rel = format!("design/assets/{name}");
    inside(root, &rel)?;
    if read_in(root, &rel, 64 * 1024 * 1024)?.is_none() {
        write_in(root, &rel, &b, Expect::Is(None))?;
    }
    let (w, h) = image_size(&b).unwrap_or((200, 200));
    Ok((rel, w, h))
}

// ---- commands (the panel) ----

fn app_of(devices: &Devices) -> Option<&AppHandle> {
    devices.app_handle()
}

#[tauri::command]
pub fn design_list(cwd: String) -> Result<Vec<Value>, String> {
    let root = project_root(&cwd)?;
    Ok(list(&root).into_iter().map(|(rel, name, ms)| json!({ "rel": rel, "name": name, "modified": ms })).collect())
}

#[tauri::command]
pub fn design_open(devices: State<'_, Arc<Devices>>, cwd: String, rel: Option<String>, create: Option<bool>) -> Result<Value, String> {
    devices.design.open(app_of(&devices), &cwd, rel.as_deref(), create.unwrap_or(false))
}

/// Off the main thread: a big boolean or flatten may take a moment, and the window keeps drawing meanwhile.
#[tauri::command]
pub async fn design_apply(devices: State<'_, Arc<Devices>>, cwd: String, rel: String, ops: Vec<Value>, label: String) -> Result<Value, String> {
    let rel = rel_of(&rel)?;
    let d = devices.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let s = d.design.apply(app_of(&d), &cwd, &rel, &ops, &label, &Author::person(), None, false)?;
        Ok(json!({ "version": s.version }))
    })
    .await
    .map_err(|e| format!("the change didn't finish: {e}"))?
}

/// The canvas's sketch of a step an agent still writes (several times a second, off the main thread).
#[tauri::command]
pub async fn design_preview(devices: State<'_, Arc<Devices>>, cwd: String, rel: String, ops: Vec<Value>, page: Option<String>) -> Result<design::preview::Preview, String> {
    let rel = rel_of(&rel)?;
    let d = devices.inner().clone();
    tauri::async_runtime::spawn_blocking(move || d.design.preview(&cwd, &rel, &ops, page.as_deref())).await.map_err(|e| format!("the preview didn't finish: {e}"))?
}

#[tauri::command]
pub fn design_undo(devices: State<'_, Arc<Devices>>, cwd: String, rel: String) -> Result<Option<Value>, String> {
    let rel = rel_of(&rel)?;
    Ok(devices.design.undo(app_of(&devices), &cwd, &rel, false)?.map(|(v, l)| json!({ "version": v, "label": l })))
}

#[tauri::command]
pub fn design_redo(devices: State<'_, Arc<Devices>>, cwd: String, rel: String) -> Result<Option<Value>, String> {
    let rel = rel_of(&rel)?;
    Ok(devices.design.undo(app_of(&devices), &cwd, &rel, true)?.map(|(v, l)| json!({ "version": v, "label": l })))
}

#[tauri::command]
pub fn design_check(devices: State<'_, Arc<Devices>>, cwd: String, rel: String) -> Result<bool, String> {
    let rel = rel_of(&rel)?;
    devices.design.check(app_of(&devices), &cwd, &rel)
}

#[tauri::command]
pub fn design_measure(devices: State<'_, Arc<Devices>>, cwd: String, rel: String, sizes: BTreeMap<String, (f64, f64)>) -> Result<(), String> {
    let rel = rel_of(&rel)?;
    devices.design.measure(app_of(&devices), &cwd, &rel, &sizes)
}

#[tauri::command]
pub fn design_sync(devices: State<'_, Arc<Devices>>, view: View) {
    devices.design.sync(view);
}

#[tauri::command]
pub fn design_unsync(devices: State<'_, Arc<Devices>>, chat: usize) {
    devices.design.unsync(chat);
}

#[tauri::command]
pub fn design_asset(cwd: String, rel: String) -> Result<String, String> {
    asset(&project_root(&cwd)?, &rel)
}

#[tauri::command]
pub fn design_import_image(cwd: String, from: String) -> Result<Value, String> {
    let (rel, w, h) = import_image(&project_root(&cwd)?, Path::new(&from))?;
    Ok(json!({ "rel": rel, "w": w, "h": h }))
}

#[tauri::command]
pub fn design_export(devices: State<'_, Arc<Devices>>, cwd: String, rel: String, node: String, format: String, png: Option<String>) -> Result<Vec<String>, String> {
    let rel = rel_of(&rel)?;
    let root = project_root(&cwd)?;
    let (doc, _) = devices.design.read(app_of(&devices), &cwd, &rel)?;
    export_to(&root, &rel, &doc, &node, &format, None, png.as_deref(), false)
}

#[tauri::command]
pub fn design_render_done(devices: State<'_, Arc<Devices>>, req: u64, png: Option<String>, error: Option<String>) {
    let r = match (png, error) {
        (Some(p), _) if !p.is_empty() => Ok(p),
        (_, Some(e)) => Err(e),
        _ => Err("the renderer drew nothing".into()),
    };
    devices.design.render_done(req, r);
}

/// The system's font families (the text inspector's list).
#[tauri::command]
pub fn design_fonts(app: AppHandle) -> Result<Vec<fonts::Family>, String> {
    fonts::fonts(Some(&app))
}

#[tauri::command]
pub fn design_reveal(cwd: String, rel: String) -> Result<(), String> {
    let root = project_root(&cwd)?;
    let rel = rel.trim().trim_matches('/');
    if rel.split('/').any(|c| c == "..") {
        return Err("a path inside the project".into());
    }
    let p = inside(&root, rel)?;
    std::process::Command::new("/usr/bin/open").arg("-R").arg(&p).status().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests;
