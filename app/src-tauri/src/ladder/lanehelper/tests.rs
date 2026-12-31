use super::*;
use coool_core::ladder::{ExtraLanes, HelperOf, Ladder, Role, Tier};
use coool_core::model::Provider;

const OC: &str = "opencode-go/glm-5.2";
const AG: &str = "gemini-4-hydrogen-low";

fn ladder() -> Ladder {
    Ladder {
        extra: vec![
            ExtraLanes { cli: LaneCli::Opencode, tiers: vec![Tier { role: Role::Bulk, model: OC.into(), label: String::new() }] },
            ExtraLanes { cli: LaneCli::Antigravity, tiers: vec![Tier { role: Role::Bulk, model: AG.into(), label: String::new() }] },
        ],
        wall: "'/x/coool' --coool-lane-wall".into(),
        tools: true,
        ..Default::default()
    }
}

fn ready() -> budget::Cli {
    budget::Cli { installed: true, version: Some("1".into()), logged_in: Some(true), ..Default::default() }
}

fn inputs() -> Inputs {
    Inputs {
        now_ms: 1_800_000_000_000,
        provider: Provider::Claude,
        model: "claude-opus-5-5".into(),
        ladder: ladder(),
        claude: ready(),
        codex: ready(),
        opencode: ready(),
        antigravity: ready(),
        usage_claude: None,
        usage_codex: None,
        usage_antigravity: Vec::new(),
        opencode_spend: None,
        usage_opencode: Vec::new(),
        opencode_usage_error: None,
        image: Default::default(),
        ffmpeg: false,
        pilot_key: false,
        load: budget::Load { cores: 10, load1: 1.0, ..Default::default() },
        running: 0,
        reserve: 10.0,
        caps: Default::default(),
        unavailable: Vec::new(),
    }
}

fn req(cli: LaneCli, model: &str) -> Req {
    Req { cli, model: model.into(), brief: "Say hi.".into(), title: None, worktree: false, write: false }
}

fn models() -> Vec<String> {
    vec![OC.into(), "opencode-go/kimi-k2.6".into(), AG.into()]
}

fn ctx<'a>(i: &'a Inputs, mode: &'a str, m: &'a [String], busy: bool) -> Ctx<'a> {
    Ctx { inputs: i, mode, models: m, busy_here: busy }
}

#[test]
fn the_command_is_the_policy_s_lane_form_and_passes_the_wall() {
    let dir = "/Users/dev/code/app";
    let a = wall_args(LaneCli::Opencode, false, dir, OC, "Read src/a.rs and summarise it.");
    assert_eq!(a, ["read-only", dir, "--", "opencode", "run", "-m", OC, "--dir", dir, "--agent", "plan", "--format", "default", "Read src/a.rs and summarise it."]);
    let w = wall_args(LaneCli::Opencode, true, dir, OC, "Fix it.");
    assert_eq!((w[0].as_str(), w[10].as_str()), ("workspace-write", "build"));
    let g = wall_args(LaneCli::Antigravity, false, dir, AG, "Classify these rows.");
    assert_eq!(g, ["read-only", dir, "--", "agy", "-p", "Classify these rows.", "--model", AG, "--output-format", "text", "--print-timeout", "840s"]);
    let gw = wall_args(LaneCli::Antigravity, true, dir, AG, "Edit src/a.rs.");
    assert!(gw.windows(2).any(|p| p == ["--mode", "accept-edits"]) && gw[0] == "workspace-write");
    // The wall's allowlist takes each of them as they are (no bypass flag, nothing it would refuse).
    for x in [&a, &w] {
        assert_eq!(crate::lanewall::opencode_args(&x[4..], dir).unwrap(), x[4..].to_vec());
    }
    for x in [&g, &gw] {
        assert_eq!(crate::lanewall::agy_args(&x[4..]).unwrap(), x[4..].to_vec());
    }
    for x in [&a, &w, &g, &gw] {
        let joined = x.join(" ").to_lowercase();
        for bad in ["--auto", "--dangerously", "skip-permissions", "--mode auto", "--settings", "yolo"] {
            assert!(!joined.contains(bad), "{bad}");
        }
    }
    // The same shapes the policy gives a lead (crates/core/src/ladder `extra_command`).
    let form = coool_core::ladder::extra_command(LaneCli::Opencode, "W");
    assert!(form.contains("-- opencode run -m <model> --dir \"<dir>\" --agent <plan|build> --format default \"<brief>\""), "{form}");
    let form = coool_core::ladder::extra_command(LaneCli::Antigravity, "W");
    assert!(form.contains("-- agy -p \"<brief>\" --model <model> [--mode accept-edits] --output-format text"), "{form}");
    // A brief the wall would read as a flag gets a first line.
    assert_eq!(lane_brief("  - list the files\n- then"), "Brief:\n- list the files\n- then");
    assert_eq!(lane_brief(" hi "), "hi");
    assert!(crate::lanewall::agy_args(&wall_args(LaneCli::Antigravity, false, dir, AG, &lane_brief("-x"))[4..]).is_ok());
    assert_eq!((lane_cli("opencode"), lane_cli("antigravity"), lane_cli("agy"), lane_cli("codex")), (Some(LaneCli::Opencode), Some(LaneCli::Antigravity), Some(LaneCli::Antigravity), None));
}

#[test]
fn colour_codes_go_and_cut_characters_join() {
    let mut p = Plain::default();
    assert_eq!(p.push(b"\x1b[1;32mok\x1b[0m done\r\n"), "ok done\n");
    // A sequence and a UTF-8 character cut between reads.
    assert_eq!(p.push(b"a\x1b["), "a");
    assert_eq!(p.push(b"31mb \xc3"), "b ");
    assert_eq!(p.push(b"\xa9t\x1b]0;title\x07c\x1b]8;;x\x1b\\d"), "\u{e9}tcd");
    assert_eq!(p.push(b"\x07bell\ttab"), "bell\ttab");
}

#[test]
fn the_tail_keeps_the_end_and_offsets_stay_valid() {
    let mut t = Tail::new(100);
    for i in 0..50 {
        t.push(&format!("line {i:03}\n"));
    }
    assert!(t.buf.len() <= 100 && t.dropped > 0);
    assert_eq!(t.end(), 50 * 9);
    assert!(t.buf.ends_with("line 049\n"));
    let (from, text) = t.since(0);
    assert_eq!((from, text.len() as u64), (t.dropped, t.end() - t.dropped), "a dropped start reads from the oldest kept byte");
    let (from, text) = t.since(t.end() - 9);
    assert_eq!((from, text), (t.end() - 9, "line 049\n"));
    assert_eq!(t.since(u64::MAX).1, "");
    // Never cut inside a character.
    let mut u = Tail::new(10);
    u.push("ééééééééé");
    assert!(u.buf.chars().all(|c| c == 'é'));
}

#[test]
fn the_checks_refuse_what_they_must() {
    let m = models();
    let i = inputs();
    let p = check(&req(LaneCli::Opencode, OC), &ctx(&i, "default", &m, false)).unwrap();
    assert_eq!(p, Plan { cli: LaneCli::Opencode, model: OC.into(), write: false, depth: 1 });
    assert!(check(&req(LaneCli::Antigravity, AG), &ctx(&i, "default", &m, false)).is_ok());
    // Model: named, and one the CLI lists.
    assert!(check(&req(LaneCli::Opencode, ""), &ctx(&i, "default", &m, false)).unwrap_err().contains("explicitly"));
    let e = check(&req(LaneCli::Opencode, "opencode-go/made-up"), &ctx(&i, "default", &m, false)).unwrap_err();
    assert!(e.contains("not a model OpenCode lists") && e.contains(OC), "{e}");
    assert!(check(&req(LaneCli::Opencode, OC), &ctx(&i, "default", &[], false)).unwrap_err().contains("couldn't read"));
    // Depth.
    let deep = Inputs { ladder: Ladder { helper: Some(HelperOf { parent: 1, depth: 2, devices: None, write: false }), ..ladder() }, ..inputs() };
    assert!(check(&req(LaneCli::Opencode, OC), &ctx(&deep, "default", &m, false)).unwrap_err().contains("depth limit"));
    let one = Inputs { ladder: Ladder { helper: Some(HelperOf { parent: 1, depth: 1, devices: None, write: false }), ..ladder() }, ..inputs() };
    assert_eq!(check(&req(LaneCli::Opencode, OC), &ctx(&one, "default", &m, false)).unwrap().depth, 2);
    // `can`'s preflight: not installed, signed out, no wall, lanes off in Settings, usage inside the reserve.
    let gone = Inputs { opencode: budget::Cli::default(), ..inputs() };
    assert!(check(&req(LaneCli::Opencode, OC), &ctx(&gone, "default", &m, false)).unwrap_err().contains("isn't installed"));
    let out = Inputs { antigravity: budget::Cli { logged_in: Some(false), ..ready() }, ..inputs() };
    assert!(check(&req(LaneCli::Antigravity, AG), &ctx(&out, "default", &m, false)).unwrap_err().contains("not signed in for coool"));
    let nowall = Inputs { ladder: Ladder { wall: String::new(), ..ladder() }, ..inputs() };
    assert!(check(&req(LaneCli::Opencode, OC), &ctx(&nowall, "default", &m, false)).unwrap_err().contains("wall"));
    let off = Inputs { ladder: Ladder { extra: vec![ladder().extra[1].clone()], ..ladder() }, ..inputs() };
    assert!(check(&req(LaneCli::Opencode, OC), &ctx(&off, "default", &m, false)).unwrap_err().contains("off for this chat"));
    let w = coool_core::usage::UsageWindow { id: "weekly".into(), label: "Weekly".into(), kind: "weekly".into(), used_percent: Some(95.0), resets_ms: Some(1_800_000_000_000 + 3_600_000), window_minutes: None, model: None, severity: None, binding: None, as_of_ms: 0, detail: None };
    let full = Inputs { usage_antigravity: vec![w], ..inputs() };
    assert!(check(&req(LaneCli::Antigravity, AG), &ctx(&full, "default", &m, false)).unwrap_err().contains("usage too low"));
    // The parallel cap counts lanes with chats (the caller adds them to `running`).
    let busy = Inputs { running: 4, ..inputs() };
    assert!(check(&req(LaneCli::Opencode, OC), &ctx(&busy, "default", &m, false)).unwrap_err().contains("4 helpers already running"));
    // Write: only for a chat that may edit without asking, and in a worktree when another helper runs here.
    let wr = Req { write: true, ..req(LaneCli::Opencode, OC) };
    assert!(check(&wr, &ctx(&i, "default", &m, false)).unwrap_err().contains("may edit without asking"));
    assert!(check(&wr, &ctx(&i, "plan", &m, false)).is_err());
    assert!(check(&wr, &ctx(&i, "acceptEdits", &m, false)).unwrap().write);
    assert!(check(&wr, &ctx(&i, "bypassPermissions", &m, false)).unwrap().write);
    assert!(check(&wr, &ctx(&i, "acceptEdits", &m, true)).unwrap_err().contains("worktree: true"));
    assert!(check(&Req { worktree: true, ..wr.clone() }, &ctx(&i, "acceptEdits", &m, true)).is_ok());
    let codex = Inputs { provider: Provider::Codex, ..inputs() };
    assert!(check(&wr, &ctx(&codex, "on-request", &m, false)).is_ok());
    assert!(check(&wr, &ctx(&codex, "untrusted", &m, false)).is_err());
    // A read-only run doesn't care who else runs here.
    assert!(check(&req(LaneCli::Opencode, OC), &ctx(&i, "default", &m, true)).is_ok());
    // The tool's arguments.
    let r = Req::from_args(LaneCli::Antigravity, &json!({"model": AG, "brief": "  x ", "write": true, "worktree": true, "title": " T "})).unwrap();
    assert_eq!((r.brief.as_str(), r.write, r.worktree, r.title.as_deref()), ("x", true, true, Some("T")));
    assert!(Req::from_args(LaneCli::Opencode, &json!({"model": OC})).unwrap_err().contains("brief"));
}

#[test]
fn an_opencode_chat_helper_is_plan_or_build_never_wider_than_the_lead() {
    let m = models();
    let i = inputs();
    // `chat: true` asks for the chat form; the gate is OpenCode's, and the off switch refuses it.
    assert!(wants_chat(&json!({"chat": true})) && !wants_chat(&json!({"chat": "yes"})) && !wants_chat(&json!({})));
    assert!(chat_gate(LaneCli::Opencode, true).is_ok());
    assert!(chat_gate(LaneCli::Opencode, false).unwrap_err().contains("COOOL_ACP_CHATS=0"));
    assert!(chat_gate(LaneCli::Antigravity, true).unwrap_err().contains("one-shot lanes only"));
    // Read-only (plan) unless the lead may edit without asking and `write` is asked: then build.
    let plan = check(&req(LaneCli::Opencode, OC), &ctx(&i, "acceptEdits", &m, false)).unwrap();
    assert_eq!(chat_mode(&plan), "plan", "no `write`: plan even for a lead in Accept edits");
    let wr = Req { write: true, ..req(LaneCli::Opencode, OC) };
    assert!(check(&wr, &ctx(&i, "default", &m, false)).is_err(), "a lead that asks can't get a build helper");
    assert!(check(&wr, &ctx(&i, "plan", &m, false)).is_err());
    let build = check(&wr, &ctx(&i, "acceptEdits", &m, false)).unwrap();
    assert_eq!(chat_mode(&build), "build");
    assert_eq!(chat_mode(&check(&wr, &ctx(&i, "bypassPermissions", &m, false)).unwrap()), "build", "never more than build");
    // What it starts with: OpenCode, its mode, the listed model; no Ladder, account or context.
    let o = chat_options(&build, "/w");
    assert_eq!((o.provider, o.cwd.as_str(), o.model.as_deref(), o.permission_mode.as_deref()), (Provider::OpenCode, "/w", Some(OC), Some("build")));
    assert!(o.ladder.is_none() && o.account.is_none() && o.context.is_none() && o.resume.is_none() && o.fork.is_none());
    assert_eq!(chat_options(&plan, "/w").permission_mode.as_deref(), Some("plan"));
    // The forms' words.
    assert!(opencode_forms(true).contains("`chat: true`") && !opencode_forms(false).contains("`chat: true`"));
}

/// A stand-in for `coool --coool-lane-wall …`: a script run as the wall's executable (its arguments are ignored).
fn standin(name: &str, body: &str) -> (PathBuf, PathBuf) {
    let base = PathBuf::from(format!("/private/tmp/coool-lanehelper-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("dir")).unwrap();
    let s = base.join("standin.sh");
    std::fs::write(&s, format!("#!/bin/sh\n{body}\n")).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&s, std::fs::Permissions::from_mode(0o755)).unwrap();
    (base, s)
}

fn plan(cli: LaneCli, write: bool) -> Plan {
    Plan { cli, model: if cli == LaneCli::Opencode { OC.into() } else { AG.into() }, write, depth: 1 }
}

fn state(l: &Lanes, id: usize) -> RunState {
    l.log(id, 0).unwrap().state
}

#[test]
fn a_run_streams_then_ends_with_its_answer_and_wait_s_shape() {
    let (base, s) = standin("ok", "echo 'working on it'\nsleep 1\nprintf '\\033[32mThe answer is 42.\\033[0m\\n'\necho 'a warning' >&2\nexit 0");
    let lanes = Lanes::default();
    let dir = base.join("dir").to_string_lossy().into_owned();
    let id = lanes.start(7, &plan(LaneCli::Opencode, false), &req(LaneCli::Opencode, OC), &dir, None, &Launcher::Exe(s), Some(&base.join("logs")), None, Duration::from_secs(30)).unwrap();
    assert!(Lanes::is_lane(id) && id > ID_BASE);
    assert_eq!(lanes.running(), 1);
    assert!(lanes.running_in(&dir));
    // Live output before the end.
    let t = Instant::now();
    while !lanes.log(id, 0).unwrap().text.contains("working on it") && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let c = lanes.log(id, 0).unwrap();
    assert!(c.text.contains("working on it") && c.state == RunState::Running, "{c:?}");
    // Not done yet: `wait` would say running and collect nothing.
    let v = lanes.result(id).unwrap();
    assert_eq!((v["state"].as_str(), v["ok"].is_null(), v["result"].as_str()), (Some("running"), true, Some("")));
    assert_eq!(lanes.uncollected(7), vec![id]);
    lanes.wait_for(&[id], Duration::from_secs(10));
    assert_eq!(state(&lanes, id), RunState::Done);
    let v = lanes.result(id).unwrap();
    assert_eq!(v["helper"], id);
    assert_eq!((v["kind"].as_str(), v["provider"].as_str(), v["model"].as_str(), v["state"].as_str()), (Some("lane"), Some("OpenCode"), Some(OC), Some("done")));
    assert_eq!((v["ok"].as_bool(), v["exit"].as_i64(), v["access"].as_str()), (Some(true), Some(0), Some("read-only")));
    assert_eq!(v["result"].as_str(), Some("working on it\nThe answer is 42."), "stdout only, colour codes gone");
    assert!(v["seconds"].as_u64().unwrap() >= 1 && v["error"].is_null() && v["changed"].is_null() && v["worktree"].is_null());
    let log = PathBuf::from(v["log"].as_str().unwrap());
    let disk = std::fs::read_to_string(&log).unwrap();
    assert!(disk.contains("Say hi.") && disk.contains("The answer is 42.") && disk.contains("a warning"), "{disk}");
    // Collected: the next `wait` without ids leaves it out; `helpers` still lists it; its row says how it ended.
    assert!(lanes.uncollected(7).is_empty());
    let l = lanes.listed(7);
    assert_eq!((l.len(), l[0]["state"].as_str()), (1, Some("done")));
    assert!(lanes.listed(8).is_empty() && lanes.owned_by(7, id) && !lanes.owned_by(8, id));
    let row = &lanes.rows()[0];
    assert_eq!((row.state, row.exit, row.cli, row.title.as_str()), (RunState::Done, Some(0), LaneCli::Opencode, "Say hi."));
    assert_eq!(row.last.as_deref(), Some("The answer is 42."), "done: its answer's last line, not the stderr after it");
    assert_eq!(last_line("a\n\nb  \n[coool] stopped\n"), Some("b".into()));
    assert!(row.command.contains("--coool-lane-wall read-only") && row.command.contains("opencode run -m opencode-go/glm-5.2"), "{}", row.command);
    assert!(!lanes.stop(id), "an ended run isn't stopped again");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_failure_says_how_and_falls_back_to_the_transcript() {
    let (base, s) = standin("fail", "echo 'Error: unknown model' >&2\nexit 3");
    let lanes = Lanes::default();
    let dir = base.join("dir").to_string_lossy().into_owned();
    let id = lanes.start(1, &plan(LaneCli::Antigravity, false), &req(LaneCli::Antigravity, AG), &dir, None, &Launcher::Exe(s), None, None, Duration::from_secs(30)).unwrap();
    lanes.wait_for(&[id], Duration::from_secs(10));
    let v = lanes.result(id).unwrap();
    assert_eq!((v["state"].as_str(), v["ok"].as_bool(), v["exit"].as_i64(), v["provider"].as_str()), (Some("failed"), Some(false), Some(3), Some("Antigravity")));
    assert_eq!(v["error"].as_str(), Some("exited with status 3"));
    assert!(v["result"].as_str().unwrap().contains("Error: unknown model"), "nothing on stdout: the transcript");
    // A launcher that can't start at all.
    let id = lanes.start(1, &plan(LaneCli::Opencode, false), &req(LaneCli::Opencode, OC), &dir, None, &Launcher::Exe(base.join("missing")), None, None, Duration::from_secs(30)).unwrap();
    lanes.wait_for(&[id], Duration::from_secs(5));
    let v = lanes.result(id).unwrap();
    assert!(v["state"] == "failed" && v["error"].as_str().unwrap().starts_with("couldn't start"), "{v}");
    let _ = std::fs::remove_dir_all(&base);
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

fn pid_in(f: &Path) -> i32 {
    let t = Instant::now();
    loop {
        if let Some(p) = std::fs::read_to_string(f).ok().and_then(|s| s.trim().parse().ok()) {
            return p;
        }
        assert!(t.elapsed() < Duration::from_secs(5), "no pid written");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn stop_ends_the_whole_group_and_the_time_limit_says_so() {
    // A run that starts a child of its own, then ignores TERM: KILL follows, child and all.
    let (base, s) = standin("stop", "trap '' TERM\nsleep 60 &\necho $! > \"$(dirname \"$0\")/child.pid\"\necho started\nwhile true; do sleep 1; done");
    let lanes = Lanes::default();
    let dir = base.join("dir").to_string_lossy().into_owned();
    let id = lanes.start(1, &plan(LaneCli::Opencode, false), &req(LaneCli::Opencode, OC), &dir, None, &Launcher::Exe(s.clone()), None, None, Duration::from_secs(60)).unwrap();
    let child = pid_in(&base.join("child.pid"));
    assert!(alive(child));
    let t = Instant::now();
    assert!(lanes.stop(id));
    lanes.wait_for(&[id], Duration::from_secs(10));
    assert!(t.elapsed() >= KILL_AFTER && t.elapsed() < KILL_AFTER + Duration::from_secs(3), "TERM ignored, KILL after {:?}", t.elapsed());
    let v = lanes.result(id).unwrap();
    assert_eq!((v["state"].as_str(), v["ok"].as_bool(), v["error"].as_str()), (Some("stopped"), Some(false), Some("stopped")));
    std::thread::sleep(Duration::from_millis(200));
    assert!(!alive(child), "the run's own child went with it");
    assert!(lanes.log(id, 0).unwrap().text.contains("[coool] stopped"));
    // The time limit.
    std::fs::remove_file(base.join("child.pid")).unwrap();
    let id = lanes.start(1, &plan(LaneCli::Opencode, false), &req(LaneCli::Opencode, OC), &dir, None, &Launcher::Exe(s), None, None, Duration::from_secs(1)).unwrap();
    let child = pid_in(&base.join("child.pid"));
    lanes.wait_for(&[id], Duration::from_secs(10));
    let v = lanes.result(id).unwrap();
    assert_eq!(v["state"].as_str(), Some("failed"));
    assert!(v["error"].as_str().unwrap().starts_with("stopped after 1 s: coool's time limit"), "{v}");
    std::thread::sleep(Duration::from_millis(200));
    assert!(!alive(child));
    // An orphan: its lead is gone.
    let (_, quick) = standin("orphan", "sleep 30");
    let a = lanes.start(5, &plan(LaneCli::Opencode, false), &req(LaneCli::Opencode, OC), &dir, None, &Launcher::Exe(quick.clone()), None, None, Duration::from_secs(60)).unwrap();
    let b = lanes.start(6, &plan(LaneCli::Opencode, false), &req(LaneCli::Opencode, OC), &dir, None, &Launcher::Exe(quick), None, None, Duration::from_secs(60)).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    lanes.reap(|p| p == 6);
    lanes.wait_for(&[a], Duration::from_secs(5));
    assert_eq!((state(&lanes, a), state(&lanes, b)), (RunState::Stopped, RunState::Running));
    lanes.stop_all();
    lanes.wait_for(&[b], Duration::from_secs(5));
    assert_eq!(state(&lanes, b), RunState::Stopped);
    let _ = std::fs::remove_dir_all(&base);
    let _ = std::fs::remove_dir_all(format!("/private/tmp/coool-lanehelper-test-orphan-{}", std::process::id()));
}

#[test]
fn output_is_capped_in_memory_and_on_disk() {
    // About 6 MB of output: memory keeps the end, the file stops at its cap.
    let (base, s) = standin("cap", "i=0; while [ $i -lt 60 ]; do head -c 100000 /dev/zero | tr '\\0' 'x'; echo; i=$((i+1)); done; echo THE-END");
    let lanes = Lanes::default();
    let dir = base.join("dir").to_string_lossy().into_owned();
    let id = lanes.start(1, &plan(LaneCli::Opencode, false), &req(LaneCli::Opencode, OC), &dir, None, &Launcher::Exe(s), Some(&base.join("logs")), None, Duration::from_secs(60)).unwrap();
    lanes.wait_for(&[id], Duration::from_secs(30));
    let c = lanes.log(id, 0).unwrap();
    assert!(c.clipped && c.text.len() <= LOG_KEEP && c.next > 6_000_000 && c.text.ends_with("THE-END\n"), "{} {}", c.text.len(), c.next);
    let v = lanes.result(id).unwrap();
    let r = v["result"].as_str().unwrap();
    assert!(r.starts_with("(clipped: the start is in the log)") && r.ends_with("THE-END") && r.chars().count() <= RESULT_MAX + 40);
    let disk = std::fs::metadata(v["log"].as_str().unwrap()).unwrap().len();
    assert!(disk > DISK_MAX && disk < DISK_MAX + 4096, "{disk}");
    assert!(std::fs::read_to_string(v["log"].as_str().unwrap()).unwrap().ends_with("[coool: the log stops here, at 4 MB]\n"));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_write_run_reports_the_files_it_changed() {
    let (base, s) = standin("write", "echo new > made.txt\necho more >> old.txt\necho done");
    let dir = base.join("dir");
    let git = |a: &[&str]| assert!(Command::new("git").arg("-C").arg(&dir).args(a).output().unwrap().status.success(), "{a:?}");
    git(&["init", "-q"]);
    std::fs::write(dir.join("old.txt"), "old\n").unwrap();
    std::fs::write(dir.join("dirty.txt"), "the lead's own edit\n").unwrap();
    git(&["add", "old.txt"]);
    git(&["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "x"]);
    let lanes = Lanes::default();
    let d = dir.to_string_lossy().into_owned();
    let id = lanes.start(1, &plan(LaneCli::Opencode, true), &Req { write: true, ..req(LaneCli::Opencode, OC) }, &d, None, &Launcher::Exe(s), None, None, Duration::from_secs(30)).unwrap();
    lanes.wait_for(&[id], Duration::from_secs(10));
    let v = lanes.result(id).unwrap();
    assert_eq!(v["access"].as_str(), Some("workspace-write"));
    assert_eq!(v["changed"], json!(["made.txt", "old.txt"]), "not the file that was already changed before it ran");
    let _ = std::fs::remove_dir_all(&base);
    let before: HashMap<String, String> = [("a".to_string(), "M|1".to_string()), ("gone".to_string(), "??|1".to_string())].into();
    let after: HashMap<String, String> = [("a".to_string(), "M|2".to_string()), ("b".to_string(), "??|1".to_string())].into();
    assert_eq!(changed_between(&before, &after), ["a", "b", "gone"]);
}

// ---------- real runs ----------

/// A scratch git project under /private/tmp for a real lane.
fn scratch(name: &str) -> PathBuf {
    let d = PathBuf::from(format!("/private/tmp/coool-lanehelper-real-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("notes.txt"), "The secret word is marmalade.\n").unwrap();
    crate::view3d::wall::canonical(&d)
}

/// The wall's way in: coool's own built executable when `COOOL_WALL_EXE` names it (the wrapper as a lead's shell
/// lane runs it), else the wrapper's steps in this process.
fn real_launcher() -> Launcher {
    match std::env::var("COOOL_WALL_EXE") {
        Ok(p) if Path::new(&p).is_file() => Launcher::Exe(PathBuf::from(p)),
        _ => Launcher::InProcess,
    }
}

/// The spawn path for real, short of a chat: the CLI's real status and model list, the checks, the run inside the
/// wall, live output before the end, the answer, then a deliberately slow run stopped.
fn real_run(cli: LaneCli) {
    crate::env::adopt_login_path();
    let (status, models): (budget::Cli, Vec<String>) = match cli {
        LaneCli::Opencode => (super::super::opencode_status(), super::super::opencode_models().into_iter().map(|m| m.id).collect()),
        _ => {
            let (a, m, _) = super::super::agy_status();
            (a, m.into_iter().map(|m| m.id).collect())
        }
    };
    println!("STATUS {status:?}\nMODELS {models:?}");
    // The cheapest each lists: OpenCode Go's GLM / Antigravity's Hydrogen low when there, else the first.
    let model = match cli {
        LaneCli::Opencode => models.iter().find(|m| m.contains("glm")).or(models.first()).cloned().expect("OpenCode lists models"),
        _ => models.iter().find(|m| m.contains("hydrogen-low")).or(models.iter().find(|m| m.contains("hydrogen"))).or(models.first()).cloned().expect("agy lists models"),
    };
    let mut i = inputs();
    match cli {
        LaneCli::Opencode => i.opencode = status,
        _ => i.antigravity = status,
    }
    i.ladder.extra = vec![ExtraLanes { cli, tiers: vec![Tier { role: Role::Bulk, model: model.clone(), label: String::new() }] }];
    i.ladder.wall = crate::lanewall::prefix();
    let launcher = real_launcher();
    println!("LAUNCHER {launcher:?}");
    let dir = scratch(cli.word());
    let d = dir.to_string_lossy().into_owned();
    let brief = "Read the file notes.txt in the current folder and reply with only the secret word it names.";
    let r = Req { cli, model: model.clone(), brief: brief.into(), title: Some("secret word".into()), worktree: false, write: false };
    let lanes = Lanes::default();
    let p = check(&r, &Ctx { inputs: &i, mode: "default", models: &models, busy_here: false }).expect("the checks pass");
    let t0 = Instant::now();
    let id = lanes.start(1, &p, &r, &d, None, &launcher, Some(&dir.join(".logs")), None, LIMIT).unwrap();
    println!("SPAWN {}", json!({ "helper": id, "kind": "lane", "provider": cli.name(), "model": model, "access": "read-only" }));
    let mut first: Option<Duration> = None;
    while !lanes.is_done(id) && t0.elapsed() < Duration::from_secs(300) {
        if first.is_none() && !lanes.log(id, 0).unwrap().text.trim().is_empty() {
            first = Some(t0.elapsed());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let total = t0.elapsed();
    let c = lanes.log(id, 0).unwrap();
    println!("TRANSCRIPT ({} bytes)\n{}\n-- end", c.next, c.text);
    let v = lanes.result(id).unwrap();
    println!("WAIT {}", serde_json::to_string_pretty(&v).unwrap());
    println!("FIRST OUTPUT AT {first:?} OF {total:?}");
    assert_eq!(v["state"].as_str(), Some("done"), "{v}");
    assert!(v["result"].as_str().unwrap().to_lowercase().contains("marmalade"), "{v}");
    assert!(first.is_some_and(|f| f < total), "output arrived before the end");
    // A slow run (a long answer), stopped.
    let slow = Req { brief: "Write a 2000-word essay on the history of marmalade, in plain prose. Do not use any tool.".into(), title: Some("slow".into()), ..r.clone() };
    let id = lanes.start(1, &p, &slow, &d, None, &launcher, None, None, LIMIT).unwrap();
    std::thread::sleep(Duration::from_secs(6));
    let pgid = lanes.map.lock().unwrap()[&id].run.lock().unwrap().pgid.expect("started");
    assert!(!lanes.is_done(id), "still running after 6 s");
    let t = Instant::now();
    assert!(lanes.stop(id));
    lanes.wait_for(&[id], Duration::from_secs(10));
    let v = lanes.result(id).unwrap();
    println!("STOPPED in {:?}: {}", t.elapsed(), serde_json::to_string(&v).unwrap());
    assert_eq!(v["state"].as_str(), Some("stopped"));
    std::thread::sleep(Duration::from_millis(300));
    // SAFETY: signal 0 to the group only checks whether any of it is left.
    let left = unsafe { libc::killpg(pgid, 0) } == 0;
    assert!(!left, "nothing of the run's process group is left");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `cargo test --lib real_lane_helper_opencode -- --ignored --nocapture` (OpenCode installed and signed in to Go).
#[test]
#[ignore]
fn real_lane_helper_opencode() {
    real_run(LaneCli::Opencode);
}

/// `cargo test --lib real_lane_helper_antigravity -- --ignored --nocapture` (agy installed and signed in).
#[test]
#[ignore]
fn real_lane_helper_antigravity() {
    real_run(LaneCli::Antigravity);
}
