//! The project file (APP_SPEC "Project file"): an optional `coool.json` at the top of a project's main checkout
//! that prepares and cleans up the worktrees coool makes.
//!
//! ```json
//! { "worktree": { "setup": ["pnpm install --frozen-lockfile"], "cleanup": ["cargo clean"], "copy": [".env.local"] } }
//! ```
//!
//! The file lives in the repository, so an agent or a pulled commit can change it, and these are shell commands coool
//! would run by itself. So coool never runs a list the person hasn't been shown: the exact lists are hashed with the
//! main checkout's path ([`approval_key`]) and run only when that key is in coool's own data folder
//! (`worktree-approvals.json`), which only the Settings page's Approve writes. A list coool can't show simply
//! (more than [`MAX_ITEMS`] entries, an entry over [`MAX_LEN`] characters, control or invisible characters, a copy
//! path that isn't a plain relative path inside the project) is refused outright, without asking.
//!
//! Only the main checkout's file is read (the one Settings shows), for every worktree of the project: a worktree's
//! own copy, which its agent may have edited, is never run. Commands run with `/bin/sh -c` in the worktree, stdin
//! closed, in their own process group (the whole group is killed on the time limit), with coool's login PATH
//! and without the secret-looking variables the lane wall strips ([`crate::lanewall::env_ok`]). They do not run
//! inside the lane wall: they are the person's own approved commands (an install needs the network and its caches).

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Write;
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
/// A bigger file isn't read.
const MAX_FILE: u64 = 64 * 1024;

/// The three lists, exactly as written.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lists {
    pub setup: Vec<String>,
    pub cleanup: Vec<String>,
    pub copy: Vec<String>,
}

impl Lists {
    pub fn is_empty(&self) -> bool {
        self.setup.is_empty() && self.cleanup.is_empty() && self.copy.is_empty()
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
    let w = match obj.get("worktree") {
        None | Some(serde_json::Value::Null) => return Ok(Lists::default()),
        Some(w) => w.as_object().ok_or("\"worktree\" must be an object")?,
    };
    if let Some(k) = w.keys().find(|k| !matches!(k.as_str(), "setup" | "cleanup" | "copy")) {
        return Err(format!("unknown key worktree.{k} (only setup, cleanup and copy)"));
    }
    let list = |k: &str| -> Result<Vec<String>, String> {
        match w.get(k) {
            None | Some(serde_json::Value::Null) => Ok(Vec::new()),
            Some(serde_json::Value::Array(a)) => a.iter().map(|x| x.as_str().map(str::to_string).ok_or_else(|| format!("worktree.{k} must list strings"))).collect(),
            Some(_) => Err(format!("worktree.{k} must be a list of strings")),
        }
    };
    let l = Lists { setup: list("setup")?, cleanup: list("cleanup")?, copy: list("copy")? };
    validate(&l)?;
    Ok(l)
}

/// Refuses what can't be shown simply: too many entries, a long one, an empty one, hidden characters, a bad copy path.
pub fn validate(l: &Lists) -> Result<(), String> {
    for (name, v) in [("setup", &l.setup), ("cleanup", &l.cleanup), ("copy", &l.copy)] {
        if v.len() > MAX_ITEMS {
            return Err(format!("worktree.{name} has {} entries; coool runs at most {MAX_ITEMS}", v.len()));
        }
        for (i, c) in v.iter().enumerate() {
            let n = i + 1;
            if c.trim().is_empty() {
                return Err(format!("worktree.{name} entry {n} is empty"));
            }
            if c.chars().count() > MAX_LEN {
                return Err(format!("worktree.{name} entry {n} is over {MAX_LEN} characters"));
            }
            if c.chars().any(hidden) {
                return Err(format!("worktree.{name} entry {n} has control or invisible characters"));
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

/// The approval key: SHA-256 of the main checkout's path and the exact lists. Any change to any entry (or a move of
/// the project) gives a new key, so it needs approving again.
pub fn approval_key(project: &str, l: &Lists) -> String {
    let text = serde_json::to_string(l).unwrap_or_default();
    let mut h = Sha256::new();
    h.update(project.as_bytes());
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
}

/// Approvals kept per project (older ones dropped).
const KEEP_PER_PROJECT: usize = 10;

impl Approvals {
    pub fn has(&self, key: &str) -> bool {
        self.approved.iter().any(|a| a.key == key)
    }
    pub fn approve(&mut self, project: &str, key: &str, at: u64) {
        self.approved.retain(|a| a.key != key);
        self.approved.push(Approval { project: project.into(), key: key.into(), at });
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

/// Decides from the file's text (None: no file) whether a list may run.
pub fn gate(text: Option<&str>, project: &str, store: &Approvals, wants: fn(&Lists) -> bool) -> Gate {
    let Some(text) = text else { return Gate::Nothing };
    let l = match parse(text) {
        Ok(l) => l,
        Err(e) => return Gate::Refused(e),
    };
    if !wants(&l) {
        return Gate::Nothing;
    }
    if store.has(&approval_key(project, &l)) { Gate::Approved(l) } else { Gate::Waiting }
}

fn wants_setup(l: &Lists) -> bool {
    !l.setup.is_empty() || !l.copy.is_empty()
}
fn wants_cleanup(l: &Lists) -> bool {
    !l.cleanup.is_empty()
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

fn now_ms() -> u64 {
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
fn top_of(dir: &Path) -> PathBuf {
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

fn gate_for(root: &Path, wants: fn(&Lists) -> bool) -> Gate {
    let project = root.display().to_string();
    match read_file(root) {
        None => Gate::Nothing,
        Some(Err(e)) => Gate::Refused(e),
        Some(Ok(text)) => {
            let store: Approvals = read_json(APPROVALS);
            gate(Some(&text), &project, &store, wants)
        }
    }
}

// ---------- running ----------

fn short(cmd: &str) -> String {
    let s: String = cmd.chars().take(60).collect();
    if s.len() < cmd.len() { format!("{s}…") } else { s }
}

/// Runs one command with `/bin/sh -c` in `cwd`: stdin closed, output to the log, the filtered environment, its own
/// process group (killed when it ends or runs past `limit`).
pub fn run_one(cwd: &Path, cmd: &str, limit: Duration, log: &mut File) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    let _ = writeln!(log, "$ {cmd}");
    let out = log.try_clone().map_err(|e| e.to_string())?;
    let err = log.try_clone().map_err(|e| e.to_string())?;
    let mut c = Command::new("/bin/sh");
    c.arg("-c").arg(cmd).current_dir(cwd).stdin(Stdio::null()).stdout(out).stderr(err).env_clear().process_group(0);
    for (k, v) in std::env::vars_os() {
        if k.to_str().is_some_and(crate::lanewall::env_ok) {
            c.env(&k, &v);
        }
    }
    let mut ch = c.spawn().map_err(|e| format!("`{}` didn't start: {e}", short(cmd)))?;
    let pgid = ch.id() as i32;
    let start = Instant::now();
    let res = loop {
        match ch.try_wait() {
            Ok(Some(s)) if s.success() => break Ok(()),
            Ok(Some(s)) => break Err(format!("`{}` exited {}", short(cmd), s.code().map(|c| c.to_string()).unwrap_or_else(|| "on a signal".into()))),
            Ok(None) if start.elapsed() > limit => {
                // SAFETY: kill(2) on the command's own process group.
                unsafe { libc::kill(-pgid, libc::SIGKILL) };
                let _ = ch.kill();
                let _ = ch.wait();
                break Err(format!("`{}` ran past {} min and was stopped", short(cmd), limit.as_secs() / 60));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(150)),
            Err(e) => break Err(e.to_string()),
        }
    };
    let _ = writeln!(log, "{}\n", match &res { Ok(()) => "ok".to_string(), Err(e) => e.clone() });
    res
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
        Gate::Approved(l) => run_setup(&root, &wt, &l),
    };
    record(&Run { kind: "setup".into(), project: root.display().to_string(), worktree: wt.display().to_string(), state: o.state.clone(), summary: o.summary.clone(), log: o.log.clone(), freed: None, at: now_ms() });
    o
}

fn run_setup(root: &Path, wt: &Path, l: &Lists) -> Outcome {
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
    for c in &l.setup {
        if let Err(e) = run_one(wt, c, SETUP_LIMIT, &mut log) {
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
    let before = size(wt);
    let errs: Vec<String> = l.cleanup.iter().filter_map(|c| run_one(wt, c, CLEANUP_LIMIT, &mut log).err()).collect();
    let after = size(wt);
    let freed = match (before, after) {
        (Some(b), Some(a)) => Some(b.saturating_sub(a)),
        _ => None,
    };
    let mut o = if errs.is_empty() { outcome("ok", format!("{} command(s)", l.cleanup.len()), Some(&log_path), None) } else { outcome("failed", errs.join("; "), Some(&log_path), None) };
    o.freed = freed;
    o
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
            match parse(&text) {
                Ok(l) => {
                    let key = approval_key(&r, &l);
                    let store: Approvals = read_json(APPROVALS);
                    s.approved = store.has(&key);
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
    {
        let _g = IO.lock().unwrap_or_else(|e| e.into_inner());
        let mut store: Approvals = read_json(APPROVALS);
        store.approve(&root, key, now_ms());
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
        for bad in ["", "[]", "nope", r#"{"worktree":[]}"#, r#"{"worktree":{"setup":"x"}}"#, r#"{"worktree":{"setup":[1]}}"#, r#"{"worktree":{"setupp":["x"]}}"#] {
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
    fn approval_keys_change_with_any_text() {
        let a = Lists { setup: vec!["pnpm i".into()], ..Default::default() };
        let k = approval_key("/p", &a);
        assert_eq!(k.len(), 64);
        assert_eq!(k, approval_key("/p", &a.clone()));
        assert_ne!(k, approval_key("/q", &a));
        assert_ne!(k, approval_key("/p", &Lists { setup: vec!["pnpm i ".into()], ..Default::default() }));
        assert_ne!(k, approval_key("/p", &Lists { cleanup: vec!["pnpm i".into()], ..Default::default() }));
        assert_ne!(k, approval_key("/p", &Lists { setup: vec!["pnpm i".into()], copy: vec![".env".into()], ..Default::default() }));
    }

    #[test]
    fn gates() {
        let text = r#"{"worktree":{"setup":["true"],"cleanup":["echo c"]}}"#;
        let mut s = Approvals::default();
        assert_eq!(gate(None, "/p", &s, wants_setup), Gate::Nothing);
        assert_eq!(gate(Some(text), "/p", &s, wants_setup), Gate::Waiting);
        assert!(matches!(gate(Some("{"), "/p", &s, wants_setup), Gate::Refused(_)));
        assert_eq!(gate(Some(r#"{"worktree":{"cleanup":["x"]}}"#), "/p", &s, wants_setup), Gate::Nothing);
        s.approve("/p", &approval_key("/p", &parse(text).unwrap()), 1);
        assert!(matches!(gate(Some(text), "/p", &s, wants_cleanup), Gate::Approved(_)));
        // Another project with the same text, or one changed character: not approved.
        assert_eq!(gate(Some(text), "/q", &s, wants_setup), Gate::Waiting);
        assert_eq!(gate(Some(&text.replace("true", "true ")), "/p", &s, wants_setup), Gate::Waiting);
        s.revoke("/p");
        assert_eq!(gate(Some(text), "/p", &s, wants_setup), Gate::Waiting);
        for i in 0..15 {
            s.approve("/p", &format!("k{i}"), i);
        }
        s.approve("/q", "q", 0);
        assert_eq!(s.approved.iter().filter(|a| a.project == "/p").count(), KEEP_PER_PROJECT);
        assert!(s.has("k14") && !s.has("k0") && s.has("q"));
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

    #[test]
    fn runs_commands_with_a_clean_environment() {
        let d = tmp("run");
        let mut log = File::create(d.join("log")).unwrap();
        // SAFETY: test-only; set before the child is spawned.
        unsafe { std::env::set_var("COOOL_PF_TEST_TOKEN", "s3cret") };
        run_one(&d, "echo hello > out.txt; echo \"t=$COOOL_PF_TEST_TOKEN\"; cat", Duration::from_secs(10), &mut log).unwrap();
        assert_eq!(fs::read_to_string(d.join("out.txt")).unwrap(), "hello\n");
        let text = fs::read_to_string(d.join("log")).unwrap();
        assert!(text.contains("t=\n") && !text.contains("s3cret"), "{text}");
        assert!(run_one(&d, "false", Duration::from_secs(10), &mut log).unwrap_err().contains("exited 1"));
        let t = Instant::now();
        assert!(run_one(&d, "sleep 30", Duration::from_millis(300), &mut log).unwrap_err().contains("stopped"));
        assert!(t.elapsed() < Duration::from_secs(5));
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
        assert!(revoke(&repo).is_ok());
        let _ = fs::remove_dir_all(&base);
    }
}
