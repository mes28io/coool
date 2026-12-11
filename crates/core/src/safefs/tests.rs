//! The file helper on real folders under /private/tmp: a fake home with tool results, a project with links out, hard
//! links, protected names and secrets; a folder swapped for a link between the judge's check and the run; a swap loop
//! racing the copies.

use super::*;
use std::os::unix::fs::symlink;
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
    w(&home.join(format!(".claude/projects/{}/{S}/tool-results/shot.png", project_key(&proj))), "png");
    w(&home.join(format!(".claude/projects/-other/{S}/tool-results/o.png")), "png");
    w(&base.join("outside/f.txt"), "outside");
    w(&base.join("tmp/t.txt"), "temp");
    w(&proj.join("src/a.txt"), "a");
    w(&proj.join("src/b.txt"), "b");
    w(&proj.join("src/sub/c.txt"), "c");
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
    let sys = Sys { home: home.clone(), temps: vec![base.join("tmp")] };
    Fx { base, home, proj, sys }
}

impl Fx {
    fn run(&self, op: &str, from: &[&Path], flags: &str, ops: &[String]) -> Result<String, String> {
        let mut a = vec![op.to_string(), "--root".into(), self.proj.to_string_lossy().into_owned()];
        for f in from {
            a.push("--from".into());
            a.push(f.to_string_lossy().into_owned());
        }
        for c in flags.chars() {
            a.push(format!("-{c}"));
        }
        a.push("--".into());
        a.extend(ops.iter().cloned());
        run(&a, &self.sys)
    }
    fn p(&self, rel: &str) -> String {
        format!("{}/{rel}", self.proj.display())
    }
    fn tool(&self) -> PathBuf {
        self.home.join(format!(".claude/projects/{}/{S}/tool-results", project_key(&self.proj)))
    }
}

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
    // No temp file is left beside it.
    assert!(std::fs::read_dir(f.proj.join("renders")).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().contains("coool-copy")));
}

#[test]
fn from_folders_are_exact() {
    let f = fx();
    let other = f.home.join(format!(".claude/projects/-other/{S}/tool-results"));
    // Another project's tool results, a credential folder, the home folder: not folders coool copies from.
    assert!(f.run("cp", &[&other], "", &[other.join("o.png").to_string_lossy().into_owned(), f.p("renders/")]).is_err());
    assert!(f.run("cp", &[&f.home.join(".ssh")], "", &[f.home.join(".ssh/id_rsa").to_string_lossy().into_owned(), f.p("renders/")]).is_err());
    assert!(f.run("cp", &[&f.home], "", &[f.home.join(".zshrc").to_string_lossy().into_owned(), f.p("renders/")]).is_err());
    // A source outside every area named.
    assert!(f.run("cp", &[], "", &[f.base.join("outside/f.txt").to_string_lossy().into_owned(), f.p("renders/")]).is_err());
    // A temp folder works; a subfolder of the tool results as --from does not (exact folders only).
    f.run("cp", &[&f.base.join("tmp")], "", &[f.base.join("tmp/t.txt").to_string_lossy().into_owned(), f.p("renders/")]).unwrap();
    assert!(f.run("cp", &[&f.tool().parent().unwrap().to_path_buf()], "", &[f.tool().join("shot.png").to_string_lossy().into_owned(), f.p("renders/")]).is_err());
    // A destination outside the project, whatever the areas.
    assert!(f.run("cp", &[&f.base.join("tmp")], "", &[f.p("src/a.txt"), f.base.join("tmp/x.txt").to_string_lossy().into_owned()]).is_err());
}

#[test]
fn the_root_must_be_a_project() {
    let f = fx();
    let go = |root: &Path| run(&["mkdir".into(), "--root".into(), root.to_string_lossy().into_owned(), "--".into(), root.join("zz").to_string_lossy().into_owned()], &f.sys);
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
    // Arguments it doesn't take.
    assert!(run(&["cp".into(), "--root".into(), f.proj.to_string_lossy().into_owned(), "-L".into(), "--".into(), f.p("src/a.txt"), f.p("renders/")], &f.sys).is_err());
    assert!(run(&["rm".into(), "--root".into(), f.proj.to_string_lossy().into_owned(), "--".into(), f.p("src/a.txt")], &f.sys).is_err());
    assert!(run(&["mv".into(), "--root".into(), f.proj.to_string_lossy().into_owned(), "--from".into(), "/private/tmp".into(), "--".into(), f.p("src/a.txt"), f.p("x")], &f.sys).is_err());
}

#[test]
fn a_folder_swapped_for_a_link_after_the_judge_is_refused_at_run_time() {
    let f = fx();
    // The judge allowed `cp src/a.txt renders/new.txt` (renders was a folder); renders is now a link to outside.
    let ctx = crate::chat::judge::Ctx::with(f.proj.to_str().unwrap(), f.home.clone(), None, vec![], Some(PathBuf::from("/usr/bin/true"))).unwrap();
    let v = crate::chat::judge::judge(&format!("cd {} && cp src/a.txt renders/new.txt", f.proj.display()), &ctx).unwrap();
    assert!(v.rewritten.contains("--coool-safe-fs cp"), "{}", v.rewritten);
    std::fs::remove_dir(f.proj.join("renders")).unwrap();
    symlink(f.base.join("outside"), f.proj.join("renders")).unwrap();
    let e = f.run("cp", &[], "", &[f.p("src/a.txt"), f.p("renders/new.txt")]).unwrap_err();
    assert!(e.contains("symlink"), "{e}");
    assert!(!f.base.join("outside/new.txt").exists());
    // The same for a source swapped for a link to a secret, and for mkdir -p.
    std::fs::remove_file(f.proj.join("src/b.txt")).unwrap();
    symlink(f.home.join(".ssh/id_rsa"), f.proj.join("src/b.txt")).unwrap();
    std::fs::remove_file(f.proj.join("renders")).unwrap();
    std::fs::create_dir(f.proj.join("renders")).unwrap();
    assert!(f.run("cp", &[], "", &[f.p("src/b.txt"), f.p("renders/")]).is_err());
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
    // `renders` flips between a real folder and a link to outside as fast as it can.
    let racer = std::thread::spawn(move || {
        let (r, tmp_dir, tmp_link) = (proj.join("renders"), proj.join("renders.d"), proj.join("renders.l"));
        let _ = std::fs::create_dir(&tmp_dir);
        let _ = symlink(&out2, &tmp_link);
        let mut flip = false;
        while !stop2.load(Ordering::Relaxed) {
            // Atomic swaps: renders <-> the folder or the link.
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
    assert_eq!(project_keys(Path::new("/private/tmp/a.b")), ["-private-tmp-a-b", "-tmp-a-b"]);
}
