//! End-to-end runs against the real CLIs. They spend a few cents of the
//! logged-in account (smallest models, tiny prompts), so they are ignored:
//!
//! ```sh
//! COOOL_LIVE_DIR=/some/empty/dir cargo test -p coool-core --test chat_live -- --ignored --nocapture --test-threads=1
//! ```
//!
//! `COOOL_LIVE_TRACE_DIR=<dir>` writes one protocol trace per chat there
//! (that is how `src/chat/fixtures/` were captured, then scrubbed).

use coool_core::chat::{ChatEventKind, ChatOptions, SteerState};
use coool_core::hub::Hub;
use coool_core::model::Provider;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

fn dir() -> PathBuf {
    let d = PathBuf::from(std::env::var("COOOL_LIVE_DIR").expect("set COOOL_LIVE_DIR to an empty scratch folder"));
    std::fs::create_dir_all(&d).unwrap();
    d.canonicalize().unwrap()
}

fn start(hub: &mut Hub, trace: &str, opts: ChatOptions) -> usize {
    if let Ok(t) = std::env::var("COOOL_LIVE_TRACE_DIR") {
        let p = PathBuf::from(t).join(format!("{trace}.jsonl"));
        let _ = std::fs::remove_file(&p);
        // SAFETY: these tests run single-threaded (--test-threads=1) and nothing
        // else reads the environment concurrently.
        unsafe { std::env::set_var("COOOL_CHAT_TRACE", &p) };
    }
    let id = hub.start_chat(opts).unwrap();
    // SAFETY: as above.
    unsafe { std::env::remove_var("COOOL_CHAT_TRACE") };
    id
}

struct Watch {
    /// Last seq handed to a caller of `until`.
    seq: u64,
    all: Vec<ChatEventKind>,
}

impl Watch {
    fn new() -> Self {
        Self { seq: 0, all: Vec::new() }
    }

    /// Polls until `pred` matches an event after the last one returned; panics after `secs`.
    fn until(&mut self, hub: &Hub, id: usize, secs: u64, what: &str, pred: impl Fn(&ChatEventKind) -> bool) -> ChatEventKind {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            let (evs, _) = hub.chat(id).unwrap().events_since(self.seq);
            for e in evs {
                self.seq = e.seq;
                println!("{}", serde_json::to_string(&e).unwrap());
                self.all.push(e.kind.clone());
                if pred(&e.kind) {
                    return e.kind;
                }
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(30));
        }
    }

    fn perm(&mut self, hub: &Hub, id: usize) -> String {
        match self.until(hub, id, 120, "permission_request", |e| matches!(e, ChatEventKind::PermissionRequest { .. })) {
            ChatEventKind::PermissionRequest { request_id, .. } => request_id,
            _ => unreachable!(),
        }
    }

    fn turn_end(&mut self, hub: &Hub, id: usize) -> bool {
        match self.until(hub, id, 240, "turn_end", |e| matches!(e, ChatEventKind::TurnEnd { .. })) {
            ChatEventKind::TurnEnd { ok, .. } => ok,
            _ => unreachable!(),
        }
    }
}

fn is_ready(e: &ChatEventKind) -> bool {
    matches!(e, ChatEventKind::Ready { .. })
}

#[test]
#[ignore]
fn live_claude() {
    let d = dir().join("claude");
    std::fs::create_dir_all(&d).unwrap();
    let cwd = d.to_string_lossy().into_owned();
    let mut hub = Hub::new(Duration::from_secs(600));
    hub.set_own_sessions_file(None);
    hub.set_client_name(coool_core::origin::TEST_CLIENT_NAME);
    let opts = |m: &str| ChatOptions { provider: Provider::Claude, cwd: cwd.clone(), resume: None, model: Some(m.into()), permission_mode: None, ladder: None, context: None, account: None, fork: None, safe_commands: None, effort: None, ultracode: None };

    // 1. Permissions (allow once, deny, always) and a subagent.
    let id = start(&mut hub, "claude_permission_subagent", opts("haiku"));
    let mut w = Watch::new();
    w.until(&hub, id, 60, "ready", is_ready);
    hub.chat_mut(id).unwrap().send("Use the Write tool to create a file named a.txt containing ok. Then reply with the word done.").unwrap();
    let r = w.perm(&hub, id);
    hub.chat_mut(id).unwrap().respond_permission(&r, true, false).unwrap();
    assert!(w.turn_end(&hub, id));
    assert!(d.join("a.txt").exists());

    hub.chat_mut(id).unwrap().send("Use the Write tool to create a file named c.txt containing ok. If that is refused, reply with the word refused and do nothing else.").unwrap();
    let r = w.perm(&hub, id);
    hub.chat_mut(id).unwrap().respond_permission(&r, false, false).unwrap();
    w.turn_end(&hub, id);
    assert!(!d.join("c.txt").exists());
    assert!(w.all.iter().any(|e| matches!(e, ChatEventKind::ToolEnd { ok: false, .. })));

    hub.chat_mut(id).unwrap().send("Use the Write tool to create a file named b.txt containing ok. Then reply with the word done.").unwrap();
    let r = w.perm(&hub, id);
    hub.chat_mut(id).unwrap().respond_permission(&r, true, true).unwrap();
    assert!(w.turn_end(&hub, id));
    assert!(d.join("b.txt").exists());

    hub.chat_mut(id)
        .unwrap()
        .send("Call the Agent tool with subagent_type general-purpose and the prompt: 'Run the bash command ls -1 in the current directory and report the file names.' Then reply with what it found.")
        .unwrap();
    // Read-only commands are normally auto-allowed; answer if asked.
    while let ChatEventKind::PermissionRequest { request_id, .. } =
        w.until(&hub, id, 240, "turn_end", |e| matches!(e, ChatEventKind::TurnEnd { .. } | ChatEventKind::PermissionRequest { .. }))
    {
        hub.chat_mut(id).unwrap().respond_permission(&request_id, true, false).unwrap();
    }
    assert!(w.all.iter().any(|e| matches!(e, ChatEventKind::ToolStart { parent_tool_id: Some(_), .. })), "subagent tool calls carry parent_tool_id");

    // The hub links the chat to its transcript, with model usage.
    let info = hub.chat(id).unwrap().info();
    // Transcripts are parsed in the background: wait for this one's details.
    let deadline = Instant::now() + Duration::from_secs(30);
    let s = loop {
        let sessions = hub.refresh(false);
        if let Some(s) = sessions.into_iter().find(|s| s.chat == Some(id) && s.loaded && !s.models.is_empty()) {
            break s;
        }
        assert!(Instant::now() < deadline, "chat linked to its session");
        thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(Some(&s.id), info.session_id.as_ref());
    assert!(s.models.iter().any(|m| m.model.contains("haiku") && !m.via_agent), "{:?}", s.models);
    println!("models: {:?}", s.models);
    hub.chat_mut(id).unwrap().stop();

    // 2. Interrupt, model switch, permission mode switch.
    let id = start(&mut hub, "claude_interrupt_set_model", opts("haiku"));
    let mut w = Watch::new();
    w.until(&hub, id, 60, "ready", is_ready);
    hub.chat_mut(id).unwrap().send("Count from 1 to 300, one number per line, no other text.").unwrap();
    w.until(&hub, id, 60, "text_delta", |e| matches!(e, ChatEventKind::TextDelta { .. }));
    hub.chat_mut(id).unwrap().interrupt().unwrap();
    assert!(!w.turn_end(&hub, id), "interrupted turn ends not ok");
    assert!(hub.chat(id).unwrap().is_running(), "interrupt keeps the process");
    hub.chat_mut(id).unwrap().set_model("claude-haiku-4-5-20251001").unwrap();
    w.until(&hub, id, 30, "ready with new model", |e| matches!(e, ChatEventKind::Ready { model, .. } if model == "claude-haiku-4-5-20251001"));
    hub.chat_mut(id).unwrap().set_permission_mode("acceptEdits").unwrap();
    w.until(&hub, id, 30, "ready with new mode", |e| matches!(e, ChatEventKind::Ready { permission_mode, .. } if permission_mode == "acceptEdits"));
    hub.chat_mut(id).unwrap().send("reply with the word ok").unwrap();
    w.until(&hub, id, 120, "answer on new model", |e| matches!(e, ChatEventKind::AssistantMessage { model, .. } if model == "claude-haiku-4-5-20251001"));
    assert!(w.turn_end(&hub, id));
    hub.chat_mut(id).unwrap().stop();

    // 3. Slash commands (all local, no model calls).
    let id = start(&mut hub, "claude_slash_commands", opts("haiku"));
    let mut w = Watch::new();
    w.until(&hub, id, 60, "ready", is_ready);
    for cmd in ["/context", "/cost", "/help", "/login", "/config", "/model haiku", "/doctor"] {
        hub.chat_mut(id).unwrap().send(cmd).unwrap();
        if cmd != "/doctor" {
            w.turn_end(&hub, id);
        }
    }
    w.until(&hub, id, 10, "doctor notice", |e| matches!(e, ChatEventKind::Notice { needs_terminal: true, text, .. } if text.starts_with("/doctor")));
    hub.kill_all();
}

const SLEEPS: &str = "Run these three shell commands, strictly one at a time (one tool call each, wait for each to finish): `sleep 3; echo one`, then `sleep 3; echo two`, then `sleep 3; echo three`. Then reply with the single word done.";

fn steer_state(e: &ChatEventKind, note: &str) -> Option<(SteerState, Option<String>)> {
    match e {
        ChatEventKind::Steer { note_id, state, tool_id, .. } if note_id == note && *state != SteerState::Queued => Some((*state, tool_id.clone())),
        _ => None,
    }
}

/// Steering (traces `claude_steer`, `codex_steer`): a note for the next step
/// is taken in after the running step; a `now` note cuts the step and starts
/// the next turn; Claude can withdraw a note the CLI holds, Codex cannot.
fn live_steer(provider: Provider, model: &str, trace: &str) {
    let (mut hub, cwd) = plans_hub();
    let mode = (provider == Provider::Codex).then(|| "never".to_string());
    let id = start(&mut hub, trace, ChatOptions { provider, cwd, resume: None, model: Some(model.into()), permission_mode: mode, ladder: None, context: None, account: None, fork: None, safe_commands: None, effort: None, ultracode: None });
    let mut w = Watch::new();
    w.until(&hub, id, 60, "ready", is_ready);
    let step = |w: &mut Watch, hub: &Hub| match w.until(hub, id, 120, "a step", |e| matches!(e, ChatEventKind::ToolStart { parent_tool_id: None, .. })) {
        ChatEventKind::ToolStart { id, .. } => id,
        _ => unreachable!(),
    };

    // 1. Next step.
    hub.chat_mut(id).unwrap().send(SLEEPS).unwrap();
    let first = step(&mut w, &hub);
    let note = hub.chat_mut(id).unwrap().steer("Also: after the commands, say the word banana.", false).unwrap();
    let gone = hub.chat_mut(id).unwrap().steer("Also say apple.", false).unwrap();
    let cancel = hub.chat_mut(id).unwrap().cancel_steer(&gone);
    let got = w.until(&hub, id, 120, "note taken in", |e| steer_state(e, &note).is_some());
    assert_eq!(steer_state(&got, &note), Some((SteerState::PickedUp, Some(first.clone()))), "taken in after the step it was sent during");
    assert!(w.turn_end(&hub, id));
    match provider {
        Provider::Claude => {
            cancel.unwrap();
            assert!(w.all.iter().any(|e| steer_state(e, &gone) == Some((SteerState::Cancelled, None))), "withdrawn");
        }
        Provider::Codex => assert!(cancel.is_err(), "Codex can't take a note back"),
        p @ (Provider::OpenCode | Provider::Antigravity) => panic!("{p:?} can't steer"),
    }
    assert!(w.all.iter().any(|e| matches!(e, ChatEventKind::UserMessage { steer: true, note_id: Some(n), .. } if *n == note)));

    // 2. Now: the running step is cut, the note starts the next turn.
    hub.chat_mut(id).unwrap().send(SLEEPS).unwrap();
    let cut = step(&mut w, &hub);
    let note = hub.chat_mut(id).unwrap().steer("Stop the commands. Just reply with the word cherry.", true).unwrap();
    assert!(!w.turn_end(&hub, id), "the cut turn ends not ok");
    let got = w.until(&hub, id, 120, "note delivered", |e| steer_state(e, &note).is_some());
    assert_eq!(steer_state(&got, &note), Some((SteerState::Interrupted, Some(cut))));
    assert!(w.turn_end(&hub, id));
    assert_eq!(hub.chat(id).unwrap().state(), coool_core::chat::ChatState::Idle);
    hub.kill_all();
}

#[test]
#[ignore]
fn live_claude_steer() {
    live_steer(Provider::Claude, "haiku", "claude_steer");
}

/// Now while a background command's notification waits in Claude Code's queue (trace `claude_steer_background`): the
/// note's turn comes first and the agent answers it (it used to be the notification's own turn, then the note's),
/// and the notification's turn after it shows the chat as working.
#[test]
#[ignore]
fn live_claude_steer_background() {
    let (mut hub, cwd) = plans_hub();
    let id = start(&mut hub, "claude_steer_background", ChatOptions { provider: Provider::Claude, cwd, resume: None, model: Some("haiku".into()), permission_mode: Some("bypassPermissions".into()), ladder: None, context: None, account: None, fork: None, safe_commands: None, effort: None, ultracode: None });
    let mut w = Watch::new();
    w.until(&hub, id, 60, "ready", is_ready);
    hub.chat_mut(id)
        .unwrap()
        .send("Do exactly these steps, one tool call each, no commentary: 1) Bash `sleep 3; echo bgdone` with run_in_background true. 2) Bash `sleep 9` (foreground). 3) Bash `sleep 9` (foreground). 4) reply DONE.")
        .unwrap();
    let fg = |e: &ChatEventKind| matches!(e, ChatEventKind::ToolStart { parent_tool_id: None, name, input, .. } if name == "Bash" && input["run_in_background"] != true);
    let cut = match w.until(&hub, id, 120, "the foreground step", fg) {
        ChatEventKind::ToolStart { id, .. } => id,
        _ => unreachable!(),
    };
    // The background command finishes meanwhile; its notification waits in the CLI's queue.
    std::thread::sleep(Duration::from_secs(5));
    let note = hub.chat_mut(id).unwrap().steer("New instruction: reply with exactly the word BANANA and nothing else.", true).unwrap();
    let got = w.until(&hub, id, 120, "note delivered", |e| steer_state(e, &note).is_some());
    assert_eq!(steer_state(&got, &note), Some((SteerState::Interrupted, Some(cut))));
    let first = w.until(&hub, id, 120, "the next reply", |e| matches!(e, ChatEventKind::AssistantMessage { parent_tool_id: None, .. }));
    let ChatEventKind::AssistantMessage { text, .. } = first else { unreachable!() };
    assert!(text.contains("BANANA"), "the first reply after the note answers it: {text}");
    assert!(w.turn_end(&hub, id));
    // Then (usually) the CLI's own turn for the notification: working while it runs, idle after.
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && hub.chat(id).unwrap().state() != coool_core::chat::ChatState::Idle {
        std::thread::sleep(Duration::from_millis(200));
    }
    std::thread::sleep(Duration::from_secs(8));
    let (evs, _) = hub.chat(id).unwrap().events_since(w.seq);
    for e in evs {
        println!("{}", serde_json::to_string(&e).unwrap());
    }
    assert_eq!(hub.chat(id).unwrap().state(), coool_core::chat::ChatState::Idle);
    hub.kill_all();
}

#[test]
#[ignore]
fn live_codex_steer() {
    live_steer(Provider::Codex, "gpt-5.6-luna", "codex_steer");
}

fn plans_hub() -> (Hub, String) {
    let d = dir().join("plans");
    std::fs::create_dir_all(&d).unwrap();
    let mut hub = Hub::new(Duration::from_secs(600));
    hub.set_own_sessions_file(None);
    hub.set_client_name(coool_core::origin::TEST_CLIENT_NAME);
    (hub, d.to_string_lossy().into_owned())
}

/// Allows every permission request until the turn ends.
fn answer_all(w: &mut Watch, hub: &mut Hub, id: usize) {
    while let ChatEventKind::PermissionRequest { request_id, .. } = w.until(hub, id, 240, "turn_end", |e| matches!(e, ChatEventKind::TurnEnd { .. } | ChatEventKind::PermissionRequest { .. })) {
        hub.chat_mut(id).unwrap().respond_permission(&request_id, true, false).unwrap();
    }
}

/// The task list (trace `claude_tasks`). Claude Code 2.1.325 offers its task
/// tools only on older models, and `TaskCreate`/`TaskUpdate` rather than
/// `TodoWrite` (unless CLAUDE_CODE_ENABLE_TASKS=0): the driver adds a
/// `TodoWrite` view of the whole list after each change.
#[test]
#[ignore]
fn live_claude_tasks() {
    let (mut hub, cwd) = plans_hub();
    let opts = ChatOptions { provider: Provider::Claude, cwd, resume: None, model: Some("claude-haiku-4-5-20251001".into()), permission_mode: None, ladder: None, context: None, account: None, fork: None, safe_commands: None, effort: None, ultracode: None };
    let id = start(&mut hub, "claude_tasks", opts);
    let mut w = Watch::new();
    w.until(&hub, id, 60, "ready", is_ready);
    hub.chat_mut(id).unwrap().send("Use the TaskCreate tool to make a 3-item todo list for writing a haiku, then do the items one by one, marking each in_progress and then completed with TaskUpdate. Keep everything very short and do not create files.").unwrap();
    answer_all(&mut w, &mut hub, id);
    hub.kill_all();
    let views: Vec<&serde_json::Value> = w.all.iter().filter_map(|e| match e { ChatEventKind::ToolStart { name, input, .. } if name == "TodoWrite" => Some(input), _ => None }).collect();
    assert!(views.last().is_some_and(|v| v["_synthetic"] == true && v["todos"].as_array().is_some_and(|t| !t.is_empty() && t.iter().all(|t| t["status"] == "completed"))), "{views:?}");
}

/// Plan mode (trace `claude_plan_mode`): ExitPlanMode asks with the plan;
/// denied once (keep planning), then approved.
#[test]
#[ignore]
fn live_claude_plan_mode() {
    let (mut hub, cwd) = plans_hub();
    let opts = ChatOptions { provider: Provider::Claude, cwd, resume: None, model: Some("haiku".into()), permission_mode: Some("plan".into()), ladder: None, context: None, account: None, fork: None, safe_commands: None, effort: None, ultracode: None };
    let id = start(&mut hub, "claude_plan_mode", opts);
    let mut w = Watch::new();
    w.until(&hub, id, 60, "ready", is_ready);
    hub.chat_mut(id).unwrap().send("Plan how you would add a README to this folder; do not write anything. Keep the plan to three short bullet points, then present it with the ExitPlanMode tool.").unwrap();
    let mut asked = 0;
    let mut turns = 0;
    while turns < 3 && asked < 2 {
        match w.until(&hub, id, 240, "turn_end", |e| matches!(e, ChatEventKind::TurnEnd { .. } | ChatEventKind::PermissionRequest { .. } | ChatEventKind::Question { .. })) {
            // After approval it may ask what the folder is for: declined.
            ChatEventKind::Question { request_id, .. } => hub.chat_mut(id).unwrap().respond_permission(&request_id, false, false).unwrap(),
            ChatEventKind::PermissionRequest { request_id, tool, input, .. } if tool == "ExitPlanMode" => {
                asked += 1;
                assert!(input["plan"].as_str().is_some_and(|p| !p.is_empty()), "{input}");
                hub.chat_mut(id).unwrap().respond_permission(&request_id, asked > 1, false).unwrap();
            }
            ChatEventKind::PermissionRequest { request_id, .. } => hub.chat_mut(id).unwrap().respond_permission(&request_id, false, false).unwrap(),
            _ => {
                turns += 1;
                if asked == 1 {
                    hub.chat_mut(id).unwrap().send("Make it two bullet points and present it with ExitPlanMode again. Still write nothing.").unwrap();
                }
            }
        }
    }
    hub.kill_all();
    assert_eq!(asked, 2, "asked twice");
}

/// Codex's plan tool (trace `codex_plan`) becomes `update_plan` tool events.
#[test]
#[ignore]
fn live_codex_plan() {
    let (mut hub, cwd) = plans_hub();
    let opts = ChatOptions { provider: Provider::Codex, cwd, resume: None, model: Some("gpt-5.6-luna".into()), permission_mode: Some("never".into()), ladder: None, context: None, account: None, fork: None, safe_commands: None, effort: None, ultracode: None };
    let id = start(&mut hub, "codex_plan", opts);
    let mut w = Watch::new();
    w.until(&hub, id, 60, "ready", is_ready);
    hub.chat_mut(id).unwrap().send("Use your plan tool to make a 3-step plan for writing a haiku, then do the steps one by one (just think, no commands), updating the plan as each is done. Then reply with the haiku.").unwrap();
    answer_all(&mut w, &mut hub, id);
    hub.kill_all();
    assert!(w.all.iter().any(|e| matches!(e, ChatEventKind::ToolStart { name, input, .. } if name == "update_plan" && input["plan"].is_array())), "plan updates reach the chat");
}

#[test]
#[ignore]
fn live_codex() {
    let d = dir().join("codex");
    std::fs::create_dir_all(&d).unwrap();
    let cwd = d.to_string_lossy().into_owned();
    let mut hub = Hub::new(Duration::from_secs(600));
    hub.set_own_sessions_file(None);
    hub.set_client_name(coool_core::origin::TEST_CLIENT_NAME);
    let opts = ChatOptions { provider: Provider::Codex, cwd: cwd.clone(), resume: None, model: Some("gpt-5.6-luna".into()), permission_mode: Some("untrusted".into()), ladder: None, context: None, account: None, fork: None, safe_commands: None, effort: None, ultracode: None };
    let id = start(&mut hub, "codex_approval_interrupt_model", opts);
    let mut w = Watch::new();
    w.until(&hub, id, 60, "ready", is_ready);

    hub.chat_mut(id).unwrap().send("Run the shell command: touch b.txt  Then reply with the word done.").unwrap();
    let r = w.perm(&hub, id);
    hub.chat_mut(id).unwrap().respond_permission(&r, true, false).unwrap();
    assert!(w.turn_end(&hub, id));
    assert!(d.join("b.txt").exists());

    hub.chat_mut(id).unwrap().send("Run the shell command: touch c.txt  If it is declined, reply with the word declined and do nothing else.").unwrap();
    let r = w.perm(&hub, id);
    hub.chat_mut(id).unwrap().respond_permission(&r, false, false).unwrap();
    w.turn_end(&hub, id);
    assert!(!d.join("c.txt").exists());

    hub.chat_mut(id).unwrap().send("Count from 1 to 300, one number per line, no other text.").unwrap();
    w.until(&hub, id, 120, "text_delta", |e| matches!(e, ChatEventKind::TextDelta { .. }));
    hub.chat_mut(id).unwrap().interrupt().unwrap();
    assert!(!w.turn_end(&hub, id));

    hub.chat_mut(id).unwrap().set_model("gpt-5.6-terra").unwrap();
    hub.chat_mut(id).unwrap().send("reply with the word ok").unwrap();
    w.until(&hub, id, 120, "answer on new model", |e| matches!(e, ChatEventKind::AssistantMessage { model, .. } if model == "gpt-5.6-terra"));
    assert!(w.turn_end(&hub, id));
    for cmd in ["/status", "/diff"] {
        hub.chat_mut(id).unwrap().send(cmd).unwrap();
    }
    w.until(&hub, id, 10, "diff notice", |e| matches!(e, ChatEventKind::Notice { needs_terminal: true, .. }));

    let info = hub.chat(id).unwrap().info();
    // The rollout may land a moment after the turn.
    let deadline = Instant::now() + Duration::from_secs(10);
    let s = loop {
        let sessions = hub.refresh(false);
        if let Some(s) = sessions.into_iter().find(|s| s.chat == Some(id)) {
            break s;
        }
        assert!(Instant::now() < deadline, "chat linked to its rollout");
        thread::sleep(Duration::from_millis(200));
    };
    assert_eq!(Some(&s.id), info.session_id.as_ref());
    println!("models: {:?}", s.models);
    let names: Vec<&str> = s.models.iter().map(|m| m.model.as_str()).collect();
    assert!(names.contains(&"gpt-5.6-luna") && names.contains(&"gpt-5.6-terra"), "{names:?}");
    hub.kill_all();
    assert!(!hub.chat(id).unwrap().is_running());
}

/// CHAT_SPEC "Effort" with the real CLIs: read, switched, a turn on it, and (Claude) ultracode on and off.
#[test]
#[ignore]
fn effort_both() {
    for (provider, model) in [(Provider::Claude, "haiku"), (Provider::Codex, "gpt-6-luna")] {
        let mut hub = Hub::new(Duration::from_secs(600));
        let cwd = dir().to_string_lossy().into_owned();
        let id = start(&mut hub, "effort", ChatOptions { provider, cwd, resume: None, model: Some(model.into()), permission_mode: None, ladder: None, context: None, account: None, fork: None, safe_commands: None, effort: None, ultracode: None });
        let mut w = Watch::new();
        let ChatEventKind::Effort { levels, .. } = w.until(&hub, id, 60, "effort", |e| matches!(e, ChatEventKind::Effort { .. })) else { unreachable!() };
        assert!(levels.iter().any(|l| l == "high"), "{levels:?}");
        hub.chat_mut(id).unwrap().set_effort(Some("high"), None).unwrap();
        w.until(&hub, id, 30, "high", |e| matches!(e, ChatEventKind::Effort { level: Some(l), .. } if l == "high"));
        if provider == Provider::Claude {
            // Ultracode stays on while the level changes.
            hub.chat_mut(id).unwrap().set_effort(None, Some(true)).unwrap();
            for l in ["low", "max", "high"] {
                hub.chat_mut(id).unwrap().set_effort(Some(l), None).unwrap();
                w.until(&hub, id, 30, l, |e| matches!(e, ChatEventKind::Effort { level: Some(x), ultracode: Some(true), .. } if x == l));
            }
            for on in [false, true, false] {
                hub.chat_mut(id).unwrap().set_effort(None, Some(on)).unwrap();
                w.until(&hub, id, 30, "ultracode", |e| matches!(e, ChatEventKind::Effort { level: Some(l), ultracode: Some(u), .. } if l == "high" && *u == on));
            }
        }
        hub.chat_mut(id).unwrap().send("Reply with the single word ok.").unwrap();
        assert!(w.turn_end(&hub, id));
        if provider == Provider::Claude {
            hub.chat_mut(id).unwrap().send("/effort low").unwrap();
            w.until(&hub, id, 60, "typed", |e| matches!(e, ChatEventKind::Effort { level: Some(l), .. } if l == "low"));
        }
        hub.chat_mut(id).unwrap().stop();
    }
}
