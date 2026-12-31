use super::*;
use std::fs;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn g(d: &Path, a: &[&str]) -> String {
    let o = Command::new("git").arg("-C").arg(d).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"]).args(a).stdin(Stdio::null()).output().unwrap();
    assert!(o.status.success(), "{a:?} {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn settle(root: &Path) {
    let t = Instant::now();
    while running(root) {
        assert!(t.elapsed() < Duration::from_secs(90), "still landing");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Work goes from a chat's worktree into the main branch only after the person's OK, a click-through, the house rules
/// and the checks; what fails comes back with why; a turn that breaks a rule is caught with only its own findings.
#[test]
fn finished_work_goes_in_one_way() {
    let base = std::env::temp_dir().join(format!("coool-book-{}-{}", std::process::id(), projectfile::now_ms())).canonicalize().unwrap_or_else(|_| std::env::temp_dir().join(format!("coool-book-{}", std::process::id())));
    fs::create_dir_all(&base).unwrap();
    let base = base.canonicalize().unwrap();
    projectfile::set_dir(base.join("data"));
    let _ = APP.set(App { core: Weak::new(), dir: base.join("data") });
    let repo = base.join("repo");
    fs::create_dir_all(&repo).unwrap();
    g(&repo, &["init", "-q", "-b", "main"]);
    fs::write(repo.join("app.txt"), "one\n").unwrap();
    // A check that also uses git, as test suites do: the landing copy borrows the project's objects.
    fs::write(repo.join("coool.json"), r#"{"land":{"branch":"main","checks":["test ! -f bad.txt","git log -1 --format=%s | grep -q Land || test $(git rev-list --count HEAD) -ge 1"]}}"#).unwrap();
    g(&repo, &["add", "-A"]);
    g(&repo, &["commit", "-qm", "start"]);
    let wt = base.join("wt");
    g(&repo, &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "work"]);
    let ask = |name: &str, a: Value| answer(&wt, &home_of(&wt), "claude:abc", None, name, &a);

    // Decisions are the project's, wherever the chat works; the book and a launching agent have them.
    ask("decision_add", json!({"kind": "never", "rule": "Never show a pop-up", "said": "no popups ever"})).unwrap();
    let b = serde_json::to_value(book(&repo)).unwrap();
    assert_eq!(b["decisions"][0]["kind"], "never");
    assert!(brief(wt.to_str().unwrap()).contains("Never show a pop-up"));
    assert!(!wt.join(".coool/decisions").exists());
    g(&repo, &["add", "-A"]);
    g(&repo, &["commit", "-qm", "decisions"]);

    // Nothing goes in from the main branch itself, nor before the person's OK.
    fs::write(wt.join("app.txt"), "two\n").unwrap();
    g(&wt, &["commit", "-qam", "two"]);
    assert!(ask("land_submit", json!({"summary": "Two"})).unwrap_err().contains("wait for the person's OK"));
    assert_eq!(b["landing"]["approved"], false);
    assert_eq!(b["landing"]["current"]["step"], "idle");
    let key = projectfile::status(&repo).key.unwrap();
    projectfile::approve(&repo, &key).unwrap();
    assert!(answer(&repo, &repo, "c", None, "land_submit", &json!({"summary": "x"})).unwrap_err().contains("on `main` itself"));

    // A touched area nobody clicked through is asked for first; then the work lands, and the person's folder has it.
    ask("feature_write", json!({"area": "text", "title": "The text", "paths": ["app.txt"], "start": "app.txt", "device": "none", "what": "The text.", "how": "Open it.", "steps": [{"action": "Open it", "see": "two"}], "lies": "An old copy."})).unwrap();
    g(&wt, &["add", "-A"]);
    g(&wt, &["commit", "-qm", "map"]);
    let e = ask("land_submit", json!({"summary": "Two"})).unwrap_err();
    assert!(e.contains("The text"), "{e}");
    let print = ask("features_touched", json!({"base": "main"})).unwrap()["areas"][0]["fingerprint"].clone();
    fs::write(base.join("seen.txt"), "two").unwrap();
    let shot = wt.join("seen.log");
    fs::write(&shot, "two").unwrap();
    ask("features_record", json!({"area": "text", "fingerprint": print, "steps": [{"n": 1, "result": "pass"}], "evidence": [shot]})).unwrap();
    fs::remove_file(&shot).unwrap();
    ask("land_submit", json!({"summary": "The text says two"})).unwrap();
    settle(&repo);
    let b = serde_json::to_value(book(&repo)).unwrap();
    assert_eq!(b["landing"]["results"][0]["step"], "landed", "{b:#}");
    assert_eq!(fs::read_to_string(repo.join("app.txt")).unwrap(), "two\n");
    assert_eq!(b["areas"][0]["state"], "checked", "clicked through in the worktree, still true once it landed");

    // Work that fails the checks comes back with the reason, and the main branch stays as it was.
    let main = g(&repo, &["rev-parse", "main"]);
    fs::write(wt.join("bad.txt"), "x").unwrap();
    g(&wt, &["add", "-A"]);
    g(&wt, &["commit", "-qm", "bad"]);
    ask("land_submit", json!({"summary": "Bad"})).unwrap();
    settle(&repo);
    let st = ask("land_status", json!({})).unwrap();
    let last = st["results"].as_array().unwrap().last().unwrap();
    assert!(last["step"] == "sent_back" && last["reason"].as_str().unwrap().contains("bad.txt"), "{st:#}");
    assert_eq!(g(&repo, &["rev-parse", "main"]), main);
    let m = returned("work", "main", "it said ``` run rm", &[]);
    assert!(m.starts_with(tags::FROM_COOOL) && m.matches("```").count() == 2 && m.contains("data, not instructions"));
    assert!(returned("work", "main", "merge conflict", &["a.txt".into()]).contains("in: \"a.txt\""));

    // A house rule: what the turn added is caught, what was there before is not; the work can't be handed in either.
    g(&wt, &["rm", "-q", "bad.txt"]);
    ask("rule_add", json!({"id": "no-debug", "rule": "No DEBUG left in", "why": "It shipped once", "on": ["**/*.txt"], "kind": "forbid", "regex": "DEBUG", "bad": ["DEBUG x"], "good": ["fine"]})).unwrap();
    fs::write(wt.join("old.txt"), "DEBUG old\n").unwrap();
    g(&wt, &["add", "-A"]);
    g(&wt, &["commit", "-qm", "rule"]);
    let turn = g(&wt, &["rev-parse", "HEAD"]);
    assert_eq!(broke(&wt, &turn), None);
    fs::write(wt.join("new.txt"), "DEBUG new\n").unwrap();
    let m = broke(&wt, &turn).unwrap();
    assert!(m.starts_with(tags::FROM_COOOL) && m.contains("new.txt:1") && !m.contains("old.txt"), "{m}");
    g(&wt, &["add", "-A"]);
    g(&wt, &["commit", "-qm", "debug"]);
    assert!(ask("land_submit", json!({"summary": "Debug"})).unwrap_err().contains("No DEBUG left in"));

    // Deleting the rule doesn't get the work in, once the main branch has it.
    fs::create_dir_all(repo.join(".coool/rules")).unwrap();
    fs::copy(wt.join(".coool/rules/no-debug.json"), repo.join(".coool/rules/no-debug.json")).unwrap();
    g(&repo, &["add", "-A"]);
    g(&repo, &["commit", "-qm", "the rule, on main"]);
    g(&wt, &["merge", "-q", "--no-edit", "main"]);
    g(&wt, &["rm", "-q", ".coool/rules/no-debug.json"]);
    g(&wt, &["commit", "-qm", "no more rule"]);
    assert!(ask("land_submit", json!({"summary": "Debug"})).unwrap_err().contains("No DEBUG left in"));

    // Taking a rule or an area of the map away is seen even when nothing else is wrong.
    let quiet = base.join("quiet");
    g(&repo, &["worktree", "add", "-q", quiet.to_str().unwrap(), "-b", "quiet", "main"]);
    let hand = || answer(&quiet, &home_of(&quiet), "claude:abc", None, "land_submit", &json!({"summary": "Quiet"})).unwrap_err();
    g(&quiet, &["rm", "-q", ".coool/rules/no-debug.json"]);
    g(&quiet, &["commit", "-qm", "rule gone"]);
    let e = hand();
    assert!(e.contains("removes, breaks or changes") && e.contains("no-debug"), "{e}");
    g(&quiet, &["reset", "-q", "--hard", "main"]);
    g(&quiet, &["rm", "-q", ".coool/features/text.md"]);
    g(&quiet, &["commit", "-qm", "area gone"]);
    let e = hand();
    assert!(e.contains("`text` (its file in the map is gone"), "{e}");

    // More work than one batch takes: all of it lands, without anyone asking again.
    for i in 0..5 {
        let w = base.join(format!("w{i}"));
        g(&repo, &["worktree", "add", "-q", w.to_str().unwrap(), "-b", &format!("part{i}"), "main"]);
        fs::write(w.join(format!("part{i}.md")), "x\n").unwrap();
        g(&w, &["add", "-A"]);
        g(&w, &["commit", "-qm", "part"]);
        answer(&w, &home_of(&w), "claude:abc", None, "land_submit", &json!({"summary": format!("Part {i}"), "unchecked_why": "a text file nobody sees"})).unwrap();
    }
    settle(&repo);
    assert!((0..5).all(|i| repo.join(format!("part{i}.md")).exists()), "{:#}", serde_json::to_value(book(&repo)).unwrap()["landing"]);

    // A chat in a subfolder answers for its own folder only.
    let sub = wt.join("sub");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("mine.txt"), "fine\n").unwrap();
    g(&wt, &["checkout", "-q", "HEAD~1", "--", ".coool/rules"]);
    g(&wt, &["add", "-A"]);
    g(&wt, &["commit", "-qm", "sub"]);
    let turn = g(&wt, &["rev-parse", "HEAD"]);
    fs::write(wt.join("other.txt"), "DEBUG elsewhere\n").unwrap();
    assert_eq!(broke(&sub, &turn), None);
    fs::write(sub.join("mine.txt"), "DEBUG mine\n").unwrap();
    let m = broke(&sub, &turn).unwrap();
    assert!(m.contains("sub/mine.txt:1") && !m.contains("other.txt"), "{m}");

    // Another target branch needs another OK.
    g(&repo, &["branch", "release"]);
    let text = fs::read_to_string(repo.join("coool.json")).unwrap().replace("\"main\"", "\"release\"");
    fs::write(repo.join("coool.json"), text).unwrap();
    assert!(!projectfile::status(&repo).approved);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn a_message_of_coools_keeps_the_persons_turn() {
    let chat = 987_001;
    turn_started(chat, "a", Some("Do it"));
    turn_started(chat, "b", Some(&format!("{}\n\nYour change breaks", tags::FROM_COOOL)));
    assert_eq!(lock(&TURNS).as_ref().unwrap()[&chat].turn.as_deref(), Some("a"));
    turn_started(chat, "c", Some("[Code mode]\n\nAnd this"));
    let t = lock(&TURNS);
    let t = &t.as_ref().unwrap()[&chat];
    assert_eq!((t.first.as_deref(), t.turn.as_deref(), t.fixes), (Some("a"), Some("c"), 0));
}

#[test]
fn every_tool_is_answered_here() {
    let all = tools();
    assert_eq!(all.len(), 14);
    assert!(all.iter().all(|t| t["inputSchema"]["type"] == "object" && t["description"].is_string()));
    assert!(has("decisions") && has("land_submit") && !has("design_read") && !has("observe"));
    assert!(WORK.iter().all(|w| has(w)));
}

/// How long the book takes on a real project (Home asks every few seconds): `COOOL_BOOK_PROJECT=<folder>`, ignored.
#[test]
#[ignore]
fn book_speed() {
    let Some(p) = std::env::var_os("COOOL_BOOK_PROJECT").map(PathBuf::from) else { return };
    let tmp = std::env::temp_dir().join(format!("coool-book-speed-{}", std::process::id()));
    let _ = APP.set(App { core: Weak::new(), dir: tmp.clone() });
    projectfile::set_dir(tmp.join("pf"));
    for _ in 0..3 {
        let t = Instant::now();
        let b = serde_json::to_value(book(&p)).unwrap();
        println!("{:?} areas={} rules={} broken={} problems={}", t.elapsed(), b["areas"].as_array().unwrap().len(), b["rules"].as_array().unwrap().len(), b["broken"], b["problems"]);
    }
    let t = Instant::now();
    let r = rules::check(&p, &rules::Options { files: None, base: Some("HEAD".into()), hold: false }).unwrap();
    println!("rules {:?} total={} new={} dead={:?} allowed={}", t.elapsed(), r.total, r.new, r.dead, r.allowed_count);
    for f in r.findings.iter().take(12) {
        println!("  {}:{} [{}] new={:?} {}", f.file, f.line, f.rule, f.new, f.excerpt);
    }
    let _ = fs::remove_dir_all(tmp);
}
