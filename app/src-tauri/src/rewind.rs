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
    /// A start's prompt (its identity goes into the snapshot: which turn it belongs to).
    prompt: Option<String>,
    /// An end: the turn ran to its end (not stopped, not failed).
    ok: bool,
}

static TX: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
/// Per folder: whether its last snapshot worked, and why not.
static STATUS: Mutex<Option<HashMap<PathBuf, Option<String>>>> = Mutex::new(None);

/// A chat event from the pump: a prompt sent (a turn starts) or a turn ended. Never blocks.
pub fn on_event(id: usize, e: &coool_core::chat::ChatEventKind, ts: u64, seq: u64) {
    use coool_core::chat::ChatEventKind as E;
    let (kind, prompt, ok) = match e {
        E::UserMessage { steer: false, text, .. } => (Kind::Start, Some(text.clone()), true),
        E::TurnEnd { ok, .. } => (Kind::End, None, *ok),
        _ => return,
    };
    if let Some(tx) = TX.get() {
        let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(Job { id, kind, ts, seq, prompt, ok });
    }
}

/// Chats run over ACP (APP_SPEC "Ladder 3.8"): their checkpoints leave secret-named files out, their rewinds hold
/// protected paths.
fn is_acp(p: Provider) -> bool {
    matches!(p, Provider::OpenCode | Provider::Antigravity)
}

fn key_of(p: Provider, sid: &str) -> String {
    format!("{}:{sid}", p.label())
}

fn set_status(folder: &Path, s: Option<String>) {
    STATUS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(coool_core::changes::canonical_root(folder), s);
}

/// Starts the recorder.
pub fn start(core: Arc<Core>, devices: Arc<crate::device::Devices>) {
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
                    match cp::snapshot_as(&folder, key.as_deref().unwrap_or("pending"), j.kind, j.ts, &Limits::default(), false, j.prompt.as_deref(), is_acp(provider)) {
                        Ok((mut snap, _)) => {
                            set_status(&folder, None);
                            // A start snapshot finished after the agent began a tool may hold some of the turn's
                            // changes: recorded as late, so the turn's start counts as unknown.
                            if j.kind == Kind::Start && cp::late_start(&handle.events_since(j.seq).0, now_ms()) {
                                snap.kind = Kind::Late;
                            }
                            // The house rules look at what the turn changed (projectbook.rs).
                            match snap.kind {
                                Kind::Late => crate::projectbook::turn_lost(j.id, j.prompt.as_deref()),
                                Kind::Start => crate::projectbook::turn_started(j.id, &snap.commit, j.prompt.as_deref()),
                                _ if j.ok => crate::projectbook::turn_ended(&core, &devices, j.id, &folder),
                                _ => {}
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
                        Err(skip) => {
                            if j.kind == Kind::Start {
                                crate::projectbook::turn_lost(j.id, j.prompt.as_deref());
                            }
                            set_status(&folder, Some(skip.reason()));
                        }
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
    /// An ACP chat (OpenCode, Antigravity): its rewind holds the walls' protected paths ([`rw::Held`]).
    fn held(&self) -> Option<rw::Held> {
        is_acp(self.provider).then(|| rw::Held::new(&coool_core::changes::canonical_root(Path::new(&self.cwd))))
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
        Provider::OpenCode | Provider::Antigravity => return Vec::new(),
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

/// The chat's turns as its Changes see them (rewound ones left out): (time, prompt). An ACP chat (OpenCode,
/// Antigravity): coool reads no transcript of theirs, so its turns are the prompts in coool's own record of it, every
/// run's (`chat::acp_store`, APP_SPEC "Ladder 3.9"), else the ones coool saw while it is open
/// ([`coool_core::chat::acp_turns`]); only its files can go back.
fn turns(core: &Core, t: &Target) -> Res<Vec<(u64, String)>> {
    if matches!(t.provider, Provider::OpenCode | Provider::Antigravity) {
        if let Some(list) = recorded_turns(coool_core::chat::acp_store::root(), t.provider, &t.session_id) {
            return Ok(list);
        }
        let id = t.chat.ok_or("This chat isn't open in coool: its turns are known only while it is open.")?;
        let handle = {
            let hub = core.hub.lock().unwrap();
            let c = hub.chat(id).ok_or("This chat isn't running in coool any more.")?;
            if c.session_id().as_deref() != Some(t.session_id.as_str()) {
                return Err("This chat's conversation changed; open it again.".into());
            }
            c.handle()
        };
        return Ok(coool_core::chat::acp_turns(&handle.events_since(0).0));
    }
    let src = sources(core, t);
    if src.is_empty() {
        return Err("this chat's transcript isn't known yet".into());
    }
    let key = t.key();
    let cwd = t.folder()?;
    let w = core.changes.load_wire(&Request { key: &key, cwd: &cwd, sources: &src, scope: Scope::Chat, external: false }, 0, true);
    Ok(w.set.and_then(|s| s.turns).unwrap_or_default().into_iter().map(|t| (t.ts, t.prompt)).collect())
}

/// An ACP chat's turns from coool's own record of it (None: no record, or no store).
fn recorded_turns(root: Option<&Path>, provider: Provider, sid: &str) -> Option<Vec<(u64, String)>> {
    let root = root?;
    coool_core::chat::acp_store::lookup(root, provider, sid)?;
    Some(coool_core::chat::acp_store::turns(root, provider, sid))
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
    // Cuts still pending that no watcher of this run waits on are settled from the agents' histories first.
    reconcile(&core, &target.key());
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
    /// What the person confirms ([`rw::plan_token`], keyed with this launch's secret): the full rewind as shown (its
    /// files, the turns that leave, where the conversation is cut). Apply does nothing else.
    #[serde(skip_serializing_if = "Option::is_none")]
    token: Option<String>,
    /// The same for "Restore files only".
    #[serde(skip_serializing_if = "Option::is_none")]
    token_files: Option<String>,
    /// The chat (provider and session id) the plan is for: in the token.
    #[serde(skip)]
    session: String,
}

impl Plan {
    /// The part of a token that isn't the files: which turns leave and where the conversation is cut (or why it
    /// can't be), and whether only the files go back.
    fn context(&self, files_only: bool, cut: Option<&str>) -> String {
        format!(
            "{}\nsession={}\nturn={}\nleaving={}\nts={}\ncut={}\nblocked={}",
            if files_only { "files" } else { "full" },
            self.session,
            self.turn,
            self.leaving,
            self.ts,
            cut.unwrap_or("-"),
            self.conversation_blocked.as_deref().unwrap_or("-")
        )
    }
    /// Sets both tokens for target `then` (None: no files can go back, so nothing to confirm).
    fn seal(&mut self, then: Option<&str>, cut: Option<&str>) {
        let Some(then) = then else { return };
        self.token_files = Some(rw::plan_token(then, &self.files, &self.context(true, cut)));
        self.token = self.conversation_blocked.is_none().then(|| rw::plan_token(then, &self.files, &self.context(false, cut)));
    }
}

struct Ctx {
    plan: Plan,
    repo: Option<cp::Repo>,
    target: Option<Snap>,
    later: Vec<Snap>,
    /// The turns (times, prompts) and the chat's snapshots (for the pairs outside the turns).
    turns: Vec<cp::TurnAt>,
    snaps: Vec<Snap>,
    /// Where the conversation is cut, and (Claude Code) the prompt it drops.
    keep_at: Option<(String, Option<String>)>,
}

fn prepare(core: &Core, t: &Target, at: u64) -> Res<Ctx> {
    let folder = t.folder()?;
    let list = turns(core, t)?;
    let (i, _) = list.iter().enumerate().min_by_key(|(_, (ts, _))| ts.abs_diff(at)).filter(|(_, (ts, _))| ts.abs_diff(at) <= 120_000).ok_or("That turn isn't in this chat's transcript (or was rewound already).")?;
    let n = i + 1;
    let tts: Vec<cp::TurnAt> = list.iter().map(|(ts, p)| cp::TurnAt::new(*ts, p)).collect();
    let key = t.key();
    let snaps = cp::list(&folder, &key);
    let repo = cp::repo_of(&folder);
    let mut plan = Plan { turn: n, leaving: list.len() - i, prompt: list[i].1.clone(), ts: list[i].0, files: Vec::new(), files_blocked: None, conversation_blocked: None, token: None, token_files: None, session: key.clone() };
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
                plan.files = rw::plan_held(repo, &s.commit, &now.tree, &lt, &pairs, t.held().as_ref()).map_err(|e| e.to_string())?;
                target = Some(s);
                later = l;
            }
        },
    }
    // Can the agent forget the later turns? Claude Code: the message to resume at; Codex: the turn to revert before.
    let mut keep_at: Option<(String, Option<String>)> = None;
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
            Provider::OpenCode | Provider::Antigravity => return Err("This chat's conversation can't be rewound: only its files can go back."),
        }
        .map_err(|_| "This chat's transcript can't be read.")?;
        keep_at = Some(conversation_cut(t.provider, &bytes, plan.ts)?);
        Ok(())
    })()
    .err()
    .map(str::to_string);
    plan.seal(target.as_ref().map(|s| s.commit.as_str()), keep_at.as_ref().map(|k| k.0.as_str()));
    Ok(Ctx { plan, repo, target, later, turns: tts, snaps, keep_at })
}

/// Where the conversation is cut to drop the turn whose prompt is at `ts` (and every later one), from the chat's
/// transcript: Claude Code's message to resume at (`--resume-session-at`), Codex's turn to revert before
/// (`thread/revert`'s `beforeTurnId`), with Claude Code's prompt it drops. Err: why it can't be (said in the
/// confirmation; only the files can go back).
fn conversation_cut(provider: Provider, transcript: &[u8], ts: u64) -> Result<(String, Option<String>), &'static str> {
    match provider {
        Provider::Claude => {
            let cut = rw::claude_cut(transcript, ts).ok_or("coool can't find that turn in Claude Code's transcript.")?;
            Ok((cut.keep.ok_or("Claude Code's transcript has nothing to go on from before that turn (a compaction is in the way).")?, Some(cut.prompt)))
        }
        Provider::Codex => {
            let cut = rw::codex_cut(transcript, ts).ok_or("coool can't find that turn in Codex's history.")?;
            if !cut.paginated {
                return Err("Codex keeps this conversation in its older format, whose turns can't be dropped (only threads with a paginated history can be reverted).");
            }
            Ok((cut.turn.ok_or("Codex's history doesn't record that turn's id, so the conversation can't be cut there.")?, cut.prev))
        }
        // ProviderCaps::rewind_conversation.
        Provider::OpenCode | Provider::Antigravity => Err("This chat's conversation can't be rewound: only its files can go back."),
    }
}

/// Whether the conversation still ends where the plan saw it, right before its cut is sent: as many turns, the same
/// place to cut, and the agent idle.
fn same_boundary(core: &Core, t: &Target, ctx: &Ctx) -> bool {
    let Ok(list) = turns(core, t) else { return false };
    if list.len() != ctx.plan.turn + ctx.plan.leaving - 1 {
        return false;
    }
    let idle = t.chat.and_then(|id| core.hub.lock().unwrap().chat(id).map(|c| c.is_running() && c.state() == ChatState::Idle)).unwrap_or(false);
    if !idle {
        return false;
    }
    let Some(path) = core.hub.lock().unwrap().transcript_path(t.provider, &t.session_id, None) else { return false };
    let bytes = match t.provider {
        Provider::Claude => std::fs::read(path),
        Provider::Codex => coool_core::rollout::read(&path),
        Provider::OpenCode | Provider::Antigravity => return false,
    };
    bytes.ok().and_then(|b| conversation_cut(t.provider, &b, ctx.plan.ts).ok()) == ctx.keep_at
}

/// After a Codex chat's rewind restart: waits for Codex's answer to `thread/revert` (sent before the chat takes
/// anything), by the rewind's ticket. Ok(true): the turns are gone; Ok(false): no answer yet; Err: Codex refused (the
/// thread stays whole).
fn codex_reverted(core: &Core, id: usize, ticket: u64) -> Result<bool, String> {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(30) {
        if let Some(r) = coool_core::chat::take_revert_outcome(ticket) {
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

/// Rewinds whose cut a watcher of this run is waiting on: (chat key, rewind time). The others still pending are
/// settled from the agent's own history ([`reconcile`]).
static WATCHED: Mutex<Option<std::collections::HashSet<(String, u64)>>> = Mutex::new(None);

fn watched(k: &(String, u64), on: bool) {
    let mut g = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
    let s = g.get_or_insert_with(Default::default);
    if on {
        s.insert(k.clone());
    } else {
        s.remove(k);
    }
}

/// A pending cut's answer from the agent's history (None: not known yet). Claude Code: the first line written after
/// the rewind goes on from the kept message, or through the dropped prompt. Codex (only when no watcher of this run
/// waits for it: coool quit or the watcher gave up, and a cut is only ever asked of the start right after the
/// rewind): the reverted turn is gone from the thread's history, or still there.
fn settled_from_history(core: &Core, key: &str, w: &coool_core::changes::Rewound) -> Option<Result<(), String>> {
    let (p, sid) = key.split_once(':')?;
    let provider = match p {
        "claude" => Provider::Claude,
        "codex" => Provider::Codex,
        _ => return None,
    };
    let path = core.hub.lock().unwrap().transcript_path(provider, sid, None)?;
    let cut = w.cut.as_deref()?;
    match provider {
        Provider::Claude => {
            let bytes = std::fs::read(path).ok()?;
            match rw::claude_cut_taken(&bytes, cut, w.cut_prompt.as_deref()?, w.to)? {
                true => Some(Ok(())),
                false => Some(Err("Claude Code went on with the whole conversation".into())),
            }
        }
        Provider::Codex => codex_settled(&coool_core::rollout::read(&path).ok()?, cut, w.cut_keep.as_deref()),
        Provider::OpenCode | Provider::Antigravity => None,
    }
}

/// A pending Codex cut from the thread's whole (logical) history (`coool_core::rollout`, never its newest file alone):
/// the reverted turn still there: refused; gone while the turn before it (`keep`) is there: taken. Anything else (an
/// empty, short or unreadable history, or a record that doesn't name the turn kept): not known, so still pending.
fn codex_settled(history: &[u8], cut: &str, keep: Option<&str>) -> Option<Result<(), String>> {
    if history.is_empty() {
        return None;
    }
    if rw::codex_has_turn(history, cut) {
        return Some(Err("coool stopped before Codex answered, and the turns are still in its history".into()));
    }
    keep.filter(|k| rw::codex_has_turn(history, k)).map(|_| Ok(()))
}

/// Settles the chat's pending cuts that no watcher of this run is waiting on, from the agents' own histories.
fn reconcile(core: &Core, key: &str) {
    let pending: Vec<coool_core::changes::Rewound> = core.changes.rewound(key).into_iter().filter(|w| w.pending).collect();
    for w in pending {
        let k = (key.to_string(), w.to);
        if WATCHED.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|s| s.contains(&k)) {
            continue;
        }
        if let Some(r) = settled_from_history(core, key, &w) {
            let _ = core.changes.update_rewound(key, w.to, |x| x.settle_cut(r));
        }
    }
}

/// Waits (off the command) for the agent's answer to a rewind's cut and writes it into the rewind's record: Codex's
/// answer to `thread/revert` by the rewind's ticket; Claude Code's from its transcript (the first line it writes
/// after the restart). No answer in 10 minutes, or the Claude Code chat stopped: the record stays "pending" and is
/// settled from the agent's history later ([`reconcile`]).
fn watch_cut(core: Arc<Core>, app: tauri::AppHandle, key: String, to: u64, id: usize, provider: Provider, ticket: Option<u64>) {
    let k = (key.clone(), to);
    watched(&k, true);
    let _ = std::thread::Builder::new().name("coool-rewind-cut".into()).spawn(move || {
        let t = Instant::now();
        let r = loop {
            match (provider, ticket) {
                (Provider::Codex, Some(tk)) => {
                    if let Some(r) = coool_core::chat::take_revert_outcome(tk) {
                        break Some(r);
                    }
                }
                _ => {
                    if let Some(w) = core.changes.rewound(&key).into_iter().find(|w| w.to == to)
                        && let Some(r) = settled_from_history(&core, &key, &w)
                    {
                        break Some(r);
                    }
                }
            }
            if !core.hub.lock().unwrap().chat(id).is_some_and(|c| c.is_running()) {
                break if provider == Provider::Codex { Some(Err("Codex stopped before it answered".into())) } else { None };
            }
            if t.elapsed() > Duration::from_secs(600) {
                break None;
            }
            std::thread::sleep(Duration::from_millis(if provider == Provider::Codex { 200 } else { 1000 }));
        };
        watched(&k, false);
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

/// What Undo says about the files it left, once: "; b.txt was changed after the rewind, so it was left as it is",
/// "; 3 files were changed after the rewind and left as they are (a, b, c)"; another reason is named once.
fn undo_left_words(refused: &[(String, String)]) -> String {
    let n = refused.len();
    if refused.iter().all(|(_, why)| why == rw::CHANGED_AFTER) {
        return if n == 1 {
            format!("; {} was changed after the rewind, so it was left as it is", refused[0].0)
        } else {
            format!("; {} were changed after the rewind and left as they are ({})", plural(n, "file"), names(refused))
        };
    }
    if n == 1 {
        format!("; {}: {}", refused[0].0, refused[0].1)
    } else {
        format!("; {} left as they are ({}: {})", plural(n, "file"), names(refused), refused[0].1)
    }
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
    // The token covers the conversation as it is now too (the turns that leave, where it is cut) and the choice.
    let cut = ctx.keep_at.as_ref().map(|k| k.0.as_str());
    let context = ctx.plan.context(files_only, cut);
    let mut record = |files: &[PlanFile]| -> Result<(), String> {
        cp::put_ref(&folder, &key, &before).map_err(|e| format!("coool couldn't keep the files as they are now, so it changed nothing: {e}"))?;
        // Written before the first file is touched; `files_only` until the agent accepts the cut.
        let w = Rewound { turn, from, to, files_only: true, before: Some(before.commit.clone()), target: Some(then.commit.clone()), paths: Some(rw::to_record(files)), interrupted: true, outcomes: true, ..Default::default() };
        core.changes.add_rewound(&key, w).map_err(|e| format!("coool couldn't record the rewind, so it changed nothing: {e:#}"))
    };
    // What was really done to each path, written as it goes (a path begun on is "started" until its end is noted).
    let mut progress = |path: &str, word: &str| -> Result<(), String> {
        core.changes
            .update_rewound(&key, to, |w| {
                if let Some(p) = w.paths.as_mut().and_then(|v| v.iter_mut().find(|p| p.path == path)) {
                    p.done = Some(word.to_string());
                }
            })
            .map_err(|e| format!("{e:#}"))
    };
    let done = match rw::apply(repo, &root, &then.commit, &before, &lt, &pairs, token.as_deref(), &context, &mut record, &mut progress, &crate::changes::trash, target.held().as_ref())? {
        Applying::Changed(files) => {
            let mut plan = ctx.plan.clone();
            plan.files = files;
            plan.seal(Some(&then.commit), cut);
            return Ok(Applied {
                ok: false,
                message: "Files or the conversation changed since you looked, so nothing was done. This is what a rewind would do now.".into(),
                turn,
                from,
                to,
                changed: Some(plan),
                ..Default::default()
            });
        }
        Applying::Done(d) => d,
    };
    let recorded = core.changes.update_rewound(&key, to, |w| {
        w.interrupted = false;
        for (path, word) in &done.outcome {
            if let Some(p) = w.paths.as_mut().and_then(|v| v.iter_mut().find(|p| p.path == *path)) {
                p.done = Some(word.to_string());
            }
        }
    });
    let mut out = Applied { ok: done.not_done() == 0, turn, from, to, ..Default::default() };
    let back = plural(done.written.len() + done.trashed.len(), "file");
    out.message = format!("{back} back to before turn {turn}");
    if let Err(e) = recorded {
        // What was done can't be written down: no cut (Undo must know every file first), and said.
        out.ok = false;
        out.message = format!("{back} back to before turn {turn}{}. coool couldn't record what it did ({e:#}), so the conversation was left as it is; the files as they were before are kept in a checkpoint.", not_done_words(&done));
        out.files = done;
        return Ok(out);
    }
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
        let (at, dropped) = ctx.keep_at.clone().ok_or("no place to cut the conversation")?;
        let provider = target.provider;
        let agent = provider.name();
        // The conversation as it is right now: a turn that finished while the files were going back would be dropped
        // with the cut, unseen.
        if !same_boundary(&core, &target, &ctx) {
            out.message = format!(
                "{back} back to before turn {turn}{}. Another turn finished while the files were going back: the files are restored, the conversation was left as it is (the agent still remembers the later turns). Undo rewind puts back the files this rewind changed.",
                not_done_words(&done)
            );
            out.files = done;
            return Ok(out);
        }
        // Where it is cut, recorded as pending before the request goes (what settles it later, from the agent's own
        // history, even if coool stops right after sending it). The watch is marked first, so a look meanwhile
        // doesn't settle it from a history the agent hasn't written yet.
        let k = (key.clone(), to);
        watched(&k, true);
        let pending = core.changes.update_rewound(&key, to, |w| {
            w.cut = Some(at.clone());
            if provider == Provider::Codex {
                w.cut_keep = dropped.clone();
            } else {
                w.cut_prompt = dropped.clone();
            }
            w.pending = true;
        });
        if let Err(e) = pending {
            watched(&k, false);
            out.ok = false;
            out.message = format!("{back} back to before turn {turn}{}. coool couldn't record the conversation's cut ({e:#}), so it left the conversation as it is: the agent still remembers the later turns.", not_done_words(&done));
            out.files = done;
            return Ok(out);
        }
        core.notifier.user_stopped(id);
        crate::update::hold(&app, provider);
        let mut ticket = None;
        let r = Hub::rewind_chat_in(&core.hub, id, &at)
            .map_err(|e| format!("{e:#}"))
            .and_then(|t| {
                ticket = t;
                crate::chat_restarted(&core, id, provider)
            })
            .and_then(|_| match (provider, ticket) {
                (Provider::Claude, _) => claude_resumed(&core, id, Duration::from_secs(3)).map(|_| false),
                (Provider::Codex, Some(t)) => codex_reverted(&core, id, t),
                (Provider::Codex, None) => Err("coool couldn't ask Codex to drop the turns".into()),
                // `Hub::rewind_chat_in` refuses them first.
                (p @ (Provider::OpenCode | Provider::Antigravity), _) => Err(coool_core::model::Unsupported { provider: p, what: "rewinding the conversation" }.to_string()),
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
                    out.message.push_str(&format!(" ({agent} hasn't confirmed it dropped the turns yet: coool says so here once it has, or if it didn't)"));
                    watch_cut(core.inner().clone(), app.clone(), key.clone(), to, id, provider, ticket);
                } else {
                    watched(&k, false);
                }
            }
            Err(e) => {
                watched(&k, false);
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
    // What Undo does to each path, written as it goes: a retry acts only on the paths not put back yet.
    let mut progress = |path: &str, word: &str| -> Result<(), String> {
        core.changes
            .update_rewound(&key, w.to, |x| {
                if let Some(p) = x.paths.as_mut().and_then(|v| v.iter_mut().find(|p| p.path == path)) {
                    p.undone = Some(word.to_string());
                }
            })
            .map_err(|e| format!("{e:#}"))
    };
    let held = target.held();
    let done = rw::undo_held(&repo, &root, &before, &then, w.paths.as_deref(), w.outcomes, &mut progress, &crate::changes::trash, held.as_ref())?;
    // Undone unless some of it may still go through (a failure, or a file coool won't do now): then Undo stays, to
    // try again (what went back already is skipped then).
    if !done.retry {
        core.changes.update_rewound(&key, w.to, |x| x.undone = true).map_err(|e| format!("{e:#}"))?;
    }
    let n = done.written.len() + done.trashed.len();
    let mut message = format!("{} back as before the rewind", plural(n, "file"));
    if !done.refused.is_empty() {
        message.push_str(&undo_left_words(&done.refused));
    }
    if !done.failed.is_empty() {
        message.push_str(&format!("; {} couldn't be put back ({}: {})", plural(done.failed.len(), "file"), names(&done.failed), done.failed[0].1));
    }
    if done.retry {
        message.push_str(": Undo rewind is still there to try again");
    } else if !w.files_only {
        message.push_str("; the conversation stays rewound");
    }
    Ok(Applied { ok: done.not_done() == 0, message, files: done, conversation: false, turn: w.turn, from: w.from, to: w.to, changed: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_says_why_a_file_was_left_once() {
        let r = |p: &str, w: &str| (p.to_string(), w.to_string());
        let c = rw::CHANGED_AFTER;
        assert_eq!(undo_left_words(&[r("b.txt", c)]), "; b.txt was changed after the rewind, so it was left as it is");
        assert_eq!(undo_left_words(&[r("a", c), r("b", c), r("c", c)]), "; 3 files were changed after the rewind and left as they are (a, b, c)");
        assert_eq!(undo_left_words(&[r("l", "a link or a submodule: coool leaves it to git")]), "; l: a link or a submodule: coool leaves it to git");
    }

    /// A reopened OpenCode chat's turns come from coool's own record of it, every run's (APP_SPEC "Ladder 3.9"); with
    /// no record (or no store) the live chat's events are used instead.
    #[test]
    fn an_acp_chats_turns_come_from_coools_record() {
        use coool_core::chat::{ChatEvent, ChatEventKind, acp_store};
        let root = std::env::temp_dir().join(format!("coool-rewind-acp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let user = |seq: u64, id: &str, text: &str| ChatEvent { seq, ts: seq * 1000, kind: ChatEventKind::UserMessage { id: id.into(), text: text.into(), steer: false, note_id: None, attachments: Vec::new() } };
        let ready = |seq: u64| ChatEvent { seq, ts: seq * 1000, kind: serde_json::from_value(serde_json::json!({"type": "ready", "session_id": "ses_r", "model": "m", "cwd": "/p", "permission_mode": "build", "slash_commands": [], "models": [], "agents": [], "context_window": null})).unwrap() };
        // Two runs of the chat (closed and reopened in between).
        for (run, (id, text)) in [("u1", "first"), ("u2", "second")].into_iter().enumerate() {
            let mut r = acp_store::Recorder::new(&root, Provider::OpenCode, "/p", true);
            let base = run as u64 * 10;
            r.on_event(&ready(base + 1));
            r.on_event(&user(base + 2, id, text));
        }
        assert_eq!(recorded_turns(Some(&root), Provider::OpenCode, "ses_r"), Some(vec![(2000, "first".to_string()), (12000, "second".to_string())]));
        assert_eq!(recorded_turns(Some(&root), Provider::OpenCode, "ses_other"), None);
        assert_eq!(recorded_turns(None, Provider::OpenCode, "ses_r"), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A Codex rewind cuts at the prompt's turn id, and is refused (only the files can go back) for a legacy thread or
    /// a rollout without turn ids.
    #[test]
    fn codex_conversation_cut_needs_a_paginated_thread_and_a_turn_id() {
        let at = coool_core::util::parse_rfc3339_ms("2026-12-10T10:02:00Z").unwrap();
        let meta = |mode: &str| format!(r#"{{"timestamp":"2026-12-10T10:00:00Z","type":"session_meta","payload":{{"id":"t","history_mode":"{mode}"}}}}"#);
        let prompt = r#"{"timestamp":"2026-12-10T10:02:00Z","type":"event_msg","payload":{"type":"item_completed","turn_id":"turn-2","item":{"type":"UserMessage","content":[{"type":"text","text":"again"}]}}}"#;
        let ok = format!("{}\n{prompt}\n", meta("paginated"));
        assert_eq!(conversation_cut(Provider::Codex, ok.as_bytes(), at), Ok(("turn-2".into(), None)));
        let legacy = format!("{}\n{prompt}\n", meta("legacy"));
        assert!(conversation_cut(Provider::Codex, legacy.as_bytes(), at).unwrap_err().contains("older format"));
        let bare = format!("{}\n{}\n", meta("paginated"), r#"{"timestamp":"2026-12-10T10:02:00Z","type":"event_msg","payload":{"type":"user_message","message":"again"}}"#);
        assert!(conversation_cut(Provider::Codex, bare.as_bytes(), at).unwrap_err().contains("turn's id"));
        assert!(conversation_cut(Provider::Codex, b"", at).is_err());
    }

    /// Peer review 3 #6: a pending Codex cut is settled from the thread's whole history (the files earlier reverts
    /// left), never from its newest file alone; an empty or short history settles nothing.
    #[test]
    fn a_pending_codex_cut_is_read_from_the_whole_history() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/core/src/codex_fixtures/segments");
        let home = std::env::temp_dir().join(format!("coool-app-rollout-{}", std::process::id()));
        let day = home.join("sessions/2026/12/11");
        std::fs::create_dir_all(&day).unwrap();
        for e in std::fs::read_dir(&src).unwrap() {
            let e = e.unwrap();
            std::fs::copy(e.path(), day.join(e.file_name())).unwrap();
        }
        let newest = day.join("rollout-2026-12-11T11-07-20-01a26424-2922-71e1-a2c3-beb9e9a546a7_01a26424-72eb-7b30-bea0-bebc51b4dfc9.jsonl");
        let logical = coool_core::rollout::read(&newest).unwrap();
        let physical = std::fs::read(&newest).unwrap();
        let _ = std::fs::remove_dir_all(&home);
        let ids = |b: &[u8]| -> Vec<String> { String::from_utf8_lossy(b).split("\"turn_id\":\"").skip(1).filter_map(|x| x.split('"').next()).map(str::to_string).collect() };
        // A turn the thread still has (an inherited part of its history) that its newest file doesn't hold.
        let inherited = ids(&logical).into_iter().find(|t| !rw::codex_has_turn(&physical, t)).expect("an inherited turn");
        let last = ids(&physical).pop().expect("a turn in the newest file");
        assert!(!rw::codex_has_turn(&physical, &inherited), "the newest file alone would have said the cut was taken");
        assert!(codex_settled(&logical, &inherited, Some(&last)).unwrap().is_err(), "the turn is still in the thread's history");
        // Gone, and the turn before it there: taken.
        assert_eq!(codex_settled(&logical, "turn-not-there", Some(&inherited)), Some(Ok(())));
        // Nothing read, or a history short of the turn the cut keeps: not known.
        assert_eq!(codex_settled(b"", "turn-not-there", Some(&inherited)), None);
        assert_eq!(codex_settled(&physical, "turn-not-there", Some(&inherited)), None);
        assert_eq!(codex_settled(&logical, "turn-not-there", None), None);
    }
}
