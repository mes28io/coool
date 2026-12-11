//! coool's file helper for judged commands (CHAT_SPEC "Harmless file commands"): `coool --coool-safe-fs <grant id>`.
//!
//! # Threat model
//!
//! The attacker is the agent of a chat in an edit-enabled mode (Accept edits) with NO approved shell: it can create
//! and overwrite regular files and folders inside the project with its file tools, and submit Bash commands, which
//! the judge (`chat/judge.rs`) either allows or hands to the person. It can't make symlinks, rename, or run anything
//! of its own. A process that can rename or symlink concurrently already has an approved shell (the person allowed
//! it) and is out of scope: such a process can move a held-open folder elsewhere between the check and the write,
//! swap an entry between `stat` and `rename`, or substitute the staging name before it is published. What the file
//! tools alone can do concurrently (create a file or folder at a name, add an entry to a folder being moved) gives
//! nothing they couldn't do directly: every name the helper creates is either checked when it creates it or
//! created exclusively (`O_EXCL`, `RENAME_EXCL`, so a file made meanwhile at that name makes it fail), its staging
//! names are random, and an entry slipped into a folder during a move lands where the file tools could have written
//! it themselves. That includes a secret-named file added to a folder after the helper scanned it for a move: the
//! file tools could write that name at the destination directly.
//!
//! The guarantee is a name policy: coool never creates, writes, moves or reads files with protected or secret names
//! ([`write_bar`], [`secret_name`]), never writes outside the project and never reads outside the project but the
//! exact source folders the grant names. It is not a promise about contents: a token in `notes.txt` is a file like
//! any other.
//!
//! # Grants
//!
//! When the judge allows a command that writes or reads file contents, the chat (in the app or the chat host) writes
//! a single-use grant: a 0600 JSON file named by a random 128-bit id in a 0700 folder of the account's
//! (`~/Library/Application Support/coool/safe-fs-grants`), holding the operation, its options, the project folder,
//! the source folders and the exact absolute paths, valid for [`GRANT_TTL_MS`]. The command the agent's shell runs
//! carries only the id. The helper takes everything from the grant and nothing from its arguments or environment:
//! it renames the grant away first (one caller wins), reads it, removes it, checks it, and refuses without a valid
//! one. A direct call (`--root`, a made-up id, a reused or expired grant) does nothing.
//!
//! # Checks (written as if the judge didn't exist)
//!
//! - No environment (no `PATH`, no settings, no `$HOME`: the home folder is the account's, from the user database)
//!   and no other program.
//! - The project folder must be canonical, at least two levels deep, not the home folder or above it, not a
//!   credential folder, not the grants' folder, inside or above it: by identity ([`root_refusal`], device and inode
//!   of each folder opened on the way), so another spelling of the home folder is the home folder.
//! - A copy or a move never carries a regular file with an execute bit. A `cp`/`mv` grant says whether its
//!   destination was an existing folder; a change is refused.
//! - Each path is absolute without `.` or `..` and reached from an open descriptor of the project (or a grant's
//!   source folder), one component at a time with `openat(O_NOFOLLOW | O_DIRECTORY)`: a symlink anywhere is refused.
//! - Every name created, written, moved from or moved to (each folder `mkdir -p` makes, every entry a recursive copy
//!   or a folder move carries) passes [`write_bar`]; every path read passes [`secret_name`] on each component.
//! - Regular files with more than one link are refused as a source, a target and a read; symlinks and special files
//!   anywhere in a copy or a move.
//! - A copy writes each file under a random staging name (`.coool-staging-<hex>`, `O_CREAT | O_EXCL | O_NOFOLLOW`) in
//!   the target's open folder and renames it into place there (`renameatx_np`, `RENAME_EXCL` when nothing was there).
//!   All sources are checked (whole trees, command-wide caps of [`MAX_ENTRIES`] entries and [`MAX_BYTES`] bytes)
//!   before the first write, and each entry again as it is copied.
//! - A read opens each file through the project's descriptor (`O_NOFOLLOW | O_NONBLOCK` per component), checks the
//!   opened descriptor (a regular file, one link) and reads from it; at most [`MAX_OUT`] bytes are printed.
//!
//! It exits 0 (a write prints one line), 1 (`cmp`: the files differ) or 2 with the reason it refused.

use crate::chat::acp::policy::{AGENT_NOTES, ANYWHERE, ENV_EXAMPLES, NESTED_NOTES, fold, protected, secret};
use serde::{Deserialize, Serialize};
use std::ffi::{CString, OsStr, OsString};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

/// The executable's mode switch (`app/src-tauri/src/main.rs`).
pub const FLAG: &str = "--coool-safe-fs";
/// Entries one command may copy or move (all its sources together).
pub const MAX_ENTRIES: usize = 5000;
/// Bytes one command may copy.
pub const MAX_BYTES: u64 = 1 << 30;
/// Bytes a read prints.
pub const MAX_OUT: u64 = 1 << 20;
/// How long a grant is good for.
pub const GRANT_TTL_MS: u64 = 60_000;
const GRANT_VERSION: u32 = 1;
const GRANT_MAX: u64 = 64 * 1024;
/// A file `tail` reads whole.
const TAIL_MAX: u64 = 64 << 20;
const STAGING: &str = ".coool-staging-";

/// Top folders of the home folder that hold credentials or the agents' own settings: never a project.
pub const CREDENTIAL_DIRS: &[&str] = &[".ssh", ".aws", ".gnupg", ".claude", ".codex", ".gemini", ".opencode", ".config", ".docker", ".kube", ".azure", ".netrc", ".npmrc", ".pypirc", ".git-credentials", ".password-store", "library"];

/// `p` is a credential location under `home` (both canonical).
pub fn credential(home: &Path, p: &Path) -> bool {
    let Ok(rel) = p.strip_prefix(home) else { return false };
    let first = rel.components().next().map(|c| fold(&c.as_os_str().to_string_lossy())).unwrap_or_default();
    CREDENTIAL_DIRS.contains(&first.as_str())
}

/// (device, inode) of `p`, links followed; None if it can't be read.
pub fn id_of(p: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()))
}

/// The (device, inode) of `p` and of each of its ancestors that can be read.
pub fn ids_up(p: &Path) -> Vec<(u64, u64)> {
    p.ancestors().filter_map(id_of).collect()
}

/// Why a folder may never be a project, by identity, not spelling (`/System/Volumes/Data/Users/x` is `/Users/x`):
/// `chain` is the (device, inode) of the folder (first) and of each of its ancestors. The home folder or above it,
/// inside a credential folder, the grants' folder, inside it or above it.
pub fn root_refusal(chain: &[(u64, u64)], sys: &Sys) -> Option<String> {
    let Some(me) = chain.first() else { return Some("the project folder can't be read".into()) };
    if ids_up(&sys.home).contains(me) {
        return Some("the project folder is the home folder or above it".into());
    }
    if CREDENTIAL_DIRS.iter().filter_map(|c| id_of(&sys.home.join(c))).any(|id| chain.contains(&id)) {
        return Some("the project folder is in a credential folder".into());
    }
    if ids_up(&sys.grants).contains(me) || id_of(&sys.grants).is_some_and(|g| chain.contains(&g)) {
        return Some("the project folder holds or is in coool's grants".into());
    }
    None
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
            return Some(format!("{show} has a secret name ({}; only {} are examples)", n.to_string_lossy(), ENV_EXAMPLES.join(", ")));
        }
    }
    None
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
    /// Temp folders a grant may name as a source, canonical.
    pub temps: Vec<PathBuf>,
    /// The grants' folder.
    pub grants: PathBuf,
}

impl Sys {
    /// The account's home folder from the user database; `/private/tmp` and the account's own temp folder; the
    /// grants' folder in the account's coool data.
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
        let grants = home.join("Library/Application Support/coool/safe-fs-grants");
        Ok(Sys { home, temps, grants })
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

fn random_hex() -> Result<String, String> {
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).map_err(|e| format!("no randomness ({e})"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

// ------------------------------------------------------------------ grants

/// One allowed operation, exactly (see the module's header).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    pub v: u32,
    /// `cp`, `mv`, `mkdir`, `touch`, `cat`, `head`, `tail`, `wc`, `cmp`.
    pub op: String,
    /// One letter per option ([`Op::flags`]).
    pub flags: String,
    /// `head`/`tail`: the count of `-n`/`-c` (`+N` for tail: from line or byte N).
    pub count: Option<String>,
    /// The project folder, canonical.
    pub root: PathBuf,
    /// `cp`: the folders outside the project its sources come from (this chat's tool results, a temp folder).
    pub from: Vec<PathBuf>,
    /// The paths, absolute (a destination folder keeps its trailing `/`).
    pub args: Vec<String>,
    /// `cp`/`mv`: whether the destination was an existing folder when the judge looked (things land in it under
    /// their own names) or not (one source lands under that name). Required for both; a change is refused.
    #[serde(default)]
    pub into: Option<bool>,
    pub expires_ms: u64,
}

impl Grant {
    pub fn new(op: Op, flags: &str, count: Option<String>, root: &Path, from: Vec<PathBuf>, args: Vec<String>) -> Grant {
        let mut f = String::new();
        for c in flags.chars().filter(|c| op.flags().contains(*c)) {
            if !f.contains(c) {
                f.push(c);
            }
        }
        Grant { v: GRANT_VERSION, op: op.name().into(), flags: f, count, root: root.to_path_buf(), from, args, into: None, expires_ms: 0 }
    }
}

/// The grants' folder, made 0700 if missing; refused if it is a link, someone else's or open to others.
fn grant_dir(dir: &Path, create: bool) -> Result<D, String> {
    if create && std::fs::symlink_metadata(dir).is_err() {
        if let Some(p) = dir.parent() {
            std::fs::create_dir_all(p).map_err(|e| format!("the grants' folder can't be made ({e})"))?;
        }
        use std::os::unix::fs::DirBuilderExt;
        let _ = std::fs::DirBuilder::new().mode(0o700).create(dir);
    }
    let d = D::open_abs(dir)?;
    let st = fstat(d.fd.as_raw_fd())?;
    // SAFETY: getuid can't fail.
    if st.st_uid != unsafe { libc::getuid() } || st.st_mode & 0o077 != 0 {
        return Err("the grants' folder isn't private to this account".into());
    }
    Ok(d)
}

/// Writes `g` (valid for [`GRANT_TTL_MS`] from now) as a new grant; its id. Old grants nobody used are removed.
pub fn issue(dir: &Path, g: &Grant) -> Result<String, String> {
    let d = grant_dir(dir, true)?;
    let mut g = g.clone();
    g.expires_ms = now_ms() + GRANT_TTL_MS;
    let body = serde_json::to_vec(&g).map_err(|e| e.to_string())?;
    let id = random_hex()?;
    let mut f = d.open(OsStr::new(&format!("{id}.json")), libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL, 0o600).map_err(|e| format!("the grant can't be written ({e})"))?;
    f.write_all(&body).and_then(|_| f.sync_all()).map_err(|e| format!("the grant can't be written ({e})"))?;
    sweep(&d);
    Ok(id)
}

/// Grants (and taken ones) older than ten minutes: removed.
fn sweep(d: &D) {
    let Ok(names) = d.entries() else { return };
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(600);
    for n in names {
        if let Ok(Some(st)) = d.stat(&n) {
            let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(st.st_mtime.max(0) as u64);
            if kind(&st) == Kind::File && t < old {
                d.unlink(&n);
            }
        }
    }
}

/// The grant `id`, taken: renamed away first (only one caller gets it), read, removed, then checked.
pub fn redeem(dir: &Path, id: &str) -> Result<Grant, String> {
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
        return Err("coool's file helper runs only with a grant coool wrote".into());
    }
    let d = grant_dir(dir, false).map_err(|_| "no grant (coool's file helper runs only with a grant coool wrote)".to_string())?;
    let taken = OsString::from(format!(".{id}.taken-{}", random_hex()?));
    rename(&d, OsStr::new(&format!("{id}.json")), &d, &taken, true).map_err(|_| "no such grant (used already, or never written)".to_string())?;
    let read = (|| -> Result<Vec<u8>, String> {
        let mut f = d.open(&taken, libc::O_RDONLY | libc::O_NONBLOCK, 0).map_err(|e| format!("the grant can't be read ({e})"))?;
        let st = fstat(f.as_raw_fd())?;
        // SAFETY: getuid can't fail.
        if kind(&st) != Kind::File || st.st_nlink != 1 || st.st_uid != unsafe { libc::getuid() } || st.st_mode & 0o077 != 0 || st.st_size as u64 > GRANT_MAX {
            return Err("the grant isn't one coool wrote".into());
        }
        let mut b = Vec::new();
        Read::take(&mut f, GRANT_MAX).read_to_end(&mut b).map_err(|e| e.to_string())?;
        Ok(b)
    })();
    d.unlink(&taken);
    let g: Grant = serde_json::from_slice(&read?).map_err(|_| "the grant can't be read".to_string())?;
    if g.v != GRANT_VERSION {
        return Err("a grant of another version".into());
    }
    if g.expires_ms <= now_ms() || g.expires_ms > now_ms() + GRANT_TTL_MS {
        return Err("the grant expired".into());
    }
    Ok(g)
}

/// The entry point: `args` after the mode switch. Exit code 0, 1 (`cmp`: different) or 2 (refused).
pub fn main(args: &[String]) -> i32 {
    let out = std::io::stdout();
    let mut out = out.lock();
    match Sys::real().and_then(|s| run(args, &s, &mut out)) {
        Ok(d) => {
            if let Some(l) = d.line {
                let _ = writeln!(out, "coool: {l}");
            }
            d.code
        }
        Err(why) => {
            let _ = out.flush();
            eprintln!("coool refused this file command: {why}. Ask the person if it is still needed.");
            2
        }
    }
}

/// What a run did.
#[derive(Debug, PartialEq, Eq)]
pub struct Done {
    /// A write's one line.
    pub line: Option<String>,
    pub code: i32,
}

/// `args` must be exactly one grant id.
pub fn run(args: &[String], sys: &Sys, out: &mut dyn Write) -> Result<Done, String> {
    let [id] = args else { return Err("coool's file helper takes only a grant id".into()) };
    let g = redeem(&sys.grants, id)?;
    exec(&req_of(&g)?, sys, out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Cp,
    Mv,
    Mkdir,
    Touch,
    Cat,
    Head,
    Tail,
    Wc,
    Cmp,
}

impl Op {
    pub fn parse(s: &str) -> Option<Op> {
        Some(match s {
            "cp" => Op::Cp,
            "mv" => Op::Mv,
            "mkdir" => Op::Mkdir,
            "touch" => Op::Touch,
            "cat" => Op::Cat,
            "head" => Op::Head,
            "tail" => Op::Tail,
            "wc" => Op::Wc,
            "cmp" => Op::Cmp,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Op::Cp => "cp",
            Op::Mv => "mv",
            Op::Mkdir => "mkdir",
            Op::Touch => "touch",
            Op::Cat => "cat",
            Op::Head => "head",
            Op::Tail => "tail",
            Op::Wc => "wc",
            Op::Cmp => "cmp",
        }
    }
    /// The options it takes, one letter each (`head`/`tail`: `n` lines or `c` bytes, with the grant's count).
    pub fn flags(self) -> &'static str {
        match self {
            Op::Cp => "Rpnf",
            Op::Mv => "fn",
            Op::Mkdir => "p",
            Op::Touch => "cam",
            Op::Cat => "n",
            Op::Head | Op::Tail => "nc",
            Op::Wc => "lwc",
            Op::Cmp => "s",
        }
    }
    fn bounds(self) -> (usize, usize) {
        match self {
            Op::Cp | Op::Mv => (2, 32),
            Op::Cmp => (2, 2),
            Op::Cat | Op::Head | Op::Tail => (1, 16),
            _ => (1, 32),
        }
    }
}

/// A grant, checked for shape.
#[derive(Clone, Debug)]
pub struct Req {
    pub op: Op,
    pub root: PathBuf,
    pub from: Vec<PathBuf>,
    pub flags: String,
    pub count: Option<(bool, u64)>,
    pub operands: Vec<String>,
    pub into: Option<bool>,
}

fn req_of(g: &Grant) -> Result<Req, String> {
    let op = Op::parse(&g.op).ok_or("an unknown operation")?;
    if let Some(c) = g.flags.chars().find(|c| !op.flags().contains(*c)) {
        return Err(format!("{} doesn't take -{c}", op.name()));
    }
    if !g.from.is_empty() && (op != Op::Cp || g.from.len() > 4) {
        return Err("source folders for an operation that takes none".into());
    }
    let count = match (&g.count, op) {
        (None, _) => None,
        (Some(c), Op::Head | Op::Tail) => {
            let (plus, digits) = match c.strip_prefix('+') {
                Some(d) if op == Op::Tail => (true, d),
                _ => (false, c.as_str()),
            };
            if digits.is_empty() || digits.len() > 9 || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(format!("the count {c:?}"));
            }
            Some((plus, digits.parse().map_err(|_| "a count")?))
        }
        _ => return Err("a count for an operation that takes none".into()),
    };
    let (min, max) = op.bounds();
    if g.args.len() < min || g.args.len() > max {
        return Err(format!("{} with {} paths", op.name(), g.args.len()));
    }
    if matches!(op, Op::Cp | Op::Mv) != g.into.is_some() {
        return Err("the grant doesn't say what its destination was".into());
    }
    Ok(Req { op, root: g.root.clone(), from: g.from.clone(), flags: g.flags.clone(), count, operands: g.args.clone(), into: g.into })
}

/// Does `req`, checking everything (see the module's header).
pub fn exec(req: &Req, sys: &Sys, out: &mut dyn Write) -> Result<Done, String> {
    let root = open_root(&req.root, sys)?;
    let r = Ctx { root_path: &req.root, root: &root, req };
    let line = |s: String| Ok(Done { line: Some(s), code: 0 });
    match req.op {
        Op::Mkdir => line(r.mkdir()?),
        Op::Touch => line(r.touch()?),
        Op::Cp => {
            let mut from = Vec::new();
            for f in &req.from {
                from.push((f.clone(), open_from(f, &req.root, sys)?));
            }
            line(r.cp(&from)?)
        }
        Op::Mv => line(r.mv()?),
        _ => r.read(out),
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
    // The same by identity, from the descriptors it opened on the way.
    let (d, mut chain) = D::open_abs_ids(root)?;
    chain.reverse();
    bar(root_refusal(&chain, sys))?;
    Ok(d)
}

/// A grant's source folder: a session's tool-results folder (`~/.claude/projects/<p>/<session>/tool-results`) or a
/// temp folder; never inside the project, never above it. Which session's is the grant's (the judge names the chat's
/// own, from its session record).
fn open_from(f: &Path, root: &Path, sys: &Sys) -> Result<D, String> {
    if !f.is_absolute() || f.canonicalize().ok().as_deref() != Some(f) || f.starts_with(root) || root.starts_with(f) {
        return Err(format!("{} isn't a folder coool copies from", f.display()));
    }
    let temp = sys.temps.iter().any(|t| t == f);
    let tool = f.strip_prefix(sys.home.join(".claude/projects")).ok().is_some_and(|rel| {
        let p: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        p.len() == 3 && session_ok(&p[1]) && p[2] == "tool-results"
    });
    if !temp && !tool {
        return Err(format!("{} isn't a tool-results or temp folder", f.display()));
    }
    D::open_abs(f)
}

/// `p` (absolute, no `.`/`..`, an optional trailing `/`) below `base`: its components. None: not below it.
fn locate(base: &Path, p: &str) -> Option<Vec<OsString>> {
    if !p.starts_with('/') || p.contains('\0') {
        return None;
    }
    let mut comps = Vec::new();
    for c in Path::new(p).components() {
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

fn join(base: &[OsString], n: &OsStr) -> Vec<OsString> {
    base.iter().cloned().chain(std::iter::once(n.to_os_string())).collect()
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

#[cfg(target_os = "macos")]
fn clear_errno() {
    // SAFETY: the thread's errno.
    unsafe { *libc::__error() = 0 };
}

#[cfg(not(target_os = "macos"))]
fn clear_errno() {
    // SAFETY: the thread's errno.
    unsafe { *libc::__errno_location() = 0 };
}

/// An open folder: everything below it is reached through it, never through a link.
struct D {
    fd: OwnedFd,
}

impl D {
    /// An absolute path, each component opened from the one before without following a link.
    fn open_abs(p: &Path) -> Result<D, String> {
        Ok(Self::open_abs_ids(p)?.0)
    }

    /// [`D::open_abs`], with the (device, inode) of `/` and of each folder opened on the way, in order.
    fn open_abs_ids(p: &Path) -> Result<(D, Vec<(u64, u64)>), String> {
        let slash = CString::new("/").expect("no NUL");
        // SAFETY: a NUL-terminated path.
        let fd = unsafe { libc::open(slash.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC) };
        if fd < 0 {
            return Err(format!("/ can't be opened ({})", last_err()));
        }
        // SAFETY: a descriptor just opened, owned from here.
        let mut d = D { fd: unsafe { OwnedFd::from_raw_fd(fd) } };
        let mut ids = vec![d.id()?];
        for c in p.components() {
            match c {
                Component::RootDir => {}
                Component::Normal(n) => {
                    d = d.sub(n).map_err(|e| format!("{}: {e}", p.display()))?;
                    ids.push(d.id()?);
                }
                _ => return Err(format!("{} isn't a plain path", p.display())),
            }
        }
        Ok((d, ids))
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

    /// The names in this folder (not `.` and `..`), at most [`MAX_ENTRIES`] + 1. A read error is an error, never a
    /// short listing.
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
        let r = loop {
            clear_errno();
            // SAFETY: a live stream.
            let e = unsafe { libc::readdir(dir) };
            if e.is_null() {
                let err = last_err();
                break if err.raw_os_error().unwrap_or(0) != 0 { Err(format!("a folder can't be read to the end ({err})")) } else { Ok(()) };
            }
            // SAFETY: d_name is NUL-terminated within the entry.
            let name = unsafe { std::ffi::CStr::from_ptr((*e).d_name.as_ptr()) };
            let b = name.to_bytes();
            if b != b"." && b != b".." {
                out.push(OsStr::from_bytes(b).to_os_string());
            }
            if out.len() > MAX_ENTRIES {
                break Ok(());
            }
        };
        // SAFETY: the stream, closed once.
        unsafe { libc::closedir(dir) };
        r.map(|_| out)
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

/// Command-wide counters: entries checked before any write, entries written.
#[derive(Default)]
struct Count {
    scanned: usize,
    bytes: u64,
    done: usize,
}

impl Count {
    fn scan(&mut self, size: u64) -> Result<(), String> {
        self.scanned += 1;
        self.bytes += size;
        if self.scanned > MAX_ENTRIES {
            return Err(format!("more than {MAX_ENTRIES} entries"));
        }
        if self.bytes > MAX_BYTES {
            return Err("more than 1 GB to copy".into());
        }
        Ok(())
    }
    fn write(&mut self) -> Result<(), String> {
        self.done += 1;
        if self.done > MAX_ENTRIES { Err(format!("more than {MAX_ENTRIES} entries")) } else { Ok(()) }
    }
}

/// One source of a copy or a move, checked, held open.
struct Src {
    dir: D,
    name: OsString,
    tname: OsString,
    trel: Vec<OsString>,
    /// A folder: itself, and the folder it merges into (a copy).
    tree: Option<(D, Option<D>)>,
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
            // `touch dir/`: a folder that exists, nothing else.
            let folder = o.ends_with('/');
            bar(write_bar(&rel_of(&comps)))?;
            let (dir, _) = walk(self.root, parent)?;
            let file = match dir.stat(name)? {
                None if folder => return Err(format!("{}/ doesn't exist", show(&comps))),
                None if f.contains('c') => continue,
                None => dir.open(name, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL, 0o666).map_err(|e| format!("{} can't be made ({e})", show(&comps)))?,
                Some(st) if kind(&st) == Kind::Dir => dir.open(name, libc::O_RDONLY | libc::O_DIRECTORY, 0).map_err(|e| format!("{} can't be opened ({e})", show(&comps)))?,
                Some(_) if folder => return Err(format!("{} isn't a folder", show(&comps))),
                Some(st) if kind(&st) == Kind::File && st.st_nlink == 1 => dir.open(name, libc::O_RDONLY | libc::O_NONBLOCK, 0).map_err(|e| format!("{} can't be opened ({e})", show(&comps)))?,
                Some(st) if kind(&st) == Kind::File => return Err(format!("{} is hard-linked elsewhere", show(&comps))),
                Some(_) => return Err(format!("{} is a symlink or a special file", show(&comps))),
            };
            let st = fstat(file.as_raw_fd())?;
            let ok = match kind(&st) {
                Kind::Dir => true,
                Kind::File => !folder && st.st_nlink == 1,
                _ => false,
            };
            if !ok {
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
            let was_dir = self.req.into == Some(true);
            match pdir.stat(name)? {
                Some(st) if kind(&st) == Kind::Dir && !was_dir => return Err(format!("{} became a folder after coool allowed this", show(&comps))),
                Some(st) if kind(&st) != Kind::Dir && was_dir => return Err(format!("{} is no longer a folder", show(&comps))),
                None if was_dir => return Err(format!("{} is no longer a folder", show(&comps))),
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
        if self.req.into != Some(true) {
            return Err("the project folder as a destination name".into());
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
        let mut count = Count::default();
        // Every source checked (folders in full, command-wide caps) before the first write.
        let mut srcs: Vec<Src> = Vec::new();
        for o in &ops[..ops.len() - 1] {
            let (base, comps) = match locate(self.root_path, o) {
                Some(c) => (self.root, c),
                None => from.iter().find_map(|(p, d)| locate(p, o).map(|c| (d, c))).ok_or_else(|| format!("{o} is neither in the project nor in a folder coool copies from"))?,
            };
            let Some((name, parent)) = comps.split_last() else { return Err(format!("{o} is a whole folder coool copies from")) };
            if o.ends_with('/') {
                return Err(format!("{o} ends in `/`"));
            }
            if let Some(s) = comps.iter().find(|c| secret_name(c)) {
                return Err(format!("{} has a secret name", s.to_string_lossy()));
            }
            let (sdir, _) = walk(base, parent)?;
            let st = sdir.stat(name)?.ok_or_else(|| format!("{o} doesn't exist"))?;
            let tname = dest.name.clone().unwrap_or_else(|| name.clone());
            let trel = join(&dest.rel, &tname);
            bar(write_bar(&rel_of(&trel)))?;
            if srcs.iter().any(|s| s.tname == tname) {
                return Err(format!("two sources land on {}", show(&trel)));
            }
            let tree = match kind(&st) {
                Kind::File if st.st_nlink != 1 => return Err(format!("{o} is hard-linked elsewhere")),
                Kind::File if exec_bit(&st) => return Err(format!("{o} is executable (a copy would be a new program)")),
                Kind::File => {
                    count.scan(st.st_size as u64)?;
                    match dest.dir.stat(&tname)? {
                        None => {}
                        Some(t) if kind(&t) == Kind::File && t.st_nlink == 1 => {}
                        Some(_) => return Err(format!("{} is in the way (a folder, a symlink or a hard link)", show(&trel))),
                    }
                    None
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
                    scan(&src, target.as_ref(), &trel, &mut count, None)?;
                    Some((src, target))
                }
                Kind::Dir => return Err(format!("{o} is a folder (cp without -R)")),
                Kind::Link => return Err(format!("{o} is a symlink")),
                Kind::Other => return Err(format!("{o} is a special file")),
            };
            srcs.push(Src { dir: sdir, name: name.clone(), tname, trel, tree });
        }
        let mut budget = MAX_BYTES;
        let (mut files, mut folders) = (0usize, 0usize);
        for s in &srcs {
            match &s.tree {
                None => {
                    count.write()?;
                    if copy_file(&s.dir, &s.name, &dest.dir, &s.tname, keep, no_clobber, &mut budget).map_err(|e| format!("{}: {e}", show(&s.trel)))? {
                        files += 1;
                    }
                }
                Some((src, target)) => {
                    if target.is_none() {
                        bar(write_bar(&rel_of(&s.trel)))?;
                        if !dest.dir.mkdir(&s.tname)? {
                            return Err(format!("{} appeared meanwhile", show(&s.trel)));
                        }
                    }
                    let t = dest.dir.sub(&s.tname)?;
                    let (f, d) = copy_tree(src, &t, &s.trel, keep, no_clobber, &mut budget, &mut count)?;
                    files += f;
                    folders += d + 1;
                }
            }
        }
        let to = match &dest.name {
            Some(n) => show(&join(&dest.rel, n)),
            None => format!("{}/", show(&dest.rel)),
        };
        Ok(format!("copied {files} file{}{} to {to}", if files == 1 { "" } else { "s" }, if folders > 0 { format!(" in {folders} folder{}", if folders == 1 { "" } else { "s" }) } else { String::new() }))
    }

    fn mv(&self) -> Result<String, String> {
        let ops = &self.req.operands;
        let no_clobber = self.req.flags.contains('n');
        let dest = self.dest(ops.len() - 1)?;
        let mut count = Count::default();
        // Every source checked before the first rename.
        let mut plan: Vec<(D, OsString, OsString, Vec<OsString>, bool)> = Vec::new();
        for o in &ops[..ops.len() - 1] {
            let comps = self.inside(o)?;
            let Some((name, parent)) = comps.split_last() else { return Err("the project folder itself".into()) };
            if o.ends_with('/') {
                return Err(format!("{o} ends in `/`"));
            }
            bar(write_bar(&rel_of(&comps)))?;
            let tname = dest.name.clone().unwrap_or_else(|| name.clone());
            let trel = join(&dest.rel, &tname);
            bar(write_bar(&rel_of(&trel)))?;
            if plan.iter().any(|p| p.2 == tname) {
                return Err(format!("two sources land on {}", show(&trel)));
            }
            let (sdir, _) = walk(self.root, parent)?;
            let st = sdir.stat(name)?.ok_or_else(|| format!("{o} doesn't exist"))?;
            match kind(&st) {
                Kind::File if st.st_nlink != 1 => return Err(format!("{} is hard-linked elsewhere", show(&comps))),
                Kind::File if exec_bit(&st) => return Err(format!("{} is executable (moving it would make a new program there)", show(&comps))),
                Kind::File => count.scan(0)?,
                Kind::Dir => {
                    let src = sdir.sub(name)?;
                    if dest.chain.contains(&src.id()?) {
                        return Err(format!("{o} would be moved into itself"));
                    }
                    // Every entry it carries passes where it is and where it lands.
                    scan(&src, None, &trel, &mut count, Some(&comps))?;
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
            plan.push((sdir, name.clone(), tname, trel, excl));
        }
        for (sdir, name, tname, _, excl) in &plan {
            rename(sdir, name, &dest.dir, tname, *excl)?;
        }
        Ok(format!("moved {} item{}", plan.len(), if plan.len() == 1 { "" } else { "s" }))
    }

    /// cat, head, tail, wc, cmp: each file opened through the project's descriptor and read from that descriptor.
    fn read(&self, out: &mut dyn Write) -> Result<Done, String> {
        let mut files = Vec::new();
        for o in &self.req.operands {
            let comps = self.inside(o)?;
            let Some((name, parent)) = comps.split_last() else { return Err("the project folder itself".into()) };
            if o.ends_with('/') {
                return Err(format!("{o} ends in `/`"));
            }
            if let Some(s) = comps.iter().find(|c| secret_name(c)) {
                return Err(format!("{} has a secret name", s.to_string_lossy()));
            }
            let (dir, _) = walk(self.root, parent)?;
            let f = dir.open(name, libc::O_RDONLY | libc::O_NONBLOCK, 0).map_err(|e| match e.raw_os_error() {
                Some(libc::ELOOP) => format!("{} is a symlink", show(&comps)),
                _ => format!("{} can't be opened ({e})", show(&comps)),
            })?;
            let st = fstat(f.as_raw_fd())?;
            if kind(&st) != Kind::File {
                return Err(format!("{} isn't a regular file", show(&comps)));
            }
            if st.st_nlink != 1 {
                return Err(format!("{} is hard-linked elsewhere", show(&comps)));
            }
            files.push((show(&comps), f, st.st_size as u64));
        }
        let mut w = Capped { out, left: MAX_OUT, cut: false };
        let mut code = 0;
        let many = files.len() > 1;
        let fl = &self.req.flags;
        match self.req.op {
            Op::Cat => {
                let mut line = 0u64;
                let mut at_start = true;
                for (_, mut f, _) in files {
                    let mut buf = vec![0u8; 64 * 1024];
                    loop {
                        let k = f.read(&mut buf).map_err(|e| e.to_string())?;
                        if k == 0 || w.cut {
                            break;
                        }
                        if fl.contains('n') {
                            for &b in &buf[..k] {
                                if at_start {
                                    line += 1;
                                    w.put(format!("{line:6}\t").as_bytes());
                                }
                                w.put(&[b]);
                                at_start = b == b'\n';
                            }
                        } else {
                            w.put(&buf[..k]);
                        }
                    }
                }
            }
            Op::Head | Op::Tail => {
                let bytes = fl.contains('c');
                let (plus, n) = self.req.count.unwrap_or((false, 10));
                for (i, (name, mut f, size)) in files.into_iter().enumerate() {
                    if many {
                        w.put(format!("{}==> {name} <==\n", if i > 0 { "\n" } else { "" }).as_bytes());
                    }
                    let data = if self.req.op == Op::Head {
                        let mut d = Vec::new();
                        if bytes {
                            Read::take(&mut f, n).read_to_end(&mut d).map_err(|e| e.to_string())?;
                        } else {
                            let mut r = std::io::BufReader::new(f);
                            let mut line = Vec::new();
                            for _ in 0..n {
                                line.clear();
                                if std::io::BufRead::read_until(&mut r, b'\n', &mut line).map_err(|e| e.to_string())? == 0 {
                                    break;
                                }
                                d.extend_from_slice(&line);
                                if d.len() as u64 > MAX_OUT {
                                    break;
                                }
                            }
                        }
                        d
                    } else {
                        if size > TAIL_MAX {
                            return Err(format!("{name} is too large for tail here"));
                        }
                        let mut all = Vec::new();
                        f.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
                        Read::take(&mut f, TAIL_MAX).read_to_end(&mut all).map_err(|e| e.to_string())?;
                        tail_of(&all, bytes, plus, n).to_vec()
                    };
                    w.put(&data);
                }
            }
            Op::Wc => {
                let (l, wd, c) = if fl.is_empty() { (true, true, true) } else { (fl.contains('l'), fl.contains('w'), fl.contains('c')) };
                let mut total = (0u64, 0u64, 0u64);
                for (name, f, _) in files.iter_mut().map(|(n, f, s)| (n.clone(), f, *s)) {
                    let (mut nl, mut nw, mut nc, mut inw) = (0u64, 0u64, 0u64, false);
                    let mut buf = vec![0u8; 64 * 1024];
                    loop {
                        let k = f.read(&mut buf).map_err(|e| e.to_string())?;
                        if k == 0 {
                            break;
                        }
                        nc += k as u64;
                        for &b in &buf[..k] {
                            if b == b'\n' {
                                nl += 1;
                            }
                            let space = b.is_ascii_whitespace();
                            if !space && !inw {
                                nw += 1;
                            }
                            inw = !space;
                        }
                    }
                    total = (total.0 + nl, total.1 + nw, total.2 + nc);
                    w.put(wc_line(l, wd, c, (nl, nw, nc), &name).as_bytes());
                }
                if many {
                    w.put(wc_line(l, wd, c, total, "total").as_bytes());
                }
            }
            Op::Cmp => {
                let mut it = files.into_iter();
                let ((an, af, _), (bn, bf, _)) = (it.next().expect("two"), it.next().expect("two"));
                let (mut ar, mut br) = (std::io::BufReader::new(af), std::io::BufReader::new(bf));
                let (mut pos, mut line) = (1u64, 1u64);
                let mut a = [0u8; 1];
                let mut b = [0u8; 1];
                loop {
                    let ka = ar.read(&mut a).map_err(|e| e.to_string())?;
                    let kb = br.read(&mut b).map_err(|e| e.to_string())?;
                    match (ka, kb) {
                        (0, 0) => break,
                        (0, _) | (_, 0) => {
                            code = 1;
                            if !fl.contains('s') {
                                let short = if ka == 0 { &an } else { &bn };
                                w.put(format!("cmp: EOF on {short}\n").as_bytes());
                            }
                            break;
                        }
                        _ if a[0] != b[0] => {
                            code = 1;
                            if !fl.contains('s') {
                                w.put(format!("{an} {bn} differ: char {pos}, line {line}\n").as_bytes());
                            }
                            break;
                        }
                        _ => {}
                    }
                    if a[0] == b'\n' {
                        line += 1;
                    }
                    pos += 1;
                }
            }
            _ => return Err("not a read".into()),
        }
        if w.cut {
            let _ = w.out.write_all(format!("\n(coool: output cut at {} MB)\n", MAX_OUT >> 20).as_bytes());
        }
        Ok(Done { line: None, code })
    }
}

/// A regular file with any execute bit: a copy or a move would put a new program at its destination.
fn exec_bit(st: &libc::stat) -> bool {
    (st.st_mode as u32) & 0o111 != 0
}

fn wc_line(l: bool, w: bool, c: bool, n: (u64, u64, u64), name: &str) -> String {
    let mut s = String::new();
    if l {
        s.push_str(&format!("{:8}", n.0));
    }
    if w {
        s.push_str(&format!("{:8}", n.1));
    }
    if c {
        s.push_str(&format!("{:8}", n.2));
    }
    format!("{s} {name}\n")
}

/// tail's part of `all`: the last `n` lines or bytes, or from line or byte `n` on (`plus`).
fn tail_of(all: &[u8], bytes: bool, plus: bool, n: u64) -> &[u8] {
    let n = n as usize;
    if bytes {
        return if plus { &all[n.saturating_sub(1).min(all.len())..] } else { &all[all.len().saturating_sub(n)..] };
    }
    if plus {
        let mut line = 1;
        for (i, b) in all.iter().enumerate() {
            if line >= n {
                return &all[i..];
            }
            if *b == b'\n' {
                line += 1;
            }
        }
        return if line >= n { &all[all.len()..] } else { &[] };
    }
    if n == 0 {
        return &[];
    }
    let body = all.strip_suffix(b"\n").unwrap_or(all);
    let mut seen = 0;
    for (i, b) in body.iter().enumerate().rev() {
        if *b == b'\n' {
            seen += 1;
            if seen == n {
                return &all[i + 1..];
            }
        }
    }
    all
}

/// A writer that stops at [`MAX_OUT`] bytes.
struct Capped<'a> {
    out: &'a mut dyn Write,
    left: u64,
    cut: bool,
}

impl Capped<'_> {
    fn put(&mut self, b: &[u8]) {
        if self.cut {
            return;
        }
        let k = (b.len() as u64).min(self.left) as usize;
        let _ = self.out.write_all(&b[..k]);
        self.left -= k as u64;
        if k < b.len() {
            self.cut = true;
        }
    }
}

/// Everything under `src`, checked before a copy or a move: no symlink or special file, no multiply-linked file, every
/// entry's landing path (`trel` + its path) and, for a move, its current path (`old` + its path) through
/// [`write_bar`], no secret name; counted on the command's counters. `target`: the folder a copy merges into, whose
/// entries in the way must be plain (a folder for a folder, a single-link file for a file).
fn scan(src: &D, target: Option<&D>, trel: &[OsString], count: &mut Count, old: Option<&[OsString]>) -> Result<(), String> {
    for n in src.entries()? {
        let st = src.stat(&n)?.ok_or_else(|| format!("{} changed while it was read", n.to_string_lossy()))?;
        let to = join(trel, &n);
        let k = kind(&st);
        match k {
            Kind::Link => return Err(format!("{} is a symlink", show(&to))),
            Kind::Other => return Err(format!("{} is a special file", show(&to))),
            Kind::File if st.st_nlink != 1 => return Err(format!("{} is hard-linked elsewhere", show(&to))),
            Kind::File if exec_bit(&st) => return Err(format!("{} is executable", show(&to))),
            Kind::File => count.scan(st.st_size as u64)?,
            Kind::Dir => count.scan(0)?,
        }
        if secret_name(&n) {
            return Err(format!("{} has a secret name", show(&to)));
        }
        bar(write_bar(&rel_of(&to)))?;
        let from: Option<Vec<OsString>> = old.map(|o| join(o, &n));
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
            scan(&src.sub(&n)?, sub_target.as_ref(), &to, count, from.as_deref())?;
        }
    }
    Ok(())
}

/// `src` into `t`, entry by entry, each checked again as it is copied. (files, folders) made.
fn copy_tree(src: &D, t: &D, trel: &[OsString], keep: bool, no_clobber: bool, budget: &mut u64, count: &mut Count) -> Result<(usize, usize), String> {
    let (mut files, mut folders) = (0, 0);
    for n in src.entries()? {
        count.write()?;
        let to = join(trel, &n);
        if secret_name(&n) {
            return Err(format!("{} has a secret name", show(&to)));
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
                let (f, d) = copy_tree(&src.sub(&n)?, &t.sub(&n)?, &to, keep, no_clobber, budget, count)?;
                files += f;
                folders += d;
            }
            _ => return Err(format!("{} is a symlink or a special file", show(&to))),
        }
    }
    Ok((files, folders))
}

/// One file: opened without following a link, a regular file with one link; written under a random staging name in
/// the target folder and renamed into place there. Ok(false): skipped (`-n` and something is there).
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
    if exec_bit(&st) {
        return Err("the source is executable".into());
    }
    let replace = match tdir.stat(tname)? {
        None => false,
        Some(_) if no_clobber => return Ok(false),
        Some(t) if kind(&t) == Kind::File && t.st_nlink == 1 => true,
        Some(t) if kind(&t) == Kind::File => return Err("the target is hard-linked elsewhere".into()),
        Some(_) => return Err("the target is a symlink, a folder or a special file".into()),
    };
    let tmp = OsString::from(format!("{STAGING}{}", random_hex()?));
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
