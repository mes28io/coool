use super::*;
use CheckOutcome::*;
use std::{cell::Cell, process::Command, time::SystemTime};

impl<F: Fn(&Path) -> CheckOutcome> Checks for F {
    fn run(&self, dir: &Path, _: &Cancel) -> CheckOutcome {
        self(dir)
    }
}
fn pass(_: &Path) -> CheckOutcome {
    Pass
}
fn never(_: &Path) -> CheckOutcome {
    panic!("unexpected checks")
}

struct Repo(PathBuf, PathBuf);
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Repo {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let temp = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "lander-{}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
            SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir(&temp).unwrap();
        let r = Self(temp.clone(), temp.join("project α"));
        fs::create_dir(&r.1).unwrap();
        r.g(&["init", "--template=", "-b", "main"]);
        r.g(&["config", "user.name", "Tester"]);
        r.g(&["config", "user.email", "test@example.org"]);
        r.commit("seed", "initial");
        r
    }
    fn g(&self, args: &[&str]) -> String {
        git(&self.1, args).unwrap()
    }
    fn write(&self, file: &str, value: &str) {
        fs::write(self.1.join(file), value).unwrap()
    }
    fn commit(&self, file: &str, value: &str) {
        self.write(file, value);
        self.g(&["add", "--", file]);
        self.g(&["commit", "-qm", "test"]);
    }
    fn topic(&self, name: &str, file: &str) {
        self.g(&["switch", "-qc", name, "main"]);
        self.commit(file, name);
        self.g(&["switch", "-q", "main"]);
    }
    fn lander(&self) -> Lander {
        Lander::new(&self.1, &self.0, LandConfig { branch: "main".into(), checks: vec!["test".into()], ..Default::default() }).unwrap()
    }
    fn queue(&self, names: &[&str]) -> Lander {
        let l = self.lander();
        for name in names {
            self.topic(name, name);
            l.submit(name, "summary", "chat", |_| {}).unwrap();
        }
        l
    }
}
fn land(l: &Lander, c: &dyn Checks) -> Status {
    l.land(c, &Cancel::default(), |_| {}).unwrap()
}

#[test]
fn config_and_untrusted_inputs() {
    let r = Repo::new();
    let l = r.lander();
    let config = LandConfig::parse(&r.1, "{}").unwrap();
    assert_eq!(config.branch, "main");
    assert!(LandConfig::parse(&r.1, r#"{"land":{"branch":""}}"#).is_err());
    assert!(LandConfig::parse(&r.1, r#"{"land":{"checks":["test"]}}"#).is_ok());
    for s in ["--help", "HEAD", "@{-1}", "main", "absent", "x\n", "a..b"] {
        assert!(l.submit(s, "a", "c", |_| {}).is_err());
    }
    for checks in [
        vec!["x".to_string(); 11],
        vec!["x".repeat(301)],
        vec!["x\u{200b}".into()],
        vec!["x\t".into()],
        vec![" ".into()],
    ] {
        assert!(LandConfig { branch: "main".into(), checks, ..Default::default() }.validate(&r.1).is_err());
    }
    assert!(LandConfig { branch: "main".into(), checks: vec!["字".repeat(300); 10], ..Default::default() }.validate(&r.1).is_ok());
    assert!(LandConfig::parse(&r.1, &" ".repeat(65537)).is_err());
    assert!(
        matches!(land(&Lander::new(&r.1,&r.0,config).unwrap(),&never).current,Step::Paused{reason} if reason.contains("land.checks"))
    );
}

#[test]
fn pinned_odd_branch_and_dirty_linked_checkout() {
    let r = Repo::new();
    let name = "topic/字;echo$HOME";
    r.topic(name, "feature");
    let other = r.0.join("linked");
    r.g(&["worktree", "add", other.to_str().unwrap(), name]);
    let l = r.lander();
    fs::write(other.join("dirty file"), "mine").unwrap();
    assert!(l.submit(name, "summary", "chat", |_| {}).unwrap_err().to_string().contains("dirty file"));
    fs::remove_file(other.join("dirty file")).unwrap();
    let first = l.submit(name, "summary", "chat", |_| {}).unwrap();
    assert_eq!(l.submit(name, "again", "x", |_| panic!()).unwrap(), first);
    let change = || {
        git(&other, &["commit", "--allow-empty", "-m", "more"]).unwrap();
    };
    change();
    let second = l.submit(name, "updated", "chat", |_| {}).unwrap();
    assert_ne!(first.commit, second.commit);
    change();
    assert_eq!(l.status().unwrap().queue, vec![second.clone()]);
    let tested = std::cell::RefCell::new(String::new());
    land(&l, &|dir: &Path| {
        *tested.borrow_mut() = oid(dir, "HEAD").unwrap();
        Pass
    });
    assert_eq!(r.g(&["rev-parse", "HEAD"]), tested.into_inner());
    assert_eq!(r.g(&["rev-parse", "HEAD^2"]), second.commit);
    assert_eq!(r.g(&["log", "-1", "--format=%an"]), "Tester");
}

#[test]
fn blocked_dirty_and_untracked_reuse_exact_commit() {
    for file in ["seed", "new"] {
        let r = Repo::new();
        r.topic("topic", file);
        let l = r.lander();
        l.submit("topic", "summary", "chat", |_| {}).unwrap();
        let old = l.base().unwrap();
        r.write(file, "mine");
        r.write("unrelated", "keep");
        let Step::Blocked { commit, files, .. } = land(&l, &pass).current else { panic!("not blocked") };
        assert!(files.contains(&file.to_string()), "{files:?}");
        assert_eq!(l.base().unwrap(), old);
        assert_eq!(read(&r.1.join(file)).unwrap(), "mine");
        if file == "seed" {
            r.g(&["restore", "seed"]);
        } else {
            fs::remove_file(r.1.join(file)).unwrap()
        }
        assert!(land(&r.lander(), &never).queue.is_empty());
        assert_eq!(l.base().unwrap(), commit);
        assert_eq!(read(&r.1.join("unrelated")).unwrap(), "keep");
    }
}

#[test]
fn main_moves_and_hooks_stay_off() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new();
    let l = r.queue(&["topic"]);
    let calls = Cell::new(0);
    fs::create_dir_all(l.common.join("hooks")).unwrap();
    let hook = l.common.join("hooks/post-merge");
    fs::write(&hook, "#!/bin/sh\ntouch HOOK\n").unwrap();
    fs::set_permissions(hook, fs::Permissions::from_mode(0o755)).unwrap();
    let status = land(&l, &|dir: &Path| {
        calls.set(calls.get() + 1);
        if calls.get() == 1 {
            r.commit("concurrent", "new")
        } else {
            assert!(dir.join("concurrent").exists())
        }
        Pass
    });
    assert_eq!(calls.get(), 2);
    assert!(status.queue.is_empty());
    assert!(!r.1.join("HOOK").exists());
    assert!(r.1.join("topic").exists());
}

#[test]
fn split_with_real_script() {
    let r = Repo::new();
    let l = r.queue(&["one", "bad", "three", "four"]);
    let status = land(&l, &|dir: &Path| {
        if Command::new("/bin/sh").current_dir(dir).args(["-c", "test ! -e bad"]).status().unwrap().success() {
            Pass
        } else {
            Fail("字".repeat(10000) + "end")
        }
    });
    assert!(r.1.join("one").exists() && r.1.join("three").exists());
    assert!(!r.1.join("bad").exists() && !r.1.join("four").exists());
    assert_eq!(status.queue.len(), 1);
    assert!(
        matches!(&status.results[1],Step::SentBack{entry,reason,..} if entry.branch=="bad" && reason.len()<=8192 && reason.ends_with("end"))
    );
}

#[test]
fn incompatible_pair_is_retested_on_new_main() {
    let r = Repo::new();
    let l = r.queue(&["a", "b"]);
    let tested = std::cell::RefCell::new(vec![]);
    let status = land(&l, &|dir: &Path| {
        if dir.join("a").exists() && dir.join("b").exists() {
            Fail("pair".into())
        } else {
            tested.borrow_mut().push(oid(dir, "HEAD").unwrap());
            Pass
        }
    });
    assert!(r.1.join("a").exists() && !r.1.join("b").exists());
    assert!(tested.borrow().contains(&l.base().unwrap()));
    assert!(matches!(status.results.last(),Some(Step::SentBack{entry,..}) if entry.branch=="b"));
}

#[test]
fn failure_pause_flaky_and_cancel() {
    let r = Repo::new();
    let l = r.queue(&["a"]);
    let old = l.base().unwrap();
    let status = land(&l, &|_: &Path| Fail("red".into()));
    assert!(matches!(status.current,Step::Paused{reason} if reason.contains("main")));
    assert!(status.results.is_empty());
    assert!(matches!(land(&l, &|_: &Path| CouldNotRun("missing".into())).current, Step::Paused { .. }));
    let cancel = Cancel::default();
    l.land(
        &|_: &Path| {
            cancel.cancel();
            Pass
        },
        &cancel,
        |_| {},
    )
    .unwrap();
    assert_eq!(l.base().unwrap(), old);
    let first = Cell::new(true);
    let status = land(&l, &|dir: &Path| {
        if first.replace(false) {
            fs::write(dir.join("junk"), "x").unwrap();
            Fail("once".into())
        } else {
            assert!(!dir.join("junk").exists());
            Pass
        }
    });
    assert!(matches!(status.results.last(), Some(Step::Landed { flaky: true, .. })));
}

#[test]
fn conflicts_are_isolated_without_main_checkout() {
    let r = Repo::new();
    r.topic("a", "seed");
    r.topic("b", "seed");
    r.topic("c", "other");
    r.g(&["switch", "--detach"]);
    let l = r.lander();
    for name in ["a", "b", "c"] {
        l.submit(name, "merge", "chat", |_| {}).unwrap();
    }
    let status = land(&l, &pass);
    assert!(matches!(&status.results[0],Step::SentBack{entry,files,..} if entry.branch=="b" && files==&["seed"]));
    assert_eq!(r.g(&["show", "main:seed"]), "a");
    assert_eq!(r.g(&["show", "main:other"]), "c");
    assert_eq!(read(&r.1.join("seed")).unwrap(), "initial");
}

#[test]
fn killed_lander_and_racing_linked_lander() {
    const KEY: &str = "COOOL_LANDER_TEST_CHILD";
    if let Some(path) = std::env::var_os(KEY) {
        let root = PathBuf::from(path);
        let r = std::mem::ManuallyDrop::new(Repo(root.clone(), root.join("project α")));
        land(&r.lander(), &|_: &Path| {
            File::create_new(root.join("ready")).unwrap();
            std::thread::sleep(std::time::Duration::from_secs(30));
            CouldNotRun("timeout".into())
        });
        return;
    }
    let r = Repo::new();
    let l = r.queue(&["one"]);
    let linked = r.0.join("linked");
    r.g(&["worktree", "add", "--detach", linked.to_str().unwrap()]);
    let other = Lander::new(&linked, &r.0, l.config.clone()).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "lander::tests::killed_lander_and_racing_linked_lander"])
        .env(KEY, &r.0)
        .spawn()
        .unwrap();
    for _ in 0..1000 {
        if r.0.join("ready").exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let busy = other.land(&pass, &Cancel::default(), |_| {});
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(busy.unwrap_err().to_string().contains("already landing"));
    assert!(matches!(l.status().unwrap().current, Step::Checking { .. }));
    assert!(land(&other, &pass).queue.is_empty());
    assert!(!l.scratch.exists());
}

#[test]
fn corrupt_state_and_foreign_scratch_fail_closed() {
    let r = Repo::new();
    let l = r.queue(&["one"]);
    let path = l.scratch.with_extension("json");
    let saved = read(&path).unwrap();
    for s in ["{".into(), "x".repeat(LIMIT + 1)] {
        fs::write(&path, s).unwrap();
        assert!(l.status().is_err());
    }
    fs::write(&path, saved).unwrap();
    fs::write(l.scratch.with_extension("tmp"), "{").unwrap();
    std::os::unix::fs::symlink(&r.1, &l.scratch).unwrap();
    assert!(l.land(&never, &Cancel::default(), |_| {}).is_err());
    assert!(r.1.join("seed").exists());
    fs::remove_file(&l.scratch).unwrap();
    fs::create_dir(&l.scratch).unwrap();
    fs::write(l.scratch.join("owner"), "not mine").unwrap();
    assert!(l.land(&never, &Cancel::default(), |_| {}).is_err());
    assert_eq!(read(&l.scratch.join("owner")).unwrap(), "not mine");
    fs::remove_dir_all(&l.scratch).unwrap();
    assert!(land(&l, &pass).queue.is_empty());
}

#[test]
fn merge_and_detached_rebase_block_main() {
    let r = Repo::new();
    let l = r.queue(&["a"]);
    let old = l.base().unwrap();
    let head = l.common.join("MERGE_HEAD");
    fs::write(&head, format!("{old}\n")).unwrap();
    assert!(matches!(land(&l, &pass).current, Step::Blocked { .. }));
    fs::remove_file(head).unwrap();
    r.g(&["switch", "--detach"]);
    let rebase = l.common.join("rebase-merge");
    fs::create_dir(&rebase).unwrap();
    r.write("seed", "pending");
    assert!(matches!(land(&l, &never).current, Step::Blocked { files, .. } if files == ["seed"]));
    fs::write(rebase.join("head-name"), "refs/heads/main\n").unwrap();
    assert!(matches!(land(&l, &never).current, Step::Blocked { .. }));
    assert_eq!(l.base().unwrap(), old);
}

#[test]
fn ignored_files_also_block() {
    let r = Repo::new();
    let l = r.queue(&["a"]);
    r.write(".gitignore", "a\n");
    r.write("a", "local");
    let status = land(&l, &pass);
    assert_eq!(read(&r.1.join("a")).unwrap(), "local");
    assert!(matches!(status.current, Step::Blocked { .. }));
}

#[test]
fn bounded_retries_when_target_keeps_moving() {
    let r = Repo::new();
    let l = r.queue(&["a"]);
    let n = Cell::new(0);
    let status = land(&l, &|_: &Path| {
        n.set(n.get() + 1);
        assert!(n.get() <= 3);
        r.commit("moving", &n.get().to_string());
        Pass
    });
    assert_eq!(n.get(), 3);
    assert!(matches!(status.current, Step::Paused { .. }));
    assert_eq!(status.queue.len(), 1);
}

#[test]
fn renamed_topic_still_lands_and_does_not_touch_other_staged_work() {
    let r = Repo::new();
    let l = r.queue(&["a"]);
    let commit = l.status().unwrap().queue[0].commit.clone();
    r.g(&["branch", "-m", "a", "renamed"]);
    r.write("seed", "staged");
    r.g(&["add", "seed"]);
    r.write("seed", "unstaged");
    let status = land(&l, &pass);
    assert!(status.queue.is_empty());
    assert_eq!(r.g(&["rev-parse", "HEAD^2"]), commit);
    assert_eq!(r.g(&["show", ":seed"]), "staged");
    assert_eq!(read(&r.1.join("seed")).unwrap(), "unstaged");
}

#[test]
fn restart_after_fast_forward_before_state_save() {
    let r = Repo::new();
    let l = r.queue(&["a"]);
    r.write("a", "in the way");
    let Step::Blocked { commit, .. } = land(&l, &pass).current else { panic!("expected a blocked fast-forward") };
    fs::remove_file(r.1.join("a")).unwrap();
    r.g(&["merge", "--ff-only", &commit]);
    for _ in 0..2 {
        let status = land(&r.lander(), &never);
        assert!(status.queue.is_empty());
        assert_eq!(status.results.len(), 1);
        assert!(matches!(&status.results[0],Step::Landed{commit:id,..} if id==&commit));
    }
}

#[test]
fn blocked_commit_is_rechecked_if_checks_change() {
    let r = Repo::new();
    let mut l = r.queue(&["a"]);
    r.write("a", "local");
    let old = l.base().unwrap();
    assert!(matches!(land(&l, &pass).current, Step::Blocked { .. }));
    fs::remove_file(r.1.join("a")).unwrap();
    l.config.checks.push("another check".into());
    let status = land(&l, &|_: &Path| CouldNotRun("missing".into()));
    assert!(matches!(status.current, Step::Paused { .. }));
    assert_eq!(l.base().unwrap(), old);
    assert_eq!(status.queue.len(), 1);
}

#[test]
fn submit_during_check() {
    let r = Repo::new();
    let l = r.queue(&["a"]);
    r.topic("b", "b");
    let status = land(&l, &|_: &Path| {
        std::thread::scope(|s| {
            s.spawn(|| {
                l.submit("b", "b", "chat", |_| {
                    assert!(matches!(l.status().unwrap().current, Step::Checking { .. }));
                })
                .unwrap();
            })
            .join()
            .unwrap();
        });
        Pass
    });
    assert_eq!(status.queue.len(), 1);
    assert_eq!(status.queue[0].branch, "b");
    assert!(r.1.join("a").exists() && !r.1.join("b").exists());
}

#[test]
fn replace_during_check() {
    let r = Repo::new();
    let l = r.queue(&["a"]);
    let old = l.base().unwrap();
    r.topic("b", "b");
    r.g(&["branch", "-f", "a", "b"]);
    let status = land(&l, &|_: &Path| {
        std::thread::scope(|s| s.spawn(|| l.submit("a", "new", "chat", |_| {}).unwrap()).join().unwrap());
        Pass
    });
    assert_eq!(status.queue[0].commit, r.g(&["rev-parse", "b"]));
    assert!(status.results.is_empty());
    assert_eq!(l.base().unwrap(), old);
}

#[test]
fn parallel_submissions() {
    let r = Repo::new();
    let l = r.lander();
    r.topic("topic", "file");
    for i in 0..20 {
        r.g(&["branch", &format!("b{i}"), "topic"]);
    }
    let start = std::sync::Barrier::new(20);
    std::thread::scope(|s| {
        for i in 0..20 {
            let start = &start;
            let l = &l;
            s.spawn(move || {
                start.wait();
                l.submit(&format!("b{i}"), "summary", "chat", |_| {}).unwrap();
            });
        }
    });
    assert_eq!(l.status().unwrap().queue.len(), 20);
}

#[test]
fn forged_journal_is_ignored() {
    let r = Repo::new();
    let l = r.queue(&["a"]);
    let entry = l.status().unwrap().queue.remove(0);
    let base = l.base().unwrap();
    r.g(&["update-ref", "refs/coool/lander/tested", &entry.commit]);
    let forged = serde_json::json!({"branch":"main","status":l.status().unwrap(),
        "pending":{"entries":[entry],"commit":entry.commit,"base":base,"checks":["test"],"flaky":false}});
    r.write(".git/coool-land.json", &forged.to_string());
    let status = land(&l, &|_: &Path| CouldNotRun("missing".into()));
    assert_eq!(l.base().unwrap(), base);
    assert!(matches!(status.current, Step::Paused{reason} if reason.contains("try again")));
    assert!(!l.common.join("coool-land.lock").exists());
}

#[test]
fn filtered_tree_pauses_before_checks() {
    let r = Repo::new();
    r.commit(".gitattributes", "seed filter=lfs\n");
    let l = r.queue(&["a"]);
    assert!(matches!(land(&l,&never).current,Step::Paused{reason} if reason.contains("seed")));
}

#[test]
fn checkout_filter_blocks_without_running_driver() {
    let r = Repo::new();
    let l = r.queue(&["a"]);
    let base = l.base().unwrap();
    r.g(&["config", "filter.custom.smudge", "touch RAN && cat"]);
    r.write(".gitattributes", "a filter=custom\n");
    let Step::Blocked { reason, files, commit } = land(&l, &pass).current else { panic!("expected filter block") };
    assert_eq!(files, ["a"]);
    assert!(reason.contains(&format!("git merge --ff-only {commit}")));
    assert_eq!(l.base().unwrap(), base);
    assert!(!r.1.join("RAN").exists() && !r.1.join("a").exists());
}

#[test]
fn remove_during_check() {
    let r = Repo::new();
    let l = r.queue(&["a"]);
    let base = l.base().unwrap();
    let status = land(&l, &|_: &Path| {
        std::thread::scope(|s| {
            s.spawn(|| {
                assert!(l.remove("a").unwrap());
                assert!(!l.remove("a").unwrap());
            })
            .join()
            .unwrap()
        });
        Pass
    });
    assert_eq!(l.base().unwrap(), base);
    assert!(status.queue.is_empty() && status.results.is_empty());
}

#[test]
fn result_times_survive_restart() {
    let r = Repo::new();
    let l = r.queue(&["a", "b"]);
    let now = || SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_millis() as u64;
    let start = now();
    land(&l, &|dir: &Path| if dir.join("b").exists() { Fail("failed".into()) } else { Pass });
    let status = r.lander().status().unwrap();
    assert!(
        matches!(status.results.as_slice(),[Step::Landed{at_ms:a,..},Step::SentBack{at_ms:b,..}] if start<=*a && a<=b && *b<=now())
    );
}

#[test]
fn status_does_not_run_clean_filters() {
    let r = Repo::new();
    r.topic("topic", "file");
    r.g(&["switch", "topic"]);
    r.write(".gitattributes", "file filter=custom\n");
    r.g(&["config", "filter.custom.clean", "touch RAN && cat"]);
    r.write("file", "other");
    assert!(r.lander().submit("topic", "summary", "chat", |_| {}).is_err());
    assert!(!r.1.join("RAN").exists());
}

#[test]
fn blocked_reason_survives_submission_and_removal_clears_journal() {
    let r = Repo::new();
    let l = r.queue(&["a"]);
    r.topic("b", "b");
    r.write("a", "local");
    let blocked = land(&l, &pass).current;
    assert!(matches!(&blocked,Step::Blocked{reason,..} if reason.contains("try again")));
    l.submit("b", "b", "chat", |_| {}).unwrap();
    assert_eq!(l.status().unwrap().current, blocked);
    assert!(l.remove("a").unwrap());
    assert!(l.snapshot().unwrap().pending.is_none());
    assert!(land(&l, &pass).queue.is_empty());
    assert_eq!(read(&r.1.join("a")).unwrap(), "local");
    assert!(r.1.join("b").exists());
}

#[test]
fn another_target_starts_a_new_queue() {
    let r = Repo::new();
    let l = r.queue(&["a", "b"]);
    r.g(&["branch", "release"]);
    let to = Lander::new(&r.1, &r.0, LandConfig { branch: "release".into(), checks: l.config.checks.clone(), ..Default::default() }).unwrap();
    assert!(l.status().unwrap().queue.len() == 2 && to.status().unwrap().queue.is_empty());
    let told = std::cell::RefCell::new(vec![]);
    let s = to.land(&never, &Cancel::default(), |s| if let Step::SentBack { entry, .. } = s { told.borrow_mut().push(entry.branch.clone()) }).unwrap();
    assert_eq!(told.into_inner(), ["a", "b"], "each chat is told");
    assert!(s.queue.is_empty() && s.results.len() == 2, "nothing handed in for main goes to release");
    assert!(
        s.results.iter().all(|x| matches!(x,Step::SentBack{reason,..} if reason.contains("release instead of main")))
    );
    assert!(to.submit_at("a", Some(&"0".repeat(40)), "summary", "chat", |_| {}).is_err(), "not the commit that was looked at");
    to.submit("a", "summary", "chat", |_| {}).unwrap();
    assert!(l.pause("late").is_err() && to.status().unwrap().queue.len() == 1, "a landing for main leaves release's queue alone");
    assert!(matches!(land(&to, &pass).results.last(), Some(Step::Landed { .. })));
    assert_eq!(r.g(&["log", "--format=%s", "-1", "main"]), "test", "main stays where it was");
}

#[test]
fn a_changed_approval_is_tested_again_and_never_lands_on_the_old_one() {
    struct Gone;
    impl Checks for Gone {
        fn run(&self, _: &Path, _: &Cancel) -> CheckOutcome {
            Pass
        }
        fn still_approved(&self) -> bool {
            false
        }
    }
    let r = Repo::new();
    let l = r.queue(&["a"]);
    let main = r.g(&["rev-parse", "main"]);
    assert!(matches!(land(&l, &Gone).current, Step::Paused { .. }));
    assert_eq!(r.g(&["rev-parse", "main"]), main);
    // Same checks, another setup: what was tested before says nothing.
    let mut c = l.config.clone();
    c.key = "other setup".into();
    let runs = Cell::new(0);
    let s = land(&Lander::new(&r.1, &r.0, c).unwrap(), &|_: &Path| {
        runs.set(runs.get() + 1);
        Pass
    });
    assert!(s.queue.is_empty() && runs.get() == 1);
}
