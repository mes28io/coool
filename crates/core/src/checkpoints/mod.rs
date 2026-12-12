//! Checkpoints (APP_SPEC "Checkpoints and rewind"): the chat folder's working tree recorded as a git commit at the
//! start and at the end of every turn, so a turn's files can be compared, and a chat rewound, without the transcript.
//!
//! **Where.** Commit objects in the folder's own repository, each under a hidden ref
//! `refs/coool/checkpoints/<chat>/<ms>-<start|end|rewind>` (`<chat>` is the session key with `:` as `-`). Nothing
//! under `refs/heads`, `refs/tags` or `refs/stash`, so they never show in the person's branches, tags, stash or
//! plain `git log` (`git log --all` and `gitk --all` do list them: the price of keeping them safe from `git gc`).
//! The commits have no parent (so dropping a ref frees its snapshot) and say `coool checkpoint <kind> head <sha>`;
//! from coool 0.8.2 their message also lists what was in the folder but left out of the snapshot (`omitted:`, one
//! path per line: ignored, too large, another repository), so a rewind can tell a file made after the snapshot from
//! one that was there unrecorded. A start snapshot that finished after the agent began a tool is recorded as `late`
//! (its turn's start state is unknown).
//!
//! **How.** Never the person's index, HEAD, stash or files: a temporary index (`GIT_INDEX_FILE`, seeded with a copy
//! of the person's index so only changed files are hashed), `git add -u` and the untracked files that aren't
//! ignored, `git write-tree`, `git commit-tree`, `git update-ref`. The calls that convert content (`add`, `status`)
//! run in a git folder of coool's own ([`Sandbox`]), so no filter program the repository's config, the person's
//! global config or coool's environment names ever runs (Git LFS's, pinned to `git-lfs`, is the one filter); every
//! git call drops the `GIT_*` variables coool was started with ([`Cfg`]). Bounds ([`Limits`]): untracked files over 5 MB are
//! left out (each), more than 20,000 untracked files skips the snapshot, and the whole thing gives up after 10 s.
//! Skipped too: a folder that isn't in a repository, the home folder, a 3D engine's data folder. When the tree and
//! HEAD are what the chat's latest snapshot has, that commit is used again (no new object).
//!
//! **Kept.** The last [`KEEP_TURNS`] turns of each chat ([`to_prune`]); a chat whose transcript is gone loses its refs
//! on a slow cadence (the app's recorder). coool never runs `git gc`: the person's own gc frees what was dropped.

pub mod rewind;

use serde::Serialize;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const PREFIX: &str = "refs/coool/checkpoints/";
/// Turns whose snapshots are kept per chat.
pub const KEEP_TURNS: usize = 50;

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Untracked files larger than this are left out of a snapshot.
    pub max_file: u64,
    /// More untracked (not ignored) files than this: no snapshot.
    pub max_files: usize,
    /// The whole snapshot, every git call included.
    pub deadline: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { max_file: 5 * 1024 * 1024, max_files: 20_000, deadline: Duration::from_secs(10) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Start,
    End,
    /// The files as they were right before a rewind (what "Undo rewind" brings back), or right before an Undo.
    Rewind,
    /// A turn's start snapshot that finished after the agent had begun using tools: it may hold some of the turn's
    /// own changes, so the turn's start state is unknown ([`match_turns`]). Older coools ignore the ref.
    Late,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Start => "start",
            Kind::End => "end",
            Kind::Rewind => "rewind",
            Kind::Late => "late",
        }
    }
    fn parse(s: &str) -> Option<Kind> {
        Some(match s {
            "start" => Kind::Start,
            "end" => Kind::End,
            "rewind" => Kind::Rewind,
            "late" => Kind::Late,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Snap {
    pub ts: u64,
    pub kind: Kind,
    pub commit: String,
    pub tree: String,
    /// HEAD when it was taken ("-": none yet).
    pub head: String,
    pub refname: String,
    /// A start snapshot's prompt, as the app saw it ([`prompt_key`]): which turn it belongs to. None: not recorded
    /// (a checkpoint from before coool 0.8.2, or another kind).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
}

/// A prompt's identity, the same from the app's prompt event and from the transcript's turn (both as one line of
/// at most 160 characters, as the Changes engine keeps it): 16 hex digits of its SHA-256.
pub fn prompt_key(text: &str) -> String {
    use sha2::Digest;
    let h = sha2::Sha256::digest(crate::util::one_line(text, 160).as_bytes());
    h.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// A turn as checkpoints are matched to it: its prompt's time (transcript) and, when known, its prompt's identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnAt {
    pub ts: u64,
    pub key: Option<String>,
}

impl TurnAt {
    pub fn new(ts: u64, prompt: &str) -> TurnAt {
        TurnAt { ts, key: Some(prompt_key(prompt)) }
    }
}

impl From<u64> for TurnAt {
    fn from(ts: u64) -> TurnAt {
        TurnAt { ts, key: None }
    }
}

/// Why no snapshot was taken (shown in the Checkpoints card).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Skip {
    NotRepo,
    Home,
    EngineData,
    TooMany(usize),
    TooSlow,
    Failed(String),
}

impl Skip {
    pub fn reason(&self) -> String {
        match self {
            Skip::NotRepo => "This folder isn't in a git repository, so coool can't keep checkpoints of its files.".into(),
            Skip::Home => "This chat runs in your home folder: coool doesn't keep checkpoints of it.".into(),
            Skip::EngineData => "This folder is a 3D engine's data folder: coool doesn't run git there.".into(),
            Skip::TooMany(n) => format!("{n} untracked files here (over 20,000): coool doesn't keep checkpoints of a folder this big."),
            Skip::TooSlow => "Recording the folder took over 10 seconds, so coool stopped (no checkpoint this time).".into(),
            Skip::Failed(e) => format!("git couldn't record a checkpoint: {e}"),
        }
    }
}

/// `key` ("claude:<id>") as one ref name component.
pub fn key_component(key: &str) -> String {
    let mut s: String = key.chars().map(|c| if c == ':' { '-' } else if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' }).collect();
    while s.contains("..") {
        s = s.replace("..", "__");
    }
    if s.starts_with('.') || s.is_empty() {
        s.insert(0, '_');
    }
    if s.ends_with(".lock") || s.ends_with('.') {
        s.push('_');
    }
    s
}

pub fn ref_name(key: &str, ts: u64, kind: Kind) -> String {
    format!("{PREFIX}{}/{ts:013}-{}", key_component(key), kind.word())
}

/// (chat component, ts, kind) of a checkpoint ref.
pub fn parse_ref(r: &str) -> Option<(String, u64, Kind)> {
    let rest = r.strip_prefix(PREFIX)?;
    let (chat, leaf) = rest.rsplit_once('/')?;
    let (ts, kind) = leaf.split_once('-')?;
    Some((chat.to_string(), ts.parse().ok()?, Kind::parse(kind)?))
}

// ------------------------------------------------------------------------------------------------ git

#[derive(Debug)]
pub enum GitErr {
    Timeout,
    Failed(String),
}

impl std::fmt::Display for GitErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GitErr::Timeout => write!(f, "git took too long"),
            GitErr::Failed(e) => write!(f, "{e}"),
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Tests: variables as if coool had been started with them (what git must never see).
    pub(crate) static INHERITED: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// Tests: told each phase of a snapshot ("listing": right before the folder is listed, "listed": right after).
    pub(crate) static PHASE: std::cell::RefCell<Option<Box<dyn Fn(&str)>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn phase(p: &str) {
    PHASE.with(|f| {
        if let Some(f) = f.borrow().as_ref() {
            f(p)
        }
    });
}
#[cfg(not(test))]
fn phase(_: &str) {}

/// Whose git settings a call reads. Never anything from the environment coool was started in: every `GIT_*` variable
/// it inherited is taken out first ([`command`]), so no `GIT_DIR`, `GIT_CONFIG_*`, `GIT_INDEX_FILE` or the like steers
/// a call.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Cfg {
    /// The repository's own settings only (its `.git/config`, or the sandbox's): no system or global file
    /// (`GIT_CONFIG_NOSYSTEM`, `GIT_CONFIG_GLOBAL=/dev/null`), no system attributes. Every call that reads or writes
    /// objects and refs, and every call in coool's own git folder ([`Sandbox`]), whose config defines no program.
    Own,
    /// The person's effective settings (system and global too): only to read a few values ([`Sandbox::new`]), never
    /// for a call that could run something.
    Person,
}

/// The `git` command for one call in `dir`: inherited `GIT_*` gone, prompts, hooks and fsmonitor off.
fn command(dir: &Path, args: &[&str], env: &[(&str, &str)], cfg: Cfg) -> Command {
    crate::changes::git::SPAWNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut c = Command::new("git");
    crate::gitcfg::quiet(&mut c);
    c.arg("-c").arg("core.fsmonitor=false").arg("-c").arg("core.hooksPath=/dev/null").arg("-C").arg(dir).args(args);
    #[allow(unused_mut)]
    let mut names: Vec<std::ffi::OsString> = std::env::vars_os().map(|(k, _)| k).collect();
    #[cfg(test)]
    INHERITED.with(|i| {
        for (k, v) in i.borrow().iter() {
            c.env(k, v);
            names.push(k.into());
        }
    });
    for k in names {
        if k.as_encoded_bytes().starts_with(b"GIT_") {
            c.env_remove(&k);
        }
    }
    c.env("GIT_TERMINAL_PROMPT", "0").env("GIT_EDITOR", "true").env("GIT_OPTIONAL_LOCKS", "0").env("GIT_ATTR_NOSYSTEM", "1").env("GIT_NO_REPLACE_OBJECTS", "1");
    if cfg == Cfg::Own {
        c.env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_CONFIG_GLOBAL", "/dev/null");
    }
    for (k, v) in env {
        c.env(k, v);
    }
    c
}

/// git's message, with any credential in a URL in it as `***`.
fn failed(args: &[&str], err: &[u8]) -> GitErr {
    GitErr::Failed(crate::util::redact(&format!("git {}: {}", args.first().unwrap_or(&""), String::from_utf8_lossy(err).trim())))
}

/// One git call in `dir` ([`Cfg::Own`]), killed at `deadline`. Never prompts, never runs hooks or fsmonitor programs.
pub fn git(dir: &Path, args: &[&str], env: &[(&str, &str)], input: Option<Vec<u8>>, deadline: Instant) -> Result<Vec<u8>, GitErr> {
    git_as(dir, args, env, input, deadline, Cfg::Own)
}

pub fn git_as(dir: &Path, args: &[&str], env: &[(&str, &str)], input: Option<Vec<u8>>, deadline: Instant, cfg: Cfg) -> Result<Vec<u8>, GitErr> {
    let mut out = Vec::new();
    git_stream(dir, args, env, input, deadline, cfg, &mut |chunk| {
        out.extend_from_slice(chunk);
        true
    })?;
    Ok(out)
}

/// A git call whose output is handed to `f` as it comes (`f` false: enough, the call is stopped and this is Ok).
pub fn git_stream(dir: &Path, args: &[&str], env: &[(&str, &str)], input: Option<Vec<u8>>, deadline: Instant, cfg: Cfg, f: &mut dyn FnMut(&[u8]) -> bool) -> Result<(), GitErr> {
    let mut c = command(dir, args, env, cfg);
    c.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut ch = c.spawn().map_err(|e| GitErr::Failed(format!("couldn't run git: {e}")))?;
    if let Some(i) = input {
        let mut w = ch.stdin.take().unwrap();
        std::thread::spawn(move || {
            let _ = w.write_all(&i);
        });
    }
    let mut so = ch.stdout.take().unwrap();
    let mut se = ch.stderr.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut b = vec![0u8; 64 * 1024];
        loop {
            match so.read(&mut b) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(b[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    let err = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = (&mut se).take(1 << 20).read_to_end(&mut b);
        let _ = std::io::copy(&mut se, &mut std::io::sink());
        b
    });
    let stop = |ch: &mut std::process::Child| {
        let _ = ch.kill();
        let _ = ch.wait();
    };
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            stop(&mut ch);
            return Err(GitErr::Timeout);
        }
        match rx.recv_timeout(left.min(Duration::from_millis(50))) {
            Ok(chunk) => {
                if !f(&chunk) {
                    stop(&mut ch);
                    return Ok(());
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let status = loop {
        match ch.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() >= deadline => {
                stop(&mut ch);
                return Err(GitErr::Timeout);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(2)),
            Err(e) => return Err(GitErr::Failed(e.to_string())),
        }
    };
    let err = err.join().unwrap_or_default();
    if !status.success() {
        return Err(failed(args, &err));
    }
    Ok(())
}

/// [`git_stream`] of a `-z` listing, each NUL-terminated record handed to `f` whole (`f` false: enough).
fn git_records(dir: &Path, args: &[&str], env: &[(&str, &str)], deadline: Instant, f: &mut dyn FnMut(&[u8]) -> bool) -> Result<(), GitErr> {
    let mut pending: Vec<u8> = Vec::new();
    let mut go = true;
    git_stream(dir, args, env, None, deadline, Cfg::Own, &mut |chunk| {
        pending.extend_from_slice(chunk);
        let mut start = 0;
        while let Some(i) = pending[start..].iter().position(|&b| b == 0) {
            if !f(&pending[start..start + i]) {
                go = false;
                return false;
            }
            start += i + 1;
        }
        pending.drain(..start);
        true
    })?;
    if go && !pending.is_empty() {
        f(&pending);
    }
    Ok(())
}

/// A folder of coool's own in the temporary folder: always a new one (never one already there), private (0700),
/// with a name nobody can guess ([`crate::util::private_temp_dir`]).
pub fn private_dir(prefix: &str) -> std::io::Result<PathBuf> {
    crate::util::private_temp_dir(prefix)
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(10)
}

fn text(b: Vec<u8>) -> String {
    String::from_utf8_lossy(&b).trim().to_string()
}

/// The repository a chat folder is in.
#[derive(Clone, Debug)]
pub struct Repo {
    pub top: PathBuf,
    pub git_dir: PathBuf,
    /// The chat's folder, relative to `top` ("" when it is the top).
    pub rel: String,
    /// The repository's shared git folder (the main checkout's, for a linked worktree): where its objects are.
    pub common: PathBuf,
}

impl Repo {
    /// The pathspec of the chat's folder (from the top).
    fn scope(&self) -> String {
        if self.rel.is_empty() { ".".into() } else { format!(":(top,literal){}", self.rel) }
    }
    /// A path from the top, as a full path.
    pub fn abs(&self, path: &str) -> PathBuf {
        self.top.join(path)
    }
}

/// The folder's repository. None when it isn't in one.
pub fn repo_of(folder: &Path) -> Option<Repo> {
    if crate::project::in_engine_data(folder) {
        return None;
    }
    let o = String::from_utf8_lossy(&git(folder, &["rev-parse", "--path-format=absolute", "--show-toplevel", "--absolute-git-dir", "--git-common-dir", "--show-prefix"], &[], None, soon()).ok()?).into_owned();
    let mut l = o.lines();
    let top = PathBuf::from(l.next()?);
    let git_dir = PathBuf::from(l.next()?);
    let common = PathBuf::from(l.next()?);
    let rel = l.next().unwrap_or("").trim().trim_end_matches('/').to_string();
    Some(Repo { top, git_dir, rel, common })
}

/// The chat's snapshots, oldest first.
pub fn list(folder: &Path, key: &str) -> Vec<Snap> {
    list_prefix(folder, &format!("{PREFIX}{}/", key_component(key)))
}

fn list_prefix(folder: &Path, prefix: &str) -> Vec<Snap> {
    let Ok(o) = git(folder, &["for-each-ref", "--format=%(refname)%00%(objectname)%00%(tree)%00%(subject)", prefix], &[], None, soon()) else { return Vec::new() };
    let mut v: Vec<Snap> = String::from_utf8_lossy(&o)
        .lines()
        .filter_map(|l| {
            let mut p = l.split('\0');
            let (r, c, t, s) = (p.next()?, p.next()?, p.next()?, p.next().unwrap_or(""));
            let (_, ts, kind) = parse_ref(r)?;
            let head = s.split(" head ").nth(1).and_then(|h| h.split_whitespace().next()).unwrap_or("-").to_string();
            let prompt = s.split(" prompt ").nth(1).and_then(|k| k.split_whitespace().next()).filter(|k| k.len() == 16 && k.chars().all(|c| c.is_ascii_hexdigit())).map(str::to_string);
            Some(Snap { ts, kind, commit: c.into(), tree: t.into(), head, refname: r.into(), prompt })
        })
        .collect();
    v.sort_by_key(|s| (s.ts, s.kind));
    v
}

// ------------------------------------------------------------------------------------------------ coool's own git folder

/// Git LFS's filter, as coool runs it (never the repository's own `filter.lfs.*` settings).
pub(crate) const LFS_CONFIG: &[(&str, &str)] = &[("filter.lfs.process", "git-lfs filter-process"), ("filter.lfs.smudge", "git-lfs smudge -- %f"), ("filter.lfs.clean", "git-lfs clean -- %f"), ("filter.lfs.required", "true")];

/// `program` is an executable file on the PATH (looked up, never run).
fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| {
        std::env::split_paths(&p).any(|d| {
            let f = d.join(program);
            std::fs::metadata(&f).is_ok_and(|m| m.is_file() && std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0)
        })
    })
}

/// The person's settings a checkout or a snapshot converts or lists with: values only (never a command), read once.
const VALUES: &[&str] = &["autocrlf", "eol", "safecrlf", "checkroundtripencoding", "ignorecase", "precomposeunicode", "filemode", "symlinks", "trustctime", "checkstat", "excludesfile", "attributesfile"];

/// A git folder of coool's own (a private temporary folder, removed when dropped) for every git call that converts
/// content: a snapshot's `git add` and `git status` (with the repository's working tree and a copy of its index) and a
/// rewind's checkouts and hashes. Its config is written here: the repository's objects (`objects/info/alternates`;
/// a snapshot writes into the repository's own object folder), copies of `info/attributes`, `info/exclude` and the
/// person's attributes file, of the person's settings only the values above, and of filters only Git LFS's, pinned to
/// the `git-lfs` program. Every call runs with no system or global config ([`Cfg::Own`]) and none of the inherited
/// `GIT_*`: so the repository's `.git/config`, the person's global config and the environment can't name a program
/// for it, and a filter attribute naming anything but `lfs` (whatever its name, "set" included) runs nothing.
pub struct Sandbox {
    pub(crate) dir: PathBuf,
    /// `-c` settings for every call.
    pub(crate) config: Vec<String>,
    /// `git-lfs` is installed (on the PATH).
    pub(crate) lfs: bool,
    objects: PathBuf,
    top: PathBuf,
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Sandbox {
    pub fn new(repo: &Repo) -> Result<Sandbox, String> {
        let fail = |e: std::io::Error| format!("coool couldn't prepare its own git folder ({e})");
        let dir = private_dir("coool-git").map_err(fail)?;
        let mut sb = Sandbox { dir, config: Vec::new(), lfs: on_path("git-lfs"), objects: repo.common.join("objects"), top: repo.top.clone() };
        for d in ["objects/info", "refs", "info"] {
            std::fs::create_dir_all(sb.dir.join(d)).map_err(fail)?;
        }
        let head = git(&repo.top, &["rev-parse", "-q", "--verify", "HEAD^{commit}"], &[], None, soon()).map(text).ok().filter(|h| h.len() >= 40 && h.chars().all(|c| c.is_ascii_hexdigit()));
        std::fs::write(sb.dir.join("HEAD"), head.map(|h| format!("{h}\n")).unwrap_or_else(|| "ref: refs/heads/coool\n".into())).map_err(fail)?;
        // Read once, as values, from the person's own settings (reading runs nothing).
        let mut values: HashMap<String, String> = HashMap::new();
        let re = format!("^(core\\.({})|extensions\\.objectformat)$", VALUES.join("|"));
        if let Ok(o) = git_as(&repo.top, &["config", "-z", "--path", "--get-regexp", &re], &[], None, soon(), Cfg::Person) {
            for e in o.split(|&b| b == 0) {
                let s = String::from_utf8_lossy(e);
                if let Some((k, v)) = s.split_once('\n') {
                    values.insert(k.to_ascii_lowercase(), v.to_string());
                }
            }
        }
        let mut cfg = String::from("[core]\n\trepositoryformatversion = 1\n\tbare = true\n");
        if let Some(f) = values.get("extensions.objectformat").filter(|f| !f.is_empty() && f.chars().all(|c| c.is_ascii_alphanumeric())) {
            cfg.push_str(&format!("[extensions]\n\tobjectformat = {f}\n"));
        }
        std::fs::write(sb.dir.join("config"), cfg).map_err(fail)?;
        std::fs::write(sb.dir.join("objects/info/alternates"), format!("{}\n", sb.objects.display())).map_err(fail)?;
        for f in ["info/attributes", "info/exclude"] {
            if let Ok(a) = std::fs::read(repo.common.join(f)) {
                std::fs::write(sb.dir.join(f), a).map_err(fail)?;
            }
        }
        let global = values
            .get("core.attributesfile")
            .map(PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty())
            .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| dirs::home_dir().map(|h| h.join(".config"))).map(|c| c.join("git/attributes")));
        let attrs = sb.dir.join("global-attributes");
        std::fs::write(&attrs, global.and_then(|g| std::fs::read(g).ok()).unwrap_or_default()).map_err(fail)?;
        sb.config.push(format!("core.attributesFile={}", attrs.display()));
        for k in VALUES.iter().filter(|k| **k != "attributesfile") {
            if let Some(v) = values.get(&format!("core.{k}")).filter(|v| v.len() < 4096 && !v.contains(['\n', '\0'])) {
                sb.config.push(format!("core.{k}={v}"));
            }
        }
        for (k, v) in LFS_CONFIG {
            sb.config.push(format!("{k}={v}"));
        }
        sb.config.push(format!("lfs.storage={}", repo.common.join("lfs").display()));
        Ok(sb)
    }

    pub fn path(&self) -> &Path {
        &self.dir
    }

    /// git in the sandbox with `extra` settings first (`-c`), in `cwd`.
    pub(crate) fn run(&self, cwd: &Path, extra: &[String], args: &[&str], env: &[(&str, &str)], input: Option<Vec<u8>>, deadline: Instant) -> Result<Vec<u8>, GitErr> {
        let a = self.args(extra, args);
        let a: Vec<&str> = a.iter().map(String::as_str).collect();
        let d = self.dir.to_string_lossy().into_owned();
        let mut e = vec![("GIT_DIR", d.as_str())];
        e.extend_from_slice(env);
        git(cwd, &a, &e, input, deadline)
    }

    fn args(&self, extra: &[String], args: &[&str]) -> Vec<String> {
        let mut a: Vec<String> = Vec::new();
        for c in self.config.iter().chain(extra) {
            a.push("-c".into());
            a.push(c.clone());
        }
        a.extend(args.iter().map(|s| s.to_string()));
        a
    }

    /// The environment of a call on the repository's working tree with the index `index`: objects written into the
    /// repository's own object folder.
    fn work_env<'a>(&'a self, index: &'a str, objects: &'a str, top: &'a str) -> [(&'a str, &'a str); 3] {
        [("GIT_WORK_TREE", top), ("GIT_INDEX_FILE", index), ("GIT_OBJECT_DIRECTORY", objects)]
    }
}

/// The folder's working tree as a tree object (tracked changes and untracked files that aren't ignored, within
/// `folder`; the rest of the repository as the person's index has it), and what was left out of it ([`Omitted`]:
/// ignored names, untracked files over the size limit, folders git doesn't go into). Every git call runs in coool's own
/// git folder ([`Sandbox`]: no filter program but Git LFS's), and the folder is listed once (`git status`, untracked and
/// ignored together), so a name is classed once: in the tree or in the list. Writes blobs and trees, nothing else.
///
/// `acp` (an OpenCode or Antigravity chat, whose commands can read the repository's objects): no secret-named file
/// (the walls' list, [`crate::chat::acp::policy::secret`]) within `folder` is hashed into the repository. Before either
/// `git add`, tracked ones are taken out of the temporary index (so `add -u` doesn't see them) and untracked ones are
/// left out of the list; all of them go into [`Omitted`] (a rewind leaves them, as files the checkpoint doesn't cover).
pub fn write_tree(folder: &Path, repo: &Repo, lim: &Limits, deadline: Instant, acp: bool) -> Result<(String, Omitted), Skip> {
    let fail = |e: GitErr| match e {
        GitErr::Timeout => Skip::TooSlow,
        GitErr::Failed(m) => Skip::Failed(m),
    };
    let sb = Sandbox::new(repo).map_err(Skip::Failed)?;
    let extra = ["core.bare=false".to_string()];
    let attempt = |seed: bool| -> Result<(String, Omitted), Skip> {
        let idx = sb.dir.join(if seed { "index" } else { "index-empty" });
        let person = repo.git_dir.join("index");
        if seed && person.is_file() {
            std::fs::copy(&person, &idx).map_err(|e| Skip::Failed(format!("couldn't copy the index: {e}")))?;
        }
        let (ip, op, tp) = (idx.to_string_lossy().into_owned(), sb.objects.to_string_lossy().into_owned(), sb.top.to_string_lossy().into_owned());
        let env = sb.work_env(&ip, &op, &tp);
        let is_secret = |p: &[u8]| crate::chat::acp::policy::secret(Path::new(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(p)));
        if acp {
            // Tracked secret-named files in the folder: out of the temporary index before `add -u` (never hashed).
            let a = sb.args(&extra, &["ls-files", "-z", "--full-name", "--", "."]);
            let a: Vec<&str> = a.iter().map(String::as_str).collect();
            let d = sb.dir.to_string_lossy().into_owned();
            let mut e = vec![("GIT_DIR", d.as_str())];
            e.extend_from_slice(&env);
            let mut out: Vec<u8> = Vec::new();
            git_records(folder, &a, &e, deadline, &mut |r| {
                if !r.is_empty() && is_secret(r) {
                    out.extend_from_slice(r);
                    out.push(0);
                }
                true
            })
            .map_err(fail)?;
            if !out.is_empty() {
                sb.run(&repo.top, &extra, &["update-index", "--force-remove", "-z", "--stdin"], &env, Some(out), deadline).map_err(fail)?;
            }
        }
        match sb.run(folder, &extra, &["add", "-u", "--", "."], &env, None, deadline) {
            // Nothing tracked here yet.
            Err(GitErr::Failed(m)) if m.contains("did not match any file") => {}
            r => {
                r.map_err(fail)?;
            }
        }
        phase("listing");
        // One listing: each name is untracked ("??"), ignored ("!!") or tracked, at one look.
        let mut omitted = Collect::default();
        let mut untracked: Vec<Vec<u8>> = Vec::new();
        let mut count = 0usize;
        let mut skip_next = false;
        // The command wall's temp folder: `.coool-tmp` as the first component of a path within the folder (records'
        // paths are the repository top's).
        let prefix = crate::chat::walls::prefix_in(folder, &repo.top);
        let tmp = |p: &[u8]| crate::chat::walls::in_work_tmp_at(&String::from_utf8_lossy(p), &prefix);
        let a = sb.args(&extra, &["status", "--porcelain=v1", "-z", "--ignored=matching", "--untracked-files=all", "--ignore-submodules=all", "--no-renames", "--", "."]);
        let a: Vec<&str> = a.iter().map(String::as_str).collect();
        let d = sb.dir.to_string_lossy().into_owned();
        let mut e = vec![("GIT_DIR", d.as_str())];
        e.extend_from_slice(&env);
        git_records(folder, &a, &e, deadline, &mut |r| {
            if std::mem::take(&mut skip_next) || r.is_empty() {
                return true;
            }
            // A rename's or copy's entry is followed by its source path.
            if matches!(r.first(), Some(b'R' | b'C')) {
                skip_next = true;
            }
            if let Some(p) = r.strip_prefix(b"!! ") {
                if !tmp(p) {
                    omitted.push(p.to_vec());
                }
            } else if let Some(p) = r.strip_prefix(b"?? ") {
                if tmp(p) {
                    // The command wall's temp folders (git ignores them by their own `.gitignore`; skipped here too).
                } else if p.ends_with(b"/") || (acp && is_secret(p)) {
                    // A folder git doesn't go into (another repository); an ACP chat's secret-named file.
                    omitted.push(p.to_vec());
                } else {
                    count += 1;
                    if count <= lim.max_files {
                        untracked.push(p.to_vec());
                    }
                }
            }
            true
        })
        .map_err(fail)?;
        phase("listed");
        if count > lim.max_files {
            return Err(Skip::TooMany(count));
        }
        let mut list = Vec::new();
        for n in untracked {
            let rel = Path::new(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(&n));
            match std::fs::symlink_metadata(repo.top.join(rel)) {
                Ok(m) if m.is_file() && m.len() > lim.max_file => {
                    omitted.push(n);
                    continue;
                }
                Ok(_) => {}
                Err(_) => continue,
            }
            list.extend_from_slice(&n);
            list.push(0);
        }
        if !list.is_empty() {
            let mut e2 = env.to_vec();
            e2.push(("GIT_LITERAL_PATHSPECS", "1"));
            sb.run(&repo.top, &extra, &["add", "--pathspec-from-file=-", "--pathspec-file-nul"], &e2, Some(list), deadline).map_err(fail)?;
        }
        Ok((text(sb.run(folder, &extra, &["write-tree"], &env, None, deadline).map_err(fail)?), omitted.finish()))
    };
    match attempt(true) {
        // A copy of an index that leans on files beside it (a split index) can't be read from elsewhere: start empty.
        Err(Skip::Failed(_)) => attempt(false),
        r => r,
    }
}

/// Records the folder for chat `key` (see the module doc). `record`: under a ref; else only the commit (a preview).
pub fn snapshot(folder: &Path, key: &str, kind: Kind, ts: u64, lim: &Limits, record: bool) -> Result<(Snap, bool), Skip> {
    snapshot_for(folder, key, kind, ts, lim, record, None)
}

/// [`snapshot`] of a turn's start, recording its prompt's identity ([`prompt_key`]) in the commit's subject.
pub fn snapshot_for(folder: &Path, key: &str, kind: Kind, ts: u64, lim: &Limits, record: bool, prompt: Option<&str>) -> Result<(Snap, bool), Skip> {
    snapshot_as(folder, key, kind, ts, lim, record, prompt, acp_key(key))
}

/// A checkpoint key of an ACP chat (OpenCode, Antigravity: `opencode:<session>`), whose snapshots leave secret-named
/// files out ([`write_tree`]).
pub fn acp_key(key: &str) -> bool {
    key.split_once(':').is_some_and(|(p, _)| matches!(p, "opencode" | "antigravity"))
}

/// [`snapshot_for`], told whether the chat is an ACP chat (`acp`: its key may not be known yet, "pending").
#[allow(clippy::too_many_arguments)]
pub fn snapshot_as(folder: &Path, key: &str, kind: Kind, ts: u64, lim: &Limits, record: bool, prompt: Option<&str>, acp: bool) -> Result<(Snap, bool), Skip> {
    let acp = acp || acp_key(key);
    let prompt = prompt.map(prompt_key);
    let deadline = Instant::now() + lim.deadline;
    if dirs::home_dir().is_some_and(|h| crate::changes::canonical_root(&h) == crate::changes::canonical_root(folder)) || folder == Path::new("/") {
        return Err(Skip::Home);
    }
    if crate::project::in_engine_data(folder) {
        return Err(Skip::EngineData);
    }
    let Some(repo) = repo_of(folder) else { return Err(Skip::NotRepo) };
    let (tree, omitted) = write_tree(folder, &repo, lim, deadline, acp)?;
    let omitted = Some(omitted);
    let head = git(folder, &["rev-parse", "-q", "--verify", "HEAD^{commit}"], &[], None, deadline).map(text).unwrap_or_else(|_| "-".into());
    let head = if head.is_empty() { "-".to_string() } else { head };
    let refname = ref_name(key, ts, kind);
    let last = list(folder, key).into_iter().filter(|s| s.kind != Kind::Rewind).next_back();
    let (commit, reused) = match last {
        Some(l) if l.tree == tree && l.head == head && l.prompt == prompt && omitted_of(&repo, &l.commit) == omitted => (l.commit, true),
        _ => {
            let mut msg = format!("coool checkpoint {} head {head}{}\n\n", kind.word(), prompt.as_ref().map(|k| format!(" prompt {k}")).unwrap_or_default());
            match &omitted {
                Some(o) => msg.push_str(&o.encode()),
                None => msg.push_str("omitted: unknown\n"),
            }
            let env = [("GIT_AUTHOR_NAME", "coool"), ("GIT_AUTHOR_EMAIL", "checkpoints@coool.invalid"), ("GIT_COMMITTER_NAME", "coool"), ("GIT_COMMITTER_EMAIL", "checkpoints@coool.invalid")];
            let c = git(folder, &["commit-tree", "--no-gpg-sign", &tree, "-F", "-"], &env, Some(msg.into_bytes()), deadline).map_err(|e| Skip::Failed(e.to_string()))?;
            (text(c), false)
        }
    };
    if record {
        git(folder, &["update-ref", &refname, &commit], &[], None, deadline).map_err(|e| Skip::Failed(e.to_string()))?;
    }
    Ok((Snap { ts, kind, commit, tree, head, refname, prompt }, reused))
}

/// An omitted list as it is collected, kept to what it can store as it goes (never the whole listing in memory): the
/// smallest names (bytes order), at most [`MAX_OMITTED`] of them and [`MAX_OMITTED_BYTES`]; past either, the names from
/// the first one dropped on are left out ([`Omitted::truncated`]).
#[derive(Default)]
struct Collect {
    names: std::collections::BTreeSet<Vec<u8>>,
    bytes: usize,
    /// The smallest name dropped: everything from it on is out.
    cut: Option<Vec<u8>>,
}

impl Collect {
    fn push(&mut self, n: Vec<u8>) {
        if n.is_empty() || self.cut.as_ref().is_some_and(|c| n >= *c) || self.names.contains(&n) {
            return;
        }
        self.bytes += n.len() + 1;
        self.names.insert(n);
        while self.names.len() > MAX_OMITTED || self.bytes > MAX_OMITTED_BYTES {
            let Some(last) = self.names.pop_last() else { break };
            self.bytes -= last.len() + 1;
            self.cut = Some(last);
        }
    }
    fn finish(self) -> Omitted {
        Omitted { names: self.names.into_iter().collect(), truncated: self.cut.is_some() }
    }
}

/// Most names an omitted list stores, and most bytes; past either, it stores the first ones (in byte order) and says
/// it stopped ([`Omitted::truncated`]).
const MAX_OMITTED: usize = 20_000;
const MAX_OMITTED_BYTES: usize = 1 << 20;

/// What was in a folder but not in its snapshot, as names from the repository's top ("dir/" for a whole folder):
/// ignored files and folders (as git's ignore rules name them), untracked files over the size limit, and folders git
/// doesn't go into. Names are bytes, exactly as git gives them (`-z`): a name with a line break, a carriage return or
/// bytes that aren't UTF-8 is still one name, never two and never another.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Omitted {
    /// Sorted (bytes), without repeats.
    pub names: Vec<Vec<u8>>,
    /// The list was too long to store whole: it holds the first names in byte order, so it is complete only for
    /// paths up to its last name ([`Omitted::there_then`]).
    pub truncated: bool,
}

impl Omitted {
    #[cfg(test)]
    fn new(names: Vec<Vec<u8>>) -> Omitted {
        let mut c = Collect::default();
        for n in names {
            c.push(n);
        }
        c.finish()
    }

    /// Whether `path` (from the top) was in the folder then though not in the snapshot: `Some(true)` it is listed
    /// (or a folder above it is), `Some(false)` provably not, None the list stopped before it (it can't tell).
    pub fn there_then(&self, path: &str) -> Option<bool> {
        let p = path.as_bytes();
        // A name that covers `p` is `p` or a folder above it: either sorts at or before `p`.
        if self.names.iter().any(|o| o.as_slice() == p || (o.ends_with(b"/") && p.starts_with(o))) {
            return Some(true);
        }
        if self.truncated && self.names.last().is_none_or(|l| p > l.as_slice()) {
            return None;
        }
        Some(false)
    }

    /// The commit message's part: `omitted-z: <count>[ truncated]`, then the names NUL-separated, base64, in lines.
    fn encode(&self) -> String {
        use base64::Engine;
        let mut raw = Vec::new();
        for n in &self.names {
            raw.extend_from_slice(n);
            raw.push(0);
        }
        let b = base64::engine::general_purpose::STANDARD.encode(raw);
        let mut s = format!("omitted-z: {}{}\n", self.names.len(), if self.truncated { " truncated" } else { "" });
        for chunk in b.as_bytes().chunks(76) {
            s.push_str(std::str::from_utf8(chunk).unwrap_or_default());
            s.push('\n');
        }
        s
    }

    /// The part of a checkpoint commit's message after its subject. None: not known.
    fn decode(rest: &[u8]) -> Option<Omitted> {
        if let Some(r) = rest.strip_prefix(b"omitted-z: ") {
            use base64::Engine;
            let nl = r.iter().position(|&b| b == b'\n').unwrap_or(r.len());
            let head = std::str::from_utf8(&r[..nl]).ok()?;
            let (count, truncated) = match head.trim().split_once(' ') {
                Some((c, "truncated")) => (c, true),
                Some(_) => return None,
                None => (head.trim(), false),
            };
            let count: usize = count.parse().ok()?;
            let b64: Vec<u8> = r[nl.min(r.len())..].iter().copied().filter(|b| !b.is_ascii_whitespace()).collect();
            let raw = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
            let names: Vec<Vec<u8>> = if raw.is_empty() { Vec::new() } else { raw.strip_suffix(&[0])?.split(|&b| b == 0).map(<[u8]>::to_vec).collect() };
            return (names.len() == count).then_some(Omitted { names, truncated });
        }
        // A checkpoint from a coool 0.8.2 build before this format: one name per line. Its writer refused names with a
        // line break, so splitting on "\n" alone (a carriage return stays part of the name) reads it exactly.
        let r = rest.strip_prefix(b"omitted:")?;
        if r.starts_with(b" unknown") {
            return None;
        }
        let r = r.strip_prefix(b"\n").unwrap_or(r);
        Some(Omitted { names: r.split(|&b| b == b'\n').filter(|l| !l.is_empty()).map(<[u8]>::to_vec).collect(), truncated: false })
    }
}

/// The omitted list a checkpoint commit records ([`Omitted`]). None: not known (a checkpoint from before coool 0.8.2,
/// or one that couldn't tell).
pub fn omitted_of(repo: &Repo, commit: &str) -> Option<Omitted> {
    let raw = git(&repo.top, &["cat-file", "commit", commit], &[], None, soon()).ok()?;
    let at = raw.windows(2).position(|w| w == b"\n\n")? + 2;
    let msg = &raw[at..];
    let at = msg.windows(2).position(|w| w == b"\n\n")? + 2;
    Omitted::decode(&msg[at..])
}

/// Whether a start snapshot that finished at `finished` (epoch ms) is late: the chat's events since the prompt
/// (`since`) show the agent began a tool before then, so the snapshot may hold some of the turn's own changes.
pub fn late_start(since: &[crate::chat::ChatEvent], finished: u64) -> bool {
    since.iter().any(|e| matches!(e.kind, crate::chat::ChatEventKind::ToolStart { .. }) && e.ts <= finished)
}

/// Points a ref of chat `key` at a commit made before the chat's key was known.
pub fn put_ref(folder: &Path, key: &str, s: &Snap) -> Result<(), GitErr> {
    git(folder, &["update-ref", &ref_name(key, s.ts, s.kind), &s.commit], &[], None, soon()).map(|_| ())
}

fn delete_refs(folder: &Path, refs: &[String]) -> Result<(), GitErr> {
    if refs.is_empty() {
        return Ok(());
    }
    let input: String = refs.iter().map(|r| format!("delete {r}\n")).collect();
    git(folder, &["update-ref", "--stdin"], &[], Some(input.into_bytes()), soon()).map(|_| ())
}

/// The refs to drop so only the last `keep` turns (counted by their start snapshots) remain.
pub fn to_prune(snaps: &[Snap], keep: usize) -> Vec<String> {
    let starts: Vec<u64> = snaps.iter().filter(|s| matches!(s.kind, Kind::Start | Kind::Late)).map(|s| s.ts).collect();
    if starts.len() <= keep {
        return Vec::new();
    }
    let from = starts[starts.len() - keep];
    snaps.iter().filter(|s| s.ts < from).map(|s| s.refname.clone()).collect()
}

/// Drops chat `key`'s oldest snapshots past [`KEEP_TURNS`].
pub fn prune(folder: &Path, key: &str, keep: usize) -> usize {
    let d = to_prune(&list(folder, key), keep);
    if delete_refs(folder, &d).is_ok() { d.len() } else { 0 }
}

/// Drops every snapshot of chats that are gone (`alive(component)` false) and whose newest snapshot is older than
/// `older_ms` before `now`. Returns how many chats were dropped.
pub fn prune_gone(folder: &Path, alive: &dyn Fn(&str) -> bool, now: u64, older_ms: u64) -> usize {
    let mut by: HashMap<String, Vec<Snap>> = HashMap::new();
    for s in list_prefix(folder, PREFIX) {
        if let Some((c, ..)) = parse_ref(&s.refname) {
            by.entry(c).or_default().push(s);
        }
    }
    let mut n = 0;
    for (c, v) in by {
        let newest = v.iter().map(|s| s.ts).max().unwrap_or(0);
        if !alive(&c) && newest + older_ms < now {
            let refs: Vec<String> = v.into_iter().map(|s| s.refname).collect();
            if delete_refs(folder, &refs).is_ok() {
                n += 1;
            }
        }
    }
    n
}

// ------------------------------------------------------------------------------------------------ turns

/// A turn's snapshots: taken as its prompt was sent, and as it ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TurnSnaps {
    pub start: Option<Snap>,
    pub end: Option<Snap>,
    /// Its start snapshot finished after the agent began working ([`Kind::Late`]): `start` is None.
    pub late: bool,
}

/// How far before the transcript's time of a prompt its start snapshot may be (the app sees the prompt first).
const START_SLACK: u64 = 30_000;

/// The snapshots of each turn (`turns`: the prompts' times and identities, oldest first). Each start snapshot belongs
/// to exactly one turn: of the turns whose window holds it (from a little before the prompt, never before the previous
/// prompt, up to the next prompt), the one whose prompt it recorded ([`prompt_key`]) when one of them has it; else (an
/// older checkpoint, or a prompt the transcript words otherwise) the one whose prompt is nearest (a tie: the prompt at
/// or before it). A turn's start is the nearest start snapshot it owns; its end, the last end snapshot before the next
/// prompt. A turn without a start snapshot of its own, or whose start snapshot was late, has no start: neither the
/// previous turn's end nor another turn's start is a stand-in (the person may have changed files between the turns).
/// One pass over the snapshots (a binary search each), one over the turns.
pub fn match_turns(turns: &[TurnAt], snaps: &[Snap]) -> Vec<TurnSnaps> {
    let n = turns.len();
    let lo = |i: usize| turns[i].ts.saturating_sub(START_SLACK).max(if i == 0 { 0 } else { turns[i - 1].ts });
    let hi = |i: usize| turns.get(i + 1).map_or(u64::MAX, |t| t.ts);
    let holds = |i: usize, ts: u64| ts >= lo(i) && ts < hi(i);
    let mut start: Vec<Option<&Snap>> = vec![None; n];
    for s in snaps.iter().filter(|s| matches!(s.kind, Kind::Start | Kind::Late)) {
        let after = turns.partition_point(|t| t.ts <= s.ts);
        let cands: Vec<usize> = [after.checked_sub(1), (after < n).then_some(after)].into_iter().flatten().filter(|&i| holds(i, s.ts)).collect();
        let nearest = |v: &[usize]| v.iter().copied().min_by_key(|&i| (s.ts.abs_diff(turns[i].ts), turns[i].ts > s.ts));
        let by_key: Vec<usize> = cands.iter().copied().filter(|&i| s.prompt.is_some() && turns[i].key == s.prompt).collect();
        let Some(owner) = (if by_key.is_empty() { nearest(&cands) } else { nearest(&by_key) }) else { continue };
        let t = turns[owner].ts;
        if start[owner].is_none_or(|c| s.ts.abs_diff(t) < c.ts.abs_diff(t)) {
            start[owner] = Some(s);
        }
    }
    let ends: Vec<&Snap> = snaps.iter().filter(|s| s.kind == Kind::End).collect();
    let mut out: Vec<TurnSnaps> = Vec::with_capacity(n);
    for i in 0..n {
        let t = turns[i].ts;
        let from = start[i].map_or(t, |s| s.ts.min(t));
        let k = ends.partition_point(|e| e.ts < hi(i));
        let end = k.checked_sub(1).map(|k| ends[k]).filter(|e| e.ts >= from).cloned();
        let late = start[i].is_some_and(|s| s.kind == Kind::Late);
        out.push(TurnSnaps { start: start[i].filter(|_| !late).cloned(), end, late });
    }
    out
}

/// One path's change between two trees.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delta {
    /// 'A' (only in the second), 'D' (only in the first), 'M', 'T' (type changed); '?' a path whose name isn't
    /// UTF-8 (`path` is then only for showing: it may read the same as another path, so nothing acts on it).
    pub status: char,
    /// Relative to the repository's top.
    pub path: String,
}

/// What differs between two trees, within the chat's folder (paths relative to the repository's top).
pub fn diff_trees(repo: &Repo, a: &str, b: &str) -> Result<Vec<Delta>, GitErr> {
    if a == b {
        return Ok(Vec::new());
    }
    let scope = repo.scope();
    let o = git(&repo.top, &["diff-tree", "-r", "--no-renames", "--name-status", "-z", a, b, "--", &scope], &[], None, soon())?;
    let mut it = o.split(|&c| c == 0).filter(|x| !x.is_empty());
    let mut v = Vec::new();
    while let (Some(s), Some(p)) = (it.next(), it.next()) {
        let (status, path) = match std::str::from_utf8(p) {
            Ok(p) => (s.first().map(|&c| c as char).unwrap_or('M'), p.to_string()),
            Err(_) => ('?', String::from_utf8_lossy(p).into_owned()),
        };
        v.push(Delta { status, path });
    }
    Ok(v)
}

/// (mode, blob id) of each of `paths` (from the top) that is in `tree`. Err: git couldn't say (never read as "not
/// there": a path missing from the answer is one the tree doesn't have).
pub fn entries(repo: &Repo, tree: &str, paths: &[&str]) -> Result<HashMap<String, (String, String)>, GitErr> {
    let mut out = HashMap::new();
    for chunk in paths.chunks(500) {
        let mut args = vec!["ls-tree", "-r", "-z", tree, "--"];
        args.extend(chunk.iter().copied());
        let o = git(&repo.top, &args, &[("GIT_LITERAL_PATHSPECS", "1")], None, soon())?;
        for line in o.split(|&c| c == 0).filter(|x| !x.is_empty()) {
            // A name that isn't UTF-8 is never taken for the path it reads like.
            let Ok(s) = std::str::from_utf8(line) else { continue };
            let Some((meta, path)) = s.split_once('\t') else { continue };
            let mut m = meta.split(' ');
            if let (Some(mode), Some(_), Some(id)) = (m.next(), m.next(), m.next()) {
                out.insert(path.to_string(), (mode.to_string(), id.to_string()));
            }
        }
    }
    Ok(out)
}

/// The tree of a checkpoint commit.
pub fn tree_of(repo: &Repo, commit: &str) -> Option<String> {
    let t = text(git(&repo.top, &["rev-parse", "--verify", "-q", &format!("{commit}^{{tree}}")], &[], None, soon()).ok()?);
    (!t.is_empty()).then_some(t)
}

pub fn blob(repo: &Repo, id: &str) -> Option<Vec<u8>> {
    git(&repo.top, &["cat-file", "blob", id], &[], None, soon()).ok()
}

#[cfg(test)]
mod tests;
