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
    exec_env(program, dir, args, env, &[], limit)
}

/// [`exec`], with `unset` taken out of the environment.
fn exec_env(program: &str, dir: &Path, args: &[String], env: &[(&str, &str)], unset: &[&str], limit: Duration) -> Result<Out> {
    if crate::project::in_engine_data(dir) {
        bail!("coool doesn't run {program} inside a 3D engine's data folder (.davids)");
    }
    let mut c = Command::new(program);
    c.args(args).current_dir(dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // Inherited `GIT_*` variables are dropped (GIT_DIR, GIT_CONFIG_*, GIT_SSH_COMMAND, GIT_TRACE…: a launch
    // environment could make git read another repository, run another program or write what it sends to a file);
    // only the ones set here reach git. The person's global and system config still apply (credential helpers).
    #[cfg_attr(not(test), allow(unused_mut))]
    let mut inherited: Vec<std::ffi::OsString> = std::env::vars_os().map(|(k, _)| k).collect();
    #[cfg(test)]
    EXTRA_ENV.with(|e| {
        for (k, v) in e.borrow().iter() {
            c.env(k, v);
            inherited.push(k.into());
        }
    });
    for k in inherited {
        if k.to_string_lossy().starts_with("GIT_") {
            c.env_remove(&k);
        }
    }
    for k in unset {
        c.env_remove(k);
    }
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
                bail!("{}", super::redact_text(&format!("{program} {} didn't finish within {} s, so it was stopped", args.iter().find(|a| !a.starts_with('-') && !a.contains('=')).map(String::as_str).unwrap_or(""), limit.as_secs())));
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
    let mut a = s(&crate::gitcfg::NO_AUTO_MAINTENANCE);
    a.extend(s(&["-c", "core.fsmonitor=false", "--no-optional-locks"]));
    a.extend(s(args));
    exec("git", dir, &a, &[("GIT_TERMINAL_PROMPT", "0"), ("GIT_EDITOR", "true"), ("GIT_OPTIONAL_LOCKS", "0"), ("LC_ALL", "C")], limit)
}

fn git_ok(dir: &Path, args: &[&str]) -> Option<String> {
    git(dir, args, READ_LIMIT).ok().filter(|o| o.ok).map(|o| o.stdout.trim().to_string())
}

#[cfg(test)]
thread_local! {
    /// Tests: a fake gh (a script) in place of the real one, for this thread only.
    pub(crate) static FAKE_GH: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    pub(crate) static EXTRA_ENV: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn gh_program() -> String {
    #[cfg(test)]
    if let Some(p) = FAKE_GH.with(|f| f.borrow().clone()) {
        return p.to_string_lossy().into_owned();
    }
    "gh".into()
}

/// gh in `dir`, with its prompts, colours and update notice off, and no `GH_REPO` / `GH_HOST` from the environment
/// (the repository is always named with `--repo`).
pub fn gh(dir: &Path, args: &[String], limit: Duration) -> Result<Out> {
    exec_env(&gh_program(), dir, args, &[("GH_PROMPT_DISABLED", "1"), ("GH_NO_UPDATE_NOTIFIER", "1"), ("GH_SPINNER_DISABLED", "1"), ("NO_COLOR", "1"), ("CLICOLOR", "0"), ("GIT_TERMINAL_PROMPT", "0")], &["GH_REPO", "GH_HOST"], limit)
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
    // The branch and its commit in one read (two reads could straddle a checkout). An unborn branch has no commit,
    // and rev-parse fails: its name from symbolic-ref, no commit.
    // (The commit first: `--symbolic-full-name` applies to the arguments after it.)
    match git_ok(r, &["rev-parse", "HEAD^{commit}", "--symbolic-full-name", "HEAD"]) {
        Some(o) => {
            let mut l = o.lines();
            st.head = l.next().map(str::trim).filter(|h| h.len() >= 40 && h.chars().all(|c| c.is_ascii_hexdigit())).map(str::to_string);
            st.branch = l.next().and_then(|b| b.trim().strip_prefix("refs/heads/")).filter(|b| !b.is_empty()).map(str::to_string);
        }
        None => st.branch = git_ok(r, &["symbolic-ref", "-q", "HEAD"]).and_then(|b| b.strip_prefix("refs/heads/").map(str::to_string)).filter(|b| !b.is_empty()),
    }
    st.staged = git_ok(r, &["diff", "--cached", "--name-only", "-z"]).map(|o| o.split('\0').filter(|p| !p.is_empty()).count() as u32).unwrap_or(0);
    if st.staged > 0 {
        st.index_tree = index_tree(&gd);
    }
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
        // Where a push really goes: every push URL (pushurl, else url; insteadOf / pushInsteadOf applied).
        let urls: Vec<String> = git_ok(r, &["remote", "get-url", "--push", "--all", "--", &rm]).map(|o| o.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()).unwrap_or_default();
        st.push_urls = urls.len() as u32;
        let full = urls.first().cloned();
        // The URL itself stays here: the page gets it with any credential as `***`, and a keyed id to check against.
        st.remote_url = full.as_deref().map(super::redact_url);
        st.remote_url_id = full.as_deref().map(|u| crate::util::keyed_hash(format!("coool remote url\0{u}").as_bytes()));
        st.push_url = full.clone().map(super::SecretUrl::new);
        st.github = full.as_deref().is_some_and(super::is_github_url);
        st.repo = full.as_deref().and_then(super::github_repo);
        st.default_branch = default_branch_of(r, &rm);
        // Where a PR opens: the repository `gh repo set-default` chose (`remote.<r>.gh-resolved`: "base" on that remote,
        // or an "owner/name"), else the one pushed to. Several choices: none (refused, not guessed).
        let resolved: Vec<(String, String)> = git_ok(r, &["config", "--get-regexp", r"^remote\..*\.gh-resolved$"])
            .map(|o| o.lines().filter_map(|l| l.split_once(' ')).filter_map(|(k, v)| Some((k.strip_prefix("remote.")?.strip_suffix(".gh-resolved")?.to_string(), v.trim().to_string()))).collect())
            .unwrap_or_default();
        let target: Option<(Option<String>, Option<String>)> = match &resolved[..] {
            [] => Some((Some(rm.clone()), st.repo.clone())),
            [(name, v)] if v == "base" && remotes.contains(name) => Some((Some(name.clone()), git_ok(r, &["remote", "get-url", "--", name]).as_deref().and_then(super::github_repo))),
            [(_, v)] => super::repo_name(v).map(|n| (remotes.iter().find(|x| git_ok(r, &["remote", "get-url", "--", x]).as_deref().and_then(super::github_repo).is_some_and(|g| g.eq_ignore_ascii_case(&n))).cloned(), Some(n))),
            _ => None,
        };
        let branch = st.push_branch().map(str::to_string);
        if let (Some((target_remote, Some(target_repo))), Some(b)) = (target, branch) {
            if let Some((repo, head)) = super::pr_target(st.repo.as_deref(), Some(&target_repo), &b) {
                st.pr_base = match target_remote.as_deref() {
                    Some(t) if t != rm => default_branch_of(r, t),
                    _ => st.default_branch.clone(),
                };
                st.pr_note = (repo.eq_ignore_ascii_case(st.repo.as_deref().unwrap_or("")) && resolved.is_empty())
                    .then(|| remotes.iter().filter(|x| **x != rm).filter_map(|x| git_ok(r, &["remote", "get-url", "--", x]).as_deref().and_then(super::github_repo)).find(|g| !g.eq_ignore_ascii_case(&repo)))
                    .flatten()
                    .map(|other| format!("To open it in {other} instead, run gh repo set-default {other} in this folder."));
                st.pr_repo = Some(repo);
                st.pr_head = Some(head);
            }
        }
        if st.branch.is_some() {
            let tracked = st.upstream_branch.as_ref().map(|ub| format!("refs/remotes/{rm}/{ub}")).filter(|x| git_ok(r, &["rev-parse", "--verify", "-q", x]).is_some());
            st.upstream_known = tracked.is_some();
            // Counted against the commit read above (not a live HEAD). A count git didn't give is unknown, never 0.
            let count = |range: &[&str]| git_ok(r, &[&["rev-list", "--count"][..], range].concat()).and_then(|n| n.parse::<u32>().ok());
            let ahead = match (&st.head, &tracked) {
                (None, _) => Some(0),
                (Some(h), Some(t)) => count(&[&format!("{t}..{h}")]),
                (Some(h), None) => count(&[h.as_str(), "--not", &format!("--remotes={rm}")]),
            };
            st.ahead_known = ahead.is_some();
            st.ahead = ahead.unwrap_or(0);
            st.behind = match (&st.head, &tracked) {
                (Some(h), Some(t)) => count(&[&format!("{h}..{t}")]),
                _ => None,
            };
            st.over_default = match &st.default_branch {
                Some(d) => st.head.as_ref().and_then(|h| count(&[&format!("refs/remotes/{rm}/{d}..{h}")])).unwrap_or(st.ahead),
                None => st.ahead,
            };
        }
    }
    Ok(st)
}

/// The tree of what is staged in the repository whose git folder is `gd`: `git write-tree` on a copy of its index
/// (never the person's index itself, whose cached trees write-tree would update).
fn index_tree(gd: &Path) -> Option<String> {
    let idx = gd.join("index");
    if !idx.is_file() {
        return None;
    }
    // The copy in a new directory of this user's only (mode 700, made exclusively), as a new file.
    let dir = crate::util::private_temp_dir("coool-pr-index").ok()?;
    let copy = dir.join("index");
    let made = (|| -> std::io::Result<()> {
        let mut from = std::fs::File::open(&idx)?;
        let mut to = std::fs::OpenOptions::new().write(true).create_new(true).open(&copy)?;
        std::io::copy(&mut from, &mut to)?;
        Ok(())
    })();
    let o = made.ok().and_then(|_| {
        let c = copy.to_string_lossy().into_owned();
        let gds = gd.to_string_lossy().into_owned();
        exec("git", gd, &s(&["-c", "gc.auto=0", "-c", "maintenance.auto=false", "-c", "gc.autoDetach=false", "-c", "core.fsmonitor=false", "write-tree"]), &[("GIT_DIR", gds.as_str()), ("GIT_INDEX_FILE", c.as_str()), ("GIT_TERMINAL_PROMPT", "0"), ("LC_ALL", "C")], READ_LIMIT).ok()
    });
    let _ = std::fs::remove_dir_all(&dir);
    o.filter(|o| o.ok).map(|o| o.stdout.trim().to_string()).filter(|t| !t.is_empty())
}

/// A remote's default branch: `refs/remotes/<rm>/HEAD`, else `main` / `master` when the remote has one.
fn default_branch_of(r: &Path, rm: &str) -> Option<String> {
    git_ok(r, &["symbolic-ref", "--short", "-q", &format!("refs/remotes/{rm}/HEAD")])
        .and_then(|d| d.strip_prefix(&format!("{rm}/")).map(str::to_string))
        .or_else(|| ["main", "master"].into_iter().find(|b| git_ok(r, &["rev-parse", "--verify", "-q", &format!("refs/remotes/{rm}/{b}")]).is_some()).map(str::to_string))
}

/// A commit id the page sent back, as git's full id (None: not a plain id, or not a commit here).
fn commit_id(r: &Path, id: &str) -> Option<String> {
    if !(4..=64).contains(&id.len()) || !id.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    git_ok(r, &["rev-parse", "--verify", "-q", &format!("{id}^{{commit}}")]).filter(|x| !x.is_empty())
}

/// Err (the sentence the person reads) unless the repository is still exactly what `seen` says the person saw: the
/// same branch, remote, push URL and remote branch ([`super::seen_mismatch`]; for a PR also its repository, head and
/// base), and HEAD on the commit they saw, or, after the click's own commit, on that commit with the seen one as its
/// parent (so no commit made meanwhile goes with it).
pub fn check_seen(st: &RepoState, seen: &super::Seen, pr: bool) -> std::result::Result<(), String> {
    if let Some(m) = super::seen_mismatch(st, seen, pr) {
        return Err(m);
    }
    let r = Path::new(&st.root);
    let short = |h: Option<&str>| h.map(|h| h.chars().take(10).collect::<String>()).unwrap_or_else(|| "no commit".into());
    let now = st.head.as_deref();
    let resolve = |h: &Option<String>| -> std::result::Result<Option<String>, String> {
        match h {
            None => Ok(None),
            Some(h) => commit_id(r, h).map(Some).ok_or_else(|| format!("Nothing was sent: the commit you saw ({}) isn't in this repository any more. Look at the offer again.", short(Some(h)))),
        }
    };
    let saw = resolve(&seen.head)?;
    match &seen.commit {
        None if saw.as_deref() == now => Ok(()),
        None => Err(super::changed_commit(&short(saw.as_deref()), &short(now))),
        Some(c) => {
            let made = resolve(&Some(c.clone()))?;
            if made.as_deref() != now {
                return Err(super::changed_commit(&short(made.as_deref()), &short(now)));
            }
            // The parent of the commit that goes (pinned by its id), not of whatever HEAD is by now.
            let parent = made.as_deref().and_then(|m| git_ok(r, &["rev-parse", "--verify", "-q", &format!("{m}^1")])).filter(|x| !x.is_empty());
            if parent != saw {
                return Err(format!("Nothing was sent: the commit just made sits on {}, not on {} as when you looked (a commit came in between). Look at the offer again.", short(parent.as_deref()), short(saw.as_deref())));
            }
            // It holds exactly what was staged when the offer was shown.
            let tree = made.as_deref().and_then(|m| git_ok(r, &["rev-parse", "--verify", "-q", &format!("{m}^{{tree}}")]));
            match (&seen.index_tree, tree) {
                (Some(want), Some(got)) if *want == got => Ok(()),
                (None, _) => Err("Nothing was sent: coool didn't see what was staged when you looked, so it can't tell the commit holds it. Look at the offer again.".into()),
                _ => Err("Nothing was sent: what was staged changed after you looked, so the commit just made isn't what you saw (it stays here, unpushed). Look at it, then push.".into()),
            }
        }
    }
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
/// Err (the sentence) unless `remote` still pushes to exactly `url` and git, given `url`, goes to `url`: one push URL
/// and it is `url` (`git remote get-url --push --all`, read again now), no remote whose *name* is `url` (git would take
/// that remote), and no `url.*.insteadOf` / `pushInsteadOf` that would rewrite `url` once more.
fn url_still_shown(r: &Path, remote: &str, url: &str) -> std::result::Result<(), String> {
    let shown = super::redact_url(url);
    if url.is_empty() || url.starts_with('-') {
        return Err(format!("Nothing was sent: coool doesn't push to {shown}."));
    }
    let names = git_ok(r, &["remote"]).ok_or("Nothing was sent: coool couldn't read this repository's remotes. Look at the offer again.")?;
    if names.lines().any(|n| n.trim() == url) {
        return Err(format!("Nothing was sent: a remote here is named {shown}, the same as the push URL, so git would take that remote instead. Rename it (git remote rename), then look again."));
    }
    let now: Vec<String> = git_ok(r, &["remote", "get-url", "--push", "--all", "--", remote]).map(|o| o.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()).unwrap_or_default();
    if now.len() != 1 || now[0] != url {
        let now = now.iter().map(|u| super::redact_url(u)).collect::<Vec<_>>().join(", ");
        return Err(if now == shown {
            format!("Nothing was sent: where {remote} pushes ({now}) changed since you looked (its credentials or settings). Look at the offer again.")
        } else {
            format!("Nothing was sent: where {remote} pushes changed since you looked ({shown} then, {} now). Look at the offer again.", if now.is_empty() { "none" } else { now.as_str() })
        });
    }
    let rewrites = git_ok(r, &["config", "-z", "--get-regexp", r"^url\..*\.(push)?insteadof$"]).unwrap_or_default();
    if rewrites.split('\0').filter_map(|e| e.split_once('\n')).any(|(_, v)| !v.is_empty() && url.starts_with(v)) {
        return Err(format!("Nothing was sent: a url.….insteadOf (or pushInsteadOf) setting would send this to another address than the one shown ({shown}). coool doesn't push through a URL rewritten twice."));
    }
    Ok(())
}

/// `git push` as planned ([`super::push_args`]) to the push URL that was shown, once [`url_still_shown`] holds. After
/// it: a first push makes the remote branch the branch's upstream (Ok(Some(why)) when git couldn't write that: the
/// caller says so; a half-written one is undone), and the remote-tracking ref is moved to the commit pushed (a push
/// to a URL doesn't move it) when the remote fetches into `refs/remotes/<remote>/*` as git sets it up.
pub fn push(root: &Path, plan: &PushPlan) -> Result<Option<String>> {
    if let Err(e) = url_still_shown(root, &plan.remote, plan.url.expose()) {
        bail!("{e}");
    }
    let args = super::push_args(plan);
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let o = git(root, &a, PUSH_LIMIT)?;
    if !o.ok {
        bail!("{}", super::push_error(&o.stderr));
    }
    let fetch = git_ok(root, &["config", "--get-all", &format!("remote.{}.fetch", plan.remote)]);
    if fetch.as_deref() == Some(format!("+refs/heads/*:refs/remotes/{}/*", plan.remote).as_str()) {
        let _ = git(root, &["update-ref", "-m", "coool: pushed", &format!("refs/remotes/{}/{}", plan.remote, plan.dst), &plan.sha], READ_LIMIT);
    }
    let mut upstream = None;
    if plan.set_upstream {
        // What `-u` does, for a push by commit id: the branch now tracks the remote branch.
        let b = format!("branch.{}", plan.branch);
        let set = |k: &str, v: &str| match git(root, &["config", k, v], READ_LIMIT) {
            Ok(o) if o.ok => Ok(()),
            Ok(o) => Err(o.stderr.lines().next().unwrap_or("git config failed").to_string()),
            Err(e) => Err(e.to_string()),
        };
        let r = set(&format!("{b}.remote"), &plan.remote).and_then(|_| {
            set(&format!("{b}.merge"), &format!("refs/heads/{}", plan.dst)).inspect_err(|_| {
                let _ = git(root, &["config", "--unset", &format!("{b}.remote")], READ_LIMIT);
            })
        });
        upstream = r.err().map(|e| super::redact_text(&e));
    }
    Ok(upstream)
}

/// Right before `gh pr create`: what the push URL has for the head branch (`git ls-remote`) is the commit reviewed
/// (`st.head`). Err: the sentence (nothing is opened).
pub fn confirm_remote_head(st: &RepoState) -> std::result::Result<(), String> {
    let r = Path::new(&st.root);
    let short = |h: &str| h.chars().take(10).collect::<String>();
    let (Some(url), Some(remote), Some(b), Some(head)) = (st.push_url.as_ref(), st.remote.as_deref(), st.push_branch(), st.head.as_deref()) else {
        return Err("Nothing was sent: coool couldn't confirm what is on GitHub for this branch (no push URL, branch or commit). Look again.".into());
    };
    url_still_shown(r, remote, url.expose())?;
    let want = format!("refs/heads/{b}");
    let o = git(r, &["ls-remote", url.expose(), &want], GH_LIMIT).map_err(|e| e.to_string()).and_then(|o| if o.ok { Ok(o.stdout) } else { Err(o.stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("git ls-remote failed").to_string()) });
    let out = o.map_err(|e| super::redact_text(&format!("Nothing was sent: coool couldn't confirm what is on GitHub for {b} ({e}). Look again when the remote can be reached.")))?;
    match out.lines().filter_map(|l| l.split_once('\t')).find(|(_, rf)| rf.trim() == want).map(|(sha, _)| sha.trim().to_string()) {
        None => Err(format!("Nothing was sent: GitHub has no branch {b} (coool expected the commit you reviewed, {}). Push it, then look again.", short(head))),
        Some(sha) if sha == head => Ok(()),
        Some(sha) => Err(format!("Nothing was sent: GitHub's {b} is at {}, not the commit you reviewed ({}). Fetch and look at it, then open the pull request.", short(&sha), short(head))),
    }
}

/// The push behind a click (`pr_push`): the repository read again, refused unless it is still what the person saw
/// ([`check_seen`]), then planned ([`super::push_plan`]) and pushed. Err: the sentence the person reads.
/// Ok: the state pushed from, the plan, and the line the person reads ([`super::pushed_message`]).
pub fn push_seen(dir: &Path, seen: &super::Seen, confirmed_default: bool) -> std::result::Result<(RepoState, PushPlan, String), String> {
    let s = read_state(dir).map_err(|e| e.to_string())?;
    check_seen(&s, seen, false)?;
    let plan = super::push_plan(&s, confirmed_default)?;
    if plan.commits == 0 && !plan.set_upstream {
        return Err(format!("Nothing to push: {}/{} already has this branch's commits", plan.remote, plan.dst));
    }
    let upstream = push(Path::new(&s.root), &plan).map_err(|e| super::redact_text(&e.to_string()))?;
    let message = super::pushed_message(&plan, upstream.as_deref());
    Ok((s, plan, message))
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

/// The open PR in `repo` ("owner/name") whose head is `head_owner`'s `branch` (`gh pr list --repo … --head`, which
/// matches the branch name only, so the owner is checked here; then `gh pr view <number>`), None when there is none.
pub fn pr_for_branch(root: &Path, repo: &str, head_owner: &str, branch: &str) -> Result<Option<PrInfo>> {
    let o = gh(root, &[s(&["pr", "list"]), vec![super::repo_arg(repo)], s(&["--state", "open", "--limit", "30", "--json", "number,headRefName,headRepositoryOwner"]), vec![format!("--head={branch}")]].concat(), GH_LIMIT)?;
    if !o.ok {
        bail!("{}", super::gh_error(&o.stderr));
    }
    let v: serde_json::Value = serde_json::from_str(o.stdout.trim()).context("gh pr list: unexpected output")?;
    let mine = |p: &&serde_json::Value| p["headRefName"].as_str() == Some(branch) && p["headRepositoryOwner"]["login"].as_str().is_some_and(|l| l.eq_ignore_ascii_case(head_owner));
    let Some(n) = v.as_array().and_then(|a| a.iter().find(mine)).and_then(|p| p["number"].as_u64()) else { return Ok(None) };
    pr_view(root, repo, n).map(Some)
}

/// `gh pr view <number> --repo … --json …` (the watcher's read).
pub fn pr_view(root: &Path, repo: &str, number: u64) -> Result<PrInfo> {
    let o = gh(root, &[s(&["pr", "view"]), vec![number.to_string(), super::repo_arg(repo)], s(&["--json", VIEW_FIELDS])].concat(), GH_LIMIT)?;
    if !o.ok {
        bail!("{}", super::gh_error(&o.stderr));
    }
    super::parse_view(&o.stdout)
}

/// `gh pr create --repo=github.com/<owner/name> --base=… --head=… --title=… --body-file=<temp file> [--draft]`: the
/// repository named (never gh's own pick), the body through a file of its own (removed afterwards), the title as one
/// `--title=` argument, nothing through a shell. Returns the PR's URL.
pub fn pr_create(root: &Path, repo: &str, base: &str, head: &str, title: &str, body: &str, draft: bool) -> Result<String> {
    // A new directory of this user's only (mode 700, made exclusively), the body a new file in it.
    let dir = crate::util::private_temp_dir("coool-pr")?;
    let file = dir.join("body.md");
    let res = (|| {
        std::io::Write::write_all(&mut std::fs::OpenOptions::new().write(true).create_new(true).open(&file)?, body.as_bytes())?;
        let args = super::create_args(repo, base, head, title, &file.to_string_lossy(), draft);
        let o = gh(root, &args, CREATE_LIMIT)?;
        if !o.ok {
            bail!("{}", super::gh_error(&o.stderr));
        }
        o.stdout.lines().map(str::trim).find(|l| l.starts_with("https://")).map(super::redact_url).ok_or_else(|| anyhow!("gh didn't say where the pull request is"))
    })();
    let _ = std::fs::remove_dir_all(&dir);
    res
}
