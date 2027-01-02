//! Provider-agnostic data model shared by every adapter and the UI.

use serde::{Serialize, Serializer};
use std::sync::Arc;
use std::time::SystemTime;

fn epoch_ms<S: Serializer>(t: &SystemTime, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_u64(t.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0))
}

/// A chat provider. Serialized as its [`Provider::label`] (`claude`, `codex`, `opencode`, `antigravity`: the same
/// words as the Ladder's [`crate::ladder::LaneCli`]). OpenCode and Antigravity chats run over ACP
/// (`crate::chat::acp`) and are behind [`Provider::enabled`] until they can launch inside coool's wall.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Claude,
    Codex,
    OpenCode,
    Antigravity,
}

/// What a provider's chats can do in coool (one row per provider: [`Provider::caps`]). Sites that can't serve a
/// provider check this and say so, instead of matching on providers one by one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ProviderCaps {
    /// coool has a chat backend for it (Claude: stream-json; Codex: app-server; the others: ACP).
    pub chat: bool,
    /// A terminal session of its CLI (`crate::pty`).
    pub terminal: bool,
    /// coool lists its past sessions from the CLI's own files (`history`, the hub's scan, insights).
    pub history: bool,
    /// A chat can be reopened by its session id.
    pub resume: bool,
    /// A message sent mid-turn reaches the running turn (otherwise it waits for the turn's end).
    pub steer: bool,
    /// A chat can be forked into a new session.
    pub fork: bool,
    /// The conversation can be rewound to an earlier message (files rewind separately, through coool's checkpoints).
    pub rewind_conversation: bool,
    /// The project's files can be rewound to before a turn (coool's checkpoints, with the chat's turns from its
    /// transcript, or for ACP chats from coool's own events while the chat is open).
    pub rewind_files: bool,
    /// A chat can be carried over to another provider with its context (handoff / carry on).
    pub handoff: bool,
    /// coool reads its plan's usage and limits (the meter, `Limit` events' reset times).
    pub limits: bool,
    /// It can lead a Ladder (budget, spawn helpers on it as full chats).
    pub ladder_lead: bool,
}

impl Provider {
    /// Every provider, in the order pickers show them. Tables keyed by provider are tested against this.
    pub const ALL: [Provider; 4] = [Provider::Claude, Provider::Codex, Provider::OpenCode, Provider::Antigravity];

    /// Its id: `claude`, `codex`, `opencode`, `antigravity` (as serialized).
    pub fn label(self) -> &'static str {
        match self {
            Provider::Claude => "claude",
            Provider::Codex => "codex",
            Provider::OpenCode => "opencode",
            Provider::Antigravity => "antigravity",
        }
    }
    /// As shown: "Claude Code", "Codex", "OpenCode", "Antigravity".
    pub fn name(self) -> &'static str {
        match self {
            Provider::Claude => "Claude Code",
            Provider::Codex => "Codex",
            Provider::OpenCode => "OpenCode",
            Provider::Antigravity => "Antigravity",
        }
    }
    /// The CLI: `claude`, `codex`, `opencode`, `agy`.
    pub fn binary(self) -> &'static str {
        match self {
            Provider::Antigravity => "agy",
            p => p.label(),
        }
    }
    pub fn parse(s: &str) -> Option<Provider> {
        Provider::ALL.into_iter().find(|p| p.label() == s)
    }
    /// The TUI's provider switch: Claude Code and Codex only (the TUI has no ACP chats).
    pub fn toggle(self) -> Self {
        match self {
            Provider::Claude => Provider::Codex,
            Provider::Codex | Provider::OpenCode | Provider::Antigravity => Provider::Claude,
        }
    }
    pub fn caps(self) -> ProviderCaps {
        match self {
            Provider::Claude | Provider::Codex => ProviderCaps {
                chat: true,
                terminal: true,
                history: true,
                resume: true,
                steer: true,
                fork: true,
                rewind_conversation: true,
                rewind_files: true,
                handoff: true,
                limits: true,
                ladder_lead: true,
            },
            // ACP: one prompt at a time (no steering), `session/load` resumes but there is no fork or rewind; coool
            // doesn't read these CLIs' session stores yet. OpenCode Go's usage is read (`crate::opencode_go`).
            Provider::OpenCode | Provider::Antigravity => ProviderCaps {
                chat: true,
                terminal: false,
                history: false,
                resume: true,
                steer: false,
                fork: false,
                rewind_conversation: false,
                rewind_files: true,
                handoff: false,
                limits: self == Provider::OpenCode,
                ladder_lead: false,
            },
        }
    }
    /// Whether chats on it may be started (pickers, settings, the session lists, the chat start, the walls' ACP and
    /// command forms). OpenCode chats (inside coool's walls, APP_SPEC "Ladder 3.10") are on in every build unless
    /// `COOOL_ACP_CHATS=0` turns them off; Antigravity chats (APP_SPEC "Ladder 3.18") unless `COOOL_AGY_CHATS=0` does.
    pub fn enabled(self) -> bool {
        self.enabled_by(std::env::var("COOOL_ACP_CHATS").ok().as_deref(), std::env::var("COOOL_AGY_CHATS").ok().as_deref())
    }
    /// [`Self::enabled`] for given switch values (`COOOL_ACP_CHATS`, `COOOL_AGY_CHATS`): what tests
    /// check, never the process environment (other tests run beside them).
    pub fn enabled_by(self, acp: Option<&str>, agy: Option<&str>) -> bool {
        match self {
            Provider::Antigravity => agy_switch(agy),
            p => p.enabled_when(acp_switch(acp)),
        }
    }
    /// [`Self::enabled`] with the ACP switch given (Antigravity: its own switch, [`agy_switch`]; off here).
    fn enabled_when(self, acp: bool) -> bool {
        match self {
            Provider::Claude | Provider::Codex => true,
            Provider::OpenCode => acp,
            Provider::Antigravity => false,
        }
    }
    /// The providers a new chat may be started on now (what pickers list: the app's `environment.chat_providers`).
    pub fn enabled_all() -> Vec<Provider> {
        Provider::ALL.into_iter().filter(|p| p.enabled()).collect()
    }
}

/// OpenCode chats are on (APP_SPEC "Ladder 3.10"), in debug and release builds alike, unless `COOOL_ACP_CHATS=0`
/// (the off switch): for a value of `COOOL_ACP_CHATS`, on unless it is `0`.
fn acp_switch(v: Option<&str>) -> bool {
    v.map(str::trim) != Some("0")
}

/// Antigravity chats are on (APP_SPEC "Ladder 3.18") unless `COOOL_AGY_CHATS=0` (the off switch), for an agy that is
/// new enough ([`agy_chats_ok`]: the pickers and the chat's wall check it).
pub fn agy_switch(v: Option<&str>) -> bool {
    v.map(str::trim) != Some("0")
}

/// The first agy known to keep its chat engine's port to itself: an older one answers every program on the Mac.
pub const AGY_CHATS_FROM: (u32, u32, u32) = (1, 6, 7);

/// Whether chats may run on the agy that says it is `version` (`agy --version`'s first word like `1.6.7`).
pub fn agy_chats_ok(version: &str) -> bool {
    let v = version.split_whitespace().find(|w| w.starts_with(|c: char| c.is_ascii_digit())).unwrap_or("");
    let mut n = v.split('.').map(|p| p.parse::<u32>().ok());
    matches!((n.next().flatten(), n.next().flatten(), n.next().flatten(), n.next()), (Some(a), Some(b), Some(c), None) if (a, b, c) >= AGY_CHATS_FROM)
}

/// A typed refusal for a provider a site can't serve yet (instead of a panic or a silent fallback to Claude Code).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unsupported {
    pub provider: Provider,
    pub what: &'static str,
}

impl std::fmt::Display for Unsupported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} chats don't support {} yet", self.provider.name(), self.what)
    }
}

impl std::error::Error for Unsupported {}

/// How a session was started (see `docs/APP_SPEC.md`, "Who started it").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    /// Started by the person: an interactive CLI in a terminal or IDE, a
    /// desktop / phone / remote client. Also anything that can't be told apart.
    #[default]
    User,
    /// Started or driven from coool (a chat or a coool terminal), this run or an earlier one.
    Coool,
    /// Started programmatically by another tool or agent (`claude -p`, the
    /// Agent SDK, `codex exec`, Codex subagents whose parent isn't listed, ...).
    Automation,
}

impl Origin {
    pub fn label(self) -> &'static str {
        match self {
            Origin::User => "user",
            Origin::Coool => "coool",
            Origin::Automation => "automation",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Model is working (thinking / calling tools).
    Busy,
    /// Process alive, waiting for the user.
    Idle,
    /// No live process; transcript only.
    Ended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActivityKind {
    Prompt,
    Text,
    Tool,
    Error,
    Agent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Activity {
    pub ts: String, // HH:MM:SS (local-ish; transcript timestamps are UTC, see util::short_time)
    pub kind: ActivityKind,
    /// One line: whitespace collapsed, cut to ~400 columns (errors ~200; tool
    /// summaries are one line by design). For lists, the TUI and insight prompts.
    pub text: String,
    /// Prompts, replies and errors: the whole text with its line breaks, when
    /// `text` loses anything; at most [`MAX_FULL`] characters. Only the newest
    /// [`FULL_RECENT`] such entries of a timeline keep it (see [`push_activity`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full: Option<String>,
    /// What is kept (`full`, else `text`) is not the whole message: it was cut
    /// at [`MAX_FULL`], or the entry is older than the newest [`FULL_RECENT`]
    /// full texts and kept only its one-line form.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shortened: bool,
    /// An `Error` that is one failed step (a tool call that returned an
    /// error), not a failure of the turn or the session. Agents usually
    /// recover from these, so frontends show them quietly.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub step: bool,
    /// A step that published a page to claude.ai (see [`crate::artifact`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact: Option<Box<crate::artifact::ArtifactInfo>>,
    /// A prompt's attachments (images and files the person added; see [`crate::attach`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<crate::attach::Attachment>,
    /// A `show` step: the files the agent showed the person, and its caption (see [`crate::media`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<Box<crate::media::Shown>>,
}

/// Characters of `Activity::full` kept per entry.
pub const MAX_FULL: usize = 24_000;
/// Entries with a full text (see [`Activity::full`]) a timeline keeps, newest
/// first: at most `FULL_RECENT * MAX_FULL` characters per timeline.
pub const FULL_RECENT: usize = 50;

impl Activity {
    /// A step (tool call, subagent) or a fixed note: one line says it all.
    pub fn line(ts: String, kind: ActivityKind, text: impl Into<String>) -> Self {
        Self { ts, kind, text: text.into(), full: None, shortened: false, step: false, artifact: None, attachments: Vec::new(), media: None }
    }

    /// A prompt, reply or error: its one-line form (`max` columns) and, when
    /// that loses anything (line breaks, length), the full text beside it.
    pub fn message(ts: String, kind: ActivityKind, s: &str, max: usize) -> Self {
        let text = crate::util::one_line(s, max);
        let s = s.trim();
        if text == s {
            return Self::line(ts, kind, text);
        }
        let (full, cut) = match s.char_indices().nth(MAX_FULL) {
            Some((end, _)) => (format!("{}…", &s[..end]), true),
            None => (s.to_string(), false),
        };
        Self { ts, kind, text, full: Some(full), shortened: cut, step: false, artifact: None, attachments: Vec::new(), media: None }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Tokens {
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    /// Size of the most recent request's context window usage.
    pub context: u64,
    /// Output tokens of the current (or latest) turn: since its last prompt. 0 when unknown.
    #[serde(default)]
    pub turn_output: u64,
    /// Epoch ms the current (or latest) turn began: the first conversation event after the previous turn ended
    /// (Claude: `system` / `turn_duration`; Codex: `task_started`). A turn need not start with a prompt (a
    /// background task's notification starts one), so this is what a live timer counts from. None when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_start: Option<u64>,
    /// The most recent response's context plus its output: what Claude Code
    /// shows as a subagent's `↓ N tokens`. 0 when unknown.
    #[serde(default)]
    pub total: u64,
}

/// Tokens one model consumed within a session or subagent.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct ModelUse {
    pub model: String,
    /// Uncached input (Claude: including cache writes), like [`Tokens::input`].
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    /// Model responses counted.
    pub messages: u64,
    /// True for rows aggregated up from the session's subagents.
    pub via_agent: bool,
}

impl ModelUse {
    pub fn total(&self) -> u64 {
        self.input + self.cached + self.output
    }
}

/// Adds `n` to the `(model, via_agent)` row of `list`, creating it if needed.
pub fn add_model_use(list: &mut Vec<ModelUse>, n: &ModelUse) {
    match list.iter_mut().find(|m| m.model == n.model && m.via_agent == n.via_agent) {
        Some(m) => {
            m.input += n.input;
            m.cached += n.cached;
            m.output += n.output;
            m.messages += n.messages;
        }
        None => list.push(n.clone()),
    }
}

/// Most used first (by total tokens, then messages); ties keep a stable order.
pub fn sort_model_use(list: &mut [ModelUse]) {
    list.sort_by(|a, b| b.total().cmp(&a.total()).then(b.messages.cmp(&a.messages)).then(a.model.cmp(&b.model)));
}

/// How a subagent stands. Everything but `Running` is `finished`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentState {
    #[default]
    Running,
    /// Ran to its end.
    Done,
    /// Stopped before its end (TaskStop, the person, its session ending).
    Stopped,
    /// Ended on an error (a usage limit, an API error).
    Failed,
    /// No end was recorded, but it has shown no sign of life for a long time while nothing waits on it
    /// (see `claude::agent_state`): not called done, not counted as working.
    Quiet,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Agent {
    pub id: String,
    pub kind: String,
    pub description: String,
    /// `state != Running`.
    pub finished: bool,
    pub state: AgentState,
    /// Newest real event of its own transcript, epoch ms (for "no activity for 40 min").
    pub last_event: Option<u64>,
    pub current: Option<String>,
    pub tokens: Tokens,
    /// Shared with the transcript's parsed view: cloning a session is cheap.
    pub activity: Arc<Vec<Activity>>,
    /// Model it ran on (most used, or as launched); empty when unknown.
    pub model: String,
    /// Every model it used, most used first.
    pub models: Vec<ModelUse>,
}

/// `PartialEq` is exact over everything serialized (and compares shared
/// timelines by pointer first), so an equal session has the same JSON.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Session {
    pub provider: Provider,
    pub id: String,
    pub title: String,
    pub cwd: String,
    /// Folder the session is grouped under (see [`crate::project`]); filled in by
    /// [`crate::hub::Hub::refresh`], empty before that.
    pub project: String,
    pub model: String,
    pub pid: Option<u32>,
    pub status: Status,
    pub current: Option<String>,
    pub last_prompt: Option<String>,
    pub tokens: Tokens,
    /// Shared with the transcript's parsed view: cloning a session is cheap.
    pub activity: Arc<Vec<Activity>>,
    pub agents: Vec<Agent>,
    /// Serialized as epoch milliseconds.
    #[serde(serialize_with = "epoch_ms")]
    pub updated: SystemTime,
    /// Epoch ms of the newest real conversation event (a prompt, a reply or a
    /// turn end) in the transcript; None until one is seen. Unlike `updated`
    /// (the file's mtime, which other tools also bump) this only moves on new
    /// activity: it is what "unread" compares against.
    pub last_event: Option<u64>,
    /// Set when this session runs inside one of coool's own PTYs.
    pub managed: Option<usize>,
    /// Set when this session is driven by one of coool's structured chats ([`crate::chat`]).
    pub chat: Option<usize>,
    /// Models used, most used first: the session's own rows, then rows with
    /// `via_agent` set for what its subagents used.
    pub models: Vec<ModelUse>,
    /// False while only the cheap facts are known (id, folder/title from the
    /// registry or index, status, `updated`): the transcript hasn't been read
    /// yet, so activity, tokens and models are still empty. True once details
    /// are known. While [`crate::hub::Hub::loading`], a big transcript can show
    /// its recent activity before its totals: `tokens` (except `context`) and
    /// `models` may still be zero/empty for it until the backfill finishes.
    pub loaded: bool,
    /// Who started it. Filled by the adapters from the transcript (Claude
    /// `entrypoint`, Codex `originator` / `source`), then raised to
    /// [`Origin::Coool`] by [`crate::hub::Hub::refresh`] for sessions coool
    /// started (its chats and terminals, remembered across restarts).
    pub origin: Origin,
    /// For a programmatic run started from inside another session (see
    /// [`crate::lineage`]): that session's id. Filled by [`crate::hub::Hub::refresh`].
    pub parent: Option<String>,
    /// Child runs of this session that are still alive (filled by the Hub).
    pub live_children: u32,
    /// The CLI says background tasks of this session are still running while it
    /// waits for the person (Claude registry status `shell`; a flag, no count).
    pub background_tasks: bool,
    /// The CLI says it is blocked on the person (Claude registry status
    /// `waiting`): what for (e.g. a permission prompt), as the CLI names it.
    pub waiting_for: Option<String>,
    /// Background shells this live session runs (see [`crate::shells`]);
    /// filled by [`crate::hub::Hub::refresh`]. Left out of the JSON when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shells: Vec<crate::shells::Shell>,
    /// The CLI's own processes (its git calls, …) that have run over a minute: not the agent's, so not in `shells`
    /// and not counted as jobs; shown as "Claude Code itself" with a Stop (see [`crate::shells::INTERNAL_AFTER`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub internal: Vec<crate::shells::Shell>,
    /// A helper another session started from its shell (`codex exec`, `claude -p`): how it was started and how it
    /// stands (see [`crate::lanes`]); filled by [`crate::hub::Hub::refresh`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lane: Option<crate::lanes::LaneInfo>,
    /// The helpers this session started from its shell, with the session each runs as when one was found.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lanes: Vec<crate::lanes::LaneInfo>,
    /// What the transcript says about naming (see [`crate::titles`]); not sent.
    #[serde(skip)]
    pub title_facts: crate::titles::Facts,
    /// The title to show, resolved by [`crate::titles::Titles::resolve`] (the app
    /// fills it in before sending; None before that). Left out of the JSON when None.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<crate::titles::Name>,
}

pub const MAX_ACTIVITY: usize = 300;

thread_local! {
    /// Set while [`uncapped`] runs on this thread.
    static UNCAPPED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` with [`push_activity`] keeping everything on this thread: every entry, every full text (a whole
/// transcript's history, read once for the "earlier" part of a long timeline).
pub fn uncapped<T>(f: impl FnOnce() -> T) -> T {
    UNCAPPED.with(|u| u.set(true));
    let r = f();
    UNCAPPED.with(|u| u.set(false));
    r
}

/// Appends to a timeline: keeps its newest [`MAX_ACTIVITY`] entries, and full
/// texts on the newest [`FULL_RECENT`] that have one (an older entry keeps its
/// one line and is marked `shortened`).
pub fn push_activity(list: &mut Vec<Activity>, a: Activity) {
    if UNCAPPED.with(|u| u.get()) {
        list.push(a);
        return;
    }
    let has_full = a.full.is_some();
    list.push(a);
    if has_full
        && let Some(old) = list.iter_mut().rev().filter(|e| e.full.is_some()).nth(FULL_RECENT)
    {
        old.full = None;
        old.shortened = true;
    }
    if list.len() > MAX_ACTIVITY {
        let drop = list.len() - MAX_ACTIVITY;
        list.drain(..drop);
    }
}

impl Session {
    /// This session as JSON (what the desktop app sends). Serialized here, in
    /// this crate, so callers built without optimizations still get the
    /// optimized serializer: a debug build of the app spends ~25x longer otherwise.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "null".into())
    }

    /// Best human label: AI title, else the last prompt, else the folder name.
    pub fn display_title(&self) -> String {
        if let Some(n) = &self.name {
            return n.title.clone();
        }
        if !self.title.is_empty() {
            return self.title.clone();
        }
        if let Some(p) = &self.last_prompt {
            return crate::util::one_line(p, 60);
        }
        std::path::Path::new(&self.cwd).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| "untitled".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every variant, by an exhaustive match: a new provider fails to compile here until it is in [`Provider::ALL`].
    fn index(p: Provider) -> usize {
        match p {
            Provider::Claude => 0,
            Provider::Codex => 1,
            Provider::OpenCode => 2,
            Provider::Antigravity => 3,
        }
    }

    #[test]
    fn all_lists_every_provider_once_in_order() {
        let idx: Vec<usize> = Provider::ALL.iter().map(|p| index(*p)).collect();
        assert_eq!(idx, (0..Provider::ALL.len()).collect::<Vec<_>>());
    }

    #[test]
    fn names_ids_and_binaries() {
        let rows: Vec<(&str, &str, &str)> = Provider::ALL.iter().map(|p| (p.label(), p.name(), p.binary())).collect();
        assert_eq!(rows, [("claude", "Claude Code", "claude"), ("codex", "Codex", "codex"), ("opencode", "OpenCode", "opencode"), ("antigravity", "Antigravity", "agy")]);
        for p in Provider::ALL {
            // Serialized as its id, parsed back, and the same word as the Ladder's lanes use.
            assert_eq!(serde_json::to_value(p).unwrap(), serde_json::json!(p.label()));
            assert_eq!(serde_json::from_value::<Provider>(serde_json::json!(p.label())).unwrap(), p);
            assert_eq!(Provider::parse(p.label()), Some(p));
            assert_eq!(crate::ladder::LaneCli::of(p).word(), p.label());
            assert_eq!(crate::ladder::LaneCli::of(p).bin(), p.binary());
        }
        assert_eq!(Provider::parse("gemini"), None);
        assert!(serde_json::from_value::<Provider>(serde_json::json!("OpenCode")).is_err());
    }

    #[test]
    fn capability_table() {
        for p in [Provider::Claude, Provider::Codex] {
            let c = p.caps();
            assert!(c.chat && c.terminal && c.history && c.resume && c.steer && c.fork && c.rewind_conversation && c.handoff && c.limits && c.ladder_lead, "{p:?}");
        }
        for p in [Provider::OpenCode, Provider::Antigravity] {
            let c = p.caps();
            assert!(c.chat && c.resume && c.rewind_files, "{p:?}");
            assert!(!c.terminal && !c.history && !c.steer && !c.fork && !c.rewind_conversation && !c.handoff && !c.ladder_lead, "{p:?}");
        }
        assert!(Provider::OpenCode.caps().limits && !Provider::Antigravity.caps().limits);
        // Only the Ladder's leads have a cross provider.
        for p in Provider::ALL {
            assert_eq!(crate::ladder::cross(p).is_some(), p.caps().ladder_lead, "{p:?}");
        }
    }

    #[test]
    fn the_gate_hides_the_acp_providers() {
        for p in Provider::ALL {
            let legacy = matches!(p, Provider::Claude | Provider::Codex);
            assert_eq!(p.enabled_when(false), legacy, "{p:?}");
            assert_eq!(p.enabled_when(true), p != Provider::Antigravity, "{p:?}");
        }
        // OpenCode on in every build unless switched off.
        assert!(acp_switch(None) && acp_switch(Some("1")) && acp_switch(Some("")) && !acp_switch(Some("0")) && !acp_switch(Some(" 0")));
        // Antigravity (APP_SPEC "Ladder 3.18") the same, on an agy that keeps its engine's port to itself.
        assert!(agy_switch(None) && agy_switch(Some("1")) && !agy_switch(Some("0")) && !agy_switch(Some(" 0")));
        for (v, ok) in [("1.6.7", true), ("1.6.10", true), ("1.7.0\n", true), ("agy 2.0.0", true), ("1.6.6", false), ("1.5.29", false), ("1.6", false), ("1.6.7-beta", false), ("", false), ("new", false)] {
            assert_eq!(agy_chats_ok(v), ok, "{v}");
        }
        // The whole gate for given switch values (the process environment is never read or changed here).
        let on = |acp, agy| Provider::ALL.into_iter().filter(|p| p.enabled_by(acp, agy)).collect::<Vec<_>>();
        use Provider::*;
        assert_eq!(on(None, None), [Claude, Codex, OpenCode, Antigravity]);
        assert_eq!(on(Some("0"), Some("0")), [Claude, Codex]);
        assert_eq!(on(Some("0"), None), [Claude, Codex, Antigravity], "each switch its own");
        assert_eq!(on(Some("1"), Some("0")), [Claude, Codex, OpenCode]);
        // Not from its capabilities: both ACP providers can chat; Antigravity only behind its own switch.
        assert!(Provider::Antigravity.caps().chat);
        let e = Unsupported { provider: Provider::OpenCode, what: "forking a conversation" };
        assert_eq!(e.to_string(), "OpenCode chats don't support forking a conversation yet");
    }

    #[test]
    fn stored_claude_and_codex_round_trip_unchanged() {
        // A chat's options as coool stores them (the chat host, restarts): byte for byte the same after a round trip.
        for text in [
            r#"{"provider":"claude","cwd":"/p","resume":"abc","model":"opus","permission_mode":"default","ladder":null,"context":null}"#,
            r#"{"provider":"codex","cwd":"/p","resume":null,"model":null,"permission_mode":"on-request","ladder":null,"context":null}"#,
        ] {
            let o: crate::chat::ChatOptions = serde_json::from_str(text).unwrap();
            assert_eq!(serde_json::to_string(&o).unwrap(), text);
        }
        let ps: Vec<Provider> = serde_json::from_str(r#"["claude","codex"]"#).unwrap();
        assert_eq!(serde_json::to_string(&ps).unwrap(), r#"["claude","codex"]"#);
    }
}
