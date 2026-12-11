//! Rewind (APP_SPEC "Checkpoints and rewind"): putting a chat's folder back to a checkpoint, file by file, and the
//! files a turn's commands changed that the transcript doesn't record.
//!
//! A rewind never resets, checks out, cleans or stashes: it writes back only the paths that differ between the
//! target snapshot and now (each one atomically, inside the chat's folder), moves to the Trash only files a later
//! snapshot has and the target provably didn't (made after it), and leaves ignored files, links, submodules, other
//! repositories, names that aren't UTF-8 and files too large for a snapshot alone.
//!
//! **No program of the repository's runs.** Looking (the plan, its line counts) reads stored objects only. Writing
//! converts content as git would check it out, but in a git folder of coool's own ([`Sandbox`]) that reads the
//! repository's objects, takes its attributes from a tree object, and runs only git's built-in conversions (line
//! endings, `text`, `eol`, `ident`, `working-tree-encoding`) and Git LFS's filter, pinned to the `git-lfs` program,
//! when it is installed. A path whose attributes name any other filter (a program the repository configures) is left,
//! and said.
//!
//! **What was confirmed is what runs.** [`plan`] gives a token ([`plan_token`], keyed with this launch's secret, over
//! the target, every path's action, content and outside-change mark, and what the caller adds: the conversation's
//! cut); [`apply`] plans again from a fresh snapshot and does nothing unless the token is the same (else it hands
//! back the new plan to confirm). Each path is touched only while it still holds what the plan saw: checked when it is
//! reached, and again right before the new file replaces it (the same file, the same bytes), the replacement
//! itself an atomic swap that is put back if the file changed in between ([`Step`]).
//!
//! **Undo.** The caller snapshots the folder first (kind `rewind`) and records the paths it is about to change before
//! the first one is touched, then what it really did to each ([`Restored::outcome`]). [`undo`] puts back only the
//! paths the rewind wrote or moved to the Trash, each only while it still holds what the rewind left there; a path
//! changed since is left and named.

use super::{Delta, GitErr, Kind, Repo, Snap, blob, diff_trees, entries, git, list, match_turns, omitted_of, repo_of, tree_of};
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
    /// Lines the file gains and loses going back (from the stored objects).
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
/// have been (ignored or too large then), None the target's checkpoint can't tell (from an older coool, or its list
/// stopped before this name).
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
                None => Act::Leave("coool can't tell whether it was already there then (that checkpoint is from an older coool, or listed too many ignored files): left alone".into()),
            }
        }
        'D' if on_disk => Act::Leave("it is there now but ignored by git or too large for a checkpoint".into()),
        'D' | 'M' => Act::Write,
        _ => Act::Leave("its type changed (a file and a link): left alone".into()),
    }
}

/// Paths (from the top) present in any of `later` and not in `then`.
fn later_created(repo: &Repo, then: &str, later: &[&str]) -> Result<HashSet<String>, GitErr> {
    let mut seen = HashSet::new();
    let mut out = HashSet::new();
    for t in later {
        if !seen.insert(*t) {
            continue;
        }
        for d in diff_trees(repo, then, t)? {
            if d.status == 'A' {
                out.insert(d.path);
            }
        }
    }
    Ok(out)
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

// ------------------------------------------------------------------------------------------------ the sandbox

/// Git LFS's filter, as coool runs it (never the repository's own `filter.lfs.*` settings).
const LFS_CONFIG: &[(&str, &str)] = &[("filter.lfs.process", "git-lfs filter-process"), ("filter.lfs.smudge", "git-lfs smudge -- %f"), ("filter.lfs.clean", "git-lfs clean -- %f"), ("filter.lfs.required", "true")];

/// A git folder of coool's own for a rewind's content conversions (removed when dropped): the repository's objects
/// through `objects/info/alternates`, a copy of its `info/attributes` and of the person's attributes file taken when
/// it is made, no hooks, and of the repository's settings only the line-ending ones (values, never commands). Every
/// call names the tree whose `.gitattributes` apply (`--attr-source`), so what a path is converted with is fixed by
/// that tree and the copies, and can't change between the check ([`Sandbox::filter`]) and the conversion.
pub struct Sandbox {
    dir: PathBuf,
    /// `-c` settings for every call.
    config: Vec<String>,
    /// `git-lfs` is installed (on the PATH).
    lfs: bool,
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// `program` is an executable file on the PATH (looked up, never run).
fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| {
        std::env::split_paths(&p).any(|d| {
            let f = d.join(program);
            std::fs::metadata(&f).is_ok_and(|m| m.is_file() && std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0)
        })
    })
}

/// What a path's attributes say about converting it ([`Sandbox::filter`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Filter {
    /// No filter: git's built-in conversions only.
    None,
    /// Git LFS (installed).
    Lfs,
    /// Why coool leaves it.
    Refused(String),
}

impl Sandbox {
    pub fn new(repo: &Repo) -> Result<Sandbox, String> {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("coool-rewind-{}-{}-{n}.git", std::process::id(), changes::now_ms()));
        let sb = Sandbox { dir, config: Vec::new(), lfs: on_path("git-lfs") };
        let fail = |e: std::io::Error| format!("coool couldn't prepare its own git folder for the rewind ({e})");
        for d in ["objects/info", "refs", "info"] {
            std::fs::create_dir_all(sb.dir.join(d)).map_err(fail)?;
        }
        std::fs::write(sb.dir.join("HEAD"), "ref: refs/heads/coool\n").map_err(fail)?;
        // Read once, as values: the object format, and the line-ending settings a checkout would use.
        let get = |k: &str| git(&repo.top, &["config", "--get", k], &[], None, soon()).ok().map(|o| String::from_utf8_lossy(&o).trim().to_string()).filter(|v| !v.is_empty());
        let mut cfg = String::from("[core]\n\trepositoryformatversion = 1\n\tbare = true\n");
        if let Some(f) = get("extensions.objectformat").filter(|f| f.chars().all(|c| c.is_ascii_alphanumeric())) {
            cfg.push_str(&format!("[extensions]\n\tobjectformat = {f}\n"));
        }
        std::fs::write(sb.dir.join("config"), cfg).map_err(fail)?;
        let objects = repo.common.join("objects");
        std::fs::write(sb.dir.join("objects/info/alternates"), format!("{}\n", objects.display())).map_err(fail)?;
        if let Ok(a) = std::fs::read(repo.common.join("info/attributes")) {
            std::fs::write(sb.dir.join("info/attributes"), a).map_err(fail)?;
        }
        let mut sb = sb;
        let global = git(&repo.top, &["config", "--path", "--get", "core.attributesFile"], &[], None, soon())
            .ok()
            .map(|o| PathBuf::from(String::from_utf8_lossy(&o).trim()))
            .filter(|p| !p.as_os_str().is_empty())
            .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| dirs::home_dir().map(|h| h.join(".config"))).map(|c| c.join("git/attributes")));
        let attrs = sb.dir.join("global-attributes");
        let _ = std::fs::write(&attrs, global.and_then(|g| std::fs::read(g).ok()).unwrap_or_default());
        sb.config.push(format!("core.attributesFile={}", attrs.display()));
        for k in ["core.autocrlf", "core.eol", "core.checkRoundtripEncoding"] {
            if let Some(v) = get(k).filter(|v| v.len() < 200 && !v.contains(['\n', '\0'])) {
                sb.config.push(format!("{k}={v}"));
            }
        }
        for (k, v) in LFS_CONFIG {
            sb.config.push(format!("{k}={v}"));
        }
        sb.config.push(format!("lfs.storage={}", repo.common.join("lfs").display()));
        Ok(sb)
    }

    /// git in the sandbox, attributes from `tree`.
    fn git(&self, tree: &str, args: &[&str], input: Option<Vec<u8>>) -> Result<Vec<u8>, GitErr> {
        let mut a: Vec<String> = Vec::new();
        for c in &self.config {
            a.push("-c".into());
            a.push(c.clone());
        }
        a.push(format!("--attr-source={tree}"));
        a.extend(args.iter().map(|s| s.to_string()));
        let a: Vec<&str> = a.iter().map(String::as_str).collect();
        let d = self.dir.to_string_lossy().into_owned();
        git(&self.dir, &a, &[("GIT_DIR", d.as_str()), ("GIT_CONFIG_NOSYSTEM", "1"), ("GIT_ATTR_NOSYSTEM", "1"), ("GIT_LITERAL_PATHSPECS", "1")], input, soon())
    }

    /// The `filter` attribute of each of `paths` as `tree`'s `.gitattributes` (and the copies) give it.
    pub fn filters(&self, tree: &str, paths: &[&str]) -> Result<HashMap<String, Filter>, GitErr> {
        let mut out = HashMap::new();
        for chunk in paths.chunks(500) {
            let mut input = Vec::new();
            for p in chunk {
                input.extend_from_slice(p.as_bytes());
                input.push(0);
            }
            let o = self.git(tree, &["check-attr", "-z", "--stdin", "filter"], Some(input))?;
            let parts: Vec<&[u8]> = o.split(|&b| b == 0).collect();
            for t in parts.chunks(3) {
                let [p, _, v] = t else { continue };
                let (Ok(p), Ok(v)) = (std::str::from_utf8(p), std::str::from_utf8(v)) else { continue };
                let f = match v {
                    "unspecified" | "unset" | "set" | "" => Filter::None,
                    "lfs" if self.lfs => Filter::Lfs,
                    "lfs" => Filter::Refused("it is stored with Git LFS, which isn't installed here, so coool can't write it back as git would".into()),
                    other => Filter::Refused(format!(
                        "git converts it through its “{}” filter, a program this repository sets up: coool doesn't run it, so it leaves this file to you",
                        other.chars().take(60).collect::<String>()
                    )),
                };
                out.insert(p.to_string(), f);
            }
        }
        Ok(out)
    }

    fn filter(&self, tree: &str, path: &str) -> Result<Filter, String> {
        self.filters(tree, &[path]).map_err(|e| format!("git couldn't read its attributes ({e})"))?.remove(path).ok_or_else(|| "git didn't say how it converts this file".to_string())
    }

    /// Blob `id` as git would check it out at `path` with `tree`'s attributes. Err(Left): coool won't (another
    /// filter, or LFS gave back its pointer); Err(Failed): git couldn't.
    fn checkout(&self, tree: &str, path: &str, id: &str) -> Result<Vec<u8>, Step> {
        let f = self.filter(tree, path).map_err(Step::Failed)?;
        if let Filter::Refused(w) = f {
            return Err(Step::Held(w));
        }
        let b = self.git(tree, &["cat-file", "--filters", &format!("--path={path}"), id], None).map_err(|e| Step::Failed(format!("git couldn't check it out from the checkpoint ({e})")))?;
        if f == Filter::Lfs && is_lfs_pointer(&b) {
            return Err(Step::Held("Git LFS gave back its pointer instead of the file (its content isn't downloaded here, or smudging is turned off), so coool left it".into()));
        }
        Ok(b)
    }

    /// The blob id `bytes` get when git records them at `path` with `tree`'s attributes (clean filters: built-in, or
    /// LFS's). Err(Left): coool won't run that path's filter.
    fn hash(&self, tree: &str, path: &str, bytes: &[u8]) -> Result<String, Step> {
        if let Filter::Refused(w) = self.filter(tree, path).map_err(Step::Failed)? {
            return Err(Step::Held(w));
        }
        let o = self.git(tree, &["hash-object", "--stdin", &format!("--path={path}")], Some(bytes.to_vec())).map_err(|e| Step::Failed(format!("git couldn't read it ({e})")))?;
        Ok(String::from_utf8_lossy(&o).trim().to_string())
    }
}

/// A Git LFS pointer file (what the repository stores in place of the content).
pub fn is_lfs_pointer(b: &[u8]) -> bool {
    b.len() < 1024 && b.starts_with(b"version https://git-lfs.github.com/spec/") && b.windows(4).any(|w| w == b"oid ")
}

// ------------------------------------------------------------------------------------------------ the plan

/// The plan of a rewind to the checkpoint `then` (a commit; its tree and what it left out are read from it), from
/// the folder as `now_tree` has it. `later`: trees of every snapshot after `then` (the now-snapshot not included).
/// `outside`: pairs of trees between which only something outside the chat's turns ran (a turn's end and the next
/// turn's start; the last snapshot and now). Reads stored objects and attributes only: no program of the
/// repository's runs.
pub fn plan(repo: &Repo, then: &str, now_tree: &str, later: &[&str], outside: &[(&str, &str)]) -> Result<Vec<PlanFile>, GitErr> {
    let then_tree = tree_of(repo, then).ok_or_else(|| GitErr::Failed("that checkpoint isn't in the repository any more".into()))?;
    let then_tree = then_tree.as_str();
    let deltas = diff_trees(repo, then_tree, now_tree)?;
    if deltas.is_empty() {
        return Ok(Vec::new());
    }
    let omitted = omitted_of(repo, then);
    let created = later_created(repo, then_tree, later)?;
    let mut out_set = HashSet::new();
    for (a, b) in outside {
        for d in diff_trees(repo, a, b)? {
            if d.status != '?' {
                out_set.insert(d.path);
            }
        }
    }
    let paths: Vec<&str> = deltas.iter().filter(|d| d.status != '?').map(|d| d.path.as_str()).collect();
    let then_modes = entries(repo, then_tree, &paths)?;
    let now_modes = entries(repo, now_tree, &paths)?;
    let sb = Sandbox::new(repo).map_err(GitErr::Failed)?;
    let filters = sb.filters(then_tree, &paths)?;
    let mut files = Vec::new();
    for d in &deltas {
        let abs = repo.abs(&d.path);
        let good = d.status != '?';
        let on_disk = good && std::fs::symlink_metadata(&abs).is_ok();
        let there_then = omitted.as_ref().and_then(|o| o.there_then(&d.path));
        let then_mode = then_modes.get(&d.path).filter(|_| good).map(|(m, _)| m.as_str());
        let now_mode = now_modes.get(&d.path).filter(|_| good).map(|(m, _)| m.as_str());
        let mut act = decide(d, &created, then_mode, now_mode, on_disk, there_then);
        if !matches!(act, Act::Leave(_)) && in_other_repo(repo, &d.path) {
            act = Act::Leave("it is inside another git repository: coool leaves it to git".into());
        }
        if !matches!(act, Act::Leave(_)) && std::fs::symlink_metadata(&abs).is_ok_and(|m| m.is_dir()) {
            act = Act::Leave("it is a folder now: left alone".into());
        }
        let filter = filters.get(&d.path).cloned().unwrap_or(Filter::None);
        if matches!(act, Act::Write)
            && let Filter::Refused(w) = &filter
        {
            act = Act::Leave(w.clone());
        }
        let (mut added, mut removed, mut binary) = (0, 0, filter == Filter::Lfs);
        if !matches!(act, Act::Leave(_)) && !binary {
            // The stored objects on both sides (never a filter's output).
            let stored = |m: &HashMap<String, (String, String)>| m.get(&d.path).and_then(|(_, id)| blob(repo, id)).unwrap_or_default();
            let a = stored(&now_modes);
            let b = if matches!(act, Act::Delete) { Vec::new() } else { stored(&then_modes) };
            binary = diff::is_binary(&a) || diff::is_binary(&b) || is_lfs_pointer(&a) || is_lfs_pointer(&b);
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

/// What a confirmation agreed to: the target, per path what is done to it, what it holds now and whether it changed
/// outside the chat (a path left alone only by name and mark), and `context` (the caller's part: the conversation's
/// cut, whether only the files go back). Keyed with this launch's secret ([`crate::util::keyed_hash`]): only this run
/// of coool can make one, and two plans with the same token do the same thing to the same contents.
pub fn plan_token(then: &str, files: &[PlanFile], context: &str) -> String {
    let mut lines: Vec<String> = files
        .iter()
        .map(|f| {
            let mark = if f.outside { "outside" } else { "-" };
            if f.action == "leave" { format!("leave\t{}\t{mark}", f.git_path) } else { format!("{}\t{}\t{}\t{mark}", f.action, f.git_path, f.now_id.as_ref().map_or("-".to_string(), |(m, id)| format!("{m} {id}"))) }
        })
        .collect();
    lines.sort();
    let msg = format!("coool rewind plan\0{then}\0{context}\0{}\0{}", files.len(), lines.join("\n"));
    crate::util::keyed_hash(msg.as_bytes())
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(30)
}

// ------------------------------------------------------------------------------------------------ one path

/// A regular file as it was read: what must still be there when it is replaced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Seen {
    dev: u64,
    ino: u64,
    size: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
    bytes: Vec<u8>,
    exec: bool,
    mode: u32,
}

/// What a path holds on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Disk {
    Absent,
    File(Box<Seen>),
    /// A folder, a link or anything else: never touched.
    Other,
}

fn stamp(m: &std::fs::Metadata) -> (u64, u64, u64, (i64, i64), (i64, i64)) {
    use std::os::unix::fs::MetadataExt;
    (m.dev(), m.ino(), m.size(), (m.mtime(), m.mtime_nsec()), (m.ctime(), m.ctime_nsec()))
}

/// Reads `p`: a regular file's bytes, with its metadata unchanged across the read (else it is being written: Other).
pub(super) fn read_disk(p: &Path) -> Disk {
    use std::os::unix::fs::PermissionsExt;
    let m0 = match std::fs::symlink_metadata(p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Disk::Absent,
        Ok(m) if m.file_type().is_file() => m,
        _ => return Disk::Other,
    };
    let Ok(bytes) = std::fs::read(p) else { return Disk::Other };
    let Ok(m1) = std::fs::symlink_metadata(p) else { return Disk::Other };
    let (s0, s1) = (stamp(&m0), stamp(&m1));
    if s0 != s1 || s0.2 != bytes.len() as u64 {
        return Disk::Other;
    }
    let mode = m1.permissions().mode();
    Disk::File(Box::new(Seen { dev: s1.0, ino: s1.1, size: s1.2, mtime: s1.3, ctime: s1.4, bytes, exec: mode & 0o111 != 0, mode }))
}

/// `p` is still exactly `s`: the same file (device, inode), size, times and bytes. `moved`: it was just renamed by
/// coool (which changes its inode-change time, nothing else).
fn still(p: &Path, s: &Seen, moved: bool) -> bool {
    match read_disk(p) {
        Disk::File(n) if moved => Seen { ctime: s.ctime, ..*n } == *s,
        Disk::File(n) => *n == *s,
        _ => false,
    }
}

/// What became of one path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Written back or moved to the Trash.
    Done,
    /// It already holds what it would be set to.
    Already,
    /// Left as it is because it changed (since the plan, or since the rewind), and why.
    Left(String),
    /// Left as it is because coool won't do it now (a filter it doesn't run, LFS content not here, a link, another
    /// repository…), and why: trying again later may work.
    Held(String),
    /// Trying failed.
    Failed(String),
}

/// One side of a step: the path's (mode, blob) there (None: absent) and the tree whose attributes convert it.
#[derive(Clone, Copy)]
struct Side<'a> {
    entry: Option<&'a (String, String)>,
    tree: &'a str,
}

/// A temporary file beside `p` (removed when dropped unless taken).
pub(super) struct Tmp(Option<PathBuf>);
impl Drop for Tmp {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = std::fs::remove_file(p);
        }
    }
}

pub(super) fn tmp_beside(p: &Path, bytes: &[u8], mode: u32) -> Result<Tmp, String> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = p.parent().ok_or("no folder")?;
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let t = dir.join(format!(".{name}.coool-{}-{n}.tmp", std::process::id()));
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&t).map_err(|e| e.to_string())?;
    let guard = Tmp(Some(t.clone()));
    f.write_all(bytes).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
    std::fs::set_permissions(&t, std::fs::Permissions::from_mode(mode & 0o7777)).map_err(|e| e.to_string())?;
    Ok(guard)
}

#[cfg(target_os = "macos")]
fn renamex(from: &Path, to: &Path, flags: libc::c_uint) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let f = std::ffi::CString::new(from.as_os_str().as_bytes())?;
    let t = std::ffi::CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: two NUL-terminated paths that live through the call.
    if unsafe { libc::renamex_np(f.as_ptr(), t.as_ptr(), flags) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

const CHANGED_NOW: &str = "it changed while coool was putting it back, so it was left as it is";

/// Puts `tmp` at `p` only while `p` still holds `cur` (absent, or exactly that file): checked right before, and the
/// replacement is an atomic swap (macOS `renamex_np`) after which the file swapped out is checked once more and, if
/// it isn't the one checked, swapped back.
pub(super) fn swap_in(p: &Path, tmp: &mut Tmp, cur: &Disk) -> Step {
    let Some(t) = tmp.0.clone() else { return Step::Failed("no temporary file".into()) };
    match cur {
        Disk::Absent => {
            #[cfg(target_os = "macos")]
            let r = renamex(&t, p, libc::RENAME_EXCL);
            #[cfg(not(target_os = "macos"))]
            let r = std::fs::hard_link(&t, p);
            match r {
                Ok(()) => {
                    #[cfg(target_os = "macos")]
                    {
                        tmp.0 = None;
                    }
                    Step::Done
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Step::Left(CHANGED_NOW.into()),
                Err(e) => Step::Failed(e.to_string()),
            }
        }
        Disk::File(s) => {
            if !still(p, s, false) {
                return Step::Left(CHANGED_NOW.into());
            }
            #[cfg(target_os = "macos")]
            {
                if let Err(e) = renamex(&t, p, libc::RENAME_SWAP) {
                    return Step::Failed(e.to_string());
                }
                // `t` now holds what was at `p`: the file checked, or one saved in the instant since.
                if !still(&t, s, true) {
                    return match renamex(&t, p, libc::RENAME_SWAP) {
                        Ok(()) => Step::Left(CHANGED_NOW.into()),
                        Err(e) => {
                            // Couldn't swap back: keep both, say where the other is.
                            tmp.0 = None;
                            Step::Failed(format!("it changed while coool was putting it back; what was there is kept as {} ({e})", t.display()))
                        }
                    };
                }
                Step::Done
            }
            #[cfg(not(target_os = "macos"))]
            match std::fs::rename(&t, p) {
                Ok(()) => {
                    tmp.0 = None;
                    Step::Done
                }
                Err(e) => Step::Failed(e.to_string()),
            }
        }
        Disk::Other => Step::Left("it is a folder or a link now: left alone".into()),
    }
}

/// Sets `git_path` to `to` (None: to the Trash), only while it holds `expect` (likewise; None: absent). `changed`:
/// what to say when it holds something else.
fn step(sb: &Sandbox, repo: &Repo, root: &Path, git_path: &str, expect: Side, to: Side, changed: &str, trash: Trash) -> Step {
    if to.entry.is_some_and(|(m, _)| m == LINK || m == SUBMODULE) {
        return Step::Held("a link or a submodule: coool leaves it to git".into());
    }
    if in_other_repo(repo, git_path) {
        return Step::Held("it is inside another git repository: coool leaves it to git".into());
    }
    let p = match changes::safe_target(root, &repo.abs(git_path)) {
        Ok(p) => p,
        Err(e) => return Step::Held(format!("{e:#}")),
    };
    let cur = read_disk(&p);
    let holds = |side: Side| -> Result<bool, Step> {
        match (&cur, side.entry) {
            (Disk::Absent, None) => Ok(true),
            (Disk::File(s), Some((m, w))) => Ok(s.exec == (m == "100755") && sb.hash(side.tree, git_path, &s.bytes)? == *w),
            _ => Ok(false),
        }
    };
    if cur == Disk::Other {
        return Step::Held("it is a folder or a link now (or was being written): left alone".into());
    }
    match holds(to) {
        Ok(true) => return Step::Already,
        Ok(false) => {}
        Err(s) => return s,
    }
    match holds(expect) {
        Ok(true) => {}
        Ok(false) => return Step::Left(changed.to_string()),
        Err(s) => return s,
    }
    match to.entry {
        Some((mode, id)) => {
            let bytes = match sb.checkout(to.tree, git_path, id) {
                Ok(b) => b,
                Err(s) => return s,
            };
            if let Some(d) = p.parent()
                && let Err(e) = std::fs::create_dir_all(d)
            {
                return Step::Failed(e.to_string());
            }
            let exec = mode == "100755";
            let base = match &cur {
                Disk::File(s) => s.mode & 0o7666,
                _ => 0o644,
            };
            let m = if exec { base | ((base & 0o444) >> 2) | 0o100 } else { base & !0o111 };
            let mut tmp = match tmp_beside(&p, &bytes, m) {
                Ok(t) => t,
                Err(e) => return Step::Failed(e),
            };
            swap_in(&p, &mut tmp, &cur)
        }
        None => trash_if_still(&p, &cur, trash),
    }
}

/// Moves `p` to the Trash only while it is still exactly the file `cur` read (checked right before).
pub(super) fn trash_if_still(p: &Path, cur: &Disk, trash: Trash) -> Step {
    let Disk::File(s) = cur else { return Step::Already };
    if !still(p, s, false) {
        return Step::Left(CHANGED_NOW.into());
    }
    match trash(p) {
        Ok(()) => Step::Done,
        Err(e) => Step::Failed(format!("{e:#}")),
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
    /// Some of it may go through later (a failure, or a file coool won't do now: a filter, LFS content): an Undo
    /// stays to try again.
    #[serde(skip)]
    pub retry: bool,
    /// Per path (from the top): what was done ("written", "trashed", "already", "left", "failed").
    #[serde(skip)]
    pub outcome: Vec<(String, &'static str)>,
}

impl Restored {
    fn add(&mut self, git_path: &str, rel: String, trashed: bool, s: Step) {
        let word = match s {
            Step::Done if trashed => {
                self.trashed.push(rel);
                "trashed"
            }
            Step::Done => {
                self.written.push(rel);
                "written"
            }
            Step::Already => {
                self.already.push(rel);
                "already"
            }
            Step::Left(w) => {
                self.refused.push((rel, w));
                "left"
            }
            Step::Held(w) => {
                self.retry = true;
                self.refused.push((rel, w));
                "left"
            }
            Step::Failed(e) => {
                self.retry = true;
                self.failed.push((rel, e));
                "failed"
            }
        };
        self.outcome.push((git_path.to_string(), word));
    }
    /// Everything not done, with why.
    pub fn not_done(&self) -> usize {
        self.refused.len() + self.failed.len()
    }
}

/// Told before a path is touched (`started`) and after (its outcome word).
pub type Progress<'a> = &'a mut dyn FnMut(&str, &str);

/// Carries out `files` (from [`plan`]) against the target tree `then`: writes and Trash only, inside `root`, each
/// path only while it still holds what the plan saw (as `now_tree`, the snapshot the plan was made from, records it).
pub fn restore(repo: &Repo, root: &Path, then: &str, now_tree: &str, files: &[PlanFile], progress: Progress, trash: Trash) -> Restored {
    let mut r = Restored::default();
    let wanted: Vec<&str> = files.iter().filter(|f| matches!(f.action, "restore" | "recreate")).map(|f| f.git_path.as_str()).collect();
    let fail_all = |r: &mut Restored, why: String| {
        for f in files.iter().filter(|f| f.action != "leave") {
            r.add(&f.git_path, f.rel.clone(), false, Step::Failed(why.clone()));
        }
    };
    let modes = match entries(repo, then, &wanted) {
        Ok(m) => m,
        Err(e) => {
            fail_all(&mut r, format!("git couldn't read the checkpoint ({e})"));
            return r;
        }
    };
    let sb = match Sandbox::new(repo) {
        Ok(s) => s,
        Err(e) => {
            fail_all(&mut r, e);
            return r;
        }
    };
    for f in files {
        let to = match f.action {
            "restore" | "recreate" => match modes.get(&f.git_path) {
                Some(m) => Some(m),
                None => {
                    r.add(&f.git_path, f.rel.clone(), false, Step::Failed("it isn't in the checkpoint".into()));
                    progress(&f.git_path, "failed");
                    continue;
                }
            },
            "delete" => None,
            _ => continue,
        };
        progress(&f.git_path, "started");
        let s = step(&sb, repo, root, &f.git_path, Side { entry: f.now_id.as_ref(), tree: now_tree }, Side { entry: to, tree: then }, "it changed while the rewind was running, so it was left as it is", trash);
        r.add(&f.git_path, f.rel.clone(), to.is_none(), s);
        progress(&f.git_path, r.outcome.last().map_or("failed", |o| o.1));
    }
    r
}

/// The paths a rewind sets out to change (recorded before the first is touched; their `done` comes as it goes).
pub fn to_record(files: &[PlanFile]) -> Vec<RewoundPath> {
    files
        .iter()
        .filter(|f| f.action != "leave")
        .map(|f| RewoundPath { path: f.git_path.clone(), action: if f.action == "delete" { "trash".into() } else { "write".into() }, done: None })
        .collect()
}

/// What [`apply`] did.
#[derive(Debug)]
pub enum Applying {
    /// The folder (or the conversation) changed since the plan was confirmed: nothing was touched; this is the plan
    /// now.
    Changed(Vec<PlanFile>),
    Done(Restored),
}

/// Rewinds to `then` (a checkpoint commit) the plan the person confirmed (`token`, from [`plan_token`] with
/// `context`), from the fresh snapshot `now` (not recorded yet). If planning again from `now` gives another token,
/// nothing is touched and the new plan comes back. Else `before_touch` runs with the plan (it records `now` and the
/// operation: an Err stops here), then the files, each told to `progress`.
#[allow(clippy::too_many_arguments)]
pub fn apply(
    repo: &Repo,
    root: &Path,
    then: &str,
    now: &Snap,
    later: &[&str],
    outside: &[(&str, &str)],
    token: Option<&str>,
    context: &str,
    before_touch: &mut dyn FnMut(&[PlanFile]) -> Result<(), String>,
    progress: Progress,
    trash: Trash,
) -> Result<Applying, String> {
    let files = plan(repo, then, &now.tree, later, outside).map_err(|e| e.to_string())?;
    if token != Some(plan_token(then, &files, context).as_str()) {
        return Ok(Applying::Changed(files));
    }
    before_touch(&files)?;
    let then_tree = tree_of(repo, then).ok_or("that checkpoint isn't in the repository any more")?;
    Ok(Applying::Done(restore(repo, root, &then_tree, &now.tree, &files, progress, trash)))
}

/// "Undo rewind": the paths a rewind changed back to how they were in `before` (the snapshot right before it), each
/// only while it still holds what the rewind left there (its content in `target`, or absent). `paths`: the rewind's
/// record. With `outcomes` (a record from coool 0.8.2 on), only the paths it wrote or moved to the Trash; a path it
/// had begun on when it stopped ("started") is left and named (what it held is in `before`). A record without
/// outcomes: every path it lists, each checked; None (before 0.8.2): every path that differs between the two
/// snapshots. Err: git couldn't read the checkpoints (nothing touched).
pub fn undo(repo: &Repo, root: &Path, before: &str, target: &str, paths: Option<&[RewoundPath]>, outcomes: bool, progress: Progress, trash: Trash) -> Result<Restored, String> {
    let derived: Vec<RewoundPath>;
    let paths = if let Some(p) = paths {
        p
    } else {
        derived = diff_trees(repo, target, before)
            .map_err(|e| format!("git couldn't compare the checkpoints ({e})"))?
            .into_iter()
            .filter(|d| d.status != '?')
            .map(|d| RewoundPath { action: if d.status == 'A' { "trash".into() } else { "write".into() }, path: d.path, done: None })
            .collect();
        &derived
    };
    let mut r = Restored::default();
    let todo: Vec<&RewoundPath> = paths
        .iter()
        .filter(|p| {
            if !outcomes {
                return true;
            }
            match p.done.as_deref() {
                Some("written" | "trashed") => true,
                Some("started") => {
                    r.add(&p.path, rel_to(repo, &p.path), false, Step::Left("coool stopped while the rewind was changing it, so it can't tell what it left there: left as it is (how it was before the rewind is in the checkpoint)".into()));
                    false
                }
                _ => false,
            }
        })
        .collect();
    let names: Vec<&str> = todo.iter().map(|p| p.path.as_str()).collect();
    let was = entries(repo, before, &names).map_err(|e| format!("git couldn't read the checkpoint from before the rewind ({e})"))?;
    let left = entries(repo, target, &names).map_err(|e| format!("git couldn't read the checkpoint the rewind went back to ({e})"))?;
    let sb = Sandbox::new(repo)?;
    for p in todo {
        let rel = rel_to(repo, &p.path);
        if left.get(&p.path).is_some_and(|(m, _)| m == LINK || m == SUBMODULE) {
            r.add(&p.path, rel, false, Step::Left("a link or a submodule: coool leaves it to git".into()));
            continue;
        }
        let to = was.get(&p.path);
        progress(&p.path, "started");
        let s = step(&sb, repo, root, &p.path, Side { entry: left.get(&p.path), tree: target }, Side { entry: to, tree: before }, "it changed after the rewind, so it was left as it is", trash);
        r.add(&p.path, rel, to.is_none(), s);
        progress(&p.path, r.outcome.last().map_or("failed", |o| o.1));
    }
    Ok(r)
}

/// Blob `id` as git would check it out at `git_path` with `tree`'s attributes, in coool's own git folder (see
/// [`Sandbox`]): built-in conversions and LFS only. Err: why not.
pub fn checkout_bytes(repo: &Repo, tree: &str, git_path: &str, id: &str) -> Result<Vec<u8>, String> {
    let sb = Sandbox::new(repo)?;
    sb.checkout(tree, git_path, id).map_err(|s| match s {
        Step::Held(w) | Step::Left(w) | Step::Failed(w) => w,
        _ => "git couldn't check it out".into(),
    })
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
    // Shown only: a lookup git can't answer shows nothing rather than a guess.
    let (Ok(before), Ok(after)) = (entries(&repo, &s.tree, &paths), entries(&repo, &e.tree, &paths)) else { return Vec::new() };
    // HEAD moved during the turn: what only followed it is no change of the turn's own.
    let moved: Option<(HashMap<String, (String, String)>, HashMap<String, (String, String)>)> = match (s.head != e.head && s.head != "-" && e.head != "-").then(|| (entries(&repo, &s.head, &paths), entries(&repo, &e.head, &paths))) {
        None => None,
        Some((Ok(a), Ok(b))) => Some((a, b)),
        Some(_) => return Vec::new(),
    };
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
    let read = |tree: &str| entries(&repo, tree, &[rel_top.as_str()]).map_err(|e| format!("git couldn't read the turn's checkpoints ({e})"));
    let (before, after) = (read(&s.tree)?, read(&e.tree)?);
    // As git would check them out (line endings, LFS; never a filter program of the repository's), never the stored
    // bytes.
    let a = before.get(&rel_top).map(|(_, i)| checkout_bytes(&repo, &s.tree, &rel_top, i)).transpose()?;
    let b = after.get(&rel_top).map(|(_, i)| checkout_bytes(&repo, &e.tree, &rel_top, i)).transpose()?;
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

/// Whether Claude Code took a cut, from the transcript itself: the first conversation line written at or after
/// `since` (the rewind) goes on from `keep` (Some(true)) or through the dropped prompt `dropped` (Some(false): it
/// resumed the whole conversation). None: nothing written since, or its chain can't be followed (not known yet).
pub fn claude_cut_taken(transcript: &[u8], keep: &str, dropped: &str, since: u64) -> Option<bool> {
    let mut parents: HashMap<String, Option<String>> = HashMap::new();
    let mut first: Option<(String, Option<String>)> = None;
    for line in transcript.split(|&c| c == b'\n') {
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else { continue };
        let Some(uuid) = v["uuid"].as_str() else { continue };
        let parent = v["parentUuid"].as_str().map(str::to_string);
        parents.insert(uuid.to_string(), parent.clone());
        let ty = v["type"].as_str().unwrap_or("");
        let ts = v["timestamp"].as_str().and_then(crate::util::parse_rfc3339_ms).unwrap_or(0);
        if first.is_none() && ts >= since && matches!(ty, "user" | "assistant") && v["isSidechain"].as_bool() != Some(true) && uuid != dropped {
            first = Some((uuid.to_string(), parent));
        }
    }
    let (_, mut cur) = first?;
    for _ in 0..100_000 {
        let u = cur?;
        if u == dropped {
            return Some(false);
        }
        if u == keep {
            return Some(true);
        }
        cur = parents.get(&u)?.clone();
    }
    None
}

// ------------------------------------------------------------------------------------------------ Codex

/// Whether Codex's history still has turn `turn` (a reverted turn leaves the thread's durable history: Codex 0.175
/// "Replace a paginated thread's durable history with the prefix before one turn").
pub fn codex_has_turn(rollout: &[u8], turn: &str) -> bool {
    rollout.split(|&c| c == b'\n').any(|line| {
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else { return false };
        let p = &v["payload"];
        [&p["turn_id"], &p["turn_attribution"]["turn_id"], &p["item"]["turn_id"]].iter().any(|x| x.as_str() == Some(turn))
    })
}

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
