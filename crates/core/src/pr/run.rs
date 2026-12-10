//! git and gh for the ship actions (APP_SPEC "Push and pull requests"): every call is a program with its own argument
//! list (never a shell string), runs with a time limit (killed when it runs over), asks for nothing (no terminal
//! prompt, no editor, gh's prompts off) and finds the programs on the person's login PATH (the app adopts it at start,
//! app/src-tauri/src/env.rs).
//!
//! Writes, all on the person's click only: [`push`] (`git push`, never forced, never tags) and [`pr_create`]
//! (`gh pr create`). Everything else reads; git reads use `--no-optional-locks`.

use super::{Gh, PrInfo, PushPlan, RepoState};
use anyhow::{Context, Result, anyhow, bail};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Local git reads.
pub const READ_LIMIT: Duration = Duration::from_secs(15);
/// `git push` (network, hooks).
pub const PUSH_LIMIT: Duration = Duration::from_secs(120);
/// gh reads (network).
pub const GH_LIMIT: Duration = Duration::from_secs(30);
/// `gh pr create`.
pub const CREATE_LIMIT: Duration = Duration::from_secs(60);

pub struct Out {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Runs `program args…` in `dir` with `env` added, killing it after `limit`. Err: it couldn't start, or ran over.
pub fn exec(program: &str, dir: &Path, args: &[String], env: &[(&str, &str)], limit: Duration) -> Result<Out> {
    if crate::project::in_engine_data(dir) {
        bail!("coool doesn't run {program} inside a 3D engine's data folder (.davids)");
    }
    let mut c = Command::new(program);
    c.args(args).current_dir(dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for (k, v) in env {
        c.env(k, v);
    }
    let mut ch = c.spawn().map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { anyhow!("{program} isn't installed (or isn't on your PATH)") } else { anyhow!("couldn't run {program}: {e}") })?;
    let mut so = ch.stdout.take().context("no stdout")?;
    let mut se = ch.stderr.take().context("no stderr")?;
    let ro = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = so.read_to_end(&mut b);
        b
    });
    let re = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = se.read_to_end(&mut b);
        b
    });
    let deadline = Instant::now() + limit;
    let status = loop {
        match ch.try_wait()? {
            Some(s) => break s,
            None if Instant::now() >= deadline => {
                let _ = ch.kill();
                let _ = ch.wait();
                let _ = (ro.join(), re.join());
                bail!("{program} {} didn't finish within {} s, so it was stopped", args.iter().find(|a| !a.starts_with('-')).map(String::as_str).unwrap_or(""), limit.as_secs());
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let stdout = String::from_utf8_lossy(&ro.join().unwrap_or_default()).into_owned();
    let stderr = String::from_utf8_lossy(&re.join().unwrap_or_default()).trim().to_string();
    Ok(Out { ok: status.success(), stdout, stderr })
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

/// git in `dir`, asking for nothing; reads take no optional locks.
pub fn git(dir: &Path, args: &[&str], limit: Duration) -> Result<Out> {
    let mut a = s(&["-c", "core.fsmonitor=false", "--no-optional-locks"]);
    a.extend(s(args));
    exec("git", dir, &a, &[("GIT_TERMINAL_PROMPT", "0"), ("GIT_EDITOR", "true"), ("GIT_OPTIONAL_LOCKS", "0"), ("LC_ALL", "C")], limit)
}

fn git_ok(dir: &Path, args: &[&str]) -> Option<String> {
    git(dir, args, READ_LIMIT).ok().filter(|o| o.ok).map(|o| o.stdout.trim().to_string())
}

/// gh in `dir`, with its prompts, colours and update notice off.
pub fn gh(dir: &Path, args: &[String], limit: Duration) -> Result<Out> {
    exec("gh", dir, args, &[("GH_PROMPT_DISABLED", "1"), ("GH_NO_UPDATE_NOTIFIER", "1"), ("GH_SPINNER_DISABLED", "1"), ("NO_COLOR", "1"), ("CLICOLOR", "0"), ("GIT_TERMINAL_PROMPT", "0")], limit)
}

/// The repository `dir` is in, as the ship actions see it (local reads only: no fetch, no network). `gh` and `pr` are
/// left for the caller ([`gh_status`], [`pr_for_branch`]).
pub fn read_state(dir: &Path) -> Result<RepoState> {
    let top = git_ok(dir, &["rev-parse", "--show-toplevel", "--absolute-git-dir"]).ok_or_else(|| anyhow!("not a git repository"))?;
    let mut l = top.lines();
    let root = l.next().unwrap_or_default().to_string();
    let gd = PathBuf::from(l.next().unwrap_or_default());
    let r = Path::new(&root);
    let mut st = RepoState { root: root.clone(), busy: crate::changes::git::busy_state(&gd), ..Default::default() };
    st.branch = git_ok(r, &["symbolic-ref", "--short", "-q", "HEAD"]).filter(|b| !b.is_empty());
    st.staged = git_ok(r, &["diff", "--cached", "--name-only", "-z"]).map(|o| o.split('\0').filter(|p| !p.is_empty()).count() as u32).unwrap_or(0);
    let remotes: Vec<String> = git_ok(r, &["remote"]).map(|o| o.lines().map(str::to_string).filter(|x| !x.is_empty() && !x.starts_with('-')).collect()).unwrap_or_default();
    if let Some(b) = &st.branch {
        let head = format!("refs/heads/{b}");
        if let Some(o) = git_ok(r, &["for-each-ref", "--format=%(upstream:remotename)%00%(upstream:remoteref)", &head]) {
            let mut p = o.split('\0');
            let (rn, rr) = (p.next().unwrap_or("").trim(), p.next().unwrap_or("").trim());
            if !rn.is_empty() && rn != "." && remotes.iter().any(|x| x == rn) {
                if let Some(ub) = rr.strip_prefix("refs/heads/") {
                    st.remote = Some(rn.to_string());
                    st.upstream_branch = Some(ub.to_string());
                }
            }
        }
    }
    st.remotes = remotes.len() as u32;
    if st.remote.is_none() {
        st.remote = super::pick_remote(&remotes);
    }
    if let Some(rm) = st.remote.clone() {
        st.remote_url = git_ok(r, &["remote", "get-url", "--", &rm]);
        st.github = st.remote_url.as_deref().is_some_and(super::is_github_url);
        st.default_branch = git_ok(r, &["symbolic-ref", "--short", "-q", &format!("refs/remotes/{rm}/HEAD")])
            .and_then(|d| d.strip_prefix(&format!("{rm}/")).map(str::to_string))
            .or_else(|| ["main", "master"].into_iter().find(|b| git_ok(r, &["rev-parse", "--verify", "-q", &format!("refs/remotes/{rm}/{b}")]).is_some()).map(str::to_string));
        if st.branch.is_some() {
            let tracked = st.upstream_branch.as_ref().map(|ub| format!("refs/remotes/{rm}/{ub}")).filter(|x| git_ok(r, &["rev-parse", "--verify", "-q", x]).is_some());
            st.upstream_known = tracked.is_some();
            st.ahead = match &tracked {
                Some(t) => git_ok(r, &["rev-list", "--count", &format!("{t}..HEAD")]),
                None => git_ok(r, &["rev-list", "--count", "HEAD", "--not", &format!("--remotes={rm}")]),
            }
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
            st.over_default = match &st.default_branch {
                Some(d) => git_ok(r, &["rev-list", "--count", &format!("refs/remotes/{rm}/{d}..HEAD")]).and_then(|n| n.parse().ok()).unwrap_or(st.ahead),
                None => st.ahead,
            };
        }
    }
    Ok(st)
}

/// Commit subjects (oldest first) and changed files of the branch since the default branch on the remote (or the
/// commits a push would send, when that isn't known), for the PR template.
pub fn branch_story(st: &RepoState) -> (Vec<String>, Vec<String>) {
    let r = Path::new(&st.root);
    let base = match (&st.remote, &st.default_branch) {
        (Some(rm), Some(d)) => Some(format!("refs/remotes/{rm}/{d}")),
        _ => None,
    };
    let range = base.as_ref().map(|b| format!("{b}..HEAD"));
    let subjects = match &range {
        Some(rg) => git_ok(r, &["log", "--reverse", "--format=%s", "-n", "200", rg]),
        None => git_ok(r, &["log", "--reverse", "--format=%s", "-n", &st.ahead.max(1).to_string(), "HEAD"]),
    }
    .map(|o| o.lines().map(str::to_string).collect())
    .unwrap_or_default();
    let files = match &base {
        Some(b) => git_ok(r, &["diff", "--name-only", &format!("{b}...HEAD")]),
        None => None,
    }
    .map(|o| o.lines().map(str::to_string).filter(|x| !x.is_empty()).collect())
    .unwrap_or_default();
    (subjects, files)
}

/// `git push` as planned ([`super::push_args`]): an explicit refspec (no `+`, so never forced), `--no-follow-tags`
/// (no tags), `-u` for a branch with no upstream yet.
pub fn push(root: &Path, plan: &PushPlan) -> Result<String> {
    let args = super::push_args(plan);
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let o = git(root, &a, PUSH_LIMIT)?;
    if !o.ok {
        bail!("{}", super::push_error(&o.stderr));
    }
    Ok(o.stderr)
}

/// Whether gh is there and signed in to github.com (`gh --version`, `gh auth status --hostname github.com`: reads).
pub fn gh_status(dir: &Path) -> Gh {
    match gh(dir, &s(&["--version"]), Duration::from_secs(10)) {
        Err(_) => return Gh::Missing,
        Ok(o) if !o.ok => return Gh::Missing,
        _ => {}
    }
    match gh(dir, &s(&["auth", "status", "--hostname", "github.com"]), Duration::from_secs(15)) {
        Ok(o) if o.ok => Gh::Ready,
        Ok(_) => Gh::SignedOut,
        Err(_) => Gh::Unknown,
    }
}

/// The JSON fields read for a PR (one `gh pr view`).
pub const VIEW_FIELDS: &str = "number,url,state,isDraft,title,headRefName,baseRefName,mergeable,statusCheckRollup,reviews,comments";

/// The open PR whose head is `branch` (`gh pr list --head`, then `gh pr view <number>`), None when there is none.
pub fn pr_for_branch(root: &Path, branch: &str) -> Result<Option<PrInfo>> {
    let o = gh(root, &[s(&["pr", "list", "--state", "open", "--limit", "1", "--json", "number"]), vec![format!("--head={branch}")]].concat(), GH_LIMIT)?;
    if !o.ok {
        bail!("{}", super::gh_error(&o.stderr));
    }
    let v: serde_json::Value = serde_json::from_str(o.stdout.trim()).context("gh pr list: unexpected output")?;
    let Some(n) = v.as_array().and_then(|a| a.first()).and_then(|p| p["number"].as_u64()) else { return Ok(None) };
    pr_view(root, n).map(Some)
}

/// `gh pr view <number> --json …` (the watcher's read).
pub fn pr_view(root: &Path, number: u64) -> Result<PrInfo> {
    let o = gh(root, &[s(&["pr", "view"]), vec![number.to_string()], s(&["--json", VIEW_FIELDS])].concat(), GH_LIMIT)?;
    if !o.ok {
        bail!("{}", super::gh_error(&o.stderr));
    }
    super::parse_view(&o.stdout)
}

/// `gh pr create --base=… --head=… --title=… --body-file=<temp file> [--draft]`: the body goes through a file of its
/// own (removed afterwards), the title as one `--title=` argument, nothing through a shell. Returns the PR's URL.
pub fn pr_create(root: &Path, base: &str, head: &str, title: &str, body: &str, draft: bool) -> Result<String> {
    let dir = std::env::temp_dir().join(format!("coool-pr-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)));
    std::fs::create_dir_all(&dir)?;
    let file = dir.join("body.md");
    let res = (|| {
        std::fs::write(&file, body)?;
        let args = super::create_args(base, head, title, &file.to_string_lossy(), draft);
        let o = gh(root, &args, CREATE_LIMIT)?;
        if !o.ok {
            bail!("{}", super::gh_error(&o.stderr));
        }
        o.stdout.lines().map(str::trim).find(|l| l.starts_with("https://")).map(str::to_string).ok_or_else(|| anyhow!("gh didn't say where the pull request is"))
    })();
    let _ = std::fs::remove_dir_all(&dir);
    res
}
