use super::*;
use serde_json::json;
use std::process::Command;

/// A fresh project and results folder.
pub(crate) struct Proj {
    pub root: PathBuf,
    pub store: PathBuf,
    tmp: PathBuf,
}

impl Drop for Proj {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.tmp);
    }
}

impl Proj {
    pub fn new() -> Proj {
        let tmp = crate::util::private_temp_dir("coool-features").unwrap().canonicalize().unwrap();
        let (root, store) = (tmp.join("p"), tmp.join("results"));
        std::fs::create_dir_all(&root).unwrap();
        let p = Proj { root, store, tmp };
        p.git(&["init", "-q"]);
        p
    }
    pub fn file(&self, rel: &str, text: &str) {
        let p = self.root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    pub fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.root.join(rel)).unwrap()
    }
    pub fn git(&self, args: &[&str]) {
        let o = Command::new("git").arg("-C").arg(&self.root).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    }
    pub fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", "x", "--allow-empty"]);
    }
}

const SIDEBAR: &str = "---\ntitle: Sidebar\npaths:\n  - app/side/**\nstart: http://localhost:1420/\ndevice: browser\nowner: me\n---\nA note of my own.\n\n## What it is\nThe list.\n\n## How a user gets there\nOpen the app.\n\n## Steps\n<!-- keep me -->\n1. Open the app. See: the list\n   of projects.\n2. Click a row. See: its chat.\n\n## Extra of mine\nKept.\n\n## What usually lies\nStale rows.\n";

fn project() -> Proj {
    let p = Proj::new();
    p.file("app/side/a.tsx", "a");
    p.file(".coool/features/sidebar.md", SIDEBAR);
    p.commit();
    p
}

fn input(p: &Proj, results: &[Outcome]) -> Input {
    p.file("../shot.png", "png");
    Input {
        area: "sidebar".into(),
        steps: results.iter().enumerate().map(|(i, r)| StepResult { n: i + 1, result: *r, note: String::new() }).collect(),
        evidence: vec!["../shot.png".into()],
        fingerprint: fingerprint_of(&p.root, "sidebar").unwrap(),
        chat: "c1".into(),
    }
}

#[test]
fn reads_an_area_and_says_what_is_wrong() {
    let p = project();
    let m = load(&p.root).unwrap();
    assert!(m.problems.is_empty(), "{:?}", m.problems);
    let a = &m.areas[0];
    assert_eq!((a.title.as_str(), a.device.as_str(), a.steps.len()), ("Sidebar", "browser", 2));
    assert_eq!(a.steps[0], Step { n: 1, action: "Open the app.".into(), see: "the list of projects.".into() });

    p.file(".coool/features/nosteps.md", &SIDEBAR.replace("1. Open", "- Open").replace("2. Click", "- Click").replace("title: Sidebar", "title: Other"));
    p.file(".coool/features/nosee.md", &SIDEBAR.replace("See: its chat.", "then look").replace("device: browser", "device: toaster").replace("title: Sidebar", "title: Third"));
    p.file(".coool/features/half.md", "---\ntitle: Ha");
    p.file(".coool/features/twin.md", &SIDEBAR.replace("title: Sidebar", "title: SIDEBAR"));
    p.file(".coool/features/huge.md", &"x".repeat(70_000));
    let m = load(&p.root).unwrap();
    let has = |area: &str, part: &str| m.problems.iter().any(|x| x.area == area && x.message.contains(part));
    assert!(has("nosteps", "no numbered steps"), "{:?}", m.problems);
    assert!(has("nosee", "step 2 needs") && has("nosee", "toaster"), "{:?}", m.problems);
    assert!(has("half", "closing"));
    assert!(has("twin", "duplicate area"));
    assert!(has("huge", "64 KB"));
    assert!(record(&p.root, &p.store, Input { area: "half".into(), steps: vec![], evidence: vec![], fingerprint: "x".into(), chat: "c".into() }).unwrap_err().contains("broken"));
}

#[test]
fn validate_finds_dead_globs_uncovered_folders_and_a_stale_index() {
    let p = project();
    p.file("app/other/b.ts", "b");
    p.file(".coool/features/dead.md", &SIDEBAR.replace("app/side/**", "gone/*.rs").replace("title: Sidebar", "title: Dead"));
    let v: Vec<String> = validate(&p.root).unwrap().into_iter().map(|x| x.message).collect();
    assert!(v.iter().any(|m| m.contains("dead glob: `gone/*.rs`")), "{v:?}");
    assert!(v.iter().any(|m| m.contains("app/other") && !m.contains("app/side")), "{v:?}");
    assert!(v.iter().any(|m| m.contains("INDEX.md")));
    write_index(&p.root).unwrap();
    assert!(!validate(&p.root).unwrap().iter().any(|x| x.message.contains("INDEX")));
    assert!(p.read(".coool/features/INDEX.md").contains("| [sidebar](sidebar.md) | Sidebar |"));
    assert!(load(&p.root).unwrap().areas.iter().all(|a| a.area != "INDEX"));
}

#[test]
fn touched_gives_areas_reasons_and_uncovered_files() {
    let p = project();
    let t = touched(&p.root, &["./app/side/a.tsx".into(), "lib/é ünï.rs".into(), p.root.join("app/side/deleted.tsx").to_string_lossy().into()]).unwrap();
    assert_eq!(t.areas.len(), 1);
    assert_eq!(t.areas[0].reasons, ["app/side/a.tsx matches `app/side/**`", "app/side/deleted.tsx matches `app/side/**`"]);
    assert_eq!(t.uncovered, ["lib/é ünï.rs"]);
    let t = touched(&p.root, &[".coool/features/sidebar.md".into()]).unwrap();
    assert_eq!((t.areas.len(), t.uncovered.len()), (1, 0));
    for bad in ["../x", "/etc/passwd", "a\nb", ""] {
        assert!(touched(&p.root, &[bad.into()]).is_err(), "{bad:?}");
    }
}

#[test]
fn a_pass_needs_every_step_and_evidence() {
    use Outcome::*;
    let p = project();
    let refuse = |i: Input, part: &str| {
        let e = record(&p.root, &p.store, i).unwrap_err();
        assert!(e.contains(part), "{e}");
    };
    refuse(input(&p, &[Pass]), "step 2 not done");
    refuse(input(&p, &[Pass, Skipped]), "step 2 not done");
    refuse(Input { evidence: vec![], ..input(&p, &[Pass, Pass]) }, "needs evidence");
    refuse(Input { evidence: vec!["nope.png".into()], ..input(&p, &[Pass, Pass]) }, "not a file");
    refuse(Input { evidence: vec![".".into()], ..input(&p, &[Pass, Pass]) }, "not a file");
    refuse(input(&p, &[Pass, Pass, Pass]), "no step 3");
    let mut twice = input(&p, &[Pass, Pass]);
    twice.steps[1].n = 1;
    refuse(twice, "marked twice");
    assert_eq!(state(&p.root, &p.store, "sidebar").unwrap(), State::Never);
    // A failure needs neither the later steps nor evidence.
    let r = record(&p.root, &p.store, Input { evidence: vec![], ..input(&p, &[Fail]) }).unwrap();
    assert!(!r.passed);
    assert_eq!(state(&p.root, &p.store, "sidebar").unwrap(), State::Failed);
    assert!(record(&p.root, &p.store, input(&p, &[Pass, Pass])).unwrap().passed);
    assert_eq!(state(&p.root, &p.store, "sidebar").unwrap(), State::Checked);
}

#[test]
fn a_result_counts_only_for_the_exact_state() {
    use Outcome::Pass;
    let p = project();
    let st = || state(&p.root, &p.store, "sidebar").unwrap();
    record(&p.root, &p.store, input(&p, &[Pass, Pass])).unwrap();
    p.file("unrelated.rs", "x");
    assert_eq!(st(), State::Checked);
    p.file("app/side/a.tsx", "changed");
    assert_eq!(st(), State::Stale);
    p.file("app/side/a.tsx", "a");
    assert_eq!(st(), State::Checked);
    p.file("app/side/new.tsx", "");
    assert_eq!(st(), State::Stale);
    std::fs::remove_file(p.root.join("app/side/new.tsx")).unwrap();
    std::fs::remove_file(p.root.join("app/side/a.tsx")).unwrap();
    assert_eq!(st(), State::Stale);
    p.file("app/side/a.tsx", "a");
    p.file(".coool/features/sidebar.md", &SIDEBAR.replace("its chat.", "nothing."));
    assert_eq!(st(), State::Stale);

    // Files that change between the click-through and the record.
    let i = input(&p, &[Pass, Pass]);
    p.file("app/side/a.tsx", "edited meanwhile");
    assert!(record(&p.root, &p.store, i).unwrap_err().contains("changed since"));
}

#[test]
fn results_stay_outside_the_project_and_survive_half_written_ones() {
    use Outcome::Pass;
    let p = project();
    let i = input(&p, &[Pass, Pass]);
    assert!(record(&p.root, &p.root.join("r"), i.clone()).unwrap_err().contains("outside the project"));
    let link = p.tmp.join("link");
    std::os::unix::fs::symlink(&p.root, &link).unwrap();
    assert!(record(&p.root, &link.join("r"), i.clone()).unwrap_err().contains("outside the project"));
    assert!(record(&p.root, Path::new("relative"), i.clone()).is_err());
    record(&p.root, &p.store, i).unwrap();
    // A crash mid-write: a newer, broken result and a leftover temp file.
    std::fs::write(p.store.join("sidebar/9999999999999-1-1.json"), "{\"area\":").unwrap();
    std::fs::write(p.store.join("sidebar/.tmp-1-1"), "junk").unwrap();
    assert_eq!(state(&p.root, &p.store, "sidebar").unwrap(), State::Checked);
}

#[test]
fn many_chats_recording_at_once_lose_nothing() {
    let p = project();
    let i = input(&p, &[Outcome::Pass, Outcome::Pass]);
    std::thread::scope(|s| {
        for _ in 0..12 {
            s.spawn(|| record(&p.root, &p.store, i.clone()).unwrap());
        }
    });
    assert_eq!(fsx::defs(&p.store.join("sidebar"), ".json").len(), 12);
}

#[test]
fn an_update_keeps_every_other_byte() {
    let p = project();
    let crlf = SIDEBAR.replace('\n', "\r\n");
    for original in [SIDEBAR.to_string(), crlf] {
        p.file(".coool/features/sidebar.md", &original);
        write(&p.root, Write { area: "sidebar".into(), step: Some(FixStep { n: 2, action: "Click a row".into(), see: "the chat opens in a tab.".into() }), ..Write::default() }).unwrap();
        let now = p.read(".coool/features/sidebar.md");
        let nl = if original.contains("\r\n") { "\r\n" } else { "\n" };
        let expect = original.replace(&format!("2. Click a row. See: its chat.{nl}"), "2. Click a row. See: the chat opens in a tab.\n");
        assert_eq!(now, expect);
    }
    p.file(".coool/features/sidebar.md", SIDEBAR);
    write(&p.root, Write { area: "sidebar".into(), paths: Some(vec!["app/**".into()]), device: Some("none".into()), ..Write::default() }).unwrap();
    assert_eq!(p.read(".coool/features/sidebar.md"), SIDEBAR.replace("app/side/**", "app/**").replace("device: browser", "device: none"));
}

#[test]
fn a_write_that_would_not_load_is_refused() {
    let p = project();
    let w = |v: serde_json::Value| write(&p.root, serde_json::from_value(v).unwrap());
    for bad in [
        json!({"area":"sidebar","device":"toaster"}),
        json!({"area":"sidebar","title":"a\ndevice: none"}),
        json!({"area":"sidebar","what":"x\n## Steps\n1. a. See: b"}),
        json!({"area":"sidebar","steps":[]}),
        json!({"area":"sidebar","paths":["../**"]}),
        json!({"area":"sidebar","step":{"n":9,"action":"a","see":"b"}}),
        json!({"area":"../evil","title":"t"}),
        json!({"area":"index","title":"t"}),
        json!({"area":"new","title":"Only a title"}),
        json!({"area":"new","title":"sidebar","paths":["app/**"],"start":"x","device":"none","what":"w","how":"h","lies":"l","steps":[{"action":"a","see":"b"}]}),
    ] {
        assert!(w(bad.clone()).is_err(), "{bad}");
    }
    assert_eq!(p.read(".coool/features/sidebar.md"), SIDEBAR);
    assert!(!p.root.join(".coool/features/new.md").exists());
    let a = w(json!({"area":"new","title":"New","paths":["app/**"],"start":"x","device":"none","what":"w","how":"h","lies":"l","steps":[{"action":"Do","see":"done"}]})).unwrap();
    assert_eq!(a.steps.len(), 1);
    assert!(p.read(".coool/features/INDEX.md").contains("[new]"));
}

#[test]
fn two_agents_fixing_steps_at_once_both_land() {
    let p = Proj::new();
    let steps: Vec<_> = (0..16).map(|i| format!("{}. a{i}. See: old\n", i + 1)).collect();
    p.file(".coool/features/many.md", &format!("---\ntitle: Many\npaths: [a]\nstart: x\ndevice: none\n---\n## What it is\nw\n## How a user gets there\nh\n## Steps\n{}## What usually lies\nl\n", steps.concat()));
    std::thread::scope(|s| {
        for n in 1..=16 {
            let root = &p.root;
            s.spawn(move || write(root, Write { area: "many".into(), step: Some(FixStep { n, action: "a".into(), see: "new".into() }), ..Write::default() }).unwrap());
        }
    });
    assert_eq!(load(&p.root).unwrap().areas[0].steps.iter().filter(|s| s.see == "new").count(), 16);
}

#[test]
fn links_are_not_followed() {
    let p = Proj::new();
    let outside = p.tmp.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(p.root.join(".coool")).unwrap();
    std::os::unix::fs::symlink(&outside, p.root.join(".coool/features")).unwrap();
    assert!(load(&p.root).unwrap_err().contains("not a real folder"));
    let w = serde_json::from_value(json!({"area":"a","title":"t","paths":["a"],"start":"x","device":"none","what":"w","how":"h","lies":"l","steps":[{"action":"a","see":"b"}]})).unwrap();
    assert!(write(&p.root, w).is_err());
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);

    std::fs::remove_file(p.root.join(".coool/features")).unwrap();
    std::fs::create_dir(p.root.join(".coool/features")).unwrap();
    std::fs::write(outside.join("s.md"), SIDEBAR).unwrap();
    std::os::unix::fs::symlink(outside.join("s.md"), p.root.join(".coool/features/s.md")).unwrap();
    let m = load(&p.root).unwrap();
    assert!(m.areas.is_empty() && m.problems[0].message.contains("can't be read"), "{:?}", m.problems);
}

#[test]
fn changed_since_sees_edits_without_running_the_repositorys_filters() {
    let p = Proj::new();
    p.file("sub/a.txt", "one");
    p.file("sub/gone.txt", "g");
    p.file("sub/same.txt", "s");
    p.file("top.txt", "t");
    p.file(".gitignore", "ignored\n");
    p.commit();
    p.file("sub/.gitattributes", "*.txt filter=evil\n");
    let mark = p.tmp.join("ran");
    p.git(&["config", "filter.evil.clean", &format!("touch {}; cat", mark.display())]);
    p.file("sub/a.txt", "two");
    p.file("sub/ünï.txt", "n");
    p.file("ignored", "i");
    std::fs::remove_file(p.root.join("sub/gone.txt")).unwrap();
    let changed = changed_since(&p.root, "HEAD").unwrap();
    assert_eq!(changed, ["sub/.gitattributes", "sub/a.txt", "sub/gone.txt", "sub/ünï.txt"]);
    assert_eq!(changed_since(&p.root.join("sub"), "HEAD").unwrap(), [".gitattributes", "a.txt", "gone.txt", "ünï.txt"]);
    assert!(!mark.exists(), "a clean filter ran");
    for bad in ["-x", "--output=x", "nope", "HEAD x", ""] {
        assert!(changed_since(&p.root, bad).is_err(), "{bad:?}");
    }
}

#[test]
fn globs() {
    for (g, yes, no) in [
        ("app/**", "app/a/b.ts", "apps/a"),
        ("**/x.rs", "x.rs", "ax.rs"),
        ("a/*.ts", "a/b.ts", "a/b/c.ts"),
        ("a/{B,C}*.tsx", "a/Cx.tsx", "a/Dx.tsx"),
        ("a/[x].rs", "a/[x].rs", "a/x.rs"),
    ] {
        let r = fsx::glob(g).unwrap();
        assert!(r.is_match(yes) && !r.is_match(no), "{g}");
    }
    for bad in ["", "/etc/*", "a/../b", "-x", "a{b", &"a".repeat(501)] {
        assert!(fsx::glob(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn the_tools_go_round() {
    let p = project();
    let ctx = Ctx { root: p.root.clone(), store: p.store.clone(), chat: "c9".into(), base: None };
    assert_eq!(tools().as_array().unwrap().len(), 4);
    p.file("app/side/a.tsx", "edited");
    let t = call(&ctx, "features_touched", &json!({})).unwrap();
    assert_eq!(t["areas"][0]["area"], "sidebar");
    p.file("../shot.png", "png");
    let r = call(&ctx, "features_record", &json!({"area":"sidebar","fingerprint":t["areas"][0]["fingerprint"],"steps":[{"n":1,"result":"pass"},{"n":2,"result":"pass"}],"evidence":["../shot.png"]})).unwrap();
    assert_eq!(r["passed"], true);
    assert_eq!(call(&ctx, "features", &json!({})).unwrap()["areas"][0]["state"], "checked");
    assert_eq!(call(&ctx, "features", &json!({"area":"sidebar"})).unwrap()["steps"].as_array().unwrap().len(), 2);
    assert!(call(&ctx, "features", &json!({"area":"../../x"})).is_err());
    assert!(call(&ctx, "features_record", &json!({"area":"sidebar","steps":[]})).unwrap_err().contains("fingerprint"));
    assert!(call(&ctx, "nope", &json!({})).is_err());
}

#[test]
fn touched_works_before_the_first_commit_and_past_an_odd_name() {
    let p = Proj::new();
    p.file(".coool/features/sidebar.md", SIDEBAR);
    p.file("app/side/a.tsx", "a");
    p.file("odd\nname", "x");
    let ctx = Ctx { root: p.root.clone(), store: p.store.clone(), chat: "c".into(), base: None };
    assert_eq!(call(&ctx, "features_touched", &json!({})).unwrap()["areas"][0]["area"], "sidebar");
}

#[test]
fn coools_own_map_loads() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let m = load(&root).unwrap();
    let errors: Vec<_> = m.problems.iter().filter(|p| p.level == "error").collect();
    assert!(errors.is_empty() && m.areas.len() >= 12, "{} areas, {errors:?}", m.areas.len());
}
