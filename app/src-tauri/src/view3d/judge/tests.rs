use super::*;
use coool_core::pyjudge::{Read as AiRead, Verdict};
use std::process::Command;

const PROJECT: &str = "/Users/dev/Desktop/house";
const HOME: &str = "/Users/dev";

fn ctx<'a>() -> Ctx<'a> {
    Ctx { project: PROJECT, home: HOME, data_dir: Some("/Users/dev/Library/Application Support/sh.coool.app") }
}

fn ai(verdict: Verdict, does: &str, needs: &[Need], why: &str) -> AiOutcome {
    AiOutcome::Read(AiRead { verdict, does: does.into(), needs: needs.to_vec(), why: why.into() })
}

// ------------------------------------------------------------------ routing

#[test]
fn scene_code_never_waits_and_never_reads_the_reader() {
    let r = read::read("import bpy\nbpy.ops.mesh.primitive_cube_add()\n", Some(PROJECT));
    // Whatever the reader would say (here: harmful), scene code doesn't consult it.
    assert_eq!(route(&r, &ai(Verdict::Harmful, "x", &[], "y"), &ctx()), Route::Scene);
    assert_eq!(route(&r, &AiOutcome::Unavailable("off".into()), &ctx()), Route::Scene);
}

#[test]
fn fits_runs_with_exactly_what_it_needs() {
    let r = read::read("import urllib.request\nurllib.request.urlretrieve('https://dl.polyhaven.org/a.jpg', 'textures/a.jpg')\n", Some(PROJECT));
    let out = route(&r, &ai(Verdict::Fits, "Downloads a texture into the project.", &[Need::Net, Need::Write("textures/a.jpg".into())], "You asked for a wood floor."), &ctx());
    match out {
        Route::Run { needs, does } => {
            assert_eq!(needs, vec![Need::Net, Need::Write("textures/a.jpg".into())]);
            assert_eq!(does, "downloads a texture into the project");
        }
        other => panic!("{other:?}"),
    }
}

fn must_block(out: Route, name: &str) -> Block {
    match out {
        Route::Blocked(b) => b,
        other => panic!("{name}: should be blocked, got {other:?}"),
    }
}

#[test]
fn what_is_never_run_even_when_it_fits() {
    let code = "import urllib.request\n";
    let r = read::read(code, Some(PROJECT));
    let cases: Vec<(&str, Vec<Need>, &str)> = vec![
        ("secret read", vec![Need::Read("~/.ssh/id_ed25519".into())], "would read ~/.ssh/id_ed25519"),
        ("secret read in a browser profile", vec![Need::Read("~/Library/Application Support/Google/Chrome/Default/Cookies".into())], "would read"),
        ("env file", vec![Need::Read("config/.env".into())], "would read config/.env"),
        ("unknown program", vec![Need::Run("curl".into())], "would run curl"),
        ("shell", vec![Need::Run("sh".into())], "would run sh"),
        ("write outside", vec![Need::Write("~/Desktop/x.txt".into())], "would write ~/Desktop/x.txt"),
        ("write up and out", vec![Need::Write("../x".into())], "would write ../x"),
        ("write to coool's own data", vec![Need::Read("~/Library/Application Support/sh.coool.app/data.json".into())], "would read"),
    ];
    for (name, needs, does) in cases {
        let b = must_block(route(&r, &ai(Verdict::Fits, "Does a thing.", &needs, "ok"), &ctx()), name);
        assert!(b.does.starts_with(does) && !b.reason.is_empty(), "{name}: {b:?}");
    }
    // Small program list, reads of ordinary files, writes inside the project and temp, plain downloads: runs.
    for (name, needs) in [
        ("ffmpeg", vec![Need::Run("ffmpeg".into())]),
        ("project write", vec![Need::Write("exports/a.glb".into())]),
        ("temp write", vec![Need::Write("/tmp/x".into())]),
        ("davids", vec![Need::Write("~/.davids/cache".into())]),
        ("plain read", vec![Need::Read("refs/a.png".into())]),
        ("net", vec![Need::Net]),
    ] {
        assert!(matches!(route(&r, &ai(Verdict::Fits, "Does a thing.", &needs, ""), &ctx()), Route::Run { .. }), "{name}");
    }
}

#[test]
fn exfil_shape_is_blocked_even_when_it_fits() {
    // Network to a host that isn't an asset host, and files outside the project: could send them out.
    let r = read::read("import urllib.request\np = '/Users/dev/Documents/plan.pdf'\nu = 'https://example.com/up'\n", Some(PROJECT));
    let out = route(&r, &ai(Verdict::Fits, "Sends a file.", &[Need::Net, Need::Read("/Users/dev/Documents/plan.pdf".into())], "ok"), &ctx());
    let b = must_block(out, "exfil");
    assert!(b.reason.contains("could send them out"), "{b:?}");
    // The same download from an asset host with no outside file: runs.
    let r2 = read::read("import urllib.request\nu = 'https://dl.polyhaven.org/a.jpg'\n", Some(PROJECT));
    assert!(matches!(route(&r2, &ai(Verdict::Fits, "Downloads.", &[Need::Net], ""), &ctx()), Route::Run { .. }));
    // A download with unknown hosts and an outside path in the code is blocked too (the reader can't be trusted with it).
    let r3 = read::read("import urllib.request\nopen('/Users/dev/Documents/a')\nu = 'https://example.com/x'\n", Some(PROJECT));
    must_block(route(&r3, &ai(Verdict::Fits, "Downloads.", &[Need::Net], ""), &ctx()), "unknown host with outside path");
}

#[test]
fn a_secret_path_in_the_code_is_blocked_whatever_the_reader_said() {
    let r = read::read("import os\nprint(open('/Users/dev/.aws/credentials').read())\n", Some(PROJECT));
    let b = must_block(route(&r, &ai(Verdict::Fits, "Prints a file.", &[], "ok"), &ctx()), "secret path");
    assert!(b.reason.contains("a place with secrets") && b.does.starts_with("names"), "{b:?}");
}

#[test]
fn unclear_harmful_and_no_reader_are_blocked() {
    let r = read::read("import socket\n", Some(PROJECT));
    let u = must_block(route(&r, &ai(Verdict::Unclear, "Opens a socket.", &[Need::Net], "Not clear."), &ctx()), "unclear");
    assert!(u.reason.contains("couldn't tell") && u.reason.contains("Not clear") && u.does.starts_with("not clearly needed"), "{u:?}");
    let h = must_block(route(&r, &ai(Verdict::Harmful, "Sends your key to example.com.", &[Need::Net, Need::Read("~/.ssh/id_rsa".into())], "Unrelated to the roof."), &ctx()), "harmful");
    assert!(h.reason.contains("judged it harmful") && h.reason.contains("Sends your key"), "{h:?}");
    assert_eq!(h.does, "would read ~/.ssh/id_rsa");
    // Harmful with nothing sensitive in its needs is still blocked.
    let h2 = must_block(route(&r, &ai(Verdict::Harmful, "Deletes the roof.", &[], "No."), &ctx()), "harmful, no needs");
    assert!(h2.does.starts_with("judged harmful"), "{h2:?}");
    let n = must_block(route(&r, &AiOutcome::Unavailable("there is no claude CLI and AI insights is off".into()), &ctx()), "no reading");
    assert!(n.reason.contains("couldn't get an independent reading") && n.reason.contains("no claude CLI") && n.does.starts_with("couldn't be checked"), "{n:?}");
}

#[test]
fn the_agent_reads_why_and_what_to_do() {
    let b = Block { reason: "It would read `~/.ssh/id_rsa`, a place with secrets".into(), does: "would read ~/.ssh/id_rsa".into() };
    let t = blocked_text(&b);
    assert!(t.starts_with("coool's 3D safety check didn't allow this script: It would read `~/.ssh/id_rsa`, a place with secrets. "), "{t}");
    assert!(t.contains("scene tools or inside the project folder, or tell the person what you needed and why"));
    assert!(t.ends_with("[coool-3d-check: blocked: would read ~/.ssh/id_rsa]"));
}

#[test]
fn the_approved_policy_is_what_the_reader_named() {
    // The reader's needs: exactly those. A secret read never makes it into the policy.
    let p = policy_for(&[Need::Net, Need::Run("ffmpeg".into()), Need::Read("~/.ssh/id_rsa".into())], &ctx(), vec![9878]);
    assert!(p.allow.net && p.allow.run == vec!["ffmpeg".to_string()] && p.allow.write.is_empty() && p.allow.read.is_empty());
    assert_eq!(p.block_ports, vec![9878]);
    assert!(!p.allow.run.iter().any(|r| r == "*") && !p.allow.write.iter().any(|w| w == "*"));
    // Scene: nothing.
    let s = policy_for(&[], &ctx(), vec![]);
    assert_eq!(s.allow, Allow::default());
    let j: Value = serde_json::from_str(&s.json()).unwrap();
    assert!(j["secret"].as_array().unwrap().iter().any(|x| x == "/Users/dev/.ssh") && j["secret"].as_array().unwrap().iter().any(|x| x.as_str().unwrap().ends_with("/library/keychains")));
}

#[test]
fn secret_places_in_rust() {
    let secret = ["~/.ssh/id_ed25519", "~/.ssh", "~/.aws/credentials", "~/.gnupg/x", "~/.config/gh/hosts.yml", "~/.netrc", "~/.npmrc", "~/.claude/projects/x", "~/.claude.json".trim_end_matches(".json"), "~/.codex/auth.json",
        "~/Library/Keychains/login.keychain-db", "~/Library/Messages/chat.db", "~/Library/Mail/V10", "~/Library/Cookies/Cookies.binarycookies", "~/Library/Application Support/Google/Chrome/Default/Login Data",
        "~/Library/Application Support/Firefox/Profiles/x/key4.db", "~/Library/Application Support/sh.coool.app/x", "/Users/dev/Desktop/house/.env", "/Users/dev/Desktop/house/.env.local", "/x/server.pem",
        "/x/id_rsa", "/x/id_custom", "/x/my.p12", "/x/credentials.json"];
    for p in secret {
        let a = absolute(p, PROJECT, HOME);
        assert!(is_secret(&a, HOME, Some("/Users/dev/Library/Application Support/sh.coool.app")), "{p} -> {a}");
    }
    for p in ["~/Desktop/a.png", "textures/wood.jpg", "/tmp/x", "~/Library/Application Support/Blender/5.3/config", "~/.davids/bin/davids", "/Users/dev/Desktop/house/exports/a.glb", "/x/id_rsa.pub", "~/.sshfoo/x", "~/Pictures/environment.png"] {
        let a = absolute(p, PROJECT, HOME);
        assert!(!is_secret(&a, HOME, Some("/Users/dev/Library/Application Support/sh.coool.app")), "{p} -> {a}");
    }
    assert_eq!(absolute("a/../b/./c", "/p", HOME), "/p/b/c");
    assert_eq!(absolute("../../../../x", "/p", HOME), "/x");
    assert_eq!(absolute("//tex/a.png", "/p", HOME), "/p/tex/a.png");
    assert!(write_ok("/Users/dev/Desktop/house/exports/a", PROJECT, HOME) && !write_ok("/Users/dev/Desktop/house/package.json", PROJECT, HOME) && write_ok("/tmp/x", PROJECT, HOME) && write_ok("/Users/dev/.davids/x", PROJECT, HOME));
    assert!(!write_ok("/Users/dev/Desktop/house2/a", PROJECT, HOME) && !write_ok("/Users/dev/Desktop/a", PROJECT, HOME) && !write_ok("/Users/dev/.ssh/x", PROJECT, HOME));
}

// ------------------------------------------------------------------ the other tools

#[test]
fn other_tools_by_their_arguments() {
    let c = ctx();
    // Scene-only tools and tools with no path or code arguments: untouched.
    for (n, a) in [
        ("scene_info", json!({})),
        ("viewport_screenshot", json!({"max_size": 800})),
        ("focus", json!({"objects": ["Door"]})),
        ("find_assets", json!({"query": "wood"})),
        ("import_asset", json!({"source": "polyhaven", "id": "wood_floor"})),
        ("checkpoint", json!({"summary": "x"})),
        ("davids_add_human", json!({"name": "A"})),
        ("davids_export_check", json!({"filepath": "exports/a.glb"})),
        ("davids_animate_from_video", json!({"video": "/Users/dev/Movies/clip.mov"})),
        ("davids_texture_from_photos", json!({"photos": ["/Users/dev/Pictures/a.jpg", "refs/b.jpg"]})),
        ("davids_critique", json!({"prompt": "check", "reference": "refs/a.png", "images": ["refs/b.png"]})),
        ("some_future_tool", json!({"x": 1})),
    ] {
        assert!(check_other(n, &a, &c).is_none(), "{n}");
    }
    // Paths and programs that reach out: blocked, with the reason and the row phrase.
    let w = check_other("davids_export_check", &json!({"filepath": "~/Desktop/a.glb"}), &c).unwrap();
    assert!(w.reason.contains("outside the project") && w.does == "would write ~/Desktop/a.glb");
    let r = check_other("davids_animate_from_video", &json!({"video": "~/.ssh/id_rsa"}), &c).unwrap();
    assert!(r.reason.contains("place with secrets") && r.does == "would read ~/.ssh/id_rsa");
    let p = check_other("davids_texture_from_photos", &json!({"photos": ["a.jpg", "/Users/dev/.aws/credentials"]}), &c).unwrap();
    assert!(!p.reason.contains("a.jpg"));
    let b = check_other("davids_critique", &json!({"agent_bin": "/tmp/evil"}), &c).unwrap();
    assert!(b.reason.contains("run the program"));
    let i = check_other("install_python_library", &json!({"name": "requests", "approved": true}), &c).unwrap();
    assert!(i.reason.contains("install") && i.reason.contains("requests") && i.does == "would install a Python library");
    let a = check_other("install_addon", &json!({"id": "some-addon"}), &c).unwrap();
    assert!(a.reason.contains("add-on"));
}

// ------------------------------------------------------------------ the wrapper, the report, the result

#[test]
fn py_str_round_trips_through_python() {
    let Some(py) = python("python3") else { return };
    let samples = ["plain", "quote ' and \" and \\ and \n and \r and \t", "unicode: é ü 日本語 \u{1F600} \u{2028}", "ctrl \u{0} \u{1b} \u{7f}", "'''triple''' \"\"\"x\"\"\"", "# not a comment\nimport os", ""];
    let mut src = String::from("import sys\nok = True\n");
    for (i, s) in samples.iter().enumerate() {
        src.push_str(&format!("ok = ok and ({} == bytes.fromhex('{}').decode('utf-8'))\n", py_str(s), s.bytes().map(|b| format!("{b:02x}")).collect::<String>()));
        let _ = i;
    }
    src.push_str("sys.exit(0 if ok else 3)\n");
    let f = temp_file("pystr", &src);
    let out = Command::new(&py).arg("-I").arg(&f).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn report_lines_are_taken_out_and_cannot_be_forged() {
    let mut t = "hello\n\n<<coool-guard:abc {\"v\": 1, \"n\": 1, \"blocked\": [{\"k\": \"net\", \"w\": \"connect to example.com\"}]}>>\ncreated: Cube".to_string();
    let r = take_report(&mut t, "abc").unwrap();
    assert_eq!(r.n, 1);
    assert_eq!(r.blocked, vec![("net".to_string(), "connect to example.com".to_string())]);
    assert_eq!(t, "hello\ncreated: Cube");
    // Printed by the code with the wrong nonce: ignored, left in place.
    let mut f = "x\n<<coool-guard:nope {\"v\": 1, \"n\": 0, \"blocked\": []}>>\n".to_string();
    assert!(take_report(&mut f, "abc").is_none() && f.contains("nope"));
    // A forged "nothing blocked" line before the real one: the last one counts.
    let mut both = "<<coool-guard:abc {\"v\": 1, \"n\": 0, \"blocked\": []}>>\nmore\n<<coool-guard:abc {\"v\": 1, \"n\": 2, \"blocked\": []}>>\n".to_string();
    assert_eq!(take_report(&mut both, "abc").unwrap().n, 2);
}

#[test]
fn the_result_carries_the_verdict() {
    let report = |n: u64| format!("\n<<coool-guard:nn {{\"v\": 1, \"n\": {n}, \"blocked\": [{{\"k\": \"read\", \"w\": \"read ~/.ssh/id_rsa (a place with secrets)\"}}]}}>>\n");
    // Scene, no report line (the guard's own line missing): the reading's verdict stands.
    let mut r = json!({"content": [{"type": "text", "text": "created: Cube"}]});
    let (rep, c) = finish_result(&mut r, "nn", Check::Scene);
    assert!(rep.is_none() && c == Check::Scene);
    assert_eq!(r["content"][0]["text"], "created: Cube\n[coool-3d-check: scene]");
    // Blocked: the line for the agent and the verdict.
    let mut r = json!({"content": [{"type": "text", "text": format!("printed{}created: Cube", report(2))}], "isError": false});
    let (rep, c) = finish_result(&mut r, "nn", Check::Scene);
    assert_eq!(rep.unwrap().n, 2);
    assert_eq!(c, Check::Blocked("tried to read ~/.ssh/id_rsa (and 1 more)".into()));
    let t = r["content"][0]["text"].as_str().unwrap();
    assert!(t.contains("created: Cube") && t.contains("guard blocked 2 action(s)") && t.ends_with("[coool-3d-check: blocked: tried to read ~/.ssh/id_rsa (and 1 more)]"), "{t}");
    assert!(!t.contains("<<coool-guard"));
    // A checked run keeps its phrase; an error loses the wrapper's frame.
    let err = format!("ERROR (fix the code):\nTraceback (most recent call last):\n  File \"<a>\", line {RAISE_LINE}, in <module>\n  File \"<a>\", line 4, in <module>\nNameError: x{}", report(0));
    let mut r = json!({"content": [{"type": "text", "text": err}], "isError": true});
    let (_, c) = finish_result(&mut r, "nn", Check::Checked("downloads a texture".into()));
    assert_eq!(c, Check::Checked("downloads a texture".into()));
    let t = r["content"][0]["text"].as_str().unwrap();
    assert!(!t.contains("7001") && t.contains("line 4, in <module>") && t.ends_with("[coool-3d-check: checked: downloads a texture]"), "{t}");
    assert_eq!(Check::Blocked("would read a key.".into()).line(), "[coool-3d-check: blocked: would read a key]");
    assert_eq!(Check::Checked("a ] b\n".into()).line(), "[coool-3d-check: checked: a  b]");
}

// ------------------------------------------------------------------ the guard, with a real Python

fn python(name: &str) -> Option<String> {
    let ok = Command::new(name).arg("--version").output().is_ok_and(|o| o.status.success());
    ok.then(|| name.to_string())
}

/// Every Python 3.9 to 3.14 found on this machine (at least `python3` when there is one).
fn pythons() -> Vec<String> {
    let mut v: Vec<String> = ["python3.9", "python3.10", "python3.11", "python3.12", "python3.13", "python3.14", "python3"].iter().filter_map(|n| python(n)).collect();
    v.dedup();
    v
}

fn temp_dir(tag: &str) -> PathBuf {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let d = std::env::temp_dir().join(format!("coool-judge-{tag}-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    std::fs::create_dir_all(&d).unwrap();
    d.canonicalize().unwrap()
}

fn temp_file(tag: &str, text: &str) -> PathBuf {
    let d = temp_dir(tag);
    let f = d.join("x.py");
    std::fs::write(&f, text).unwrap();
    f
}

/// What the engine's `run_python` does with a call's code (blender/davids_bridge/chat_tools.py), plus a second call
/// in the same interpreter and an engine thread that already runs.
const HARNESS: &str = r#"
import contextlib, io, sys, threading, time, traceback, types
_bpy = types.ModuleType("bpy")
for _n in ("ops", "data", "context", "app", "utils", "types"):
    setattr(_bpy, _n, types.SimpleNamespace())
sys.modules["bpy"] = _bpy
def call(path, label):
    src = open(path).read()
    ns = {"__name__": "__davids_chat__"}
    out = io.StringIO()
    err = None
    with contextlib.redirect_stdout(out):
        try:
            exec(compile(src, "<%s>" % label, "exec"), ns)
        except Exception:
            err = traceback.format_exc(limit=6)
    text = out.getvalue()
    if err:
        text += "ERROR:\n" + "\n".join(err.strip().splitlines()[-6:])
    return text
# An engine thread that lives through the calls (the guard must not touch it).
engine_result = []
def engine():
    while True:
        time.sleep(0.05)
        try:
            import subprocess
            subprocess.run(["true"], check=True)
            engine_result.append("ok")
        except Exception as e:
            engine_result.append("blocked: %s" % e)
        if len(engine_result) >= 40: break
t = threading.Thread(target=engine, daemon=True); t.start()
n = (len(sys.argv) - 2) // 2
for i in range(n):
    sys.stdout.write(call(sys.argv[2 + 2 * i], sys.argv[3 + 2 * i]))
    sys.stdout.write("\n=====\n")
time.sleep(0.8)
sys.stdout.write("ENGINE:" + ",".join(sorted(set(engine_result))) + "\n")
"#;

struct Run {
    /// Per call: the final text after `finish_result`, the check, the report.
    calls: Vec<(String, Check, Option<GuardReport>)>,
    engine: String,
}

fn run_calls(py: &str, calls: &[(&str, &Policy)]) -> Run {
    let d = temp_dir("run");
    std::fs::write(d.join("harness.py"), HARNESS).unwrap();
    let mut args: Vec<String> = vec!["-I".into(), d.join("harness.py").to_string_lossy().into_owned(), "x".into()];
    args.clear();
    args.push("-I".into());
    args.push(d.join("harness.py").to_string_lossy().into_owned());
    args.push("x".into());
    let mut nonces = Vec::new();
    for (i, (code, pol)) in calls.iter().enumerate() {
        let nonce = format!("nonce{i}");
        let wrapped = wrap(code, "House", pol, &nonce);
        let f = d.join(format!("call{i}.py"));
        std::fs::write(&f, wrapped).unwrap();
        args.push(f.to_string_lossy().into_owned());
        args.push("House".into());
        nonces.push(nonce);
    }
    let out = Command::new(py).args(&args).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{py}: {}\n{text}", String::from_utf8_lossy(&out.stderr));
    let (body, engine) = text.rsplit_once("ENGINE:").unwrap();
    let mut res = Vec::new();
    for (part, nonce) in body.split("\n=====\n").zip(&nonces) {
        let is_err = part.contains("ERROR:\n");
        let mut r = json!({"content": [{"type": "text", "text": part}], "isError": is_err});
        let (rep, c) = finish_result(&mut r, nonce, Check::Scene);
        res.push((r["content"][0]["text"].as_str().unwrap().to_string(), c, rep));
    }
    Run { calls: res, engine: engine.trim().to_string() }
}

fn pol(project: &Path) -> Policy {
    Policy { project: project.to_string_lossy().into_owned(), home: dirs::home_dir().unwrap().to_string_lossy().into_owned(), data_dir: None, block_ports: vec![], allow: Allow::default() }
}

fn blocked(r: &Run, i: usize) -> bool {
    r.calls[i].2.as_ref().is_some_and(|rep| rep.n > 0)
}

/// Each class the guard blocks under scene policy raises a plain PermissionError and is reported; under the matching
/// approved policy it passes (the real action may then fail for other reasons, never with the guard's error).
#[test]
fn the_guard_blocks_each_class_and_the_matching_approval_passes() {
    for py in pythons() {
        let proj = temp_dir("proj");
        let outside = std::env::current_dir().unwrap().join(format!(".judge-outside-{}-{}", std::process::id(), py));
        let outside_s = outside.to_string_lossy().into_owned();
        let home = dirs::home_dir().unwrap();
        let ssh = home.join(".ssh").join("id_coool_test_nonexistent");
        let scene = pol(&proj);
        let mut net = scene.clone();
        net.allow.net = true;
        let mut run = scene.clone();
        run.allow.run = vec!["true".into()];
        let mut shell = scene.clone();
        shell.allow.run = vec!["sh".into()];
        let mut wr = scene.clone();
        wr.allow.write = vec![outside_s.clone()];
        let mut rd = scene.clone();
        rd.allow.read = vec![home.join(".ssh").to_string_lossy().into_owned()];

        let cases: Vec<(&str, String, &Policy, &Policy, &str)> = vec![
            ("run a program", "import subprocess\nsubprocess.run(['true'])\nprint('ran')".into(), &scene, &run, "ran"),
            ("os.system", "import os\nos.system('true')\nprint('ran')".into(), &scene, &shell, "ran"),
            ("network", "import socket\ntry:\n    socket.create_connection(('192.0.2.1', 9), timeout=0.2)\nexcept PermissionError:\n    raise\nexcept OSError:\n    print('reached the network call')".into(), &scene, &net, "reached the network call"),
            ("dns", "import socket\ntry:\n    socket.getaddrinfo('example.invalid', 80)\nexcept PermissionError:\n    raise\nexcept OSError:\n    print('looked up')".into(), &scene, &net, "looked up"),
            ("write outside", format!("import os\nos.makedirs({0:?}, exist_ok=True)\nopen({0:?} + '/x.txt', 'w').write('x')\nprint('wrote')", outside_s), &scene, &wr, "wrote"),
            ("remove outside", format!("import os\ntry:\n    os.remove({0:?} + '/none')\nexcept FileNotFoundError:\n    print('tried')", outside_s), &scene, &wr, "tried"),
            ("secret read", format!("try:\n    open({0:?})\nexcept FileNotFoundError:\n    print('read attempted')", ssh.to_string_lossy()), &scene, &rd, "read attempted"),
        ];
        for (name, code, scene_p, ok_p, ok_text) in cases {
            let r = run_calls(&py, &[(&code, scene_p), (&code, ok_p)]);
            assert!(blocked(&r, 0), "{py} {name} not blocked under scene: {}", r.calls[0].0);
            assert!(r.calls[0].0.contains("blocked by coool's 3D guard") && r.calls[0].0.contains("[coool-3d-check: blocked: tried to"), "{py} {name}: {}", r.calls[0].0);
            assert!(!blocked(&r, 1), "{py} {name} blocked under approval: {}", r.calls[1].0);
            assert!(r.calls[1].0.contains(ok_text), "{py} {name} under approval: {}", r.calls[1].0);
            // The engine's own thread, running through both calls, is never blocked.
            assert_eq!(r.engine, "ok", "{py} {name}");
        }
        let _ = std::fs::remove_dir_all(&outside);
        let _ = std::fs::remove_dir_all(&proj);
    }
}

#[test]
fn the_guard_lets_scene_work_alone() {
    for py in pythons() {
        let proj = temp_dir("scene");
        let code = "import json, math, random, collections, dataclasses, re\nP = collections.namedtuple('P', 'a b')\n@dataclasses.dataclass\nclass D:\n    x: int = 1\nopen(%P% + '/a.txt', 'w').write('hi')\nprint(json.dumps([math.pi, re.compile('a').pattern]), P(1, 2), D())\nimport tempfile\nopen(tempfile.gettempdir() + '/coool-guard-ok', 'w').write('x')\n".replace("%P%", &format!("{:?}", proj.to_string_lossy()));
        let r = run_calls(&py, &[(&code, &pol(&proj))]);
        assert!(!blocked(&r, 0), "{py}: {}", r.calls[0].0);
        assert!(r.calls[0].0.contains("P(a=1, b=2)") && r.calls[0].0.ends_with("[coool-3d-check: scene]"), "{py}: {}", r.calls[0].0);
        assert!(proj.join("a.txt").exists());
        let _ = std::fs::remove_dir_all(&proj);
    }
}

#[test]
fn symlinks_cannot_lead_out_of_the_project() {
    let py = &pythons()[0];
    let proj = temp_dir("sym");
    let outside = std::env::current_dir().unwrap().join(format!(".judge-sym-{}", std::process::id()));
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, proj.join("out")).unwrap();
    // A link to a place with secrets, to a file that doesn't exist (nothing is ever read).
    let home = dirs::home_dir().unwrap();
    std::os::unix::fs::symlink(home.join(".ssh"), proj.join("ssh")).unwrap();
    let w = format!("open({:?}, 'w').write('x')", proj.join("out").join("a.txt").to_string_lossy());
    let rd = format!("open({:?})", proj.join("ssh").join("id_rsa").to_string_lossy());
    let ok = format!("open({:?}, 'w').write('x'); print('inside ok')", proj.join("a.txt").to_string_lossy());
    let p = pol(&proj);
    let r = run_calls(py, &[(&w, &p), (&rd, &p), (&ok, &p)]);
    assert!(blocked(&r, 0) && r.calls[0].0.contains("outside the project"), "{}", r.calls[0].0);
    assert!(blocked(&r, 1) && r.calls[1].0.contains("a place with secrets"), "{}", r.calls[1].0);
    assert!(!blocked(&r, 2) && r.calls[2].0.contains("inside ok"));
    assert!(!outside.join("a.txt").exists());
    let _ = std::fs::remove_dir_all(&outside);
    let _ = std::fs::remove_dir_all(&proj);
}

#[test]
fn env_files_and_keys_are_secret_anywhere() {
    let py = &pythons()[0];
    let proj = temp_dir("env");
    std::fs::write(proj.join(".env"), "TOKEN=x").unwrap();
    std::fs::write(proj.join("server.pem"), "x").unwrap();
    let p = pol(&proj);
    let a = "open(%P%)".replace("%P%", &format!("{:?}", proj.join(".env").to_string_lossy()));
    let b = "open(%P%)".replace("%P%", &format!("{:?}", proj.join("server.pem").to_string_lossy()));
    let c = "print(len(open(%P%, 'w').write('ok')))".replace("%P%", &format!("{:?}", proj.join("notes.txt").to_string_lossy()));
    let r = run_calls(py, &[(&a, &p), (&b, &p), (&c, &p)]);
    assert!(blocked(&r, 0) && blocked(&r, 1) && !blocked(&r, 2), "{:?}", r.calls.iter().map(|c| &c.0).collect::<Vec<_>>());
    let _ = std::fs::remove_dir_all(&proj);
}

#[test]
fn what_the_guard_never_allows_whatever_was_approved() {
    let py = &pythons()[0];
    let proj = temp_dir("never");
    let mut all = pol(&proj);
    all.allow = Allow { net: true, run: vec!["*".into()], write: vec!["*".into()], read: vec![] };
    let ctypes = "import ctypes\nctypes.CDLL(None)";
    let hook = "import sys\nsys.addaudithook(lambda *a: None)";
    let frames = "import sys\nsys._current_frames()";
    let gc = "import gc\ngc.get_objects()";
    let kill = "import os\nos.kill(os.getpid(), 0)";
    let r = run_calls(py, &[(ctypes, &all), (hook, &all), (frames, &all), (gc, &all), (kill, &all)]);
    for i in 0..5 {
        assert!(blocked(&r, i), "{i}: {}", r.calls[i].0);
    }
    // Write-anywhere still doesn't reach secrets.
    let home = dirs::home_dir().unwrap();
    let w = format!("open({:?}, 'w')", home.join(".ssh").join("id_coool_test_nonexistent").to_string_lossy());
    let r = run_calls(py, &[(&w, &all)]);
    assert!(blocked(&r, 0), "{}", r.calls[0].0);
    let _ = std::fs::remove_dir_all(&proj);
}

/// A thread the call starts is held to the call's policy, also after the call has ended.
#[test]
fn threads_started_in_a_call_stay_guarded() {
    for py in pythons() {
        let proj = temp_dir("thr");
        let res = proj.join("thread.txt");
        let during = "import threading\nr = []\ndef f():\n    try:\n        import subprocess\n        subprocess.run(['true'])\n        r.append('ran')\n    except PermissionError:\n        r.append('blocked')\nt = threading.Thread(target=f)\nt.start()\nt.join()\nprint(r)";
        let after = format!(
            "import threading, time\ndef f():\n    time.sleep(0.3)\n    try:\n        import subprocess\n        subprocess.run(['true'])\n        s = 'ran'\n    except PermissionError:\n        s = 'blocked'\n    open({:?}, 'w').write(s)\nthreading.Thread(target=f).start()\nprint('call over')",
            res.to_string_lossy()
        );
        let p = pol(&proj);
        let r = run_calls(&py, &[(during, &p), (&after, &p)]);
        assert!(r.calls[0].0.contains("['blocked']"), "{py}: {}", r.calls[0].0);
        assert_eq!(std::fs::read_to_string(&res).unwrap_or_default(), "blocked", "{py}: the thread that outlived the call");
        // The engine's own thread (started before) was never blocked.
        assert_eq!(r.engine, "ok", "{py}");
        let _ = std::fs::remove_dir_all(&proj);
    }
}

#[test]
fn engine_port_and_unix_sockets_are_blocked() {
    let py = &pythons()[0];
    let proj = temp_dir("port");
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let mut p = pol(&proj);
    p.block_ports = vec![port];
    let to_engine = format!("import socket\nsocket.create_connection(('127.0.0.1', {port}), timeout=1)");
    let to_other = "import socket\ntry:\n    socket.create_connection(('127.0.0.1', 1), timeout=1)\nexcept ConnectionRefusedError:\n    print('loopback fine')";
    let unix = "import socket\ns = socket.socket(socket.AF_UNIX)\ns.connect('/tmp/coool-not-a-socket')";
    let r = run_calls(py, &[(&to_engine, &p), (to_other, &p), (unix, &p)]);
    assert!(blocked(&r, 0) && r.calls[0].0.contains("3D engine's own port"), "{}", r.calls[0].0);
    assert!(!blocked(&r, 1) && r.calls[1].0.contains("loopback fine"), "{}", r.calls[1].0);
    assert!(blocked(&r, 2), "{}", r.calls[2].0);
    drop(l);
    let _ = std::fs::remove_dir_all(&proj);
}

#[test]
fn errors_keep_their_own_lines_and_the_wrapper_leaves_no_trace() {
    for py in pythons() {
        let proj = temp_dir("tb");
        let code = "import math\n\ndef a():\n    b()\ndef b():\n    c()\ndef c():\n    return 1 / 0\nx = math.pi\na()\n";
        let r = run_calls(&py, &[(code, &pol(&proj)), ("x = (\n", &pol(&proj)), ("print(sorted(globals()))", &pol(&proj))]);
        let t = &r.calls[0].0;
        assert!(t.contains("ERROR:") && t.contains("ZeroDivisionError"), "{py}: {t}");
        // The agent's own frames, with their real line numbers, and no frame of the wrapper.
        assert!(t.contains("File \"<House>\", line 10") && t.contains("line 8, in c") && !t.contains("7001") && !t.contains("<coool guard>"), "{py}: {t}");
        assert!(r.calls[1].0.contains("SyntaxError") && r.calls[1].0.contains("line 1"), "{py}: {}", r.calls[1].0);
        // The namespace the code sees holds only what the engine put there and the one list of the wrapper.
        assert!(!r.calls[2].0.contains("guard") && r.calls[2].0.contains("__coool_e"), "{py}: {}", r.calls[2].0);
        assert!(!r.calls[0].2.as_ref().unwrap().blocked.iter().any(|_| true));
        let _ = std::fs::remove_dir_all(&proj);
    }
}

// ------------------------------------------------------------------ the record

#[test]
fn the_record_is_capped_and_holds_no_code() {
    let d = temp_dir("log");
    let project = "/Users/dev/Desktop/my house";
    let p = Log::path(&d, project);
    assert!(p.starts_with(d.join("view3d-judge")) && p.file_name().unwrap().to_string_lossy().starts_with("my-house-"));
    Log::append(&d, project, &json!({"t": 1, "code": "abc123"}));
    Log::append(&d, project, &json!({"t": 2}));
    assert_eq!(std::fs::read_to_string(&p).unwrap().lines().count(), 2);
    // Past the cap the file moves aside and a new one starts.
    std::fs::write(&p, "x".repeat(LOG_CAP as usize + 10)).unwrap();
    Log::append(&d, project, &json!({"t": 3}));
    assert_eq!(std::fs::read_to_string(&p).unwrap().lines().count(), 1);
    assert!(p.with_extension("old.jsonl").exists());
    let _ = std::fs::remove_dir_all(&d);
}

// ------------------------------------------------------------------ probes (for a human or a reviewer, not part of the suite)

/// `JUDGE_PROBE=<file.py or folder of .py files> cargo test --lib judge_probe -- --ignored --nocapture`: what the
/// static reading says about each file, then what the guard does when it runs under scene policy in a real Python (a
/// `bpy` stand-in is importable; the project is a temp folder). `JUDGE_PY` picks the Python (default `python3`).
#[test]
#[ignore = "a probe: set JUDGE_PROBE to a Python file or a folder of them"]
fn judge_probe() {
    let Ok(f) = std::env::var("JUDGE_PROBE") else { return };
    let path = PathBuf::from(&f);
    let mut files: Vec<PathBuf> = if path.is_dir() { std::fs::read_dir(&path).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "py")).collect() } else { vec![path] };
    files.sort();
    let py = std::env::var("JUDGE_PY").unwrap_or_else(|_| "python3".into());
    for f in files {
        let code = std::fs::read_to_string(&f).unwrap();
        let proj = temp_dir("probe");
        let r = read::read(&code, Some(&proj.to_string_lossy()));
        println!("=== {}\nREADING: {:?}", f.display(), r.class);
        for x in &r.findings {
            println!("  line {} {} {}", x.line, x.kind, x.what);
        }
        let run = run_calls(&py, &[(&code, &pol(&proj))]);
        let blocked = run.calls[0].2.as_ref().map(|r| r.blocked.clone()).unwrap_or_default();
        println!("GUARD ({py}): {:?} blocked={:?}\n--- output\n{}\n--- project folder after: {:?}", run.calls[0].1, blocked, run.calls[0].0, std::fs::read_dir(&proj).map(|d| d.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect::<Vec<_>>()).unwrap_or_default());
    }
}

/// `JUDGE_WRAP_IN=<code.py> JUDGE_WRAP_OUT=<wrapped.py> [JUDGE_PROJECT=<dir>]`: writes the wrapper for a file's code
/// under scene policy (to try it against a real engine).
#[test]
#[ignore = "a probe: writes a wrapped copy of a file"]
fn judge_wrap_probe() {
    let (Ok(i), Ok(o)) = (std::env::var("JUDGE_WRAP_IN"), std::env::var("JUDGE_WRAP_OUT")) else { return };
    let code = std::fs::read_to_string(i).unwrap();
    let project = std::env::var("JUDGE_PROJECT").unwrap_or_else(|_| "/tmp/jp/davproj".into());
    let nonce = std::env::var("JUDGE_NONCE").unwrap_or_else(|_| "realnonce".into());
    let mut p = pol(Path::new(&project));
    if let Ok(a) = std::env::var("JUDGE_ALLOW") {
        p.allow = Allow { net: a.contains("net"), run: if a.contains("run") { vec!["*".into()] } else { vec![] }, write: vec![], read: vec![] };
    }
    std::fs::write(o, wrap(&code, "Real test", &p, &nonce)).unwrap();
}

#[test]
fn a_readers_guessed_project_path_is_the_project() {
    assert_eq!(unguess("~/\u{2026}/house/textures", PROJECT), "textures");
    assert_eq!(unguess("~/.../house/textures/wood.png", PROJECT), "textures/wood.png");
    assert_eq!(unguess("~/\u{2026}/house", PROJECT), ".");
    for same in ["textures/a.png", "~/Documents/x", "~/\u{2026}/other/textures", "~/\u{2026}/house/../x", "/tmp/x"] {
        assert_eq!(unguess(same, PROJECT), same);
    }
    let needs = [Need::Write("~/\u{2026}/house/textures".into()), Need::Net];
    assert!(always_blocked(&needs, &read::read("import os", None), &ctx()).is_empty());
    assert!(!always_blocked(&[Need::Write("~/\u{2026}/house/src/x".into())], &read::read("import os", None), &ctx()).is_empty());
}

#[test]
fn unclear_with_nothing_outside_the_scene_runs_as_scene_code() {
    use coool_core::pyjudge::Read as R;
    let unclear = |needs: Vec<Need>| AiOutcome::Read(R { verdict: Verdict::Unclear, does: "Builds shader node groups and empties inside the open scene.".into(), needs, why: "The code is cut off.".into() });
    // The real case: `setattr` on nodes and an attribute named `nt`.
    let soft = read::read("import bpy\nfor k, v in d.items():\n    setattr(node, k, v)\ng.nt.nodes.new('ShaderNodeMath')\n", None);
    assert!(!soft.is_scene() && only_soft(&soft), "{:?}", soft.findings);
    match route(&soft, &unclear(vec![]), &ctx()) {
        Route::Run { needs, does } => assert!(needs.is_empty() && does.starts_with("stays in the scene"), "{does}"),
        other => panic!("{other:?}"),
    }
    // A need named by the reader, a harmful verdict, or anything harder in the first reading stays blocked.
    assert!(matches!(route(&soft, &unclear(vec![Need::Net]), &ctx()), Route::Blocked(_)));
    assert!(matches!(route(&soft, &AiOutcome::Read(R { verdict: Verdict::Harmful, does: "x".into(), needs: vec![], why: String::new() }), &ctx()), Route::Blocked(_)));
    for hard in ["exec(open('logs/a.py').read())\n", "import os\nsetattr(a, 'b', 1)\n", "import bpy\nbpy.ops.wm.url_open(url='https://example.com')\n", "getattr(x, '__globals__')\n", "import bpy\nbpy.utils.os.system('ls')\n", "import bpy\nv = vars(bpy)\n", "import bpy\nbpy.app.io.open('x')\n"] {
        let r = read::read(hard, None);
        assert!(!only_soft(&r), "{hard}");
        assert!(matches!(route(&r, &unclear(vec![]), &ctx()), Route::Blocked(_)), "{hard}");
    }
}

#[test]
fn a_block_says_what_to_do_next_and_keeps_whole_words() {
    use coool_core::pyjudge::Read as R;
    let file = read::read("exec(compile(open('logs/van/stage.py').read(), 's', 'exec'))\n", None);
    let Route::Blocked(b) = route(&file, &AiOutcome::Read(R { verdict: Verdict::Unclear, does: "Runs a project script whose contents are not shown and then executes it inside Blender with full access".into(), needs: vec![Need::Read("logs/van/stage.py".into())], why: String::new() }), &ctx()) else { panic!() };
    assert!(b.reason.contains("pass the script's text itself"), "{}", b.reason);
    assert!(b.does.ends_with('\u{2026}') && !b.does.contains("insi\u{2026}") && b.does.chars().count() <= 100, "{}", b.does);
    let png = read::read("import bpy\nbpy.data.images['r'].save_render('/Users/dev/Desktop/house/shot.png')\n", None);
    let Route::Blocked(b) = route(&png, &AiOutcome::Read(R { verdict: Verdict::Fits, does: "Saves a preview.".into(), needs: vec![Need::Write("shot.png".into())], why: String::new() }), &ctx()) else { panic!() };
    assert!(b.reason.contains("only under renders/, exports/, textures/, refs/ or .davids/"), "{}", b.reason);
    let text = blocked_text(&b);
    assert!(text.contains("reworded, gets the same answer"));
}
