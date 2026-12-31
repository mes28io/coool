//! What the feature map and the rules share: globs, the project's file list, reading and writing inside the project
//! only, and the few git reads. Everything here treats names and contents as untrusted.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::checkpoints::{GitErr, git};

/// More files than this and coool says so instead of looking at part of the project.
pub const MAX_FILES: usize = 50_000;
/// A definition file (a feature, a rule) bigger than this isn't one a person wrote.
pub const MAX_DEF: u64 = 64 * 1024;
const GIT_LIMIT: Duration = Duration::from_secs(30);
/// Base file contents read at once.
const MAX_BLOBS: usize = 256 << 20;

pub fn root_of(root: &Path) -> Result<PathBuf, String> {
    let r = root.canonicalize().map_err(|e| format!("can't open the project folder {}: {e}", root.display()))?;
    if !r.is_dir() {
        return Err(format!("{} is not a folder", r.display()));
    }
    if crate::project::in_engine_data(&r) {
        return Err("coool doesn't work inside a 3D engine's data folder (.davids)".into());
    }
    Ok(r)
}

/// A project glob: `*` and `?` stay inside one folder, `**` crosses folders, `{a,b}` is either.
pub fn glob(pat: &str) -> Result<regex::Regex, String> {
    if pat.is_empty() || pat.len() > 500 {
        return Err(format!("glob {pat:?}: empty or over 500 characters"));
    }
    if pat.starts_with('/') || pat.starts_with('-') || pat.split('/').any(|s| s == "..") {
        return Err(format!("glob {pat:?}: give a path inside the project (no leading `/` or `-`, no `..`)"));
    }
    let c: Vec<char> = pat.chars().collect();
    let (mut re, mut i, mut depth) = (String::from("^"), 0, 0);
    while i < c.len() {
        match c[i] {
            '*' if c.get(i + 1) == Some(&'*') => {
                if c.get(i + 2) == Some(&'/') {
                    re.push_str("(?:.*/)?");
                    i += 2;
                } else {
                    re.push_str(".*");
                    i += 1;
                }
            }
            '*' => re.push_str("[^/]*"),
            '?' => re.push_str("[^/]"),
            '{' => {
                depth += 1;
                re.push_str("(?:");
            }
            '}' if depth > 0 => {
                depth -= 1;
                re.push(')');
            }
            ',' if depth > 0 => re.push('|'),
            ch => re.push_str(&regex::escape(&ch.to_string())),
        }
        i += 1;
    }
    if depth != 0 {
        return Err(format!("glob {pat:?}: unclosed `{{`"));
    }
    re.push('$');
    regex::Regex::new(&re).map_err(|e| format!("glob {pat:?}: {e}"))
}

/// A path an agent or a file named, as a path inside the project. Absolute ones must lie in it.
pub fn rel(root: &Path, p: &str) -> Result<String, String> {
    if p.is_empty() || p.len() > 4096 || p.contains(['\0', '\n', '\r']) {
        return Err(format!("not a usable path: {p:?}"));
    }
    let path = Path::new(p);
    let inside = if path.is_absolute() { path.strip_prefix(root).map_err(|_| format!("{p} is outside the project"))? } else { path };
    let mut out = Vec::new();
    for c in inside.components() {
        match c {
            Component::Normal(s) => out.push(s.to_string_lossy().into_owned()),
            Component::CurDir => {}
            _ => return Err(format!("{p} is outside the project")),
        }
    }
    if out.is_empty() {
        return Err(format!("not a file path: {p:?}"));
    }
    Ok(out.join("/"))
}

fn run(root: &Path, args: &[&str], input: Option<Vec<u8>>) -> Result<Vec<u8>, GitErr> {
    git(root, args, &[], input, Instant::now() + GIT_LIMIT)
}

fn names(out: &[u8]) -> impl Iterator<Item = &str> {
    out.split(|b| *b == 0).filter_map(|p| std::str::from_utf8(p).ok()).filter(|p| !p.is_empty() && !p.ends_with('/'))
}

/// The project's files: git's tracked and not-ignored ones; without git, a walk that skips the usual build folders.
pub fn list_files(root: &Path) -> Result<Vec<String>, String> {
    let mut v: Vec<String> = match run(root, &["ls-files", "-z", "-co", "--exclude-standard"], None) {
        Ok(out) => names(&out).map(str::to_string).collect(),
        Err(GitErr::Failed(e)) if e.contains("not a git repository") => walk(root)?,
        Err(e) => return Err(format!("can't list the project's files: {e}")),
    };
    v.sort();
    v.dedup();
    if v.len() > MAX_FILES {
        return Err(format!("{} files here, over the {MAX_FILES} coool looks at (ignore build output in .gitignore)", v.len()));
    }
    Ok(v)
}

fn walk(root: &Path) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut dirs = vec![String::new()];
    while let Some(d) = dirs.pop() {
        let Ok(rd) = std::fs::read_dir(root.join(&d)) else { continue };
        for e in rd.flatten() {
            let Ok(name) = e.file_name().into_string() else { continue };
            let p = if d.is_empty() { name.clone() } else { format!("{d}/{name}") };
            match e.file_type() {
                Ok(t) if t.is_dir() => {
                    if !matches!(name.as_str(), ".git" | "node_modules" | "target" | "dist") {
                        dirs.push(p);
                    }
                }
                Ok(_) => out.push(p),
                Err(_) => {}
            }
            if out.len() > MAX_FILES {
                return Err(format!("over {MAX_FILES} files here"));
            }
        }
    }
    Ok(out)
}

/// A regular file of the project opened for reading: never through a link, never a pipe or a device.
pub fn open_inside(root: &Path, rel: &str) -> Option<File> {
    let p = root.join(rel);
    if !p.parent()?.canonicalize().ok()?.starts_with(root) {
        return None;
    }
    let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(p).ok()?;
    f.metadata().ok()?.is_file().then_some(f)
}

/// Its bytes, at most `cap` (None: not readable, or bigger).
pub fn read_capped(root: &Path, rel: &str, cap: u64) -> Option<Vec<u8>> {
    let f = open_inside(root, rel)?;
    let mut v = Vec::new();
    f.take(cap + 1).read_to_end(&mut v).ok()?;
    (v.len() as u64 <= cap).then_some(v)
}

/// The folder `parts` under the project, each step a real folder (a link could lead a write outside).
pub fn sub_dir(root: &Path, parts: &[&str], create: bool) -> Result<Option<PathBuf>, String> {
    let mut p = root.to_path_buf();
    for part in parts {
        p.push(part);
        if create {
            match std::fs::create_dir(&p) {
                Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(format!("can't make {}: {e}", p.display())),
                _ => {}
            }
        }
        match std::fs::symlink_metadata(&p) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => return Err(format!("{} is not a real folder (a link or a file): coool won't use it", p.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("can't read {}: {e}", p.display())),
        }
    }
    Ok(Some(p))
}

/// The names in `dir` ending in `ext`, without it, sorted. Hidden ones (a crashed write's leftovers) aren't listed.
pub fn defs(dir: &Path, ext: &str) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| !n.starts_with('.')).filter_map(|n| n.strip_suffix(ext).map(str::to_string)).collect();
    v.sort();
    v
}

pub fn valid_slug(s: &str) -> bool {
    !s.is_empty() && s.len() <= 48 && !s.starts_with('-') && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Writes beside `name` and renames over it: a reader sees the old file or the new one, never half.
pub fn write_atomic(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    static N: AtomicU64 = AtomicU64::new(0);
    let c = |s: &str| std::ffi::CString::new(s).map_err(std::io::Error::other);
    let r = (|| {
        // The folder is held open and proven to be where it is meant to be: swapping a folder on the way for a link
        // while this runs can't send the file elsewhere.
        let d = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(dir)?;
        if real_path(&d)? != dir {
            return Err(std::io::Error::other("the folder moved"));
        }
        let (tmp, to) = (c(&format!(".tmp-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)))?, c(name)?);
        // SAFETY: a live folder descriptor and NUL-terminated names; the new descriptor is owned by the File.
        let mut f = unsafe {
            let fd = libc::openat(d.as_raw_fd(), tmp.as_ptr(), libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC, 0o644);
            if fd < 0 {
                return Err(std::io::Error::last_os_error());
            }
            <File as std::os::fd::FromRawFd>::from_raw_fd(fd)
        };
        let done = f.write_all(bytes).and_then(|_| f.sync_all()).and_then(|_| {
            // SAFETY: as above.
            if unsafe { libc::renameat(d.as_raw_fd(), tmp.as_ptr(), d.as_raw_fd(), to.as_ptr()) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
        });
        if done.is_err() {
            // SAFETY: as above.
            unsafe { libc::unlinkat(d.as_raw_fd(), tmp.as_ptr(), 0) };
        }
        done
    })();
    r.map_err(|e| format!("can't write {}: {e}", dir.join(name).display()))
}

/// Where an open folder really is.
fn real_path(f: &File) -> std::io::Result<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let mut b = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: F_GETPATH writes at most PATH_MAX bytes, NUL included.
    if unsafe { libc::fcntl(f.as_raw_fd(), libc::F_GETPATH, b.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    b.truncate(b.iter().position(|x| *x == 0).unwrap_or(0));
    Ok(std::ffi::OsString::from_vec(b).into())
}

/// Holds the folder itself (no lock file to commit by mistake) so two agents' read-then-write can't lose one.
pub fn lock(dir: &Path) -> Result<File, String> {
    let f = File::open(dir).map_err(|e| format!("can't open {}: {e}", dir.display()))?;
    let started = std::time::Instant::now();
    // SAFETY: flock on a descriptor this function owns.
    while unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let e = std::io::Error::last_os_error();
        if e.kind() != std::io::ErrorKind::WouldBlock || started.elapsed().as_secs() >= 5 {
            return Err(format!("can't lock {}: {e}", dir.display()));
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    Ok(f)
}

/// `base` (a commit or ref the caller named) as a commit id.
pub fn commit_of(root: &Path, base: &str) -> Result<String, String> {
    if base.is_empty() || base.len() > 200 || base.starts_with('-') || base.contains(['\0', '\n', ' ']) {
        return Err(format!("not a usable base: {base:?}"));
    }
    let spec = format!("{base}^{{commit}}");
    let out = run(root, &["rev-parse", "--verify", "-q", "--end-of-options", &spec], None).map_err(|_| format!("no commit called {base:?} here"))?;
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

/// The files that differ between `base` and the folder as it is now (deleted and new ones too). Compared by blob id
/// with `--no-filters`, so no program a repository's settings name is ever run.
pub fn changed_since(root: &Path, base: &str) -> Result<Vec<String>, String> {
    let sha = commit_of(root, base)?;
    let tree = run(root, &["ls-tree", "-r", "-z", "--full-tree", &sha], None).map_err(|e| e.to_string())?;
    let prefix = run(root, &["rev-parse", "--show-prefix"], None).map_err(|e| e.to_string())?;
    let prefix = String::from_utf8_lossy(&prefix).trim_end_matches('\n').to_string();
    let mut was: HashMap<&str, &str> = HashMap::new();
    for e in names(&tree) {
        let Some((meta, path)) = e.split_once('\t') else { continue };
        let mut m = meta.split(' ');
        let (mode, kind, id) = (m.next(), m.next(), m.next());
        if let (Some(path), Some("blob"), Some(id), true) = (path.strip_prefix(&prefix), kind, id, mode != Some("120000")) {
            was.insert(path, id);
        }
    }
    let now = list_files(root)?;
    let (mut hash, mut changed) = (Vec::new(), Vec::new());
    let mut here = HashSet::new();
    for f in &now {
        match std::fs::symlink_metadata(root.join(f)) {
            Ok(m) if m.is_file() => {
                here.insert(f.as_str());
                if f.starts_with('"') || f.contains('\n') || !was.contains_key(f.as_str()) {
                    changed.push(f.clone());
                } else {
                    hash.push(f.as_str());
                }
            }
            Ok(_) => {
                here.insert(f.as_str());
            }
            Err(_) => {}
        }
    }
    if !hash.is_empty() {
        // hash-object reads these from the repository's top, not from the folder it runs in.
        let input = hash.iter().map(|f| format!("{prefix}{f}\n")).collect::<String>().into_bytes();
        let out = run(root, &["hash-object", "--no-filters", "--stdin-paths"], Some(input)).map_err(|e| e.to_string())?;
        let ids = String::from_utf8_lossy(&out);
        changed.extend(hash.iter().zip(ids.lines()).filter(|(f, id)| was.get(**f) != Some(id)).map(|(f, _)| f.to_string()));
    }
    changed.extend(was.keys().filter(|f| !here.contains(**f)).map(|f| f.to_string()));
    changed.sort();
    Ok(changed)
}

/// The content each of `paths` had in commit `sha` (absent: it wasn't there).
pub fn blobs_at(root: &Path, sha: &str, paths: &[String]) -> Result<HashMap<String, Vec<u8>>, String> {
    let paths: Vec<&String> = paths.iter().filter(|p| !p.contains('\n')).collect();
    if paths.is_empty() {
        return Ok(HashMap::new());
    }
    let input = paths.iter().map(|p| format!("{sha}:./{p}\n")).collect::<String>().into_bytes();
    let out = run(root, &["cat-file", "--batch"], Some(input)).map_err(|e| e.to_string())?;
    if out.len() > MAX_BLOBS {
        return Err("the base versions of the flagged files are too big to compare".into());
    }
    let (mut at, mut found) = (0, HashMap::new());
    for p in paths {
        let Some(nl) = out[at..].iter().position(|b| *b == b'\n') else { break };
        let head = String::from_utf8_lossy(&out[at..at + nl]).into_owned();
        at += nl + 1;
        if head.ends_with(" missing") {
            continue;
        }
        let mut w = head.rsplit(' ');
        let size: usize = w.next().and_then(|s| s.parse().ok()).ok_or("git cat-file answered something unexpected")?;
        let kind = w.next();
        let body = out.get(at..at + size).ok_or("git cat-file was cut short")?;
        if kind == Some("blob") {
            found.insert(p.clone(), body.to_vec());
        }
        at += size + 1;
    }
    Ok(found)
}

/// The files (under `root`) that commit `sha` had.
pub fn files_at(root: &Path, sha: &str) -> Result<Vec<String>, String> {
    let out = run(root, &["ls-tree", "-r", "-z", "--name-only", sha], None).map_err(|e| e.to_string())?;
    Ok(names(&out).map(str::to_string).collect())
}

pub fn head(root: &Path) -> String {
    commit_of(root, "HEAD").unwrap_or_else(|_| "-".into())
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}
