//! Structured chats: drive the official `claude` / `codex` CLIs through their
//! non-TUI protocols and expose one provider-neutral event stream.
//!
//! - Claude Code: `claude -p --input-format stream-json --output-format stream-json`
//!   (one long-lived process; user turns and control requests on stdin).
//! - Codex: `codex app-server` (JSON-RPC 2.0 over stdio).
//! - OpenCode and Antigravity: ACP ([`acp`]), behind [`Provider::enabled`] and coool's wall. OpenCode runs
//!   `opencode acp` inside the lane wall's ACP form ([`acp::walled`]): read-only in plan mode (phase 1), or
//!   `workspace-write` in build mode with coool's `run` tool for commands (phase 2, `acp::run`); Antigravity can't
//!   start yet.
//!
//! Frontends only ever see [`ChatEvent`]s; the wire formats stay in
//! [`claude`] / [`codex`]. No async runtime: one reader, one stderr, one writer
//! and one waiter thread per chat, like [`crate::pty`].

pub(crate) mod acp;
mod claude;
mod codex;
pub mod judge;
pub mod host;
pub mod limit;

pub use acp::run::refuse as run_refusal;
pub use acp::live_turns as acp_turns;
pub use acp::store as acp_store;
pub use acp::walls;
pub use acp::{AGY_AUTOLOADED, AGY_DIRS, AGY_SETTINGS_FILE, TOP_NOTES, WALL_NOTES, agy_customizations, opencode_chat_config};
pub use claude::resume_at_once;
pub use codex::{revert_once, take_revert_outcome};

/// coool's own executable, the wall wrapper an ACP chat's CLI runs inside (`<coool> --coool-lane-wall …`). Set by the
/// app at start and by the chat host (both are that executable); unset, no ACP chat starts.
static WALL_PROGRAM: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Gives core coool's executable for the wall (the first call wins).
pub fn set_wall_program(exe: std::path::PathBuf) {
    let _ = WALL_PROGRAM.set(exe);
}

fn wall_program() -> Option<&'static std::path::Path> {
    WALL_PROGRAM.get().map(|p| p.as_path())
}

/// A rewind's cut that no start took (its restart failed): dropped, so a later start resumes the session whole.
pub fn forget_cut(session: &str) {
    claude::take_resume_at(session);
    codex::take_revert(session);
}

use crate::model::{Provider, Tokens, Unsupported};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

/// How a chat is started. `permission_mode` uses the provider's own names
/// (Claude: `default`, `acceptEdits`, `plan`, ...; Codex: an approval policy such
/// as `on-request` or a sandbox mode such as `workspace-write`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatOptions {
    pub provider: Provider,
    pub cwd: String,
    #[serde(default)]
    pub resume: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub permission_mode: Option<String>,
    /// Ladder (APP_SPEC "Ladder"): the delegation policy and tier table handed to the CLI at launch; None: off.
    #[serde(default)]
    pub ladder: Option<crate::ladder::Ladder>,
    /// The coool context (APP_SPEC "coool context"): what the agent is told about coool, with what this chat has
    /// (filled in by the app at launch); None: off.
    #[serde(default)]
    pub context: Option<crate::agent_context::AgentContext>,
    /// Claude Platform (APP_SPEC "Claude Platform"): the id of the API key this chat is billed to; None: the
    /// subscription (the CLI's own login). Only the id: the key is read from the Keychain by whoever spawns the CLI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// CHAT_SPEC "Carrying a chat on": with `resume` naming the source conversation, start a *new* conversation that
    /// shares it (Claude Code `--fork-session`, Codex `thread/fork`) instead of continuing that one. None: as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fork: Option<Fork>,
    /// CHAT_SPEC "Harmless file commands": the safe-commands judge ([`judge`]) answers this chat's harmless shell
    /// requests itself (Some(true), the setting on); None or Some(false): every request goes to the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safe_commands: Option<bool>,
    /// CHAT_SPEC "Effort": the level the person picked in this chat (a restart starts with it); None: the CLI's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// CHAT_SPEC "Effort": Claude Code's ultracode, when the person switched it in this chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ultracode: Option<bool>,
}

/// A native fork of the conversation named by [`ChatOptions::resume`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fork {
    /// Fork through this point only (a [`ChatEventKind::ForkPoint`]'s `at`): Claude Code an assistant message's uuid
    /// (`--resume-session-at`), Codex a turn id (`thread/fork` `lastTurnId`). None: the whole conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

/// An MCP server (stdio) handed to a chat's CLI at launch: Claude Code gets it through `--mcp-config=<private file>`, Codex through
/// `-c mcp_servers.<name>.…` overrides. Nothing is written to the person's CLI config.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServer {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// Pre-approve every tool of this server (Claude: `--allowedTools=mcp__<name>`).
    pub allow_all: bool,
    /// How long one tool call may take (Codex's `tool_timeout_sec`, 60 s by default; Claude Code waits as long as
    /// the call runs). A call can wait for the person (coool's device gate), or run a whole pilot goal.
    pub tool_timeout_sec: Option<u64>,
}

/// Builds the MCP servers for a chat from its id and how it starts.
pub type McpFor = Box<dyn Fn(usize, &ChatOptions) -> Vec<McpServer> + Send>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatState {
    #[default]
    Idle,
    Working,
    WaitingPermission,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeLevel {
    Info,
    Warn,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlashCommand {
    pub name: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelOption {
    pub id: String,
    pub label: String,
}

/// Where a slash command runs (see [`ChatEventKind::Commands`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandKind {
    /// A CLI command that runs inside the chat (sent as text).
    Command,
    /// A skill or custom prompt command (sent as text; the model runs it).
    Skill,
    /// Only works in the CLI's own terminal UI.
    Terminal,
}

/// A slash command with everything a command menu needs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandInfo {
    pub name: String,
    pub description: String,
    /// e.g. `[on|off]`; empty when the command takes no arguments.
    #[serde(default)]
    pub argument_hint: String,
    /// Other names the CLI accepts for it (e.g. `reset` for `clear`).
    #[serde(default)]
    pub aliases: Vec<String>,
    pub kind: CommandKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionOption {
    pub label: String,
    #[serde(default)]
    pub description: String,
}

/// One question the agent asked the person (Claude's `AskUserQuestion`,
/// Codex's `request_user_input`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    /// Stable within its request (the provider's id, else the index).
    pub id: String,
    /// Short label, e.g. "Color".
    pub header: String,
    pub question: String,
    /// Choices; empty means free text only.
    pub options: Vec<QuestionOption>,
    /// More than one option may be picked.
    pub multi_select: bool,
    /// A typed answer is accepted besides the options.
    pub allow_other: bool,
    /// The answer should be masked while typed.
    pub secret: bool,
}

/// How long a [`RememberOption`] keeps allowing things.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RememberScope {
    /// This chat only; nothing is written anywhere.
    Chat,
    /// Saved to a settings file of this folder: future sessions here too,
    /// including ones outside coool.
    Project,
    /// Saved to a settings file of the person: every project.
    User,
}

/// One "don't ask again" choice the CLI offers on a permission request, in
/// plain words. Chosen with [`Chat::respond_permission_remember`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RememberOption {
    /// Stable within its request.
    pub id: String,
    /// Button text, e.g. "Allow all edits in this chat",
    /// "Always allow `npm test` commands in this project".
    pub label: String,
    /// One line saying exactly what changes and where it is kept.
    pub detail: String,
    pub scope: RememberScope,
    /// The settings file it is saved to (folder-relative for `project`,
    /// `~`-relative for `user`); `None` for `chat`.
    #[serde(default)]
    pub file: Option<String>,
    /// Set when choosing it switches the chat's permission mode (the new mode).
    #[serde(default)]
    pub mode: Option<String>,
    /// The rules it adds, in the CLI's own syntax (e.g. `Bash(npm test *)`).
    #[serde(default)]
    pub rules: Vec<String>,
    /// Which exact update choosing it sends the CLI: a digest ([`ask_digest`]) of the JSON, whose every field may not
    /// show in the words above. Empty: coool's own option.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub update: String,
}

impl RememberOption {
    pub fn persistent(&self) -> bool {
        self.scope != RememberScope::Chat
    }
}

/// An answer given elsewhere than in the chat (coool Remote), for [`Chat::answer_pending`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PendingAnswer {
    /// Once.
    Allow,
    Deny,
    /// Allow, and apply this option: `ask` is the request's [`ask_digest`].
    Remember { ask: String, option: RememberOption },
    /// A question's answers, as for [`Chat::respond_question`].
    Answers(Vec<Vec<String>>),
}

/// What a permission request asks: a digest of its tool and whole input.
pub fn ask_digest(tool: &str, input: &Value) -> String {
    use sha2::Digest;
    fn put(v: &Value, h: &mut sha2::Sha256) {
        match v {
            // Keys in one order, whatever carried the value here.
            Value::Object(m) => {
                let mut k: Vec<&String> = m.keys().collect();
                k.sort();
                h.update(format!("{{{}", k.len()));
                for k in k {
                    h.update(Value::String(k.clone()).to_string());
                    put(&m[k], h);
                }
            }
            Value::Array(a) => {
                h.update(format!("[{}", a.len()));
                a.iter().for_each(|v| put(v, h));
            }
            v => h.update(v.to_string()),
        }
        h.update(",");
    }
    let mut h = sha2::Sha256::new();
    put(&json!([tool, input]), &mut h);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// One event of a chat, exactly as the app receives it: `{"seq", "ts", "type", ...}`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatEvent {
    pub seq: u64,
    /// Epoch milliseconds.
    pub ts: u64,
    #[serde(flatten)]
    pub kind: ChatEventKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChatEventKind {
    Ready {
        session_id: String,
        model: String,
        cwd: String,
        permission_mode: String,
        slash_commands: Vec<SlashCommand>,
        models: Vec<ModelOption>,
        agents: Vec<String>,
        context_window: Option<u64>,
        /// Codex: its sandbox lets it write nothing, whoever set that (coool, or the person's own Codex settings).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        read_only: bool,
    },
    /// CHAT_SPEC "Effort": what the chat runs at and what its model can run at. Sent when it is known and on every
    /// change; never for a CLI that doesn't say.
    Effort {
        level: Option<String>,
        /// The current model's levels, lowest first; empty: it has none.
        levels: Vec<String>,
        /// Claude Code's ultracode, on or off; None: this chat can't have it.
        ultracode: Option<bool>,
    },
    UserMessage {
        id: String,
        text: String,
        /// A steering note the agent took in (see [`ChatEventKind::Steer`]):
        /// shown with its step, not as a prompt of its own.
        steer: bool,
        /// The note's id when `steer`.
        note_id: Option<String>,
        /// Images and files sent with it (see [`crate::attach`]); `text` is without their marker lines.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<crate::attach::Attachment>,
    },
    TextDelta {
        message_id: String,
        text: String,
        parent_tool_id: Option<String>,
    },
    ThinkingDelta {
        message_id: String,
        text: String,
        parent_tool_id: Option<String>,
    },
    AssistantMessage {
        id: String,
        text: String,
        model: String,
        parent_tool_id: Option<String>,
    },
    ToolStart {
        id: String,
        name: String,
        summary: String,
        input: Value,
        parent_tool_id: Option<String>,
    },
    /// The input of a `design_apply` call while the model still writes it (the canvas draws the design as it comes):
    /// the next piece of its JSON, `id` the call's own (its `tool_start` follows with the whole input). The pieces
    /// joined are the input's text. No other tool's input is sent. Kept only until the call ends ([`Shared::log`]).
    ToolInput {
        id: String,
        name: String,
        delta: String,
        parent_tool_id: Option<String>,
    },
    ToolEnd {
        id: String,
        ok: bool,
        output: String,
        /// The page an `Artifact` publish call made (see [`crate::artifact`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        artifact: Option<Box<crate::artifact::ArtifactInfo>>,
        /// The pictures a call of coool's device server showed or took, by its own record ([`crate::media::pictures_in`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pictures: Option<Box<crate::media::ToolPictures>>,
    },
    PermissionRequest {
        request_id: String,
        tool: String,
        summary: String,
        input: Value,
        /// The "don't ask again" choices the CLI offers for this request,
        /// this-chat-only ones first. Empty: nothing can be remembered.
        remember: Vec<RememberOption>,
    },
    Usage {
        model: String,
        tokens: Tokens,
        context_window: Option<u64>,
    },
    /// Running estimate of the output tokens of the model response now streaming
    /// (~4 characters per token), not yet part of any `usage` total. The exact
    /// count arrives with the response's `usage`, which supersedes it.
    LiveOutput {
        tokens: u64,
    },
    /// A subagent's running count as Claude Code shows it: its latest response's
    /// context plus its output.
    AgentTotal {
        tool_id: String,
        tokens: u64,
    },
    /// The sub-agents that work on their own now, by the calls that launched them (those calls have ended already, and
    /// the turn may have). Sent when it changes; empty: none any more.
    AgentsRunning {
        tool_ids: Vec<String>,
    },
    State {
        state: ChatState,
    },
    TurnEnd {
        duration_ms: u64,
        ok: bool,
    },
    /// Claude Platform: what an API-key chat's turn cost, by the CLI's own count (`result.total_cost_usd`, as the
    /// change since the CLI's previous result). Only for chats on an API key; follows that turn's `turn_end`.
    Cost {
        usd: f64,
    },
    /// The CLI started (`active`) or finished summarizing the conversation to
    /// free context (Claude `status: compacting`, Codex `contextCompaction`).
    Compacting {
        active: bool,
    },
    Notice {
        level: NoticeLevel,
        text: String,
        needs_terminal: bool,
    },
    Exited {
        code: Option<i32>,
    },
    /// The person restarted the chat ([`Chat::restart_options`], `chat_restart`): the CLI that `exited` before this
    /// was started again on the same conversation (its transcript, folder, model and mode), in the same chat. The chat
    /// is running again; `ready` follows as for a new start.
    Restarted,
    /// The CLI could not open (resume) or start the chat's conversation: the chat is over. The CLI is asked to
    /// exit, so `exited` follows; nothing sent to this chat reaches an agent any more (sends are refused).
    OpenFailed {
        /// The CLI's own error, as it gave it (empty when it gave none: see the notice that follows).
        error: String,
        reason: OpenFailure,
        /// The CLI's version, when it said (Codex's `initialize`).
        cli_version: Option<String>,
        /// A resume (else a new chat that could not start).
        resumed: bool,
        /// Prompts the person sent that never reached the agent (shown as sent until now).
        unsent: Vec<UnsentPrompt>,
    },
    /// The agent asks the person something (options and/or free text). The UI
    /// answers with [`Chat::respond_question`], or declines with
    /// [`Chat::respond_permission`] (`allow: false`). The chat's state is
    /// `waiting_permission` until then.
    Question {
        request_id: String,
        questions: Vec<Question>,
    },
    /// The slash commands with their kind, aliases and argument hints (the
    /// richer form of `ready.slash_commands`, which stays as it was). Sent with
    /// `ready` whenever the list or a command's kind changes.
    Commands {
        commands: Vec<CommandInfo>,
    },
    /// A steering note ([`Chat::steer`]) changed state. Sent `queued` when it
    /// is made, then once with where it ended. `tool_id`: the step it attached
    /// to (`picked_up`: the step after whose result the agent took it in;
    /// `interrupted`: the step that was cut), when known.
    Steer {
        note_id: String,
        text: String,
        state: SteerState,
        tool_id: Option<String>,
        /// The note's attachments (sent with it, images included).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<crate::attach::Attachment>,
    },
    /// The turn failed on the plan's usage limit (CHAT_SPEC "Usage limits"; [`limit`]): in place of the plain error
    /// notice. `resets_ms` from the CLI's own report when it gave one (`reset_source: cli`), else unknown here (the app
    /// may fill it from its usage reading).
    Limit {
        provider: Provider,
        window: Option<String>,
        resets_ms: Option<u64>,
        reset_source: limit::ResetSource,
        /// The CLI's own words.
        text: String,
        /// The CLI's signal it came from (a `limit` event from an earlier coool has none: never resumed by itself).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signal: Option<limit::LimitSignal>,
    },
    /// What became of the limit whose `limit` event has seq `limit_seq`: armed (to fire at `at_ms`), cancelled,
    /// dismissed, sent (coool sent [`limit::CONTINUE_TEXT`]; its `user_message` follows) or expired. `auto`: armed by
    /// the "Resume at reset automatically" setting.
    LimitResume {
        limit_seq: u64,
        state: limit::ResumeState,
        at_ms: Option<u64>,
        auto: bool,
    },
    /// Where the turn that is about to end can be forked from natively ([`Fork::at`]): Claude Code the uuid of the
    /// turn's last assistant message, Codex the turn's id. Sent just before a successful `turn_end` only.
    ForkPoint {
        at: String,
    },
    /// CHAT_SPEC "Harmless file commands": coool's judge allowed this shell request once by itself (in place of its
    /// `permission_request`, which the person never sees): the command as the agent asked it and why it is harmless.
    AutoAllowed {
        request_id: String,
        tool: String,
        command: String,
        reason: String,
    },
}

/// Why a chat's conversation could not be opened, as far as the CLI's error says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenFailure {
    /// The saved conversation holds something the installed CLI can't read: a newer version of it wrote it.
    NewerCli,
    /// The CLI has no saved conversation with that id.
    NotFound,
    /// The CLI stopped before the conversation opened.
    Exited,
    Other,
}

/// A prompt shown as sent that never reached the agent; `id` is its `user_message` id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsentPrompt {
    pub id: String,
    pub text: String,
}

/// Why a send is refused once a chat could not be opened.
pub(crate) const OPEN_FAILED_SEND: &str = "this chat couldn't be opened, so it can't take messages: start a new chat in this folder";

/// Where a steering note is. `queued` is the only state that changes again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SteerState {
    /// Waiting for the agent's next step (held by coool or by the CLI).
    Queued,
    /// The agent took it in at a step boundary of the running turn (or, if
    /// the chat was idle, it started a turn).
    PickedUp,
    /// Delivered by interrupting the current step; it starts the next turn.
    Interrupted,
    /// The turn ended (or was stopped) before the agent took it in. It was not
    /// sent; the UI offers to send or discard it.
    Unused,
    /// Withdrawn with [`Chat::cancel_steer`].
    Cancelled,
}

impl ChatEventKind {
    pub(crate) fn notice(level: NoticeLevel, text: impl Into<String>) -> Self {
        ChatEventKind::Notice { level, text: text.into(), needs_terminal: false }
    }
    pub(crate) fn needs_terminal(text: impl Into<String>) -> Self {
        ChatEventKind::Notice { level: NoticeLevel::Info, text: text.into(), needs_terminal: true }
    }
}

/// Snapshot of a chat for lists (`sessions` payload) and headers.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatInfo {
    pub id: usize,
    pub provider: Provider,
    pub cwd: String,
    /// Provider session id (Claude session / Codex thread), once known.
    pub session_id: Option<String>,
    pub model: String,
    pub permission_mode: String,
    /// Codex: its sandbox lets it write nothing, as it last said (`Ready::read_only`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    pub state: ChatState,
    pub running: bool,
    /// The Claude Platform key it runs on (see [`ChatOptions::account`]); None: the subscription.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The chat's latest usage limit and what became of it (CHAT_SPEC "Usage limits").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<limit::LimitStatus>,
    /// A reopened ACP chat: its first events, up to this seq, are its earlier ones from coool's own record (shown,
    /// not notified or checkpointed again). 0: none.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub seeded: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// What a backend wants done after handling input: lines for the CLI's stdin
/// and events for the UI. Keeps backends pure, so they are tested on fixtures.
#[derive(Default, Debug)]
pub(crate) struct Out {
    pub writes: Vec<String>,
    pub events: Vec<ChatEventKind>,
    /// Close the CLI's input after the writes (so it exits): the chat is over.
    pub close: bool,
}

impl Out {
    pub fn write(&mut self, v: &Value) {
        self.writes.push(v.to_string());
    }
    pub fn ev(&mut self, e: ChatEventKind) {
        self.events.push(e);
    }
}

/// One provider's wire protocol.
pub(crate) trait Backend: Send {
    /// Lines to write right after the process starts.
    fn start(&mut self, o: &mut Out);
    /// One line of the CLI's stdout.
    fn on_line(&mut self, line: &str, o: &mut Out);
    /// A prompt; `atts` are its attachments, already checked and stored ([`crate::attach`]).
    fn send(&mut self, text: &str, atts: &[crate::attach::Attachment], o: &mut Out) -> Result<()>;
    fn interrupt(&mut self, o: &mut Out) -> Result<()>;
    fn set_model(&mut self, model: &str, o: &mut Out) -> Result<()>;
    /// CHAT_SPEC "Effort": what is None stays as it is.
    fn set_effort(&mut self, _level: Option<&str>, _ultracode: Option<bool>, _o: &mut Out) -> Result<()> {
        bail!("This chat's effort can't be changed here")
    }
    fn set_permission_mode(&mut self, mode: &str, o: &mut Out) -> Result<()>;
    fn respond_permission(&mut self, request_id: &str, allow: bool, always: bool, o: &mut Out) -> Result<()>;
    /// Allow, and apply one of the request's [`RememberOption`]s.
    fn respond_permission_remember(&mut self, request_id: &str, _remember: &str, _o: &mut Out) -> Result<()> {
        bail!("no pending permission request {request_id}")
    }
    /// The pending permission request with this id: its [`ask_digest`] and options.
    fn asked(&self, _request_id: &str) -> Option<(String, Vec<RememberOption>)> {
        None
    }
    /// A steering note for the running turn (see [`Chat::steer`]).
    fn steer(&mut self, _note_id: &str, _text: &str, _now: bool, _atts: &[crate::attach::Attachment], _o: &mut Out) -> Result<()> {
        bail!("steering is not supported")
    }
    fn cancel_steer(&mut self, note_id: &str, _o: &mut Out) -> Result<()> {
        bail!("no queued note {note_id}")
    }
    /// The mode the chat starts in, known before the CLI says (an ACP chat's: the mode asked for, else its record's),
    /// so a chat that never opens still says which mode it was started in (the open-failed card's "New chat in this
    /// folder" starts the same kind, APP_SPEC "Ladder 3.12"). None: the CLI's own report is the first word.
    fn start_mode(&self) -> Option<String> {
        None
    }
    /// The chat's mode lets edits through without asking now ("Accept edits" or wider): the only modes the judge
    /// answers in (it never widens a stricter one).
    fn edits_free(&self) -> bool {
        false
    }
    /// The shell command a pending permission request would run, for the judge; None: not a shell request whose
    /// command the backend can replace with the judge's (only Claude Code's Bash, through `updatedInput`).
    fn shell_request(&self, _request_id: &str) -> Option<String> {
        None
    }
    /// Allow a request once because the judge found it harmless, running `command` (the judge's copy) in its place.
    fn allow_judged(&mut self, request_id: &str, _command: &str, _o: &mut Out) -> Result<()> {
        bail!("{request_id}: this agent's commands can't be replaced")
    }
    /// Answers to a `question` request, one list per question, in order.
    fn respond_question(&mut self, request_id: &str, _answers: &[Vec<String>], _o: &mut Out) -> Result<()> {
        bail!("no pending question {request_id}")
    }
    /// The process is gone: settle whatever was in flight.
    fn on_exit(&mut self, o: &mut Out);
    /// A reopened chat's earlier events from coool's own record (ACP chats, [`acp::store::seed`]): (time, event), shown
    /// before anything the CLI says now.
    fn take_seed(&mut self) -> Vec<(u64, ChatEventKind)> {
        Vec::new()
    }
    /// coool's own record of the chat, kept as its events happen ([`acp::store::Recorder`]).
    fn take_recorder(&mut self) -> Option<acp::store::Recorder> {
        None
    }
}

/// The judge's settings for one chat (from [`ChatOptions::safe_commands`]).
#[derive(Clone, Debug)]
pub(crate) struct JudgeCfg {
    pub on: bool,
    /// The chat's folder: its project.
    pub root: String,
}

/// Events kept for replay. Deltas dominate; this is many long turns' worth.
const MAX_EVENTS: usize = 50_000;
/// After `stop()` asks politely (SIGTERM), escalate to SIGKILL after this long.
const KILL_GRACE: Duration = Duration::from_secs(3);
/// Tool output kept per `tool_end`.
pub(crate) const MAX_OUTPUT: usize = 4096;

pub(crate) struct Shared {
    backend: Box<dyn Backend>,
    /// Which start of the CLI owns this chat now: bumped by a restart, so the threads and the [`Chat`] of an earlier
    /// process (and its Drop) leave the new one alone.
    epoch: u64,
    events: VecDeque<ChatEvent>,
    /// How many of `events` are `tool_input` pieces (see [`Self::log`]).
    inputs: usize,
    next_seq: u64,
    /// What the UI was told (the backend's state, or `waiting_permission` while an outside request is pending).
    state: ChatState,
    /// The state the CLI's backend last reported.
    backend_state: ChatState,
    /// Permission requests of coool's own (see [`ChatHandle::ask`]), waiting for the person.
    external: Vec<External>,
    /// Which request each id stands for, by the seq of its event: CLIs reuse ids (Codex counts from 0 again after a
    /// restart, a cancelled one may come back), a seq is never used twice in a chat. A mirror has its host's.
    instances: std::collections::HashMap<String, u64>,
    session_id: Option<String>,
    model: String,
    permission_mode: String,
    /// What the CLI last said of its sandbox (`Ready::read_only`).
    read_only: bool,
    running: bool,
    /// The person (or coool for them) told it to stop, its turn or all of it, and nothing was sent since.
    told_to_stop: bool,
    stderr_tail: VecDeque<String>,
    /// `COOOL_CHAT_TRACE=<file>`: protocol trace in the fixture format.
    trace: Option<std::fs::File>,
    /// The backend reported `open_failed` with the CLI's error: the exit's stderr tail would only repeat it.
    open_failed: bool,
    /// The latest usage limit, folded from the events (so a mirror rebuilds it from the host's replay).
    limit: limit::LimitTrack,
    /// The safe-commands judge, where the CLI's backend runs (never in a hosted chat's mirror).
    judge: Option<JudgeCfg>,
    /// Nobody answers this chat (an OpenCode Ladder helper, APP_SPEC "Ladder 3.12"): each question or permission
    /// request is declined as it comes, where the CLI's backend runs ([`decline_unattended`]).
    unattended: bool,
    /// coool's own record of an ACP chat, where its CLI runs (never in a hosted chat's mirror): every event pushed
    /// goes to it ([`acp::store::Recorder`]).
    recorder: Option<acp::store::Recorder>,
    /// The first events are a reopened chat's earlier ones from that record (up to this seq): shown, never notified
    /// or checkpointed again, never recorded twice.
    seeded: u64,
}

impl Shared {
    /// A reopened chat's earlier events, before anything else (their own times kept; not recorded again).
    fn seed(&mut self, evs: Vec<(u64, ChatEventKind)>) {
        for (ts, kind) in evs {
            self.next_seq += 1;
            self.events.push_back(ChatEvent { seq: self.next_seq, ts, kind });
        }
        self.seeded = self.next_seq;
    }

    fn effective_state(&self) -> ChatState {
        if self.external.is_empty() { self.backend_state } else { ChatState::WaitingPermission }
    }

    /// Re-announces the state after an outside request came or went.
    fn refresh_state(&mut self) {
        let eff = self.effective_state();
        if eff != self.state {
            self.state = eff;
            self.next_seq += 1;
            self.events.push_back(ChatEvent { seq: self.next_seq, ts: now_ms(), kind: ChatEventKind::State { state: eff } });
        }
    }

    /// Notes a request as it is announced: whatever had its id before can't be answered any more.
    fn note_instance(&mut self, kind: &ChatEventKind, seq: u64) {
        match kind {
            ChatEventKind::PermissionRequest { request_id, .. } | ChatEventKind::Question { request_id, .. } => {
                self.instances.insert(request_id.clone(), seq);
            }
            ChatEventKind::TurnEnd { .. } | ChatEventKind::Exited { .. } | ChatEventKind::Restarted => self.instances.clear(),
            _ => {}
        }
    }

    /// `instance` is the request that id stands for now.
    fn check_instance(&self, request_id: &str, instance: u64) -> Result<()> {
        if self.instances.get(request_id) != Some(&instance) {
            bail!("the request changed since it was shown");
        }
        Ok(())
    }

    fn take_external(&mut self, request_id: &str) -> Option<External> {
        let i = self.external.iter().position(|x| x.id == request_id)?;
        Some(self.external.remove(i))
    }

    fn trace(&mut self, dir: &str, v: Value) {
        if let Some(f) = self.trace.as_mut() {
            let rec = json!({"t": now_ms(), "dir": dir, "line": v});
            let _ = writeln!(f, "{rec}");
        }
    }

    /// A hosted chat's mirror (see [`host`]): an event exactly as the host numbered it. Older or repeated ones are
    /// dropped, so a replay that overlaps what arrived live adds nothing twice.
    fn push_mirror(&mut self, e: ChatEvent) {
        if e.seq <= self.next_seq {
            return;
        }
        match &e.kind {
            ChatEventKind::State { state } => {
                self.backend_state = *state;
                self.state = *state;
            }
            ChatEventKind::OpenFailed { error, .. } => self.open_failed = !error.is_empty(),
            ChatEventKind::Ready { session_id, model, permission_mode, read_only, .. } => {
                if !session_id.is_empty() {
                    self.session_id = Some(session_id.clone());
                }
                self.model = model.clone();
                self.permission_mode = permission_mode.clone();
                self.read_only = *read_only;
            }
            ChatEventKind::Exited { .. } => self.running = false,
            ChatEventKind::Restarted => {
                self.running = true;
                self.told_to_stop = false;
            }
            _ => {}
        }
        self.limit.observe(&e.kind, e.seq, e.ts);
        self.note_instance(&e.kind, e.seq);
        self.next_seq = e.seq;
        self.log(e);
    }

    /// Adds an event to the log, which keeps the newest [`MAX_EVENTS`]. A `tool_input` piece is of use only while its
    /// call is written and run (`tool_start` has the whole input), so it never pushes history out: it isn't counted,
    /// and it goes when that call ends (not when it starts: readers then get every piece), or with the turn when the
    /// call never started (stopped half-written).
    fn log(&mut self, e: ChatEvent) {
        match &e.kind {
            ChatEventKind::ToolInput { .. } => self.inputs += 1,
            ChatEventKind::ToolEnd { id, .. } if self.inputs > 0 => self.drop_inputs(Some(id)),
            ChatEventKind::TurnEnd { .. } | ChatEventKind::Exited { .. } if self.inputs > 0 => self.drop_inputs(None),
            _ => {}
        }
        self.events.push_back(e);
        while self.events.len() > MAX_EVENTS + self.inputs {
            if matches!(self.events.pop_front(), Some(ChatEvent { kind: ChatEventKind::ToolInput { .. }, .. })) {
                self.inputs -= 1;
            }
        }
    }

    /// Forgets the `tool_input` pieces of call `of` (None: of every call).
    fn drop_inputs(&mut self, of: Option<&str>) {
        // They are among the newest events: only that end of the log is looked at, however long it is.
        let piece = |e: &ChatEvent| matches!(e.kind, ChatEventKind::ToolInput { .. });
        let (mut from, mut seen) = (self.events.len(), 0);
        while seen < self.inputs && from > 0 {
            from -= 1;
            seen += piece(&self.events[from]) as usize;
        }
        for e in self.events.split_off(from) {
            if matches!(&e.kind, ChatEventKind::ToolInput { id, .. } if of.is_none_or(|o| o == id)) {
                self.inputs -= 1;
            } else {
                self.events.push_back(e);
            }
        }
    }

    fn push(&mut self, mut kind: ChatEventKind) {
        match &mut kind {
            ChatEventKind::State { state } => {
                self.backend_state = *state;
                // The turn ended (or the CLI exited) while coool's own request waited: nobody can use the answer.
                if *state == ChatState::Idle && !self.external.is_empty() {
                    for x in self.external.drain(..) {
                        let _ = x.tx.send(ExternalAnswer::Cancelled("the turn ended before the person answered".into()));
                    }
                }
                let eff = self.effective_state();
                if eff == self.state {
                    return;
                }
                self.state = eff;
                *state = eff;
            }
            ChatEventKind::OpenFailed { error, .. } => self.open_failed = !error.is_empty(),
            ChatEventKind::Ready { session_id, model, permission_mode, read_only, .. } => {
                if !session_id.is_empty() {
                    self.session_id = Some(session_id.clone());
                }
                self.model = model.clone();
                self.permission_mode = permission_mode.clone();
                self.read_only = *read_only;
            }
            _ => {}
        }
        self.next_seq += 1;
        let ts = now_ms();
        self.limit.observe(&kind, self.next_seq, ts);
        self.note_instance(&kind, self.next_seq);
        let e = ChatEvent { seq: self.next_seq, ts, kind };
        if let Some(r) = self.recorder.as_mut() {
            r.on_event(&e);
        }
        self.log(e);
    }
}

enum WriterMsg {
    Line(String),
    Close,
}

/// The backend of a hosted chat's mirror: never driven (the host runs the real one; calls go there).
struct MirrorBackend;

impl Backend for MirrorBackend {
    fn start(&mut self, _o: &mut Out) {}
    fn on_line(&mut self, _line: &str, _o: &mut Out) {}
    fn send(&mut self, _text: &str, _atts: &[crate::attach::Attachment], _o: &mut Out) -> Result<()> {
        bail!("a hosted chat's calls go to its host")
    }
    fn interrupt(&mut self, _o: &mut Out) -> Result<()> {
        bail!("a hosted chat's calls go to its host")
    }
    fn set_model(&mut self, _model: &str, _o: &mut Out) -> Result<()> {
        bail!("a hosted chat's calls go to its host")
    }
    fn set_permission_mode(&mut self, _mode: &str, _o: &mut Out) -> Result<()> {
        bail!("a hosted chat's calls go to its host")
    }
    fn respond_permission(&mut self, _request_id: &str, _allow: bool, _always: bool, _o: &mut Out) -> Result<()> {
        bail!("a hosted chat's calls go to its host")
    }
    fn on_exit(&mut self, _o: &mut Out) {}
}

impl Shared {
    /// The app's copy of a hosted chat, starting from what the host last said of it.
    fn mirror(info: &ChatInfo) -> Self {
        Shared {
            backend: Box::new(MirrorBackend),
            epoch: 0,
            events: VecDeque::new(),
            inputs: 0,
            next_seq: 0,
            state: info.state,
            backend_state: info.state,
            external: Vec::new(),
            instances: Default::default(),
            session_id: info.session_id.clone(),
            model: info.model.clone(),
            permission_mode: info.permission_mode.clone(),
            read_only: info.read_only,
            running: info.running,
            stderr_tail: VecDeque::new(),
            trace: None,
            open_failed: false,
            limit: limit::LimitTrack::default(),
            judge: None,
            told_to_stop: false,
            unattended: false,
            recorder: None,
            seeded: info.seeded,
        }
    }
}

fn lock(m: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Applies a backend's output: queue its writes, record its events.
fn apply(sh: &mut Shared, writer: &Sender<WriterMsg>, mut o: Out) {
    decline_unattended(sh, &mut o);
    judge_requests(sh, &mut o);
    for w in o.writes {
        if sh.trace.is_some() {
            sh.trace("in", Value::String(w.clone()));
        }
        let _ = writer.send(WriterMsg::Line(w));
    }
    if o.close {
        let _ = writer.send(WriterMsg::Close);
    }
    for e in o.events {
        sh.push(e);
    }
}

/// An unattended chat's questions and permission requests (APP_SPEC "Ladder 3.12": an OpenCode Ladder helper never
/// asks the person; its walls and coool's policy decide) are declined the moment they come: each shows as a notice in
/// its place, and the chat never shows as waiting for the person.
fn decline_unattended(sh: &mut Shared, o: &mut Out) {
    if !sh.unattended || !o.events.iter().any(|e| matches!(e, ChatEventKind::PermissionRequest { .. } | ChatEventKind::Question { .. })) {
        return;
    }
    let mut extra = Out::default();
    // A decline the backend refused is said as failed, and its request stays (waiting, as it is).
    let mut failed = false;
    for e in std::mem::take(&mut o.events) {
        match &e {
            ChatEventKind::PermissionRequest { request_id, summary, .. } => match sh.backend.respond_permission(request_id, false, false, &mut extra) {
                Ok(()) => o.events.push(ChatEventKind::notice(NoticeLevel::Warn, format!("coool declined a request ({summary}): a Ladder helper never asks the person; its walls decide."))),
                Err(err) => {
                    failed = true;
                    o.events.push(ChatEventKind::notice(NoticeLevel::Error, format!("coool couldn't decline a request ({summary}): {err}")));
                    o.events.push(e);
                }
            },
            ChatEventKind::Question { request_id, questions } => {
                let q = questions.first().map(|q| crate::util::one_line(&q.question, 120)).unwrap_or_default();
                match sh.backend.respond_permission(request_id, false, false, &mut extra) {
                    Ok(()) => o.events.push(ChatEventKind::notice(NoticeLevel::Warn, format!("coool declined a question (\"{q}\"): a Ladder helper never asks the person."))),
                    Err(err) => {
                        failed = true;
                        o.events.push(ChatEventKind::notice(NoticeLevel::Error, format!("coool couldn't decline a question (\"{q}\"): {err}")));
                        o.events.push(e);
                    }
                }
            }
            _ => o.events.push(e),
        }
    }
    if !failed {
        o.events.retain(|e| !matches!(e, ChatEventKind::State { state: ChatState::WaitingPermission }));
    }
    // The backend's own state after the answers (working again), and what it wrote.
    o.events.extend(extra.events);
    o.writes.extend(extra.writes);
}

/// CHAT_SPEC "Harmless file commands": each shell permission request in `o` that the judge finds harmless is answered
/// "allow once" right here and shows as `auto_allowed` in its place (the person never sees it); any other goes on as
/// it came. Only with the judge on and the chat in a mode that already lets edits through.
fn judge_requests(sh: &mut Shared, o: &mut Out) {
    let Some(root) = sh.judge.as_ref().filter(|j| j.on).map(|j| j.root.clone()) else { return };
    if !o.events.iter().any(|e| matches!(e, ChatEventKind::PermissionRequest { .. })) || !sh.backend.edits_free() {
        return;
    }
    let Ok(ctx) = judge::Ctx::new(&root, sh.session_id.as_deref()) else { return };
    let mut extra = Out::default();
    let mut done: Vec<(String, ChatEventKind)> = Vec::new();
    for e in &o.events {
        let ChatEventKind::PermissionRequest { request_id, tool, .. } = e else { continue };
        let Some(command) = sh.backend.shell_request(request_id) else { continue };
        let Ok(v) = judge::judge(&command, &ctx) else { continue };
        // A helper command's grant is written here, just before the answer; unused, it expires in a minute.
        let Ok(line) = v.command(&ctx) else { continue };
        if sh.backend.allow_judged(request_id, &line, &mut extra).is_ok() {
            done.push((request_id.clone(), ChatEventKind::AutoAllowed { request_id: request_id.clone(), tool: tool.clone(), command, reason: v.reason }));
        }
    }
    if done.is_empty() {
        return;
    }
    let asks = o.events.iter().filter(|e| matches!(e, ChatEventKind::PermissionRequest { .. } | ChatEventKind::Question { .. })).count();
    let all = asks == done.len();
    for e in std::mem::take(&mut o.events) {
        let auto = match &e {
            ChatEventKind::PermissionRequest { request_id, .. } => done.iter().position(|d| &d.0 == request_id),
            _ => None,
        };
        match (auto, &e) {
            (Some(i), _) => o.events.push(done.remove(i).1),
            // Nothing is left waiting for the person: the chat never shows as needing them.
            (None, ChatEventKind::State { state: ChatState::WaitingPermission }) if all => {}
            _ => o.events.push(e),
        }
    }
    o.writes.extend(extra.writes);
    o.events.extend(extra.events);
}

/// A cheap, cloneable read handle on a chat's events, usable without holding
/// the [`crate::hub::Hub`] (e.g. from a UI's event pump while a refresh runs).
#[derive(Clone)]
pub struct ChatHandle {
    pub id: usize,
    shared: Arc<Mutex<Shared>>,
    /// A hosted chat: its host and key there (coool's own requests and notes go through the host).
    hosted: Option<(Arc<host::Client>, String)>,
}

impl ChatHandle {
    /// Same as [`Chat::events_since`].
    pub fn events_since(&self, seq: u64) -> (Vec<ChatEvent>, u64) {
        events_since(&self.shared, seq)
    }

    /// Everything the chat holds as the JSON `{"events": [...], "seq": n}` (the app's `chat_replay`), written straight
    /// from the log: no copy of the events (a long chat's log is tens of MB; [`ChatHandle::events_since`] clones it).
    pub fn replay_json(&self) -> String {
        let sh = lock(&self.shared);
        replay_json(sh.events.iter(), sh.next_seq)
    }

    pub fn is_running(&self) -> bool {
        lock(&self.shared).running
    }

    /// The seq of the latest event.
    /// A reopened ACP chat: its first events up to this seq are its earlier ones from coool's own record (0: none).
    pub fn seeded(&self) -> u64 {
        lock(&self.shared).seeded
    }

    pub fn last_seq(&self) -> u64 {
        lock(&self.shared).next_seq
    }

    /// The chat's permission mode as the CLI last reported it (`ready.permission_mode`): Claude's mode, Codex's
    /// approval policy. Empty until the CLI said.
    pub fn permission_mode(&self) -> String {
        lock(&self.shared).permission_mode.clone()
    }

    /// A permission request of coool's own (not the CLI's): shown exactly like one from the CLI
    /// (`permission_request`, the chat `waiting_permission`, "Needs you"), and answered through
    /// [`Chat::respond_permission`] / [`Chat::respond_permission_remember`] with the id this returns. The answer
    /// arrives on the receiver; the request is cancelled when the turn ends first. None when the chat has ended.
    pub fn ask(&self, tool: &str, summary: &str, input: Value, remember: Vec<RememberOption>) -> Option<(String, mpsc::Receiver<ExternalAnswer>)> {
        if let Some((c, key)) = &self.hosted {
            return c.ask(key, tool, summary, input, remember);
        }
        let mut sh = lock(&self.shared);
        if !sh.running {
            return None;
        }
        let id = format!("coool-{}", uuid_v4());
        let (tx, rx) = mpsc::channel();
        sh.external.push(External { id: id.clone(), tx, ask: ask_digest(tool, &input), remember: remember.clone() });
        sh.push(ChatEventKind::PermissionRequest { request_id: id.clone(), tool: tool.into(), summary: summary.into(), input, remember });
        sh.refresh_state();
        Some((id, rx))
    }

    /// An info line from coool itself in the chat's timeline, e.g. "Allowed from Ada's iPhone" (coool Remote).
    pub fn note(&self, text: &str) {
        if let Some((c, key)) = &self.hosted {
            let _ = c.call(key, &host::Call::Note { text: text.into() });
            return;
        }
        lock(&self.shared).push(ChatEventKind::notice(NoticeLevel::Info, text));
    }

    /// Takes back a request from [`Self::ask`] nobody answered (it timed out), with a note in the chat.
    pub fn withdraw(&self, request_id: &str, note: &str) {
        if let Some((c, key)) = &self.hosted {
            let _ = c.call(key, &host::Call::Withdraw { request_id: request_id.into(), note: note.into() });
            return;
        }
        let mut sh = lock(&self.shared);
        if sh.take_external(request_id).is_some() {
            if !note.is_empty() {
                sh.push(ChatEventKind::notice(NoticeLevel::Info, note));
            }
            sh.refresh_state();
        }
    }
}

/// The person's answer to a request from [`ChatHandle::ask`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExternalAnswer {
    Allow,
    /// Allow, and apply the request's remember option with this id.
    Remember(String),
    Deny,
    /// Nobody can answer any more (the turn ended, the chat exited): why.
    Cancelled(String),
}

struct External {
    id: String,
    tx: mpsc::Sender<ExternalAnswer>,
    ask: String,
    remember: Vec<RememberOption>,
}

/// Answers coool's own request `request_id` if it is one: Some(result), else None (the CLI's).
fn answer_external(shared: &Mutex<Shared>, request_id: &str, answer: impl FnOnce(&External) -> Result<ExternalAnswer>) -> Option<Result<()>> {
    let mut sh = lock(shared);
    let i = sh.external.iter().position(|x| x.id == request_id)?;
    let a = match answer(&sh.external[i]) {
        Ok(a) => a,
        Err(e) => return Some(Err(e)),
    };
    let x = sh.external.remove(i);
    let _ = x.tx.send(a);
    sh.refresh_state();
    Some(Ok(()))
}

/// The request pending now (its digest and options) is the one answered, and offers exactly that option.
fn same_ask(now: (&str, &[RememberOption]), ask: &str, option: &RememberOption) -> Result<()> {
    if now.0 != ask || now.1.iter().filter(|o| o.id == option.id).ne([option]) {
        bail!("the request changed since it was shown");
    }
    Ok(())
}

/// [`PendingAnswer::Remember`] on a backend.
fn answer_exact(b: &mut dyn Backend, request_id: &str, ask: &str, option: &RememberOption, o: &mut Out) -> Result<()> {
    let (now, offered) = b.asked(request_id).with_context(|| format!("no pending permission request {request_id}"))?;
    same_ask((&now, &offered), ask, option)?;
    b.respond_permission_remember(request_id, &option.id, o)
}

/// After a restart's `stop()`: waits for the chat's CLI to exit, up to the kill grace, then `kill` (SIGKILL) and a
/// little longer. Err if it is still running.
pub(crate) fn wait_exit(h: &ChatHandle, kill: impl FnOnce()) -> Result<()> {
    let gone_within = |d: Duration| {
        let t = Instant::now();
        while h.is_running() && t.elapsed() < d {
            thread::sleep(Duration::from_millis(20));
        }
        !h.is_running()
    };
    if gone_within(KILL_GRACE + Duration::from_millis(500)) {
        return Ok(());
    }
    kill();
    if gone_within(Duration::from_secs(3)) {
        return Ok(());
    }
    bail!("the CLI didn't stop")
}

/// `{"events": [...], "seq": seq}` from `events` (see [`ChatHandle::replay_json`]).
pub fn replay_json<'a>(events: impl Iterator<Item = &'a ChatEvent> + Clone, seq: u64) -> String {
    /// Counts what would be written: the exact size first, so the JSON is one allocation (growing a buffer of tens of
    /// MB by doubling holds the old and the new one at once).
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0 += b.len();
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut n = Count(32);
    for e in events.clone() {
        let _ = serde_json::to_writer(&mut n, e);
        n.0 += 1;
    }
    let mut out: Vec<u8> = Vec::with_capacity(n.0);
    out.extend_from_slice(b"{\"events\":[");
    for (i, e) in events.enumerate() {
        if i > 0 {
            out.push(b',');
        }
        let at = out.len();
        if serde_json::to_writer(&mut out, e).is_err() {
            out.truncate(at);
            out.extend_from_slice(b"null");
        }
    }
    out.extend_from_slice(format!("],\"seq\":{seq}}}").as_bytes());
    // serde_json writes UTF-8 only.
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

fn events_since(shared: &Mutex<Shared>, seq: u64) -> (Vec<ChatEvent>, u64) {
    let sh = lock(shared);
    // Events are in seq order: skip the old ones without cloning them.
    let start = sh.events.partition_point(|e| e.seq <= seq);
    let evs: Vec<ChatEvent> = sh.events.range(start..).cloned().collect();
    (evs, sh.next_seq.max(seq))
}

/// The coool context for a chat about to launch (None: off), from the MCP servers it gets: the device paragraph
/// only with a device server (any of coool's servers, as before), the 3D one only with the `davids` server.
fn context_text(opts: &ChatOptions, cli: crate::ladder::Cli, mcp: &[McpServer]) -> Option<String> {
    let c = opts.context.clone()?;
    let c = if !mcp.is_empty() { c } else { c.without_devices() };
    let c = if mcp.iter().any(|m| m.name == "davids") { c } else { c.without_view3d() };
    let helpers = opts.ladder.as_ref().is_some_and(|l| !l.solo());
    Some(crate::agent_context::text(cli, &c, helpers))
}

/// Where a chat's CLI runs: a child of this process, or of the chat host (see [`host`]).
enum Link {
    Proc(Sender<WriterMsg>),
    Host(Arc<host::Client>, String),
}

pub struct Chat {
    pub id: usize,
    pub provider: Provider,
    pub cwd: String,
    pub pid: Option<u32>,
    pub started: SystemTime,
    shared: Arc<Mutex<Shared>>,
    link: Link,
    kill_requested: Option<Instant>,
    /// The arguments the CLI was launched with (the self-test checks Ladder's flags against them).
    args: Vec<String>,
    launch: crate::chatctx::Launch,
    /// The start of the CLI this is (see [`Shared::epoch`]).
    epoch: u64,
    /// What a restart starts the CLI with again: the options it was started with (model and mode as switched since)
    /// and its MCP servers. None for a chat spawned directly (tests).
    opts: Option<ChatOptions>,
    mcp: Vec<McpServer>,
    /// Codex: a sandbox mode switched to since the start (the options hold one mode, the approval policy).
    sandbox: Option<String>,
}

impl Chat {
    /// `client_name`: how coool introduces itself to `codex app-server` (see [`crate::origin`]).
    /// `ladder_root`: where coool keeps its Claude Code plugin for Ladder (see [`crate::ladder`]).
    pub(crate) fn start(id: usize, opts: ChatOptions, client_name: &str, mcp: &[McpServer], ladder_root: Option<&std::path::Path>) -> Result<Self> {
        Self::start_into(id, opts, client_name, mcp, ladder_root, None)
    }

    /// [`Self::start`]; with `reuse`, the CLI starts again in that chat (a restart, see [`Self::restart_options`]):
    /// its events, numbering and readers carry on. The earlier process must have exited.
    pub(crate) fn start_into(id: usize, opts: ChatOptions, client_name: &str, mcp: &[McpServer], ladder_root: Option<&std::path::Path>, reuse: Option<&ChatHandle>) -> Result<Self> {
        Self::can_start(&opts)?;
        // An OpenCode chat (phase 1) gets no MCP servers: coool's tools act outside its wall (the device, the Ladder's
        // helpers), which a read-only chat must not reach.
        let mcp: &[McpServer] = if opts.provider == Provider::OpenCode { &[] } else { mcp };
        // MCP servers never ride on the command line (their env holds the chat's device token, and `ps` shows any
        // process's arguments to this user): Claude Code reads them from a private file, removed as soon as the CLI
        // has started (its first output) or exited; Codex gets the env values in its own environment.
        let mcp_file = match opts.provider {
            Provider::Claude if !mcp.is_empty() => {
                let p = claude::mcp_config_path(id)?;
                claude::write_mcp_config(&p, mcp)?;
                Some(p)
            }
            _ => None,
        };
        let mut env = if opts.provider == Provider::Codex { codex::mcp_env(mcp) } else { Vec::new() };
        if opts.provider == Provider::Claude
            && let Some(l) = &opts.ladder
        {
            env.extend(crate::ladder::claude_env(l));
        }
        // Claude Platform: the CLI gets an `apiKeyHelper` (coool's executable, which reads the Keychain) on its command
        // line, never the key: not its environment (every command it runs would inherit it), argv, a file or the
        // host's socket. spawn_into removes the other logins.
        let account_args = match (&opts.account, opts.provider) {
            (Some(a), Provider::Claude) => match crate::platform::cli_args(a) {
                Ok(x) => x,
                Err(e) => {
                    if let Some(p) = &mcp_file {
                        let _ = std::fs::remove_file(p);
                    }
                    return Err(e);
                }
            },
            _ => Vec::new(),
        };
        let (backend, program, mut args, extra_env) = match Self::launch(&opts, client_name, mcp, ladder_root, mcp_file.as_deref()) {
            Ok(l) => l,
            Err(e) => {
                if let Some(p) = &mcp_file {
                    let _ = std::fs::remove_file(p);
                }
                return Err(e.into());
            }
        };
        args.extend(account_args);
        env.extend(extra_env);
        let r = Self::spawn_into(id, opts.provider, &opts.cwd, &program, &args, &env, mcp_file.clone(), backend, reuse);
        if r.is_err()
            && let Some(p) = &mcp_file
        {
            let _ = std::fs::remove_file(p);
        }
        r.map(|mut c| {
            if let Some(on) = opts.safe_commands {
                lock(&c.shared).judge = Some(JudgeCfg { on, root: opts.cwd.clone() });
            }
            c.launch = Self::launch_record(&opts, &args, mcp, ladder_root);
            c.opts = Some(opts);
            c.mcp = mcp.to_vec();
            c
        })
    }

    /// Whether a chat with these options may start: the provider is on ([`Provider::enabled`]) and has what the
    /// options ask for ([`Provider::caps`]). A typed [`Unsupported`] otherwise, before anything is written or run.
    pub(crate) fn can_start(opts: &ChatOptions) -> std::result::Result<(), Unsupported> {
        Self::can_start_when(opts, opts.provider.enabled())
    }

    fn can_start_when(opts: &ChatOptions, enabled: bool) -> std::result::Result<(), Unsupported> {
        let p = opts.provider;
        let no = |what| Err(Unsupported { provider: p, what });
        if !enabled {
            return no("starting chats in this build");
        }
        let caps = p.caps();
        if opts.fork.is_some() && !caps.fork {
            return no("forking a conversation");
        }
        if opts.resume.is_some() && !caps.resume {
            return no("resuming a conversation");
        }
        if opts.ladder.is_some() && !caps.ladder_lead {
            return no("leading a Ladder");
        }
        // (A Codex chat's account is ignored, as before: the app only sets it for Claude Code.)
        if opts.account.is_some() && matches!(p, Provider::OpenCode | Provider::Antigravity) {
            return no("Claude Platform API keys");
        }
        // OpenCode chats: plan (read-only, phase 1) or build (edits and coool's `run` tool inside the walls, phase 2).
        if p == Provider::OpenCode && opts.permission_mode.as_deref().is_some_and(|m| !matches!(m.trim(), "" | "plan" | "build")) {
            return no("modes other than plan and build");
        }
        // Antigravity chats (APP_SPEC "Ladder 3.11"): plan (read-only) or `default` (its build: edits answered by coool's
        // policy, commands through coool's `run` tool). Never its `auto` or `accept-edits`.
        if p == Provider::Antigravity && opts.permission_mode.as_deref().is_some_and(|m| !matches!(m.trim(), "" | "plan" | "default")) {
            return no("modes other than plan and default (build)");
        }
        Ok(())
    }

    /// What the Context panel shows coool added (crate::chatctx): the arguments as passed, what coool adds to Codex's
    /// developer instructions, and the MCP servers (names only: their env carries the chat's token).
    pub(crate) fn launch_record(opts: &ChatOptions, args: &[String], mcp: &[McpServer], ladder_root: Option<&std::path::Path>) -> crate::chatctx::Launch {
        crate::chatctx::Launch {
            args: args.to_vec(),
            // What `Codex::instructions` sends: Ladder's policy, then the coool context.
            developer_instructions: if opts.provider == Provider::Codex {
                crate::agent_context::join_prompts(codex::coool_instructions(opts, ladder_root).as_deref(), context_text(opts, crate::ladder::Cli::Codex, mcp).as_deref())
            } else {
                None
            },
            mcp: mcp.iter().map(|m| crate::chatctx::McpInfo { name: m.name.clone(), ..Default::default() }).collect(),
            model: opts.model.clone(),
        }
    }

    /// What coool launched this chat with (see [`Self::launch_record`]).
    pub fn launch_info(&self) -> &crate::chatctx::Launch {
        &self.launch
    }

    /// The backend, program, arguments and extra environment a chat starts with (unit-tested: nothing runs).
    /// `mcp_file`: where Claude Code's MCP config is written (see [`Self::start`]).
    #[allow(clippy::type_complexity)]
    pub(crate) fn launch(opts: &ChatOptions, client_name: &str, mcp: &[McpServer], ladder_root: Option<&std::path::Path>, mcp_file: Option<&std::path::Path>) -> std::result::Result<(Box<dyn Backend>, String, Vec<String>, Vec<(String, String)>), Unsupported> {
        let (b, p, a): (Box<dyn Backend>, &str, Vec<String>) = match opts.provider {
            Provider::Claude => {
                let b = claude::Claude::new(opts);
                let mut args = b.args();
                if let Some(f) = mcp_file {
                    args.extend(claude::mcp_args(mcp, f));
                }
                let mut ladder = opts.ladder.as_ref().map(|l| crate::ladder::claude_args(l, std::path::Path::new(&opts.cwd), ladder_root)).unwrap_or_default();
                // Ladder's policy and the coool context share the one `--append-system-prompt` the CLI keeps.
                const APPEND: &str = "--append-system-prompt=";
                let policy = ladder.iter().position(|a| a.starts_with(APPEND)).map(|i| ladder.remove(i)[APPEND.len()..].to_string());
                let context = context_text(opts, crate::ladder::Cli::Claude, mcp);
                if let Some(p) = crate::agent_context::join_prompts(policy.as_deref(), context.as_deref()) {
                    args.push(format!("{APPEND}{p}"));
                }
                args.extend(ladder);
                (Box::new(b), "claude", args)
            }
            Provider::Codex => {
                let mut b = codex::Codex::new(opts);
                b.client_name = client_name.to_string();
                // The policy points at the playbook file under coool's plugin root.
                b.ladder = codex::coool_instructions(opts, ladder_root);
                b.context = context_text(opts, crate::ladder::Cli::Codex, mcp);
                let mut args = codex::args();
                args.extend(codex::mcp_args(mcp));
                if let Some(l) = &opts.ladder {
                    args.extend(crate::ladder::codex_args(l));
                }
                (Box::new(b), "codex", args)
            }
            Provider::OpenCode => return Self::launch_acp(acp::Flavor::OpenCode, opts, mcp, wall_program()),
            Provider::Antigravity => return Self::launch_acp(acp::Flavor::Antigravity, opts, mcp, wall_program()),
        };
        Ok((b, p.to_string(), a, Vec::new()))
    }

    /// An ACP chat (OpenCode, Antigravity): the backend answers the CLI's permission requests with coool's policy and
    /// the CLI runs inside coool's wall (`exe`, coool's executable), never bare ([`acp::walled`]). OpenCode: plan (no
    /// mode given, or `plan`) is read-only and stays in plan mode (phase 1); `build` runs the wall `workspace-write`,
    /// its edits answered by coool's policy, with coool's `run` tool for commands (phase 2, [`acp::run`]). Both carry
    /// the server password in the environment only and open only once OpenCode's own server confirms the
    /// permissions. Antigravity: a typed refusal for now.
    #[allow(clippy::type_complexity)]
    fn launch_acp(flavor: acp::Flavor, opts: &ChatOptions, mcp: &[McpServer], exe: Option<&std::path::Path>) -> std::result::Result<(Box<dyn Backend>, String, Vec<String>, Vec<(String, String)>), Unsupported> {
        // The wall checks `--cwd` against the folder as it resolves it.
        let cwd = std::fs::canonicalize(&opts.cwd).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| opts.cwd.clone());
        // OpenCode's server listens on one of coool's chat ports, all of which every command wall denies; none free, no
        // chat (APP_SPEC "Ladder 3.8").
        let claim = if flavor == acp::Flavor::OpenCode { Some(acp::walls::claim_port().ok_or(Unsupported { provider: opts.provider, what: acp::walls::NO_CHAT_PORT })?) } else { None };
        let port = claim.as_ref().map_or(0, acp::walls::PortClaim::port);
        // Never a guessable password: no random bytes from the system, no chat.
        let password = acp::password().map_err(|_| Unsupported { provider: opts.provider, what: "starting without random bytes from the system (for its server password)" })?;
        let mode = opts.permission_mode.as_deref().map(str::trim).unwrap_or("");
        if flavor == acp::Flavor::OpenCode && !matches!(mode, "" | "plan" | "build") {
            return Err(Unsupported { provider: opts.provider, what: "modes other than plan and build" });
        }
        if flavor == acp::Flavor::Antigravity && !matches!(mode, "" | "plan" | "default") {
            return Err(Unsupported { provider: opts.provider, what: "modes other than plan and default (build)" });
        }
        // coool's own record (APP_SPEC "Ladder 3.9"): a reopened chat keeps the wall it was started in, and its mode.
        let store = acp::store::root();
        let record = store.zip(opts.resume.as_deref()).and_then(|(root, sid)| acp::store::lookup(root, opts.provider, sid));
        // A reopened chat with no record (none written, or no store) is plan only, whether a store is set or not.
        if let Some(r) = &record
            && !acp_same_folder(r, &cwd)
        {
            return Err(Unsupported { provider: opts.provider, what: "reopening this chat in a folder other than the one it was started in" });
        }
        // The same rule for both: OpenCode's build mode is `build`, agy's is `default` (read here as build).
        let word = |m: &str| if m == flavor.build_mode() { "build".to_string() } else { m.to_string() };
        let rec = record.as_ref().map(|r| acp::store::Record { mode: word(&r.mode), ..r.clone() });
        let (build, want) = acp_wall(&word(mode), rec.as_ref(), opts.resume.is_some()).map_err(|what| Unsupported { provider: opts.provider, what })?;
        let want = want.map(|m| if m == "build" { flavor.build_mode().to_string() } else { m });
        // An Antigravity build chat reopened in plan keeps its build wall and `run` server, so it can be switched back
        // to build; while plan is asked for, coool refuses every edit and `run` runs nothing (`Acp::guarded`).
        let opts = &ChatOptions { permission_mode: want, ..opts.clone() };
        let l = acp::launch(flavor, &cwd, port, &password, build);
        let (program, mut args) = acp::walled(opts.provider, &l, &cwd, exe, build)?;
        // An Antigravity chat runs on a state folder of its own, seeded by the wall with coool's own sign-in (APP_SPEC
        // "Ladder 3.15"): none, no chat (never the person's agy login). A reopen keeps its folder (its conversation).
        let agy_state = if flavor == acp::Flavor::Antigravity {
            let home = agy_home().ok_or(Unsupported { provider: opts.provider, what: "starting without a home folder for coool's Antigravity sign-in" })?;
            if !crate::agyhome::signed_in(&home) {
                return Err(Unsupported { provider: opts.provider, what: AGY_SIGN_IN_FIRST });
            }
            let id = match record.as_ref().map(|r| r.agy_state.clone()).filter(|i| crate::agyhome::chat_id_ok(i)) {
                Some(i) => i,
                None => crate::agyhome::new_chat_id().map_err(|_| Unsupported { provider: opts.provider, what: "starting without random bytes from the system (for its state folder)" })?,
            };
            let root = crate::agyhome::chat_root(&home, &id).ok_or(Unsupported { provider: opts.provider, what: "starting inside coool's wall" })?;
            args = acp::with_agy_state(args, &root);
            Some((id, root))
        } else {
            None
        };
        // agy's own settings can't be overridden over ACP: a chat whose settings let commands run unasked doesn't open
        // (APP_SPEC "Ladder 3.11"); a file that can't be read or parsed refuses too. They are its own state folder's
        // (never the person's `~/.gemini`): one read is what is checked; the chat compares the file with it again
        // once it has started and before each prompt.
        let settings = if let Some((_, root)) = &agy_state {
            let path = agy_settings_path(root);
            let seen = acp::agy_settings_read(path.as_deref()).and_then(|b| acp::agy_settings_ok_bytes(b.as_deref()).map(|_| b));
            match seen {
                Ok(b) => path.map(|p| (p, b)),
                Err(e) => {
                    eprintln!("coool: an Antigravity chat didn't start: {e}");
                    return Err(Unsupported { provider: opts.provider, what: "starting while Antigravity's own settings let it run commands or make edits without asking (see the chat's .gemini/antigravity-cli/settings.json)" });
                }
            }
        } else {
            None
        };
        if build {
            // `walled` refused without `exe`, so it is here. A command able to change coool's own program would run
            // outside every wall the next time coool starts.
            let exe = exe.unwrap_or(std::path::Path::new(""));
            acp::walls::exe_check(exe, std::path::Path::new(&cwd), dirs::home_dir().as_deref()).map_err(|_| Unsupported {
                provider: opts.provider,
                what: "build mode while coool's own program is inside this project or another folder its walls can write (a command could change it: run coool from Applications)",
            })?;
        }
        let mut backend = acp::Acp::new(flavor, opts, mcp);
        let start_run = || {
            let exe = exe.map(std::path::Path::to_path_buf).unwrap_or_default();
            acp::run::RunServer::start(acp::run::RunConfig { exe, dir: cwd.clone() }).map_err(|e| Unsupported {
                provider: opts.provider,
                what: if e.kind() == std::io::ErrorKind::AddrInUse { acp::walls::NO_CHAT_PORT } else { "running commands (coool's run tool couldn't start)" },
            })
        };
        if flavor == acp::Flavor::OpenCode {
            // Not handed to another chat of this process while this one lives.
            backend = backend.hold_port(claim);
            backend = if build { backend.build(Some(start_run()?)) } else { backend.plan_only() }.verify_permissions(port, &password);
        } else {
            // Antigravity (APP_SPEC "Ladder 3.11"): stdio only (no port of its own); build: edits answered by coool's
            // policy and commands through coool's `run` tool, as for OpenCode; watched for anything done unasked.
            let run = if build { Some(start_run()?) } else { None };
            if let Some(r) = &run {
                args = acp::with_run_port(args, r.port());
            }
            backend = if build { backend.build(run) } else { backend.plan_only() }.guarded(build);
            if let Some((path, seen)) = settings {
                backend = backend.watch_settings(path, seen);
            }
        }
        if let Some(root) = store {
            let seed = opts.resume.as_deref().map(|sid| acp::store::seed(root, opts.provider, sid)).unwrap_or_default();
            let mut recorder = acp::store::Recorder::new(root, opts.provider, &cwd, build);
            if let Some((id, _)) = &agy_state {
                recorder = recorder.agy_state(id);
            }
            backend = backend.recorded(record.as_ref(), seed, Some(recorder));
        }
        Ok((Box::new(backend), program, args, l.env))
    }

}

/// What an Antigravity chat says when coool's own Antigravity sign-in is missing (APP_SPEC "Ladder 3.15").
pub const AGY_SIGN_IN_FIRST: &str = "starting before Antigravity is signed in for coool (Settings > Ladder > Sign in to Antigravity for coool; coool never uses your own agy login)";

/// Where agy's settings file is for a chat: its own state folder's (`<root>/.gemini/antigravity-cli/settings.json`). Unit
/// tests name a file of their own ([`set_agy_settings_path`]) or none.
fn agy_settings_path(root: &std::path::Path) -> Option<std::path::PathBuf> {
    #[cfg(test)]
    {
        let _ = root;
        AGY_SETTINGS_PATH.with(|p| p.borrow().clone())
    }
    #[cfg(not(test))]
    Some(root.join(acp::AGY_SETTINGS_FILE))
}

/// The home folder coool's Antigravity sign-in and chat state folders are under: the account's (from the password
/// database). Unit tests name one of their own ([`set_agy_home`]) or none.
fn agy_home() -> Option<std::path::PathBuf> {
    #[cfg(test)]
    return AGY_HOME.with(|p| p.borrow().clone());
    #[cfg(not(test))]
    crate::agyhome::account_home()
}

#[cfg(test)]
thread_local! {
    static AGY_SETTINGS_PATH: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
    static AGY_HOME: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn set_agy_home(p: Option<std::path::PathBuf>) {
    AGY_HOME.with(|x| *x.borrow_mut() = p);
}

#[cfg(test)]
pub(crate) fn set_agy_settings_path(p: Option<std::path::PathBuf>) {
    AGY_SETTINGS_PATH.with(|x| *x.borrow_mut() = p);
}

/// Whether a reopen's folder (canonical) is the one coool recorded the chat in.
pub(crate) fn acp_same_folder(record: &acp::store::Record, cwd: &str) -> bool {
    let canon = |p: &str| std::fs::canonicalize(p).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| p.trim_end_matches('/').to_string());
    canon(&record.cwd) == canon(cwd)
}

/// The wall (`build`: `workspace-write`, else `read-only`) and the mode an OpenCode chat opens with (APP_SPEC "Ladder
/// 3.9"). A new chat: build only when `mode` is `build`. A reopened one (`reopening`: a resume) keeps the wall its `record` says it was started in, whatever is asked now (a chat started read-only can't
/// come back in build; one started in build keeps its wall), and its last mode unless one is asked for. A reopen coool
/// has no record of runs read-only, in plan.
pub(crate) fn acp_wall(mode: &str, record: Option<&acp::store::Record>, reopening: bool) -> std::result::Result<(bool, Option<String>), &'static str> {
    let asked = Some(mode.to_string()).filter(|m| !m.is_empty());
    if !reopening {
        return Ok((mode == "build", asked));
    }
    let Some(r) = record else {
        if mode == "build" {
            return Err("build mode for a chat coool has no record of (start a new chat in build mode)");
        }
        return Ok((false, Some("plan".into())));
    };
    if mode == "build" && !r.build {
        return Err("build mode in a chat started read-only (start a new chat in build mode)");
    }
    let last = Some(r.mode.clone()).filter(|m| m == "plan" || (m == "build" && r.build));
    Ok((r.build, asked.or(last)))
}

impl Chat {
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    fn spawn(id: usize, provider: Provider, cwd: &str, program: &str, args: &[String], env: &[(String, String)], mcp_file: Option<std::path::PathBuf>, backend: Box<dyn Backend>) -> Result<Self> {
        Self::spawn_into(id, provider, cwd, program, args, env, mcp_file, backend, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn spawn_into(id: usize, provider: Provider, cwd: &str, program: &str, args: &[String], env: &[(String, String)], mcp_file: Option<std::path::PathBuf>, backend: Box<dyn Backend>, reuse: Option<&ChatHandle>) -> Result<Self> {
        if !std::path::Path::new(cwd).is_dir() {
            bail!("folder does not exist: {cwd}");
        }
        let mut cmd = Command::new(program);
        cmd.args(args).envs(env.iter().map(|(k, v)| (k, v))).current_dir(cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        // An API-key chat (Claude Platform): nothing else may decide where its bill goes, and no key is inherited.
        if crate::platform::uses_key(args) {
            for v in crate::platform::OTHER_AUTH {
                cmd.env_remove(v);
            }
        }
        // Own process group, so stop() reaches the tools it spawned too.
        cmd.process_group(0);
        let mut child = cmd.spawn().with_context(|| format!("spawn `{program}` (is it installed and on PATH?)"))?;
        let pid = Some(child.id());
        let stdin = child.stdin.take().context("stdin")?;
        let stdout = child.stdout.take().context("stdout")?;
        let stderr = child.stderr.take().context("stderr")?;

        let mut backend = backend;
        let start_mode = backend.start_mode().unwrap_or_default();
        // An ACP chat: coool's own record of it, and (reopened) its earlier events from that record.
        let seed = backend.take_seed();
        let mut recorder = backend.take_recorder();
        let shared = match reuse {
            Some(h) => {
                let mut sh = lock(&h.shared);
                if sh.running {
                    // Never two CLIs on one chat: the caller waits for the exit first (this one is ended again).
                    drop(sh);
                    let _ = child.kill();
                    let _ = child.wait();
                    bail!("the chat's CLI is still running");
                }
                sh.epoch += 1;
                sh.backend = backend;
                // A restart keeps the chat's events (no seed again) and its recorder, if it had one.
                if sh.recorder.is_none() {
                    sh.recorder = recorder.take();
                }
                sh.running = true;
                sh.told_to_stop = false;
                sh.open_failed = false;
                sh.stderr_tail.clear();
                for x in sh.external.drain(..) {
                    let _ = x.tx.send(ExternalAnswer::Cancelled("the chat was restarted".into()));
                }
                sh.push(ChatEventKind::Restarted);
                let name = provider.name();
                sh.push(ChatEventKind::notice(NoticeLevel::Info, format!("Restarted {name} on this conversation: it read its settings, MCP servers and instructions again.")));
                drop(sh);
                h.shared.clone()
            }
            None => Arc::new(Mutex::new(Shared {
            backend,
            epoch: 0,
            events: VecDeque::new(),
            inputs: 0,
            next_seq: 0,
            state: ChatState::Idle,
            backend_state: ChatState::Idle,
            external: Vec::new(),
            instances: Default::default(),
            session_id: None,
            model: String::new(),
            permission_mode: start_mode,
            read_only: false,
            running: true,
            stderr_tail: VecDeque::new(),
            trace: std::env::var_os("COOOL_CHAT_TRACE").and_then(|p| std::fs::OpenOptions::new().create(true).append(true).open(p).ok()),
            open_failed: false,
            limit: limit::LimitTrack::default(),
            judge: None,
            told_to_stop: false,
            unattended: false,
            recorder: None,
            seeded: 0,
        })),
        };
        if reuse.is_none() {
            let mut sh = lock(&shared);
            // The earlier events first, then the recorder (so they aren't recorded twice).
            sh.seed(seed);
            sh.recorder = recorder;
        }
        let epoch = lock(&shared).epoch;
        let (writer, rx) = mpsc::channel::<WriterMsg>();

        // Writer: the caller never blocks on a child that is not reading.
        thread::spawn(move || {
            let mut stdin = stdin;
            for m in rx {
                match m {
                    WriterMsg::Line(mut l) => {
                        l.push('\n');
                        if stdin.write_all(l.as_bytes()).and_then(|_| stdin.flush()).is_err() {
                            break;
                        }
                    }
                    WriterMsg::Close => break,
                }
            }
        });

        let (eof_tx, eof_rx) = mpsc::channel::<()>();
        let (err_tx, err_rx) = mpsc::channel::<()>();
        {
            let shared = shared.clone();
            let writer = writer.clone();
            // The CLI has read its MCP config by the time it says anything: the file goes then (and at exit, below,
            // if it never does), so it doesn't outlive the chat when coool itself quits.
            let mut config = mcp_file.clone();
            thread::spawn(move || {
                let mut r = BufReader::new(stdout);
                let mut buf = Vec::new();
                loop {
                    buf.clear();
                    match r.read_until(b'\n', &mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            if let Some(p) = config.take() {
                                let _ = std::fs::remove_file(p);
                            }
                            let line = String::from_utf8_lossy(&buf);
                            let line = line.trim();
                            if line.is_empty() {
                                continue;
                            }
                            let mut sh = lock(&shared);
                            if sh.epoch != epoch {
                                // A restart took over (this process outlived its exit wait): its output is nobody's.
                                break;
                            }
                            if sh.trace.is_some() {
                                sh.trace("out", Value::String(line.to_string()));
                            }
                            let mut o = Out::default();
                            sh.backend.on_line(line, &mut o);
                            apply(&mut sh, &writer, o);
                        }
                    }
                }
                let _ = eof_tx.send(());
            });
        }
        {
            let shared = shared.clone();
            thread::spawn(move || {
                let mut r = BufReader::new(stderr);
                let mut buf = Vec::new();
                loop {
                    buf.clear();
                    match r.read_until(b'\n', &mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            let l = strip_ansi(String::from_utf8_lossy(&buf).trim());
                            if l.is_empty() {
                                continue;
                            }
                            let mut sh = lock(&shared);
                            if sh.epoch != epoch {
                                break;
                            }
                            sh.stderr_tail.push_back(crate::util::truncate(&l, 400));
                            if sh.stderr_tail.len() > 12 {
                                sh.stderr_tail.pop_front();
                            }
                        }
                    }
                }
                let _ = err_tx.send(());
            });
        }
        {
            // Waiter: reaps the child, then reports the exit after the last stdout line.
            let shared = shared.clone();
            let writer = writer.clone();
            thread::spawn(move || {
                let code = child.wait().ok().and_then(|s| s.code());
                if let Some(p) = mcp_file {
                    let _ = std::fs::remove_file(p);
                }
                // Something the CLI spawned may still hold stdout open; don't wait forever.
                let _ = eof_rx.recv_timeout(Duration::from_secs(2));
                // A crash's reason is its last words on stderr: read before they are shown.
                if code != Some(0) {
                    let _ = err_rx.recv_timeout(Duration::from_secs(1));
                }
                let mut sh = lock(&shared);
                if sh.epoch != epoch {
                    return;
                }
                sh.running = false;
                let mut o = Out::default();
                sh.backend.on_exit(&mut o);
                o.writes.clear();
                apply(&mut sh, &writer, o);
                if code != Some(0) && code.is_some() && !sh.open_failed {
                    let tail: Vec<String> = sh.stderr_tail.iter().cloned().collect();
                    let text = if tail.is_empty() { format!("{} exited with code {}", provider.label(), code.unwrap_or(-1)) } else { tail.join("\n") };
                    sh.push(ChatEventKind::notice(NoticeLevel::Error, text));
                }
                sh.push(ChatEventKind::State { state: ChatState::Idle });
                sh.push(ChatEventKind::Exited { code });
            });
        }

        {
            let mut sh = lock(&shared);
            let mut o = Out::default();
            sh.backend.start(&mut o);
            apply(&mut sh, &writer, o);
        }
        Ok(Self {
            id,
            provider,
            cwd: cwd.to_string(),
            pid,
            started: SystemTime::now(),
            shared,
            link: Link::Proc(writer),
            kill_requested: None,
            args: args.to_vec(),
            launch: crate::chatctx::Launch::default(),
            epoch,
            opts: None,
            mcp: Vec::new(),
            sandbox: None,
        })
    }

    /// A chat whose CLI the chat host runs (see [`host`]): its events arrive in a mirror; calls go to the host.
    pub(crate) fn hosted(id: usize, client: Arc<host::Client>, entry: &host::Entry) -> Self {
        let shared = client.mirror(&entry.key, &entry.info);
        let started = SystemTime::UNIX_EPOCH + Duration::from_millis(entry.started_ms);
        Self {
            id,
            provider: entry.opts.provider,
            cwd: entry.opts.cwd.clone(),
            pid: entry.pid,
            started,
            shared,
            link: Link::Host(client, entry.key.clone()),
            kill_requested: None,
            args: entry.args.clone(),
            launch: entry.launch.clone(),
            epoch: 0,
            opts: Some(entry.opts.clone()),
            mcp: entry.mcp.clone(),
            sandbox: None,
        }
    }

    /// Whether the chat host runs this chat's CLI (it then outlives this process).
    pub fn is_hosted(&self) -> bool {
        matches!(self.link, Link::Host(..))
    }

    /// A hosted chat's calls without the hub: a copy that reaches the same host and chat (and shares its events), so
    /// the caller can let go of the hub's lock while the host answers. None for a chat of this process.
    pub fn host_proxy(&self) -> Option<Chat> {
        let Link::Host(c, k) = &self.link else { return None };
        Some(Chat {
            id: self.id,
            provider: self.provider,
            cwd: self.cwd.clone(),
            pid: self.pid,
            started: self.started,
            shared: self.shared.clone(),
            link: Link::Host(c.clone(), k.clone()),
            kill_requested: None,
            args: Vec::new(),
            launch: self.launch.clone(),
            epoch: self.epoch,
            opts: self.opts.clone(),
            mcp: self.mcp.clone(),
            sandbox: self.sandbox.clone(),
        })
    }

    /// The host key of a hosted chat.
    pub fn host_key(&self) -> Option<&str> {
        match &self.link {
            Link::Host(_, k) => Some(k),
            Link::Proc(_) => None,
        }
    }

    /// Keeps a small value with a hosted chat in its host (read back by `list` after a relaunch). No-op otherwise.
    pub fn set_meta(&self, meta: Value) {
        if let Link::Host(c, k) = &self.link {
            let _ = c.set_meta(k, meta);
        }
    }

    /// A hosted chat's call, run by the host: Some(its result); None for a chat of this process.
    fn host_call(&self, call: host::Call) -> Option<Result<Value>> {
        match &self.link {
            Link::Host(c, k) => Some(c.call(k, &call)),
            Link::Proc(_) => None,
        }
    }

    fn with_backend(&mut self, call: Value, f: impl FnOnce(&mut dyn Backend, &mut Out) -> Result<()>) -> Result<()> {
        self.with_backend_if(call, |_| Ok(()), f)
    }

    /// `check` and `f` under one lock: nothing the CLI says comes between them.
    fn with_backend_if(&mut self, call: Value, check: impl FnOnce(&Shared) -> Result<()>, f: impl FnOnce(&mut dyn Backend, &mut Out) -> Result<()>) -> Result<()> {
        let Link::Proc(writer) = &self.link else { bail!("a hosted chat's calls go to its host") };
        let mut sh = lock(&self.shared);
        check(&sh)?;
        // A restart's new CLI owns the chat now (its backend, its stdin): this one's calls would go to the old pipe.
        if !sh.running || sh.epoch != self.epoch {
            bail!("the chat has ended");
        }
        sh.trace("api", call);
        let mut o = Out::default();
        let r = f(sh.backend.as_mut(), &mut o);
        apply(&mut sh, writer, o);
        r
    }

    /// A prompt, or a slash command typed as text.
    pub fn send(&mut self, text: &str) -> Result<()> {
        self.send_with(text, &[])
    }

    /// A prompt with attachments (images and files; see [`crate::attach`]). Text may be empty when there are some.
    pub fn send_with(&mut self, text: &str, atts: &[crate::attach::Attachment]) -> Result<()> {
        lock(&self.shared).told_to_stop = false;
        if text.trim().is_empty() && atts.is_empty() {
            bail!("empty message");
        }
        if atts.len() > crate::attach::MAX_COUNT {
            bail!("at most {} attachments per message", crate::attach::MAX_COUNT);
        }
        if let Some(r) = self.host_call(host::Call::Send { text: text.into(), attachments: atts.to_vec() }) {
            return r.map(|_| ());
        }
        let names: Vec<&str> = atts.iter().map(|a| a.name.as_str()).collect();
        self.with_backend(json!({"call": "send", "text": text, "attachments": names}), |b, o| b.send(text, atts, o))
    }

    /// A note for the running turn; returns its id. `now: false`: delivered at
    /// the agent's next step boundary; `now: true`: the current step is
    /// interrupted and the note starts the next turn. A pending permission
    /// request or question holds every note until it is answered (`now` then
    /// acts like `false`). On an idle chat the note is sent as a prompt. Its
    /// fate arrives as [`ChatEventKind::Steer`] events.
    pub fn steer(&mut self, text: &str, now: bool) -> Result<String> {
        self.steer_with(text, now, &[])
    }

    /// A note with attachments: both CLIs take a whole message mid-turn, so the images go in with the note (Claude:
    /// a user line of content blocks; Codex: `turn/steer` with `localImage` inputs) and files as their marker lines.
    pub fn steer_with(&mut self, text: &str, now: bool, atts: &[crate::attach::Attachment]) -> Result<String> {
        lock(&self.shared).told_to_stop = false;
        if text.trim().is_empty() && atts.is_empty() {
            bail!("empty note");
        }
        if atts.len() > crate::attach::MAX_COUNT {
            bail!("at most {} attachments per message", crate::attach::MAX_COUNT);
        }
        if let Some(r) = self.host_call(host::Call::Steer { text: text.into(), now, attachments: atts.to_vec() }) {
            return r.and_then(|v| v.as_str().map(str::to_string).context("the host gave no note id"));
        }
        let id = uuid_v4();
        let names: Vec<&str> = atts.iter().map(|a| a.name.as_str()).collect();
        self.with_backend(json!({"call": "steer", "note_id": id, "text": text, "now": now, "attachments": names}), |b, o| b.steer(&id, text, now, atts, o))?;
        Ok(id)
    }

    /// Withdraw a note that is still `queued`. Fails once the agent has it
    /// (and, for Codex, once it was handed to the CLI: see CHAT_SPEC).
    pub fn cancel_steer(&mut self, note_id: &str) -> Result<()> {
        if let Some(r) = self.host_call(host::Call::CancelSteer { note_id: note_id.into() }) {
            return r.map(|_| ());
        }
        self.with_backend(json!({"call": "cancel_steer", "note_id": note_id}), |b, o| b.cancel_steer(note_id, o))
    }

    /// Stop the current turn; the chat stays usable.
    pub fn interrupt(&mut self) -> Result<()> {
        lock(&self.shared).told_to_stop = true;
        if let Some(r) = self.host_call(host::Call::Interrupt) {
            return r.map(|_| ());
        }
        self.with_backend(json!({"call": "interrupt"}), |b, o| b.interrupt(o))
    }

    pub fn set_model(&mut self, model: &str) -> Result<()> {
        let r = match self.host_call(host::Call::SetModel { model: model.into() }) {
            Some(r) => r.map(|_| ()),
            None => self.with_backend(json!({"call": "set_model", "model": model}), |b, o| b.set_model(model, o)),
        };
        if r.is_ok()
            && let Some(o) = self.opts.as_mut()
        {
            o.model = Some(model.to_string());
        }
        r
    }

    /// CHAT_SPEC "Effort": the level and/or ultracode, for this chat only.
    pub fn set_effort(&mut self, level: Option<&str>, ultracode: Option<bool>) -> Result<()> {
        let r = match self.host_call(host::Call::SetEffort { level: level.map(str::to_string), ultracode }) {
            Some(Err(e)) if format!("{e:#}").contains("bad call") => {
                bail!("This chat started in an older coool. Restart the chat to change its effort.")
            }
            Some(r) => r.map(|_| ()),
            None => self.with_backend(json!({"call": "set_effort", "level": level, "ultracode": ultracode}), |b, o| b.set_effort(level, ultracode, o)),
        };
        if r.is_ok()
            && let Some(o) = self.opts.as_mut()
        {
            if let Some(l) = level {
                o.effort = Some(l.to_string());
            }
            o.ultracode = ultracode.or(o.ultracode);
        }
        r
    }

    pub fn set_permission_mode(&mut self, mode: &str) -> Result<()> {
        let r = match self.host_call(host::Call::SetPermissionMode { mode: mode.into() }) {
            Some(r) => r.map(|_| ()),
            None => self.with_backend(json!({"call": "set_permission_mode", "mode": mode}), |b, o| b.set_permission_mode(mode, o)),
        };
        if r.is_ok() {
            // A restart starts with it (Codex: an approval policy in the options, a sandbox mode beside them).
            if self.provider == Provider::Codex && codex::is_sandbox_mode(mode) {
                self.sandbox = Some(mode.to_string());
            } else if let Some(o) = self.opts.as_mut() {
                o.permission_mode = Some(mode.to_string());
            }
        }
        r
    }

    /// Allow once, deny, or (`always`) allow and apply the request's first
    /// remember option *only if it is for this chat alone*; a rule that would
    /// be saved to a settings file is never applied this way (use
    /// [`Chat::respond_permission_remember`]). With no such option, `always`
    /// allows once.
    pub fn respond_permission(&mut self, request_id: &str, allow: bool, always: bool) -> Result<()> {
        if let Some(r) = self.host_call(host::Call::RespondPermission { request_id: request_id.into(), allow, always }) {
            return r.map(|_| ());
        }
        let ext = answer_external(&self.shared, request_id, |x| {
            Ok(match (allow, always, x.remember.first().filter(|o| !o.persistent())) {
                (false, _, _) => ExternalAnswer::Deny,
                (true, true, Some(o)) => ExternalAnswer::Remember(o.id.clone()),
                (true, _, _) => ExternalAnswer::Allow,
            })
        });
        if let Some(r) = ext {
            return r;
        }
        let call = json!({"call": "respond_permission", "request_id": request_id, "allow": allow, "always": always});
        self.with_backend(call, |b, o| b.respond_permission(request_id, allow, always, o))
    }

    /// Allow, and apply the [`RememberOption`] with id `remember` from the
    /// request's `permission_request.remember`.
    pub fn respond_permission_remember(&mut self, request_id: &str, remember: &str) -> Result<()> {
        if let Some(r) = self.host_call(host::Call::RespondPermissionRemember { request_id: request_id.into(), remember: remember.into() }) {
            return r.map(|_| ());
        }
        let ext = answer_external(&self.shared, request_id, |x| {
            if !x.remember.iter().any(|o| o.id == remember) {
                bail!("no remember option {remember} for request {request_id}");
            }
            Ok(ExternalAnswer::Remember(remember.to_string()))
        });
        if let Some(r) = ext {
            return r;
        }
        let call = json!({"call": "respond_permission", "request_id": request_id, "allow": true, "remember": remember});
        self.with_backend(call, |b, o| b.respond_permission_remember(request_id, remember, o))
    }

    /// An answer given elsewhere (coool Remote), of whatever kind: only to the very request it was given for, never to
    /// another that took over its id. `instance`: the seq of the event that announced it. A lasting permission also
    /// needs `ask` and every field of the option to be the pending request's own. All checked under the lock the answer
    /// is given under; anything else is refused and stays pending.
    pub fn answer_pending(&mut self, request_id: &str, instance: u64, answer: &PendingAnswer) -> Result<()> {
        if let Link::Host(..) = &self.link {
            lock(&self.shared).check_instance(request_id, instance)?;
            let r = self.host_call(host::Call::AnswerPending { request_id: request_id.into(), instance, answer: answer.clone() }).expect("hosted");
            return match r {
                // A host from before this call can only be answered by id, and what this app has heard of the request
                // (checked above) may be behind. So only where the id itself can't come to mean another request; a
                // lasting permission needs the host's own check.
                Err(e) if format!("{e:#}").contains("bad call") => match answer {
                    PendingAnswer::Remember { .. } => bail!("this chat runs in an earlier coool: choose that on the Mac"),
                    _ if !never_reused(request_id) => bail!("Restart this chat in coool to answer it from the phone, or answer on your Mac"),
                    PendingAnswer::Allow => self.respond_permission(request_id, true, false),
                    PendingAnswer::Deny => self.respond_permission(request_id, false, false),
                    PendingAnswer::Answers(a) => self.respond_question(request_id, a),
                },
                r => r.map(|_| ()),
            };
        }
        let ext = {
            let sh = lock(&self.shared);
            sh.check_instance(request_id, instance)?;
            sh.external.iter().any(|x| x.id == request_id)
        };
        if ext {
            // coool's own ids are random: never another request's.
            return answer_external(&self.shared, request_id, |x| {
                Ok(match answer {
                    PendingAnswer::Allow => ExternalAnswer::Allow,
                    PendingAnswer::Deny => ExternalAnswer::Deny,
                    PendingAnswer::Remember { ask, option } => {
                        same_ask((&x.ask, &x.remember), ask, option)?;
                        ExternalAnswer::Remember(option.id.clone())
                    }
                    PendingAnswer::Answers(_) => bail!("no pending question {request_id}"),
                })
            })
            .unwrap_or_else(|| bail!("no pending permission request {request_id}"));
        }
        let call = match answer {
            PendingAnswer::Allow => json!({"call": "respond_permission", "request_id": request_id, "allow": true, "always": false}),
            PendingAnswer::Deny => json!({"call": "respond_permission", "request_id": request_id, "allow": false, "always": false}),
            PendingAnswer::Remember { option, .. } => json!({"call": "respond_permission", "request_id": request_id, "allow": true, "remember": option.id}),
            PendingAnswer::Answers(a) => json!({"call": "respond_question", "request_id": request_id, "answers": a}),
        };
        self.with_backend_if(call, |sh| sh.check_instance(request_id, instance), |b, o| match answer {
            PendingAnswer::Allow => b.respond_permission(request_id, true, false, o),
            PendingAnswer::Deny => b.respond_permission(request_id, false, false, o),
            PendingAnswer::Remember { ask, option } => answer_exact(b, request_id, ask, option, o),
            PendingAnswer::Answers(a) => b.respond_question(request_id, a, o),
        })
    }

    /// CHAT_SPEC "Harmless file commands": turns the safe-commands judge on or off for this chat from now on (the
    /// Settings switch; a restart keeps it).
    pub fn set_safe_commands(&mut self, on: bool) -> Result<()> {
        if let Some(o) = self.opts.as_mut() {
            o.safe_commands = Some(on);
        }
        if let Some(r) = self.host_call(host::Call::SafeCommands { on }) {
            return r.map(|_| ());
        }
        let mut sh = lock(&self.shared);
        match sh.judge.as_mut() {
            Some(j) => j.on = on,
            None => sh.judge = Some(JudgeCfg { on, root: self.cwd.clone() }),
        }
        Ok(())
    }

    /// Nobody answers this chat from now on (an OpenCode Ladder helper, APP_SPEC "Ladder 3.12"): its questions and
    /// permission requests are declined as they come, where its CLI runs (its host, for a hosted chat).
    pub fn set_unattended(&mut self, on: bool) -> Result<()> {
        if let Some(r) = self.host_call(host::Call::Unattended { on }) {
            return r.map(|_| ());
        }
        lock(&self.shared).unattended = on;
        Ok(())
    }

    /// Answer a [`ChatEventKind::Question`]: for each question, in order, the
    /// picked option labels and/or typed text. Decline with `respond_permission(id, false, false)`.
    pub fn respond_question(&mut self, request_id: &str, answers: &[Vec<String>]) -> Result<()> {
        if let Some(r) = self.host_call(host::Call::RespondQuestion { request_id: request_id.into(), answers: answers.to_vec() }) {
            return r.map(|_| ());
        }
        let call = json!({"call": "respond_question", "request_id": request_id, "answers": answers});
        self.with_backend(call, |b, o| b.respond_question(request_id, answers, o))
    }

    /// End the process: close its input and ask it to terminate; the hub
    /// escalates to SIGKILL if it is still around after a grace period.
    pub fn stop(&mut self) {
        lock(&self.shared).told_to_stop = true;
        if let Some(r) = self.host_call(host::Call::Stop) {
            let _ = r;
            return;
        }
        if let Link::Proc(w) = &self.link {
            let _ = w.send(WriterMsg::Close);
        }
        if !self.is_running() {
            return;
        }
        self.kill_requested.get_or_insert_with(Instant::now);
        self.signal(libc::SIGTERM);
    }

    /// Told to stop (its turn or all of it), with nothing sent since.
    pub fn told_to_stop(&self) -> bool {
        lock(&self.shared).told_to_stop
    }

    /// Events with `seq` greater than `seq` (pass 0 for everything still kept),
    /// and the seq to pass next time.
    pub fn events_since(&self, seq: u64) -> (Vec<ChatEvent>, u64) {
        events_since(&self.shared, seq)
    }

    /// A read handle on this chat's events that doesn't borrow the chat.
    pub fn handle(&self) -> ChatHandle {
        let hosted = match &self.link {
            Link::Host(c, k) => Some((c.clone(), k.clone())),
            Link::Proc(_) => None,
        };
        ChatHandle { id: self.id, shared: self.shared.clone(), hosted }
    }

    pub fn info(&self) -> ChatInfo {
        let sh = lock(&self.shared);
        ChatInfo {
            id: self.id,
            provider: self.provider,
            cwd: self.cwd.clone(),
            session_id: sh.session_id.clone(),
            model: sh.model.clone(),
            permission_mode: sh.permission_mode.clone(),
            read_only: sh.read_only,
            state: sh.state,
            running: sh.running,
            account: self.opts.as_ref().and_then(|o| o.account.clone()),
            limit: sh.limit.current.clone(),
            seeded: sh.seeded,
        }
    }

    /// A choice on the chat's usage-limit notice (CHAT_SPEC "Usage limits"): arm or cancel a resume at the reset,
    /// dismiss, or resume now. Recorded as a `limit_resume` event in the chat (so it is kept with it, in its host for a
    /// hosted chat); "resume now" then sends [`limit::CONTINUE_TEXT`].
    pub fn limit_action(&mut self, a: &limit::LimitAction) -> Result<()> {
        if let Some(r) = self.host_call(host::Call::Limit { action: a.clone() }) {
            return r.map(|_| ());
        }
        let ev = limit::action_event(lock(&self.shared).limit.current.as_ref(), a, now_ms())?;
        let send = matches!(ev, ChatEventKind::LimitResume { state: limit::ResumeState::Sent, .. });
        lock(&self.shared).push(ev);
        if send {
            self.limit_send();
        }
        Ok(())
    }

    /// The periodic check of an armed resume, against the wall clock (a Mac asleep at the reset resumes at wake, within
    /// a day). Only where the chat's CLI runs (this process, or the chat host for a hosted chat), so it fires once.
    pub fn limit_tick(&mut self, now: u64) {
        if self.is_hosted() {
            return;
        }
        let (t, cur) = {
            let sh = lock(&self.shared);
            let running = sh.running && sh.epoch == self.epoch;
            (limit::tick(sh.limit.current.as_ref(), now, running, sh.state == ChatState::Idle), sh.limit.current.clone())
        };
        let Some(cur) = cur else { return };
        match t {
            limit::Tick::Nothing => {}
            limit::Tick::Expire => lock(&self.shared).push(ChatEventKind::LimitResume { limit_seq: cur.seq, state: limit::ResumeState::Expired, at_ms: None, auto: cur.auto }),
            limit::Tick::Fire => {
                lock(&self.shared).push(ChatEventKind::LimitResume { limit_seq: cur.seq, state: limit::ResumeState::Sent, at_ms: None, auto: cur.auto });
                self.limit_send();
            }
        }
    }

    /// The chat's latest usage limit and what became of it.
    pub fn limit(&self) -> Option<limit::LimitStatus> {
        lock(&self.shared).limit.current.clone()
    }

    /// An armed resume is waiting (the chat host keeps such a chat past its idle stop).
    pub fn limit_armed(&self) -> bool {
        lock(&self.shared).limit.current.as_ref().is_some_and(|l| l.phase == limit::LimitPhase::Armed)
    }

    fn limit_send(&mut self) {
        if let Err(e) = self.send(limit::CONTINUE_TEXT) {
            lock(&self.shared).push(ChatEventKind::notice(NoticeLevel::Error, format!("coool couldn't resume the chat: {e:#}")));
        }
    }

    /// This start of the CLI is running (after a restart, an earlier start's [`Chat`] reads false).
    pub fn is_running(&self) -> bool {
        let sh = lock(&self.shared);
        sh.running && sh.epoch == self.epoch
    }

    pub fn state(&self) -> ChatState {
        lock(&self.shared).state
    }

    /// The arguments this chat's CLI was started with.
    pub fn launch_args(&self) -> &[String] {
        &self.args
    }

    /// This chat may only read: Codex's sandbox, chosen in coool or set in the person's Codex settings.
    pub fn read_only(&self) -> bool {
        let mode = self.sandbox.as_deref().or_else(|| self.opts.as_ref().and_then(|o| o.permission_mode.as_deref()));
        self.provider == Provider::Codex && (mode == Some("read-only") || lock(&self.shared).read_only)
    }

    pub fn session_id(&self) -> Option<String> {
        lock(&self.shared).session_id.clone()
    }

    /// What a restart starts the CLI with: the options it started with (`base` for a chat spawned without them),
    /// resuming its conversation, with the model and mode as they are now (Claude Code's mode as it last said, which
    /// also covers a switch the agent made itself).
    pub fn restart_options(&self, base: Option<&ChatOptions>) -> Result<ChatOptions> {
        let mut o = self.opts.clone().or_else(|| base.cloned()).context("this chat can't be restarted")?;
        let sh = lock(&self.shared);
        // A fork that has had no message yet has no conversation of its own to resume: it forks again from its source.
        let forked_only = o.fork.is_some() && !sh.events.front().is_some_and(|e| e.seq > 1) && !sh.events.iter().any(|e| matches!(e.kind, ChatEventKind::UserMessage { .. }));
        if !forked_only {
            o.fork = None;
            if let Some(sid) = sh.session_id.clone().filter(|s| !s.is_empty()) {
                o.resume = Some(sid);
            }
        }
        if self.provider == Provider::Claude && !sh.permission_mode.is_empty() {
            o.permission_mode = Some(sh.permission_mode.clone());
        }
        Ok(o)
    }

    /// The MCP servers this chat started with (a restart gives them again).
    pub fn mcp_servers(&self) -> &[McpServer] {
        &self.mcp
    }

    /// After a restart into this chat: the mode switches the options can't hold (Codex's sandbox mode) apply again.
    pub(crate) fn carry_over(&mut self, from: &Chat) {
        if let Some(m) = from.sandbox.clone() {
            if self.with_backend(json!({"call": "set_permission_mode", "mode": m}), |b, o| b.set_permission_mode(&m, o)).is_ok() {
                self.sandbox = Some(m);
            }
        }
    }

    /// A hosted chat the host restarted (see [`host::Call::Restart`]): what it now runs.
    pub(crate) fn hosted_restarted(&mut self, e: &host::Entry) {
        self.pid = e.pid;
        self.args = e.args.clone();
        self.launch = e.launch.clone();
        self.opts = Some(e.opts.clone());
        self.started = SystemTime::now();
        self.kill_requested = None;
    }

    /// A hosted chat this process took over (a restart its host couldn't do): its mirror stops hearing from the host,
    /// so nothing the host says of it later (its exit when the host goes) lands in the chat that now runs here.
    pub(crate) fn host_forget(&self) {
        if let Link::Host(c, k) = &self.link {
            c.forget(k);
        }
    }

    /// A hosted chat's restart, run by its host (Some), or None for a chat of this process. `ladder`: its renewed
    /// Ladder (see [`host::Call::Restart`]).
    pub(crate) fn host_restart(&self, ladder: Option<crate::ladder::Ladder>) -> Option<Result<host::Entry>> {
        self.host_call(host::Call::Restart { ladder }).map(|r| r.and_then(|v| serde_json::from_value(v).context("the host's answer to restart")))
    }

    /// The Ladder this chat's CLI was (re)started with; None: off, or a chat started without options.
    pub fn ladder(&self) -> Option<&crate::ladder::Ladder> {
        self.opts.as_ref().and_then(|o| o.ladder.as_ref())
    }

    /// The options this chat's CLI was (re)started with (None: a chat started without them).
    pub fn options(&self) -> Option<&ChatOptions> {
        self.opts.as_ref()
    }

    fn signal(&self, sig: libc::c_int) {
        // Only while the child is unreaped: afterwards its pid may be reused. A hosted chat's CLI is the host's child.
        if !self.is_running() || self.is_hosted() {
            return;
        }
        if let Some(p) = self.pid.and_then(crate::util::valid_pid) {
            // SAFETY: plain signal delivery to our own child and its process group.
            unsafe {
                libc::killpg(p, sig);
                libc::kill(p, sig);
            }
        }
    }

    /// SIGKILL if a `stop()` has gone unanswered past the grace period.
    pub(crate) fn escalate_kill(&mut self, grace: Option<Duration>) {
        if self.kill_requested.is_some_and(|t| t.elapsed() >= grace.unwrap_or(KILL_GRACE)) {
            self.signal(libc::SIGKILL);
        }
    }
}

impl Drop for Chat {
    /// A dropped chat must not leave its CLI running unattended.
    fn drop(&mut self) {
        // A hosted chat's CLI belongs to the host: dropping the app's view of it leaves it running.
        let Link::Proc(writer) = &self.link else { return };
        if !self.is_running() {
            return;
        }
        let _ = writer.send(WriterMsg::Close);
        self.signal(libc::SIGTERM);
        let shared = self.shared.clone();
        let pid = self.pid.and_then(crate::util::valid_pid);
        let epoch = self.epoch;
        thread::spawn(move || {
            thread::sleep(KILL_GRACE);
            let ours = {
                let sh = lock(&shared);
                sh.running && sh.epoch == epoch
            };
            if ours
                && let Some(p) = pid
            {
                // SAFETY: as in `signal`; still unreaped, so the pid is still ours.
                unsafe {
                    libc::killpg(p, libc::SIGKILL);
                    libc::kill(p, libc::SIGKILL);
                }
            }
        });
    }
}

/// A restart's options with the chat's Ladder renewed (APP_SPEC "Ladder 3.1"): `ladder` replaces the one it had, only
/// when it had one (a chat with Ladder off keeps it off). None: unchanged.
pub(crate) fn renew_ladder(opts: &mut ChatOptions, ladder: Option<crate::ladder::Ladder>) {
    if let Some(l) = ladder
        && opts.ladder.is_some()
    {
        opts.ladder = Some(l);
    }
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// A random UUID v4 (for `claude --session-id`), from the OS RNG.
/// Whether a request id names one request for good: a random (v4) UUID, as every Claude Code control request has, or
/// coool's own (`coool-<uuid>`). Codex and the ACP agents number theirs, from 0 again in each process. Judged by the
/// id's shape, not by the CLI's name, so one that numbers its requests some day is not taken for unique.
fn never_reused(id: &str) -> bool {
    let b = id.strip_prefix("coool-").unwrap_or(id).as_bytes();
    b.len() == 36 && b[14] == b'4' && matches!(b[19].to_ascii_lowercase(), b'8' | b'9' | b'a' | b'b') && b.iter().enumerate().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { *c == b'-' } else { c.is_ascii_hexdigit() })
}

pub(crate) fn uuid_v4() -> String {
    #[cfg(test)]
    if let Some(u) = testutil::PINNED_UUID.with(|p| p.borrow_mut().take()) {
        return u;
    }
    let mut b = [0u8; 16];
    let ok = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).is_ok();
    if !ok {
        // Practically unreachable; still unique enough per process.
        let n = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0) ^ (std::process::id() as u128) << 64;
        b = n.to_le_bytes();
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// Drops ANSI escape sequences (Codex logs to stderr with colors).
fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\x1b' {
            if it.peek() == Some(&'[') {
                it.next();
                for d in it.by_ref() {
                    if d.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// Cuts `s` to about `max` bytes on a char boundary, marking the cut.
pub(crate) fn clip(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

/// A steering note until it is settled (both backends).
pub(crate) struct Note {
    pub id: String,
    pub text: String,
    /// Interrupt the current step for it.
    pub now: bool,
    /// Handed to the CLI (it can no longer be held back by coool).
    pub sent: bool,
    /// Sent as the first message of a turn of its own.
    pub own_turn: bool,
    /// The step running when the interrupt for it went out.
    pub cut: Option<String>,
    /// `cancel_steer` asked the CLI to withdraw it.
    pub cancelling: bool,
    /// Its attachments ([`crate::attach`]).
    pub atts: Vec<crate::attach::Attachment>,
    /// With attachments: the whole message as the CLI takes it (Claude's content blocks, Codex's input list), so it
    /// goes in as one message, images included, wherever the note is delivered.
    pub payload: Option<Value>,
}

/// The notes of one chat, in the order they were made.
#[derive(Default)]
pub(crate) struct Notes {
    pub list: Vec<Note>,
}

impl Notes {
    /// A note with attachments and the message the CLI is given for it.
    pub fn add_with(&mut self, id: &str, text: &str, now: bool, atts: Vec<crate::attach::Attachment>, payload: Option<Value>, o: &mut Out) {
        o.ev(ChatEventKind::Steer { note_id: id.into(), text: text.into(), state: SteerState::Queued, tool_id: None, attachments: atts.clone() });
        self.list.push(Note { id: id.into(), text: text.into(), now, sent: false, own_turn: false, cut: None, cancelling: false, atts, payload });
    }

    /// What the CLI is given for note `id`: its payload, or its text.
    pub fn message(&self, id: &str) -> Option<Value> {
        self.list.iter().find(|n| n.id == id).map(|n| n.payload.clone().unwrap_or_else(|| Value::String(n.text.clone())))
    }

    pub fn get(&mut self, id: &str) -> Option<&mut Note> {
        self.list.iter_mut().find(|n| n.id == id)
    }

    /// Ends a note: its final `steer` event, and for a delivered one the
    /// `user_message` echo (`steer: true`). False if there is no such note.
    pub fn settle(&mut self, id: &str, state: SteerState, tool_id: Option<String>, user_n: &mut u64, o: &mut Out) -> bool {
        let Some(i) = self.list.iter().position(|n| n.id == id) else { return false };
        let n = self.list.remove(i);
        o.ev(ChatEventKind::Steer { note_id: n.id.clone(), text: n.text.clone(), state, tool_id, attachments: n.atts.clone() });
        if matches!(state, SteerState::PickedUp | SteerState::Interrupted) {
            *user_n += 1;
            o.ev(ChatEventKind::UserMessage { id: format!("u{user_n}"), text: n.text, steer: true, note_id: Some(n.id), attachments: n.atts });
        }
        true
    }

    /// Every note `which` selects ends `unused`.
    pub fn unused(&mut self, which: impl Fn(&Note) -> bool, o: &mut Out) {
        let ids: Vec<String> = self.list.iter().filter(|n| which(n)).map(|n| n.id.clone()).collect();
        let mut n = 0;
        for id in ids {
            self.settle(&id, SteerState::Unused, None, &mut n, o);
        }
    }
}

/// `/name args` -> ("name", "args").
pub(crate) fn slash_command(text: &str) -> Option<(&str, &str)> {
    let t = text.trim_start();
    let rest = t.strip_prefix('/')?;
    let (name, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    (!name.is_empty() && !name.contains('/')).then_some((name, args.trim()))
}

#[cfg(test)]
pub(crate) mod testutil {
    use super::*;

    /// A store with a 1x1 PNG and a text file for the backends' attachment tests; the store is `COOOL_ATTACH_DIR`,
    /// shared by every test of this process. Returns (folder to remove, image, file).
    pub fn attach_fixture(tag: &str) -> (std::path::PathBuf, crate::attach::Attachment, crate::attach::Attachment) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        let store = std::env::temp_dir().join(format!("coool-attach-store-{}", std::process::id()));
        // SAFETY: set once, before any test of this process reads it.
        ONCE.call_once(|| unsafe { std::env::set_var("COOOL_ATTACH_DIR", &store) });
        let d = std::env::temp_dir().join(format!("coool-attach-fix-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let png = d.join("dot.png");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89").unwrap();
        let txt = d.join("notes.txt");
        std::fs::write(&txt, "a line\n").unwrap();
        let img = crate::attach::inspect_path(&store, &png).unwrap();
        let f = crate::attach::inspect_path(&store, &txt).unwrap();
        (d, img, f)
    }

    /// Replays a trace captured from a real run (`COOOL_CHAT_TRACE`): the CLI's
    /// stdout lines (`out`) and the API calls made on the chat (`api`), in order.
    /// Returns every event, and every line the backend wrote.
    thread_local! {
        /// The next [`uuid_v4`]: a replayed `send` writes the user line's uuid the recorded run wrote, so the CLI's
        /// lifecycle frames and results in the fixture name it.
        pub static PINNED_UUID: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    }

    pub fn replay_full(b: &mut dyn Backend, fixture: &str) -> (Vec<ChatEventKind>, Vec<String>) {
        let mut o = Out::default();
        b.start(&mut o);
        let lines: Vec<&str> = fixture.lines().filter(|l| !l.trim().is_empty()).collect();
        for (i, l) in lines.iter().enumerate() {
            let v: Value = serde_json::from_str(l).unwrap();
            if v["dir"] == "api" && v["line"]["call"] == "send" {
                // The uuid of the user line the recorded run wrote next (Claude Code's traces).
                let next = lines[i + 1..].iter().filter_map(|l| serde_json::from_str::<Value>(l).ok()).find(|r| r["dir"] == "in" && r["line"].as_str().is_some_and(|x| x.contains("\"type\":\"user\"")));
                let uuid = next.and_then(|r| serde_json::from_str::<Value>(r["line"].as_str().unwrap_or("")).ok()).and_then(|u| u["uuid"].as_str().map(str::to_string));
                PINNED_UUID.with(|p| *p.borrow_mut() = uuid);
            }
            let line = &v["line"];
            match v["dir"].as_str() {
                Some("out") => b.on_line(line.as_str().unwrap(), &mut o),
                Some("api") => {
                    let s = |k: &str| line[k].as_str().unwrap_or("").to_string();
                    let r = match line["call"].as_str().unwrap() {
                        "send" => b.send(&s("text"), &[], &mut o),
                        "interrupt" => b.interrupt(&mut o),
                        "set_model" => b.set_model(&s("model"), &mut o),
                        "set_permission_mode" => b.set_permission_mode(&s("mode"), &mut o),
                        "respond_permission" if line["remember"].is_string() => b.respond_permission_remember(&s("request_id"), &s("remember"), &mut o),
                        "respond_permission" => b.respond_permission(&s("request_id"), line["allow"] == true, line["always"] == true, &mut o),
                        "steer" => b.steer(&s("note_id"), &s("text"), line["now"] == true, &[], &mut o),
                        "cancel_steer" => b.cancel_steer(&s("note_id"), &mut o),
                        "respond_question" => {
                            let answers: Vec<Vec<String>> = serde_json::from_value(line["answers"].clone()).unwrap();
                            b.respond_question(&s("request_id"), &answers, &mut o)
                        }
                        c => panic!("unknown call {c}"),
                    };
                    PINNED_UUID.with(|p| p.borrow_mut().take());
                    // Withdrawing a note can fail in a real run (too late); every other call must work.
                    if line["call"] != "cancel_steer" {
                        r.unwrap();
                    }
                }
                _ => {}
            }
        }
        (o.events, o.writes)
    }

    pub fn replay(b: &mut dyn Backend, fixture: &str) -> Vec<ChatEventKind> {
        replay_full(b, fixture).0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_json_shape() {
        let e = ChatEvent {
            seq: 3,
            ts: 10,
            kind: ChatEventKind::TextDelta { message_id: "m".into(), text: "hi".into(), parent_tool_id: None },
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v, serde_json::json!({"seq": 3, "ts": 10, "type": "text_delta", "message_id": "m", "text": "hi", "parent_tool_id": null}));
        let e = ChatEvent { seq: 1, ts: 1, kind: ChatEventKind::State { state: ChatState::WaitingPermission } };
        assert_eq!(serde_json::to_value(&e).unwrap()["state"], "waiting_permission");
        let e = ChatEvent { seq: 4, ts: 5, kind: piece("toolu_1", "{\"ops\"") };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v, serde_json::json!({"seq": 4, "ts": 5, "type": "tool_input", "id": "toolu_1", "name": "mcp__coool-device__design_apply", "delta": "{\"ops\"", "parent_tool_id": null}));
        assert_eq!(serde_json::from_value::<ChatEvent>(v).unwrap().kind, e.kind, "as it crosses the chat host's socket");
        let e = ChatEvent { seq: 2, ts: 2, kind: ChatEventKind::Steer { note_id: "n".into(), text: "t".into(), state: SteerState::PickedUp, tool_id: Some("tool".into()), attachments: Vec::new() } };
        assert_eq!(serde_json::to_value(&e).unwrap(), serde_json::json!({"seq": 2, "ts": 2, "type": "steer", "note_id": "n", "text": "t", "state": "picked_up", "tool_id": "tool"}));
        let e = ChatEvent { seq: 3, ts: 3, kind: ChatEventKind::UserMessage { id: "u1".into(), text: "t".into(), steer: false, note_id: None, attachments: Vec::new() } };
        assert_eq!(serde_json::to_value(&e).unwrap(), serde_json::json!({"seq": 3, "ts": 3, "type": "user_message", "id": "u1", "text": "t", "steer": false, "note_id": null}));
        let e = ChatEvent { seq: 1, ts: 1, kind: ChatEventKind::needs_terminal("x") };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!((v["type"].as_str(), v["level"].as_str(), v["needs_terminal"].as_bool()), (Some("notice"), Some("info"), Some(true)));
    }

    fn piece(id: &str, delta: &str) -> ChatEventKind {
        ChatEventKind::ToolInput { id: id.into(), name: "mcp__coool-device__design_apply".into(), delta: delta.into(), parent_tool_id: None }
    }

    /// The pieces of a half-written call never push history out of the log, and go once their call ended (or with the
    /// turn): the same where the CLI runs and in a hosted chat's mirror.
    #[test]
    fn tool_input_pieces_are_transient_in_the_log() {
        let end = |id: &str| ChatEventKind::ToolEnd { id: id.into(), ok: true, output: String::new(), artifact: None, pictures: None };
        let start = |id: &str| ChatEventKind::ToolStart { id: id.into(), name: "mcp__coool-device__design_apply".into(), summary: String::new(), input: Value::Null, parent_tool_id: None };
        let pieces = |sh: &Shared| sh.events.iter().filter_map(|e| if let ChatEventKind::ToolInput { id, delta, .. } = &e.kind { Some(format!("{id}{delta}")) } else { None }).collect::<Vec<_>>();
        for mirror in [false, true] {
            let mut sh = judged(Box::new(MirrorBackend), "/tmp", false);
            let put = |sh: &mut Shared, kind: ChatEventKind| if mirror { sh.push_mirror(ChatEvent { seq: sh.next_seq + 1, ts: 1, kind }) } else { sh.push(kind) };
            // A full log: its oldest event is the person's first prompt.
            put(&mut sh, ChatEventKind::UserMessage { id: "u1".into(), text: "draw".into(), steer: false, note_id: None, attachments: vec![] });
            for _ in 1..MAX_EVENTS {
                put(&mut sh, ChatEventKind::LiveOutput { tokens: 1 });
            }
            for i in 0..50 {
                put(&mut sh, piece("a", &i.to_string()));
            }
            assert!(matches!(sh.events[0].kind, ChatEventKind::UserMessage { .. }), "nothing evicted for them");
            put(&mut sh, piece("b", "0"));
            put(&mut sh, start("a"));
            assert_eq!(pieces(&sh).len(), 51, "a reader still gets every piece once the call starts");
            assert_eq!(sh.events.len(), MAX_EVENTS + 51, "a real event evicts one as ever");
            put(&mut sh, end("a"));
            assert_eq!((pieces(&sh), sh.inputs), (vec!["b0".to_string()], 1), "only the ended call's go");
            put(&mut sh, ChatEventKind::TurnEnd { duration_ms: 1, ok: false });
            assert_eq!((pieces(&sh).len(), sh.inputs, sh.events.len()), (0, 0, MAX_EVENTS));
            let shared = Mutex::new(sh);
            let (all, seq) = events_since(&shared, 0);
            assert!(all.windows(2).all(|w| w[0].seq < w[1].seq) && all.last().unwrap().seq == seq, "still in order, the cursor at the end");
        }
    }

    /// A Shared around `backend`, with the judge on in `root` (or off).
    fn judged(backend: Box<dyn Backend>, root: &str, on: bool) -> Shared {
        let mut sh = Shared::mirror(&ChatInfo { id: 1, provider: Provider::Claude, cwd: root.into(), session_id: None, model: String::new(), permission_mode: String::new(), read_only: false, state: ChatState::Working, running: true, account: None, limit: None, seeded: 0 });
        sh.backend = backend;
        sh.judge = Some(JudgeCfg { on, root: root.into() });
        sh
    }

    /// APP_SPEC "Ladder 3.12": an unattended chat (an OpenCode Ladder helper) has its question declined the moment the
    /// agent asks: the agent gets "decline", the chat a notice, and nothing waits for the person.
    #[test]
    fn an_unattended_chats_questions_are_declined_as_they_come() {
        let opts = ChatOptions { provider: Provider::OpenCode, cwd: "/tmp".into(), resume: None, model: None, permission_mode: None, ladder: None, context: None, account: None, fork: None, safe_commands: None, effort: None, ultracode: None };
        let ask = r#"{"jsonrpc":"2.0","id":7,"method":"elicitation/create","params":{"sessionId":"s1","mode":"form","message":"Which colour?","requestedSchema":{"type":"object","properties":{"colour":{"type":"string","enum":["red","blue"]}}}}}"#;
        for unattended in [false, true] {
            let mut sh = judged(Box::new(acp::Acp::new(acp::Flavor::OpenCode, &opts, &[])), "/tmp", false);
            sh.unattended = unattended;
            let mut o = Out::default();
            sh.backend.on_line(ask, &mut o);
            assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::Question { .. })), "the agent asked");
            decline_unattended(&mut sh, &mut o);
            let asked = o.events.iter().any(|e| matches!(e, ChatEventKind::Question { .. } | ChatEventKind::State { state: ChatState::WaitingPermission }));
            let declined = o.writes.iter().any(|w| w.contains("\"id\":7") && w.contains("decline"));
            let noticed = o.events.iter().any(|e| matches!(e, ChatEventKind::Notice { text, .. } if text.contains("declined a question") && text.contains("Which colour?")));
            assert_eq!((asked, declined, noticed), (!unattended, unattended, unattended), "unattended {unattended}: {:?} {:?}", o.events, o.writes);
            if unattended {
                assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::State { state } if *state != ChatState::WaitingPermission)), "it works on");
            }
        }
    }

    /// A decline the backend refuses is reported as failed (never as declined), and the request stays.
    #[test]
    fn a_failed_decline_is_reported_as_failed() {
        let opts = ChatOptions { provider: Provider::OpenCode, cwd: "/tmp".into(), resume: None, model: None, permission_mode: None, ladder: None, context: None, account: None, fork: None, safe_commands: None, effort: None, ultracode: None };
        let mut sh = judged(Box::new(acp::Acp::new(acp::Flavor::OpenCode, &opts, &[])), "/tmp", false);
        sh.unattended = true;
        let mut o = Out::default();
        // A question the backend has no record of: its decline fails.
        o.events.push(ChatEventKind::Question { request_id: "gone".into(), questions: vec![Question { id: "0".into(), header: String::new(), question: "Which colour?".into(), options: Vec::new(), multi_select: false, allow_other: true, secret: false }] });
        o.events.push(ChatEventKind::State { state: ChatState::WaitingPermission });
        decline_unattended(&mut sh, &mut o);
        assert!(!o.events.iter().any(|e| matches!(e, ChatEventKind::Notice { text, .. } if text.contains("coool declined"))), "{:?}", o.events);
        assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::Notice { level: NoticeLevel::Error, text, .. } if text.contains("couldn't decline"))), "{:?}", o.events);
        assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::Question { .. })), "the question stays");
    }

    fn judge_dir(tag: &str) -> std::path::PathBuf {
        let d = std::path::PathBuf::from(format!("/private/tmp/coool-judge-chat-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("proj/src")).unwrap();
        std::fs::create_dir_all(d.join("proj/renders")).unwrap();
        std::fs::write(d.join("proj/src/a.txt"), "a").unwrap();
        d
    }

    #[test]
    fn harmless_claude_requests_are_allowed_once_by_the_judge_and_others_still_ask() {
        let d = judge_dir("claude");
        let proj = d.join("proj").canonicalize().unwrap();
        let p = proj.to_str().unwrap();
        let ask = |id: &str, cmd: &str| json!({"type": "control_request", "request_id": id, "request": {"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": cmd, "description": "copy"}}}).to_string();
        let run = |mode: &str, on: bool, cmd: &str| {
            let opts = ChatOptions { provider: Provider::Claude, cwd: p.into(), resume: None, model: None, permission_mode: Some(mode.into()), ladder: None, context: None, account: None, fork: None, safe_commands: Some(on), effort: None, ultracode: None };
            let mut sh = judged(Box::new(claude::Claude::new(&opts)), p, on);
            let mut o = Out::default();
            sh.backend.on_line(&ask("r1", cmd), &mut o);
            judge_requests(&mut sh, &mut o);
            o
        };
        judge::set_executor(std::path::PathBuf::from("/opt/coool/coool"));
        let cp = format!("cd {p}; cp src/a.txt renders/b.txt");
        let o = run("acceptEdits", true, &cp);
        assert!(!o.events.iter().any(|e| matches!(e, ChatEventKind::PermissionRequest { .. } | ChatEventKind::State { state: ChatState::WaitingPermission })), "{:?}", o.events);
        let auto = o.events.iter().find_map(|e| if let ChatEventKind::AutoAllowed { command, reason, tool, .. } = e { Some((command.clone(), reason.clone(), tool.clone())) } else { None }).unwrap();
        assert_eq!(auto, (cp.clone(), "copies a file from the project to renders/b.txt".into(), "Bash".into()));
        let w: Value = serde_json::from_str(o.writes.last().unwrap()).unwrap();
        assert_eq!(w["response"]["response"]["behavior"], "allow");
        // The command names only a grant, written for it (in tests: a scratch folder, never the app's).
        let grants = judge::test_grants();
        let cmd = w["response"]["response"]["updatedInput"]["command"].as_str().unwrap().to_string();
        let id = cmd.strip_prefix(&format!("builtin cd -- {p} && /opt/coool/coool --coool-safe-fs ")).unwrap_or_else(|| panic!("{cmd}"));
        let g = crate::safefs::redeem(&grants, id).unwrap();
        assert_eq!((g.op.as_str(), g.args.clone()), ("cp", vec![format!("{p}/src/a.txt"), format!("{p}/renders/b.txt")]));
        assert_eq!(w["response"]["response"]["updatedInput"]["description"], "copy", "the rest of the input is kept");
        assert!(w["response"]["response"].get("updatedPermissions").is_none(), "never an always");
        // A read: the helper too; `ls` runs as the system's program.
        let o = run("acceptEdits", true, &format!("cd {p} && cat src/a.txt"));
        let w: Value = serde_json::from_str(o.writes.last().unwrap()).unwrap();
        assert!(w["response"]["response"]["updatedInput"]["command"].as_str().unwrap().contains(" --coool-safe-fs "));
        let o = run("acceptEdits", true, &format!("cd {p} && ls src"));
        let w: Value = serde_json::from_str(o.writes.last().unwrap()).unwrap();
        assert_eq!(w["response"]["response"]["updatedInput"]["command"], format!("builtin cd -- {p} && /bin/ls -- {p}/src"));
        let _ = std::fs::remove_dir_all(&grants);
        // Still the person's: rm, a chain, the judge off, a mode that asks before edits, plan mode.
        for (mode, on, cmd) in [("acceptEdits", true, format!("cd {p}; rm src/a.txt")), ("acceptEdits", true, format!("cd {p}; mkdir x && cp src/a.txt x/")), ("acceptEdits", false, cp.clone()), ("default", true, cp.clone()), ("plan", true, cp.clone())] {
            let o = run(mode, on, &cmd);
            assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::PermissionRequest { .. })), "{mode} {on} {cmd}");
            assert!(!o.events.iter().any(|e| matches!(e, ChatEventKind::AutoAllowed { .. })));
            assert!(o.writes.is_empty());
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn codex_command_approvals_are_never_judged() {
        let d = judge_dir("codex");
        let proj = d.join("proj").canonicalize().unwrap();
        let p = proj.to_str().unwrap();
        let opts = ChatOptions { provider: Provider::Codex, cwd: p.into(), resume: None, model: None, permission_mode: Some("on-request".into()), ladder: None, context: None, account: None, fork: None, safe_commands: Some(true), effort: None, ultracode: None };
        let mut sh = judged(Box::new(codex::Codex::new(&opts)), p, true);
        let mut o = Out::default();
        sh.backend.start(&mut o);
        sh.backend.on_line(r#"{"id":1,"result":{}}"#, &mut o);
        sh.backend.on_line(r#"{"id":3,"result":{"thread":{"id":"t1"},"model":"m","approvalPolicy":"on-request","sandbox":{"type":"workspaceWrite"}}}"#, &mut o);
        let ask = |id: u64, cmd: &str| json!({"jsonrpc": "2.0", "id": id, "method": "item/commandExecution/requestApproval", "params": {"threadId": "t1", "itemId": "e", "command": cmd, "cwd": p}}).to_string();
        // Codex runs the string it sent in its own shell: nothing binds an approval to what runs, so the person decides.
        let mut o = Out::default();
        sh.backend.on_line(&ask(40, "/bin/zsh -lc 'cp src/a.txt renders/c.txt'"), &mut o);
        judge_requests(&mut sh, &mut o);
        assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::PermissionRequest { .. })));
        assert!(!o.events.iter().any(|e| matches!(e, ChatEventKind::AutoAllowed { .. })));
        assert!(o.writes.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn slash_command_parsing() {
        assert_eq!(slash_command("/model sonnet"), Some(("model", "sonnet")));
        assert_eq!(slash_command("  /compact"), Some(("compact", "")));
        assert_eq!(slash_command("/usr/bin/ls is a path"), None);
        assert_eq!(slash_command("hello"), None);
        assert_eq!(slash_command("/"), None);
    }

    #[test]
    fn uuid_is_v4_shaped() {
        let u = uuid_v4();
        assert_eq!(u.len(), 36);
        assert_eq!(&u[14..15], "4");
        assert_ne!(u, uuid_v4());
    }

    #[test]
    fn clip_and_ansi() {
        assert_eq!(clip("héllo", 2), "h…");
        assert_eq!(strip_ansi("\x1b[2mtime\x1b[0m \x1b[31mERROR\x1b[0m x"), "time ERROR x");
    }

    fn ladder_opts(provider: Provider, cwd: &str, on: bool) -> ChatOptions {
        use crate::ladder::{Ladder, Role, Tier};
        let tiers = match provider {
            Provider::Claude => vec![Tier { role: Role::Mid, model: "sonnet".into(), label: "Sonnet 4.6".into() }, Tier { role: Role::Small, model: "haiku".into(), label: "Haiku 4.5".into() }],
            Provider::Codex => vec![Tier { role: Role::Small, model: "gpt-5.6-luna".into(), label: "GPT-5.6-Luna".into() }],
            Provider::OpenCode | Provider::Antigravity => Vec::new(),
        };
        ChatOptions { provider, cwd: cwd.into(), resume: None, model: None, permission_mode: None, ladder: on.then(|| Ladder { tiers, max_parallel: 3, verify_tests: true, ..Default::default() }), context: None, account: None, fork: None, safe_commands: None, effort: None, ultracode: None }
    }

    /// OpenCode and Antigravity chats: off unless the gate is on; on, what they can't do is refused by name, and the
    /// launch builds the ACP backend but stops at the wall (never a bare `opencode acp` / `agy acp`). Nothing runs.
    #[test]
    fn acp_chats_are_gated_and_never_launch_bare() {
        for p in [Provider::OpenCode, Provider::Antigravity] {
            let o = ladder_opts(p, "/tmp", false);
            // OpenCode chats are on (APP_SPEC "Ladder 3.10") unless `COOOL_ACP_CHATS=0`; Antigravity's (3.18) unless
            // `COOOL_AGY_CHATS=0`. The switches given, never read from the
            // process environment here.
            for (acp, agy) in [(None, None), (Some("0"), None), (None, Some("0")), (None, Some("1")), (Some("0"), Some("0"))] {
                let on = p.enabled_by(acp, agy);
                assert_eq!(on, if p == Provider::Antigravity { agy != Some("0") } else { acp != Some("0") }, "{p:?} {acp:?} {agy:?}");
                if on {
                    assert_eq!(Chat::can_start_when(&o, on), Ok(()));
                } else {
                    for m in [None, Some("plan"), Some("build"), Some("default"), Some("yolo")] {
                        let fresh = ChatOptions { permission_mode: m.map(str::to_string), ..o.clone() };
                        assert_eq!(Chat::can_start_when(&fresh, on).unwrap_err().what, "starting chats in this build", "{m:?}");
                    }
                }
            }
            // Never started here: refused by the gate, or without coool's executable by the wall.
            assert!(Chat::start(1, o.clone(), "coool", &[], None).is_err());
            assert_eq!(Chat::can_start_when(&o, false), Err(Unsupported { provider: p, what: "starting chats in this build" }));
            assert_eq!(Chat::can_start_when(&o, true), Ok(()));
            let resumed = ChatOptions { resume: Some("ses_1".into()), ..o.clone() };
            assert_eq!(Chat::can_start_when(&resumed, true), Ok(()));
            let forked = ChatOptions { fork: Some(Fork::default()), ..resumed.clone() };
            assert_eq!(Chat::can_start_when(&forked, true).unwrap_err().what, "forking a conversation");
            assert_eq!(Chat::can_start_when(&ladder_opts(p, "/tmp", true), true).unwrap_err().what, "leading a Ladder");
            let keyed = ChatOptions { account: Some("k".into()), ..o.clone() };
            assert_eq!(Chat::can_start_when(&keyed, true).unwrap_err().what, "Claude Platform API keys");
            // Without coool's executable (the app gives it) nothing starts.
            let flavor = if p == Provider::OpenCode { acp::Flavor::OpenCode } else { acp::Flavor::Antigravity };
            match Chat::launch_acp(flavor, &o, &[], None) {
                Err(e) => assert_eq!(e, Unsupported { provider: p, what: "starting inside coool's wall" }),
                Ok((_, prog, args, _)) => panic!("{p:?} launched {prog} {args:?}"),
            }
        }
        // OpenCode: plan or build; anything else (a bypass among them) is refused by name before anything runs.
        let oc = ladder_opts(Provider::OpenCode, "/tmp", false);
        for m in ["default", "auto", "yolo", "bypassPermissions", "accept-edits"] {
            let o = ChatOptions { permission_mode: Some(m.into()), ..oc.clone() };
            let what = "modes other than plan and build";
            assert_eq!(Chat::can_start_when(&o, true), Err(Unsupported { provider: Provider::OpenCode, what }), "{m}");
            assert_eq!(Chat::launch_acp(acp::Flavor::OpenCode, &o, &[], Some(std::path::Path::new("/x/coool"))).err().map(|e| e.what), Some(what));
        }
        for m in ["plan", "build"] {
            assert_eq!(Chat::can_start_when(&ChatOptions { permission_mode: Some(m.into()), ..oc.clone() }, true), Ok(()));
        }
        // With coool's executable: the wrapper, read-only, the exact ACP form on the canonical folder, the password in
        // the environment only.
        let (mut b, prog, args, env) = Chat::launch_acp(acp::Flavor::OpenCode, &oc, &[], Some(std::path::Path::new("/x/coool"))).unwrap();
        assert_eq!(prog, "/x/coool");
        assert_eq!(args[..5], ["--coool-lane-wall", "read-only", "/private/tmp", "--", "opencode"]);
        assert_eq!(args[5..8], ["acp", "--cwd", "/private/tmp"]);
        assert_eq!(args[8], "--port");
        assert!(args[9].parse::<u16>().is_ok_and(|n| n >= 1024) && args.len() == 10, "{args:?}");
        let pw = &env.iter().find(|(k, _)| k == "OPENCODE_SERVER_PASSWORD").unwrap().1;
        assert!(pw.len() == 64 && !args.iter().any(|a| a.contains(pw.as_str())));
        // Its port is one of coool's chat ports (every command of every chat is denied them all), held while it lives.
        let plan_port: u16 = args[9].parse().unwrap();
        assert!(acp::walls::chat_ports().contains(&plan_port) && acp::walls::owned_ports().contains(&plan_port));
        // The read-only chat refuses build and starts in plan.
        let mut out = Out::default();
        assert!(b.set_permission_mode("build", &mut out).unwrap_err().downcast_ref::<Unsupported>().is_some_and(|u| u.what.starts_with("build mode in a chat started read-only")));
        b.set_permission_mode("plan", &mut out).unwrap();
        // A build chat (phase 2): workspace-write, the same exact form, coool's `run` server in the session's MCP
        // servers (HTTP, its token a header), never the password on the command line; it may go to plan and back.
        let ob = ChatOptions { permission_mode: Some("build".into()), ..oc.clone() };
        // Never while coool's own program sits in a folder the walls write (here, the project /private/tmp).
        let inside = std::path::PathBuf::from(format!("/private/tmp/coool-exe-check-{}", std::process::id()));
        std::fs::write(&inside, "x").unwrap();
        let refused = Chat::launch_acp(acp::Flavor::OpenCode, &ob, &[], Some(&inside)).err().map(|e| e.what);
        let _ = std::fs::remove_file(&inside);
        assert!(refused.is_some_and(|w| w.starts_with("build mode while coool's own program is inside this project")), "{refused:?}");
        let exe = std::path::Path::new("/usr/bin/true");
        let (mut b, _, args, env) = Chat::launch_acp(acp::Flavor::OpenCode, &ob, &[], Some(exe)).unwrap();
        assert_eq!(args[..5], ["--coool-lane-wall", "workspace-write", "/private/tmp", "--", "opencode"]);
        assert_eq!(args[5..9], ["acp", "--cwd", "/private/tmp", "--port"]);
        assert_eq!(args.len(), 10);
        let pw = &env.iter().find(|(k, _)| k == "OPENCODE_SERVER_PASSWORD").unwrap().1;
        assert!(!args.iter().any(|a| a.contains(pw.as_str()) || a.contains("auto") || a.contains("dangerously")));
        let mut out = Out::default();
        b.start(&mut out);
        b.on_line(r#"{"jsonrpc":"2.0","id":1,"result":{}}"#, &mut out);
        let new: serde_json::Value = serde_json::from_str(&out.writes[1]).unwrap();
        let servers = new["params"]["mcpServers"].as_array().unwrap();
        assert_eq!(servers.len(), 1);
        assert_eq!((servers[0]["type"].as_str(), servers[0]["name"].as_str()), (Some("http"), Some("coool-run")));
        assert!(servers[0]["url"].as_str().unwrap().starts_with("http://127.0.0.1:") && servers[0]["headers"][0]["value"].as_str().unwrap().starts_with("Bearer "));
        b.set_permission_mode("plan", &mut out).unwrap();
        b.set_permission_mode("build", &mut out).unwrap();
        let (build_port, run_port): (u16, u16) = (args[9].parse().unwrap(), servers[0]["url"].as_str().unwrap()["http://127.0.0.1:".len()..].trim_end_matches("/mcp").parse().unwrap());
        let owned = acp::walls::owned_ports();
        assert!(owned.contains(&plan_port) && owned.contains(&build_port) && owned.contains(&run_port), "{owned:?}");
        assert!([build_port, run_port].iter().all(|p| acp::walls::chat_ports().contains(p)) && build_port != run_port && build_port != plan_port);
        drop(b);
        let owned = acp::walls::owned_ports();
        assert!(!owned.contains(&build_port) && !owned.contains(&run_port), "{owned:?}");
        // Antigravity (APP_SPEC "Ladder 3.11"): plan or `default` (its build); never auto, accept-edits or a bypass.
        let ag = ladder_opts(Provider::Antigravity, "/tmp", false);
        for m in ["build", "auto", "accept-edits", "yolo", "bypassPermissions", "--dangerously-skip-permissions"] {
            let o = ChatOptions { permission_mode: Some(m.into()), ..ag.clone() };
            let what = "modes other than plan and default (build)";
            assert_eq!(Chat::can_start_when(&o, true), Err(Unsupported { provider: Provider::Antigravity, what }), "{m}");
            assert_eq!(Chat::launch_acp(acp::Flavor::Antigravity, &o, &[], Some(exe)).err().map(|e| e.what), Some(what), "{m}");
        }
        for m in ["plan", "default", ""] {
            assert_eq!(Chat::can_start_when(&ChatOptions { permission_mode: Some(m.into()), ..ag.clone() }, true), Ok(()), "{m}");
        }
        // coool's own Antigravity sign-in (APP_SPEC "Ladder 3.15"), in a home of the test's own: none, no chat (never the
        // person's agy login); then each chat gets a state folder of its own.
        let ahome = std::env::temp_dir().join(format!("coool-agy-home-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ahome);
        std::fs::create_dir_all(&ahome).unwrap();
        set_agy_home(None);
        assert_eq!(Chat::launch_acp(acp::Flavor::Antigravity, &ag, &[], Some(exe)).err().map(|e| e.what), Some("starting without a home folder for coool's Antigravity sign-in"));
        set_agy_home(Some(ahome.clone()));
        assert_eq!(Chat::launch_acp(acp::Flavor::Antigravity, &ag, &[], Some(exe)).err().map(|e| e.what), Some(AGY_SIGN_IN_FIRST));
        // A token in the person's own agy folder is no sign-in for coool.
        std::fs::create_dir_all(ahome.join(".gemini/antigravity-cli")).unwrap();
        std::fs::write(ahome.join(".gemini/antigravity-cli/antigravity-oauth-token"), "PERSON").unwrap();
        assert_eq!(Chat::launch_acp(acp::Flavor::Antigravity, &ag, &[], Some(exe)).err().map(|e| e.what), Some(AGY_SIGN_IN_FIRST));
        let login = crate::agyhome::own_tree(&ahome, &[crate::agyhome::LOGIN, crate::agyhome::APP_DIR]).unwrap();
        std::fs::write(login.join(crate::agyhome::TOKEN), "COOOL").unwrap();
        let chats = format!("{}/{}/{}/", ahome.display(), crate::agyhome::DIR, crate::agyhome::CHATS);
        let state_of = |args: &[String]| -> String {
            assert_eq!(args[args.len() - 2], "--gemini-dir", "{args:?}");
            let r = args.last().unwrap().clone();
            assert!(r.starts_with(&chats) && r.ends_with("/.gemini") && crate::agyhome::chat_id_ok(&r[chats.len()..r.len() - 8]), "{r}");
            r
        };
        // Plan: `agy acp` and its own state folder, behind the read-only wall; no port, no password, no environment; it
        // opens in plan and can't go to build.
        let (mut b, prog, args, env) = Chat::launch_acp(acp::Flavor::Antigravity, &ag, &[], Some(exe)).unwrap();
        let plan_state = state_of(&args);
        assert_eq!((prog.as_str(), &args[..args.len() - 2], env.is_empty()), ("/usr/bin/true", &["--coool-lane-wall", "read-only", "/private/tmp", "--", "agy", "acp"].map(String::from)[..], true));
        let mut out = Out::default();
        b.start(&mut out);
        b.on_line(r#"{"jsonrpc":"2.0","id":1,"result":{}}"#, &mut out);
        let new: serde_json::Value = serde_json::from_str(&out.writes[1]).unwrap();
        assert_eq!(new["params"]["mcpServers"], serde_json::json!([]), "a plan chat gets no run tool");
        assert!(new["params"]["_meta"]["antigravity"].get("eagerMcpServers").is_none());
        b.on_line(r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"g1","modes":{"currentModeId":"default"}}}"#, &mut out);
        let set: serde_json::Value = serde_json::from_str(out.writes.last().unwrap()).unwrap();
        assert_eq!((set["method"].as_str(), set["params"]["modeId"].as_str()), (Some("session/set_mode"), Some("plan")));
        assert!(b.set_permission_mode("default", &mut out).is_err());
        // Build (`default`): workspace-write, coool's `run` server offered and loaded as its own tool.
        let agb = ChatOptions { permission_mode: Some("default".into()), ..ag.clone() };
        let (mut b, _, args, env) = Chat::launch_acp(acp::Flavor::Antigravity, &agb, &[], Some(exe)).unwrap();
        // Its wall is told the one chat port it may reach: its own `run` server's (APP_SPEC "Ladder 3.11").
        let port: u16 = args[4].parse().unwrap();
        assert_ne!(state_of(&args), plan_state, "each chat its own state folder");
        assert_eq!((&args[..args.len() - 2], env.is_empty()), (&["--coool-lane-wall", "workspace-write", "/private/tmp", "--agy-run-port", &port.to_string(), "--", "agy", "acp"].map(|x| x.to_string())[..], true));
        assert!(acp::walls::chat_ports().contains(&port));
        let mut out = Out::default();
        b.start(&mut out);
        b.on_line(r#"{"jsonrpc":"2.0","id":1,"result":{}}"#, &mut out);
        let new: serde_json::Value = serde_json::from_str(&out.writes[1]).unwrap();
        let servers = new["params"]["mcpServers"].as_array().unwrap();
        assert_eq!((servers.len(), servers[0]["type"].as_str(), servers[0]["name"].as_str()), (1, Some("http"), Some("coool-run")));
        assert_eq!(servers[0]["url"].as_str(), Some(format!("http://127.0.0.1:{port}/mcp").as_str()));
        assert_eq!(new["params"]["_meta"]["antigravity"]["eagerMcpServers"], serde_json::json!(["coool-run"]));
        // agy opened in its `auto` (the person's default): coool puts it in `default` before anything is sent.
        b.on_line(r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"g2","modes":{"currentModeId":"auto"}}}"#, &mut out);
        let set: serde_json::Value = serde_json::from_str(out.writes.last().unwrap()).unwrap();
        assert_eq!(set["params"]["modeId"], "default");
        assert!(b.set_permission_mode("auto", &mut out).is_err() && b.set_permission_mode("accept-edits", &mut out).is_err());
        // Never while coool's own program sits in a folder the walls write.
        let inside = std::path::PathBuf::from(format!("/private/tmp/coool-exe-check-agy-{}", std::process::id()));
        std::fs::write(&inside, "x").unwrap();
        let refused = Chat::launch_acp(acp::Flavor::Antigravity, &agb, &[], Some(&inside)).err().map(|e| e.what);
        let _ = std::fs::remove_file(&inside);
        assert!(refused.is_some_and(|w| w.starts_with("build mode while coool's own program is inside this project")), "{refused:?}");
        // agy's own settings let commands run unasked, or can't be parsed: no chat, in either mode (a file of the
        // test's own; never the account's).
        let sdir = std::env::temp_dir().join(format!("coool-agy-settings-{}", std::process::id()));
        std::fs::create_dir_all(&sdir).unwrap();
        let f = sdir.join("settings.json");
        let settings_what = "starting while Antigravity's own settings let it run commands or make edits without asking (see the chat's .gemini/antigravity-cli/settings.json)";
        for (text, ok) in [(r#"{"permissions":{"allow":["command(*)"]}}"#, false), (r#"{"permissions":{"allow":["write_file(src/**)"]}}"#, false), ("{not json", false), (r#"{"permissions":{"deny":["command(*)"]},"modelProvider":"x"}"#, true)] {
            std::fs::write(&f, text).unwrap();
            set_agy_settings_path(Some(f.clone()));
            for o in [&ag, &agb] {
                let r = Chat::launch_acp(acp::Flavor::Antigravity, o, &[], Some(exe)).err().map(|e| e.what);
                assert_eq!(r, (!ok).then_some(settings_what), "{text}");
            }
        }
        set_agy_settings_path(None);
        let _ = std::fs::remove_dir_all(&sdir);
        set_agy_home(None);
        let _ = std::fs::remove_dir_all(&ahome);
        // Claude Code and Codex start as before.
        for p in [Provider::Claude, Provider::Codex] {
            assert_eq!(Chat::can_start(&ladder_opts(p, "/tmp", true)), Ok(()));
            let forked = ChatOptions { resume: Some("s".into()), fork: Some(Fork::default()), ..ladder_opts(p, "/tmp", false) };
            assert_eq!(Chat::can_start(&forked), Ok(()));
        }
    }

    /// Ladder at launch (APP_SPEC "Ladder"): on adds the CLI's own per-launch flags, off adds nothing, and nothing is
    /// written anywhere but coool's plugin root (never the person's CLI folders or the project).
    #[test]
    fn ladder_reaches_the_launch_only_when_on() {
        let tmp = std::env::temp_dir().join(format!("coool-ladder-launch-{}", std::process::id()));
        let root = tmp.join("data");
        let proj = tmp.join("proj");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&proj).unwrap();
        let p = proj.to_str().unwrap();
        let has = |a: &[String], pre: &str| a.iter().any(|x| x.starts_with(pre));

        let (_, prog, off, _) = Chat::launch(&ladder_opts(Provider::Claude, p, false), "coool", &[], Some(&root), None).unwrap();
        assert_eq!(prog, "claude");
        assert!(!has(&off, "--append-system-prompt") && !has(&off, "--plugin-dir"));
        assert!(!root.exists(), "off writes nothing");

        let (_, _, on, _) = Chat::launch(&ladder_opts(Provider::Claude, p, true), "coool", &[], Some(&root), None).unwrap();
        let policy = on.iter().find(|x| x.starts_with("--append-system-prompt=")).unwrap();
        assert!(policy.contains("  mid Sonnet 4.6 (`sonnet`)") && policy.contains("at most 3 at once"));
        let dir = on.iter().find_map(|x| x.strip_prefix("--plugin-dir=")).unwrap();
        assert!(std::path::Path::new(dir).starts_with(&root));
        // The permission flags are the same with it on: nothing loosened, no bypass turned on.
        let perm = |a: &[String]| a.iter().filter(|x| !x.starts_with("--append-system-prompt=")).filter(|x| x.contains("permission") || x.contains("dangerously") || x.contains("allowedTools")).cloned().collect::<Vec<_>>();
        assert_eq!(perm(&on), perm(&off));
        assert!(!on.iter().any(|x| x == "--dangerously-skip-permissions"));

        let (_, prog, coff, _) = Chat::launch(&ladder_opts(Provider::Codex, p, false), "coool", &[], Some(&root), None).unwrap();
        assert_eq!(prog, "codex");
        assert_eq!(coff, vec!["app-server"]);
        let (_, _, con, _) = Chat::launch(&ladder_opts(Provider::Codex, p, true), "coool", &[], Some(&root), None).unwrap();
        assert_eq!(con, vec!["app-server", "-c", "agents.max_threads=3", "-c", "agents.max_depth=2", "-c", "agents.default_subagent_model=\"gpt-5.6-luna\""]);
        assert!(!con.iter().any(|x| x.contains("approval") || x.contains("sandbox")));

        // Only the plugin under the given root was written; the project is empty.
        assert_eq!(std::fs::read_dir(&proj).unwrap().count(), 0);
        let files: Vec<_> = walk(&tmp).into_iter().filter(|f| !f.starts_with(&proj)).collect();
        assert!(files.iter().all(|f| f.starts_with(root.join("coool-ladder"))), "{files:?}");
        if let Some(home) = dirs::home_dir() {
            for d in [".claude", ".codex"] {
                for f in walk(&home.join(d).join("plugins")) {
                    assert!(!f.to_string_lossy().contains("coool-ladder"), "{f:?}");
                }
            }
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// The 3D paragraph only with the `davids` server (the app attaches it while Davids is installed).
    #[test]
    fn view3d_context_only_with_the_davids_server() {
        use crate::agent_context::AgentContext;
        let srv = |n: &str| McpServer { name: n.into(), command: "/x/coool".into(), args: vec![], env: vec![], allow_all: true, tool_timeout_sec: None };
        let mut o = ladder_opts(Provider::Claude, "/tmp", false);
        o.context = Some(AgentContext { browser: true, view3d: true, ..Default::default() });
        let file = std::path::Path::new("/private/coool-mcp/x.json");
        let prompt = |servers: &[McpServer]| {
            let (_, _, a, _) = Chat::launch(&o, "coool", servers, None, Some(file)).unwrap();
            a.into_iter().find(|x| x.starts_with("--append-system-prompt=")).unwrap_or_default()
        };
        assert!(!prompt(&[srv("coool-device")]).contains("3D panel"));
        assert!(prompt(&[srv("coool-device"), srv("davids")]).contains("3D panel"));
        assert!(!prompt(&[]).contains("3D panel"));
    }

    /// The coool context (APP_SPEC "coool context") in every combination: context on/off × Ladder on/off × the device
    /// server present/absent, for both CLIs. Claude: one `--append-system-prompt` (Ladder's policy first). Codex: the
    /// thread's `developerInstructions` after the person's own and Ladder's.
    #[test]
    fn coool_context_reaches_each_cli_only_when_on() {
        use crate::agent_context::AgentContext;
        let tmp = std::env::temp_dir().join(format!("coool-context-launch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let p = tmp.to_str().unwrap();
        let mcp = [McpServer { name: "coool-device".into(), command: "/x/coool".into(), args: vec!["--coool-device-mcp".into()], env: vec![], allow_all: true, tool_timeout_sec: Some(900) }];
        let has = AgentContext { browser: true, iphone: true, mac: false, remote: false, show: false, view3d: false, ..Default::default() };
        for ctx_on in [false, true] {
            for ladder_on in [false, true] {
                for devices in [false, true] {
                    let what = format!("context {ctx_on}, ladder {ladder_on}, devices {devices}");
                    let mut o = ladder_opts(Provider::Claude, p, ladder_on);
                    o.context = ctx_on.then(|| has.clone());
                    let servers: &[McpServer] = if devices { &mcp } else { &[] };
                    let file = std::path::Path::new("/private/coool-mcp/x.json");
                    let (_, _, a, _) = Chat::launch(&o, "coool", servers, Some(&tmp.join("data")), devices.then_some(file)).unwrap();
                    let prompts: Vec<&String> = a.iter().filter(|x| x.starts_with("--append-system-prompt=")).collect();
                    assert!(prompts.len() <= 1, "{what}: one flag at most: {prompts:?}");
                    let text = prompts.first().map(|s| s.as_str()).unwrap_or("");
                    assert_eq!(text.contains("# coool\n"), ctx_on, "{what}");
                    assert_eq!(text.contains("# Ladder"), ladder_on, "{what}");
                    assert_eq!(text.contains("Browser panel"), ctx_on && devices, "{what}");
                    assert_eq!(text.contains("iPhone simulator"), ctx_on && devices, "{what}");
                    assert!(!text.contains("Sandboxed Mac"), "{what}: no Mac on this one");
                    assert_eq!(text.contains("Jobs panel"), ctx_on && ladder_on, "{what}");
                    if ctx_on && ladder_on {
                        assert!(text.find("# Ladder").unwrap() < text.find("# coool\n").unwrap(), "{what}: policy first");
                    }
                    // Permissions are untouched by either.
                    assert!(!a.iter().any(|x| x == "--dangerously-skip-permissions"), "{what}");

                    let mut o = ladder_opts(Provider::Codex, p, ladder_on);
                    o.context = ctx_on.then(|| has.clone());
                    let (mut b, _, args, _) = Chat::launch(&o, "coool", servers, None, None).unwrap();
                    assert!(!args.iter().any(|x| x.contains("# coool\n")), "{what}: never on the command line");
                    let mut out = Out::default();
                    b.start(&mut out);
                    b.on_line(r#"{"jsonrpc":"2.0","id":1,"result":{}}"#, &mut out);
                    let sent = |out: &Out, m: &str| out.writes.iter().filter_map(|w| serde_json::from_str::<Value>(w).ok()).find(|v| v["method"] == m);
                    if let Some(read) = sent(&out, "config/read") {
                        assert!(ctx_on || ladder_on, "{what}: config/read only when coool adds instructions");
                        let id = read["id"].as_u64().unwrap();
                        b.on_line(&format!(r#"{{"jsonrpc":"2.0","id":{id},"result":{{"config":{{"developer_instructions":"Mine."}}}}}}"#), &mut out);
                    } else {
                        assert!(!ctx_on && !ladder_on, "{what}: config/read expected");
                    }
                    let start = sent(&out, "thread/start").unwrap();
                    let di = start["params"]["developerInstructions"].as_str().unwrap_or("");
                    assert_eq!(di.is_empty(), !ctx_on && !ladder_on, "{what}");
                    if !di.is_empty() {
                        assert!(di.starts_with("Mine.\n\n"), "{what}: the person's own first: {di}");
                    }
                    assert_eq!(di.contains("# coool\n"), ctx_on, "{what}");
                    assert_eq!(di.contains("Browser panel"), ctx_on && devices, "{what}");
                    assert_eq!(di.contains("justification"), ctx_on, "{what}");
                    if ctx_on && ladder_on {
                        assert!(di.find("# Ladder").unwrap() < di.find("# coool\n").unwrap(), "{what}");
                    }
                }
            }
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A restart's renewed Ladder (APP_SPEC "Ladder 3.1") replaces the one a chat had on; a chat with it off keeps it off.
    #[test]
    fn a_restart_renews_only_a_ladder_that_is_on() {
        let fresh = crate::ladder::Ladder { wall: "w".into(), ..Default::default() };
        let mut on = ladder_opts(Provider::Claude, "/tmp", true);
        assert!(on.ladder.is_some());
        renew_ladder(&mut on, Some(fresh.clone()));
        assert_eq!(on.ladder.as_ref(), Some(&fresh));
        renew_ladder(&mut on, None);
        assert_eq!(on.ladder.as_ref(), Some(&fresh), "none asked: as it was");
        let mut off = ChatOptions { ladder: None, ..on.clone() };
        renew_ladder(&mut off, Some(fresh));
        assert!(off.ladder.is_none());
    }

    /// A restart in this process: the options resume the conversation with the mode as the CLI last said, the new CLI
    /// takes over the same chat (events numbered on, `restarted` between the exit and the new start), and the earlier
    /// start's `Chat` (dropped, or stopped again) leaves the new process alone.
    #[test]
    fn a_restart_takes_over_the_same_chat() {
        let o = ChatOptions { model: Some("haiku".into()), permission_mode: Some("default".into()), ..ladder_opts(Provider::Claude, "/tmp", false) };
        let script = "echo line-up-$$; sleep 30";
        let start = |reuse: Option<&ChatHandle>| Chat::spawn_into(4, Provider::Claude, "/tmp", "/bin/sh", &["-c".to_string(), script.to_string()], &[], None, Box::new(claude::Claude::new(&o)), reuse).unwrap();
        let mut a = start(None);
        assert!(a.restart_options(None).is_err(), "no options: can't restart");
        a.opts = Some(o.clone());
        {
            let mut sh = lock(&a.shared);
            sh.session_id = Some("3f0c2d1e-0000-4000-8000-0000000000aa".into());
            sh.permission_mode = "acceptEdits".into();
        }
        a.set_model("sonnet").unwrap(); // a switch since the start: a restart starts with it
        let ro = a.restart_options(None).unwrap();
        assert_eq!((ro.resume.as_deref(), ro.model.as_deref(), ro.permission_mode.as_deref()), (Some("3f0c2d1e-0000-4000-8000-0000000000aa"), Some("sonnet"), Some("acceptEdits")));
        // CHAT_SPEC "Carrying a chat on": a fork restarted before its first message forks again from its source; once
        // it has a conversation of its own, a restart resumes that one.
        a.opts = Some(ChatOptions { resume: Some("src".into()), fork: Some(Fork::default()), ..o.clone() });
        let ro = a.restart_options(None).unwrap();
        assert_eq!((ro.resume.as_deref(), ro.fork.is_some()), (Some("src"), true));
        lock(&a.shared).push(ChatEventKind::UserMessage { id: "u".into(), text: "hi".into(), steer: false, note_id: None, attachments: vec![] });
        let ro = a.restart_options(None).unwrap();
        assert_eq!((ro.resume.as_deref(), ro.fork.is_some()), (Some("3f0c2d1e-0000-4000-8000-0000000000aa"), false));
        a.opts = Some(o.clone());
        let h = a.handle();
        let wait = |f: &dyn Fn() -> bool| {
            let t = Instant::now();
            while !f() {
                assert!(t.elapsed() < Duration::from_secs(10));
                thread::sleep(Duration::from_millis(10));
            }
        };
        let ups = |h: &ChatHandle| h.events_since(0).0.into_iter().filter_map(|e| if let ChatEventKind::Notice { text, .. } = e.kind { text.starts_with("line-up-").then_some(text) } else { None }).collect::<Vec<_>>();
        wait(&|| ups(&h).len() == 1);
        let p1 = a.pid.unwrap();
        a.stop();
        wait_exit(&h, || a.escalate_kill(Some(Duration::ZERO))).unwrap();
        let b = start(Some(&h));
        let p2 = b.pid.unwrap();
        assert!(b.is_running() && !a.is_running(), "the new start is the running one");
        a.stop(); // the old start's stop reaches nothing
        drop(a);
        wait(&|| ups(&h).len() == 2);
        assert_eq!(ups(&h), [format!("line-up-{p1}"), format!("line-up-{p2}")]);
        thread::sleep(KILL_GRACE + Duration::from_millis(300));
        assert!(b.is_running(), "dropping the earlier start didn't stop the new one");
        let (evs, _) = h.events_since(0);
        assert!(evs.windows(2).all(|w| w[1].seq == w[0].seq + 1), "numbered on");
        let at = |f: fn(&ChatEventKind) -> bool| evs.iter().position(|e| f(&e.kind)).unwrap();
        assert!(at(|k| matches!(k, ChatEventKind::Exited { .. })) < at(|k| matches!(k, ChatEventKind::Restarted)));
        drop(b);
    }

    /// The device server's token never reaches either CLI's command line (`ps` shows it to any process of this user).
    #[test]
    fn device_token_stays_off_the_command_line() {
        let mcp = [McpServer {
            name: "coool-device".into(),
            command: "/Applications/coool.app/Contents/MacOS/coool".into(),
            args: vec!["--coool-device-mcp".into()],
            env: vec![("COOOL_DEVICE_SOCKET".into(), "/tmp/s.sock".into()), ("COOOL_DEVICE_TOKEN".into(), "0123456789abcdef-token".into())],
            allow_all: true,
            tool_timeout_sec: Some(900),
        }];
        let file = std::path::Path::new("/private/coool-mcp/1-2.json");
        let (_, _, a, _) = Chat::launch(&ladder_opts(Provider::Claude, "/", false), "coool", &mcp, None, Some(file)).unwrap();
        assert!(a.iter().any(|x| x == "--mcp-config=/private/coool-mcp/1-2.json"), "{a:?}");
        let (_, _, b, _) = Chat::launch(&ladder_opts(Provider::Codex, "/", false), "coool", &mcp, None, None).unwrap();
        assert!(b.iter().any(|x| x.contains("mcp_servers.coool-device.env_vars=")), "{b:?}");
        for x in a.iter().chain(&b) {
            assert!(!x.contains("0123456789abcdef-token"), "token in argv: {x}");
        }
    }

    /// The env given to a chat reaches its process, and Claude Code's MCP config file goes when the process ends.
    #[test]
    fn chat_env_is_set_and_the_mcp_file_goes_with_the_process() {
        struct Nop;
        impl Backend for Nop {
            fn start(&mut self, _: &mut Out) {}
            fn on_line(&mut self, _: &str, _: &mut Out) {}
            fn send(&mut self, _: &str, _: &[crate::attach::Attachment], _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn interrupt(&mut self, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn set_model(&mut self, _: &str, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn set_permission_mode(&mut self, _: &str, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn respond_permission(&mut self, _: &str, _: bool, _: bool, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn on_exit(&mut self, _: &mut Out) {}
        }
        let dir = std::env::temp_dir().join(format!("coool-mcp-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("cfg.json");
        std::fs::write(&file, "{}").unwrap();
        let out = dir.join("env.txt");
        let script = format!("printf %s \"$COOOL_DEVICE_TOKEN\" > '{}'", out.display());
        let env = [("COOOL_DEVICE_TOKEN".to_string(), "tok-1".to_string())];
        let c = Chat::spawn(9, Provider::Codex, "/", "/bin/sh", &["-c".into(), script], &env, Some(file.clone()), Box::new(Nop)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while (c.is_running() || file.exists()) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!file.exists(), "the MCP config outlived the process");
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "tok-1");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn walk(d: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut out = Vec::new();
        let Ok(rd) = std::fs::read_dir(d) else { return out };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() && !p.is_symlink() {
                if out.len() < 20_000 {
                    out.extend(walk(&p));
                }
            } else {
                out.push(p);
            }
        }
        out
    }

    #[test]
    fn missing_folder_is_an_error_not_a_spawn() {
        let opts = ChatOptions { provider: Provider::Claude, cwd: "/definitely/not/here".into(), resume: None, model: None, permission_mode: None, ladder: None, context: None, account: None, fork: None, safe_commands: None, effort: None, ultracode: None };
        assert!(Chat::start(0, opts, "coool", &[], None).is_err());
    }

    /// A stand-in CLI (`/bin/sh` echoing stdin back) exercises the process
    /// plumbing without the real CLIs: writes reach stdin, lines come back
    /// through the backend, and exit is reported last.
    #[test]
    fn process_plumbing_with_a_fake_cli() {
        struct Echo;
        impl Backend for Echo {
            fn start(&mut self, o: &mut Out) {
                o.write(&serde_json::json!({"hello": 1}));
            }
            fn on_line(&mut self, line: &str, o: &mut Out) {
                o.ev(ChatEventKind::notice(NoticeLevel::Info, line));
            }
            fn send(&mut self, text: &str, _: &[crate::attach::Attachment], o: &mut Out) -> Result<()> {
                o.write(&Value::String(text.into()));
                Ok(())
            }
            fn interrupt(&mut self, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn set_model(&mut self, _: &str, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn set_permission_mode(&mut self, _: &str, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn respond_permission(&mut self, _: &str, _: bool, _: bool, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn on_exit(&mut self, _: &mut Out) {}
        }
        // `head -n 2` exits after two lines, like a CLI ending on its own.
        let mut c = Chat::spawn(7, Provider::Claude, "/", "/bin/sh", &["-c".into(), "head -n 2".into()], &[], None, Box::new(Echo)).unwrap();
        c.send("second").unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while c.is_running() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(!c.is_running());
        let (evs, seq) = c.events_since(0);
        let texts: Vec<String> = evs.iter().map(|e| serde_json::to_value(e).unwrap()["text"].as_str().unwrap_or("").to_string()).collect();
        assert_eq!(texts[..2], [r#"{"hello":1}"#.to_string(), r#""second""#.to_string()]);
        assert!(matches!(evs.last().unwrap().kind, ChatEventKind::Exited { code: Some(0) }));
        assert_eq!(seq, evs.last().unwrap().seq);
        assert!(c.events_since(seq).0.is_empty());
        let h = c.handle();
        assert_eq!(h.events_since(1).0.len(), evs.len() - 1);
        assert_eq!(h.events_since(1).0[0].seq, 2);
        // The app's replay, written straight from the log: the same JSON as the copy serialized.
        let want = serde_json::json!({"events": evs, "seq": seq});
        assert_eq!(serde_json::from_str::<Value>(&h.replay_json()).unwrap(), want);
        assert_eq!(serde_json::from_str::<Value>(&replay_json(std::iter::empty(), 0)).unwrap(), serde_json::json!({"events": [], "seq": 0}));
        assert!(!h.is_running());
        assert!(c.send("late").is_err());
        assert_eq!(c.info().id, 7);
    }

    /// A usage limit end to end in a chat (a stand-in CLI): armed by a choice, fired once by the wall-clock check
    /// through the normal send path, its echo coool's own; the state survives as events.
    #[test]
    fn limit_resume_fires_once_through_send() {
        struct Lim;
        impl Backend for Lim {
            fn start(&mut self, _: &mut Out) {}
            fn on_line(&mut self, _: &str, _: &mut Out) {}
            fn send(&mut self, text: &str, _: &[crate::attach::Attachment], o: &mut Out) -> Result<()> {
                o.write(&Value::String(text.into()));
                o.ev(ChatEventKind::UserMessage { id: "u".into(), text: text.into(), steer: false, note_id: None, attachments: vec![] });
                Ok(())
            }
            fn interrupt(&mut self, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn set_model(&mut self, _: &str, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn set_permission_mode(&mut self, _: &str, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn respond_permission(&mut self, _: &str, _: bool, _: bool, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn on_exit(&mut self, _: &mut Out) {}
        }
        let mut c = Chat::spawn(3, Provider::Codex, "/", "/bin/sh", &["-c".into(), "cat >/dev/null".into()], &[], None, Box::new(Lim)).unwrap();
        let reset = now_ms() + 3_600_000;
        lock(&c.shared).push(limit::LimitHit { window: Some("5-hour".into()), resets_ms: Some(reset), text: "You've hit your usage limit.".into(), signal: Some(limit::LimitSignal::CodexErrorInfo) }.event(Provider::Codex));
        let seq = c.info().limit.unwrap().seq;
        c.limit_action(&limit::LimitAction::Arm { limit_seq: seq, resets_ms: None, auto: false }).unwrap();
        assert!(c.limit_armed());
        let at = c.info().limit.unwrap().fire_at_ms.unwrap();
        c.limit_tick(at - 1);
        c.limit_tick(at);
        c.limit_tick(at + 1);
        let sent: Vec<_> = c.events_since(0).0.into_iter().filter(|e| matches!(&e.kind, ChatEventKind::UserMessage { text, .. } if text == limit::CONTINUE_TEXT)).collect();
        assert_eq!(sent.len(), 1, "once");
        assert_eq!(c.info().limit.unwrap().phase, limit::LimitPhase::Sent);
        assert!(c.limit_action(&limit::LimitAction::ResumeNow { limit_seq: seq }).is_err(), "already resumed");
        // The wire shape the app gets.
        let v = serde_json::to_value(&c.events_since(0).0).unwrap();
        assert!(v.as_array().unwrap().iter().any(|e| e["type"] == "limit_resume" && e["state"] == "armed" && e["limit_seq"] == seq));
        assert!(v.as_array().unwrap().iter().any(|e| e["type"] == "limit" && e["reset_source"] == "cli" && e["provider"] == "codex"));
        c.stop();
    }

    /// Claude Platform: an API-key chat's CLI gets its key from the helper on its command line, and its environment
    /// (inherited by every command it runs) holds no key and no other login: not a key or OAuth token coool itself was
    /// started with, not a Bedrock switch. The fake CLI reports only booleans and last fours.
    #[test]
    fn an_api_key_chat_gets_the_key_from_its_helper_and_no_key_in_its_env() {
        struct Lines;
        impl Backend for Lines {
            fn start(&mut self, _: &mut Out) {}
            fn on_line(&mut self, line: &str, o: &mut Out) {
                o.ev(ChatEventKind::notice(NoticeLevel::Info, line));
            }
            fn send(&mut self, _: &str, _: &[crate::attach::Attachment], _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn interrupt(&mut self, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn set_model(&mut self, _: &str, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn set_permission_mode(&mut self, _: &str, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn respond_permission(&mut self, _: &str, _: bool, _: bool, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn on_exit(&mut self, _: &mut Out) {}
        }
        // Like Claude Code: the key comes from running the `apiKeyHelper` of its `--settings=` argument ($1 here); its
        // environment (what every command it runs inherits) is reported as booleans, a key by its last four only.
        let script = r#"h=$(printf '%s' "${1:-}" | sed -n 's/^--settings=.*"apiKeyHelper":"\([^"]*\)".*/\1/p'); hk=""; [ -n "$h" ] && hk=$(sh -c "$h"); k="${ANTHROPIC_API_KEY:-}"; echo "helper=${hk#"${hk%????}"} key=${k#"${k%????}"} oauth=${CLAUDE_CODE_OAUTH_TOKEN:+set} token=${ANTHROPIC_AUTH_TOKEN:+set} bedrock=${CLAUDE_CODE_USE_BEDROCK:+set} other=${OTHER_VAR:-}""#;
        let run = |env: Vec<(String, String)>, extra: Vec<String>| {
            let mut args = vec!["-c".to_string(), script.to_string(), "sh".to_string()];
            args.extend(extra);
            let c = Chat::spawn(11, Provider::Claude, "/", "/bin/sh", &args, &env, None, Box::new(Lines)).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while c.is_running() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(20));
            }
            let (evs, _) = c.events_since(0);
            assert!(!c.launch_args().iter().any(|a| a.contains("sk-ant-api03-COOOL")));
            evs.iter().find_map(|e| if let ChatEventKind::Notice { text, .. } = &e.kind { text.starts_with("helper=").then(|| text.clone()) } else { None }).unwrap()
        };
        // coool itself started with a key of its own and other logins: none of them reach an API-key chat's CLI.
        let env = || vec![("CLAUDE_CODE_OAUTH_TOKEN".to_string(), "oauth-x".to_string()), ("ANTHROPIC_AUTH_TOKEN".into(), "t".into()), ("CLAUDE_CODE_USE_BEDROCK".into(), "1".into()), ("OTHER_VAR".into(), "kept".into()), (crate::platform::KEY_ENV.into(), "sk-ant-api03-COOOLSOWNENV".into())];
        // A stand-in helper (the real one is coool's executable) printing an invented key; the comment holds the flag.
        let helper = vec![format!("--settings={}", serde_json::json!({ "apiKeyHelper": "printf %s sk-ant-api03-TESTHELP # --coool-api-key x" }))];
        assert!(crate::platform::uses_key(&helper));
        assert_eq!(run(env(), helper), "helper=HELP key= oauth= token= bedrock= other=kept");
        assert_eq!(run(env(), vec![]), "helper= key=NENV oauth=set token=set bedrock=set other=kept", "a subscription chat's environment is left alone");
    }

    /// An API-key chat whose key is gone doesn't start (and says so without any key in the error).
    #[test]
    fn a_chat_on_a_missing_key_does_not_start() {
        if std::env::var_os("COOOL_PLATFORM_TEST_KEY").is_some() {
            return;
        }
        let opts = ChatOptions { provider: Provider::Claude, cwd: "/tmp".into(), resume: None, model: None, permission_mode: None, ladder: None, context: None, account: Some("doesnotexist000".into()), fork: None, safe_commands: None, effort: None, ultracode: None };
        let e = Chat::start(0, opts, "coool", &[], None).err().expect("no key, no start");
        assert!(format!("{e:#}").contains("Keychain"), "{e:#}");
    }

    /// coool's own permission requests (the device gate's): shown like the CLI's, answered through the same calls,
    /// the chat `waiting_permission` meanwhile even while the backend reports `working`, cancelled when the turn ends.
    #[test]
    fn outside_requests_wait_for_the_person_and_end_with_the_turn() {
        struct Nop;
        impl Backend for Nop {
            fn start(&mut self, _: &mut Out) {}
            fn on_line(&mut self, line: &str, o: &mut Out) {
                let state = if line.trim_matches('"') == "idle" { ChatState::Idle } else { ChatState::Working };
                o.ev(ChatEventKind::State { state });
            }
            fn send(&mut self, t: &str, _: &[crate::attach::Attachment], o: &mut Out) -> Result<()> {
                o.write(&Value::String(t.into()));
                Ok(())
            }
            fn interrupt(&mut self, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn set_model(&mut self, _: &str, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn set_permission_mode(&mut self, _: &str, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn respond_permission(&mut self, _: &str, _: bool, _: bool, _: &mut Out) -> Result<()> {
                bail!("not the backend's")
            }
            fn on_exit(&mut self, _: &mut Out) {}
        }
        // `cat` echoes each written line back: "working" / "idle" drive the backend's state.
        let mut c = Chat::spawn(3, Provider::Claude, "/", "/bin/cat", &[], &[], None, Box::new(Nop)).unwrap();
        let wait_state = |c: &Chat, s: ChatState| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while c.state() != s && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(c.state(), s);
        };
        c.send("working").unwrap();
        wait_state(&c, ChatState::Working);
        let h = c.handle();
        let chat_opt = RememberOption { id: "chat".into(), label: "Allow in this chat".into(), detail: String::new(), scope: RememberScope::Chat, file: None, mode: None, rules: vec![], update: String::new() };
        let (id, rx) = h.ask("Browser", "open example.com", json!({"x": 1}), vec![chat_opt]).unwrap();
        assert_eq!(c.state(), ChatState::WaitingPermission);
        let (evs, _) = c.events_since(0);
        assert!(evs.iter().any(|e| matches!(&e.kind, ChatEventKind::PermissionRequest { request_id, tool, .. } if *request_id == id && tool == "Browser")));
        // The backend saying "working" meanwhile doesn't end the wait.
        c.send("working").unwrap();
        thread::sleep(Duration::from_millis(100));
        assert_eq!(c.state(), ChatState::WaitingPermission);
        assert!(c.respond_permission_remember(&id, "project").is_err(), "an option the request didn't offer");
        c.respond_permission(&id, true, true).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), ExternalAnswer::Remember("chat".into()));
        assert_eq!(c.state(), ChatState::Working);
        assert!(c.respond_permission(&id, true, false).is_err(), "answered once; then it is the backend's (which refuses)");
        // Deny, then a request the turn's end cancels, then one withdrawn after a timeout.
        let (id2, rx2) = h.ask("Mac", "run ls", json!({}), vec![]).unwrap();
        c.respond_permission(&id2, false, false).unwrap();
        assert_eq!(rx2.recv_timeout(Duration::from_secs(1)).unwrap(), ExternalAnswer::Deny);
        let (_, rx3) = h.ask("Mac", "run ls", json!({}), vec![]).unwrap();
        c.send("idle").unwrap();
        assert!(matches!(rx3.recv_timeout(Duration::from_secs(5)).unwrap(), ExternalAnswer::Cancelled(_)));
        wait_state(&c, ChatState::Idle);
        let (id4, rx4) = h.ask("Mac", "run ls", json!({}), vec![]).unwrap();
        assert_eq!(c.state(), ChatState::WaitingPermission);
        h.withdraw(&id4, "No answer: denied");
        assert_eq!(c.state(), ChatState::Idle);
        assert!(rx4.try_recv().is_err());
        c.stop();
        let deadline = Instant::now() + Duration::from_secs(5);
        while c.is_running() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(h.ask("Mac", "x", json!({}), vec![]).is_none(), "an ended chat can't ask");
    }

    /// What the CLI says, handled as its reader does.
    fn feed(c: &Chat, line: &str) {
        let Link::Proc(w) = &c.link else { panic!() };
        let mut sh = lock(&c.shared);
        let mut o = Out::default();
        sh.backend.on_line(line, &mut o);
        apply(&mut sh, w, o);
    }

    /// The request announced last: its id, its instance and what it offers.
    fn last_ask(c: &Chat) -> (String, u64, String, Vec<RememberOption>) {
        let (evs, _) = c.events_since(0);
        evs.iter()
            .rev()
            .find_map(|e| match &e.kind {
                ChatEventKind::PermissionRequest { request_id, tool, input, remember, .. } => Some((request_id.clone(), e.seq, ask_digest(tool, input), remember.clone())),
                ChatEventKind::Question { request_id, .. } => Some((request_id.clone(), e.seq, String::new(), vec![])),
                _ => None,
            })
            .unwrap()
    }

    /// The CLI replaces a request under its id, by another or by the very same words: no answer of any kind given for
    /// the first reaches the second, which takes its own.
    #[test]
    fn an_answer_reaches_only_the_instance_it_was_given_for() {
        let o = |p| ChatOptions { provider: p, cwd: "/tmp".into(), resume: None, model: None, permission_mode: None, ladder: None, context: None, account: None, fork: None, safe_commands: None, effort: None, ultracode: None };
        let claude = |tool: &str, input: &str| format!(r#"{{"type":"control_request","request_id":"r","request":{{"subtype":"can_use_tool","tool_name":"{tool}","input":{input},"permission_suggestions":[{{"type":"addRules","rules":[{{"toolName":"Bash","ruleContent":"ls"}}],"behavior":"allow","destination":"localSettings"}}]}}}}"#);
        let codex = |method: &str, p: &str| format!(r#"{{"jsonrpc":"2.0","id":0,"method":"{method}","params":{p}}}"#);
        let claude_q = claude("AskUserQuestion", r#"{"questions":[{"question":"Which?","header":"W","options":[{"label":"A"},{"label":"B"}]}]}"#);
        let codex_q = codex("item/tool/requestUserInput", r#"{"questions":[{"id":"q","header":"W","question":"Which?","options":[{"label":"A"},{"label":"B"}]}]}"#);
        for (provider, perm, question) in [
            (Provider::Claude, claude("Bash", r#"{"command":"ls"}"#), claude_q),
            (Provider::Codex, codex("item/commandExecution/requestApproval", r#"{"command":"ls","proposedExecpolicyAmendment":["ls"]}"#), codex_q),
        ] {
            let b: Box<dyn Backend> = if provider == Provider::Claude { Box::new(claude::Claude::new(&o(provider))) } else { Box::new(codex::Codex::new(&o(provider))) };
            let mut c = Chat::spawn(5, provider, "/tmp", "/bin/sh", &["-c".into(), "sleep 30".into()], &[], None, b).unwrap();
            let picks = PendingAnswer::Answers(vec![vec!["A".into()]]);
            let mut kinds = vec![(&question, picks), (&question, PendingAnswer::Deny), (&perm, PendingAnswer::Allow), (&perm, PendingAnswer::Deny)];
            feed(&c, &perm);
            let (_, _, ask, options) = last_ask(&c);
            kinds.push((&perm, PendingAnswer::Remember { ask, option: options.last().unwrap().clone() }));
            for (line, a) in kinds {
                feed(&c, line);
                let (id, first, ..) = last_ask(&c);
                feed(&c, line);
                let (same, second, ..) = last_ask(&c);
                assert!(id == same && first != second);
                let e = c.answer_pending(&id, first, &a).unwrap_err();
                assert!(e.to_string().contains("changed"), "{provider:?} {a:?}: {e:#}");
                assert_eq!(c.state(), ChatState::WaitingPermission, "it still waits for its own answer");
                c.answer_pending(&id, second, &a).unwrap_or_else(|e| panic!("{provider:?} {a:?}: {e:#}"));
                assert!(c.answer_pending(&id, second, &a).is_err(), "once");
            }
            // coool's own request.
            let (id, rx) = c.handle().ask("Mac", "run ls", json!({}), vec![]).unwrap();
            let (_, at, ..) = last_ask(&c);
            assert!(c.answer_pending(&id, at - 1, &PendingAnswer::Allow).is_err() && rx.try_recv().is_err());
            c.answer_pending(&id, at, &PendingAnswer::Allow).unwrap();
            assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), ExternalAnswer::Allow);
            c.stop();
        }
    }

    #[test]
    fn stop_terminates_the_process_group() {
        struct Nop;
        impl Backend for Nop {
            fn start(&mut self, _: &mut Out) {}
            fn on_line(&mut self, _: &str, _: &mut Out) {}
            fn send(&mut self, _: &str, _: &[crate::attach::Attachment], _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn interrupt(&mut self, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn set_model(&mut self, _: &str, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn set_permission_mode(&mut self, _: &str, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn respond_permission(&mut self, _: &str, _: bool, _: bool, _: &mut Out) -> Result<()> {
                Ok(())
            }
            fn on_exit(&mut self, _: &mut Out) {}
        }
        // Ignores stdin EOF; only a signal ends it.
        let mut c = Chat::spawn(0, Provider::Codex, "/", "/bin/sh", &["-c".into(), "sleep 30 & wait".into()], &[], None, Box::new(Nop)).unwrap();
        thread::sleep(Duration::from_millis(100));
        c.stop();
        let deadline = Instant::now() + Duration::from_secs(5);
        while c.is_running() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(!c.is_running(), "SIGTERM to the group should end sh and its sleep");
    }
}
