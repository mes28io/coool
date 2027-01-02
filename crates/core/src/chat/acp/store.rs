//! coool's own record of its ACP chats (APP_SPEC "Ladder 3.9"): what lets an OpenCode chat survive closing and
//! reopening without coool ever reading OpenCode's session store, config or credentials.
//!
//! One folder per chat under the store's root (`<app data>/acp-chats`, a self-test's own folder in a run; set by the
//! app and handed to the chat host, [`set_root`]; unset, nothing is recorded), named `<provider>-<session id>`:
//! - `record.json`: provider, session id, folder, title (the first prompt), when it was started and last active, the
//!   wall it runs in (`build`: `workspace-write`, else `read-only`), its last mode and model, the highest prompt
//!   number (`u<n>`) so a reopened chat's ids go on from there, and how often it was opened.
//! - `events.jsonl`: the chat's finished events as coool saw them ([`ChatEvent`] JSON, one per line): prompts (not
//!   steering notes), replies, tool calls and their ends, notices, turn ends and costs. No deltas, states or requests.
//!   Capped at [`LOG_CAP`] bytes (`log_full` then; later events are not kept).
//!
//! Both are the account's only (folders 0700, files 0600). The chat process writes them as events happen
//! ([`Recorder`], in the app or the chat host, whichever runs the CLI); the hub lists them ([`Lister`]); a reopened
//! chat shows its log again as its first events ([`seed`]); rewind takes an ACP chat's turns from it ([`turns`]).

use crate::chat::{ChatEvent, ChatEventKind, NoticeLevel};
use crate::model::{Activity, ActivityKind, Origin, Provider, Session, Status, Tokens};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The most a chat's event log grows to.
pub const LOG_CAP: u64 = 32 << 20;
/// Events kept while the session id isn't known yet (a chat that never opens keeps nothing).
const PENDING_CAP: usize = 2000;
const RECORD: &str = "record.json";
const LOG: &str = "events.jsonl";

static ROOT: OnceLock<PathBuf> = OnceLock::new();

/// Where coool keeps its ACP chats' records (the first call wins; an absolute path only).
pub fn set_root(p: PathBuf) {
    if p.is_absolute() {
        let _ = ROOT.set(p);
    }
}

/// The store's root; None: nothing is recorded or listed (unit tests, a build that never set it).
pub fn root() -> Option<&'static Path> {
    ROOT.get().map(PathBuf::as_path)
}

/// coool's record of one ACP chat.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub provider: Provider,
    pub session_id: String,
    pub cwd: String,
    /// The first prompt, on one line.
    #[serde(default)]
    pub title: String,
    pub created_ms: u64,
    pub updated_ms: u64,
    /// The wall it runs in: `workspace-write` (a build chat) when true, else `read-only`. A reopen keeps it.
    pub build: bool,
    /// Its last mode (`build` / `plan`) and model, as the agent last reported them.
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub model: String,
    /// The highest `u<n>` prompt id so far (a reopened chat's ids go on from here, so none repeats).
    #[serde(default)]
    pub users: u64,
    /// Turns that ended.
    #[serde(default)]
    pub turns: u64,
    /// How often coool opened it (1 for a chat never reopened).
    #[serde(default)]
    pub opens: u64,
    /// The event log reached [`LOG_CAP`]: later events aren't kept.
    #[serde(default)]
    pub log_full: bool,
    /// An Antigravity chat's own state folder id (APP_SPEC "Ladder 3.15", [`crate::agyhome::chat_root`]): a reopen
    /// runs on the same folder (its conversation is there). Empty: none (another provider, an older record).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub agy_state: String,
}

/// A session id coool will name a folder after: 1 to 128 letters, digits, `_`, `-` or `.`, not starting with `.`.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && !id.starts_with('.') && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn dir_of(root: &Path, provider: Provider, id: &str) -> Option<PathBuf> {
    valid_id(id).then(|| root.join(format!("{}-{id}", provider.label())))
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// The record of `provider`'s session `id`, if coool has one.
pub fn lookup(root: &Path, provider: Provider, id: &str) -> Option<Record> {
    let d = dir_of(root, provider, id)?;
    let r: Record = serde_json::from_slice(&fs::read(d.join(RECORD)).ok()?).ok()?;
    (r.provider == provider && r.session_id == id).then_some(r)
}

/// The event log of `provider`'s chat `id`, when coool has one.
pub fn log_path(root: &Path, provider: Provider, id: &str) -> Option<PathBuf> {
    dir_of(root, provider, id).map(|d| d.join(LOG)).filter(|p| p.is_file())
}

/// The chat's logged events, oldest first (lines that don't read are skipped).
pub fn read_log(root: &Path, provider: Provider, id: &str) -> Vec<ChatEvent> {
    let Some(d) = dir_of(root, provider, id) else { return Vec::new() };
    let Ok(f) = File::open(d.join(LOG)) else { return Vec::new() };
    BufReader::new(f).lines().map_while(Result::ok).filter_map(|l| serde_json::from_str::<ChatEvent>(&l).ok()).filter(|e| kept(&e.kind)).collect()
}

/// The event logs of `provider`'s recorded chats (for the History index, APP_SPEC "Ladder 3.12"): each folder named
/// `<provider>-<valid id>` that holds a record of that session and a log.
pub fn logs(root: &Path, provider: Provider) -> Vec<PathBuf> {
    let prefix = format!("{}-", provider.label());
    fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|d| {
            let name = d.file_name().to_string_lossy().into_owned();
            let id = name.strip_prefix(&prefix)?;
            let log = d.path().join(LOG);
            (valid_id(id) && d.path().join(RECORD).is_file() && log.is_file()).then_some(log)
        })
        .collect()
}

/// The session id of a log [`logs`] listed (`<root>/<provider>-<id>/events.jsonl`).
pub fn id_of_log(log: &Path, provider: Provider) -> Option<String> {
    if log.file_name()? != LOG {
        return None;
    }
    let dir = log.parent()?.file_name()?.to_str()?;
    dir.strip_prefix(&format!("{}-", provider.label())).filter(|id| valid_id(id)).map(str::to_string)
}

/// The events of the log at `path` (one [`logs`] listed), oldest first.
pub fn read_log_at(path: &Path) -> Vec<ChatEvent> {
    let Ok(f) = File::open(path) else { return Vec::new() };
    BufReader::new(f).lines().map_while(Result::ok).filter_map(|l| serde_json::from_str::<ChatEvent>(&l).ok()).filter(|e| kept(&e.kind)).collect()
}

/// What a reopened chat shows first: its log as (time, event), then a quiet line saying where it comes from.
pub fn seed(root: &Path, provider: Provider, id: &str) -> Vec<(u64, ChatEventKind)> {
    let log = read_log(root, provider, id);
    if log.is_empty() {
        return Vec::new();
    }
    let full = lookup(root, provider, id).is_some_and(|r| r.log_full);
    let mut out: Vec<(u64, ChatEventKind)> = log.into_iter().map(|e| (e.ts, e.kind)).collect();
    let text = if full {
        format!("Reopened this {} chat. Above: coool's own record of it, which reached its size limit (later turns weren't kept).", provider.name())
    } else {
        format!("Reopened this {} chat. Above: coool's own record of it.", provider.name())
    };
    out.push((now_ms(), ChatEventKind::notice(NoticeLevel::Info, text)));
    out
}

/// The chat's turns from its log: each prompt the person sent (not a steering note), as (time, prompt).
pub fn turns(root: &Path, provider: Provider, id: &str) -> Vec<(u64, String)> {
    prompts(&read_log(root, provider, id))
}

/// The prompts among `evs` as (time, text): the turns a rewind goes by.
pub fn prompts(evs: &[ChatEvent]) -> Vec<(u64, String)> {
    evs.iter()
        .filter_map(|e| match &e.kind {
            ChatEventKind::UserMessage { text, steer: false, .. } => Some((e.ts, text.clone())),
            _ => None,
        })
        .collect()
}

/// Which events the log keeps: the conversation's finished parts.
fn kept(k: &ChatEventKind) -> bool {
    matches!(
        k,
        ChatEventKind::UserMessage { steer: false, .. } | ChatEventKind::AssistantMessage { .. } | ChatEventKind::ToolStart { .. } | ChatEventKind::ToolEnd { .. } | ChatEventKind::Notice { .. } | ChatEventKind::TurnEnd { .. } | ChatEventKind::Cost { .. }
    )
}

/// `u<n>` -> n.
fn prompt_number(id: &str) -> Option<u64> {
    id.strip_prefix('u').filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).and_then(|n| n.parse().ok())
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    {
        let mut f = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        f.write_all(bytes)?;
    }
    fs::rename(&tmp, path)
}

/// Records one chat as its events happen (in the process that runs its CLI). Events before the session id is known
/// wait; the folder is made once it is (a chat that never opens leaves nothing).
pub struct Recorder {
    root: PathBuf,
    provider: Provider,
    cwd: String,
    build: bool,
    dir: Option<PathBuf>,
    rec: Option<Record>,
    /// An Antigravity chat's state folder id, written into its record.
    agy_state: String,
    pending: Vec<ChatEvent>,
    log: Option<File>,
    log_len: u64,
    /// Something failed (an id that can't name a folder, a folder that can't be made): nothing more is tried.
    off: bool,
}

impl Recorder {
    pub fn new(root: &Path, provider: Provider, cwd: &str, build: bool) -> Self {
        Recorder { root: root.to_path_buf(), provider, cwd: cwd.to_string(), build, dir: None, rec: None, agy_state: String::new(), pending: Vec::new(), log: None, log_len: 0, off: false }
    }

    /// An Antigravity chat's state folder id, kept in its record (APP_SPEC "Ladder 3.15").
    pub fn agy_state(mut self, id: &str) -> Self {
        self.agy_state = id.to_string();
        self
    }

    /// The record as it stands (None before the session id is known).
    pub fn record(&self) -> Option<&Record> {
        self.rec.as_ref()
    }

    pub fn on_event(&mut self, e: &ChatEvent) {
        if self.off {
            return;
        }
        if let ChatEventKind::Ready { session_id, model, permission_mode, .. } = &e.kind
            && !session_id.is_empty()
        {
            if self.rec.is_none() {
                self.open(session_id);
            }
            if let Some(r) = self.rec.as_mut()
                && (r.model != *model || r.mode != *permission_mode)
            {
                r.model = model.clone();
                r.mode = permission_mode.clone();
                self.save();
            }
            return;
        }
        if !kept(&e.kind) {
            return;
        }
        if self.rec.is_none() {
            if self.pending.len() < PENDING_CAP {
                self.pending.push(e.clone());
            }
            return;
        }
        self.append(e);
    }

    fn open(&mut self, sid: &str) {
        let Some(dir) = dir_of(&self.root, self.provider, sid) else {
            self.off = true;
            return;
        };
        if fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).is_err() {
            self.off = true;
            return;
        }
        let now = now_ms();
        let mut rec = lookup(&self.root, self.provider, sid).unwrap_or(Record {
            provider: self.provider,
            session_id: sid.to_string(),
            cwd: self.cwd.clone(),
            title: String::new(),
            created_ms: now,
            updated_ms: now,
            build: self.build,
            mode: String::new(),
            model: String::new(),
            users: 0,
            turns: 0,
            opens: 0,
            log_full: false,
            agy_state: String::new(),
        });
        if !self.agy_state.is_empty() {
            rec.agy_state = self.agy_state.clone();
        }
        rec.opens += 1;
        rec.updated_ms = now;
        self.log = OpenOptions::new().create(true).append(true).mode(0o600).open(dir.join(LOG)).ok();
        self.log_len = self.log.as_ref().and_then(|f| f.metadata().ok()).map(|m| m.len()).unwrap_or(0);
        self.dir = Some(dir);
        self.rec = Some(rec);
        self.save();
        for e in std::mem::take(&mut self.pending) {
            self.append(&e);
        }
    }

    fn append(&mut self, e: &ChatEvent) {
        let Some(rec) = self.rec.as_mut() else { return };
        let mut save = false;
        match &e.kind {
            ChatEventKind::UserMessage { id, text, .. } => {
                if rec.title.is_empty() {
                    rec.title = crate::util::one_line(text, 80);
                }
                if let Some(n) = prompt_number(id).filter(|n| *n > rec.users) {
                    rec.users = n;
                }
                rec.updated_ms = e.ts.max(rec.updated_ms);
                save = true;
            }
            ChatEventKind::TurnEnd { .. } => {
                rec.turns += 1;
                rec.updated_ms = e.ts.max(rec.updated_ms);
                save = true;
            }
            _ => {}
        }
        if !rec.log_full {
            let line = serde_json::to_string(e).unwrap_or_default();
            if self.log_len + line.len() as u64 + 1 > LOG_CAP {
                rec.log_full = true;
                save = true;
            } else if let Some(f) = self.log.as_mut()
                && writeln!(f, "{line}").is_ok()
            {
                self.log_len += line.len() as u64 + 1;
            }
        }
        if save {
            self.save();
        }
    }

    fn save(&self) {
        if let (Some(dir), Some(rec)) = (&self.dir, &self.rec) {
            let _ = write_private(&dir.join(RECORD), &serde_json::to_vec_pretty(rec).unwrap_or_default());
        }
    }
}

/// Every record under `root`, newest first.
pub fn list(root: &Path) -> Vec<Record> {
    let mut out: Vec<Record> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|d| {
            let name = d.file_name().to_string_lossy().into_owned();
            let (p, id) = name.split_once('-')?;
            lookup(root, Provider::parse(p)?, id)
        })
        .collect();
    out.sort_by_key(|r| std::cmp::Reverse(r.updated_ms));
    out
}

/// A logged chat as a timeline: prompts, replies, tool calls, failed steps and errors.
pub fn activity(evs: &[ChatEvent]) -> Vec<Activity> {
    let mut out = Vec::new();
    for e in evs {
        let ts = crate::util::short_time_ms(e.ts);
        let a = match &e.kind {
            ChatEventKind::UserMessage { text, steer: false, attachments, .. } => {
                let mut a = Activity::message(ts, ActivityKind::Prompt, text, 400);
                a.attachments = attachments.clone();
                a
            }
            ChatEventKind::AssistantMessage { text, .. } => Activity::message(ts, ActivityKind::Text, text, 400),
            ChatEventKind::ToolStart { summary, .. } => Activity::line(ts, ActivityKind::Tool, summary.clone()),
            ChatEventKind::ToolEnd { ok: false, output, .. } => {
                let mut a = Activity::message(ts, ActivityKind::Error, if output.trim().is_empty() { "failed" } else { output }, 200);
                a.step = true;
                a
            }
            ChatEventKind::Notice { level: NoticeLevel::Error, text, .. } => Activity::message(ts, ActivityKind::Error, text, 200),
            _ => continue,
        };
        crate::model::push_activity(&mut out, a);
    }
    out
}

/// A record and its log as a session row (ended; the hub marks it live when a chat runs it).
pub fn session(r: &Record, evs: &[ChatEvent]) -> Session {
    let last_prompt = evs.iter().rev().find_map(|e| match &e.kind {
        ChatEventKind::UserMessage { text, steer: false, .. } => Some(text.clone()),
        _ => None,
    });
    let prompts = evs.iter().filter(|e| matches!(e.kind, ChatEventKind::UserMessage { steer: false, .. })).count() as u32;
    Session {
        provider: r.provider,
        id: r.session_id.clone(),
        title: r.title.clone(),
        cwd: r.cwd.clone(),
        project: String::new(),
        model: r.model.clone(),
        pid: None,
        status: Status::Ended,
        current: None,
        last_prompt,
        tokens: Tokens::default(),
        activity: std::sync::Arc::new(activity(evs)),
        agents: Vec::new(),
        updated: UNIX_EPOCH + Duration::from_millis(r.updated_ms),
        last_event: Some(r.updated_ms),
        managed: None,
        chat: None,
        models: Vec::new(),
        loaded: true,
        origin: Origin::Coool,
        parent: None,
        live_children: 0,
        background_tasks: false,
        waiting_for: None,
        shells: Vec::new(),
        internal: Vec::new(),
        lane: None,
        lanes: Vec::new(),
        title_facts: crate::titles::Facts { prompts, ..Default::default() },
        name: None,
    }
}

/// The hub's source of ACP sessions: each record within the recent window as a session row, rebuilt only when its
/// files changed (size and time).
#[derive(Default)]
pub struct Lister {
    cache: HashMap<PathBuf, (Stamp, Session)>,
}

type Stamp = (Option<SystemTime>, u64, Option<SystemTime>, u64);

fn stamp(dir: &Path) -> Stamp {
    let m = |p: PathBuf| fs::metadata(p).ok().map(|m| (m.modified().ok(), m.len())).unwrap_or((None, 0));
    let (a, b) = m(dir.join(RECORD));
    let (c, d) = m(dir.join(LOG));
    (a, b, c, d)
}

impl Lister {
    /// The sessions of the providers `on` lets start chats, updated within `window` of now, and those whose log is
    /// `pinned` (opened from History) whatever their age.
    pub fn sessions(&mut self, root: &Path, window: Duration, on: impl Fn(Provider) -> bool, pinned: &[PathBuf]) -> Vec<Session> {
        let now = SystemTime::now();
        let mut seen = Vec::new();
        let mut out = Vec::new();
        for d in fs::read_dir(root).into_iter().flatten().flatten() {
            let name = d.file_name().to_string_lossy().into_owned();
            let Some((p, id)) = name.split_once('-') else { continue };
            let Some(provider) = Provider::parse(p).filter(|p| on(*p)) else { continue };
            let dir = d.path();
            let st = stamp(&dir);
            seen.push(dir.clone());
            let s = match self.cache.get(&dir) {
                Some((old, s)) if *old == st => s.clone(),
                _ => {
                    let Some(r) = lookup(root, provider, id) else { continue };
                    let s = session(&r, &read_log(root, provider, id));
                    self.cache.insert(dir.clone(), (st, s.clone()));
                    s
                }
            };
            if now.duration_since(s.updated).is_ok_and(|age| age > window) && !pinned.contains(&dir.join(LOG)) {
                continue;
            }
            out.push(s);
        }
        self.cache.retain(|k, _| seen.contains(k));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::ChatEvent;
    use serde_json::json;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("coool-acp-store-{tag}-{}-{}", std::process::id(), now_ms()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn ev(seq: u64, ts: u64, kind: ChatEventKind) -> ChatEvent {
        ChatEvent { seq, ts, kind }
    }

    fn ready(sid: &str, mode: &str) -> ChatEventKind {
        ChatEventKind::Ready { session_id: sid.into(), model: "opencode-go/m".into(), cwd: "/p".into(), permission_mode: mode.into(), slash_commands: vec![], models: vec![], agents: vec![], context_window: None }
    }

    fn user(id: &str, text: &str) -> ChatEventKind {
        ChatEventKind::UserMessage { id: id.into(), text: text.into(), steer: false, note_id: None, attachments: vec![] }
    }

    fn reply(id: &str, text: &str) -> ChatEventKind {
        ChatEventKind::AssistantMessage { id: id.into(), text: text.into(), model: "m".into(), parent_tool_id: None }
    }

    /// One run of a chat: a prompt before the session is known, deltas and states (not kept), a tool, a turn end.
    fn run(r: &mut Recorder, sid: &str, from: u64, n: u64, mode: &str) {
        let mut seq = from;
        let mut push = |k: ChatEventKind| {
            seq += 1;
            r.on_event(&ev(seq, 1_000 * seq, k));
        };
        push(user(&format!("u{n}"), &format!("prompt {n}")));
        push(ready(sid, mode));
        push(ChatEventKind::State { state: crate::chat::ChatState::Working });
        push(ChatEventKind::TextDelta { message_id: format!("m{n}"), text: "par".into(), parent_tool_id: None });
        push(reply(&format!("m{n}"), &format!("answer {n}")));
        push(ChatEventKind::ToolStart { id: format!("t{n}"), name: "Read".into(), summary: "Read · a.rs".into(), input: json!({"file_path": "a.rs"}), parent_tool_id: None });
        push(ChatEventKind::ToolEnd { id: format!("t{n}"), ok: false, output: "no such file".into(), artifact: None, pictures: None });
        push(ChatEventKind::PermissionRequest { request_id: "r".into(), tool: "x".into(), summary: "x".into(), input: json!({}), remember: vec![] });
        push(ChatEventKind::TurnEnd { duration_ms: 5, ok: true });
    }

    #[test]
    fn a_chat_is_recorded_once_its_session_is_known() {
        let root = tmp("rec");
        let mut r = Recorder::new(&root, Provider::OpenCode, "/p", true);
        run(&mut r, "ses_abc", 0, 1, "build");
        let rec = lookup(&root, Provider::OpenCode, "ses_abc").unwrap();
        assert_eq!((rec.cwd.as_str(), rec.title.as_str(), rec.build, rec.mode.as_str(), rec.model.as_str(), rec.users, rec.turns, rec.opens), ("/p", "prompt 1", true, "build", "opencode-go/m", 1, 1, 1));
        // The prompt sent before the session id was known is kept, in order; deltas, states and requests aren't.
        let log = read_log(&root, Provider::OpenCode, "ses_abc");
        let kinds: Vec<&str> = log.iter().map(|e| match e.kind {
            ChatEventKind::UserMessage { .. } => "user",
            ChatEventKind::AssistantMessage { .. } => "reply",
            ChatEventKind::ToolStart { .. } => "tool",
            ChatEventKind::ToolEnd { .. } => "end",
            ChatEventKind::TurnEnd { .. } => "turn",
            _ => "other",
        }).collect();
        assert_eq!(kinds, ["user", "reply", "tool", "end", "turn"]);
        assert_eq!(log[0].ts, 1_000);
        // The account's only.
        use std::os::unix::fs::PermissionsExt;
        let dir = root.join("opencode-ses_abc");
        assert_eq!(fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        for f in [RECORD, LOG] {
            assert_eq!(fs::metadata(dir.join(f)).unwrap().permissions().mode() & 0o777, 0o600, "{f}");
        }
        // A second run (a reopen) appends, keeps the first title and wall, and counts the open.
        let mut r = Recorder::new(&root, Provider::OpenCode, "/p", false);
        run(&mut r, "ses_abc", 100, 2, "plan");
        let rec = lookup(&root, Provider::OpenCode, "ses_abc").unwrap();
        assert_eq!((rec.title.as_str(), rec.build, rec.mode.as_str(), rec.users, rec.turns, rec.opens), ("prompt 1", true, "plan", 2, 2, 2));
        assert_eq!(turns(&root, Provider::OpenCode, "ses_abc").iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>(), ["prompt 1", "prompt 2"]);
        let _ = fs::remove_dir_all(&root);
    }

    /// An Antigravity chat's state folder id is kept in its record (APP_SPEC "Ladder 3.15"), so a reopen runs on the
    /// same folder; a reopen's recorder keeps it; other records carry none (and older records read without one).
    #[test]
    fn an_antigravity_chats_state_folder_is_recorded() {
        let root = tmp("agystate");
        let id = "0123456789abcdef0123456789abcdef";
        let mut r = Recorder::new(&root, Provider::Antigravity, "/p", false).agy_state(id);
        run(&mut r, "g1", 0, 1, "plan");
        assert_eq!(lookup(&root, Provider::Antigravity, "g1").unwrap().agy_state, id);
        let mut again = Recorder::new(&root, Provider::Antigravity, "/p", false).agy_state(id);
        run(&mut again, "g1", 2, 1, "plan");
        let rec = lookup(&root, Provider::Antigravity, "g1").unwrap();
        assert_eq!((rec.agy_state.as_str(), rec.opens), (id, 2));
        let mut o = Recorder::new(&root, Provider::OpenCode, "/p", false);
        run(&mut o, "ses_x", 0, 1, "plan");
        assert_eq!(lookup(&root, Provider::OpenCode, "ses_x").unwrap().agy_state, "");
        assert!(!fs::read_to_string(root.join("opencode-ses_x").join("record.json")).unwrap().contains("agy_state"));
    }

    #[test]
    fn a_chat_that_never_opens_leaves_nothing_and_odd_ids_name_no_folder() {
        let root = tmp("none");
        let mut r = Recorder::new(&root, Provider::OpenCode, "/p", false);
        r.on_event(&ev(1, 1, user("u1", "hi")));
        r.on_event(&ev(2, 2, ChatEventKind::TurnEnd { duration_ms: 0, ok: false }));
        assert!(fs::read_dir(&root).unwrap().next().is_none());
        for bad in ["../x", "a/b", ".hidden", "", "x y", &"a".repeat(129)] {
            assert!(!valid_id(bad), "{bad:?}");
            let mut r = Recorder::new(&root, Provider::OpenCode, "/p", false);
            r.on_event(&ev(1, 1, ready(bad, "plan")));
            r.on_event(&ev(2, 2, user("u1", "hi")));
            assert!(r.record().is_none());
        }
        assert!(fs::read_dir(&root).unwrap().next().is_none(), "nothing written for a bad id");
        assert!(valid_id("ses_d9ba88ec8ffee4kPLweqjr0BV3") && valid_id("1b8f1a30-d93c-4fdd-9845-eb649e94be07"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_log_stops_at_its_cap() {
        let root = tmp("cap");
        let mut r = Recorder::new(&root, Provider::OpenCode, "/p", false);
        r.on_event(&ev(1, 1, ready("ses_big", "plan")));
        let big = "x".repeat(1 << 20);
        for i in 0..40 {
            r.on_event(&ev(2 + i, 2 + i, reply(&format!("m{i}"), &big)));
        }
        let size = fs::metadata(root.join("opencode-ses_big").join(LOG)).unwrap().len();
        assert!(size <= LOG_CAP, "{size}");
        assert!(lookup(&root, Provider::OpenCode, "ses_big").unwrap().log_full);
        // The reopened chat says its record is cut.
        let s = seed(&root, Provider::OpenCode, "ses_big");
        assert!(matches!(&s.last().unwrap().1, ChatEventKind::Notice { text, .. } if text.contains("size limit")));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn seed_listing_and_timeline() {
        let root = tmp("list");
        let mut r = Recorder::new(&root, Provider::OpenCode, "/p", true);
        run(&mut r, "ses_one", 0, 1, "build");
        let s = seed(&root, Provider::OpenCode, "ses_one");
        assert_eq!(s.len(), 6, "five logged events and the reopen line");
        assert_eq!(s[0], (1_000, user("u1", "prompt 1")));
        assert!(matches!(&s[5].1, ChatEventKind::Notice { level: NoticeLevel::Info, text, .. } if text.starts_with("Reopened this OpenCode chat")));
        assert!(seed(&root, Provider::OpenCode, "ses_none").is_empty());
        // The session row: ended, coool's, titled by the first prompt, its timeline from the log.
        let mut l = Lister::default();
        let rows = l.sessions(&root, Duration::from_secs(1 << 40), |_| true, &[]);
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!((row.provider, row.id.as_str(), row.cwd.as_str(), row.status, row.origin, row.title.as_str(), row.last_prompt.as_deref()), (Provider::OpenCode, "ses_one", "/p", Status::Ended, Origin::Coool, "prompt 1", Some("prompt 1")));
        let kinds: Vec<ActivityKind> = row.activity.iter().map(|a| a.kind).collect();
        assert_eq!(kinds, [ActivityKind::Prompt, ActivityKind::Text, ActivityKind::Tool, ActivityKind::Error]);
        assert!(row.activity[3].step);
        // Off providers and old records aren't listed; the cache follows the files.
        assert!(l.sessions(&root, Duration::from_secs(1 << 40), |p| p != Provider::OpenCode, &[]).is_empty());
        let mut old = lookup(&root, Provider::OpenCode, "ses_one").unwrap();
        old.updated_ms = now_ms() - 3 * 3600 * 1000;
        write_private(&root.join("opencode-ses_one").join(RECORD), &serde_json::to_vec(&old).unwrap()).unwrap();
        assert!(l.sessions(&root, Duration::from_secs(3600), |_| true, &[]).is_empty(), "last active three hours ago");
        assert_eq!(l.sessions(&root, Duration::from_secs(4 * 3600), |_| true, &[]).len(), 1);
        fs::remove_dir_all(root.join("opencode-ses_one")).unwrap();
        assert!(l.sessions(&root, Duration::from_secs(1 << 40), |_| true, &[]).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    /// APP_SPEC "Ladder 3.12": History reads the logs by path; a chat older than the window is listed while pinned.
    #[test]
    fn history_finds_the_logs_and_a_pinned_old_chat_is_listed() {
        let root = tmp("hist");
        let mut r = Recorder::new(&root, Provider::OpenCode, "/p", true);
        run(&mut r, "ses_h", 0, 1, "build");
        let mut r = Recorder::new(&root, Provider::Antigravity, "/p", false);
        run(&mut r, "ses_g", 0, 1, "plan");
        fs::create_dir_all(root.join("opencode-.hidden")).unwrap();
        let found = logs(&root, Provider::OpenCode);
        assert_eq!(found, vec![root.join("opencode-ses_h").join(LOG)]);
        assert_eq!(id_of_log(&found[0], Provider::OpenCode).as_deref(), Some("ses_h"));
        assert_eq!(id_of_log(&found[0], Provider::Antigravity), None);
        assert_eq!(id_of_log(&root.join("opencode-ses_h").join(RECORD), Provider::OpenCode), None);
        assert_eq!(read_log_at(&found[0]).len(), read_log(&root, Provider::OpenCode, "ses_h").len());
        let mut old = lookup(&root, Provider::OpenCode, "ses_h").unwrap();
        old.updated_ms = now_ms() - 3 * 24 * 3600 * 1000;
        write_private(&root.join("opencode-ses_h").join(RECORD), &serde_json::to_vec(&old).unwrap()).unwrap();
        let mut l = Lister::default();
        let day = Duration::from_secs(24 * 3600);
        assert!(l.sessions(&root, day, |p| p == Provider::OpenCode, &[]).is_empty(), "older than the window");
        assert_eq!(l.sessions(&root, day, |p| p == Provider::OpenCode, &found).len(), 1, "opened from History");
        let _ = fs::remove_dir_all(&root);
    }

    /// APP_SPEC "Ladder 3.10": with the gate as the hub uses it, OpenCode's records are listed (unless
    /// `COOOL_ACP_CHATS=0`), an Antigravity record only where its chats are on (APP_SPEC "Ladder 3.11").
    #[test]
    fn the_lists_show_opencode_records_never_antigravitys() {
        let root = tmp("gate");
        let mut r = Recorder::new(&root, Provider::OpenCode, "/p", true);
        run(&mut r, "ses_oc", 0, 1, "build");
        let mut r = Recorder::new(&root, Provider::Antigravity, "/p", false);
        run(&mut r, "ses_agy", 0, 1, "plan");
        let mut l = Lister::default();
        assert_eq!(l.sessions(&root, Duration::from_secs(1 << 40), |_| true, &[]).len(), 2);
        // Antigravity's only where its chats are on (a debug build with COOOL_AGY_CHATS=1, APP_SPEC "Ladder 3.11"); the
        // switches given, never read from the process environment here.
        for (acp, agy, debug, oc, ag) in [(None, None, true, true, false), (Some("0"), None, true, false, false), (None, Some("1"), true, true, true), (None, Some("1"), false, true, false), (Some("0"), Some("1"), true, false, true)] {
            let listed: Vec<Provider> = l.sessions(&root, Duration::from_secs(1 << 40), |p| p.enabled_by(acp, agy, debug), &[]).iter().map(|s| s.provider).collect();
            assert_eq!((listed.contains(&Provider::OpenCode), listed.contains(&Provider::Antigravity)), (oc, ag), "{acp:?} {agy:?} {debug}");
        }
        let only_oc: Vec<Provider> = l.sessions(&root, Duration::from_secs(1 << 40), |p| p == Provider::OpenCode, &[]).iter().map(|s| s.provider).collect();
        assert_eq!(only_oc, [Provider::OpenCode]);
        let _ = fs::remove_dir_all(&root);
    }
}
