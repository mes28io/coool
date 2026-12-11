//! coool's file helper for judged commands (CHAT_SPEC "Harmless file commands"): `coool --coool-safe-fs <op> --root
//! <project> [--from <folder>]... [-X]... -- <absolute path>...`, with `<op>` one of `cp`, `mv`, `mkdir`, `touch`.
//!
//! The safe-commands judge (`chat/judge.rs`) is only the first gate: when it allows a command that writes, the
//! command Claude Code runs is a call to this helper, and the helper is the authority. It checks everything again,
//! written as if the judge didn't exist, and does the operation itself, bound to what it checked:
//!
//! - It reads nothing from its environment (no `PATH`, no settings, no `$HOME`: the home folder is the account's,
//!   from the user database) and runs no other program.
//! - `--root` must be a canonical folder at least two levels deep, not the home folder or above it, not a credential
//!   folder (`~/.ssh`, `~/.claude`, `~/Library`, ...). Every write is inside it.
//! - Operands are absolute paths without `.` or `..`. Each is reached from an open descriptor of its area's folder,
//!   one component at a time with `openat(O_NOFOLLOW | O_DIRECTORY)`: a symlink anywhere on the way is refused, and a
//!   folder swapped for a link after the check can't redirect anything (the descriptor is what is used).
//! - Every name created, written, moved from or moved to (each folder `mkdir -p` creates, every file and folder a
//!   recursive copy or a folder move carries) passes [`write_bar`]: the ACP policy's protected names (agent
//!   instructions and settings, git's internals, hook managers, direnv's), `.env*` (bar [`ENV_EXAMPLES`]) and other
//!   secret names, case-folded as the Mac's file system compares them.
//! - Regular files with more than one link are refused as a source and as a target; symlinks, devices, sockets and
//!   pipes are refused anywhere in a copy or a move.
//! - `cp` reads a source only from the project or a `--from` folder: the exact Claude tool-results folder of a
//!   session of this project (`~/.claude/projects/<the project's key>/<session>/tool-results`) or a temp folder
//!   (`/private/tmp`, the account's own `/private/var/folders/.../T`). It writes each file under a fresh name
//!   (`O_CREAT | O_EXCL | O_NOFOLLOW`) in the target's open folder and renames it into place in that same folder
//!   (`renameatx_np`, `RENAME_EXCL` when nothing was there). A recursive copy is checked in full before anything is
//!   written (at most [`MAX_ENTRIES`] entries and [`MAX_BYTES`] bytes), and each entry is checked again as it is
//!   copied.
//! - `mv` moves inside the project only, with `renameatx_np` between the two open folders.
//!
//! It prints one line and exits 0, or prints the reason it refused and exits 2 (the agent sees it and can ask).

use crate::chat::acp::policy::{AGENT_NOTES, ANYWHERE, ENV_EXAMPLES, NESTED_NOTES, fold, protected, secret};
use std::ffi::{CString, OsStr, OsString};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

/// The executable's mode switch (`app/src-tauri/src/main.rs`).
pub const FLAG: &str = "--coool-safe-fs";
/// Entries a recursive copy or a folder move may hold.
pub const MAX_ENTRIES: usize = 5000;
/// Bytes one command may copy.
pub const MAX_BYTES: u64 = 1 << 30;

/// Top folders of the home folder that hold credentials or the agents' own settings: never a project, never read.
pub const CREDENTIAL_DIRS: &[&str] = &[".ssh", ".aws", ".gnupg", ".claude", ".codex", ".gemini", ".opencode", ".config", ".docker", ".kube", ".azure", ".netrc", ".npmrc", ".pypirc", ".git-credentials", ".password-store", "library"];

/// `p` is a credential location under `home` (both canonical).
pub fn credential(home: &Path, p: &Path) -> bool {
    let Ok(rel) = p.strip_prefix(home) else { return false };
    let first = rel.components().next().map(|c| fold(&c.as_os_str().to_string_lossy())).unwrap_or_default();
    CREDENTIAL_DIRS.contains(&first.as_str())
}

/// A name that usually holds a secret: `.env*` but the examples ([`secret`]), private keys, token files.
pub fn secret_name(name: &OsStr) -> bool {
    if secret(Path::new(name)) {
        return true;
    }
    let n = fold(&name.to_string_lossy());
    n.starts_with("id_rsa")
        || n.starts_with("id_ed25519")
        || n.starts_with("id_ecdsa")
        || n.starts_with("id_dsa")
        || n.ends_with(".pem")
        || n.ends_with(".key")
        || n.ends_with(".p12")
        || n.ends_with(".pfx")
        || matches!(n.as_str(), ".netrc" | ".npmrc" | ".pypirc" | ".git-credentials" | "credentials" | "credentials.json")
}

/// Why `rel` (relative to the project) may not be created, written, moved from or moved to; None: it may. The same
/// predicate for a named file and for every entry a folder operation carries: the ACP policy's protected paths, and
/// on every component the names protected anywhere (git's and direnv's, nested agent instructions, the agents'
/// dot-folders) and the secret names.
pub fn write_bar(rel: &Path) -> Option<String> {
    let show = rel.display();
    if let Some(why) = protected(rel) {
        return Some(format!("{show} is {why}"));
    }
    for c in rel.components() {
        let Component::Normal(n) = c else { return Some(format!("{show} is an unusual path")) };
        let f = fold(&n.to_string_lossy());
        if ANYWHERE.iter().chain(NESTED_NOTES).chain(AGENT_NOTES.iter().filter(|x| x.starts_with('.'))).any(|x| fold(x) == f) {
            return Some(format!("{show} holds {} (a name only the person places)", n.to_string_lossy()));
        }
        if secret_name(n) {
            return Some(format!("{show} may hold secrets ({}; only {} are examples)", n.to_string_lossy(), ENV_EXAMPLES.join(", ")));
        }
    }
    None
}

/// The Claude Code project key of a folder: every character but ASCII letters and digits as `-`.
pub fn project_key(p: &Path) -> String {
    p.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// The keys Claude Code may have filed a project under: its canonical path, and that path without `/private` (a chat
/// started in `/tmp/...` or `/var/...`).
pub fn project_keys(root: &Path) -> Vec<String> {
    let mut k = vec![project_key(root)];
    if let Ok(r) = root.strip_prefix("/private") {
        k.push(project_key(&Path::new("/").join(r)));
    }
    k
}

/// A Claude session id as a folder name.
pub fn session_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// What the helper takes from the system (never from the environment).
#[derive(Clone, Debug)]
pub struct Sys {
    /// The account's home folder, canonical.
    pub home: PathBuf,
    /// Temp folders sources may come from, canonical.
    pub temps: Vec<PathBuf>,
}

impl Sys {
    /// The account's home folder from the user database; `/private/tmp` and the account's own temp folder.
    pub fn real() -> Result<Sys, String> {
        let home = account_home().ok_or("the account has no home folder")?;
        let home = home.canonicalize().map_err(|_| "the home folder can't be read".to_string())?;
        let mut temps = vec![PathBuf::from("/private/tmp")];
        if let Some(t) = user_temp()
            && let Ok(t) = t.canonicalize()
            && t.starts_with("/private/var/folders")
        {
            temps.push(t);
        }
        Ok(Sys { home, temps })
    }
}

fn account_home() -> Option<PathBuf> {
    let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
    let mut out: *mut libc::passwd = std::ptr::null_mut();
    let mut buf = vec![0 as libc::c_char; 16 * 1024];
    // SAFETY: a passwd struct, a buffer of the length given and an out pointer, as getpwuid_r needs.
    let r = unsafe { libc::getpwuid_r(libc::getuid(), &mut pw, buf.as_mut_ptr(), buf.len(), &mut out) };
    if r != 0 || out.is_null() || pw.pw_dir.is_null() {
        return None;
    }
    // SAFETY: pw_dir points into `buf`, NUL-terminated, alive here.
    let d = unsafe { std::ffi::CStr::from_ptr(pw.pw_dir) };
    Some(PathBuf::from(OsStr::from_bytes(d.to_bytes())))
}

#[cfg(target_os = "macos")]
fn user_temp() -> Option<PathBuf> {
    let mut buf = vec![0u8; libc::PATH_MAX as usize + 1];
    // SAFETY: a buffer of the length given.
    let n = unsafe { libc::confstr(libc::_CS_DARWIN_USER_TEMP_DIR, buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
    if n == 0 || n > buf.len() {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(0);
    Some(PathBuf::from(OsStr::from_bytes(&buf[..end])))
}

#[cfg(not(target_os = "macos"))]
fn user_temp() -> Option<PathBuf> {
    None
}

/// The entry point: `args` after the mode switch. Exit code 0 (done) or 2 (refused).
pub fn main(args: &[String]) -> i32 {
    match Sys::real().and_then(|s| run(args, &s)) {
        Ok(line) => {
            println!("coool: {line}");
            0
        }
        Err(why) => {
            eprintln!("coool refused this file command: {why}. Ask the person if it is still needed.");
            2
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Cp,
    Mv,
    Mkdir,
    Touch,
}

impl Op {
    pub fn parse(s: &str) -> Option<Op> {
        Some(match s {
            "cp" => Op::Cp,
            "mv" => Op::Mv,
            "mkdir" => Op::Mkdir,
            "touch" => Op::Touch,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Op::Cp => "cp",
            Op::Mv => "mv",
            Op::Mkdir => "mkdir",
            Op::Touch => "touch",
        }
    }
    /// The options it takes, one letter each.
    pub fn flags(self) -> &'static str {
        match self {
            Op::Cp => "Rpnfv",
            Op::Mv => "fnv",
            Op::Mkdir => "pv",
            Op::Touch => "cam",
        }
    }
}

/// A request, as parsed.
#[derive(Clone, Debug)]
pub struct Req {
    pub op: Op,
    pub root: PathBuf,
    pub from: Vec<PathBuf>,
    pub flags: String,
    pub operands: Vec<String>,
}

pub fn parse(args: &[String]) -> Result<Req, String> {
    let mut it = args.iter();
    let op = it.next().and_then(|s| Op::parse(s)).ok_or("an unknown operation")?;
    let (mut root, mut from, mut flags) = (None, Vec::new(), String::new());
    loop {
        let a = it.next().ok_or("no `--` before the paths")?;
        match a.as_str() {
            "--root" if root.is_none() => root = Some(PathBuf::from(it.next().ok_or("--root without a folder")?)),
            "--from" if op == Op::Cp && from.len() < 4 => from.push(PathBuf::from(it.next().ok_or("--from without a folder")?)),
            "--" => break,
            f if f.len() == 2 && f.starts_with('-') && f.is_ascii() && op.flags().contains(&f[1..]) => flags.push_str(&f[1..]),
            other => return Err(format!("an argument it doesn't take ({other})")),
        }
    }
    let operands: Vec<String> = it.cloned().collect();
    let (min, max) = if matches!(op, Op::Cp | Op::Mv) { (2, 32) } else { (1, 32) };
    if operands.len() < min || operands.len() > max {
        return Err(format!("{} with {} paths", op.name(), operands.len()));
    }
    Ok(Req { op, root: root.ok_or("no --root")?, from, flags, operands })
}

pub fn run(args: &[String], sys: &Sys) -> Result<String, String> {
    exec(&parse(args)?, sys)
}

/// Does `req`, checking everything (see the module's header).
pub fn exec(req: &Req, sys: &Sys) -> Result<String, String> {
    let root = open_root(&req.root, sys)?;
    let r = Ctx { root_path: &req.root, root: &root, req };
    match req.op {
        Op::Mkdir => r.mkdir(),
        Op::Touch => r.touch(),
        Op::Cp => {
            let mut from = Vec::new();
            for f in &req.from {
                from.push((f.clone(), open_from(f, &req.root, sys)?));
            }
            r.cp(&from)
        }
        Op::Mv => r.mv(),
    }
}

fn open_root(root: &Path, sys: &Sys) -> Result<D, String> {
    if !root.is_absolute() || root.canonicalize().ok().as_deref() != Some(root) {
        return Err("the project folder isn't a canonical path".into());
    }
    if root.components().count() < 3 || sys.home.starts_with(root) {
        return Err("the project folder is the home folder or above it".into());
    }
    if credential(&sys.home, root) {
        return Err("the project folder is a credential folder".into());
    }
    D::open_abs(root)
}

/// A `--from` folder: the exact tool-results folder of a session of this project, or a temp folder.
fn open_from(f: &Path, root: &Path, sys: &Sys) -> Result<D, String> {
    if !f.is_absolute() || f.canonicalize().ok().as_deref() != Some(f) || f.starts_with(root) || root.starts_with(f) {
        return Err(format!("{} isn't a folder coool copies from", f.display()));
    }
    let temp = sys.temps.iter().any(|t| t == f);
    let tool = f.strip_prefix(sys.home.join(".claude/projects")).ok().is_some_and(|rel| {
        let p: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        p.len() == 3 && project_keys(root).contains(&p[0]) && session_ok(&p[1]) && p[2] == "tool-results"
    });
    if !temp && !tool {
        return Err(format!("{} isn't this project's tool results or a temp folder", f.display()));
    }
    D::open_abs(f)
}

/// `p` (absolute, no `.`/`..`, an optional trailing `/`) below `base`: its components. None: not below it.
fn locate(base: &Path, p: &str) -> Option<Vec<OsString>> {
    if !p.starts_with('/') || p.contains('\0') {
        return None;
    }
    let path = Path::new(p);
    let mut comps = Vec::new();
    for c in path.components() {
        match c {
            Component::RootDir => {}
            Component::Normal(n) => comps.push(n.to_os_string()),
            _ => return None,
        }
    }
    let base_n = base.components().filter(|c| matches!(c, Component::Normal(_))).count();
    let full: PathBuf = std::iter::once(OsString::from("/")).chain(comps.iter().cloned()).collect();
    full.starts_with(base).then(|| comps[base_n..].to_vec())
}

fn rel_of(comps: &[OsString]) -> PathBuf {
    comps.iter().collect()
}

fn show(comps: &[OsString]) -> String {
    if comps.is_empty() { "the project folder".into() } else { rel_of(comps).to_string_lossy().into_owned() }
}

fn bar(why: Option<String>) -> Result<(), String> {
    why.map_or(Ok(()), Err)
}

// ------------------------------------------------------------------ descriptors

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    File,
    Dir,
    Link,
    Other,
}

fn kind(st: &libc::stat) -> Kind {
    match st.st_mode & libc::S_IFMT {
        libc::S_IFREG => Kind::File,
        libc::S_IFDIR => Kind::Dir,
        libc::S_IFLNK => Kind::Link,
        _ => Kind::Other,
    }
}

fn cstr(n: &OsStr) -> Result<CString, String> {
    CString::new(n.as_bytes()).map_err(|_| "a name with a NUL byte".to_string())
}

fn last_err() -> std::io::Error {
    std::io::Error::last_os_error()
}

/// An open folder: everything below it is reached through it, never through a link.
struct D {
    fd: OwnedFd,
}

impl D {
    /// An absolute path, each component opened from the one before without following a link.
    fn open_abs(p: &Path) -> Result<D, String> {
        let slash = CString::new("/").expect("no NUL");
        // SAFETY: a NUL-terminated path.
        let fd = unsafe { libc::open(slash.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC) };
        if fd < 0 {
            return Err(format!("/ can't be opened ({})", last_err()));
        }
        // SAFETY: a descriptor just opened, owned from here.
        let mut d = D { fd: unsafe { OwnedFd::from_raw_fd(fd) } };
        for c in p.components() {
            match c {
                Component::RootDir => {}
                Component::Normal(n) => d = d.sub(n).map_err(|e| format!("{}: {e}", p.display()))?,
                _ => return Err(format!("{} isn't a plain path", p.display())),
            }
        }
        Ok(d)
    }

    fn try_clone(&self) -> Result<D, String> {
        Ok(D { fd: self.fd.try_clone().map_err(|e| e.to_string())? })
    }

    /// A folder in this one, never through a link.
    fn sub(&self, n: &OsStr) -> Result<D, String> {
        let c = cstr(n)?;
        // SAFETY: a live descriptor and a NUL-terminated name.
        let fd = unsafe { libc::openat(self.fd.as_raw_fd(), c.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
        if fd < 0 {
            let e = last_err();
            return Err(match e.raw_os_error() {
                Some(libc::ELOOP) | Some(libc::ENOTDIR) => format!("{} is a symlink or not a folder", n.to_string_lossy()),
                Some(libc::ENOENT) => format!("{} doesn't exist", n.to_string_lossy()),
                _ => format!("{} can't be opened ({e})", n.to_string_lossy()),
            });
        }
        // SAFETY: a descriptor just opened.
        Ok(D { fd: unsafe { OwnedFd::from_raw_fd(fd) } })
    }

    /// What is under `n` now, the link itself if it is one. None: nothing.
    fn stat(&self, n: &OsStr) -> Result<Option<libc::stat>, String> {
        let c = cstr(n)?;
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: a live descriptor, a NUL-terminated name and a stat buffer.
        if unsafe { libc::fstatat(self.fd.as_raw_fd(), c.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) } == 0 {
            return Ok(Some(st));
        }
        let e = last_err();
        if e.raw_os_error() == Some(libc::ENOENT) { Ok(None) } else { Err(format!("{} can't be read ({e})", n.to_string_lossy())) }
    }

    fn id(&self) -> Result<(u64, u64), String> {
        let st = fstat(self.fd.as_raw_fd())?;
        Ok((st.st_dev as u64, st.st_ino as u64))
    }

    fn mkdir(&self, n: &OsStr) -> Result<bool, String> {
        let c = cstr(n)?;
        // SAFETY: a live descriptor and a NUL-terminated name.
        if unsafe { libc::mkdirat(self.fd.as_raw_fd(), c.as_ptr(), 0o777) } == 0 {
            return Ok(true);
        }
        let e = last_err();
        if e.raw_os_error() == Some(libc::EEXIST) { Ok(false) } else { Err(format!("{} can't be made ({e})", n.to_string_lossy())) }
    }

    /// A file in this folder, opened without following a link.
    fn open(&self, n: &OsStr, flags: libc::c_int, mode: libc::c_uint) -> Result<std::fs::File, std::io::Error> {
        let c = cstr(n).map_err(std::io::Error::other)?;
        // SAFETY: a live descriptor and a NUL-terminated name.
        let fd = unsafe { libc::openat(self.fd.as_raw_fd(), c.as_ptr(), flags | libc::O_NOFOLLOW | libc::O_CLOEXEC, mode) };
        if fd < 0 {
            return Err(last_err());
        }
        // SAFETY: a descriptor just opened.
        Ok(unsafe { std::fs::File::from_raw_fd(fd) })
    }

    fn unlink(&self, n: &OsStr) {
        if let Ok(c) = cstr(n) {
            // SAFETY: a live descriptor and a NUL-terminated name.
            unsafe { libc::unlinkat(self.fd.as_raw_fd(), c.as_ptr(), 0) };
        }
    }

    /// The names in this folder (not `.` and `..`), at most [`MAX_ENTRIES`] + 1.
    fn entries(&self) -> Result<Vec<OsString>, String> {
        // SAFETY: a live descriptor; the copy is owned by the DIR stream from here (closedir closes it).
        let fd = unsafe { libc::dup(self.fd.as_raw_fd()) };
        if fd < 0 {
            return Err(last_err().to_string());
        }
        // SAFETY: a descriptor of a folder, just duplicated.
        let dir = unsafe { libc::fdopendir(fd) };
        if dir.is_null() {
            // SAFETY: the duplicate, not taken by a stream.
            unsafe { libc::close(fd) };
            return Err(last_err().to_string());
        }
        // SAFETY: a stream just opened (a duplicate shares the offset: start from the top).
        unsafe { libc::rewinddir(dir) };
        let mut out = Vec::new();
        loop {
            // SAFETY: a live stream.
            let e = unsafe { libc::readdir(dir) };
            if e.is_null() {
                break;
            }
            // SAFETY: d_name is NUL-terminated within the entry.
            let name = unsafe { std::ffi::CStr::from_ptr((*e).d_name.as_ptr()) };
            let b = name.to_bytes();
            if b != b"." && b != b".." {
                out.push(OsStr::from_bytes(b).to_os_string());
            }
            if out.len() > MAX_ENTRIES {
                break;
            }
        }
        // SAFETY: the stream, closed once.
        unsafe { libc::closedir(dir) };
        Ok(out)
    }
}

fn fstat(fd: i32) -> Result<libc::stat, String> {
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: a live descriptor and a stat buffer.
    if unsafe { libc::fstat(fd, &mut st) } != 0 {
        return Err(last_err().to_string());
    }
    Ok(st)
}

/// `from/a` to `to/b`, never replacing anything when `excl`.
fn rename(from: &D, a: &OsStr, to: &D, b: &OsStr, excl: bool) -> Result<(), String> {
    let (ca, cb) = (cstr(a)?, cstr(b)?);
    #[cfg(target_os = "macos")]
    // SAFETY: two live descriptors and two NUL-terminated names.
    let r = unsafe { libc::renameatx_np(from.fd.as_raw_fd(), ca.as_ptr(), to.fd.as_raw_fd(), cb.as_ptr(), if excl { libc::RENAME_EXCL } else { 0 }) };
    #[cfg(not(target_os = "macos"))]
    let r = if excl {
        return Err("no exclusive rename on this system".into());
    } else {
        // SAFETY: two live descriptors and two NUL-terminated names.
        unsafe { libc::renameat(from.fd.as_raw_fd(), ca.as_ptr(), to.fd.as_raw_fd(), cb.as_ptr()) }
    };
    if r == 0 {
        return Ok(());
    }
    let e = last_err();
    Err(match e.raw_os_error() {
        Some(libc::EEXIST) => format!("{} appeared meanwhile", b.to_string_lossy()),
        Some(libc::EXDEV) => "it is on another disk".into(),
        _ => format!("{} can't be put in place ({e})", b.to_string_lossy()),
    })
}

/// The folders from `base` down `comps`, each opened from the last; with the (device, inode) of each (base included).
fn walk(base: &D, comps: &[OsString]) -> Result<(D, Vec<(u64, u64)>), String> {
    let mut d = base.try_clone()?;
    let mut chain = vec![d.id()?];
    for c in comps {
        d = d.sub(c)?;
        chain.push(d.id()?);
    }
    Ok((d, chain))
}

/// Where a copy or a move lands.
struct Dest {
    /// The folder the entries land in, held open.
    dir: D,
    /// Its (device, inode) chain from the project folder.
    chain: Vec<(u64, u64)>,
    /// Its path in the project.
    rel: Vec<OsString>,
    /// Some(name): a single entry lands under that name; None: each lands under its own name.
    name: Option<OsString>,
}

struct Ctx<'a> {
    root_path: &'a Path,
    root: &'a D,
    req: &'a Req,
}

impl Ctx<'_> {
    fn inside(&self, p: &str) -> Result<Vec<OsString>, String> {
        locate(self.root_path, p).ok_or_else(|| format!("{p} isn't a plain path inside the project"))
    }

    fn mkdir(&self) -> Result<String, String> {
        let parents = self.req.flags.contains('p');
        let mut made = 0;
        for o in &self.req.operands {
            let comps = self.inside(o)?;
            if comps.is_empty() {
                return Err("the project folder itself".into());
            }
            bar(write_bar(&rel_of(&comps)))?;
            if parents {
                let mut cur = self.root.try_clone()?;
                for i in 0..comps.len() {
                    match cur.stat(&comps[i])? {
                        Some(st) if kind(&st) == Kind::Dir => {}
                        Some(_) => return Err(format!("{} isn't a folder", show(&comps[..=i]))),
                        None => {
                            // Each folder it makes passes on its own.
                            bar(write_bar(&rel_of(&comps[..=i])))?;
                            if cur.mkdir(&comps[i])? {
                                made += 1;
                            }
                        }
                    }
                    cur = cur.sub(&comps[i])?;
                }
            } else {
                let (dir, _) = walk(self.root, &comps[..comps.len() - 1])?;
                if !dir.mkdir(&comps[comps.len() - 1])? {
                    return Err(format!("{} already exists", show(&comps)));
                }
                made += 1;
            }
        }
        Ok(format!("made {made} folder{}", if made == 1 { "" } else { "s" }))
    }

    fn touch(&self) -> Result<String, String> {
        let f = &self.req.flags;
        let (only_a, only_m) = (f.contains('a') && !f.contains('m'), f.contains('m') && !f.contains('a'));
        let mut n = 0;
        for o in &self.req.operands {
            let comps = self.inside(o)?;
            let Some((name, parent)) = comps.split_last() else { return Err("the project folder itself".into()) };
            bar(write_bar(&rel_of(&comps)))?;
            let (dir, _) = walk(self.root, parent)?;
            let file = match dir.stat(name)? {
                None if f.contains('c') => continue,
                None => dir.open(name, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL, 0o666).map_err(|e| format!("{} can't be made ({e})", show(&comps)))?,
                Some(st) if kind(&st) == Kind::File && st.st_nlink == 1 => dir.open(name, libc::O_RDONLY | libc::O_NONBLOCK, 0).map_err(|e| format!("{} can't be opened ({e})", show(&comps)))?,
                Some(st) if kind(&st) == Kind::Dir => dir.open(name, libc::O_RDONLY | libc::O_DIRECTORY, 0).map_err(|e| format!("{} can't be opened ({e})", show(&comps)))?,
                Some(st) if kind(&st) == Kind::File => return Err(format!("{} is hard-linked elsewhere", show(&comps))),
                Some(_) => return Err(format!("{} is a symlink or a special file", show(&comps))),
            };
            let st = fstat(file.as_raw_fd())?;
            if !matches!(kind(&st), Kind::File | Kind::Dir) || (kind(&st) == Kind::File && st.st_nlink != 1) {
                return Err(format!("{} changed while it was opened", show(&comps)));
            }
            let now = libc::timespec { tv_sec: 0, tv_nsec: libc::UTIME_NOW };
            let omit = libc::timespec { tv_sec: 0, tv_nsec: libc::UTIME_OMIT };
            let times = [if only_m { omit } else { now }, if only_a { omit } else { now }];
            // SAFETY: a live descriptor and two timespecs.
            if unsafe { libc::futimens(file.as_raw_fd(), times.as_ptr()) } != 0 {
                return Err(format!("{} can't be touched ({})", show(&comps), last_err()));
            }
            n += 1;
        }
        Ok(format!("touched {n} item{}", if n == 1 { "" } else { "s" }))
    }

    /// The last operand as where things land: an existing folder (each source under its own name) or a name in an
    /// existing folder (one source only).
    fn dest(&self, srcs: usize) -> Result<Dest, String> {
        let o = self.req.operands.last().expect("two or more");
        let comps = self.inside(o)?;
        let wants_dir = o.ends_with('/');
        if let Some((name, parent)) = comps.split_last() {
            let (pdir, mut chain) = walk(self.root, parent)?;
            match pdir.stat(name)? {
                Some(st) if kind(&st) == Kind::Dir => {
                    let dir = pdir.sub(name)?;
                    chain.push(dir.id()?);
                    return Ok(Dest { dir, chain, rel: comps.clone(), name: None });
                }
                Some(st) if kind(&st) == Kind::Link => return Err(format!("{} is a symlink", show(&comps))),
                _ if wants_dir || srcs > 1 => return Err(format!("{} isn't a folder", show(&comps))),
                _ => return Ok(Dest { dir: pdir, chain, rel: parent.to_vec(), name: Some(name.clone()) }),
            }
        }
        let (dir, chain) = walk(self.root, &[])?;
        Ok(Dest { dir, chain, rel: Vec::new(), name: None })
    }

    fn cp(&self, from: &[(PathBuf, D)]) -> Result<String, String> {
        let ops = &self.req.operands;
        let recursive = self.req.flags.contains('R');
        let keep = self.req.flags.contains('p');
        let no_clobber = self.req.flags.contains('n');
        let dest = self.dest(ops.len() - 1)?;
        let mut budget = MAX_BYTES;
        let (mut files, mut folders) = (0usize, 0usize);
        for o in &ops[..ops.len() - 1] {
            // The source's area: the project, or one of the `--from` folders.
            let (base, comps) = match locate(self.root_path, o) {
                Some(c) => (self.root, c),
                None => from.iter().find_map(|(p, d)| locate(p, o).map(|c| (d, c))).ok_or_else(|| format!("{o} is neither in the project nor in a folder coool copies from"))?,
            };
            let Some((name, parent)) = comps.split_last() else { return Err(format!("{o} is a whole folder coool copies from")) };
            if o.ends_with('/') {
                return Err(format!("{o} ends in `/`"));
            }
            if let Some(s) = comps.iter().find(|c| secret_name(c)) {
                return Err(format!("{} may hold secrets", s.to_string_lossy()));
            }
            let (sdir, _) = walk(base, parent)?;
            let st = sdir.stat(name)?.ok_or_else(|| format!("{o} doesn't exist"))?;
            let tname = dest.name.clone().unwrap_or_else(|| name.clone());
            let trel: Vec<OsString> = dest.rel.iter().cloned().chain(std::iter::once(tname.clone())).collect();
            bar(write_bar(&rel_of(&trel)))?;
            match kind(&st) {
                Kind::File => {
                    if copy_file(&sdir, name, &dest.dir, &tname, keep, no_clobber, &mut budget).map_err(|e| format!("{}: {e}", show(&trel)))? {
                        files += 1;
                    }
                }
                Kind::Dir if recursive => {
                    let src = sdir.sub(name)?;
                    if dest.chain.contains(&src.id()?) {
                        return Err(format!("{o} would be copied into itself"));
                    }
                    let target = match dest.dir.stat(&tname)? {
                        Some(t) if kind(&t) == Kind::Dir => Some(dest.dir.sub(&tname)?),
                        Some(_) => return Err(format!("{} isn't a folder", show(&trel))),
                        None => None,
                    };
                    // Checked in full before anything is written.
                    let mut seen = 0;
                    let mut bytes = 0;
                    scan(&src, target.as_ref(), &trel, &mut seen, &mut bytes, None)?;
                    if target.is_none() {
                        dest.dir.mkdir(&tname)?;
                    }
                    let t = dest.dir.sub(&tname)?;
                    let (f, d) = copy_tree(&src, &t, &trel, keep, no_clobber, &mut budget, &mut seen)?;
                    files += f;
                    folders += d + 1;
                }
                Kind::Dir => return Err(format!("{o} is a folder (cp without -R)")),
                Kind::Link => return Err(format!("{o} is a symlink")),
                Kind::Other => return Err(format!("{o} is a special file")),
            }
        }
        let to = match &dest.name {
            Some(n) => show(&dest.rel.iter().cloned().chain(std::iter::once(n.clone())).collect::<Vec<_>>()),
            None => format!("{}/", show(&dest.rel)),
        };
        Ok(format!("copied {files} file{}{} to {to}", if files == 1 { "" } else { "s" }, if folders > 0 { format!(" in {folders} folder{}", if folders == 1 { "" } else { "s" }) } else { String::new() }))
    }

    fn mv(&self) -> Result<String, String> {
        let ops = &self.req.operands;
        let no_clobber = self.req.flags.contains('n');
        let dest = self.dest(ops.len() - 1)?;
        let mut n = 0;
        for o in &ops[..ops.len() - 1] {
            let comps = self.inside(o)?;
            let Some((name, parent)) = comps.split_last() else { return Err("the project folder itself".into()) };
            if o.ends_with('/') {
                return Err(format!("{o} ends in `/`"));
            }
            bar(write_bar(&rel_of(&comps)))?;
            let tname = dest.name.clone().unwrap_or_else(|| name.clone());
            let trel: Vec<OsString> = dest.rel.iter().cloned().chain(std::iter::once(tname.clone())).collect();
            bar(write_bar(&rel_of(&trel)))?;
            let (sdir, _) = walk(self.root, parent)?;
            let st = sdir.stat(name)?.ok_or_else(|| format!("{o} doesn't exist"))?;
            match kind(&st) {
                Kind::File if st.st_nlink != 1 => return Err(format!("{} is hard-linked elsewhere", show(&comps))),
                Kind::File => {}
                Kind::Dir => {
                    let src = sdir.sub(name)?;
                    if dest.chain.contains(&src.id()?) {
                        return Err(format!("{o} would be moved into itself"));
                    }
                    // Every entry it carries passes where it is and where it lands.
                    let (mut seen, mut bytes) = (0, 0);
                    scan(&src, None, &trel, &mut seen, &mut bytes, Some(&comps))?;
                }
                Kind::Link => return Err(format!("{o} is a symlink")),
                Kind::Other => return Err(format!("{o} is a special file")),
            }
            let excl = match dest.dir.stat(&tname)? {
                None => true,
                Some(_) if no_clobber => continue,
                Some(t) if kind(&t) == Kind::File && kind(&st) == Kind::File && t.st_nlink == 1 => false,
                Some(t) if kind(&t) == Kind::Dir && kind(&st) == Kind::Dir => false,
                Some(_) => return Err(format!("{} is in the way", show(&trel))),
            };
            rename(&sdir, name, &dest.dir, &tname, excl)?;
            n += 1;
        }
        Ok(format!("moved {n} item{}", if n == 1 { "" } else { "s" }))
    }
}

/// Everything under `src`, checked before a copy or a move: no symlink or special file, no multiply-linked file, every
/// entry's landing path (`trel` + its path) and, for a move, its current path (`old` + its path) through
/// [`write_bar`], no secret name; at most [`MAX_ENTRIES`] entries and [`MAX_BYTES`] bytes. `target`: the folder a copy
/// merges into, whose entries in the way must be plain (a folder for a folder, a single-link file for a file).
fn scan(src: &D, target: Option<&D>, trel: &[OsString], seen: &mut usize, bytes: &mut u64, old: Option<&[OsString]>) -> Result<(), String> {
    for n in src.entries()? {
        *seen += 1;
        if *seen > MAX_ENTRIES {
            return Err(format!("more than {MAX_ENTRIES} entries"));
        }
        let st = src.stat(&n)?.ok_or_else(|| format!("{} changed while it was read", n.to_string_lossy()))?;
        let to: Vec<OsString> = trel.iter().cloned().chain(std::iter::once(n.clone())).collect();
        let k = kind(&st);
        match k {
            Kind::Link => return Err(format!("{} is a symlink", show(&to))),
            Kind::Other => return Err(format!("{} is a special file", show(&to))),
            Kind::File if st.st_nlink != 1 => return Err(format!("{} is hard-linked elsewhere", show(&to))),
            Kind::File => {
                *bytes += st.st_size as u64;
                if *bytes > MAX_BYTES {
                    return Err("more than 1 GB to copy".into());
                }
            }
            Kind::Dir => {}
        }
        if secret_name(&n) {
            return Err(format!("{} may hold secrets", show(&to)));
        }
        bar(write_bar(&rel_of(&to)))?;
        let from: Option<Vec<OsString>> = old.map(|o| o.iter().cloned().chain(std::iter::once(n.clone())).collect());
        if let Some(f) = &from {
            bar(write_bar(&rel_of(f)))?;
        }
        let mut sub_target = None;
        if let Some(t) = target {
            match (t.stat(&n)?, k) {
                (None, _) => {}
                (Some(x), Kind::Dir) if kind(&x) == Kind::Dir => sub_target = Some(t.sub(&n)?),
                (Some(x), Kind::File) if kind(&x) == Kind::File && x.st_nlink == 1 => {}
                (Some(_), _) => return Err(format!("{} is in the way (a symlink, a hard link, or another kind)", show(&to))),
            }
        }
        if k == Kind::Dir {
            scan(&src.sub(&n)?, sub_target.as_ref(), &to, seen, bytes, from.as_deref())?;
        }
    }
    Ok(())
}

/// `src` into `t`, entry by entry, each checked again as it is copied. (files, folders) made.
fn copy_tree(src: &D, t: &D, trel: &[OsString], keep: bool, no_clobber: bool, budget: &mut u64, seen: &mut usize) -> Result<(usize, usize), String> {
    let (mut files, mut folders) = (0, 0);
    for n in src.entries()? {
        *seen += 1;
        if *seen > 2 * MAX_ENTRIES {
            return Err(format!("more than {MAX_ENTRIES} entries"));
        }
        let to: Vec<OsString> = trel.iter().cloned().chain(std::iter::once(n.clone())).collect();
        if secret_name(&n) {
            return Err(format!("{} may hold secrets", show(&to)));
        }
        bar(write_bar(&rel_of(&to)))?;
        let st = src.stat(&n)?.ok_or_else(|| format!("{} changed while it was copied", show(&to)))?;
        match kind(&st) {
            Kind::File => {
                if copy_file(src, &n, t, &n, keep, no_clobber, budget).map_err(|e| format!("{}: {e}", show(&to)))? {
                    files += 1;
                }
            }
            Kind::Dir => {
                match t.stat(&n)? {
                    None => {
                        t.mkdir(&n)?;
                        folders += 1;
                    }
                    Some(x) if kind(&x) == Kind::Dir => {}
                    Some(_) => return Err(format!("{} is in the way", show(&to))),
                }
                let (f, d) = copy_tree(&src.sub(&n)?, &t.sub(&n)?, &to, keep, no_clobber, budget, seen)?;
                files += f;
                folders += d;
            }
            _ => return Err(format!("{} is a symlink or a special file", show(&to))),
        }
    }
    Ok((files, folders))
}

/// One file: opened without following a link, a regular file with one link; written under a fresh name in the target
/// folder and renamed into place there. Ok(false): skipped (`-n` and something is there).
fn copy_file(sdir: &D, sname: &OsStr, tdir: &D, tname: &OsStr, keep: bool, no_clobber: bool, budget: &mut u64) -> Result<bool, String> {
    let mut src = sdir.open(sname, libc::O_RDONLY | libc::O_NONBLOCK, 0).map_err(|e| match e.raw_os_error() {
        Some(libc::ELOOP) => "the source is a symlink".to_string(),
        _ => format!("the source can't be opened ({e})"),
    })?;
    let st = fstat(src.as_raw_fd())?;
    if kind(&st) != Kind::File {
        return Err("the source isn't a regular file".into());
    }
    if st.st_nlink != 1 {
        return Err("the source is hard-linked elsewhere".into());
    }
    let replace = match tdir.stat(tname)? {
        None => false,
        Some(_) if no_clobber => return Ok(false),
        Some(t) if kind(&t) == Kind::File && t.st_nlink == 1 => true,
        Some(t) if kind(&t) == Kind::File => return Err("the target is hard-linked elsewhere".into()),
        Some(_) => return Err("the target is a symlink, a folder or a special file".into()),
    };
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let short: String = tname.to_string_lossy().chars().take(80).collect();
    let tmp = OsString::from(format!(".{short}.coool-copy-{}-{}.tmp", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let mode = (st.st_mode as libc::c_uint) & 0o777;
    let mut out = tdir.open(&tmp, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL, mode).map_err(|e| format!("can't write beside the target ({e})"))?;
    let done = (|| -> Result<(), String> {
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let k = src.read(&mut buf).map_err(|e| e.to_string())?;
            if k == 0 {
                break;
            }
            if k as u64 > *budget {
                return Err("more than 1 GB to copy".into());
            }
            *budget -= k as u64;
            out.write_all(&buf[..k]).map_err(|e| e.to_string())?;
        }
        if keep {
            // SAFETY: a live descriptor.
            unsafe { libc::fchmod(out.as_raw_fd(), mode as libc::mode_t) };
            let times = [libc::timespec { tv_sec: st.st_atime, tv_nsec: st.st_atime_nsec }, libc::timespec { tv_sec: st.st_mtime, tv_nsec: st.st_mtime_nsec }];
            // SAFETY: a live descriptor and two timespecs.
            unsafe { libc::futimens(out.as_raw_fd(), times.as_ptr()) };
        }
        out.sync_all().map_err(|e| e.to_string())?;
        rename(tdir, &tmp, tdir, tname, !replace)
    })();
    if done.is_err() {
        tdir.unlink(&tmp);
    }
    done.map(|_| true)
}

#[cfg(test)]
mod tests;
