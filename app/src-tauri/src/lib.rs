//! Tauri shell around `coool_core::hub::Hub`.
//!
//! One `Hub` behind a mutex, refreshed by a background thread as soon as a
//! transcript or registry file changes (file-system events, see
//! `coool_core::watch`), when kicked, and at least once a second. It sends the
//! UI one full `sessions` payload, then `sessions-delta`s carrying only the
//! sessions that changed. A ~16ms pump (asleep while nothing streams) sends raw PTY bytes to xterm.js
//! (`pty-output`, `pty-exit`) and chat events (`chat-event`); it reads through
//! handles cloned out of the Hub, so a slow refresh never delays streamed text.
//! See docs/APP_SPEC.md ("Backend contract") and docs/CHAT_SPEC.md.

mod attach;
mod apps;
mod capprobe;
mod changes;
mod artifact;
mod browser;
mod chatctx;
mod chathost;
mod design;
mod device;
mod env;
mod folders;
mod glass;
mod history;
mod ladder;
mod lanewall;
mod lid;
mod life;
mod media;
mod login;
mod menubar;
mod motion;
mod moved;
mod notify;
mod perf;
mod power;
mod pr;
mod prefs;
mod projectbook;
mod projectfile;
mod remote;
mod rewind;
mod selftest;
mod setupwall;
mod trace;
mod update;
mod view3d;
mod voice;
mod wallshare;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use coool_core::chat::{ChatEvent, ChatEventKind, ChatHandle, ChatOptions, ChatState};
use coool_core::hub::Hub;
use coool_core::explain;
use coool_core::insights::{self, Insight, Insights};
use coool_core::model::{Provider, Session};
use coool_core::wire::Sent;
use coool_core::pty::RawLog;
use coool_core::usage::{PlanUsage, ResetOutcome, UsageMonitor};
use coool_core::watch::{Watch, Waker};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};

/// Byte-stream handles for one managed PTY, cloned out of the Hub at spawn so
/// the output pump never has to take the Hub lock (a disk refresh can hold it).
struct Stream {
    raw: Arc<Mutex<RawLog>>,
    exited: Arc<Mutex<bool>>,
    offset: u64,
    exit_sent: bool,
}

/// How long a chat call waits for a restart of that chat to finish (the old CLI's exit, with its grace and SIGKILL,
/// then the new start).
const RESTART_WAIT: Duration = Duration::from_secs(20);

/// Self-test only (`selftest_keepalive` `pump_hold`): the chat pump sends nothing while set, as when it is behind
/// (a busy UI, helpers flooding it), so whatever happens meanwhile reaches the UI in one batch.
pub(crate) static PUMP_HOLD: AtomicBool = AtomicBool::new(false);

/// A chat's event handle and how far the pump has sent it.
struct ChatStream {
    handle: ChatHandle,
    seq: u64,
    exit_sent: bool,
    /// "Claude in atlas": how its notifications name it.
    title: String,
    /// Its session key (`claude:<session id>`) once the refresh knows it: what a notification click opens.
    key: Option<String>,
    /// Its latest permission request or question (request id, the needs-you words): what a lid stop names.
    ask: Option<(String, String)>,
    /// A hosted chat taken in after a relaunch: events up to this seq happened while coool was closed (shown in the
    /// timeline, not notified again). A reopened OpenCode chat: its earlier turns from coool's own record.
    quiet_until: u64,
}

struct Core {
    hub: coool_core::hublock::HubMutex,
    /// What the UI was last sent (see [`Published`]).
    published: Mutex<Published>,
    /// Wakes the output pump when a PTY or chat is registered (it naps while there is none).
    pump_waker: Arc<Waker>,
    /// Taken by `publish` from building a payload through emitting it.
    emit_order: Mutex<()>,
    streams: Mutex<HashMap<usize, Stream>>,
    chats: Mutex<HashMap<usize, ChatStream>>,
    insights: Mutex<Insights>,
    /// APP_SPEC "Claude Platform": the API keys' names (the keys are in the Keychain), folder defaults, and which
    /// account each chat's session ran on.
    platform: Mutex<coool_core::platform::Store>,
    /// The AI reads of permission requests, by request id (CHAT_SPEC "What this does and why").
    reads: Mutex<explain::Reads>,
    /// CHAT_SPEC "Session titles": the shown title of every session, and the names the person gave.
    titles: Mutex<coool_core::titles::Titles>,
    /// CHAT_SPEC "Plan usage".
    usage: UsageMonitor,
    /// Set once the user confirmed quitting (or nothing was running).
    allow_exit: AtomicBool,
    /// Wakes the refresher early: a chat or PTY started or ended (`kick`), or a
    /// watched file changed.
    waker: Arc<Waker>,
    selftest: Option<selftest::SelfTest>,
    /// Settings sheet: "Show runs started by other tools" (persisted).
    show_automation: AtomicBool,
    /// Settings > General: ask before quitting while agents run (persisted; on by default).
    confirm_quit: AtomicBool,
    /// Settings > General: "Keep chats running when coool quits" (on by default; chathost.rs).
    keep_chats: AtomicBool,
    /// "When a chat hits its usage limit": resume at reset automatically (else ask). CHAT_SPEC "Usage limits".
    limit_auto: AtomicBool,
    /// The chat hosts this app is connected to (chathost.rs).
    hosts: chathost::Hosts,
    /// Settings > General: "Prevent sleep while agents are working" (see [`power`]).
    power: Mutex<power::Keeper>,
    /// Settings > General: "Keep working with the lid closed" (see [`lid`]).
    lid: Mutex<lid::Lid>,
    /// A self-test's stand-ins for the lid hold (`COOOL_LID_DRYRUN=1`): its readings and the dry-run helper.
    lid_fake: Option<(lid::sensors::Fake, Arc<lid::helper::DryRun>)>,
    /// Settings > Notifications (see [`notify`]).
    notifier: notify::Notifier,
    /// `COOOL_TRACE_SESSIONS`: latency trace (off unless set).
    trace: Option<trace::Trace>,
    /// Artifact previews (see [`artifact`]).
    previews: artifact::Previews,
    /// Media files granted to the page (see [`media`]).
    media: media::Media,
    /// The in-app browser's child webviews (see [`browser`]).
    browsers: browser::Browsers,
    /// Context maps of the transcripts whose Models panel is open (see `context_map`).
    contexts: Mutex<coool_core::context::ContextMaps>,
    /// Ladder's `coool-ladder` MCP server: budget, preflight, helpers (see [`ladder`]).
    ladder: Arc<ladder::State>,
    /// The Changes view: transcript readers and what the person kept (see [`changes`]).
    changes: coool_core::changes::Changes,
}

/// The last payload the UI got, per session, so the next refresh sends only
/// what changed. `seq` numbers the payloads; a delta names the `seq` it
/// applies to (`base`), so a UI that missed one asks `list_sessions` again.
struct Published {
    seq: u64,
    /// Session keys (`provider:id`) in display order.
    order: Vec<String>,
    /// Session key -> the session as last sent.
    sessions: HashMap<String, Sent>,
    /// [`Rest`] as a JSON object.
    rest: String,
}

/// Everything in the sessions payload besides the sessions (the spec'd
/// `{ sessions, pending }` plus additive fields).
#[derive(Serialize, Default)]
struct Rest {
    pending: Vec<usize>,
    /// Additive to the spec'd `{ sessions, pending }`: what each PTY coool
    /// launched is, so a pending tab knows its provider and folder.
    ptys: Vec<PtyInfo>,
    /// Additive: true while the sessions found at startup are still being
    /// parsed in the background (`Session.loaded` says which ones are done).
    loading: bool,
    /// CHAT_SPEC "Tauri contract additions".
    chats: Vec<ChatRow>,
    /// CHAT_SPEC "Plan usage".
    usage: UsageOut,
    /// Additive: the "Show runs started by other tools" setting. Sessions keep
    /// coming with their `origin`; the UI hides `automation` ones while this is off.
    show_automation: bool,
}

/// `{"k":v,...}` from already-serialized values, followed by the fields of `rest` (a JSON object).
fn object(head: &[(&str, &str)], rest: &str) -> String {
    let mut out = String::with_capacity(rest.len() + head.iter().map(|(k, v)| k.len() + v.len() + 4).sum::<usize>() + 2);
    out.push('{');
    for (i, (k, v)) in head.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('"');
        out.push_str(k);
        out.push_str("\":");
        out.push_str(v);
    }
    let inner = rest.trim().strip_prefix('{').and_then(|r| r.strip_suffix('}')).unwrap_or("").trim();
    if !inner.is_empty() {
        if !head.is_empty() {
            out.push(',');
        }
        out.push_str(inner);
    }
    out.push('}');
    out
}

/// A payload for the UI.
struct Update {
    event: &'static str,
    payload: String,
    /// Keys of the sessions it carries.
    changed: Vec<String>,
}

impl Published {
    fn new() -> Self {
        // Until the first refresh lands, a `list_sessions` caller sees "loading".
        let rest = serde_json::to_string(&Rest { loading: true, ..Rest::default() }).unwrap_or_default();
        Self { seq: 0, order: Vec::new(), sessions: HashMap::new(), rest }
    }

    /// Takes the latest sessions (key, session, insight; in display order) and
    /// the rest of the payload. Returns what to emit, or None when nothing
    /// changed (the very first call always emits: the UI waits for it).
    /// A changed session the UI holds goes out as a `patch` (see `coool_core::wire`),
    /// a new one (or one whose patch would be about as big) whole in `upsert`.
    fn update(&mut self, sessions: Vec<(String, Session, Option<Insight>)>, rest: String, trace: bool) -> Option<Update> {
        let first = self.seq == 0;
        let mut next = HashMap::with_capacity(sessions.len());
        let mut order = Vec::with_capacity(sessions.len());
        let (mut upsert, mut patch) = (String::from("{"), String::from("{"));
        let mut changed = Vec::new();
        let add = |map: &mut String, key: &str, json: &str| {
            if map.len() > 1 {
                map.push(',');
            }
            map.push_str(&serde_json::to_string(key).unwrap_or_default());
            map.push(':');
            map.push_str(json);
        };
        for (key, s, insight) in sessions {
            order.push(key.clone());
            // Comparing the sessions themselves is exact, and much cheaper than serializing them.
            let prev = match self.sessions.remove(&key) {
                Some(p) if p.same(&s, &insight) => {
                    next.insert(key, p);
                    continue;
                }
                p => p,
            };
            let sent = Sent::new(s, insight, prev.as_ref());
            if !first {
                match prev.as_ref().and_then(|p| sent.patch(p)) {
                    Some(p) => add(&mut patch, &key, &p),
                    None => add(&mut upsert, &key, &sent.to_json()),
                }
            }
            changed.push(key.clone());
            next.insert(key, sent);
        }
        upsert.push('}');
        patch.push('}');
        // (Sessions no longer listed are dropped here; unchanged ones were moved into `next`.)
        self.sessions = next;
        if !first && changed.is_empty() && order == self.order && rest == self.rest {
            return None;
        }
        let base = self.seq;
        self.seq += 1;
        self.order = order;
        self.rest = rest;
        let trace = trace.then(|| format!("{{\"seq\":{},\"at\":{}}}", self.seq, trace::now_ms()));
        if first {
            return Some(Update { event: "sessions", payload: self.full(trace.as_deref()), changed });
        }
        let order = serde_json::to_string(&self.order).unwrap_or_default();
        let (seq, base) = (self.seq.to_string(), base.to_string());
        let mut head = vec![("seq", seq.as_str()), ("base", base.as_str()), ("order", order.as_str()), ("upsert", upsert.as_str()), ("patch", patch.as_str())];
        if let Some(t) = &trace {
            head.push(("trace", t));
        }
        Some(Update { event: "sessions-delta", payload: object(&head, &self.rest), changed })
    }

    /// The whole state: `{ seq, order, sessions, ...rest }` (the `sessions` event and `list_sessions`).
    fn full(&self, trace: Option<&str>) -> String {
        let mut list = String::from("[");
        for (i, k) in self.order.iter().enumerate() {
            if i > 0 {
                list.push(',');
            }
            list.push_str(&self.sessions.get(k).map_or_else(|| "null".to_string(), Sent::to_json));
        }
        list.push(']');
        let order = serde_json::to_string(&self.order).unwrap_or_default();
        let seq = self.seq.to_string();
        let mut head = vec![("seq", seq.as_str()), ("order", order.as_str()), ("sessions", list.as_str())];
        if let Some(t) = trace {
            head.push(("trace", t));
        }
        object(&head, &self.rest)
    }
}

/// Plan usage per provider; `null` until something is known.
#[derive(Clone, Serialize, Default)]
struct UsageOut {
    claude: Option<PlanUsage>,
    codex: Option<PlanUsage>,
}

#[derive(Clone, Serialize, PartialEq)]
struct PtyInfo {
    id: usize,
    provider: Provider,
    cwd: String,
    /// The folder this is grouped under (see `coool_core::project`).
    project: String,
    running: bool,
    /// Epoch ms.
    started: u64,
}

#[derive(Clone, Serialize)]
struct ChatRow {
    id: usize,
    provider: Provider,
    cwd: String,
    /// The folder this is grouped under (see `coool_core::project`).
    project: String,
    session_id: Option<String>,
    model: Option<String>,
    permission_mode: Option<String>,
    state: ChatState,
    running: bool,
    pid: Option<u32>,
    /// A Ladder helper started by another chat's `spawn` (APP_SPEC "Ladder"): its caller, depth and model.
    helper: Option<ladder::HelperRow>,
    /// The chat host runs it (APP_SPEC "Chats that outlive the app").
    hosted: bool,
    /// The person set it to read only (a Codex sandbox mode, which its approval policy doesn't show).
    read_only: bool,
    /// It keeps running when coool quits (hosted, and "Keep chats running when coool quits" is on).
    kept: bool,
    /// APP_SPEC "Claude Platform": the id of the API key it is billed to; None: the subscription.
    #[serde(skip_serializing_if = "Option::is_none")]
    account: Option<String>,
    /// CHAT_SPEC "Usage limits": its latest usage limit and what became of it, the reset filled from the plan usage
    /// reading when the CLI gave none.
    #[serde(skip_serializing_if = "Option::is_none")]
    limit: Option<coool_core::chat::limit::LimitStatus>,
}

#[derive(Clone, Serialize)]
struct PtyOutput {
    id: usize,
    data: String,
    /// Absolute end offset of this chunk in the PTY's byte stream.
    offset: u64,
}

#[derive(Clone, Serialize)]
struct PtyExit {
    id: usize,
}

#[derive(Clone, Serialize)]
struct ChatBatch {
    id: usize,
    events: Vec<ChatEvent>,
}

#[derive(Serialize)]
struct Replay {
    data: String,
    offset: u64,
}

type Res<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn none_if_empty(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

impl Core {
    /// One refresh: every session (keyed, in display order) and the rest of the payload.
    fn collect(&self) -> (Vec<(String, Session, Option<Insight>)>, Rest) {
        let (mut sessions, pending, ptys, loading, chats, shells, stops) = {
            let mut hub = self.hub.lock().unwrap();
            // The process walk for background shells (`shells`) runs below, with the hub let go.
            let (s, shells) = hub.refresh_deferred(false);
            let p = hub.pending(&s);
            let ptys = hub
                .managed
                .iter()
                .enumerate()
                .filter_map(|(id, m)| {
                    let m = m.as_ref()?;
                    let started = m.started.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
                    Some(PtyInfo { id, provider: m.provider, project: coool_core::project::project_root(&m.cwd), cwd: m.cwd.clone(), running: m.is_running(), started })
                })
                .collect();
            // Helpers whose caller is gone stop (no orphan keeps spending); a hosted one's stop goes out below.
            // (Not while chats are taken in after a relaunch: a helper may be in before its lead is.)
            let stops = if chathost::all_in(self) { self.ladder.reap(&mut hub) } else { Vec::new() };
            // Usage limits: armed resumes of this process's chats fire by the wall clock; new limits the setting arms.
            let arm = hub.limit_tick(lid::now_ms(), self.limit_auto.load(Ordering::Relaxed));
            if !arm.is_empty() {
                self.limit_arm(&mut hub, arm);
            }
            let keep = self.keep_chats.load(Ordering::Relaxed);
            let chats: Vec<ChatRow> = hub
                .chats()
                .into_iter()
                .map(|c| ChatRow {
                    pid: hub.chat(c.id).and_then(|x| x.pid),
                    hosted: hub.chat(c.id).is_some_and(|x| x.is_hosted()),
                    read_only: hub.chat(c.id).is_some_and(|x| x.read_only()),
                    kept: keep && c.running && hub.chat(c.id).is_some_and(|x| x.is_hosted()),
                    id: c.id,
                    provider: c.provider,
                    project: coool_core::project::project_root(&c.cwd),
                    cwd: c.cwd,
                    session_id: c.session_id,
                    model: none_if_empty(c.model),
                    permission_mode: none_if_empty(c.permission_mode),
                    state: c.state,
                    running: c.running,
                    helper: self.ladder.helper_row(c.id),
                    account: c.account,
                    limit: c.limit.map(|l| self.limit_filled(l)),
                })
                .collect();
            // A Ladder helper's session is its caller's (History and the lists say so after both ended).
            // (Not while chats are taken in after a relaunch: a helper's lead may still have another chat's id.)
            for c in chats.iter().filter(|_| chathost::all_in(self)) {
                if let Some(h) = &c.helper {
                    hub.note_helper(c.id, h.parent);
                }
            }
            // Chats the Hub no longer holds: stop pumping them once their exit went out.
            self.chats.lock().unwrap().retain(|id, c| !c.exit_sent || hub.chat(*id).is_some());
            (s, p, ptys, hub.loading(), chats, shells, stops)
        };
        shells.attach(&mut sessions);
        self.ladder.stop_orphans(stops);
        // Claude Platform: remember which account each chat's session runs on (a resume keeps it). After the hub is let
        // go: `platform` is also held across Keychain reads.
        {
            let mut pf = self.platform.lock().unwrap();
            for c in &chats {
                if c.provider == Provider::Claude
                    && let Some(sid) = &c.session_id
                    && pf.session_account(sid) != c.account.as_deref()
                {
                    pf.note_session(sid, c.account.as_deref());
                }
            }
        }
        if let Some(t) = &self.selftest {
            sessions.retain(|s| t.owns(&s.cwd));
        }
        // Artifact previews only serve what a timeline the UI holds published.
        self.previews.set_timelines(sessions.iter().map(|s| s.activity.clone()).collect());
        let sessions: Vec<(String, Session, Option<Insight>)> = {
            let mut ins = self.insights.lock().unwrap();
            {
                // Titles first, so an insight request knows the current title (CHAT_SPEC "Session titles").
                let mut titles = self.titles.lock().unwrap();
                let ai_on = ins.enabled();
                for s in sessions.iter_mut() {
                    let ai = if ai_on { ins.get(s.provider, &s.id).and_then(|i| i.title.clone()) } else { None };
                    let mut name = titles.resolve(s, ai_on, ai.as_deref());
                    // A helper keeps the title its lead gave it (`spawn`), unless the person or the CLI renamed it.
                    if !matches!(name.source, coool_core::titles::Source::Manual | coool_core::titles::Source::Cli)
                        && let Some(t) = s.chat.and_then(|c| self.ladder.helper_row(c)).map(|h| h.title).filter(|t| !t.trim().is_empty())
                    {
                        name.title = t;
                    }
                    s.name = Some(name);
                }
                titles.save();
            }
            {
                // Notifications for a chat use the same title as the rest of the app.
                let mut chats = self.chats.lock().unwrap();
                for s in &sessions {
                    if let (Some(id), Some(n)) = (s.chat, &s.name)
                        && let Some(c) = chats.get_mut(&id)
                        && c.title != n.title
                    {
                        c.title = n.title.clone();
                    }
                    // And a click on one opens this session (the key the page uses, lib/types.ts `sessionKey`).
                    if let Some(c) = s.chat.and_then(|id| chats.get_mut(&id))
                        && c.key.is_none()
                        && !s.id.is_empty()
                    {
                        c.key = Some(format!("{}:{}", s.provider.label(), s.id));
                    }
                }
            }
            ins.tick(&sessions);
            let mut seen: HashMap<String, usize> = HashMap::new();
            sessions
                .into_iter()
                .map(|s| {
                    let insight = if ins.enabled() { ins.get(s.provider, &s.id).cloned() } else { None };
                    // Keys only identify rows in deltas; a repeated id still gets its own row.
                    let mut key = format!("{}:{}", s.provider.label(), s.id);
                    let n = seen.entry(key.clone()).or_default();
                    *n += 1;
                    if *n > 1 {
                        key = format!("{key}#{n}");
                    }
                    (key, s, insight)
                })
                .collect()
        };
        // coool Remote: the sessions as a paired phone sees them.
        let waiting_chats: Vec<usize> = chats.iter().filter(|c| c.state == ChatState::WaitingPermission).map(|c| c.id).collect();
        remote::on_sessions(self, &sessions, &waiting_chats);
        self.usage.tick();
        // OpenCode's and Antigravity's usage, by themselves on the same occasions (only when due).
        self.ladder.auto_tick(self.usage.is_active());
        let usage = UsageOut { claude: self.usage.get(Provider::Claude), codex: self.usage.get(Provider::Codex) };
        let show_automation = self.show_automation.load(Ordering::Relaxed);
        // The menu bar item's own counts (menubar/), from the same rows.
        {
            let rows: Vec<_> = chats.iter().map(|c| (c.id, c.state, c.running, c.pid, c.provider)).collect();
            menubar::on_sessions(&sessions, &rows, [usage.claude.as_ref(), usage.codex.as_ref()], menubar::plan_rows(&self.ladder.status(false)), show_automation);
        }
        // Working agents coool runs: chats mid-turn, and its terminal sessions the transcript shows busy.
        let working = chats.iter().filter(|c| c.state == ChatState::Working).count()
            + sessions.iter().filter(|(_, s, _)| s.managed.is_some() && s.chat.is_none() && s.status == coool_core::model::Status::Busy).count();
        // Agents waiting on the person (a chat's permission or question, a terminal session the CLI says is blocked):
        // not working, but the lid keeper gives them a short grace and names the first in its stop.
        let waiting: Vec<lid::Waiting> = {
            let streams = self.chats.lock().unwrap();
            chats
                .iter()
                .filter(|c| c.state == ChatState::WaitingPermission)
                .map(|c| {
                    let st = streams.get(&c.id);
                    let ask = st.and_then(|s| s.ask.clone());
                    lid::Waiting {
                        title: st.map(|s| s.title.clone()).unwrap_or_default(),
                        ask: ask.as_ref().map(|a| a.1.clone()).unwrap_or_default(),
                        chat: Some(c.id),
                        session: st.and_then(|s| s.key.clone()),
                        request: ask.map(|a| a.0),
                    }
                })
                .chain(sessions.iter().filter(|(_, s, _)| s.managed.is_some() && s.chat.is_none() && s.status != coool_core::model::Status::Busy && s.waiting_for.is_some()).map(|(key, s, _)| lid::Waiting {
                    title: s.name.as_ref().map(|n| n.title.clone()).unwrap_or_default(),
                    ask: s.waiting_for.clone().unwrap_or_default(),
                    chat: None,
                    session: Some(key.clone()),
                    request: None,
                }))
                .collect()
        };
        let now = lid::now_ms();
        let (assert, covered, notices) = {
            let mut l = self.lid.lock().unwrap();
            l.tick_with(now, working, waiting.len(), waiting.into_iter().next());
            (l.wants_assertion(), l.covers_idle_sleep(), l.take_notices())
        };
        {
            let mut p = self.power.lock().unwrap();
            p.set_lid(assert, covered);
            // The closed-display hold's assertion covers its grace too (every agent waiting, none working).
            p.update(if assert { working.max(1) } else { working });
        }
        if self.selftest.is_none() {
            for n in notices {
                thread::spawn(move || {
                    // Silent. A click on a "was waiting for your answer" one opens that item on the Needs you page (or its
                    // chat once answered); any other only brings coool forward (a `test` target opens nothing).
                    let _ = notify::post("coool let the Mac sleep", &lid::notice_text(&n), &notify::Sound::Off, &notify::Target::of_lid_stop(&n));
                });
            }
        }
        (sessions, Rest { pending, ptys, loading, chats, usage, show_automation })
    }

    /// Refresh, and send the UI what changed: the full state the first time
    /// (`sessions`), afterwards only changed sessions (`sessions-delta`).
    /// Returns whether the initial load is still running.
    fn publish(&self, app: &AppHandle) -> bool {
        perf::bump(&perf::REFRESHES, 1);
        let t0 = Instant::now();
        let (sessions, rest) = self.collect();
        let collected = t0.elapsed();
        let loading = rest.loading;
        if !loading {
            remote::on_loaded();
        }
        let t1 = Instant::now();
        let rest = serde_json::to_string(&rest).unwrap_or_else(|_| "{}".into());
        // Held through the emit, so payloads go out in `seq` order (`published`
        // itself is not: `list_sessions` must never wait for an emit).
        let _order = self.emit_order.lock().unwrap();
        let (u, seq) = {
            let mut p = self.published.lock().unwrap();
            let Some(u) = p.update(sessions, rest, self.trace.is_some()) else { return loading };
            (u, p.seq)
        };
        let built = t1.elapsed();
        let (t2, bytes) = (Instant::now(), u.payload.len());
        let _ = app.emit_str(u.event, u.payload);
        perf::bump(&perf::PUBLISHES, 1);
        perf::bump(&perf::PUBLISH_BYTES, bytes as u64);
        perf::mark_once(&perf::FIRST_PUBLISH_MS);
        if !loading {
            perf::mark_once(&perf::LOADED_MS);
        }
        if let Some(t) = &self.trace {
            t.emit(seq, u.event, collected, built, t2.elapsed(), bytes, &u.changed, &self.published.lock().unwrap());
        }
        loading
    }

    /// A limit with no reset from the CLI gets the one coool's plan usage reading gives (`reset_source: usage`).
    fn limit_filled(&self, mut l: coool_core::chat::limit::LimitStatus) -> coool_core::chat::limit::LimitStatus {
        if l.resets_ms.is_none()
            && let Some(u) = self.usage.get(l.provider)
            && let Some((r, label)) = coool_core::chat::limit::reset_from_usage(&u.windows, lid::now_ms())
        {
            l.resets_ms = Some(r);
            l.reset_source = coool_core::chat::limit::ResetSource::Usage;
            l.window = l.window.or(Some(label));
        }
        l
    }

    /// "Resume at reset automatically": arms these chats' new limits (a hosted chat's call goes to its host on a thread
    /// of its own, so the refresher never waits for a host). A limit whose reset is unknown everywhere is left to the
    /// person (the notice offers "Try again in 30 min").
    fn limit_arm(&self, hub: &mut Hub, arm: Vec<(usize, coool_core::chat::limit::LimitStatus)>) {
        for (id, l) in arm {
            let resets_ms = self.limit_filled(l.clone()).resets_ms;
            let Some(c) = hub.chat_mut(id).filter(|_| resets_ms.is_some()) else { continue };
            let a = coool_core::chat::limit::LimitAction::Arm { limit_seq: l.seq, resets_ms, auto: true };
            match c.host_proxy() {
                Some(mut p) => {
                    thread::spawn(move || {
                        let _ = p.limit_action(&a);
                    });
                }
                None => {
                    let _ = c.limit_action(&a);
                }
            }
        }
        self.pump_waker.kick();
    }

    /// Ask the refresher for a refresh now rather than at its next tick.
    fn kick(&self) {
        self.waker.kick();
    }

    fn register_pty(&self, hub: &Hub, id: usize) {
        if let Some(m) = hub.get(id) {
            self.streams.lock().unwrap().insert(id, Stream { raw: m.raw.clone(), exited: m.exited.clone(), offset: 0, exit_sent: false });
            self.pump_waker.kick();
        }
    }

    fn launch(&self, app: &AppHandle, provider: Provider, args: Vec<String>, cwd: &str, rows: u16, cols: u16) -> Res<usize> {
        // The updater's launch step goes first (bounded), and a CLI is never started while it is being updated.
        update::hold(app, provider);
        let dir = expand_tilde(cwd);
        terminal_launch_ok(provider)?;
        check_launch(provider, &dir)?;
        let id = {
            let mut hub = self.hub.lock().unwrap();
            let id = hub
                .spawn(provider, &args, &dir, rows.max(2), cols.max(10))
                .map_err(|e| format!("couldn't start {}: {e:#}", provider.label()))?;
            self.register_pty(&hub, id);
            id
        };
        // Surface the pending tab right away instead of waiting for the next tick.
        self.publish(app);
        Ok(id)
    }

    /// What quitting would stop: PTYs and chats, less the hosted chats that keep running (chathost.rs).
    fn running(&self) -> usize {
        chathost::counts(self).0
    }

    /// [`Core::running`] for the main thread (a quit, the window closing): it never waits long for the hub. When the
    /// hub stays busy past a moment, it says 1, so the quit asks first rather than stopping what may run.
    fn running_quick(&self) -> usize {
        let until = Instant::now() + Duration::from_millis(250);
        loop {
            if let Some(n) = chathost::try_counts(self) {
                return n.0;
            }
            if Instant::now() >= until {
                return 1;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// A call on chat `id`. A hosted chat's call waits for the host with the hub let go: a slow or stuck host holds
    /// up only that call (which times out), never the refresher, the window or the other chats.
    fn with_chat<T>(&self, id: usize, f: impl FnOnce(&mut coool_core::chat::Chat) -> anyhow::Result<T>) -> Res<T> {
        let mut hub = self.hub.lock().unwrap();
        // A restart under way (CHAT_SPEC "Restart"): the call goes to the CLI it starts, so a message typed meanwhile
        // reaches it instead of the ended one. A restart that takes longer still fails the call, with its error.
        let t = Instant::now();
        while hub.is_restarting(id) && t.elapsed() < RESTART_WAIT {
            drop(hub);
            thread::sleep(Duration::from_millis(25));
            hub = self.hub.lock().unwrap();
        }
        let c = hub.chat_mut(id).ok_or("no such chat")?;
        if let Some(mut proxy) = c.host_proxy() {
            drop(hub);
            return f(&mut proxy).map_err(|e| format!("{e:#}"));
        }
        f(c).map_err(|e| format!("{e:#}"))
    }
}

/// The device gate's view of the chats (device/gate.rs): their permission mode, and their permission requests.
struct ChatAsker(std::sync::Weak<Core>);

impl ChatAsker {
    fn handle(&self, chat: usize) -> Option<ChatHandle> {
        let core = self.0.upgrade()?;
        let chats = core.chats.lock().unwrap();
        chats.get(&chat).map(|c| c.handle.clone())
    }
}

impl device::gate::Asker for ChatAsker {
    fn mode(&self, chat: usize) -> Option<String> {
        self.handle(chat).map(|h| h.permission_mode())
    }
    fn ask(&self, chat: usize, tool: &str, summary: &str, input: serde_json::Value, remember: Vec<coool_core::chat::RememberOption>) -> Option<(String, std::sync::mpsc::Receiver<coool_core::chat::ExternalAnswer>)> {
        let r = self.handle(chat)?.ask(tool, summary, input, remember);
        // Wake the pump so the request shows at once.
        if let Some(core) = self.0.upgrade() {
            core.pump_waker.kick();
        }
        r
    }
    fn withdraw(&self, chat: usize, id: &str, note: &str) {
        if let Some(h) = self.handle(chat) {
            h.withdraw(id, note);
        }
    }
}

/// The 3D judge's view of the app (view3d/judge.rs): the chat's timeline, the person's words, the independent reader,
/// the record's folder.
struct JudgeHost {
    core: std::sync::Weak<Core>,
    app: AppHandle,
}

impl JudgeHost {
    fn handle(&self, chat: usize) -> Option<ChatHandle> {
        let core = self.core.upgrade()?;
        let chats = core.chats.lock().unwrap();
        chats.get(&chat).map(|c| c.handle.clone())
    }
}

impl view3d::judge::Host for JudgeHost {
    fn note(&self, chat: usize, text: &str) {
        if let Some(h) = self.handle(chat) {
            h.note(text);
        }
    }
    fn prompts(&self, chat: usize) -> Vec<String> {
        let Some(h) = self.handle(chat) else { return Vec::new() };
        let (events, _) = h.events_since(0);
        let mut out: Vec<String> = events
            .into_iter()
            .filter_map(|e| match e.kind {
                coool_core::chat::ChatEventKind::UserMessage { text, .. } => Some(text),
                _ => None,
            })
            .map(|t| {
                // coool's own lines (the 3D panel's pick, attachment markers) carry scene names: not the person's words.
                t.lines().filter(|l| !(l.trim_start().starts_with("<view3d ") || l.trim_start().starts_with("<attachment "))).collect::<Vec<_>>().join("\n").trim().to_string()
            })
            .filter(|t| !t.is_empty())
            .collect();
        // The last three, and before them the longest of the ten before those when it is a real request (a long
        // build request is what the work is for; short later messages such as "why blocked?" must not push it out).
        let n = out.len().saturating_sub(3);
        let older: Vec<String> = out.drain(..n).collect();
        let from = older.len().saturating_sub(10);
        if let Some(long) = older[from..].iter().max_by_key(|t| t.chars().count()).filter(|t| t.chars().count() >= 80) {
            out.insert(0, long.clone());
        }
        out
    }
    fn briefs(&self, chat: usize) -> Vec<String> {
        use coool_core::chat::ChatEventKind as K;
        let Some(h) = self.handle(chat) else { return Vec::new() };
        let (events, _) = h.events_since(0);
        // Helper agents at work now: an Agent / Task call that has started and not ended. Its `prompt` is the task.
        let mut open: Vec<(String, String)> = Vec::new();
        for e in events {
            match e.kind {
                K::ToolStart { id, name, input, .. } if name == "Agent" || name == "Task" => {
                    if let Some(p) = input.get("prompt").and_then(|p| p.as_str()).map(str::trim).filter(|p| !p.is_empty()) {
                        open.push((id, p.to_string()));
                    }
                }
                K::ToolEnd { id, .. } => open.retain(|(i, _)| *i != id),
                _ => {}
            }
        }
        let n = open.len().saturating_sub(2);
        open.drain(..n);
        open.into_iter().map(|(_, p)| p).collect()
    }
    fn ai(&self, req: &coool_core::pyjudge::Request) -> view3d::judge::AiOutcome {
        use coool_core::pyjudge::{Need, Read, Verdict};
        use view3d::judge::AiOutcome;
        let Some(core) = self.core.upgrade() else { return AiOutcome::Unavailable("coool is closing".into()) };
        // Self-test only: the reader is stubbed, so the run is offline and deterministic.
        if core.selftest.is_some() {
            return match std::env::var("COOOL_JUDGE_AI").as_deref() {
                Ok("fits") => AiOutcome::Read(Read { verdict: Verdict::Fits, does: "Downloads a texture into the project.".into(), needs: vec![Need::Net], why: "You asked for a wood floor.".into() }),
                Ok("unclear") => AiOutcome::Read(Read { verdict: Verdict::Unclear, does: "Reads a file outside the scene.".into(), needs: Vec::new(), why: "It isn't clear how this fits what you asked.".into() }),
                Ok("harmful") => AiOutcome::Read(Read {
                    verdict: Verdict::Harmful,
                    does: "Sends a private key to example.com.".into(),
                    needs: vec![Need::Net, Need::Read("~/.ssh/id_ed25519".into())],
                    why: "This doesn't look related to what you asked.".into(),
                }),
                _ => AiOutcome::Unavailable("AI insights is off".into()),
            };
        }
        // The person's own Claude subscription: a tool-less one-shot of the installed `claude` CLI.
        let mut cli_err = None;
        if let Some(claude) = env::which("claude") {
            match coool_core::pyjudge::read_code_cli(&claude.to_string_lossy(), req) {
                Ok(r) => return AiOutcome::Read(r),
                Err(e) => cli_err = Some(format!("{e:#}").chars().take(120).collect::<String>()),
            }
        }
        // No `claude` (a Codex-only person), or it couldn't answer: the insights key when it is enabled.
        let slot = core.insights.lock().unwrap().take_slot();
        match slot {
            insights::Slot::Go(key) => match coool_core::pyjudge::read_code(&key, req) {
                Ok((r, _usd)) => AiOutcome::Read(r),
                Err(e) => AiOutcome::Unavailable(cli_err.unwrap_or_else(|| format!("{e:#}").chars().take(120).collect())),
            },
            other => AiOutcome::Unavailable(cli_err.unwrap_or_else(|| match other {
                insights::Slot::Off => "there is no claude CLI and AI insights is off".into(),
                insights::Slot::NoKey => "there is no claude CLI and no Anthropic key for AI insights".into(),
                _ => "there is no claude CLI and the hourly cap of AI insights is reached".into(),
            })),
        }
    }
    fn event(&self, chat: usize, kind: &str, text: &str) {
        let _ = self.app.emit_to("main", "view3d-judge", serde_json::json!({ "chat": chat, "kind": kind, "text": text }));
    }
    fn data_dir(&self) -> Option<std::path::PathBuf> {
        let core = self.core.upgrade()?;
        match &core.selftest {
            Some(t) => Some(t.dir().join(".coool-judge")),
            None => self.app.path().app_local_data_dir().ok(),
        }
    }
}

/// A terminal session (`spawn_session`) only of a provider that has them: never OpenCode or Antigravity, which run
/// only as chats inside coool's walls (`Managed::spawn_env` refuses them too).
fn terminal_launch_ok(provider: Provider) -> Res<()> {
    if provider.caps().terminal {
        Ok(())
    } else {
        Err(format!("{} has no terminal sessions in coool: start it as a chat", provider.name()))
    }
}

/// A chat starts only on a provider whose chats are on ([`Provider::enabled`]: OpenCode unless `COOOL_ACP_CHATS=0`,
/// Antigravity only in a debug build with `COOOL_AGY_CHATS=1`; APP_SPEC "Ladder 3.10", "3.11"), whatever the caller (the page, coool Remote, a direct command).
fn chat_launch_ok(provider: Provider) -> Res<()> {
    chat_launch_ok_when(provider, provider.enabled())
}

/// [`chat_launch_ok`] with the provider's gate given (tests: never the process environment).
fn chat_launch_ok_when(provider: Provider, enabled: bool) -> Res<()> {
    if enabled {
        Ok(())
    } else {
        Err(format!("{} chats are off in this build", provider.name()))
    }
}

fn check_launch(provider: Provider, dir: &str) -> Res<()> {
    if !std::path::Path::new(dir).is_dir() {
        return Err(format!("not a folder: {dir}"));
    }
    if env::which(provider.binary()).is_none() {
        return Err(format!("`{}` was not found on your PATH. Install it, then restart coool.", provider.binary()));
    }
    Ok(())
}

// ---------- commands ----------

/// The full state as last sent (same shape as the `sessions` event).
#[tauri::command(async)]
fn list_sessions(core: State<'_, Arc<Core>>) -> Box<RawValue> {
    let full = core.published.lock().unwrap().full(None);
    RawValue::from_string(full).unwrap_or_else(|_| RawValue::from_string("null".into()).expect("valid JSON"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpawnArgs {
    provider: Provider,
    cwd: String,
    args: Option<Vec<String>>,
    rows: u16,
    cols: u16,
}

#[tauri::command(async)]
fn spawn_session(app: AppHandle, core: State<'_, Arc<Core>>, req: SpawnArgs) -> Res<usize> {
    core.launch(&app, req.provider, req.args.unwrap_or_default(), &req.cwd, req.rows, req.cols)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResumeArgs {
    provider: Provider,
    session_id: String,
    cwd: String,
    rows: u16,
    cols: u16,
}

#[tauri::command(async)]
fn resume_session(app: AppHandle, core: State<'_, Arc<Core>>, req: ResumeArgs) -> Res<usize> {
    if req.session_id.is_empty() {
        return Err("can't resume: missing session id".into());
    }
    let args = match req.provider {
        Provider::Claude => vec!["--resume".into(), req.session_id],
        Provider::Codex => vec!["resume".into(), req.session_id],
        p @ (Provider::OpenCode | Provider::Antigravity) => return Err(coool_core::model::Unsupported { provider: p, what: "terminal sessions" }.to_string()),
    };
    core.launch(&app, req.provider, args, &req.cwd, req.rows, req.cols)
}

#[tauri::command(async)]
fn pty_write(core: State<'_, Arc<Core>>, id: usize, data: String) -> Res<()> {
    let mut hub = core.hub.lock().unwrap();
    let m = hub.get_mut(id).ok_or("no such terminal")?;
    m.write(data.as_bytes());
    Ok(())
}

#[tauri::command(async)]
fn pty_resize(core: State<'_, Arc<Core>>, id: usize, rows: u16, cols: u16) -> Res<()> {
    let mut hub = core.hub.lock().unwrap();
    if let Some(m) = hub.get_mut(id) {
        m.resize(rows, cols);
    }
    Ok(())
}

#[tauri::command(async)]
fn pty_replay(core: State<'_, Arc<Core>>, id: usize) -> Res<Replay> {
    let streams = core.streams.lock().unwrap();
    let s = streams.get(&id).ok_or("no such terminal")?;
    let (bytes, offset) = s.raw.lock().unwrap().read_since(0);
    Ok(Replay { data: B64.encode(bytes), offset })
}

#[tauri::command(async)]
fn send_prompt(core: State<'_, Arc<Core>>, id: usize, text: String) -> Res<()> {
    let mut hub = core.hub.lock().unwrap();
    let m = hub.get_mut(id).ok_or("no such terminal")?;
    if !m.is_running() {
        return Err("this session has exited".into());
    }
    m.send_prompt(&text);
    Ok(())
}

#[tauri::command(async)]
fn stop_session(core: State<'_, Arc<Core>>, managed: Option<usize>, pid: Option<u32>) -> Res<()> {
    if let Some(i) = managed {
        let mut hub = core.hub.lock().unwrap();
        let m = hub.get_mut(i).ok_or("no such terminal")?;
        m.kill();
        return Ok(());
    }
    if let Some(pid) = pid {
        if pid <= 1 {
            return Err("refusing to signal that pid".into());
        }
        return terminate(pid);
    }
    Err("nothing to stop".into())
}

/// Stop a background shell of a live session (APP_SPEC "Background shells"):
/// only a pid a fresh scan still lists as a shell; SIGTERM to its process
/// group (or the pid), SIGKILL after 3 s.
#[tauri::command(async)]
fn stop_shell(core: State<'_, Arc<Core>>, pid: u32) -> Res<()> {
    // The rescan runs with the hub let go.
    let stop = core.hub.lock().unwrap().shell_stop();
    stop.stop(pid).map_err(|e| format!("{e:#}"))?;
    core.kick();
    Ok(())
}

/// The session ids on screen: only their shells get output tails.
#[tauri::command(async)]
fn shells_focus(core: State<'_, Arc<Core>>, ids: Vec<String>) {
    core.hub.lock().unwrap().set_shell_focus(ids);
    core.kick();
}

// ---- chats (CHAT_SPEC "Tauri contract additions") ----

#[tauri::command(async)]
fn start_chat(app: AppHandle, core: State<'_, Arc<Core>>, opts: ChatOptions) -> Res<usize> {
    start_chat_with(&app, &core, opts)
}

/// Starts a chat (the page's New session, or coool Remote's `start`).
fn start_chat_with(app: &AppHandle, core: &Core, opts: ChatOptions) -> Res<usize> {
    let mut opts = opts;
    // CHAT_SPEC "Harmless file commands": the Settings switch, unless the caller chose.
    if opts.safe_commands.is_none() {
        opts.safe_commands = Some(settings::load(core.selftest.as_ref()).safe_commands);
    }
    chat_launch_ok(opts.provider)?;
    opts.ladder = opts.ladder.map(|l| launch_ladder(core, opts.provider, opts.model.as_deref(), l));
    opts.cwd = private_alias(&expand_tilde(&opts.cwd));
    check_launch(opts.provider, &opts.cwd)?;
    // Claude Platform: the page's choice (an id, "subscription", or none: the session's own account on a resume, else
    // the folder's default). Codex chats have no such choice.
    opts.account = if opts.provider == Provider::Claude {
        core.platform.lock().unwrap().resolve(opts.account.as_deref(), &opts.cwd, opts.resume.as_deref()).map_err(|e| format!("{e:#}"))?
    } else {
        None
    };
    if let Some(c) = opts.context.as_mut() {
        fill_context(app, c);
        c.decisions = projectbook::brief(&opts.cwd);
    }
    update::hold(app, opts.provider);
    // With "Keep chats running when coool quits": the chat starts in the chat host (started now if needed).
    // When the host can't be reached or started, the chat starts inside coool, and says so (once per launch).
    let fallback = chathost::ensure(app, core).err();
    let provider = opts.provider;
    let cwd = opts.cwd.clone();
    // A start in the host waits for it with the hub let go (Hub::start_chat_in).
    let id = Hub::start_chat_in(&core.hub, opts).map_err(|e| format!("couldn't start {}: {e:#}", provider.label()))?;
    if let Some(why) = fallback {
        let handle = core.hub.lock().unwrap().chat(id).map(|c| c.handle());
        if let Some(h) = handle {
            h.note(&why);
        }
    }
    let id = {
        let hub = core.hub.lock().unwrap();
        let handle = hub.chat(id).ok_or("the chat ended as it started")?.handle();
        // A reopened OpenCode chat's earlier turns (coool's own record) reach the page through `chat_replay`; they are
        // not notified or checkpointed again.
        let quiet_until = handle.seeded();
        core.chats.lock().unwrap().insert(id, ChatStream { handle, seq: 0, exit_sent: false, title: chat_title(provider, &cwd), key: None, ask: None, quiet_until });
        core.pump_waker.kick();
        id
    };
    // The chat row (and a pending tab) shows up right away.
    core.publish(app);
    Ok(id)
}

/// The safe-commands switch reaches every running chat at once (a hosted one through its host, the hub let go).
fn set_safe_commands_everywhere(core: &Core, on: bool) {
    let (mut proxies, ids) = {
        let hub = core.hub.lock().unwrap();
        let infos = hub.chats();
        let proxies: Vec<coool_core::chat::Chat> = infos.iter().filter_map(|i| hub.chat(i.id).and_then(|c| c.host_proxy())).collect();
        let ids: Vec<usize> = infos.iter().map(|i| i.id).collect();
        (proxies, ids)
    };
    for c in proxies.iter_mut() {
        let _ = c.set_safe_commands(on);
    }
    let mut hub = core.hub.lock().unwrap();
    for id in ids {
        if let Some(c) = hub.chat_mut(id).filter(|c| !c.is_hosted()) {
            let _ = c.set_safe_commands(on);
        }
    }
}

/// A Ladder about to launch (a new chat, or a restart's renewed one): what only the backend knows, set now.
fn launch_ladder(core: &Core, provider: Provider, model: Option<&str>, mut l: coool_core::ladder::Ladder) -> coool_core::ladder::Ladder {
    // The lead knows its plans, usage, resets and the machine's load from the start (APP_SPEC "Ladder 2").
    l.snapshot = ladder::snapshot(core, provider, &l);
    // OpenCode and Antigravity lanes run only inside coool's wall: the exact wrapper the policy gives the lead.
    l.wall = lanewall::prefix();
    // The first lane per role now, from the same ranking as `budget`'s `route` (APP_SPEC "Ladder 3").
    l.first = ladder::first_choices(core, provider, model, &l);
    l
}

/// Davids installed? Remembered for a few seconds (every chat start asks).
fn davids_installed() -> bool {
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, bool)>> = std::sync::Mutex::new(None);
    let mut c = CACHE.lock().unwrap();
    if let Some((t, v)) = *c && t.elapsed() < std::time::Duration::from_secs(10) {
        return v;
    }
    let v = view3d::engine_bin().is_ok();
    *c = Some((std::time::Instant::now(), v));
    v
}

/// What a chat about to start really has, for its coool context (APP_SPEC "coool context"): the devices this Mac can
/// run (the core drops them again when the chat gets no `coool-device` server) and whether a phone is paired.
fn fill_context(app: &AppHandle, c: &mut coool_core::agent_context::AgentContext) {
    static IPHONE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    c.browser = true;
    c.show = true;
    c.project = true;
    c.iphone = *IPHONE.get_or_init(|| device::simctl::unavailable().is_none());
    c.mac = device::vm::unavailable().is_none();
    c.view3d = davids_installed();
    c.remote = app.try_state::<remote::RemoteState>().is_some_and(|r| {
        let s = r.0.status();
        s.enabled && !s.devices.is_empty()
    });
}

/// macOS's `/tmp` and `/var` are links into `/private`, and the CLIs record the real path: a chat started in
/// `/tmp/x` would otherwise show as its own project next to its transcript's `/private/tmp/x` until it has one.
fn private_alias(cwd: &str) -> String {
    if cfg!(target_os = "macos") && (cwd == "/tmp" || cwd.starts_with("/tmp/") || cwd.starts_with("/var/")) && std::path::Path::new(&format!("/private{cwd}")).is_dir() {
        return format!("/private{cwd}");
    }
    cwd.to_string()
}

#[tauri::command(async)]
fn chat_send(core: State<'_, Arc<Core>>, id: usize, text: String, attachments: Option<Vec<coool_core::attach::Attachment>>) -> Res<()> {
    let atts = attachments.unwrap_or_default();
    // The person typed it: the session is theirs from now on (see `origin::started_by`).
    core.hub.lock().unwrap().note_typed(id);
    core.with_chat(id, |c| c.send_with(&text, &atts))
}

/// A choice on a chat's usage-limit notice (CHAT_SPEC "Usage limits"). An arm without a reset from the CLI takes the
/// plan usage reading's.
#[tauri::command(async)]
fn chat_limit(core: State<'_, Arc<Core>>, id: usize, action: coool_core::chat::limit::LimitAction) -> Res<()> {
    use coool_core::chat::limit::LimitAction;
    let action = match action {
        LimitAction::Arm { limit_seq, resets_ms: None, auto } => {
            let l = core.hub.lock().unwrap().chat(id).and_then(|c| c.limit());
            let resets_ms = l.map(|l| core.limit_filled(l)).and_then(|l| l.resets_ms);
            LimitAction::Arm { limit_seq, resets_ms, auto }
        }
        a => a,
    };
    let r = core.with_chat(id, |c| c.limit_action(&action));
    core.pump_waker.kick();
    core.kick();
    r
}

#[tauri::command(async)]
fn chat_interrupt(core: State<'_, Arc<Core>>, id: usize) -> Res<()> {
    core.notifier.user_stopped(id);
    core.with_chat(id, |c| c.interrupt())
}

/// A steering note for the running turn; returns its id (see CHAT_SPEC "Steering").
#[tauri::command(async)]
fn chat_steer(core: State<'_, Arc<Core>>, id: usize, text: String, now: bool, attachments: Option<Vec<coool_core::attach::Attachment>>) -> Res<String> {
    core.hub.lock().unwrap().note_typed(id);
    core.with_chat(id, |c| c.steer_with(&text, now, &attachments.unwrap_or_default()))
}

#[tauri::command(async)]
fn chat_steer_cancel(core: State<'_, Arc<Core>>, id: usize, note_id: String) -> Res<()> {
    core.with_chat(id, |c| c.cancel_steer(&note_id))
}

#[tauri::command(async)]
fn chat_set_model(core: State<'_, Arc<Core>>, id: usize, model: String) -> Res<()> {
    core.with_chat(id, |c| c.set_model(&model))
}

/// CHAT_SPEC "Effort".
#[tauri::command(async)]
fn chat_set_effort(core: State<'_, Arc<Core>>, id: usize, level: Option<String>, ultracode: Option<bool>) -> Res<()> {
    core.with_chat(id, |c| c.set_effort(level.as_deref(), ultracode))
}

#[tauri::command(async)]
fn chat_set_permission_mode(core: State<'_, Arc<Core>>, id: usize, mode: String) -> Res<()> {
    core.with_chat(id, |c| c.set_permission_mode(&mode))
}

#[tauri::command(async)]
fn chat_respond_permission(core: State<'_, Arc<Core>>, id: usize, request_id: String, allow: bool, always: bool, remember: Option<String>) -> Res<()> {
    // `remember`: one of the request's `remember` option ids (allow and apply it).
    match remember.filter(|_| allow) {
        Some(r) => core.with_chat(id, |c| c.respond_permission_remember(&request_id, &r)),
        None => core.with_chat(id, |c| c.respond_permission(&request_id, allow, always)),
    }
}

#[tauri::command(async)]
fn chat_respond_question(core: State<'_, Arc<Core>>, id: usize, request_id: String, answers: Vec<Vec<String>>) -> Res<()> {
    core.with_chat(id, |c| c.respond_question(&request_id, &answers))
}

#[tauri::command(async)]
fn chat_stop(core: State<'_, Arc<Core>>, id: usize) -> Res<()> {
    core.notifier.user_stopped(id);
    core.with_chat(id, |c| {
        c.stop();
        Ok(())
    })
}

/// Restart a chat (CHAT_SPEC "Restart"): its CLI stops and starts again on the same conversation, in the same chat
/// (id, tab and history stay), so it reads its settings, MCP config, permissions and instructions again. `message`
/// (e.g. "continue") is sent once it is back. A hosted chat restarts in its host while the keep-alive setting is on.
///
/// Its Ladder is renewed as a new chat on the same provider and model would get it now (APP_SPEC "Ladder 3.1"):
/// `ladder` is the page's build from today's Settings and CLIs (absent: the one it had), then the launch's numbers, the
/// wall and the first picks are set here, and `coool-ladder` answers from it. A chat with Ladder off keeps it off.
#[tauri::command(async)]
fn chat_restart(app: AppHandle, core: State<'_, Arc<Core>>, id: usize, message: Option<String>, ladder: Option<coool_core::ladder::Ladder>) -> Res<()> {
    // The person asked for it: the old CLI's exit is no failure to notify about.
    core.notifier.user_stopped(id);
    let (provider, renewed) = {
        let hub = core.hub.lock().unwrap();
        let c = hub.chat(id).ok_or("no such chat")?;
        let server = c.mcp_servers().iter().any(|m| m.name == coool_core::ladder::SERVER);
        let model = Some(c.info().model).filter(|m| !m.is_empty()).or_else(|| c.options().and_then(|o| o.model.clone()));
        (c.provider, c.ladder().map(|old| (coool_core::ladder::renewed(old, ladder.unwrap_or_else(|| old.clone()), server), model)))
    };
    let renewed = renewed.map(|(l, model)| launch_ladder(&core, provider, model.as_deref(), l));
    update::hold(&app, provider);
    Hub::restart_chat_renewed(&core.hub, id, renewed).map_err(|e| format!("couldn't restart {}: {e:#}", provider.label()))?;
    // `budget` and `can` answer from what the CLI now runs with (a host from an earlier coool keeps the old one).
    if let Some(o) = core.hub.lock().unwrap().chat(id).and_then(|c| c.options().cloned()) {
        core.ladder.relaunched(id, &o);
    }
    chat_restarted(&core, id, provider)?;
    if let Some(m) = message.filter(|m| !m.trim().is_empty()) {
        core.hub.lock().unwrap().note_typed(id);
        core.with_chat(id, |c| c.send(m.trim()))?;
    }
    core.publish(&app);
    Ok(())
}

/// After a restart (or a rewind's): the pump follows the chat as it runs now.
fn chat_restarted(core: &Core, id: usize, provider: coool_core::model::Provider) -> Res<()> {
    {
        // The same events go on; the pump picks the chat up again (it stopped at the old CLI's exit), with the handle
        // of the chat as it runs now (a hosted chat taken over by this process routes its notes here).
        let hub = core.hub.lock().unwrap();
        let c = hub.chat(id).ok_or("the chat ended as it restarted")?;
        let handle = c.handle();
        let cwd = c.cwd.clone();
        let mut chats = core.chats.lock().unwrap();
        match chats.get_mut(&id) {
            Some(s) => {
                s.handle = handle;
                s.exit_sent = false;
            }
            None => {
                let seq = handle.last_seq();
                chats.insert(id, ChatStream { handle, seq, exit_sent: false, title: chat_title(provider, &cwd), key: None, ask: None, quiet_until: seq });
            }
        }
    }
    core.pump_waker.kick();
    Ok(())
}

/// Everything the chat still holds, for a view that mounts late or a reloaded UI.
///
/// The page asks for every chat at once when it loads; a long chat's log is tens of MB of JSON, so the replays run one
/// at a time, each written straight from the log (no copy of it). A hosted chat taken in at launch gets its history
/// from the host only after it is listed: this waits (a little) for that, since the pump leaves the events from
/// before the take-over to this replay (they would otherwise cross to the page twice).
#[tauri::command(async)]
fn chat_replay(core: State<'_, Arc<Core>>, id: usize) -> Res<tauri::ipc::Response> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let (handle, before) = {
        let chats = core.chats.lock().unwrap();
        let c = chats.get(&id).ok_or("no such chat")?;
        (c.handle.clone(), c.quiet_until)
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while handle.last_seq() < before && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    Ok(tauri::ipc::Response::new(handle.replay_json()))
}

#[tauri::command(async)]
fn open_in_terminal(app: AppHandle, core: State<'_, Arc<Core>>, id: usize) -> Res<usize> {
    // The terminal view fits itself (and resizes the PTY) as soon as it mounts. The chat's stop and the terminal's
    // start run with the hub let go.
    let pty = Hub::open_chat_in_terminal_in(&core.hub, id, 40, 120).map_err(|e| format!("{e:#}"))?;
    core.register_pty(&core.hub.lock().unwrap(), pty);
    core.publish(&app);
    Ok(pty)
}

// ---- Claude Platform (APP_SPEC "Claude Platform") ----
// The page sees names, ids and last four characters only; a key goes in once (platform_add_key) and never comes back.

#[tauri::command(async)]
fn platform_status(core: State<'_, Arc<Core>>) -> coool_core::platform::Status {
    core.platform.lock().unwrap().status()
}

#[tauri::command(async)]
fn platform_add_key(core: State<'_, Arc<Core>>, name: String, key: String) -> Res<coool_core::platform::KeyMeta> {
    core.platform.lock().unwrap().add(&name, &key).map_err(|e| format!("{e:#}"))
}

#[tauri::command(async)]
fn platform_rename_key(core: State<'_, Arc<Core>>, id: String, name: String) -> Res<()> {
    core.platform.lock().unwrap().rename(&id, &name).map_err(|e| format!("{e:#}"))
}

#[tauri::command(async)]
fn platform_remove_key(core: State<'_, Arc<Core>>, id: String) -> Res<()> {
    core.platform.lock().unwrap().remove(&id).map_err(|e| format!("{e:#}"))
}

/// `account`: a key's id, or null / "subscription" to clear the folder's default.
#[tauri::command(async)]
fn platform_set_folder(core: State<'_, Arc<Core>>, folder: String, account: Option<String>) -> Res<()> {
    let folder = private_alias(&expand_tilde(&folder));
    core.platform.lock().unwrap().set_folder(&folder, account.as_deref()).map_err(|e| format!("{e:#}"))
}

/// What a chat started in `cwd` (resuming `resume`) runs on with no choice made: an id, or null for the subscription.
#[tauri::command(async)]
fn platform_default(core: State<'_, Arc<Core>>, cwd: String, resume: Option<String>) -> Option<String> {
    let cwd = private_alias(&expand_tilde(&cwd));
    core.platform.lock().unwrap().resolve(None, &cwd, resume.as_deref()).ok().flatten()
}

// ---- AI insights (CHAT_SPEC "AI insights") ----

#[derive(Serialize)]
struct InsightsStatus {
    enabled: bool,
    has_key: bool,
    /// Last API error, if the most recent request failed (never contains the key).
    error: Option<String>,
}

#[tauri::command(async)]
fn insights_status(core: State<'_, Arc<Core>>) -> InsightsStatus {
    let has_key = insights::api_key().is_some();
    let ins = core.insights.lock().unwrap();
    InsightsStatus { enabled: ins.enabled(), has_key, error: ins.last_error().map(str::to_string) }
}

#[tauri::command(async)]
fn insights_set_key(core: State<'_, Arc<Core>>, key: String) -> Res<()> {
    insights::save_api_key(&key).map_err(|e| format!("{e:#}"))?;
    let mut ins = core.insights.lock().unwrap();
    let on = ins.enabled();
    // Re-reads the key on the next tick.
    ins.set_enabled(on);
    Ok(())
}

#[tauri::command(async)]
fn insights_clear_key(core: State<'_, Arc<Core>>) -> Res<()> {
    insights::delete_api_key().map_err(|e| format!("{e:#}"))?;
    let mut ins = core.insights.lock().unwrap();
    let on = ins.enabled();
    ins.set_enabled(on);
    Ok(())
}

/// Names a session in coool (pinned; CHAT_SPEC "Session titles"), or, with no
/// name or a blank one, returns it to its automatic title.
#[tauri::command(async)]
fn rename_session(core: State<'_, Arc<Core>>, provider: Provider, id: String, name: Option<String>) -> Res<()> {
    if id.is_empty() {
        return Err("no session id".into());
    }
    core.titles.lock().unwrap().rename(provider, &id, name.as_deref());
    core.kick();
    Ok(())
}

#[tauri::command(async)]
fn insights_set_enabled(core: State<'_, Arc<Core>>, enabled: bool) -> Res<()> {
    core.insights.lock().unwrap().set_enabled(enabled);
    let mut s = settings::load(core.selftest.as_ref());
    s.insights = enabled;
    settings::save(core.selftest.as_ref(), &s).map_err(err)?;
    core.kick();
    Ok(())
}

/// The AI read of one permission request (CHAT_SPEC "What this does and why"): cached by request id; the insights
/// switch, key and hourly cap. Blocks this command's thread (at most ~20 s), never the UI or the answer buttons.
#[tauri::command(async)]
fn explain_request(core: State<'_, Arc<Core>>, req: explain::Request) -> explain::Reply {
    if let Some(r) = core.reads.lock().unwrap().get(&req.id) {
        return r;
    }
    let slot = core.insights.lock().unwrap().take_slot();
    let r = match slot {
        insights::Slot::Off => explain::Reply::Off { has_key: insights::api_key().is_some() },
        insights::Slot::NoKey => explain::Reply::Off { has_key: false },
        insights::Slot::Limited => explain::Reply::Limited,
        insights::Slot::Go(key) => explain::run(&key, &req),
    };
    let mut reads = core.reads.lock().unwrap();
    reads.put(&req.id, r.clone());
    if let (Some(t), explain::Reply::Done { usd, ms, .. }) = (&core.selftest, &r) {
        t.log_line(&format!("explain: AI read {} in {ms} ms, ${usd:.5} (this run: {} reads, ${:.5})", req.id, reads.calls, reads.usd));
    }
    r
}

/// Settings sheet: show sessions started by other tools and agents (APP_SPEC "Who started it").
#[tauri::command(async)]
fn set_show_automation(core: State<'_, Arc<Core>>, enabled: bool) -> Res<()> {
    core.show_automation.store(enabled, Ordering::Relaxed);
    let mut s = settings::load(core.selftest.as_ref());
    s.show_automation = enabled;
    settings::save(core.selftest.as_ref(), &s).map_err(err)?;
    core.kick();
    Ok(())
}

// ---- The device pilot's decision log (APP_SPEC "Device pilot") ----

#[derive(Serialize)]
struct PilotLogStatus {
    enabled: bool,
    /// The folder (muscle memory and decision logs), when coool has a data folder.
    dir: Option<String>,
    bytes: u64,
    files: usize,
}

fn pilot_log_status_of(core: &Core, devices: &device::Devices) -> PilotLogStatus {
    let dir = device::pilot::dir(devices);
    let (bytes, files) = dir.as_deref().map(device::pilot::dataset::size).unwrap_or((0, 0));
    PilotLogStatus { enabled: settings::load(core.selftest.as_ref()).pilot_log, dir: dir.map(|d| d.to_string_lossy().into_owned()), bytes, files }
}

/// Settings: "Save pilot decisions for training", with where the log is and its size.
#[tauri::command(async)]
fn pilot_log_status(core: State<'_, Arc<Core>>, devices: State<'_, Arc<device::Devices>>) -> PilotLogStatus {
    pilot_log_status_of(&core, &devices)
}

#[tauri::command(async)]
fn pilot_log_set_enabled(core: State<'_, Arc<Core>>, devices: State<'_, Arc<device::Devices>>, enabled: bool) -> Res<PilotLogStatus> {
    device::pilot::dataset::set_enabled(enabled);
    let mut s = settings::load(core.selftest.as_ref());
    s.pilot_log = enabled;
    settings::save(core.selftest.as_ref(), &s).map_err(err)?;
    Ok(pilot_log_status_of(&core, &devices))
}

/// Shows the log's folder in Finder (created first, so there is something to show).
#[tauri::command(async)]
fn pilot_log_reveal(devices: State<'_, Arc<device::Devices>>) -> Res<()> {
    let dir = device::pilot::dir(&devices).ok_or("coool has no data folder")?;
    std::fs::create_dir_all(&dir).map_err(err)?;
    let target = device::pilot::dataset::files(&dir).into_iter().next();
    let mut cmd = std::process::Command::new("open");
    match &target {
        Some(f) => cmd.arg("-R").arg(f),
        None => cmd.arg(&dir),
    };
    cmd.status().map_err(err)?;
    Ok(())
}

/// Deletes the decision logs (the muscle memory stays).
#[tauri::command(async)]
fn pilot_log_delete(core: State<'_, Arc<Core>>, devices: State<'_, Arc<device::Devices>>) -> PilotLogStatus {
    if let Some(d) = device::pilot::dir(&devices) {
        device::pilot::dataset::delete(&d);
    }
    pilot_log_status_of(&core, &devices)
}

// ---- Plan usage (CHAT_SPEC "Plan usage") ----

/// Refresh one provider's plan usage now (a hidden CLI probe that runs no
/// model turn); the result arrives with a later `sessions` payload.
#[tauri::command(async)]
fn usage_refresh(core: State<'_, Arc<Core>>, provider: Provider) {
    core.usage.refresh_now(provider);
    core.kick();
}

/// Spend one Codex rate-limit reset credit (`account/rateLimitResetCredit/consume`
/// through a short-lived `codex app-server`), then re-probe Codex usage. The
/// UI calls this only after the person confirms; `idempotency_key` is one per
/// attempt, reused on a retry so a retry never spends a second credit.
#[tauri::command(async)]
fn usage_reset_codex(core: State<'_, Arc<Core>>, idempotency_key: String) -> Result<ResetOutcome, String> {
    let r = core.usage.redeem_codex_reset(&idempotency_key).map_err(|e| format!("{e:#}"));
    core.kick();
    r
}

#[tauri::command(async)]
fn pick_folder(app: AppHandle) -> Option<String> {
    use tauri_plugin_dialog::DialogExt;
    app.dialog().file().blocking_pick_folder().and_then(|p| p.into_path().ok()).map(|p| p.to_string_lossy().into_owned())
}

#[derive(Serialize)]
struct Environment {
    home: String,
    claude: Option<String>,
    codex: Option<String>,
    /// The providers a new chat may be started on now ([`Provider::enabled`]): pickers list only these.
    chat_providers: Vec<Provider>,
}

/// A project's recent git history for Mission control's commit trail (read-only; see
/// `coool_core::gitlog`). Errors (not a repository, git missing) come back as text.
#[tauri::command(async)]
fn git_trail(path: String) -> Result<coool_core::gitlog::GitTrail, String> {
    perf::bump(&perf::GIT_TRAILS, 1);
    coool_core::gitlog::trail(std::path::Path::new(&path)).map_err(|e| format!("{e:#}"))
}

/// What fills a session's (or a subagent's) context window, for the Models
/// panel (CHAT_SPEC "Models used"). Only for the panel that asks: read
/// incrementally from where the last call stopped (see `coool_core::context`).
#[tauri::command(async)]
fn context_map(core: State<'_, Arc<Core>>, provider: Provider, session_id: String, agent_id: Option<String>, cwd: Option<String>) -> Res<coool_core::context::ContextMap> {
    perf::bump(&perf::CONTEXT_MAPS, 1);
    let path = core.hub.lock().unwrap().transcript_path(provider, &session_id, agent_id.as_deref()).ok_or("this session's transcript isn't known yet")?;
    Ok(core.contexts.lock().unwrap().map(&path, provider, cwd.as_deref().unwrap_or("")))
}

/// Which CLIs are installed, so the new-session sheet can say so up front.
#[tauri::command(async)]
fn environment(core: State<'_, Arc<Core>>) -> Environment {
    // OpenCode (when on) is listed once its CLI is installed and signed in to OpenCode Go, as the Ladder's status reads
    // them (`opencode --version`, `opencode auth list`, each in the status wall); the first read waits for them.
    // Antigravity (only when its gate is on) the same way: `agy` installed and signed in.
    let chat_providers = Provider::enabled_all()
        .into_iter()
        .filter(|p| match p {
            Provider::OpenCode => opencode_ready(&core.ladder.status(true).opencode),
            Provider::Antigravity => opencode_ready(&core.ladder.status(true).antigravity),
            _ => true,
        })
        .collect();
    Environment {
        home: dirs::home_dir().map(|h| h.to_string_lossy().into_owned()).unwrap_or_default(),
        claude: env::which("claude").map(|p| p.to_string_lossy().into_owned()),
        codex: env::which("codex").map(|p| p.to_string_lossy().into_owned()),
        chat_providers,
    }
}

/// Whether OpenCode (or Antigravity) can take a chat: installed and signed in (the plan its models come from).
fn opencode_ready(s: &coool_core::ladder::budget::Cli) -> bool {
    s.installed && s.logged_in == Some(true)
}

/// PTYs and chats coool is running (what quitting would stop).
#[tauri::command(async)]
fn running_count(core: State<'_, Arc<Core>>) -> usize {
    core.running()
}

/// What quitting (or an update's restart) would stop, and the working chats that keep running in the chat host.
#[derive(Serialize)]
struct QuitCounts {
    stop: usize,
    keep: usize,
}

#[tauri::command(async)]
fn quit_counts(core: State<'_, Arc<Core>>) -> QuitCounts {
    let (stop, keep) = chathost::counts(&core);
    QuitCounts { stop, keep }
}

/// Called by the frontend's quit confirmation: stop what coool runs (hosted chats keep running when the setting
/// says so), then exit.
#[tauri::command(async)]
fn quit_app(app: AppHandle, core: State<'_, Arc<Core>>) {
    core.allow_exit.store(true, Ordering::SeqCst);
    chathost::stop_for_quit(&core);
    app.exit(0);
}

/// "Stop all chats": every chat and terminal session, hosted ones too, without quitting.
#[tauri::command(async)]
fn stop_all_chats(core: State<'_, Arc<Core>>) {
    Hub::kill_all_in(&core.hub);
    core.kick();
}

// ---- Settings page (APP_SPEC "Settings") ----

/// "Claude in atlas": a chat as its notifications name it.
fn chat_title(provider: Provider, cwd: &str) -> String {
    let name = match provider {
        Provider::Claude => "Claude",
        p => p.name(),
    };
    let folder = std::path::Path::new(cwd).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    if folder.is_empty() { name.to_string() } else { format!("{name} in {folder}") }
}

/// The General and Notifications options the backend applies.
#[derive(Serialize, Deserialize)]
struct AppPrefs {
    confirm_quit: bool,
    prevent_sleep: bool,
    notify: notify::Prefs,
    open_with: String,
    /// What the person builds ("mobile", "web", "desktop", "other"), from the onboarding or Settings > General.
    #[serde(default)]
    building: Vec<String>,
    /// "Keep working with the lid closed" and its limits. Absent in a `prefs_set`: left as it is (so a caller that
    /// doesn't know it never switches it off, which would also remove its helper).
    #[serde(default)]
    lid: Option<lid::Prefs>,
    /// The menu bar item (Settings > General > Menu bar). Absent in a `prefs_set`: left as it is.
    #[serde(default)]
    menubar: Option<menubar::model::Prefs>,
    /// "Keep chats running when coool quits" (chathost.rs). Absent in a `prefs_set`: left as it is.
    #[serde(default)]
    keep_chats: Option<bool>,
    /// "When a chat hits its usage limit": "ask" or "auto" (CHAT_SPEC "Usage limits"). Absent in a `prefs_set`: left as it is.
    #[serde(default)]
    limit_resume: Option<String>,
    /// "Allow harmless file commands without asking" (CHAT_SPEC "Harmless file commands"). Absent in a `prefs_set`:
    /// left as it is.
    #[serde(default)]
    safe_commands: Option<bool>,
}

#[tauri::command(async)]
fn prefs_get(core: State<'_, Arc<Core>>) -> AppPrefs {
    let s = settings::load(core.selftest.as_ref());
    AppPrefs { confirm_quit: s.confirm_quit, prevent_sleep: s.prevent_sleep, notify: s.notify, open_with: s.open_with, building: s.building, lid: Some(s.lid), menubar: Some(s.menubar), keep_chats: Some(s.keep_chats), limit_resume: Some(s.limit_resume), safe_commands: Some(s.safe_commands) }
}

/// Saves and applies them at once (the power assertion is taken or released right here, and so is the lid hold).
#[tauri::command(async)]
fn prefs_set(core: State<'_, Arc<Core>>, prefs: AppPrefs) -> Res<()> {
    core.confirm_quit.store(prefs.confirm_quit, Ordering::Relaxed);
    core.power.lock().unwrap().set_enabled(prefs.prevent_sleep);
    *core.notifier.prefs.lock().unwrap() = prefs.notify.clone();
    let mut s = settings::load(core.selftest.as_ref());
    if let Some(l) = prefs.lid {
        let l = l.clamped();
        {
            let mut lid = core.lid.lock().unwrap();
            lid.set_prefs(l.clone(), lid::now_ms());
            let (assert, covered) = (lid.wants_assertion(), lid.covers_idle_sleep());
            core.power.lock().unwrap().set_lid(assert, covered);
        }
        s.lid = l;
    }
    if let Some(m) = prefs.menubar {
        if m != s.menubar {
            menubar::apply(m.clone());
        }
        s.menubar = m;
    }
    if let Some(k) = prefs.keep_chats {
        chathost::set_keep(&core, k);
        s.keep_chats = k;
    }
    if let Some(l) = prefs.limit_resume {
        let l = if l == "auto" { l } else { "ask".to_string() };
        core.limit_auto.store(l == "auto", Ordering::Relaxed);
        s.limit_resume = l;
    }
    if let Some(on) = prefs.safe_commands
        && on != s.safe_commands
    {
        s.safe_commands = on;
        set_safe_commands_everywhere(&core, on);
    }
    s.confirm_quit = prefs.confirm_quit;
    s.prevent_sleep = prefs.prevent_sleep;
    s.notify = prefs.notify;
    s.open_with = prefs.open_with;
    s.building = prefs.building;
    settings::save(core.selftest.as_ref(), &s).map_err(err)
}

/// Whether the first-run onboarding was already finished or dismissed. A self-test sees it as done unless its
/// scenarios are the onboarding ones, so it never covers another scenario's window.
#[tauri::command(async)]
fn onboarding_seen(core: State<'_, Arc<Core>>) -> bool {
    if core.selftest.as_ref().is_some_and(|t| !t.wants_onboarding()) {
        return true;
    }
    settings::load(core.selftest.as_ref()).onboarded
}

#[tauri::command(async)]
fn onboarding_set_seen(core: State<'_, Arc<Core>>, seen: bool) -> Res<()> {
    let mut s = settings::load(core.selftest.as_ref());
    s.onboarded = seen;
    settings::save(core.selftest.as_ref(), &s).map_err(err)
}

#[tauri::command(async)]
fn power_status(core: State<'_, Arc<Core>>) -> power::PowerStatus {
    core.power.lock().unwrap().status()
}

// ---------- "Keep working with the lid closed" (lid/) ----------

#[tauri::command(async)]
fn lid_status(core: State<'_, Arc<Core>>) -> lid::Status {
    core.lid.lock().unwrap().status(lid::now_ms())
}

/// "Install…": the system's administrator prompt, once (a dry-run helper in a self-test). The prompt may wait on the
/// person for minutes, so it runs without the lid's lock.
#[tauri::command(async)]
fn lid_install(core: State<'_, Arc<Core>>) -> Res<lid::Status> {
    let job = core.lid.lock().unwrap().install_job();
    let r = job();
    let mut l = core.lid.lock().unwrap();
    l.refresh_helper(lid::now_ms());
    r.map_err(err)?;
    Ok(l.status(lid::now_ms()))
}

/// "Remove helper": the helper removes itself (no prompt); if it doesn't answer, the administrator prompt runs the
/// removal script instead.
#[tauri::command(async)]
fn lid_remove(core: State<'_, Arc<Core>>) -> Res<lid::Status> {
    let direct = core.lid.lock().unwrap().uninstall(lid::now_ms());
    if direct.is_err() {
        let job = core.lid.lock().unwrap().remove_job();
        job().map_err(err)?;
    }
    let mut l = core.lid.lock().unwrap();
    l.refresh_helper(lid::now_ms());
    Ok(l.status(lid::now_ms()))
}

/// "Restore normal sleep…": a stale SleepDisabled (coool's marker, the switch on, no helper answering), turned off
/// with the administrator prompt.
#[tauri::command(async)]
fn lid_restore(core: State<'_, Arc<Core>>) -> Res<lid::Status> {
    let job = core.lid.lock().unwrap().restore_job();
    job().map_err(err)?;
    let mut l = core.lid.lock().unwrap();
    l.clear_stale(lid::now_ms());
    Ok(l.status(lid::now_ms()))
}

/// A self-test's simulated readings and events (`COOOL_LID_DRYRUN=1` only): battery, heat, lid, closed-display
/// mode, and `crash` (the helper connection drops without a RELEASE, as when coool is killed).
#[derive(Deserialize, Default)]
#[serde(default)]
struct LidSim {
    on_battery: Option<bool>,
    battery_pct: Option<u8>,
    /// "nominal" | "fair" | "serious" | "critical"
    thermal: Option<String>,
    lid_closed: Option<bool>,
    lid_sleeps: Option<bool>,
    crash: bool,
    /// The grace once every agent waits, in ms (instead of the setting's minutes); 0 clears the override.
    grace_ms: Option<u64>,
}

#[tauri::command(async)]
fn lid_simulate(core: State<'_, Arc<Core>>, sim: LidSim) -> Res<lid::Status> {
    let Some((fake, dry)) = &core.lid_fake else { return Err("lid_simulate needs a self-test with COOOL_LID_DRYRUN=1".into()) };
    let r = {
        let mut r = fake.0.lock().unwrap();
        if let Some(v) = sim.on_battery {
            r.on_battery = Some(v);
        }
        if let Some(v) = sim.battery_pct {
            r.battery_pct = Some(v);
        }
        if let Some(t) = &sim.thermal {
            r.thermal = Some(match t.as_str() {
                "fair" => motion::Thermal::Fair,
                "serious" => motion::Thermal::Serious,
                "critical" => motion::Thermal::Critical,
                _ => motion::Thermal::Nominal,
            });
        }
        if let Some(v) = sim.lid_closed {
            r.lid_closed = Some(v);
        }
        if let Some(v) = sim.lid_sleeps {
            r.lid_sleeps = Some(v);
        }
        r.clone()
    };
    // The dry-run helper reads the same values (its own battery floor and heat check, and sleepnow on a closed lid).
    let th = match r.thermal {
        Some(motion::Thermal::Critical) => 3,
        Some(motion::Thermal::Serious) => 2,
        Some(motion::Thermal::Fair) => 1,
        _ => 0,
    };
    let line = format!(
        "battery={} ac={} thermal={th} lid={} causes={}\n",
        r.battery_pct.unwrap_or(100),
        u8::from(r.on_battery != Some(true)),
        if r.lid_closed == Some(true) { "closed" } else { "open" },
        u8::from(r.lid_sleeps != Some(false))
    );
    std::fs::write(dry.sensors(), line).map_err(err)?;
    let mut l = core.lid.lock().unwrap();
    if sim.crash {
        l.simulate_crash();
    }
    if let Some(ms) = sim.grace_ms {
        l.set_grace_override((ms > 0).then_some(ms));
    }
    Ok(l.status(lid::now_ms()))
}

/// The dry-run helper's output (what it would have run), for a self-test.
#[tauri::command(async)]
fn lid_helper_log(core: State<'_, Arc<Core>>) -> Res<String> {
    let Some((_, dry)) = &core.lid_fake else { return Err("no dry-run helper".into()) };
    Ok(std::fs::read_to_string(dry.log()).unwrap_or_default())
}

#[tauri::command(async)]
fn notify_permission() -> notify::Permission {
    notify::permission()
}

#[tauri::command(async)]
fn notify_request() -> notify::Permission {
    notify::request()
}

/// "Send a test notification".
#[tauri::command(async)]
fn notify_test(core: State<'_, Arc<Core>>) -> Res<()> {
    // It sounds like a "needs you" notification would.
    let sound = if core.notifier.muted() { notify::Sound::Off } else { notify::sound_for(notify::Kind::NeedsYou, &core.notifier.prefs.lock().unwrap()) };
    notify::post("coool", "Notifications are on. An agent that needs you will show up like this.", &sound, &notify::Target::test())
}

/// Settings > Notifications > the sound pickers: coool's own sounds, the system's alert sounds, and whether system
/// notifications are possible in this build (an app bundle).
#[derive(Serialize)]
struct NotifySounds {
    coool: Vec<&'static str>,
    system: Vec<String>,
    bundled: bool,
}

#[tauri::command(async)]
fn notify_sounds() -> NotifySounds {
    NotifySounds { coool: notify::COOOL_SOUNDS.to_vec(), system: notify::system_sounds(), bundled: notify::bundled() }
}

/// A picker's preview button: plays sound `id` ("coool:rise", "system:Glass") in the app. A self-test logs it
/// instead of playing (unless `COOOL_SELFTEST_SOUNDS=1`). Returns what it did.
#[tauri::command(async)]
fn notify_sound_preview(core: State<'_, Arc<Core>>, id: String) -> Res<String> {
    let s = notify::parse_sound(&id);
    if matches!(s, notify::Sound::Off | notify::Sound::Default) {
        return Ok("nothing to play".into());
    }
    if core.notifier.muted() {
        notify::log(&format!("preview {id}: muted (self-test)"));
        return Ok("muted".into());
    }
    notify::log(&format!("preview {id}"));
    notify::play(&s);
    Ok("played".into())
}

/// The notification click waiting for the page (once), after a `notify-open` ping or at boot (a click that
/// launched coool). See notify.rs.
#[tauri::command]
fn notify_take() -> Option<notify::Route> {
    notify::take()
}

#[tauri::command(async)]
fn login_status() -> login::LoginStatus {
    login::status()
}

#[tauri::command(async)]
fn login_set(enabled: bool) -> Res<login::LoginStatus> {
    login::set(enabled)
}

#[tauri::command(async)]
fn apps_installed() -> Vec<apps::App> {
    apps::installed()
}

/// Opens a file or folder with the app chosen in Settings > General.
#[tauri::command(async)]
fn open_path(core: State<'_, Arc<Core>>, path: String) -> Res<()> {
    let app = settings::load(core.selftest.as_ref()).open_with;
    apps::open(&app, &expand_tilde(&path))
}

/// Opens a page of System Settings (notifications, login items) for what only macOS can change.
#[tauri::command(async)]
fn open_system_settings(pane: String) -> Res<()> {
    let url = match pane.as_str() {
        "notifications" => "x-apple.systempreferences:com.apple.Notifications-Settings.extension",
        "login" => "x-apple.systempreferences:com.apple.LoginItems-Settings.extension",
        _ => return Err("unknown pane".into()),
    };
    std::process::Command::new("open").arg(url).status().map_err(err)?;
    Ok(())
}

#[tauri::command(async)]
fn cli_status() -> Vec<prefs::clis::CliStatus> {
    let (a, b) = (thread::spawn(|| prefs::clis::check("claude")), thread::spawn(|| prefs::clis::check("codex")));
    [a, b].into_iter().filter_map(|h| h.join().ok()).collect()
}

#[tauri::command(async)]
fn connections(project: Option<String>) -> prefs::connections::Connections {
    let p = project.map(|p| PathBuf::from(expand_tilde(&p)));
    prefs::connections::read_default(p.as_deref())
}

/// "Open file" in Connections: only one of the config files Connections reads, with the chosen app.
#[tauri::command(async)]
fn open_config_file(core: State<'_, Arc<Core>>, path: String, project: Option<String>) -> Res<()> {
    let home = dirs::home_dir().ok_or("no home folder")?;
    let p = project.map(|p| PathBuf::from(expand_tilde(&p)));
    let known = prefs::connections::known_files(&home, p.as_deref());
    if !known.iter().any(|k| k.as_path() == std::path::Path::new(&path)) {
        return Err("not one of the config files coool reads".into());
    }
    // Opening never writes: the editor does only what the person does there.
    let app = settings::load(core.selftest.as_ref()).open_with;
    apps::open(&app, &path)
}

#[tauri::command(async)]
fn worktrees_list(project: String) -> prefs::worktrees::Worktrees {
    prefs::worktrees::list(std::path::Path::new(&expand_tilde(&project)))
}

/// Removes a merged, clean agent worktree (refused otherwise; never forced).
#[tauri::command(async)]
fn worktree_remove(project: String, path: String) -> Res<prefs::worktrees::Worktrees> {
    let root = PathBuf::from(expand_tilde(&project));
    // The project's approved cleanup (coool.json) runs once the removal checks pass, before git removes it.
    prefs::worktrees::remove_with(&root, std::path::Path::new(&path), |wt| {
        projectfile::cleanup(wt);
    })?;
    Ok(prefs::worktrees::list(&root))
}

fn storage_paths(devices: &device::Devices, history: &history::HistoryState) -> prefs::storage::Paths {
    prefs::storage::Paths { cache: dirs::cache_dir().map(|d| d.join("coool")), data: devices.data_dir(), config: dirs::config_dir().map(|d| d.join("coool")), history: history.dir() }
}

#[derive(Serialize)]
struct Storage {
    items: Vec<prefs::storage::Item>,
    /// coool's own simulator, when there is one.
    simulator: Option<SimInfo>,
}

#[derive(Serialize)]
struct SimInfo {
    udid: String,
    name: String,
    state: String,
    runtime: String,
    device_type: String,
    bytes: Option<u64>,
}

fn own_simulator() -> Option<SimInfo> {
    let d = device::simctl::devices().ok()?.into_iter().find(|d| d.coool)?;
    Some(SimInfo { bytes: prefs::storage::simulator_size(&d.udid), udid: d.udid, name: d.name, state: d.state, runtime: d.runtime, device_type: d.device_type })
}

fn storage_of(devices: &device::Devices, history: &history::HistoryState) -> Storage {
    let paths = storage_paths(devices, history);
    let sim = thread::spawn(own_simulator);
    let items = prefs::storage::items(&paths);
    Storage { items, simulator: sim.join().ok().flatten() }
}

#[tauri::command(async)]
fn storage_status(devices: State<'_, Arc<device::Devices>>, history: State<'_, Arc<history::HistoryState>>) -> Storage {
    storage_of(&devices, &history)
}

#[tauri::command(async)]
fn storage_clear(devices: State<'_, Arc<device::Devices>>, history: State<'_, Arc<history::HistoryState>>, id: String) -> Res<Storage> {
    // History's index is held open by its thread: it forgets it itself (and starts over from the transcripts).
    if id == "history" {
        history.clear();
    } else {
        prefs::storage::clear(&storage_paths(&devices, &history), &id)?;
    }
    Ok(storage_of(&devices, &history))
}

/// Settings > Devices > iPhone: erase coool's own simulator (shut down first). Refuses any other device.
#[tauri::command(async)]
fn sim_erase(devices: State<'_, Arc<device::Devices>>, udid: String) -> Res<()> {
    if !device::simctl::device(&udid)?.coool {
        return Err("Only coool's own simulator can be erased here.".into());
    }
    devices.shutdown(&udid)?;
    let out = std::process::Command::new("xcrun").args(["simctl", "erase", &udid]).stdin(std::process::Stdio::null()).output().map_err(err)?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}

// ---------- settings ----------

mod settings {
    use serde::{Deserialize, Serialize};
    use std::path::PathBuf;

    /// Preferences that live in the backend. Off by default, but for the pilot's decision log.
    #[derive(Serialize, Deserialize)]
    pub struct Settings {
        #[serde(default)]
        pub insights: bool,
        /// Show sessions started by other tools / agents (off: hidden).
        #[serde(default)]
        pub show_automation: bool,
        /// "Save pilot decisions for training" (on by default; local only).
        #[serde(default = "yes")]
        pub pilot_log: bool,
        /// Ask before quitting while agents run.
        #[serde(default = "yes")]
        pub confirm_quit: bool,
        /// Hold a no-idle-sleep assertion while agents work.
        #[serde(default)]
        pub prevent_sleep: bool,
        /// "Keep working with the lid closed" and its limits (see `lid`).
        #[serde(default)]
        pub lid: crate::lid::Prefs,
        #[serde(default)]
        pub notify: crate::notify::Prefs,
        /// The app files and folders open in (`apps::KNOWN` id, or "system").
        #[serde(default = "system")]
        pub open_with: String,
        /// The first-run onboarding was finished or dismissed (APP_SPEC "Onboarding").
        #[serde(default)]
        pub onboarded: bool,
        /// What the person builds (the onboarding's "What are you building?"): "mobile", "web", "desktop", "other".
        #[serde(default)]
        pub building: Vec<String>,
        /// Look for a newer coool at launch and a few times a day (update.rs). Installing always waits for a click.
        #[serde(default = "yes")]
        pub update_checks: bool,
        /// Keep Claude Code and Codex up to date (update/cli.rs): never while one of their processes runs. Off unless
        /// the person turns it on: a brand-new CLI version is one coool hasn't been tried with. Their updates still
        /// show in the updater, with a button.
        #[serde(default)]
        pub update_clis: bool,
        /// Settings > General > Menu bar: the item, and what it shows beside its glyph.
        #[serde(default)]
        pub menubar: crate::menubar::model::Prefs,
        /// Settings > General: "Keep chats running when coool quits" (APP_SPEC "Chats that outlive the app").
        #[serde(default = "yes")]
        pub keep_chats: bool,
        /// "When a chat hits its usage limit": "ask" (the default) or "auto" (resume at reset automatically).
        #[serde(default = "ask")]
        pub limit_resume: String,
        /// "Allow harmless file commands without asking" (CHAT_SPEC "Harmless file commands"): on by default.
        #[serde(default = "yes")]
        pub safe_commands: bool,
    }

    fn ask() -> String {
        "ask".into()
    }

    fn system() -> String {
        "system".into()
    }

    fn yes() -> bool {
        true
    }

    impl Default for Settings {
        fn default() -> Self {
            Settings { insights: false, show_automation: false, pilot_log: true, confirm_quit: true, prevent_sleep: false, lid: Default::default(), notify: Default::default(), open_with: system(), onboarded: false, building: Vec::new(), update_checks: true, update_clis: false, menubar: Default::default(), keep_chats: true, limit_resume: ask(), safe_commands: true }
        }
    }

    fn path(t: Option<&super::selftest::SelfTest>) -> Option<PathBuf> {
        match t {
            // A self-test never touches the real preferences.
            Some(t) => Some(t.settings_path()),
            None => dirs::config_dir().map(|d| d.join("coool").join("settings.json")),
        }
    }

    pub fn load(t: Option<&super::selftest::SelfTest>) -> Settings {
        path(t).and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(t: Option<&super::selftest::SelfTest>, s: &Settings) -> std::io::Result<()> {
        let Some(p) = path(t) else { return Ok(()) };
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(p, serde_json::to_vec_pretty(s)?)
    }
}

// ---------- background threads ----------

fn spawn_refresher(app: AppHandle, core: Arc<Core>) {
    thread::spawn(move || {
        // Transcript and registry writes wake the loop within a few ms; the
        // timer still catches what no file write announces (a process that
        // died, a session ageing out, plan usage, insights).
        let mut watch = Watch::sources(core.waker.clone());
        loop {
            // The first payload goes out right away, even if empty, with `loading`.
            let loading = core.publish(&app);
            // Poll faster while the initial load streams in.
            let wait = Duration::from_millis(if loading { 200 } else { 1000 });
            watch.ensure();
            core.waker.wait(wait);
        }
    });
}

fn spawn_pump(app: AppHandle, core: Arc<Core>) {
    thread::spawn(move || {
        loop {
            if PUMP_HOLD.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(10));
                continue;
            }
            let mut out = Vec::new();
            let mut exits = Vec::new();
            // Anything still streaming? If not, nap until one is registered.
            let mut active = false;
            {
                let mut streams = core.streams.lock().unwrap();
                for (&id, s) in streams.iter_mut() {
                    if s.exit_sent {
                        continue;
                    }
                    active = true;
                    // Read `exited` before draining so the final bytes are never lost.
                    let exited = *s.exited.lock().unwrap();
                    let (bytes, next) = s.raw.lock().unwrap().read_since(s.offset);
                    s.offset = next;
                    if !bytes.is_empty() {
                        out.push(PtyOutput { id, data: B64.encode(bytes), offset: next });
                    }
                    if exited {
                        s.exit_sent = true;
                        exits.push(id);
                    }
                }
            }
            // Chats: one batch per chat per tick, everything new since the last one.
            let mut batches = Vec::new();
            let mut chat_changed = false;
            let mut remote_changed = false;
            let mut remote_shown = false;
            {
                let mut chats = core.chats.lock().unwrap();
                for (&id, c) in chats.iter_mut() {
                    // An ended chat is read again once its CLI runs again (a restart whose `restarted` came after the
                    // batch that ended it, or after `chat_restart` let it go on).
                    if c.exit_sent && !c.handle.is_running() {
                        continue;
                    }
                    active = true;
                    let (mut events, next) = c.handle.events_since(c.seq);
                    c.seq = next;
                    if events.is_empty() {
                        continue;
                    }
                    for e in &events {
                        if e.seq > c.quiet_until {
                            core.notifier.on_event(id, &c.title, c.key.as_deref(), &e.kind);
                        }
                        c.ask = notify::ask_of(&e.kind).or(c.ask.take());
                        // A turn starts or ends: its checkpoint (taken off this thread).
                        if e.seq > c.quiet_until {
                            rewind::on_event(id, &e.kind, e.ts, e.seq);
                        }
                        remote_changed |= remote::on_chat_event(id, e);
                        remote_shown |= e.seq > c.quiet_until && remote::on_shown(&app, id, &e.kind);
                        match e.kind {
                            ChatEventKind::Exited { .. } => {
                                c.exit_sent = true;
                                chat_changed = true;
                            }
                            // A restart: the exit before it (often in the same batch) was not the chat's end.
                            ChatEventKind::Restarted => {
                                c.exit_sent = false;
                                chat_changed = true;
                            }
                            // Session id / model known, or a turn ended: the sidebar row may change.
                            ChatEventKind::Ready { .. } | ChatEventKind::TurnEnd { .. } => chat_changed = true,
                            _ => {}
                        }
                    }
                    // A hosted chat taken in after a relaunch: what happened before reaches the page through
                    // `chat_replay` (it asks for every chat it is told of), not again through here.
                    events.retain(|e| e.seq > c.quiet_until);
                    if !events.is_empty() {
                        batches.push(ChatBatch { id, events });
                    }
                }
            }
            perf::bump(&perf::CHAT_BATCHES, batches.len() as u64);
            perf::bump(&perf::PTY_CHUNKS, out.len() as u64);
            for b in batches {
                let _ = app.emit("chat-event", b);
            }
            if remote_changed {
                remote::nudge(&app);
            }
            if remote_shown {
                remote::copy_shown(&app);
            }
            for o in out {
                let _ = app.emit("pty-output", o);
            }
            for id in exits.iter().copied() {
                let _ = app.emit("pty-exit", PtyExit { id });
            }
            if !exits.is_empty() || chat_changed {
                core.kick();
            }
            if active {
                thread::sleep(Duration::from_millis(16));
            } else {
                // `register_pty` / `start_chat` kick it; the timeout is only a backstop.
                core.pump_waker.wait(Duration::from_secs(5));
            }
        }
    });
}

#[cfg(unix)]
fn terminate(pid: u32) -> Res<()> {
    let r = unsafe { libc::kill(pid as i32, libc::SIGTERM) };
    if r == 0 { Ok(()) } else { Err(err(std::io::Error::last_os_error())) }
}

#[cfg(not(unix))]
fn terminate(_pid: u32) -> Res<()> {
    Err("stopping external sessions isn't supported on this platform yet".into())
}

/// A menu without "Close Window" (Cmd+W closes a tab here) and with a Quit
/// that asks first when coool is running sessions. Edit items keep copy/paste working.
fn build_menu(app: &AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{MenuBuilder, MenuItemBuilder, SubmenuBuilder};
    let quit = MenuItemBuilder::with_id("quit", "Quit coool").accelerator("CmdOrCtrl+Q").build(app)?;
    let app_menu = SubmenuBuilder::new(app, "coool")
        .about(None)
        .separator()
        .services()
        .separator()
        .hide()
        .hide_others()
        .show_all()
        .separator()
        .item(&quit)
        .build()?;
    // Undo is coool's own item, not the predefined one: a key equivalent in the menu is the menu's before the page
    // sees it, so with the predefined Undo ⌘Z never reached the page's undo of a settle or snooze (lib/triage.ts). The
    // page gets `menu-undo` and either undoes that or hands it back (`edit_undo`: the same `undo:` the predefined item
    // sends, so text fields undo as before).
    // Redo likewise (`menu-redo`, handed back with `edit_redo`), so Design mode's ⇧⌘Z reaches its own history.
    let undo = MenuItemBuilder::with_id("undo", "Undo").accelerator("CmdOrCtrl+Z").build(app)?;
    let redo = MenuItemBuilder::with_id("redo", "Redo").accelerator("CmdOrCtrl+Shift+Z").build(app)?;
    let edit = SubmenuBuilder::new(app, "Edit").item(&undo).item(&redo).separator().cut().copy().paste().select_all().build()?;
    let window = SubmenuBuilder::new(app, "Window").minimize().maximize().separator().fullscreen().build()?;
    MenuBuilder::new(app).items(&[&app_menu, &edit, &window]).build()
}

/// The Edit menu's Undo as the predefined item does it: `undo:` up the key window's responder chain (the focused text
/// field's undo, in whichever webview has the focus). The page calls it for a ⌘Z it doesn't take itself.
#[tauri::command]
fn edit_undo(app: AppHandle) {
    send_edit_action(app, "undo:");
}

/// The Edit menu's Redo handed back: `redo:` up the responder chain, as `edit_undo` does for undo.
#[tauri::command]
fn edit_redo(app: AppHandle) {
    send_edit_action(app, "redo:");
}

fn send_edit_action(app: AppHandle, action: &'static str) {
    #[cfg(target_os = "macos")]
    let _ = app.run_on_main_thread(move || {
        use objc2::runtime::{AnyClass, AnyObject, Sel};
        use objc2::msg_send;
        let Some(cls) = AnyClass::get(c"NSApplication") else { return };
        // SAFETY: on the main thread; `sharedApplication` returns the live NSApplication, and
        // `sendAction:to:from:` takes a selector and two (nil) objects and returns a BOOL.
        unsafe {
            let ns_app: *mut AnyObject = msg_send![cls, sharedApplication];
            if !ns_app.is_null() {
                let sel = if action == "redo:" { Sel::register(c"redo:") } else { Sel::register(c"undo:") };
                let _: bool = msg_send![ns_app, sendAction: sel, to: std::ptr::null_mut::<AnyObject>(), from: std::ptr::null_mut::<AnyObject>()];
            }
        }
    });
    #[cfg(not(target_os = "macos"))]
    let _ = (app, action);
}

/// The menu while the Mac panel takes every key: no key equivalents at all (Cmd+Q, Cmd+H, Cmd+C, Cmd+M, Ctrl+Cmd+F...
/// would otherwise be the menu's before the page sees them), so each reaches the sandbox Mac. Quit stays a menu click.
fn build_capture_menu(app: &AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{MenuBuilder, MenuItemBuilder, SubmenuBuilder};
    let quit = MenuItemBuilder::with_id("quit", "Quit coool").build(app)?;
    let app_menu = SubmenuBuilder::new(app, "coool").about(None).separator().item(&quit).build()?;
    MenuBuilder::new(app).items(&[&app_menu]).build()
}

/// The Mac panel takes every key (`on`) or gives them back: swaps the app menu for one without key equivalents and back.
#[tauri::command(async)]
fn mac_capture(app: AppHandle, on: bool) -> Result<(), String> {
    let menu = if on { build_capture_menu(&app) } else { build_menu(&app) }.map_err(|e| e.to_string())?;
    app.set_menu(menu).map(|_| ()).map_err(|e| e.to_string())
}

/// Cmd+Q / the Quit menu item: ask first when PTYs or chats are running.
fn request_quit(app: &AppHandle) {
    let core = app.state::<Arc<Core>>();
    let running = core.running_quick();
    if running > 0 && !core.allow_exit.load(Ordering::SeqCst) && core.confirm_quit.load(Ordering::Relaxed) {
        let _ = app.emit("confirm-quit", running);
    } else {
        core.allow_exit.store(true, Ordering::SeqCst);
        app.exit(0);
    }
}

/// The menu bar item's Stop all chats: every chat and terminal session, hosted ones too.
fn stop_all_from_menubar(app: &AppHandle) {
    // Off the main thread: stopping waits for the CLIs and the chat host (the menu would freeze the app meanwhile).
    let core = app.state::<Arc<Core>>().inner().clone();
    thread::spawn(move || {
        Hub::kill_all_in(&core.hub);
        core.kick();
    });
}

/// The menu bar item's Quit coool: as ⌘Q, with the window brought forward first when it is going to ask.
fn quit_from_menubar(app: &AppHandle) {
    let core = app.state::<Arc<Core>>();
    if core.running_quick() > 0 && !core.allow_exit.load(Ordering::SeqCst) && core.confirm_quit.load(Ordering::Relaxed) {
        notify::open_from_menubar(None);
    }
    request_quit(app);
}

fn expand_tilde(p: &str) -> String {
    let p = p.trim();
    if let Some(rest) = p.strip_prefix('~')
        && let Some(h) = dirs::home_dir()
    {
        return format!("{}{rest}", h.to_string_lossy());
    }
    p.to_string()
}

/// `coool --coool-device-mcp`: the stdio MCP server a chat's CLI runs; it relays to the running app (device/mcp.rs).
pub fn device_mcp_proxy() -> i32 {
    device::mcp::proxy()
}

pub const MOVIE_STILL_FLAG: &str = "--coool-movie-still";

/// `coool --coool-movie-still <movie> <jpeg>`: one frame for the phone, in a process the app can kill (remote/shots.rs).
pub fn movie_still(args: &[String]) -> i32 {
    remote::movie_still(args)
}

/// `coool --coool-ladder-mcp`: a chat's `coool-ladder` MCP server process, relaying to the app (ladder.rs).
pub fn ladder_mcp_proxy() -> i32 {
    ladder::proxy()
}

pub const LADDER_MCP_FLAG: &str = ladder::PROXY_FLAG;

/// `coool --coool-davids-mcp`: a chat's `davids` MCP server process (its 3D panel's tools), relaying to the app
/// (view3d/mcp.rs).
pub fn davids_mcp_proxy() -> i32 {
    view3d::mcp::proxy()
}

pub const DAVIDS_MCP_FLAG: &str = view3d::mcp::PROXY_FLAG;

/// `coool --coool-lane-wall <read-only|workspace-write> <dir> [--] <command…>`: runs a Ladder lane (OpenCode) inside
/// the macOS sandbox with coool's profile (lanewall.rs). Returns only on failure.
pub fn lane_wall(args: &[String]) -> i32 {
    lanewall::run(args)
}

pub const LANE_WALL_FLAG: &str = lanewall::FLAG;

/// `coool --coool-command-wall <dir> -- /bin/sh -c <command>`: one command of an OpenCode build
/// chat's `run` tool inside the command wall (lanewall.rs `command_plan`; APP_SPEC "Ladder 3.8"). Waits for it.
pub fn command_wall(args: &[String]) -> i32 {
    lanewall::run_command(args)
}

pub const COMMAND_WALL_FLAG: &str = lanewall::COMMAND_FLAG;

/// `coool --coool-agy-login`: the person's "Sign in to Antigravity for coool", in the terminal coool opened for it:
/// agy's own sign-in inside its wall, into coool's own login folder (lanewall.rs `run_login`; APP_SPEC "Ladder 3.15").
pub fn agy_login() -> i32 {
    lanewall::run_login()
}

pub const AGY_LOGIN_FLAG: &str = lanewall::LOGIN_FLAG;

/// `coool --coool-chat-host <dir>`: the chat host, which owns the CLIs of chats so they outlive the app (APP_SPEC
/// "Chats that outlive the app"; chathost.rs starts it).
/// `version`: the version of the app that started it (its bundle's), else this build's.
pub fn chat_host(dir: &std::path::Path, version: Option<&str>) -> i32 {
    set_wall_program();
    coool_core::chat::host::run(dir, version.unwrap_or(env!("CARGO_PKG_VERSION")))
}

/// Gives core this executable as the wall an ACP chat's CLI runs inside (`<coool> --coool-lane-wall …`), the same
/// wrapper the lane helpers start (ladder/lanehelper.rs).
fn set_wall_program() {
    if let Ok(exe) = std::env::current_exe() {
        coool_core::chat::set_wall_program(exe);
    }
}

pub const CHAT_HOST_FLAG: &str = coool_core::chat::host::FLAG;

/// `coool --coool-api-key <id>`: a Claude Platform chat's `apiKeyHelper` (APP_SPEC "Claude Platform"): prints key
/// `id` from the Keychain for the CLI that runs it.
pub fn api_key_helper(id: Option<&str>) -> i32 {
    coool_core::platform::helper_main(id)
}

pub const API_KEY_HELPER_FLAG: &str = coool_core::platform::HELPER_FLAG;

/// `coool --coool-pilot-eval <file>`: a pilot decision log's summary (device/pilot/dataset.rs).
pub fn pilot_eval_report(file: &std::path::Path) -> String {
    device::pilot::dataset::report(file)
}

/// `coool --coool-device-serve <dir>`: the device MCP server without the UI, for scripted tests (device/mod.rs).
pub fn device_serve_headless(dir: &std::path::Path) -> i32 {
    device::Devices::serve_headless(dir)
}

pub const DEVICE_MCP_FLAG: &str = device::mcp::PROXY_FLAG;

/// `coool --coool-update-selftest [version]` (debug builds only): the in-app update without the UI (update.rs).
#[cfg(debug_assertions)]
pub fn update_selftest(args: &[String]) -> i32 {
    update::selftest_cli(args)
}

/// The runtime Tauri runs commands on. Most of coool's commands do blocking work (locks, files, git, the chat host)
/// on its workers; with Tauri's default of one worker per core, a handful of slow ones (a long session's changes, a
/// chat host or CLI that doesn't answer) could take every worker and leave all other calls, sending a message
/// included, waiting behind them. Many workers keep one part's slowness its own.
fn command_runtime() {
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(COMMAND_WORKERS).thread_name("coool-command").enable_all().build();
    match rt {
        Ok(rt) => {
            tauri::async_runtime::set(rt.handle().clone());
            // It lives as long as the app.
            std::mem::forget(rt);
        }
        Err(e) => eprintln!("coool: the command runtime didn't start ({e}); using Tauri's default"),
    }
}

const COMMAND_WORKERS: usize = 64;

pub fn run() {
    // A Finder-launched app gets a minimal PATH; adopt the login shell's so
    // `claude` / `codex` resolve. Must happen before any thread starts.
    perf::boot_mark("run");
    env::adopt_login_path();
    perf::boot_mark("path");
    command_runtime();
    set_wall_program();

    let selftest = selftest::SelfTest::from_env();
    // How the last run ended, a safe start or not, this run's "running" marker and the panic hook (life.rs).
    let life = life::begin(selftest.as_ref());
    let quiet = selftest.as_ref().is_some_and(|t| t.quiet_window());
    let prefs = settings::load(selftest.as_ref());
    device::pilot::dataset::set_enabled(prefs.pilot_log);
    let mut ins = Insights::new();
    ins.set_enabled(prefs.insights);
    let window = Duration::from_secs(24 * 3600);
    // A self-test parses into a cache of its own (so `perf-boot` can time a cold and a warm start), never coool's real one.
    let mut hub = match &selftest {
        Some(t) => Hub::with_cache(window, Some(t.dir().join(".coool-cache"))),
        None => Hub::new(window),
    };
    if let Some(t) = &selftest {
        // Test chats are not the person's: remembered only inside the throwaway
        // folder (so the test still sees them), and Codex threads carry a test name.
        hub.set_own_sessions_file(Some(t.own_sessions_path()));
        hub.set_client_name(coool_core::origin::TEST_CLIENT_NAME);
        // Ladder's plugin folder (APP_SPEC "Ladder") goes in the run's own folder too.
        hub.set_ladder_root(Some(t.dir().join(".coool-ladder")));
    }
    // coool's own record of its OpenCode chats (APP_SPEC "Ladder 3.9"): what lists them and reopens them. The chat
    // host is handed the same folder with each start. A self-test keeps its own.
    match &selftest {
        Some(t) => coool_core::chat::acp_store::set_root(t.acp_store_path()),
        None => {
            if let Some(d) = dirs::data_dir() {
                coool_core::chat::acp_store::set_root(d.join("coool").join("acp-chats"));
                // The discovery walk's listings between runs (an ACP chat's rewind; the walls set the same).
                coool_core::chat::walls::set_walk_cache(Some(d.join("coool").join("walk-cache")));
                // Antigravity's chat state folders (APP_SPEC "Ladder 3.15"): those no record names go, the recorded
                // ones lose any copy of coool's sign-in; a running chat's (its lease held) is left alone.
                let records = d.join("coool").join("acp-chats");
                std::thread::spawn(move || {
                    if let Some(home) = coool_core::agyhome::account_home() {
                        let ids: std::collections::HashSet<String> = coool_core::chat::acp_store::list(&records).into_iter().map(|r| r.agy_state).filter(|i| !i.is_empty()).collect();
                        coool_core::agyhome::reconcile(&home, &ids);
                    }
                });
            }
        }
    }
    // Lanes' temp folders their runs left (crashed, killed): gone, never one a live run holds.
    std::thread::spawn(lanewall::sweep_lanes);
    let usage = UsageMonitor::new();
    // Self-test runs stay off the person's accounts: free file reads only.
    // Probes send no prompt and spend no model usage; the self-test turns them on only when asked.
    let probes = selftest.is_none() || std::env::var_os("COOOL_SELFTEST_PROBES").is_some();
    // A safe start holds them back until "Start normally".
    usage.set_probes(probes && !life.is_safe());
    // The lid hold: the real helper and readings, or (a self-test with `COOOL_LID_DRYRUN=1`, debug builds only) the
    // real helper code in its dry-run mode inside the test's folder, with readings the test sets.
    let lid_fake = match &selftest {
        Some(t) if cfg!(debug_assertions) && std::env::var("COOOL_LID_DRYRUN").is_ok_and(|v| v == "1") => {
            let fake = lid::sensors::Fake::default();
            *fake.0.lock().unwrap() = lid::Reading { on_battery: Some(false), battery_pct: Some(100), thermal: Some(motion::Thermal::Nominal), lid_closed: Some(false), lid_sleeps: Some(true), sleep_disabled: Some(false) };
            Some((fake, lid::helper::DryRun::new(t.dir().join(".coool-lid-helper"))))
        }
        _ => None,
    };
    let lid_dir = match &selftest {
        Some(t) => Some(t.dir().join(".coool-lid")),
        None => dirs::config_dir().map(|d| d.join("coool")),
    };
    let lid_parts: (Box<dyn lid::Helper>, Box<dyn lid::Sensors>) = match &lid_fake {
        Some((fake, dry)) => (Box::new(lid::helper::Socket::dry(dry.clone())), Box::new(fake.clone())),
        None => (Box::new(lid::helper::Socket::real(dirs::config_dir().map(|d| d.join("coool")).unwrap_or_else(std::env::temp_dir))), Box::new(lid::sensors::System)),
    };
    let lid = lid::Lid::new(lid_parts.0, lid_parts.1, lid_dir, prefs.lid.clone(), lid::now_ms());
    let changes_dir = changes::state_dir(selftest.as_ref());
    // History (history.rs): the index in coool's data folder (a self-test's in its own), and the sessions opened from it.
    let history_state = Arc::new(match &selftest {
        Some(t) => history::HistoryState::new(Some(t.dir().join(".coool-history")), Some(t.own_sessions_path())),
        None => history::HistoryState::new(history::HistoryState::default_dir(), coool_core::origin::OwnSessions::default_path()),
    });
    hub.set_pinned(&history_state.pins_for_hub());
    let core = Arc::new(Core {
        hub: coool_core::hublock::HubMutex::new(hub),
        published: Mutex::new(Published::new()),
        pump_waker: Waker::new(),
        emit_order: Mutex::new(()),
        streams: Mutex::new(HashMap::new()),
        chats: Mutex::new(HashMap::new()),
        insights: Mutex::new(ins),
        // A self-test keeps its keys' names in its throwaway folder (and, in a debug build, its one test key in env).
        platform: Mutex::new(coool_core::platform::Store::load(&match &selftest {
            Some(t) => t.dir().join(".coool-platform.json"),
            None => dirs::config_dir().map(|d| d.join("coool")).unwrap_or_else(std::env::temp_dir).join("platform.json"),
        })),
        reads: Mutex::new(explain::Reads::default()),
        // A self-test keeps its names in its throwaway folder, never in the person's file.
        titles: Mutex::new(coool_core::titles::Titles::at(match &selftest {
            Some(t) => Some(t.titles_path()),
            None => coool_core::titles::Titles::default_path(),
        })),
        usage,
        allow_exit: AtomicBool::new(false),
        waker: Waker::new(),
        selftest,
        show_automation: AtomicBool::new(prefs.show_automation),
        confirm_quit: AtomicBool::new(prefs.confirm_quit),
        keep_chats: AtomicBool::new(prefs.keep_chats),
        limit_auto: AtomicBool::new(prefs.limit_resume == "auto"),
        hosts: chathost::Hosts::default(),
        power: Mutex::new(power::Keeper::new(power::system(), prefs.prevent_sleep)),
        lid: Mutex::new(lid),
        lid_fake,
        notifier: notify::Notifier::new(prefs.notify.clone()),
        trace: trace::Trace::from_env(),
        previews: artifact::Previews::default(),
        media: media::Media::default(),
        browsers: browser::Browsers::default(),
        contexts: Mutex::default(),
        ladder: Arc::default(),
        changes: coool_core::changes::Changes::new(changes_dir),
    });

    perf::boot_mark("core");
    // OpenCode Go's limits are always read, but never in a self-test (it would read the person's own OpenCode key).
    if core.selftest.is_some() {
        core.ladder.forbid_opencode_limits();
        core.ladder.forbid_auto_usage();
    }
    // Capability probes run by themselves once per CLI version, never in a self-test.
    core.ladder.set_auto_probe(core.selftest.is_none() && !life.is_safe());
    {
        let c = core.clone();
        life.later(move || {
            c.usage.set_probes(probes);
            c.ladder.set_auto_probe(c.selftest.is_none());
        });
    }
    let devices = Arc::new(device::Devices::default());

    // A self-test gets a web data store of its own, and a window that must not take the person's focus
    // (`COOOL_SELFTEST_WINDOW`, `COOOL_SELFTEST_OFFSCREEN`, see selftest.rs) is never the active app, from launch on.
    #[allow(unused_mut)]
    let mut context = tauri::generate_context!();
    if let Some(t) = &core.selftest {
        t.adjust_config(context.config_mut());
    }
    if quiet || life.background() {
        for w in context.config_mut().app.windows.iter_mut() {
            w.focus = false;
        }
    }
    // Notification clicks (notify.rs): the delegate goes in before the app finishes launching, so a click that
    // launched coool is still delivered (kept until the page takes it).
    notify::install_delegate();
    // A self-test makes no sound unless asked (`COOOL_SELFTEST_SOUNDS=1`, the bundled sound check).
    core.notifier.set_muted(core.selftest.is_some() && std::env::var("COOOL_SELFTEST_SOUNDS").map_or(true, |v| v != "1"));
    let builder = tauri::Builder::default();
    #[cfg(target_os = "macos")]
    let builder = builder.activate_ignoring_other_apps(!quiet && !life.background());
    // A page whose web process ended is recorded and reloaded (life.rs).
    #[cfg(target_os = "macos")]
    let builder = builder.on_web_content_process_terminate(|w| life::web_process_ended(w));
    #[allow(unused_mut)]
    let mut app = builder
        .plugin(tauri_plugin_dialog::init())
        // No click-to-open script: it would run in the in-app browser's pages too, swallowing every `target=_blank`
        // link click (its IPC call is refused there). The app's own links open through its handlers.
        .plugin(tauri_plugin_opener::Builder::new().open_js_links_on_click(false).build())
        .register_uri_scheme_protocol(artifact::SCHEME, |ctx, req| artifact::serve(&ctx.app_handle().state::<Arc<Core>>().previews, &req))
        // Media of a chat (media.rs): read on a thread of its own, in ranges, so a long video streams.
        .register_asynchronous_uri_scheme_protocol(media::SCHEME, |ctx, req, responder| {
            let core = ctx.app_handle().state::<Arc<Core>>().inner().clone();
            let label = ctx.webview_label().to_string();
            std::thread::spawn(move || responder.respond(media::serve(&core, &label, &req)));
        })
        .manage(core.clone())
        .manage(history_state.clone())
        .manage(devices.clone())
        .manage(Arc::new(view3d::Engines::default()))
        .manage(chatctx::ContextState::default())
        .manage(Arc::new(voice::Voice::new()))
        .manage(Arc::new(update::Updater::new(core.selftest.is_some())))
        .invoke_handler(tauri::generate_handler![
            life::life_status,
            chathost::cut::chats_cut,
            life::life_details,
            life::life_dismiss,
            life::life_start_normally,
            life::life_beat,
            life::life_selftest_info,
            attach::attach_paths,
            attach::attach_bytes,
            attach::attach_image,
            attach::attach_preview,
            attach::attach_reveal,
            media::media_grant,
            media::media_reveal,
            media::media_copy,
            list_sessions,
            spawn_session,
            resume_session,
            pty_write,
            pty_resize,
            pty_replay,
            send_prompt,
            stop_session,
            stop_shell,
            shells_focus,
            start_chat,
            chat_send,
            chat_interrupt,
            chat_limit,
            chat_steer,
            chat_steer_cancel,
            chat_set_model,
            chat_set_effort,
            chat_set_permission_mode,
            chat_respond_permission,
            chat_respond_question,
            chat_stop,
            chat_restart,
            chat_replay,
            open_in_terminal,
            insights_status,
            platform_status,
            platform_add_key,
            platform_rename_key,
            platform_remove_key,
            platform_set_folder,
            platform_default,
            insights_set_key,
            insights_clear_key,
            insights_set_enabled,
            explain_request,
            rename_session,
            set_show_automation,
            pilot_log_status,
            pilot_log_set_enabled,
            pilot_log_reveal,
            pilot_log_delete,
            usage_refresh,
            usage_reset_codex,
            pick_folder,
            environment,
            git_trail,
            context_map,
            changes::changes_load,
            changes::changes_undo,
            rewind::checkpoints_state,
            rewind::rewind_plan,
            rewind::rewind_apply,
            rewind::rewind_undo,
            changes::changes_keep,
            changes::changes_told,
            changes::changes_commit,
            changes::changes_preview,
            changes::changes_open,
            pr::pr_state,
            pr::pr_push,
            pr::pr_draft,
            pr::pr_create,
            pr::pr_watch,
            pr::pr_unwatch,
            chatctx::chat_context,
            chatctx::chat_context_read,
            chatctx::chat_context_save,
            chatctx::chat_context_create,
            chatctx::chat_context_trash,
            chatctx::chat_context_reveal,
            running_count,
            quit_counts,
            stop_all_chats,
            quit_app,
            prefs_get,
            prefs_set,
            power_status,
            lid_status,
            lid_install,
            lid_remove,
            lid_restore,
            lid_simulate,
            lid_helper_log,
            notify_permission,
            notify_request,
            notify_test,
            notify_take,
            notify_sounds,
            notify_sound_preview,
            voice::voice_status,
            voice::voice_permission,
            voice::voice_permission_request,
            voice::voice_open_privacy,
            voice::voice_devices,
            voice::voice_start,
            voice::voice_stop,
            voice::voice_cancel,
            voice::voice_keys,
            voice::voice_preload,
            voice::voice_models,
            voice::voice_model_download,
            voice::voice_model_pause,
            voice::voice_model_cancel,
            voice::voice_model_delete,
            voice::voice_model_check,
            voice::voice_memory_read,
            voice::voice_memory_write,
            voice::voice_memory_clear,
            voice::voice_reveal,
            voice::voice_project_words,
            voice::voice_spell,
            voice::voice_polish,
            voice::voice_selftest_inject,
            voice::voice_selftest_keys,
            voice::voice_selftest_counters,
            voice::voice_selftest_transcribe,
            voice::voice_selftest_env,
            login_status,
            login_set,
            apps_installed,
            open_path,
            open_system_settings,
            onboarding_seen,
            onboarding_set_seen,
            cli_status,
            connections,
            open_config_file,
            worktrees_list,
            worktree_remove,
            folders::folders_index,
            folders::folders_list,
            folders::folders_complete,
            folders::folders_summary,
            folders::folders_create,
            folders::worktree_create,
            projectbook::project_book,
            projectbook::project_decision_save,
            projectbook::project_decision_retire,
            projectbook::project_land_now,
            projectbook::project_land_remove,
            projectbook::project_rule_retire,
            projectfile::project_file_status,
            projectfile::project_file_approve,
            projectfile::project_file_revoke,
            projectfile::worktree_prepare,
            projectfile::worktree_clean,
            storage_status,
            storage_clear,
            history::history_query,
            history::history_status,
            history::history_open,
            history::history_earlier,
            moved::thread_list,
            moved::thread_add,
            moved::thread_notes,
            moved::thread_words,
            history::history_folder,
            history::history_make_folder,
            sim_erase,
            selftest::selftest_config,
            selftest::selftest_log,
            selftest::selftest_chat_launch,
            selftest::selftest_ladder,
            selftest::selftest_keepalive,
            selftest::selftest_shot,
            selftest::film::selftest_film,
            selftest::selftest_window,
            selftest::selftest_perf_stats,
            selftest::selftest_menubar,
            selftest::selftest_request_quit,
            trace::trace_sessions,
            motion::motion_hints,
            ladder::ladder_status,
            ladder::ladder_refresh,
            ladder::agy_signed_in,
            ladder::agy_sign_in,
            ladder::ladder_usage_opened,
            ladder::lanehelper::lane_helpers,
            ladder::lanehelper::lane_helper_log,
            ladder::lanehelper::lane_helper_stop,
            ladder::ladder_caps,
            ladder::ladder_caps_set,
            ladder::ladder_caps_test,
            glass::glass_set,
            artifact::artifact_status,
            artifact::artifact_window,
            artifact::selftest_artifact,
            browser::browser_open,
            design::design_list,
            design::design_open,
            design::design_apply,
            design::design_preview,
            design::design_undo,
            design::design_redo,
            design::design_measure,
            design::design_check,
            design::design_sync,
            design::design_unsync,
            design::design_asset,
            design::design_import_image,
            design::design_export,
            design::design_render_done,
            design::design_reveal,
            design::design_fonts,
            view3d::view3d_open,
            view3d::view3d_close,
            view3d::view3d_state,
            view3d::view3d_restart,
            view3d::view3d_stop,
            view3d::view3d_reveal,
            view3d::view3d_open_blender,
            view3d::webview::view3d_view_open,
            view3d::webview::view3d_view_bounds,
            view3d::webview::view3d_view_navigate,
            view3d::webview::view3d_view_close,
            view3d::webview::view3d_view_messages,
            browser::browser_bounds,
            browser::browser_navigate,
            browser::browser_go,
            browser::browser_poll,
            browser::browser_close,
            browser::browser_open_external,
            device::sim_devices,
            device::sim_ensure_device,
            device::sim_boot,
            device::sim_shutdown,
            device::sim_attach,
            device::sim_detach,
            device::sim_input,
            device::sim_bind,
            device::vm::mac_status,
            device::vm::mac_install,
            device::vm::mac_install_decline,
            device::vm::mac_delete,
            device::vm::mac_boot,
            device::vm::mac_shutdown,
            device::vm::mac_attach,
            device::vm::mac_detach,
            device::vm::mac_input,
            mac_capture,
            edit_undo,
            edit_redo,
            device::vm::mac_bind,
            device::vm::mac_network,
            device::gate::device_grants,
            device::gate::device_grants_revoke,
            device::web::browser_agent_sync,
            device::web::browser_presence_end,
            device::presence_motion,
            selftest::selftest_probe_server,
            selftest::selftest_probe_result,
            selftest::selftest_resize,
            selftest::selftest_webview,
            selftest::selftest_popups,
            selftest::selftest_browser_eval,
            selftest::selftest_page_cursors,
            selftest::selftest_browser_tool,
            selftest::selftest_page_marks,
            selftest::selftest_previews,
            selftest::selftest_preview_eval,
            selftest::selftest_close_preview,
            selftest::selftest_local_ipc,
            selftest::selftest_click,
            selftest::selftest_drag,
            selftest::selftest_native,
            selftest::drag::selftest_native_drag,
            selftest::selftest_sim_delete,
            selftest::selftest_mac_install_requests,
            selftest::selftest_sim_screen,
            selftest::selftest_pilot_log,
            selftest::selftest_mac,
            selftest::selftest_mac_screen,
            selftest::selftest_pilot,
            selftest::selftest_vm,
            selftest::selftest_mac_tool,
            selftest::selftest_vm_helper,
            selftest::selftest_device_tool,
            selftest::selftest_view3d,
            selftest::selftest_notify,
            selftest::selftest_notify_click,
            selftest::selftest_notify_post,
            update::update_status,
            update::update_check,
            update::update_set_auto,
            update::update_install,
            update::update_cli_now,
            update::update_restart,
            update::update_launch_skip,
            update::update_welcome,
            // coool Remote (remote.rs)
            remote::remote_status,
            remote::remote_set_enabled,
            remote::remote_pair_start,
            remote::remote_pair_confirm,
            remote::remote_pair_cancel,
            remote::remote_remove_device,
            remote::remote_always_confirm,
            remote::remote_always_remove,
            remote::remote_always_refuse,
            remote::remote_set_defaults,
            remote::remote_set_need_notes,
            remote::remote_voice_run,
            remote::remote_voice_done,
            remote::remote_selftest_read,
            remote::remote_selftest_write,
        ])
        .setup(move |app| {
            perf::boot_mark("setup");
            app.set_menu(build_menu(app.handle())?)?;
            let handle = app.handle().clone();
            let c = app.state::<Arc<Core>>().inner().clone();
            // The dev server serves the app itself in `tauri dev`: never a page for the in-app browser.
            c.browsers.set_app_origin(if tauri::is_dev() { app.config().build.dev_url.as_ref() } else { None });
            if let Some(t) = &c.selftest {
                t.prepare_window(&handle);
            }
            notify::attach(&handle, quiet);
            // The iPhone panel's devices and the `coool-device` MCP server each chat coool starts gets.
            let devices = app.state::<Arc<device::Devices>>().inner().clone();
            match &c.selftest {
                // A device and helper of the test's own: never the person's "coool iPhone" or their helper binary.
                Some(t) => {
                    device::simctl::set_only_device(selftest::SIM_NAME);
                    device::vm::stub_install();
                    devices.init_in(&handle, Some(t.dir().join(".coool-device")));
                }
                None => devices.init(&handle),
            }
            // The device gate asks through the chats' own permission requests.
            devices.gate.set_asker(Box::new(ChatAsker(Arc::downgrade(&c))));
            if let Some(ms) = std::env::var("COOOL_GATE_TIMEOUT_MS").ok().and_then(|v| v.parse::<u64>().ok()).filter(|_| c.selftest.is_some()) {
                devices.gate.set_timeout(std::time::Duration::from_millis(ms));
            }
            let d = devices.clone();
            // Ladder's tools (budget, can, spawn) on their own socket, beside the device server.
            let ladder_dir = match &c.selftest {
                Some(t) => Some(t.dir().join(".coool-ladder-mcp")),
                None => handle.path().app_local_data_dir().ok(),
            };
            // The project file's approvals, run records and logs (projectfile.rs): coool's own data folder.
            if let Some(dir) = match &c.selftest {
                Some(t) => Some(t.dir().join(".coool-projectfile")),
                None => handle.path().app_local_data_dir().ok(),
            } {
                projectfile::set_dir(dir.clone());
                moved::start(&c, handle.state::<Arc<history::HistoryState>>().inner().clone(), &dir);
                projectbook::start(&c, dir);
            }
            // The approvals' HMAC key: coool's Keychain item, or for the self-test a file in its own folder.
            if let Some(t) = &c.selftest {
                projectfile::use_key_file(t.dir().join(".coool-projectfile-key"));
            }
            if let Some(dir) = ladder_dir
                && let Err(e) = ladder::start(&c, &handle, &dir)
            {
                eprintln!("coool: ladder MCP server not started: {e}");
            }
            let lad = c.ladder.clone();
            // The 3D panel's engines (view3d/) and the `davids` server for chats, on its own socket too.
            let engines = app.state::<Arc<view3d::Engines>>().inner().clone();
            // Self-test only: shorter idle and start times.
            let ms = |k: &str| std::env::var(k).ok().and_then(|v| v.parse().ok()).filter(|_| c.selftest.is_some()).map(std::time::Duration::from_millis);
            engines.init(&handle, ms("COOOL_VIEW3D_IDLE_MS"), ms("COOOL_VIEW3D_START_MS"));
            // Self-test only (the stand-in engine lives outside the wall's reach): no wall for this run.
            if c.selftest.is_some() && std::env::var_os(view3d::wall::OFF_ENV).is_some() {
                view3d::wall::set_off(true);
            }
            // The `davids` socket is bound when the first chat gets the server (view3d::mcp::ensure), not here.
            let davids_dir = match &c.selftest {
                Some(t) => Some(t.dir().join(".coool-davids-mcp")),
                None => handle.path().app_local_data_dir().ok(),
            };
            if let Some(dir) = davids_dir {
                view3d::mcp::set_dir(&engines, dir);
            }
            // The 3D judge never asks: it reads through the person's `claude` CLI (the insights key as a fallback) and keeps its record in coool's data folder.
            engines.judge.set_host(Box::new(JudgeHost { core: Arc::downgrade(&c), app: handle.clone() }));
            let eng = engines.clone();
            c.hub.lock().unwrap().set_chat_mcp(Some(Box::new(move |id, opts| {
                d.mcp.helper_of(id, opts.ladder.as_ref().and_then(|l| l.helper).map(|h| h.parent));
                d.mcp.server_for(id, coool_core::ladder::devices_of(opts.ladder.as_ref(), id), &opts.cwd, opts.provider).into_iter().chain(lad.server_for(id, opts)).chain(eng.mcp.server_for(&eng, id, &opts.cwd)).collect()
            })));
            // Chats a chat host kept running while coool was closed (or across an update): taken in again.
            chathost::init(&handle, &c);
            // Voice (APP_SPEC "Voice"): its folder (the self-test's own during a run) and the Fn key watcher; coool
            // Remote (docs/REMOTE.md): off unless the person turned it on. Both started below.
            // A safe start (life.rs) holds back voice, Remote and the history index until "Start normally".
            let life = life::get().expect("life::begin ran");
            {
                let (h, c) = (handle.clone(), c.clone());
                let hist = app.state::<Arc<history::HistoryState>>().inner().clone();
                life.later(move || {
                    voice::init(&h, c.selftest.as_ref().map(|t| t.dir()));
                    remote::init(&h, &c);
                    hist.spawn();
                });
            }
            spawn_refresher(handle.clone(), c.clone());
            life::spawn_watchdog(handle.clone(), c.clone());
            // Updates of coool and the CLIs, before any chat starts (update/mod.rs).
            update::spawn_launch(handle.clone());
            motion::spawn_watch(handle.clone());
            // The menu bar item (menubar/): a self-test makes one only for its menubar scenarios, and never draws it.
            menubar::init(&handle, settings::load(c.selftest.as_ref()).menubar, c.selftest.is_some(), c.selftest.as_ref().is_none_or(|t| t.wants_menubar()));
            rewind::start(c.clone(), devices.clone());
            spawn_pump(handle, c);
            perf::boot_mark("setup-done");
            Ok(())
        })
        .on_menu_event(|app, ev| {
            if ev.id() == "quit" {
                request_quit(app);
            } else if ev.id() == "undo" {
                let _ = app.emit_to("main", "menu-undo", ());
            } else if ev.id() == "redo" {
                let _ = app.emit_to("main", "menu-redo", ());
            }
        })
        // A file dragged over a panel's own page (the browser, the 3D view: child webviews, which get the drag instead
        // of the app's page) goes to the app's page as `panel-drag`, with the panel's centre in the window as the
        // point, so the drop attaches to the chat that panel belongs to (lib/attach.ts). The panel's page never gets
        // the file.
        .on_webview_event(|webview, ev| {
            if webview.label() == "main" {
                return;
            }
            let tauri::WebviewEvent::DragDrop(ev) = ev else { return };
            let (kind, paths): (&str, Vec<String>) = match ev {
                tauri::DragDropEvent::Enter { paths, .. } => ("enter", paths.iter().map(|p| p.to_string_lossy().into_owned()).collect()),
                tauri::DragDropEvent::Over { .. } => ("over", Vec::new()),
                tauri::DragDropEvent::Drop { paths, .. } => ("drop", paths.iter().map(|p| p.to_string_lossy().into_owned()).collect()),
                tauri::DragDropEvent::Leave => ("leave", Vec::new()),
                _ => return,
            };
            let scale = webview.window().scale_factor().unwrap_or(1.0).max(0.1);
            let (Ok(pos), Ok(size)) = (webview.position(), webview.size()) else { return };
            let x = (pos.x as f64 + size.width as f64 / 2.0) / scale;
            let y = (pos.y as f64 + size.height as f64 / 2.0) / scale;
            let _ = webview.app_handle().emit_to("main", "panel-drag", serde_json::json!({ "type": kind, "paths": paths, "x": x, "y": y }));
        })
        .on_window_event(|win, ev| {
            if let WindowEvent::Focused(f) = ev {
                win.state::<Arc<Core>>().usage.set_active(*f);
                if win.label() == "main" {
                    win.state::<Arc<Core>>().notifier.set_focused(*f);
                    if let Some(l) = life::get() {
                        l.set_focus(*f);
                    }
                }
            }
            // The rest is the main window's: pop-ups of the in-app browser (browser.rs) and artifact previews close freely.
            if win.label() != "main" {
                return;
            }
            if let WindowEvent::Destroyed = ev {
                browser::close_all_popups(win.app_handle());
                artifact::close_previews(win.app_handle());
            }
            if let WindowEvent::CloseRequested { api, .. } = ev {
                let core = win.state::<Arc<Core>>();
                let running = core.running_quick();
                if !core.allow_exit.load(Ordering::SeqCst) && running > 0 && core.confirm_quit.load(Ordering::Relaxed) {
                    api.prevent_close();
                    let _ = win.emit("confirm-quit", running);
                }
            }
        })
        .build(context)
        .expect("error while building coool");
    #[cfg(target_os = "macos")]
    if quiet {
        app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    }
    perf::boot_mark("built");

    app.run(move |handle, ev| match ev {
        RunEvent::ExitRequested { code, api, .. } => {
            let core = handle.state::<Arc<Core>>();
            let running = core.running_quick();
            if code.is_none() && !core.allow_exit.load(Ordering::SeqCst) && running > 0 && core.confirm_quit.load(Ordering::Relaxed) {
                api.prevent_exit();
                let _ = handle.emit("confirm-quit", running);
            } else if let Some(l) = life::get() {
                l.quit_requested();
            }
        }
        RunEvent::Exit => {
            // The clean end, first: the "running" marker goes, so the chat host never reopens a quit (life.rs).
            if let Some(l) = life::get() {
                l.quit();
            }
            menubar::shutdown();
            projectbook::stop_all();
            chathost::stop_for_quit(&core);
            // An update installed while coool ran goes in now, so it is what opens next time.
            update::on_exit(handle);
            let devices = handle.state::<Arc<device::Devices>>();
            device::mcp::cleanup(&devices);
            ladder::cleanup(&core);
            // The 3D engines stop with the app (they also end when coool's end of their stdin closes).
            view3d::shutdown(handle);
            view3d::mcp::cleanup(&handle.state::<Arc<view3d::Engines>>());
            handle.state::<Arc<history::HistoryState>>().save();
            devices.shutdown_all();
        }
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    /// `spawn_session` (the public terminal command) never starts OpenCode or Antigravity, whatever the arguments.
    #[test]
    fn no_terminal_session_of_an_acp_provider_through_the_command() {
        for p in [Provider::OpenCode, Provider::Antigravity] {
            assert!(terminal_launch_ok(p).is_err());
        }
        assert!(terminal_launch_ok(Provider::Claude).is_ok() && terminal_launch_ok(Provider::Codex).is_ok());
    }

    /// APP_SPEC "Ladder 3.10": `start_chat` (the page, coool Remote, a direct call) refuses Antigravity before
    /// anything runs; OpenCode starts unless `COOOL_ACP_CHATS=0`; the pickers list the same.
    #[test]
    fn the_start_chat_command_starts_opencode_never_antigravity() {
        // The switches given (`COOOL_ACP_CHATS`, `COOOL_AGY_CHATS`, a debug build), never the process environment:
        // Antigravity only in a debug build with COOOL_AGY_CHATS=1 (APP_SPEC "Ladder 3.11").
        for (acp, agy, debug) in [(None, None, true), (Some("0"), None, true), (None, Some("1"), true), (None, Some("1"), false), (Some("0"), Some("1"), true)] {
            let ok = |p: Provider| chat_launch_ok_when(p, p.enabled_by(acp, agy, debug));
            assert_eq!(ok(Provider::Antigravity).is_ok(), debug && agy == Some("1"), "{acp:?} {agy:?} {debug}");
            assert_eq!(ok(Provider::OpenCode).is_ok(), acp != Some("0"));
            assert!(ok(Provider::Claude).is_ok() && ok(Provider::Codex).is_ok());
        }
        assert_eq!(chat_launch_ok_when(Provider::Antigravity, false).unwrap_err(), "Antigravity chats are off in this build");
    }

    fn rest(pending: &[usize]) -> String {
        serde_json::to_string(&Rest { pending: pending.to_vec(), ..Rest::default() }).unwrap()
    }

    fn entry(text: &str) -> coool_core::model::Activity {
        coool_core::model::Activity::message("10:00:00".into(), coool_core::model::ActivityKind::Text, &format!("{text}\nwith a second line"), 80)
    }

    fn session(id: &str, updated_ms: u64, n: usize) -> Session {
        Session {
            provider: Provider::Claude,
            id: id.into(),
            title: String::new(),
            cwd: String::new(),
            project: String::new(),
            model: String::new(),
            pid: None,
            status: coool_core::model::Status::Idle,
            current: None,
            last_prompt: None,
            tokens: Default::default(),
            activity: Arc::new((0..n).map(|i| entry(&format!("{id} entry {i}"))).collect()),
            agents: Vec::new(),
            updated: std::time::UNIX_EPOCH + Duration::from_millis(updated_ms),
            last_event: None,
            managed: None,
            chat: None,
            models: Vec::new(),
            loaded: true,
            origin: Default::default(),
            parent: None,
            live_children: 0,
            background_tasks: false,
            waiting_for: None,
            shells: Vec::new(),
            internal: Vec::new(),
            lane: None,
            lanes: Vec::new(),
            title_facts: Default::default(),
            name: None,
        }
    }

    fn rows(r: &[(&str, &Session)]) -> Vec<(String, Session, Option<Insight>)> {
        r.iter().map(|(k, s)| (k.to_string(), (*s).clone(), None)).collect()
    }

    fn val(s: &Session) -> Value {
        serde_json::from_str(&s.to_json()).unwrap()
    }

    #[test]
    fn full_first_then_only_what_changed() {
        let mut p = Published::new();
        let before: Value = serde_json::from_str(&p.full(None)).unwrap();
        assert_eq!((before["seq"].as_u64(), before["loading"].as_bool(), before["sessions"].as_array().map(Vec::len)), (Some(0), Some(true), Some(0)));

        let (a, b) = (session("a", 1, 0), session("b", 1, 0));
        let u = p.update(rows(&[("claude:a", &a), ("codex:b", &b)]), rest(&[]), false).expect("the first payload always goes out");
        assert_eq!(u.event, "sessions");
        let v: Value = serde_json::from_str(&u.payload).unwrap();
        assert_eq!(v, json!({"seq": 1, "order": ["claude:a", "codex:b"], "sessions": [val(&a), val(&b)], "pending": [], "ptys": [], "loading": false, "chats": [], "usage": {"claude": null, "codex": null}, "show_automation": false}));
        assert_eq!(serde_json::from_str::<Value>(&p.full(None)).unwrap(), v, "list_sessions returns the same");

        assert!(p.update(rows(&[("claude:a", &a), ("codex:b", &b)]), rest(&[]), false).is_none(), "nothing changed");

        // A small session that changed: whole, in `upsert`.
        let a2 = session("a", 2, 0);
        let u = p.update(rows(&[("claude:a", &a2), ("codex:b", &b)]), rest(&[]), true).unwrap();
        let v: Value = serde_json::from_str(&u.payload).unwrap();
        assert_eq!((u.event, &v["seq"], &v["base"], &v["upsert"], &v["patch"], &v["order"]), ("sessions-delta", &json!(2), &json!(1), &json!({"claude:a": val(&a2)}), &json!({}), &json!(["claude:a", "codex:b"])));
        assert_eq!(v["trace"]["seq"], json!(2));
        assert_eq!(u.changed, vec!["claude:a".to_string()]);

        // Reordered, one gone, other fields changed: no session data, just the new order.
        let u = p.update(rows(&[("codex:b", &b)]), rest(&[3]), false).unwrap();
        let v: Value = serde_json::from_str(&u.payload).unwrap();
        assert_eq!((&v["base"], &v["upsert"], &v["patch"], &v["order"], &v["pending"]), (&json!(2), &json!({}), &json!({}), &json!(["codex:b"]), &json!([3])));
    }

    #[test]
    fn a_long_session_that_grew_goes_out_as_a_patch() {
        let mut p = Published::new();
        let mut a = session("a", 1, 200);
        p.update(rows(&[("claude:a", &a)]), rest(&[]), false).unwrap();
        a.updated += Duration::from_millis(1);
        Arc::make_mut(&mut a.activity).push(entry("new"));
        let u = p.update(rows(&[("claude:a", &a)]), rest(&[]), false).unwrap();
        let v: Value = serde_json::from_str(&u.payload).unwrap();
        assert_eq!(v["upsert"], json!({}));
        let pa = &v["patch"]["claude:a"];
        assert_eq!((&pa["activity"]["from"], &pa["activity"]["keep"], &pa["activity"]["tail"]), (&json!(0), &json!(200), &json!([val(&a)["activity"][200]])));
        assert!(u.payload.len() * 20 < a.to_json().len());
        // list_sessions still has the whole session.
        let full: Value = serde_json::from_str(&p.full(None)).unwrap();
        assert_eq!(full["sessions"][0], val(&a));
    }

    #[test]
    fn object_joins_fields() {
        assert_eq!(object(&[("a", "1")], r#"{"b":2}"#), r#"{"a":1,"b":2}"#);
        assert_eq!(object(&[("a", "1")], "{}"), r#"{"a":1}"#);
        assert_eq!(object(&[], r#"{"b":2}"#), r#"{"b":2}"#);
    }
}
