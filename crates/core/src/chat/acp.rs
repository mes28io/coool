//! ACP (Agent Client Protocol: JSON-RPC 2.0, one object per line over stdio) chats: OpenCode (`opencode acp`) and
//! Antigravity (`agy acp`) as chat providers next to Claude Code and Codex.
//!
//! Observed protocol (OpenCode 1.17.18, agy 1.5.29; fixtures in acp/fixtures):
//! - client -> agent: `initialize` (protocol 1; coool declares no `fs` and no `terminal`: the agent uses its own tools,
//!   which the wall contains; it declares form `elicitation`, which agy uses for its `ask_question` tool), then
//!   `session/new {cwd, mcpServers}` or `session/load {sessionId, cwd, mcpServers}` (the agent replays the conversation
//!   as `session/update`s before it answers), `session/prompt {sessionId, prompt: [ContentBlock]}` (answered when the
//!   turn ends, with its `stopReason`), the `session/cancel` notification, `session/set_model {modelId}`,
//!   `session/set_mode {modeId}`.
//! - agent -> client notifications: `session/update` with `sessionUpdate` = `agent_message_chunk`,
//!   `agent_thought_chunk`, `user_message_chunk` (replay), `tool_call`, `tool_call_update`, `plan`,
//!   `available_commands_update`, `current_mode_update`, `config_option_update`, `session_info_update`,
//!   `usage_update {used, size, cost?}`.
//! - agent -> client requests: `session/request_permission {toolCall, options}` (answered by coool's policy:
//!   [`policy::decide`]), `elicitation/create` (a question to the person), and the client `fs/*` / `terminal/*`
//!   methods coool does not offer (refused).
//!
//! Where the two differ ([`Flavor`]): OpenCode lists models and modes (`build | plan`) in `configOptions`; agy in
//! `models.availableModels` (ids with the effort: `gemini-4-hydrogen-low`) and `modes` (`default | accept-edits | auto
//! | plan`), and its `configOptions` name the base model only. OpenCode's permission options are `once / always /
//! reject`, agy's `allow / deny`; a command is `rawInput.command` vs `rawInput.CommandLine`; agy's request ids are
//! strings and its message chunks carry no `messageId`.

use super::*;
use std::collections::HashMap;

mod launch;
pub(crate) mod policy;
pub(crate) mod run;
pub mod store;
pub mod walls;
#[cfg(test)]
mod tests;

pub(crate) use launch::{launch, password, walled, with_agy_state, with_run_port};
pub use launch::opencode_chat_config;
pub use policy::{AGY_AUTOLOADED, AGY_DIRS, TOP_NOTES, WALL_NOTES, agy_customizations};
use policy::{Policy, Verdict};

/// Which ACP agent a chat runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Flavor {
    OpenCode,
    Antigravity,
}

impl Flavor {
    pub fn name(self) -> &'static str {
        match self {
            Flavor::OpenCode => "OpenCode",
            Flavor::Antigravity => "Antigravity",
        }
    }

    /// The modes a chat may be put in. agy's `auto` (it approves commands itself) and `accept-edits` (it approves
    /// edits itself, so coool's policy would never see them) are never among them (APP_SPEC "Ladder 3.11"): `default`
    /// is an Antigravity build chat (it asks before every edit and command; coool's policy answers), `plan` a plan chat.
    pub fn modes(self) -> &'static [&'static str] {
        match self {
            Flavor::OpenCode => &["build", "plan"],
            Flavor::Antigravity => &["default", "plan"],
        }
    }

    /// The mode a build chat runs in (OpenCode `build`, agy `default`).
    pub fn build_mode(self) -> &'static str {
        match self {
            Flavor::OpenCode => "build",
            Flavor::Antigravity => "default",
        }
    }

    pub fn provider(self) -> Provider {
        match self {
            Flavor::OpenCode => Provider::OpenCode,
            Flavor::Antigravity => Provider::Antigravity,
        }
    }

    fn login_hint(self) -> &'static str {
        match self {
            Flavor::OpenCode => "Sign in to OpenCode in the terminal: `opencode auth login`.",
            Flavor::Antigravity => "Sign in to Antigravity for coool: Settings > Ladder > Sign in to Antigravity for coool (coool uses a sign-in of its own, never your agy login).",
        }
    }
}

enum Req {
    Init,
    /// `session/new` or `session/load`.
    Open,
    /// A model set while opening, before queued prompts go.
    Setup(&'static str),
    /// The mode set while opening (a new chat's, or a reopened chat's recorded one): the mode counts, is shown and is
    /// recorded only once the agent has said yes; held prompts wait, and a no ends the chat (APP_SPEC "Ladder 3.9").
    SetupMode(String),
    Prompt,
    SetModel(String),
    SetMode(String),
}

/// A request of the agent's waiting for the person.
struct Ask {
    /// The JSON-RPC id as the agent sent it (agy: a string).
    id: Value,
    /// The elicitation's properties in question order: (key, schema).
    props: Vec<(String, Value)>,
}

/// One tool call as merged from `tool_call` / `tool_call_update` (null fields leave the earlier value).
#[derive(Default)]
struct Tool {
    call: Value,
    started: bool,
    ended: bool,
    /// A `tool_call` (the call's announcement) came for this id.
    announced: bool,
}

/// An ACP chat's turns as coool saw them (its CLI's session store isn't read): each prompt the person sent (ids
/// `u<n>`, not steering notes), as (time, prompt); a reopened chat's earlier turns are among its events too (shown
/// again from coool's own record, [`store::seed`]). What rewinding its files goes by when there is no record
/// (app/src-tauri/src/rewind.rs prefers the record itself, [`store::turns`]): the checkpoint recorder snapshots at
/// each of these.
pub fn live_turns(evs: &[ChatEvent]) -> Vec<(u64, String)> {
    evs.iter()
        .filter_map(|e| match &e.kind {
            ChatEventKind::UserMessage { id, text, steer: false, .. } if id.strip_prefix('u').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) => Some((e.ts, text.clone())),
            _ => None,
        })
        .collect()
}

pub(crate) struct Acp {
    flavor: Flavor,
    cwd: String,
    resume: Option<String>,
    mcp: Vec<McpServer>,
    policy: Policy,
    /// What coool tells the agent (agy: `_meta.antigravity.systemPrompt.append`); None: nothing.
    pub(crate) context: Option<String>,
    /// The model and mode asked for at launch, set once the session is open.
    want_model: Option<String>,
    want_mode: Option<String>,
    /// Plan mode only (OpenCode chats, phase 1: read and answer, no edits; [`Acp::plan_only`]).
    plan_only: bool,
    /// A build chat (OpenCode, phase 2: inside a `workspace-write` wall): its agents must *ask* before edits rather
    /// than be denied them ([`permissions_ok`]).
    build: bool,
    /// coool's `run` tool (OpenCode build chats): served while the chat lives, registered in the session's
    /// `mcpServers` as an HTTP server ([`run::RunServer`]).
    run: Option<run::RunServer>,
    /// OpenCode's server port (one of coool's chat ports, all denied to every command), not handed to another chat of
    /// this process while the chat lives ([`walls::claim_port`]).
    port_claim: Option<walls::PortClaim>,
    /// OpenCode's own server (port, password): its effective permissions are checked before the chat opens
    /// ([`Acp::verify_permissions`]).
    verify: Option<(u16, String)>,
    session: Option<String>,
    model: String,
    mode: String,
    models: Vec<ModelOption>,
    commands: Vec<CommandInfo>,
    context_window: Option<u64>,
    cli_version: Option<String>,
    last_ready: Option<ChatEventKind>,
    next_id: u64,
    pending: HashMap<u64, Req>,
    /// Setup requests still out while opening; prompts wait for them.
    setup: usize,
    /// Prompts waiting for the session (or for the running turn): (`user_message` id, text, prompt blocks).
    queue: Vec<(String, String, Value)>,
    open_failed: bool,
    /// A reopen (`session/resume` or `session/load`) is under way: what the agent replays meanwhile is dropped.
    loading: bool,
    in_turn: bool,
    turn_started: Option<Instant>,
    turns: u64,
    /// Text of the assistant message streaming now: (id, text).
    text: Option<(String, String)>,
    segment: u64,
    tools: HashMap<String, Tool>,
    asks: HashMap<String, Ask>,
    user_n: u64,
    plans: u64,
    /// Token totals across the chat's turns (from each `session/prompt` result) and the latest context fill.
    totals: Tokens,
    /// OpenCode's session cost (`usage_update.cost`, a running total) now and as last reported.
    cost_now: f64,
    cost_shown: f64,
    /// A loaded session's first cost reading is its earlier turns' total: a baseline, not this turn's cost.
    cost_baseline: bool,
    /// An Antigravity chat inside coool's wall (APP_SPEC "Ladder 3.11"): agy's own permission settings can't be read
    /// or overridden over ACP, so coool watches what it reports instead ([`Acp::guarded`]): a command of its own that
    /// completed, an edit in the project coool never allowed, or a mode coool never offers stops the chat.
    guard: bool,
    /// What coool's policy allowed in a guarded chat, by tool call id: the call's kind and the paths it named
    /// (resolved). Bound to that operation and consumed once, when the call completes ([`Acp::consume_approval`]).
    allowed: HashMap<String, (String, Vec<std::path::PathBuf>)>,
    /// Tool calls coool's policy refused in a guarded chat: one that then reports `failed` did not act unasked.
    refused: std::collections::HashSet<String>,
    /// agy's settings file and the bytes checked before the chat started ([`Acp::watch_settings`]): read again once
    /// the session is open and before each prompt; any difference stops the chat.
    settings_watch: Option<(std::path::PathBuf, Option<Vec<u8>>)>,
    /// The mode coool last asked for is plan: a guarded chat is held to plan's rules from the moment it is asked until
    /// coool asks for another, whatever the agent reports meanwhile (its own switch back to `default` included).
    plan_asked: bool,
    /// Plan was asked for while a build chat's turn ran (review finding 2, 0.10.2): the turn was cancelled, and the
    /// agent is put in plan (and the chat says plan) only once that turn has ended, its tools with it.
    plan_after_turn: bool,
    /// What the agent said it can do at `initialize`: reopen a session without replaying it (`session/resume`, which
    /// coool prefers) or with a replay (`session/load`).
    can_resume: bool,
    can_load: bool,
    /// Updates `session/load` replayed (dropped: coool's own record shows the conversation).
    replayed: u64,
    /// coool's own record of this chat ([`store::Recorder`]), handed to the chat's event log when it starts.
    recorder: Option<store::Recorder>,
    /// A reopened chat's earlier events from that record, shown first ([`store::seed`]).
    seed: Vec<(u64, ChatEventKind)>,
}

impl Acp {
    pub fn new(flavor: Flavor, opts: &ChatOptions, mcp: &[McpServer]) -> Self {
        let names: Vec<String> = mcp.iter().map(|m| m.name.clone()).collect();
        Acp {
            flavor,
            cwd: opts.cwd.clone(),
            resume: opts.resume.clone(),
            mcp: mcp.to_vec(),
            policy: Policy::new(&opts.cwd, &names),
            context: None,
            want_model: opts.model.clone().filter(|m| !m.trim().is_empty()),
            want_mode: opts.permission_mode.clone().filter(|m| flavor.modes().contains(&m.as_str())),
            plan_only: false,
            build: false,
            run: None,
            port_claim: None,
            verify: None,
            session: None,
            model: String::new(),
            mode: String::new(),
            models: Vec::new(),
            commands: Vec::new(),
            context_window: None,
            cli_version: None,
            last_ready: None,
            next_id: 0,
            pending: HashMap::new(),
            setup: 0,
            queue: Vec::new(),
            open_failed: false,
            loading: false,
            in_turn: false,
            turn_started: None,
            turns: 0,
            text: None,
            segment: 0,
            tools: HashMap::new(),
            asks: HashMap::new(),
            user_n: 0,
            plans: 0,
            totals: Tokens::default(),
            cost_now: 0.0,
            cost_shown: 0.0,
            cost_baseline: opts.resume.is_some(),
            guard: false,
            allowed: HashMap::new(),
            refused: Default::default(),
            settings_watch: None,
            plan_asked: false,
            plan_after_turn: false,
            can_resume: false,
            can_load: false,
            replayed: 0,
            recorder: None,
            seed: Vec::new(),
        }
    }

    /// coool's own record of the chat (APP_SPEC "Ladder 3.9"): `record`, the store's record of a reopened session
    /// (its prompt numbers go on from there, so no id repeats); `seed`, its logged events, shown first; `recorder`
    /// keeps recording.
    pub fn recorded(mut self, record: Option<&store::Record>, seed: Vec<(u64, ChatEventKind)>, recorder: Option<store::Recorder>) -> Self {
        if let Some(r) = record {
            self.user_n = self.user_n.max(r.users);
            self.turns = self.turns.max(r.users);
        }
        self.seed = seed;
        self.recorder = recorder;
        self
    }

    /// The chat stays in plan mode (OpenCode, phase 1): it is put there before its first prompt (a failure to do so
    /// ends the chat before anything is sent), put back should the agent leave it, and no other mode is taken.
    /// An Antigravity plan chat's edits are refused by the policy too (its wall is read-only; agy asks before edits).
    pub fn plan_only(mut self) -> Self {
        self.plan_only = true;
        self.want_mode = Some("plan".into());
        if self.flavor == Flavor::Antigravity {
            self.policy.read_only = true;
        }
        self
    }

    /// An Antigravity chat run inside coool's wall (APP_SPEC "Ladder 3.11"): put in the chat's own mode before its
    /// first prompt (`default` for build, `plan`), and watched ([`Self::guard`]).
    /// The mode asked for (a reopen's, say) is kept; the wall only gives one when none was asked.
    pub fn guarded(mut self, build: bool) -> Self {
        self.guard = true;
        if !self.plan_only && self.want_mode.is_none() {
            self.want_mode = Some(if build { "default" } else { "plan" }.into());
        }
        self.sync_mode();
        self
    }

    /// agy's settings as checked before the chat started (`seen`, None: no file): compared again after the start.
    pub fn watch_settings(mut self, path: std::path::PathBuf, seen: Option<Vec<u8>>) -> Self {
        self.settings_watch = Some((path, seen));
        self
    }

    /// Whether agy's settings file changed since it was checked (a read that fails counts as a change).
    fn settings_changed(&self) -> bool {
        let Some((path, seen)) = &self.settings_watch else { return false };
        match agy_settings_read(Some(path)) {
            Ok(now) => now != *seen,
            Err(_) => true,
        }
    }

    /// A build or guarded chat's rules follow its mode (APP_SPEC "Ladder 3.11", every ACP build chat: OpenCode's
    /// too): in `plan` (reported, asked for, or still to be asked for at the session's start, or a plan-only chat)
    /// every edit is refused by policy, coool's `run` tool runs nothing (what it runs now is killed), and approvals not
    /// yet used are dropped, whatever wall it is in.
    fn sync_mode(&mut self) {
        if !self.guard && !self.build {
            return;
        }
        let plan = self.plan_only || self.mode == "plan" || self.plan_asked || self.want_mode.as_deref() == Some("plan");
        self.policy.read_only = plan;
        if plan {
            self.allowed.clear();
        }
        if let Some(r) = &self.run {
            r.set_paused(plan);
        }
    }

    /// Why a guarded chat's mode, as the agent last reported it, may not take a prompt: one coool never offers stops
    /// the chat (Some(true)); a plan-only chat not (yet) back in plan holds its prompts (Some(false)).
    fn mode_bad(&self) -> Option<bool> {
        if !self.guard || self.session.is_none() || self.setup > 0 {
            return None;
        }
        if !self.flavor.modes().contains(&self.mode.as_str()) {
            return Some(true);
        }
        (self.plan_only && self.mode != "plan").then_some(false)
    }

    /// After every report of the mode (the session's result, `current_mode_update`, `config_option_update`, coool's own
    /// switch): rules follow it, and a mode coool never offers stops the chat. False: stopped.
    fn mode_checked(&mut self, o: &mut Out) -> bool {
        self.sync_mode();
        if self.mode_bad() == Some(true) {
            let m = self.mode.clone();
            self.stop_unasked(&format!("it switched itself to its `{m}` mode, which coool never offers"), o);
            return false;
        }
        true
    }

    /// Whether the completed call `id` is what coool allowed: the same kind, naming no path it didn't approve.
    /// The approval is used up either way.
    fn consume_approval(&mut self, id: &str, call: &Value) -> bool {
        let Some((kind, paths)) = self.allowed.remove(id) else { return false };
        let now = call["kind"].as_str().unwrap_or("");
        let named: Vec<std::path::PathBuf> = policy::call_paths(call, true).iter().map(|p| self.policy.resolve(p)).collect();
        (now.is_empty() || kind.is_empty() || now == kind) && named.iter().all(|p| paths.contains(p))
    }

    /// A build chat (OpenCode, phase 2): the CLI runs in a `workspace-write` wall, the mode is `build` or `plan` (both
    /// answered by coool's policy), and its agents' edits must be asked about, never allowed outright
    /// ([`permissions_ok`]). `run`: coool's command tool, offered to the agent as an MCP server of the session.
    pub fn build(mut self, run: Option<run::RunServer>) -> Self {
        self.build = true;
        self.plan_only = false;
        if run.is_some() {
            self.policy.mcp.push(run::SERVER.to_string());
        }
        self.run = run;
        // A build chat opened in plan (a reopen's recorded mode) is held to plan before anything can reach it.
        self.sync_mode();
        self
    }

    /// Holds OpenCode's server port while the chat lives ([`walls::PortClaim`]).
    pub fn hold_port(mut self, claim: Option<walls::PortClaim>) -> Self {
        self.port_claim = claim;
        self
    }

    /// Once the session is open (OpenCode's server is up then), its agents' effective permissions are read from its
    /// own server (`GET /agent`, with the password) and the chat opens only if every agent denies its shell, edits
    /// and other folders ([`permissions_ok`]): settings OpenCode merges after coool's (an organisation's, managed
    /// ones) can't loosen them unseen. Fails closed: no answer, no chat.
    pub fn verify_permissions(mut self, port: u16, password: &str) -> Self {
        self.verify = Some((port, password.to_string()));
        self
    }

    fn request(&mut self, method: &str, params: Value, kind: Req, o: &mut Out) {
        self.next_id += 1;
        o.write(&json!({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params}));
        self.pending.insert(self.next_id, kind);
    }

    fn state(&self) -> ChatState {
        if !self.asks.is_empty() {
            ChatState::WaitingPermission
        } else if self.in_turn || !self.queue.is_empty() {
            ChatState::Working
        } else {
            ChatState::Idle
        }
    }

    fn ready(&mut self, o: &mut Out) {
        let Some(sid) = self.session.clone() else { return };
        let r = ChatEventKind::Ready {
            session_id: sid,
            model: self.model.clone(),
            cwd: self.cwd.clone(),
            permission_mode: self.mode.clone(),
            slash_commands: self.commands.iter().map(|c| SlashCommand { name: c.name.clone(), description: c.description.clone() }).collect(),
            models: self.models.clone(),
            agents: Vec::new(),
            context_window: self.context_window,
            read_only: false,
        };
        if self.last_ready.as_ref() != Some(&r) {
            self.last_ready = Some(r.clone());
            o.ev(r);
        }
    }

    fn mcp_servers(&self) -> Value {
        let mut v: Vec<Value> = self
            .mcp
            .iter()
            .map(|m| json!({"name": m.name, "command": m.command, "args": m.args, "env": m.env.iter().map(|(k, v)| json!({"name": k, "value": v})).collect::<Vec<_>>()}))
            .collect();
        if let Some(r) = &self.run {
            v.push(r.mcp_entry());
        }
        Value::Array(v)
    }

    fn open(&mut self, o: &mut Out) {
        let mut p = json!({"cwd": self.cwd, "mcpServers": self.mcp_servers()});
        if self.flavor == Flavor::Antigravity {
            // agy's permission replies carry no message: what the policy refuses, and why, goes in its system prompt.
            let text = crate::agent_context::join_prompts(Some(policy::AGENT_NOTE), self.context.as_deref()).unwrap_or_default();
            p["_meta"] = json!({"antigravity": {"systemPrompt": {"append": text}}});
            // agy 1.5 loads a client's MCP tools lazily (through `call_mcp_tool`) unless asked: coool's `run` is offered
            // as its own tool (`mcp_coool-run_run`), as for OpenCode.
            if self.run.is_some() {
                p["_meta"]["antigravity"]["eagerMcpServers"] = json!([run::SERVER]);
            }
        }
        match self.resume.clone() {
            // Reopening never falls back to a new session: without a way to reopen it, the chat says so and ends.
            Some(id) => {
                p["sessionId"] = json!(id);
                // Whatever the agent replays (`session/load` does) is dropped: the conversation shown is coool's own
                // record of it, so no turn appears twice.
                self.loading = true;
                if self.can_resume {
                    self.request("session/resume", p, Req::Open, o);
                } else if self.can_load {
                    self.request("session/load", p, Req::Open, o);
                } else {
                    let name = self.flavor.name();
                    self.fail_open(&format!("this version of {name} can't reopen a saved session (it offers neither session/resume nor session/load)"), o);
                }
            }
            None => self.request("session/new", p, Req::Open, o),
        }
    }

    /// The session's models and mode from a `session/new` / `session/load` result or a `config_option_update`.
    fn read_settings(&mut self, r: &Value) {
        let opts = r["configOptions"].as_array();
        let opt = |id: &str| opts.and_then(|a| a.iter().find(|c| c["id"] == id || c["category"] == id)).cloned();
        if let Some(ms) = r["models"]["availableModels"].as_array() {
            self.models = ms.iter().filter_map(|m| Some(ModelOption { id: m["modelId"].as_str()?.to_string(), label: m["name"].as_str().or(m["modelId"].as_str())?.to_string() })).collect();
            if let Some(c) = r["models"]["currentModelId"].as_str() {
                self.model = c.to_string();
            }
        } else if self.flavor == Flavor::OpenCode
            && let Some(m) = opt("model")
        {
            // agy's config option names the base model only; its model ids are `models.availableModels`'.
            let list: Vec<ModelOption> = m["options"].as_array().into_iter().flatten().filter_map(|x| Some(ModelOption { id: x["value"].as_str()?.to_string(), label: x["name"].as_str().or(x["value"].as_str())?.to_string() })).collect();
            if !list.is_empty() {
                self.models = list;
            }
            if let Some(c) = m["currentValue"].as_str() {
                self.model = c.to_string();
            }
        }
        if let Some(c) = r["modes"]["currentModeId"].as_str() {
            self.mode = c.to_string();
        } else if let Some(c) = opt("mode").and_then(|m| m["currentValue"].as_str().map(str::to_string)) {
            self.mode = c;
        }
    }

    /// The session is open: ready, then the launch's model and mode, then the prompts that waited.
    fn opened(&mut self, o: &mut Out) {
        self.ready(o);
        let sid = self.session.clone().unwrap_or_default();
        if let Some(m) = self.want_model.take().filter(|m| *m != self.model) {
            self.setup += 1;
            self.request("session/set_model", json!({"sessionId": sid, "modelId": m}), Req::Setup("set the model"), o);
            self.model = m;
            self.ready(o);
        }
        if let Some(m) = self.want_mode.take() {
            // Asked for even when the session is in it already: plan holds whatever the agent reports later.
            self.plan_asked = m == "plan";
            if m != self.mode {
                self.setup += 1;
                self.request("session/set_mode", json!({"sessionId": sid, "modeId": m.clone()}), Req::SetupMode(m), o);
            }
        }
        self.sync_mode();
        self.next_prompt(o);
        o.ev(ChatEventKind::State { state: self.state() });
    }

    /// Sends the next held prompt when the session is open, set up and idle.
    fn next_prompt(&mut self, o: &mut Out) {
        if self.session.is_none() || self.setup > 0 || self.in_turn || self.queue.is_empty() {
            return;
        }
        // A guarded chat's settings and mode are checked before each prompt goes (APP_SPEC "Ladder 3.11").
        if self.settings_changed() {
            self.stop_unasked(&format!("its settings (the chat's {AGY_SETTINGS_FILE}) changed after coool checked them"), o);
            return;
        }
        match self.mode_bad() {
            Some(true) => {
                let m = self.mode.clone();
                self.stop_unasked(&format!("it is in its `{m}` mode, which coool never offers"), o);
                return;
            }
            Some(false) => return,
            None => {}
        }
        let (_, _, blocks) = self.queue.remove(0);
        let sid = self.session.clone().unwrap_or_default();
        self.in_turn = true;
        self.turns += 1;
        self.segment = 0;
        self.turn_started = Some(Instant::now());
        self.request("session/prompt", json!({"sessionId": sid, "prompt": blocks}), Req::Prompt, o);
    }

    fn fail_open(&mut self, error: &str, o: &mut Out) {
        if self.open_failed {
            return;
        }
        self.open_failed = true;
        self.loading = false;
        let unsent = std::mem::take(&mut self.queue).into_iter().map(|(id, text, _)| UnsentPrompt { id, text }).collect();
        let e = error.to_lowercase();
        let reason = if e.contains("not found") || e.contains("no session") || e.contains("does not exist") { OpenFailure::NotFound } else { OpenFailure::Other };
        if e.contains("auth") || e.contains("login") || e.contains("sign in") || e.contains("credential") {
            o.ev(ChatEventKind::needs_terminal(self.flavor.login_hint()));
        }
        o.ev(ChatEventKind::OpenFailed { error: error.to_string(), reason, cli_version: self.cli_version.clone(), resumed: self.resume.is_some(), unsent });
        self.in_turn = false;
        o.ev(ChatEventKind::State { state: self.state() });
        o.close = true;
    }

    /// The streaming assistant message is complete (a tool call, the other kind of chunk or the turn's end).
    fn flush_text(&mut self, o: &mut Out) {
        if let Some((id, text)) = self.text.take()
            && !text.trim().is_empty()
        {
            o.ev(ChatEventKind::AssistantMessage { id, text, model: self.model.clone(), parent_tool_id: None });
        }
    }

    fn message_id(&mut self, u: &Value) -> String {
        match u["messageId"].as_str() {
            Some(m) => m.to_string(),
            None => format!("a-t{}-m{}", self.turns, self.segment),
        }
    }

    fn on_update(&mut self, u: &Value, o: &mut Out) {
        let kind = u["sessionUpdate"].as_str().unwrap_or("");
        // A reopened session's replay: coool shows its own record instead (settings and usage still count).
        if self.loading && matches!(kind, "agent_message_chunk" | "agent_thought_chunk" | "user_message_chunk" | "tool_call" | "tool_call_update" | "plan") {
            self.replayed += 1;
            return;
        }
        match kind {
            "agent_message_chunk" => {
                let text = chunk_text(&u["content"]);
                if text.is_empty() {
                    return;
                }
                let id = self.message_id(u);
                if self.text.as_ref().is_some_and(|(t, _)| *t != id) {
                    self.flush_text(o);
                }
                self.text.get_or_insert_with(|| (id.clone(), String::new())).1.push_str(&text);
                o.ev(ChatEventKind::TextDelta { message_id: id, text, parent_tool_id: None });
            }
            "agent_thought_chunk" => {
                let text = chunk_text(&u["content"]);
                if text.is_empty() {
                    return;
                }
                let id = format!("{}-thinking", self.message_id(u));
                o.ev(ChatEventKind::ThinkingDelta { message_id: id, text, parent_tool_id: None });
            }
            // The prompt was shown when it was sent (and a replay's are dropped above).
            "user_message_chunk" => {}
            "tool_call" | "tool_call_update" => self.on_tool(u, o),
            "plan" => {
                self.flush_text(o);
                self.plans += 1;
                let id = format!("plan-{}-{}", self.turns, self.plans);
                let plan: Vec<Value> = u["entries"].as_array().into_iter().flatten().map(|e| json!({"step": e["content"].as_str().unwrap_or(""), "status": e["status"].as_str().unwrap_or("pending")})).collect();
                let n = plan.len();
                o.ev(ChatEventKind::ToolStart { id: id.clone(), name: "update_plan".into(), summary: format!("update_plan · {n} steps"), input: json!({"plan": plan}), parent_tool_id: None });
                o.ev(ChatEventKind::ToolEnd { id, ok: true, output: String::new(), artifact: None, pictures: None });
            }
            "available_commands_update" => {
                self.commands = u["availableCommands"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| {
                        Some(CommandInfo {
                            name: c["name"].as_str()?.to_string(),
                            description: c["description"].as_str().unwrap_or("").to_string(),
                            argument_hint: c["input"]["hint"].as_str().unwrap_or("").to_string(),
                            aliases: Vec::new(),
                            kind: CommandKind::Command,
                        })
                    })
                    .collect();
                let before = self.last_ready.clone();
                self.ready(o);
                if self.last_ready != before {
                    o.ev(ChatEventKind::Commands { commands: self.commands.clone() });
                }
            }
            "current_mode_update" => {
                if let Some(m) = u["currentModeId"].as_str() {
                    // (Before coool's own mode is confirmed the agent may still be in its default: no prompt goes then.)
                    self.mode = m.to_string();
                    if !self.mode_checked(o) {
                        return;
                    }
                    self.ready(o);
                    if self.plan_only
                        && m != "plan"
                        && let Some(sid) = self.session.clone()
                    {
                        o.ev(ChatEventKind::notice(NoticeLevel::Warn, format!("{} left plan mode; coool put it back (this chat reads and answers only).", self.flavor.name())));
                        self.request("session/set_mode", json!({"sessionId": sid, "modeId": "plan"}), Req::SetMode("plan".into()), o);
                    }
                }
            }
            "config_option_update" => {
                self.read_settings(&json!({"configOptions": u["configOptions"]}));
                if !self.mode_checked(o) {
                    return;
                }
                self.ready(o);
            }
            "usage_update" => {
                if let Some(s) = u["size"].as_u64().filter(|s| *s > 0) {
                    self.context_window = Some(s);
                }
                // OpenCode says 0 right after a cancel: not a context fill.
                if let Some(used) = u["used"].as_u64().filter(|u| *u > 0) {
                    self.totals.context = used;
                    o.ev(ChatEventKind::Usage { model: self.model.clone(), tokens: self.totals.clone(), context_window: self.context_window });
                }
                if let Some(c) = u["cost"]["amount"].as_f64() {
                    self.cost_now = c;
                    if !self.in_turn || std::mem::take(&mut self.cost_baseline) {
                        self.cost_shown = c;
                    }
                }
                self.ready(o);
            }
            // `session_info_update` (a title), compaction and anything newer: nothing to show yet.
            _ => {}
        }
    }

    fn on_tool(&mut self, u: &Value, o: &mut Out) {
        let Some(id) = u["toolCallId"].as_str().map(str::to_string) else { return };
        self.flush_text(o);
        self.segment += 1;
        // An id is one operation per turn (review finding 3, 0.10.2): a fresh `tool_call` reusing an id that ended in
        // this turn, or announcing one already announced, is a new operation coool never approved; in a guarded chat
        // so is any further end reported for an ended id. Guarded chats stop; others show it as a new call.
        let fresh = u["sessionUpdate"] == "tool_call";
        if let Some(t) = self.tools.get(&id)
            && ((fresh && (t.ended || t.announced)) || (self.guard && t.ended && u["status"].as_str().is_some()))
        {
            if self.guard {
                self.stop_unasked(&format!("it reported a new operation under the id of an earlier tool call of this turn (`{}`), which coool never allowed", crate::util::one_line(&id, 60)), o);
                return;
            }
            if fresh {
                self.tools.remove(&id);
            }
        }
        let t = self.tools.entry(id.clone()).or_default();
        t.announced |= fresh;
        merge(&mut t.call, u);
        let status = t.call["status"].as_str().unwrap_or("pending").to_string();
        let done = matches!(status.as_str(), "completed" | "failed" | "cancelled");
        let call = t.call.clone();
        let started = t.started;
        // Checked once, when the call first reports any end (later updates of it change nothing): a failed or
        // cancelled call may have acted too (only one coool's policy refused is known not to have); its approval is
        // used up either way.
        let tripped = if self.guard && done && !t.ended {
            let approved = self.consume_approval(&id, &call);
            let refused = status != "completed" && self.refused.remove(&id);
            if refused { None } else { unasked(self.flavor, &call, &self.policy, approved).map(|why| (why, call)) }
        } else {
            None
        };
        // OpenCode announces a call `pending` before its input is known: it is shown once it runs (or is asked about).
        if !started && (status != "pending" || done) {
            self.start_tool(&id, o);
        }
        if done {
            self.end_tool(&id, o);
        }
        if let Some((why, call)) = tripped {
            let what = self.may_have_changed(&call);
            self.stop_unasked(&format!("{why}. What may have changed: {what}"), o);
        }
    }

    /// The files a call the guard stopped may have changed, in words: the paths it named, or, for a command, all the
    /// wall lets it write.
    fn may_have_changed(&self, call: &Value) -> String {
        let named: Vec<String> = policy::call_paths(call, true).iter().map(|p| self.policy.resolve(p)).map(|p| self.policy.inside(&p).map(|r| r.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string_lossy().into_owned())).collect();
        let kind = call["kind"].as_str().unwrap_or("");
        let command = kind == "execute" || policy::call_command(self.flavor, call).is_some();
        if !command && !named.is_empty() {
            return named.join(", ");
        }
        if self.build {
            "any file in this project its wall lets it write (not .git, agent instruction files or secrets), and its own state folders".into()
        } else {
            "nothing in this project (its wall is read-only); only its own state folders".into()
        }
    }

    /// The guard tripped ([`unasked`]): said plainly, and the chat stops (its CLI is ended; nothing more is sent).
    fn stop_unasked(&mut self, why: &str, o: &mut Out) {
        self.queue.clear();
        let why = why.trim_end_matches('.');
        o.ev(ChatEventKind::notice(NoticeLevel::Error, format!("coool stopped this {} chat: {why}. Its wall held; start a new chat to go on.", self.flavor.name())));
        o.close = true;
    }

    fn start_tool(&mut self, id: &str, o: &mut Out) {
        let flavor = self.flavor;
        let Some(t) = self.tools.get_mut(id) else { return };
        if t.started {
            return;
        }
        t.started = true;
        let (name, summary, input) = tool_view(flavor, &t.call);
        o.ev(ChatEventKind::ToolStart { id: id.to_string(), name, summary, input, parent_tool_id: None });
    }

    fn end_tool(&mut self, id: &str, o: &mut Out) {
        let Some(t) = self.tools.get_mut(id) else { return };
        if t.ended {
            return;
        }
        t.ended = true;
        let ok = t.call["status"] == "completed";
        o.ev(ChatEventKind::ToolEnd { id: id.to_string(), ok, output: clip(&tool_output(&t.call), MAX_OUTPUT), artifact: None, pictures: None });
    }

    fn on_response(&mut self, v: &Value, o: &mut Out) {
        let Some(kind) = rpc_id(&v["id"]).and_then(|id| self.pending.remove(&id)) else { return };
        if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
            let msg = error_text(err);
            match kind {
                // A reopen that failed says so plainly; nothing new is started in its place.
                Req::Open if self.resume.is_some() => {
                    let name = self.flavor.name();
                    self.fail_open(&format!("{name} couldn't reopen this chat's session ({msg}). coool started nothing in its place: start a new chat in this folder to go on."), o)
                }
                Req::Init | Req::Open => self.fail_open(&msg, o),
                // A chat that can't be put in the mode it was opened for (a reopened chat's recorded one) sends nothing.
                Req::SetupMode(m) => {
                    let how = if self.resume.is_some() { "reopen this chat in" } else { "switch to" };
                    self.fail_open(&format!("{} couldn't {how} {m} mode ({msg}). coool sent nothing.", self.flavor.name()), o)
                }
                Req::SetMode(_) if self.plan_only => {
                    o.ev(ChatEventKind::notice(NoticeLevel::Error, format!("{} couldn't stay in plan mode: {msg}. coool stopped the chat.", self.flavor.name())));
                    o.close = true;
                }
                Req::Setup(what) => {
                    o.ev(ChatEventKind::notice(NoticeLevel::Error, format!("{} couldn't {what}: {msg}", self.flavor.name())));
                    self.setup = self.setup.saturating_sub(1);
                    self.next_prompt(o);
                }
                Req::Prompt => {
                    self.flush_text(o);
                    o.ev(ChatEventKind::notice(NoticeLevel::Error, msg));
                    self.end_turn(false, o);
                }
                Req::SetModel(m) => o.ev(ChatEventKind::notice(NoticeLevel::Error, format!("Could not switch to {m}: {msg}"))),
                Req::SetMode(m) => o.ev(ChatEventKind::notice(NoticeLevel::Error, format!("Could not switch to {m} mode: {msg}"))),
            }
            o.ev(ChatEventKind::State { state: self.state() });
            return;
        }
        let r = &v["result"];
        match kind {
            Req::Init => {
                self.cli_version = r["agentInfo"]["version"].as_str().map(str::to_string);
                let caps = &r["agentCapabilities"];
                self.can_resume = caps["sessionCapabilities"]["resume"].is_object();
                self.can_load = caps["loadSession"].as_bool() == Some(true);
                self.open(o);
            }
            Req::Open => {
                self.text = None;
                self.tools.clear();
                self.loading = false;
                self.session = r["sessionId"].as_str().map(str::to_string).or(self.resume.clone());
                if let Some((port, pw)) = self.verify.clone() {
                    let home = dirs::home_dir().map(|h| h.to_string_lossy().into_owned()).unwrap_or_default();
                    let build = self.build;
                    if let Err(e) = fetch_agents(port, &pw).and_then(|a| permissions_ok(&a, &home, build)) {
                        self.fail_open(&format!("coool didn't open this {} chat: {e}", self.flavor.name()), o);
                        return;
                    }
                }
                if self.settings_changed() {
                    self.fail_open(&format!("coool didn't open this {} chat: its settings ({AGY_SETTINGS_FILE}) changed while it started", self.flavor.name()), o);
                    o.close = true;
                    return;
                }
                self.read_settings(r);
                self.sync_mode();
                self.opened(o);
            }
            Req::Setup(_) => {
                self.setup = self.setup.saturating_sub(1);
                self.next_prompt(o);
            }
            Req::SetupMode(m) => {
                self.mode = m;
                self.setup = self.setup.saturating_sub(1);
                if !self.mode_checked(o) {
                    return;
                }
                self.ready(o);
                self.next_prompt(o);
            }
            Req::Prompt => {
                self.flush_text(o);
                let u = &r["usage"];
                if u.is_object() {
                    let g = |k: &str| u[k].as_u64().unwrap_or(0);
                    self.totals.input += g("inputTokens");
                    self.totals.cached += g("cachedReadTokens");
                    self.totals.output += g("outputTokens") + g("thoughtTokens");
                    self.totals.turn_output = g("outputTokens") + g("thoughtTokens");
                    if g("totalTokens") > 0 {
                        o.ev(ChatEventKind::Usage { model: self.model.clone(), tokens: self.totals.clone(), context_window: self.context_window });
                    }
                }
                let stop = r["stopReason"].as_str().unwrap_or("end_turn");
                let note = match stop {
                    "end_turn" | "cancelled" => None,
                    "max_tokens" => Some("The model stopped: it reached its output token limit."),
                    "max_turn_requests" => Some("The agent stopped: it reached its limit of model requests for one turn."),
                    "refusal" => Some("The model refused to continue."),
                    _ => Some("The turn ended for a reason coool doesn't know."),
                };
                if let Some(n) = note {
                    o.ev(ChatEventKind::notice(NoticeLevel::Warn, n));
                }
                self.end_turn(stop == "end_turn", o);
            }
            Req::SetModel(m) => {
                self.model = m;
                self.context_window = None;
                self.ready(o);
            }
            Req::SetMode(m) => {
                self.mode = m;
                if !self.mode_checked(o) {
                    return;
                }
                self.ready(o);
                self.next_prompt(o);
            }
        }
    }

    fn end_turn(&mut self, ok: bool, o: &mut Out) {
        self.in_turn = false;
        // Calls the agent never closed (cancelled mid-step).
        let open: Vec<String> = self.tools.iter().filter(|(_, t)| t.started && !t.ended).map(|(id, _)| id.clone()).collect();
        for id in open {
            if let Some(t) = self.tools.get_mut(&id) {
                t.ended = true;
            }
            o.ev(ChatEventKind::ToolEnd { id, ok: false, output: "stopped".into(), artifact: None, pictures: None });
        }
        self.tools.clear();
        // Approvals are for this turn's calls only.
        self.allowed.clear();
        self.refused.clear();
        self.cancel_asks(o);
        let ms = self.turn_started.take().map(|t| t.elapsed().as_millis() as u64).unwrap_or(0);
        o.ev(ChatEventKind::TurnEnd { duration_ms: ms, ok });
        if self.cost_now > self.cost_shown + 1e-9 {
            o.ev(ChatEventKind::Cost { usd: self.cost_now - self.cost_shown });
        }
        self.cost_shown = self.cost_now;
        // Plan asked for mid-turn: the turn and its tools are over, so the agent is put in plan now (before any prompt).
        if std::mem::take(&mut self.plan_after_turn)
            && let Some(sid) = self.session.clone()
        {
            self.request("session/set_mode", json!({"sessionId": sid, "modeId": "plan"}), Req::SetMode("plan".into()), o);
        }
        self.next_prompt(o);
        o.ev(ChatEventKind::State { state: self.state() });
    }

    /// Questions still waiting are withdrawn (the turn ended or was stopped).
    fn cancel_asks(&mut self, o: &mut Out) {
        for (_, a) in self.asks.drain() {
            o.write(&json!({"jsonrpc": "2.0", "id": a.id, "result": {"action": "cancel"}}));
        }
    }

    fn on_server_request(&mut self, v: &Value, o: &mut Out) {
        let id = v["id"].clone();
        let p = &v["params"];
        match v["method"].as_str().unwrap_or("") {
            // Nothing is allowed before the chat's mode is confirmed (no prompt has gone yet either).
            "session/request_permission" if self.setup > 0 || self.session.is_none() => {
                o.write(&json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": {"outcome": "cancelled"}}}));
                o.ev(ChatEventKind::notice(NoticeLevel::Warn, format!("coool refused a request {} made before its mode was confirmed.", self.flavor.name())));
            }
            // One question per call (review finding 3, 0.10.2): a second request for a call already answered (a guarded
            // chat's approval or refusal not yet used) or for one that ended in this turn is refused, never re-answered.
            "session/request_permission"
                if p["toolCall"]["toolCallId"].as_str().is_some_and(|tid| self.tools.get(tid).is_some_and(|t| t.ended) || (self.guard && (self.allowed.contains_key(tid) || self.refused.contains(tid)))) =>
            {
                o.write(&json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": {"outcome": "cancelled"}}}));
                o.ev(ChatEventKind::notice(NoticeLevel::Warn, format!("coool refused a request {} made again for a tool call it had already answered or that had ended.", self.flavor.name())));
            }
            "session/request_permission" => {
                // The call it is about is shown first (OpenCode asks while the call is still `pending`).
                if let Some(tid) = p["toolCall"]["toolCallId"].as_str() {
                    let tid = tid.to_string();
                    self.flush_text(o);
                    let t = self.tools.entry(tid.clone()).or_default();
                    let mut tc = p["toolCall"].clone();
                    if let Some(m) = tc.as_object_mut() {
                        m.remove("status");
                    }
                    merge(&mut t.call, &tc);
                    self.start_tool(&tid, o);
                }
                self.sync_mode();
                let d = policy::decide(self.flavor, p, &self.policy);
                // Only a guarded chat keeps approvals: bound to the call's kind and paths, used once.
                if self.guard
                    && d.verdict == Verdict::Allow
                    && let Some(tid) = p["toolCall"]["toolCallId"].as_str()
                {
                    let tc = &p["toolCall"];
                    let paths = policy::call_paths(tc, true).iter().map(|x| self.policy.resolve(x)).collect();
                    self.allowed.insert(tid.to_string(), (tc["kind"].as_str().unwrap_or("").to_string(), paths));
                } else if self.guard
                    && let Some(tid) = p["toolCall"]["toolCallId"].as_str()
                {
                    self.allowed.remove(tid);
                    self.refused.insert(tid.to_string());
                }
                let outcome = match &d.option_id {
                    Some(opt) => json!({"outcome": "selected", "optionId": opt}),
                    None => json!({"outcome": "cancelled"}),
                };
                o.write(&json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": outcome}}));
                let level = if d.verdict == Verdict::Allow { NoticeLevel::Info } else { NoticeLevel::Warn };
                o.ev(ChatEventKind::notice(level, d.line));
            }
            "elicitation/create" if p["mode"].as_str().is_none_or(|m| m == "form") => {
                let (questions, props) = elicitation_questions(p);
                let rid = match &id {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                self.flush_text(o);
                self.asks.insert(rid.clone(), Ask { id, props });
                o.ev(ChatEventKind::Question { request_id: rid, questions });
                o.ev(ChatEventKind::State { state: self.state() });
            }
            "elicitation/create" => {
                o.write(&json!({"jsonrpc": "2.0", "id": id, "result": {"action": "decline"}}));
                let url = p["url"].as_str().unwrap_or("");
                o.ev(ChatEventKind::needs_terminal(format!("{} asked to open a page this chat can't show ({url}); continue in the terminal", self.flavor.name())));
            }
            m => {
                // `fs/*` and `terminal/*`: coool declared neither, so the agent uses its own tools; anything else is new.
                o.write(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("{m} is not offered by coool")}}));
            }
        }
    }

    fn prompt_blocks(text: &str, atts: &[crate::attach::Attachment]) -> Result<Value> {
        if atts.is_empty() {
            return Ok(json!([{"type": "text", "text": text}]));
        }
        // Claude's blocks (images, then the text with its attachment markers) in ACP's shape.
        let dir = crate::attach::store_dir().context("no folder for attachments")?;
        let blocks = crate::attach::claude_content(&dir, text, atts)?;
        Ok(Value::Array(
            blocks
                .as_array()
                .into_iter()
                .flatten()
                .map(|b| if b["type"] == "image" { json!({"type": "image", "mimeType": b["source"]["media_type"], "data": b["source"]["data"]}) } else { b.clone() })
                .collect(),
        ))
    }
}

/// Why a completed tool call of a guarded chat ([`Acp::guarded`]) shows the agent acted without coool, or None: a
/// command of its own (an execute call or its shell tool; coool's `run` tool is coool's), or an edit naming a path in
/// the project that coool's policy never allowed (`allowed`). An edit outside the project (agy's plan files in its own
/// folder) is the wall's to hold.
pub(crate) fn unasked(flavor: Flavor, call: &Value, policy: &policy::Policy, allowed: bool) -> Option<String> {
    let name = call["name"].as_str().unwrap_or("");
    let title = call["title"].as_str().unwrap_or("");
    if [name, title].iter().any(|n| run::is_run_tool(n)) || policy::mcp_call(call).is_some_and(|(srv, _, _)| policy.mcp.iter().any(|m| *m == srv)) {
        return None;
    }
    let kind = call["kind"].as_str().unwrap_or("");
    if kind == "execute" || policy::SHELL_TOOLS.iter().any(|t| name.eq_ignore_ascii_case(t)) {
        let cmd = policy::call_command(flavor, call).unwrap_or_else(|| title.to_string());
        return Some(format!("it ran a command coool never allowed (`{}`)", crate::util::one_line(&cmd, 80)));
    }
    let edit = matches!(kind, "edit" | "delete" | "move") || policy::EDIT_TOOLS.iter().any(|t| name.eq_ignore_ascii_case(t));
    if edit && !allowed {
        let inside: Vec<String> = policy::call_paths(call, true).iter().filter_map(|p| policy.inside(&policy.resolve(p))).map(|r| r.to_string_lossy().into_owned()).collect();
        if let Some(first) = inside.first() {
            let what = if first.is_empty() { "the project folder" } else { first.as_str() };
            return Some(format!("it changed {what} without asking coool"));
        }
    }
    None
}

/// Antigravity's own settings file, in a chat's own state folder (APP_SPEC "Ladder 3.11", "3.14"; the person's
/// `~/.gemini` is never read).
pub const AGY_SETTINGS_FILE: &str = ".gemini/antigravity-cli/settings.json";

/// Whether agy's settings (`text`, its `settings.json`; None: there is none) let an Antigravity chat open: agy can't
/// be told over ACP to refuse its own shell, so coool refuses to open a chat whose settings let commands run without
/// asking: an allow rule (any `allow` list, at any depth) naming commands (`command(...)`, `command`, `*`), or a tool
/// execution policy of `always-proceed` / `proceed-in-sandbox` anywhere. A file that doesn't read as JSON refuses too
/// (fail closed). What agy's organisation settings say can't be seen from here: the wall is what holds then.
pub fn agy_settings_ok(text: Option<&str>) -> Result<(), String> {
    let Some(text) = text else { return Ok(()) };
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| format!("Antigravity's settings (the chat's {AGY_SETTINGS_FILE}) didn't read as JSON ({e})"))?;
    fn walk(v: &Value, key: &str, out: &mut Option<String>) {
        if out.is_some() {
            return;
        }
        match v {
            Value::Object(m) => m.iter().for_each(|(k, x)| walk(x, k, out)),
            Value::Array(a) if key.to_ascii_lowercase().contains("allow") => {
                for e in a.iter().filter_map(Value::as_str) {
                    let l = e.trim().to_ascii_lowercase();
                    let tool = l.split(['(', ':']).next().unwrap_or("").trim();
                    if l == "*" || tool == "command" || tool.starts_with("run_command") {
                        *out = Some(format!("its allow rule `{e}` runs commands without asking"));
                        return;
                    }
                    // An edit allowed outright is made before coool is asked (and the wall lets it land).
                    if ["edit", "write", "replace", "patch", "delete", "move"].iter().any(|w| tool.starts_with(w)) || policy::EDIT_TOOLS.contains(&tool) {
                        *out = Some(format!("its allow rule `{e}` makes edits without asking"));
                        return;
                    }
                }
            }
            Value::Bool(true) if ["autoaccept", "auto_accept", "autoapprove", "auto_approve", "yolo", "skippermissions", "dangerously"].iter().any(|w| key.to_ascii_lowercase().replace('-', "").contains(w)) => {
                *out = Some(format!("its `{key}` is on: it acts without asking"));
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, key, out)),
            Value::String(s) if matches!(s.trim().to_ascii_lowercase().as_str(), "always-proceed" | "proceed-in-sandbox") => *out = Some(format!("its `{key}` is `{s}`: commands run without asking")),
            _ => {}
        }
    }
    let mut why = None;
    walk(&v, "", &mut why);
    match why {
        Some(w) => Err(format!("Antigravity's settings (the chat's {AGY_SETTINGS_FILE}) let it act without asking coool: {w}. Remove that rule to chat with Antigravity in coool")),
        None => Ok(()),
    }
}

/// The bytes of agy's settings file at `path` as read once (None: no file there), or why it couldn't be read.
pub fn agy_settings_read(path: Option<&std::path::Path>) -> Result<Option<Vec<u8>>, String> {
    let Some(p) = path else { return Ok(None) };
    match std::fs::read(p) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Antigravity's settings (the chat's {AGY_SETTINGS_FILE}) couldn't be read ({e})")),
    }
}

/// [`agy_settings_ok`] for one read of the file's bytes (that copy is what is checked, and compared later).
pub fn agy_settings_ok_bytes(b: Option<&[u8]>) -> Result<(), String> {
    match b {
        None => Ok(()),
        Some(b) => agy_settings_ok(Some(std::str::from_utf8(b).map_err(|_| format!("Antigravity's settings (the chat's {AGY_SETTINGS_FILE}) aren't text"))?)),
    }
}

/// [`agy_settings_ok`] for the file at `path` (None, or no file there: no settings).
#[cfg(test)]
pub fn agy_settings_ok_at(path: Option<&std::path::Path>) -> Result<(), String> {
    agy_settings_ok_bytes(agy_settings_read(path)?.as_deref())
}

/// The permissions an OpenCode chat must have denied, in every agent (phase 1; a build chat's `edit` may be `ask`).
pub(crate) const DENIED: &[&str] = &["bash", "edit", "external_directory"];

/// Whether every agent of `agents` (OpenCode's `GET /agent`: `[{name, permission: [{permission, pattern, action}]}]`,
/// rules in order, the last match winning) refuses each of [`DENIED`] on its own: a `{p, "*", deny}` rule, and after
/// the last such rule none for `p` (by name or wildcard) that isn't `deny`. In a build chat (`build`) `edit` must
/// instead end on `{edit, "*", ask}` (or deny) with no later rule allowing it, so every edit is asked about and coool's
/// policy answers it; `bash` and `external_directory` stay denied. The one exception: OpenCode's own
/// `external_directory` allow for its tool output folder under `home` (it reads back what its tools printed).
/// Anything else, or a list that doesn't read as one, is a refusal naming the agent and permission.
pub(crate) fn permissions_ok(agents: &Value, home: &str, build: bool) -> Result<(), String> {
    let list = agents.as_array().filter(|a| !a.is_empty()).ok_or("OpenCode listed no agents")?;
    let own = format!("{}/.local/share/opencode/tool-output/", home.trim_end_matches('/'));
    let phase = if build { "build chats ask before edits and deny" } else { "phase 1 denies" };
    for a in list {
        let name = a["name"].as_str().unwrap_or("?");
        let rules = a["permission"].as_array().ok_or_else(|| format!("OpenCode's agent {name} lists no permissions"))?;
        let field = |r: &Value, k: &str| r[k].as_str().unwrap_or("").to_string();
        for p in DENIED {
            // What the last catch-all may be, and what a later rule may be.
            let ask_ok = build && *p == "edit";
            let ends: &[&str] = if ask_ok { &["deny", "ask"] } else { &["deny"] };
            let last = rules.iter().rposition(|r| field(r, "permission") == *p && field(r, "pattern") == "*" && ends.contains(&field(r, "action").as_str()));
            let Some(i) = last else {
                let want = if ask_ok { "ask about or deny" } else { "deny" };
                return Err(format!("OpenCode's agent {name} doesn't {want} {p}"));
            };
            for r in &rules[i + 1..] {
                let (perm, pattern, action) = (field(r, "permission"), field(r, "pattern"), field(r, "action"));
                if !glob(&perm, p) || ends.contains(&action.as_str()) {
                    continue;
                }
                let own_output = *p == "external_directory" && action == "allow" && pattern.starts_with(&own) && !pattern.contains("..");
                if !own_output {
                    return Err(format!("OpenCode's settings let its agent {name} {action} {perm} `{pattern}` (coool's {phase} {p}); check its organisation or managed settings"));
                }
            }
        }
    }
    Ok(())
}

/// OpenCode's wildcard: `*` any run, `?` one character, everything else literal.
fn glob(pat: &str, s: &str) -> bool {
    let (p, s): (Vec<char>, Vec<char>) = (pat.chars().collect(), s.chars().collect());
    let (mut i, mut j, mut star, mut mark) = (0, 0, None, 0);
    while j < s.len() {
        if i < p.len() && (p[i] == '?' || p[i] == s[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some(i);
            mark = j;
            i += 1;
        } else if let Some(st) = star {
            i = st + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    while i < p.len() && p[i] == '*' {
        i += 1;
    }
    i == p.len()
}

/// `GET /agent` from OpenCode's own server on 127.0.0.1:`port` (HTTP Basic, user `opencode`), parsed. 10 s at most.
pub(crate) fn fetch_agents(port: u16, password: &str) -> std::result::Result<Value, String> {
    use base64::Engine;
    use std::io::{Read, Write};
    let err = |e: std::io::Error| format!("couldn't read OpenCode's permissions: {e}");
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(err)?;
    s.set_read_timeout(Some(Duration::from_secs(10))).map_err(err)?;
    let auth = base64::engine::general_purpose::STANDARD.encode(format!("opencode:{password}"));
    write!(s, "GET /agent HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Basic {auth}\r\nAccept: application/json\r\nConnection: close\r\n\r\n").map_err(err)?;
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).map_err(err)?;
    let end = buf.windows(4).position(|w| w == b"\r\n\r\n").ok_or("OpenCode's server gave no answer")?;
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    let body = &buf[end + 4..];
    let status = head.lines().next().unwrap_or("");
    if !status.contains(" 200") {
        return Err(format!("OpenCode's server answered `{status}` for its permissions"));
    }
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { dechunk(body) } else { body.to_vec() };
    serde_json::from_slice(&body).map_err(|e| format!("OpenCode's permissions didn't read as JSON: {e}"))
}

/// An HTTP/1.1 chunked body, joined.
fn dechunk(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(i) = rest.windows(2).position(|w| w == b"\r\n") {
        let size = String::from_utf8_lossy(&rest[..i]);
        let n = usize::from_str_radix(size.split(';').next().unwrap_or("").trim(), 16).unwrap_or(0);
        let after = &rest[i + 2..];
        if n == 0 || after.len() < n {
            break;
        }
        out.extend_from_slice(&after[..n]);
        rest = after[n..].strip_prefix(b"\r\n").unwrap_or(&after[n..]);
    }
    out
}

/// A JSON-RPC id coool sent (a number; echoed as a string by some agents).
fn rpc_id(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))
}

fn error_text(err: &Value) -> String {
    let msg = err["message"].as_str().unwrap_or("unknown error").to_string();
    // OpenCode puts the provider's own words in `data` (`{message}` or a string).
    let detail = err["data"]["message"].as_str().or(err["data"]["safeMessage"].as_str()).or(err["data"].as_str()).filter(|d| !d.is_empty() && !msg.contains(*d));
    match detail {
        Some(d) => format!("{msg}: {d}"),
        None => msg,
    }
}

/// The text of a content chunk (`{type: text, text}`; a resource link or image is named).
fn chunk_text(c: &Value) -> String {
    match c["type"].as_str() {
        Some("text") => c["text"].as_str().unwrap_or("").to_string(),
        Some("resource_link") => format!("[{}]", c["name"].as_str().or(c["uri"].as_str()).unwrap_or("link")),
        Some("resource") => c["resource"]["text"].as_str().unwrap_or("").to_string(),
        Some("image") => "[image]".into(),
        _ => String::new(),
    }
}

/// `update`'s non-null fields over `into` (ACP: an omitted or null field keeps the earlier value).
fn merge(into: &mut Value, update: &Value) {
    if !into.is_object() {
        *into = json!({});
    }
    let (Some(dst), Some(src)) = (into.as_object_mut(), update.as_object()) else { return };
    for (k, v) in src {
        if !v.is_null() && k != "sessionUpdate" {
            dst.insert(k.clone(), v.clone());
        }
    }
}

/// (name, summary, input) for a tool call, in the vocabulary the UI renders for Claude Code: `Read {file_path}`,
/// `Edit {file_path, old_string, new_string}`, `Write {file_path, content}`, `Bash {command}`, `Grep {pattern}`,
/// `WebFetch {url}`, `WebSearch {query}`, `Task {description}`; anything else by its own name.
fn tool_view(flavor: Flavor, tc: &Value) -> (String, String, Value) {
    let raw = &tc["rawInput"];
    let title = tc["title"].as_str().unwrap_or("");
    let name = tc["name"].as_str().unwrap_or("");
    let kind = tc["kind"].as_str().unwrap_or("other");
    let first_path = || policy::call_paths(tc, true).into_iter().next();
    // coool's own `run` tool (an MCP tool, `kind: other`; agy's lazy form `call_mcp_tool {ServerName, ToolName,
    // Arguments}` too): shown as the command it ran.
    let lazy_run = policy::mcp_call(tc).filter(|(srv, tool, _)| srv == run::SERVER && tool == run::TOOL).map(|(_, _, args)| args);
    if lazy_run.is_some() || [name, title].iter().any(|n| run::is_run_tool(n)) {
        let args = lazy_run.unwrap_or_else(|| raw.clone());
        let cmd = args["command"].as_str().unwrap_or(title).to_string();
        let input = json!({"command": cmd, "description": "coool's command wall"});
        return ("Bash".into(), crate::util::tool_summary("Bash", &input), input);
    }
    let pick = |ks: &[&str]| ks.iter().find_map(|k| raw[*k].as_str().filter(|s| !s.is_empty()).map(str::to_string));
    let (n, input) = match kind {
        "read" => ("Read", json!({"file_path": first_path().unwrap_or_else(|| title.to_string())})),
        "edit" | "delete" | "move" => {
            let diff = tc["content"].as_array().and_then(|a| a.iter().find(|c| c["type"] == "diff")).cloned();
            let path = diff.as_ref().and_then(|d| d["path"].as_str().map(str::to_string)).or_else(first_path).unwrap_or_else(|| title.to_string());
            match diff {
                Some(d) if d["oldText"].as_str().is_none_or(str::is_empty) => ("Write", json!({"file_path": path, "content": d["newText"]})),
                Some(d) => ("Edit", json!({"file_path": path, "old_string": d["oldText"], "new_string": d["newText"]})),
                None => {
                    let content = pick(&["content", "Content", "CodeContent"]);
                    match content {
                        Some(c) if matches!(name, "write_file" | "write_to_file" | "write") => ("Write", json!({"file_path": path, "content": c})),
                        _ => ("Edit", json!({"file_path": path})),
                    }
                }
            }
        }
        "execute" => ("Bash", json!({"command": policy::call_command(flavor, tc).unwrap_or_else(|| title.to_string())})),
        "search" => ("Grep", json!({"pattern": pick(&["pattern", "Pattern", "query", "Query"]).unwrap_or_else(|| title.to_string()), "path": first_path()})),
        "fetch" => match pick(&["url", "Url", "URL"]) {
            Some(u) => ("WebFetch", json!({"url": u})),
            None => ("WebSearch", json!({"query": pick(&["query", "Query"]).unwrap_or_else(|| title.to_string())})),
        },
        "think" if title.eq_ignore_ascii_case("task") || name.is_empty() => ("Task", json!({"description": pick(&["description", "prompt"]).unwrap_or_else(|| title.to_string())})),
        _ => {
            let n = if name.is_empty() { title } else { name };
            let n = if n.is_empty() { "tool" } else { n };
            let summary = if !title.is_empty() && title != n { format!("{n} · {}", crate::util::one_line(title, 140)) } else { crate::util::tool_summary(n, raw) };
            return (n.to_string(), summary, if raw.is_null() { json!({}) } else { raw.clone() });
        }
    };
    (n.to_string(), crate::util::tool_summary(n, &input), input)
}

/// What a finished call printed: its text content, else `rawOutput` (a string, `{output}` or `{error}`), else the
/// files its diffs changed.
fn tool_output(tc: &Value) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut diffs: Vec<String> = Vec::new();
    for c in tc["content"].as_array().into_iter().flatten() {
        match c["type"].as_str() {
            Some("content") => {
                let t = chunk_text(&c["content"]);
                if !t.is_empty() {
                    parts.push(t);
                }
            }
            Some("diff") => diffs.push(c["path"].as_str().unwrap_or("").to_string()),
            _ => {}
        }
    }
    if parts.is_empty() {
        let r = &tc["rawOutput"];
        if let Some(s) = r.as_str().or(r["output"].as_str()).or(r["error"].as_str()) {
            parts.push(s.to_string());
        }
    }
    if parts.is_empty() {
        parts = diffs;
    }
    parts.join("\n")
}

/// An `elicitation/create` form as questions: one per property, in order (choices from `enum` / `oneOf` / a
/// multi-select's items; yes/no for a boolean; free text otherwise). Returns the questions and (key, schema) pairs.
fn elicitation_questions(p: &Value) -> (Vec<Question>, Vec<(String, Value)>) {
    let message = p["message"].as_str().unwrap_or("").to_string();
    let props: Vec<(String, Value)> = p["requestedSchema"]["properties"].as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
    if props.is_empty() {
        let q = Question { id: "_".into(), header: String::new(), question: message, options: Vec::new(), multi_select: false, allow_other: true, secret: false };
        return (vec![q], Vec::new());
    }
    let single = props.len() == 1;
    let qs = props
        .iter()
        .map(|(k, s)| {
            let (options, multi) = choices(s);
            let desc = s["description"].as_str().unwrap_or("");
            let question = if single && !message.is_empty() {
                if desc.is_empty() { message.clone() } else { format!("{message}\n\n{desc}") }
            } else if !desc.is_empty() {
                desc.to_string()
            } else {
                s["title"].as_str().unwrap_or(k).to_string()
            };
            Question {
                id: k.clone(),
                header: s["title"].as_str().unwrap_or(k).to_string(),
                question,
                allow_other: options.is_empty(),
                options,
                multi_select: multi,
                secret: false,
            }
        })
        .collect();
    (qs, props)
}

/// A property's choices as options (label = the title, else the value) and whether several may be picked.
fn choices(s: &Value) -> (Vec<QuestionOption>, bool) {
    let titled = |a: &Value| -> Vec<QuestionOption> { a.as_array().into_iter().flatten().filter_map(|o| Some(QuestionOption { label: o["title"].as_str().or(o["const"].as_str())?.to_string(), description: String::new() })).collect() };
    let plain = |a: &Value| -> Vec<QuestionOption> { a.as_array().into_iter().flatten().filter_map(|o| Some(QuestionOption { label: o.as_str()?.to_string(), description: String::new() })).collect() };
    match s["type"].as_str() {
        Some("array") => {
            let it = &s["items"];
            (if it["enum"].is_array() { plain(&it["enum"]) } else { titled(&it["anyOf"]) }, true)
        }
        Some("boolean") => (vec![QuestionOption { label: "Yes".into(), description: String::new() }, QuestionOption { label: "No".into(), description: String::new() }], false),
        _ if s["enum"].is_array() => (plain(&s["enum"]), false),
        _ if s["oneOf"].is_array() => (titled(&s["oneOf"]), false),
        _ => (Vec::new(), false),
    }
}

/// One answer as the property's value (a choice's label back to its `const`; numbers parsed).
fn answer_value(s: &Value, picked: &[String]) -> Option<Value> {
    let unlabel = |list: &Value, label: &str| -> Value {
        list.as_array().into_iter().flatten().find(|o| o["title"].as_str() == Some(label)).map(|o| o["const"].clone()).unwrap_or_else(|| json!(label))
    };
    let first = picked.first()?.clone();
    Some(match s["type"].as_str() {
        Some("array") => Value::Array(picked.iter().map(|p| unlabel(&s["items"]["anyOf"], p)).collect()),
        Some("boolean") => json!(matches!(first.to_lowercase().as_str(), "yes" | "true" | "y")),
        Some("integer") => json!(first.trim().parse::<i64>().ok()?),
        Some("number") => json!(first.trim().parse::<f64>().ok()?),
        _ if s["oneOf"].is_array() => unlabel(&s["oneOf"], &first),
        _ => json!(picked.join(", ")),
    })
}

impl Backend for Acp {
    /// The mode asked for (or a reopened chat's recorded one); an OpenCode chat without one: its wall's (APP_SPEC
    /// "Ladder 3.12").
    fn start_mode(&self) -> Option<String> {
        self.want_mode.clone().or_else(|| (self.flavor == Flavor::OpenCode).then(|| if self.build { "build" } else { "plan" }.to_string()))
    }

    fn take_seed(&mut self) -> Vec<(u64, ChatEventKind)> {
        std::mem::take(&mut self.seed)
    }

    fn take_recorder(&mut self) -> Option<store::Recorder> {
        self.recorder.take()
    }

    fn start(&mut self, o: &mut Out) {
        let caps = json!({"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false, "elicitation": {"form": {}}});
        let info = json!({"name": crate::origin::CLIENT_NAME, "title": "coool", "version": env!("CARGO_PKG_VERSION")});
        self.request("initialize", json!({"protocolVersion": 1, "clientCapabilities": caps, "clientInfo": info}), Req::Init, o);
    }

    fn on_line(&mut self, line: &str, o: &mut Out) {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return };
        let has_id = v.get("id").is_some_and(|i| !i.is_null());
        let method = v.get("method").and_then(|m| m.as_str());
        match (has_id, method) {
            (true, Some(_)) => self.on_server_request(&v, o),
            (true, None) => self.on_response(&v, o),
            (false, Some("session/update")) => {
                let p = &v["params"];
                if self.session.as_deref().is_none_or(|s| p["sessionId"].as_str().is_none_or(|x| x == s)) {
                    self.on_update(&p["update"], o);
                }
            }
            _ => {}
        }
    }

    fn send(&mut self, text: &str, atts: &[crate::attach::Attachment], o: &mut Out) -> Result<()> {
        if self.open_failed {
            bail!(OPEN_FAILED_SEND);
        }
        let blocks = Self::prompt_blocks(text, atts)?;
        self.user_n += 1;
        let id = format!("u{}", self.user_n);
        o.ev(ChatEventKind::UserMessage { id: id.clone(), text: text.to_string(), steer: false, note_id: None, attachments: atts.to_vec() });
        // ACP runs one prompt at a time: a prompt sent mid-turn goes when the turn ends.
        self.queue.push((id, crate::attach::with_markers(text, atts), blocks));
        self.next_prompt(o);
        o.ev(ChatEventKind::State { state: self.state() });
        Ok(())
    }

    fn interrupt(&mut self, o: &mut Out) -> Result<()> {
        self.queue.clear();
        // A cancelled turn's approvals are never used later.
        self.allowed.clear();
        if self.in_turn
            && let Some(sid) = self.session.clone()
        {
            // The spec: questions pending when the turn is cancelled are answered `cancel`; the prompt's answer
            // (stopReason `cancelled`) then ends the turn.
            self.cancel_asks(o);
            o.write(&json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": sid}}));
        }
        o.ev(ChatEventKind::State { state: self.state() });
        Ok(())
    }

    fn set_model(&mut self, model: &str, o: &mut Out) -> Result<()> {
        let model = model.trim();
        if model.is_empty() {
            bail!("empty model");
        }
        match self.session.clone() {
            Some(sid) => self.request("session/set_model", json!({"sessionId": sid, "modelId": model}), Req::SetModel(model.to_string()), o),
            None => self.want_model = Some(model.to_string()),
        }
        Ok(())
    }

    fn set_permission_mode(&mut self, mode: &str, o: &mut Out) -> Result<()> {
        if !self.flavor.modes().contains(&mode) {
            bail!("unknown {} mode `{mode}` ({})", self.flavor.name(), self.flavor.modes().join(", "));
        }
        if self.plan_only && mode != "plan" {
            return Err(Unsupported { provider: self.flavor.provider(), what: "build mode in a chat started read-only (start a new chat in build mode)" }.into());
        }
        match self.session.clone() {
            // Plan while a build chat's turn runs (review finding 2, 0.10.2): an edit coool already allowed may still be
            // landing, so the turn is cancelled (queued prompts dropped, as a cancel does) and the chat says plan only
            // once the turn and its tools have ended ([`Acp::end_turn`]). Meanwhile its rules are plan's already.
            Some(sid) if mode == "plan" && self.in_turn && (self.build || self.guard) => {
                self.plan_asked = true;
                self.plan_after_turn = true;
                self.queue.clear();
                self.cancel_asks(o);
                o.write(&json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": sid}}));
                o.ev(ChatEventKind::notice(NoticeLevel::Info, format!("coool stopped {}'s turn to switch to plan mode; plan starts once the turn and its tools have ended.", self.flavor.name())));
                o.ev(ChatEventKind::State { state: self.state() });
            }
            Some(sid) => {
                self.plan_asked = mode == "plan";
                self.plan_after_turn = false;
                self.request("session/set_mode", json!({"sessionId": sid, "modeId": mode}), Req::SetMode(mode.to_string()), o)
            }
            None => self.want_mode = Some(mode.to_string()),
        }
        self.sync_mode();
        Ok(())
    }

    /// Only questions wait for the person (approvals are coool's policy): `allow: false` declines one.
    fn respond_permission(&mut self, request_id: &str, allow: bool, _always: bool, o: &mut Out) -> Result<()> {
        let Some(a) = self.asks.remove(request_id) else { bail!("no pending request {request_id}") };
        let result = if allow { json!({"action": "accept", "content": {}}) } else { json!({"action": "decline"}) };
        o.write(&json!({"jsonrpc": "2.0", "id": a.id, "result": result}));
        o.ev(ChatEventKind::State { state: self.state() });
        Ok(())
    }

    fn respond_question(&mut self, request_id: &str, answers: &[Vec<String>], o: &mut Out) -> Result<()> {
        let Some(a) = self.asks.get(request_id) else { bail!("no pending question {request_id}") };
        let mut content = serde_json::Map::new();
        for ((key, schema), ans) in a.props.iter().zip(answers) {
            let picked: Vec<String> = ans.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            if let Some(v) = answer_value(schema, &picked) {
                content.insert(key.clone(), v);
            }
        }
        let freeform = a.props.is_empty() && answers.first().is_some_and(|x| x.iter().any(|s| !s.trim().is_empty()));
        if content.is_empty() && !freeform {
            bail!("answer at least one question, or decline");
        }
        let a = self.asks.remove(request_id).expect("checked");
        o.write(&json!({"jsonrpc": "2.0", "id": a.id, "result": {"action": "accept", "content": content}}));
        o.ev(ChatEventKind::State { state: self.state() });
        Ok(())
    }

    fn on_exit(&mut self, o: &mut Out) {
        if self.session.is_none() && !self.open_failed {
            self.open_failed = true;
            let unsent = std::mem::take(&mut self.queue).into_iter().map(|(id, text, _)| UnsentPrompt { id, text }).collect();
            o.ev(ChatEventKind::OpenFailed { error: String::new(), reason: OpenFailure::Exited, cli_version: self.cli_version.clone(), resumed: self.resume.is_some(), unsent });
        }
        self.flush_text(o);
        self.asks.clear();
        self.queue.clear();
        self.pending.clear();
        if self.in_turn {
            self.in_turn = false;
            o.ev(ChatEventKind::TurnEnd { duration_ms: 0, ok: false });
        }
    }
}
