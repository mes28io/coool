//! The Design panel's backend (APP_SPEC "Design panel"): design files of a project (`design/*.coool-design.json`),
//! kept open here with their undo history, changed only through [`coool_core::design::ops`] by the person (the panel's
//! commands) and agents (the `design_*` tools in `coool-device`, [`tools`]). Every step is written to disk at once
//! (a temporary file and a rename) and sent to the window as `design-changed`.
//!
//! Paths: a document lives in the project's `design/` folder; names and paths given by the panel or an agent are
//! resolved there and refused when they would leave it (`..`, absolute paths, symlinks out of the project).

pub mod tools;

use coool_core::design::{self, Change, Doc, model::SUFFIX, ops};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime};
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
}

impl Author {
    pub fn person() -> Author {
        Author { kind: "person".into(), name: "You".into(), chat: None, provider: None }
    }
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
    /// (length, modified) of what coool last wrote or read.
    disk: Option<(u64, SystemTime)>,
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

fn stamp(path: &Path) -> Option<(u64, SystemTime)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.len(), m.modified().ok()?))
}

/// Writes through a temporary file in the same folder and a rename.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path.parent().ok_or("no folder")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("can't make {}: {e}", dir.display()))?;
    let tmp = dir.join(format!(".{}.tmp-{}", path.file_name().and_then(|n| n.to_str()).unwrap_or("design"), std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("can't write {}: {e}", path.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("can't write {}: {e}", path.display())
    })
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

fn read_doc(path: &Path) -> Result<Doc, String> {
    let m = std::fs::metadata(path).map_err(|e| format!("can't read {}: {e}", path.display()))?;
    if m.len() > MAX_FILE {
        return Err(format!("{} is {} MB; coool opens design files up to {} MB", path.display(), m.len() / 1_048_576, MAX_FILE / 1_048_576));
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("can't read {}: {e}", path.display()))?;
    Doc::parse(&text).map_err(|e| format!("{}: {e}", path.file_name().and_then(|n| n.to_str()).unwrap_or("design file")))
}

impl Designs {
    fn emit(app: Option<&AppHandle>, event: &str, payload: Value) {
        if let Some(a) = app {
            let _ = a.emit_to("main", event, payload);
        }
    }

    /// The open document for `rel` in project `root` (read from disk, or made when `create`), refreshed when the file
    /// changed on disk since coool last wrote or read it.
    fn state(&self, app: Option<&AppHandle>, root: &Path, rel: &str, create: bool) -> Result<Arc<Mutex<DocState>>, String> {
        let path = inside(root, rel)?;
        let existing = self.docs.lock().unwrap().get(&path).cloned();
        if let Some(s) = existing {
            let mut st = s.lock().unwrap();
            let now = stamp(&path);
            if now.is_some() && now != st.disk {
                // Changed outside coool (an agent's file tools, git): read it again; the history no longer applies.
                let doc = read_doc(&path)?;
                st.doc = doc;
                st.disk = now;
                st.version += 1;
                st.undo.clear();
                st.redo.clear();
                Self::emit(app, "design-changed", json!({ "path": path, "version": st.version, "change": { "nodes": {} }, "doc": st.doc, "kind": "reload", "canUndo": false, "canRedo": false }));
            } else if now.is_none() {
                if !create {
                    return Err(format!("{rel} is gone from the project"));
                }
                write_atomic(&path, st.doc.to_text().as_bytes())?;
                st.disk = stamp(&path);
            }
            drop(st);
            return Ok(s);
        }
        let doc = if path.exists() {
            read_doc(&path)?
        } else if create {
            let d = Doc::default();
            write_atomic(&path, d.to_text().as_bytes())?;
            d
        } else {
            return Err(format!("no design file {rel} in this project{}", {
                let l = list(root);
                if l.is_empty() { String::new() } else { format!(" (it has: {})", l.iter().map(|f| f.0.as_str()).collect::<Vec<_>>().join(", ")) }
            }));
        };
        let st = Arc::new(Mutex::new(DocState { doc, version: 1, disk: stamp(&path), undo: vec![], redo: vec![], writers: HashMap::new() }));
        self.docs.lock().unwrap().insert(path, st.clone());
        Ok(st)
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

    /// A read of the current document: (doc, version).
    pub fn read(&self, app: Option<&AppHandle>, cwd: &str, rel: &str) -> Result<(Doc, u64), String> {
        let root = project_root(cwd)?;
        let s = self.state(app, &root, rel, false)?;
        let st = s.lock().unwrap();
        Ok((st.doc.clone(), st.version))
    }

    /// Applies `ops` as one undo step by `author`. `page`: where top-level creations go.
    pub fn apply(&self, app: Option<&AppHandle>, cwd: &str, rel: &str, ops_: &[Value], label: &str, author: &Author, page: Option<&str>, create: bool) -> Result<Stepped, String> {
        let root = project_root(cwd)?;
        let s = self.state(app, &root, rel, create)?;
        let mut st = s.lock().unwrap();
        let applied = ops::apply(&st.doc, ops_, page)?;
        let path = root.join(rel);
        if applied.after.is_empty() {
            return Ok(Stepped { version: st.version, applied, notes: vec!["Nothing changed (the document already looked like that).".into()], rel: rel.to_string() });
        }
        // Who changed what: a write over another author's change of the last few seconds is noted on both sides.
        let now = Instant::now();
        let mut notes = Vec::new();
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
                notes.push(if author.kind == "agent" {
                    format!("{} changed {prop} on “{name}” {secs} s after you; theirs is kept (last change wins).", author.name)
                } else {
                    format!("You changed {prop} on “{name}” {secs} s after {}; yours is kept (last change wins).", who.name)
                });
            }
            st.writers.insert(key, (author.clone(), now));
        }
        st.writers.retain(|_, (_, at)| now.duration_since(*at) < CONFLICT);
        write_atomic(&path, applied.doc.to_text().as_bytes())?;
        st.disk = stamp(&path);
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
        // The agent's answer says it from its side.
        let agent_notes = if author.kind == "agent" {
            notes.iter().map(|n| n.replace(&format!("{} changed", author.name), "You changed").replace("after you; theirs is kept", "after the person did; your value replaced theirs")).collect()
        } else {
            notes
        };
        Ok(Stepped { version: st.version, applied, notes: agent_notes, rel: rel.to_string() })
    }

    /// Undo (`redo` false) or redo the document's last step, whoever made it: (version, label).
    pub fn undo(&self, app: Option<&AppHandle>, cwd: &str, rel: &str, redo: bool) -> Result<Option<(u64, String)>, String> {
        let root = project_root(cwd)?;
        let s = self.state(app, &root, rel, false)?;
        let mut st = s.lock().unwrap();
        let e = if redo { st.redo.pop() } else { st.undo.pop() };
        let Some(e) = e else { return Ok(None) };
        let change = if redo { &e.after } else { &e.before };
        let mut doc = st.doc.clone();
        change.apply(&mut doc);
        if let Err(err) = doc.check() {
            // A history that no longer fits (shouldn't happen): keep the document, drop the history.
            st.undo.clear();
            st.redo.clear();
            return Err(format!("couldn't {} that step ({err}); the history was cleared", if redo { "redo" } else { "undo" }));
        }
        let path = root.join(rel);
        write_atomic(&path, doc.to_text().as_bytes())?;
        st.disk = stamp(&path);
        st.doc = doc;
        st.version += 1;
        let label = e.label.clone();
        let payload = json!({ "path": path, "version": st.version, "change": change, "label": label, "kind": if redo { "redo" } else { "undo" }, "touched": e.touched });
        if redo { st.undo.push(e) } else { st.redo.push(e) }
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
        let path = root.join(rel);
        write_atomic(&path, m.doc.to_text().as_bytes())?;
        st.disk = stamp(&path);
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
        let app = app.ok_or("rendering needs the coool app's window")?;
        let req = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx, rx) = mpsc::channel();
        self.renders.lock().unwrap().insert(req, tx);
        let _ = app.emit_to("main", "design-render", json!({ "req": req, "cwd": cwd, "rel": rel, "node": node, "scale": scale, "max": max }));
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
/// base64 picture for the png format. Answers the files written (project-relative).
pub fn export(root: &Path, rel: &str, doc: &Doc, node: &str, format: &str, out: Option<&str>, png: Option<&str>) -> Result<Vec<String>, String> {
    if !doc.nodes.contains_key(node) {
        return Err(format!("no node [{node}] in {rel}"));
    }
    let folder = out.unwrap_or("design/exports").trim().trim_end_matches('/').to_string();
    if folder.is_empty() || folder.starts_with('/') || folder.starts_with('~') || folder.split('/').any(|c| c == ".." || c == ".git") {
        return Err(format!("out {folder:?}: a folder inside the project, like design/exports or src/components"));
    }
    let dir = inside(root, &folder)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("can't make {folder}: {e}"))?;
    let real = std::fs::canonicalize(&dir).map_err(|e| e.to_string())?;
    if !real.starts_with(root) {
        return Err(format!("{folder} leads out of the project"));
    }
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
        f => return Err(format!("format is png, svg, react or swiftui, not {f:?}")),
    }
    let mut written = Vec::new();
    for (name, bytes) in files {
        let p = dir.join(&name);
        if std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(format!("{folder}/{name} is a symlink; coool doesn't write through it"));
        }
        write_atomic(&p, &bytes)?;
        written.push(format!("{folder}/{name}"));
    }
    Ok(written)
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
    let p = inside(root, &rel)?;
    if !p.exists() {
        write_atomic(&p, &b)?;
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

#[tauri::command]
pub fn design_apply(devices: State<'_, Arc<Devices>>, cwd: String, rel: String, ops: Vec<Value>, label: String) -> Result<Value, String> {
    let rel = rel_of(&rel)?;
    let s = devices.design.apply(app_of(&devices), &cwd, &rel, &ops, &label, &Author::person(), None, false)?;
    Ok(json!({ "version": s.version }))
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
    export(&root, &rel, &doc, &node, &format, None, png.as_deref())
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
