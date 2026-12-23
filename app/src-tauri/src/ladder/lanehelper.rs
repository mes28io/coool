//! Lane helpers (APP_SPEC "Ladder 3.4"): `spawn` with provider `opencode` or `antigravity`. OpenCode and Antigravity
//! are not chat providers (no follow-ups, no session list, no resume), so coool runs the lane itself, once, and shows
//! it as the lead's child the person can watch and stop:
//!
//! - **Checks** ([`check`]): the same as a spawned chat's where they apply (depth, the parallel cap, `can`'s preflight
//!   for that CLI: installed, signed in, the wall, usage outside the reserve, lanes on in Settings), plus a model the
//!   CLI lists. Read-only unless `write` is asked AND the lead may edit without asking (the shell lanes' rule); a
//!   write run in a folder where another helper runs needs `worktree: true`.
//! - **The command** ([`wall_args`]): exactly the lane forms of the policy (crates/core/src/ladder `extra_command`),
//!   through coool's wall (`<coool> --coool-lane-wall …`, the same wrapper and allowlist a lead's shell lane goes
//!   through), stdin from `/dev/null`, its own process group, never a bypass flag. Antigravity also gets
//!   `--print-timeout` at coool's time limit.
//! - **Output**: stdout and stderr as they arrive, colour codes stripped, kept in memory up to [`LOG_KEEP`] (the end
//!   wins) and on disk up to [`DISK_MAX`] (`<data>/lane-helpers/<id>.log`). The UI reads it from an offset
//!   (`lane_helper_log`).
//! - **The end**: exit status, duration, for a write run the files it changed (git status before and after), and the
//!   answer (its stdout) for `wait`. A run past [`LIMIT`] (the longest a `wait` blocks) is stopped and says so; `stop`
//!   ends its whole process group (TERM, then KILL after [`KILL_AFTER`]).
//!
//! Ids are [`ID_BASE`] and up, so they never meet a chat id; `wait`, `helpers` and `stop` take both kinds.

use super::{Launched, RESULT_MAX, WAIT_MAX_S, now_ms};
use coool_core::ladder::LaneCli;
use coool_core::ladder::budget::{self, Inputs, Lane};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Lane helper ids start here (chat ids are small indexes).
pub const ID_BASE: usize = 1_000_000;
/// A lane helper runs at most this long: the longest one `wait` blocks for, so one `wait` always sees its end.
pub const LIMIT: Duration = Duration::from_secs(WAIT_MAX_S);
/// After a stop or the time limit, the group gets SIGKILL this long after SIGTERM.
pub const KILL_AFTER: Duration = Duration::from_secs(3);
/// The transcript kept in memory (both streams, the end wins).
pub const LOG_KEEP: usize = 256 * 1024;
/// Its stdout kept for the answer (the end wins).
pub const OUT_KEEP: usize = 64 * 1024;
/// The log file stops growing here.
pub const DISK_MAX: u64 = 4 * 1024 * 1024;

/// How a lane helper stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RunState {
    Running,
    Done,
    Failed,
    Stopped,
}

impl RunState {
    pub fn word(self) -> &'static str {
        match self {
            RunState::Running => "running",
            RunState::Done => "done",
            RunState::Failed => "failed",
            RunState::Stopped => "stopped",
        }
    }
}

/// The CLI a `spawn` provider word names, when it is a helper-only one.
pub fn lane_cli(word: &str) -> Option<LaneCli> {
    match word {
        "opencode" => Some(LaneCli::Opencode),
        "antigravity" | "agy" => Some(LaneCli::Antigravity),
        _ => None,
    }
}

// ---------- text ----------

/// Strips terminal control sequences from a byte stream that arrives in pieces (a sequence or a UTF-8 character may
/// be cut between two reads).
#[derive(Default)]
pub struct Plain {
    /// 0 text, 1 after ESC, 2 in a CSI sequence, 3 in an OSC string, 4 OSC after ESC.
    esc: u8,
    /// The start of a UTF-8 character cut at the end of the last read.
    carry: Vec<u8>,
}

impl Plain {
    pub fn push(&mut self, bytes: &[u8]) -> String {
        let mut b = std::mem::take(&mut self.carry);
        b.extend_from_slice(bytes);
        let (text, rest) = match std::str::from_utf8(&b) {
            Ok(s) => (s.to_string(), 0),
            Err(e) if e.error_len().is_none() => (String::from_utf8_lossy(&b[..e.valid_up_to()]).into_owned(), b.len() - e.valid_up_to()),
            Err(_) => (String::from_utf8_lossy(&b).into_owned(), 0),
        };
        if rest > 0 {
            self.carry = b[b.len() - rest..].to_vec();
        }
        let mut o = String::with_capacity(text.len());
        for c in text.chars() {
            match (self.esc, c) {
                (0, '\u{1b}') => self.esc = 1,
                (0, '\n' | '\t') => o.push(c),
                (0, c) if c.is_control() => {}
                (0, c) => o.push(c),
                (1, '[') => self.esc = 2,
                (1, ']') => self.esc = 3,
                (1, _) => self.esc = 0,
                (2, c) if ('\u{40}'..='\u{7e}').contains(&c) => self.esc = 0,
                (2, _) => {}
                (3, '\u{7}') => self.esc = 0,
                (3, '\u{1b}') => self.esc = 4,
                (3, _) => {}
                (4, _) => self.esc = 0,
                _ => self.esc = 0,
            }
        }
        o
    }
}

/// Text that keeps its last `cap` bytes; `dropped` counts what went from the front, so offsets stay valid.
#[derive(Default)]
pub struct Tail {
    pub buf: String,
    pub dropped: u64,
    cap: usize,
}

impl Tail {
    pub fn new(cap: usize) -> Self {
        Tail { buf: String::new(), dropped: 0, cap }
    }
    pub fn push(&mut self, s: &str) {
        self.buf.push_str(s);
        if self.buf.len() > self.cap {
            // Cut a quarter more than needed, so a long run doesn't shift the buffer on every read.
            let mut cut = self.buf.len() - self.cap * 3 / 4;
            while !self.buf.is_char_boundary(cut) {
                cut += 1;
            }
            self.buf.drain(..cut);
            self.dropped += cut as u64;
        }
    }
    /// The offset after the last byte.
    pub fn end(&self) -> u64 {
        self.dropped + self.buf.len() as u64
    }
    /// The text from `from` on (from the oldest kept byte when `from` was dropped), and where it starts.
    pub fn since(&self, from: u64) -> (u64, &str) {
        let start = from.clamp(self.dropped, self.end());
        let mut i = (start - self.dropped) as usize;
        while !self.buf.is_char_boundary(i) {
            i += 1;
        }
        (self.dropped + i as u64, &self.buf[i..])
    }
}

// ---------- the command ----------

/// The wrapper's arguments (after `--coool-lane-wall`) for a lane helper: the lane forms of the policy, exactly.
pub fn wall_args(cli: LaneCli, write: bool, dir: &str, model: &str, brief: &str) -> Vec<String> {
    let mode = if write { "workspace-write" } else { "read-only" };
    let mut a: Vec<String> = vec![mode.into(), dir.into(), "--".into()];
    let s = |x: &str| x.to_string();
    match cli {
        LaneCli::Opencode => a.extend([s("opencode"), s("run"), s("-m"), s(model), s("--dir"), s(dir), s("--agent"), s(if write { "build" } else { "plan" }), s("--format"), s("default"), s(brief)]),
        _ => {
            a.extend([s("agy"), s("-p"), s(brief), s("--model"), s(model)]);
            if write {
                a.extend([s("--mode"), s("accept-edits")]);
            }
            a.extend([s("--output-format"), s("text"), s("--print-timeout"), format!("{}s", LIMIT.as_secs())]);
        }
    }
    a
}

/// The brief as a lane takes it: trimmed, and never starting with `-` (the wall refuses a brief its parser would read
/// as a flag).
pub fn lane_brief(b: &str) -> String {
    let b = b.trim();
    if b.starts_with('-') { format!("Brief:\n{b}") } else { b.to_string() }
}

/// How the wall is reached: coool's own executable with the wrapper flag (what a lead's shell lane runs), or, in the
/// tests, the wrapper's own steps in this process (the same plan, profile and environment, without the exec).
#[derive(Clone, Debug)]
pub enum Launcher {
    Exe(PathBuf),
    #[cfg(test)]
    InProcess,
}

impl Launcher {
    pub fn current() -> Result<Self, String> {
        std::env::current_exe().map(Launcher::Exe).map_err(|e| format!("coool-ladder: can't find coool's executable for the wall: {e}"))
    }
    fn command(&self, args: &[String]) -> Result<Command, String> {
        match self {
            Launcher::Exe(exe) => {
                let mut c = Command::new(exe);
                c.arg(crate::lanewall::FLAG).args(args);
                Ok(c)
            }
            #[cfg(test)]
            Launcher::InProcess => {
                let home = crate::lanewall::real_home().ok_or("no home")?;
                let tmp = crate::lanewall::lane_temp()?;
                let p = crate::lanewall::plan(args, &home, &tmp)?;
                let mut c = Command::new(crate::view3d::wall::SANDBOX_EXEC);
                c.args(&p.args).current_dir(&p.cwd).env_clear().envs(crate::lanewall::lane_env(std::env::vars_os(), &p.spec));
                Ok(c)
            }
        }
    }
}

// ---------- the checks ----------

/// What `spawn` was asked for, read from its arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct Req {
    pub cli: LaneCli,
    pub model: String,
    pub brief: String,
    pub title: Option<String>,
    pub worktree: bool,
    pub write: bool,
}

impl Req {
    pub fn from_args(cli: LaneCli, a: &Value) -> Result<Req, String> {
        let brief = a["brief"].as_str().unwrap_or("").trim().to_string();
        if brief.is_empty() {
            return Err("spawn: `brief` is required (the whole of what the helper knows)".into());
        }
        Ok(Req {
            cli,
            model: a["model"].as_str().unwrap_or("").trim().to_string(),
            brief,
            title: a["title"].as_str().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string),
            worktree: a["worktree"].as_bool() == Some(true),
            write: a["write"].as_bool() == Some(true),
        })
    }
}

/// What the checks need besides `budget`'s inputs.
pub struct Ctx<'a> {
    pub inputs: &'a Inputs,
    /// The lead's permission mode as its CLI reports it.
    pub mode: &'a str,
    /// The models the CLI lists (`opencode models opencode-go`, `agy models`).
    pub models: &'a [String],
    /// Another helper (a chat or a lane) runs in the lead's folder now.
    pub busy_here: bool,
}

/// What the checks allow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub cli: LaneCli,
    pub model: String,
    pub write: bool,
    pub depth: u32,
}

/// The checks, in order: depth, model, the CLI (`can`'s preflight), the parallel cap, write access. Err: the refusal,
/// in words the lead can pass on. `inputs.running` counts every helper running now, lanes included.
pub fn check(req: &Req, c: &Ctx) -> Result<Plan, String> {
    let i = c.inputs;
    let at = i.ladder.helper.map(|h| h.depth).unwrap_or(0);
    if at + 1 > i.ladder.depth {
        return Err(format!("refused: depth limit ({} of {}): do this piece yourself", at, i.ladder.depth));
    }
    let name = req.cli.name();
    if req.model.is_empty() {
        return Err(format!("refused: name the helper's model explicitly (one {name} lists: {})", list(c.models)));
    }
    let v = budget::preflight(i, Lane::Helper(req.cli));
    if !v.ok {
        return Err(format!("refused: {}; instead: {}", v.reason, v.instead));
    }
    if c.models.is_empty() {
        return Err(format!("refused: coool couldn't read {name}'s models yet; try again in a minute, or run the lane from your shell"));
    }
    if !c.models.iter().any(|m| m == &req.model) {
        return Err(format!("refused: `{}` is not a model {name} lists here; use one of: {}", req.model, list(c.models)));
    }
    let cap = i.cap();
    if i.running >= cap {
        return Err(format!("refused: {} helpers already running, the cap now is {cap} (machine load and usage); wait for one with `wait`, or do it yourself", i.running));
    }
    if req.write {
        if budget::mode_level(i.provider, c.mode) < 2 {
            return Err(format!("refused: `write` needs a chat that may edit without asking (this one is in `{}`); run it read-only, or ask the person to switch to Accept edits", if c.mode.is_empty() { "default" } else { c.mode }));
        }
        if c.busy_here && !req.worktree {
            return Err("refused: another helper is running in this folder; give `worktree: true` for a run that edits files".into());
        }
    }
    Ok(Plan { cli: req.cli, model: req.model.clone(), write: req.write, depth: at + 1 })
}

fn list(m: &[String]) -> String {
    if m.is_empty() {
        return "none read yet".into();
    }
    let shown: Vec<&str> = m.iter().take(12).map(String::as_str).collect();
    format!("{}{}", shown.join(", "), if m.len() > 12 { ", …" } else { "" })
}

// ---------- a run ----------

/// What a run has produced so far (shared by its readers and its supervisor).
pub struct Run {
    pub state: RunState,
    pub log: Tail,
    pub out: Tail,
    pub exit: Option<i32>,
    pub ended_ms: Option<u64>,
    pub ended: Option<Instant>,
    /// Why it ended other than on its own (stopped, the time limit, couldn't start).
    pub why: Option<String>,
    /// A write run's changed files (None: not a write run, or not a git folder).
    pub changed: Option<Vec<String>>,
    pub pgid: Option<i32>,
    pub stop: bool,
    disk: Option<(std::fs::File, u64)>,
}

impl Run {
    fn new() -> Self {
        Run { state: RunState::Running, log: Tail::new(LOG_KEEP), out: Tail::new(OUT_KEEP), exit: None, ended_ms: None, ended: None, why: None, changed: None, pgid: None, stop: false, disk: None }
    }
    /// Text from one stream: into the transcript, the answer (stdout) and the log file.
    fn put(&mut self, text: &str, stdout: bool) {
        if text.is_empty() {
            return;
        }
        self.log.push(text);
        if stdout {
            self.out.push(text);
        }
        if let Some((f, n)) = &mut self.disk {
            if *n >= DISK_MAX {
                return;
            }
            let room = (DISK_MAX - *n) as usize;
            let mut take = text.len().min(room);
            while !text.is_char_boundary(take) {
                take -= 1;
            }
            let _ = f.write_all(&text.as_bytes()[..take]);
            *n += take as u64;
            if *n >= DISK_MAX {
                let _ = f.write_all(format!("\n[coool: the log stops here, at {} MB]\n", DISK_MAX / 1024 / 1024).as_bytes());
            }
        }
    }
    /// A note from coool in the transcript (not the answer).
    fn note(&mut self, s: &str) {
        let nl = if self.log.buf.is_empty() || self.log.buf.ends_with('\n') { "" } else { "\n" };
        self.put(&format!("{nl}[coool] {s}\n"), false);
    }
}

/// One lane helper.
pub struct LaneHelper {
    pub id: usize,
    /// The chat that started it.
    pub parent: usize,
    pub depth: u32,
    pub cli: LaneCli,
    pub model: String,
    pub title: String,
    /// The whole brief as given.
    pub brief: String,
    /// The folder it runs in (its worktree, or the lead's folder).
    pub cwd: String,
    pub worktree: Option<(String, String)>,
    pub write: bool,
    pub started_ms: u64,
    pub started: Instant,
    pub collected: bool,
    pub log_path: Option<PathBuf>,
    /// The command, for the transcript and the Jobs panel's disclosure (the brief shortened).
    pub command: String,
    pub run: Arc<Mutex<Run>>,
}

/// What the UI shows of a lane helper (`lane_helpers`).
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct LaneHelperRow {
    pub id: usize,
    pub parent: usize,
    /// The lead's session id, when its chat has one (the sidebar and Jobs place the row under it).
    pub parent_session: Option<String>,
    pub depth: u32,
    pub cli: LaneCli,
    pub model: String,
    pub title: String,
    pub brief: String,
    pub cwd: String,
    pub worktree: Option<String>,
    pub branch: Option<String>,
    pub write: bool,
    pub state: RunState,
    pub started: u64,
    pub ended: Option<u64>,
    pub exit: Option<i32>,
    pub why: Option<String>,
    pub changed: Option<Vec<String>>,
    pub command: String,
    pub log: Option<String>,
    /// The last line of its transcript (its answer's last line once done), for the Jobs card and the sidebar.
    pub last: Option<String>,
}

/// The last line of a transcript worth showing (not coool's own notes), one line, shortened.
pub fn last_line(log: &str) -> Option<String> {
    log.lines().rev().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("[coool]")).map(|l| coool_core::util::one_line(l, 160))
}

/// A piece of a lane helper's transcript (`lane_helper_log`).
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct LogChunk {
    /// Where `text` starts (later than asked when the start was dropped from memory: `clipped`).
    pub from: u64,
    pub text: String,
    /// The offset to ask from next time.
    pub next: u64,
    pub clipped: bool,
    pub state: RunState,
}

fn budget_region(t: &str) -> bool {
    coool_core::ladder::budget::region_refused(t)
}

/// How long a CLI that said it hit its usage limit stays out of the routes (its reset is rarely said; a later error
/// marks it again).
pub const LIMIT_HOLD: Duration = Duration::from_secs(60 * 60);

impl Lanes {
    /// The models refused for their region this app run, and the CLIs that hit a usage limit within [`LIMIT_HOLD`]
    /// (as `(cli, budget::LIMITED)`).
    pub fn unavailable(&self) -> Vec<(LaneCli, String)> {
        let mut v = self.refused.lock().unwrap().clone();
        let mut l = self.limited.lock().unwrap();
        l.retain(|(_, at)| at.elapsed() < LIMIT_HOLD);
        v.extend(l.iter().map(|(c, _)| (*c, coool_core::ladder::budget::LIMITED.to_string())));
        v
    }
    /// A helper on `cli` said its account hit a usage limit: every route leaves the CLI out for a while.
    pub fn mark_limited(&self, cli: LaneCli) {
        let mut l = self.limited.lock().unwrap();
        l.retain(|(c, _)| *c != cli);
        l.push((cli, Instant::now()));
    }
}

/// Every lane helper of this app run.
#[derive(Default)]
pub struct Lanes {
    next: AtomicUsize,
    map: Mutex<BTreeMap<usize, LaneHelper>>,
    /// Models an OpenCode lane refused for their hosting region this app run (`budget::region_refused`, read from its
    /// answer in passing): left out of `route` and the review set until coool restarts (APP_SPEC "Ladder 3.16").
    refused: Mutex<Vec<(LaneCli, String)>>,
    /// CLIs a lane or chat helper said hit their usage limit, and when ([`Lanes::mark_limited`]).
    limited: Mutex<Vec<(LaneCli, Instant)>>,
}

/// `git status --porcelain` of a folder as (path, status and the file's size and time), None when it isn't in a
/// repository.
fn git_state(dir: &str) -> Option<HashMap<String, String>> {
    let out = Command::new("git").args(coool_core::gitcfg::NO_AUTO_MAINTENANCE).args(["-C", dir, "status", "--porcelain=v1", "--untracked-files=all", "-z"]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let mut m = HashMap::new();
    let mut parts = text.split('\0').filter(|p| !p.is_empty());
    while let Some(p) = parts.next() {
        if p.len() < 4 {
            continue;
        }
        let (xy, path) = (&p[..2], &p[3..]);
        // A rename's source follows it.
        if xy.starts_with('R') || xy.starts_with('C') {
            parts.next();
        }
        let meta = std::fs::metadata(Path::new(dir).join(path)).ok().map(|md| format!("{}:{:?}", md.len(), md.modified().ok())).unwrap_or_default();
        m.insert(path.to_string(), format!("{xy}|{meta}"));
    }
    Some(m)
}

/// The paths whose status (or size and time) differs between two readings, sorted.
pub fn changed_between(before: &HashMap<String, String>, after: &HashMap<String, String>) -> Vec<String> {
    let mut v: Vec<String> = after.iter().filter(|(p, s)| before.get(*p) != Some(*s)).map(|(p, _)| p.clone()).collect();
    v.extend(before.keys().filter(|p| !after.contains_key(*p)).cloned());
    v.sort();
    v.dedup();
    v
}

fn kill_group(pgid: i32, sig: i32) {
    if pgid > 1 {
        // SAFETY: killpg only sends a signal to the process group this run created (its own pid).
        unsafe {
            libc::killpg(pgid, sig);
        }
    }
}

/// "OpenCode `opencode-go/glm-5.2`, read-only, in <dir>".
fn describe(cli: LaneCli, model: &str, write: bool, dir: &str) -> String {
    format!("{} `{model}`, {}, in {}", cli.name(), if write { "may edit files" } else { "read-only" }, coool_core::util::home_short(dir))
}

impl Lanes {
    pub fn next_id(&self) -> usize {
        ID_BASE + self.next.fetch_add(1, Ordering::Relaxed) + 1
    }
    pub fn is_lane(id: usize) -> bool {
        id >= ID_BASE
    }
    /// Running lane helpers (all chats).
    pub fn running(&self) -> u32 {
        self.map.lock().unwrap().values().filter(|h| h.run.lock().unwrap().state == RunState::Running).count() as u32
    }
    /// A lane helper is running in `dir`.
    pub fn running_in(&self, dir: &str) -> bool {
        self.map.lock().unwrap().values().any(|h| h.cwd == dir && h.run.lock().unwrap().state == RunState::Running)
    }
    pub fn count(&self) -> usize {
        self.map.lock().unwrap().len()
    }
    pub fn owned_by(&self, chat: usize, id: usize) -> bool {
        self.map.lock().unwrap().get(&id).is_some_and(|h| h.parent == chat)
    }
    /// A chat's lane helpers not yet collected by `wait`.
    pub fn uncollected(&self, chat: usize) -> Vec<usize> {
        self.map.lock().unwrap().values().filter(|h| h.parent == chat && !h.collected).map(|h| h.id).collect()
    }
    pub fn is_done(&self, id: usize) -> bool {
        self.map.lock().unwrap().get(&id).is_none_or(|h| h.run.lock().unwrap().state != RunState::Running)
    }

    /// Starts a run: the log file, the process in its own group, its readers and its supervisor. Returns its id.
    #[allow(clippy::too_many_arguments)]
    pub fn start(&self, parent: usize, plan: &Plan, req: &Req, cwd: &str, worktree: Option<(String, String)>, launcher: &Launcher, log_dir: Option<&Path>, setup: Option<PathBuf>, limit: Duration) -> Result<usize, String> {
        let id = self.next_id();
        let brief = lane_brief(&req.brief);
        // The wall takes OpenCode's `--dir` only as the folder's canonical path (lanewall::opencode_args).
        let canon = crate::view3d::wall::canonical(Path::new(cwd)).to_string_lossy().trim_end_matches('/').to_string();
        let cwd = if canon.is_empty() { cwd } else { canon.as_str() };
        let args = wall_args(plan.cli, plan.write, cwd, &plan.model, &brief);
        let short = coool_core::util::one_line(&brief, 60);
        let command = std::iter::once(match launcher {
            Launcher::Exe(e) => format!("{} {}", crate::lanewall::shell_quote(&e.to_string_lossy()), crate::lanewall::FLAG),
            #[cfg(test)]
            Launcher::InProcess => format!("coool {}", crate::lanewall::FLAG),
        })
        .chain(args.iter().map(|a| if a == &brief { crate::lanewall::shell_quote(&short) } else if a.contains(char::is_whitespace) || a.is_empty() { crate::lanewall::shell_quote(a) } else { a.clone() }))
        .collect::<Vec<_>>()
        .join(" ");
        let mut run = Run::new();
        let log_path = log_dir.and_then(|d| {
            std::fs::create_dir_all(d).ok()?;
            let p = d.join(format!("{id}-{}.log", now_ms()));
            let f = std::fs::OpenOptions::new().create(true).write(true).truncate(true).open(&p).ok()?;
            run.disk = Some((f, 0));
            Some(p)
        });
        if let Some((f, _)) = &mut run.disk {
            let _ = writeln!(f, "# {}\n# {command}\n\n{brief}\n\n----", describe(plan.cli, &plan.model, plan.write, cwd));
        }
        let run = Arc::new(Mutex::new(run));
        let title = req.title.clone().unwrap_or_else(|| coool_core::util::one_line(brief.lines().next().unwrap_or(""), 60));
        let h = LaneHelper { id, parent, depth: plan.depth, cli: plan.cli, model: plan.model.clone(), title, brief: brief.clone(), cwd: cwd.to_string(), worktree, write: plan.write, started_ms: now_ms(), started: Instant::now(), collected: false, log_path, command, run: run.clone() };
        self.map.lock().unwrap().insert(id, h);
        let (launcher, cwd, write) = (launcher.clone(), cwd.to_string(), plan.write);
        std::thread::Builder::new()
            .name(format!("coool lane helper {id}"))
            .spawn(move || supervise(run, launcher, args, cwd, write, setup, limit))
            .map_err(|e| {
                self.map.lock().unwrap().remove(&id);
                e.to_string()
            })?;
        Ok(id)
    }

    /// Asks a run to stop (its whole process group; KILL follows TERM). False when it had already ended.
    pub fn stop(&self, id: usize) -> bool {
        let m = self.map.lock().unwrap();
        let Some(h) = m.get(&id) else { return false };
        let mut r = h.run.lock().unwrap();
        if r.state != RunState::Running {
            return false;
        }
        r.stop = true;
        if let Some(g) = r.pgid {
            kill_group(g, libc::SIGTERM);
        }
        true
    }

    /// Stops the runs whose lead is gone (`alive(parent)` false): no orphan keeps spending.
    pub fn reap(&self, alive: impl Fn(usize) -> bool) {
        let ids: Vec<usize> = self.map.lock().unwrap().values().filter(|h| !alive(h.parent)).map(|h| h.id).collect();
        for id in ids {
            self.stop(id);
        }
    }

    /// Every running one (coool quits).
    pub fn stop_all(&self) {
        let ids: Vec<usize> = self.map.lock().unwrap().keys().copied().collect();
        for id in ids {
            self.stop(id);
        }
    }

    /// Waits until each of `ids` has ended, or `limit`.
    pub fn wait_for(&self, ids: &[usize], limit: Duration) {
        let t0 = Instant::now();
        while !ids.iter().all(|i| self.is_done(*i)) && t0.elapsed() < limit {
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// `wait`'s entry for a lane helper (a finished one is marked collected).
    pub fn result(&self, id: usize) -> Option<Value> {
        let mut m = self.map.lock().unwrap();
        let h = m.get_mut(&id)?;
        let r = h.run.lock().unwrap();
        let done = r.state != RunState::Running;
        let text = if done { answer(&r) } else { String::new() };
        // A usage limit, from a failed run's output or its error line (never from a finished answer).
        let limit = coool_core::ladder::budget::limit_said;
        if done && (r.why.as_deref().is_some_and(limit) || (r.state == RunState::Failed && (limit(&text) || limit(&r.log.buf)))) {
            self.mark_limited(h.cli);
        }
        if done && h.cli == LaneCli::Opencode && (budget_region(&text) || budget_region(&r.log.buf) || r.why.as_deref().is_some_and(budget_region)) {
            let mut x = self.refused.lock().unwrap();
            if !x.iter().any(|(c, m)| *c == h.cli && *m == h.model) {
                x.push((h.cli, h.model.clone()));
            }
        }
        let secs = r.ended.unwrap_or_else(Instant::now).duration_since(h.started).as_secs();
        let v = json!({
            "helper": id,
            "kind": "lane",
            "provider": h.cli.name(),
            "model": h.model,
            "state": r.state.word(),
            "ok": done.then_some(r.state == RunState::Done),
            "exit": r.exit,
            "seconds": secs,
            "result": text,
            "error": r.why,
            "access": if h.write { "workspace-write" } else { "read-only" },
            "changed": r.changed,
            "worktree": h.worktree.as_ref().map(|w| &w.0),
            "branch": h.worktree.as_ref().map(|w| &w.1),
            "log": h.log_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
        });
        drop(r);
        if done {
            h.collected = true;
        }
        Some(v)
    }

    /// When the newest lane helper on `cli` ended (ms; 0: none has).
    pub fn last_ended_ms(&self, cli: LaneCli) -> u64 {
        self.map.lock().unwrap().values().filter(|h| h.cli == cli).filter_map(|h| h.run.lock().unwrap().ended_ms).max().unwrap_or(0)
    }

    /// `helpers`' entries for a chat's lane helpers.
    pub fn listed(&self, chat: usize) -> Vec<Value> {
        self.map
            .lock()
            .unwrap()
            .values()
            .filter(|h| h.parent == chat)
            .map(|h| json!({ "helper": h.id, "kind": "lane", "provider": h.cli.name(), "model": h.model, "title": h.title, "state": h.run.lock().unwrap().state.word(), "access": if h.write { "workspace-write" } else { "read-only" }, "worktree": h.worktree.as_ref().map(|w| &w.0), "branch": h.worktree.as_ref().map(|w| &w.1) }))
            .collect()
    }

    /// The rows for the UI (`parent_session` filled by the caller).
    pub fn rows(&self) -> Vec<LaneHelperRow> {
        self.map
            .lock()
            .unwrap()
            .values()
            .map(|h| {
                let r = h.run.lock().unwrap();
                LaneHelperRow {
                    id: h.id,
                    parent: h.parent,
                    parent_session: None,
                    depth: h.depth,
                    cli: h.cli,
                    model: h.model.clone(),
                    title: h.title.clone(),
                    brief: h.brief.clone(),
                    cwd: h.cwd.clone(),
                    worktree: h.worktree.as_ref().map(|w| w.0.clone()),
                    branch: h.worktree.as_ref().map(|w| w.1.clone()),
                    write: h.write,
                    state: r.state,
                    started: h.started_ms,
                    ended: r.ended_ms,
                    exit: r.exit,
                    why: r.why.clone(),
                    changed: r.changed.clone(),
                    command: h.command.clone(),
                    log: h.log_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
                    last: last_line(if r.state == RunState::Done && !r.out.buf.trim().is_empty() { &r.out.buf } else { &r.log.buf }),
                }
            })
            .collect()
    }

    /// The transcript from `from` on.
    pub fn log(&self, id: usize, from: u64) -> Option<LogChunk> {
        let m = self.map.lock().unwrap();
        let r = m.get(&id)?.run.lock().unwrap();
        let (start, text) = r.log.since(from);
        Some(LogChunk { from: start, text: text.to_string(), next: r.log.end(), clipped: start > from, state: r.state })
    }
}

/// The answer `wait` returns: its stdout (the end of it when long); a failed run with nothing on stdout gives the end
/// of its transcript instead.
fn answer(r: &Run) -> String {
    let out = r.out.buf.trim();
    let text = if out.is_empty() && r.state != RunState::Done { r.log.buf.trim() } else { out };
    let n = text.chars().count();
    let clipped = r.out.dropped > 0 || n > RESULT_MAX;
    let tail: String = if n > RESULT_MAX { text.chars().skip(n - RESULT_MAX).collect() } else { text.to_string() };
    if clipped { format!("(clipped: the start is in the log) …{tail}") } else { tail }
}

/// Reads one stream into the run until it closes.
fn reader(mut src: impl Read + Send + 'static, run: Arc<Mutex<Run>>, stdout: bool) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut plain = Plain::default();
        let mut buf = [0u8; 8192];
        loop {
            match src.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let t = plain.push(&buf[..n]);
                    run.lock().unwrap().put(&t, stdout);
                }
            }
        }
    })
}

/// Runs the lane and records its end.
fn supervise(run: Arc<Mutex<Run>>, launcher: Launcher, args: Vec<String>, cwd: String, write: bool, setup: Option<PathBuf>, limit: Duration) {
    let t0 = Instant::now();
    let end = |why: Option<String>, state: RunState, exit: Option<i32>, changed: Option<Vec<String>>| {
        let mut r = run.lock().unwrap();
        if let Some(w) = &why {
            r.note(w);
        }
        r.why = why;
        r.state = state;
        r.exit = exit;
        r.changed = changed;
        r.ended = Some(Instant::now());
        r.ended_ms = Some(now_ms());
        r.disk = None;
    };
    // A new worktree of a project with a coool.json gets its setup first (as a spawned chat's does).
    if let Some(wt) = setup {
        run.lock().unwrap().note("running the project's coool.json setup in the worktree first");
        let o = crate::projectfile::setup(&wt);
        let line = o.note.unwrap_or_else(|| format!("setup: {}", o.summary));
        run.lock().unwrap().note(&line);
        if run.lock().unwrap().stop {
            return end(Some("stopped before it started".into()), RunState::Stopped, None, None);
        }
    }
    let before = if write { git_state(&cwd) } else { None };
    let mut cmd = match launcher.command(&args) {
        Ok(c) => c,
        Err(e) => return end(Some(format!("couldn't start: {e}")), RunState::Failed, None, None),
    };
    {
        use std::os::unix::process::CommandExt;
        cmd.current_dir(&cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return end(Some(format!("couldn't start: {e}")), RunState::Failed, None, None),
    };
    let pgid = child.id() as i32;
    let stopped_early = {
        let mut r = run.lock().unwrap();
        r.pgid = Some(pgid);
        r.stop
    };
    if stopped_early {
        kill_group(pgid, libc::SIGTERM);
    }
    let readers: Vec<_> = [child.stdout.take().map(|o| reader(o, run.clone(), true)), child.stderr.take().map(|e| reader(e, run.clone(), false))].into_iter().flatten().collect();
    let mut term_at: Option<Instant> = None;
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {}
            Err(_) => break None,
        }
        let stop = run.lock().unwrap().stop;
        if term_at.is_none() && (stop || t0.elapsed() >= limit) {
            timed_out = !stop;
            kill_group(pgid, libc::SIGTERM);
            term_at = Some(Instant::now());
        }
        if term_at.is_some_and(|t| t.elapsed() >= KILL_AFTER) {
            kill_group(pgid, libc::SIGKILL);
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    // Whatever it left in its group goes with it (the group is the run's own).
    kill_group(pgid, libc::SIGKILL);
    // The readers end when the last writer closes; a process that left the group could hold a pipe: don't wait forever.
    let t = Instant::now();
    while readers.iter().any(|r| !r.is_finished()) && t.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let exit = status.and_then(|s| s.code());
    let changed = before.and_then(|b| git_state(&cwd).map(|a| changed_between(&b, &a)));
    let stop = run.lock().unwrap().stop;
    let mins = limit.as_secs() / 60;
    if stop {
        end(Some("stopped".into()), RunState::Stopped, exit, changed);
    } else if timed_out {
        end(Some(format!("stopped after {}: coool's time limit for a lane helper (split the piece, or run it from your shell)", if mins > 0 { format!("{mins} min") } else { format!("{} s", limit.as_secs()) })), RunState::Failed, exit, changed);
    } else if exit == Some(0) {
        end(None, RunState::Done, exit, changed);
    } else {
        let how = match (exit, status) {
            (Some(c), _) => format!("exited with status {c}"),
            (None, Some(s)) => {
                use std::os::unix::process::ExitStatusExt;
                format!("ended by signal {}", s.signal().unwrap_or(0))
            }
            _ => "ended (its status couldn't be read)".into(),
        };
        end(Some(how), RunState::Failed, exit, changed);
    }
}

// ---------- the tool ----------

/// `spawn` for `opencode` / `antigravity`: the checks with what this chat has, a worktree when asked, then the run.
pub fn spawn(core: &std::sync::Arc<crate::Core>, chat: usize, cli: LaneCli, a: &Value) -> Result<Value, String> {
    let st = &core.ladder;
    let req = Req::from_args(cli, a)?;
    // The first spawn may wait for the CLIs' status: read before the slot's lock, which other spawns wait for.
    let status = st.status(true);
    // The check and the slot under `spawning` (never git or the run's start); the slot counts as running until the
    // lane is started (or the spawn fails).
    let one = st.spawning.lock().unwrap();
    // `inputs.running` counts lane helpers too.
    let (i, launched, mode): (Inputs, Launched, String) = st.inputs(core, chat)?;
    let models: Vec<String> = match cli {
        LaneCli::Opencode => status.opencode_models.iter().map(|m| m.id.clone()).collect(),
        _ => status.antigravity_models.iter().map(|m| m.id.clone()).collect(),
    };
    let busy_here = req.write && !req.worktree && super::busy_in(core, &launched.cwd);
    let plan = check(&req, &Ctx { inputs: &i, mode: &mode, models: &models, busy_here })?;
    let n = st.helpers.lock().unwrap().len() + st.lanes.count() + st.reserved.load(std::sync::atomic::Ordering::SeqCst) as usize + 1;
    let slot = super::Slot::take(&st.reserved);
    drop(one);
    let worktree = if req.worktree { Some(super::make_worktree_in(&lane_worktrees()?, &launched.cwd, chat, n, super::WORKTREE_LIMIT).map_err(|e| e.to_string())?) } else { None };
    let wt_guard = super::WorktreeGuard::new(&launched.cwd, worktree.as_ref());
    let cwd = match &worktree {
        Some(w) => super::helper_cwd(&launched.cwd, w)?,
        None => launched.cwd.clone(),
    };
    let setup = worktree.as_ref().map(|w| PathBuf::from(&w.0)).filter(|p| crate::projectfile::main_root(p).is_some_and(|r| r.join(crate::projectfile::FILE).exists()));
    let has_setup = setup.is_some();
    let log_dir = st.dir.get().map(|d| d.join("lane-helpers"));
    let id = st.lanes.start(chat, &plan, &req, &cwd, worktree.clone(), &Launcher::current()?, log_dir.as_deref(), setup, LIMIT)?;
    wt_guard.keep();
    drop(slot);
    core.kick();
    Ok(json!({
        "helper": id,
        "kind": "lane",
        "provider": cli.name(),
        "model": plan.model,
        "access": if plan.write { "workspace-write" } else { "read-only" },
        "depth": plan.depth,
        "worktree": worktree.as_ref().map(|w| &w.0),
        "branch": worktree.as_ref().map(|w| &w.1),
        "setup": has_setup.then_some("the project's coool.json setup runs in the worktree first"),
        "time_limit_s": LIMIT.as_secs(),
        "next": "the person can watch it in coool; collect its answer with `wait`",
    }))
}

// ---------- OpenCode chats as helpers (APP_SPEC "Ladder 3.12") ----------

/// `spawn {provider: "opencode", chat: true}` asks for a full OpenCode chat instead of a one-shot lane.
pub fn wants_chat(a: &Value) -> bool {
    a["chat"].as_bool() == Some(true)
}

/// Whether a chat helper on `cli` may start: OpenCode only, and only while OpenCode chats are on (`enabled`:
/// `Provider::OpenCode.enabled()`, off with `COOOL_ACP_CHATS=0`). Antigravity stays lane-only.
pub fn chat_gate(cli: LaneCli, enabled: bool) -> Result<(), String> {
    match cli {
        LaneCli::Opencode if enabled => Ok(()),
        LaneCli::Opencode => Err("refused: OpenCode chats are off in this coool (COOOL_ACP_CHATS=0); spawn it as a one-shot lane (without `chat`)".into()),
        _ => Err(format!("refused: {} helpers are one-shot lanes only; spawn it without `chat`", cli.name())),
    }
}

/// An OpenCode chat helper's mode: `build` (its wall `workspace-write`) only for a plan the checks allowed to write
/// (the lead may edit without asking), else `plan` (read-only). Never wider than the lead's.
pub fn chat_mode(plan: &Plan) -> &'static str {
    if plan.write { "build" } else { "plan" }
}

/// What an OpenCode chat helper starts with: no Ladder of its own (OpenCode can't lead one), no Claude Platform
/// account, no coool context; the wall and the policy are its mode's (`chat::acp`).
pub fn chat_options(plan: &Plan, cwd: &str) -> coool_core::chat::ChatOptions {
    coool_core::chat::ChatOptions {
        provider: coool_core::model::Provider::OpenCode,
        cwd: cwd.to_string(),
        resume: None,
        model: Some(plan.model.clone()),
        permission_mode: Some(chat_mode(plan).to_string()),
        ladder: None,
        context: None,
        account: None,
        fork: None,
        safe_commands: None,
        effort: None,
        ultracode: None,
    }
}

/// When each OpenCode form applies (`budget`, `route` and `can` say it).
pub fn opencode_forms(chats_on: bool) -> &'static str {
    if chats_on {
        "spawn OpenCode as a one-shot lane for a self-contained piece (one answer, 14 min at most), or with `chat: true` as a full OpenCode chat (plan; build with `write`) for a longer piece the person may carry on; it never asks the person: its walls decide"
    } else {
        "spawn OpenCode as a one-shot lane (one answer, 14 min at most); OpenCode chats are off in this coool"
    }
}

/// Where lane helpers' worktrees go: the account's private temp folder (a lane's wall refuses coool's data folder,
/// which is under `~/Library`). They hold the run's uncommitted edits: merge or copy them soon. OpenCode chat helpers'
/// worktrees go here too (their wall is the lane wall).
pub(super) fn lane_worktrees() -> Result<PathBuf, String> {
    let t = crate::lanewall::user_temp().ok_or("spawn: no private temp folder for this account")?;
    Ok(t.join("coool-lane-worktrees"))
}

/// The lane helpers for the sidebar and the Jobs panel, each with its lead's session id.
#[tauri::command(async)]
pub fn lane_helpers(core: tauri::State<'_, std::sync::Arc<crate::Core>>) -> Vec<LaneHelperRow> {
    let mut rows = core.ladder.lanes.rows();
    let hub = core.hub.lock().unwrap();
    for r in &mut rows {
        r.parent_session = hub.chat(r.parent).and_then(|c| c.info().session_id);
    }
    rows
}

/// A lane helper's transcript from `from` on (the brief is in its row).
#[tauri::command(async)]
pub fn lane_helper_log(core: tauri::State<'_, std::sync::Arc<crate::Core>>, id: usize, from: u64) -> Result<LogChunk, String> {
    core.ladder.lanes.log(id, from).ok_or_else(|| format!("no lane helper {id} in this run of coool"))
}

/// The person's Stop on a lane helper.
#[tauri::command(async)]
pub fn lane_helper_stop(core: tauri::State<'_, std::sync::Arc<crate::Core>>, id: usize) -> Result<bool, String> {
    if core.ladder.lanes.log(id, u64::MAX).is_none() {
        return Err(format!("no lane helper {id} in this run of coool"));
    }
    Ok(core.ladder.lanes.stop(id))
}

#[cfg(test)]
mod tests;
