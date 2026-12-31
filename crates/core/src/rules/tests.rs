use super::*;
use crate::features::tests::Proj;
use serde_json::{Value, json};

fn rule(id: &str, extra: Value) -> Rule {
    let mut v = json!({ "id": id, "rule": "No TODO.", "why": "Because.", "on": ["src/**"], "kind": "forbid", "regex": "TODO", "bad": ["// TODO x"], "good": ["done"] });
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    serde_json::from_value(v).unwrap()
}

fn project() -> Proj {
    let p = Proj::new();
    p.file("src/a.rs", "fn a() {}\n// TODO old\n");
    p.commit();
    add(&p.root, rule("no-todo", json!({}))).unwrap();
    p
}

fn whole(p: &Proj) -> Report {
    check(&p.root, &Options::default()).unwrap()
}

fn since(p: &Proj) -> Report {
    check(&p.root, &Options { files: None, base: Some("HEAD".into()), hold: false }).unwrap()
}

fn at(r: &Report) -> Vec<(String, usize, Option<bool>)> {
    r.findings.iter().map(|f| (f.file.clone(), f.line, f.new)).collect()
}

#[test]
fn very_many_matches_are_said_and_stay_small() {
    let p = project();
    p.file("src/a.rs", &"// TODO x\n".repeat(PER_FILE));
    p.commit();
    assert!(!since(&p).truncated);
    p.file("src/a.rs", &"// TODO x\n".repeat(PER_FILE + 1));
    assert!(since(&p).truncated, "the one added can't hide behind the others");
    let long = "r".repeat(5000);
    assert_eq!(allows(&format!("coool-allow: a {long}"), "a").unwrap().len(), 499);
}

#[test]
fn a_change_cant_loosen_the_rule_it_breaks() {
    let held = |p: &Proj| check(&p.root, &Options { files: None, base: Some("HEAD".into()), hold: true }).unwrap();
    let p = project();
    p.commit();
    p.file("src/b.rs", "// TODO mine\n");
    let file = p.root.join(".coool/rules/no-todo.json");
    let was = std::fs::read(&file).unwrap();
    let edits: [&dyn Fn(); 4] = [
        &|| std::fs::remove_file(&file).unwrap(),
        &|| std::fs::write(&file, "{").unwrap(),
        &|| retire(&p.root, "no-todo", "the agent says so").unwrap(),
        &|| std::fs::write(&file, String::from_utf8(was.clone()).unwrap().replace("src/**", "other/**")).unwrap(),
    ];
    for edit in edits {
        std::fs::write(&file, &was).unwrap();
        edit();
        assert_eq!(since(&p).new, 0, "without holding, it slips through");
        let r = held(&p);
        assert_eq!(r.new, 1, "{:?}", at(&r));
        // Nor does it take the rule away for the next change (retiring it is the way to end one).
        let retired = std::fs::read_to_string(&file).is_ok_and(|t| t.contains("retired"));
        assert_eq!(r.lost.is_empty(), retired, "{:?}", r.lost);
    }
    // One retired on the base, by the person, stays retired.
    std::fs::write(&file, &was).unwrap();
    retire(&p.root, "no-todo", "stop this one").unwrap();
    p.commit();
    p.file("src/c.rs", "// TODO too\n");
    assert_eq!(held(&p).new, 0);
}

#[test]
fn a_rule_is_added_only_when_its_samples_prove_it() {
    let p = Proj::new();
    let e = add(&p.root, rule("x", json!({ "bad": ["TODO", "fine"] }))).unwrap_err();
    assert!(e.contains("bad sample 2") && e.contains("fine"), "{e}");
    let e = add(&p.root, rule("x", json!({ "good": ["ok", "a TODO"] }))).unwrap_err();
    assert!(e.contains("good sample 2"), "{e}");
    for bad in [json!({ "bad": [] }), json!({ "good": [] }), json!({ "regex": "(" }), json!({ "regex": "a{1000}{1000}" }), json!({ "on": [] }), json!({ "on": ["../x"] }), json!({ "id": "../x" }), json!({ "why": " " }), json!({ "kind": "require" })] {
        assert!(add(&p.root, rule("x", bad.clone())).is_err(), "{bad}");
    }
    assert!(!p.root.join(".coool/rules/x.json").exists());
    add(&p.root, rule("x", json!({}))).unwrap();
    assert!(add(&p.root, rule("x", json!({ "regex": "done", "bad": ["done"], "good": ["y"] }))).unwrap_err().contains("there already"));
    assert!(p.read(".coool/rules/x.json").contains("\"regex\": \"TODO\""));
}

#[test]
fn a_rule_that_no_longer_proves_itself_is_reported_not_skipped() {
    let p = project();
    let good = p.read(".coool/rules/no-todo.json");
    for (text, part) in [(good.replace("\"TODO\"", "\"NEVERMATCHES\""), "bad sample 1"), (good[..40].to_string(), "not a rule"), (good.replace("\"why\"", "\"excpt\": [], \"why\""), "unknown field"), (good.replace("\"id\": \"no-todo\"", "\"id\": \"other\""), "not its file name")] {
        p.file(".coool/rules/no-todo.json", &text);
        let r = whole(&p);
        assert!(r.broken.len() == 1 && r.broken[0].why.contains(part), "{part}: {:?}", r.broken);
    }
}

#[test]
fn line_file_and_require_modes() {
    let p = project();
    p.file("src/b.rs", "x\n\nstart\n  end\nTODO TODO\n");
    add(&p.root, rule("pair", json!({ "regex": "start\\s+end", "mode": "file", "bad": ["start\nend"], "good": ["start x end"] }))).unwrap();
    add(&p.root, rule("head", json!({ "kind": "require", "regex": "^fn ", "bad": ["x"], "good": ["fn a()"] }))).unwrap();
    let r = whole(&p);
    let got: Vec<(&str, &str, usize)> = r.findings.iter().map(|f| (f.rule.as_str(), f.file.as_str(), f.line)).collect();
    assert_eq!(got, [("no-todo", "src/a.rs", 2), ("head", "src/b.rs", 0), ("no-todo", "src/b.rs", 5), ("pair", "src/b.rs", 3)]);
    assert!(r.findings.iter().all(|f| f.new.is_none()));
}

#[test]
fn an_exception_needs_the_rule_and_a_reason() {
    let p = project();
    p.file("src/a.rs", "TODO a // coool-allow: no-todo tracked in the issue\n// coool-allow: no-todo - on purpose here\nTODO b\n\nTODO c // coool-allow: no-todo\n\nTODO d // coool-allow: other some reason\n\n/* coool-allow: no-todo */\nTODO e\n");
    let r = whole(&p);
    assert_eq!(r.findings.iter().map(|f| f.line).collect::<Vec<_>>(), [5, 7, 10]);
    assert_eq!(r.allowed_count, 2);
    assert_eq!(r.allowed[0].reason, "tracked in the issue");
}

#[test]
fn only_what_was_added_is_new() {
    let p = project();
    assert_eq!(at(&since(&p)), [("src/a.rs".into(), 2, Some(false))]);
    // Moved down, and copied: one old, one new.
    p.file("src/a.rs", "\n\nfn a() {}\n// TODO old\n// TODO old\n// TODO mine\n");
    let r = since(&p);
    assert_eq!((r.new, r.old), (2, 1));
    assert_eq!(r.findings[0].new, Some(true));
    assert!(r.findings.iter().any(|f| f.line == 6 && f.new == Some(true)));
    // Renamed: still old. A new file: new.
    std::fs::remove_file(p.root.join("src/a.rs")).unwrap();
    p.file("src/moved.rs", "// TODO old\n");
    p.file("src/fresh.rs", "// TODO fresh\n");
    assert_eq!(at(&since(&p)), [("src/fresh.rs".into(), 1, Some(true)), ("src/moved.rs".into(), 1, Some(false))]);
    assert!(check(&p.root, &Options { files: None, base: Some("--all".into()), hold: false }).is_err());
}

#[test]
fn a_requirement_taken_away_is_new_and_one_never_met_is_old() {
    let p = project();
    p.file("src/b.rs", "nothing\n");
    p.commit();
    add(&p.root, rule("head", json!({ "kind": "require", "regex": "^fn ", "bad": ["x"], "good": ["fn a()"] }))).unwrap();
    p.file("src/a.rs", "// emptied\n");
    let got: Vec<_> = since(&p).findings.into_iter().filter(|f| f.rule == "head").map(|f| (f.file, f.new)).collect();
    assert_eq!(got, [("src/a.rs".to_string(), Some(true)), ("src/b.rs".to_string(), Some(false))]);
}

#[test]
fn weakening_a_rule_shows() {
    let p = project();
    p.commit();
    add(&p.root, rule("fresh", json!({}))).unwrap();
    assert!(since(&p).rules_changed.is_empty());
    let text = p.read(".coool/rules/no-todo.json").replace("src/**", "nowhere/**");
    p.file(".coool/rules/no-todo.json", &text);
    let r = since(&p);
    assert_eq!(r.rules_changed, ["no-todo"]);
    assert_eq!(r.dead, ["no-todo"]);
    std::fs::remove_file(p.root.join(".coool/rules/no-todo.json")).unwrap();
    assert_eq!(since(&p).rules_changed, ["no-todo"]);
}

#[test]
fn skips_what_is_not_source_and_never_leaves_the_project() {
    let p = project();
    p.file(".gitignore", "src/ignored.rs\n");
    p.file("src/ignored.rs", "TODO");
    p.file("src/bin.rs", "TODO\0");
    p.file("src/gen.rs", "// @generated\nTODO");
    p.file("src/dist/x.rs", "TODO");
    p.file("src/huge.rs", &"TODO\n".repeat(600_000));
    p.file("../secret.txt", "TODO secret");
    std::os::unix::fs::symlink("../../secret.txt", p.root.join("src/link.rs")).unwrap();
    std::os::unix::fs::symlink("../..", p.root.join("src/up")).unwrap();
    let fifo = std::ffi::CString::new(p.root.join("src/pipe.rs").to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let r = whole(&p);
    assert_eq!(at(&r), [("src/a.rs".into(), 2, None)]);
    let skipped: Vec<&str> = r.skipped.iter().map(|s| s.file.as_str()).collect();
    for f in ["src/bin.rs", "src/gen.rs", "src/dist/x.rs", "src/huge.rs", "src/link.rs"] {
        assert!(skipped.contains(&f), "{f}: {skipped:?}");
    }
    // Asked for by name they are still refused, and outside paths are an error.
    let r = check(&p.root, &Options { files: Some(vec!["src/ignored.rs".into(), "src/up/secret.txt".into()]), base: None, hold: false }).unwrap();
    assert_eq!((r.total, r.skipped.len()), (0, 2));
    assert!(check(&p.root, &Options { files: Some(vec!["../secret.txt".into()]), base: None, hold: false }).is_err());
}

#[test]
fn works_without_git_and_in_unicode() {
    let p = project();
    std::fs::remove_dir_all(p.root.join(".git")).unwrap();
    p.file("src/é ü.rs", &format!("TODO {}\n", "漢".repeat(100_000)));
    p.file("target/src/x.rs", "TODO");
    let r = whole(&p);
    assert_eq!(r.total, 2);
    assert!(r.findings.iter().all(|f| f.excerpt.chars().count() <= 160));
}

#[test]
fn findings_are_capped_but_counted_and_new_ones_come_first() {
    let p = Proj::new();
    p.file("src/a.rs", &"TODO old\n".repeat(400));
    p.commit();
    add(&p.root, rule("no-todo", json!({}))).unwrap();
    p.file("src/z.rs", "TODO new\n");
    let r = since(&p);
    assert_eq!((r.total, r.findings.len(), r.new), (401, MAX_FINDINGS, 1));
    assert_eq!(r.findings[0].file, "src/z.rs");
}

#[test]
fn an_added_line_after_many_old_ones_is_still_seen() {
    let p = Proj::new();
    p.file("src/a.rs", &"TODO old\n".repeat(1500));
    p.commit();
    add(&p.root, rule("no-todo", json!({}))).unwrap();
    p.file("src/a.rs", &format!("{}TODO mine\n", "TODO old\n".repeat(1500)));
    let r = since(&p);
    assert_eq!((r.new, r.old, r.findings[0].line, r.truncated), (1, 1500, 1501, false));
}

#[test]
fn of_two_same_lines_the_added_one_is_new() {
    let p = Proj::new();
    p.file("src/a.rs", "x\nTODO\n");
    p.commit();
    add(&p.root, rule("no-todo", json!({ "bad": ["TODO"] }))).unwrap();
    p.file("src/a.rs", "TODO\nTODO\n");
    assert_eq!(at(&since(&p)), [("src/a.rs".into(), 1, Some(true)), ("src/a.rs".into(), 2, Some(false))]);
}

#[test]
fn the_message_holds_an_agent_to_what_it_added() {
    let p = project();
    assert!(fix_message(&since(&p).findings).is_none());
    p.file("src/b.rs", "TODO mine\n");
    let m = fix_message(&since(&p).findings).unwrap();
    assert!(m.contains("src/b.rs:1: TODO mine") && m.contains("[no-todo] No TODO.") && m.contains("coool-allow") && !m.contains("src/a.rs"), "{m}");
    assert!(m.len() < 1000);
}

#[test]
fn retiring_needs_the_persons_words() {
    let p = project();
    let ctx = Ctx { root: p.root.clone(), base: None };
    assert!(call(&ctx, "rule_retire", &json!({"id":"no-todo"})).unwrap_err().contains("said"));
    assert!(call(&ctx, "rule_retire", &json!({"id":"no-todo","said":" . "})).is_err());
    assert!(call(&ctx, "rule_retire", &json!({"id":"../x","said":"drop it"})).is_err());
    call(&ctx, "rule_retire", &json!({"id":"no-todo","said":"drop that one"})).unwrap();
    assert!(call(&ctx, "rule_retire", &json!({"id":"no-todo","said":"again"})).is_err());
    let l = call(&ctx, "rules", &json!({})).unwrap();
    assert_eq!((l["rules"].as_array().unwrap().len(), l["retired"][0]["said"].as_str()), (0, Some("drop that one")));
    assert_eq!(whole(&p).total, 0);
}

#[test]
fn the_tools_go_round() {
    let p = project();
    assert_eq!(tools().as_array().unwrap().len(), 4);
    let ctx = Ctx { root: p.root.clone(), base: Some("HEAD".into()) };
    let r = call(&ctx, "rule_add", &serde_json::to_value(rule("x", json!({}))).unwrap()).unwrap();
    assert_eq!(r["found_today"], 1);
    let r = call(&ctx, "rules_check", &json!({ "files": ["src/a.rs"] })).unwrap();
    assert_eq!((r["total"].as_u64(), r["old"].as_u64()), (Some(2), Some(2)));
    assert!(call(&ctx, "rules_check", &json!({ "files": "src" })).is_err());
    assert!(call(&ctx, "rule_add", &json!({ "id": "y", "command": "rm" })).is_err());
}

#[test]
fn two_agents_adding_one_id_get_one_winner() {
    let p = project();
    let wins = std::thread::scope(|s| (0..8).map(|_| s.spawn(|| add(&p.root, rule("race", json!({}))).is_ok())).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).filter(|w| *w).count());
    assert_eq!(wins, 1);
}

#[test]
fn five_thousand_files_are_quick() {
    let p = Proj::new();
    let body = "fn f() { let x = 1; }\n".repeat(200);
    for i in 0..5000 {
        p.file(&format!("src/d{}/f{i}.rs", i % 50), &body);
    }
    for i in 0..8 {
        add(&p.root, rule(&format!("r{i}"), json!({ "regex": format!("\\bTODO{i}\\b"), "bad": [format!("TODO{i}")] }))).unwrap();
    }
    let r = whole(&p);
    eprintln!("rules: {} files in {} ms (debug assertions: {})", r.files_checked, r.ms, cfg!(debug_assertions));
    assert_eq!(r.files_checked, 5000);
    assert!(r.ms < if cfg!(debug_assertions) { 30_000 } else { 1_000 }, "{} ms", r.ms);
}

#[test]
fn coools_own_rules_prove_themselves() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let l = load(&root).unwrap();
    assert!(l.broken.is_empty(), "{:?}", l.broken);
    assert!((6..=10).contains(&l.rules().len()), "{}", l.rules().len());
}
