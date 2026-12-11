//! Checkpoints and rewind (APP_SPEC "Checkpoints and rewind") around `coool_core::checkpoints`.
//!
//! - The recorder: at each turn's start (the person's prompt reaching the chat) and end, the pump hands the chat id
//!   to one worker thread, which records the chat's folder as a hidden git commit. Nothing waits for it; a chat
//!   whose session id isn't known yet gets its ref once it is. Every 6 hours per repository, the snapshots of chats
//!   whose transcript is gone (and that are a week old) are dropped.
//! - `checkpoints_state`: whether this chat's folder gets checkpoints (and why not), how many, and its rewinds.
//! - `rewind_plan`: what rewinding to before a turn would do (files, turns that leave, whether the agent can forget).
//! - `rewind_apply`: does what the person confirmed (or only the files): if the folder changed since the plan was
//!   shown, nothing is touched and the new plan comes back. The operation is recorded before the first file is
//!   touched; the conversation is cut only when every file went back, and the record says it was cut only once the
//!   agent accepted (a later refusal corrects it).
//! - `rewind_undo`: the latest rewind not undone yet: the paths it changed back as they were before it, each only
//!   while it still holds what the rewind left (the logic: `coool_core::checkpoints::rewind`).

use crate::{Core, Res};
use coool_core::changes::{Request, Rewound, Scope, Source, now_ms, record::Kind as RKind};
use coool_core::chat::ChatState;
use coool_core::checkpoints::rewind::{self as rw, Applying, PlanFile, Restored};
use coool_core::checkpoints::{self as cp, Kind, Limits, Snap};
use coool_core::hub::Hub;
use coool_core::model::Provider;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

struct Job {
    id: usize,
    kind: Kind,
    ts: u64,
    /// The event's seq: the chat's events after it tell whether a start snapshot came too late.
    seq: u64,
}

static TX: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
/// Per folder: whether its last snapshot worked, and why not.
static STATUS: Mutex<Option<HashMap<PathBuf, Option<String>>>> = Mutex::new(None);

/// A chat event from the pump: a prompt sent (a turn starts) or a turn ended. Never blocks.
pub fn on_event(id: usize, e: &coool_core::chat::ChatEventKind, ts: u64, seq: u64) {
    use coool_core::chat::ChatEventKind as E;
    let kind = match e {
        E::UserMessage { steer: false, .. } => Kind::Start,
        E::TurnEnd { .. } => Kind::End,
        _ => return,
    };
    if let Some(tx) = TX.get() {
        let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(Job { id, kind, ts, seq });
    }
}

fn key_of(p: Provider, sid: &str) -> String {
    format!("{}:{sid}", p.label())
}

fn set_status(folder: &Path, s: Option<String>) {
    STATUS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(coool_core::changes::canonical_root(folder), s);
}

/// Starts the recorder.
pub fn start(core: Arc<Core>) {
    let (tx, rx) = channel::<Job>();
    if TX.set(Mutex::new(tx)).is_err() {
        return;
    }
    std::thread::Builder::new()
        .name("coool-checkpoints".into())
        .spawn(move || {
            // Commits made before the chat's session id was known: (chat id, folder, snapshot, since).
            let mut waiting: Vec<(usize, PathBuf, Snap, Instant)> = Vec::new();
            let mut swept: HashMap<PathBuf, Instant> = HashMap::new();
            loop {
                if let Ok(j) = rx.recv_timeout(Duration::from_secs(2)) {
                    let found = core.hub.lock().unwrap().chat(j.id).map(|c| (c.provider, c.cwd.clone(), c.session_id(), c.handle()));
                    let Some((provider, cwd, sid, handle)) = found else { continue };
                    if cwd.is_empty() {
                        continue;
                    }
                    let folder = PathBuf::from(&cwd);
                    let key = sid.as_deref().map(|s| key_of(provider, s));
                    match cp::snapshot(&folder, key.as_deref().unwrap_or("pending"), j.kind, j.ts, &Limits::default(), false) {
                        Ok((mut snap, _)) => {
                            set_status(&folder, None);
                            // A start snapshot finished after the agent began a tool may hold some of the turn's
                            // changes: recorded as late, so the turn's start counts as unknown.
                            if j.kind == Kind::Start && cp::late_start(&handle.events_since(j.seq).0, now_ms()) {
                                snap.kind = Kind::Late;
                            }
                            match &key {
                                Some(k) => {
                                    let _ = cp::put_ref(&folder, k, &snap);
                                    if j.kind == Kind::End {
                                        cp::prune(&folder, k, cp::KEEP_TURNS);
                                    }
                                }
                                None => waiting.push((j.id, folder.clone(), snap, Instant::now())),
                            }
                            sweep(&core, &folder, &mut swept);
                        }
                        Err(skip) => set_status(&folder, Some(skip.reason())),
                    }
                }
                waiting.retain(|(id, folder, snap, since)| {
                    let found = core.hub.lock().unwrap().chat(*id).and_then(|c| c.session_id().map(|s| key_of(c.provider, &s)));
                    match found {
                        Some(k) => {
                            let _ = cp::put_ref(folder, &k, snap);
                            false
                        }
                        None => since.elapsed() < Duration::from_secs(600),
                    }
                });
            }
        })
        .ok();
}

/// Now and then (6 h per repository): snapshots of chats that are gone.
fn sweep(core: &Core, folder: &Path, swept: &mut HashMap<PathBuf, Instant>) {
    let Some(repo) = cp::repo_of(folder) else { return };
    if swept.get(&repo.top).is_some_and(|t| t.elapsed() < Duration::from_secs(6 * 3600)) {
        return;
    }
    swept.insert(repo.top.clone(), Instant::now());
    let alive = |comp: &str| -> bool {
        let Some((p, sid)) = comp.split_once('-') else { return true };
        let provider = match p {
            "claude" => Provider::Claude,
            "codex" => Provider::Codex,
            _ => return true,
        };
        core.hub.lock().unwrap().transcript_path(provider, sid, None).is_some()
    };
    cp::prune_gone(&repo.top, &alive, now_ms(), 7 * 24 * 3600 * 1000);
}

// ------------------------------------------------------------------------------------------------ commands

/// The chat a rewind is about.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    provider: Provider,
    session_id: String,
    cwd: String,
    #[serde(default)]
    agents: Vec<String>,
    /// The live chat (coool's id), when there is one: only a live chat's conversation can be rewound.
    #[serde(default)]
    chat: Option<usize>,
}

impl Target {
    fn key(&self) -> String {
        key_of(self.provider, &self.session_id)
    }
    fn folder(&self) -> Res<PathBuf> {
        if self.cwd.trim().is_empty() || !Path::new(&self.cwd).is_absolute() {
            return Err("this chat has no folder".into());
        }
        Ok(PathBuf::from(&self.cwd))
    }
}

fn sources(core: &Core, t: &Target) -> Vec<Source> {
    let hub = core.hub.lock().unwrap();
    let kind = match t.provider {
        Provider::Claude => RKind::Claude,
        Provider::Codex => RKind::Codex,
    };
    let mut out = Vec::new();
    if let Some(p) = hub.transcript_path(t.provider, &t.session_id, None) {
        out.push(Source { kind, agent: None, path: p });
    }
    for a in t.agents.iter().take(200) {
        if let Some(p) = hub.transcript_path(t.provider, &t.session_id, Some(a)).filter(|p| !out.iter().any(|s| s.path == *p)) {
            out.push(Source { kind, agent: Some(a.clone()), path: p });
        }
    }
    out
}

/// The chat's turns as its Changes see them (rewound ones left out): (time, prompt).
fn turns(core: &Core, t: &Target) -> Res<Vec<(u64, String)>> {
    let src = sources(core, t);
    if src.is_empty() {
        return Err("this chat's transcript isn't known yet".into());
    }
    let key = t.key();
    let cwd = t.folder()?;
    let w = core.changes.load_wire(&Request { key: &key, cwd: &cwd, sources: &src, scope: Scope::Chat, external: false }, 0, true);
    Ok(w.set.and_then(|s| s.turns).unwrap_or_default().into_iter().map(|t| (t.ts, t.prompt)).collect())
}

#[derive(Serialize)]
pub struct CheckpointsState {
    /// The folder gets checkpoints.
    on: bool,
    /// Why not.
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    /// Snapshots kept for this chat.
    count: usize,
    rewinds: Vec<Rewound>,
}

#[tauri::command(async)]
pub fn checkpoints_state(core: tauri::State<'_, Arc<Core>>, target: Target) -> Res<CheckpointsState> {
    let folder = target.folder()?;
    let count = cp::list(&folder, &target.key()).len();
    let known = STATUS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(&coool_core::changes::canonical_root(&folder)).cloned());
    let reason = match known {
        Some(r) => r,
        // Nothing recorded this run: whether it can be.
        None if count == 0 => match cp::repo_of(&folder) {
            None => Some(cp::Skip::NotRepo.reason()),
            Some(_) if dirs::home_dir().is_some_and(|h| coool_core::changes::canonical_root(&h) == coool_core::changes::canonical_root(&folder)) => Some(cp::Skip::Home.reason()),
            Some(_) => None,
        },
        None => None,
    };
    // The paths each rewind recorded stay in the backend (Undo reads them there).
    let rewinds = core.changes.rewound(&target.key()).into_iter().map(|w| Rewound { paths: None, ..w }).collect();
    Ok(CheckpointsState { on: reason.is_none(), reason, count, rewinds })
}

/// What a rewind to before a turn would do.
#[derive(Serialize, Clone)]
pub struct Plan {
    /// The turn (1-based, among the chat's turns now).
    turn: usize,
    /// Turns that leave the conversation (this one and every later one).
    leaving: usize,
    prompt: String,
    /// The turn's time.
    ts: u64,
    /// Paths that go back (and those left alone, with why).
    files: Vec<PlanFile>,
    /// Why the files can't be restored (no checkpoint from then, not a repository); None: they can.
    #[serde(skip_serializing_if = "Option::is_none")]
    files_blocked: Option<String>,
    /// Why the agent can't forget the later turns here; None: it can (a full rewind).
    #[serde(skip_serializing_if = "Option::is_none")]
    conversation_blocked: Option<String>,
    /// What the person confirms ([`rw::plan_token`]): Apply does nothing else.
    #[serde(skip_serializing_if = "Option::is_none")]
    token: Option<String>,
}

struct Ctx {
    plan: Plan,
    repo: Option<cp::Repo>,
    target: Option<Snap>,
    later: Vec<Snap>,
    /// The turns' times and the chat's snapshots (for the pairs outside the turns).
    turns: Vec<u64>,
    snaps: Vec<Snap>,
    keep_at: Option<String>,
}

fn prepare(core: &Core, t: &Target, at: u64) -> Res<Ctx> {
    let folder = t.folder()?;
    let list = turns(core, t)?;
    let (i, _) = list.iter().enumerate().min_by_key(|(_, (ts, _))| ts.abs_diff(at)).filter(|(_, (ts, _))| ts.abs_diff(at) <= 120_000).ok_or("That turn isn't in this chat's transcript (or was rewound already).")?;
    let n = i + 1;
    let tts: Vec<u64> = list.iter().map(|(ts, _)| *ts).collect();
    let key = t.key();
    let snaps = cp::list(&folder, &key);
    let repo = cp::repo_of(&folder);
    let mut plan = Plan { turn: n, leaving: list.len() - i, prompt: list[i].1.clone(), ts: list[i].0, files: Vec::new(), files_blocked: None, conversation_blocked: None, token: None };
    let mut target = None;
    let mut later = Vec::new();
    match (&repo, rw::target_for(&tts, &snaps, n)) {
        (None, _) => plan.files_blocked = Some(cp::Skip::NotRepo.reason()),
        (Some(_), Err(why)) => plan.files_blocked = Some(why),
        (Some(repo), Ok((s, l))) => match cp::snapshot(&folder, &key, Kind::Rewind, now_ms(), &Limits::default(), false) {
            Err(skip) => plan.files_blocked = Some(skip.reason()),
            Ok((now, _)) => {
                let lt: Vec<&str> = l.iter().map(|x| x.tree.as_str()).collect();
                let pairs = rw::outside_pairs(&tts, &snaps, s.ts, &now.tree);
                let pairs: Vec<(&str, &str)> = pairs.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
                plan.files = rw::plan(repo, &s.commit, &now.tree, &lt, &pairs).map_err(|e| e.to_string())?;
                plan.token = Some(rw::plan_token(&s.commit, &plan.files));
                target = Some(s);
                later = l;
            }
        },
    }
    // Can the agent forget the later turns? Claude Code: the message to resume at; Codex: the turn to revert before.
    let mut keep_at = None;
    plan.conversation_blocked = (|| {
        let id = t.chat.ok_or("This chat isn't open in coool, so its conversation can't be rewound from here.")?;
        {
            let hub = core.hub.lock().unwrap();
            let c = hub.chat(id).ok_or("This chat isn't running in coool any more.")?;
            if c.session_id().as_deref() != Some(t.session_id.as_str()) {
                return Err("This chat's conversation changed; open it again.");
            }
            if !c.is_running() {
                return Err("This chat has ended: restart it first.");
            }
            if c.state() != ChatState::Idle {
                return Err("The agent is working: stop it first.");
            }
        }
        if n == 1 {
            return Err("This is the first turn: start a new chat to start over.");
        }
        let path = core.hub.lock().unwrap().transcript_path(t.provider, &t.session_id, None).ok_or("This chat's transcript isn't there.")?;
        // Codex: the thread's whole history, across the files earlier reverts left (`coool_core::rollout`).
        let bytes = match t.provider {
            Provider::Claude => std::fs::read(path),
            Provider::Codex => coool_core::rollout::read(&path),
        }
        .map_err(|_| "This chat's transcript can't be read.")?;
        keep_at = Some(conversation_cut(t.provider, &bytes, plan.ts)?);
        Ok(())
    })()
    .err()
    .map(str::to_string);
    Ok(Ctx { plan, repo, target, later, turns: tts, snaps, keep_at })
}

/// Where the conversation is cut to drop the turn whose prompt is at `ts` (and every later one), from the chat's
/// transcript: Claude Code's message to resume at (`--resume-session-at`), Codex's turn to revert before
/// (`thread/revert`'s `beforeTurnId`). Err: why it can't be (said in the confirmation; only the files can go back).
fn conversation_cut(provider: Provider, transcript: &[u8], ts: u64) -> Result<String, &'static str> {
    match provider {
        Provider::Claude => {
            let cut = rw::claude_cut(transcript, ts).ok_or("coool can't find that turn in Claude Code's transcript.")?;
            cut.keep.ok_or("Claude Code's transcript has nothing to go on from before that turn (a compaction is in the way).")
        }
        Provider::Codex => {
            let cut = rw::codex_cut(transcript, ts).ok_or("coool can't find that turn in Codex's history.")?;
            if !cut.paginated {
                return Err("Codex keeps this conversation in its older format, whose turns can't be dropped (only threads with a paginated history can be reverted).");
            }
            cut.turn.ok_or("Codex's history doesn't record that turn's id, so the conversation can't be cut there.")
        }
    }
}

/// After a Codex chat's rewind restart: waits for Codex's answer to `thread/revert` (sent before the chat takes
/// anything). Ok(true): the turns are gone; Ok(false): no answer yet; Err: Codex refused (the thread stays whole).
fn codex_reverted(core: &Core, id: usize, thread: &str) -> Result<bool, String> {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(30) {
        if let Some(r) = coool_core::chat::take_revert_outcome(thread) {
            return r.map(|_| true);
        }
        if !core.hub.lock().unwrap().chat(id).is_some_and(|c| c.is_running()) {
            return Err("Codex stopped before it answered".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(false)
}

/// After a Claude Code chat's rewind restart: Claude Code reads `--resume-session-at` as it starts and stops at once
/// when it can't resume there. Err: it stopped within the first seconds.
fn claude_resumed(core: &Core, id: usize, within: Duration) -> Result<(), String> {
    let t = Instant::now();
    while t.elapsed() < within {
        if !core.hub.lock().unwrap().chat(id).is_some_and(|c| c.is_running()) {
            return Err("Claude Code stopped right after restarting from before that turn, so coool can't tell that it dropped the later turns".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// Waits (off the command) for the agent's answer to a rewind's cut and writes it into the rewind's record: Codex's
/// answer to `thread/revert` (no answer in 10 minutes: the record stays "pending"), or Claude Code still running 20
/// seconds after its restart.
fn watch_cut(core: Arc<Core>, app: tauri::AppHandle, key: String, to: u64, id: usize, provider: Provider, thread: String) {
    let _ = std::thread::Builder::new().name("coool-rewind-cut".into()).spawn(move || {
        let r = match provider {
            Provider::Claude => Some(claude_resumed(&core, id, Duration::from_secs(20))),
            Provider::Codex => {
                let t = Instant::now();
                loop {
                    if let Some(r) = coool_core::chat::take_revert_outcome(&thread) {
                        break Some(r);
                    }
                    if !core.hub.lock().unwrap().chat(id).is_some_and(|c| c.is_running()) {
                        break Some(Err("Codex stopped before it answered".into()));
                    }
                    if t.elapsed() > Duration::from_secs(600) {
                        break None;
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
        };
        if let Some(r) = r {
            let _ = core.changes.update_rewound(&key, to, |w| w.settle_cut(r));
            core.publish(&app);
        }
    });
}

#[tauri::command(async)]
pub fn rewind_plan(core: tauri::State<'_, Arc<Core>>, target: Target, at: u64) -> Res<Plan> {
    prepare(&core, &target, at).map(|c| c.plan)
}

/// What a rewind (or its undo) did.
#[derive(Serialize, Default)]
pub struct Applied {
    ok: bool,
    message: String,
    #[serde(flatten)]
    files: Restored,
    /// The agent's conversation dropped the turns.
    conversation: bool,
    turn: usize,
    from: u64,
    to: u64,
    /// The folder changed since the plan was shown: nothing was done; this is the plan now (to confirm again).
    #[serde(skip_serializing_if = "Option::is_none")]
    changed: Option<Plan>,
}

fn plural(n: usize, w: &str) -> String {
    if n == 1 { format!("1 {w}") } else { format!("{n} {w}s") }
}

/// "a.rs, b.rs and 3 more".
fn names(v: &[(String, String)]) -> String {
    let shown: Vec<&str> = v.iter().take(3).map(|(p, _)| p.as_str()).collect();
    match v.len() {
        0 => String::new(),
        n if n <= 3 => shown.join(", "),
        n => format!("{} and {} more", shown.join(", "), n - 3),
    }
}

/// The files left or failed, in words (empty when none).
fn not_done_words(done: &Restored) -> String {
    let mut s = String::new();
    if !done.refused.is_empty() {
        s.push_str(&format!("; {} left as {} ({}: {})", plural(done.refused.len(), "file"), if done.refused.len() == 1 { "it is" } else { "they are" }, names(&done.refused), done.refused[0].1));
    }
    if !done.failed.is_empty() {
        s.push_str(&format!("; {} couldn't be put back ({}: {})", plural(done.failed.len(), "file"), names(&done.failed), done.failed[0].1));
    }
    s
}

#[tauri::command(async)]
pub fn rewind_apply(app: tauri::AppHandle, core: tauri::State<'_, Arc<Core>>, target: Target, at: u64, files_only: bool, token: Option<String>) -> Res<Applied> {
    let ctx = prepare(&core, &target, at)?;
    // Refused before any file is touched.
    if !files_only && let Some(why) = &ctx.plan.conversation_blocked {
        return Err(format!("{why} Restore files only instead? The agent would still remember the later turns."));
    }
    if let Some(why) = &ctx.plan.files_blocked {
        return Err(why.clone());
    }
    let (Some(repo), Some(then)) = (ctx.repo.as_ref(), ctx.target.as_ref()) else { return Err("nothing to go back to".into()) };
    let folder = target.folder()?;
    let key = target.key();
    // The files as they are now: what the plan is checked against, and (recorded just before the first file is
    // touched) what "Undo rewind" brings back.
    let to = now_ms();
    let (before, _) = cp::snapshot(&folder, &key, Kind::Rewind, to, &Limits::default(), false).map_err(|s| s.reason())?;
    let lt: Vec<&str> = ctx.later.iter().map(|x| x.tree.as_str()).collect();
    let pairs = rw::outside_pairs(&ctx.turns, &ctx.snaps, then.ts, &before.tree);
    let pairs: Vec<(&str, &str)> = pairs.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let root = coool_core::changes::canonical_root(&folder);
    let from = ctx.plan.ts.min(at);
    let turn = ctx.plan.turn;
    let mut record = |files: &[PlanFile]| -> Result<(), String> {
        cp::put_ref(&folder, &key, &before).map_err(|e| format!("coool couldn't keep the files as they are now, so it changed nothing: {e}"))?;
        // Written before the first file is touched; `files_only` until the agent accepts the cut.
        let w = Rewound { turn, from, to, files_only: true, before: Some(before.commit.clone()), target: Some(then.commit.clone()), paths: Some(rw::to_record(files)), interrupted: true, ..Default::default() };
        core.changes.add_rewound(&key, w).map_err(|e| format!("coool couldn't record the rewind, so it changed nothing: {e:#}"))
    };
    let done = match rw::apply(repo, &root, &then.commit, &before, &lt, &pairs, token.as_deref(), &mut record, &crate::changes::trash)? {
        Applying::Changed(files) => {
            let mut plan = ctx.plan.clone();
            plan.token = Some(rw::plan_token(&then.commit, &files));
            plan.files = files;
            return Ok(Applied {
                ok: false,
                message: "Files changed since you looked, so nothing was done. This is what a rewind would do now.".into(),
                turn,
                from,
                to,
                changed: Some(plan),
                ..Default::default()
            });
        }
        Applying::Done(d) => d,
    };
    let _ = core.changes.update_rewound(&key, to, |w| w.interrupted = false);
    let mut out = Applied { ok: done.not_done() == 0, turn, from, to, ..Default::default() };
    let back = plural(done.written.len() + done.trashed.len(), "file");
    out.message = format!("{back} back to before turn {turn}");
    if !files_only && done.not_done() > 0 {
        // A file-level refusal never cuts the conversation: the agent keeps the turns whose files are still there.
        out.message = format!(
            "{back} back to before turn {turn}{}. Because not every file went back, the conversation was left as it is: the agent still remembers the later turns. Undo rewind puts back the files this rewind changed.",
            not_done_words(&done)
        );
        out.files = done;
        return Ok(out);
    }
    if !files_only {
        let id = target.chat.ok_or("no live chat")?;
        let at = ctx.keep_at.clone().ok_or("no place to cut the conversation")?;
        let provider = target.provider;
        let agent = if provider == Provider::Codex { "Codex" } else { "Claude Code" };
        core.notifier.user_stopped(id);
        crate::update::hold(&app, provider);
        let r = Hub::rewind_chat_in(&core.hub, id, &at).map_err(|e| format!("{e:#}")).and_then(|_| crate::chat_restarted(&core, id, provider)).and_then(|_| match provider {
            Provider::Claude => claude_resumed(&core, id, Duration::from_secs(3)).map(|_| false),
            Provider::Codex => codex_reverted(&core, id, &target.session_id),
        });
        match r {
            Ok(answered) => {
                // The turns leave the chat's timeline now; the record says "pending" until the agent has answered.
                let _ = core.changes.update_rewound(&key, to, |w| {
                    w.files_only = false;
                    w.pending = !answered;
                });
                out.conversation = answered;
                out.message = format!("Rewound to before turn {turn}: {} left the conversation; {back} restored", plural(ctx.plan.leaving, "turn"));
                if !answered {
                    out.message.push_str(&format!(" ({agent} is still dropping the turns: coool says so here if it can't)"));
                    watch_cut(core.inner().clone(), app.clone(), key.clone(), to, id, provider, target.session_id.clone());
                }
            }
            Err(e) => {
                let _ = core.changes.update_rewound(&key, to, |w| w.settle_cut(Err(e.clone())));
                out.ok = false;
                out.message = format!("{back} restored, but {agent} couldn't be rewound ({e}). The agent still remembers the later turns; Undo rewind brings the files back.");
            }
        }
        core.publish(&app);
    }
    out.message.push_str(&not_done_words(&done));
    out.files = done;
    Ok(out)
}

#[tauri::command(async)]
pub fn rewind_undo(core: tauri::State<'_, Arc<Core>>, target: Target, to: Option<u64>) -> Res<Applied> {
    let folder = target.folder()?;
    let key = target.key();
    let list = core.changes.rewound(&key);
    // Only the latest rewind not undone yet (after two rewinds: the second, then the first).
    let w = coool_core::changes::undoable(&list).cloned().ok_or("There is no rewind to undo.")?;
    if let Some(asked) = to
        && asked != w.to
    {
        return Err(if list.iter().any(|x| x.to == asked && x.undone) { "That rewind was undone already." } else { "Undo the later rewind first: rewinds are undone newest first." }.into());
    }
    let repo = cp::repo_of(&folder).ok_or("this folder isn't a git repository any more")?;
    let tree = |c: &Option<String>| c.as_deref().and_then(|c| cp::tree_of(&repo, c));
    let (Some(before), Some(then)) = (tree(&w.before), tree(&w.target)) else { return Err("The rewind's checkpoints are gone, so coool can't undo it.".into()) };
    // The files as they are now, kept first (what Undo replaces can be recovered too).
    let (now, _) = cp::snapshot(&folder, &key, Kind::Rewind, now_ms(), &Limits::default(), true).map_err(|s| format!("coool couldn't keep the files as they are now, so it didn't undo anything: {}", s.reason()))?;
    let _ = core.changes.update_rewound(&key, w.to, |x| x.undo_before = Some(now.commit.clone()));
    let root = coool_core::changes::canonical_root(&folder);
    let done = rw::undo(&repo, &root, &before, &then, w.paths.as_deref(), &crate::changes::trash);
    // Undone only when nothing failed: else Undo stays, to try again (what went back already is skipped then).
    if done.failed.is_empty() {
        core.changes.update_rewound(&key, w.to, |x| x.undone = true).map_err(|e| format!("{e:#}"))?;
    }
    let n = done.written.len() + done.trashed.len();
    let mut message = format!("{} back as before the rewind", plural(n, "file"));
    if !done.refused.is_empty() {
        message.push_str(&format!(
            "; {} changed after the rewind, so {} left as {} ({})",
            plural(done.refused.len(), "file"),
            if done.refused.len() == 1 { "it was" } else { "they were" },
            if done.refused.len() == 1 { "it is" } else { "they are" },
            names(&done.refused)
        ));
    }
    if !done.failed.is_empty() {
        message.push_str(&format!("; {} couldn't be put back ({}: {}): Undo rewind is still there to try again", plural(done.failed.len(), "file"), names(&done.failed), done.failed[0].1));
    }
    if !w.files_only && done.failed.is_empty() {
        message.push_str("; the conversation stays rewound");
    }
    Ok(Applied { ok: done.not_done() == 0, message, files: done, conversation: false, turn: w.turn, from: w.from, to: w.to, changed: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Codex rewind cuts at the prompt's turn id, and is refused (only the files can go back) for a legacy thread or
    /// a rollout without turn ids.
    #[test]
    fn codex_conversation_cut_needs_a_paginated_thread_and_a_turn_id() {
        let at = coool_core::util::parse_rfc3339_ms("2026-12-10T10:02:00Z").unwrap();
        let meta = |mode: &str| format!(r#"{{"timestamp":"2026-12-10T10:00:00Z","type":"session_meta","payload":{{"id":"t","history_mode":"{mode}"}}}}"#);
        let prompt = r#"{"timestamp":"2026-12-10T10:02:00Z","type":"event_msg","payload":{"type":"item_completed","turn_id":"turn-2","item":{"type":"UserMessage","content":[{"type":"text","text":"again"}]}}}"#;
        let ok = format!("{}\n{prompt}\n", meta("paginated"));
        assert_eq!(conversation_cut(Provider::Codex, ok.as_bytes(), at), Ok("turn-2".into()));
        let legacy = format!("{}\n{prompt}\n", meta("legacy"));
        assert!(conversation_cut(Provider::Codex, legacy.as_bytes(), at).unwrap_err().contains("older format"));
        let bare = format!("{}\n{}\n", meta("paginated"), r#"{"timestamp":"2026-12-10T10:02:00Z","type":"event_msg","payload":{"type":"user_message","message":"again"}}"#);
        assert!(conversation_cut(Provider::Codex, bare.as_bytes(), at).unwrap_err().contains("turn's id"));
        assert!(conversation_cut(Provider::Codex, b"", at).is_err());
    }
}
