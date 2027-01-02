//! Claude Code over `claude -p --input-format stream-json --output-format stream-json`.
//!
//! Observed protocol (Claude Code 2.1.x):
//! - stdin: `{"type":"user","message":{"role":"user","content":"..."}}` per turn, and
//!   `{"type":"control_request","request_id","request":{"subtype": "initialize" |
//!   "interrupt" | "set_model" | "set_permission_mode" | "get_context_usage"}}`.
//!   Every user line carries a `uuid`; the CLI reports its fate with
//!   `command_lifecycle` (`queued` -> `started` -> `completed` | `cancelled` |
//!   `discarded` | `refused`). A line sent while a turn runs is queued by the
//!   CLI and taken into that same turn after the next tool result (no `result`
//!   of its own; the turn's `result.user_message_uuids` lists it); one still
//!   queued when the turn ends starts a turn of its own right after. A queued
//!   line can be withdrawn with `control_request` `cancel_async_message`.
//! - stdout: `control_response` to those, `system` (`init` per turn, `status`, ...),
//!   `stream_event` (raw API stream, only for the main thread), complete
//!   `assistant` messages (one per content block, subagents' carry
//!   `parent_tool_use_id`), `user` (tool results) and one `result` per turn.
//! - Permissions: only with `--permission-prompt-tool stdio` does the CLI ask the
//!   host; it sends `control_request` `can_use_tool` and waits for a
//!   `control_response` with `{"behavior":"allow"|"deny", ...}`. Without the flag
//!   it silently denies anything that would prompt.
//! - Slash commands typed as text run locally and answer with a `<synthetic>`
//!   assistant message; TUI-only ones answer "/x isn't available in this
//!   environment", and `system/init.terminal_slash_commands` lists the rest that
//!   need the TUI.

use super::*;
use crate::util::tool_summary;
use std::collections::HashMap;

/// Commands that need the TUI even though the CLI lists them, until the first
/// `system/init` reports the real list.
const TERMINAL_COMMANDS_FALLBACK: &[&str] = &["doctor", "color", "focus", "reload-plugins"];

enum Pending {
    Init,
    Context,
    SetModel(String),
    SetMode(String),
    /// Reads the effort the CLI runs at. Best effort: an older CLI can't say.
    Effort,
    SetEffort,
    Interrupt,
    /// The interrupt for a `now` steering note.
    SteerCut,
    /// `cancel_async_message` for a note; `true` when the person asked.
    CancelNote(String, bool),
}

/// An interrupt sent for `now` notes. They go out as soon as the CLI answered it (with `priority: "now"`, so they
/// run before anything else the CLI has queued, such as a finished background task's notification), and the cut
/// turn's `result` says whether anything was cut.
#[derive(Default)]
struct Cut {
    acked: bool,
    /// The held notes were written.
    written: bool,
    /// The cut turn's `result` arrived: `Some(ok)`; `ok` means it ended on its own just before the interrupt.
    ended: Option<bool>,
    /// The main-thread step running when the interrupt went out.
    step: Option<String>,
}

/// One entry of the CLI's task list (`TaskCreate` / `TaskUpdate`).
#[derive(Clone)]
struct Task {
    id: String,
    subject: String,
    active_form: Option<String>,
    status: String,
}

struct Perm {
    tool: String,
    input: Value,
    /// Remember options with the `updatedPermissions` each one sends.
    remember: Vec<(RememberOption, Value)>,
    /// An `AskUserQuestion` call, answered with `respond_question`.
    question: bool,
}

/// Human names of Claude Code's permission modes.
pub(crate) fn mode_label(mode: &str) -> String {
    match mode {
        "default" => "Ask".into(),
        "acceptEdits" => "Accept edits".into(),
        "plan" => "Plan".into(),
        "bypassPermissions" => "Bypass".into(),
        "dontAsk" => "Don't ask".into(),
        "auto" => "Auto".into(),
        m => m.to_string(),
    }
}

/// `Tool(content)` rule -> plain words ("`npm test` commands", "reading /etc").
fn rule_phrase(tool: &str, content: Option<&str>) -> String {
    let Some(c) = content.filter(|c| !c.is_empty()) else { return format!("every {tool} call") };
    // `//abs`, `~/home` and `/relative-to-settings` path patterns.
    let path = |p: &str| {
        let p = p.strip_suffix("/**").or_else(|| p.strip_suffix("**")).unwrap_or(p);
        let p = if let Some(abs) = p.strip_prefix("//") { format!("/{abs}") } else { p.to_string() };
        if p.is_empty() { "/".to_string() } else { p }
    };
    match tool {
        "Bash" => {
            let prefix = c.strip_suffix(" *").or_else(|| c.strip_suffix(":*")).or_else(|| c.strip_suffix('*').map(str::trim_end));
            match prefix {
                Some(p) => format!("`{p}` commands"),
                None => format!("`{c}`"),
            }
        }
        "Read" | "Glob" | "Grep" => format!("reading {}", path(c)),
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => format!("editing {}", path(c)),
        "WebFetch" => format!("fetching from {}", c.strip_prefix("domain:").unwrap_or(c)),
        _ => format!("{tool}({c})"),
    }
}

/// Settings file a destination writes to, with how far it reaches.
fn destination(dest: &str) -> (RememberScope, Option<&'static str>) {
    match dest {
        "localSettings" => (RememberScope::Project, Some(".claude/settings.local.json")),
        "projectSettings" => (RememberScope::Project, Some(".claude/settings.json")),
        "userSettings" => (RememberScope::User, Some("~/.claude/settings.json")),
        // `session`, `cliArg`: this process only.
        _ => (RememberScope::Chat, None),
    }
}

/// The CLI's `permission_suggestions` -> remember options: one per
/// destination (entries for one destination are applied together, as the
/// CLI's own prompt does), and a this-chat-only twin before any persistent
/// rule, so remembering never has to mean writing a settings file.
fn remember_options(suggestions: &Value, cwd: &str) -> Vec<(RememberOption, Value)> {
    let mut groups: Vec<(String, Vec<Value>)> = Vec::new();
    for s in suggestions.as_array().into_iter().flatten() {
        let ok = match s["type"].as_str() {
            Some("addRules") | Some("replaceRules") => s["behavior"] == "allow" && s["rules"].as_array().is_some_and(|r| !r.is_empty()),
            Some("setMode") => s["mode"].is_string(),
            Some("addDirectories") => s["directories"].as_array().is_some_and(|d| !d.is_empty()),
            _ => false,
        };
        if !ok {
            continue;
        }
        let dest = s["destination"].as_str().unwrap_or("session").to_string();
        match groups.iter_mut().find(|g| g.0 == dest) {
            Some(g) => g.1.push(s.clone()),
            None => groups.push((dest, vec![s.clone()])),
        }
    }
    let mut out: Vec<(RememberOption, Value)> = Vec::new();
    let add = |dest: &str, entries: &[Value], out: &mut Vec<(RememberOption, Value)>| {
        let (scope, file) = destination(dest);
        let mut phrases: Vec<String> = Vec::new();
        let mut rules: Vec<String> = Vec::new();
        let mut mode = None;
        // Takes away what was allowed there before, too.
        let replaces = entries.iter().any(|e| e["type"] == "replaceRules");
        for e in entries {
            match e["type"].as_str() {
                Some("setMode") => mode = e["mode"].as_str().map(str::to_string),
                Some("addDirectories") => {
                    // The chat's own folder (often its realpath, /private/tmp for /tmp) reads as "this folder".
                    let norm = |p: &str| p.trim_end_matches('/').trim_start_matches("/private").to_string();
                    let d: Vec<String> = names(&e["directories"]).iter().map(|d| if norm(d) == norm(cwd) { "this folder".to_string() } else { crate::util::home_short(d) }).collect();
                    phrases.push(format!("working in {}", d.join(", ")));
                }
                _ => {
                    for r in e["rules"].as_array().into_iter().flatten() {
                        let tool = r["toolName"].as_str().unwrap_or("tool");
                        let content = r["ruleContent"].as_str();
                        phrases.push(rule_phrase(tool, content));
                        rules.push(match content {
                            Some(c) if !c.is_empty() => format!("{tool}({c})"),
                            _ => tool.to_string(),
                        });
                    }
                }
            }
        }
        let where_ = match (scope, dest) {
            (RememberScope::Chat, _) => "in this chat",
            (RememberScope::User, _) => "in every project",
            _ => "in this project",
        };
        let saved = file.map(|f| match scope {
            RememberScope::User => format!("Saved to {f}: applies to every future session in any folder, including ones outside coool."),
            _ => format!("Saved to {f} in this folder: applies to future sessions here too, including ones outside coool."),
        });
        let only = if replaces { "only " } else { "" };
        let (label, mut detail) = match (&mode, phrases.is_empty()) {
            // A mode switch (alone, or bundled with rules/folders) is named by the mode: it's the bigger change.
            (Some(m), _) if scope == RememberScope::Chat => {
                let label = match m.as_str() {
                    "acceptEdits" => "Allow all edits in this chat".to_string(),
                    "bypassPermissions" => "Allow everything in this chat".to_string(),
                    m => format!("Switch this chat to {}", mode_label(m)),
                };
                let what = if m == "acceptEdits" { ": later file edits, and file commands such as mkdir, mv or rm, run without asking" } else { "" };
                let also = if phrases.is_empty() { String::new() } else { format!(" Also allows {}.", phrases.join(" and ")) };
                (label, format!("Switches this chat to {} mode{what}.{also} Nothing is saved.", mode_label(m)))
            }
            (Some(m), true) => (format!("Always start in {} mode {where_}", mode_label(m)), saved.clone().unwrap_or_default()),
            _ => {
                let verb = if scope == RememberScope::Chat { "Allow" } else { "Always allow" };
                let also = mode.as_deref().map(|m| format!("Also switches to {} mode. ", mode_label(m))).unwrap_or_default();
                let detail = saved.clone().unwrap_or_else(|| "For this chat only; nothing is saved.".to_string());
                (format!("{verb} {only}{} {where_}", phrases.join(" and ")), format!("{also}{detail}"))
            }
        };
        if replaces {
            detail = format!("Replaces every rule already allowed there. {detail}");
        }
        let updated: Vec<Value> = entries
            .iter()
            .map(|e| {
                let mut e = e.clone();
                e["destination"] = json!(dest);
                e
            })
            .collect();
        let updated = Value::Array(updated);
        let option = RememberOption { id: out.len().to_string(), label, detail, scope, file: file.map(str::to_string), mode, rules, update: ask_digest("update", &updated) };
        if !out.iter().any(|(o, _)| o.label == option.label) {
            out.push((option, updated));
        }
    };
    let persistent = |d: &str| destination(d).0 != RememberScope::Chat;
    for (dest, entries) in groups.iter().filter(|g| !persistent(&g.0)) {
        add(dest, entries, &mut out);
    }
    for (_, entries) in groups.iter().filter(|g| persistent(&g.0)) {
        // Rules and directories can live in the session instead; a saved mode can't.
        let twin: Vec<Value> = entries.iter().filter(|e| e["type"] != "setMode").cloned().collect();
        if !twin.is_empty() {
            add("session", &twin, &mut out);
        }
    }
    for (dest, entries) in groups.iter().filter(|g| persistent(&g.0)) {
        add(dest, entries, &mut out);
    }
    // Narrowest first: this-chat rules before a this-chat mode switch, then saved rules.
    out.sort_by_key(|(o, _)| (o.persistent(), o.mode.is_some()));
    for (i, (o, _)) in out.iter_mut().enumerate() {
        o.id = i.to_string();
    }
    out
}

/// What the CLI said about a command in the `initialize` answer.
#[derive(Clone)]
struct RawCommand {
    name: String,
    description: String,
    argument_hint: String,
    aliases: Vec<String>,
}

/// Skills and TUI-only commands from the last `system/init` of any chat in
/// this process, so a new chat tags its commands right before its first turn.
static KNOWN_KINDS: std::sync::Mutex<Option<(Vec<String>, Vec<String>)>> = std::sync::Mutex::new(None);

pub(crate) struct Claude {
    /// Claude Platform: this chat runs on an API key (its rate limits aren't the subscription's; its turns cost).
    api_key: bool,
    /// `total_cost_usd` of the CLI's latest result (cumulative for the process), for each turn's own cost.
    cost_seen: f64,
    session_id: String,
    resume: Option<String>,
    /// CHAT_SPEC "Carrying a chat on": `resume` is the source of a fork (`--fork-session`), not this chat's own.
    fork: Option<Fork>,
    /// The uuid of the turn's latest main-thread assistant message: where the turn can be forked from.
    fork_point: Option<String>,
    /// A rewind (APP_SPEC "Checkpoints and rewind"): resume only up to this message (`--resume-session-at`).
    resume_at: Option<String>,
    cwd: String,
    model: String,
    permission_mode: String,
    commands: Vec<SlashCommand>,
    raw_commands: Vec<RawCommand>,
    terminal_commands: Vec<String>,
    skills: Vec<String>,
    /// CHAT_SPEC "Effort": each model's levels, by its value and its resolved id.
    efforts: HashMap<String, Vec<String>>,
    last_effort: Option<ChatEventKind>,
    next_effort: u64,
    start_effort: (Option<String>, Option<bool>),
    /// `/effort …` was typed: what it did is read when its turn ends.
    effort_typed: bool,
    /// Ultracode as last picked or read: a level set without it switches it off in the CLI.
    ultracode: bool,
    last_commands: Option<Vec<CommandInfo>>,
    models: Vec<ModelOption>,
    agents: Vec<String>,
    /// Context window per model, from `result.modelUsage`; else from get_context_usage.
    windows: HashMap<String, u64>,
    context_max: Option<u64>,
    last_ready: Option<ChatEventKind>,
    /// The first `ready` waits for both startup answers, so it comes out complete.
    init_done: bool,
    context_done: bool,
    next_req: u64,
    pending: HashMap<String, Pending>,
    perms: HashMap<String, Perm>,
    /// Streamed message id and model, main thread only (subagents don't stream).
    stream_msg: Option<(String, String)>,
    /// Text blocks seen per message, in deltas and in final messages; the n-th
    /// block of a message gets the same id in both.
    stream_blocks: HashMap<String, u32>,
    final_blocks: HashMap<String, u32>,
    totals: Tokens,
    /// Output estimate for the response now streaming.
    live: LiveOutput,
    /// The `design_apply` calls the model is writing now.
    drafts: Vec<Draft>,
    /// Sub-agents that work on their own (see [`Self::on_task`]): the call that launched each, by the CLI's task id.
    agent_calls: HashMap<String, String>,
    /// The ones at work now (task ids), and the calls last sent for them.
    agents_at_work: Vec<String>,
    agents_sent: Vec<String>,
    /// Last reported subagent totals, by launching tool id.
    agent_totals: HashMap<String, u64>,
    user_n: u64,
    /// uuids of user lines written and not yet answered (by a `result` or a
    /// terminal `command_lifecycle`): the chat is working while any is left.
    cmds: Vec<String>,
    interrupted: bool,
    /// A turn is running (`command_lifecycle` `started` seen, or a turn the CLI started itself; no `result` yet).
    turn_live: bool,
    /// The CLI reports `command_lifecycle` frames (then `cmds` is kept by them and the results' uuid lists alone).
    lifecycle: bool,
    /// A turn the CLI started on its own is running: one for a background task's (a `run_in_background` command's,
    /// a background subagent's) notification, after the turn that started it ended. No user line of ours is in it.
    auto_turn: bool,
    /// Main-thread tool calls without their result, oldest first.
    open_tools: Vec<String>,
    /// The main-thread tool whose result came last this turn.
    last_tool_end: Option<String>,
    notes: Notes,
    cut: Option<Cut>,
    /// `interrupt()` (Stop) was called: notes held for this turn end unused.
    stopping: bool,
    /// The task list as `TaskCreate` / `TaskUpdate` left it.
    tasks: Vec<Task>,
    /// Task tool calls waiting for their result: tool_use id -> (name, input).
    task_calls: HashMap<String, (String, Value)>,
    /// `Artifact` publish calls waiting for their result, by tool id (their input).
    artifact_calls: HashMap<String, Value>,
    /// Last error shown this turn, so the turn's `result` doesn't repeat it.
    last_error: Option<String>,
    /// The CLI said `status: compacting` and hasn't moved on yet.
    compacting: bool,
    /// Prompts written before the CLI answered `initialize`: (`user_message` id, text). Reported as not sent when
    /// the session never opens.
    early: Vec<(String, String)>,
    /// The session could not be opened (a failed `--resume`): the chat is over and takes no more messages.
    open_failed: bool,
    /// This turn's usage limit as far as the CLI said (a refusing `rate_limit_event` comes before the error message
    /// and the failed `result`), and whether its `limit` event went out (one per turn).
    limit: Option<limit::LimitHit>,
    limit_shown: bool,
}

/// Ladder's playbook skill (from coool's own plugin): loaded by the lead, never offered in the composer.
fn is_ladder_skill(name: &str) -> bool {
    name.strip_prefix(&crate::ladder::plugin_name()).is_some_and(|r| r.starts_with(':'))
}

/// `--mcp-config=<file>` (the `=` form: the flag takes several values and would swallow what follows) and, for servers
/// whose tools are pre-approved, `--allowedTools=mcp__<name>`. The servers themselves are in `config`
/// ([`write_mcp_config`]), never on the command line: their env carries the chat's device token, and any process of
/// this user can read another's arguments (`ps`).
pub(crate) fn mcp_args(servers: &[super::McpServer], config: &std::path::Path) -> Vec<String> {
    if servers.is_empty() {
        return Vec::new();
    }
    let mut a = vec![format!("--mcp-config={}", config.display())];
    let allowed: Vec<String> = servers.iter().filter(|s| s.allow_all).map(|s| format!("mcp__{}", s.name)).collect();
    if !allowed.is_empty() {
        a.push(format!("--allowedTools={}", allowed.join(",")));
    }
    a
}

fn mcp_config(servers: &[super::McpServer]) -> Value {
    let mut map = serde_json::Map::new();
    for s in servers {
        let env: serde_json::Map<String, Value> = s.env.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect();
        map.insert(s.name.clone(), json!({ "type": "stdio", "command": s.command, "args": s.args, "env": env }));
    }
    json!({ "mcpServers": map })
}

/// Where chat `chat`'s MCP config goes: `<per-user temp folder>/coool-mcp/<coool's pid>-<chat>.json`. The folder is
/// made 0700 (and refused if it is anyone else's or open to others), so only this user can read the file. Files of
/// coool processes that are gone are cleared on the way.
pub(crate) fn mcp_config_path(chat: usize) -> anyhow::Result<std::path::PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let dir = std::env::temp_dir().join("coool-mcp");
    match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e).context("make the MCP config folder"),
    }
    let m = std::fs::symlink_metadata(&dir)?;
    // SAFETY: getuid has no preconditions.
    if !m.file_type().is_dir() || m.uid() != unsafe { libc::getuid() } || m.permissions().mode() & 0o077 != 0 {
        anyhow::bail!("{} isn't a private folder of this user", dir.display());
    }
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let pid = n.split('-').next().and_then(|p| p.parse::<i32>().ok());
            // SAFETY: signal 0 only checks whether the process exists.
            if let Some(pid) = pid
                && pid != std::process::id() as i32
                && unsafe { libc::kill(pid, 0) } != 0
            {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    Ok(dir.join(format!("{}-{chat}.json", std::process::id())))
}

/// Writes the servers to `path`, readable by this user only (0600, created fresh: never through a link left there).
pub(crate) fn write_mcp_config(path: &std::path::Path, servers: &[super::McpServer]) -> anyhow::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let _ = std::fs::remove_file(path);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path).with_context(|| format!("write {}", path.display()))?;
    f.write_all(mcp_config(servers).to_string().as_bytes())?;
    Ok(())
}

/// The flag that lets a chat started in another mode be switched to Bypass later.
const BYPASS_SWITCH: &str = "--allow-dangerously-skip-permissions";

/// Whether `claude --help` lists [`BYPASS_SWITCH`] as an option of its own.
fn help_has_bypass_switch(help: &str) -> bool {
    help.lines().any(|l| l.trim_start().starts_with(BYPASS_SWITCH))
}

/// Whether the installed Claude Code knows [`BYPASS_SWITCH`]: asked once per run (`claude --help`, a couple of
/// seconds at most). When it can't be asked, the flag is left out: a chat that starts beats a menu item that works.
pub fn bypass_switchable() -> bool {
    static KNOWN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *KNOWN.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let out = std::process::Command::new(crate::model::Provider::Claude.binary()).arg("--help").stdin(std::process::Stdio::null()).output();
            let _ = tx.send(out.ok().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()));
        });
        matches!(rx.recv_timeout(std::time::Duration::from_secs(5)), Ok(Some(h)) if help_has_bypass_switch(&h))
    })
}

/// Rewinds waiting for their restart: session id -> the message to resume at. Taken once, by the next start that
/// resumes that session in this process, so a later restart resumes the conversation whole again.
static RESUME_AT: std::sync::Mutex<Option<HashMap<String, String>>> = std::sync::Mutex::new(None);

/// The next start of `session` in this process resumes it only up to `message` (a rewind).
pub fn resume_at_once(session: &str, message: &str) {
    RESUME_AT.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(session.to_string(), message.to_string());
}

pub(super) fn take_resume_at(session: &str) -> Option<String> {
    RESUME_AT.lock().unwrap_or_else(|e| e.into_inner()).as_mut()?.remove(session)
}

impl Claude {
    pub fn new(opts: &ChatOptions) -> Self {
        let (skills, terminal) = KNOWN_KINDS
            .lock()
            .ok()
            .and_then(|k| k.clone())
            .unwrap_or_else(|| (Vec::new(), TERMINAL_COMMANDS_FALLBACK.iter().map(|s| s.to_string()).collect()));
        Self {
            api_key: opts.account.is_some(),
            cost_seen: 0.0,
            // A fork gets a conversation of its own, pinned up front like a new chat's.
            session_id: opts.resume.clone().filter(|_| opts.fork.is_none()).unwrap_or_else(uuid_v4),
            resume_at: opts.resume.as_deref().and_then(take_resume_at),
            resume: opts.resume.clone(),
            fork: opts.fork.clone().filter(|_| opts.resume.is_some()),
            fork_point: None,
            cwd: opts.cwd.clone(),
            model: opts.model.clone().unwrap_or_default(),
            permission_mode: opts.permission_mode.clone().unwrap_or_else(|| "default".into()),
            commands: Vec::new(),
            raw_commands: Vec::new(),
            terminal_commands: terminal,
            skills,
            efforts: HashMap::new(),
            last_effort: None,
            next_effort: 0,
            start_effort: (opts.effort.clone(), opts.ultracode),
            effort_typed: false,
            ultracode: opts.ultracode == Some(true),
            last_commands: None,
            models: Vec::new(),
            agents: Vec::new(),
            windows: HashMap::new(),
            context_max: None,
            last_ready: None,
            init_done: false,
            context_done: false,
            next_req: 0,
            pending: HashMap::new(),
            perms: HashMap::new(),
            stream_msg: None,
            stream_blocks: HashMap::new(),
            final_blocks: HashMap::new(),
            totals: Tokens::default(),
            live: LiveOutput::default(),
            drafts: Vec::new(),
            agent_calls: HashMap::new(),
            agents_at_work: Vec::new(),
            agents_sent: Vec::new(),
            agent_totals: HashMap::new(),
            user_n: 0,
            cmds: Vec::new(),
            interrupted: false,
            turn_live: false,
            lifecycle: false,
            auto_turn: false,
            open_tools: Vec::new(),
            last_tool_end: None,
            notes: Notes::default(),
            cut: None,
            stopping: false,
            tasks: Vec::new(),
            task_calls: HashMap::new(),
            artifact_calls: HashMap::new(),
            last_error: None,
            compacting: false,
            early: Vec::new(),
            open_failed: false,
            limit: None,
            limit_shown: false,
        }
    }

    pub fn args(&self) -> Vec<String> {
        self.args_for(bypass_switchable())
    }

    /// The launch arguments. `allow_bypass`: whether the installed CLI knows `--allow-dangerously-skip-permissions`
    /// ([`bypass_switchable`]); a CLI that doesn't would refuse to start if it were passed.
    pub fn args_for(&self, allow_bypass: bool) -> Vec<String> {
        let mut a: Vec<String> = [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            // Subagents' text (not just their tool calls), tagged with parent_tool_use_id.
            "--forward-subagent-text",
            "--permission-prompt-tool",
            "stdio",
            // Bypass stays something the person can switch to later (the mode menu, "Allow everything in this chat");
            // without this the CLI refuses `set_permission_mode` to bypassPermissions in a chat started in any other
            // mode ("the session was not launched with --dangerously-skip-permissions"). It turns nothing on by itself.
            // Passed only when the installed CLI knows it (below).
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        if allow_bypass {
            a.push(BYPASS_SWITCH.to_string());
        }
        match &self.resume {
            // A fork (Claude Code 2.1.341 `--help`: "--fork-session  When resuming, create a new session ID instead of
            // reusing the original"; `--session-id` with `--resume` "also needs --fork-session"). `--resume-session-at
            // <message id>` (the Agent SDK's `resumeSessionAt`, not listed in `--help`) keeps the conversation only
            // through that assistant message.
            Some(id) if self.fork.is_some() => {
                a.extend(["--resume".into(), id.clone(), "--fork-session".into(), "--session-id".into(), self.session_id.clone()]);
                if let Some(at) = self.fork.as_ref().and_then(|f| f.at.clone()) {
                    a.extend(["--resume-session-at".into(), at]);
                }
            }
            Some(id) => {
                a.extend(["--resume".into(), id.clone()]);
                // A rewind: Claude Code's (hidden) truncating resume. The conversation goes on from this message, the
                // turns after it are dropped (print mode only, which this is).
                if let Some(at) = &self.resume_at {
                    a.extend(["--resume-session-at".into(), at.clone()]);
                }
            }
            // Chosen up front so the hub can link the transcript before the first turn.
            None => a.extend(["--session-id".into(), self.session_id.clone()]),
        }
        if !self.model.is_empty() {
            a.extend(["--model".into(), self.model.clone()]);
        }
        if let Some(m) = Some(&self.permission_mode).filter(|m| m.as_str() != "default") {
            a.extend(["--permission-mode".into(), m.clone()]);
        }
        a
    }

    fn request(&mut self, req: Value, kind: Pending, o: &mut Out) {
        self.next_req += 1;
        let id = format!("coool-{}", self.next_req);
        o.write(&json!({"type": "control_request", "request_id": id, "request": req}));
        self.pending.insert(id, kind);
    }

    /// CHAT_SPEC "Effort": its own id series, so the other requests' ids stay as they were.
    fn effort_request(&mut self, req: Value, kind: Pending, o: &mut Out) {
        self.next_effort += 1;
        let id = format!("coool-effort-{}", self.next_effort);
        o.write(&json!({"type": "control_request", "request_id": id, "request": req}));
        self.pending.insert(id, kind);
    }

    /// What the CLI really runs at (its own rules: a per-model setting, a cap, an environment variable).
    fn ask_effort(&mut self, o: &mut Out) {
        // Only a CLI that lists levels has the request.
        if self.efforts.values().any(|l| !l.is_empty()) {
            self.effort_request(json!({"subtype": "get_settings"}), Pending::Effort, o);
        }
    }

    fn context_window(&self) -> Option<u64> {
        self.windows.get(&self.model).copied().or(self.context_max)
    }

    /// (Re-)announce `ready` when anything in it changed.
    fn ready(&mut self, o: &mut Out) {
        if !(self.init_done && self.context_done) {
            return;
        }
        let r = ChatEventKind::Ready {
            session_id: self.session_id.clone(),
            model: self.model.clone(),
            cwd: self.cwd.clone(),
            permission_mode: self.permission_mode.clone(),
            slash_commands: self.commands.clone(),
            models: self.models.clone(),
            agents: self.agents.clone(),
            context_window: self.context_window(),
            read_only: false,
        };
        let first = self.last_ready.is_none();
        if self.last_ready.as_ref() != Some(&r) {
            self.last_ready = Some(r.clone());
            o.ev(r);
        }
        if first && let Some(e) = self.last_effort.clone() {
            o.ev(e);
        }
        // Right after `ready` (which stays the first event of a chat).
        let cmds = self.command_infos();
        if self.last_commands.as_ref() != Some(&cmds) {
            self.last_commands = Some(cmds.clone());
            o.ev(ChatEventKind::Commands { commands: cmds });
        }
    }

    /// Every command the CLI listed, tagged by where it runs.
    fn command_infos(&self) -> Vec<CommandInfo> {
        let known = |list: &[String], c: &RawCommand| list.iter().any(|n| *n == c.name || c.aliases.contains(n));
        self.raw_commands
            .iter()
            .map(|c| {
                let kind = if known(&self.terminal_commands, c) {
                    CommandKind::Terminal
                } else if known(&self.skills, c) || c.name.contains(':') || c.aliases.iter().any(|a| a.contains(':')) {
                    // `plugin:skill` names are always skills, even before `system/init` lists them.
                    CommandKind::Skill
                } else {
                    CommandKind::Command
                };
                CommandInfo { name: c.name.clone(), description: c.description.clone(), argument_hint: c.argument_hint.clone(), aliases: c.aliases.clone(), kind }
            })
            .collect()
    }

    fn working_or_idle(&self) -> ChatState {
        if !self.perms.is_empty() {
            ChatState::WaitingPermission
        } else if self.busy() {
            ChatState::Working
        } else {
            ChatState::Idle
        }
    }

    /// A turn runs or is about to: a user line of ours not yet answered, or a turn the CLI started itself.
    fn busy(&self) -> bool {
        !self.cmds.is_empty() || self.auto_turn
    }

    fn on_control_response(&mut self, r: &Value, o: &mut Out) {
        let id = r["request_id"].as_str().unwrap_or("");
        let Some(kind) = self.pending.remove(id) else { return };
        if r["subtype"] == "error" {
            let what = match &kind {
                Pending::Init => {
                    self.init_done = true;
                    self.ready(o);
                    "start".to_string()
                }
                Pending::Context => {
                    // Best effort: the window is also learned from turn results.
                    self.context_done = true;
                    self.ready(o);
                    return;
                }
                Pending::SetModel(m) => format!("switch to model {m}"),
                Pending::SetMode(m) => format!("switch to permission mode {m}"),
                Pending::Effort => return,
                Pending::SetEffort => "change the effort".to_string(),
                Pending::Interrupt => "interrupt".to_string(),
                Pending::SteerCut => {
                    // Nothing was cut: the notes go in as ordinary ones (after the running step, or as the next turn).
                    for n in self.notes.list.iter_mut().filter(|n| !n.sent) {
                        n.now = false;
                    }
                    let over = self.cut.take().is_some_and(|c| c.ended.is_some());
                    if over || !self.busy() {
                        // The turn is over already: they are the next one.
                        self.write_held(false, o);
                    } else {
                        self.flush_notes(o);
                    }
                    o.ev(ChatEventKind::State { state: self.working_or_idle() });
                    "interrupt the step for the note".to_string()
                }
                Pending::CancelNote(..) => "withdraw the note".to_string(),
            };
            let err = r["error"].as_str().unwrap_or("unknown error");
            o.ev(ChatEventKind::notice(NoticeLevel::Error, format!("Could not {what}: {err}")));
            return;
        }
        let res = &r["response"];
        match kind {
            Pending::Init => {
                self.raw_commands = res["commands"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|c| {
                                let name = c["name"].as_str()?;
                                // `__name` entries are internal plumbing; Ladder's own skill is the lead's, not the person's.
                                (!name.starts_with("__") && !is_ladder_skill(name)).then(|| RawCommand {
                                    name: name.to_string(),
                                    description: c["description"].as_str().unwrap_or("").to_string(),
                                    argument_hint: c["argumentHint"].as_str().unwrap_or("").to_string(),
                                    aliases: names(&c["aliases"]),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                self.commands = self.raw_commands.iter().map(|c| SlashCommand { name: c.name.clone(), description: c.description.clone() }).collect();
                self.models = res["models"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|m| {
                                let id = m["value"].as_str()?;
                                Some(ModelOption { id: id.to_string(), label: m["displayName"].as_str().unwrap_or(id).to_string() })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                self.agents = names(&res["agents"]);
                self.efforts = res["models"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .flat_map(|m| {
                                let levels = names(&m["supportedEffortLevels"]);
                                [&m["resolvedModel"], &m["value"]].into_iter().filter_map(|k| k.as_str()).map(|k| (k.to_string(), levels.clone())).collect::<Vec<_>>()
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if let Some(m) = res["current_permission_mode"].as_str() {
                    self.permission_mode = m.to_string();
                }
                self.init_done = true;
                self.ready(o);
                self.ask_effort(o);
            }
            Pending::Context => {
                if let Some(m) = res["model"].as_str() {
                    self.model = m.to_string();
                }
                self.context_max = res["rawMaxTokens"].as_u64().or(res["maxTokens"].as_u64());
                // The skills, known here before any turn (system/init only comes with the first one).
                if let Some(fm) = res["skills"]["skillFrontmatter"].as_array() {
                    let skills: Vec<String> = fm.iter().filter_map(|f| f["name"].as_str().map(str::to_string)).filter(|n| !is_ladder_skill(n)).collect();
                    if !skills.is_empty() {
                        self.skills = skills;
                        if let Ok(mut k) = KNOWN_KINDS.lock() {
                            let terminal = k.as_ref().map(|k| k.1.clone()).unwrap_or_else(|| self.terminal_commands.clone());
                            *k = Some((self.skills.clone(), terminal));
                        }
                    }
                }
                self.context_done = true;
                self.ready(o);
            }
            Pending::SetModel(m) => {
                self.model = res["model"].as_str().unwrap_or(&m).to_string();
                self.ready(o);
                // Resolves aliases ("haiku") and refreshes the window for the new model.
                self.request(json!({"subtype": "get_context_usage"}), Pending::Context, o);
                self.ask_effort(o);
            }
            Pending::SetEffort => self.ask_effort(o),
            Pending::Effort => {
                let a = &res["applied"];
                let Some(model) = a["model"].as_str() else { return };
                let levels = self.efforts.get(model).cloned().unwrap_or_default();
                self.ultracode = a["ultracode"] == true;
                let e = ChatEventKind::Effort {
                    level: a["effort"].as_str().map(str::to_string),
                    ultracode: a["ultracode"].as_bool().filter(|on| *on || a["ultracodeAvailable"] == true),
                    levels,
                };
                if self.last_effort.as_ref() != Some(&e) {
                    self.last_effort = Some(e.clone());
                    // Before `ready` (which stays the first event of a chat) it waits for it.
                    if self.last_ready.is_some() {
                        o.ev(e);
                    }
                }
            }
            Pending::SetMode(m) => {
                self.permission_mode = res["mode"].as_str().unwrap_or(&m).to_string();
                self.ready(o);
            }
            Pending::Interrupt => {}
            Pending::SteerCut => {
                if let Some(c) = self.cut.as_mut() {
                    c.acked = true;
                }
                self.flush_cut(o);
            }
            Pending::CancelNote(id, asked) => {
                if res["cancelled"] == true {
                    // (The `cancelled` lifecycle frame says the same; whichever comes first.)
                    let state = if asked { SteerState::Cancelled } else { SteerState::Unused };
                    self.notes.settle(&id, state, None, &mut self.user_n, o);
                } else if let Some(n) = self.notes.get(&id) {
                    n.cancelling = false;
                    if asked {
                        o.ev(ChatEventKind::notice(NoticeLevel::Warn, "Too late to withdraw the note: the agent already has it"));
                    }
                }
            }
        }
    }

    /// A `TaskCreate` / `TaskUpdate` call succeeded: update the list and show
    /// all of it as a `TodoWrite` step (`input._synthetic: true`), the shape
    /// the CLI's older `TodoWrite` tool has, so a UI needs no task ids.
    fn on_task_result(&mut self, call: &str, name: &str, input: &Value, result: &Value, text: &str, o: &mut Out) {
        let s = |v: &Value| v.as_str().map(str::to_string);
        if name == "TaskCreate" {
            // Observed (2.1.325): `tool_use_result.task.id`, and "Task #1 created successfully: ..." as text.
            let id = s(&result["task"]["id"])
                .or_else(|| text.strip_prefix("Task #").and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next()).filter(|d| !d.is_empty()).map(str::to_string));
            let Some(id) = id else { return };
            let subject = s(&input["subject"]).or_else(|| s(&result["task"]["subject"])).unwrap_or_default();
            self.tasks.retain(|t| t.id != id);
            self.tasks.push(Task { id, subject, active_form: s(&input["activeForm"]), status: "pending".into() });
        } else {
            let id = s(&input["taskId"]).or_else(|| input["taskId"].as_u64().map(|n| n.to_string())).unwrap_or_default();
            let Some(i) = self.tasks.iter().position(|t| t.id == id) else { return };
            if let Some(st) = s(&input["status"]).or_else(|| s(&result["statusChange"]["to"])) {
                if st == "deleted" {
                    self.tasks.remove(i);
                } else {
                    self.tasks[i].status = st;
                }
            }
            if let Some(t) = self.tasks.get_mut(i).filter(|t| t.id == id) {
                if let Some(x) = s(&input["subject"]) {
                    t.subject = x;
                }
                if let Some(x) = s(&input["activeForm"]) {
                    t.active_form = Some(x);
                }
            }
        }
        let todos: Vec<Value> = self
            .tasks
            .iter()
            .map(|t| json!({"content": t.subject, "status": t.status, "activeForm": t.active_form.clone().unwrap_or_else(|| t.subject.clone())}))
            .collect();
        let done = self.tasks.iter().filter(|t| t.status == "completed").count();
        let id = format!("{call}:todos");
        o.ev(ChatEventKind::ToolStart {
            id: id.clone(),
            name: "TodoWrite".into(),
            summary: format!("TodoWrite · {done}/{} done", todos.len()),
            input: json!({"todos": todos, "_synthetic": true}),
            parent_tool_id: None,
        });
        o.ev(ChatEventKind::ToolEnd { id, ok: true, output: String::new(), artifact: None, pictures: None });
    }

    /// Notes held while the person was asked go out once nobody is asked.
    fn after_answer(&mut self, o: &mut Out) {
        self.start_cut(o);
        self.flush_notes(o);
    }

    /// One user line with a uuid the CLI reports on.
    fn write_user(&mut self, uuid: &str, text: &str, o: &mut Out) {
        o.write(&json!({"type": "user", "message": {"role": "user", "content": text}, "parent_tool_use_id": null, "session_id": "", "uuid": uuid}));
        self.cmds.push(uuid.to_string());
    }

    /// A note's user line: its content blocks when it has attachments, else its text.
    /// `first`: `priority: "now"`, so the CLI runs it before anything it already queued (a finished background
    /// task's notification would otherwise get a turn of its own first, and the agent would answer that instead).
    fn write_note(&mut self, id: &str, text: &str, first: bool, o: &mut Out) {
        let content = self.notes.message(id).unwrap_or_else(|| Value::String(text.to_string()));
        let mut line = json!({"type": "user", "message": {"role": "user", "content": content}, "parent_tool_use_id": null, "session_id": "", "uuid": id});
        if first {
            line["priority"] = json!("now");
        }
        o.write(&line);
        self.cmds.push(id.to_string());
    }

    /// Hands held `next` notes to the CLI once a main-thread step is in
    /// flight: the CLI takes them in after that step's result. Held while a
    /// permission request or question is open, while `now` notes wait, and
    /// while no step runs (a turn that ends without another step leaves them unused).
    fn flush_notes(&mut self, o: &mut Out) {
        if !self.perms.is_empty() || self.cut.is_some() || self.open_tools.is_empty() || self.stopping {
            return;
        }
        let ids: Vec<(String, String)> = self.notes.list.iter().filter(|n| !n.sent && !n.now).map(|n| (n.id.clone(), n.text.clone())).collect();
        for (id, text) in ids {
            self.write_note(&id, &text, false, o);
            if let Some(n) = self.notes.get(&id) {
                n.sent = true;
            }
        }
    }

    /// Interrupt for held `now` notes (not while the person is being asked).
    fn start_cut(&mut self, o: &mut Out) {
        if self.cut.is_some() || !self.perms.is_empty() || !self.busy() || !self.notes.list.iter().any(|n| n.now && !n.sent) {
            return;
        }
        // An earlier `now` note is written and its turn hasn't started: this one goes right behind it (the CLI takes
        // both before anything else), instead of cutting that turn as it begins.
        if let Some(cut) = self.notes.list.iter().find(|n| n.sent && n.own_turn).map(|n| n.cut.clone()) {
            for n in self.notes.list.iter_mut().filter(|n| n.now && !n.sent) {
                n.cut = cut.clone();
            }
            self.write_held(true, o);
            return;
        }
        let step = self.open_tools.last().cloned();
        for n in self.notes.list.iter_mut().filter(|n| n.now && !n.sent) {
            n.cut = step.clone();
        }
        self.interrupted = true;
        self.cut = Some(Cut { step, ..Cut::default() });
        self.request(json!({"subtype": "interrupt"}), Pending::SteerCut, o);
    }

    /// Every held note goes out as a turn of its own, `now` ones first, with `priority: "now"` while a cut is under
    /// way (`first`).
    fn write_held(&mut self, first: bool, o: &mut Out) {
        let mut held: Vec<(String, String, bool)> = self.notes.list.iter().filter(|n| !n.sent).map(|n| (n.id.clone(), n.text.clone(), n.now)).collect();
        held.sort_by_key(|h| !h.2);
        for (id, text, _) in held {
            self.write_note(&id, &text, first, o);
            if let Some(n) = self.notes.get(&id) {
                n.sent = true;
                n.own_turn = true;
            }
        }
    }

    /// The interrupt was answered: the held notes go out at once, ahead of anything the CLI queued meanwhile (the
    /// notification of a background task that finished during the cut step would otherwise run first, as a turn of
    /// its own, and the agent would answer it as if the note had never been sent). Once the cut turn's `result` is
    /// in too, the cut is over.
    fn flush_cut(&mut self, o: &mut Out) {
        let Some(c) = self.cut.as_mut() else { return };
        if !c.acked {
            return;
        }
        if !c.written {
            c.written = true;
            self.write_held(true, o);
        }
        let Some(c) = self.cut.as_ref() else { return };
        if let Some(ok) = c.ended {
            self.cut = None;
            if ok {
                // Ended on its own before the interrupt landed: nothing was cut.
                for n in self.notes.list.iter_mut().filter(|n| n.sent && n.own_turn) {
                    n.now = false;
                }
            }
            // Notes sent after the interrupt was answered and before the cut turn ended join the next turn.
            self.write_held(false, o);
        }
        o.ev(ChatEventKind::State { state: self.working_or_idle() });
    }

    fn on_lifecycle(&mut self, v: &Value, o: &mut Out) {
        let Some(uuid) = v["command_uuid"].as_str() else { return };
        self.lifecycle = true;
        match v["state"].as_str().unwrap_or("") {
            "started" => {
                let fold = self.turn_live;
                self.turn_live = true;
                let Some(n) = self.notes.get(uuid) else { return };
                let (state, tool) = if fold {
                    (SteerState::PickedUp, self.last_tool_end.clone())
                } else if n.now {
                    (SteerState::Interrupted, n.cut.clone())
                } else {
                    (SteerState::PickedUp, None)
                };
                self.notes.settle(uuid, state, tool, &mut self.user_n, o);
                // Its own turn, maybe after the chat looked idle (a turn the CLI ran first ended meanwhile).
                o.ev(ChatEventKind::State { state: self.working_or_idle() });
            }
            "completed" => {
                self.cmds.retain(|c| c != uuid);
                // It ran. Normally `started` settled it already; one still pending here (its `started` never seen)
                // reached the agent all the same: delivered, never "unused" (the person would send it twice).
                if let Some(n) = self.notes.get(uuid) {
                    let (state, tool) = if self.turn_live && !n.own_turn {
                        (SteerState::PickedUp, self.last_tool_end.clone())
                    } else if n.now {
                        (SteerState::Interrupted, n.cut.clone())
                    } else {
                        (SteerState::PickedUp, None)
                    };
                    self.notes.settle(uuid, state, tool, &mut self.user_n, o);
                }
                o.ev(ChatEventKind::State { state: self.working_or_idle() });
            }
            terminal @ ("cancelled" | "discarded" | "refused") => {
                self.cmds.retain(|c| c != uuid);
                if let Some(n) = self.notes.get(uuid) {
                    // Withdrawn, swept by an interrupt, or dropped with the session.
                    let state = if n.cancelling && terminal == "cancelled" { SteerState::Cancelled } else { SteerState::Unused };
                    self.notes.settle(uuid, state, None, &mut self.user_n, o);
                }
                o.ev(ChatEventKind::State { state: self.working_or_idle() });
            }
            // A state this build doesn't know says nothing about the note's fate: it stays pending until a
            // `started`, a `result` listing it, or one of the states above.
            _ => {}
        }
    }

    fn on_assistant(&mut self, v: &Value, o: &mut Out) {
        let parent = v["parent_tool_use_id"].as_str().map(str::to_string);
        let msg = &v["message"];
        let id = msg["id"].as_str().unwrap_or("").to_string();
        let model = msg["model"].as_str().unwrap_or("").to_string();
        let blocks = msg["content"].as_array().cloned().unwrap_or_default();
        if model == "<synthetic>" || v["isApiErrorMessage"].as_bool() == Some(true) || v["error"].is_string() {
            // Local command output, or an API error reported as a message.
            let text: Vec<&str> = blocks.iter().filter_map(|b| b["text"].as_str()).collect();
            let text = text.join("\n");
            if text.trim().is_empty() {
                return;
            }
            // A usage limit: "You've hit your 5-hour limit · resets 9pm (…)" (`error: "rate_limit"`), CHAT_SPEC "Usage limits".
            // The words count only on the CLI's API error message or after its refusing `rate_limit_event`: a
            // synthetic message with no error flag (local command output) in the same words is not a limit.
            let flagged = v["error"].is_string() || v["isApiErrorMessage"].as_bool() == Some(true);
            let now = now_ms();
            let words = limit::claude_text(&text, now, limit::local_offset(now)).filter(|_| flagged || self.limit.is_some());
            if words.is_some() || (v["error"] == "rate_limit" && self.limit.is_some()) {
                let mut h = words.unwrap_or_default();
                if flagged {
                    h.signal = Some(limit::LimitSignal::ApiError);
                }
                if let Some(info) = limit::claude_rate_limit_info(&v["apiErrorParams"]["rate_limit_info"]) {
                    h.merge(info);
                }
                self.last_error = Some(text.clone());
                self.show_limit(h, o);
                return;
            }
            let e = if text.contains("isn't available in this environment") {
                ChatEventKind::needs_terminal(text)
            } else if v["error"].is_string() || v["isApiErrorMessage"].as_bool() == Some(true) {
                self.last_error = Some(text.clone());
                error_notice(text)
            } else {
                ChatEventKind::notice(NoticeLevel::Info, text)
            };
            o.ev(e);
            return;
        }
        if parent.is_none()
            && let Some(u) = v["uuid"].as_str().filter(|u| !u.is_empty())
        {
            self.fork_point = Some(u.to_string());
        }
        if let Some(tool_id) = &parent {
            let u = &msg["usage"];
            let g = |k: &str| u[k].as_u64().unwrap_or(0);
            let ctx = g("input_tokens") + g("cache_creation_input_tokens") + g("cache_read_input_tokens");
            let total = ctx + g("output_tokens");
            if ctx > 0 && self.agent_totals.get(tool_id) != Some(&total) {
                self.agent_totals.insert(tool_id.clone(), total);
                o.ev(ChatEventKind::AgentTotal { tool_id: tool_id.clone(), tokens: total });
            }
        }
        for b in &blocks {
            match b["type"].as_str() {
                Some("text") => {
                    let n = self.final_blocks.entry(id.clone()).or_insert(0);
                    *n += 1;
                    let text = b["text"].as_str().unwrap_or("").to_string();
                    if !text.is_empty() {
                        o.ev(ChatEventKind::AssistantMessage { id: block_id(&id, *n), text, model: model.clone(), parent_tool_id: parent.clone() });
                    }
                }
                Some("tool_use") => {
                    let name = b["name"].as_str().unwrap_or("tool").to_string();
                    let input = b["input"].clone();
                    let tid = b["id"].as_str().unwrap_or("").to_string();
                    // The CLI sends the whole message before the block's `content_block_stop`: the last piece goes first.
                    self.end_draft(|d| d.id == tid, o);
                    if parent.is_none() && !tid.is_empty() {
                        self.open_tools.push(tid.clone());
                        if name == "TaskCreate" || name == "TaskUpdate" {
                            self.task_calls.insert(tid.clone(), (name.clone(), input.clone()));
                        }
                        if crate::artifact::is_publish(&name, &input) {
                            self.artifact_calls.insert(tid.clone(), input.clone());
                        }
                    }
                    o.ev(ChatEventKind::ToolStart {
                        id: tid,
                        summary: tool_summary(&name, &input),
                        name,
                        input,
                        parent_tool_id: parent.clone(),
                    });
                }
                _ => {}
            }
        }
        if parent.is_none() {
            self.flush_notes(o);
        }
    }

    /// Ends the call being written that `which` picks: what is left of its input goes out.
    fn end_draft(&mut self, which: impl Fn(&Draft) -> bool, o: &mut Out) {
        if let Some(i) = self.drafts.iter().position(which) {
            self.drafts.remove(i).flush(o);
        }
    }

    /// `design_apply` inputs as they stream (`tool_input`), so the canvas shows the design before the call is made.
    fn on_draft(&mut self, e: &Value, parent: &Option<String>, now: std::time::Instant, o: &mut Out) {
        let index = e["index"].as_u64();
        match e["type"].as_str() {
            // A new response: a call the last one left unfinished (cut off) never comes.
            Some("message_start") => self.drafts.retain(|d| d.parent != *parent),
            Some("content_block_start") => {
                let b = &e["content_block"];
                if let (Some("tool_use"), Some(id), Some(name)) = (b["type"].as_str(), b["id"].as_str(), b["name"].as_str())
                    && name == DESIGN_APPLY
                {
                    self.drafts.push(Draft { index, parent: parent.clone(), id: id.into(), name: name.into(), rest: String::new(), last: None });
                }
            }
            Some("content_block_delta") => {
                if let Some(t) = e["delta"]["partial_json"].as_str()
                    && let Some(d) = self.drafts.iter_mut().find(|d| d.index == index && d.parent == *parent)
                {
                    d.push(t, now, o);
                }
            }
            Some("content_block_stop") => self.end_draft(|d| d.index == index && d.parent == *parent, o),
            _ => {}
        }
    }

    /// Claude Code (2.1) runs a sub-agent in the background: its Agent call returns at once ("Async agent launched"), and
    /// the agent works on, also after the turn that started it ended. Its frames say which ones are still at work:
    /// `task_started` (task id, call), `background_tasks_changed` (all of them now) and `task_notification` / `task_updated`
    /// when one ended. Sent on as the launching calls, when that changed.
    fn on_task(&mut self, v: &Value, o: &mut Out) {
        let id = v["task_id"].as_str();
        let over = |s: &Value| matches!(s.as_str(), Some("completed" | "failed" | "killed" | "stopped" | "cancelled" | "canceled"));
        match v["subtype"].as_str() {
            Some("background_tasks_changed") => {
                let Some(all) = v["tasks"].as_array() else { return };
                self.agents_at_work = all.iter().filter(|t| t["task_type"] == "local_agent").filter_map(|t| t["task_id"].as_str().map(String::from)).collect();
            }
            Some("task_started") if v["task_type"] == "local_agent" => {
                if let (Some(id), Some(call)) = (id, v["tool_use_id"].as_str()) {
                    self.agent_calls.insert(id.into(), call.into());
                    if v["is_backgrounded"] == true && !self.agents_at_work.iter().any(|t| t == id) {
                        self.agents_at_work.push(id.into());
                    }
                }
            }
            Some(k @ ("task_notification" | "task_updated")) => {
                let Some(id) = id.filter(|_| k == "task_notification" || over(&v["patch"]["status"])) else { return };
                self.agents_at_work.retain(|t| t != id);
                self.agent_calls.remove(id);
            }
            _ => return,
        }
        let now: Vec<String> = self.agents_at_work.iter().filter_map(|t| self.agent_calls.get(t).cloned()).collect();
        if now != self.agents_sent {
            self.agents_sent = now.clone();
            o.ev(ChatEventKind::AgentsRunning { tool_ids: now });
        }
    }

    fn on_stream_event(&mut self, v: &Value, o: &mut Out) {
        let parent = v["parent_tool_use_id"].as_str().map(str::to_string);
        let e = &v["event"];
        self.on_draft(e, &parent, std::time::Instant::now(), o);
        match e["type"].as_str() {
            Some("message_start") if parent.is_none() => {
                let m = &e["message"];
                self.stream_msg = Some((m["id"].as_str().unwrap_or("").to_string(), m["model"].as_str().unwrap_or("").to_string()));
                self.live.reset();
            }
            Some("content_block_start") if e["content_block"]["type"] == "text" => {
                let id = self.msg_id(v);
                *self.stream_blocks.entry(id).or_insert(0) += 1;
            }
            Some("content_block_delta") => {
                let d = &e["delta"];
                let id = self.msg_id(v);
                match d["type"].as_str() {
                    Some("text_delta") => {
                        let n = self.stream_blocks.get(&id).copied().unwrap_or(1);
                        let text = d["text"].as_str().unwrap_or("").to_string();
                        if !text.is_empty() {
                            o.ev(ChatEventKind::TextDelta { message_id: block_id(&id, n), text, parent_tool_id: parent.clone() });
                        }
                    }
                    // Often redacted (empty) with only a token estimate.
                    Some("thinking_delta") => {
                        let text = d["thinking"].as_str().unwrap_or("").to_string();
                        if !text.is_empty() {
                            o.ev(ChatEventKind::ThinkingDelta { message_id: id, text, parent_tool_id: parent.clone() });
                        }
                    }
                    _ => {}
                }
                // Like Claude Code: count streamed characters (text, thinking, tool inputs) live.
                if parent.is_none() {
                    let chars = ["text", "thinking", "partial_json"].iter().filter_map(|k| d[*k].as_str()).map(|t| t.chars().count()).sum::<usize>();
                    if let Some(tokens) = self.live.push(chars, std::time::Instant::now()) {
                        o.ev(ChatEventKind::LiveOutput { tokens });
                    }
                }
            }
            // Final usage of one model response.
            Some("message_delta") if parent.is_none() => {
                let u = &e["usage"];
                if !u.is_object() {
                    return;
                }
                let g = |k: &str| u[k].as_u64().unwrap_or(0);
                self.live.reset();
                let fresh = g("input_tokens") + g("cache_creation_input_tokens");
                self.totals.input += fresh;
                self.totals.cached += g("cache_read_input_tokens");
                self.totals.output += g("output_tokens");
                let ctx = fresh + g("cache_read_input_tokens");
                if ctx > 0 {
                    self.totals.context = ctx;
                }
                let model = self.stream_msg.as_ref().map(|(_, m)| m.clone()).filter(|m| !m.is_empty()).unwrap_or_else(|| self.model.clone());
                let context_window = self.windows.get(&model).copied().or(self.context_max);
                o.ev(ChatEventKind::Usage { model, tokens: self.totals.clone(), context_window });
            }
            _ => {}
        }
    }

    /// The API message a stream event belongs to.
    fn msg_id(&self, v: &Value) -> String {
        v["api_message_id"].as_str().map(str::to_string).or_else(|| self.stream_msg.as_ref().map(|(id, _)| id.clone())).unwrap_or_default()
    }

    fn on_result(&mut self, v: &Value, o: &mut Out) {
        if std::mem::take(&mut self.effort_typed) {
            self.ask_effort(o);
        }
        // An error before the CLI answered `initialize`, on a resume: the session never opened (Claude Code 2.1.329,
        // a missing session: `error_during_execution`, `num_turns: 0`, `errors: ["No conversation found with session
        // ID: …"]`, then exit 1). Nothing written reached a model.
        if self.resume.is_some() && !self.init_done && v["is_error"].as_bool() == Some(true) && v["num_turns"].as_u64().unwrap_or(0) == 0 {
            let error = v["errors"]
                .as_array()
                .map(|a| a.iter().filter_map(|e| e.as_str()).collect::<Vec<_>>().join("\n"))
                .filter(|s| !s.is_empty())
                .or_else(|| v["result"].as_str().filter(|s| !s.is_empty()).map(str::to_string))
                .unwrap_or_else(|| v["subtype"].as_str().unwrap_or("error").replace('_', " "));
            let reason = if error.contains("No conversation found") { OpenFailure::NotFound } else { OpenFailure::Other };
            self.open_failed = true;
            self.cmds.clear();
            let unsent = std::mem::take(&mut self.early).into_iter().map(|(id, text)| UnsentPrompt { id, text }).collect();
            self.notes.unused(|_| true, o);
            o.ev(ChatEventKind::OpenFailed { error, reason, cli_version: None, resumed: true, unsent });
            o.ev(ChatEventKind::State { state: ChatState::Idle });
            o.close = true;
            return;
        }
        // The lines this turn answered; older CLIs (and our fixtures) list none
        // of ours: then the oldest.
        let mut answered: Vec<String> = v["user_message_uuids"].as_array().map(|a| a.iter().filter_map(|u| u.as_str().map(str::to_string)).collect()).unwrap_or_default();
        if let Some(u) = v["user_message_uuid"].as_str() {
            answered.push(u.to_string());
        }
        let before = self.cmds.len();
        self.cmds.retain(|c| !answered.contains(c));
        // Without lifecycle frames, the oldest. With them, a result that lists none of ours is a turn the CLI ran on
        // its own (a background task's notification): what we wrote is still to come. (Taking the oldest here once
        // dropped a `now` note the CLI still held: the chat looked idle and the next Now cut nothing.)
        if !self.lifecycle && self.cmds.len() == before && !self.cmds.is_empty() {
            self.cmds.remove(0);
        }
        self.auto_turn = false;
        // Without lifecycle frames, a note listed here was answered by this turn.
        let listed: Vec<String> = answered.into_iter().filter(|u| self.notes.list.iter().any(|n| n.sent && n.id == *u)).collect();
        for id in listed {
            self.notes.settle(&id, SteerState::PickedUp, None, &mut self.user_n, o);
        }
        self.turn_live = false;
        self.open_tools.clear();
        self.last_tool_end = None;
        let ok = v["is_error"].as_bool() != Some(true);
        if !ok && !self.interrupted {
            let text = v["result"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| v["errors"].as_array().map(|a| a.iter().filter_map(|e| e.as_str()).collect::<Vec<_>>().join("\n")).filter(|s| !s.is_empty()))
                .unwrap_or_else(|| v["subtype"].as_str().unwrap_or("error").replace('_', " "));
            let now = now_ms();
            let words = limit::claude_text(&text, now, limit::local_offset(now));
            if words.is_some() || self.limit.is_some() {
                let mut h = words.unwrap_or_default();
                h.signal = Some(limit::LimitSignal::FailedResult);
                self.show_limit(h, o);
            } else if self.last_error.as_deref() != Some(text.as_str()) {
                // Often already reported by the error message that preceded the result.
                o.ev(error_notice(text));
            }
        } else if ok
            && self.limit.is_some()
            && let Some(t) = v["result"].as_str()
        {
            // Some versions end a refused turn with a result that isn't flagged as an error: its words count only after
            // the CLI's own refusing `rate_limit_event` this turn. A successful answer that merely starts with the
            // words (the agent quoting a notice from a file) is not a limit (and never resumes a chat by itself).
            let now = now_ms();
            if let Some(h) = limit::claude_text(t, now, limit::local_offset(now)) {
                self.show_limit(h, o);
            }
        }
        self.limit = None;
        self.limit_shown = false;
        self.last_error = None;
        // (The cut turn's notes may be written already: the turn they start is not an interrupted one.)
        if self.cmds.is_empty() || (self.cut.is_some() && !self.stopping) {
            self.interrupted = false;
        }
        if let Some(mu) = v["modelUsage"].as_object() {
            for (m, u) in mu {
                if let Some(w) = u["contextWindow"].as_u64() {
                    self.windows.insert(m.clone(), w);
                }
            }
            self.ready(o);
        }
        if let Some(at) = self.fork_point.take().filter(|_| ok) {
            o.ev(ChatEventKind::ForkPoint { at });
        }
        o.ev(ChatEventKind::TurnEnd { duration_ms: v["duration_ms"].as_u64().unwrap_or(0), ok });
        if self.api_key
            && let Some(total) = v["total_cost_usd"].as_f64().filter(|c| c.is_finite() && *c >= 0.0)
        {
            // Cumulative for the process; a smaller number than before means the CLI counts per turn.
            let usd = if total >= self.cost_seen { total - self.cost_seen } else { total };
            self.cost_seen = total;
            if usd > 0.0 {
                o.ev(ChatEventKind::Cost { usd });
            }
        }
        self.perms.clear();
        if self.stopping {
            self.stopping = false;
            self.cut = None;
            self.notes.unused(|n| !n.sent, o);
        } else if let Some(c) = self.cut.as_mut() {
            c.ended = Some(ok);
            self.flush_cut(o);
        } else {
            // Still held: the turn ended before another step took them.
            self.notes.unused(|n| !n.sent, o);
        }
        o.ev(ChatEventKind::State { state: self.working_or_idle() });
        self.stream_blocks.clear();
        self.final_blocks.clear();
    }
}

/// Errors that only the TUI can fix (logging in) say so.
impl Claude {
    /// The turn's `limit` event, once: what the words say, completed by the refusing `rate_limit_event`'s exact reset.
    fn show_limit(&mut self, words: limit::LimitHit, o: &mut Out) {
        let mut h = self.limit.take().unwrap_or_default();
        // The event's epoch reset beats a clock time read from the words; the words name the window as people do.
        let window = words.window.clone();
        h.merge(words);
        if window.is_some() {
            h.window = window;
        }
        if h.text.is_empty() {
            h.text = "Usage limit reached".into();
        }
        if !std::mem::replace(&mut self.limit_shown, true) {
            o.ev(h.clone().event(Provider::Claude));
        }
        self.limit = Some(h);
    }
}

fn error_notice(text: String) -> ChatEventKind {
    let needs_terminal = text.contains("/login");
    ChatEventKind::Notice { level: NoticeLevel::Error, text, needs_terminal }
}

/// `AskUserQuestion` input -> questions.
fn parse_questions(input: &Value) -> Vec<Question> {
    input["questions"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(i, q)| {
            let question = q["question"].as_str()?.to_string();
            let options = q["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|o| Some(QuestionOption { label: o["label"].as_str()?.to_string(), description: o["description"].as_str().unwrap_or("").to_string() }))
                .collect();
            Some(Question {
                id: i.to_string(),
                header: q["header"].as_str().unwrap_or("").to_string(),
                question,
                options,
                multi_select: q["multiSelect"].as_bool().unwrap_or(false),
                // Claude Code always offers "Other" with a typed answer.
                allow_other: true,
                secret: false,
            })
        })
        .collect()
}

fn block_id(msg: &str, n: u32) -> String {
    if n <= 1 { msg.to_string() } else { format!("{msg}:{n}") }
}

/// `["a", ...]` or `[{"name": "a"}, ...]` -> names.
fn names(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().or_else(|| x["name"].as_str()).map(str::to_string)).collect())
        .unwrap_or_default()
}

/// tool_result content is a string or a list of content blocks.
fn result_text(c: &Value) -> String {
    if let Some(s) = c.as_str() {
        return s.to_string();
    }
    c.as_array().map(|a| a.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n")).unwrap_or_default()
}

use serde_json::json;

/// Live estimate of one streaming response's output tokens: ~4 characters per
/// token, reported at most every [`LiveOutput::EVERY`]. The exact usage at
/// `message_delta` replaces it (the `usage` event; see `reset`).
#[derive(Default)]
struct LiveOutput {
    chars: usize,
    last: Option<std::time::Instant>,
}

impl LiveOutput {
    const EVERY: std::time::Duration = std::time::Duration::from_millis(120);

    fn reset(&mut self) {
        self.chars = 0;
        self.last = None;
    }

    /// Adds streamed characters; the estimate to report now, if one is due.
    fn push(&mut self, chars: usize, now: std::time::Instant) -> Option<u64> {
        if chars == 0 {
            return None;
        }
        self.chars += chars;
        if self.last.is_some_and(|t| now.duration_since(t) < Self::EVERY) {
            return None;
        }
        self.last = Some(now);
        Some(self.chars.div_ceil(4) as u64)
    }
}

/// The one tool whose input is sent while it is written, as Claude names it.
const DESIGN_APPLY: &str = "mcp__coool-device__design_apply";

/// A `design_apply` call the model is still writing: its input goes out as `tool_input` pieces, at most one every
/// [`LiveOutput::EVERY`] (the first at once).
struct Draft {
    /// Its content block in the response of `parent` (None: the main thread).
    index: Option<u64>,
    parent: Option<String>,
    id: String,
    name: String,
    /// Written, not sent yet.
    rest: String,
    last: Option<std::time::Instant>,
}

impl Draft {
    fn push(&mut self, piece: &str, now: std::time::Instant, o: &mut Out) {
        self.rest.push_str(piece);
        if self.last.is_none_or(|t| now.duration_since(t) >= LiveOutput::EVERY) && self.flush(o) {
            self.last = Some(now);
        }
    }

    /// Sends what is left; false when there is nothing.
    fn flush(&mut self, o: &mut Out) -> bool {
        if self.rest.is_empty() {
            return false;
        }
        o.ev(ChatEventKind::ToolInput { id: self.id.clone(), name: self.name.clone(), delta: std::mem::take(&mut self.rest), parent_tool_id: self.parent.clone() });
        true
    }
}

impl Backend for Claude {
    fn start(&mut self, o: &mut Out) {
        self.request(json!({"subtype": "initialize", "hooks": null}), Pending::Init, o);
        self.request(json!({"subtype": "get_context_usage"}), Pending::Context, o);
        // The person's pick from before a restart, in place before any prompt.
        if self.start_effort.0.is_some() || self.start_effort.1.is_some() {
            let (l, u) = self.start_effort.clone();
            let _ = self.set_effort(l.as_deref(), u, o);
        }
    }

    fn on_line(&mut self, line: &str, o: &mut Out) {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            o.ev(ChatEventKind::notice(NoticeLevel::Info, line));
            return;
        };
        match v["type"].as_str() {
            Some("control_response") => self.on_control_response(&v["response"], o),
            Some("control_request") => {
                let rid = v["request_id"].as_str().unwrap_or("").to_string();
                let req = &v["request"];
                if req["subtype"] == "can_use_tool" {
                    let tool = req["tool_name"].as_str().unwrap_or("tool").to_string();
                    let input = req["input"].clone();
                    let questions = if tool == "AskUserQuestion" { parse_questions(&input) } else { Vec::new() };
                    let question = !questions.is_empty();
                    let remember = if question { Vec::new() } else { remember_options(&req["permission_suggestions"], &self.cwd) };
                    let options: Vec<RememberOption> = remember.iter().map(|(o, _)| o.clone()).collect();
                    self.perms.insert(rid.clone(), Perm { tool: tool.clone(), input: input.clone(), remember, question });
                    if question {
                        o.ev(ChatEventKind::Question { request_id: rid, questions });
                    } else {
                        let summary = tool_summary(&tool, &input);
                        o.ev(ChatEventKind::PermissionRequest { request_id: rid, tool, summary, input, remember: options });
                    }
                    o.ev(ChatEventKind::State { state: ChatState::WaitingPermission });
                } else {
                    // Nothing else is registered by us (no hooks, no SDK MCP servers):
                    // decline so the CLI never waits on us.
                    o.write(&json!({"type": "control_response", "response": {"subtype": "error", "request_id": rid, "error": "not supported by coool"}}));
                }
            }
            Some("control_cancel_request") => {
                if let Some(id) = v["request_id"].as_str() {
                    self.perms.remove(id);
                }
                self.after_answer(o);
                o.ev(ChatEventKind::State { state: self.working_or_idle() });
            }
            Some("system") => match v["subtype"].as_str() {
                Some("init") => {
                    // Every turn starts with one; ours come after their `command_lifecycle` `started`. One without it
                    // is a turn the CLI runs on its own: a background task's notification, after the turn that
                    // started the task ended. The chat works meanwhile (notes wait for its steps, Now and Stop cut it).
                    if self.lifecycle && !self.turn_live {
                        self.turn_live = true;
                        self.auto_turn = true;
                        o.ev(ChatEventKind::State { state: self.working_or_idle() });
                    }
                    if let Some(s) = v["session_id"].as_str() {
                        self.session_id = s.to_string();
                    }
                    if let Some(m) = v["model"].as_str() {
                        self.model = m.to_string();
                    }
                    if let Some(m) = v["permissionMode"].as_str() {
                        self.permission_mode = m.to_string();
                    }
                    if v["terminal_slash_commands"].is_array() {
                        self.terminal_commands = names(&v["terminal_slash_commands"]);
                    }
                    if v["skills"].is_array() {
                        self.skills = names(&v["skills"]).into_iter().filter(|n| !is_ladder_skill(n)).collect();
                    }
                    if let Ok(mut k) = KNOWN_KINDS.lock() {
                        *k = Some((self.skills.clone(), self.terminal_commands.clone()));
                    }
                    if self.agents.is_empty() {
                        self.agents = names(&v["agents"]);
                    }
                    // Claude Platform: say so when the CLI didn't take the login this chat was started with.
                    if let Some(src) = v["apiKeySource"].as_str() {
                        if self.api_key && src != crate::platform::HELPER_SOURCE {
                            o.ev(ChatEventKind::notice(NoticeLevel::Warn, format!("This chat was started on a Claude Platform API key, but Claude Code says it uses {src} instead. Check the bill before relying on it.")));
                        } else if !self.api_key && src == crate::platform::KEY_ENV {
                            o.ev(ChatEventKind::notice(NoticeLevel::Info, "Claude Code found ANTHROPIC_API_KEY in coool's environment, so this chat is billed to that API key, not your subscription."));
                        }
                    }
                    // (The context-usage answer still completes the first `ready`.)
                    self.init_done = true;
                    self.ready(o);
                }
                Some("status") => {
                    let compacting = v["status"] == "compacting";
                    if compacting != self.compacting {
                        self.compacting = compacting;
                        o.ev(ChatEventKind::Compacting { active: compacting });
                    }
                    if let Some(m) = v["permissionMode"].as_str() {
                        self.permission_mode = m.to_string();
                        self.ready(o);
                    }
                }
                Some("compact_boundary") => {
                    if std::mem::take(&mut self.compacting) {
                        o.ev(ChatEventKind::Compacting { active: false });
                    }
                    o.ev(ChatEventKind::notice(NoticeLevel::Info, "Conversation compacted"))
                }
                Some("task_started" | "task_updated" | "task_notification" | "background_tasks_changed") => self.on_task(&v, o),
                Some("api_retry") => {
                    let n = v["attempt"].as_u64().map(|n| format!(" (attempt {n})")).unwrap_or_default();
                    o.ev(ChatEventKind::notice(NoticeLevel::Warn, format!("API error, retrying{n}")));
                }
                _ => {}
            },
            Some("stream_event") => self.on_stream_event(&v, o),
            Some("assistant") => self.on_assistant(&v, o),
            Some("user") => {
                if v["isReplay"].as_bool() == Some(true) {
                    return;
                }
                for b in v["message"]["content"].as_array().into_iter().flatten() {
                    if b["type"] == "tool_result" {
                        let tid = b["tool_use_id"].as_str().unwrap_or("").to_string();
                        if let Some(i) = self.open_tools.iter().position(|t| *t == tid) {
                            self.open_tools.remove(i);
                            self.last_tool_end = Some(tid.clone());
                        }
                        let ok = b["is_error"].as_bool() != Some(true);
                        let artifact = self
                            .artifact_calls
                            .remove(&tid)
                            .filter(|_| ok)
                            .and_then(|input| crate::artifact::from_publish(&input, &result_text(&b["content"]), &v["tool_use_result"]))
                            .map(Box::new);
                        // `tool_use_result` is the message's one result.
                        let pictures = crate::media::pictures_in(&v["tool_use_result"]).filter(|_| ok && v["message"]["content"].as_array().is_some_and(|c| c.len() == 1));
                        o.ev(ChatEventKind::ToolEnd { id: tid.clone(), ok, output: clip(&result_text(&b["content"]), MAX_OUTPUT), artifact, pictures });
                        if let Some((name, input)) = self.task_calls.remove(&tid)
                            && ok
                        {
                            self.on_task_result(&tid, &name, &input, &v["tool_use_result"], &result_text(&b["content"]), o);
                        }
                    }
                }
            }
            Some("result") => self.on_result(&v, o),
            Some("command_lifecycle") => self.on_lifecycle(&v, o),
            Some("rate_limit_event") => {
                // An API-key chat's limits are the key's organization's, not the subscription's plan usage.
                if !self.api_key {
                    crate::usage::observe_claude_rate_limit_event(&v);
                }
                // A refusal: the turn fails on the limit. Its `limit` event goes out with the error message or the
                // failed result that follow (one per turn), with this event's exact reset and window.
                if let Some(h) = limit::claude_rate_limit_info(&v["rate_limit_info"]) {
                    match &mut self.limit {
                        Some(l) => l.merge(h),
                        None => self.limit = Some(h),
                    }
                }
            }
            _ => {}
        }
    }

    fn send(&mut self, text: &str, atts: &[crate::attach::Attachment], o: &mut Out) -> Result<()> {
        if self.open_failed {
            bail!(OPEN_FAILED_SEND);
        }
        if atts.is_empty()
            && let Some((name, _)) = slash_command(text)
            && self.terminal_commands.iter().any(|c| c == name)
        {
            o.ev(ChatEventKind::needs_terminal(format!("/{name} only works in the terminal")));
            return Ok(());
        }
        self.effort_typed |= slash_command(text).is_some_and(|(n, _)| n == "effort");
        // With attachments the content is a list of blocks: the images, then the text with a marker line per
        // attachment (crate::attach). Built before anything is counted, so a missing image refuses the whole send.
        let content = if atts.is_empty() {
            None
        } else {
            let dir = crate::attach::store_dir().context("no folder for attachments")?;
            Some(crate::attach::claude_content(&dir, text, atts)?)
        };
        self.user_n += 1;
        match content {
            None => self.write_user(&uuid_v4(), text, o),
            Some(c) => {
                let uuid = uuid_v4();
                o.write(&json!({"type": "user", "message": {"role": "user", "content": c}, "parent_tool_use_id": null, "session_id": "", "uuid": uuid}));
                self.cmds.push(uuid);
            }
        }
        let id = format!("u{}", self.user_n);
        if !self.init_done {
            self.early.push((id.clone(), crate::attach::with_markers(text, atts)));
        }
        o.ev(ChatEventKind::UserMessage { id, text: text.to_string(), steer: false, note_id: None, attachments: atts.to_vec() });
        o.ev(ChatEventKind::State { state: self.working_or_idle() });
        Ok(())
    }

    fn steer(&mut self, note_id: &str, text: &str, now: bool, atts: &[crate::attach::Attachment], o: &mut Out) -> Result<()> {
        if self.open_failed {
            bail!(OPEN_FAILED_SEND);
        }
        // Stream-json takes a whole user message at any time: a note with attachments is one, images as content blocks.
        let payload = if atts.is_empty() {
            None
        } else {
            let dir = crate::attach::store_dir().context("no folder for attachments")?;
            Some(crate::attach::claude_content(&dir, text, atts)?)
        };
        // While the person is asked, nothing is cut: the note waits for the answer.
        let now = now && self.perms.is_empty();
        self.notes.add_with(note_id, text, now, atts.to_vec(), payload, o);
        if !self.busy() && self.cut.is_none() {
            // Idle: the note is the next prompt.
            self.write_note(note_id, text, false, o);
            if let Some(n) = self.notes.get(note_id) {
                n.sent = true;
                n.own_turn = true;
                n.now = false;
            }
            o.ev(ChatEventKind::State { state: self.working_or_idle() });
        } else if let Some(step) = self.cut.as_ref().filter(|c| c.written).map(|c| c.step.clone()) {
            // The interrupt was answered and the cut's notes are out: this one goes right behind them, before
            // anything the CLI queued (a `now` note as if sent with them; any note: the next turn is theirs).
            if let Some(n) = self.notes.get(note_id).filter(|n| n.now) {
                n.cut = step;
            }
            self.write_held(true, o);
        } else if now {
            self.start_cut(o);
        } else {
            self.flush_notes(o);
        }
        Ok(())
    }

    fn cancel_steer(&mut self, note_id: &str, o: &mut Out) -> Result<()> {
        let Some(n) = self.notes.get(note_id) else { bail!("no queued note {note_id} (already delivered or gone)") };
        if !n.sent {
            self.notes.settle(note_id, SteerState::Cancelled, None, &mut self.user_n, o);
            return Ok(());
        }
        n.cancelling = true;
        self.request(json!({"subtype": "cancel_async_message", "message_uuid": note_id}), Pending::CancelNote(note_id.to_string(), true), o);
        Ok(())
    }

    fn interrupt(&mut self, o: &mut Out) -> Result<()> {
        if !self.busy() && self.cut.is_none() {
            return Ok(());
        }
        // Stop means stop: notes the CLI holds are withdrawn (they end unused),
        // the ones coool holds end unused with the turn.
        let queued: Vec<String> = self.notes.list.iter().filter(|n| n.sent && !n.cancelling).map(|n| n.id.clone()).collect();
        for id in queued {
            self.request(json!({"subtype": "cancel_async_message", "message_uuid": id}), Pending::CancelNote(id.clone(), false), o);
        }
        self.stopping = true;
        self.interrupted = true;
        self.request(json!({"subtype": "interrupt"}), Pending::Interrupt, o);
        // The CLI abandons its open permission prompts with the turn.
        self.perms.clear();
        o.ev(ChatEventKind::State { state: self.working_or_idle() });
        Ok(())
    }

    fn set_model(&mut self, model: &str, o: &mut Out) -> Result<()> {
        self.request(json!({"subtype": "set_model", "model": model}), Pending::SetModel(model.to_string()), o);
        Ok(())
    }

    /// The CLI's own live switch (`apply_flag_settings`): this session only, nothing saved.
    fn set_effort(&mut self, level: Option<&str>, ultracode: Option<bool>, o: &mut Out) -> Result<()> {
        let mut s = json!({});
        if let Some(l) = level {
            s["effortLevel"] = json!(l);
        }
        // Claude Code 2.1.357 ends ultracode when a level comes alone: the two are separate choices here, so it goes along.
        if let Some(u) = ultracode.or(self.ultracode.then_some(true)) {
            self.ultracode = u;
            s["ultracode"] = json!(u);
        }
        self.effort_request(json!({"subtype": "apply_flag_settings", "settings": s}), Pending::SetEffort, o);
        Ok(())
    }

    fn set_permission_mode(&mut self, mode: &str, o: &mut Out) -> Result<()> {
        // An older CLI was started without the switch flag and would refuse this with a confusing message.
        if mode == "bypassPermissions" && !bypass_switchable() {
            anyhow::bail!("This version of Claude Code can't switch to Bypass in the middle of a chat. Update Claude Code, or start a new chat in Bypass.");
        }
        self.request(json!({"subtype": "set_permission_mode", "mode": mode}), Pending::SetMode(mode.to_string()), o);
        Ok(())
    }

    fn asked(&self, request_id: &str) -> Option<(String, Vec<RememberOption>)> {
        let p = self.perms.get(request_id).filter(|p| !p.question)?;
        Some((ask_digest(&p.tool, &p.input), p.remember.iter().map(|(o, _)| o.clone()).collect()))
    }

    fn respond_permission_remember(&mut self, request_id: &str, remember: &str, o: &mut Out) -> Result<()> {
        let Some(p) = self.perms.get(request_id).filter(|p| !p.question) else { bail!("no pending permission request {request_id}") };
        let Some((_, updated)) = p.remember.iter().find(|(r, _)| r.id == remember) else { bail!("request {request_id} has no remember option {remember}") };
        let answer = json!({"behavior": "allow", "updatedInput": p.input, "updatedPermissions": updated});
        self.perms.remove(request_id);
        o.write(&json!({"type": "control_response", "response": {"subtype": "success", "request_id": request_id, "response": answer}}));
        self.after_answer(o);
        o.ev(ChatEventKind::State { state: self.working_or_idle() });
        Ok(())
    }

    fn respond_permission(&mut self, request_id: &str, allow: bool, always: bool, o: &mut Out) -> Result<()> {
        // `always`: only an option that stays inside this chat (never a saved rule).
        let chat_only = self.perms.get(request_id).and_then(|p| p.remember.first()).filter(|(r, _)| !r.persistent()).map(|(r, _)| r.id.clone());
        if let (true, true, Some(id)) = (allow, always, chat_only) {
            return self.respond_permission_remember(request_id, &id, o);
        }
        let Some(p) = self.perms.remove(request_id) else { bail!("no pending permission request {request_id}") };
        let answer = if allow {
            json!({"behavior": "allow", "updatedInput": p.input})
        } else if p.question {
            json!({"behavior": "deny", "message": "The user declined to answer."})
        } else if p.tool == "ExitPlanMode" {
            // The plain denial ends the turn ("you declined the plan"); the UI's deny means "keep planning".
            json!({"behavior": "deny", "message": "The user did not approve this plan yet and wants to keep planning. Stay in plan mode: ask what to change if it is unclear, then present a revised plan with ExitPlanMode."})
        } else {
            json!({"behavior": "deny", "message": "The user denied this tool call."})
        };
        o.write(&json!({"type": "control_response", "response": {"subtype": "success", "request_id": request_id, "response": answer}}));
        self.after_answer(o);
        o.ev(ChatEventKind::State { state: self.working_or_idle() });
        Ok(())
    }

    fn edits_free(&self) -> bool {
        matches!(self.permission_mode.as_str(), "acceptEdits" | "bypassPermissions")
    }

    fn shell_request(&self, request_id: &str) -> Option<String> {
        let p = self.perms.get(request_id).filter(|p| !p.question && p.tool == "Bash")?;
        // A background run is judged as nothing: the person decides (what runs later isn't watched).
        if p.input["run_in_background"].as_bool() == Some(true) {
            return None;
        }
        Some(p.input["command"].as_str()?.to_string())
    }

    fn allow_judged(&mut self, request_id: &str, command: &str, o: &mut Out) -> Result<()> {
        let Some(p) = self.perms.remove(request_id) else { bail!("no pending permission request {request_id}") };
        let mut input = p.input;
        input["command"] = json!(command);
        o.write(&json!({"type": "control_response", "response": {"subtype": "success", "request_id": request_id, "response": {"behavior": "allow", "updatedInput": input}}}));
        self.after_answer(o);
        o.ev(ChatEventKind::State { state: self.working_or_idle() });
        Ok(())
    }

    fn respond_question(&mut self, request_id: &str, answers: &[Vec<String>], o: &mut Out) -> Result<()> {
        if !self.perms.get(request_id).is_some_and(|p| p.question) {
            bail!("no pending question {request_id}");
        }
        let p = self.perms.get(request_id).expect("checked");
        // Observed (Claude Code 2.1.x): `updatedInput.answers` maps each
        // question's text to its answer; several picks are joined with ", ",
        // a typed answer is passed as is. The tool result then reads
        // `"<question>"="<answer>"` for the model.
        let mut map = serde_json::Map::new();
        for (q, a) in p.input["questions"].as_array().into_iter().flatten().zip(answers) {
            let text: Vec<&str> = a.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
            if let (Some(qt), false) = (q["question"].as_str(), text.is_empty()) {
                map.insert(qt.to_string(), Value::String(text.join(", ")));
            }
        }
        if map.is_empty() {
            bail!("answer at least one question, or decline");
        }
        let mut input = p.input.clone();
        input["answers"] = Value::Object(map);
        self.perms.remove(request_id);
        let answer = json!({"behavior": "allow", "updatedInput": input});
        o.write(&json!({"type": "control_response", "response": {"subtype": "success", "request_id": request_id, "response": answer}}));
        self.after_answer(o);
        o.ev(ChatEventKind::State { state: self.working_or_idle() });
        Ok(())
    }

    fn on_exit(&mut self, o: &mut Out) {
        self.perms.clear();
        self.cut = None;
        self.auto_turn = false;
        self.notes.unused(|_| true, o);
        if !self.cmds.is_empty() {
            self.cmds.clear();
            o.ev(ChatEventKind::TurnEnd { duration_ms: 0, ok: false });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::testutil::replay;

    fn opts() -> ChatOptions {
        ChatOptions { provider: Provider::Claude, cwd: "/work".into(), resume: None, model: Some("haiku".into()), permission_mode: None, ladder: None, context: None, account: None, fork: None, safe_commands: None, effort: None, ultracode: None }
    }

    fn kinds(evs: &[ChatEventKind]) -> Vec<String> {
        evs.iter().map(|e| serde_json::to_value(e).unwrap()["type"].as_str().unwrap().to_string()).collect()
    }

    /// Claude Platform: an API-key chat reports each turn's cost (from the CLI's cumulative count), keeps its rate
    /// limits out of plan usage, and warns when the CLI didn't take the key; a subscription chat does none of that.
    #[test]
    fn api_key_chats_count_cost_and_check_the_key_source() {
        let init = |src: &str| json!({"type": "system", "subtype": "init", "session_id": "s1", "model": "claude-haiku-5-5", "permissionMode": "default", "apiKeySource": src}).to_string();
        let result = |c: f64| json!({"type": "result", "subtype": "success", "is_error": false, "duration_ms": 10, "total_cost_usd": c}).to_string();
        let warn = |o: &Out| o.events.iter().any(|e| matches!(e, ChatEventKind::Notice { level: NoticeLevel::Warn, text, .. } if text.contains("Claude Platform")));
        let costs = |o: &Out| o.events.iter().filter_map(|e| if let ChatEventKind::Cost { usd } = e { Some(*usd) } else { None }).collect::<Vec<_>>();

        let mut c = Claude::new(&ChatOptions { account: Some("aaa111".into()), ..opts() });
        let mut o = Out::default();
        c.on_line(&init("apiKeyHelper"), &mut o);
        assert!(!warn(&o));
        let mut o = Out::default();
        c.on_line(&init("ANTHROPIC_API_KEY"), &mut o);
        assert!(warn(&o), "a key from the environment is not the chat's helper");
        let mut o = Out::default();
        c.on_line(&result(0.25), &mut o);
        c.on_line(&result(0.75), &mut o);
        c.on_line(&result(0.75), &mut o);
        assert_eq!(costs(&o), vec![0.25, 0.5], "per turn, nothing for a turn that cost nothing");
        let mut o = Out::default();
        c.on_line(&init("none"), &mut o);
        assert!(warn(&o), "the CLI used something else: say so");

        let mut s = Claude::new(&opts());
        let mut o = Out::default();
        s.on_line(&init("none"), &mut o);
        s.on_line(&result(0.25), &mut o);
        assert!(!warn(&o) && costs(&o).is_empty());
        let mut o = Out::default();
        s.on_line(&init("ANTHROPIC_API_KEY"), &mut o);
        assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::Notice { level: NoticeLevel::Info, text, .. } if text.contains("not your subscription"))));
    }

    #[test]
    fn args_pin_session_id_and_route_permissions_to_us() {
        let c = Claude::new(&opts());
        let a = c.args();
        let has = |x: &str, y: &str| a.windows(2).any(|w| w[0] == x && w[1] == y);
        assert!(has("--permission-prompt-tool", "stdio"));
        assert!(has("--session-id", &c.session_id));
        assert!(has("--model", "haiku"));
        assert!(!a.contains(&"--permission-mode".to_string()));
        assert!(!c.args_for(false).contains(&BYPASS_SWITCH.to_string()), "a CLI that doesn't know the flag never gets it");
        let a = c.args_for(true);
        assert!(a.contains(&BYPASS_SWITCH.to_string()), "Bypass must stay switchable");
        assert!(help_has_bypass_switch("  --allow-dangerously-skip-permissions  Enable bypassing all permission checks\n"));
        assert!(!help_has_bypass_switch("  --dangerously-skip-permissions        Bypass all permission checks.\n"));
        assert!(!a.contains(&"--dangerously-skip-permissions".to_string()));
        let mut r = opts();
        r.resume = Some("abc".into());
        r.permission_mode = Some("plan".into());
        let a = Claude::new(&r).args();
        assert!(a.windows(2).any(|w| w[0] == "--resume" && w[1] == "abc"));
        assert!(a.windows(2).any(|w| w[0] == "--permission-mode" && w[1] == "plan"));
        assert!(!a.contains(&"--session-id".to_string()));
        assert!(!a.contains(&"--resume-session-at".to_string()));
    }

    /// A rewind's restart resumes up to the message once; the restart after it resumes the whole conversation.
    #[test]
    fn a_rewind_resumes_at_its_message_once() {
        let mut r = opts();
        r.resume = Some("rewind-session-1".into());
        resume_at_once("rewind-session-1", "msg-42");
        let a = Claude::new(&r).args();
        assert!(a.windows(2).any(|w| w[0] == "--resume" && w[1] == "rewind-session-1"));
        assert!(a.windows(2).any(|w| w[0] == "--resume-session-at" && w[1] == "msg-42"));
        let a = Claude::new(&r).args();
        assert!(!a.contains(&"--resume-session-at".to_string()), "taken once");
    }

    /// CHAT_SPEC "Carrying a chat on": a fork resumes the source with `--fork-session` and a session id of its own
    /// (pinned up front), and `--resume-session-at` only when forking from a turn.
    #[test]
    fn fork_args_and_fork_points() {
        let src = "3f0c2d1e-0000-4000-8000-0000000000aa";
        let c = Claude::new(&ChatOptions { resume: Some(src.into()), fork: Some(Fork { at: Some("u-2".into()) }), ..opts() });
        let a = c.args();
        let has = |x: &str, y: &str| a.windows(2).any(|w| w[0] == x && w[1] == y);
        assert_ne!(c.session_id, src, "a conversation of its own");
        assert!(has("--resume", src) && a.contains(&"--fork-session".to_string()) && has("--session-id", &c.session_id));
        assert!(has("--resume-session-at", "u-2"));
        let whole = Claude::new(&ChatOptions { resume: Some(src.into()), fork: Some(Fork::default()), ..opts() }).args();
        assert!(whole.contains(&"--fork-session".to_string()) && !whole.contains(&"--resume-session-at".to_string()));
        // A fork without a source is just a new chat.
        let none = Claude::new(&ChatOptions { fork: Some(Fork::default()), ..opts() }).args();
        assert!(!none.contains(&"--fork-session".to_string()) && !none.contains(&"--resume".to_string()));
        // The turn's last main-thread assistant record is its fork point; a subagent's never is; a failed turn has none.
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        for l in [
            json!({"type": "assistant", "uuid": "u-1", "parent_tool_use_id": null, "message": {"id": "m1", "model": "x", "content": [{"type": "tool_use", "id": "t1", "name": "Task", "input": {}}]}}),
            json!({"type": "assistant", "uuid": "u-sub", "parent_tool_use_id": "t1", "message": {"id": "m2", "model": "x", "content": [{"type": "text", "text": "sub"}]}}),
            json!({"type": "assistant", "uuid": "u-2", "parent_tool_use_id": null, "message": {"id": "m3", "model": "x", "content": [{"type": "text", "text": "done"}]}}),
            json!({"type": "result", "subtype": "success", "is_error": false, "duration_ms": 5, "result": "done"}),
        ] {
            c.on_line(&l.to_string(), &mut o);
        }
        let pts: Vec<&str> = o.events.iter().filter_map(|e| if let ChatEventKind::ForkPoint { at } = e { Some(at.as_str()) } else { None }).collect();
        assert_eq!(pts, ["u-2"]);
        let at = o.events.iter().position(|e| matches!(e, ChatEventKind::ForkPoint { .. })).unwrap();
        assert!(matches!(o.events[at + 1], ChatEventKind::TurnEnd { ok: true, .. }), "right before its turn_end");
        let mut o = Out::default();
        c.on_line(&json!({"type": "assistant", "uuid": "u-3", "parent_tool_use_id": null, "message": {"id": "m4", "model": "x", "content": [{"type": "text", "text": "x"}]}}).to_string(), &mut o);
        c.on_line(&json!({"type": "result", "subtype": "error_during_execution", "is_error": true, "duration_ms": 5}).to_string(), &mut o);
        assert!(!o.events.iter().any(|e| matches!(e, ChatEventKind::ForkPoint { .. })));
    }

    #[test]
    fn mcp_servers_ride_in_a_private_file_not_on_the_command_line() {
        use std::os::unix::fs::PermissionsExt;
        let servers = [super::super::McpServer {
            name: "coool-device".into(),
            command: "/Applications/coool.app/Contents/MacOS/coool".into(),
            args: vec!["--coool-device-mcp".into()],
            env: vec![("COOOL_DEVICE_TOKEN".into(), "secret-t\"1".into())],
            allow_all: true,
            tool_timeout_sec: Some(900),
        }];
        let path = mcp_config_path(usize::MAX).unwrap();
        assert!(mcp_args(&[], &path).is_empty());
        let a = mcp_args(&servers, &path);
        assert_eq!(a, vec![format!("--mcp-config={}", path.display()), "--allowedTools=mcp__coool-device".to_string()]);
        assert!(!a.iter().any(|x| x.contains("secret")), "the token is on the command line: {a:?}");
        // The file: this user's only, in a folder of this user's only, with the token in the server's env.
        std::fs::write(&path, "stale").unwrap();
        write_mcp_config(&path, &servers).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(path.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
        let cfg: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let s = &cfg["mcpServers"]["coool-device"];
        assert_eq!(s["command"], "/Applications/coool.app/Contents/MacOS/coool");
        assert_eq!(s["args"][0], "--coool-device-mcp");
        assert_eq!(s["env"]["COOOL_DEVICE_TOKEN"], "secret-t\"1");
        std::fs::remove_file(&path).unwrap();
    }

    /// Real run: initialize, a Write that needs permission (allowed), then a
    /// subagent (Agent tool) whose Bash call nests under it.
    #[test]
    fn fixture_permission_and_subagent() {
        let mut c = Claude::new(&opts());
        let evs = replay(&mut c, include_str!("fixtures/claude_permission_subagent.jsonl"));
        let k = kinds(&evs);
        assert_eq!(k[0], "ready");
        let ChatEventKind::Ready { slash_commands, models, agents, .. } = &evs[0] else { panic!() };
        assert!(slash_commands.iter().any(|c| c.name == "compact"));
        assert!(!slash_commands.iter().any(|c| c.name.starts_with("__")));
        assert!(models.iter().any(|m| m.id == "haiku"));
        assert!(agents.iter().any(|a| a == "general-purpose"));

        // Permission request for Write, with a usable summary and input.
        let perm = evs.iter().find_map(|e| match e {
            ChatEventKind::PermissionRequest { request_id, tool, summary, input, .. } => Some((request_id.clone(), tool.clone(), summary.clone(), input.clone())),
            _ => None,
        });
        let (rid, tool, summary, input) = perm.expect("permission_request");
        assert_eq!(tool, "Write");
        assert!(summary.starts_with("Write · "), "{summary}");
        assert_eq!(input["content"], "ok");
        assert!(c.perms.is_empty() || c.perms.contains_key(&rid));

        // Subagent: Agent tool_start at top level, its Bash nests under it.
        let tools: Vec<(String, String, Option<String>)> = evs
            .iter()
            .filter_map(|e| match e {
                ChatEventKind::ToolStart { id, name, parent_tool_id, .. } => Some((id.clone(), name.clone(), parent_tool_id.clone())),
                _ => None,
            })
            .collect();
        let agent = tools.iter().find(|t| t.1 == "Agent").expect("Agent tool");
        assert_eq!(agent.2, None);
        let bash = tools.iter().find(|t| t.1 == "Bash").expect("subagent Bash");
        assert_eq!(bash.2.as_deref(), Some(agent.0.as_str()));
        assert!(evs.iter().any(|e| matches!(e, ChatEventKind::ToolEnd { id, ok: true, .. } if *id == bash.0)));

        // Streamed text matches the final block it is replaced by.
        for (mid, full) in evs.iter().filter_map(|e| match e {
            ChatEventKind::AssistantMessage { id, text, parent_tool_id: None, .. } => Some((id.clone(), text.clone())),
            _ => None,
        }) {
            let streamed: String = evs
                .iter()
                .filter_map(|e| match e {
                    ChatEventKind::TextDelta { message_id, text, .. } if *message_id == mid => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(streamed, full);
        }
        // Subagent text arrives as final messages with the parent set.
        assert!(evs.iter().any(|e| matches!(e, ChatEventKind::AssistantMessage { parent_tool_id: Some(p), .. } if *p == agent.0)));

        // Allow once, deny, always (the CLI's suggestion: acceptEdits for the
        // session, announced in a new `ready`), then the subagent turn.
        assert_eq!(k.iter().filter(|t| *t == "permission_request").count(), 3);
        assert_eq!(k.iter().filter(|t| *t == "turn_end").count(), 4);
        assert!(evs.iter().all(|e| !matches!(e, ChatEventKind::TurnEnd { ok: false, .. })));
        assert!(evs.iter().any(|e| matches!(e, ChatEventKind::ToolEnd { ok: false, .. })), "the denied Write");
        assert!(evs.iter().any(|e| matches!(e, ChatEventKind::Ready { permission_mode, .. } if permission_mode == "acceptEdits")));
        let u = evs.iter().rev().find_map(|e| match e {
            ChatEventKind::Usage { model, tokens, context_window } => Some((model.clone(), tokens.clone(), *context_window)),
            _ => None,
        });
        let (model, tokens, window) = u.expect("usage");
        assert_eq!(model, "claude-haiku-5-5");
        assert!(tokens.output > 0 && tokens.context > 0);
        assert_eq!(window, Some(1_000_000));
        assert!(c.cmds.is_empty());
        assert_eq!(c.working_or_idle(), ChatState::Idle);
    }

    /// CHAT_SPEC "Effort": read once the CLI is up, switched live, read again after a typed `/effort`.
    #[test]
    fn effort_is_read_switched_and_kept() {
        let mut c = Claude::new(&ChatOptions { effort: Some("max".into()), ultracode: Some(true), ..opts() });
        let mut o = Out::default();
        c.start(&mut o);
        let w = |o: &Out| o.writes.iter().map(|l| serde_json::from_str::<Value>(l).unwrap()).filter(|v| v["request_id"].as_str().is_some_and(|i| i.starts_with("coool-effort-"))).collect::<Vec<_>>();
        assert_eq!(w(&o)[0]["request"], json!({"subtype": "apply_flag_settings", "settings": {"effortLevel": "max", "ultracode": true}}), "a restart starts with the pick");
        let answer = |id: &str, r: Value| json!({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": r}}).to_string();
        let mut o = Out::default();
        c.on_line(&answer("coool-1", json!({"models": [{"value": "opus", "resolvedModel": "claude-opus-5-6", "displayName": "Opus", "supportedEffortLevels": ["low", "high", "max"]}]})), &mut o);
        let ask = w(&o)[0]["request_id"].as_str().unwrap().to_string();
        assert_eq!(w(&o)[0]["request"]["subtype"], "get_settings");
        let mut o = Out::default();
        c.on_line(&answer(&ask, json!({"applied": {"model": "claude-opus-5-6", "effort": "max", "ultracode": true, "ultracodeAvailable": true}})), &mut o);
        assert!(o.events.is_empty(), "`ready` comes first");
        c.on_line(&answer("coool-2", json!({"model": "claude-opus-5-6"})), &mut o);
        assert!(matches!(o.events[0], ChatEventKind::Ready { .. }));
        assert_eq!(o.events[1], ChatEventKind::Effort { level: Some("max".into()), levels: vec!["low".into(), "high".into(), "max".into()], ultracode: Some(true) });
        // A new level keeps ultracode on.
        let mut o = Out::default();
        c.set_effort(Some("low"), None, &mut o).unwrap();
        assert_eq!(w(&o)[0]["request"]["settings"], json!({"effortLevel": "low", "ultracode": true}));
        // Only what is picked is sent.
        let mut o = Out::default();
        c.set_effort(None, Some(false), &mut o).unwrap();
        assert_eq!(w(&o)[0]["request"]["settings"], json!({"ultracode": false}));
        let mut o = Out::default();
        c.set_effort(Some("low"), None, &mut o).unwrap();
        assert_eq!(w(&o)[0]["request"]["settings"], json!({"effortLevel": "low"}), "off stays off");
        // A CLI without the read says nothing at all.
        c.effort_request(json!({}), Pending::Effort, &mut o);
        let id = w(&o).last().unwrap()["request_id"].as_str().unwrap().to_string();
        let mut o = Out::default();
        c.on_line(&json!({"type": "control_response", "response": {"subtype": "error", "request_id": id, "error": "unknown"}}).to_string(), &mut o);
        assert!(o.events.is_empty(), "{:?}", o.events);
        // Typed in the chat.
        c.send("/effort low", &[], &mut o).unwrap();
        let mut o = Out::default();
        c.on_result(&json!({"type": "result", "subtype": "success", "result": "Set"}), &mut o);
        assert_eq!(w(&o)[0]["request"]["subtype"], "get_settings");
    }

    /// Real run: a turn interrupted mid-stream, then set_model and
    /// set_permission_mode, then a turn on the new model.
    #[test]
    fn artifact_publish_ends_with_its_artifact() {
        let mut c = Claude::new(&opts());
        let use_ = |id: &str, input: &str| format!(r#"{{"type":"assistant","message":{{"id":"m-{id}","model":"claude-x","content":[{{"type":"tool_use","id":"{id}","name":"Artifact","input":{input}}}]}}}}"#);
        let result = |id: &str, text: &str| format!(r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}","content":{}}}]}}}}"#, serde_json::to_string(text).unwrap());
        let lines = [
            use_("q", r#"{"action":"quickstart","intent":"other"}"#),
            result("q", "Quickstart. …"),
            use_("p", r#"{"file_path":"/x/rehber/p2s-sensor-rehberi.html","files":{"th-kart.jpg":"/x/rehber/th-kart.jpg"},"icon":"wrench"}"#),
            result("p", "Published /x/rehber/p2s-sensor-rehberi.html at https://claude.ai/artifact/2z4giSyysLF1DLHG4j2bLD (Version 3, version id 1-a) Icon: \"wrench\".\n\nMore."),
        ];
        let mut o = Out::default();
        for l in &lines {
            c.on_line(l, &mut o);
        }
        let evs = o.events;
        let ends: Vec<(String, Option<Box<crate::artifact::ArtifactInfo>>)> = evs.iter().filter_map(|e| if let ChatEventKind::ToolEnd { id, artifact, .. } = e { Some((id.clone(), artifact.clone())) } else { None }).collect();
        assert_eq!(ends.len(), 2);
        assert!(ends[0].1.is_none(), "quickstart is a plain step");
        let a = ends[1].1.as_ref().expect("the publish carries its artifact");
        assert_eq!((a.url.as_str(), a.version, a.icon.as_deref()), ("https://claude.ai/artifact/2z4giSyysLF1DLHG4j2bLD", Some(3), Some("wrench")));
        assert_eq!(a.files["th-kart.jpg"], "/x/rehber/th-kart.jpg");
        assert_eq!(a.title, "p2s-sensor-rehberi.html");
    }

    #[test]
    fn fixture_interrupt_and_model_switch() {
        let mut c = Claude::new(&opts());
        let evs = replay(&mut c, include_str!("fixtures/claude_interrupt_set_model.jsonl"));
        let ends: Vec<bool> = evs.iter().filter_map(|e| if let ChatEventKind::TurnEnd { ok, .. } = e { Some(*ok) } else { None }).collect();
        assert!(ends.contains(&false), "the interrupted turn ends not ok");
        // Interrupt is not reported as an error.
        assert!(!evs.iter().any(|e| matches!(e, ChatEventKind::Notice { level: NoticeLevel::Error, .. })));
        let readies: Vec<(String, String)> = evs
            .iter()
            .filter_map(|e| if let ChatEventKind::Ready { model, permission_mode, .. } = e { Some((model.clone(), permission_mode.clone())) } else { None })
            .collect();
        assert!(readies.iter().any(|(m, _)| m == "claude-haiku-4-5-20251001"), "{readies:?}");
        assert_eq!(readies.last().unwrap().1, "acceptEdits");
        let last_text = evs.iter().rev().find_map(|e| if let ChatEventKind::AssistantMessage { text, model, .. } = e { Some((text.clone(), model.clone())) } else { None });
        assert_eq!(last_text, Some(("ok".into(), "claude-haiku-4-5-20251001".into())));
    }

    /// Real run: local slash commands in stream-json mode.
    #[test]
    fn fixture_slash_commands() {
        let mut c = Claude::new(&opts());
        let evs = replay(&mut c, include_str!("fixtures/claude_slash_commands.jsonl"));
        let notices: Vec<(String, bool)> = evs
            .iter()
            .filter_map(|e| if let ChatEventKind::Notice { text, needs_terminal, .. } = e { Some((text.clone(), *needs_terminal)) } else { None })
            .collect();
        let term: Vec<&str> = notices.iter().filter(|n| n.1).map(|n| n.0.as_str()).collect();
        assert!(term.iter().any(|t| t.starts_with("/login")), "{term:?}");
        assert!(term.iter().any(|t| t.starts_with("/help")));
        // /context and /cost run and print, they are not terminal-only.
        assert!(notices.iter().any(|n| !n.1 && n.0.contains("Context Usage")));
        assert!(notices.iter().any(|n| !n.1 && n.0.starts_with("Set model to")));
        // The CLI's own list, from system/init.
        assert!(c.terminal_commands.iter().any(|t| t == "send-to-project"), "{:?}", c.terminal_commands);
        // Commands the CLI says need the TUI are answered locally, never sent.
        let mut o = Out::default();
        c.send("/doctor", &[], &mut o).unwrap();
        assert!(o.writes.is_empty());
        assert!(matches!(o.events[0], ChatEventKind::Notice { needs_terminal: true, .. }));
    }

    #[test]
    fn an_exact_answer_reaches_only_the_request_it_was_given_for() {
        let req = |cmd: &str, rule: &str| format!(r#"{{"type":"control_request","request_id":"r","request":{{"subtype":"can_use_tool","tool_name":"Bash","input":{{"command":"{cmd}"}},"permission_suggestions":[{{"type":"addRules","rules":[{{"toolName":"Bash","ruleContent":"{rule}"}}],"behavior":"allow","destination":"localSettings"}}]}}}}"#);
        let asked = |c: &mut Claude, l: &str| {
            let mut o = Out::default();
            c.on_line(l, &mut o);
            o.events.iter().find_map(|e| if let ChatEventKind::PermissionRequest { tool, input, remember, .. } = e { Some((ask_digest(tool, input), remember.clone())) } else { None }).unwrap()
        };
        let mut c = Claude::new(&opts());
        let (ask, offered) = asked(&mut c, &req("npm test", "npm test"));
        let option = offered.last().unwrap();
        for (cmd, rule) in [("rm -rf x", "npm test"), ("npm test", "npm *")] {
            asked(&mut c, &req(cmd, rule));
            let mut o = Out::default();
            assert!(answer_exact(&mut c, "r", &ask, option, &mut o).is_err() && o.writes.is_empty(), "{cmd} {rule}");
            assert!(c.perms.contains_key("r"), "still waits for its own answer");
        }
        asked(&mut c, &req("npm test", "npm test"));
        // Any field of the option counts, not only its id.
        let mut o = Out::default();
        let wider = RememberOption { rules: vec!["Bash".into()], ..option.clone() };
        assert!(answer_exact(&mut c, "r", &ask, &wider, &mut o).is_err());
        answer_exact(&mut c, "r", &ask, option, &mut o).unwrap();
        assert!(o.writes[0].contains("updatedPermissions"));
        assert!(answer_exact(&mut c, "r", &ask, option, &mut o).is_err(), "once");
    }

    /// The update is sent whole, so whatever sets two apart is part of the option, and what matters of it is said.
    #[test]
    fn an_option_is_its_exact_update() {
        let of = |s: Value| remember_options(&json!([s]), "/p").pop().unwrap().0;
        let add = json!({"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "ls"}], "behavior": "allow", "destination": "localSettings"});
        let mut replace = add.clone();
        replace["type"] = json!("replaceRules");
        let (a, r) = (of(add.clone()), of(replace));
        assert!(a.update != r.update && a != r);
        assert_eq!((a.label.as_str(), r.label.as_str()), ("Always allow `ls` in this project", "Always allow only `ls` in this project"));
        assert!(r.detail.starts_with("Replaces every rule already allowed there.") && !a.detail.contains("Replaces"));
        // Something no word of the option says.
        let mut more = add;
        more["extra"] = json!(true);
        let m = of(more);
        assert!(m.label == a.label && m.update != a.update);
        // The answer names the option: another update under the same words is refused.
        let mut c = Claude::new(&opts());
        let ask = |extra: &str| format!(r#"{{"type":"control_request","request_id":"r","request":{{"subtype":"can_use_tool","tool_name":"Bash","input":{{"command":"ls"}},"permission_suggestions":[{{"type":"addRules","rules":[{{"toolName":"Bash","ruleContent":"ls"}}],"behavior":"allow","destination":"localSettings"{extra}}}]}}}}"#);
        let mut o = Out::default();
        c.on_line(&ask(""), &mut o);
        let (digest, offered) = c.asked("r").unwrap();
        c.on_line(&ask(r#","extra":true"#), &mut o);
        assert!(answer_exact(&mut c, "r", &digest, offered.last().unwrap(), &mut Out::default()).is_err());
    }

    /// As Claude Code 2.1.355 writes an MCP call's result: the server's `_meta` in `tool_use_result`.
    #[test]
    fn a_result_carries_the_servers_picture_record() {
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        let line = |id: &str, meta: &str, err: bool| format!(r#"{{"type":"user","message":{{"role":"user","content":[{{"tool_use_id":"{id}","type":"tool_result","is_error":{err},"content":[{{"type":"text","text":"Screenshot saved: /c/shot-1.png"}}]}}]}},"parent_tool_use_id":null,"tool_use_result":{{"content":[],"_meta":{meta}}}}}"#);
        let meta = r#"{"sh.coool/pictures":{"own":true,"list":[{"key":"0123456789abcdef","name":"shot-1.png","path":"/c/shot-1.png"}]}}"#;
        for l in [line("a", meta, false), line("b", "{}", false), line("c", meta, true)] {
            c.on_line(&l, &mut o);
        }
        let got: Vec<_> = o.events.iter().filter_map(|e| if let ChatEventKind::ToolEnd { pictures, .. } = e { Some(pictures.as_ref().map(|p| (p.own, p.list.len()))) } else { None }).collect();
        assert_eq!(got, [Some((true, 1)), None, None]);
    }

    #[test]
    fn permission_answers() {
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        let req = |id: &str, sugg: &str| format!(r#"{{"type":"control_request","request_id":"{id}","request":{{"subtype":"can_use_tool","tool_name":"Bash","input":{{"command":"rm x"}},"permission_suggestions":{sugg}}}}}"#);
        c.on_line(&req("p1", r#"[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"rm x"}],"behavior":"allow","destination":"localSettings"}]"#), &mut o);
        c.on_line(&req("p2", "[]"), &mut o);
        c.on_line(&req("p3", "null"), &mut o);
        c.on_line(&req("p4", r#"[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"rm x"}],"behavior":"allow","destination":"localSettings"}]"#), &mut o);
        assert!(matches!(o.events.last(), Some(ChatEventKind::State { state: ChatState::WaitingPermission })));
        let mut o = Out::default();
        // Legacy `always` takes the this-chat twin, never the saved rule.
        c.respond_permission("p1", true, true, &mut o).unwrap();
        // Nothing to remember: `always` allows once.
        c.respond_permission("p2", true, true, &mut o).unwrap();
        c.respond_permission("p3", false, false, &mut o).unwrap();
        assert!(c.respond_permission("p3", true, false, &mut o).is_err());
        assert!(c.respond_permission_remember("p4", "9", &mut o).is_err(), "unknown option");
        c.respond_permission_remember("p4", "1", &mut o).unwrap();
        let w: Vec<Value> = o.writes.iter().map(|w| serde_json::from_str(w).unwrap()).collect();
        assert_eq!(w[0]["response"]["request_id"], "p1");
        let up = &w[0]["response"]["response"]["updatedPermissions"];
        assert_eq!(up[0]["rules"][0]["ruleContent"], "rm x");
        assert_eq!(up[0]["destination"], "session");
        assert_eq!(w[0]["response"]["response"]["updatedInput"]["command"], "rm x");
        assert!(w[1]["response"]["response"]["updatedPermissions"].is_null());
        assert_eq!(w[1]["response"]["response"]["behavior"], "allow");
        assert_eq!(w[2]["response"]["response"]["behavior"], "deny");
        assert!(w[2]["response"]["response"]["updatedPermissions"].is_null());
        assert_eq!(w[3]["response"]["response"]["updatedPermissions"][0]["destination"], "localSettings");
    }

    /// `permission_suggestions` exactly as Claude Code 2.1.325 sent them (haiku, a
    /// throwaway folder), and the options they become.
    #[test]
    fn remember_options_from_observed_suggestions() {
        let opts = |s: &str| remember_options(&serde_json::from_str(s).unwrap(), "/tmp/demo");
        // Write -> acceptEdits for the session: one chat-only mode switch.
        let w = opts(r#"[{"type":"setMode","mode":"acceptEdits","destination":"session"}]"#);
        assert_eq!(w.len(), 1);
        assert_eq!((w[0].0.label.as_str(), w[0].0.scope, w[0].0.mode.as_deref(), w[0].0.file.as_deref()), ("Allow all edits in this chat", RememberScope::Chat, Some("acceptEdits"), None));
        assert!(w[0].0.detail.contains("Accept edits"), "{}", w[0].0.detail);
        // Bash `npm test` -> a rule saved to localSettings: chat twin first.
        let b = opts(r#"[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"npm test *"}],"behavior":"allow","destination":"localSettings"}]"#);
        let labels: Vec<&str> = b.iter().map(|o| o.0.label.as_str()).collect();
        assert_eq!(labels, ["Allow `npm test` commands in this chat", "Always allow `npm test` commands in this project"]);
        assert_eq!((b[0].0.scope, b[1].0.scope), (RememberScope::Chat, RememberScope::Project));
        assert_eq!(b[1].0.file.as_deref(), Some(".claude/settings.local.json"));
        assert!(b[1].0.detail.contains(".claude/settings.local.json") && b[1].0.detail.contains("outside coool"));
        assert_eq!(b[0].0.rules, ["Bash(npm test *)"]);
        assert_eq!(b[0].1[0]["destination"], "session");
        assert_eq!(b[1].1[0]["destination"], "localSettings");
        assert_eq!((b[0].0.id.as_str(), b[1].0.id.as_str()), ("0", "1"));
        // Read outside the folder: two session rules (path and its realpath) -> one option.
        let r = opts(r#"[{"type":"addRules","rules":[{"toolName":"Read","ruleContent":"//etc/**"}],"behavior":"allow","destination":"session"},{"type":"addRules","rules":[{"toolName":"Read","ruleContent":"//private/etc/**"}],"behavior":"allow","destination":"session"}]"#);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].0.label, "Allow reading /etc and reading /private/etc in this chat");
        assert_eq!(r[0].1.as_array().unwrap().len(), 2);
        // WebFetch -> a domain rule saved to localSettings.
        let f = opts(r#"[{"type":"addRules","destination":"localSettings","rules":[{"toolName":"WebFetch","ruleContent":"domain:example.com"}],"behavior":"allow"}]"#);
        assert_eq!(f[1].0.label, "Always allow fetching from example.com in this project");
        // A compound command: one rule per part, applied together.
        let m = opts(r#"[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"mkdir sub *"},{"toolName":"Bash","ruleContent":"touch sub/a"}],"behavior":"allow","destination":"localSettings"}]"#);
        assert_eq!(m[0].0.label, "Allow `mkdir sub` commands and `touch sub/a` in this chat");
        // Nothing offered, or nothing that allows: no options.
        assert!(opts("[]").is_empty() && opts("null").is_empty());
        assert!(opts(r#"[{"type":"addRules","rules":[{"toolName":"Bash"}],"behavior":"deny","destination":"session"}]"#).is_empty());
        // Bash `touch e.txt` in a /tmp folder (observed): a session bundle of the
        // folder's realpath + acceptEdits, and the saved rule. The exact-command
        // twin comes first, then the mode switch, then the saved rule.
        let t = opts(r#"[{"type":"addDirectories","directories":["/private/tmp/demo"],"destination":"session"},{"type":"setMode","mode":"acceptEdits","destination":"session"},{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"touch e.txt"}],"behavior":"allow","destination":"localSettings"}]"#);
        let labels: Vec<&str> = t.iter().map(|o| o.0.label.as_str()).collect();
        assert_eq!(labels, ["Allow `touch e.txt` in this chat", "Allow all edits in this chat", "Always allow `touch e.txt` in this project"]);
        assert!(t[1].0.detail.contains("Also allows working in this folder"), "{}", t[1].0.detail);
        assert_eq!(t[1].1.as_array().unwrap().len(), 2);
        assert_eq!(t.iter().map(|o| o.0.id.as_str()).collect::<Vec<_>>(), ["0", "1", "2"]);
        // User settings say so.
        let u = opts(r#"[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"ls"}],"behavior":"allow","destination":"userSettings"}]"#);
        assert_eq!((u[1].0.scope, u[1].0.label.as_str()), (RememberScope::User, "Always allow `ls` in every project"));
    }

    /// Claude Code 2.1.329 on `--resume` of a session it doesn't have: one `result` before any `initialize` answer,
    /// then exit 1. The chat ends as not opened; a prompt typed meanwhile is reported as not sent.
    #[test]
    fn failed_resume_ends_the_chat_and_returns_the_prompt() {
        let mut c = Claude::new(&ChatOptions { resume: Some("3f0c2d1e-0000-4000-8000-000000000001".into()), ..opts() });
        let mut o = Out::default();
        c.start(&mut o);
        c.send("hey", &[], &mut o).unwrap();
        let mut o = Out::default();
        c.on_line(r#"{"type":"result","subtype":"error_during_execution","duration_ms":0,"is_error":true,"num_turns":0,"session_id":"3f0c2d1e-0000-4000-8000-000000000001","errors":["No conversation found with session ID: 3f0c2d1e-0000-4000-8000-000000000001"]}"#, &mut o);
        let ChatEventKind::OpenFailed { error, reason, resumed, unsent, .. } = &o.events[0] else { panic!("{:?}", o.events) };
        assert!(error.starts_with("No conversation found"));
        assert_eq!((*reason, *resumed), (OpenFailure::NotFound, true));
        assert_eq!(unsent, &vec![UnsentPrompt { id: "u1".into(), text: "hey".into() }]);
        assert!(!o.events.iter().any(|e| matches!(e, ChatEventKind::TurnEnd { .. } | ChatEventKind::Notice { .. })), "{:?}", o.events);
        assert!(matches!(o.events.last(), Some(ChatEventKind::State { state: ChatState::Idle })));
        assert!(o.close);
        assert!(c.send("again", &[], &mut o).unwrap_err().to_string().contains("couldn't be opened"));
        // Not a resume: an error result is an ordinary failed turn, as before.
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        c.send("hi", &[], &mut o).unwrap();
        c.on_line(r#"{"type":"result","subtype":"error_during_execution","is_error":true,"num_turns":0,"errors":["boom"]}"#, &mut o);
        assert!(!o.events.iter().any(|e| matches!(e, ChatEventKind::OpenFailed { .. })));
        assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::TurnEnd { ok: false, .. })));
    }

    #[test]
    fn login_error_is_reported_once_and_points_to_the_terminal() {
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        c.send("hi", &[], &mut o).unwrap();
        c.on_line(r#"{"type":"assistant","message":{"id":"x","model":"<synthetic>","content":[{"type":"text","text":"Not logged in · Please run /login"}]},"error":"authentication_failed"}"#, &mut o);
        c.on_line(r#"{"type":"result","subtype":"success","is_error":true,"duration_ms":5,"result":"Not logged in · Please run /login"}"#, &mut o);
        let notices: Vec<_> = o.events.iter().filter(|e| matches!(e, ChatEventKind::Notice { level: NoticeLevel::Error, needs_terminal: true, .. })).collect();
        assert_eq!(notices.len(), 1);
        assert!(matches!(o.events.last(), Some(ChatEventKind::State { state: ChatState::Idle })));
    }

    /// Shapes observed from Claude Code 2.1.325: `can_use_tool` for
    /// `AskUserQuestion`, answered through `updatedInput.answers`.
    #[test]
    fn ask_user_question_becomes_a_question_and_is_answered() {
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        c.send("ask me", &[], &mut o).unwrap();
        let req = r#"{"type":"control_request","request_id":"q1","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","display_name":"AskUserQuestion","input":{"questions":[{"question":"Which fruits?","header":"Fruits","options":[{"label":"Apple","description":"Apple"},{"label":"Pear","description":"Pear"},{"label":"Plum","description":"Plum"}],"multiSelect":true},{"question":"Which size?","header":"Size","options":[{"label":"Small","description":""},{"label":"Large","description":""}],"multiSelect":false}]},"tool_use_id":"toolu_1","requires_user_interaction":true}}"#;
        let mut o = Out::default();
        c.on_line(req, &mut o);
        let ChatEventKind::Question { request_id, questions } = &o.events[0] else { panic!("{:?}", o.events) };
        assert_eq!(request_id, "q1");
        assert_eq!(questions.len(), 2);
        assert!(questions[0].multi_select && !questions[1].multi_select);
        assert_eq!((questions[0].header.as_str(), questions[0].options[1].label.as_str()), ("Fruits", "Pear"));
        assert!(matches!(o.events[1], ChatEventKind::State { state: ChatState::WaitingPermission }));
        assert!(!o.events.iter().any(|e| matches!(e, ChatEventKind::PermissionRequest { .. })));

        let mut o = Out::default();
        assert!(c.respond_question("q1", &[vec![], vec!["  ".into()]], &mut o).is_err(), "an empty answer is refused");
        c.respond_question("q1", &[vec!["Apple".into(), "Pear".into()], vec!["Large".into()]], &mut o).unwrap();
        let w: Value = serde_json::from_str(&o.writes[0]).unwrap();
        let r = &w["response"]["response"];
        assert_eq!(r["behavior"], "allow");
        assert_eq!(r["updatedInput"]["answers"], json!({"Which fruits?": "Apple, Pear", "Which size?": "Large"}));
        assert_eq!(r["updatedInput"]["questions"][0]["header"], "Fruits");
        assert!(matches!(o.events.last(), Some(ChatEventKind::State { state: ChatState::Working })));
        assert!(c.respond_question("q1", &[vec!["x".into()]], &mut o).is_err());

        // Declining goes through respond_permission.
        let mut o = Out::default();
        c.on_line(&req.replace("\"q1\"", "\"q2\""), &mut o);
        c.respond_permission("q2", false, false, &mut o).unwrap();
        let w: Value = serde_json::from_str(o.writes.last().unwrap()).unwrap();
        assert_eq!(w["response"]["response"], json!({"behavior": "deny", "message": "The user declined to answer."}));
        // A plain permission can't be answered as a question.
        c.on_line(r#"{"type":"control_request","request_id":"p1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}"#, &mut o);
        assert!(c.respond_question("p1", &[vec!["yes".into()]], &mut o).is_err());
    }

    #[test]
    fn commands_are_tagged_by_where_they_run() {
        let mut c = Claude::new(&opts());
        let evs = replay(&mut c, include_str!("fixtures/claude_slash_commands.jsonl"));
        let cmds = evs
            .iter()
            .rev()
            .find_map(|e| if let ChatEventKind::Commands { commands } = e { Some(commands.clone()) } else { None })
            .expect("commands event");
        let kind = |n: &str| cmds.iter().find(|c| c.name == n).map(|c| c.kind);
        assert!(cmds.len() > 60, "{}", cmds.len());
        assert_eq!(kind("compact"), Some(CommandKind::Command));
        assert_eq!(kind("doctor"), Some(CommandKind::Terminal));
        assert_eq!(kind("send-to-project"), Some(CommandKind::Terminal));
        assert_eq!(kind("dataviz"), Some(CommandKind::Skill));
        assert_eq!(kind("pdf"), Some(CommandKind::Skill));
        let clear = cmds.iter().find(|c| c.name == "clear").unwrap();
        assert!(clear.aliases.contains(&"reset".to_string()));
        assert!(!cmds.iter().any(|c| c.name.starts_with("__")));
        assert!(cmds.iter().find(|c| c.name == "effort").unwrap().argument_hint.contains("low"));
        // `ready` stays first; the commands follow it.
        assert!(matches!(evs[0], ChatEventKind::Ready { .. }));
        assert!(matches!(evs[1], ChatEventKind::Commands { .. }));
    }

    /// Skills are tagged in the very first `commands`, before any turn (from
    /// the startup `get_context_usage` answer, not `system/init`).
    #[test]
    fn skills_are_known_before_the_first_turn() {
        let mut c = Claude::new(&opts());
        c.skills.clear();
        let mut o = Out::default();
        c.start(&mut o);
        for l in include_str!("fixtures/claude_slash_commands.jsonl").lines() {
            let v: Value = serde_json::from_str(l).unwrap();
            if v["dir"] == "api" {
                break;
            }
            if v["dir"] == "out" {
                c.on_line(v["line"].as_str().unwrap(), &mut o);
            }
        }
        let cmds = o.events.iter().find_map(|e| if let ChatEventKind::Commands { commands } = e { Some(commands.clone()) } else { None }).expect("commands before the first turn");
        let kind = |n: &str| cmds.iter().find(|c| c.name == n).map(|c| c.kind);
        assert_eq!(kind("dataviz"), Some(CommandKind::Skill));
        assert_eq!(kind("compact"), Some(CommandKind::Command));
    }

    fn steers(evs: &[ChatEventKind]) -> Vec<(String, SteerState, Option<String>)> {
        evs.iter()
            .filter_map(|e| match e {
                ChatEventKind::Steer { text, state, tool_id, .. } => Some((text.clone(), *state, tool_id.clone())),
                _ => None,
            })
            .collect()
    }

    fn tool_ids(evs: &[ChatEventKind], name: &str) -> Vec<String> {
        evs.iter().filter_map(|e| if let ChatEventKind::ToolStart { id, name: n, parent_tool_id: None, .. } = e { (n == name).then(|| id.clone()) } else { None }).collect()
    }

    /// Real run (Claude Code 2.1.325, haiku): a note sent while the first
    /// `sleep` ran is taken in after it (`command_lifecycle` `started` right
    /// after that tool's result); a second one is withdrawn while the CLI holds
    /// it; then a `now` note cuts the next turn's first step and starts a turn.
    #[test]
    fn fixture_steer() {
        let mut c = Claude::new(&opts());
        let (evs, writes) = crate::chat::testutil::replay_full(&mut c, include_str!("fixtures/claude_steer.jsonl"));
        let bash = tool_ids(&evs, "Bash");
        let s = steers(&evs);
        let settled: Vec<_> = s.iter().filter(|x| x.1 != SteerState::Queued).collect();
        assert_eq!(settled.len(), 3, "{s:?}");
        assert_eq!((settled[0].0.as_str(), settled[0].1, settled[0].2.as_deref()), ("Also say apple.", SteerState::Cancelled, None));
        assert_eq!((settled[1].1, settled[1].2.as_deref()), (SteerState::PickedUp, Some(bash[0].as_str())));
        assert_eq!((settled[2].1, settled[2].2.as_deref()), (SteerState::Interrupted, Some(bash[3].as_str())));
        // Delivered notes are echoed as user messages marked as notes.
        let echoed: Vec<&str> = evs.iter().filter_map(|e| if let ChatEventKind::UserMessage { steer: true, text, .. } = e { Some(text.as_str()) } else { None }).collect();
        assert_eq!(echoed.len(), 2);
        // Wire: uuid'd user lines, one cancel_async_message, one interrupt.
        let w: Vec<Value> = writes.iter().map(|w| serde_json::from_str(w).unwrap()).collect();
        assert!(w.iter().filter(|w| w["type"] == "user").all(|w| w["uuid"].is_string()));
        assert_eq!(w.iter().filter(|w| w["request"]["subtype"] == "cancel_async_message").count(), 1);
        assert_eq!(w.iter().filter(|w| w["request"]["subtype"] == "interrupt").count(), 1);
        // A folded note gets no result of its own: the chat still ends idle.
        assert!(c.cmds.is_empty() && c.notes.list.is_empty());
        assert_eq!(c.working_or_idle(), ChatState::Idle);
        let ends: Vec<bool> = evs.iter().filter_map(|e| if let ChatEventKind::TurnEnd { ok, .. } = e { Some(*ok) } else { None }).collect();
        assert_eq!(ends, [true, false, true]);
        assert!(!evs.iter().any(|e| matches!(e, ChatEventKind::Notice { level: NoticeLevel::Error, .. })), "the cut is not an error");
    }

    fn line(v: Value) -> String {
        v.to_string()
    }

    fn started(uuid: &str) -> String {
        line(json!({"type": "command_lifecycle", "command_uuid": uuid, "state": "started"}))
    }

    #[test]
    fn compacting_status_starts_and_the_boundary_ends_it() {
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        let compacting = |o: &Out| o.events.iter().filter_map(|e| if let ChatEventKind::Compacting { active } = e { Some(*active) } else { None }).collect::<Vec<_>>();
        c.on_line(&line(json!({"type": "system", "subtype": "status", "status": "requesting"})), &mut o);
        c.on_line(&line(json!({"type": "system", "subtype": "status", "status": "compacting"})), &mut o);
        c.on_line(&line(json!({"type": "system", "subtype": "status", "status": "compacting"})), &mut o);
        assert_eq!(compacting(&o), [true]);
        c.on_line(&line(json!({"type": "system", "subtype": "compact_boundary", "compact_metadata": {"trigger": "manual", "pre_tokens": 1}})), &mut o);
        c.on_line(&line(json!({"type": "system", "subtype": "status", "status": null})), &mut o);
        assert_eq!(compacting(&o), [true, false]);
    }

    /// A prompt with attachments goes out as content blocks: the images first, then the text with a marker line per
    /// attachment; the echo carries the attachments and the text as typed.
    #[test]
    fn send_with_attachments_writes_image_blocks() {
        let (store, img, txt) = crate::chat::testutil::attach_fixture("claude");
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        c.send("describe", &[img.clone(), txt.clone()], &mut o).unwrap();
        let w: Value = serde_json::from_str(o.writes.last().unwrap()).unwrap();
        let content = &w["message"]["content"];
        assert_eq!(content[0]["type"], "image");
        assert_eq!(crate::attach::key_of(content[0]["source"]["data"].as_str().unwrap()), img.key.clone().unwrap());
        assert_eq!(content[1]["type"], "text");
        assert!(content[1]["text"].as_str().unwrap().contains(r#"name="notes.txt""#));
        assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::UserMessage { text, attachments, .. } if text == "describe" && attachments.len() == 2)));
        // A slash command with attachments is a prompt, and an image missing from the store refuses the send.
        let gone = crate::attach::Attachment { key: Some("ffffffffffffffff".into()), ..img };
        assert!(c.send("x", &[gone], &mut Out::default()).is_err());
        let _ = std::fs::remove_dir_all(store);
    }

    /// A note with attachments while a step runs: one user line of content blocks (the images, then the text with a
    /// marker line per attachment), taken in at the next step like any note; its echo carries the attachments.
    #[test]
    fn note_with_attachments_goes_in_whole_at_the_next_step() {
        let (store, img, txt) = crate::chat::testutil::attach_fixture("claude-note");
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        c.send("go", &[], &mut o).unwrap();
        let first = c.cmds[0].clone();
        c.on_line(&started(&first), &mut o);
        c.on_line(&line(json!({"type": "assistant", "message": {"id": "m", "model": "x", "content": [{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "ls"}}]}})), &mut o);
        let mut o = Out::default();
        c.steer("n1", "also this picture", false, &[img.clone(), txt], &mut o).unwrap();
        let w: Vec<Value> = o.writes.iter().map(|w| serde_json::from_str(w).unwrap()).collect();
        assert_eq!(w.len(), 1);
        assert_eq!((w[0]["type"].as_str(), w[0]["uuid"].as_str()), (Some("user"), Some("n1")));
        let content = &w[0]["message"]["content"];
        assert_eq!(content[0]["type"], "image");
        assert_eq!(crate::attach::key_of(content[0]["source"]["data"].as_str().unwrap()), img.key.clone().unwrap());
        assert!(content[1]["text"].as_str().unwrap().starts_with("also this picture\n\n<attachment kind=\"image\""));
        assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::Steer { state: SteerState::Queued, attachments, .. } if attachments.len() == 2)));
        // A text-only note is still plain text.
        let mut o = Out::default();
        c.steer("n2", "and text", false, &[], &mut o).unwrap();
        let w: Value = serde_json::from_str(&o.writes[0]).unwrap();
        assert_eq!(w["message"]["content"], "and text");
        // An image missing from the store refuses the note (nothing is half sent).
        let gone = crate::attach::Attachment { key: Some("ffffffffffffffff".into()), ..img };
        let mut o = Out::default();
        assert!(c.steer("n3", "x", false, &[gone], &mut o).is_err());
        assert!(o.writes.is_empty() && o.events.is_empty());
        let _ = std::fs::remove_dir_all(store);
    }

    /// Turn ends with no further step: the held note is not sent and ends
    /// unused; while a permission is pending notes wait, then go out.
    #[test]
    fn notes_wait_for_a_step_and_for_answers() {
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        c.send("go", &[], &mut o).unwrap();
        let first = c.cmds[0].clone();
        c.on_line(&started(&first), &mut o);
        // Streaming text, no step in flight: held by coool.
        c.steer("n1", "late note", false, &[], &mut o).unwrap();
        assert_eq!(o.writes.iter().filter(|w| w.contains("late note")).count(), 0);
        let mut o = Out::default();
        c.on_line(&line(json!({"type": "result", "subtype": "success", "is_error": false, "duration_ms": 1, "user_message_uuids": [first]})), &mut o);
        assert_eq!(steers(&o.events), [("late note".to_string(), SteerState::Unused, None)]);
        assert!(!o.writes.iter().any(|w| w.contains("late note")), "never sent");
        assert_eq!(c.working_or_idle(), ChatState::Idle);

        // A step asks for permission: the note (even `now`) waits for the answer.
        let mut o = Out::default();
        c.send("again", &[], &mut o).unwrap();
        c.on_line(&started(&c.cmds[0].clone()), &mut o);
        c.on_line(&line(json!({"type": "assistant", "message": {"id": "m", "model": "x", "content": [{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "touch a"}}]}})), &mut o);
        c.on_line(&line(json!({"type": "control_request", "request_id": "p1", "request": {"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "touch a"}}})), &mut o);
        let mut o = Out::default();
        c.steer("n2", "wait for it", true, &[], &mut o).unwrap();
        assert!(o.writes.is_empty(), "nothing sent, nothing interrupted");
        c.respond_permission("p1", true, false, &mut o).unwrap();
        let w: Vec<Value> = o.writes.iter().map(|w| serde_json::from_str(w).unwrap()).collect();
        assert_eq!(w.len(), 2);
        assert_eq!((w[1]["type"].as_str(), w[1]["uuid"].as_str()), (Some("user"), Some("n2")));
        // Taken in after that step.
        let mut o = Out::default();
        c.on_line(&line(json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": "ok"}]}})), &mut o);
        c.on_line(&started("n2"), &mut o);
        assert_eq!(steers(&o.events), [("wait for it".to_string(), SteerState::PickedUp, Some("t1".to_string()))]);
        assert!(c.cancel_steer("n2", &mut o).is_err(), "delivered");
    }

    /// Stop withdraws the notes the CLI holds (they end unused) and the ones
    /// coool holds end unused with the turn. An idle note is a prompt.
    #[test]
    fn stop_leaves_notes_unused_and_idle_note_is_a_prompt() {
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        c.send("go", &[], &mut o).unwrap();
        let first = c.cmds[0].clone();
        c.on_line(&started(&first), &mut o);
        c.on_line(&line(json!({"type": "assistant", "message": {"id": "m", "model": "x", "content": [{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "sleep 9"}}]}})), &mut o);
        c.steer("sent", "at the cli", false, &[], &mut o).unwrap();
        let mut o = Out::default();
        c.interrupt(&mut o).unwrap();
        let w: Vec<Value> = o.writes.iter().map(|w| serde_json::from_str(w).unwrap()).collect();
        assert_eq!(w.iter().map(|w| w["request"]["subtype"].as_str().unwrap_or("")).collect::<Vec<_>>(), ["cancel_async_message", "interrupt"]);
        let rid = w[0]["request_id"].as_str().unwrap();
        let mut o = Out::default();
        c.on_line(&line(json!({"type": "control_response", "response": {"subtype": "success", "request_id": rid, "response": {"cancelled": true}}})), &mut o);
        c.on_line(&line(json!({"type": "command_lifecycle", "command_uuid": "sent", "state": "cancelled"})), &mut o);
        assert_eq!(steers(&o.events), [("at the cli".to_string(), SteerState::Unused, None)], "once");
        c.on_line(&line(json!({"type": "result", "subtype": "error_during_execution", "is_error": true, "duration_ms": 1, "user_message_uuids": [first]})), &mut o);
        assert_eq!(c.working_or_idle(), ChatState::Idle);

        let mut o = Out::default();
        c.steer("idle", "hello", false, &[], &mut o).unwrap();
        let w: Value = serde_json::from_str(&o.writes[0]).unwrap();
        assert_eq!((w["uuid"].as_str(), w["message"]["content"].as_str()), (Some("idle"), Some("hello")));
        c.on_line(&started("idle"), &mut o);
        assert_eq!(steers(&o.events).last().unwrap().1, SteerState::PickedUp);
    }

    fn echoes(evs: &[ChatEventKind]) -> usize {
        evs.iter().filter(|e| matches!(e, ChatEventKind::UserMessage { steer: true, .. })).count()
    }

    /// A note written while the last step ran misses that step's boundary: the old turn's `result` doesn't list it,
    /// and the CLI runs it as the next prompt on its own. Delivered once, echoed once, never "unused".
    #[test]
    fn a_note_that_misses_the_last_step_runs_next_and_is_not_unused() {
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        c.send("go", &[], &mut o).unwrap();
        let a = c.cmds[0].clone();
        for l in [lc(&a, "queued"), lc(&a, "started"), init(), tool_use("t1")] {
            c.on_line(&l, &mut o);
        }
        let mut o = Out::default();
        c.steer("n1", "also this", false, &[], &mut o).unwrap();
        for l in [lc("n1", "queued"), tool_done("t1"), reply("done"), result(true, &[&a]), lc(&a, "completed")] {
            c.on_line(&l, &mut o);
        }
        assert!(!steers(&o.events).iter().any(|s| s.1 == SteerState::Unused), "the CLI still has it");
        assert_eq!(c.working_or_idle(), ChatState::Working);
        for l in [lc("n1", "started"), init(), reply("ok"), result(true, &["n1"]), lc("n1", "completed")] {
            c.on_line(&l, &mut o);
        }
        let settled: Vec<_> = steers(&o.events).into_iter().filter(|s| s.1 != SteerState::Queued).collect();
        assert_eq!(settled, [("also this".to_string(), SteerState::PickedUp, None)]);
        assert_eq!(echoes(&o.events), 1);
        assert_eq!(o.writes.iter().filter(|w| w.contains("also this")).count(), 1, "written once");
        assert_eq!(c.working_or_idle(), ChatState::Idle);
        assert!(c.cmds.is_empty() && c.notes.list.is_empty());
    }

    /// A note whose `started` frame never shows up: its `completed` frame still means the agent had it (it once
    /// marked the note "unused", and the person's "Send now" sent it twice). Unknown states leave a note pending;
    /// `discarded` / `refused` still end it unused.
    #[test]
    fn completed_without_started_is_delivered() {
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        c.send("go", &[], &mut o).unwrap();
        let a = c.cmds[0].clone();
        for l in [lc(&a, "queued"), lc(&a, "started"), init(), tool_use("t1")] {
            c.on_line(&l, &mut o);
        }
        let mut o = Out::default();
        c.steer("n1", "use the other file", false, &[], &mut o).unwrap();
        for l in [lc("n1", "queued"), lc("n1", "absorbing"), tool_done("t1")] {
            c.on_line(&l, &mut o);
        }
        assert!(c.notes.get("n1").is_some(), "an unknown state says nothing");
        for l in [tool_use("t2"), lc("n1", "completed"), tool_done("t2"), reply("ok"), result(true, &[&a, "n1"]), lc(&a, "completed")] {
            c.on_line(&l, &mut o);
        }
        let settled: Vec<_> = steers(&o.events).into_iter().filter(|s| s.1 != SteerState::Queued).collect();
        assert_eq!(settled, [("use the other file".to_string(), SteerState::PickedUp, Some("t1".to_string()))]);
        assert_eq!(echoes(&o.events), 1);
        assert_eq!(c.working_or_idle(), ChatState::Idle);

        // Genuine ends stay unused.
        for (state, id) in [("discarded", "n2"), ("refused", "n3")] {
            let mut o = Out::default();
            c.send("again", &[], &mut o).unwrap();
            let b = c.cmds[0].clone();
            for l in [lc(&b, "started"), init(), tool_use("t3")] {
                c.on_line(&l, &mut o);
            }
            c.steer(id, "x", false, &[], &mut o).unwrap();
            c.on_line(&lc(id, state), &mut o);
            assert_eq!(steers(&o.events).last().unwrap().1, SteerState::Unused, "{state}");
            assert_eq!(echoes(&o.events), 0);
            for l in [tool_done("t3"), result(true, &[&b]), lc(&b, "completed")] {
                c.on_line(&l, &mut o);
            }
        }
    }

    fn writes(o: &Out) -> Vec<Value> {
        o.writes.iter().map(|w| serde_json::from_str(w).unwrap()).collect()
    }

    fn lc(uuid: &str, state: &str) -> String {
        line(json!({"type": "command_lifecycle", "command_uuid": uuid, "state": state}))
    }

    fn init() -> String {
        line(json!({"type": "system", "subtype": "init", "session_id": "s", "model": "claude-haiku-5-5"}))
    }

    fn tool_use(id: &str) -> String {
        line(json!({"type": "assistant", "message": {"id": format!("m-{id}"), "model": "x", "content": [{"type": "tool_use", "id": id, "name": "Bash", "input": {"command": "sleep 8"}}]}}))
    }

    fn tool_done(id: &str) -> String {
        line(json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": id, "content": "ok"}]}}))
    }

    fn reply(t: &str) -> String {
        line(json!({"type": "assistant", "message": {"id": format!("m-{t}"), "model": "x", "content": [{"type": "text", "text": t}]}}))
    }

    fn result(ok: bool, uuids: &[&str]) -> String {
        let mut v = json!({"type": "result", "subtype": if ok { "success" } else { "error_during_execution" }, "is_error": !ok, "duration_ms": 1});
        if !uuids.is_empty() {
            v["user_message_uuids"] = json!(uuids);
            v["user_message_uuid"] = json!(uuids[0]);
        }
        line(v)
    }

    fn ack(rid: &str) -> String {
        line(json!({"type": "control_response", "response": {"subtype": "success", "request_id": rid, "response": {"still_queued": []}}}))
    }

    /// A chat running `sleep` steps with a `run_in_background` command that finished meanwhile (Claude Code 2.1.330,
    /// Haiku 5.5): its notification waits in the CLI's queue. The `now` note is written as soon as the interrupt is
    /// answered, with `priority: "now"`; written only after the cut turn's `result` (as before), the CLI ran the
    /// notification as a turn of its own first and the agent answered that instead ("I stopped after step 1. The
    /// background command finished...").
    #[test]
    fn now_note_goes_ahead_of_a_background_tasks_notification() {
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        c.send("steps", &[], &mut o).unwrap();
        let a = c.cmds[0].clone();
        for l in [lc(&a, "queued"), lc(&a, "started"), init(), tool_use("bg"), tool_done("bg"), tool_use("t2")] {
            c.on_line(&l, &mut o);
        }
        let mut o = Out::default();
        c.steer("n1", "reply BANANA", true, &[], &mut o).unwrap();
        let w = writes(&o);
        assert_eq!((w.len(), w[0]["request"]["subtype"].as_str()), (1, Some("interrupt")));
        let mut o = Out::default();
        c.on_line(&ack(w[0]["request_id"].as_str().unwrap()), &mut o);
        let w = writes(&o);
        assert_eq!((w.len(), w[0]["uuid"].as_str(), w[0]["priority"].as_str()), (1, Some("n1"), Some("now")), "out at the answer, first in the CLI's queue");
        let mut o = Out::default();
        for l in [lc("n1", "queued"), tool_done("t2"), result(false, &[&a]), lc(&a, "cancelled"), lc("n1", "started")] {
            c.on_line(&l, &mut o);
        }
        assert_eq!(steers(&o.events), [("reply BANANA".to_string(), SteerState::Interrupted, Some("t2".to_string()))]);
        assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::UserMessage { steer: true, note_id: Some(n), .. } if n == "n1")), "echoed");
        assert!(!o.events.iter().any(|e| matches!(e, ChatEventKind::Notice { level: NoticeLevel::Error, .. })), "the cut is no error");
        for l in [init(), reply("BANANA"), result(true, &["n1"]), lc("n1", "completed")] {
            c.on_line(&l, &mut o);
        }
        assert_eq!(c.working_or_idle(), ChatState::Idle);
        // Then the CLI runs the notification's turn itself: the chat works meanwhile, and is idle after it.
        let mut o = Out::default();
        c.on_line(&init(), &mut o);
        assert_eq!(c.working_or_idle(), ChatState::Working);
        assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::State { state: ChatState::Working })));
        c.on_line(&reply("The background command finished."), &mut o);
        c.on_line(&result(true, &[]), &mut o);
        assert_eq!(c.working_or_idle(), ChatState::Idle);
        assert!(c.cmds.is_empty() && c.notes.list.is_empty());
    }

    /// A turn the CLI runs on its own (a background task's notification) while a line of ours waits in its queue:
    /// its `result` lists none of ours, and must not count as the answer to ours (it did: the `now` note's uuid was
    /// dropped, the chat showed idle while the CLI still had it, and the next Now went out as a plain prompt).
    #[test]
    fn a_turn_the_cli_runs_itself_answers_none_of_ours() {
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        c.send("first", &[], &mut o).unwrap();
        let a = c.cmds[0].clone();
        for l in [lc(&a, "queued"), lc(&a, "started"), init(), reply("ok"), result(true, &[&a]), lc(&a, "completed")] {
            c.on_line(&l, &mut o);
        }
        c.send("second", &[], &mut o).unwrap();
        let b = c.cmds[0].clone();
        // The notification's turn runs before it.
        for l in [lc(&b, "queued"), init(), reply("The helper finished."), result(true, &[])] {
            c.on_line(&l, &mut o);
        }
        assert_eq!(c.cmds, [b.clone()], "still to come");
        assert_eq!(c.working_or_idle(), ChatState::Working);
        for l in [lc(&b, "started"), init(), reply("ok"), result(true, &[&b]), lc(&b, "completed")] {
            c.on_line(&l, &mut o);
        }
        assert_eq!(c.working_or_idle(), ChatState::Idle);
    }

    /// Now and Stop during a turn the CLI runs on its own cut it (before, the chat looked idle: the note went out as
    /// a plain prompt the CLI queued behind that turn, and Stop did nothing). A plain note waits for its next step.
    #[test]
    fn now_and_stop_cut_a_turn_the_cli_runs_itself() {
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        c.send("first", &[], &mut o).unwrap();
        let a = c.cmds[0].clone();
        for l in [lc(&a, "queued"), lc(&a, "started"), init(), reply("started a helper"), result(true, &[&a]), lc(&a, "completed")] {
            c.on_line(&l, &mut o);
        }
        // The helper finished: the CLI starts a turn for it.
        c.on_line(&init(), &mut o);
        let mut o = Out::default();
        c.steer("p", "a plain note", false, &[], &mut o).unwrap();
        assert!(o.writes.is_empty(), "waits for a step of that turn");
        c.on_line(&tool_use("t9"), &mut o);
        assert_eq!(writes(&o).iter().filter(|w| w["uuid"] == "p").count(), 1, "out with the step in flight");
        let mut o = Out::default();
        c.steer("n", "now note", true, &[], &mut o).unwrap();
        let w = writes(&o);
        assert_eq!(w.iter().map(|w| w["request"]["subtype"].as_str().unwrap_or("user")).collect::<Vec<_>>(), ["interrupt"]);
        let mut o = Out::default();
        c.on_line(&ack(w[0]["request_id"].as_str().unwrap()), &mut o);
        assert_eq!(writes(&o)[0]["priority"], "now");
        for l in [tool_done("t9"), result(false, &[]), lc("p", "started"), lc("n", "started")] {
            c.on_line(&l, &mut o);
        }
        let s = steers(&o.events);
        assert_eq!(s.iter().map(|x| (x.0.as_str(), x.1)).collect::<Vec<_>>(), [("a plain note", SteerState::PickedUp), ("now note", SteerState::PickedUp)]);
        for l in [reply("ok"), result(true, &["p", "n"]), lc("p", "completed"), lc("n", "completed")] {
            c.on_line(&l, &mut o);
        }
        assert_eq!(c.working_or_idle(), ChatState::Idle);
        // Stop reaches such a turn too.
        c.on_line(&init(), &mut o);
        let mut o = Out::default();
        c.interrupt(&mut o).unwrap();
        assert_eq!(writes(&o).iter().filter(|w| w["request"]["subtype"] == "interrupt").count(), 1);
        c.on_line(&result(false, &[]), &mut o);
        assert_eq!(c.working_or_idle(), ChatState::Idle);
    }

    /// Two `now` notes in a row: the second, sent once the first is out, goes right behind it (no second interrupt,
    /// which would cut the first one's turn as it starts); a note sent before the interrupt was answered goes with
    /// the first. Every note is delivered once.
    #[test]
    fn notes_sent_during_a_cut_go_with_it() {
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        c.send("steps", &[], &mut o).unwrap();
        let a = c.cmds[0].clone();
        for l in [lc(&a, "queued"), lc(&a, "started"), init(), tool_use("t1")] {
            c.on_line(&l, &mut o);
        }
        let mut o = Out::default();
        c.steer("n1", "one", true, &[], &mut o).unwrap();
        c.steer("x", "plain, before the answer", false, &[], &mut o).unwrap();
        let w = writes(&o);
        assert_eq!(w.len(), 1, "one interrupt, the notes held");
        let mut o = Out::default();
        c.on_line(&ack(w[0]["request_id"].as_str().unwrap()), &mut o);
        assert_eq!(writes(&o).iter().map(|w| w["uuid"].as_str().unwrap()).collect::<Vec<_>>(), ["n1", "x"], "now ones first");
        let mut o = Out::default();
        c.steer("n2", "two", true, &[], &mut o).unwrap();
        let w = writes(&o);
        assert_eq!((w.len(), w[0]["uuid"].as_str(), w[0]["priority"].as_str()), (1, Some("n2"), Some("now")), "behind the first, no second interrupt");
        let mut o = Out::default();
        for l in [tool_done("t1"), result(false, &[&a]), lc("n1", "started"), lc("x", "started"), lc("n2", "started")] {
            c.on_line(&l, &mut o);
        }
        let s = steers(&o.events);
        assert_eq!(s.iter().map(|x| (x.0.as_str(), x.1)).collect::<Vec<_>>(), [("one", SteerState::Interrupted), ("plain, before the answer", SteerState::PickedUp), ("two", SteerState::PickedUp)]);
        assert_eq!(o.events.iter().filter(|e| matches!(e, ChatEventKind::UserMessage { steer: true, .. })).count(), 3);
        // A refused interrupt: the note becomes an ordinary one (no note is left held for good).
        for l in [reply("ok"), result(true, &["n1", "x", "n2"])] {
            c.on_line(&l, &mut o);
        }
        c.send("more", &[], &mut o).unwrap();
        let b = c.cmds[0].clone();
        for l in [lc(&b, "started"), init(), reply("thinking aloud")] {
            c.on_line(&l, &mut o);
        }
        let mut o = Out::default();
        c.steer("n3", "three", true, &[], &mut o).unwrap();
        let rid = writes(&o)[0]["request_id"].as_str().unwrap().to_string();
        let mut o = Out::default();
        c.on_line(&result(true, &[&b]), &mut o);
        c.on_line(&line(json!({"type": "control_response", "response": {"subtype": "error", "request_id": rid, "error": "busy"}})), &mut o);
        assert_eq!(writes(&o).iter().filter(|w| w["uuid"] == "n3").count(), 1, "the turn was over: it is the next one");
        c.on_line(&lc("n3", "started"), &mut o);
        assert_eq!(steers(&o.events), [("three".to_string(), SteerState::PickedUp, None)]);
    }

    /// Real run (claude-haiku-4-5, the CLI's task tools are off on newer
    /// models): `TaskCreate` x3 and `TaskUpdate`s, each followed by a
    /// synthetic `TodoWrite` step holding the whole list.
    #[test]
    fn fixture_tasks_become_a_todo_list() {
        let mut c = Claude::new(&opts());
        let evs = replay(&mut c, include_str!("fixtures/claude_tasks.jsonl"));
        let views: Vec<&Value> = evs.iter().filter_map(|e| if let ChatEventKind::ToolStart { name, input, .. } = e { (name == "TodoWrite").then_some(input) } else { None }).collect();
        assert_eq!(views.len(), tool_ids(&evs, "TaskCreate").len() + tool_ids(&evs, "TaskUpdate").len());
        assert_eq!(views.len(), 9);
        assert!(views.iter().all(|v| v["_synthetic"] == true));
        let first = &views[0]["todos"];
        assert_eq!(first, &json!([{"content": "Choose haiku theme", "status": "pending", "activeForm": "Choosing theme"}]));
        let statuses = |v: &Value| v["todos"].as_array().unwrap().iter().map(|t| t["status"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(statuses(views[3]), ["in_progress", "pending", "pending"]);
        assert_eq!(statuses(views[8]), ["completed", "completed", "completed"]);
        assert_eq!(views[8]["todos"][1]["content"], "Write the haiku");
        // Every synthetic step is complete, and the raw Task* steps still flow.
        let ends = evs.iter().filter(|e| matches!(e, ChatEventKind::ToolEnd { id, ok: true, .. } if id.ends_with(":todos"))).count();
        assert_eq!(ends, 9);
        assert_eq!(tool_ids(&evs, "TaskCreate").len(), 3);
    }

    /// Real run in plan mode: `ExitPlanMode` asks with `input.plan` (and
    /// `planFilePath`); approving switches the mode to `default` (a new
    /// `ready`) and the turn goes on; denying ends that turn.
    #[test]
    fn fixture_plan_mode_approval() {
        let mut c = Claude::new(&ChatOptions { permission_mode: Some("plan".into()), ..opts() });
        let (evs, writes) = crate::chat::testutil::replay_full(&mut c, include_str!("fixtures/claude_plan_mode.jsonl"));
        let asks: Vec<&Value> = evs.iter().filter_map(|e| if let ChatEventKind::PermissionRequest { tool, input, .. } = e { (tool == "ExitPlanMode").then_some(input) } else { None }).collect();
        assert_eq!(asks.len(), 2);
        assert!(asks.iter().all(|i| i["plan"].as_str().is_some_and(|p| p.starts_with("# Plan")) && i["planFilePath"].is_string()));
        let modes: Vec<&str> = evs.iter().filter_map(|e| if let ChatEventKind::Ready { permission_mode, .. } = e { Some(permission_mode.as_str()) } else { None }).collect();
        assert_eq!((modes.first().copied(), modes.last().copied()), (Some("plan"), Some("default")));
        // The denial asks to keep planning rather than a plain "denied".
        let deny = writes.iter().map(|w| serde_json::from_str::<Value>(w).unwrap()).find(|w| w["response"]["response"]["behavior"] == "deny").unwrap();
        assert!(deny["response"]["response"]["message"].as_str().unwrap().contains("keep planning"));
    }

    #[test]
    fn unknown_control_requests_are_declined() {
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        c.on_line(r#"{"type":"control_request","request_id":"h1","request":{"subtype":"hook_callback"}}"#, &mut o);
        let w: Value = serde_json::from_str(&o.writes[0]).unwrap();
        assert_eq!((w["response"]["subtype"].as_str(), w["response"]["request_id"].as_str()), (Some("error"), Some("h1")));
    }

    #[test]
    fn live_output_estimates_while_streaming_then_exact_usage_replaces_it() {
        use std::time::{Duration, Instant};
        let mut l = LiveOutput::default();
        let t0 = Instant::now();
        assert_eq!(l.push(0, t0), None);
        assert_eq!(l.push(40, t0), Some(10), "first delta reports at once, 4 chars per token");
        assert_eq!(l.push(8, t0 + Duration::from_millis(50)), None, "throttled");
        assert_eq!(l.push(8, t0 + Duration::from_millis(130)), Some(14), "the estimate includes throttled deltas (56 chars)");
        l.reset();
        assert_eq!(l.push(3, t0 + Duration::from_millis(140)), Some(1), "a new response starts over");

        // Through the backend: deltas of all kinds produce LiveOutput, message_delta the exact usage.
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        let ev = |e: &str| format!(r#"{{"type":"stream_event","event":{e}}}"#);
        c.on_line(&ev(r#"{"type":"message_start","message":{"id":"m1","model":"claude-x"}}"#), &mut o);
        c.on_line(&ev(r#"{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"command\": \"ls\"}"}}"#), &mut o);
        let live: Vec<u64> = o.events.iter().filter_map(|e| if let ChatEventKind::LiveOutput { tokens } = e { Some(*tokens) } else { None }).collect();
        assert_eq!(live, vec![5], "tool input counts: 18 chars");
        c.on_line(&ev(r#"{"type":"message_delta","delta":{},"usage":{"input_tokens":3,"output_tokens":4}}"#), &mut o);
        let u = o.events.iter().find_map(|e| if let ChatEventKind::Usage { tokens, .. } = e { Some(tokens.output) } else { None });
        assert_eq!(u, Some(4), "exact usage lands below the estimate; the UI holds its maximum");
        c.on_line(&ev(r#"{"type":"message_start","message":{"id":"m2","model":"claude-x"}}"#), &mut o);
        c.on_line(&ev(r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"abcdefgh"}}"#), &mut o);
        assert!(matches!(o.events.last(), Some(ChatEventKind::LiveOutput { tokens: 2 })), "estimate restarts per response");
    }

    /// (id, joined pieces, how many) per call, in order of first piece.
    fn drafts(evs: &[ChatEventKind]) -> Vec<(String, String, usize)> {
        let mut out: Vec<(String, String, usize)> = Vec::new();
        for e in evs {
            let ChatEventKind::ToolInput { id, name, delta, .. } = e else { continue };
            assert!(name.ends_with("design_apply") && !delta.is_empty(), "{e:?}");
            match out.iter_mut().find(|x| x.0 == *id) {
                Some(x) => {
                    x.1.push_str(delta);
                    x.2 += 1;
                }
                None => out.push((id.clone(), delta.clone(), 1)),
            }
        }
        out
    }

    /// A response with two design_apply calls and a Write among them, in the frames and the order Claude Code 2.1 sends
    /// (the recorded fixtures: the whole `assistant` message comes before its block's `content_block_stop`): each
    /// design_apply's pieces, under its own id, joined are its input; no other tool's input is sent.
    #[test]
    fn design_apply_input_streams_as_it_is_written() {
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        let ev = |e: Value| json!({"type": "stream_event", "session_id": "s", "parent_tool_use_id": null, "uuid": "x", "api_message_id": "m1", "event": e}).to_string();
        let design = "mcp__coool-device__design_apply";
        let calls = [
            ("toolu_a", design, json!({"label": "Hero", "file": "home", "ops": [{"op": "create", "type": "frame", "id": "hero", "name": "Héro “1”"}]})),
            ("toolu_o", "mcp__other__redesign_apply", json!({"label": "not ours"})),
            ("toolu_w", "Write", json!({"file_path": "/work/a.txt", "content": "secret"})),
            ("toolu_b", design, json!({"label": "Footer", "ops": [{"op": "create", "type": "rect", "id": "foot"}]})),
        ];
        c.on_line(&ev(json!({"type": "message_start", "message": {"id": "m1", "model": "claude-x"}})), &mut o);
        for (i, (id, name, input)) in calls.iter().enumerate() {
            c.on_line(&ev(json!({"type": "content_block_start", "index": i, "content_block": {"type": "tool_use", "id": id, "name": name, "input": {}, "caller": {"type": "direct"}}})), &mut o);
            c.on_line(&ev(json!({"type": "content_block_delta", "index": i, "delta": {"type": "input_json_delta", "partial_json": ""}})), &mut o);
            let text = input.to_string();
            for p in text.chars().collect::<Vec<_>>().chunks(7) {
                c.on_line(&ev(json!({"type": "content_block_delta", "index": i, "delta": {"type": "input_json_delta", "partial_json": p.iter().collect::<String>()}})), &mut o);
            }
            c.on_line(&json!({"type": "assistant", "parent_tool_use_id": null, "uuid": "y", "message": {"id": "m1", "model": "claude-x", "content": [{"type": "tool_use", "id": id, "name": name, "input": input}]}}).to_string(), &mut o);
            c.on_line(&ev(json!({"type": "content_block_stop", "index": i})), &mut o);
        }
        let d = drafts(&o.events);
        assert_eq!(d.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["toolu_a", "toolu_b"], "the real ids, only design_apply");
        for (id, text, _) in &d {
            assert_eq!(*text, calls.iter().find(|x| x.0 == id).unwrap().2.to_string());
        }
        // Every piece comes before its call's tool_start.
        for (id, _, _) in &d {
            let start = o.events.iter().position(|e| matches!(e, ChatEventKind::ToolStart { id: i, .. } if i == id)).unwrap();
            assert!(o.events.iter().rposition(|e| matches!(e, ChatEventKind::ToolInput { id: i, .. } if i == id)).unwrap() < start);
        }
        assert!(c.drafts.is_empty());
        // A recorded run without design_apply sends none.
        assert!(drafts(&replay(&mut Claude::new(&opts()), include_str!("fixtures/claude_permission_subagent.jsonl"))).is_empty());
    }

    /// Two sub-agents in the background, in the frames and the order Claude Code 2.1.357 sends (recorded 2026-12-24):
    /// both are at work until their own end, whatever the turns do meanwhile.
    #[test]
    fn background_agents_are_known_until_they_end() {
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        let task = |id: &str| json!({"task_id": id, "task_type": "local_agent", "description": "x"});
        let started = |id: &str, call: &str, bg: bool| json!({"type": "system", "subtype": "task_started", "task_id": id, "tool_use_id": call, "is_backgrounded": bg, "task_type": "local_agent"});
        let all = |ids: &[&str]| json!({"type": "system", "subtype": "background_tasks_changed", "tasks": ids.iter().map(|i| task(i)).collect::<Vec<_>>()});
        let updated = |id: &str, s: &str| json!({"type": "system", "subtype": "task_updated", "task_id": id, "patch": {"status": s}});
        let noted = |id: &str| json!({"type": "system", "subtype": "task_notification", "task_id": id, "status": "completed"});
        let running = |o: &Out| o.events.iter().filter_map(|e| if let ChatEventKind::AgentsRunning { tool_ids } = e { Some(tool_ids.join(" ")) } else { None }).collect::<Vec<_>>();
        for l in [
            all(&["a"]),
            started("a", "call-a", true),
            all(&["a", "b"]),
            started("b", "call-b", true),
            json!({"type": "result", "subtype": "success", "is_error": false, "duration_ms": 10}),
            updated("a", "running"),
            updated("a", "completed"),
            noted("a"),
            all(&["b"]),
            updated("b", "completed"),
            noted("b"),
            all(&[]),
        ] {
            c.on_line(&l.to_string(), &mut o);
        }
        assert_eq!(running(&o), ["call-a", "call-a call-b", "call-b", ""], "said once per change");
        assert!(c.agent_calls.is_empty());
        // One the turn waits for, a shell task, and an end nobody knows the start of: nothing to say.
        let mut o = Out::default();
        for l in [started("f", "call-f", false), json!({"type": "system", "subtype": "task_started", "task_id": "s", "tool_use_id": "call-s", "is_backgrounded": true, "task_type": "local_bash"}), noted("f"), noted("s"), noted("zz")] {
            c.on_line(&l.to_string(), &mut o);
        }
        assert!(running(&o).is_empty(), "{:?}", o.events);
    }

    #[test]
    fn design_apply_pieces_are_coalesced_and_reset() {
        use std::time::{Duration, Instant};
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        let t0 = Instant::now();
        let start = |i: u64, id: &str| json!({"type": "content_block_start", "index": i, "content_block": {"type": "tool_use", "id": id, "name": "mcp__coool-device__design_apply", "input": {}}});
        let delta = |i: u64, t: &str| json!({"type": "content_block_delta", "index": i, "delta": {"type": "input_json_delta", "partial_json": t}});
        let stop = |i: u64| json!({"type": "content_block_stop", "index": i});
        c.on_draft(&start(1, "a"), &None, t0, &mut o);
        // One small piece every 10 ms for 1.2 s: the first at once, then one event per 120 ms.
        let text: String = (0..120).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
        for (i, ch) in text.char_indices() {
            c.on_draft(&delta(1, &ch.to_string()), &None, t0 + Duration::from_millis(10 * i as u64), &mut o);
        }
        assert_eq!(drafts(&o.events)[0].2, 10, "{:?}", o.events);
        c.on_draft(&stop(1), &None, t0 + Duration::from_secs(2), &mut o);
        assert_eq!(drafts(&o.events), [("a".to_string(), text, 11)], "the rest goes at the end");
        c.on_draft(&stop(1), &None, t0 + Duration::from_secs(2), &mut o);
        assert_eq!(drafts(&o.events)[0].2, 11, "once");

        // Two blocks open at once, and a sub-agent's with the same index: each keeps its own.
        let mut o = Out::default();
        let sub = Some("agent1".to_string());
        c.on_draft(&start(0, "x"), &None, t0, &mut o);
        c.on_draft(&start(1, "y"), &None, t0, &mut o);
        c.on_draft(&start(0, "z"), &sub, t0, &mut o);
        for (i, p, t) in [(0, &None, "x1"), (1, &None, "y1"), (0, &sub, "z1"), (0, &None, "x2"), (0, &sub, "z2")] {
            c.on_draft(&delta(i, t), p, t0, &mut o);
        }
        assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::ToolInput { id, parent_tool_id: Some(p), .. } if id == "z" && p == "agent1")));
        // The main thread's next response drops what it had left half-written; the sub-agent's goes on.
        c.on_draft(&json!({"type": "message_start", "message": {"id": "m2"}}), &None, t0, &mut o);
        c.on_draft(&delta(0, "stray"), &None, t0, &mut o);
        c.on_draft(&stop(0), &None, t0, &mut o);
        c.on_draft(&stop(0), &sub, t0, &mut o);
        assert_eq!(drafts(&o.events), [("x".to_string(), "x1".to_string(), 1), ("y".into(), "y1".into(), 1), ("z".into(), "z1z2".into(), 2)]);
    }

    /// A usage limit as Claude Code 2.1 reports it (shapes from real transcripts, `claude -p` stream-json): the
    /// refusing `rate_limit_event`, the synthetic error message, the failed result. One `limit` event, no error notice.
    #[test]
    fn usage_limit_is_one_limit_event() {
        let text = "You've hit your 5-hour limit · resets 9pm (Europe/Istanbul)";
        let lines = [
            json!({"type": "rate_limit_event", "rate_limit_info": {"status": "rejected", "resetsAt": 1794679200u64, "rateLimitType": "five_hour", "overageStatus": "rejected", "overageDisabledReason": "org_level_disabled", "isUsingOverage": false}, "session_id": "s1"}),
            json!({"type": "assistant", "message": {"id": "m1", "model": "<synthetic>", "role": "assistant", "content": [{"type": "text", "text": text}]}, "parent_tool_use_id": null, "session_id": "s1", "error": "rate_limit"}),
            json!({"type": "result", "subtype": "success", "is_error": true, "result": text, "duration_ms": 10, "session_id": "s1"}),
        ];
        let mut c = Claude::new(&opts());
        let mut o = Out::default();
        for l in &lines {
            c.on_line(&l.to_string(), &mut o);
        }
        let limits: Vec<_> = o.events.iter().filter(|e| matches!(e, ChatEventKind::Limit { .. })).collect();
        assert_eq!(limits.len(), 1, "{:?}", o.events);
        let ChatEventKind::Limit { provider, window, resets_ms, reset_source, text: t, .. } = limits[0] else { unreachable!() };
        assert_eq!((*provider, window.as_deref(), *resets_ms, *reset_source), (Provider::Claude, Some("5-hour"), Some(1_794_679_200_000), limit::ResetSource::Cli));
        assert_eq!(t, text);
        assert!(!o.events.iter().any(|e| matches!(e, ChatEventKind::Notice { level: NoticeLevel::Error, .. })), "{:?}", o.events);
        // The next turn starts clean: a plain failure is an error notice again.
        let mut o = Out::default();
        c.on_line(&json!({"type": "result", "subtype": "error_during_execution", "is_error": true, "result": "boom", "duration_ms": 1}).to_string(), &mut o);
        assert!(o.events.iter().any(|e| matches!(e, ChatEventKind::Notice { level: NoticeLevel::Error, .. })) && !o.events.iter().any(|e| matches!(e, ChatEventKind::Limit { .. })));
        // The words alone (no event): the window and a clock-time reset from them.
        let mut o = Out::default();
        c.on_line(&json!({"type": "result", "subtype": "success", "is_error": true, "result": "You've hit your weekly limit · resets 9pm", "duration_ms": 1}).to_string(), &mut o);
        assert!(matches!(&o.events[..], [ChatEventKind::Limit { window: Some(w), resets_ms: Some(_), .. }, ..] if w == "Weekly"), "{:?}", o.events);
        // A refusal the turn got past (overage, a retry) is nothing.
        let mut o = Out::default();
        c.on_line(&lines[0].to_string(), &mut o);
        c.on_line(&json!({"type": "result", "subtype": "success", "is_error": false, "result": "done", "duration_ms": 1}).to_string(), &mut o);
        assert!(!o.events.iter().any(|e| matches!(e, ChatEventKind::Limit { .. } | ChatEventKind::Notice { .. })), "{:?}", o.events);
    }

    /// The limit's words in what the agent wrote (quoting a file, a log, a test fixture) are not a limit: only the CLI's
    /// own signals are (a refusing `rate_limit_event`, an API error message, a failed result).
    #[test]
    fn limit_words_in_a_successful_answer_are_not_a_limit() {
        let text = "You've hit your 5-hour limit · resets 9pm (Europe/Istanbul)";
        let mut c = Claude::new(&opts());
        // The agent's final answer starts with the words; the turn succeeded.
        let mut o = Out::default();
        c.on_line(&json!({"type": "assistant", "message": {"id": "m1", "model": "claude-x", "role": "assistant", "content": [{"type": "text", "text": text}]}, "parent_tool_use_id": null, "session_id": "s1"}).to_string(), &mut o);
        c.on_line(&json!({"type": "result", "subtype": "success", "is_error": false, "result": text, "duration_ms": 1}).to_string(), &mut o);
        assert!(!o.events.iter().any(|e| matches!(e, ChatEventKind::Limit { .. })), "{:?}", o.events);
        // The old form too.
        let mut o = Out::default();
        c.on_line(&json!({"type": "result", "subtype": "success", "is_error": false, "result": "Claude AI usage limit reached|1796580000", "duration_ms": 1}).to_string(), &mut o);
        assert!(!o.events.iter().any(|e| matches!(e, ChatEventKind::Limit { .. })), "{:?}", o.events);
        // A synthetic message with no error flag (local command output) carrying the words: not a limit either.
        let mut o = Out::default();
        c.on_line(&json!({"type": "assistant", "message": {"id": "m2", "model": "<synthetic>", "role": "assistant", "content": [{"type": "text", "text": text}]}, "parent_tool_use_id": null, "session_id": "s1"}).to_string(), &mut o);
        c.on_line(&json!({"type": "result", "subtype": "success", "is_error": false, "result": text, "duration_ms": 1}).to_string(), &mut o);
        assert!(!o.events.iter().any(|e| matches!(e, ChatEventKind::Limit { .. })), "{:?}", o.events);
        // With the CLI's refusing event, an unflagged result in the words is the limit (some versions end that way),
        // and the event names its signal.
        let mut o = Out::default();
        c.on_line(&json!({"type": "rate_limit_event", "rate_limit_info": {"status": "rejected", "resetsAt": 1794679200u64, "rateLimitType": "five_hour", "isUsingOverage": false}}).to_string(), &mut o);
        c.on_line(&json!({"type": "result", "subtype": "success", "is_error": false, "result": text, "duration_ms": 1}).to_string(), &mut o);
        assert!(matches!(&o.events[..], [ChatEventKind::Limit { signal: Some(limit::LimitSignal::RateLimitEvent), .. }, ..]), "{:?}", o.events);
        // An API error message names its own.
        let mut o = Out::default();
        c.on_line(&json!({"type": "assistant", "message": {"id": "m3", "model": "<synthetic>", "role": "assistant", "content": [{"type": "text", "text": text}]}, "parent_tool_use_id": null, "error": "rate_limit"}).to_string(), &mut o);
        assert!(matches!(&o.events[..], [ChatEventKind::Limit { signal: Some(limit::LimitSignal::ApiError), .. }, ..]), "{:?}", o.events);
    }

    /// What a chat's event log (`Shared::events`, the app's mirror of a hosted chat, `chat_replay`) holds for a long
    /// Claude Code conversation: the transcript `COOOL_PROBE_TRANSCRIPT` (and its `subagents/` folder) fed to this
    /// backend as the CLI would stream it (main-thread text as ~16-byte `text_delta`s, subagent messages with their
    /// `parent_tool_use_id`), kept to the newest `MAX_EVENTS` like the log. Reads only. Run:
    /// `COOOL_PROBE_TRANSCRIPT=<path.jsonl> cargo test --release -p coool-core chat_log_size -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn chat_log_size() {
        let Ok(path) = std::env::var("COOOL_PROBE_TRANSCRIPT") else { return eprintln!("set COOOL_PROBE_TRANSCRIPT") };
        let path = std::path::PathBuf::from(path);
        let mut c = Claude::new(&opts());
        let mut log: std::collections::VecDeque<ChatEventKind> = std::collections::VecDeque::new();
        let mut total = 0usize;
        let mut feed = |c: &mut Claude, line: &str, log: &mut std::collections::VecDeque<ChatEventKind>| {
            let mut o = Out::default();
            c.on_line(line, &mut o);
            for e in o.events {
                total += 1;
                log.push_back(e);
                if log.len() > MAX_EVENTS {
                    log.pop_front();
                }
            }
        };
        let ev = |e: Value| json!({"type": "stream_event", "event": e}).to_string();
        let mut lines = 0usize;
        for l in std::fs::read_to_string(&path).unwrap().lines() {
            let Ok(v) = serde_json::from_str::<Value>(l) else { continue };
            if !matches!(v["type"].as_str(), Some("user" | "assistant")) {
                continue;
            }
            lines += 1;
            if v["type"] == "assistant" {
                let id = v["message"]["id"].as_str().unwrap_or("m").to_string();
                for b in v["message"]["content"].as_array().into_iter().flatten() {
                    if let Some(t) = b["text"].as_str() {
                        feed(&mut c, &ev(json!({"type": "message_start", "message": {"id": id, "model": "claude-opus-5-5"}})), &mut log);
                        feed(&mut c, &ev(json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text"}})), &mut log);
                        let chars: Vec<char> = t.chars().collect();
                        for ch in chars.chunks(16) {
                            let s: String = ch.iter().collect();
                            feed(&mut c, &ev(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": s}})), &mut log);
                        }
                    }
                }
            }
            feed(&mut c, l, &mut log);
        }
        let sub = path.with_extension("").join("subagents");
        let mut agents = 0;
        for e in std::fs::read_dir(&sub).into_iter().flatten().flatten() {
            if e.path().extension().is_none_or(|x| x != "jsonl") {
                continue;
            }
            agents += 1;
            let parent = format!("toolu_parent_{agents}");
            for l in std::fs::read_to_string(e.path()).unwrap_or_default().lines() {
                let Ok(mut v) = serde_json::from_str::<Value>(l) else { continue };
                if !matches!(v["type"].as_str(), Some("user" | "assistant")) {
                    continue;
                }
                lines += 1;
                v["parent_tool_use_id"] = json!(parent);
                feed(&mut c, &v.to_string(), &mut log);
            }
        }
        let mut by: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
        for e in &log {
            let j = serde_json::to_string(e).unwrap();
            let k = serde_json::from_str::<Value>(&j).unwrap()["type"].as_str().unwrap_or("?").to_string();
            let s = by.entry(k).or_default();
            s.0 += 1;
            s.1 += j.len();
        }
        if let Ok(out) = std::env::var("COOOL_PROBE_OUT") {
            // The kept log as numbered events, one per line (for `examples/mem_probe.rs chatlog`).
            use std::io::Write as _;
            let mut f = std::io::BufWriter::new(std::fs::File::create(out).unwrap());
            for (i, e) in log.iter().enumerate() {
                let ev = ChatEvent { seq: i as u64 + 1, ts: 0, kind: e.clone() };
                writeln!(f, "{}", serde_json::to_string(&ev).unwrap()).unwrap();
            }
        }
        let json: usize = by.values().map(|v| v.1).sum();
        eprintln!("{lines} transcript lines ({agents} subagents) -> {total} events, {} kept (MAX_EVENTS {MAX_EVENTS})", log.len());
        eprintln!("kept events as JSON (the chat_replay payload): {:.1} MB", json as f64 / 1e6);
        for (k, (n, b)) in &by {
            eprintln!("  {k:<20} {n:>7} events {:>8.1} MB", *b as f64 / 1e6);
        }
    }
}
