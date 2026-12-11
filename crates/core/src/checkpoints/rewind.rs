//! Rewind (APP_SPEC "Checkpoints and rewind"): putting a chat's folder back to a checkpoint, file by file, and the
//! files a turn's commands changed that the transcript doesn't record.
//!
//! A rewind never resets, checks out, cleans or stashes: it writes back only the paths that differ between the
//! target snapshot and now (each one atomically, inside the chat's folder, through git's checkout filters), moves to
//! the Trash only files a later snapshot has and the target provably didn't (made after it), and leaves ignored
//! files, links, submodules, other repositories, names that aren't UTF-8 and files too large for a snapshot alone.
//!
//! **What was confirmed is what runs.** [`plan`] gives a token ([`plan_token`]); [`apply`] plans again from a fresh
//! snapshot and does nothing unless the token is the same (else it hands back the new plan to confirm). Each path is
//! touched only while it still holds what the plan saw ([`Step`]): a file saved meanwhile is left.
//!
//! **Undo.** The caller snapshots the folder first (kind `rewind`) and records the paths it is about to change before
//! the first one is touched. [`undo`] puts back only those paths, each only while it still holds what the rewind
//! left there; a path changed since is left and named.

use super::{Delta, GitErr, Kind, Repo, Snap, blob, covered, diff_trees, entries, git, list, match_turns, omitted_of, repo_of, tree_of};
use crate::changes::{self, FileChange, HunkView, RewoundPath, Trash, diff};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// One path in a rewind.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlanFile {
    /// Relative to the chat's folder.
    pub rel: String,
    /// From the repository's top (as git names it).
    pub git_path: String,
    /// "restore" (back to how it was), "recreate" (deleted since), "delete" (made after the checkpoint: to the
    /// Trash), "leave" (left as it is: see `why`).
    pub action: &'static str,
    /// Lines the file gains and loses going back.
    pub added: usize,
    pub removed: usize,
    pub binary: bool,
    /// It changed outside the chat's turns since then (by the person, another tool, a branch switch).
    pub outside: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Its (mode, blob) in the now-snapshot (None: not there): what the path must still hold when it is touched.
    #[serde(skip)]
    pub now_id: Option<(String, String)>,
}

/// What to do with a path, before looking at its content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Write,
    Delete,
    Leave(String),
}

const LINK: &str = "120000";
const SUBMODULE: &str = "160000";

/// Whether a path that is in the now-snapshot and not in the target was there at the target's time: `Some(false)`
/// it provably wasn't (the target's checkpoint lists what it left out, and this isn't in it), `Some(true)` it may
/// have been (ignored or too large then), None the target's checkpoint can't tell (from an older coool).
pub type ThereThen = Option<bool>;

/// The rule for each path that differs between the target (`then`) and now. `later`: paths some snapshot after
/// the target has and the target doesn't. `then_mode` / `now_mode`: the path's mode in each snapshot. `on_disk`: the
/// path exists in the folder now (a path missing from the now-snapshot but on disk is ignored or too large).
/// `there_then`: for a path the target doesn't have (see [`ThereThen`]).
pub fn decide(d: &Delta, later: &HashSet<String>, then_mode: Option<&str>, now_mode: Option<&str>, on_disk: bool, there_then: ThereThen) -> Act {
    if d.status == '?' {
        return Act::Leave("its name isn't plain text (UTF-8), so coool can't be sure which file it is: left alone".into());
    }
    if then_mode == Some(LINK) || now_mode == Some(LINK) {
        return Act::Leave("a symbolic link: coool doesn't write or remove links".into());
    }
    if then_mode == Some(SUBMODULE) || now_mode == Some(SUBMODULE) {
        return Act::Leave("a submodule: coool leaves it to git".into());
    }
    match d.status {
        'A' => {
            if !later.contains(&d.path) {
                return Act::Leave("made after the last checkpoint, not during the turns being rewound".into());
            }
            match there_then {
                Some(false) => Act::Delete,
                Some(true) => Act::Leave("it was already there then, but ignored by git or too large for the checkpoint: left alone".into()),
                None => Act::Leave("coool can't tell whether it was already there then (that checkpoint is from an older coool): left alone".into()),
            }
        }
        'D' if on_disk => Act::Leave("it is there now but ignored by git or too large for a checkpoint".into()),
        'D' | 'M' => Act::Write,
        _ => Act::Leave("its type changed (a file and a link): left alone".into()),
    }
}

/// Paths (from the top) present in any of `later` and not in `then`.
fn later_created(repo: &Repo, then: &str, later: &[&str]) -> HashSet<String> {
    let mut seen = HashSet::new();
    let mut out = HashSet::new();
    for t in later {
        if !seen.insert(*t) {
            continue;
        }
        for d in diff_trees(repo, then, t).unwrap_or_default() {
            if d.status == 'A' {
                out.insert(d.path);
            }
        }
    }
    out
}

fn rel_to(repo: &Repo, git_path: &str) -> String {
    if repo.rel.is_empty() {
        git_path.to_string()
    } else {
        git_path.strip_prefix(&format!("{}/", repo.rel)).unwrap_or(git_path).to_string()
    }
}

/// `git_path` is inside another git repository (a nested clone, a submodule's folder) or is one.
fn in_other_repo(repo: &Repo, git_path: &str) -> bool {
    let mut p = repo.top.clone();
    for c in Path::new(git_path).components() {
        p.push(c);
        if std::fs::symlink_metadata(p.join(".git")).is_ok() {
            return true;
        }
    }
    false
}

/// The plan of a rewind to the checkpoint `then` (a commit; its tree and what it left out are read from it), from
/// the folder as `now_tree` has it. `later`: trees of every snapshot after `then` (the now-snapshot not included).
/// `outside`: pairs of trees between which only something outside the chat's turns ran (a turn's end and the next
/// turn's start; the last snapshot and now).
pub fn plan(repo: &Repo, then: &str, now_tree: &str, later: &[&str], outside: &[(&str, &str)]) -> Result<Vec<PlanFile>, GitErr> {
    let then_tree = tree_of(repo, then).ok_or_else(|| GitErr::Failed("that checkpoint isn't in the repository any more".into()))?;
    let then_tree = then_tree.as_str();
    let deltas = diff_trees(repo, then_tree, now_tree)?;
    if deltas.is_empty() {
        return Ok(Vec::new());
    }
    let omitted = omitted_of(repo, then);
    let created = later_created(repo, then_tree, later);
    let mut out_set = HashSet::new();
    for (a, b) in outside {
        for d in diff_trees(repo, a, b).unwrap_or_default() {
            if d.status != '?' {
                out_set.insert(d.path);
            }
        }
    }
    let paths: Vec<&str> = deltas.iter().filter(|d| d.status != '?').map(|d| d.path.as_str()).collect();
    let then_modes = entries(repo, then_tree, &paths);
    let now_modes = entries(repo, now_tree, &paths);
    let mut files = Vec::new();
    for d in &deltas {
        let abs = repo.abs(&d.path);
        let good = d.status != '?';
        let on_disk = good && std::fs::symlink_metadata(&abs).is_ok();
        let there_then = omitted.as_ref().map(|o| covered(o, &d.path));
        let then_mode = then_modes.get(&d.path).filter(|_| good).map(|(m, _)| m.as_str());
        let now_mode = now_modes.get(&d.path).filter(|_| good).map(|(m, _)| m.as_str());
        let mut act = decide(d, &created, then_mode, now_mode, on_disk, there_then);
        if !matches!(act, Act::Leave(_)) && in_other_repo(repo, &d.path) {
            act = Act::Leave("it is inside another git repository: coool leaves it to git".into());
        }
        if !matches!(act, Act::Leave(_)) && std::fs::symlink_metadata(&abs).is_ok_and(|m| m.is_dir()) {
            act = Act::Leave("it is a folder now: left alone".into());
        }
        if matches!(act, Act::Write)
            && let Some(f) = missing_filter(repo, &d.path)
        {
            act = Act::Leave(format!("git checks it out through its “{f}” filter, which isn't set up here, so coool can't write it back as git would"));
        }
        let now = if on_disk && std::fs::symlink_metadata(&abs).is_ok_and(|m| m.is_file()) { std::fs::read(&abs).ok() } else { None };
        let (mut added, mut removed, mut binary) = (0, 0, false);
        if !matches!(act, Act::Leave(_)) {
            let was = if matches!(act, Act::Delete) { None } else { then_modes.get(&d.path).and_then(|(_, id)| checkout_bytes(repo, &d.path, id).ok()) };
            let a = now.clone().unwrap_or_default();
            let b = was.unwrap_or_default();
            binary = diff::is_binary(&a) || diff::is_binary(&b);
            if !binary {
                let (sa, sb) = (String::from_utf8_lossy(&a), String::from_utf8_lossy(&b));
                if !diff::too_large(&sa) && !diff::too_large(&sb) {
                    (added, removed) = diff::counts(&sa, &sb);
                }
            }
        }
        let (action, why) = match act {
            Act::Write if d.status == 'D' => ("recreate", None),
            Act::Write => ("restore", None),
            Act::Delete => ("delete", None),
            Act::Leave(w) => ("leave", Some(w)),
        };
        let now_id = now_modes.get(&d.path).filter(|_| good).cloned();
        files.push(PlanFile { rel: rel_to(repo, &d.path), git_path: d.path.clone(), action, added, removed, binary, outside: good && out_set.contains(&d.path), why, now_id });
    }
    files.sort_by(|a, b| (a.action == "leave").cmp(&(b.action == "leave")).then(a.rel.cmp(&b.rel)));
    Ok(files)
}

/// What a confirmation agreed to: the target and, per path, what is done to it and what it holds now (a path left
/// alone only by name). Two plans with the same token do the same thing to the same contents.
pub fn plan_token(then: &str, files: &[PlanFile]) -> String {
    let mut lines: Vec<String> = files
        .iter()
        .map(|f| if f.action == "leave" { format!("leave\t{}", f.git_path) } else { format!("{}\t{}\t{}", f.action, f.git_path, f.now_id.as_ref().map_or("-".to_string(), |(m, id)| format!("{m} {id}"))) })
        .collect();
    lines.sort();
    // FNV-1a, 64 bits, over the target and the lines.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in then.bytes().chain(std::iter::once(0)).chain(lines.join("\n").into_bytes()) {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}-{}", files.len())
}

/// The filter (git's `filter` attribute) `git_path` is checked out through when that filter isn't set up here (no
/// `smudge` or `process` command): such a path can't be written back as git would.
fn missing_filter(repo: &Repo, git_path: &str) -> Option<String> {
    let o = git(&repo.top, &["check-attr", "-z", "filter", "--", git_path], &[], None, soon()).ok()?;
    let parts: Vec<&[u8]> = o.split(|&b| b == 0).collect();
    let v = std::str::from_utf8(parts.get(2)?).ok()?;
    if matches!(v, "unspecified" | "unset" | "set" | "") {
        return None;
    }
    let has = |k: &str| git(&repo.top, &["config", "--get", &format!("filter.{v}.{k}")], &[], None, soon()).is_ok_and(|o| !o.trim_ascii().is_empty());
    (!has("smudge") && !has("process")).then(|| v.to_string())
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(30)
}

/// Blob `id` as git would check it out at `git_path` (smudge and process filters, line endings, working-tree
/// encoding), never the stored bytes.
pub fn checkout_bytes(repo: &Repo, git_path: &str, id: &str) -> Result<Vec<u8>, String> {
    git(&repo.top, &["cat-file", "--filters", &format!("--path={git_path}"), id], &[], None, soon()).map_err(|e| format!("git couldn't check it out from the checkpoint ({e})"))
}

/// What a path holds on disk, as git would record it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Disk {
    Absent,
    /// A regular file: its blob id (through git's clean filters, as `git add` would make it) and whether it is
    /// executable.
    File(String, bool),
    /// A folder, a link or anything else: never touched.
    Other,
}

fn disk(repo: &Repo, git_path: &str) -> Disk {
    match std::fs::symlink_metadata(repo.abs(git_path)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Disk::Absent,
        Ok(m) if m.file_type().is_file() => match git(&repo.top, &["hash-object", "--", git_path], &[], None, soon()) {
            Ok(o) => Disk::File(String::from_utf8_lossy(&o).trim().to_string(), std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0),
            Err(_) => Disk::Other,
        },
        _ => Disk::Other,
    }
}

/// What became of one path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Written back or moved to the Trash.
    Done,
    /// It already holds what it would be set to.
    Already,
    /// Left as it is, and why (it changed meanwhile, a link, another repository…).
    Left(String),
    /// Trying failed.
    Failed(String),
}

/// Sets `git_path` to `to` ((mode, blob) or None: to the Trash), only while it holds `expect` (likewise; None:
/// absent). `changed`: what to say when it holds something else.
fn step(repo: &Repo, root: &Path, git_path: &str, expect: Option<&(String, String)>, to: Option<&(String, String)>, changed: &str, trash: Trash) -> Step {
    if to.is_some_and(|(m, _)| m == LINK || m == SUBMODULE) {
        return Step::Left("a link or a submodule: coool leaves it to git".into());
    }
    if in_other_repo(repo, git_path) {
        return Step::Left("it is inside another git repository: coool leaves it to git".into());
    }
    let cur = disk(repo, git_path);
    if cur == Disk::Other {
        return Step::Left("it is a folder or a link now: left alone".into());
    }
    let holds = |want: Option<&(String, String)>| match (&cur, want) {
        (Disk::Absent, None) => true,
        (Disk::File(id, exec), Some((m, w))) => id == w && *exec == (m == "100755"),
        _ => false,
    };
    if holds(to) {
        return Step::Already;
    }
    if !holds(expect) {
        return Step::Left(changed.to_string());
    }
    let abs = repo.abs(git_path);
    let p = match changes::safe_target(root, &abs) {
        Ok(p) => p,
        Err(e) => return Step::Left(format!("{e:#}")),
    };
    match to {
        Some((mode, id)) => {
            if let Some(f) = missing_filter(repo, git_path) {
                return Step::Left(format!("git checks it out through its “{f}” filter, which isn't set up here, so coool can't write it back as git would"));
            }
            let bytes = match checkout_bytes(repo, git_path, id) {
                Ok(b) => b,
                Err(e) => return Step::Failed(e),
            };
            if let Some(d) = p.parent()
                && let Err(e) = std::fs::create_dir_all(d)
            {
                return Step::Failed(e.to_string());
            }
            if let Err(e) = changes::write_atomic(&p, &bytes) {
                return Step::Failed(format!("{e:#}"));
            }
            use std::os::unix::fs::PermissionsExt;
            let exec = mode == "100755";
            if let Ok(m) = std::fs::metadata(&p) {
                let had = m.permissions().mode() & 0o111 != 0;
                if had != exec {
                    let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(if exec { 0o755 } else { 0o644 }));
                }
            }
            Step::Done
        }
        None => match trash(&p) {
            Ok(()) => Step::Done,
            Err(e) => Step::Failed(format!("{e:#}")),
        },
    }
}

/// What a restore (or an Undo) did.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Restored {
    /// Written back (relative to the chat's folder).
    pub written: Vec<String>,
    /// Moved to the Trash.
    pub trashed: Vec<String>,
    /// Left as they are, and why (changed meanwhile, a link, another repository…).
    pub refused: Vec<(String, String)>,
    /// Tried and failed, and why.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<(String, String)>,
    /// Already as they would be set (nothing to do).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub already: Vec<String>,
}

impl Restored {
    fn add(&mut self, rel: String, trashed: bool, s: Step) {
        match s {
            Step::Done if trashed => self.trashed.push(rel),
            Step::Done => self.written.push(rel),
            Step::Already => self.already.push(rel),
            Step::Left(w) => self.refused.push((rel, w)),
            Step::Failed(e) => self.failed.push((rel, e)),
        }
    }
    /// Everything not done, with why.
    pub fn not_done(&self) -> usize {
        self.refused.len() + self.failed.len()
    }
}

/// Carries out `files` (from [`plan`]) against the target tree `then`: writes and Trash only, inside `root`, each
/// path only while it still holds what the plan saw.
pub fn restore(repo: &Repo, root: &Path, then: &str, files: &[PlanFile], trash: Trash) -> Restored {
    let mut r = Restored::default();
    let wanted: Vec<&str> = files.iter().filter(|f| matches!(f.action, "restore" | "recreate")).map(|f| f.git_path.as_str()).collect();
    let modes = entries(repo, then, &wanted);
    for f in files {
        let to = match f.action {
            "restore" | "recreate" => match modes.get(&f.git_path) {
                Some(m) => Some(m),
                None => {
                    r.failed.push((f.rel.clone(), "it isn't in the checkpoint".into()));
                    continue;
                }
            },
            "delete" => None,
            _ => continue,
        };
        let s = step(repo, root, &f.git_path, f.now_id.as_ref(), to, "it changed while the rewind was running, so it was left as it is", trash);
        r.add(f.rel.clone(), to.is_none(), s);
    }
    r
}

/// The paths a rewind sets out to change (recorded before the first is touched).
pub fn to_record(files: &[PlanFile]) -> Vec<RewoundPath> {
    files
        .iter()
        .filter(|f| f.action != "leave")
        .map(|f| RewoundPath { path: f.git_path.clone(), action: if f.action == "delete" { "trash".into() } else { "write".into() } })
        .collect()
}

/// What [`apply`] did.
#[derive(Debug)]
pub enum Applying {
    /// The folder changed since the plan was confirmed: nothing was touched; this is the plan now.
    Changed(Vec<PlanFile>),
    Done(Restored),
}

/// Rewinds to `then` (a checkpoint commit) the plan the person confirmed (`token`, from [`plan_token`]), from the
/// fresh snapshot `now` (not recorded yet). If planning again from `now` gives another plan, nothing is touched and
/// the new plan comes back. Else `before_touch` runs with the plan (it records `now` and the operation: an Err stops
/// here), then the files.
#[allow(clippy::too_many_arguments)]
pub fn apply(repo: &Repo, root: &Path, then: &str, now: &Snap, later: &[&str], outside: &[(&str, &str)], token: Option<&str>, before_touch: &mut dyn FnMut(&[PlanFile]) -> Result<(), String>, trash: Trash) -> Result<Applying, String> {
    let files = plan(repo, then, &now.tree, later, outside).map_err(|e| e.to_string())?;
    if token != Some(plan_token(then, &files).as_str()) {
        return Ok(Applying::Changed(files));
    }
    before_touch(&files)?;
    let then_tree = tree_of(repo, then).ok_or("that checkpoint isn't in the repository any more")?;
    Ok(Applying::Done(restore(repo, root, &then_tree, &files, trash)))
}

/// "Undo rewind": the paths a rewind changed (`paths`; None for a record from an older coool: every path that
/// differs between the two snapshots) back to how they were in `before` (the snapshot right before it), each only
/// while it still holds what the rewind left there (its content in `target`, or absent). A path changed since is
/// left and named in `refused`; one already as it was is in `already` (a rewind that stopped part way).
pub fn undo(repo: &Repo, root: &Path, before: &str, target: &str, paths: Option<&[RewoundPath]>, trash: Trash) -> Restored {
    let derived: Vec<RewoundPath>;
    let paths = if let Some(p) = paths {
        p
    } else {
        derived = diff_trees(repo, target, before)
            .unwrap_or_default()
            .into_iter()
            .filter(|d| d.status != '?')
            .map(|d| RewoundPath { action: if d.status == 'A' { "trash".into() } else { "write".into() }, path: d.path })
            .collect();
        &derived
    };
    let names: Vec<&str> = paths.iter().map(|p| p.path.as_str()).collect();
    let (was, left) = (entries(repo, before, &names), entries(repo, target, &names));
    let mut r = Restored::default();
    for p in paths {
        let rel = rel_to(repo, &p.path);
        if left.get(&p.path).is_some_and(|(m, _)| m == LINK || m == SUBMODULE) {
            r.refused.push((rel, "a link or a submodule: coool leaves it to git".into()));
            continue;
        }
        let to = was.get(&p.path);
        let s = step(repo, root, &p.path, left.get(&p.path), to, "it changed after the rewind, so it was left as it is", trash);
        r.add(rel, to.is_none(), s);
    }
    r
}

// ------------------------------------------------------------------------------------------------ turn snapshots

/// The snapshot to go back to for "before turn `n`" (1-based) and the snapshots after it; Err: why there is none
/// (said in the confirmation).
pub fn target_for(turns: &[u64], snaps: &[Snap], n: usize) -> Result<(Snap, Vec<Snap>), String> {
    let m = match_turns(turns, snaps);
    let ts = n.checked_sub(1).and_then(|i| m.get(i)).cloned().unwrap_or_default();
    let Some(t) = ts.start else {
        return Err(if ts.late {
            "coool's checkpoint for the start of this turn was finished only after the agent had begun working, so it can't tell how the files were before it. The files can't be rewound to before this turn.".into()
        } else {
            "coool has no checkpoint from the start of this turn (checkpoints are kept from coool 0.7.2 on, for the last 50 turns), so it can't tell how the files were before it.".into()
        });
    };
    let later = snaps.iter().filter(|s| s.ts > t.ts).cloned().collect();
    Ok((t, later))
}

/// Pairs of snapshots between which no turn of the chat ran after `from` (a turn's end and the next one's start),
/// as trees; the newest snapshot pairs with `now_tree`.
pub fn outside_pairs(turns: &[u64], snaps: &[Snap], from: u64, now_tree: &str) -> Vec<(String, String)> {
    let m = match_turns(turns, snaps);
    let mut v = Vec::new();
    for w in m.windows(2) {
        if let (Some(e), Some(s)) = (&w[0].end, &w[1].start)
            && e.ts >= from
            && e.tree != s.tree
        {
            v.push((e.tree.clone(), s.tree.clone()));
        }
    }
    if let Some(last) = snaps.iter().filter(|s| s.kind == Kind::End && s.ts >= from).next_back()
        && snaps.iter().filter(|s| s.kind != Kind::Rewind).next_back().is_some_and(|s| s.ts == last.ts)
        && last.tree != now_tree
    {
        v.push((last.tree.clone(), now_tree.to_string()));
    }
    v
}

// ------------------------------------------------------------------------------------------------ commands' changes

/// Files that differ between turn `t`'s (1-based) start and end snapshots but that no edit the transcript recorded
/// explains (`edited`: the resolved paths the turn's edits touched): what its commands changed. Paths that only
/// changed because HEAD moved (a branch switch or a pull: the file is the old HEAD's before and the new HEAD's after)
/// are left out.
pub fn command_changes(root: &Path, key: &str, turns: &[u64], t: usize, edited: &HashSet<PathBuf>) -> Vec<(FileChange, Option<Vec<u8>>)> {
    let Some(repo) = repo_of(root) else { return Vec::new() };
    let snaps = list(root, key);
    let m = match_turns(turns, &snaps);
    let Some(ts) = t.checked_sub(1).and_then(|i| m.get(i)) else { return Vec::new() };
    let (Some(s), Some(e)) = (&ts.start, &ts.end) else { return Vec::new() };
    let deltas = cached_diff(&repo, &s.tree, &e.tree);
    if deltas.is_empty() {
        return Vec::new();
    }
    let rest: Vec<&Delta> = deltas.iter().filter(|d| d.status != '?' && !edited.contains(&changes::resolved(&repo.abs(&d.path)))).collect();
    if rest.is_empty() {
        return Vec::new();
    }
    let paths: Vec<&str> = rest.iter().map(|d| d.path.as_str()).collect();
    let (before, after) = (entries(&repo, &s.tree, &paths), entries(&repo, &e.tree, &paths));
    // HEAD moved during the turn: what only followed it is no change of the turn's own.
    let moved: Option<(HashMap<String, (String, String)>, HashMap<String, (String, String)>)> =
        (s.head != e.head && s.head != "-" && e.head != "-").then(|| (entries(&repo, &s.head, &paths), entries(&repo, &e.head, &paths)));
    let id = |m: &HashMap<String, (String, String)>, p: &str| m.get(p).map(|(_, i)| i.clone());
    let mut out = Vec::new();
    for d in rest {
        if let Some((hb, ha)) = &moved
            && id(hb, &d.path) == id(&before, &d.path)
            && id(ha, &d.path) == id(&after, &d.path)
            && id(hb, &d.path) != id(ha, &d.path)
        {
            continue;
        }
        let a = id(&before, &d.path).and_then(|i| blob(&repo, &i));
        let b = id(&after, &d.path).and_then(|i| blob(&repo, &i));
        out.push((command_file(&repo, root, d, &a, &b, t), b));
    }
    out
}

fn cached_diff(repo: &Repo, a: &str, b: &str) -> Vec<Delta> {
    use std::sync::Mutex;
    static CACHE: Mutex<Option<HashMap<(String, String, String), Vec<Delta>>>> = Mutex::new(None);
    let k = (a.to_string(), b.to_string(), repo.rel.clone());
    if let Some(v) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(&k)) {
        return v.clone();
    }
    let v = diff_trees(repo, a, b).unwrap_or_default();
    let mut g = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(HashMap::new);
    if m.len() > 128 {
        m.clear();
    }
    m.insert(k, v.clone());
    v
}

fn command_file(repo: &Repo, root: &Path, d: &Delta, a: &Option<Vec<u8>>, b: &Option<Vec<u8>>, t: usize) -> FileChange {
    let abs = repo.abs(&d.path);
    let rel = abs.strip_prefix(root).map(|r| r.to_string_lossy().into_owned()).unwrap_or_else(|_| rel_to(repo, &d.path));
    let (ab, bb) = (a.clone().unwrap_or_default(), b.clone().unwrap_or_default());
    let binary = diff::is_binary(&ab) || diff::is_binary(&bb);
    let (sa, sb) = (String::from_utf8_lossy(&ab).into_owned(), String::from_utf8_lossy(&bb).into_owned());
    let mut f = FileChange {
        path: abs.to_string_lossy().into_owned(),
        rel,
        from_rel: None,
        status: match (a.is_some(), b.is_some()) {
            (false, true) => "added",
            (true, false) => "deleted",
            _ => "modified",
        },
        added: 0,
        removed: 0,
        binary,
        large: None,
        diverged: false,
        unknown_base: false,
        agents: Vec::new(),
        turns: vec![t],
        edits: 0,
        kept: false,
        staged: false,
        busy: false,
        undone_at: None,
        reedited: false,
        said: None,
        line: 1,
        hunks: Vec::new(),
        text: None,
        blocked: None,
        by_command: true,
    };
    if binary {
        return f;
    }
    if diff::too_large(&sa) || diff::too_large(&sb) {
        f.large = Some(format!("Too large to show as a diff ({} lines before, {} after)", sa.lines().count(), sb.lines().count()));
        return f;
    }
    for h in diff::hunks(&sa, &sb, diff::CONTEXT) {
        let (added, removed) = h.counts();
        f.added += added;
        f.removed += removed;
        f.hunks.push(HunkView {
            id: h.fingerprint(),
            old_start: h.old_start + 1,
            old_count: h.old.len(),
            new_start: h.new_start + 1,
            new_count: h.new.len(),
            added,
            removed,
            lines: h.view(),
            kept: false,
            since: false,
            blocked: Some("A command made this change: undo the whole file".into()),
        });
    }
    f.line = f.hunks.first().map(|h| h.lines.iter().find(|l| l.k != " ").and_then(|l| l.n.or(l.o)).unwrap_or(h.new_start as u32) as usize).unwrap_or(1);
    let txt = if b.is_some() { sb } else { sa };
    if txt.len() <= 400 * 1024 {
        f.text = Some(txt);
    }
    f
}

/// Undoes a command's change to `path` in turn `t`: back to the turn's start, only while the file is still what
/// the turn left.
pub fn undo_command(root: &Path, key: &str, turns: &[u64], t: usize, path: &Path, trash: Trash) -> Result<String, String> {
    let repo = repo_of(root).ok_or("this folder isn't a git repository")?;
    let snaps = list(root, key);
    let m = match_turns(turns, &snaps);
    let ts = t.checked_sub(1).and_then(|i| m.get(i)).ok_or("that turn has no checkpoints")?;
    let (Some(s), Some(e)) = (&ts.start, &ts.end) else { return Err("that turn has no checkpoints".into()) };
    let rel_top = path.strip_prefix(&repo.top).map_err(|_| "outside the repository".to_string())?.to_str().ok_or("its name isn't plain text (UTF-8), so coool leaves it alone")?.to_string();
    let (before, after) = (entries(&repo, &s.tree, &[rel_top.as_str()]), entries(&repo, &e.tree, &[rel_top.as_str()]));
    // As git would check them out (filters, line endings), never the stored bytes.
    let a = before.get(&rel_top).map(|(_, i)| checkout_bytes(&repo, &rel_top, i)).transpose()?;
    let b = after.get(&rel_top).map(|(_, i)| checkout_bytes(&repo, &rel_top, i)).transpose()?;
    let p = changes::safe_target(root, path).map_err(|e| format!("{e:#}"))?;
    let disk = std::fs::read(&p).ok();
    let rel = p.strip_prefix(root).map(|r| r.to_string_lossy().into_owned()).unwrap_or(rel_top);
    if disk != b {
        return Err(format!("{rel} changed after that turn, so its command's change can't be undone on its own"));
    }
    match a {
        Some(bytes) => changes::write_atomic(&p, &bytes).map_err(|e| format!("{e:#}"))?,
        None => {
            if p.exists() {
                trash(&p).map_err(|e| format!("{e:#}"))?
            }
        }
    }
    Ok(rel)
}

// ------------------------------------------------------------------------------------------------ Claude Code

/// Where a Claude Code conversation is cut to drop a turn and everything after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cut {
    /// The uuid of the turn's prompt line.
    pub prompt: String,
    /// The last assistant message before it (what `--resume-session-at` keeps up to); None for the first turn.
    pub keep: Option<String>,
    /// The prompt's time (transcript).
    pub ts: u64,
}

/// Finds the person's prompt nearest `at` (within 2 minutes) in a Claude Code transcript, and the assistant
/// message the conversation goes on from without it (walking its `parentUuid` chain, so turns rewound before are
/// skipped).
pub fn claude_cut(transcript: &[u8], at: u64) -> Option<Cut> {
    let mut lines: HashMap<String, (String, Option<String>)> = HashMap::new();
    let mut best: Option<(u64, Cut, Option<String>)> = None;
    for line in transcript.split(|&c| c == b'\n') {
        if line.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else { continue };
        let Some(uuid) = v["uuid"].as_str() else { continue };
        let ty = v["type"].as_str().unwrap_or("").to_string();
        let parent = v["parentUuid"].as_str().map(str::to_string);
        lines.insert(uuid.to_string(), (ty.clone(), parent.clone()));
        if ty != "user" || v["isMeta"].as_bool() == Some(true) || v["isSidechain"].as_bool() == Some(true) {
            continue;
        }
        let c = &v["message"]["content"];
        let text = c.as_str().map(str::to_string).or_else(|| {
            let arr = c.as_array()?;
            if arr.iter().any(|b| b["type"] == "tool_result") {
                return None;
            }
            Some(arr.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join(" "))
        });
        let Some(text) = text else { continue };
        let t = text.trim();
        if t.is_empty() || t.starts_with('<') || t.starts_with("[Request interrupted") {
            continue;
        }
        let ts = v["timestamp"].as_str().and_then(crate::util::parse_rfc3339_ms).unwrap_or(0);
        let d = ts.abs_diff(at);
        if d <= 120_000 && best.as_ref().is_none_or(|(bd, ..)| d <= *bd) {
            best = Some((d, Cut { prompt: uuid.to_string(), keep: None, ts }, parent));
        }
    }
    let (_, mut cut, mut cur) = best?;
    let mut steps = 0;
    while let Some(u) = cur {
        steps += 1;
        if steps > 100_000 {
            break;
        }
        match lines.get(&u) {
            Some((ty, _)) if ty == "assistant" => {
                cut.keep = Some(u);
                break;
            }
            Some((_, p)) => cur = p.clone(),
            None => break,
        }
    }
    Some(cut)
}

// ------------------------------------------------------------------------------------------------ Codex

/// Where a Codex thread is cut to drop a turn and everything after it (`thread/revert {threadId, beforeTurnId}`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodexCut {
    /// The id of the turn the prompt started (`beforeTurnId`); None when the rollout doesn't record it.
    pub turn: Option<String>,
    /// The prompt's time (rollout).
    pub ts: u64,
    /// The thread keeps a paginated history (`session_meta.history_mode`): the only kind `thread/revert` takes
    /// (Codex 0.175: "thread/revert only supports paginated threads"). Absent: an older, legacy thread.
    pub paginated: bool,
}

/// Finds the person's prompt nearest `at` (within 2 minutes) in a Codex rollout and the id of the turn it started.
/// A paginated rollout logs the prompt as the turn's first `UserMessage` item, with its `turn_id`; an older one as a
/// `user_message` event inside the turn its `task_started` / `turn_context` names. Steering notes (later messages of
/// the same turn) are not prompts.
pub fn codex_cut(rollout: &[u8], at: u64) -> Option<CodexCut> {
    let prompt_text = |s: &str| {
        let t = s.trim();
        !t.is_empty() && !t.starts_with('<')
    };
    let mut paginated = false;
    let mut current: Option<String> = None;
    let mut prompted: HashSet<String> = HashSet::new();
    let mut best: Option<(u64, CodexCut)> = None;
    for line in rollout.split(|&c| c == b'\n') {
        if line.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else { continue };
        let p = &v["payload"];
        let found: Option<Option<String>> = match (v["type"].as_str().unwrap_or(""), p["type"].as_str().unwrap_or("")) {
            ("session_meta", _) => {
                paginated = p["history_mode"] == "paginated";
                None
            }
            ("turn_context", _) => {
                current = p["turn_id"].as_str().map(str::to_string).or(current);
                None
            }
            ("event_msg", "task_started") => {
                current = p["turn_id"].as_str().or(p["turn_attribution"]["turn_id"].as_str()).map(str::to_string).or(current);
                None
            }
            ("event_msg", "item_completed") if p["item"]["type"] == "UserMessage" => {
                let text: Vec<&str> = p["item"]["content"].as_array().map(|a| a.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect()).unwrap_or_default();
                match p["turn_id"].as_str().filter(|t| !t.is_empty()) {
                    Some(t) if prompt_text(&text.join(" ")) && prompted.insert(t.to_string()) => Some(Some(t.to_string())),
                    _ => None,
                }
            }
            // The turn's own prompt only: a second message in a turn that has one is a steer.
            ("event_msg", "user_message") if prompt_text(p["message"].as_str().unwrap_or("")) => match current.clone() {
                Some(t) if !prompted.insert(t.clone()) => None,
                t => Some(t),
            },
            _ => None,
        };
        let Some(turn) = found else { continue };
        let ts = v["timestamp"].as_str().and_then(crate::util::parse_rfc3339_ms).unwrap_or(0);
        let d = ts.abs_diff(at);
        if d <= 120_000 && best.as_ref().is_none_or(|(bd, _)| d <= *bd) {
            best = Some((d, CodexCut { turn, ts, paginated: false }));
        }
    }
    best.map(|(_, c)| CodexCut { paginated, ..c })
}
