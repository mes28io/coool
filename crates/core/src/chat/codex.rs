//! Codex over `codex app-server` (JSON-RPC 2.0, one JSON object per line).
//!
//! Observed protocol (codex-cli 0.145; `codex app-server generate-ts` prints it):
//! - client -> server: `initialize` (then the `initialized` notification),
//!   `model/list`, `thread/start` | `thread/resume`, `turn/start` (per-turn
//!   overrides for model / approval policy / sandbox stick for later turns),
//!   `turn/steer` (add input to the running turn: taken in at its next model
//!   request, reported as a `userMessage` item carrying the `clientUserMessageId`
//!   it was sent with; it cannot be withdrawn), `turn/interrupt`,
//!   `thread/compact/start`, `review/start`; `thread/fork` (CHAT_SPEC "Carrying a chat on") and `thread/revert`
//!   (CHAT_SPEC "Rewind": 0.175 `generate-ts`, `ThreadRevertParams {threadId, beforeTurnId}`, "Replace a paginated
//!   thread's durable history with the prefix before one turn").
//! - server -> client notifications: `turn/started|completed`,
//!   `item/started|completed` (agentMessage, reasoning, commandExecution,
//!   fileChange, mcpToolCall, collabAgentToolCall, ...), `item/agentMessage/delta`,
//!   `item/reasoning/*Delta`, `thread/tokenUsage/updated` (with the model's
//!   context window), `error`, `warning`, ...
//! - server -> client requests (need a response): `item/commandExecution/requestApproval`
//!   and `item/fileChange/requestApproval` -> `{"decision": "accept" |
//!   "acceptForSession" | "decline" | "cancel"}`; legacy `execCommandApproval` /
//!   `applyPatchApproval` -> `{"decision": "approved" | "approved_for_session" | ...}`.
//! - The app-server runs no TUI slash commands; `/compact` and `/review` map to
//!   RPCs, `/model` and `/status` are answered here, the rest need the terminal.

use super::*;
use std::collections::{HashMap, HashSet};

/// TUI commands with no app-server equivalent.
const TERMINAL_COMMANDS: &[&str] = &[
    "approvals",
    "permissions",
    "setup-default-sandbox",
    "experimental",
    "skills",
    "rename",
    "new",
    "clear",
    "resume",
    "fork",
    "init",
    "plan",
    "collab",
    "agent",
    "diff",
    "mention",
    "debug-config",
    "statusline",
    "theme",
    "mcp",
    "apps",
    "logout",
    "login",
    "quit",
    "exit",
    "feedback",
    "rollout",
    "ps",
    "clean",
    "personality",
    "realtime",
    "settings",
    "undo",
];

const APPROVAL_POLICIES: &[&str] = &["untrusted", "on-request", "never"];

/// Codex 0.145 dropped `on-failure` (the app-server refuses the thread: "unknown variant `on-failure`"); a choice saved
/// before (Settings > General, an older coool) asks on request instead, the nearest policy that still asks.
fn approval_policy(mode: &str) -> &str {
    if mode == "on-failure" { "on-request" } else { mode }
}
const SANDBOX_MODES: &[&str] = &["read-only", "workspace-write", "danger-full-access"];

/// A sandbox mode (else an approval policy): the two go through the same `set_permission_mode`.
pub(crate) fn is_sandbox_mode(mode: &str) -> bool {
    SANDBOX_MODES.contains(&mode)
}

/// Rewinds waiting for their restart (CHAT_SPEC "Rewind"): thread id -> the turn to drop with every later one, and
/// the rewind's ticket. Taken once, by the next start in this process that resumes that thread, so a later restart
/// resumes it as it is.
static REVERT: std::sync::Mutex<Option<HashMap<String, (String, u64)>>> = std::sync::Mutex::new(None);
/// What became of each rewind's `thread/revert`, by its ticket: Ok, or Codex's error. Read once by the rewind
/// waiting for it (two rewinds of one thread never read each other's answer).
static REVERTED: std::sync::Mutex<Option<HashMap<u64, std::result::Result<(), String>>>> = std::sync::Mutex::new(None);
static TICKET: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// The next start of `thread` in this process drops turn `before` and every later turn from it (`thread/revert`).
/// Returns the rewind's ticket ([`take_revert_outcome`]).
pub fn revert_once(thread: &str, before: &str) -> u64 {
    let ticket = TICKET.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    REVERT.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(thread.to_string(), (before.to_string(), ticket));
    ticket
}

pub(super) fn take_revert(thread: &str) -> Option<(String, u64)> {
    REVERT.lock().unwrap_or_else(|e| e.into_inner()).as_mut()?.remove(thread)
}

fn set_revert_outcome(ticket: u64, r: std::result::Result<(), String>) {
    REVERTED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(ticket, r);
}

/// Whether Codex has answered the rewind `ticket` yet (taken: asked once). None: not yet.
pub fn take_revert_outcome(ticket: u64) -> Option<std::result::Result<(), String>> {
    REVERTED.lock().unwrap_or_else(|e| e.into_inner()).as_mut()?.remove(&ticket)
}

pub(crate) fn args() -> Vec<String> {
    vec!["app-server".into()]
}

/// `-c mcp_servers.<name>.command=…` / `.args=[…]` / `.env_vars=[…]` overrides (values are TOML; a JSON string is a
/// valid TOML basic string). Codex reads them on top of the person's config without writing it. The env values (the
/// chat's device token) are not on the command line, where any process of this user could read them (`ps`): they
/// go in the environment of `codex` itself ([`mcp_env`]), and `env_vars` names the ones Codex passes on to the server.
pub(crate) fn mcp_args(servers: &[super::McpServer]) -> Vec<String> {
    let q = |s: &str| serde_json::to_string(s).unwrap_or_default();
    let mut a = Vec::new();
    for s in servers {
        let key = format!("mcp_servers.{}", s.name);
        a.extend(["-c".into(), format!("{key}.command={}", q(&s.command))]);
        let args: Vec<String> = s.args.iter().map(|x| q(x)).collect();
        a.extend(["-c".into(), format!("{key}.args=[{}]", args.join(","))]);
        if !s.env.is_empty() {
            let names: Vec<String> = s.env.iter().map(|(k, _)| q(k)).collect();
            a.extend(["-c".into(), format!("{key}.env_vars=[{}]", names.join(","))]);
        }
        // Without it Codex asks before every call of the server's tools, as an MCP elicitation coool can't answer
        // (declined at once, so every call failed with "user rejected MCP tool call").
        if s.allow_all {
            a.extend(["-c".into(), format!("{key}.default_tools_approval_mode=\"approve\"")]);
        }
        if let Some(t) = s.tool_timeout_sec {
            a.extend(["-c".into(), format!("{key}.tool_timeout_sec={t}")]);
        }
    }
    a
}

/// The servers' env, set on the `codex` process (see [`mcp_args`]; one value per name across servers).
pub(crate) fn mcp_env(servers: &[super::McpServer]) -> Vec<(String, String)> {
    servers.iter().flat_map(|s| s.env.iter().cloned()).collect()
}

enum Req {
    Init,
    ModelList,
    /// `config/read` before the thread, for the person's own `developer_instructions` (Ladder appends to them).
    ConfigRead,
    Thread,
    /// `thread/revert` of the thread just opened (its id), before anything else is sent on it (a rewind).
    Revert(String, u64),
    /// `turn/start`; with the note it carries, if any.
    Turn(Option<String>),
    /// `turn/steer` for a note.
    Steer(String),
    Other(&'static str),
}

#[derive(Clone)]
enum PermKind {
    /// v2 approvals: accept / acceptForSession / decline.
    V2,
    /// Legacy approvals: approved / approved_for_session / denied.
    Legacy,
    /// `item/tool/requestUserInput`: the question ids, in order.
    Question(Vec<String>),
}

pub(crate) struct Codex {
    cwd: String,
    resume: Option<String>,
    /// CHAT_SPEC "Carrying a chat on": `resume` is the thread to fork (`thread/fork`), not this chat's own.
    fork: Option<Fork>,
    /// CHAT_SPEC "Rewind": once `resume` is open, drop this turn and every later one (`thread/revert`) before the
    /// thread takes anything. Set by [`revert_once`] for this start only.
    revert: Option<(String, u64)>,
    thread_id: Option<String>,
    model: String,
    approval: String,
    sandbox: String,
    /// Overrides for the next `turn/start` (they stick for later turns).
    next_model: Option<String>,
    /// CHAT_SPEC "Effort": the level now, the one the next `turn/start` sets, and each model's levels with its default.
    effort: Option<String>,
    next_effort: Option<String>,
    efforts: HashMap<String, (Vec<String>, Option<String>)>,
    last_effort: Option<ChatEventKind>,
    next_approval: Option<String>,
    next_sandbox: Option<String>,
    models: Vec<ModelOption>,
    context_window: Option<u64>,
    last_ready: Option<ChatEventKind>,
    next_id: u64,
    pending: HashMap<u64, Req>,
    /// Prompts sent before the thread exists: (`user_message` id, text, the turn's input).
    queue: Vec<(String, String, Value)>,
    /// The thread could not be opened: the chat is over and takes no more messages.
    open_failed: bool,
    /// The account's rate-limit windows as `account/rateLimits/updated` last said (merged: the updates are sparse):
    /// a full one gives a usage limit's exact reset.
    rate_windows: Vec<crate::usage::UsageWindow>,
    /// This turn's `limit` event went out (the `error` notification and the failed `turn/completed` both carry it).
    limit_shown: bool,
    /// The app-server's version (from `initialize`'s `userAgent`).
    cli_version: Option<String>,
    turn_id: Option<String>,
    in_turn: bool,
    perms: HashMap<String, (Value, PermKind)>,
    /// Remember options per pending approval, with the decision each sends.
    remember: HashMap<String, Vec<(RememberOption, Value)>>,
    /// What each request asked ([`ask_digest`]), by its id; the latest under a reused id.
    asks: HashMap<String, String>,
    /// Subagent thread -> the collab tool call that spawned it.
    child_threads: HashMap<String, String>,
    last_spawn: Option<String>,
    /// Subagent thread -> the end of the `spawnAgent` call, held until that agent's turn ends.
    spawn_ends: HashMap<String, ChatEventKind>,
    started_tools: HashSet<String>,
    /// fileChange item -> its changes (`patch_changes`), for the approval that may follow it.
    file_changes: HashMap<String, Vec<Value>>,
    user_n: u64,
    notes: Notes,
    /// Steers Codex accepted that the last main turn ended without taking in (shown `unused`). Should the agent take
    /// one in after all (its `userMessage` with our `clientId`), it is shown delivered. Until the next turn ends.
    late: Vec<Note>,
    /// The newest main-thread step of the running turn.
    last_tool: Option<String>,
    /// A `turn/interrupt` went out for `now` notes; they start the next turn.
    cutting: bool,
    /// `interrupt()` (Stop) was called: notes still held end unused.
    stopping: bool,
    /// `turn/plan/updated` seen, numbering the `update_plan` steps.
    plans: u64,
    /// `clientInfo.name` in `initialize`; Codex records it as the rollout's
    /// `originator`, which is how a later launch recognises coool's own threads.
    pub(crate) client_name: String,
    /// Ladder's policy (APP_SPEC "Ladder"), sent as `developerInstructions` after the person's own; None: off.
    pub(super) ladder: Option<String>,
    /// The coool context (APP_SPEC "coool context"), sent after Ladder's policy; None: off. Set by the launch.
    pub(crate) context: Option<String>,
}

/// Ladder's part of what coool adds to a Codex thread's `developerInstructions` (after the person's own); the coool
/// context ([`crate::agent_context`]) is set on the backend at launch, and [`Codex::instructions`] joins the two.
/// The Context panel's launch record ([`crate::chatctx::Launch::developer_instructions`]) is built from the same
/// two functions in [`super::Chat::launch_record`], so it shows what the thread gets. Each part starts with its own
/// `# ` heading (the panel splits on them). `ladder_root`: coool's plugin folder, where the playbook the policy points
/// at is written (None: a short inline guide).
pub(crate) fn coool_instructions(opts: &ChatOptions, ladder_root: Option<&std::path::Path>) -> Option<String> {
    opts.ladder.as_ref().map(|l| crate::ladder::codex_policy(l, std::path::Path::new(&opts.cwd), ladder_root))
}

impl Codex {
    pub fn new(opts: &ChatOptions) -> Self {
        let mut c = Self {
            cwd: opts.cwd.clone(),
            resume: opts.resume.clone(),
            fork: opts.fork.clone().filter(|_| opts.resume.is_some()),
            revert: opts.resume.as_deref().filter(|_| opts.fork.is_none()).and_then(take_revert),
            thread_id: None,
            model: opts.model.clone().unwrap_or_default(),
            approval: String::new(),
            sandbox: String::new(),
            next_model: None,
            effort: opts.effort.clone(),
            next_effort: opts.effort.clone(),
            efforts: HashMap::new(),
            last_effort: None,
            next_approval: None,
            next_sandbox: None,
            models: Vec::new(),
            context_window: None,
            last_ready: None,
            next_id: 0,
            pending: HashMap::new(),
            queue: Vec::new(),
            open_failed: false,
            rate_windows: Vec::new(),
            limit_shown: false,
            cli_version: None,
            turn_id: None,
            in_turn: false,
            perms: HashMap::new(),
            remember: HashMap::new(),
            asks: HashMap::new(),
            child_threads: HashMap::new(),
            last_spawn: None,
            spawn_ends: HashMap::new(),
            started_tools: HashSet::new(),
            file_changes: HashMap::new(),
            user_n: 0,
            notes: Notes::default(),
            late: Vec::new(),
            last_tool: None,
            cutting: false,
            stopping: false,
            plans: 0,
            client_name: crate::origin::CLIENT_NAME.to_string(),
            ladder: coool_instructions(opts, None),
            context: None,
        };
        if let Some(m) = &opts.permission_mode {
            let m = approval_policy(m);
            if SANDBOX_MODES.contains(&m) {
                c.sandbox = m.to_string();
            } else {
                c.approval = m.to_string();
            }
        }
        // A helper whose lead edits without asking (HelperOf::write): said outright, not left to Codex's guess.
        if c.sandbox.is_empty() && c.approval == "on-request" && opts.ladder.as_ref().and_then(|l| l.helper).is_some_and(|h| h.write) {
            c.sandbox = "workspace-write".to_string();
        }
        c
    }

    /// coool's developer instructions for the thread: Ladder's policy, then the coool context (None: neither is on).
    fn instructions(&self) -> Option<String> {
        crate::agent_context::join_prompts(self.ladder.as_deref(), self.context.as_deref())
    }

    fn request(&mut self, method: &str, params: Value, kind: Req, o: &mut Out) {
        self.next_id += 1;
        o.write(&json!({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params}));
        self.pending.insert(self.next_id, kind);
    }

    fn ready(&mut self, o: &mut Out) {
        let Some(sid) = self.thread_id.clone() else { return };
        let first = self.last_ready.is_none();
        let r = ChatEventKind::Ready {
            session_id: sid,
            model: self.model.clone(),
            cwd: self.cwd.clone(),
            permission_mode: self.approval.clone(),
            slash_commands: slash_commands(),
            models: self.models.clone(),
            agents: Vec::new(),
            context_window: self.context_window,
            read_only: self.sandbox == "read-only",
        };
        if self.last_ready.as_ref() != Some(&r) {
            self.last_ready = Some(r.clone());
            o.ev(r);
        }
        if first {
            o.ev(ChatEventKind::Commands { commands: command_infos() });
        }
        self.tell_effort(o);
    }

    fn tell_effort(&mut self, o: &mut Out) {
        // Known once the models are listed; a model that isn't on the list has no levels to offer.
        if self.efforts.is_empty() || self.thread_id.is_none() {
            return;
        }
        let (levels, default) = self.efforts.get(&self.model).cloned().unwrap_or_default();
        let e = ChatEventKind::Effort { level: self.effort.clone().or(default), levels, ultracode: None };
        if self.last_effort.as_ref() != Some(&e) {
            self.last_effort = Some(e.clone());
            o.ev(e);
        }
    }

    fn state(&self) -> ChatState {
        if !self.perms.is_empty() {
            ChatState::WaitingPermission
        } else if self.in_turn || !self.queue.is_empty() {
            ChatState::Working
        } else {
            ChatState::Idle
        }
    }

    /// The thread can't be opened (or Codex can't start): the chat ends. Prompts held for the thread are reported
    /// as not sent, held notes end unused, and the app-server is asked to exit (`exited` follows).
    fn fail_open(&mut self, error: &str, o: &mut Out) {
        if self.open_failed {
            return;
        }
        self.open_failed = true;
        let unsent = std::mem::take(&mut self.queue).into_iter().map(|(id, text, _)| UnsentPrompt { id, text }).collect();
        self.notes.unused(|_| true, o);
        o.ev(ChatEventKind::OpenFailed { error: error.to_string(), reason: open_failure(error), cli_version: self.cli_version.clone(), resumed: self.resume.is_some(), unsent });
        self.in_turn = false;
        o.ev(ChatEventKind::State { state: self.state() });
        o.close = true;
    }

    fn start_thread(&mut self, o: &mut Out) {
        self.start_thread_with(None, o);
    }

    /// The thread is open (and rewound, if asked): the chat is ready, and what waited for it goes.
    fn opened(&mut self, o: &mut Out) {
        self.ready(o);
        for (_, _, input) in std::mem::take(&mut self.queue) {
            self.start_turn_input(input, None, o);
        }
        self.flush_notes(o);
        o.ev(ChatEventKind::State { state: self.state() });
    }

    /// `theirs`: the `developer_instructions` the person's config has (Ladder's policy goes after them, since
    /// `developerInstructions` replaces the configured value for this thread).
    fn start_thread_with(&mut self, theirs: Option<&str>, o: &mut Out) {
        let mut p = json!({"cwd": self.cwd});
        if let Some(ours) = self.instructions() {
            p["developerInstructions"] = json!(crate::ladder::merge_instructions(theirs, &ours));
        }
        if !self.model.is_empty() {
            p["model"] = json!(self.model);
        }
        if !self.approval.is_empty() {
            p["approvalPolicy"] = json!(self.approval);
        }
        if !self.sandbox.is_empty() {
            p["sandbox"] = json!(self.sandbox);
        }
        match self.resume.clone() {
            // codex-cli 0.175 `app-server generate-ts`: `thread/fork {threadId, lastTurnId?, ...the thread/start
            // overrides}` answers like `thread/resume`, with the new thread (`forkedFromId` the source).
            Some(id) if self.fork.is_some() => {
                p["threadId"] = json!(id);
                if let Some(t) = self.fork.as_ref().and_then(|f| f.at.clone()) {
                    p["lastTurnId"] = json!(t);
                }
                p["excludeTurns"] = json!(true);
                self.request("thread/fork", p, Req::Thread, o);
            }
            Some(id) => {
                p["threadId"] = json!(id);
                // Nothing here reads the thread's turns, and codex-cli 0.177 answers a paginated thread's full-history
                // resume with a `deprecationNotice` ("Full-history hydration is deprecated for paginated threads; use
                // `excludeTurns: true`"), shown on every restart and rewind.
                p["excludeTurns"] = json!(true);
                self.request("thread/resume", p, Req::Thread, o);
            }
            None => self.request("thread/start", p, Req::Thread, o),
        }
    }

    /// A turn for `text` (or, mid-turn, a steer). `note`: the steering note it
    /// carries, sent as `clientUserMessageId` so its delivery can be seen.
    fn start_turn(&mut self, text: &str, note: Option<&str>, o: &mut Out) {
        self.start_turn_input(json!([{"type": "text", "text": text, "text_elements": []}]), note, o);
    }

    /// [`Self::start_turn`] with the turn's whole input (text plus images: [`crate::attach::codex_input`]).
    fn start_turn_input(&mut self, input: Value, note: Option<&str>, o: &mut Out) {
        let Some(tid) = self.thread_id.clone() else { return };
        if self.in_turn
            && let Some(turn) = self.turn_id.clone()
        {
            let mut p = json!({"threadId": tid, "input": input, "expectedTurnId": turn});
            let kind = match note {
                Some(n) => {
                    p["clientUserMessageId"] = json!(n);
                    Req::Steer(n.to_string())
                }
                None => Req::Other("add to the turn"),
            };
            self.request("turn/steer", p, kind, o);
            return;
        }
        let mut p = json!({"threadId": tid, "input": input});
        if let Some(n) = note {
            p["clientUserMessageId"] = json!(n);
        }
        if let Some(m) = self.next_model.take() {
            p["model"] = json!(m);
        }
        if let Some(e) = self.next_effort.take() {
            p["effort"] = json!(e);
        }
        if let Some(a) = self.next_approval.take() {
            p["approvalPolicy"] = json!(a);
        }
        if let Some(s) = self.next_sandbox.take() {
            p["sandboxPolicy"] = sandbox_policy(&s);
        }
        self.in_turn = true;
        self.request("turn/start", p, Req::Turn(note.map(str::to_string)), o);
    }

    /// Sends what held notes can be sent now: none while the person is asked
    /// or the turn id is unknown; held `now` notes interrupt the turn (they
    /// start the next one); `next` notes become `turn/steer`s; on an idle
    /// thread the first note starts a turn.
    fn flush_notes(&mut self, o: &mut Out) {
        if !self.perms.is_empty() || self.thread_id.is_none() || self.stopping {
            return;
        }
        if !self.in_turn {
            if self.cutting {
                return;
            }
            let Some((id, text)) = self.notes.list.iter().find(|n| !n.sent).map(|n| (n.id.clone(), n.text.clone())) else { return };
            if let Some(n) = self.notes.get(&id) {
                n.sent = true;
                n.own_turn = true;
            }
            self.start_note(&id, &text, o);
            return;
        }
        let Some(turn) = self.turn_id.clone() else { return };
        if self.cutting {
            return;
        }
        if self.notes.list.iter().any(|n| n.now && !n.sent) {
            let step = self.last_tool.clone();
            for n in self.notes.list.iter_mut().filter(|n| n.now && !n.sent) {
                n.cut = step.clone();
            }
            self.cutting = true;
            let tid = self.thread_id.clone().unwrap_or_default();
            self.request("turn/interrupt", json!({"threadId": tid, "turnId": turn}), Req::Other("interrupt the step for the note"), o);
            return;
        }
        let held: Vec<(String, String)> = self.notes.list.iter().filter(|n| !n.sent).map(|n| (n.id.clone(), n.text.clone())).collect();
        for (id, text) in held {
            if let Some(n) = self.notes.get(&id) {
                n.sent = true;
            }
            self.start_note(&id, &text, o);
        }
    }

    /// A note's turn (or `turn/steer`): its input with images when it has attachments, else its text.
    fn start_note(&mut self, id: &str, text: &str, o: &mut Out) {
        match self.notes.list.iter().find(|n| n.id == id).and_then(|n| n.payload.clone()) {
            Some(input) => self.start_turn_input(input, Some(id), o),
            None => self.start_turn(text, Some(id), o),
        }
    }

    /// The main turn ended: notes that did not reach the agent end unused,
    /// except those an interrupt was sent for (and the ones queued with
    /// them), which start the next turn.
    fn notes_at_turn_end(&mut self, interrupted: bool, o: &mut Out) {
        self.last_tool = None;
        // A steer Codex accepted but never took in (it normally extends the turn). Remembered until the next turn
        // ends, in case the agent takes it in after all.
        self.late = self
            .notes
            .list
            .iter()
            .filter(|n| n.sent)
            .map(|n| Note { id: n.id.clone(), text: n.text.clone(), now: false, sent: true, own_turn: true, cut: None, cancelling: false, atts: n.atts.clone(), payload: None })
            .collect();
        self.notes.unused(|n| n.sent, o);
        if self.stopping {
            self.stopping = false;
            self.cutting = false;
            self.notes.unused(|_| true, o);
            return;
        }
        if !std::mem::take(&mut self.cutting) {
            self.notes.unused(|_| true, o);
            return;
        }
        // `now` first: it starts the turn; the rest are steered into it.
        self.notes.list.sort_by_key(|n| !n.now);
        for n in self.notes.list.iter_mut() {
            n.now = n.now && interrupted;
        }
        self.flush_notes(o);
    }

    fn parent_for(&self, thread: &Value) -> Option<String> {
        let t = thread.as_str()?;
        if Some(t) == self.thread_id.as_deref() {
            return None;
        }
        self.child_threads.get(t).cloned().or_else(|| self.last_spawn.clone())
    }

    fn is_main(&self, thread: &Value) -> bool {
        thread.as_str().is_none() || thread.as_str() == self.thread_id.as_deref()
    }

    fn on_response(&mut self, v: &Value, o: &mut Out) {
        let Some(kind) = v["id"].as_u64().and_then(|id| self.pending.remove(&id)) else { return };
        if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
            let msg = err["message"].as_str().unwrap_or("unknown error");
            let what = match kind {
                // No thread, and none coming: the chat ends here, in the open.
                Req::Init | Req::Thread => {
                    self.fail_open(msg, o);
                    return;
                }
                // An older or limited CLI: the chips show the thread's own model, and any id can be typed.
                Req::ModelList => return,
                // The thread is open as it was: the chat goes on with the whole conversation, and says so.
                Req::Revert(t, ticket) => {
                    set_revert_outcome(ticket, Err(msg.to_string()));
                    o.ev(ChatEventKind::notice(NoticeLevel::Error, format!("Codex couldn't drop the rewound turns ({msg}): it still remembers them.")));
                    self.thread_id = Some(t);
                    self.opened(o);
                    return;
                }
                Req::ConfigRead => {
                    // Could not read it: start the thread with the policy alone rather than not at all.
                    self.start_thread(o);
                    return;
                }
                Req::Turn(note) => {
                    self.in_turn = false;
                    if let Some(n) = note {
                        self.notes.settle(&n, SteerState::Unused, None, &mut self.user_n, o);
                    }
                    "start the turn"
                }
                Req::Steer(n) => {
                    // Typically the turn ended just before (expectedTurnId no longer matches).
                    self.notes.settle(&n, SteerState::Unused, None, &mut self.user_n, o);
                    "add the note to the turn"
                }
                Req::Other(w) => w,
            };
            o.ev(ChatEventKind::notice(NoticeLevel::Error, format!("Could not {what}: {msg}")));
            o.ev(ChatEventKind::State { state: self.state() });
            return;
        }
        let r = &v["result"];
        match kind {
            Req::Init => {
                self.cli_version = r["userAgent"].as_str().and_then(cli_version);
                o.write(&json!({"jsonrpc": "2.0", "method": "initialized"}));
                self.request("model/list", json!({}), Req::ModelList, o);
                if self.instructions().is_some() {
                    self.request("config/read", json!({}), Req::ConfigRead, o);
                } else {
                    self.start_thread(o);
                }
            }
            Req::ConfigRead => {
                let theirs = r["config"]["developer_instructions"].as_str().map(str::to_string);
                self.start_thread_with(theirs.as_deref(), o);
            }
            Req::ModelList => {
                self.efforts = r["data"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .flat_map(|m| {
                                let levels: Vec<String> = m["supportedReasoningEfforts"].as_array().into_iter().flatten().filter_map(|e| e["reasoningEffort"].as_str().map(str::to_string)).collect();
                                let v = (levels, m["defaultReasoningEffort"].as_str().map(str::to_string));
                                [&m["id"], &m["model"]].into_iter().filter_map(|k| k.as_str()).map(|k| (k.to_string(), v.clone())).collect::<Vec<_>>()
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                self.models = r["data"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter(|m| m["hidden"].as_bool() != Some(true))
                            .filter_map(|m| {
                                let id = m["id"].as_str().or(m["model"].as_str())?;
                                Some(ModelOption { id: id.to_string(), label: m["displayName"].as_str().unwrap_or(id).to_string() })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                self.ready(o);
            }
            Req::Thread => {
                let tid = r["thread"]["id"].as_str().map(str::to_string);
                if let Some(m) = r["model"].as_str() {
                    self.model = m.to_string();
                }
                if self.next_effort.is_none() {
                    self.effort = r["reasoningEffort"].as_str().map(str::to_string);
                }
                self.approval = approval_name(&r["approvalPolicy"]).unwrap_or(std::mem::take(&mut self.approval));
                if let Some(s) = sandbox_name(&r["sandbox"]) {
                    self.sandbox = s;
                }
                // A rewind: the later turns leave before the thread is ready, so nothing typed meanwhile reaches the
                // conversation it had (prompts wait in the queue, as before any thread).
                if let Some(t) = tid.clone().filter(|t| Some(t) == self.resume.as_ref())
                    && let Some((before, ticket)) = self.revert.take()
                {
                    self.request("thread/revert", json!({"threadId": t, "beforeTurnId": before}), Req::Revert(t, ticket), o);
                    return;
                }
                self.thread_id = tid;
                self.opened(o);
            }
            Req::Revert(t, ticket) => {
                set_revert_outcome(ticket, Ok(()));
                self.thread_id = Some(t);
                self.opened(o);
            }
            Req::Turn(_) => {
                if let Some(t) = r["turn"]["id"].as_str() {
                    self.turn_id = Some(t.to_string());
                }
                self.flush_notes(o);
            }
            Req::Steer(_) | Req::Other(_) => {}
        }
    }

    fn on_server_request(&mut self, v: &Value, o: &mut Out) {
        let id = v["id"].clone();
        let p = &v["params"];
        let rid = match &id {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let method = v["method"].as_str().unwrap_or("");
        // Nothing of an earlier request under this id stays.
        self.remember.remove(&rid);
        self.asks.remove(&rid);
        let remember = approval_options(method, p);
        let options: Vec<RememberOption> = remember.iter().map(|(o, _)| o.clone()).collect();
        let perm = |tool: &str, summary: String, input: Value| ChatEventKind::PermissionRequest { request_id: rid.clone(), tool: tool.to_string(), summary, input, remember: options.clone() };
        let ev = match method {
            "item/commandExecution/requestApproval" => {
                let cmd = p["command"].as_str().map(unwrap_shell).unwrap_or_default();
                self.perms.insert(rid.clone(), (id, PermKind::V2));
                self.remember.insert(rid.clone(), remember);
                let mut input = json!({"command": cmd, "cwd": p["cwd"], "reason": p["reason"]});
                // A managed-network prompt: the host the command wants to reach.
                if let Some(h) = p["networkApprovalContext"]["host"].as_str() {
                    input["network_host"] = json!(h);
                }
                if !p["additionalPermissions"].is_null() {
                    input["additional_permissions"] = p["additionalPermissions"].clone();
                }
                perm("shell", tool_line("shell", &cmd), input)
            }
            "item/fileChange/requestApproval" => {
                let changes = self.file_changes.get(p["itemId"].as_str().unwrap_or("")).cloned().unwrap_or_default();
                self.perms.insert(rid.clone(), (id, PermKind::V2));
                self.remember.insert(rid.clone(), remember);
                perm("apply_patch", patch_line(&changes), patch_input(changes, p))
            }
            "execCommandApproval" => {
                let cmd = p["command"].as_array().map(|a| argv_line(a)).unwrap_or_default();
                self.perms.insert(rid.clone(), (id, PermKind::Legacy));
                self.remember.insert(rid.clone(), remember);
                perm("shell", tool_line("shell", &cmd), json!({"command": cmd, "cwd": p["cwd"], "reason": p["reason"]}))
            }
            "applyPatchApproval" => {
                let changes = legacy_patch_changes(&p["fileChanges"]);
                self.perms.insert(rid.clone(), (id, PermKind::Legacy));
                self.remember.insert(rid.clone(), remember);
                perm("apply_patch", patch_line(&changes), patch_input(changes, p))
            }
            "item/tool/requestUserInput" if p["questions"].as_array().is_some_and(|q| !q.is_empty()) => {
                let questions = parse_questions(&p["questions"]);
                self.perms.insert(rid.clone(), (id, PermKind::Question(questions.iter().map(|q| q.id.clone()).collect())));
                ChatEventKind::Question { request_id: rid.clone(), questions }
            }
            m => {
                // Elicitations, extra-permission grants, client tools:
                // nothing here can answer them faithfully, so decline at once
                // rather than leave the turn hanging.
                o.write(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "not supported by coool"}}));
                if matches!(m, "item/tool/requestUserInput" | "mcpServer/elicitation/request" | "item/permissions/requestApproval") {
                    o.ev(ChatEventKind::needs_terminal(format!("Codex asked for input this chat can't give ({m}); continue in the terminal")));
                }
                return;
            }
        };
        if let ChatEventKind::PermissionRequest { request_id, tool, input, .. } = &ev {
            self.asks.insert(request_id.clone(), ask_digest(tool, input));
        }
        o.ev(ev);
        o.ev(ChatEventKind::State { state: ChatState::WaitingPermission });
    }

    fn on_item(&mut self, started: bool, p: &Value, o: &mut Out) {
        let item = &p["item"];
        let parent = self.parent_for(&p["threadId"]);
        let id = item["id"].as_str().unwrap_or("").to_string();
        let ty = item["type"].as_str().unwrap_or("");
        if ty == "contextCompaction" && parent.is_none() {
            o.ev(ChatEventKind::Compacting { active: started });
        }
        if ty == "collabAgentToolCall" {
            // A subagent's steps nest under the call that spawned it; `wait` / `sendInput` name it too but don't own it.
            let spawn = item["tool"] == "spawnAgent";
            for t in item["receiverThreadIds"].as_array().into_iter().flatten().filter_map(|t| t.as_str()) {
                if spawn || !self.child_threads.contains_key(t) {
                    self.child_threads.insert(t.to_string(), id.clone());
                }
            }
            if item["tool"] == "spawnAgent" {
                self.last_spawn = Some(id.clone());
            }
        }
        if ty == "fileChange" {
            self.file_changes.insert(id.clone(), patch_changes(&item["changes"]));
        }
        match ty {
            // A steering note reaching the agent (its clientUserMessageId comes back as clientId).
            "userMessage" if started && parent.is_none() => {
                let Some(cid) = item["clientId"].as_str() else { return };
                if let Some(i) = self.late.iter().position(|n| n.id == cid).filter(|_| self.notes.get(cid).is_none()) {
                    // Shown unused when its turn ended, yet the agent has it: delivered after all.
                    self.notes.list.push(self.late.remove(i));
                    self.notes.settle(cid, SteerState::PickedUp, None, &mut self.user_n, o);
                    return;
                }
                let Some(n) = self.notes.get(cid) else { return };
                let (state, tool) = if !n.own_turn {
                    (SteerState::PickedUp, self.last_tool.clone())
                } else if n.now {
                    (SteerState::Interrupted, n.cut.clone())
                } else {
                    (SteerState::PickedUp, None)
                };
                self.notes.settle(cid, state, tool, &mut self.user_n, o);
            }
            "agentMessage" if !started => {
                let text = item["text"].as_str().unwrap_or("").to_string();
                if !text.is_empty() {
                    o.ev(ChatEventKind::AssistantMessage { id, text, model: self.model.clone(), parent_tool_id: parent });
                }
            }
            // `subAgentActivity` only says a subagent started / was messaged / was interrupted: its spawn is already the
            // `collabAgentToolCall` step, and its own steps nest under that.
            "agentMessage" | "userMessage" | "reasoning" | "plan" | "hookPrompt" | "contextCompaction" | "enteredReviewMode" | "exitedReviewMode" | "subAgentActivity" => {}
            _ => {
                let Some((name, summary, input)) = tool_view(item) else { return };
                if started && parent.is_none() {
                    self.last_tool = Some(id.clone());
                }
                if started || !self.started_tools.contains(&id) {
                    self.started_tools.insert(id.clone());
                    o.ev(ChatEventKind::ToolStart { id: id.clone(), name, summary, input, parent_tool_id: parent });
                }
                if !started {
                    let (ok, output) = tool_result(item);
                    let end = ChatEventKind::ToolEnd { id: id.clone(), ok, output: clip(&output, MAX_OUTPUT), artifact: None, pictures: crate::media::pictures_in(&item["result"]).filter(|_| ok && ty == "mcpToolCall") };
                    // `spawnAgent` returns as soon as the agent starts: its card stays running until the agent's turn ends.
                    let kids: Vec<String> = item["receiverThreadIds"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_string)).collect();
                    if ty == "collabAgentToolCall" && item["tool"] == "spawnAgent" && ok && !kids.is_empty() {
                        for k in kids {
                            self.spawn_ends.insert(k, end.clone());
                        }
                    } else {
                        o.ev(end);
                    }
                }
            }
        }
    }

    fn on_notification(&mut self, v: &Value, o: &mut Out) {
        let p = &v["params"];
        match v["method"].as_str().unwrap_or("") {
            "turn/started" if self.is_main(&p["threadId"]) => {
                self.turn_id = p["turn"]["id"].as_str().map(str::to_string);
                self.in_turn = true;
                self.limit_shown = false;
                self.last_tool = None;
                self.flush_notes(o);
                o.ev(ChatEventKind::State { state: self.state() });
            }
            // The plan tool's whole list after each change: shown as an `update_plan` step.
            "turn/plan/updated" if self.is_main(&p["threadId"]) => {
                self.plans += 1;
                let id = format!("plan-{}-{}", p["turnId"].as_str().unwrap_or(""), self.plans);
                let input = plan_input(p);
                let n = input["plan"].as_array().map_or(0, Vec::len);
                o.ev(ChatEventKind::ToolStart { id: id.clone(), name: "update_plan".into(), summary: format!("update_plan · {n} steps"), input, parent_tool_id: None });
                o.ev(ChatEventKind::ToolEnd { id, ok: true, output: String::new(), artifact: None, pictures: None });
            }
            "turn/completed" if self.is_main(&p["threadId"]) => {
                let t = &p["turn"];
                let status = t["status"].as_str().unwrap_or("");
                if status == "failed" && !self.limit(&t["error"], o) {
                    let msg = t["error"]["message"].as_str().unwrap_or("The turn failed");
                    o.ev(ChatEventKind::notice(NoticeLevel::Error, msg));
                }
                self.in_turn = false;
                self.turn_id = None;
                self.perms.clear();
                self.remember.clear();
                self.end_spawns(None, o);
                if let Some(id) = t["id"].as_str().filter(|id| status == "completed" && !id.is_empty()) {
                    o.ev(ChatEventKind::ForkPoint { at: id.to_string() });
                }
                o.ev(ChatEventKind::TurnEnd { duration_ms: t["durationMs"].as_u64().unwrap_or(0), ok: status == "completed" });
                self.notes_at_turn_end(status == "interrupted", o);
                o.ev(ChatEventKind::State { state: self.state() });
            }
            // A subagent's turn ended: the call that spawned it is done.
            "turn/completed" => {
                if let Some(t) = p["threadId"].as_str() {
                    self.end_spawns(Some(t), o);
                }
            }
            "item/started" => self.on_item(true, p, o),
            "item/completed" => self.on_item(false, p, o),
            "item/agentMessage/delta" => {
                let text = p["delta"].as_str().unwrap_or("").to_string();
                if !text.is_empty() {
                    o.ev(ChatEventKind::TextDelta { message_id: p["itemId"].as_str().unwrap_or("").to_string(), text, parent_tool_id: self.parent_for(&p["threadId"]) });
                }
            }
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                let text = p["delta"].as_str().unwrap_or("").to_string();
                if !text.is_empty() {
                    o.ev(ChatEventKind::ThinkingDelta { message_id: p["itemId"].as_str().unwrap_or("").to_string(), text, parent_tool_id: self.parent_for(&p["threadId"]) });
                }
            }
            "thread/tokenUsage/updated" if self.is_main(&p["threadId"]) => {
                let u = &p["tokenUsage"];
                let g = |o: &Value, k: &str| o[k].as_u64().unwrap_or(0);
                let (tot, last) = (&u["total"], &u["last"]);
                let cached = g(tot, "cachedInputTokens");
                let tokens = Tokens {
                    input: g(tot, "inputTokens").saturating_sub(cached),
                    cached,
                    output: g(tot, "outputTokens"),
                    context: g(last, "inputTokens"),
                    turn_output: 0,
                    total: 0,
                    turn_start: None,
                };
                if let Some(w) = u["modelContextWindow"].as_u64() {
                    self.context_window = Some(w);
                }
                o.ev(ChatEventKind::Usage { model: self.model.clone(), tokens, context_window: self.context_window });
                self.ready(o);
            }
            "thread/settings/updated" if self.is_main(&p["threadId"]) => {
                let s = &p["threadSettings"];
                if let Some(m) = s["model"].as_str() {
                    self.model = m.to_string();
                }
                if let Some(a) = approval_name(&s["approvalPolicy"]) {
                    self.approval = a;
                }
                if let Some(sb) = sandbox_name(&s["sandboxPolicy"]) {
                    self.sandbox = sb;
                }
                self.ready(o);
            }
            "model/rerouted" if self.is_main(&p["threadId"]) => {
                if let Some(m) = p["toModel"].as_str() {
                    self.model = m.to_string();
                    o.ev(ChatEventKind::notice(NoticeLevel::Info, format!("Switched to {m}")));
                    self.ready(o);
                }
            }
            "thread/compacted" => o.ev(ChatEventKind::notice(NoticeLevel::Info, "Conversation compacted")),
            "account/rateLimits/updated" => {
                let (ws, _, _) = crate::usage::parse_codex_snapshot(&p["rateLimits"], now_ms());
                for w in ws {
                    match self.rate_windows.iter_mut().find(|x| x.id == w.id) {
                        Some(x) => *x = w,
                        None => self.rate_windows.push(w),
                    }
                }
            }
            "error" => {
                let msg = p["error"]["message"].as_str().unwrap_or("error").to_string();
                if p["willRetry"].as_bool() == Some(true) {
                    o.ev(ChatEventKind::notice(NoticeLevel::Warn, format!("{msg} (retrying)")));
                } else if self.is_main(&p["threadId"]) && self.limit(&p["error"], o) {
                    // Shown as the limit notice (CHAT_SPEC "Usage limits").
                } else {
                    o.ev(ChatEventKind::notice(NoticeLevel::Error, msg));
                }
            }
            "warning" | "configWarning" | "deprecationNotice" | "guardianWarning" => {
                let msg = p["message"].as_str().or(p["summary"].as_str()).unwrap_or("");
                if !msg.is_empty() {
                    o.ev(ChatEventKind::notice(NoticeLevel::Warn, msg));
                }
            }
            "serverRequest/resolved" => {
                let rid = match &p["requestId"] {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                if self.perms.remove(&rid).is_some() {
                    self.flush_notes(o);
                    o.ev(ChatEventKind::State { state: self.state() });
                }
            }
            _ => {}
        }
    }

    /// A turn error that is the plan's usage limit (`codexErrorInfo: usageLimitExceeded`, or its words): its `limit`
    /// event, once per turn. True when it was one (shown or already shown).
    fn limit(&mut self, err: &Value, o: &mut Out) -> bool {
        let now = now_ms();
        let Some(h) = limit::codex_error(err, &self.rate_windows, now, limit::local_offset(now)) else { return false };
        if !std::mem::replace(&mut self.limit_shown, true) {
            o.ev(h.event(Provider::Codex));
        }
        true
    }

    /// Ends the spawn calls held open for subagent `thread` (all of them: the chat's turn ended or the CLI exited).
    fn end_spawns(&mut self, thread: Option<&str>, o: &mut Out) {
        let ends: Vec<ChatEventKind> = match thread {
            Some(t) => self.spawn_ends.remove(t).into_iter().collect(),
            None => self.spawn_ends.drain().map(|(_, e)| e).collect(),
        };
        let mut done: HashSet<String> = HashSet::new();
        for e in ends {
            if let ChatEventKind::ToolEnd { id, .. } = &e {
                if !done.insert(id.clone()) {
                    continue;
                }
                // One call may have spawned several agents: the first to finish ends it.
                let id = id.clone();
                self.spawn_ends.retain(|_, x| !matches!(x, ChatEventKind::ToolEnd { id: i, .. } if *i == id));
            }
            o.ev(e);
        }
    }

    fn local_status(&self) -> String {
        let mut s = format!("Model: {}\nApprovals: {}", self.model, if self.approval.is_empty() { "default" } else { &self.approval });
        if !self.sandbox.is_empty() {
            s.push_str(&format!("\nSandbox: {}", self.sandbox));
        }
        if let Some(w) = self.context_window {
            s.push_str(&format!("\nContext window: {w}"));
        }
        if let Some(t) = &self.thread_id {
            s.push_str(&format!("\nThread: {t}"));
        }
        s
    }
}

/// What a `thread/resume` / `thread/start` error says about why, from the words Codex uses (0.145):
/// "failed to deserialize stored thread item …: unknown variant `completed`, expected one of …" when the saved
/// thread holds an item kind this Codex doesn't know (a newer one wrote it); "no rollout found for thread id …".
fn open_failure(error: &str) -> OpenFailure {
    let e = error.to_lowercase();
    if e.contains("deserialize stored") || (e.contains("stored thread") && e.contains("unknown variant")) {
        OpenFailure::NewerCli
    } else if e.contains("no rollout found") || e.contains("thread not found") || e.contains("no thread found") {
        OpenFailure::NotFound
    } else {
        OpenFailure::Other
    }
}

/// "coool/0.145.0 (Mac OS 27.0.1; arm64) …" -> "0.145.0".
fn cli_version(user_agent: &str) -> Option<String> {
    let v = user_agent.split_once('/')?.1.split_whitespace().next()?;
    v.chars().next().is_some_and(|c| c.is_ascii_digit()).then(|| v.to_string())
}

fn slash_commands() -> Vec<SlashCommand> {
    [
        ("compact", "Summarize the conversation to free up context"),
        ("review", "Review uncommitted changes (or pass instructions)"),
        ("model", "Choose the model"),
        ("status", "Show model, approvals and context"),
    ]
    .iter()
    .map(|(n, d)| SlashCommand { name: n.to_string(), description: d.to_string() })
    .collect()
}

/// The slash commands with their kind: the few the app-server runs, then the TUI's.
fn command_infos() -> Vec<CommandInfo> {
    let mut out: Vec<CommandInfo> = slash_commands()
        .into_iter()
        .map(|c| CommandInfo { name: c.name, description: c.description, argument_hint: String::new(), aliases: Vec::new(), kind: CommandKind::Command })
        .collect();
    out.extend(TERMINAL_COMMANDS.iter().filter(|n| !matches!(**n, "quit" | "exit")).map(|n| CommandInfo {
        name: n.to_string(),
        description: String::new(),
        argument_hint: String::new(),
        aliases: Vec::new(),
        kind: CommandKind::Terminal,
    }));
    out
}

/// `ToolRequestUserInputQuestion[]` -> questions.
fn parse_questions(v: &Value) -> Vec<Question> {
    v.as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(i, q)| {
            let options: Vec<QuestionOption> = q["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|o| Some(QuestionOption { label: o["label"].as_str()?.to_string(), description: o["description"].as_str().unwrap_or("").to_string() }))
                .collect();
            Some(Question {
                id: q["id"].as_str().map(str::to_string).unwrap_or_else(|| i.to_string()),
                header: q["header"].as_str().unwrap_or("").to_string(),
                question: q["question"].as_str()?.to_string(),
                allow_other: q["isOther"].as_bool().unwrap_or(false) || options.is_empty(),
                options,
                multi_select: false,
                secret: q["isSecret"].as_bool().unwrap_or(false),
            })
        })
        .collect()
}

/// `turn/plan/updated` -> `{plan: [{step, status}], explanation?}`, statuses
/// as `pending | in_progress | completed` (Codex says `inProgress`).
fn plan_input(p: &Value) -> Value {
    let plan: Vec<Value> = p["plan"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            let status = match s["status"].as_str().unwrap_or("pending") {
                "inProgress" | "in_progress" => "in_progress",
                "completed" => "completed",
                _ => "pending",
            };
            json!({"step": s["step"].as_str().unwrap_or(""), "status": status})
        })
        .collect();
    let mut v = json!({"plan": plan});
    if let Some(e) = p["explanation"].as_str().filter(|e| !e.is_empty()) {
        v["explanation"] = json!(e);
    }
    v
}

fn approval_name(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Object(m) => m.keys().next().cloned(),
        _ => None,
    }
}

fn sandbox_name(v: &Value) -> Option<String> {
    let s = v.as_str().or(v["type"].as_str())?;
    Some(
        match s {
            "readOnly" => "read-only",
            "workspaceWrite" => "workspace-write",
            "dangerFullAccess" => "danger-full-access",
            other => other,
        }
        .to_string(),
    )
}

fn sandbox_policy(mode: &str) -> Value {
    match mode {
        "read-only" => json!({"type": "readOnly", "networkAccess": false}),
        "workspace-write" => json!({"type": "workspaceWrite", "writableRoots": [], "networkAccess": false, "excludeTmpdirEnvVar": false, "excludeSlashTmp": false}),
        _ => json!({"type": "dangerFullAccess"}),
    }
}

/// `/bin/zsh -lc 'touch b.txt'` -> `touch b.txt`.
/// Where Codex keeps the exec-policy rules an approval can add.
fn codex_rules_file() -> String {
    let home = std::env::var("CODEX_HOME").ok().filter(|h| !h.is_empty()).map(std::path::PathBuf::from).or_else(|| dirs::home_dir().map(|h| h.join(".codex")));
    home.map(|h| crate::util::home_short(&h.join("rules").join("default.rules").to_string_lossy())).unwrap_or_else(|| "~/.codex/rules/default.rules".into())
}

/// The "don't ask again" decisions an approval request offers, in plain words
/// (chat-only first). v2 command approvals list them in `availableDecisions`;
/// file changes and the legacy requests have a fixed set.
fn approval_options(method: &str, p: &Value) -> Vec<(RememberOption, Value)> {
    let command = method.contains("ommand") || method == "execCommandApproval";
    let legacy = matches!(method, "execCommandApproval" | "applyPatchApproval");
    let cmd = match p["command"].as_str() {
        Some(c) => unwrap_shell(c),
        None => p["command"].as_array().map(|a| argv_line(a)).unwrap_or_default(),
    };
    let proposed = p.get("proposedExecpolicyAmendment").or(p.get("proposed_execpolicy_amendment")).filter(|a| a.as_array().is_some_and(|a| !a.is_empty())).cloned();
    let decisions: Vec<Value> = match p["availableDecisions"].as_array() {
        Some(d) => d.clone(),
        None if legacy => {
            let mut d = vec![json!("approved_for_session")];
            if let Some(a) = &proposed {
                d.push(json!({"approved_execpolicy_amendment": {"proposed_execpolicy_amendment": a}}));
            }
            d
        }
        None => {
            let mut d = vec![json!("acceptForSession")];
            if let (true, Some(a)) = (command, &proposed) {
                d.push(json!({"acceptWithExecpolicyAmendment": {"execpolicy_amendment": a}}));
            }
            d
        }
    };
    let words = |a: &Value| a.as_array().map(|a| argv_line(a)).unwrap_or_default();
    let mut chat = Vec::new();
    let mut saved = Vec::new();
    for d in decisions {
        let opt = |label: String, detail: String, scope: RememberScope, file: Option<String>, rules: Vec<String>| RememberOption { id: String::new(), label, detail, scope, file, mode: None, rules, update: ask_digest("update", &d) };
        match &d {
            Value::String(s) if s == "acceptForSession" || s == "approved_for_session" => {
                let o = if command {
                    let what = if cmd.is_empty() { "this command".to_string() } else { format!("`{}`", crate::util::truncate(&cmd, 60)) };
                    opt(format!("Allow {what} for the rest of this chat"), "Codex won't ask again for this command until the chat ends. Nothing is saved.".into(), RememberScope::Chat, None, Vec::new())
                } else {
                    opt("Allow more edits to these files in this chat".into(), "Codex won't ask again for changes to the same files until the chat ends. Nothing is saved.".into(), RememberScope::Chat, None, Vec::new())
                };
                chat.push((o, d.clone()));
            }
            Value::Object(m) => {
                let amend = m.get("acceptWithExecpolicyAmendment").map(|x| &x["execpolicy_amendment"]).or(m.get("approved_execpolicy_amendment").map(|x| &x["proposed_execpolicy_amendment"]));
                if let Some(a) = amend {
                    let prefix = words(a);
                    if prefix.is_empty() {
                        continue;
                    }
                    let file = codex_rules_file();
                    let parts: Vec<String> = a.as_array().into_iter().flatten().filter_map(|s| s.as_str()).map(|s| format!("{s:?}")).collect();
                    saved.push((
                        opt(
                            format!("Always allow commands starting with `{}`", crate::util::truncate(&prefix, 60)),
                            format!("Saved as a rule in {file}: applies in every project and future Codex session, including ones outside coool."),
                            RememberScope::User,
                            Some(file),
                            vec![format!("prefix_rule(pattern=[{}], decision=\"allow\")", parts.join(", "))],
                        ),
                        d.clone(),
                    ));
                } else if let Some(n) = m.get("applyNetworkPolicyAmendment").map(|x| &x["network_policy_amendment"]).or(m.get("network_policy_amendment").map(|x| &x["network_policy_amendment"])) {
                    let host = n["host"].as_str().unwrap_or("");
                    if n["action"] != "allow" || host.is_empty() {
                        continue;
                    }
                    saved.push((
                        opt(format!("Always allow network access to {host}"), "Saved to Codex's network policy: applies to future Codex sessions, including ones outside coool.".into(), RememberScope::User, None, vec![format!("allow {host}")]),
                        d.clone(),
                    ));
                }
            }
            _ => {}
        }
    }
    let mut out: Vec<(RememberOption, Value)> = chat.into_iter().chain(saved).collect();
    for (i, (o, _)) in out.iter_mut().enumerate() {
        o.id = i.to_string();
    }
    out
}

/// An argument list as one shell line, each word quoted where it needs it: `rm 'a b'` is not `rm a b`.
fn argv_line(argv: &[Value]) -> String {
    argv.iter().map(|w| w.as_str().map_or_else(|| w.to_string(), crate::shells::quote_word)).collect::<Vec<_>>().join(" ")
}

fn unwrap_shell(cmd: &str) -> String {
    for pre in ["/bin/zsh -lc ", "/bin/bash -lc ", "bash -lc ", "zsh -lc ", "/bin/sh -c ", "sh -c "] {
        if let Some(rest) = cmd.strip_prefix(pre) {
            let r = rest.trim();
            if r.len() >= 2 && ((r.starts_with('\'') && r.ends_with('\'')) || (r.starts_with('"') && r.ends_with('"'))) {
                return r[1..r.len() - 1].to_string();
            }
            return r.to_string();
        }
    }
    cmd.to_string()
}

/// A fileChange's `changes` (`[{path, kind: {type, move_path}, diff}]`) in one shape for every surface:
/// `[{path, kind: "add" | "delete" | "update", move_path?, diff}]`, paths as Codex gives them (absolute).
fn patch_changes(v: &Value) -> Vec<Value> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let path = c["path"].as_str()?;
            let kind = c["kind"]["type"].as_str().or(c["kind"].as_str()).unwrap_or("update");
            let mut o = json!({"path": path, "kind": kind, "diff": c["diff"].as_str().unwrap_or("")});
            if let Some(m) = c["kind"]["move_path"].as_str() {
                o["move_path"] = json!(m);
            }
            Some(o)
        })
        .collect()
}

/// Legacy `applyPatchApproval.fileChanges` (`{path: {type: add | delete, content} | {type: update, unified_diff,
/// move_path}}`) in the same shape.
fn legacy_patch_changes(v: &Value) -> Vec<Value> {
    v.as_object()
        .into_iter()
        .flatten()
        .map(|(path, c)| {
            let kind = c["type"].as_str().unwrap_or("update");
            let diff = c["unified_diff"].as_str().or(c["content"].as_str()).unwrap_or("");
            let mut o = json!({"path": path, "kind": kind, "diff": diff});
            if let Some(m) = c["move_path"].as_str() {
                o["move_path"] = json!(m);
            }
            o
        })
        .collect()
}

/// "apply_patch · ~/w/a.rs, ~/w/b.rs".
fn patch_line(changes: &[Value]) -> String {
    let paths: Vec<String> = changes.iter().filter_map(|c| c["path"].as_str().map(crate::util::home_short)).collect();
    tool_line("apply_patch", &paths.join(", "))
}

/// A patch approval's input: every file it writes (`files`, absolute, a move's target too: what the Risky rule
/// checks) and the changes with their diffs (the Needs you page shows them, the AI read sends them).
fn patch_input(changes: Vec<Value>, p: &Value) -> Value {
    let mut files: Vec<String> = Vec::new();
    for c in &changes {
        for k in ["path", "move_path"] {
            if let Some(f) = c[k].as_str().filter(|f| !files.iter().any(|x| x == f)) {
                files.push(f.to_string());
            }
        }
    }
    json!({"files": files, "changes": changes, "reason": p["reason"], "grantRoot": p["grantRoot"]})
}

fn tool_line(name: &str, detail: &str) -> String {
    if detail.is_empty() { name.to_string() } else { format!("{name} · {}", crate::util::one_line(detail, 140)) }
}

/// (name, summary, input) for a tool-like thread item.
fn tool_view(item: &Value) -> Option<(String, String, Value)> {
    let s = |k: &str| item[k].as_str().unwrap_or("").to_string();
    Some(match item["type"].as_str()? {
        "commandExecution" => {
            let cmd = unwrap_shell(&s("command"));
            ("shell".into(), tool_line("shell", &cmd), json!({"command": cmd, "cwd": item["cwd"]}))
        }
        "fileChange" => {
            let paths: Vec<String> = item["changes"].as_array().map(|a| a.iter().filter_map(|c| c["path"].as_str().map(crate::util::home_short)).collect()).unwrap_or_default();
            ("apply_patch".into(), tool_line("apply_patch", &paths.join(", ")), json!({"changes": patch_changes(&item["changes"])}))
        }
        "mcpToolCall" => {
            let name = format!("{}.{}", s("server"), s("tool"));
            (name.clone(), crate::util::tool_summary(&name, &item["arguments"]), item["arguments"].clone())
        }
        "dynamicToolCall" => {
            let name = s("tool");
            (name.clone(), crate::util::tool_summary(&name, &item["arguments"]), item["arguments"].clone())
        }
        "collabAgentToolCall" => {
            // The rollout's names (`spawn_agent`, `wait_agent`, …), which every surface reads as sub-agent calls.
            let name = match s("tool").as_str() {
                "spawnAgent" => "spawn_agent".to_string(),
                "sendInput" => "send_input".into(),
                "resumeAgent" => "resume_agent".into(),
                "wait" => "wait_agent".into(),
                "closeAgent" => "close_agent".into(),
                other => other.to_string(),
            };
            (name.clone(), tool_line(&name, &s("prompt")), json!({"prompt": item["prompt"], "model": item["model"], "receiverThreadIds": item["receiverThreadIds"]}))
        }
        "webSearch" => ("web_search".into(), tool_line("web_search", &s("query")), item.clone()),
        "imageView" => ("view_image".into(), tool_line("view_image", &s("path")), item.clone()),
        "imageGeneration" => ("image_generation".into(), "image_generation".into(), item.clone()),
        "sleep" => ("sleep".into(), "sleep".into(), item.clone()),
        other => (other.to_string(), other.to_string(), item.clone()),
    })
}

fn tool_result(item: &Value) -> (bool, String) {
    let status = item["status"].as_str().unwrap_or("completed");
    match item["type"].as_str().unwrap_or("") {
        "commandExecution" => {
            let ok = status == "completed" && item["exitCode"].as_i64().unwrap_or(0) == 0;
            let mut out = item["aggregatedOutput"].as_str().unwrap_or("").to_string();
            if status == "declined" && out.is_empty() {
                out = "declined".into();
            } else if !ok && out.is_empty() {
                out = format!("exit code {}", item["exitCode"].as_i64().map(|c| c.to_string()).unwrap_or_else(|| status.into()));
            }
            (ok, out)
        }
        "mcpToolCall" => match item["error"]["message"].as_str() {
            Some(e) => (false, e.to_string()),
            None => {
                let text: Vec<&str> = item["result"]["content"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()).collect();
                (status != "failed", text.join("\n"))
            }
        },
        "fileChange" => {
            let paths: Vec<&str> = item["changes"].as_array().into_iter().flatten().filter_map(|c| c["path"].as_str()).collect();
            (status == "completed", paths.join("\n"))
        }
        "dynamicToolCall" => {
            let text: Vec<&str> = item["contentItems"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()).collect();
            (item["success"].as_bool().unwrap_or(status == "completed"), text.join("\n"))
        }
        _ => (!matches!(status, "failed" | "declined" | "errored"), String::new()),
    }
}

impl Backend for Codex {
    fn start(&mut self, o: &mut Out) {
        let info = json!({"name": self.client_name, "title": "coool", "version": env!("CARGO_PKG_VERSION")});
        self.request("initialize", json!({"clientInfo": info, "capabilities": null}), Req::Init, o);
    }

    fn on_line(&mut self, line: &str, o: &mut Out) {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return };
        let has_id = v.get("id").is_some_and(|i| !i.is_null());
        if has_id && v.get("method").is_some() {
            self.on_server_request(&v, o);
        } else if has_id {
            self.on_response(&v, o);
        } else if v.get("method").is_some() {
            self.on_notification(&v, o);
        }
    }

    fn send(&mut self, text: &str, atts: &[crate::attach::Attachment], o: &mut Out) -> Result<()> {
        if self.open_failed {
            bail!(OPEN_FAILED_SEND);
        }
        if let Some((name, args)) = slash_command(text).filter(|_| atts.is_empty()) {
            match name {
                "compact" | "review" => {
                    let Some(tid) = self.thread_id.clone() else { bail!("the chat is still starting") };
                    if name == "compact" {
                        self.request("thread/compact/start", json!({"threadId": tid}), Req::Other("compact"), o);
                    } else {
                        let target = if args.is_empty() { json!({"type": "uncommittedChanges"}) } else { json!({"type": "custom", "instructions": args}) };
                        self.request("review/start", json!({"threadId": tid, "target": target}), Req::Other("start the review"), o);
                    }
                    self.user_n += 1;
                    o.ev(ChatEventKind::UserMessage { id: format!("u{}", self.user_n), text: text.to_string(), steer: false, note_id: None, attachments: Vec::new() });
                    return Ok(());
                }
                "model" if !args.is_empty() => {
                    self.set_model(args, o)?;
                    o.ev(ChatEventKind::notice(NoticeLevel::Info, format!("Model set to {args}")));
                    return Ok(());
                }
                "model" | "status" => {
                    o.ev(ChatEventKind::notice(NoticeLevel::Info, self.local_status()));
                    return Ok(());
                }
                n if TERMINAL_COMMANDS.contains(&n) => {
                    o.ev(ChatEventKind::needs_terminal(format!("/{n} only works in the terminal")));
                    return Ok(());
                }
                // Anything else (e.g. a custom prompt name) goes to the model as typed.
                _ => {}
            }
        }
        // Images go as `localImage` inputs (coool's stored copy), every attachment as a marker line in the text.
        let input = if atts.is_empty() {
            json!([{"type": "text", "text": text, "text_elements": []}])
        } else {
            let dir = crate::attach::store_dir().context("no folder for attachments")?;
            crate::attach::codex_input(&dir, text, atts)?
        };
        self.user_n += 1;
        let id = format!("u{}", self.user_n);
        o.ev(ChatEventKind::UserMessage { id: id.clone(), text: text.to_string(), steer: false, note_id: None, attachments: atts.to_vec() });
        if self.thread_id.is_none() {
            self.queue.push((id, crate::attach::with_markers(text, atts), input));
        } else {
            self.start_turn_input(input, None, o);
        }
        o.ev(ChatEventKind::State { state: self.state() });
        Ok(())
    }

    fn steer(&mut self, note_id: &str, text: &str, now: bool, atts: &[crate::attach::Attachment], o: &mut Out) -> Result<()> {
        if self.open_failed {
            bail!(OPEN_FAILED_SEND);
        }
        // `turn/steer` takes the same input list as `turn/start`: images go in as `localImage` with the note.
        let payload = if atts.is_empty() {
            None
        } else {
            let dir = crate::attach::store_dir().context("no folder for attachments")?;
            Some(crate::attach::codex_input(&dir, text, atts)?)
        };
        // While the person is asked, nothing is cut: the note waits for the answer.
        let now = now && self.perms.is_empty() && self.in_turn;
        self.notes.add_with(note_id, text, now, atts.to_vec(), payload, o);
        self.flush_notes(o);
        o.ev(ChatEventKind::State { state: self.state() });
        Ok(())
    }

    fn cancel_steer(&mut self, note_id: &str, o: &mut Out) -> Result<()> {
        match self.notes.get(note_id) {
            None => bail!("no queued note {note_id} (already delivered or gone)"),
            Some(n) if n.sent => bail!("Codex already has the note and offers no way to take it back; it reaches the agent at its next step"),
            Some(_) => {
                self.notes.settle(note_id, SteerState::Cancelled, None, &mut self.user_n, o);
                Ok(())
            }
        }
    }

    fn interrupt(&mut self, o: &mut Out) -> Result<()> {
        self.queue.clear();
        if self.in_turn {
            self.stopping = true;
        } else {
            self.notes.unused(|_| true, o);
        }
        if let (Some(tid), Some(turn)) = (self.thread_id.clone(), self.turn_id.clone())
            && self.in_turn
        {
            self.request("turn/interrupt", json!({"threadId": tid, "turnId": turn}), Req::Other("interrupt"), o);
        }
        o.ev(ChatEventKind::State { state: self.state() });
        Ok(())
    }

    fn set_model(&mut self, model: &str, o: &mut Out) -> Result<()> {
        if model.trim().is_empty() {
            bail!("empty model");
        }
        if self.model != model {
            // Known again after the next model response.
            self.context_window = None;
        }
        self.model = model.to_string();
        self.next_model = Some(model.to_string());
        // A level the new model doesn't have goes to that model's own default.
        if let Some((levels, default)) = self.efforts.get(model)
            && self.effort.as_ref().is_some_and(|e| !levels.contains(e))
        {
            self.effort = default.clone();
            self.next_effort = default.clone();
        }
        self.ready(o);
        Ok(())
    }

    /// From the next turn on (`turn/start` `effort`), as the model.
    fn set_effort(&mut self, level: Option<&str>, ultracode: Option<bool>, o: &mut Out) -> Result<()> {
        if ultracode.is_some() {
            bail!("ultracode is Claude Code's");
        }
        let Some(level) = level else { return Ok(()) };
        if !self.efforts.get(&self.model).is_some_and(|(l, _)| l.iter().any(|x| x == level)) {
            bail!("{} has no {level} effort", self.model);
        }
        self.effort = Some(level.to_string());
        self.next_effort = Some(level.to_string());
        self.tell_effort(o);
        Ok(())
    }

    fn set_permission_mode(&mut self, mode: &str, o: &mut Out) -> Result<()> {
        let mode = approval_policy(mode);
        if SANDBOX_MODES.contains(&mode) {
            self.sandbox = mode.to_string();
            self.next_sandbox = Some(mode.to_string());
        } else if APPROVAL_POLICIES.contains(&mode) {
            self.approval = mode.to_string();
            self.next_approval = Some(mode.to_string());
        } else {
            bail!("unknown Codex permission mode `{mode}` (approval: {}; sandbox: {})", APPROVAL_POLICIES.join(", "), SANDBOX_MODES.join(", "));
        }
        self.ready(o);
        Ok(())
    }

    fn asked(&self, request_id: &str) -> Option<(String, Vec<RememberOption>)> {
        self.perms.get(request_id).filter(|(_, k)| !matches!(k, PermKind::Question(_)))?;
        let options = self.remember.get(request_id).map(|r| r.iter().map(|(o, _)| o.clone()).collect()).unwrap_or_default();
        Some((self.asks.get(request_id)?.clone(), options))
    }

    fn respond_permission_remember(&mut self, request_id: &str, remember: &str, o: &mut Out) -> Result<()> {
        let Some(decision) = self.remember.get(request_id).and_then(|r| r.iter().find(|(o, _)| o.id == remember)).map(|(_, d)| d.clone()) else {
            bail!("no remember option {remember} for request {request_id}")
        };
        let Some((id, _)) = self.perms.remove(request_id) else { bail!("no pending permission request {request_id}") };
        self.remember.remove(request_id);
        o.write(&json!({"jsonrpc": "2.0", "id": id, "result": {"decision": decision}}));
        self.flush_notes(o);
        o.ev(ChatEventKind::State { state: self.state() });
        Ok(())
    }

    // Not judged (CHAT_SPEC "Harmless file commands"): Codex runs the command string it sent in its own shell, so an
    // approval can't be bound to what runs; its requests always go to the person.

    fn respond_permission(&mut self, request_id: &str, allow: bool, always: bool, o: &mut Out) -> Result<()> {
        // `always`: only an option that stays inside this chat (never a saved rule).
        let chat_only = self.remember.get(request_id).and_then(|r| r.first()).filter(|(r, _)| !r.persistent()).map(|(r, _)| r.id.clone());
        if let (true, true, Some(rid)) = (allow, always, chat_only) {
            return self.respond_permission_remember(request_id, &rid, o);
        }
        let Some((id, kind)) = self.perms.remove(request_id) else { bail!("no pending permission request {request_id}") };
        self.remember.remove(request_id);
        if let PermKind::Question(_) = kind {
            // Declined: an empty answer set (the request has no "decline").
            o.write(&json!({"jsonrpc": "2.0", "id": id, "result": {"answers": {}}}));
            o.ev(ChatEventKind::State { state: self.state() });
            return Ok(());
        }
        let decision = match (kind, allow) {
            (PermKind::V2, true) => json!("accept"),
            (PermKind::V2, false) => json!("decline"),
            (PermKind::Legacy, true) => json!("approved"),
            (PermKind::Legacy, false) => json!({"denied": {"rejection": "The user denied this."}}),
            (PermKind::Question(_), _) => unreachable!("handled above"),
        };
        o.write(&json!({"jsonrpc": "2.0", "id": id, "result": {"decision": decision}}));
        self.flush_notes(o);
        o.ev(ChatEventKind::State { state: self.state() });
        Ok(())
    }

    fn respond_question(&mut self, request_id: &str, answers: &[Vec<String>], o: &mut Out) -> Result<()> {
        let Some((_, PermKind::Question(ids))) = self.perms.get(request_id) else { bail!("no pending question {request_id}") };
        // ToolRequestUserInputResponse: `{"answers": {<question id>: {"answers": [..]}}}`.
        let mut map = serde_json::Map::new();
        for (qid, a) in ids.iter().zip(answers) {
            let picked: Vec<&str> = a.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
            if !picked.is_empty() {
                map.insert(qid.clone(), json!({"answers": picked}));
            }
        }
        if map.is_empty() {
            bail!("answer at least one question, or decline");
        }
        let (id, _) = self.perms.remove(request_id).expect("checked");
        o.write(&json!({"jsonrpc": "2.0", "id": id, "result": {"answers": map}}));
        self.flush_notes(o);
        o.ev(ChatEventKind::State { state: self.state() });
        Ok(())
    }

    fn on_exit(&mut self, o: &mut Out) {
        // Gone before the thread opened, with prompts waiting for it: they never reached the agent, and say so.
        if self.thread_id.is_none() && !self.open_failed && !self.queue.is_empty() {
            let unsent = std::mem::take(&mut self.queue).into_iter().map(|(id, text, _)| UnsentPrompt { id, text }).collect();
            self.open_failed = true;
            o.ev(ChatEventKind::OpenFailed { error: String::new(), reason: OpenFailure::Exited, cli_version: self.cli_version.clone(), resumed: self.resume.is_some(), unsent });
        }
        self.perms.clear();
        self.spawn_ends.clear();
        self.remember.clear();
        self.queue.clear();
        self.notes.unused(|_| true, o);
        if self.in_turn {
            self.in_turn = false;
            o.ev(ChatEventKind::TurnEnd { duration_ms: 0, ok: false });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::testutil::{replay, replay_full};

    fn opts() -> ChatOptions {
        ChatOptions { provider: Provider::Codex, cwd: "/work".into(), resume: None, model: Some("gpt-5.6-luna".into()), permission_mode: Some("untrusted".into()), ladder: None, context: None, account: None, fork: None, safe_commands: None, effort: None, ultracode: None }
    }

    #[test]
    fn a_helper_that_may_edit_gets_the_workspace_sandbox_and_no_other_chat_does() {
        let start = |mode: &str, write: Option<bool>| {
            let ladder = write.map(|write| crate::ladder::Ladder { helper: Some(crate::ladder::HelperOf { parent: 1, depth: 1, devices: None, write }), ..Default::default() });
            Codex::new(&ChatOptions { ladder, permission_mode: Some(mode.into()), ..opts() }).sandbox
        };
        assert_eq!(start("on-request", Some(true)), "workspace-write");
        for (mode, write) in [("on-request", Some(false)), ("on-request", None), ("untrusted", Some(true)), ("never", Some(true))] {
            assert_eq!(start(mode, write), "", "{mode} {write:?}");
        }
    }

    #[test]
    fn mcp_servers_become_config_overrides() {
        let servers = [super::super::McpServer {
            name: "coool-device".into(),
            command: "/Applications/coool.app/Contents/MacOS/coool".into(),
            args: vec!["--coool-device-mcp".into()],
            env: vec![("COOOL_DEVICE_TOKEN".into(), "secret-t\"1".into())],
            allow_all: true,
            tool_timeout_sec: Some(900),
        }];
        let a = mcp_args(&servers);
        // The token goes in codex's own environment, never on its command line.
        assert!(!a.iter().any(|x| x.contains("secret")), "the token is on the command line: {a:?}");
        assert_eq!(mcp_env(&servers), vec![("COOOL_DEVICE_TOKEN".to_string(), "secret-t\"1".to_string())]);
        assert_eq!(
            a,
            vec![
                "-c",
                r#"mcp_servers.coool-device.command="/Applications/coool.app/Contents/MacOS/coool""#,
                "-c",
                r#"mcp_servers.coool-device.args=["--coool-device-mcp"]"#,
                "-c",
                r#"mcp_servers.coool-device.env_vars=["COOOL_DEVICE_TOKEN"]"#,
                "-c",
                r#"mcp_servers.coool-device.default_tools_approval_mode="approve""#,
                "-c",
                "mcp_servers.coool-device.tool_timeout_sec=900",
            ]
        );
    }

    /// `availableDecisions` exactly as Codex 0.145 sent them (untrusted mode):
    /// no session option, only a prefix rule saved for every project.
    #[test]
    fn approval_options_say_what_they_save() {
        let p: Value = serde_json::from_str(r#"{"command":"/bin/zsh -lc 'touch b.txt'","proposedExecpolicyAmendment":["touch","b.txt"],"availableDecisions":["accept",{"acceptWithExecpolicyAmendment":{"execpolicy_amendment":["touch","b.txt"]}},"cancel"]}"#).unwrap();
        let o = approval_options("item/commandExecution/requestApproval", &p);
        assert_eq!(o.len(), 1);
        assert_eq!((o[0].0.label.as_str(), o[0].0.scope), ("Always allow commands starting with `touch b.txt`", RememberScope::User));
        assert!(o[0].0.file.as_deref().unwrap().ends_with("rules/default.rules"));
        assert!(o[0].0.detail.contains("every project"));
        assert_eq!(o[0].1, json!({"acceptWithExecpolicyAmendment": {"execpolicy_amendment": ["touch", "b.txt"]}}));
        // With a session option offered, it comes first.
        let p: Value = serde_json::from_str(r#"{"command":"npm test","availableDecisions":["accept",{"acceptWithExecpolicyAmendment":{"execpolicy_amendment":["npm","test"]}},"acceptForSession","decline"]}"#).unwrap();
        let o = approval_options("item/commandExecution/requestApproval", &p);
        assert_eq!(o.iter().map(|x| x.0.scope).collect::<Vec<_>>(), [RememberScope::Chat, RememberScope::User]);
        assert_eq!(o[0].0.label, "Allow `npm test` for the rest of this chat");
        assert_eq!((o[0].0.id.as_str(), o[1].0.id.as_str()), ("0", "1"));
        // Only accept/decline: nothing to remember.
        let p: Value = serde_json::from_str(r#"{"command":"ls","availableDecisions":["accept","decline"]}"#).unwrap();
        assert!(approval_options("item/commandExecution/requestApproval", &p).is_empty());
        // File changes: the fixed set includes a session option.
        let o = approval_options("item/fileChange/requestApproval", &json!({}));
        assert_eq!((o.len(), o[0].0.scope, o[0].1.clone()), (1, RememberScope::Chat, json!("acceptForSession")));
    }

    /// Ladder on: the person's own `developer_instructions` are read first and the policy goes after them, on
    /// `thread/start` and on `thread/resume` alike. Off: no `config/read`, no instructions.
    #[test]
    fn ladder_policy_rides_on_the_thread_after_the_persons_own() {
        use crate::ladder::{Ladder, Role, Tier};
        let lad = Ladder { tiers: vec![Tier { role: Role::Small, model: "gpt-5.6-luna".into(), label: "GPT-5.6-Luna".into() }], max_parallel: 2, verify_tests: false, ..Default::default() };
        let sent = |o: &Out, method: &str| o.writes.iter().map(|w| serde_json::from_str::<Value>(w).unwrap()).find(|v| v["method"] == method);
        for resume in [None, Some("t-1".to_string())] {
            let mut c = Codex::new(&ChatOptions { ladder: Some(lad.clone()), resume: resume.clone(), ..opts() });
            let mut o = Out::default();
            c.start(&mut o);
            c.on_line(r#"{"jsonrpc":"2.0","id":1,"result":{}}"#, &mut o);
            assert!(sent(&o, "thread/start").is_none() && sent(&o, "thread/resume").is_none(), "waits for config/read");
            let read = sent(&o, "config/read").unwrap();
            let id = read["id"].as_u64().unwrap();
            c.on_line(&format!(r#"{{"jsonrpc":"2.0","id":{id},"result":{{"config":{{"developer_instructions":"Mine first."}}}}}}"#), &mut o);
            let t = sent(&o, if resume.is_some() { "thread/resume" } else { "thread/start" }).unwrap();
            let di = t["params"]["developerInstructions"].as_str().unwrap();
            assert!(di.starts_with("Mine first.\n\n# Ladder"), "{di}");
            assert!(di.contains("`spawn_agent`'s `model`") && di.contains("GPT-5.6-Luna"));
            assert_eq!(t["params"]["approvalPolicy"], "untrusted", "permissions unchanged");
        }
        // A failed config/read still starts the thread, with the policy alone.
        let mut c = Codex::new(&ChatOptions { ladder: Some(lad), ..opts() });
        let mut o = Out::default();
        c.start(&mut o);
        c.on_line(r#"{"jsonrpc":"2.0","id":1,"result":{}}"#, &mut o);
        let id = sent(&o, "config/read").unwrap()["id"].as_u64().unwrap();
        c.on_line(&format!(r#"{{"jsonrpc":"2.0","id":{id},"error":{{"message":"no"}}}}"#), &mut o);
        assert!(sent(&o, "thread/start").unwrap()["params"]["developerInstructions"].as_str().unwrap().starts_with("# Ladder"));
        // Off.
        let mut c = Codex::new(&opts());
        let mut o = Out::default();
        c.start(&mut o);
        c.on_line(r#"{"jsonrpc":"2.0","id":1,"result":{}}"#, &mut o);
        assert!(sent(&o, "config/read").is_none());
        assert!(sent(&o, "thread/start").unwrap()["params"].get("developerInstructions").is_none());
    }

    #[test]
    fn always_never_applies_a_saved_rule() {
        let mut c = Codex::new(&opts());
        let mut o = Out::default();
        let req = |id: u64, dec: &str| format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"item/commandExecution/requestApproval","params":{{"command":"touch b.txt","availableDecisions":{dec}}}}}"#);
        c.on_line(&req(1, r#"["accept",{"acceptWithExecpolicyAmendment":{"execpolicy_amendment":["touch","b.txt"]}},"cancel"]"#), &mut o);
        c.on_line(&req(2, r#"["accept","acceptForSession","decline"]"#), &mut o);
        c.on_line(&req(3, r#"["accept",{"acceptWithExecpolicyAmendment":{"execpolicy_amendment":["touch","b.txt"]}},"cancel"]"#), &mut o);
        let ChatEventKind::PermissionRequest { remember, .. } = o.events.iter().find(|e| matches!(e, ChatEventKind::PermissionRequest { .. })).unwrap() else { panic!() };
        assert_eq!(remember.len(), 1);
        let mut o = Out::default();
        c.respond_permission("1", true, true, &mut o).unwrap();
        c.respond_permission("2", true, true, &mut o).unwrap();
        c.respond_permission_remember("3", "0", &mut o).unwrap();
        let d: Vec<Value> = o.writes.iter().map(|w| serde_json::from_str::<Value>(w).unwrap()["result"]["decision"].clone()).collect();
        assert_eq!(d, [json!("accept"), json!("acceptForSession"), json!({"acceptWithExecpolicyAmendment": {"execpolicy_amendment": ["touch", "b.txt"]}})]);
        assert_eq!(c.state(), ChatState::Idle);
    }

    /// Codex counts its request ids from 0 again in a new run: an answer given for one request must not reach another
    /// under the same id.
    #[test]
    fn an_exact_answer_reaches_only_the_request_it_was_given_for() {
        let req = |cmd: &str, dec: &str| format!(r#"{{"jsonrpc":"2.0","id":0,"method":"item/commandExecution/requestApproval","params":{{"command":"{cmd}","availableDecisions":["accept",{dec},"cancel"]}}}}"#);
        let amend = |w: &str| format!(r#"{{"acceptWithExecpolicyAmendment":{{"execpolicy_amendment":["{w}"]}}}}"#);
        let asked = |c: &mut Codex, l: &str| {
            let mut o = Out::default();
            c.on_line(l, &mut o);
            o.events.iter().find_map(|e| if let ChatEventKind::PermissionRequest { tool, input, remember, .. } = e { Some((ask_digest(tool, input), remember[0].clone())) } else { None }).unwrap()
        };
        let mut c = Codex::new(&opts());
        let (ask, option) = asked(&mut c, &req("touch a", &amend("touch")));
        // Another command, then another rule for the same command, under the same id.
        for (cmd, rule) in [("rm a", "touch"), ("touch a", "rm")] {
            asked(&mut c, &req(cmd, &amend(rule)));
            let mut o = Out::default();
            assert!(answer_exact(&mut c, "0", &ask, &option, &mut o).is_err() && o.writes.is_empty(), "{cmd} {rule}");
            assert!(c.perms.contains_key("0"), "still waits for its own answer");
        }
        asked(&mut c, &req("touch a", &amend("touch")));
        let mut o = Out::default();
        answer_exact(&mut c, "0", &ask, &option, &mut o).unwrap();
        assert!(o.writes[0].contains("execpolicy_amendment"));
        assert!(answer_exact(&mut c, "0", &ask, &option, &mut o).is_err(), "once");
    }

    /// The legacy approval's command is an argument list: which words it has is in what is shown and in the digest.
    #[test]
    fn a_legacy_command_keeps_its_words_apart() {
        let shown = |argv: &str| {
            let mut c = Codex::new(&opts());
            let mut o = Out::default();
            c.on_line(&format!(r#"{{"jsonrpc":"2.0","id":0,"method":"execCommandApproval","params":{{"command":{argv},"cwd":"/p"}}}}"#), &mut o);
            let cmd = o.events.iter().find_map(|e| if let ChatEventKind::PermissionRequest { input, .. } = e { input["command"].as_str().map(str::to_string) } else { None }).unwrap();
            (cmd, c.asked("0").unwrap().0)
        };
        let (one, two) = (shown(r#"["rm","a b"]"#), shown(r#"["rm","a","b"]"#));
        assert_eq!((one.0.as_str(), two.0.as_str()), ("rm 'a b'", "rm a b"));
        assert_ne!(one.1, two.1);
    }

    /// The device server's own record of what a call showed comes with the result's `_meta`, never from its text.
    #[test]
    fn a_result_carries_the_servers_picture_record() {
        let mut c = Codex::new(&opts());
        let mut o = Out::default();
        let item = |meta: &str, status: &str| format!(r#"{{"jsonrpc":"2.0","method":"item/completed","params":{{"threadId":"t","item":{{"type":"mcpToolCall","id":"i-{status}{}","server":"coool-device","tool":"show","status":"{status}","arguments":{{"paths":["a.png","b.png"]}},"result":{{"content":[{{"type":"text","text":"Screenshot saved: /c/shot-1.png"}}],"_meta":{meta}}}}}}}}}"#, meta.len());
        let meta = r#"{"sh.coool/pictures":{"list":[{"key":"0123456789abcdef","name":"a.png","path":"/p/a.png"}]}}"#;
        for l in [item(meta, "completed"), item("null", "completed"), item(meta, "failed")] {
            c.on_line(&l, &mut o);
        }
        let got: Vec<_> = o.events.iter().filter_map(|e| if let ChatEventKind::ToolEnd { pictures, .. } = e { Some(pictures.as_ref().map(|p| p.list[0].name.clone())) } else { None }).collect();
        assert_eq!(got, [Some("a.png".to_string()), None, None]);
    }

    /// Real run: approval of a shell command, an interrupted turn, then a turn
    /// on another model.
    #[test]
    fn fixture_approval_interrupt_model_switch() {
        let mut c = Codex::new(&opts());
        let (evs, writes) = replay_full(&mut c, include_str!("fixtures/codex_approval_interrupt_model.jsonl"));
        let ChatEventKind::Ready { session_id, model, permission_mode, models, .. } = evs.iter().find(|e| matches!(e, ChatEventKind::Ready { .. })).unwrap() else { panic!() };
        assert!(!session_id.is_empty());
        assert_eq!((model.as_str(), permission_mode.as_str()), ("gpt-5.6-luna", "untrusted"));
        let _ = models;
        let perm = evs.iter().find_map(|e| if let ChatEventKind::PermissionRequest { tool, summary, .. } = e { Some((tool.clone(), summary.clone())) } else { None });
        assert_eq!(perm, Some(("shell".into(), "shell · touch b.txt".into())));
        // Both answers (accept, then decline) went back as JSON-RPC responses.
        let answered: Vec<String> = writes
            .iter()
            .map(|w| serde_json::from_str::<Value>(w).unwrap())
            .filter_map(|w| w["result"]["decision"].as_str().map(str::to_string))
            .collect();
        assert_eq!(answered, vec!["accept", "decline"]);
        let ends: Vec<(bool, String)> = evs.iter().filter_map(|e| if let ChatEventKind::ToolEnd { ok, output, .. } = e { Some((*ok, output.clone())) } else { None }).collect();
        assert!(ends.iter().any(|e| e.0));
        assert!(ends.iter().any(|e| !e.0 && e.1 == "declined"), "{ends:?}");
        // turn/start carried the new model; the last answer is attributed to it.
        assert!(writes.iter().any(|w| w.contains("\"turn/start\"") && w.contains("gpt-5.6-terra")));
        assert!(writes.iter().any(|w| w.contains("\"turn/interrupt\"")));
        let ends: Vec<bool> = evs.iter().filter_map(|e| if let ChatEventKind::TurnEnd { ok, .. } = e { Some(*ok) } else { None }).collect();
        assert_eq!(ends, vec![true, true, false, true]);
        let last = evs.iter().rev().find_map(|e| if let ChatEventKind::AssistantMessage { text, model, .. } = e { Some((text.clone(), model.clone())) } else { None });
        assert_eq!(last, Some(("ok".into(), "gpt-5.6-terra".into())));
        let u = evs.iter().rev().find_map(|e| if let ChatEventKind::Usage { tokens, context_window, .. } = e { Some((tokens.clone(), *context_window)) } else { None }).unwrap();
        assert!(u.0.output > 0 && u.0.context > 0);
        assert!(u.1.is_some());
        assert_eq!(c.state(), ChatState::Idle);
    }

    #[test]
    fn prompts_before_thread_are_queued_then_sent() {
        let mut c = Codex::new(&opts());
        let mut o = Out::default();
        c.start(&mut o);
        c.send("hi", &[], &mut o).unwrap();
        assert_eq!(o.writes.len(), 1, "only initialize so far");
        c.on_line(r#"{"id":1,"result":{}}"#, &mut o);
        c.on_line(r#"{"id":3,"result":{"thread":{"id":"t1"},"model":"m","approvalPolicy":"on-request","sandbox":{"type":"workspaceWrite"}}}"#, &mut o);
        let last: Value = serde_json::from_str(o.writes.last().unwrap()).unwrap();
        assert_eq!(last["method"], "turn/start");
        assert_eq!(last["params"]["input"][0]["text"], "hi");
        assert_eq!(c.sandbox, "workspace-write");
        // A second prompt mid-turn steers the running turn.
        c.on_line(r#"{"method":"turn/started","params":{"threadId":"t1","turn":{"id":"turn1"}}}"#, &mut o);
        c.send("also this", &[], &mut o).unwrap();
        let last: Value = serde_json::from_str(o.writes.last().unwrap()).unwrap();
        assert_eq!((last["method"].as_str(), last["params"]["expectedTurnId"].as_str()), (Some("turn/steer"), Some("turn1")));
    }

    /// Images go as `localImage` inputs (coool's stored copy), held with the prompt until the thread exists.
    #[test]
    fn send_with_attachments_adds_local_images() {
        let (store, img, txt) = crate::chat::testutil::attach_fixture("codex");
        let mut c = Codex::new(&opts());
        let mut o = Out::default();
        c.start(&mut o);
        c.send("describe", &[img.clone(), txt], &mut o).unwrap();
        c.on_line(r#"{"id":1,"result":{}}"#, &mut o);
        c.on_line(r#"{"id":3,"result":{"thread":{"id":"t1"},"model":"m","approvalPolicy":"on-request","sandbox":{"type":"workspaceWrite"}}}"#, &mut o);
        let last: Value = serde_json::from_str(o.writes.last().unwrap()).unwrap();
        assert_eq!(last["method"], "turn/start");
        let input = &last["params"]["input"];
        assert!(input[0]["text"].as_str().unwrap().starts_with("describe\n\n<attachment kind=\"image\""));
        assert_eq!(input[1]["type"], "localImage");
        assert!(input[1]["path"].as_str().unwrap().ends_with(&format!("{}.png", img.key.unwrap())));
        let _ = std::fs::remove_dir_all(store);
    }

    /// A note with attachments mid-turn: `turn/steer` with the same input list as a prompt (images as `localImage`).
    #[test]
    fn note_with_attachments_steers_with_local_images() {
        let (store, img, txt) = crate::chat::testutil::attach_fixture("codex-note");
        let mut c = Codex::new(&opts());
        let mut o = Out::default();
        c.start(&mut o);
        c.send("go", &[], &mut o).unwrap();
        c.on_line(r#"{"id":1,"result":{}}"#, &mut o);
        c.on_line(r#"{"id":3,"result":{"thread":{"id":"t1"},"model":"m","approvalPolicy":"on-request","sandbox":{"type":"workspaceWrite"}}}"#, &mut o);
        c.on_line(r#"{"method":"turn/started","params":{"threadId":"t1","turn":{"id":"turn1"}}}"#, &mut o);
        let mut o = Out::default();
        c.steer("n1", "also this", false, &[img.clone(), txt], &mut o).unwrap();
        let last: Value = serde_json::from_str(o.writes.last().unwrap()).unwrap();
        assert_eq!((last["method"].as_str(), last["params"]["clientUserMessageId"].as_str()), (Some("turn/steer"), Some("n1")));
        let input = &last["params"]["input"];
        assert!(input[0]["text"].as_str().unwrap().contains(r#"name="notes.txt""#));
        assert_eq!(input[1]["type"], "localImage");
        assert!(input[1]["path"].as_str().unwrap().ends_with(&format!("{}.png", img.key.unwrap())));
        let _ = std::fs::remove_dir_all(store);
    }

    /// CHAT_SPEC "Carrying a chat on": a fork is `thread/fork` on the source (through a turn when given).
    #[test]
    fn fork_opens_a_new_thread_and_turns_report_fork_points() {
        let sent = |o: &Out, method: &str| o.writes.iter().map(|w| serde_json::from_str::<Value>(w).unwrap()).find(|v| v["method"] == method);
        let mut c = Codex::new(&ChatOptions { resume: Some("t-src".into()), fork: Some(Fork { at: Some("turn-2".into()) }), ..opts() });
        let mut o = Out::default();
        c.start(&mut o);
        c.on_line(r#"{"id":1,"result":{"userAgent":"coool/0.175.0 (Mac OS 27.0.1; arm64)"}}"#, &mut o);
        assert!(sent(&o, "thread/resume").is_none(), "never the source thread itself");
        let f = sent(&o, "thread/fork").unwrap();
        assert_eq!((f["params"]["threadId"].as_str(), f["params"]["lastTurnId"].as_str(), f["params"]["cwd"].as_str()), (Some("t-src"), Some("turn-2"), Some("/work")));
        let id = f["id"].as_u64().unwrap();
        let mut o = Out::default();
        c.on_line(&format!(r#"{{"id":{id},"result":{{"thread":{{"id":"t-new","forkedFromId":"t-src"}},"model":"gpt-5.6-luna","approvalPolicy":"untrusted","sandbox":{{"type":"readOnly"}}}}}}"#), &mut o);
        assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::Ready { session_id, .. } if session_id == "t-new")), "{:?}", o.events);
        // The whole thread: no lastTurnId.
        let mut w = Codex::new(&ChatOptions { resume: Some("t-src".into()), fork: Some(Fork::default()), ..opts() });
        let mut o = Out::default();
        w.start(&mut o);
        w.on_line(r#"{"id":1,"result":{"userAgent":"coool/0.175.0"}}"#, &mut o);
        assert!(sent(&o, "thread/fork").unwrap()["params"].get("lastTurnId").is_none());
        // A completed turn reports its id as a fork point, right before turn_end; a failed one doesn't.
        let mut o = Out::default();
        c.on_line(r#"{"method":"turn/started","params":{"threadId":"t-new","turn":{"id":"turn-9"}}}"#, &mut o);
        c.on_line(r#"{"method":"turn/completed","params":{"threadId":"t-new","turn":{"id":"turn-9","status":"completed","durationMs":10}}}"#, &mut o);
        let at = o.events.iter().position(|e| matches!(e, ChatEventKind::ForkPoint { at } if at == "turn-9")).expect("fork point");
        assert!(matches!(o.events[at + 1], ChatEventKind::TurnEnd { ok: true, .. }));
        let mut o = Out::default();
        c.on_line(r#"{"method":"turn/started","params":{"threadId":"t-new","turn":{"id":"turn-10"}}}"#, &mut o);
        c.on_line(r#"{"method":"turn/completed","params":{"threadId":"t-new","turn":{"id":"turn-10","status":"interrupted","durationMs":10}}}"#, &mut o);
        assert!(!o.events.iter().any(|e| matches!(e, ChatEventKind::ForkPoint { .. })));
    }

    /// CHAT_SPEC "Rewind": the restart after a rewind resumes the thread, then `thread/revert {threadId, beforeTurnId}`
    /// before the chat is ready; a prompt typed meanwhile waits for it. Once only: the next start resumes it as it is.
    #[test]
    fn rewind_reverts_the_resumed_thread_before_it_is_ready() {
        let sent = |o: &Out, method: &str| o.writes.iter().map(|w| serde_json::from_str::<Value>(w).unwrap()).find(|v| v["method"] == method);
        let ticket = revert_once("t-rw-ok", "turn-4");
        let mut c = Codex::new(&ChatOptions { resume: Some("t-rw-ok".into()), ..opts() });
        let mut o = Out::default();
        c.start(&mut o);
        c.on_line(r#"{"id":1,"result":{"userAgent":"coool/0.175.0"}}"#, &mut o);
        let r = sent(&o, "thread/resume").unwrap();
        assert_eq!(r["params"]["excludeTurns"], true, "no full-history hydration (0.177 deprecates it for paginated threads)");
        assert!(sent(&o, "thread/revert").is_none(), "not before the thread is open");
        let id = r["id"].as_u64().unwrap();
        let mut o = Out::default();
        c.on_line(&format!(r#"{{"id":{id},"result":{{"thread":{{"id":"t-rw-ok","historyMode":"paginated"}},"model":"gpt-5.6-luna","approvalPolicy":"untrusted","sandbox":{{"type":"readOnly"}}}}}}"#), &mut o);
        let v = sent(&o, "thread/revert").unwrap();
        assert_eq!(v["params"], json!({"threadId": "t-rw-ok", "beforeTurnId": "turn-4"}));
        assert!(!o.events.iter().any(|e| matches!(e, ChatEventKind::Ready { .. })), "not ready until the turns are gone");
        assert_eq!(take_revert_outcome(ticket), None);
        // Typed while Codex reverts: held, sent once it answers.
        c.send("try again", &[], &mut o).unwrap();
        assert!(sent(&o, "turn/start").is_none());
        let rid = v["id"].as_u64().unwrap();
        let mut o = Out::default();
        c.on_line(&format!(r#"{{"id":{rid},"result":{{"thread":{{"id":"t-rw-ok","turns":[]}},"turnsBackwardsCursor":null,"itemsBackwardsCursor":null}}}}"#), &mut o);
        assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::Ready { session_id, .. } if session_id == "t-rw-ok")));
        assert_eq!(sent(&o, "turn/start").unwrap()["params"]["threadId"], "t-rw-ok");
        assert_eq!(take_revert_outcome(ticket), Some(Ok(())));
        assert_eq!(take_revert_outcome(ticket), None, "read once");
        // The next start of that thread resumes it as it is.
        let mut n = Codex::new(&ChatOptions { resume: Some("t-rw-ok".into()), ..opts() });
        let mut o = Out::default();
        n.start(&mut o);
        n.on_line(r#"{"id":1,"result":{}}"#, &mut o);
        let id = sent(&o, "thread/resume").unwrap()["id"].as_u64().unwrap();
        n.on_line(&format!(r#"{{"id":{id},"result":{{"thread":{{"id":"t-rw-ok"}}}}}}"#), &mut o);
        assert!(sent(&o, "thread/revert").is_none());
        // A fork never reverts its source.
        revert_once("t-rw-src", "turn-1");
        let f = Codex::new(&ChatOptions { resume: Some("t-rw-src".into()), fork: Some(Fork::default()), ..opts() });
        assert!(f.revert.is_none());
        assert_eq!(take_revert("t-rw-src").map(|r| r.0).as_deref(), Some("turn-1"));
    }

    /// A refused revert (a legacy thread: "thread/revert only supports paginated threads") leaves the thread whole: the
    /// chat opens on it anyway and says the agent still remembers the turns; the rewind hears the error.
    #[test]
    fn a_refused_revert_opens_the_thread_whole_and_says_so() {
        let sent = |o: &Out, method: &str| o.writes.iter().map(|w| serde_json::from_str::<Value>(w).unwrap()).find(|v| v["method"] == method);
        let ticket = revert_once("t-rw-no", "turn-2");
        // An earlier rewind of the same thread, still waiting, never takes this one's answer.
        let earlier = 0;
        let mut c = Codex::new(&ChatOptions { resume: Some("t-rw-no".into()), ..opts() });
        let mut o = Out::default();
        c.start(&mut o);
        c.on_line(r#"{"id":1,"result":{}}"#, &mut o);
        let id = sent(&o, "thread/resume").unwrap()["id"].as_u64().unwrap();
        c.on_line(&format!(r#"{{"id":{id},"result":{{"thread":{{"id":"t-rw-no"}}}}}}"#), &mut o);
        let rid = sent(&o, "thread/revert").unwrap()["id"].as_u64().unwrap();
        let mut o = Out::default();
        c.on_line(&format!(r#"{{"id":{rid},"error":{{"code":-32600,"message":"thread/revert only supports paginated threads"}}}}"#), &mut o);
        assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::Ready { session_id, .. } if session_id == "t-rw-no")));
        assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::Notice { level: NoticeLevel::Error, text, .. } if text.contains("still remembers"))), "{:?}", o.events);
        assert!(!o.close, "the chat goes on");
        assert_eq!(take_revert_outcome(earlier), None);
        assert_eq!(take_revert_outcome(ticket), Some(Err("thread/revert only supports paginated threads".into())));
    }

    /// The owner's case: a resumed thread an older Codex can't read. The chat ends for good: no working state, the
    /// prompt typed meanwhile comes back as not sent, the app-server is told to exit, later sends are refused.
    #[test]
    fn resume_error_ends_the_chat_and_returns_queued_prompts() {
        let sent = |o: &Out, method: &str| o.writes.iter().map(|w| serde_json::from_str::<Value>(w).unwrap()).find(|v| v["method"] == method);
        let mut c = Codex::new(&ChatOptions { resume: Some("t-old".into()), model: None, ..opts() });
        let mut o = Out::default();
        c.start(&mut o);
        c.on_line(r#"{"id":1,"result":{"userAgent":"coool/0.145.0 (Mac OS 27.0.1; arm64) Apple_Terminal/488 (coool; 0)"}}"#, &mut o);
        let resume = sent(&o, "thread/resume").unwrap();
        assert_eq!(resume["params"]["threadId"], "t-old");
        c.send("hey", &[], &mut o).unwrap();
        assert_eq!(c.state(), ChatState::Working, "held for the thread");
        // model/list answered before the thread: nothing to announce yet.
        let list = sent(&o, "model/list").unwrap()["id"].as_u64().unwrap();
        c.on_line(&format!(r#"{{"id":{list},"result":{{"data":[{{"id":"gpt-5.6-sol","displayName":"GPT-5.6-Sol"}}]}}}}"#), &mut o);
        let err = "failed to deserialize stored thread item subagent-completed-019a: unknown variant `completed`, expected one of `started`, `interacted`, `interrupted`";
        let id = resume["id"].as_u64().unwrap();
        let mut o = Out::default();
        c.on_line(&format!(r#"{{"id":{id},"error":{{"code":-32600,"message":"{}"}}}}"#, err.replace('`', "\\u0060")), &mut o);
        let failed = o.events.iter().find_map(|e| if let ChatEventKind::OpenFailed { error, reason, cli_version, resumed, unsent } = e { Some((error.clone(), *reason, cli_version.clone(), *resumed, unsent.clone())) } else { None });
        let (error, reason, version, resumed, unsent) = failed.expect("open_failed");
        assert_eq!(error, err);
        assert_eq!((reason, version.as_deref(), resumed), (OpenFailure::NewerCli, Some("0.145.0"), true));
        assert_eq!(unsent, vec![UnsentPrompt { id: "u1".into(), text: "hey".into() }]);
        assert!(matches!(o.events.last(), Some(ChatEventKind::State { state: ChatState::Idle })), "{:?}", o.events);
        assert!(!o.events.iter().any(|e| matches!(e, ChatEventKind::Ready { .. } | ChatEventKind::Notice { .. })), "no ready, no second notice: {:?}", o.events);
        assert!(o.close, "the app-server is asked to exit");
        assert!(o.writes.is_empty(), "no turn started: {:?}", o.writes);
        assert_eq!(c.state(), ChatState::Idle);
        // Later sends and notes are refused, saying why.
        let mut o = Out::default();
        let e = c.send("still there?", &[], &mut o).unwrap_err().to_string();
        assert!(e.contains("couldn't be opened") && e.contains("new chat"), "{e}");
        assert!(c.steer("n1", "and this", false, &[], &mut o).is_err());
        assert!(o.events.is_empty() && o.writes.is_empty());
        // The exit that follows reports nothing twice.
        c.on_exit(&mut o);
        assert!(!o.events.iter().any(|e| matches!(e, ChatEventKind::OpenFailed { .. } | ChatEventKind::TurnEnd { .. })), "{:?}", o.events);
    }

    #[test]
    fn open_errors_are_told_apart() {
        assert_eq!(open_failure("no rollout found for thread id 0199a0b0-0000-7000-8000-000000000001"), OpenFailure::NotFound);
        assert_eq!(open_failure("failed to deserialize stored thread item x: unknown variant `completed`, expected one of `started`"), OpenFailure::NewerCli);
        // A parameter Codex refuses is not a newer thread.
        assert_eq!(open_failure("Invalid request: unknown variant `on-failure`, expected one of `untrusted`, `on-request`, `never`"), OpenFailure::Other);
        assert_eq!(cli_version("coool_probe/0.145.0 (Mac OS 27.0.1; arm64) Apple_Terminal/488"), Some("0.145.0".into()));
        assert_eq!(cli_version("weird"), None);
        // A new chat whose thread/start fails ends the same way (not a resume), and so does a failed initialize.
        let mut c = Codex::new(&opts());
        let mut o = Out::default();
        c.start(&mut o);
        c.on_line(r#"{"id":1,"error":{"message":"boom"}}"#, &mut o);
        assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::OpenFailed { resumed: false, reason: OpenFailure::Other, .. })));
        assert!(o.close);
        // The CLI gone before the thread opened, a prompt waiting: not sent, said once.
        let mut c = Codex::new(&opts());
        let mut o = Out::default();
        c.start(&mut o);
        c.send("hi", &[], &mut o).unwrap();
        let mut o = Out::default();
        c.on_exit(&mut o);
        let ChatEventKind::OpenFailed { reason, unsent, error, .. } = &o.events[0] else { panic!("{:?}", o.events) };
        assert_eq!((*reason, unsent.len(), error.as_str()), (OpenFailure::Exited, 1, ""));
    }

    /// CHAT_SPEC "Effort": the level goes with the next turn only once, and a model without it falls back to its own.
    #[test]
    fn effort_goes_with_the_next_turn() {
        let mut c = Codex::new(&opts());
        let mut o = Out::default();
        let m = |id: &str, l: &[&str], d: &str| (id.to_string(), (l.iter().map(|s| s.to_string()).collect(), Some(d.to_string())));
        c.efforts = HashMap::from([m("a", &["low", "high", "ultra"], "low"), m("b", &["low", "medium"], "medium")]);
        c.model = "a".into();
        c.thread_id = Some("t".into());
        assert!(c.set_effort(Some("max"), None, &mut o).is_err(), "not one of its levels");
        assert!(c.set_effort(None, Some(true), &mut o).is_err(), "ultracode is Claude's");
        c.set_effort(Some("ultra"), None, &mut o).unwrap();
        assert!(o.events.contains(&ChatEventKind::Effort { level: Some("ultra".into()), levels: vec!["low".into(), "high".into(), "ultra".into()], ultracode: None }));
        let mut o = Out::default();
        c.start_turn("hi", None, &mut o);
        assert_eq!(serde_json::from_str::<Value>(&o.writes[0]).unwrap()["params"]["effort"], "ultra");
        c.in_turn = false;
        let mut o = Out::default();
        c.start_turn("hi", None, &mut o);
        assert!(serde_json::from_str::<Value>(&o.writes[0]).unwrap()["params"].get("effort").is_none(), "it sticks by itself");
        c.set_model("b", &mut o).unwrap();
        assert_eq!((c.effort.as_deref(), c.next_effort.as_deref()), (Some("medium"), Some("medium")));
    }

    /// An older CLI that refuses `model/list`: the chat still says which model it runs (from the thread) and can switch.
    #[test]
    fn model_list_failure_still_shows_the_current_model() {
        let mut c = Codex::new(&ChatOptions { model: None, resume: Some("t1".into()), ..opts() });
        let mut o = Out::default();
        c.start(&mut o);
        c.on_line(r#"{"id":1,"result":{}}"#, &mut o);
        c.on_line(r#"{"id":2,"error":{"code":-32601,"message":"method not found: model/list"}}"#, &mut o);
        assert!(!o.events.iter().any(|e| matches!(e, ChatEventKind::Notice { .. } | ChatEventKind::OpenFailed { .. })), "{:?}", o.events);
        c.on_line(r#"{"id":3,"result":{"thread":{"id":"t1"},"model":"gpt-5.6-terra","approvalPolicy":"on-request","sandbox":{"type":"workspaceWrite"}}}"#, &mut o);
        let ready = o.events.iter().rev().find_map(|e| if let ChatEventKind::Ready { model, models, permission_mode, .. } = e { Some((model.clone(), models.len(), permission_mode.clone())) } else { None });
        assert_eq!(ready, Some(("gpt-5.6-terra".into(), 0, "on-request".into())));
        // Switching still works: the next turn carries it.
        let mut o = Out::default();
        c.set_model("gpt-5.6-luna", &mut o).unwrap();
        assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::Ready { model, .. } if model == "gpt-5.6-luna")));
        c.send("hi", &[], &mut o).unwrap();
        let last: Value = serde_json::from_str(o.writes.last().unwrap()).unwrap();
        assert_eq!((last["method"].as_str(), last["params"]["model"].as_str()), (Some("turn/start"), Some("gpt-5.6-luna")));
    }

    #[test]
    fn slash_commands_map_to_rpcs_or_the_terminal() {
        let mut c = Codex::new(&opts());
        c.thread_id = Some("t1".into());
        let mut o = Out::default();
        c.send("/compact", &[], &mut o).unwrap();
        c.send("/review focus on errors", &[], &mut o).unwrap();
        c.send("/diff", &[], &mut o).unwrap();
        c.send("/model gpt-x", &[], &mut o).unwrap();
        let w: Vec<Value> = o.writes.iter().map(|w| serde_json::from_str(w).unwrap()).collect();
        assert_eq!(w[0]["method"], "thread/compact/start");
        assert_eq!(w[1]["params"]["target"]["instructions"], "focus on errors");
        assert_eq!(w.len(), 2);
        assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::Notice { needs_terminal: true, text, .. } if text.starts_with("/diff"))));
        assert_eq!(c.next_model.as_deref(), Some("gpt-x"));
        assert!(c.set_permission_mode("bogus", &mut o).is_err());
        c.set_permission_mode("never", &mut o).unwrap();
        c.set_permission_mode("danger-full-access", &mut o).unwrap();
        c.start_turn("go", None, &mut o);
        let t: Value = serde_json::from_str(o.writes.last().unwrap()).unwrap();
        assert_eq!((t["params"]["approvalPolicy"].as_str(), t["params"]["sandboxPolicy"]["type"].as_str(), t["params"]["model"].as_str()), (Some("never"), Some("dangerFullAccess"), Some("gpt-x")));
    }

    #[test]
    fn subagent_items_nest_under_the_spawning_call() {
        let mut c = Codex::new(&opts());
        c.thread_id = Some("main".into());
        let evs = replay(
            &mut c,
            &[
                r#"{"method":"item/completed","params":{"threadId":"main","turnId":"x","item":{"type":"collabAgentToolCall","id":"call1","tool":"spawnAgent","status":"completed","senderThreadId":"main","receiverThreadIds":["kid"],"prompt":"look around","model":null,"agentsStates":{}}}}"#,
                // Waiting on the agent names it too; its steps still belong to the spawn.
                r#"{"method":"item/started","params":{"threadId":"main","turnId":"x","item":{"type":"collabAgentToolCall","id":"call2","tool":"wait","status":"inProgress","senderThreadId":"main","receiverThreadIds":["kid"],"prompt":null,"model":null,"agentsStates":{}}}}"#,
                r#"{"method":"item/started","params":{"threadId":"kid","turnId":"y","item":{"type":"commandExecution","id":"e1","command":"/bin/zsh -lc ls","cwd":"/w","status":"inProgress"}}}"#,
                r#"{"method":"item/agentMessage/delta","params":{"threadId":"kid","itemId":"m1","delta":"hi"}}"#,
                r#"{"method":"turn/completed","params":{"threadId":"kid","turn":{"id":"y","status":"completed"}}}"#,
            ]
            .iter()
            .map(|l| json!({"dir": "out", "line": l}).to_string())
            .collect::<Vec<_>>()
            .join("\n"),
        );
        let parents: Vec<Option<String>> = evs
            .iter()
            .filter_map(|e| match e {
                ChatEventKind::ToolStart { parent_tool_id, .. } | ChatEventKind::TextDelta { parent_tool_id, .. } => Some(parent_tool_id.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(parents, vec![None, None, Some("call1".into()), Some("call1".into())]);
        // A subagent's turn ending is not the chat's turn ending.
        assert!(!evs.iter().any(|e| matches!(e, ChatEventKind::TurnEnd { .. })));
        // The spawn call ends when its agent's turn does (it returned at once), named as the rollout names it.
        assert!(matches!(&evs[0], ChatEventKind::ToolStart { name, .. } if name == "spawn_agent"));
        let end = evs.iter().position(|e| matches!(e, ChatEventKind::ToolEnd { id, .. } if id == "call1")).expect("the spawn ends");
        let kid_text = evs.iter().position(|e| matches!(e, ChatEventKind::TextDelta { .. })).unwrap();
        assert!(end > kid_text, "{evs:?}");
    }

    /// Shapes from `codex app-server generate-ts` (ToolRequestUserInputParams /
    /// ToolRequestUserInputResponse, marked experimental in 0.145).
    #[test]
    fn request_user_input_is_a_question() {
        let mut c = Codex::new(&opts());
        c.thread_id = Some("t1".into());
        let mut o = Out::default();
        c.on_line(
            r#"{"id":12,"method":"item/tool/requestUserInput","params":{"threadId":"t1","turnId":"x","itemId":"i","autoResolutionMs":null,"questions":[{"id":"color","header":"Color","question":"Which color?","isOther":true,"isSecret":false,"options":[{"label":"Red","description":"warm"},{"label":"Blue","description":"cool"}]},{"id":"name","header":"Name","question":"Your name?","isOther":false,"isSecret":false,"options":null}]}}"#,
            &mut o,
        );
        let ChatEventKind::Question { request_id, questions } = &o.events[0] else { panic!("{:?}", o.events) };
        assert_eq!(request_id, "12");
        assert_eq!((questions[0].id.as_str(), questions[0].options.len(), questions[0].allow_other), ("color", 2, true));
        assert!(questions[1].options.is_empty() && questions[1].allow_other);
        assert_eq!(c.state(), ChatState::WaitingPermission);
        let mut o = Out::default();
        c.respond_question("12", &[vec!["Blue".into()], vec!["Ada".into()]], &mut o).unwrap();
        let w: Value = serde_json::from_str(&o.writes[0]).unwrap();
        assert_eq!(w, json!({"jsonrpc": "2.0", "id": 12, "result": {"answers": {"color": {"answers": ["Blue"]}, "name": {"answers": ["Ada"]}}}}));
        assert_eq!(c.state(), ChatState::Idle);
        // Declined: an empty answer set.
        c.on_line(r#"{"id":13,"method":"item/tool/requestUserInput","params":{"questions":[{"id":"a","header":"","question":"?","isOther":true,"isSecret":false,"options":null}]}}"#, &mut o);
        c.respond_permission("13", false, false, &mut o).unwrap();
        let w: Value = serde_json::from_str(o.writes.last().unwrap()).unwrap();
        assert_eq!(w["result"], json!({"answers": {}}));
    }

    /// A patch approval carries its diffs and every file it writes (absolute), from the fileChange item before it.
    #[test]
    fn patch_approvals_carry_their_changes() {
        let mut c = Codex::new(&opts());
        c.thread_id = Some("t1".into());
        let mut o = Out::default();
        c.on_line(r#"{"method":"item/started","params":{"threadId":"t1","turnId":"x","item":{"type":"fileChange","id":"fc1","status":"inProgress","changes":[{"path":"/work/a.txt","kind":{"type":"update","move_path":"/elsewhere/b.txt"},"diff":"@@ -1 +1 @@\n-owls\n+larks\n"},{"path":"/work/new.txt","kind":{"type":"add"},"diff":"hi\n"}]}}}"#, &mut o);
        let ChatEventKind::ToolStart { input, .. } = &o.events[0] else { panic!("{:?}", o.events) };
        assert_eq!(input["changes"][0], json!({"path": "/work/a.txt", "kind": "update", "move_path": "/elsewhere/b.txt", "diff": "@@ -1 +1 @@\n-owls\n+larks\n"}));
        let mut o = Out::default();
        c.on_line(r#"{"id":5,"method":"item/fileChange/requestApproval","params":{"threadId":"t1","turnId":"x","itemId":"fc1","startedAtMs":1,"reason":"needs write access","grantRoot":null}}"#, &mut o);
        let ChatEventKind::PermissionRequest { tool, summary, input, remember, .. } = &o.events[0] else { panic!("{:?}", o.events) };
        assert_eq!(tool, "apply_patch");
        assert_eq!(summary, "apply_patch · /work/a.txt, /work/new.txt");
        assert_eq!(input["files"], json!(["/work/a.txt", "/elsewhere/b.txt", "/work/new.txt"]));
        assert_eq!(input["changes"][1]["kind"], "add");
        assert_eq!(input["reason"], "needs write access");
        assert_eq!(remember.len(), 1);
        // The legacy request names its files itself.
        let mut o = Out::default();
        c.on_line(r#"{"id":6,"method":"applyPatchApproval","params":{"conversationId":"t1","callId":"c","fileChanges":{"/work/c.txt":{"type":"delete","content":"bye\n"}},"reason":null,"grantRoot":null}}"#, &mut o);
        let ChatEventKind::PermissionRequest { input, .. } = &o.events[0] else { panic!("{:?}", o.events) };
        assert_eq!(input["changes"], json!([{"path": "/work/c.txt", "kind": "delete", "diff": "bye\n"}]));
        // A managed-network prompt names the host.
        let mut o = Out::default();
        c.on_line(r#"{"id":7,"method":"item/commandExecution/requestApproval","params":{"threadId":"t1","turnId":"x","itemId":"e","startedAtMs":1,"environmentId":null,"command":"/bin/zsh -lc 'curl https://example.com'","networkApprovalContext":{"host":"example.com","protocol":"https"}}}"#, &mut o);
        let ChatEventKind::PermissionRequest { input, .. } = &o.events[0] else { panic!("{:?}", o.events) };
        assert_eq!((input["command"].as_str(), input["network_host"].as_str()), (Some("curl https://example.com"), Some("example.com")));
    }

    #[test]
    fn on_failure_asks_on_request() {
        let mut c = Codex::new(&ChatOptions { permission_mode: Some("on-failure".into()), ..opts() });
        let mut o = Out::default();
        c.start_thread(&mut o);
        let w: Value = serde_json::from_str(&o.writes[0]).unwrap();
        assert_eq!(w["params"]["approvalPolicy"], "on-request");
        c.set_permission_mode("on-failure", &mut o).unwrap();
        assert_eq!(c.next_approval.as_deref(), Some("on-request"));
    }

    #[test]
    fn subagent_activity_is_not_a_step() {
        let mut c = Codex::new(&opts());
        c.thread_id = Some("t1".into());
        let mut o = Out::default();
        c.on_line(r#"{"method":"item/completed","params":{"threadId":"t1","turnId":"x","item":{"type":"subAgentActivity","id":"s1","kind":"started","agentThreadId":"kid","agentPath":"/root/kid"}}}"#, &mut o);
        assert!(o.events.is_empty(), "{:?}", o.events);
    }

    #[test]
    fn unsupported_server_requests_are_declined() {
        let mut c = Codex::new(&opts());
        let mut o = Out::default();
        c.on_line(r#"{"id":9,"method":"mcpServer/elicitation/request","params":{}}"#, &mut o);
        let w: Value = serde_json::from_str(&o.writes[0]).unwrap();
        assert_eq!((w["id"].as_u64(), w["error"]["code"].as_i64()), (Some(9), Some(-32601)));
        assert!(matches!(o.events[0], ChatEventKind::Notice { needs_terminal: true, .. }));
    }

    fn steers(evs: &[ChatEventKind]) -> Vec<(SteerState, Option<String>)> {
        evs.iter().filter_map(|e| if let ChatEventKind::Steer { state, tool_id, .. } = e { (*state != SteerState::Queued).then(|| (*state, tool_id.clone())) } else { None }).collect()
    }

    /// Real run (codex-cli 0.145, gpt-5.6-luna): two `turn/steer`s while the
    /// first command ran, taken in at the next model request (their
    /// `userMessage` items carry our ids); then a `now` note: `turn/interrupt`,
    /// and the note starts the next turn.
    #[test]
    fn fixture_steer() {
        let mut c = Codex::new(&ChatOptions { permission_mode: Some("never".into()), ..opts() });
        let (evs, writes) = replay_full(&mut c, include_str!("fixtures/codex_steer.jsonl"));
        let shells: Vec<String> = evs.iter().filter_map(|e| if let ChatEventKind::ToolStart { id, parent_tool_id: None, .. } = e { Some(id.clone()) } else { None }).collect();
        let s = steers(&evs);
        assert_eq!(s, [(SteerState::PickedUp, Some(shells[0].clone())), (SteerState::PickedUp, Some(shells[0].clone())), (SteerState::Interrupted, Some(shells[3].clone()))]);
        let w: Vec<Value> = writes.iter().map(|w| serde_json::from_str(w).unwrap()).collect();
        let steer: Vec<&Value> = w.iter().filter(|w| w["method"] == "turn/steer").collect();
        assert_eq!(steer.len(), 2);
        assert!(steer.iter().all(|w| w["params"]["clientUserMessageId"].is_string() && w["params"]["expectedTurnId"].is_string()));
        let starts: Vec<&Value> = w.iter().filter(|w| w["method"] == "turn/start").collect();
        assert!(starts.last().unwrap()["params"]["clientUserMessageId"].is_string(), "the note's own turn");
        assert_eq!(w.iter().filter(|w| w["method"] == "turn/interrupt").count(), 1);
        assert!(c.notes.list.is_empty());
        assert_eq!(c.state(), ChatState::Idle);
    }

    #[test]
    fn notes_wait_for_answers_and_end_unused() {
        let mut c = Codex::new(&opts());
        c.thread_id = Some("t1".into());
        let mut o = Out::default();
        c.on_line(r#"{"method":"turn/started","params":{"threadId":"t1","turn":{"id":"turn1"}}}"#, &mut o);
        c.on_line(r#"{"jsonrpc":"2.0","id":0,"method":"item/commandExecution/requestApproval","params":{"threadId":"t1","itemId":"e1","command":"touch a","availableDecisions":["accept","decline"]}}"#, &mut o);
        let mut o = Out::default();
        c.steer("n1", "after the answer", true, &[], &mut o).unwrap();
        assert!(o.writes.is_empty());
        // Held by coool: still withdrawable.
        c.steer("n2", "never mind", false, &[], &mut o).unwrap();
        c.cancel_steer("n2", &mut o).unwrap();
        assert_eq!(steers(&o.events), [(SteerState::Cancelled, None)]);
        let mut o = Out::default();
        c.respond_permission("0", true, false, &mut o).unwrap();
        let w: Value = serde_json::from_str(o.writes.last().unwrap()).unwrap();
        assert_eq!((w["method"].as_str(), w["params"]["clientUserMessageId"].as_str()), (Some("turn/steer"), Some("n1")), "a steer, not an interrupt");
        assert!(c.cancel_steer("n1", &mut o).is_err(), "Codex has it");
        // Rejected (the turn just ended): unused, with a notice.
        let id = w["id"].as_u64().unwrap();
        let mut o = Out::default();
        c.on_line(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32600, "message": "no active turn"}}).to_string(), &mut o);
        assert_eq!(steers(&o.events), [(SteerState::Unused, None)]);
        assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::Notice { .. })));
    }

    /// An accepted steer the turn ended without taking in shows unused; should the agent take it in afterwards (its
    /// `userMessage` with our id), it shows delivered, once. Only until the next turn ends.
    #[test]
    fn an_unused_steer_the_agent_takes_in_later_is_delivered() {
        let mut c = Codex::new(&opts());
        c.thread_id = Some("t1".into());
        let mut o = Out::default();
        c.on_line(r#"{"method":"turn/started","params":{"threadId":"t1","turn":{"id":"turn1"}}}"#, &mut o);
        c.steer("n1", "also this", false, &[], &mut o).unwrap();
        let id = serde_json::from_str::<Value>(o.writes.last().unwrap()).unwrap()["id"].as_u64().unwrap();
        let mut o = Out::default();
        c.on_line(&json!({"id": id, "result": {"turnId": "turn1"}}).to_string(), &mut o);
        c.on_line(r#"{"method":"turn/completed","params":{"threadId":"t1","turn":{"id":"turn1","status":"completed"}}}"#, &mut o);
        assert_eq!(steers(&o.events), [(SteerState::Unused, None)]);
        let mut o = Out::default();
        let taken = r#"{"method":"item/started","params":{"threadId":"t1","item":{"type":"userMessage","id":"u1","clientId":"n1","content":[]}}}"#;
        c.on_line(r#"{"method":"turn/started","params":{"threadId":"t1","turn":{"id":"turn2"}}}"#, &mut o);
        c.on_line(taken, &mut o);
        c.on_line(taken, &mut o);
        assert_eq!(steers(&o.events), [(SteerState::PickedUp, None)]);
        assert_eq!(o.events.iter().filter(|e| matches!(e, ChatEventKind::UserMessage { steer: true, .. })).count(), 1);
        assert!(c.notes.list.is_empty() && c.late.is_empty());
    }

    /// Real run: `turn/plan/updated` (no plan item in the turn) becomes one
    /// `update_plan` step per update, statuses in snake case.
    #[test]
    fn fixture_plan_updates_are_steps() {
        let mut c = Codex::new(&ChatOptions { permission_mode: Some("never".into()), ..opts() });
        let evs = replay(&mut c, include_str!("fixtures/codex_plan.jsonl"));
        let plans: Vec<(String, Value)> = evs.iter().filter_map(|e| if let ChatEventKind::ToolStart { id, name, input, .. } = e { (name == "update_plan").then(|| (id.clone(), input.clone())) } else { None }).collect();
        assert_eq!(plans.len(), 4);
        let st = |v: &Value| v["plan"].as_array().unwrap().iter().map(|s| s["status"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(st(&plans[0].1), ["in_progress", "pending", "pending"]);
        assert_eq!(st(&plans[3].1), ["completed", "completed", "completed"]);
        assert!(plans[0].1["plan"][0]["step"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(plans[0].1.get("explanation").is_none(), "null explanation left out");
        for (id, _) in &plans {
            assert!(evs.iter().any(|e| matches!(e, ChatEventKind::ToolEnd { id: i, ok: true, .. } if i == id)));
        }
        let ids: HashSet<&String> = plans.iter().map(|p| &p.0).collect();
        assert_eq!(ids.len(), 4, "one pair per update");
    }

    #[test]
    fn shell_wrapper_is_unwrapped() {
        assert_eq!(unwrap_shell("/bin/zsh -lc 'touch b.txt'"), "touch b.txt");
        assert_eq!(unwrap_shell("ls -la"), "ls -la");
    }

    /// A usage limit as Codex reports it (0.175: the words and `codex_error_info` recorded in a rollout; the app-server's
    /// `codexErrorInfo: "usageLimitExceeded"` and `account/rateLimits/updated` from its generated protocol): the `error`
    /// notification and the failed `turn/completed` make one `limit` event, with the full window's exact reset.
    #[test]
    fn usage_limit_is_one_limit_event() {
        let msg = "You’ve hit your usage limit. Upgrade to Pro (https://chatgpt.com/explore/pro), visit https://chatgpt.com/settings/usage to purchase more credits or try again at 8:48 PM.";
        let err = json!({"message": msg, "codexErrorInfo": "usageLimitExceeded", "additionalDetails": null});
        let mut c = Codex::new(&opts());
        let mut o = Out::default();
        // The recorded snapshot's shape, moved to now (a reset already gone says nothing).
        let reset = now_ms() / 1000 + 6161;
        c.on_line(&json!({"method": "turn/started", "params": {"turn": {"id": "t1"}}}).to_string(), &mut o);
        c.on_line(&json!({"method": "account/rateLimits/updated", "params": {"rateLimits": {"limitId": "codex", "primary": {"usedPercent": 100, "windowDurationMins": 300, "resetsAt": reset}, "secondary": {"usedPercent": 16, "windowDurationMins": 10080, "resetsAt": reset + 504_667}}}}).to_string(), &mut o);
        c.on_line(&json!({"method": "error", "params": {"error": err, "willRetry": false, "turnId": "t1"}}).to_string(), &mut o);
        c.on_line(&json!({"method": "turn/completed", "params": {"turn": {"id": "t1", "status": "failed", "error": err, "durationMs": 5}}}).to_string(), &mut o);
        let limits: Vec<_> = o.events.iter().filter(|e| matches!(e, ChatEventKind::Limit { .. })).collect();
        assert_eq!(limits.len(), 1, "{:?}", o.events);
        let ChatEventKind::Limit { provider, window, resets_ms, text, signal, .. } = limits[0] else { unreachable!() };
        assert_eq!(*signal, Some(limit::LimitSignal::CodexErrorInfo));
        assert_eq!((*provider, window.as_deref(), *resets_ms), (Provider::Codex, Some("5-hour"), Some(reset * 1000)));
        assert_eq!(text, "You’ve hit your usage limit.");
        assert!(!o.events.iter().any(|e| matches!(e, ChatEventKind::Notice { level: NoticeLevel::Error, .. })), "{:?}", o.events);
        assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::TurnEnd { ok: false, .. })));
        // Another failure stays an error notice.
        let mut o = Out::default();
        c.on_line(&json!({"method": "turn/started", "params": {"turn": {"id": "t2"}}}).to_string(), &mut o);
        c.on_line(&json!({"method": "turn/completed", "params": {"turn": {"id": "t2", "status": "failed", "error": {"message": "Rate limit reached", "codexErrorInfo": "rateLimitExceeded"}}}}).to_string(), &mut o);
        assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::Notice { level: NoticeLevel::Error, .. })) && !o.events.iter().any(|e| matches!(e, ChatEventKind::Limit { .. })));
        // The words count only where Codex itself starts with them: an error that quotes them later is not a limit.
        let mut o = Out::default();
        c.on_line(&json!({"method": "turn/started", "params": {"turn": {"id": "t3"}}}).to_string(), &mut o);
        c.on_line(&json!({"method": "turn/completed", "params": {"turn": {"id": "t3", "status": "failed", "error": {"message": "stream error: tool printed: You've hit your usage limit", "codexErrorInfo": "other"}}}}).to_string(), &mut o);
        assert!(!o.events.iter().any(|e| matches!(e, ChatEventKind::Limit { .. })), "{:?}", o.events);
    }
}
