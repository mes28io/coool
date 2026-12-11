//! Push and pull requests from the Changes panel, and the PR watcher (APP_SPEC "Push and pull requests"), around
//! `coool_core::pr`. These are app commands the page calls on the person's click; no agent tool reaches them (the
//! device MCP server, the Ladder tools and the chat host don't expose them), and nothing here pushes or opens a PR by
//! itself.
//!
//! - `pr_state`: the repository as the ship buttons see it, gh's status (cached 5 min) and the open PR on the branch
//!   (cached 90 s), with the buttons (`offers`). Reads only.
//! - `pr_push`: `git push` as the plan says, re-checked here (a push to the default branch needs `confirm_default`).
//! - `pr_draft`: the PR text template (no model call). `pr_create`: `gh pr create` with the person's edited text.
//! - `pr_watch` / `pr_unwatch`: one background thread reads each watched PR (`gh pr view`) every 2 minutes, backs off
//!   on errors, stops after a merge, a close or 8 failed reads in a row, and emits `pr-watch` to the page (and a
//!   notification through notify.rs for what needs the person).

use crate::{Core, Res};
use coool_core::pr::{self, Gh, Notice, Offer, PrDraft, PrInfo, RepoState, Seen, Watch, run};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Serialize)]
pub struct ShipState {
    repo: RepoState,
    offers: Vec<Offer>,
    /// gh couldn't say whether there is a PR (shown quietly; the buttons still work).
    pr_error: Option<String>,
}

fn dir(cwd: &str) -> Res<PathBuf> {
    let p = PathBuf::from(cwd);
    if !p.is_absolute() {
        return Err("not a full path".into());
    }
    Ok(p)
}

static GH: Mutex<Option<(Instant, Gh)>> = Mutex::new(None);
type PrCache = HashMap<(String, String), (Instant, Option<PrInfo>)>;
static PRS: Mutex<Option<PrCache>> = Mutex::new(None);

fn gh_status(at: &Path, fresh: bool) -> Gh {
    if !fresh && let Some((t, g)) = *GH.lock().unwrap() && t.elapsed() < Duration::from_secs(300) {
        return g;
    }
    let g = run::gh_status(at);
    *GH.lock().unwrap() = Some((Instant::now(), g));
    g
}

/// The PR cache's key for a state: its folder and the PR's repository and head ("up/proj#me:feat").
fn pr_key(s: &RepoState) -> Option<(String, String)> {
    Some((s.root.clone(), format!("{}#{}", s.pr_repo.as_deref()?, s.pr_head.as_deref()?)))
}

fn remember_pr(key: &(String, String), p: Option<PrInfo>) {
    let mut g = PRS.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    if m.len() > 64 {
        m.clear();
    }
    m.insert(key.clone(), (Instant::now(), p));
}

/// The repository's state with gh's status and the open PR filled in.
fn full_state(at: &Path, fresh: bool) -> Res<(RepoState, Option<String>)> {
    let mut s = run::read_state(at).map_err(|e| e.to_string())?;
    if !s.github || s.branch.is_none() {
        return Ok((s, None));
    }
    s.gh = gh_status(at, fresh);
    if s.gh != Gh::Ready {
        return Ok((s, None));
    }
    // The PR lookup names the repository (never gh's own pick); none can be told: no lookup (the PR button says why).
    let (Some(pr_repo), Some(head_owner), Some(key)) = (s.pr_repo.clone(), s.repo.as_deref().and_then(|r| r.split('/').next()).map(str::to_string), pr_key(&s)) else { return Ok((s, None)) };
    let branch = s.push_branch().unwrap_or_default().to_string();
    if !fresh && let Some(m) = PRS.lock().unwrap().as_ref() && let Some((t, p)) = m.get(&key) && t.elapsed() < Duration::from_secs(90) {
        s.pr = p.clone();
        return Ok((s, None));
    }
    match run::pr_for_branch(Path::new(&s.root), &pr_repo, &head_owner, &branch) {
        Ok(p) => {
            remember_pr(&key, p.clone());
            s.pr = p;
            Ok((s, None))
        }
        Err(e) => Ok((s, Some(pr::redact_text(&e.to_string())))),
    }
}

#[tauri::command(async)]
pub fn pr_state(cwd: String, fresh: Option<bool>) -> Res<ShipState> {
    let (repo, pr_error) = full_state(&dir(&cwd)?, fresh.unwrap_or(false))?;
    Ok(ShipState { offers: pr::offers(&repo), repo, pr_error })
}

#[derive(Serialize)]
pub struct Pushed {
    message: String,
    remote: String,
    branch: String,
    commits: u32,
}

/// Pushes the branch as planned now: the state is read again here, and nothing is pushed unless it is still what the
/// person saw (`seen`: branch, commit, remote, push URL, remote branch; `run::push_seen`).
#[tauri::command(async)]
pub fn pr_push(cwd: String, confirm_default: Option<bool>, seen: Seen) -> Res<Pushed> {
    let (s, plan) = run::push_seen(&dir(&cwd)?, &seen, confirm_default.unwrap_or(false))?;
    if let (Some(m), Some(k)) = (PRS.lock().unwrap().as_mut(), pr_key(&s)) {
        m.remove(&k);
    }
    let what = if plan.commits == 1 { "1 commit".to_string() } else { format!("{} commits", plan.commits) };
    Ok(Pushed { message: format!("Pushed {what} to {}/{}{}", plan.remote, plan.dst, if plan.set_upstream { " (now its upstream)" } else { "" }), remote: plan.remote, branch: plan.dst, commits: plan.commits })
}

/// The PR text the sheet starts with. `subject`: the commit about to be made (Commit, push and open a PR).
#[tauri::command(async)]
pub fn pr_draft(cwd: String, subject: Option<String>) -> Res<PrDraft> {
    let s = run::read_state(&dir(&cwd)?).map_err(|e| e.to_string())?;
    let (mut subjects, files) = run::branch_story(&s);
    if let Some(x) = subject.as_deref().and_then(|m| m.lines().next()).map(str::trim).filter(|x| !x.is_empty()) {
        subjects.push(x.to_string());
    }
    let head = s.pr_head.clone().or_else(|| s.push_branch().map(str::to_string)).unwrap_or_default();
    let base = s.pr_base.clone().or_else(|| s.default_branch.clone()).unwrap_or_else(|| "main".into());
    // AI DRAFT HOOK (APP_SPEC "Push and pull requests"): an AI-written title and body would replace this template
    // here (source "ai"), opt-in, with the same subjects and files as input; the person still edits it in the sheet.
    Ok(pr::template(&head, &base, &subjects, &files))
}

/// `gh pr create` with the text the person saw and edited, in the repository, from the head and into the base the
/// sheet showed (`seen`; refused when any of it, the branch or its commit changed since). The branch must be pushed
/// (no commits left to push).
#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
pub fn pr_create(app: AppHandle, cwd: String, chat: Option<usize>, session: Option<String>, title: String, body: String, draft: Option<bool>, seen: Seen) -> Res<PrInfo> {
    let (s, _) = full_state(&dir(&cwd)?, true)?;
    run::check_seen(&s, &seen, true)?;
    if !s.github {
        return Err("Pull requests from coool are GitHub only, and this remote isn't on github.com".into());
    }
    match s.gh {
        Gh::Missing => return Err("The GitHub CLI isn't installed: brew install gh, then gh auth login".into()),
        Gh::SignedOut => return Err("The GitHub CLI isn't signed in: run gh auth login in a terminal".into()),
        _ => {}
    }
    if s.on_default() {
        return Err("This is the default branch: a pull request needs a branch of its own".into());
    }
    let (Some(repo), Some(head), Some(base), Some(key)) = (s.pr_repo.clone(), s.pr_head.clone(), s.pr_base.clone(), pr_key(&s)) else {
        return Err("coool can't tell which GitHub repository, head or base branch the pull request would use, so it opens none".into());
    };
    if s.upstream_branch.is_none() || s.ahead > 0 {
        return Err("Push the branch first".into());
    }
    // The PR's head on GitHub is the commit reviewed here: the upstream has nothing this branch doesn't.
    if s.behind > 0 {
        return Err(format!("Nothing was sent: {}/{} has {} this branch doesn't, so a pull request would carry changes you haven't seen here. Pull (or rebase) first, then look again.", s.remote.as_deref().unwrap_or("the remote"), s.push_branch().unwrap_or("?"), if s.behind == 1 { "1 commit".to_string() } else { format!("{} commits", s.behind) }));
    }
    if let Some(p) = &s.pr {
        return Err(format!("This branch already has pull request #{}", p.number));
    }
    let title = pr::clean_title(&title);
    if title.is_empty() {
        return Err("Write a title first".into());
    }
    let body: String = body.chars().take(60_000).collect();
    let url = run::pr_create(Path::new(&s.root), &repo, &base, &head, &title, &body, draft.unwrap_or(false)).map_err(|e| e.to_string())?;
    let number = url.rsplit('/').next().and_then(|n| n.parse::<u64>().ok());
    let info = match number.map(|n| run::pr_view(Path::new(&s.root), &repo, n)) {
        Some(Ok(p)) => p,
        _ => PrInfo { number: number.unwrap_or(0), url, state: "open".into(), draft: draft.unwrap_or(false), title, head: head.clone(), base, mergeable: "unknown".into(), ..Default::default() },
    };
    remember_pr(&key, Some(info.clone()));
    if let Some(c) = chat {
        watch(&app, c, PathBuf::from(&s.root), repo, key, info.number, session, None);
    }
    Ok(info)
}

// ---- The watcher ----

struct Entry {
    cwd: PathBuf,
    /// The PR's repository ("owner/name"), named on every read.
    repo: String,
    /// Its PR cache key.
    key: (String, String),
    number: u64,
    auto: bool,
    session: Option<String>,
    watch: Watch,
    due: Instant,
}

static WATCHES: Mutex<Option<HashMap<usize, Entry>>> = Mutex::new(None);
static STARTED: std::sync::Once = std::sync::Once::new();

/// One notice as the page shows it.
#[derive(Serialize, Clone)]
struct NoticeView {
    #[serde(flatten)]
    notice: Notice,
    line: String,
    actionable: bool,
}

#[derive(Serialize, Clone)]
struct WatchEvent {
    chat: usize,
    pr: Option<PrInfo>,
    notices: Vec<NoticeView>,
    /// What "Tell the agent" puts in the composer for the actionable notices.
    message: Option<String>,
    /// The automatic path (the chat's switch on): send this now (only failed checks / conflicts, at most 5 per PR).
    wake: Option<String>,
    stopped: bool,
    error: Option<String>,
}

#[allow(clippy::too_many_arguments)]
fn watch(app: &AppHandle, chat: usize, cwd: PathBuf, repo: String, key: (String, String), number: u64, session: Option<String>, auto: Option<bool>) {
    {
        let mut g = WATCHES.lock().unwrap();
        let m = g.get_or_insert_with(HashMap::new);
        match m.get_mut(&chat) {
            Some(e) if e.number == number && e.repo == repo && !e.watch.stopped => {
                if let Some(a) = auto {
                    e.auto = a;
                }
                if session.is_some() {
                    e.session = session;
                }
            }
            _ => {
                m.insert(chat, Entry { cwd, repo, key, number, auto: auto.unwrap_or(false), session, watch: Watch::default(), due: Instant::now() });
            }
        }
    }
    let app = app.clone();
    STARTED.call_once(move || {
        std::thread::Builder::new().name("pr-watch".into()).spawn(move || watch_loop(app)).ok();
    });
}

fn watch_loop(app: AppHandle) {
    loop {
        std::thread::sleep(Duration::from_secs(5));
        let due: Vec<(usize, PathBuf, String, (String, String), u64)> = {
            let g = WATCHES.lock().unwrap();
            g.as_ref().map(|m| m.iter().filter(|(_, e)| e.due <= Instant::now()).map(|(c, e)| (*c, e.cwd.clone(), e.repo.clone(), e.key.clone(), e.number)).collect()).unwrap_or_default()
        };
        for (chat, cwd, repo, key, number) in due {
            let read = run::pr_view(&cwd, &repo, number).map_err(|e| e.to_string());
            let (step, session, ended) = {
                let mut g = WATCHES.lock().unwrap();
                let Some(e) = g.as_mut().and_then(|m| m.get_mut(&chat)).filter(|e| e.number == number) else { continue };
                let step = e.watch.on_read(read.as_ref().map_err(String::as_str), e.auto);
                if let Some(d) = step.next {
                    e.due = Instant::now() + d;
                }
                (step, e.session.clone(), e.watch.stopped)
            };
            if ended && let Some(m) = WATCHES.lock().unwrap().as_mut() {
                m.remove(&chat);
            }
            let pr = read.as_ref().ok().cloned();
            if let Some(p) = &pr {
                remember_pr(&key, (p.state == "open").then(|| p.clone()));
            }
            let act: Vec<Notice> = step.notices.iter().filter(|n| n.actionable()).cloned().collect();
            let message = match (&pr, act.is_empty()) {
                (Some(p), false) => Some(pr::tell_message(p, &act)),
                _ => None,
            };
            if let (Some(p), false) = (&pr, act.is_empty()) {
                let lines: Vec<String> = act.iter().map(Notice::line).collect();
                app.state::<Arc<Core>>().notifier.on_pr(chat, session.as_deref(), &format!("PR #{}: {}", p.number, lines[0]), &if lines.len() > 1 { format!("{} more · {}", lines.len() - 1, p.title) } else { p.title.clone() });
            }
            let notices = step.notices.iter().map(|n| NoticeView { notice: n.clone(), line: n.line(), actionable: n.actionable() }).collect();
            let _ = app.emit("pr-watch", WatchEvent { chat, pr, notices, message, wake: step.wake, stopped: ended, error: read.err().map(|e| pr::redact_text(&e)) });
        }
    }
}

/// Watches the open PR `number` for `chat` (again: updates the automatic switch). The first read is the baseline.
#[tauri::command(async)]
pub fn pr_watch(app: AppHandle, chat: usize, cwd: String, number: u64, session: Option<String>, auto: Option<bool>) -> Res<()> {
    let s = run::read_state(&dir(&cwd)?).map_err(|e| e.to_string())?;
    let (Some(repo), Some(key)) = (s.pr_repo.clone(), pr_key(&s)) else { return Err("coool can't tell which GitHub repository this branch's pull request is in".into()) };
    watch(&app, chat, PathBuf::from(s.root), repo, key, number, session, auto);
    Ok(())
}

#[tauri::command(async)]
pub fn pr_unwatch(chat: usize) -> Res<()> {
    if let Some(m) = WATCHES.lock().unwrap().as_mut() {
        m.remove(&chat);
    }
    Ok(())
}
