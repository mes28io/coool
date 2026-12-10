//! Checkpoints and rewind (APP_SPEC "Checkpoints and rewind") around `coool_core::checkpoints`.
//!
//! - The recorder: at each turn's start (the person's prompt reaching the chat) and end, the pump hands the chat id
//!   to one worker thread, which records the chat's folder as a hidden git commit. Nothing waits for it; a chat
//!   whose session id isn't known yet gets its ref once it is. Every 6 hours per repository, the snapshots of chats
//!   whose transcript is gone (and that are a week old) are dropped.
//! - `checkpoints_state`: whether this chat's folder gets checkpoints (and why not), how many, and its rewinds.
//! - `rewind_plan`: what rewinding to before a turn would do (files, turns that leave, whether the agent can forget).
//! - `rewind_apply`: does it (or only the files); `rewind_undo`: brings the files back as they were before it.

use crate::{Core, Res};
use coool_core::changes::{Request, Rewound, Scope, Source, now_ms, record::Kind as RKind};
use coool_core::chat::ChatState;
use coool_core::checkpoints::rewind::{self as rw, PlanFile, Restored};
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
}

static TX: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
/// Per folder: whether its last snapshot worked, and why not.
static STATUS: Mutex<Option<HashMap<PathBuf, Option<String>>>> = Mutex::new(None);

/// A chat event from the pump: a prompt sent (a turn starts) or a turn ended. Never blocks.
pub fn on_event(id: usize, e: &coool_core::chat::ChatEventKind, ts: u64) {
    use coool_core::chat::ChatEventKind as E;
    let kind = match e {
        E::UserMessage { steer: false, .. } => Kind::Start,
        E::TurnEnd { .. } => Kind::End,
        _ => return,
    };
    if let Some(tx) = TX.get() {
        let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(Job { id, kind, ts });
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
                    let found = core.hub.lock().unwrap().chat(j.id).map(|c| (c.provider, c.cwd.clone(), c.session_id()));
                    let Some((provider, cwd, sid)) = found else { continue };
                    if cwd.is_empty() {
                        continue;
                    }
                    let folder = PathBuf::from(&cwd);
                    let key = sid.as_deref().map(|s| key_of(provider, s));
                    match cp::snapshot(&folder, key.as_deref().unwrap_or("pending"), j.kind, j.ts, &Limits::default(), key.is_some()) {
                        Ok((snap, _)) => {
                            set_status(&folder, None);
                            match &key {
                                Some(k) if j.kind == Kind::End => {
                                    cp::prune(&folder, k, cp::KEEP_TURNS);
                                }
                                Some(_) => {}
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
    Ok(CheckpointsState { on: reason.is_none(), reason, count, rewinds: core.changes.rewound(&target.key()) })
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
}

struct Ctx {
    plan: Plan,
    repo: Option<cp::Repo>,
    target: Option<Snap>,
    later: Vec<Snap>,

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
    let mut plan = Plan { turn: n, leaving: list.len() - i, prompt: list[i].1.clone(), ts: list[i].0, files: Vec::new(), files_blocked: None, conversation_blocked: None };
    let mut target = None;
    let mut later = Vec::new();
    match (&repo, rw::target_for(&tts, &snaps, n)) {
        (None, _) => plan.files_blocked = Some(cp::Skip::NotRepo.reason()),
        (Some(_), None) => plan.files_blocked = Some("coool has no checkpoint from before this turn (checkpoints are kept from coool 0.7.2 on, for the last 50 turns).".into()),
        (Some(repo), Some((s, l))) => match cp::snapshot(&folder, &key, Kind::Rewind, now_ms(), &Limits::default(), false) {
            Err(skip) => plan.files_blocked = Some(skip.reason()),
            Ok((now, _)) => {
                let lt: Vec<&str> = l.iter().map(|x| x.tree.as_str()).collect();
                let pairs = rw::outside_pairs(&tts, &snaps, s.ts, &now.tree);
                let pairs: Vec<(&str, &str)> = pairs.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
                plan.files = rw::plan(repo, &s.tree, &now.tree, &lt, &pairs).map_err(|e| e.to_string())?;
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
        let bytes = std::fs::read(path).map_err(|_| "This chat's transcript can't be read.")?;
        keep_at = Some(conversation_cut(t.provider, &bytes, plan.ts)?);
        Ok(())
    })()
    .err()
    .map(str::to_string);
    Ok(Ctx { plan, repo, target, later, keep_at })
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
}

fn plural(n: usize, w: &str) -> String {
    if n == 1 { format!("1 {w}") } else { format!("{n} {w}s") }
}

#[tauri::command(async)]
pub fn rewind_apply(app: tauri::AppHandle, core: tauri::State<'_, Arc<Core>>, target: Target, at: u64, files_only: bool) -> Res<Applied> {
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
    // The files as they are now, kept so "Undo rewind" can bring them back.
    let to = now_ms();
    let (before, _) = cp::snapshot(&folder, &key, Kind::Rewind, to, &Limits::default(), true).map_err(|s| s.reason())?;
    let lt: Vec<&str> = ctx.later.iter().map(|x| x.tree.as_str()).collect();
    let files = rw::plan(repo, &then.tree, &before.tree, &lt, &[]).map_err(|e| e.to_string())?;
    let root = coool_core::changes::canonical_root(&folder);
    let done = rw::restore(repo, &root, &then.tree, &files, &crate::changes::trash);
    let from = ctx.plan.ts.min(at);

    core.changes
        .add_rewound(&key, Rewound { turn: ctx.plan.turn, from, to, files_only, before: Some(before.commit.clone()), target: Some(then.commit.clone()), undone: false })
        .map_err(|e| format!("couldn't record the rewind: {e:#}"))?;
    let mut out = Applied { ok: done.refused.is_empty(), turn: ctx.plan.turn, from, to, ..Default::default() };
    let back = plural(done.written.len() + done.trashed.len(), "file");
    out.message = format!("{back} back to before turn {}", ctx.plan.turn);
    if !files_only {
        let id = target.chat.ok_or("no live chat")?;
        let at = ctx.keep_at.clone().ok_or("no place to cut the conversation")?;
        let provider = target.provider;
        core.notifier.user_stopped(id);
        crate::update::hold(&app, provider);
        let r = Hub::rewind_chat_in(&core.hub, id, &at).map_err(|e| format!("{e:#}")).and_then(|_| crate::chat_restarted(&core, id, provider)).and_then(|_| match provider {
            Provider::Claude => Ok(true),
            Provider::Codex => codex_reverted(&core, id, &target.session_id),
        });
        match r {
            Ok(answered) => {
                out.conversation = true;
                out.message = format!("Rewound to before turn {}: {} left the conversation; {back} restored", ctx.plan.turn, plural(ctx.plan.leaving, "turn"));
                if !answered {
                    out.message.push_str(" (Codex is still dropping the turns: the chat says if it can't)");
                }
            }
            Err(e) => {
                let _ = core.changes.update_last_rewound(&key, |w| w.files_only = true);
                out.ok = false;
                out.message = format!("{back} restored, but {} couldn't be rewound ({e}). The agent still remembers the later turns; Undo rewind brings the files back.", if provider == Provider::Codex { "Codex" } else { "Claude Code" });
            }
        }
        core.publish(&app);
    }
    if !done.refused.is_empty() {
        out.message.push_str(&format!("; {} left as they are", plural(done.refused.len(), "file")));
    }
    out.files = done;
    Ok(out)
}

#[tauri::command(async)]
pub fn rewind_undo(core: tauri::State<'_, Arc<Core>>, target: Target) -> Res<Applied> {
    let folder = target.folder()?;
    let key = target.key();
    let w = core.changes.rewound(&key).into_iter().next_back().ok_or("nothing to undo")?;
    if w.undone {
        return Err("That rewind was undone already.".into());
    }
    let repo = cp::repo_of(&folder).ok_or("this folder isn't a git repository any more")?;
    let tree = |c: &Option<String>| c.as_deref().and_then(|c| cp::tree_of(&repo, c));
    let (Some(before), Some(then)) = (tree(&w.before), tree(&w.target)) else { return Err("the rewind's checkpoints are gone".into()) };
    let (now, _) = cp::snapshot(&folder, &key, Kind::Rewind, now_ms(), &Limits::default(), false).map_err(|s| s.reason())?;
    // Back to how the files were right before the rewind; what the rewind recreated (in its target, not before it) goes.
    let files = rw::plan(&repo, &before, &now.tree, &[then.as_str()], &[]).map_err(|e| e.to_string())?;
    let root = coool_core::changes::canonical_root(&folder);
    let done = rw::restore(&repo, &root, &before, &files, &crate::changes::trash);
    core.changes.update_last_rewound(&key, |w| w.undone = true).map_err(|e| format!("{e:#}"))?;
    let n = done.written.len() + done.trashed.len();
    let mut message = format!("{} back as before the rewind", plural(n, "file"));
    if !w.files_only {
        message.push_str("; the conversation stays rewound");
    }
    Ok(Applied { ok: done.refused.is_empty(), message, files: done, conversation: false, turn: w.turn, from: w.from, to: w.to })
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
