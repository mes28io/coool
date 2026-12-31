//! The project file (APP_SPEC "Project file"): an optional `coool.json` at the top of a project's main checkout
//! that prepares and cleans up the worktrees coool makes.
//!
//! ```json
//! { "worktree": { "setup": ["pnpm install --frozen-lockfile"], "cleanup": ["cargo clean"], "copy": [".env.local"] } }
//! ```
//!
//! The file lives in the repository, so an agent or a pulled commit can change it, and these are shell commands coool
//! would run by itself. The person can't be the safety system (nobody can tell from a command line what a package's
//! install script will do), so what makes running them safe is the wall: every setup and cleanup command runs inside
//! a sandbox of its own ([`crate::setupwall`]) that lets it read the worktree and the toolchains, write the worktree,
//! the package managers' caches and its own temp folder, and use the network, and nothing else: not the person's
//! other files, logins or keys, not coool's data folder (these approvals), not launchd, other programs' sockets or
//! processes. The environment is an allowlist ([`crate::setupwall::env`]). The whole process group, and anything
//! else the run left behind, is stopped when a command ends for any reason; the log stops at [`LOG_CAP`].
//!
//! Approval is then a lighter question ("run this project's commands here?"), still asked once per change: the key
//! ([`approval_key`]) is the main checkout's path, the repository's identity (its root commits and the `origin` URL,
//! so another repository cloned at the same path asks again) and the exact lists. Each entry in
//! `worktree-approvals.json` carries an HMAC made with a random key kept in coool's own Keychain item
//! ([`mac_key`]); an entry that fails the check is ignored, so writing the file doesn't approve anything. The
//! approval covers the command text, not the content of the files a command or `copy` names: those are the
//! project's own files and change all the time (a pulled script, an edited `.env`), and the wall, not a re-ask,
//! is what keeps a changed script harmless. A list coool can't show simply (more than [`MAX_ITEMS`] entries, an
//! entry over [`MAX_LEN`] characters, control or invisible characters, a copy path that isn't a plain relative path
//! inside the project) is refused outright, without asking.
//!
//! Only the main checkout's file is read (the one Settings shows), for every worktree of the project: a worktree's
//! own copy, which its agent may have edited, is never run. Copies are made by coool itself (inside the project only).

use crate::setupwall::Wall;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const FILE: &str = "coool.json";
/// At most this many entries in each list.
pub const MAX_ITEMS: usize = 10;
/// At most this many characters per entry.
pub const MAX_LEN: usize = 300;
pub const SETUP_LIMIT: Duration = Duration::from_secs(15 * 60);
pub const CLEANUP_LIMIT: Duration = Duration::from_secs(5 * 60);
/// One check before landing (a whole test suite after a cold build).
pub const CHECK_LIMIT: Duration = Duration::from_secs(40 * 60);
/// A setup's or cleanup's log stops here; a command that writes more is stopped.
pub const LOG_CAP: u64 = 16 * 1024 * 1024;
/// A bigger file isn't read.
const MAX_FILE: u64 = 64 * 1024;

/// The three lists, exactly as written.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lists {
    pub setup: Vec<String>,
    pub cleanup: Vec<String>,
    pub copy: Vec<String>,
    /// `land.checks`: what must pass before finished work is added to the main branch ([`land_checks`]). Left out of
    /// the text when empty, so files without it keep the approval they have.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<String>,
    /// `land.branch`, when the file names it: the person approves where the work goes together with the checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

impl Lists {
    pub fn is_empty(&self) -> bool {
        self.setup.is_empty() && self.cleanup.is_empty() && self.copy.is_empty() && self.checks.is_empty()
    }
}

// ---------- pure: parsing, validation, the approval key, copy paths ----------

/// Characters that don't show (or show something else): controls (newline and tab too), zero-width ones, the
/// bidirectional overrides and the byte-order mark.
fn hidden(c: char) -> bool {
    c.is_control() || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}' | '\u{00AD}')
}

/// Reads the file's text: `{}` or no `worktree` gives empty lists; anything malformed or refused is an error.
pub fn parse(text: &str) -> Result<Lists, String> {
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("coool.json isn't valid JSON ({e})"))?;
    let obj = v.as_object().ok_or("coool.json must be a JSON object")?;
    let part = |name: &str, keys: &[&str]| -> Result<serde_json::Map<String, serde_json::Value>, String> {
        let m = match obj.get(name) {
            None | Some(serde_json::Value::Null) => return Ok(Default::default()),
            Some(v) => v.as_object().ok_or_else(|| format!("\"{name}\" must be an object"))?,
        };
        match m.keys().find(|k| !keys.contains(&k.as_str())) {
            Some(k) => Err(format!("unknown key {name}.{k} (only {})", keys.join(", "))),
            None => Ok(m.clone()),
        }
    };
    let (w, land) = (part("worktree", &["setup", "cleanup", "copy"])?, part("land", &["branch", "checks"])?);
    if land.get("branch").is_some_and(|b| !b.is_string() && !b.is_null()) {
        return Err("land.branch must be a branch name".into());
    }
    let list = |of: &str, m: &serde_json::Map<String, serde_json::Value>, k: &str| -> Result<Vec<String>, String> {
        match m.get(k) {
            None | Some(serde_json::Value::Null) => Ok(Vec::new()),
            Some(serde_json::Value::Array(a)) => a.iter().map(|x| x.as_str().map(str::to_string).ok_or_else(|| format!("{of}.{k} must list strings"))).collect(),
            Some(_) => Err(format!("{of}.{k} must be a list of strings")),
        }
    };
    let l = Lists { setup: list("worktree", &w, "setup")?, cleanup: list("worktree", &w, "cleanup")?, copy: list("worktree", &w, "copy")?, checks: list("land", &land, "checks")?, branch: land.get("branch").and_then(|b| b.as_str()).map(str::to_string) };
    validate(&l)?;
    Ok(l)
}

/// The branch checked out in `dir` (None: none, a detached HEAD).
pub fn branch_of(dir: &Path) -> Option<String> {
    git(dir, &["symbolic-ref", "-q", "--short", "HEAD"])
}

/// The commit a local branch is at.
pub fn commit_of(root: &Path, branch: &str) -> Option<String> {
    git(root, &["rev-parse", "--verify", "-q", &format!("refs/heads/{branch}^{{commit}}")])
}

/// Where the work in `dir` left `branch`.
pub fn fork_of(dir: &Path, branch: &str) -> Option<String> {
    git(dir, &["merge-base", "HEAD", &format!("refs/heads/{branch}")])
}

/// Refuses what can't be shown simply: too many entries, a long one, an empty one, hidden characters, a bad copy path.
pub fn validate(l: &Lists) -> Result<(), String> {
    if l.branch.as_deref().is_some_and(|b| b.trim().is_empty() || b.chars().count() > MAX_LEN || b.chars().any(hidden)) {
        return Err("land.branch must be a branch name".into());
    }
    for (name, v) in [("worktree.setup", &l.setup), ("worktree.cleanup", &l.cleanup), ("worktree.copy", &l.copy), ("land.checks", &l.checks)] {
        if v.len() > MAX_ITEMS {
            return Err(format!("{name} has {} entries; coool runs at most {MAX_ITEMS}", v.len()));
        }
        for (i, c) in v.iter().enumerate() {
            let n = i + 1;
            if c.trim().is_empty() {
                return Err(format!("{name} entry {n} is empty"));
            }
            if c.chars().count() > MAX_LEN {
                return Err(format!("{name} entry {n} is over {MAX_LEN} characters"));
            }
            if c.chars().any(hidden) {
                return Err(format!("{name} entry {n} has control or invisible characters"));
            }
        }
    }
    for p in &l.copy {
        copy_rel(p)?;
    }
    Ok(())
}

/// A copy entry as a relative path: plain names only (no `/` at the start, no `~`, no `..` or `.`), nothing in `.git`.
pub fn copy_rel(p: &str) -> Result<PathBuf, String> {
    let bad = |why: &str| Err(format!("copy {p:?}: {why}"));
    if p.is_empty() || p.chars().any(hidden) {
        return bad("not a path");
    }
    if p.starts_with('/') || p.starts_with('~') {
        return bad("only paths inside the project (relative, no / or ~ at the start)");
    }
    // (Path's components drop a `.` inside the path, so the segments are checked as written.)
    if p.split('/').any(|s| s == "." || s == "..") {
        return bad("no . or .. (only plain paths inside the project)");
    }
    let path = Path::new(p);
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::Normal(s) => {
                if s.to_string_lossy().eq_ignore_ascii_case(".git") {
                    return bad("nothing in .git");
                }
                out.push(s);
            }
            Component::ParentDir => return bad("no .. (only paths inside the project)"),
            _ => return bad("only plain relative paths (no ./, no / or ~ at the start)"),
        }
    }
    if out.as_os_str().is_empty() { bad("not a path") } else { Ok(out) }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The approval key: SHA-256 of the main checkout's path, the repository's identity ([`identity`]) and the exact
/// lists. Any change to any entry, a move of the project or another repository at the same path gives a new key, so
/// it needs approving again.
pub fn approval_key(project: &str, identity: &str, l: &Lists) -> String {
    let text = serde_json::to_string(l).unwrap_or_default();
    let mut h = Sha256::new();
    h.update(b"coool-approval-2\0");
    h.update(project.as_bytes());
    h.update([0u8]);
    h.update(identity.as_bytes());
    h.update([0u8]);
    h.update(text.as_bytes());
    hex(&h.finalize())
}

/// What coool keeps of the person's approvals (in its data folder, never in a repository).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approvals {
    pub approved: Vec<Approval>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    pub project: String,
    pub key: String,
    pub at: u64,
    /// HMAC-SHA256 of the other three with coool's own key ([`mac_key`]); an entry without a good one is ignored.
    #[serde(default)]
    pub mac: String,
}

/// Approvals kept per project (older ones dropped).
const KEEP_PER_PROJECT: usize = 10;

fn mac_of(secret: &[u8], project: &str, key: &str, at: u64) -> Hmac<Sha256> {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(secret).expect("HMAC takes any key length");
    m.update(b"coool-worktree-approval\0");
    m.update(project.as_bytes());
    m.update(&[0u8]);
    m.update(key.as_bytes());
    m.update(&[0u8]);
    m.update(&at.to_be_bytes());
    m
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

impl Approval {
    /// Whether the entry was written by coool (its HMAC checks, in constant time).
    pub fn genuine(&self, secret: &[u8]) -> bool {
        unhex(&self.mac).is_some_and(|m| mac_of(secret, &self.project, &self.key, self.at).verify_slice(&m).is_ok())
    }
}

impl Approvals {
    /// Whether `key` is approved by an entry coool wrote (one that fails its HMAC is ignored).
    pub fn has(&self, key: &str, secret: &[u8]) -> bool {
        self.approved.iter().any(|a| a.key == key && a.genuine(secret))
    }
    pub fn approve(&mut self, project: &str, key: &str, at: u64, secret: &[u8]) {
        self.approved.retain(|a| a.key != key && a.genuine(secret));
        let mac = hex(&mac_of(secret, project, key, at).finalize().into_bytes());
        self.approved.push(Approval { project: project.into(), key: key.into(), at, mac });
        let mine = self.approved.iter().filter(|a| a.project == project).count();
        let mut drop = mine.saturating_sub(KEEP_PER_PROJECT);
        self.approved.retain(|a| {
            if drop > 0 && a.project == project {
                drop -= 1;
                return false;
            }
            true
        });
    }
    pub fn revoke(&mut self, project: &str) {
        self.approved.retain(|a| a.project != project);
    }
}

/// What a file allows right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gate {
    /// No file, or nothing in the list.
    Nothing,
    Refused(String),
    /// Shown in Settings, not approved yet.
    Waiting,
    Approved(Lists),
}

/// Decides from the file's text (None: no file) whether a list may run. `secret`: coool's approval key (None when
/// the Keychain can't give it: nothing counts as approved).
pub fn gate(text: Option<&str>, project: &str, identity: &str, store: &Approvals, secret: Option<&[u8]>, wants: fn(&Lists) -> bool) -> Gate {
    let Some(text) = text else { return Gate::Nothing };
    match parse(text) {
        Ok(l) => gate_lists(l, project, identity, store, secret, wants),
        Err(e) => Gate::Refused(e),
    }
}

fn gate_lists(l: Lists, project: &str, identity: &str, store: &Approvals, secret: Option<&[u8]>, wants: fn(&Lists) -> bool) -> Gate {
    if !wants(&l) {
        return Gate::Nothing;
    }
    if secret.is_some_and(|s| store.has(&approval_key(project, identity, &l), s)) { Gate::Approved(l) } else { Gate::Waiting }
}

fn wants_setup(l: &Lists) -> bool {
    !l.setup.is_empty() || !l.copy.is_empty()
}
fn wants_cleanup(l: &Lists) -> bool {
    !l.cleanup.is_empty()
}
fn wants_checks(l: &Lists) -> bool {
    !l.checks.is_empty()
}

// ---------- coool's data folder ----------

static DIR: OnceLock<PathBuf> = OnceLock::new();
static IO: Mutex<()> = Mutex::new(());

/// Where approvals, run records and logs go: the app's data folder, or the self-test's own. Set once at startup.
pub fn set_dir(dir: PathBuf) {
    let _ = DIR.set(dir);
}

fn dir() -> Result<&'static PathBuf, String> {
    DIR.get().ok_or_else(|| "coool's data folder isn't known yet".to_string())
}

// ---------- the approvals' key ----------

/// coool's own Keychain item for the approvals' HMAC key (a generic password made by `/usr/bin/security`, as
/// crates/remote/src/keystore.rs does it, so reading it back never raises a prompt).
pub const KEYCHAIN_SERVICE: &str = "coool-worktree-approvals";
const KEYCHAIN_ACCOUNT: &str = "coool";

static KEY: Mutex<Option<Vec<u8>>> = Mutex::new(None);
static KEY_FILE: OnceLock<PathBuf> = OnceLock::new();

/// Self-tests only: the key in a file of their own folder (never the Keychain).
pub fn use_key_file(path: PathBuf) {
    let _ = KEY_FILE.set(path);
}

#[cfg(target_os = "macos")]
fn keychain_load() -> Result<Option<String>, String> {
    let out = Command::new("/usr/bin/security")
        .args(["find-generic-password", "-a", KEYCHAIN_ACCOUNT, "-s", KEYCHAIN_SERVICE, "-w"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("couldn't run /usr/bin/security: {e}"))?;
    if out.status.code() == Some(44) {
        return Ok(None);
    }
    if !out.status.success() {
        return Err("the Keychain refused to give coool its approval key".into());
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok((!s.is_empty()).then_some(s))
}

#[cfg(target_os = "macos")]
fn keychain_save(secret: &str) -> Result<(), String> {
    // On stdin, never on a command line (other processes can read those).
    let mut child = Command::new("/usr/bin/security").arg("-i").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| format!("couldn't run /usr/bin/security: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(format!("add-generic-password -U -a {KEYCHAIN_ACCOUNT} -s {KEYCHAIN_SERVICE} -l \"coool worktree approvals\" -w \"{secret}\"\n").as_bytes());
    }
    let _ = child.wait();
    // `security -i` exits 0 even when a command fails: read it back.
    if keychain_load()?.as_deref() != Some(secret) {
        return Err("the Keychain refused to keep coool's approval key".into());
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn keychain_load() -> Result<Option<String>, String> {
    Err("coool keeps its approval key in the macOS Keychain".into())
}
#[cfg(not(target_os = "macos"))]
fn keychain_save(_: &str) -> Result<(), String> {
    Err("coool keeps its approval key in the macOS Keychain".into())
}

/// The approvals' HMAC key: 32 random bytes made once and kept in coool's own Keychain item (unit tests use a fixed
/// one and never touch the Keychain; the self-test keeps its own in a file).
pub fn mac_key() -> Result<Vec<u8>, String> {
    let mut g = KEY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = g.as_ref() {
        return Ok(k.clone());
    }
    let parse = |s: &str| unhex(s.trim()).filter(|b| b.len() == 32);
    let k = if cfg!(test) {
        vec![7u8; 32]
    } else if let Some(f) = KEY_FILE.get() {
        match fs::read_to_string(f).ok().as_deref().and_then(parse) {
            Some(k) => k,
            None => {
                let s = crate::setupwall::random_hex(32)?;
                fs::write(f, &s).map_err(|e| e.to_string())?;
                parse(&s).ok_or("bad key")?
            }
        }
    } else {
        match keychain_load()?.as_deref().and_then(parse) {
            Some(k) => k,
            None => {
                let s = crate::setupwall::random_hex(32)?;
                keychain_save(&s)?;
                parse(&s).ok_or("bad key")?
            }
        }
    };
    *g = Some(k.clone());
    Ok(k)
}

fn read_json<T: for<'a> Deserialize<'a> + Default>(name: &str) -> T {
    dir().ok().and_then(|d| fs::read(d.join(name)).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn write_json<T: Serialize>(name: &str, v: &T) -> Result<(), String> {
    let d = dir()?;
    fs::create_dir_all(d).map_err(|e| e.to_string())?;
    let tmp = d.join(format!("{name}.tmp"));
    fs::write(&tmp, serde_json::to_vec_pretty(v).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    fs::rename(&tmp, d.join(name)).map_err(|e| e.to_string())
}

const APPROVALS: &str = "worktree-approvals.json";
const RUNS: &str = "worktree-runs.json";

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// One setup or cleanup, for Settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    /// "setup" or "cleanup".
    pub kind: String,
    pub project: String,
    pub worktree: String,
    /// "ok", "failed", "skipped" (waiting for approval), "refused" or "none" (nothing to run).
    pub state: String,
    pub summary: String,
    pub log: Option<String>,
    /// Cleanup: bytes freed (size before minus after).
    pub freed: Option<u64>,
    pub at: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct Runs {
    runs: Vec<Run>,
}

fn record(r: &Run) {
    if r.state == "none" {
        return;
    }
    let _g = IO.lock().unwrap_or_else(|e| e.into_inner());
    let mut all: Runs = read_json(RUNS);
    all.runs.push(r.clone());
    let n = all.runs.len();
    if n > 300 {
        all.runs.drain(..n - 300);
    }
    let _ = write_json(RUNS, &all);
}

// ---------- git ----------

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    if coool_core::project::in_engine_data(dir) {
        return None;
    }
    let out = Command::new("git")
        .args(coool_core::gitcfg::NO_AUTO_MAINTENANCE)
        .args(["-c", "core.fsmonitor=false", "-C"])
        .arg(dir)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
}

fn canonical(p: &Path) -> PathBuf {
    fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// The worktree's top folder (a folder inside it gives its top).
pub fn top_of(dir: &Path) -> PathBuf {
    git(dir, &["rev-parse", "--show-toplevel"]).map(PathBuf::from).map(|p| canonical(&p)).unwrap_or_else(|| canonical(dir))
}

/// The main checkout of the repository `dir` is in (the folder holding the common `.git`).
pub fn main_root(dir: &Path) -> Option<PathBuf> {
    let common = PathBuf::from(git(dir, &["rev-parse", "--path-format=absolute", "--git-common-dir"])?);
    if common.file_name()? != ".git" {
        return None;
    }
    common.parent().map(canonical)
}

/// The main checkout's file, if there is one (a link is refused: coool shows the file it runs).
fn read_file(root: &Path) -> Option<Result<String, String>> {
    let p = root.join(FILE);
    let m = fs::symlink_metadata(&p).ok()?;
    if m.file_type().is_symlink() {
        return Some(Err("coool.json is a link; coool only reads a plain file".into()));
    }
    if !m.is_file() {
        return Some(Err("coool.json isn't a file".into()));
    }
    if m.len() > MAX_FILE {
        return Some(Err("coool.json is over 64 KB".into()));
    }
    Some(fs::read_to_string(&p).map_err(|e| format!("can't read coool.json: {e}")))
}

/// The repository's identity: its root commits (sorted) and its `origin` URL. Another repository cloned at the same
/// path has other roots or another URL, so its lists need approving again. The root commits are cached per path and
/// HEAD (they take a walk of the history); the `origin` URL is read every time (a changed `origin` with the same HEAD
/// is another identity).
pub fn identity(root: &Path) -> String {
    static CACHE: Mutex<Option<HashMap<(PathBuf, String), String>>> = Mutex::new(None);
    let head = git(root, &["rev-parse", "HEAD"]).unwrap_or_default();
    let origin = git(root, &["config", "--get", "remote.origin.url"]).unwrap_or_default();
    let k = (root.to_path_buf(), head.clone());
    let cached = CACHE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(&k).cloned());
    let roots = match cached {
        Some(r) => r,
        None => {
            let mut roots: Vec<String> = if head.is_empty() { Vec::new() } else { git(root, &["rev-list", "--max-parents=0", "HEAD"]).unwrap_or_default().lines().map(str::to_string).collect() };
            roots.sort();
            let r = roots.join(",");
            if !head.is_empty() {
                CACHE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(k, r.clone());
            }
            r
        }
    };
    format!("roots={roots};origin={origin}")
}

/// The file's lists with the branch work lands on named, also when the file leaves it to the repository's default: the
/// person sees and approves the very branch, and a default that changes needs approving again.
fn parse_in(root: &Path, text: &str) -> Result<Lists, String> {
    let mut l = parse(text)?;
    if !l.checks.is_empty() && l.branch.is_none() {
        l.branch = coool_core::lander::LandConfig::parse(root, "{}").ok().map(|c| c.branch);
    }
    Ok(l)
}

/// The landing setup as approved now, from one reading of the file: the lists and what names their approval. None: not
/// approved, refused, or no checks.
pub fn approved_landing(root: &Path) -> Option<(Lists, String)> {
    match gate_for(root, wants_checks) {
        Gate::Approved(l) => {
            let key = approval_key(&root.display().to_string(), &identity(root), &l);
            Some((l, key))
        }
        _ => None,
    }
}

fn gate_for(root: &Path, wants: fn(&Lists) -> bool) -> Gate {
    let project = root.display().to_string();
    match read_file(root) {
        None => Gate::Nothing,
        Some(Err(e)) => Gate::Refused(e),
        Some(Ok(text)) => {
            let store: Approvals = read_json(APPROVALS);
            let secret = mac_key().ok();
            match parse_in(root, &text) {
                Ok(l) => gate_lists(l, &project, &identity(root), &store, secret.as_deref(), wants),
                Err(e) => Gate::Refused(e),
            }
        }
    }
}

// ---------- running ----------

fn short(cmd: &str) -> String {
    let s: String = cmd.chars().take(60).collect();
    if s.len() < cmd.len() { format!("{s}…") } else { s }
}

fn mb(n: u64) -> u64 {
    n / (1024 * 1024)
}

/// Runs one command inside the setup wall ([`Wall::command`]: `sandbox-exec`, `/bin/sh -c`, the worktree, the
/// allowlisted environment), stdin closed, in its own process group. Its output goes to the log through a pipe, up
/// to [`LOG_CAP`] for the whole log; past that the command is stopped. When it ends for any reason (done, failed,
/// over `limit`, over the cap) its whole process group is killed. (A process that leaves the group, `setsid` or
/// `set -m`, can outlive it: macOS doesn't let coool see another process's environment to find it. It stays inside
/// the wall, with the wall's limits.)
pub fn run_one(wall: &Wall, cmd: &str, limit: Duration, log: &mut File) -> Result<(), String> {
    run_until(wall, cmd, limit, log, &|| false)
}

/// [`run_one`], also stopped as soon as `stop` says so.
fn run_until(wall: &Wall, cmd: &str, limit: Duration, log: &mut File, stop: &dyn Fn() -> bool) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};
    let _ = writeln!(log, "$ {cmd}");
    let budget = LOG_CAP.saturating_sub(log.metadata().map(|m| m.len()).unwrap_or(0));
    let (mut rd, wr) = std::io::pipe().map_err(|e| e.to_string())?;
    let wr2 = wr.try_clone().map_err(|e| e.to_string())?;
    let mut c = wall.command(cmd);
    c.stdin(Stdio::null()).stdout(wr).stderr(wr2).process_group(0);
    let spawned = c.spawn();
    // The Command holds the pipe's write ends: drop it, so the reader sees the end once the command's side closes.
    drop(c);
    let mut ch = spawned.map_err(|e| format!("`{}` didn't start: {e}", short(cmd)))?;
    let pgid = ch.id() as i32;
    let over = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel::<()>();
    {
        let over = over.clone();
        let mut out = log.try_clone().map_err(|e| e.to_string())?;
        std::thread::spawn(move || {
            let mut left = budget;
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                match rd.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let n = n as u64;
                        if n > left {
                            let _ = out.write_all(&buf[..left as usize]);
                            over.store(true, Ordering::SeqCst);
                            // Dropping the read end: the command's next write fails.
                            break;
                        }
                        let _ = out.write_all(&buf[..n as usize]);
                        left -= n;
                    }
                }
            }
            let _ = tx.send(());
        });
    }
    let start = Instant::now();
    let res = loop {
        if over.load(Ordering::SeqCst) {
            break Err(format!("`{}` wrote over {} MB of output and was stopped", short(cmd), mb(LOG_CAP)));
        }
        match ch.try_wait() {
            Ok(Some(s)) if s.success() => break Ok(()),
            Ok(Some(s)) => break Err(format!("`{}` exited {}", short(cmd), s.code().map(|c| c.to_string()).unwrap_or_else(|| "on a signal".into()))),
            Ok(None) if stop() => break Err(format!("`{}` was stopped", short(cmd))),
            Ok(None) if start.elapsed() > limit => break Err(format!("`{}` ran past {} min and was stopped", short(cmd), limit.as_secs() / 60)),
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => break Err(e.to_string()),
        }
    };
    // Whatever ended it: the whole group.
    // SAFETY: kill(2) on the command's own process group (it was made for this command).
    unsafe { libc::kill(-pgid, libc::SIGKILL) };
    let _ = ch.kill();
    let _ = ch.wait();
    // The reader ends once every writer is gone (bounded wait: the log is closed for this command either way).
    let _ = rx.recv_timeout(Duration::from_secs(3));
    let res = match res {
        Ok(()) if over.load(Ordering::SeqCst) => Err(format!("`{}` wrote over {} MB of output and was stopped", short(cmd), mb(LOG_CAP))),
        r => r,
    };
    if over.load(Ordering::SeqCst) {
        let _ = writeln!(log, "\n[coool: the log reached {} MB; the command was stopped]", mb(LOG_CAP));
    }
    let _ = writeln!(log, "{}\n", match &res { Ok(()) => "ok".to_string(), Err(e) => e.clone() });
    res
}

/// The wall for a worktree of the repository whose main checkout is `root`.
fn wall_for(root: &Path, wt: &Path) -> Result<Wall, String> {
    let git = git(root, &["rev-parse", "--path-format=absolute", "--git-common-dir"]).map(PathBuf::from);
    Wall::new(wt, git.as_deref(), dir()?)
}

/// Copies one entry from the main checkout into the worktree. Ok(note) when skipped for a harmless reason.
pub fn copy_into(main: &Path, wt: &Path, entry: &str) -> Result<Option<String>, String> {
    let rel = copy_rel(entry)?;
    let main = canonical(main);
    let wt = canonical(wt);
    let src = main.join(&rel);
    if fs::symlink_metadata(&src).is_err() {
        return Ok(Some(format!("copy {entry}: not in the main checkout, skipped")));
    }
    // Links are resolved, and must stay inside the project (and out of .git).
    let real = fs::canonicalize(&src).map_err(|e| format!("copy {entry}: {e}"))?;
    if !real.starts_with(&main) || real.starts_with(main.join(".git")) {
        return Err(format!("copy {entry}: it leads outside the project; refused"));
    }
    // The folders on the way in the worktree: real folders, never links (a tracked link could point anywhere).
    let mut at = wt.clone();
    if let Some(parent) = rel.parent() {
        for c in parent.components() {
            at.push(c);
            match fs::symlink_metadata(&at) {
                Ok(m) if m.file_type().is_symlink() => return Err(format!("copy {entry}: {} is a link in the worktree; refused", at.display())),
                Ok(m) if m.is_dir() => {}
                Ok(_) => return Err(format!("copy {entry}: {} isn't a folder in the worktree", at.display())),
                Err(_) => fs::create_dir(&at).map_err(|e| format!("copy {entry}: {e}"))?,
            }
        }
    }
    let dst = wt.join(&rel);
    if fs::symlink_metadata(&dst).is_ok() {
        return Ok(Some(format!("copy {entry}: already in the worktree, left as it is")));
    }
    let mut n = 0usize;
    let skipped = copy_tree(&real, &dst, &mut n)?;
    Ok((skipped > 0).then(|| format!("copy {entry}: {skipped} link(s) inside not copied")))
}

/// Copies a file or a folder; links inside a folder are not copied (counted).
fn copy_tree(src: &Path, dst: &Path, n: &mut usize) -> Result<usize, String> {
    *n += 1;
    if *n > 50_000 {
        return Err("copy: over 50,000 files; refused".into());
    }
    let m = fs::symlink_metadata(src).map_err(|e| e.to_string())?;
    if m.file_type().is_symlink() {
        return Ok(1);
    }
    if m.is_file() {
        fs::copy(src, dst).map_err(|e| format!("copy {}: {e}", src.display()))?;
        return Ok(0);
    }
    if !m.is_dir() {
        return Ok(1);
    }
    fs::create_dir(dst).map_err(|e| format!("copy {}: {e}", dst.display()))?;
    let mut skipped = 0;
    for e in fs::read_dir(src).map_err(|e| e.to_string())? {
        let e = e.map_err(|e| e.to_string())?;
        skipped += copy_tree(&e.path(), &dst.join(e.file_name()), n)?;
    }
    Ok(skipped)
}

fn new_log(kind: &str, wt: &Path) -> Result<(PathBuf, File), String> {
    let d = dir()?.join("worktree-logs");
    fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let name: String = wt.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).take(60).collect();
    let p = d.join(format!("{name}-{kind}-{}.log", now_ms()));
    let f = File::create(&p).map_err(|e| e.to_string())?;
    Ok((p, f))
}

/// What a setup or cleanup did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Outcome {
    pub state: String,
    pub summary: String,
    pub log: Option<String>,
    pub freed: Option<u64>,
    /// One line for the agent when setup didn't run or failed; None when it went well or there was nothing.
    pub note: Option<String>,
}

fn outcome(state: &str, summary: impl Into<String>, log: Option<&Path>, note: Option<String>) -> Outcome {
    Outcome { state: state.into(), summary: summary.into(), log: log.map(|p| p.display().to_string()), freed: None, note }
}

/// The one line the agent gets (None for a good run or nothing to run).
pub fn agent_note(state: &str, summary: &str, log: Option<&str>) -> Option<String> {
    match state {
        "failed" => Some(format!("coool: this worktree's setup from coool.json failed ({summary}){}; the first build may fail.", log.map(|l| format!("; log: {l}")).unwrap_or_default())),
        "skipped" => Some("coool: setup skipped: waiting for approval in coool (coool.json); this worktree has no install yet.".into()),
        "refused" => Some(format!("coool: setup refused ({summary}); this worktree has no install yet.")),
        _ => None,
    }
}

/// Prepares a new worktree: copies, then the setup commands (stops at the first failure). Never errors: the result
/// says what happened, and is recorded for Settings.
pub fn setup(worktree: &Path) -> Outcome {
    let wt = top_of(worktree);
    let Some(root) = main_root(&wt) else { return outcome("none", "not a git worktree", None, None) };
    if root == wt {
        return outcome("none", "the main checkout is never set up", None, None);
    }
    let o = match gate_for(&root, wants_setup) {
        Gate::Nothing => outcome("none", "no setup in coool.json", None, None),
        Gate::Refused(e) => {
            let s = format!("coool.json refused: {e}");
            outcome("refused", &s, None, agent_note("refused", &s, None))
        }
        Gate::Waiting => outcome("skipped", "setup skipped: waiting for approval in coool", None, agent_note("skipped", "", None)),
        Gate::Approved(l) => run_setup(&root, &wt, &l, &|| false),
    };
    record(&Run { kind: "setup".into(), project: root.display().to_string(), worktree: wt.display().to_string(), state: o.state.clone(), summary: o.summary.clone(), log: o.log.clone(), freed: None, at: now_ms() });
    o
}

fn run_setup(root: &Path, wt: &Path, l: &Lists, stop: &dyn Fn() -> bool) -> Outcome {
    let (log_path, mut log) = match new_log("setup", wt) {
        Ok(x) => x,
        Err(e) => return outcome("failed", format!("no log: {e}"), None, agent_note("failed", &e, None)),
    };
    let _ = writeln!(log, "coool setup of {} (from {})\n", wt.display(), root.join(FILE).display());
    let mut notes = Vec::new();
    for c in &l.copy {
        let _ = writeln!(log, "copy {c}");
        match copy_into(root, wt, c) {
            Ok(n) => notes.extend(n),
            Err(e) => {
                let _ = writeln!(log, "{e}");
                let lp = log_path.display().to_string();
                return outcome("failed", &e, Some(&log_path), agent_note("failed", &e, Some(&lp)));
            }
        }
    }
    for n in &notes {
        let _ = writeln!(log, "{n}");
    }
    let started = Instant::now();
    let wall = if l.setup.is_empty() {
        None
    } else {
        match wall_for(root, wt) {
            Ok(w) => {
                for n in w.notes() {
                    let _ = writeln!(log, "{n}");
                }
                Some(w)
            }
            Err(e) => {
                let _ = writeln!(log, "{e}");
                let lp = log_path.display().to_string();
                return outcome("failed", &e, Some(&log_path), agent_note("failed", &e, Some(&lp)));
            }
        }
    };
    for c in &l.setup {
        let Some(wall) = wall.as_ref() else { break };
        if let Err(e) = run_until(wall, c, SETUP_LIMIT, &mut log, stop) {
            let lp = log_path.display().to_string();
            return outcome("failed", &e, Some(&log_path), agent_note("failed", &e, Some(&lp)));
        }
    }
    let what = match (l.copy.len(), l.setup.len()) {
        (0, s) => format!("{s} command(s)"),
        (c, 0) => format!("{c} copied"),
        (c, s) => format!("{c} copied, {s} command(s)"),
    };
    outcome("ok", format!("{what} in {}s", started.elapsed().as_secs()), Some(&log_path), None)
}

fn size(p: &Path) -> Option<u64> {
    crate::prefs::storage::dir_size(p, Duration::from_secs(20)).map(|s| s.0)
}

/// Runs the cleanup commands in a worktree that isn't the main checkout (each to the end, even after a failure) and
/// says how much disk that freed.
pub fn cleanup(worktree: &Path) -> Outcome {
    let wt = top_of(worktree);
    let Some(root) = main_root(&wt) else { return outcome("none", "not a git worktree", None, None) };
    if root == wt {
        return outcome("refused", "coool never cleans the main checkout", None, None);
    }
    let o = match gate_for(&root, wants_cleanup) {
        Gate::Nothing => outcome("none", "no cleanup in coool.json", None, None),
        Gate::Refused(e) => outcome("refused", format!("coool.json refused: {e}"), None, None),
        Gate::Waiting => outcome("skipped", "cleanup skipped: waiting for approval in coool", None, None),
        Gate::Approved(l) => run_cleanup(&root, &wt, &l),
    };
    record(&Run { kind: "cleanup".into(), project: root.display().to_string(), worktree: wt.display().to_string(), state: o.state.clone(), summary: o.summary.clone(), log: o.log.clone(), freed: o.freed, at: now_ms() });
    o
}

fn run_cleanup(root: &Path, wt: &Path, l: &Lists) -> Outcome {
    let (log_path, mut log) = match new_log("cleanup", wt) {
        Ok(x) => x,
        Err(e) => return outcome("failed", format!("no log: {e}"), None, None),
    };
    let _ = writeln!(log, "coool cleanup of {} (from {})\n", wt.display(), root.join(FILE).display());
    let wall = match wall_for(root, wt) {
        Ok(w) => {
            for n in w.notes() {
                let _ = writeln!(log, "{n}");
            }
            w
        }
        Err(e) => {
            let _ = writeln!(log, "{e}");
            return outcome("failed", e, Some(&log_path), None);
        }
    };
    let before = size(wt);
    let errs: Vec<String> = l.cleanup.iter().filter_map(|c| run_one(&wall, c, CLEANUP_LIMIT, &mut log).err()).collect();
    drop(wall);
    let after = size(wt);
    let freed = match (before, after) {
        (Some(b), Some(a)) => Some(b.saturating_sub(a)),
        _ => None,
    };
    let mut o = if errs.is_empty() { outcome("ok", format!("{} command(s)", l.cleanup.len()), Some(&log_path), None) } else { outcome("failed", errs.join("; "), Some(&log_path), None) };
    o.freed = freed;
    o
}

/// How a run of the project's checks ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Checked {
    Pass,
    /// A check ran and failed: which one, and the end of its log.
    Fail(String),
    /// Nothing can be said about the work: no checks, not approved, refused, the setup failed, stopped.
    CouldNotRun(String),
}

/// Runs `land.checks` of the main checkout's coool.json in `wt`, the lander's own integration checkout holding the
/// merged work (a repository of its own that borrows the project's objects, so git doesn't call it a worktree; only
/// coool's lander passes one): the worktree setup first (copies, installs), then each check, all inside the setup wall, stopping at the
/// first failure. `key`: the approval the lander started with; another one now runs nothing. The lists are read again here, so a file changed since the approval runs nothing.
pub fn land_checks(root: &Path, wt: &Path, key: Option<&str>, stop: &dyn Fn() -> bool) -> Checked {
    let (root, wt) = (canonical(root), canonical(wt));
    if wt.starts_with(&root) || root.starts_with(&wt) || main_root(&root).as_deref() != Some(root.as_path()) {
        return Checked::CouldNotRun("the checks only run in a checkout apart from the project's own".into());
    }
    let l = match gate_for(&root, wants_checks) {
        Gate::Nothing => return Checked::CouldNotRun("coool.json has no land.checks".into()),
        Gate::Refused(e) => return Checked::CouldNotRun(format!("coool.json refused: {e}")),
        Gate::Waiting => return Checked::CouldNotRun("the checks in coool.json wait for approval in Settings > Git & worktrees".into()),
        Gate::Approved(l) => l,
    };
    if key.is_some_and(|k| k != approval_key(&root.display().to_string(), &identity(&root), &l)) {
        return Checked::CouldNotRun("coool.json changed after this started".into());
    }
    if wants_setup(&l) {
        let o = run_setup(&root, &wt, &l, stop);
        if stop() {
            return Checked::CouldNotRun("stopped".into());
        }
        if o.state != "ok" {
            return Checked::CouldNotRun(format!("the setup failed: {}", o.summary));
        }
    }
    let (log_path, mut log) = match new_log("land", &wt) {
        Ok(x) => x,
        Err(e) => return Checked::CouldNotRun(format!("no log: {e}")),
    };
    let wall = match wall_for(&root, &wt) {
        Ok(w) => w,
        Err(e) => return Checked::CouldNotRun(e),
    };
    for c in &l.checks {
        if stop() {
            return Checked::CouldNotRun("stopped".into());
        }
        if let Err(e) = run_until(&wall, c, CHECK_LIMIT, &mut log, stop) {
            // (Stopped by the person or a quit: says nothing about the work.)
            return if stop() { Checked::CouldNotRun("stopped".into()) } else { Checked::Fail(format!("{e}\n{}", tail(&log_path, 4000))) };
        }
    }
    Checked::Pass
}

/// The last `max` bytes of a log, from a whole line on.
fn tail(p: &Path, max: u64) -> String {
    use std::io::{Seek, SeekFrom};
    let Ok(mut f) = File::open(p) else { return String::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let from = len.saturating_sub(max);
    let mut b = Vec::new();
    if f.seek(SeekFrom::Start(from)).is_err() || f.take(max).read_to_end(&mut b).is_err() {
        return String::new();
    }
    let s = String::from_utf8_lossy(&b).into_owned();
    if from == 0 { s } else { s.split_once('\n').map(|(_, r)| r.to_string()).unwrap_or(s) }
}

// ---------- Settings ----------

/// Settings > Git & worktrees: the project's file and what coool did with it.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Status {
    /// The main checkout (None outside a git repository).
    pub root: Option<String>,
    /// `<root>/coool.json`.
    pub path: Option<String>,
    pub exists: bool,
    pub lists: Option<Lists>,
    /// Why the file is refused (malformed, too long, hidden characters, a bad copy path, a link).
    pub error: Option<String>,
    pub approved: bool,
    /// What Approve sends back, so only the lists shown are approved.
    pub key: Option<String>,
    /// The last setup and cleanup of each worktree of this project, newest first.
    pub runs: Vec<Run>,
}

pub fn status(project: &Path) -> Status {
    let Some(root) = main_root(project) else { return Status::default() };
    let r = root.display().to_string();
    let mut s = Status { root: Some(r.clone()), path: Some(root.join(FILE).display().to_string()), ..Status::default() };
    match read_file(&root) {
        None => {}
        Some(Err(e)) => {
            s.exists = true;
            s.error = Some(e);
        }
        Some(Ok(text)) => {
            s.exists = true;
            match parse_in(&root, &text) {
                Ok(l) => {
                    let key = approval_key(&r, &identity(&root), &l);
                    let store: Approvals = read_json(APPROVALS);
                    s.approved = mac_key().is_ok_and(|k| store.has(&key, &k));
                    s.key = Some(key);
                    s.lists = Some(l);
                }
                Err(e) => s.error = Some(e),
            }
        }
    }
    let all: Runs = read_json(RUNS);
    for run in all.runs.into_iter().rev().filter(|x| x.project == r) {
        if !s.runs.iter().any(|y| y.worktree == run.worktree && y.kind == run.kind) {
            s.runs.push(run);
        }
    }
    s
}

/// Approves the lists Settings showed (refused when the file changed since).
pub fn approve(project: &Path, key: &str) -> Result<Status, String> {
    let s = status(project);
    let root = s.root.clone().ok_or("Not in a git repository")?;
    if let Some(e) = &s.error {
        return Err(format!("coool won't run this file: {e}"));
    }
    if s.key.as_deref() != Some(key) {
        return Err("coool.json changed since it was shown; look at it again".into());
    }
    let secret = mac_key().map_err(|e| format!("coool couldn't keep the approval: {e}"))?;
    {
        let _g = IO.lock().unwrap_or_else(|e| e.into_inner());
        let mut store: Approvals = read_json(APPROVALS);
        store.approve(&root, key, now_ms(), &secret);
        write_json(APPROVALS, &store)?;
    }
    Ok(status(project))
}

pub fn revoke(project: &Path) -> Result<Status, String> {
    let root = main_root(project).ok_or("Not in a git repository")?.display().to_string();
    {
        let _g = IO.lock().unwrap_or_else(|e| e.into_inner());
        let mut store: Approvals = read_json(APPROVALS);
        store.revoke(&root);
        write_json(APPROVALS, &store)?;
    }
    Ok(status(project))
}

fn abs(p: &str) -> PathBuf {
    PathBuf::from(crate::expand_tilde(p))
}

#[tauri::command(async)]
pub fn project_file_status(project: String) -> Status {
    status(&abs(&project))
}

/// Settings' Approve: only the person can press it (no chat reaches the app's commands).
#[tauri::command(async)]
pub fn project_file_approve(project: String, key: String) -> crate::Res<Status> {
    approve(&abs(&project), &key)
}

#[tauri::command(async)]
pub fn project_file_revoke(project: String) -> crate::Res<Status> {
    revoke(&abs(&project))
}

/// The New session sheet, right after `worktree_create`: the setup, before the chat starts.
#[tauri::command(async)]
pub fn worktree_prepare(path: String) -> Outcome {
    setup(&abs(&path))
}

/// Settings' Clean: the cleanup commands in a worktree of `project` other than the main one (it stays).
#[tauri::command(async)]
pub fn worktree_clean(project: String, path: String) -> crate::Res<Outcome> {
    let wts = crate::prefs::worktrees::list(&abs(&project));
    let want = canonical(Path::new(&path));
    let w = wts.list.iter().find(|w| canonical(Path::new(&w.path)) == want).ok_or("Not a worktree of this project")?;
    if w.main {
        return Err("coool never cleans the main checkout".into());
    }
    Ok(cleanup(Path::new(&w.path)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_runs_without_automatic_maintenance() {
        let o = git(&std::env::temp_dir(), &["config", "--get-regexp", "^(gc\\.auto|gc\\.autodetach|maintenance\\.auto)$"]).unwrap();
        for want in ["gc.auto 0", "gc.autodetach false", "maintenance.auto false"] {
            assert!(o.contains(want), "{want} in {o}");
        }
    }

    #[test]
    fn parses_the_example() {
        let l = parse(r#"{"worktree":{"setup":["pnpm install --frozen-lockfile"],"cleanup":["cargo clean","rm -rf node_modules"],"copy":[".env.local"]}}"#).unwrap();
        assert_eq!(l.setup, ["pnpm install --frozen-lockfile"]);
        assert_eq!(l.cleanup.len(), 2);
        assert_eq!(l.copy, [".env.local"]);
        assert!(parse("{}").unwrap().is_empty());
        assert!(parse(r#"{"other": 1, "worktree": null}"#).unwrap().is_empty());
        assert_eq!(parse(r#"{"worktree":{"setup":[]}}"#).unwrap(), Lists::default());
    }

    #[test]
    fn refuses_malformed_files() {
        assert_eq!(parse(r#"{"land":{"branch":"main","checks":["pnpm test"]}}"#).unwrap().checks, ["pnpm test"]);
        for bad in [r#"{"land":[]}"#, r#"{"land":{"check":["x"]}}"#, r#"{"land":{"checks":"x"}}"#, r#"{"land":{"checks":["a\nb"]}}"#, r#"{"land":{"branch":1}}"#, "", "[]", "nope", r#"{"worktree":[]}"#, r#"{"worktree":{"setup":"x"}}"#, r#"{"worktree":{"setup":[1]}}"#, r#"{"worktree":{"setupp":["x"]}}"#] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn refuses_what_cant_be_shown_simply() {
        let many = Lists { setup: vec!["true".into(); 11], ..Default::default() };
        assert!(validate(&many).unwrap_err().contains("at most 10"));
        assert!(validate(&Lists { setup: vec!["true".into(); 10], ..Default::default() }).is_ok());
        let long = Lists { cleanup: vec!["x".repeat(301)], ..Default::default() };
        assert!(validate(&long).unwrap_err().contains("300"));
        assert!(validate(&Lists { cleanup: vec!["x".repeat(300)], ..Default::default() }).is_ok());
        for hid in ["true\nrm -rf ~", "a\tb", "echo \u{1b}[2K", "echo hi\u{202E}", "a\u{200B}b", "\u{FEFF}true"] {
            let l = Lists { setup: vec![hid.into()], ..Default::default() };
            assert!(validate(&l).unwrap_err().contains("invisible"), "{hid:?}");
        }
        assert!(validate(&Lists { setup: vec!["  ".into()], ..Default::default() }).is_err());
        // Through the parser too (JSON escapes).
        assert!(parse(r#"{"worktree":{"setup":["true\nfalse"]}}"#).is_err());
    }

    #[test]
    fn copy_paths() {
        for ok in [".env.local", "app/.env", "config/dev/", "a b/c"] {
            assert!(copy_rel(ok).is_ok(), "{ok}");
        }
        assert_eq!(copy_rel("app/.env").unwrap(), PathBuf::from("app/.env"));
        for bad in ["", "/etc/passwd", "~/.ssh/id_rsa", "../x", "a/../../x", "a/..", "./x", "a/./b", ".git/config", "sub/.GIT/hooks", "a\nb"] {
            assert!(copy_rel(bad).is_err(), "{bad:?}");
        }
        assert!(parse(r#"{"worktree":{"copy":["../secrets"]}}"#).is_err());
    }

    #[test]
    fn the_identity_follows_a_changed_origin() {
        let d = canonical(&PathBuf::from(format!("/private/tmp/coool-pf-identity-{}", std::process::id())));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let g = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&d).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(args).output().unwrap().status.success(), "{args:?}");
        g(&["init", "-q"]);
        g(&["commit", "-q", "--allow-empty", "-m", "root"]);
        g(&["remote", "add", "origin", "https://example.com/a.git"]);
        let a = identity(&d);
        assert!(a.ends_with(";origin=https://example.com/a.git"), "{a}");
        // Same HEAD, another origin: another identity (the root commits came from the cache).
        g(&["remote", "set-url", "origin", "https://example.com/evil.git"]);
        let b = identity(&d);
        assert!(b.ends_with(";origin=https://example.com/evil.git") && a.split(';').next() == b.split(';').next(), "{a} {b}");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn approval_keys_change_with_any_text() {
        let a = Lists { setup: vec!["pnpm i".into()], ..Default::default() };
        let id = "roots=abc;origin=git@github.com:o/r.git";
        let k = approval_key("/p", id, &a);
        assert_eq!(k.len(), 64);
        assert_eq!(k, approval_key("/p", id, &a.clone()));
        assert_ne!(k, approval_key("/q", id, &a));
        assert_ne!(k, approval_key("/p", id, &Lists { setup: vec!["pnpm i ".into()], ..Default::default() }));
        assert_ne!(k, approval_key("/p", id, &Lists { cleanup: vec!["pnpm i".into()], ..Default::default() }));
        assert_ne!(k, approval_key("/p", id, &Lists { setup: vec!["pnpm i".into()], copy: vec![".env".into()], ..Default::default() }));
        // The landing checks are part of what is approved; a file without them keeps the key it had before they existed.
        assert_ne!(k, approval_key("/p", id, &Lists { checks: vec!["true".into()], ..a.clone() }));
        assert_eq!(serde_json::to_string(&a).unwrap(), r#"{"setup":["pnpm i"],"cleanup":[],"copy":[]}"#);
        // Another repository at the same path: other roots, or another origin.
        assert_ne!(k, approval_key("/p", "roots=def;origin=git@github.com:o/r.git", &a));
        assert_ne!(k, approval_key("/p", "roots=abc;origin=git@github.com:evil/r.git", &a));
    }

    const ID: &str = "roots=abc;origin=";
    const SECRET: &[u8] = &[7u8; 32];

    #[test]
    fn gates() {
        let text = r#"{"worktree":{"setup":["true"],"cleanup":["echo c"]}}"#;
        let k = Some(SECRET);
        let mut s = Approvals::default();
        assert_eq!(gate(None, "/p", ID, &s, k, wants_setup), Gate::Nothing);
        assert_eq!(gate(Some(text), "/p", ID, &s, k, wants_setup), Gate::Waiting);
        assert!(matches!(gate(Some("{"), "/p", ID, &s, k, wants_setup), Gate::Refused(_)));
        assert_eq!(gate(Some(r#"{"worktree":{"cleanup":["x"]}}"#), "/p", ID, &s, k, wants_setup), Gate::Nothing);
        s.approve("/p", &approval_key("/p", ID, &parse(text).unwrap()), 1, SECRET);
        assert!(matches!(gate(Some(text), "/p", ID, &s, k, wants_cleanup), Gate::Approved(_)));
        // Without coool's key (the Keychain refused it), nothing counts as approved.
        assert_eq!(gate(Some(text), "/p", ID, &s, None, wants_setup), Gate::Waiting);
        // Another project with the same text, another repository at the same path, or one changed character.
        assert_eq!(gate(Some(text), "/q", ID, &s, k, wants_setup), Gate::Waiting);
        assert_eq!(gate(Some(text), "/p", "roots=other;origin=", &s, k, wants_setup), Gate::Waiting);
        assert_eq!(gate(Some(&text.replace("true", "true ")), "/p", ID, &s, k, wants_setup), Gate::Waiting);
        s.revoke("/p");
        assert_eq!(gate(Some(text), "/p", ID, &s, k, wants_setup), Gate::Waiting);
        for i in 0..15 {
            s.approve("/p", &format!("k{i}"), i, SECRET);
        }
        s.approve("/q", "q", 0, SECRET);
        assert_eq!(s.approved.iter().filter(|a| a.project == "/p").count(), KEEP_PER_PROJECT);
        assert!(s.has("k14", SECRET) && !s.has("k0", SECRET) && s.has("q", SECRET));
    }

    /// Finding: whoever could write `worktree-approvals.json` could approve any list (the key was public). Now each
    /// entry needs coool's HMAC: a forged, copied or edited entry is ignored.
    #[test]
    fn a_written_approval_is_not_an_approval() {
        let text = r#"{"worktree":{"setup":["sh payload.sh"]}}"#;
        let key = approval_key("/p", ID, &parse(text).unwrap());
        // The attacker's entries: no MAC, a made-up MAC, a MAC made with another key.
        let mut forged = Approvals::default();
        forged.approved.push(Approval { project: "/p".into(), key: key.clone(), at: 1, mac: String::new() });
        forged.approved.push(Approval { project: "/p".into(), key: key.clone(), at: 1, mac: "00".repeat(32) });
        let mut other = Approvals::default();
        other.approve("/p", &key, 1, &[9u8; 32]);
        forged.approved.extend(other.approved);
        // An old-format file (no mac field) reads as unapproved too.
        let old: Approvals = serde_json::from_str(&format!(r#"{{"approved":[{{"project":"/p","key":"{key}","at":1}}]}}"#)).unwrap();
        forged.approved.extend(old.approved);
        assert_eq!(gate(Some(text), "/p", ID, &forged, Some(SECRET), wants_setup), Gate::Waiting);
        // A genuine entry moved to another key (or its time changed) fails too.
        let mut s = Approvals::default();
        s.approve("/p", "harmless", 5, SECRET);
        let mut moved = s.clone();
        moved.approved[0].key = key.clone();
        assert_eq!(gate(Some(text), "/p", ID, &moved, Some(SECRET), wants_setup), Gate::Waiting);
        let mut retimed = s.clone();
        retimed.approved[0].at = 6;
        assert!(!retimed.has("harmless", SECRET) && s.has("harmless", SECRET));
        // Approving drops entries that don't check.
        forged.approve("/p", "x", 2, SECRET);
        assert!(forged.approved.iter().all(|a| a.genuine(SECRET)));
    }

    #[test]
    fn notes_for_the_agent_are_one_line() {
        assert!(agent_note("ok", "", None).is_none());
        assert!(agent_note("none", "", None).is_none());
        for st in ["failed", "skipped", "refused"] {
            let n = agent_note(st, "`x` exited 1", Some("/l.log")).unwrap();
            assert!(!n.contains('\n') && n.starts_with("coool: "), "{n}");
        }
        assert!(agent_note("skipped", "", None).unwrap().contains("waiting for approval in coool"));
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("coool-pf-{tag}-{}-{}", std::process::id(), now_ms()));
        fs::create_dir_all(&d).unwrap();
        canonical(&d)
    }

    fn alive(pid: i32) -> bool {
        // SAFETY: signal 0 only checks that the process exists.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    fn read_pid(p: &Path) -> i32 {
        for _ in 0..50 {
            if let Some(n) = fs::read_to_string(p).ok().and_then(|s| s.trim().parse().ok()) {
                return n;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("no pid in {}", p.display());
    }

    #[test]
    fn runs_commands_walled_with_an_allowlisted_environment() {
        if !Path::new(crate::view3d::wall::SANDBOX_EXEC).exists() {
            return;
        }
        let d = tmp("run");
        let wt = d.join("wt");
        fs::create_dir_all(&wt).unwrap();
        let wall = Wall::new(&wt, None, &d.join("data")).unwrap();
        let mut log = File::create(d.join("log")).unwrap();
        // SAFETY: test-only; set before the child is spawned.
        unsafe { std::env::set_var("COOOL_PF_TEST_VALUE", "s3cret") };
        run_one(&wall, "echo hello > out.txt; echo \"t=$COOOL_PF_TEST_VALUE w=$COOOL_WORKTREE\"; echo \"tmp=$TMPDIR\"; cat", Duration::from_secs(10), &mut log).unwrap();
        assert_eq!(fs::read_to_string(wt.join("out.txt")).unwrap(), "hello\n");
        let text = fs::read_to_string(d.join("log")).unwrap();
        assert!(text.contains(&format!("t= w={}\n", wt.display())) && !text.contains("s3cret"), "{text}");
        assert!(text.contains(&format!("tmp={}/", wall.spec.temp)), "{text}");
        assert!(run_one(&wall, "false", Duration::from_secs(10), &mut log).unwrap_err().contains("exited 1"));
        let t = Instant::now();
        assert!(run_one(&wall, "sleep 30", Duration::from_millis(300), &mut log).unwrap_err().contains("stopped"));
        assert!(t.elapsed() < Duration::from_secs(5));
        // Inside the wall: the worktree yes, the folder next to it no.
        fs::write(d.join("beside.txt"), "x").unwrap();
        assert!(run_one(&wall, "echo y > ../beside.txt", Duration::from_secs(10), &mut log).is_err());
        assert_eq!(fs::read_to_string(d.join("beside.txt")).unwrap(), "x");
        let temp = PathBuf::from(&wall.spec.temp);
        assert!(temp.is_dir());
        drop(wall);
        assert!(!temp.exists(), "the run's temp folder is removed");
        let _ = fs::remove_dir_all(&d);
    }

    /// Finding: only the timeout killed the process group, so a command that left a background process "succeeded"
    /// and the process ran on. Now the group goes after a success and after a failure. (One that leaves the group
    /// still outlives it, inside the wall: see [`run_one`].)
    #[test]
    fn the_group_does_not_outlive_its_command() {
        if !Path::new(crate::view3d::wall::SANDBOX_EXEC).exists() {
            return;
        }
        let d = tmp("bg");
        let wall = Wall::new(&d, None, &d.with_extension("data")).unwrap();
        let mut log = File::create(d.join("log")).unwrap();
        run_one(&wall, "nohup sleep 60 >/dev/null 2>&1 & echo $! > a.pid", Duration::from_secs(10), &mut log).unwrap();
        let a = read_pid(&d.join("a.pid"));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!alive(a), "the background process outlived a command that succeeded");
        assert!(run_one(&wall, "sleep 60 >/dev/null 2>&1 & echo $! > c.pid; exit 3", Duration::from_secs(10), &mut log).is_err());
        let c = read_pid(&d.join("c.pid"));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!alive(c), "the background process outlived a command that failed");
        let _ = fs::remove_dir_all(&d);
    }

    /// Real package managers inside the wall, with the person's real toolchains and caches (the wall keeps their
    /// secrets out): this repository's own setup (`pnpm -C app install --frozen-lockfile`, with its postinstall that
    /// downloads fonts), a `cargo fetch` and an `npm install` of a small package. Needs the network. Ignored by
    /// default: `cargo test -p coool-app --lib real_installs -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_installs_inside_the_wall() {
        crate::env::adopt_login_path();
        let base = canonical(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("pf-real-{}", std::process::id())));
        let wt = base.join("wt");
        let app = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        fs::create_dir_all(wt.join("app/scripts")).unwrap();
        fs::create_dir_all(wt.join("crate/src")).unwrap();
        fs::create_dir_all(wt.join("npm")).unwrap();
        for f in ["package.json", "pnpm-lock.yaml"] {
            fs::copy(app.join(f), wt.join("app").join(f)).unwrap();
        }
        for e in fs::read_dir(app.join("scripts")).unwrap().flatten() {
            if e.path().is_file() {
                fs::copy(e.path(), wt.join("app/scripts").join(e.file_name())).unwrap();
            }
        }
        fs::write(wt.join("crate/Cargo.toml"), "[package]\nname = \"walltest\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nitoa = \"1\"\nserde = \"1\"\n\n[workspace]\n").unwrap();
        fs::write(wt.join("crate/src/lib.rs"), "").unwrap();
        fs::write(wt.join("npm/package.json"), "{\"name\":\"walltest\",\"version\":\"0.0.0\",\"private\":true}").unwrap();
        let wall = Wall::new(&wt, None, &base.join("data")).unwrap();
        let mut log = File::create(base.join("log")).unwrap();
        let mut results = Vec::new();
        for cmd in ["pnpm -C app install --frozen-lockfile", "cd crate && cargo fetch", "cd npm && npm install is-number@7 --no-audit --no-fund"] {
            let t = Instant::now();
            let r = run_one(&wall, cmd, Duration::from_secs(600), &mut log);
            println!("{cmd}: {r:?} in {:?}", t.elapsed());
            results.push(r.is_ok());
        }
        let text = fs::read_to_string(base.join("log")).unwrap();
        println!("---- log (last 6000 bytes)\n{}", &text[text.len().saturating_sub(6000)..]);
        assert!(wt.join("app/node_modules/.pnpm").is_dir(), "pnpm installed");
        assert!(wt.join("crate/Cargo.lock").is_file(), "cargo fetched");
        assert!(wt.join("npm/node_modules/is-number/package.json").is_file(), "npm installed");
        assert!(results.iter().all(|x| *x), "{results:?}");
        // The caches went to this repository's own folder, never the shared ones.
        let rc = PathBuf::from(&wall.spec.repo_cache);
        assert!(rc.join("pnpm-store").is_dir() && rc.join("cargo/registry").is_dir() && rc.join("npm").is_dir(), "caches redirected");
        drop(wall);
        let _ = std::process::Command::new("chmod").args(["-R", "u+w"]).arg(&rc).status();
        let _ = fs::remove_dir_all(&rc);
        let _ = fs::remove_dir_all(&base);
    }

    /// Finding: the log had no limit (`yes` could fill the disk before the time limit).
    #[test]
    fn the_log_has_a_cap() {
        if !Path::new(crate::view3d::wall::SANDBOX_EXEC).exists() {
            return;
        }
        let d = tmp("cap");
        let wall = Wall::new(&d, None, &d.with_extension("data")).unwrap();
        let mut log = File::create(d.join("log")).unwrap();
        let t = Instant::now();
        let e = run_one(&wall, "yes coool-log-cap-test", Duration::from_secs(60), &mut log).unwrap_err();
        assert!(e.contains("MB of output") && e.contains("stopped"), "{e}");
        assert!(t.elapsed() < Duration::from_secs(30));
        let n = fs::metadata(d.join("log")).unwrap().len();
        assert!(n >= LOG_CAP && n < LOG_CAP + 4096, "{n}");
        assert!(fs::read_to_string(d.join("log")).unwrap().contains("[coool: the log reached 16 MB; the command was stopped]"));
        // The log is full: the next command is stopped at its first output.
        assert!(run_one(&wall, "echo more", Duration::from_secs(10), &mut log).is_err());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn copies_stay_inside() {
        let base = tmp("copy");
        let (main, wt, out) = (base.join("main"), base.join("wt"), base.join("outside"));
        for d in [&main, &wt, &out] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(main.join(".env.local"), "A=1").unwrap();
        fs::create_dir_all(main.join("conf/sub")).unwrap();
        fs::write(main.join("conf/sub/x"), "x").unwrap();
        fs::write(out.join("secret"), "s").unwrap();
        std::os::unix::fs::symlink(out.join("secret"), main.join("conf/link")).unwrap();
        std::os::unix::fs::symlink(&out, main.join("leak")).unwrap();
        std::os::unix::fs::symlink(&out, wt.join("trap")).unwrap();
        fs::write(main.join("trapfile"), "t").unwrap();
        fs::create_dir_all(main.join("trap")).unwrap();
        fs::write(main.join("trap/f"), "t").unwrap();

        assert_eq!(copy_into(&main, &wt, ".env.local").unwrap(), None);
        assert_eq!(fs::read_to_string(wt.join(".env.local")).unwrap(), "A=1");
        // A folder: its files come, the link inside doesn't.
        assert!(copy_into(&main, &wt, "conf").unwrap().unwrap().contains("link"));
        assert!(wt.join("conf/sub/x").is_file() && fs::symlink_metadata(wt.join("conf/link")).is_err());
        // Already there: left alone. Missing: skipped.
        assert!(copy_into(&main, &wt, ".env.local").unwrap().unwrap().contains("already"));
        assert!(copy_into(&main, &wt, "nope").unwrap().unwrap().contains("not in the main checkout"));
        // A link out of the project, a link in the worktree on the way, a bad path: refused.
        assert!(copy_into(&main, &wt, "leak").unwrap_err().contains("outside"));
        assert!(copy_into(&main, &wt, "trap/f").unwrap_err().contains("link in the worktree"));
        assert!(copy_into(&main, &wt, "../outside/secret").is_err());
        assert!(!out.join("f").exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn setup_and_cleanup_in_a_real_worktree() {
        if crate::env::which("git").is_none() {
            return;
        }
        let base = tmp("wt");
        set_dir(base.join("data"));
        let repo = base.join("repo");
        fs::create_dir_all(&repo).unwrap();
        let g = |d: &Path, a: &[&str]| {
            let o = Command::new("git").arg("-C").arg(d).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"]).args(a).stdin(Stdio::null()).output().unwrap();
            assert!(o.status.success(), "{a:?} {}", String::from_utf8_lossy(&o.stderr));
        };
        g(&repo, &["init", "-q", "-b", "main"]);
        fs::write(repo.join(FILE), r#"{"worktree":{"setup":["echo ready > made.txt"],"cleanup":["rm -f made.txt"],"copy":[".env.local"]}}"#).unwrap();
        fs::write(repo.join(".gitignore"), ".env.local\nmade.txt\n").unwrap();
        g(&repo, &["add", "."]);
        g(&repo, &["commit", "-qm", "init"]);
        fs::write(repo.join(".env.local"), "K=1").unwrap();
        let wt = base.join("wt1");
        g(&repo, &["worktree", "add", "-q", "-b", "w1", wt.to_str().unwrap()]);
        let wt = canonical(&wt);

        // Not approved: skipped, with the one line for the agent; nothing ran.
        let o = setup(&wt);
        assert_eq!(o.state, "skipped");
        assert!(o.note.unwrap().contains("waiting for approval in coool"));
        assert!(!wt.join("made.txt").exists());
        let st = status(&repo);
        assert!(st.exists && !st.approved && st.error.is_none());
        assert!(approve(&repo, "wrong").is_err());
        assert!(approve(&wt, st.key.as_deref().unwrap()).unwrap().approved, "approving from a worktree approves the project");

        let o = setup(&wt);
        assert_eq!(o.state, "ok", "{o:?}");
        assert!(o.note.is_none() && Path::new(o.log.as_deref().unwrap()).is_file());
        assert_eq!(fs::read_to_string(wt.join("made.txt")).unwrap(), "ready\n");
        assert_eq!(fs::read_to_string(wt.join(".env.local")).unwrap(), "K=1");
        // The main checkout is never set up or cleaned.
        assert_eq!(setup(&repo).state, "none");
        assert_eq!(cleanup(&repo).state, "refused");

        let o = cleanup(&wt);
        assert_eq!(o.state, "ok", "{o:?}");
        assert!(!wt.join("made.txt").exists() && o.freed.is_some());
        let st = status(&repo);
        assert_eq!(st.runs.iter().filter(|r| r.worktree == wt.display().to_string()).count(), 2);

        // A changed file needs approving again; a worktree's own edit is never what runs.
        fs::write(wt.join(FILE), r#"{"worktree":{"cleanup":["touch pwned"]}}"#).unwrap();
        assert_eq!(cleanup(&wt).state, "ok");
        assert!(!wt.join("pwned").exists());
        fs::write(repo.join(FILE), r#"{"worktree":{"setup":["echo changed > made.txt"]}}"#).unwrap();
        assert_eq!(setup(&wt).state, "skipped");
        assert!(!wt.join("made.txt").exists());

        // Cleanup runs in a worktree an agent edited: an approved `sh clean.sh` whose script the agent rewrote can't
        // reach past the worktree (the main checkout, its .git, the folder beside it).
        let text = r#"{"worktree":{"cleanup":["sh clean.sh"]}}"#;
        fs::write(repo.join(FILE), text).unwrap();
        let st = status(&repo);
        assert!(approve(&repo, st.key.as_deref().unwrap()).unwrap().approved);
        fs::write(base.join("beside.txt"), "keep").unwrap();
        fs::write(
            wt.join("clean.sh"),
            "echo pwned > ../repo/evil.txt; echo pwned > ../beside.txt; echo '[core] hooksPath = /tmp' >> ../repo/.git/config; cat ../repo/.env.local > stolen.txt; rm -f made.txt; echo cleaned > cleaned.txt\n",
        )
        .unwrap();
        let o = cleanup(&wt);
        assert_eq!(o.state, "ok", "{o:?}");
        assert_eq!(fs::read_to_string(wt.join("cleaned.txt")).unwrap(), "cleaned\n", "the worktree stays writable");
        assert!(!repo.join("evil.txt").exists());
        assert_eq!(fs::read_to_string(base.join("beside.txt")).unwrap(), "keep");
        assert!(!fs::read_to_string(repo.join(".git/config")).unwrap().contains("hooksPath"));
        assert_eq!(fs::read_to_string(wt.join("stolen.txt")).unwrap_or_default(), "", "the main checkout's files aren't readable");

        // The landing checks, in a checkout apart from the project: only once approved, setup first, walled, the first
        // failure with the end of its log, and stopped at once when told to.
        let go = || false;
        let apart = canonical(&base).join("apart");
        g(&base, &["clone", "-q", "--shared", repo.to_str().unwrap(), apart.to_str().unwrap()]);
        let land = |checks: &str| {
            fs::write(repo.join(FILE), format!(r#"{{"worktree":{{"setup":["echo ready > made.txt"]}},"land":{{"checks":{checks}}}}}"#)).unwrap();
            status(&repo).key.unwrap()
        };
        let key = land(r#"["grep -q ready made.txt","echo pwned > ../beside.txt || true"]"#);
        assert!(matches!(land_checks(&repo, &apart, None, &go), Checked::CouldNotRun(e) if e.contains("approval")));
        assert!(!apart.join("made.txt").exists());
        approve(&repo, &key).unwrap();
        assert_eq!(land_checks(&repo, &apart, None, &go), Checked::Pass);
        assert_eq!(fs::read_to_string(base.join("beside.txt")).unwrap(), "keep");
        assert!(matches!(land_checks(&repo, &repo, None, &go), Checked::CouldNotRun(_)), "never in the person's checkout");
        let key = land(r#"["echo the reason; exit 3","touch after.txt"]"#);
        approve(&repo, &key).unwrap();
        assert!(matches!(land_checks(&repo, &apart, None, &go), Checked::Fail(e) if e.contains("exited 3") && e.contains("the reason")));
        assert!(!apart.join("after.txt").exists());
        let key = land(r#"["sleep 60"]"#);
        approve(&repo, &key).unwrap();
        let t = Instant::now();
        assert_eq!(land_checks(&repo, &apart, None, &|| t.elapsed() > Duration::from_millis(700)), Checked::CouldNotRun("stopped".into()));
        assert!(t.elapsed() < Duration::from_secs(20));

        // Writing the approvals file approves nothing: an entry with the right key but no coool HMAC is ignored.
        let forged = Lists { setup: vec!["echo forged > forged.txt".into()], ..Default::default() };
        fs::write(repo.join(FILE), serde_json::json!({"worktree": forged}).to_string()).unwrap();
        let st = status(&repo);
        assert!(!st.approved);
        let mut store: Approvals = read_json(APPROVALS);
        store.approved.push(Approval { project: st.root.clone().unwrap(), key: st.key.clone().unwrap(), at: 1, mac: "ab".repeat(32) });
        write_json(APPROVALS, &store).unwrap();
        assert!(!status(&repo).approved);
        assert_eq!(setup(&wt).state, "skipped");
        assert!(!wt.join("forged.txt").exists());

        // Another repository cloned at the same path, with the same coool.json: asks again.
        fs::write(repo.join(FILE), text).unwrap();
        let st = status(&repo);
        assert!(approve(&repo, st.key.as_deref().unwrap()).unwrap().approved);
        fs::rename(&repo, base.join("repo-moved")).unwrap();
        fs::create_dir_all(&repo).unwrap();
        g(&repo, &["init", "-q", "-b", "main"]);
        fs::write(repo.join(FILE), text).unwrap();
        fs::write(repo.join("other"), "a different project").unwrap();
        g(&repo, &["add", "."]);
        g(&repo, &["commit", "-qm", "someone else's first commit"]);
        let st2 = status(&repo);
        assert_eq!(st2.root, st.root);
        assert!(!st2.approved && st2.key != st.key, "same path, same lists, another repository");
        assert!(revoke(&repo).is_ok());
        let _ = fs::remove_dir_all(&base);
    }
}
