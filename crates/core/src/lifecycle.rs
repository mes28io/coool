//! coool's own record of how it ends (APP_SPEC "When coool closes unexpectedly"): a "running" marker written at
//! launch and removed on a clean quit, a few lifecycle breadcrumbs, crash and hang records, and the rules that read
//! them: was the last run's end unclean, may the chat host relaunch the app, should this launch be a safe start.
//!
//! Everything lives in one folder of coool's own (`<app local data>/lifecycle`); nothing is ever uploaded. The
//! writes are few: the marker at launch and when the window's focus changes, a breadcrumb per lifecycle event, a
//! record per crash or hang. Records are capped ([`RECORD_CAP`] each, the newest [`KEEP_RECORDS`] kept) and
//! redacted ([`redact`]): no home folder, no long paths, nothing shaped like a key, no quoted text.

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

/// The window the loop guard and the safe-start rule look at.
pub const WINDOW_MS: u64 = 10 * 60 * 1000;
/// Automatic relaunches allowed inside [`WINDOW_MS`]; an unclean end past that is not relaunched.
pub const MAX_RELAUNCHES: usize = 2;
/// A run that ended uncleanly this soon after its launch makes the next one a safe start.
pub const EARLY_MS: u64 = 20_000;
/// Crash and hang records kept.
pub const KEEP_RECORDS: usize = 10;
/// The most one record may hold.
pub const RECORD_CAP: usize = 200 * 1024;
/// Breadcrumbs kept across launches.
pub const KEEP_CRUMBS: usize = 60;
/// The argument the chat host relaunches the app with.
pub const RELAUNCHED_ARG: &str = "--coool-relaunched";
/// The argument (or Shift held at launch) for a safe start by hand.
pub const SAFE_START_ARG: &str = "--safe-start";

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// The app's run, as its marker says. Present on disk only while the app runs: a marker found at launch is a run
/// that never reached its clean quit.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Marker {
    pub pid: u32,
    pub started_ms: u64,
    pub version: String,
    /// The app was the frontmost one (its window focused) when this was last written.
    #[serde(default)]
    pub front: bool,
    /// This run is a safe start.
    #[serde(default)]
    pub safe: bool,
}

/// One lifecycle breadcrumb: `<ms> <pid> <kind> <detail>` per line in `breadcrumbs.log`.
#[derive(Clone, Debug, PartialEq)]
pub struct Crumb {
    pub ms: u64,
    pub pid: u32,
    pub kind: String,
    pub detail: String,
}

/// What kind of record a file in `records/` is (its name: `<kind>-<ms>-<pid>.txt`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordKind {
    /// A Rust panic (any thread).
    Panic,
    /// The app's main thread stopped answering (not recovered, as far as anyone saw).
    Hang,
    /// A main-thread hang that ended by itself.
    HangOk,
    /// The page stopped answering, or its process ended (the app reloaded it).
    Page,
}

impl RecordKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RecordKind::Panic => "panic",
            RecordKind::Hang => "hang",
            RecordKind::HangOk => "hangok",
            RecordKind::Page => "page",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "panic" => RecordKind::Panic,
            "hang" => RecordKind::Hang,
            "hangok" => RecordKind::HangOk,
            "page" => RecordKind::Page,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecordMeta {
    pub path: PathBuf,
    pub kind: RecordKind,
    pub ms: u64,
    pub pid: u32,
    /// The record's first line (its one-line summary).
    pub summary: String,
}

/// Why the last run ended uncleanly, as far as coool can tell.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Reason {
    /// A panic: its one-line summary.
    Panic { summary: String },
    /// The window stopped responding (the app's main thread was stuck) and the app was then ended.
    Hang { summary: String },
    /// No record: killed, force-quit, the system's power, or a crash below Rust.
    Unknown,
}

/// A run that ended uncleanly.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct UncleanEnd {
    pub pid: u32,
    pub version: String,
    pub started_ms: u64,
    /// The last sign of life: its last breadcrumb or record, or when the chat host saw it go.
    pub ended_ms: u64,
    pub reason: Reason,
    /// The record that explains it, if any.
    #[serde(default)]
    pub record: Option<PathBuf>,
    /// It was a safe start itself.
    #[serde(default)]
    pub safe: bool,
}

/// One run in `history.json` (newest last, the last [`KEEP_RUNS`]).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Run {
    pub started_ms: u64,
    pub pid: u32,
    /// None while it runs (or until the next launch looks).
    #[serde(default)]
    pub clean: Option<bool>,
    #[serde(default)]
    pub ended_ms: Option<u64>,
}

pub const KEEP_RUNS: usize = 20;

/// The folder and its files.
#[derive(Clone, Debug)]
pub struct Dir(pub PathBuf);

impl Dir {
    pub fn new(p: impl Into<PathBuf>) -> Self {
        Dir(p.into())
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
    pub fn marker(&self) -> PathBuf {
        self.0.join("running.json")
    }
    pub fn crumbs(&self) -> PathBuf {
        self.0.join("breadcrumbs.log")
    }
    pub fn history(&self) -> PathBuf {
        self.0.join("history.json")
    }
    pub fn relaunches(&self) -> PathBuf {
        self.0.join("relaunches.json")
    }
    pub fn records(&self) -> PathBuf {
        self.0.join("records")
    }

    pub fn ensure(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(self.records())
    }

    pub fn read_marker(&self) -> Option<Marker> {
        serde_json::from_slice(&std::fs::read(self.marker()).ok()?).ok()
    }

    /// Written whole (a temporary file renamed over it), so a reader never sees half of it.
    pub fn write_marker(&self, m: &Marker) -> std::io::Result<()> {
        write_atomic(&self.marker(), serde_json::to_string(m).unwrap_or_default().as_bytes())
    }

    /// The clean quit: the marker goes (only if it is this process's own).
    pub fn remove_marker(&self, pid: u32) {
        if self.read_marker().is_none_or(|m| m.pid == pid) {
            let _ = std::fs::remove_file(self.marker());
        }
    }

    /// One breadcrumb, appended (one `write` of one line).
    pub fn crumb(&self, pid: u32, kind: &str, detail: &str) {
        let detail: String = detail.chars().map(|c| if c.is_control() { ' ' } else { c }).take(200).collect();
        let line = format!("{} {pid} {kind} {}\n", now_ms(), detail.trim());
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.crumbs()) {
            let _ = f.write_all(line.as_bytes());
        }
    }

    pub fn read_crumbs(&self) -> Vec<Crumb> {
        std::fs::read_to_string(self.crumbs()).map(|s| parse_crumbs(&s)).unwrap_or_default()
    }

    /// At launch: only the last [`KEEP_CRUMBS`] stay.
    pub fn trim_crumbs(&self) {
        let Ok(s) = std::fs::read_to_string(self.crumbs()) else { return };
        let lines: Vec<&str> = s.lines().collect();
        if lines.len() > KEEP_CRUMBS {
            let keep = lines[lines.len() - KEEP_CRUMBS..].join("\n") + "\n";
            let _ = write_atomic(&self.crumbs(), keep.as_bytes());
        }
    }

    pub fn read_history(&self) -> Vec<Run> {
        std::fs::read(self.history()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn write_history(&self, runs: &[Run]) {
        let from = runs.len().saturating_sub(KEEP_RUNS);
        let _ = write_atomic(&self.history(), serde_json::to_string(&runs[from..]).unwrap_or_default().as_bytes());
    }

    pub fn read_relaunches(&self) -> Vec<u64> {
        std::fs::read(self.relaunches()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn note_relaunch(&self, ms: u64) {
        let mut r = self.read_relaunches();
        r.push(ms);
        let from = r.len().saturating_sub(10);
        let _ = write_atomic(&self.relaunches(), serde_json::to_string(&r[from..]).unwrap_or_default().as_bytes());
    }

    /// Writes a record (capped, synced to disk before it returns) and keeps only the newest [`KEEP_RECORDS`].
    pub fn write_record(&self, kind: RecordKind, ms: u64, pid: u32, text: &str) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(self.records())?;
        let p = self.records().join(format!("{}-{ms}-{pid}.txt", kind.as_str()));
        let text = cap(text, RECORD_CAP);
        let mut f = std::fs::File::create(&p)?;
        f.write_all(text.as_bytes())?;
        let _ = f.sync_all();
        self.prune_records();
        Ok(p)
    }

    /// Appends to a record (a hang's sample, "recovered"), keeping it under the cap.
    pub fn append_record(&self, path: &Path, text: &str) {
        let have = std::fs::metadata(path).map(|m| m.len() as usize).unwrap_or(0);
        if have >= RECORD_CAP {
            return;
        }
        let text = cap(text, RECORD_CAP - have);
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(path) {
            let _ = f.write_all(text.as_bytes());
            let _ = f.sync_all();
        }
    }

    /// A hang record whose hang ended: renamed to `hangok-…` (it no longer explains an end).
    pub fn mark_recovered(&self, path: &Path, secs: u64) -> Option<PathBuf> {
        self.append_record(path, &format!("\nRecovered: the main thread answered again after {secs} s.\n"));
        let name = path.file_name()?.to_str()?;
        let rest = name.strip_prefix("hang-")?;
        let to = path.with_file_name(format!("hangok-{rest}"));
        std::fs::rename(path, &to).ok()?;
        Some(to)
    }

    /// Newest first.
    pub fn records_list(&self) -> Vec<RecordMeta> {
        let mut out = Vec::new();
        let Ok(rd) = std::fs::read_dir(self.records()) else { return out };
        for e in rd.flatten() {
            let path = e.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
            let Some(stem) = name.strip_suffix(".txt") else { continue };
            let mut it = stem.splitn(3, '-');
            let (Some(k), Some(ms), Some(pid)) = (it.next(), it.next(), it.next()) else { continue };
            let (Some(kind), Ok(ms), Ok(pid)) = (RecordKind::parse(k), ms.parse(), pid.parse()) else { continue };
            let summary = std::fs::read_to_string(&path).ok().and_then(|s| s.lines().next().map(str::to_string)).unwrap_or_default();
            out.push(RecordMeta { path, kind, ms, pid, summary });
        }
        out.sort_by(|a, b| b.ms.cmp(&a.ms));
        out
    }

    fn prune_records(&self) {
        for old in self.records_list().into_iter().skip(KEEP_RECORDS) {
            let _ = std::fs::remove_file(old.path);
        }
    }
}

fn write_atomic(p: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = p.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, p)
}

fn cap(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let note = "\n[cut: the record's limit]\n";
    let mut end = max.saturating_sub(note.len());
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{note}", &s[..end])
}

pub fn parse_crumbs(s: &str) -> Vec<Crumb> {
    s.lines()
        .filter_map(|l| {
            let mut it = l.splitn(4, ' ');
            let ms = it.next()?.parse().ok()?;
            let pid = it.next()?.parse().ok()?;
            let kind = it.next()?.to_string();
            Some(Crumb { ms, pid, kind, detail: it.next().unwrap_or("").to_string() })
        })
        .collect()
}

// ---------------------------------------------------------------- the rules

/// The last run's end, read at launch: None when it quit cleanly (no marker), or when the marker's process still
/// runs (another coool). `pid_alive`: whether the marker's pid is a live process.
pub fn unclean_end(marker: Option<&Marker>, pid_alive: bool, crumbs: &[Crumb], records: &[RecordMeta], noticed_ms: Option<u64>) -> Option<UncleanEnd> {
    let m = marker?;
    if pid_alive {
        return None;
    }
    let mine = |ms: u64, pid: u32| pid == m.pid && ms >= m.started_ms;
    let last_crumb = crumbs.iter().filter(|c| mine(c.ms, c.pid)).map(|c| c.ms).max();
    let own: Vec<&RecordMeta> = records.iter().filter(|r| mine(r.ms, r.pid)).collect();
    let last_record = own.iter().map(|r| r.ms).max();
    let ended_ms = [Some(m.started_ms), last_crumb, last_record, noticed_ms.filter(|n| *n >= m.started_ms)].into_iter().flatten().max().unwrap_or(m.started_ms);
    // The record that explains the end: an unrecovered hang, or a panic nothing happened after (a panic on a
    // command's thread the app went on from is followed by more breadcrumbs).
    let explains = own.iter().find(|r| match r.kind {
        RecordKind::Hang => true,
        RecordKind::Panic => r.summary.contains("thread 'main'") || last_crumb.is_none_or(|c| r.ms + 1000 >= c),
        _ => false,
    });
    let (reason, record) = match explains {
        Some(r) if r.kind == RecordKind::Hang => (Reason::Hang { summary: r.summary.clone() }, Some(r.path.clone())),
        Some(r) => (Reason::Panic { summary: r.summary.clone() }, Some(r.path.clone())),
        None => (Reason::Unknown, None),
    };
    Some(UncleanEnd { pid: m.pid, version: m.version.clone(), started_ms: m.started_ms, ended_ms, reason, record, safe: m.safe })
}

/// The chat host's decision when the app it watches is gone without its clean quit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relaunch {
    Go,
    /// A debug build or a self-test (without the test's own flag).
    NotAllowed,
    /// [`MAX_RELAUNCHES`] already inside [`WINDOW_MS`]: the loop guard.
    TooMany,
}

pub fn relaunch_decision(now: u64, past: &[u64], allowed: bool) -> Relaunch {
    if !allowed {
        return Relaunch::NotAllowed;
    }
    let recent = past.iter().filter(|t| now.saturating_sub(**t) < WINDOW_MS).count();
    if recent >= MAX_RELAUNCHES { Relaunch::TooMany } else { Relaunch::Go }
}

/// Why this launch is a safe start.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SafeWhy {
    /// Shift held at launch, or `--safe-start`.
    Asked,
    /// Two unclean ends in a row within [`WINDOW_MS`].
    TwoUnclean,
    /// The last run ended uncleanly within [`EARLY_MS`] of its launch.
    Early,
}

/// `runs`: past runs, oldest first, with the last one's end already settled (this launch is not among them).
pub fn safe_start(now: u64, runs: &[Run], asked: bool) -> Option<SafeWhy> {
    if asked {
        return Some(SafeWhy::Asked);
    }
    let unclean = |r: &Run| r.clean == Some(false);
    let last = runs.last().filter(|r| unclean(r))?;
    let last_end = last.ended_ms.unwrap_or(last.started_ms);
    if last_end.saturating_sub(last.started_ms) < EARLY_MS && now.saturating_sub(last_end) < WINDOW_MS {
        return Some(SafeWhy::Early);
    }
    let prev = runs.len().checked_sub(2).map(|i| &runs[i]).filter(|r| unclean(r))?;
    let prev_end = prev.ended_ms.unwrap_or(prev.started_ms);
    (now.saturating_sub(prev_end) < WINDOW_MS && now.saturating_sub(last_end) < WINDOW_MS).then_some(SafeWhy::TwoUnclean)
}

/// The history with its last run settled: clean unless `end` says otherwise (matched by start and pid).
pub fn settle(mut runs: Vec<Run>, end: Option<&UncleanEnd>) -> Vec<Run> {
    if let Some(e) = end {
        match runs.iter_mut().rev().find(|r| r.started_ms == e.started_ms && r.pid == e.pid) {
            Some(r) => {
                r.clean = Some(false);
                r.ended_ms = Some(e.ended_ms);
            }
            None => runs.push(Run { started_ms: e.started_ms, pid: e.pid, clean: Some(false), ended_ms: Some(e.ended_ms) }),
        }
    }
    for r in runs.iter_mut() {
        if r.clean.is_none() {
            r.clean = Some(true);
        }
    }
    runs
}

// ---------------------------------------------------------------- records

/// What a record may hold: no home folder (shown as `~`), no long paths (the last two parts stay), nothing shaped
/// like a key or token, no quoted text longer than a few words (a panic message can quote what it was handling).
pub fn redact(s: &str, home: Option<&str>) -> String {
    use std::sync::LazyLock;
    static QUOTED: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r#"`[^`\n]{41,}`|"[^"\n]{41,}"|'[^'\n]{41,}'"#).unwrap());
    static ASSIGN: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)\b(token|secret|password|passwd|api[_-]?key|authorization|bearer|cookie)(\s*[:=]\s*|\s+)(?:bearer\s+|basic\s+)?\S+").unwrap());
    static KEYS: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\b(sk-[A-Za-z0-9_-]{8,}|gh[pousr]_[A-Za-z0-9]{8,}|xox[abprs]-[A-Za-z0-9-]{8,}|AKIA[0-9A-Z]{12,}|eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9._-]+|[A-Za-z0-9+/_=-]{40,})").unwrap());
    static PATH: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(~|/)[^\s:'`()<>,]*(/[^\s:'`()<>,]+){2,}").unwrap());
    let mut s = s.to_string();
    if let Some(h) = home.filter(|h| h.len() > 1) {
        s = s.replace(h, "~");
    }
    let s = QUOTED.replace_all(&s, |c: &regex::Captures| {
        let q = &c[0][..1];
        format!("{q}…({} chars){q}", c[0].chars().count() - 2)
    });
    let s = ASSIGN.replace_all(&s, "$1=[redacted]");
    let s = KEYS.replace_all(&s, "[redacted]");
    let s = PATH.replace_all(&s, |c: &regex::Captures| {
        let parts: Vec<&str> = c[0].rsplitn(3, '/').collect();
        format!("…/{}/{}", parts[1], parts[0])
    });
    s.into_owned()
}

/// A panic's record. The first line is its summary (what Settings shows).
pub fn panic_record(version: &str, thread: &str, message: &str, location: &str, backtrace: &str, crumbs: &[Crumb], home: Option<&str>) -> String {
    let message: String = message.chars().take(2000).collect();
    let first = message.lines().next().unwrap_or("").chars().take(160).collect::<String>();
    let mut out = format!("coool {version} panicked in thread '{thread}' at {location}: {first}\n\n");
    out += &format!("Time: {}\nVersion: {version}\nThread: {thread}\nWhere: {location}\nMessage:\n{message}\n\n", fmt_ms(now_ms()));
    out += &crumbs_text(crumbs);
    out += "\nBacktrace:\n";
    out += backtrace;
    redact(&out, home)
}

/// A hang's record, written as soon as it is seen (a force-quit after it still leaves it).
pub fn hang_record(version: &str, side: &str, secs: u64, crumbs: &[Crumb], home: Option<&str>) -> String {
    let mut out = format!("coool {version} stopped responding: {side} stuck for {secs} s\n\n");
    out += &format!("Time: {}\nVersion: {version}\nStuck: {side}, no answer for {secs} s\n\n", fmt_ms(now_ms()));
    out += &crumbs_text(crumbs);
    redact(&out, home)
}

pub fn crumbs_text(crumbs: &[Crumb]) -> String {
    let mut out = String::from("Last breadcrumbs:\n");
    for c in crumbs.iter().rev().take(15).collect::<Vec<_>>().into_iter().rev() {
        out += &format!("  {} [{}] {} {}\n", fmt_ms(c.ms), c.pid, c.kind, c.detail);
    }
    out
}

/// UTC, to the second (no time zone database needed).
pub fn fmt_ms(ms: u64) -> String {
    let secs = ms / 1000;
    let (days, rem) = (secs / 86400, secs % 86400);
    let (y, m, d) = civil(days as i64);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02} UTC", rem / 3600, rem % 3600 / 60, rem % 60)
}

fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + if m <= 2 { 1 } else { 0 }, m, d)
}

/// From `/usr/bin/sample`'s output: the main thread's call graph only (the rest names every loaded library).
pub fn sample_main_thread(sample: &str) -> String {
    let Some(start) = sample.find("Call graph:") else { return String::new() };
    let body = &sample[start..];
    let mut out = String::new();
    let mut in_main = false;
    for line in body.lines().skip(1) {
        let t = line.trim_start();
        if line.starts_with("    ") && !line.starts_with("     ") && t.contains("Thread_") {
            if in_main {
                break;
            }
            in_main = t.contains("main-thread") || t.contains("DispatchQueue_1:");
        }
        if t.starts_with("Total number in stack") || (line.trim().is_empty() && in_main) {
            break;
        }
        if in_main {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Relaunches in the chat host: the bundle (with `open`, in the background when the app wasn't frontmost) or, for
/// a bare executable (a self-test's copy), the executable itself, detached.
pub fn relaunch_command(exe: &Path, front: bool) -> std::process::Command {
    let bundle = exe.ancestors().nth(3).filter(|b| b.extension().is_some_and(|e| e == "app") && exe.parent().is_some_and(|p| p.ends_with("Contents/MacOS")));
    match bundle {
        Some(b) => {
            let mut c = std::process::Command::new("/usr/bin/open");
            if !front {
                c.arg("-g");
            }
            c.arg(b).arg("--args").arg(RELAUNCHED_ARG);
            c
        }
        None => {
            let mut c = std::process::Command::new(exe);
            c.arg(RELAUNCHED_ARG);
            c
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("coool-life-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let d = Dir::new(d);
        d.ensure().unwrap();
        d
    }

    fn marker(pid: u32, started: u64) -> Marker {
        Marker { pid, started_ms: started, version: "0.9.0".into(), front: true, safe: false }
    }

    fn crumb(ms: u64, pid: u32, kind: &str) -> Crumb {
        Crumb { ms, pid, kind: kind.into(), detail: String::new() }
    }

    fn rec(kind: RecordKind, ms: u64, pid: u32, summary: &str) -> RecordMeta {
        RecordMeta { path: PathBuf::from(format!("/x/{}-{ms}-{pid}.txt", kind.as_str())), kind, ms, pid, summary: summary.into() }
    }

    #[test]
    fn no_marker_is_a_clean_end_and_a_live_pid_is_another_coool() {
        assert_eq!(unclean_end(None, false, &[], &[], None), None);
        assert_eq!(unclean_end(Some(&marker(7, 1000)), true, &[], &[], None), None);
    }

    #[test]
    fn a_marker_left_behind_is_an_unclean_end_with_its_last_sign_of_life() {
        let m = marker(7, 1000);
        let crumbs = [crumb(500, 7, "launch"), crumb(1000, 7, "launch"), crumb(4000, 7, "window-shown"), crumb(9000, 8, "launch")];
        let e = unclean_end(Some(&m), false, &crumbs, &[], None).unwrap();
        assert_eq!((e.ended_ms, &e.reason, e.record.is_none()), (4000, &Reason::Unknown, true));
        // The chat host saw it go later than its last breadcrumb.
        assert_eq!(unclean_end(Some(&m), false, &crumbs, &[], Some(6000)).unwrap().ended_ms, 6000);
        // An earlier run's crumbs and records don't count.
        let old = [rec(RecordKind::Panic, 900, 7, "old")];
        assert_eq!(unclean_end(Some(&m), false, &crumbs, &old, None).unwrap().reason, Reason::Unknown);
    }

    #[test]
    fn a_hang_or_a_final_panic_explains_the_end_but_a_panic_the_app_went_on_from_does_not() {
        let m = marker(7, 1000);
        let crumbs = [crumb(1000, 7, "launch"), crumb(8000, 7, "quit-requested")];
        let hang = [rec(RecordKind::Hang, 5000, 7, "coool stopped responding: main thread stuck for 10 s")];
        assert!(matches!(unclean_end(Some(&m), false, &crumbs, &hang, None).unwrap().reason, Reason::Hang { .. }));
        let recovered = [rec(RecordKind::HangOk, 5000, 7, "x")];
        assert_eq!(unclean_end(Some(&m), false, &crumbs, &recovered, None).unwrap().reason, Reason::Unknown);
        let early_panic = [rec(RecordKind::Panic, 3000, 7, "coool panicked in thread 'tokio-runtime-worker'")];
        assert_eq!(unclean_end(Some(&m), false, &crumbs, &early_panic, None).unwrap().reason, Reason::Unknown);
        let last_panic = [rec(RecordKind::Panic, 7900, 7, "coool panicked in thread 'pump'")];
        assert!(matches!(unclean_end(Some(&m), false, &crumbs, &last_panic, None).unwrap().reason, Reason::Panic { .. }));
        let main_panic = [rec(RecordKind::Panic, 3000, 7, "coool 0.9.0 panicked in thread 'main' at x")];
        assert!(matches!(unclean_end(Some(&m), false, &crumbs, &main_panic, None).unwrap().reason, Reason::Panic { .. }));
    }

    #[test]
    fn the_loop_guard_allows_two_relaunches_in_ten_minutes() {
        let now = 100 * 60_000;
        assert_eq!(relaunch_decision(now, &[], true), Relaunch::Go);
        assert_eq!(relaunch_decision(now, &[], false), Relaunch::NotAllowed);
        assert_eq!(relaunch_decision(now, &[now - 60_000], true), Relaunch::Go);
        assert_eq!(relaunch_decision(now, &[now - 120_000, now - 60_000], true), Relaunch::TooMany);
        assert_eq!(relaunch_decision(now, &[now - 11 * 60_000, now - 60_000], true), Relaunch::Go, "one is outside the window");
    }

    fn run(start: u64, end: u64, clean: bool) -> Run {
        Run { started_ms: start, pid: 1, clean: Some(clean), ended_ms: Some(end) }
    }

    #[test]
    fn safe_start_after_two_unclean_ends_in_a_row_or_an_early_one() {
        let now = 100 * 60_000;
        assert_eq!(safe_start(now, &[], true), Some(SafeWhy::Asked));
        assert_eq!(safe_start(now, &[], false), None);
        let long = 5 * 60_000;
        assert_eq!(safe_start(now, &[run(now - long - 60_000, now - 60_000, false)], false), None, "one unclean end");
        assert_eq!(safe_start(now, &[run(now - 9 * 60_000, now - 8 * 60_000, false), run(now - 3 * 60_000, now - 60_000, false)], false), Some(SafeWhy::TwoUnclean));
        assert_eq!(safe_start(now, &[run(now - 30 * 60_000, now - 20 * 60_000, false), run(now - 3 * 60_000, now - 60_000, false)], false), None, "the first is too long ago");
        assert_eq!(safe_start(now, &[run(now - 9 * 60_000, now - 8 * 60_000, false), run(now - 3 * 60_000, now - 60_000, true)], false), None, "the last quit cleanly");
        assert_eq!(safe_start(now, &[run(now - 9 * 60_000, now - 8 * 60_000, true), run(now - 3 * 60_000, now - 60_000, false)], false), None, "not in a row");
        assert_eq!(safe_start(now, &[run(now - 70_000, now - 60_000, false)], false), Some(SafeWhy::Early), "ended 10 s after its launch");
        assert_eq!(safe_start(now, &[run(now - 40 * 60_000, now - 40 * 60_000 + 5000, false)], false), None, "an early end long ago");
    }

    #[test]
    fn settle_marks_the_last_run() {
        let runs = vec![Run { started_ms: 1, pid: 5, clean: Some(true), ended_ms: None }, Run { started_ms: 10, pid: 6, clean: None, ended_ms: None }];
        assert_eq!(settle(runs.clone(), None)[1].clean, Some(true));
        let e = UncleanEnd { pid: 6, version: "x".into(), started_ms: 10, ended_ms: 20, reason: Reason::Unknown, record: None, safe: false };
        let s = settle(runs, Some(&e));
        assert_eq!((s[1].clean, s[1].ended_ms), (Some(false), Some(20)));
    }

    #[test]
    fn marker_crumbs_history_and_relaunches_on_disk() {
        let d = tmp("files");
        assert_eq!(d.read_marker(), None);
        d.write_marker(&marker(42, 7)).unwrap();
        assert_eq!(d.read_marker().unwrap().pid, 42);
        d.remove_marker(43);
        assert!(d.read_marker().is_some(), "another process's marker stays");
        d.remove_marker(42);
        assert_eq!(d.read_marker(), None);
        for i in 0..(KEEP_CRUMBS + 5) {
            d.crumb(1, "launch", &format!("n{i}\nsecond line"));
        }
        d.trim_crumbs();
        let c = d.read_crumbs();
        assert_eq!(c.len(), KEEP_CRUMBS);
        assert_eq!((c[0].pid, c[0].kind.as_str(), c.last().unwrap().detail.as_str()), (1, "launch", &*format!("n{} second line", KEEP_CRUMBS + 4)));
        d.note_relaunch(5);
        d.note_relaunch(6);
        assert_eq!(d.read_relaunches(), vec![5, 6]);
        d.write_history(&[Run { started_ms: 1, pid: 2, clean: None, ended_ms: None }]);
        assert_eq!(d.read_history().len(), 1);
        let _ = std::fs::remove_dir_all(d.path());
    }

    #[test]
    fn records_are_capped_pruned_listed_and_marked_recovered() {
        let d = tmp("records");
        for i in 0..(KEEP_RECORDS as u64 + 3) {
            d.write_record(RecordKind::Panic, 1000 + i, 9, &format!("summary {i}\nrest")).unwrap();
        }
        let l = d.records_list();
        assert_eq!(l.len(), KEEP_RECORDS);
        assert_eq!((l[0].ms, l[0].summary.as_str()), (1000 + KEEP_RECORDS as u64 + 2, &*format!("summary {}", KEEP_RECORDS + 2)));
        let big = "x".repeat(RECORD_CAP * 2);
        let p = d.write_record(RecordKind::Hang, 5000, 9, &big).unwrap();
        assert!(std::fs::metadata(&p).unwrap().len() as usize <= RECORD_CAP);
        d.append_record(&p, "more");
        assert!(std::fs::metadata(&p).unwrap().len() as usize <= RECORD_CAP);
        let p = d.write_record(RecordKind::Hang, 6000, 9, "hang\n").unwrap();
        let ok = d.mark_recovered(&p, 12).unwrap();
        assert!(ok.file_name().unwrap().to_str().unwrap().starts_with("hangok-6000-9"));
        assert!(std::fs::read_to_string(ok).unwrap().contains("after 12 s"));
        let _ = std::fs::remove_dir_all(d.path());
    }

    #[test]
    fn redaction_keeps_no_home_paths_keys_or_quoted_text() {
        let home = "/Users/someone";
        let s = "at /Users/someone/code/secret-project/src/main.rs:12:5\n\
                 key sk-ant-api03-abcdefghijklmnop and ghp_abcdefghijklmnopqrstu\n\
                 token=abc123 Authorization: Bearer xyz\n\
                 byte index 5 is not a char boundary of `the person's chat message that goes on and on for a while`\n\
                 hash 0123456789abcdef0123456789abcdef0123456789abcdef\n\
                 /rustc/abcdef/library/std/src/panicking.rs:100\n\
                 short `ok` stays";
        let r = redact(s, Some(home));
        assert!(!r.contains("someone") && !r.contains("secret-project"), "{r}");
        assert!(r.contains("…/src/main.rs:12:5"), "{r}");
        assert!(!r.contains("sk-ant") && !r.contains("ghp_") && !r.contains("abc123") && !r.contains("xyz"), "{r}");
        assert!(!r.contains("chat message") && r.contains("chars)`"), "{r}");
        assert!(!r.contains("0123456789abcdef0123"), "{r}");
        assert!(r.contains("…/src/panicking.rs:100"), "{r}");
        assert!(r.contains("short `ok` stays"), "{r}");
    }

    #[test]
    fn a_panic_record_has_its_summary_first_and_is_redacted() {
        let crumbs = [crumb(1000, 7, "launch")];
        let r = panic_record("0.9.0", "main", "boom at /Users/someone/x/y/z.rs", "src/lib.rs:1:1", "0: frame\n1: frame", &crumbs, Some("/Users/someone"));
        let first = r.lines().next().unwrap();
        assert!(first.starts_with("coool 0.9.0 panicked in thread 'main' at src/lib.rs:1:1: boom"), "{first}");
        assert!(r.contains("Backtrace:\n0: frame") && r.contains("launch") && !r.contains("someone"), "{r}");
    }

    #[test]
    fn fmt_ms_is_utc() {
        assert_eq!(fmt_ms(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(fmt_ms(1_796_947_200_000 + 3_723_000), "2026-12-11 01:02:03 UTC");
    }

    #[test]
    fn the_sample_keeps_only_the_main_thread() {
        let s = "Analysis of sampling coool (pid 1)\nBinary Images: /Users/x/lib.dylib\nCall graph:\n    800 Thread_123   DispatchQueue_1: com.apple.main-thread  (serial)\n    + 800 start  (in dyld)\n    +   800 main  (in coool)\n    200 Thread_456: tokio\n    + 200 park\n\nTotal number in stack (recursive counted multiple times):\n";
        let m = sample_main_thread(s);
        assert!(m.contains("main  (in coool)") && !m.contains("tokio") && !m.contains("dylib"), "{m}");
    }

    #[test]
    fn relaunch_opens_a_bundle_in_the_background_unless_it_was_front() {
        let c = relaunch_command(Path::new("/Applications/coool.app/Contents/MacOS/coool"), false);
        let args: Vec<_> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!((c.get_program().to_str().unwrap(), args), ("/usr/bin/open", vec!["-g".into(), "/Applications/coool.app".into(), "--args".into(), RELAUNCHED_ARG.into()]));
        let c = relaunch_command(Path::new("/Applications/coool.app/Contents/MacOS/coool"), true);
        assert!(!c.get_args().any(|a| a == "-g"));
        let c = relaunch_command(Path::new("/tmp/coool-host-x/app/coool-e2e"), true);
        assert_eq!(c.get_program().to_str().unwrap(), "/tmp/coool-host-x/app/coool-e2e");
    }
}
