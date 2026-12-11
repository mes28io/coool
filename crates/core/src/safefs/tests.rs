//! The file helper on real folders under /private/tmp: a fake home with tool results, a project with links out, hard
//! links, protected names and secrets; grants (missing, reused, expired, tampered, raced, argv); reads; a folder
//! swapped for a link between the judge's check and the run; a swap loop racing the copies. Grants go to a folder of
//! the scratch tree, never the app's.

use super::*;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const S: &str = "3f0c2d1e-0000-4000-8000-000000000001";

struct Fx {
    base: PathBuf,
    home: PathBuf,
    proj: PathBuf,
    sys: Sys,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn fx() -> Fx {
    static N: AtomicUsize = AtomicUsize::new(0);
    let base = PathBuf::from(format!("/private/tmp/coool-safefs-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let proj = home.join("Desktop/proj");
    let w = |p: &Path, s: &str| {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    };
    w(&home.join(".ssh/id_rsa"), "KEY");
    w(&home.join(".zshrc"), "rc");
    w(&home.join(format!(".claude/projects/-bucket/{S}/tool-results/shot.png")), "png");
    w(&home.join(format!(".claude/projects/-other/{S}/tool-results/o.png")), "png");
    w(&base.join("outside/f.txt"), "outside");
    w(&base.join("tmp/t.txt"), "temp");
    w(&proj.join("src/a.txt"), "a");
    w(&proj.join("src/b.txt"), "b");
    w(&proj.join("src/sub/c.txt"), "c");
    w(&proj.join("lines.txt"), "one\ntwo words\nthree\n");
    w(&proj.join(".env"), "SECRET=1");
    w(&proj.join(".env.example"), "SECRET=");
    w(&proj.join("withenv/.env.local"), "SECRET=2");
    w(&proj.join("withenv/ok.txt"), "ok");
    w(&proj.join("withgit/.git/config"), "[core]");
    w(&proj.join("withlink/ok.txt"), "ok");
    w(&proj.join("hlsrc/x.txt"), "x");
    std::fs::create_dir_all(proj.join("renders")).unwrap();
    symlink(home.join(".ssh"), proj.join("link_out")).unwrap();
    symlink(home.join(".zshrc"), proj.join("withlink/rc")).unwrap();
    std::fs::hard_link(home.join(".ssh/id_rsa"), proj.join("hl")).unwrap();
    std::fs::hard_link(home.join(".zshrc"), proj.join("hlsrc/rc")).unwrap();
    let sys = Sys { home: home.clone(), temps: vec![base.join("tmp")], grants: base.join("grants") };
    Fx { base, home, proj, sys }
}

impl Fx {
    fn grant(&self, op: &str, from: &[&Path], flags: &str, count: Option<&str>, ops: &[String]) -> String {
        let mut g = Grant::new(Op::parse(op).unwrap(), flags, count.map(String::from), &self.proj, from.iter().map(|p| p.to_path_buf()).collect(), ops.to_vec());
        // As the judge records it: whether the destination is a folder now.
        if matches!(op, "cp" | "mv") {
            g.into = Some(std::fs::symlink_metadata(ops.last().unwrap()).is_ok_and(|m| m.is_dir()));
        }
        issue(&self.sys.grants, &g).unwrap()
    }
    /// A write: its line.
    fn run(&self, op: &str, from: &[&Path], flags: &str, ops: &[String]) -> Result<String, String> {
        let id = self.grant(op, from, flags, None, ops);
        self.redeem(&id).map(|(o, _)| o)
    }
    /// A read: (what it printed, exit code).
    fn read(&self, op: &str, flags: &str, count: Option<&str>, ops: &[&str]) -> Result<(String, i32), String> {
        let id = self.grant(op, &[], flags, count, &ops.iter().map(|o| self.p(o)).collect::<Vec<_>>());
        self.redeem(&id)
    }
    fn redeem(&self, id: &str) -> Result<(String, i32), String> {
        let mut out = Vec::new();
        let d = run(&[id.to_string()], &self.sys, &mut out)?;
        let printed = String::from_utf8_lossy(&out).into_owned();
        Ok((d.line.unwrap_or(printed), d.code))
    }
    fn p(&self, rel: &str) -> String {
        format!("{}/{rel}", self.proj.display())
    }
    fn tool(&self) -> PathBuf {
        self.home.join(format!(".claude/projects/-bucket/{S}/tool-results"))
    }
    fn grant_file(&self, id: &str) -> PathBuf {
        self.sys.grants.join(format!("{id}.json"))
    }
    fn edit_grant(&self, id: &str, f: impl FnOnce(&mut serde_json::Value)) {
        let p = self.grant_file(id);
        let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        f(&mut v);
        // Overwritten in place: the same 0600 file.
        std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
    }
}

// ------------------------------------------------------------------ grants

#[test]
fn a_grant_is_needed_and_used_once() {
    let f = fx();
    // No grants folder yet, a made-up id, a malformed id, extra words.
    assert!(f.redeem(&"0".repeat(32)).is_err());
    let id = f.grant("mkdir", &[], "", None, &[f.p("made")]);
    assert_eq!(std::fs::metadata(&f.sys.grants).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(std::fs::metadata(f.grant_file(&id)).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(f.redeem(&"0".repeat(32)).unwrap_err().contains("no such grant"));
    for bad in ["../x", "ABCDEF0123456789ABCDEF0123456789", "", &id[..31]] {
        assert!(f.redeem(bad).is_err(), "{bad:?}");
    }
    assert!(run(&[id.clone(), "x".into()], &f.sys, &mut Vec::new()).is_err());
    assert!(!f.proj.join("made").exists());
    // Used: once.
    f.redeem(&id).unwrap();
    assert!(f.proj.join("made").is_dir());
    std::fs::remove_dir(f.proj.join("made")).unwrap();
    assert!(f.redeem(&id).unwrap_err().contains("no such grant"), "reused");
    assert!(!f.proj.join("made").exists());
    // Nothing is left in the grants folder.
    assert_eq!(std::fs::read_dir(&f.sys.grants).unwrap().count(), 0);
}

#[test]
fn a_direct_call_with_paths_on_the_command_line_does_nothing() {
    let f = fx();
    let root = f.proj.to_string_lossy().into_owned();
    for argv in [
        vec!["mkdir".to_string(), "--root".into(), root.clone(), "--".into(), f.p("zz")],
        vec!["--root".into(), root.clone(), "mkdir".into(), f.p("zz")],
        vec!["cp".into(), "--root".into(), root.clone(), "--from".into(), "/private/tmp".into(), "--".into(), f.p("src/a.txt"), f.p("zz")],
        vec![f.p("zz")],
    ] {
        let e = run(&argv, &f.sys, &mut Vec::new()).unwrap_err();
        assert!(e.contains("grant"), "{argv:?}: {e}");
    }
    assert!(!f.proj.join("zz").exists());
}

#[test]
fn an_expired_or_tampered_grant_is_refused() {
    let f = fx();
    // Expired.
    let id = f.grant("mkdir", &[], "", None, &[f.p("late")]);
    f.edit_grant(&id, |v| v["expires_ms"] = serde_json::json!(now_ms() - 1));
    assert!(f.redeem(&id).unwrap_err().contains("expired"));
    // Valid for longer than a grant can be (written by hand).
    let id = f.grant("mkdir", &[], "", None, &[f.p("late")]);
    f.edit_grant(&id, |v| v["expires_ms"] = serde_json::json!(now_ms() + 3_600_000));
    assert!(f.redeem(&id).is_err());
    // Another version, a broken file.
    let id = f.grant("mkdir", &[], "", None, &[f.p("late")]);
    f.edit_grant(&id, |v| v["v"] = serde_json::json!(2));
    assert!(f.redeem(&id).is_err());
    let id = f.grant("mkdir", &[], "", None, &[f.p("late")]);
    std::fs::write(f.grant_file(&id), b"{not json").unwrap();
    assert!(f.redeem(&id).is_err());
    assert!(!f.proj.join("late").exists());
    // Tampered args: everything is checked again from the grant, as if no judge had looked.
    for (op, from, args) in [
        ("cp", vec![], vec![f.p("src/a.txt"), f.base.join("outside/x").to_string_lossy().into_owned()]),
        ("cp", vec![f.home.to_string_lossy().into_owned()], vec![f.home.join(".zshrc").to_string_lossy().into_owned(), f.p("renders/")]),
        ("cp", vec![], vec![f.p("src/a.txt"), f.p(".git/hooks/pre-commit")]),
        ("cat", vec![], vec![f.home.join(".ssh/id_rsa").to_string_lossy().into_owned()]),
        ("cat", vec![], vec![f.p("link_out/id_rsa")]),
        ("rm", vec![], vec![f.p("src/a.txt")]),
        ("mkdir", vec![f.base.join("tmp").to_string_lossy().into_owned()], vec![f.p("x")]),
        ("mkdir", vec![], (0..40).map(|i| f.p(&format!("x{i}"))).collect()),
    ] {
        let id = f.grant("mkdir", &[], "", None, &[f.p("x")]);
        f.edit_grant(&id, |v| {
            v["op"] = serde_json::json!(op);
            v["from"] = serde_json::json!(from);
            v["args"] = serde_json::json!(args);
        });
        assert!(f.redeem(&id).is_err(), "{op} {args:?}");
    }
    // Flags and counts it doesn't take, a root that isn't a project.
    for (k, val) in [("flags", serde_json::json!("L")), ("count", serde_json::json!("5")), ("root", serde_json::json!(f.home)), ("root", serde_json::json!("/"))] {
        let id = f.grant("mkdir", &[], "", None, &[f.p("x")]);
        f.edit_grant(&id, |v| v[k] = val.clone());
        assert!(f.redeem(&id).is_err(), "{k} {val}");
    }
    let id = f.grant("head", &[], "n", Some("5"), &[f.p("lines.txt")]);
    f.edit_grant(&id, |v| v["count"] = serde_json::json!("1234567890"));
    assert!(f.redeem(&id).is_err(), "ten digits");
    assert!(!f.proj.join("x").exists() && !f.base.join("outside/x").exists() && !f.proj.join(".git").exists());
}

#[test]
fn a_grant_file_coool_didnt_write_is_refused() {
    let f = fx();
    // Readable by others: not one coool wrote.
    let id = f.grant("mkdir", &[], "", None, &[f.p("x")]);
    std::fs::set_permissions(f.grant_file(&id), std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(f.redeem(&id).is_err());
    // A link in place of the grant.
    let id = f.grant("mkdir", &[], "", None, &[f.p("x")]);
    let real = f.base.join("real.json");
    std::fs::rename(f.grant_file(&id), &real).unwrap();
    symlink(&real, f.grant_file(&id)).unwrap();
    assert!(f.redeem(&id).is_err());
    // A hard link to it.
    let id = f.grant("mkdir", &[], "", None, &[f.p("x")]);
    std::fs::hard_link(f.grant_file(&id), f.base.join("second.json")).unwrap();
    assert!(f.redeem(&id).is_err());
    // A grants folder open to others.
    let id = f.grant("mkdir", &[], "", None, &[f.p("x")]);
    std::fs::set_permissions(&f.sys.grants, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(f.redeem(&id).is_err());
    assert!(issue(&f.sys.grants, &Grant::new(Op::Mkdir, "", None, &f.proj, vec![], vec![f.p("x")])).is_err());
    assert!(!f.proj.join("x").exists());
}

#[test]
fn two_callers_racing_for_one_grant_get_it_once() {
    let f = fx();
    for i in 0..40 {
        let id = f.grant("touch", &[], "", None, &[f.p(&format!("t{i}"))]);
        let wins = std::thread::scope(|s| {
            let hs: Vec<_> = (0..4).map(|_| s.spawn(|| run(&[id.clone()], &f.sys, &mut Vec::new()).is_ok())).collect();
            hs.into_iter().map(|h| h.join().unwrap()).filter(|w| *w).count()
        });
        assert_eq!(wins, 1);
    }
}

// ------------------------------------------------------------------ writes

#[test]
fn the_incident_copy_runs_and_lands() {
    let f = fx();
    let shot = f.tool().join("shot.png");
    let r = f.run("cp", &[&f.tool()], "", &[shot.to_string_lossy().into_owned(), f.p("renders/x.png")]).unwrap();
    assert_eq!(r, "copied 1 file to renders/x.png");
    assert_eq!(std::fs::read_to_string(f.proj.join("renders/x.png")).unwrap(), "png");
    // Into a folder, under its own name; a second time it replaces the copy (one link, a plain file).
    f.run("cp", &[&f.tool()], "", &[shot.to_string_lossy().into_owned(), f.p("renders/")]).unwrap();
    f.run("cp", &[&f.tool()], "", &[shot.to_string_lossy().into_owned(), f.p("renders/")]).unwrap();
    assert_eq!(std::fs::read_to_string(f.proj.join("renders/shot.png")).unwrap(), "png");
    // -n leaves what is there.
    std::fs::write(f.proj.join("renders/shot.png"), "mine").unwrap();
    f.run("cp", &[&f.tool()], "n", &[shot.to_string_lossy().into_owned(), f.p("renders/")]).unwrap();
    assert_eq!(std::fs::read_to_string(f.proj.join("renders/shot.png")).unwrap(), "mine");
    // No staging file is left beside it.
    assert!(std::fs::read_dir(f.proj.join("renders")).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().contains("staging")));
}

#[test]
fn staging_names_are_coools_own_not_the_targets() {
    let f = fx();
    // A name of 255 bytes: a staging name built from it would be too long; coool's is fixed-length.
    let long = "n".repeat(251) + ".txt";
    f.run("cp", &[], "", &[f.p("src/a.txt"), f.p(&format!("renders/{long}"))]).unwrap();
    assert_eq!(std::fs::read_to_string(f.proj.join("renders").join(&long)).unwrap(), "a");
    // Nothing but the copy is left; the prefix itself passes the name policy.
    let names: Vec<String> = std::fs::read_dir(f.proj.join("renders")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, [long]);
    assert!(STAGING.starts_with(".coool-staging-") && write_bar(Path::new(STAGING)).is_none());
}

#[test]
fn from_folders_are_exact() {
    let f = fx();
    // A credential folder, the home folder: not folders coool copies from. (Which session's tool results a grant
    // names is the judge's choice, from the chat's own session record: chat/judge/tests.rs.)
    assert!(f.run("cp", &[&f.home.join(".ssh")], "", &[f.home.join(".ssh/id_rsa").to_string_lossy().into_owned(), f.p("renders/")]).is_err());
    assert!(f.run("cp", &[&f.home], "", &[f.home.join(".zshrc").to_string_lossy().into_owned(), f.p("renders/")]).is_err());
    // A source outside every folder named.
    assert!(f.run("cp", &[], "", &[f.base.join("outside/f.txt").to_string_lossy().into_owned(), f.p("renders/")]).is_err());
    // A temp folder works; a folder above the tool results does not (exact folders only).
    f.run("cp", &[&f.base.join("tmp")], "", &[f.base.join("tmp/t.txt").to_string_lossy().into_owned(), f.p("renders/")]).unwrap();
    assert!(f.run("cp", &[&f.tool().parent().unwrap().to_path_buf()], "", &[f.tool().join("shot.png").to_string_lossy().into_owned(), f.p("renders/")]).is_err());
    // A destination outside the project, whatever the folders.
    assert!(f.run("cp", &[&f.base.join("tmp")], "", &[f.p("src/a.txt"), f.base.join("tmp/x.txt").to_string_lossy().into_owned()]).is_err());
}

#[test]
fn the_root_must_be_a_project() {
    let f = fx();
    let go = |root: &Path| {
        let id = issue(&f.sys.grants, &Grant::new(Op::Mkdir, "", None, root, vec![], vec![root.join("zz").to_string_lossy().into_owned()])).unwrap();
        run(&[id], &f.sys, &mut Vec::new())
    };
    assert!(go(&f.home).is_err(), "the home folder");
    assert!(go(&f.base).is_err(), "above it");
    assert!(go(Path::new("/")).is_err());
    assert!(go(&f.home.join(".ssh")).is_err(), "a credential folder");
    assert!(go(&f.proj.join("link_out")).is_err(), "not canonical");
    assert!(go(Path::new("/tmp/x")).is_err(), "not canonical either");
    assert!(go(&f.proj).is_ok());
}

#[test]
fn paths_are_plain_and_never_through_a_link() {
    let f = fx();
    for (op, fl, ops) in [
        ("cp", "", vec![f.p("src/a.txt"), f.p("link_out/new")]),
        ("cp", "", vec![f.p("link_out/id_rsa"), f.p("renders/")]),
        ("cp", "", vec![f.p("src/a.txt"), f.p("link_out")]),
        ("cp", "", vec![f.p("src/../src/a.txt"), f.p("renders/")]),
        ("cp", "", vec!["src/a.txt".into(), f.p("renders/")]),
        ("cp", "R", vec![f.p("withlink"), f.p("renders/")]),
        ("mkdir", "p", vec![f.p("link_out/x")]),
        ("touch", "", vec![f.p("link_out/x")]),
        ("mv", "", vec![f.p("link_out"), f.p("renders/")]),
        ("mv", "", vec![f.p("withlink"), f.p("renders/")]),
    ] {
        assert!(f.run(op, &[], fl, &ops).is_err(), "{op} -{fl} {ops:?}");
    }
    assert!(!f.home.join(".ssh/new").exists() && !f.home.join(".ssh/x").exists());
}

#[test]
fn names_only_the_person_places_are_refused_everywhere() {
    let f = fx();
    for (op, fl, ops) in [
        ("cp", "", vec![f.p("src/a.txt"), f.p(".env")]),
        ("cp", "", vec![f.p("src/a.txt"), f.p(".ENV.local")]),
        ("cp", "", vec![f.p("src/a.txt"), f.p(".envrc")]),
        ("cp", "", vec![f.p(".env"), f.p("renders/")]),
        ("cp", "", vec![f.p("src/a.txt"), f.p("CLAUDE.md")]),
        // KELVIN SIGN: `s\u{212a}ills` folds to `skills` (the agents' folder), as the disk compares names.
        ("mkdir", "p", vec![f.p("s\u{212a}ills/x")]),
        ("cp", "", vec![f.p("src/a.txt"), f.p("lefthoo\u{212a}.yml")]),
        ("cp", "", vec![f.p("src/a.txt"), f.p("renders/CLAUDE.md")]),
        ("cp", "R", vec![f.p("withenv"), f.p("renders/")]),
        ("cp", "R", vec![f.p("withgit"), f.p("renders/")]),
        // mkdir -p through a protected folder it would make.
        ("mkdir", "p", vec![f.p("renders/.git/hooks")]),
        ("mkdir", "p", vec![f.p(".claude/x")]),
        ("mkdir", "p", vec![f.p("renders/CLAUDE.md/x")]),
        ("touch", "", vec![f.p(".envrc")]),
        // Moving a folder that holds .env or .git.
        ("mv", "", vec![f.p("withenv"), f.p("renders/")]),
        ("mv", "", vec![f.p("withgit"), f.p("moved")]),
        ("mv", "", vec![f.p(".env"), f.p("renders/x")]),
    ] {
        assert!(f.run(op, &[], fl, &ops).is_err(), "{op} -{fl} {ops:?}");
    }
    assert!(!f.proj.join("renders/.git").exists() && !f.proj.join(".claude").exists() && f.proj.join("withenv/.env.local").exists());
    // The examples are not secrets.
    f.run("cp", &[], "", &[f.p(".env.example"), f.p("renders/")]).unwrap();
}

#[test]
fn hard_links_are_refused_as_source_and_target() {
    let f = fx();
    // `hl` is the same file as ~/.ssh/id_rsa.
    assert!(f.run("cp", &[], "", &[f.p("hl"), f.p("renders/")]).is_err());
    assert!(f.run("cp", &[], "", &[f.p("src/a.txt"), f.p("hl")]).is_err());
    assert!(f.run("cp", &[], "R", &[f.p("hlsrc"), f.p("renders/")]).is_err());
    assert!(f.run("mv", &[], "", &[f.p("hl"), f.p("renders/")]).is_err());
    assert!(f.run("touch", &[], "", &[f.p("hl")]).is_err());
    assert_eq!(std::fs::read_to_string(f.home.join(".ssh/id_rsa")).unwrap(), "KEY");
}

#[test]
fn every_source_is_checked_before_the_first_write() {
    let f = fx();
    // The second source is refused: the first is not copied or moved either.
    assert!(f.run("cp", &[], "", &[f.p("src/a.txt"), f.p("hl"), f.p("renders/")]).is_err());
    assert!(f.run("cp", &[], "R", &[f.p("src"), f.p("withenv"), f.p("renders/")]).is_err());
    assert!(f.run("mv", &[], "", &[f.p("src/a.txt"), f.p("withgit"), f.p("renders/")]).is_err());
    assert!(f.run("cp", &[], "", &[f.p("src/a.txt"), f.p("src/sub/../a.txt"), f.p("renders/")]).is_err());
    // Two sources landing on one name.
    assert!(f.run("cp", &[], "", &[f.p("src/a.txt"), f.p("withenv/ok.txt"), f.p("withlink/ok.txt"), f.p("renders/")]).is_err());
    assert_eq!(std::fs::read_dir(f.proj.join("renders")).unwrap().count(), 0);
    assert!(f.proj.join("src/a.txt").exists());
    // The entry cap counts the whole command: two folders under it each, over it together.
    for d in ["big1", "big2"] {
        for i in 0..(MAX_ENTRIES / 2 + 10) {
            std::fs::create_dir_all(f.proj.join(d)).unwrap();
            std::fs::write(f.proj.join(format!("{d}/{i}")), "").unwrap();
        }
    }
    f.run("cp", &[], "R", &[f.p("big1"), f.p("renders/")]).unwrap();
    std::fs::remove_dir_all(f.proj.join("renders/big1")).unwrap();
    let e = f.run("cp", &[], "R", &[f.p("big1"), f.p("big2"), f.p("renders/")]).unwrap_err();
    assert!(e.contains("entries"), "{e}");
    assert_eq!(std::fs::read_dir(f.proj.join("renders")).unwrap().count(), 0);
    assert!(f.run("mv", &[], "", &[f.p("big1"), f.p("big2"), f.p("renders/")]).is_err());
    assert!(f.proj.join("big1").is_dir() && f.proj.join("big2").is_dir());
}

#[test]
fn folders_copy_and_move_inside_the_project() {
    let f = fx();
    assert_eq!(f.run("cp", &[], "R", &[f.p("src"), f.p("renders/")]).unwrap(), "copied 3 files in 2 folders to renders/");
    assert_eq!(std::fs::read_to_string(f.proj.join("renders/src/sub/c.txt")).unwrap(), "c");
    // A merge into the copy that exists.
    f.run("cp", &[], "R", &[f.p("src"), f.p("renders/")]).unwrap();
    assert!(f.run("cp", &[], "R", &[f.p("src"), f.p("src/sub/")]).is_err(), "into itself");
    assert!(f.run("cp", &[], "", &[f.p("src"), f.p("renders/")]).is_err(), "a folder without -R");
    f.run("mv", &[], "", &[f.p("renders/src"), f.p("moved")]).unwrap();
    assert!(f.proj.join("moved/sub/c.txt").exists() && !f.proj.join("renders/src").exists());
    assert!(f.run("mv", &[], "", &[f.p("moved"), f.p("moved/sub/")]).is_err(), "into itself");
    f.run("mkdir", &[], "p", &[f.p("a/b/c")]).unwrap();
    assert!(f.run("mkdir", &[], "", &[f.p("a/b/c")]).is_err(), "exists");
    f.run("touch", &[], "", &[f.p("a/b/c/new.txt")]).unwrap();
    assert!(f.proj.join("a/b/c/new.txt").is_file());
    f.run("touch", &[], "c", &[f.p("a/none.txt")]).unwrap();
    assert!(!f.proj.join("a/none.txt").exists());
}

#[test]
fn touch_keeps_the_trailing_slash() {
    let f = fx();
    // `touch new/`: no such folder, nothing made.
    assert!(f.run("touch", &[], "", &[f.p("new/")]).is_err());
    assert!(!f.proj.join("new").exists());
    // `touch file/`: not a folder.
    assert!(f.run("touch", &[], "", &[f.p("src/a.txt/")]).is_err());
    // A folder that exists: fine, with or without it.
    f.run("touch", &[], "", &[f.p("src/")]).unwrap();
    f.run("touch", &[], "", &[f.p("src")]).unwrap();
}

// ------------------------------------------------------------------ reads

#[test]
fn reads_run_inside_the_helper() {
    let f = fx();
    assert_eq!(f.read("cat", "", None, &["src/a.txt", "src/b.txt"]).unwrap(), ("ab".into(), 0));
    assert_eq!(f.read("cat", "n", None, &["lines.txt"]).unwrap().0, "     1\tone\n     2\ttwo words\n     3\tthree\n");
    assert_eq!(f.read("head", "n", Some("1"), &["lines.txt"]).unwrap().0, "one\n");
    assert_eq!(f.read("head", "", None, &["lines.txt"]).unwrap().0, "one\ntwo words\nthree\n");
    assert_eq!(f.read("head", "c", Some("5"), &["lines.txt"]).unwrap().0, "one\nt");
    assert_eq!(f.read("head", "n", Some("1"), &["src/a.txt", "lines.txt"]).unwrap().0, "==> src/a.txt <==\na\n==> lines.txt <==\none\n");
    assert_eq!(f.read("tail", "n", Some("1"), &["lines.txt"]).unwrap().0, "three\n");
    assert_eq!(f.read("tail", "n", Some("+2"), &["lines.txt"]).unwrap().0, "two words\nthree\n");
    assert_eq!(f.read("tail", "c", Some("3"), &["lines.txt"]).unwrap().0, "ee\n");
    assert_eq!(f.read("wc", "", None, &["lines.txt"]).unwrap().0, "       3       4      20 lines.txt\n");
    assert_eq!(f.read("wc", "l", None, &["lines.txt", "src/a.txt"]).unwrap().0, "       3 lines.txt\n       0 src/a.txt\n       3 total\n");
    assert_eq!(f.read("cmp", "", None, &["src/a.txt", "src/a.txt"]).unwrap(), (String::new(), 0));
    assert_eq!(f.read("cmp", "", None, &["src/a.txt", "src/b.txt"]).unwrap(), ("src/a.txt src/b.txt differ: char 1, line 1\n".into(), 1));
    assert_eq!(f.read("cmp", "s", None, &["src/a.txt", "src/b.txt"]).unwrap(), (String::new(), 1));
    assert_eq!(f.read("cmp", "", None, &["src/a.txt", "lines.txt"]).unwrap().1, 1);
}

#[test]
fn reads_refuse_links_secrets_and_special_files() {
    let f = fx();
    let fifo = f.proj.join("pipe");
    let c = CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: a NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    for ops in [&["hl"][..], &["hlsrc/rc"], &["withlink/rc"], &["link_out/id_rsa"], &[".env"], &["withenv/.env.local"], &["src"], &["pipe"], &["missing"], &["src/a.txt", ".env"]] {
        let e = f.read("cat", "", None, ops).unwrap_err();
        assert!(!e.contains("KEY") && !e.contains("SECRET"), "{e}");
    }
    // A FIFO is never waited on, and nothing is printed for a refused command.
    let mut out = Vec::new();
    let id = f.grant("cat", &[], "", None, &[f.p("src/a.txt"), f.p("hl")]);
    assert!(run(&[id], &f.sys, &mut out).is_err());
    assert!(out.is_empty());
    // The examples read fine.
    assert_eq!(f.read("cat", "", None, &[".env.example"]).unwrap().0, "SECRET=");
}

#[test]
fn read_output_is_capped() {
    let f = fx();
    std::fs::write(f.proj.join("big.txt"), vec![b'x'; (MAX_OUT as usize) * 2]).unwrap();
    let (o, _) = f.read("cat", "", None, &["big.txt"]).unwrap();
    assert!(o.len() < MAX_OUT as usize + 100 && o.ends_with("(coool: output cut at 1 MB)\n"), "{}", o.len());
}

// ------------------------------------------------------------------ out-of-scope races, still checked

#[test]
fn a_folder_swapped_for_a_link_after_the_judge_is_refused_at_run_time() {
    let f = fx();
    // The judge allowed `cp src/a.txt renders/new.txt` (renders was a folder); renders is now a link to outside.
    let ctx = crate::chat::judge::Ctx::with(f.proj.to_str().unwrap(), f.home.clone(), None, vec![], Some(PathBuf::from("/usr/bin/true")), f.sys.grants.clone()).unwrap();
    let v = crate::chat::judge::judge(&format!("cd {} && cp src/a.txt renders/new.txt", f.proj.display()), &ctx).unwrap();
    let line = v.command(&ctx).unwrap();
    let id = line.rsplit(' ').next().unwrap().to_string();
    assert!(line.contains("--coool-safe-fs ") && id.len() == 32, "{line}");
    std::fs::remove_dir(f.proj.join("renders")).unwrap();
    symlink(f.base.join("outside"), f.proj.join("renders")).unwrap();
    let e = f.redeem(&id).unwrap_err();
    assert!(e.contains("symlink"), "{e}");
    assert!(!f.base.join("outside/new.txt").exists());
    // The same for a source swapped for a link to a secret, and for mkdir -p.
    std::fs::remove_file(f.proj.join("src/b.txt")).unwrap();
    symlink(f.home.join(".ssh/id_rsa"), f.proj.join("src/b.txt")).unwrap();
    std::fs::remove_file(f.proj.join("renders")).unwrap();
    std::fs::create_dir(f.proj.join("renders")).unwrap();
    assert!(f.run("cp", &[], "", &[f.p("src/b.txt"), f.p("renders/")]).is_err());
    assert!(f.read("cat", "", None, &["src/b.txt"]).is_err());
    std::fs::remove_dir(f.proj.join("renders")).unwrap();
    symlink(f.base.join("outside"), f.proj.join("renders")).unwrap();
    assert!(f.run("mkdir", &[], "p", &[f.p("renders/deep/er")]).is_err());
    assert!(!f.base.join("outside/deep").exists());
}

#[test]
fn a_swap_loop_never_gets_a_write_outside() {
    let f = fx();
    let outside = f.base.join("outside");
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let (proj, out2, stop2) = (f.proj.clone(), outside.clone(), stop.clone());
    // `renders` flips between a real folder and a link to outside as fast as it can (a shell's power, out of scope;
    // still nothing lands outside).
    let racer = std::thread::spawn(move || {
        let (r, tmp_dir, tmp_link) = (proj.join("renders"), proj.join("renders.d"), proj.join("renders.l"));
        let _ = std::fs::create_dir(&tmp_dir);
        let _ = symlink(&out2, &tmp_link);
        let mut flip = false;
        while !stop2.load(Ordering::Relaxed) {
            let other = if flip { &tmp_dir } else { &tmp_link };
            let (a, b) = (std::ffi::CString::new(r.as_os_str().as_bytes()).unwrap(), std::ffi::CString::new(other.as_os_str().as_bytes()).unwrap());
            // SAFETY: two NUL-terminated paths.
            unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) };
            flip = !flip;
        }
    });
    let mut ok = 0;
    for i in 0..300 {
        if f.run("cp", &[], "", &[f.p("src/a.txt"), f.p(&format!("renders/r{i}.txt"))]).is_ok() {
            ok += 1;
        }
        let _ = f.run("mkdir", &[], "p", &[f.p(&format!("renders/m{i}/x"))]);
        let _ = f.run("touch", &[], "", &[f.p(&format!("renders/t{i}"))]);
    }
    stop.store(true, Ordering::Relaxed);
    racer.join().unwrap();
    let leaked: Vec<_> = std::fs::read_dir(&outside).unwrap().map(|e| e.unwrap().file_name()).filter(|n| n != "f.txt").collect();
    assert!(leaked.is_empty(), "written outside: {leaked:?}");
    eprintln!("{ok} of 300 copies landed inside while racing");
}

#[test]
fn shared_predicates() {
    for (n, s) in [(".env", true), (".ENV", true), (".env.local", true), (".envrc", true), (".env-prod", true), (".env.example", false), (".Env.Sample", false), (".env.template", false), ("env", false), ("id_rsa.pub", true), ("server.PEM", true), ("credentials", true), ("notes.txt", false)] {
        assert_eq!(secret_name(OsStr::new(n)), s, "{n}");
    }
    for (p, bad) in [("renders/x.png", false), ("a/.git/x", true), ("a/CLAUDE.md/x", true), ("a/.claude/x", true), ("a/.env.d/x", true), (".husky/x", true), ("a/b", false), ("s\u{212a}ills/x", true), ("a/\u{17f}kills", false), ("a/.gitmodule\u{17f}", true)] {
        assert_eq!(write_bar(Path::new(p)).is_some(), bad, "{p}");
    }
}

#[test]
fn a_second_spelling_of_the_home_folder_is_the_home_folder() {
    let f = fx();
    let go = |root: &Path| {
        let id = issue(&f.sys.grants, &Grant::new(Op::Mkdir, "", None, root, vec![], vec![root.join("zz").to_string_lossy().into_owned()])).unwrap();
        run(&[id], &f.sys, &mut Vec::new())
    };
    // coool's grants' folder (or a folder inside it) is never a project, whatever its path looks like.
    std::fs::create_dir_all(f.sys.grants.join("inner")).unwrap();
    std::fs::set_permissions(&f.sys.grants, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(go(&f.sys.grants).is_err() && go(&f.sys.grants.join("inner")).is_err());
    assert!(!f.sys.grants.join("zz").exists());
    // The Data volume's spelling of the same folders (/System/Volumes/Data/private/tmp/... is /private/tmp/...).
    let alias = |p: &Path| Path::new("/System/Volumes/Data").join(p.strip_prefix("/").unwrap());
    let ah = alias(&f.home);
    if ah.canonicalize().ok().as_deref() != Some(ah.as_path()) || id_of(&ah) != id_of(&f.home) {
        eprintln!("no second spelling of {} on this system: skipped", f.home.display());
        return;
    }
    assert_ne!(ah, f.home);
    assert!(go(&ah).unwrap_err().contains("home folder"));
    assert!(go(&alias(&f.home.join(".ssh"))).unwrap_err().contains("credential"));
    assert!(go(&alias(&f.base)).is_err());
    assert!(!f.home.join("zz").exists() && !f.home.join(".ssh/zz").exists());
    let judge = |root: &Path| crate::chat::judge::Ctx::with(root.to_str().unwrap(), f.home.clone(), None, vec![], None, f.sys.grants.clone());
    assert!(judge(&ah).is_err() && judge(&alias(&f.home.join(".ssh"))).is_err() && judge(&alias(&f.sys.grants)).is_err());
    // The project itself under that spelling is still a project.
    assert!(go(&alias(&f.proj)).is_ok() && judge(&alias(&f.proj)).is_ok());
    // An executable inside the project under the other spelling is no helper.
    let ctx = crate::chat::judge::Ctx::with(f.proj.to_str().unwrap(), f.home.clone(), None, vec![], Some(alias(&f.proj).join("coool")), f.sys.grants.clone()).unwrap();
    assert!(ctx.exe.is_none());
}

#[test]
fn executables_are_never_copied_or_moved() {
    let f = fx();
    std::fs::write(f.proj.join("src/run.sh"), "#!/bin/sh").unwrap();
    for mode in [0o755, 0o744, 0o654, 0o641] {
        std::fs::set_permissions(f.proj.join("src/run.sh"), std::fs::Permissions::from_mode(mode)).unwrap();
        assert!(f.run("cp", &[], "", &[f.p("src/run.sh"), f.p("renders/")]).is_err(), "{mode:o}");
        assert!(f.run("mv", &[], "", &[f.p("src/run.sh"), f.p("renders/x")]).is_err(), "{mode:o}");
        // Inside a folder copied or moved.
        assert!(f.run("cp", &[], "R", &[f.p("src"), f.p("renders/")]).is_err(), "{mode:o}");
        assert!(f.run("mv", &[], "", &[f.p("src"), f.p("renders/")]).is_err(), "{mode:o}");
    }
    assert_eq!(std::fs::read_dir(f.proj.join("renders")).unwrap().count(), 0);
    // Folders' own execute bits don't count; a plain file still copies.
    std::fs::remove_file(f.proj.join("src/run.sh")).unwrap();
    f.run("cp", &[], "R", &[f.p("src"), f.p("renders/")]).unwrap();
    // Reading an executable is fine.
    std::fs::set_permissions(f.proj.join("src/a.txt"), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(f.read("cat", "", None, &["src/a.txt"]).unwrap().0, "a");
}

#[test]
fn a_destination_that_changed_kind_after_the_judge_is_refused() {
    let f = fx();
    // `cp src/a.txt renders/b` with no renders/b: a folder made there meanwhile doesn't take the copy.
    let id = f.grant("cp", &[], "", None, &[f.p("src/a.txt"), f.p("renders/b")]);
    std::fs::create_dir(f.proj.join("renders/b")).unwrap();
    assert!(f.redeem(&id).unwrap_err().contains("became a folder"));
    assert!(!f.proj.join("renders/b/a.txt").exists());
    let id = f.grant("mv", &[], "", None, &[f.p("src/a.txt"), f.p("src/c")]);
    std::fs::create_dir(f.proj.join("src/c")).unwrap();
    assert!(f.redeem(&id).is_err());
    assert!(f.proj.join("src/a.txt").exists());
    // `cp src/a.txt out/` into a folder that is now a file, or gone.
    std::fs::create_dir(f.proj.join("out")).unwrap();
    let id = f.grant("cp", &[], "", None, &[f.p("src/a.txt"), f.p("out")]);
    std::fs::remove_dir(f.proj.join("out")).unwrap();
    std::fs::write(f.proj.join("out"), "mine").unwrap();
    assert!(f.redeem(&id).unwrap_err().contains("no longer a folder"));
    assert_eq!(std::fs::read_to_string(f.proj.join("out")).unwrap(), "mine");
    std::fs::remove_file(f.proj.join("out")).unwrap();
    std::fs::create_dir(f.proj.join("out")).unwrap();
    let id = f.grant("cp", &[], "", None, &[f.p("src/a.txt"), f.p("out")]);
    std::fs::remove_dir(f.proj.join("out")).unwrap();
    assert!(f.redeem(&id).is_err(), "gone");
    assert!(!f.proj.join("out").exists());
    // A cp or mv grant that doesn't say: refused.
    let id = issue(&f.sys.grants, &Grant::new(Op::Cp, "", None, &f.proj, vec![], vec![f.p("src/a.txt"), f.p("renders/")])).unwrap();
    assert!(f.redeem(&id).is_err());
}

#[test]
fn tail_parts() {
    let t = b"1\n2\n3\n";
    assert_eq!(tail_of(t, false, false, 2), b"2\n3\n");
    assert_eq!(tail_of(t, false, false, 9), t);
    assert_eq!(tail_of(t, false, true, 1), t);
    assert_eq!(tail_of(t, false, true, 3), b"3\n");
    assert_eq!(tail_of(t, false, true, 9), b"");
    assert_eq!(tail_of(t, true, true, 5), b"3\n");
    assert_eq!(tail_of(b"a\nb", false, false, 1), b"b");
}
