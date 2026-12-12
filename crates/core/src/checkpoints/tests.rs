//! Checkpoints and rewind against temporary repositories made here (never this repository, never a real folder).

use super::rewind::*;
use super::*;
use std::collections::HashSet;

struct Repo0 {
    dir: PathBuf,
    trash: PathBuf,
}

impl Repo0 {
    fn new(name: &str) -> Repo0 {
        let base = std::env::temp_dir().join(format!("coool-checkpoints-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir = base.join("work");
        let trash = base.join("trash");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&trash).unwrap();
        let r = Repo0 { dir: dir.canonicalize().unwrap(), trash };
        r.git(&["init", "-q", "-b", "main"]);
        r.git(&["config", "user.name", "t"]);
        r.git(&["config", "user.email", "t@t"]);
        r.git(&["config", "commit.gpgsign", "false"]);
        r
    }
    fn git(&self, args: &[&str]) -> String {
        let o = Command::new("git").arg("-C").arg(&self.dir).args(args).output().unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).into_owned()
    }
    fn put(&self, rel: &str, s: &str) {
        let p = self.dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    }
    fn read(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.join(rel)).ok()
    }
    fn snap(&self, key: &str, kind: Kind, ts: u64) -> Snap {
        snapshot(&self.dir, key, kind, ts, &Limits::default(), true).expect("snapshot").0
    }
    /// What the person's repository looks like to them.
    fn state(&self) -> (String, String, String, String, Vec<u8>) {
        let idx = std::fs::read(self.dir.join(".git/index")).unwrap_or_default();
        (self.git(&["status", "--porcelain", "--untracked-files=all"]), self.git(&["log", "--oneline"]), self.git(&["branch", "-a"]), self.git(&["stash", "list"]), idx)
    }
    fn trash_fn(&self) -> impl Fn(&Path) -> anyhow::Result<()> + '_ {
        move |p: &Path| {
            let name = format!("{}-{}", crate::changes::now_ms(), p.file_name().unwrap().to_string_lossy());
            std::fs::rename(p, self.trash.join(name))?;
            Ok(())
        }
    }
}

impl Drop for Repo0 {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.dir.parent().unwrap());
    }
}

/// [`restore`] with nothing told along the way.
fn rs(repo: &super::Repo, root: &Path, then: &str, now: &str, files: &[PlanFile], tr: crate::changes::Trash) -> Restored {
    restore(repo, root, then, now, files, &mut |_, _| Ok(()), tr)
}

/// The record a rewind leaves: its paths and what it did to each.
fn recorded(files: &[PlanFile], done: &Restored) -> Vec<crate::changes::RewoundPath> {
    let mut v = to_record(files);
    for p in &mut v {
        p.done = done.outcome.iter().find(|o| o.0 == p.path).map(|o| o.1.to_string());
    }
    v
}

/// [`undo`] of such a record (outcomes when any path has one).
fn ud(repo: &super::Repo, root: &Path, before: &str, target: &str, paths: Option<&[crate::changes::RewoundPath]>, tr: crate::changes::Trash) -> Restored {
    let outcomes = paths.is_some_and(|p| p.iter().any(|x| x.done.is_some()));
    undo(repo, root, before, target, paths, outcomes, &mut |_, _| Ok(()), tr).expect("undo")
}

/// Turns at these times, prompts unknown.
fn at(v: &[u64]) -> Vec<TurnAt> {
    v.iter().map(|&t| TurnAt::from(t)).collect()
}

fn snap(ts: u64, kind: Kind) -> Snap {
    Snap { ts, kind, commit: format!("c{ts}"), tree: format!("t{ts}"), head: "-".into(), refname: ref_name("claude:x", ts, kind), prompt: None }
}

#[test]
fn ref_names_round_trip_and_stay_valid() {
    let r = ref_name("claude:3f0c-aa", 1_765_000_000_000, Kind::Start);
    assert_eq!(r, "refs/coool/checkpoints/claude-3f0c-aa/1765000000000-start");
    assert_eq!(parse_ref(&r), Some(("claude-3f0c-aa".into(), 1_765_000_000_000, Kind::Start)));
    assert_eq!(key_component("codex:../x y.lock"), "codex-___x_y.lock_");
    assert_eq!(key_component(".hidden"), "_.hidden");
    assert_eq!(parse_ref("refs/heads/main"), None);
}

#[test]
fn pruning_keeps_the_last_turns() {
    let mut v = Vec::new();
    for i in 0..5u64 {
        v.push(snap(i * 10, Kind::Start));
        v.push(snap(i * 10 + 5, Kind::End));
    }
    v.push(snap(33, Kind::Rewind));
    assert!(to_prune(&v, 5).is_empty());
    let d = to_prune(&v, 2);
    // Turns at 0, 10, 20 go (and their ends); the rewind at 33 and turns 30, 40 stay.
    assert_eq!(d.len(), 6);
    assert!(d.iter().all(|r| parse_ref(r).unwrap().1 < 30));
}

#[test]
fn turns_find_their_snapshots() {
    // Prompts at 100, 200, 300 (the transcript's times); the app saw each a moment before.
    let v = vec![snap(98, Kind::Start), snap(150, Kind::End), snap(199, Kind::Start), snap(260, Kind::End), snap(270, Kind::Rewind)];
    let m = match_turns(&at(&[100, 200, 300]), &v);
    assert_eq!(m[0].start.as_ref().unwrap().ts, 98);
    assert_eq!(m[0].end.as_ref().unwrap().ts, 150);
    assert_eq!(m[1].start.as_ref().unwrap().ts, 199);
    assert_eq!(m[1].end.as_ref().unwrap().ts, 260);
    // No start snapshot for the third: unknown (the second's end is no stand-in); no end yet.
    assert!(m[2].start.is_none() && !m[2].late);
    assert!(m[2].end.is_none());
    let (t, later) = target_for(&at(&[100, 200, 300]), &v, 2).unwrap();
    assert_eq!(t.ts, 199);
    assert_eq!(later.iter().map(|s| s.ts).collect::<Vec<_>>(), vec![260, 270]);
}

#[test]
fn the_rule_for_each_path() {
    let later: HashSet<String> = ["made.txt".to_string(), "sub".to_string()].into();
    let d = |s: char, p: &str| Delta { status: s, path: p.into() };
    let f = Some("100644");
    assert_eq!(decide(&d('M', "a.txt"), &later, f, f, true, None), Act::Write);
    assert_eq!(decide(&d('D', "a.txt"), &later, f, None, false, None), Act::Write);
    assert!(matches!(decide(&d('D', "a.txt"), &later, f, None, true, None), Act::Leave(_)), "there but ignored now");
    assert_eq!(decide(&d('A', "made.txt"), &later, None, f, true, Some(false)), Act::Delete, "provably not there then");
    assert!(matches!(decide(&d('A', "made.txt"), &later, None, f, true, Some(true)), Act::Leave(_)), "ignored or too large then");
    assert!(matches!(decide(&d('A', "made.txt"), &later, None, f, true, None), Act::Leave(_)), "an older checkpoint can't tell");
    assert!(matches!(decide(&d('A', "mine.txt"), &later, None, f, true, Some(false)), Act::Leave(_)), "made after the last checkpoint");
    assert!(matches!(decide(&d('M', "link"), &later, Some("120000"), f, true, None), Act::Leave(_)));
    assert!(matches!(decide(&d('A', "link"), &later, None, Some("120000"), true, Some(false)), Act::Leave(_)), "a link made since");
    assert!(matches!(decide(&d('A', "sub"), &later, None, Some("160000"), true, Some(false)), Act::Leave(_)), "a submodule added since");
    assert!(matches!(decide(&d('T', "a.txt"), &later, f, Some("120000"), true, None), Act::Leave(_)));
    assert!(matches!(decide(&d('?', "made.txt"), &later, None, f, true, Some(false)), Act::Leave(_)), "a name that isn't UTF-8");
}

/// A snapshot records tracked changes and untracked files (not ignored ones, not big ones) and leaves the person's
/// index, HEAD, branches, stash, log and files exactly as they were.
#[test]
fn snapshots_never_touch_the_persons_repository() {
    let r = Repo0::new("touch");
    r.put("a.txt", "one\n");
    r.put(".gitignore", "secret.env\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "first"]);
    r.put("a.txt", "one\ntwo\n");
    r.put("staged.txt", "staged\n");
    r.git(&["add", "staged.txt"]);
    r.put("new.txt", "untracked\n");
    r.put("secret.env", "KEY=1\n");
    std::fs::write(r.dir.join("big.bin"), vec![b'x'; 6 * 1024 * 1024]).unwrap();
    let before = r.state();
    let s = r.snap("claude:s1", Kind::Start, 1000);
    assert_eq!(r.state(), before, "nothing the person sees changed");
    let files = r.git(&["ls-tree", "-r", "--name-only", &s.tree]);
    let names: Vec<&str> = files.lines().collect();
    assert!(names.contains(&"a.txt") && names.contains(&"new.txt") && names.contains(&"staged.txt"));
    assert!(!names.contains(&"secret.env"), "ignored files stay out");
    assert!(!names.contains(&"big.bin"), "untracked files over 5 MB stay out");
    assert_eq!(r.git(&["show", &format!("{}:a.txt", s.tree)]), "one\ntwo\n", "the working tree, not the index");
    // Hidden: not a branch, not in plain log.
    assert!(!r.git(&["branch", "-a"]).contains("coool"));
    assert!(!r.git(&["log", "--oneline"]).contains("checkpoint"));
    assert_eq!(r.git(&["for-each-ref", "--format=%(refname)", PREFIX]).trim(), "refs/coool/checkpoints/claude-s1/0000000001000-start");
    // Nothing changed: the same commit again.
    let (s2, reused) = snapshot(&r.dir, "claude:s1", Kind::End, 2000, &Limits::default(), true).unwrap();
    assert!(reused && s2.commit == s.commit);
    r.put("a.txt", "three\n");
    let (s3, reused) = snapshot(&r.dir, "claude:s1", Kind::Start, 3000, &Limits::default(), true).unwrap();
    assert!(!reused && s3.tree != s.tree);
    assert_eq!(list(&r.dir, "claude:s1").len(), 3);
    assert_eq!(prune(&r.dir, "claude:s1", 1), 2);
    assert_eq!(list(&r.dir, "claude:s1").len(), 1);
    // Chats whose transcripts are gone lose their refs; others keep them.
    r.snap("codex:gone", Kind::Start, 10);
    assert_eq!(prune_gone(&r.dir, &|c| c != "codex-gone", 1_000_000, 1000), 1);
    assert_eq!(list(&r.dir, "codex:gone").len(), 0);
    assert_eq!(list(&r.dir, "claude:s1").len(), 1);
    let after = r.state();
    assert_eq!(after.1, before.1);
    assert_eq!(after.3, before.3);
}

#[test]
fn snapshots_skip_what_they_must() {
    let base = std::env::temp_dir().join(format!("coool-checkpoints-norepo-{}", std::process::id()));
    std::fs::create_dir_all(&base).unwrap();
    assert_eq!(snapshot(&base, "claude:x", Kind::Start, 1, &Limits::default(), true).unwrap_err(), Skip::NotRepo);
    let _ = std::fs::remove_dir_all(&base);
    if let Some(h) = dirs::home_dir() {
        assert_eq!(snapshot(&h, "claude:x", Kind::Start, 1, &Limits::default(), true).unwrap_err(), Skip::Home);
    }
    let r = Repo0::new("bounds");
    for i in 0..5 {
        r.put(&format!("f{i}.txt"), "x\n");
    }
    let lim = Limits { max_files: 3, ..Limits::default() };
    assert_eq!(snapshot(&r.dir, "claude:x", Kind::Start, 1, &lim, true).unwrap_err(), Skip::TooMany(5));
    let lim = Limits { deadline: Duration::from_millis(0), ..Limits::default() };
    assert_eq!(snapshot(&r.dir, "claude:x", Kind::Start, 1, &lim, true).unwrap_err(), Skip::TooSlow);
    assert!(list(&r.dir, "claude:x").is_empty());
}

/// Turn 1 changes files by edits and by commands; the person then makes a file of their own. Rewinding to before
/// turn 1 puts the edited and command-changed files back, recreates the deleted one, moves the turn's new file to the
/// Trash, and leaves ignored files and the person's later file alone. Undo rewind brings it all back.
#[test]
fn rewind_restores_file_by_file_and_undo_brings_it_back() {
    let r = Repo0::new("rewind");
    r.put("a.txt", "a1\n");
    r.put("b.txt", "b1\n");
    r.put("gone.txt", "keep me\n");
    r.put("sub/run.sh", "#!/bin/sh\necho 1\n");
    r.put(".gitignore", "*.log\n");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(r.dir.join("sub/run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    r.put("untracked-before.txt", "mine\n");
    let key = "claude:rw";
    let s1 = r.snap(key, Kind::Start, 1000);
    // Turn 1: an edit, a `sed -i`, an `rm`, a new file, an ignored log, a chmod.
    r.put("a.txt", "a2\n");
    r.put("b.txt", "b2 by sed\n");
    std::fs::remove_file(r.dir.join("gone.txt")).unwrap();
    r.put("made.txt", "new\n");
    r.put("build.log", "noise\n");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(r.dir.join("sub/run.sh"), std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    let e1 = r.snap(key, Kind::End, 2000);
    // The person, after the turn: a file of their own.
    r.put("later-mine.txt", "after\n");
    let head = r.git(&["rev-parse", "HEAD"]);
    let repo = repo_of(&r.dir).unwrap();
    let now = r.snap(key, Kind::Rewind, 3000);
    let snaps = list(&r.dir, key);
    let (target, later) = target_for(&at(&[1000]), &snaps, 1).unwrap();
    assert_eq!(target.commit, s1.commit);
    let later_trees: Vec<&str> = later.iter().filter(|s| s.kind != Kind::Rewind).map(|s| s.tree.as_str()).collect();
    let pairs = outside_pairs(&at(&[1000]), &snaps, target.ts, &now.tree);
    let pairs: Vec<(&str, &str)> = pairs.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let files = plan(&repo, &target.commit, &now.tree, &later_trees, &pairs).unwrap();
    let act = |rel: &str| files.iter().find(|f| f.rel == rel).map(|f| f.action).unwrap_or("absent");
    assert_eq!(act("a.txt"), "restore");
    assert_eq!(act("b.txt"), "restore");
    assert_eq!(act("gone.txt"), "recreate");
    assert_eq!(act("made.txt"), "delete");
    assert_eq!(act("sub/run.sh"), "restore");
    assert_eq!(act("later-mine.txt"), "leave");
    assert_eq!(act("build.log"), "absent", "ignored files are never in a plan");
    assert_eq!(act("untracked-before.txt"), "absent");
    let later_mine = files.iter().find(|f| f.rel == "later-mine.txt").unwrap();
    assert!(later_mine.outside, "made outside the chat's turns");
    let a = files.iter().find(|f| f.rel == "a.txt").unwrap();
    assert_eq!((a.added, a.removed), (1, 1));
    let tr = r.trash_fn();
    let done = rs(&repo, &r.dir, &target.tree, &now.tree, &files, &tr);
    assert!(done.refused.is_empty(), "{:?}", done.refused);
    assert_eq!(r.read("a.txt").as_deref(), Some("a1\n"));
    assert_eq!(r.read("b.txt").as_deref(), Some("b1\n"));
    assert_eq!(r.read("gone.txt").as_deref(), Some("keep me\n"));
    assert_eq!(r.read("made.txt"), None);
    assert_eq!(done.trashed, vec!["made.txt".to_string()]);
    assert_eq!(r.read("build.log").as_deref(), Some("noise\n"), "ignored: untouched");
    assert_eq!(r.read("later-mine.txt").as_deref(), Some("after\n"));
    assert_eq!(r.read("untracked-before.txt").as_deref(), Some("mine\n"));
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(r.dir.join("sub/run.sh")).unwrap().permissions().mode() & 0o111, 0o111, "its exec bit back");
    }
    assert_eq!(r.git(&["rev-parse", "HEAD"]), head, "HEAD never moves");
    // Undo rewind: the paths it changed, back to the snapshot taken right before it; what it recreated goes again.
    let d = ud(&repo, &r.dir, &now.tree, &target.tree, Some(&recorded(&files, &done)), &tr);
    assert!(d.refused.is_empty() && d.failed.is_empty(), "{d:?}");
    assert_eq!(d.trashed, vec!["gone.txt".to_string()]);
    assert_eq!(r.read("a.txt").as_deref(), Some("a2\n"));
    assert_eq!(r.read("b.txt").as_deref(), Some("b2 by sed\n"));
    assert_eq!(r.read("made.txt").as_deref(), Some("new\n"));
    assert_eq!(r.read("gone.txt"), None);
    assert_eq!(r.read("later-mine.txt").as_deref(), Some("after\n"));
    let _ = e1;
}

/// A chat folder inside a repository: only its own files are in a plan, and only they are written.
#[test]
fn a_subfolder_chat_touches_only_its_folder() {
    let r = Repo0::new("sub");
    r.put("app/x.txt", "x1\n");
    r.put("other/y.txt", "y1\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    let app = r.dir.join("app");
    let s = snapshot(&app, "claude:sub", Kind::Start, 1, &Limits::default(), true).unwrap().0;
    r.put("app/x.txt", "x2\n");
    r.put("other/y.txt", "y2\n");
    let now = snapshot(&app, "claude:sub", Kind::Rewind, 2, &Limits::default(), true).unwrap().0;
    let repo = repo_of(&app).unwrap();
    assert_eq!(repo.rel, "app");
    let files = plan(&repo, &s.commit, &now.tree, &[], &[]).unwrap();
    assert_eq!(files.iter().map(|f| (f.rel.as_str(), f.action)).collect::<Vec<_>>(), vec![("x.txt", "restore")]);
    let tr = r.trash_fn();
    rs(&repo, &app, &s.tree, &now.tree, &files, &tr);
    assert_eq!(r.read("app/x.txt").as_deref(), Some("x1\n"));
    assert_eq!(r.read("other/y.txt").as_deref(), Some("y2\n"));
}

/// The cut: the prompt nearest the time asked, and the last assistant message on its own branch (a turn rewound
/// before is skipped through `parentUuid`).
#[test]
fn claude_cut_follows_the_conversation_chain() {
    let l = |uuid: &str, parent: Option<&str>, ty: &str, ts: &str, content: serde_json::Value| serde_json::json!({"uuid": uuid, "parentUuid": parent, "type": ty, "timestamp": ts, "message": {"content": content}}).to_string();
    let t = [
        l("u1", None, "user", "2026-12-10T10:00:00Z", "first".into()),
        l("a1", Some("u1"), "assistant", "2026-12-10T10:00:05Z", serde_json::json!([{"type":"text","text":"ok"}])),
        l("u2", Some("a1"), "user", "2026-12-10T10:01:00Z", "second".into()),
        l("a2", Some("u2"), "assistant", "2026-12-10T10:01:05Z", serde_json::json!([{"type":"tool_use","id":"t","name":"Bash","input":{}}])),
        l("r2", Some("a2"), "user", "2026-12-10T10:01:06Z", serde_json::json!([{"type":"tool_result","tool_use_id":"t","content":"x"}])),
        l("a2b", Some("r2"), "assistant", "2026-12-10T10:01:07Z", serde_json::json!([{"type":"text","text":"done"}])),
        // Rewound to before "second", then a new second turn on the first's branch.
        l("u2x", Some("a1"), "user", "2026-12-10T10:05:00Z", "second, again".into()),
        l("a2x", Some("u2x"), "assistant", "2026-12-10T10:05:05Z", serde_json::json!([{"type":"text","text":"ok again"}])),
        l("s", Some("a2x"), "system", "2026-12-10T10:05:06Z", serde_json::Value::Null),
        l("u3", Some("s"), "user", "2026-12-10T10:06:00Z", "third".into()),
    ]
    .join("\n");
    let ms = |s: &str| crate::util::parse_rfc3339_ms(s).unwrap();
    let c = claude_cut(t.as_bytes(), ms("2026-12-10T10:06:00.300Z")).unwrap();
    assert_eq!((c.prompt.as_str(), c.keep.as_deref()), ("u3", Some("a2x")), "through the system line");
    let c = claude_cut(t.as_bytes(), ms("2026-12-10T10:05:00Z")).unwrap();
    assert_eq!(c.keep.as_deref(), Some("a1"));
    let c = claude_cut(t.as_bytes(), ms("2026-12-10T10:00:01Z")).unwrap();
    assert_eq!((c.prompt.as_str(), c.keep), ("u1", None), "the first turn has nothing before it");
    assert!(claude_cut(t.as_bytes(), ms("2026-12-10T12:00:00Z")).is_none(), "no prompt near that time");
}

/// CHAT_SPEC "Rewind": the Codex turn a prompt started, from a paginated rollout (its `UserMessage` items) and from an
/// older one (`user_message` events inside `task_started` turns); steering notes are not prompts.
#[test]
fn codex_cut_finds_the_prompts_turn() {
    use serde_json::json;
    let ms = |s: &str| crate::util::parse_rfc3339_ms(s).unwrap();
    let meta = |mode: Option<&str>| {
        let mut p = json!({"id": "t", "cwd": "/w"});
        if let Some(m) = mode {
            p["history_mode"] = json!(m);
        }
        json!({"timestamp": "2026-12-10T10:00:00Z", "type": "session_meta", "payload": p}).to_string()
    };
    let item = |ts: &str, turn: &str, text: &str| json!({"timestamp": ts, "type": "event_msg", "payload": {"type": "item_completed", "thread_id": "t", "turn_id": turn, "item": {"type": "UserMessage", "id": "u", "content": [{"type": "text", "text": text}]}}}).to_string();
    let t = [
        meta(Some("paginated")),
        item("2026-12-10T10:00:01Z", "turn-1", "first"),
        item("2026-12-10T10:02:00Z", "turn-2", "second"),
        // A steer 20 s into turn 2, nearer the asked time than its prompt: not a prompt.
        item("2026-12-10T10:02:20Z", "turn-2", "and also"),
        item("2026-12-10T10:05:00Z", "turn-3", "third"),
    ]
    .join("\n");
    let c = codex_cut(t.as_bytes(), ms("2026-12-10T10:02:25Z")).unwrap();
    assert_eq!((c.turn.as_deref(), c.ts, c.paginated), (Some("turn-2"), ms("2026-12-10T10:02:00Z"), true));
    assert_eq!(codex_cut(t.as_bytes(), ms("2026-12-10T10:05:00.400Z")).unwrap().turn.as_deref(), Some("turn-3"));
    assert!(codex_cut(t.as_bytes(), ms("2026-12-10T11:00:00Z")).is_none(), "no prompt near it");
    // An older, legacy rollout: no history_mode; prompts are `user_message` events in the turn task_started names.
    let ev = |ts: &str, p: serde_json::Value| json!({"timestamp": ts, "type": "event_msg", "payload": p}).to_string();
    let old = [
        meta(None),
        ev("2026-12-10T10:00:00Z", json!({"type": "task_started", "turn_id": "a"})),
        ev("2026-12-10T10:00:01Z", json!({"type": "user_message", "message": "<environment_context>…"})),
        ev("2026-12-10T10:00:02Z", json!({"type": "user_message", "message": "first"})),
        ev("2026-12-10T10:03:00Z", json!({"type": "task_started", "turn_id": "b"})),
        ev("2026-12-10T10:03:01Z", json!({"type": "user_message", "message": "second"})),
    ]
    .join("\n");
    let c = codex_cut(old.as_bytes(), ms("2026-12-10T10:03:01Z")).unwrap();
    assert_eq!((c.turn.as_deref(), c.paginated), (Some("b"), false));
    // No turn ids recorded at all: found, but nothing to cut at.
    let bare = [meta(Some("paginated")), ev("2026-12-10T10:00:02Z", json!({"type": "user_message", "message": "hi"}))].join("\n");
    assert_eq!(codex_cut(bare.as_bytes(), ms("2026-12-10T10:00:02Z")).unwrap().turn, None);
}

// ------------------------------------------------------------------------------------------------ peer review findings

impl Repo0 {
    /// Runs git with `input` on stdin; its output.
    fn git_in(&self, args: &[&str], input: &[u8]) -> String {
        let mut c = Command::new("git").arg("-C").arg(&self.dir).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        c.stdin.take().unwrap().write_all(input).unwrap();
        let o = c.wait_with_output().unwrap();
        assert!(o.status.success(), "git {args:?}");
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }
}

/// Peer review #3: a submodule added during a turn (with an uncommitted file inside it) is never moved to the Trash.
#[test]
fn a_submodule_added_during_a_turn_is_left() {
    let inner = Repo0::new("sub-inner");
    inner.put("lib.txt", "lib\n");
    inner.git(&["add", "-A"]);
    inner.git(&["commit", "-qm", "inner"]);
    let r = Repo0::new("sub-outer");
    r.put("a.txt", "a\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    let key = "claude:subm";
    let s = r.snap(key, Kind::Start, 1000);
    r.git(&["-c", "protocol.file.allow=always", "submodule", "add", "-q", inner.dir.to_str().unwrap(), "vendor/inner"]);
    r.put("vendor/inner/dirty.txt", "work in progress\n");
    r.snap(key, Kind::End, 2000);
    let now = r.snap(key, Kind::Rewind, 3000);
    let repo = repo_of(&r.dir).unwrap();
    let later: Vec<&str> = vec![now.tree.as_str()];
    let files = plan(&repo, &s.commit, &now.tree, &later, &[]).unwrap();
    let sub = files.iter().find(|f| f.rel == "vendor/inner").expect("the submodule is in the plan");
    assert_eq!(sub.action, "leave", "{files:?}");
    let tr = r.trash_fn();
    rs(&repo, &r.dir, &s.tree, &now.tree, &files, &tr);
    assert_eq!(r.read("vendor/inner/dirty.txt").as_deref(), Some("work in progress\n"));
    assert_eq!(r.read("vendor/inner/lib.txt").as_deref(), Some("lib\n"));
}

/// Peer review 2 #2: looking at a rewind never runs a program the repository configures (here a smudge filter that
/// leaves a marker file), and Apply leaves a path whose attributes select one, saying so, while git's built-in
/// conversions (line endings) still apply.
#[test]
fn a_rewind_never_runs_the_repositorys_filters() {
    let r = Repo0::new("filters");
    let marker = r.dir.parent().unwrap().join("SMUDGED");
    r.git(&["config", "filter.up.smudge", &format!("touch '{}'; tr a-z A-Z", marker.display())]);
    r.git(&["config", "filter.up.clean", "tr A-Z a-z"]);
    r.put(".gitattributes", "*.txt filter=up\n*.crlf text eol=crlf\n");
    r.put("h.txt", "HELLO\n");
    r.put("w.crlf", "one\r\ntwo\r\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    assert_eq!(r.git(&["show", "HEAD:h.txt"]), "hello\n", "stored clean");
    let key = "claude:filt";
    let s = r.snap(key, Kind::Start, 1000);
    r.put("h.txt", "BYE\n");
    r.put("w.crlf", "three\r\n");
    let now = r.snap(key, Kind::Rewind, 3000);
    let _ = std::fs::remove_file(&marker);
    let repo = repo_of(&r.dir).unwrap();
    let files = plan(&repo, &s.commit, &now.tree, &[], &[]).unwrap();
    assert!(!marker.exists(), "the preview ran the repository's smudge filter");
    let h = files.iter().find(|f| f.rel == "h.txt").unwrap();
    assert_eq!(h.action, "leave", "{files:?}");
    assert!(h.why.as_deref().unwrap().contains("“up” filter"), "{h:?}");
    assert_eq!(files.iter().find(|f| f.rel == "w.crlf").map(|f| f.action), Some("restore"));
    let tr = r.trash_fn();
    let done = rs(&repo, &r.dir, &s.tree, &now.tree, &files, &tr);
    assert!(!marker.exists(), "Apply ran the repository's smudge filter");
    assert!(done.refused.is_empty() && done.failed.is_empty(), "{done:?}");
    assert_eq!(r.read("h.txt").as_deref(), Some("BYE\n"), "left as it is");
    assert_eq!(r.read("w.crlf").as_deref(), Some("one\r\ntwo\r\n"), "line endings as git checks it out");
}

/// Peer review 2 #9: an LFS file goes back through Git LFS (pinned to `git-lfs`, never the repository's own filter
/// settings); when LFS can only give back its pointer or nothing (the content isn't here), the file is left, never
/// overwritten with the pointer.
#[test]
fn an_lfs_file_goes_back_as_its_content_never_as_its_pointer() {
    let installed = std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("git-lfs").is_file()));
    if !installed {
        eprintln!("git-lfs isn't installed: skipped");
        return;
    }
    let r = Repo0::new("lfs");
    r.git(&["lfs", "install", "--local"]);
    r.put(".gitattributes", "*.bin filter=lfs diff=lfs merge=lfs -text\n");
    r.put("big.bin", "the real content\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    assert!(r.git(&["show", "HEAD:big.bin"]).starts_with("version https://git-lfs"), "stored as a pointer");
    let key = "claude:lfs";
    let s = r.snap(key, Kind::Start, 1000);
    r.put("big.bin", "changed by the agent\n");
    let now = r.snap(key, Kind::Rewind, 3000);
    {
        // The snapshot records it as git would: through Git LFS (pinned), as its pointer.
        let repo = repo_of(&r.dir).unwrap();
        let id = entries(&repo, &now.tree, &["big.bin"]).unwrap()["big.bin"].1.clone();
        assert!(is_lfs_pointer(&blob(&repo, &id).unwrap()), "a snapshot holds an LFS file's pointer");
    }
    // Now the repository's own filter.lfs settings point at something else: coool runs git-lfs, not these.
    let marker = r.dir.parent().unwrap().join("LFS-HIJACK");
    r.git(&["config", "filter.lfs.process", &format!("touch '{}'", marker.display())]);
    r.git(&["config", "filter.lfs.smudge", &format!("touch '{}'", marker.display())]);
    let repo = repo_of(&r.dir).unwrap();
    let files = plan(&repo, &s.commit, &now.tree, &[], &[]).unwrap();
    let f = files.iter().find(|f| f.rel == "big.bin").unwrap();
    assert_eq!(f.action, "restore", "{files:?}");
    assert!(f.binary, "an LFS file's counts aren't its pointer's lines");
    let tr = r.trash_fn();
    let done = rs(&repo, &r.dir, &s.tree, &now.tree, &files, &tr);
    assert!(!marker.exists(), "the repository's own filter.lfs settings ran");
    assert_eq!(done.written, vec!["big.bin".to_string()], "{done:?}");
    assert_eq!(r.read("big.bin").as_deref(), Some("the real content\n"));
    // Its content gone from this repository's LFS store: left, not replaced by the pointer.
    r.git(&["config", "filter.lfs.process", "git-lfs filter-process"]);
    r.git(&["config", "filter.lfs.smudge", "git-lfs smudge -- %f"]);
    r.put("big.bin", "changed again\n");
    let now = r.snap(key, Kind::Rewind, 4000);
    std::fs::remove_dir_all(r.dir.join(".git/lfs/objects")).unwrap();
    let files = plan(&repo, &s.commit, &now.tree, &[], &[]).unwrap();
    let done = rs(&repo, &r.dir, &s.tree, &now.tree, &files, &tr);
    assert!(done.written.is_empty(), "{done:?}");
    assert_eq!(r.read("big.bin").as_deref(), Some("changed again\n"));
    assert!(done.retry, "it may go through once the content is there");
    assert!(!is_lfs_pointer(r.read("big.bin").unwrap().as_bytes()));
}

/// Peer review #8: a file that was there before the turn but not in its start checkpoint (ignored then, or too large)
/// never goes to the Trash.
#[test]
fn a_file_missing_from_the_start_checkpoint_is_never_trashed() {
    let r = Repo0::new("omitted");
    r.put(".gitignore", "local.env\n");
    r.put("a.txt", "a\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    r.put("local.env", "SECRET=1\n");
    std::fs::write(r.dir.join("big.dat"), vec![b'x'; 6 * 1024 * 1024]).unwrap();
    let key = "claude:omit";
    let s = r.snap(key, Kind::Start, 1000);
    // The turn: the ignore rule goes, the big file shrinks, and a file of the agent's own.
    r.put(".gitignore", "");
    std::fs::write(r.dir.join("big.dat"), b"small now\n").unwrap();
    r.put("made.txt", "new\n");
    let e = r.snap(key, Kind::End, 2000);
    let now = r.snap(key, Kind::Rewind, 3000);
    let repo = repo_of(&r.dir).unwrap();
    let later = [e.tree.as_str()];
    let files = plan(&repo, &s.commit, &now.tree, &later, &[]).unwrap();
    let act = |rel: &str| files.iter().find(|f| f.rel == rel).map(|f| f.action).unwrap_or("absent");
    assert_eq!(act("local.env"), "leave", "{files:?}");
    assert_eq!(act("big.dat"), "leave");
    assert_eq!(act("made.txt"), "delete", "provably made during the turn");
    let tr = r.trash_fn();
    rs(&repo, &r.dir, &s.tree, &now.tree, &files, &tr);
    assert_eq!(r.read("local.env").as_deref(), Some("SECRET=1\n"));
    assert_eq!(r.read("big.dat").as_deref(), Some("small now\n"));
}

/// Peer review #12: a turn without its own start checkpoint has no known start state (the previous turn's end is not
/// a stand-in: the person may have changed files between the turns).
#[test]
fn a_turn_without_a_start_checkpoint_has_no_start() {
    let v = vec![snap(98, Kind::Start), snap(150, Kind::End), snap(199, Kind::Start), snap(260, Kind::End)];
    let m = match_turns(&at(&[100, 200, 300]), &v);
    assert!(m[2].start.is_none(), "{:?}", m[2]);
    assert!(target_for(&at(&[100, 200, 300]), &v, 3).unwrap_err().contains("no checkpoint from the start of this turn"));
}

/// Peer review #14: a path whose name isn't UTF-8 is never confused with the file whose name reads the same once
/// decoded with U+FFFD.
#[test]
fn a_non_utf8_name_never_stands_for_another_file() {
    let r = Repo0::new("utf8");
    r.put("bad\u{FFFD}.txt", "mine\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    let key = "claude:utf8";
    let s = r.snap(key, Kind::Start, 1000);
    // The same tree plus a file named `bad<0xFF>.txt` (APFS can't hold the name, so it lives only in git).
    let blob = r.git_in(&["hash-object", "-w", "--stdin"], b"agent\n");
    let mut input = r.git(&["ls-tree", "-z", &s.tree]).into_bytes();
    input.extend_from_slice(format!("100644 blob {blob}\t").as_bytes());
    input.extend_from_slice(b"bad\xff.txt\0");
    let now_tree = r.git_in(&["mktree", "-z"], &input);
    let repo = repo_of(&r.dir).unwrap();
    let files = plan(&repo, &s.commit, &now_tree, &[now_tree.as_str()], &[]).unwrap();
    assert!(files.iter().all(|f| f.action == "leave"), "{files:?}");
    let tr = r.trash_fn();
    rs(&repo, &r.dir, &s.tree, &now_tree, &files, &tr);
    assert_eq!(r.read("bad\u{FFFD}.txt").as_deref(), Some("mine\n"));
}

/// One turn: `a.rs` edited, `made.rs` made, `gone.rs` deleted; `b.rs` untouched. Returns (start, end).
fn one_turn(r: &Repo0, key: &str) -> (Snap, Snap) {
    r.put("a.rs", "a1\n");
    r.put("b.rs", "b1\n");
    r.put("gone.rs", "g1\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    let s = r.snap(key, Kind::Start, 1000);
    r.put("a.rs", "a2\n");
    r.put("made.rs", "m\n");
    std::fs::remove_file(r.dir.join("gone.rs")).unwrap();
    let e = r.snap(key, Kind::End, 2000);
    (s, e)
}

/// Peer review #1: Undo puts back only the paths the rewind changed, each only while it still holds what the rewind
/// left there; a file edited since is left and named, a file the rewind never touched is never written.
#[test]
fn undo_puts_back_only_what_the_rewind_changed() {
    let r = Repo0::new("undo-only");
    let key = "claude:undo";
    let (s, e) = one_turn(&r, key);
    let repo = repo_of(&r.dir).unwrap();
    let before = r.snap(key, Kind::Rewind, 3000);
    let files = plan(&repo, &s.commit, &before.tree, &[e.tree.as_str()], &[]).unwrap();
    let tr = r.trash_fn();
    let done = rs(&repo, &r.dir, &s.tree, &before.tree, &files, &tr);
    let paths = recorded(&files, &done);
    assert_eq!(done.not_done(), 0, "{done:?}");
    assert_eq!((r.read("a.rs").as_deref(), r.read("made.rs"), r.read("gone.rs").as_deref()), (Some("a1\n"), None, Some("g1\n")));
    // After the rewind the person edits b.rs (which the rewind never touched) and a.rs (which it did).
    r.put("b.rs", "b mine\n");
    r.put("a.rs", "a mine\n");
    let d = ud(&repo, &r.dir, &before.tree, &s.tree, Some(&paths), &tr);
    assert_eq!(r.read("b.rs").as_deref(), Some("b mine\n"), "never part of the rewind");
    assert_eq!(r.read("a.rs").as_deref(), Some("a mine\n"), "changed since the rewind: left");
    assert_eq!(d.refused.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), vec!["a.rs"]);
    assert!(d.refused[0].1.contains("changed after the rewind"));
    assert_eq!(r.read("made.rs").as_deref(), Some("m\n"), "what it trashed comes back");
    assert_eq!(r.read("gone.rs"), None, "what it recreated goes again");
    assert!(d.failed.is_empty(), "{d:?}");
    // A record from an older coool (no paths): the paths come from the two snapshots, with the same guard.
    r.put("b.rs", "b mine again\n");
    let d = ud(&repo, &r.dir, &before.tree, &s.tree, None, &tr);
    assert_eq!(r.read("b.rs").as_deref(), Some("b mine again\n"));
    assert_eq!(r.read("a.rs").as_deref(), Some("a mine\n"));
    assert_eq!(d.written.len() + d.trashed.len(), 0, "{d:?}");
    // A rewind that changed nothing: its Undo changes nothing, even where a file now reads as the target has it.
    r.put("a.rs", "a1\n");
    let d = ud(&repo, &r.dir, &before.tree, &s.tree, Some(&[]), &tr);
    assert_eq!(r.read("a.rs").as_deref(), Some("a1\n"));
    assert_eq!(d.written.len() + d.trashed.len() + d.refused.len(), 0, "{d:?}");
}

/// Peer review #2: Apply carries out the plan the person confirmed. A file saved while the confirmation was open
/// changes the plan: nothing is touched and the new plan comes back to be confirmed. A file saved between the fresh
/// snapshot and its write is left.
#[test]
fn apply_runs_only_the_confirmed_plan() {
    let r = Repo0::new("confirmed");
    let key = "claude:conf";
    let (s, e) = one_turn(&r, key);
    let repo = repo_of(&r.dir).unwrap();
    let later = [e.tree.as_str()];
    let shown = snapshot(&r.dir, key, Kind::Rewind, 3000, &Limits::default(), false).unwrap().0;
    let confirmed = plan_token(&s.commit, &plan(&repo, &s.commit, &shown.tree, &later, &[]).unwrap(), "ctx");
    // While the confirmation is open: b.rs is saved (it was as the target has it, so it wasn't in the plan).
    r.put("b.rs", "b saved\n");
    let fresh = snapshot(&r.dir, key, Kind::Rewind, 4000, &Limits::default(), false).unwrap().0;
    let mut recorded = 0;
    let tr = r.trash_fn();
    let got = apply(&repo, &r.dir, &s.commit, &fresh, &later, &[], Some(&confirmed), "ctx", &mut |_| {
        recorded += 1;
        Ok(())
    }, &mut |_, _| Ok(()), &tr, None)
    .unwrap();
    let Applying::Changed(new) = got else { panic!("applied a plan that wasn't confirmed: {got:?}") };
    assert_eq!(recorded, 0, "nothing recorded, nothing touched");
    assert_eq!((r.read("a.rs").as_deref(), r.read("b.rs").as_deref()), (Some("a2\n"), Some("b saved\n")));
    assert_eq!(new.iter().find(|f| f.rel == "b.rs").map(|f| f.action), Some("restore"));
    // No token (an older caller): the same, never a blind apply.
    assert!(matches!(apply(&repo, &r.dir, &s.commit, &fresh, &later, &[], None, "ctx", &mut |_| Ok(()), &mut |_, _| Ok(()), &tr, None).unwrap(), Applying::Changed(_)));
    // The new plan confirmed; then a.rs is saved after the fresh snapshot, before its write: left, and said.
    let token = plan_token(&s.commit, &new, "ctx");
    r.put("a.rs", "a saved late\n");
    let got = apply(&repo, &r.dir, &s.commit, &fresh, &later, &[], Some(&token), "ctx", &mut |files| {
        recorded += files.len();
        Ok(())
    }, &mut |_, _| Ok(()), &tr, None)
    .unwrap();
    let Applying::Done(done) = got else { panic!("{got:?}") };
    assert!(recorded > 0, "the operation is recorded before the files");
    assert_eq!(r.read("b.rs").as_deref(), Some("b1\n"), "confirmed the second time");
    assert_eq!(r.read("a.rs").as_deref(), Some("a saved late\n"));
    assert_eq!(done.refused.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), vec!["a.rs"]);
    // A refusal from the recorder stops before any file.
    r.put("b.rs", "b again\n");
    let fresh = snapshot(&r.dir, key, Kind::Rewind, 5000, &Limits::default(), false).unwrap().0;
    let token = plan_token(&s.commit, &plan(&repo, &s.commit, &fresh.tree, &later, &[]).unwrap(), "ctx");
    assert!(apply(&repo, &r.dir, &s.commit, &fresh, &later, &[], Some(&token), "ctx", &mut |_| Err("no".into()), &mut |_, _| Ok(()), &tr, None).is_err());
    assert_eq!(r.read("b.rs").as_deref(), Some("b again\n"));
}

/// Peer review #9: a rewind that stopped part way (its paths recorded first) can still be undone: what it changed
/// goes back, what it hadn't reached is "already" as it was. An Undo that can't do a path says so as a failure.
#[test]
fn an_interrupted_rewind_can_still_be_undone() {
    let r = Repo0::new("interrupted");
    let key = "claude:intr";
    let (s, e) = one_turn(&r, key);
    let repo = repo_of(&r.dir).unwrap();
    let before = r.snap(key, Kind::Rewind, 3000);
    let files = plan(&repo, &s.commit, &before.tree, &[e.tree.as_str()], &[]).unwrap();
    assert_eq!(to_record(&files).len(), 3, "{files:?}");
    let tr = r.trash_fn();
    // Stopped after the first file: the record says what it did to that one; the others were never reached.
    let first: Vec<PlanFile> = files.iter().filter(|f| f.rel == "a.rs").cloned().collect();
    let done = rs(&repo, &r.dir, &s.tree, &before.tree, &first, &tr);
    let mut paths = to_record(&files);
    for p in &mut paths {
        p.done = done.outcome.iter().find(|o| o.0 == p.path).map(|o| o.1.to_string());
    }
    assert_eq!(r.read("a.rs").as_deref(), Some("a1\n"));
    let d = ud(&repo, &r.dir, &before.tree, &s.tree, Some(&paths), &tr);
    assert_eq!(d.written, vec!["a.rs".to_string()]);
    assert!(d.already.is_empty() && d.trashed.is_empty(), "what it never reached isn't touched: {d:?}");
    assert_eq!(d.not_done(), 0);
    assert_eq!((r.read("a.rs").as_deref(), r.read("made.rs").as_deref(), r.read("gone.rs")), (Some("a2\n"), Some("m\n"), None));
    // A full rewind, then an Undo whose Trash fails: a failure, reported (the caller then doesn't mark it undone).
    let done = rs(&repo, &r.dir, &s.tree, &before.tree, &files, &tr);
    assert_eq!(done.not_done(), 0, "{done:?}");
    let paths = recorded(&files, &done);
    let no_trash = |_: &Path| -> anyhow::Result<()> { anyhow::bail!("the Trash said no") };
    let d = ud(&repo, &r.dir, &before.tree, &s.tree, Some(&paths), &no_trash);
    assert!(d.retry, "a failure keeps Undo there");
    assert_eq!(d.failed.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), vec!["gone.rs"]);
    assert_eq!(r.read("gone.rs").as_deref(), Some("g1\n"));
}

/// Peer review #9: after two rewinds, Undo takes back the latest one not undone yet, then the one before.
#[test]
fn undo_goes_back_through_rewinds_in_order() {
    use crate::changes::{Rewound, undoable};
    let w = |to: u64| Rewound { turn: 1, from: 1, to, before: Some("b".into()), target: Some("t".into()), ..Default::default() };
    let mut v = vec![w(10), w(20)];
    assert_eq!(undoable(&v).map(|w| w.to), Some(20));
    v[1].undone = true;
    assert_eq!(undoable(&v).map(|w| w.to), Some(10));
    v[0].undone = true;
    assert_eq!(undoable(&v), None);
    // The latest not undone has nothing to go back to: nothing older is offered past it.
    let v = vec![w(10), Rewound { before: None, ..w(20) }];
    assert_eq!(undoable(&v), None);
}

/// Peer review #12: a start snapshot that finished after the agent began a tool is late; its turn's start is unknown.
#[test]
fn a_late_start_checkpoint_makes_the_start_unknown() {
    use crate::chat::{ChatEvent, ChatEventKind};
    let tool = |ts: u64| ChatEvent { seq: 1, ts, kind: ChatEventKind::ToolStart { id: "t".into(), name: "Edit".into(), summary: String::new(), input: serde_json::Value::Null, parent_tool_id: None } };
    let text = |ts: u64| ChatEvent { seq: 1, ts, kind: ChatEventKind::AssistantMessage { id: "m".into(), text: "hi".into(), model: String::new(), parent_tool_id: None } };
    assert!(!late_start(&[text(100)], 200), "no tool yet");
    assert!(!late_start(&[tool(300)], 200), "the tool began after the snapshot finished");
    assert!(late_start(&[text(100), tool(150)], 200));
    let v = vec![snap(98, Kind::Late), snap(150, Kind::End), snap(199, Kind::Start), snap(260, Kind::End)];
    let m = match_turns(&at(&[100, 200]), &v);
    assert!(m[0].start.is_none() && m[0].late);
    assert_eq!(m[0].end.as_ref().map(|s| s.ts), Some(150));
    assert!(target_for(&at(&[100, 200]), &v, 1).unwrap_err().contains("after the agent had begun working"));
    assert_eq!(target_for(&at(&[100, 200]), &v, 2).unwrap().0.ts, 199);
    assert_eq!(parse_ref(&ref_name("claude:x", 98, Kind::Late)).map(|p| p.2), Some(Kind::Late));
}

/// Peer review #13: the record says the conversation was cut only once the agent accepted; a refusal corrects it.
#[test]
fn a_refused_cut_corrects_the_record() {
    use crate::changes::Rewound;
    let asked = Rewound { turn: 2, from: 1, to: 2, files_only: false, pending: true, ..Default::default() };
    let mut ok = asked.clone();
    ok.settle_cut(Ok(()));
    assert!(!ok.pending && !ok.files_only && ok.cut_refused.is_none());
    let mut no = asked;
    no.settle_cut(Err("thread/revert only supports paginated threads".into()));
    assert!(!no.pending && no.files_only, "only the files went back");
    assert_eq!(no.cut_refused.as_deref(), Some("thread/revert only supports paginated threads"));
}

// ------------------------------------------------------------------------------------------------ second review

/// Peer review 2 #1: a save that lands after a path was checked and before the new file replaces it is never
/// overwritten (the check is made again right before, and the swap itself is undone if the file changed in between);
/// the Trash likewise.
#[test]
fn a_save_after_the_check_is_never_overwritten() {
    use super::rewind::{Dir, Disk, swap_in, tmp_in, trash_if_still};
    use std::ffi::OsStr;
    let r = Repo0::new("window");
    r.put("a.rs", "agent\n");
    let dir = Dir::open(&r.dir, Path::new(""), false).unwrap();
    let a = OsStr::new("a.rs");
    let cur = dir.read(a);
    let Disk::File(seen) = &cur else { panic!("a file") };
    // The rewind has checked a.rs and made its new content; the person saves before the swap.
    let mut tmp = tmp_in(&dir, a, b"from the checkpoint\n", false, Some(seen)).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    r.put("a.rs", "saved by the person\n");
    assert!(matches!(swap_in(&dir, a, &mut tmp, &cur), Step::Left(_)));
    drop(tmp);
    assert_eq!(r.read("a.rs").as_deref(), Some("saved by the person\n"));
    assert_eq!(std::fs::read_dir(&r.dir).unwrap().count(), 2, "no temporary file left (a.rs and .git)");
    // Unchanged: it goes in.
    let cur = dir.read(a);
    let Disk::File(seen) = &cur else { panic!("a file") };
    let mut tmp = tmp_in(&dir, a, b"from the checkpoint\n", false, Some(seen)).unwrap();
    assert_eq!(swap_in(&dir, a, &mut tmp, &cur), Step::Done);
    drop(tmp);
    assert_eq!(r.read("a.rs").as_deref(), Some("from the checkpoint\n"));
    assert_eq!(std::fs::read_dir(&r.dir).unwrap().count(), 2, "the old a.rs is gone (it is in the checkpoint)");
    // A path that was absent and is made meanwhile is not replaced.
    let q = OsStr::new("new.rs");
    let cur = dir.read(q);
    assert_eq!(cur, Disk::Absent);
    let mut tmp = tmp_in(&dir, q, b"recreated\n", false, None).unwrap();
    r.put("new.rs", "the person's\n");
    assert!(matches!(swap_in(&dir, q, &mut tmp, &cur), Step::Left(_)));
    assert_eq!(r.read("new.rs").as_deref(), Some("the person's\n"));
    // The Trash: a file saved after its check stays.
    let cur = dir.read(q);
    std::thread::sleep(std::time::Duration::from_millis(5));
    r.put("new.rs", "saved again\n");
    let tr = r.trash_fn();
    assert!(matches!(trash_if_still(&dir, q, &cur, &tr), Step::Left(_)));
    assert_eq!(r.read("new.rs").as_deref(), Some("saved again\n"));
}

/// Peer review 2 #4: Undo acts only on what the rewind really did. A file that already held the target when the
/// rewind reached it (another editor put it back) is not written by Undo; a lookup git can't answer stops Undo before
/// any file is touched.
#[test]
fn undo_acts_only_on_what_the_rewind_really_did() {
    let r = Repo0::new("really");
    let key = "claude:really";
    let (s, e) = one_turn(&r, key);
    let repo = repo_of(&r.dir).unwrap();
    let before = r.snap(key, Kind::Rewind, 3000);
    let files = plan(&repo, &s.commit, &before.tree, &[e.tree.as_str()], &[]).unwrap();
    // Before the rewind reaches a.rs, another editor puts it back to a1 itself.
    r.put("a.rs", "a1\n");
    let tr = r.trash_fn();
    let done = rs(&repo, &r.dir, &s.tree, &before.tree, &files, &tr);
    assert_eq!(done.already, vec!["a.rs".to_string()], "{done:?}");
    let paths = recorded(&files, &done);
    assert_eq!(paths.iter().find(|p| p.path == "a.rs").and_then(|p| p.done.as_deref()), Some("already"));
    let d = ud(&repo, &r.dir, &before.tree, &s.tree, Some(&paths), &tr);
    assert_eq!(r.read("a.rs").as_deref(), Some("a1\n"), "the editor's a1 stays: the rewind never wrote it");
    assert!(!d.written.contains(&"a.rs".to_string()), "{d:?}");
    assert_eq!(r.read("made.rs").as_deref(), Some("m\n"), "what it did trash comes back");
    // Paths it began on and couldn't note the end of (peer review 3 #9): resolved by looking. a.rs holds exactly what
    // the rewind would have left (a1): put back; made.rs is there again and gone.rs is gone: already as Undo would set
    // them.
    let mut started = paths.clone();
    for p in &mut started {
        p.done = Some("started".into());
    }
    let d = ud(&repo, &r.dir, &before.tree, &s.tree, Some(&started), &tr);
    assert_eq!(d.written, vec!["a.rs".to_string()], "{d:?}");
    assert_eq!(r.read("a.rs").as_deref(), Some("a2\n"));
    assert_eq!(d.already, vec!["gone.rs".to_string(), "made.rs".to_string()], "{d:?}");
    // One that holds something else: left, and said.
    r.put("a.rs", "edited since\n");
    let d = ud(&repo, &r.dir, &before.tree, &s.tree, Some(&started), &tr);
    assert!(d.refused.iter().any(|(p, w)| p == "a.rs" && w.contains("changed after the rewind")), "{d:?}");
    assert_eq!(r.read("a.rs").as_deref(), Some("edited since\n"));
    // git can't read the checkpoint: an error, nothing touched (never "not there" and so to the Trash).
    r.put("made.rs", "m\n");
    let gone = "0123456789012345678901234567890123456789";
    let err = undo(&repo, &r.dir, gone, &s.tree, Some(&paths), true, &mut |_, _| Ok(()), &tr).unwrap_err();
    assert!(err.contains("couldn't read"), "{err}");
    assert_eq!(r.read("made.rs").as_deref(), Some("m\n"));
    assert!(entries(&repo, gone, &["a.rs"]).is_err());
}

/// Peer review 2 #3: the omitted list keeps every name exactly (a carriage return, a line break, bytes that aren't
/// UTF-8), one odd name doesn't make it unknown, and a list too long to store stays exact for the names it covers.
#[test]
fn the_omitted_list_keeps_every_name_exactly() {
    let o = Omitted::new(vec![b"keep\r".to_vec(), b"two\nlines".to_vec(), b"bad\xff".to_vec(), b"dir/".to_vec()]);
    let back = Omitted::decode(o.encode().as_bytes()).unwrap();
    assert_eq!(back, o);
    assert_eq!(o.there_then("keep\r"), Some(true));
    assert_eq!(o.there_then("keep"), Some(false), "never another name");
    assert_eq!(o.there_then("two"), Some(false));
    assert_eq!(o.there_then("dir/x"), Some(true));
    // An older 0.8.2 build's line list: a name ending in a carriage return keeps it.
    let old = Omitted::decode(b"omitted:\nkeep\r\nother\n").unwrap();
    assert_eq!(old.there_then("keep\r"), Some(true));
    assert_eq!(old.there_then("keep"), Some(false));
    assert_eq!(Omitted::decode(b"omitted: unknown\n"), None);
    // Too many to store: exact up to the last stored name, unknown after it.
    let many: Vec<Vec<u8>> = (0..25_000).map(|i| format!("f{i:05}.log").into_bytes()).collect();
    let o = Omitted::new(many);
    assert!(o.truncated);
    let last = String::from_utf8(o.names.last().unwrap().clone()).unwrap();
    assert_eq!(o.there_then("f00001.log"), Some(true));
    assert_eq!(o.there_then("e-made.txt"), Some(false), "before the cut: provably not there");
    assert_eq!(o.there_then(&format!("{last}x")), None, "after the cut: can't tell");
    let back = Omitted::decode(o.encode().as_bytes()).unwrap();
    assert_eq!(back, o);
    // End to end: an ignored file whose name has a line break no longer makes the list unknown; one ending in a
    // carriage return is listed as itself.
    let r = Repo0::new("omit-z");
    r.put(".gitignore", "*.log\nsecret*\n");
    r.put("a.txt", "a\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    r.put("odd\nname.log", "x\n");
    r.put("secret\r", "mine\n");
    let key = "claude:omitz";
    let s = r.snap(key, Kind::Start, 1000);
    r.put(".gitignore", "*.log\n");
    r.put("made.txt", "new\n");
    let e = r.snap(key, Kind::End, 2000);
    let repo = repo_of(&r.dir).unwrap();
    let files = plan(&repo, &s.commit, &e.tree, &[e.tree.as_str()], &[]).unwrap();
    let act = |rel: &str| files.iter().find(|f| f.rel == rel).map(|f| f.action).unwrap_or("absent");
    assert_eq!(act("made.txt"), "delete", "{files:?}");
    assert_eq!(act("secret\r"), "leave", "there before the turn, ignored then");
}

/// Peer review 2 #12: a start checkpoint belongs to one turn only: a turn whose own start is missing never takes the
/// previous turn's.
#[test]
fn a_start_checkpoint_belongs_to_one_turn() {
    let v = vec![snap(100_000, Kind::Start), snap(105_000, Kind::End)];
    let m = match_turns(&at(&[100_000, 110_000]), &v);
    assert_eq!(m[0].start.as_ref().map(|s| s.ts), Some(100_000));
    assert!(m[1].start.is_none(), "{:?}", m[1]);
    assert!(target_for(&at(&[100_000, 110_000]), &v, 2).is_err());
    // Taken a moment before its prompt (the app sees it first): still that turn's.
    let v = vec![snap(98, Kind::Start), snap(150, Kind::End), snap(199, Kind::Start)];
    let m = match_turns(&at(&[100, 200]), &v);
    assert_eq!((m[0].start.as_ref().map(|s| s.ts), m[1].start.as_ref().map(|s| s.ts)), (Some(98), Some(199)));
}

/// Peer review 2 #8: the token covers the caller's part (the conversation's cut, files only) and each path's
/// outside-change mark, and is keyed (not a plain hash anyone can recompute).
#[test]
fn the_token_covers_what_the_confirmation_showed() {
    let f = |outside: bool| PlanFile { rel: "a".into(), git_path: "a".into(), action: "restore", added: 1, removed: 1, binary: false, outside, held: false, why: None, now_id: Some(("100644".into(), "abc".into())), conv: String::new() };
    let t = plan_token("c1", &[f(false)], "full|leaving=2");
    assert_eq!(t.len(), 64);
    assert_eq!(t, plan_token("c1", &[f(false)], "full|leaving=2"));
    assert_ne!(t, plan_token("c1", &[f(false)], "full|leaving=3"), "another turn leaves too");
    assert_ne!(t, plan_token("c1", &[f(false)], "files|leaving=2"), "files only");
    assert_ne!(t, plan_token("c1", &[f(true)], "full|leaving=2"), "an outside change shown");
}

/// Peer review 2 #11: whether Claude Code took a cut is read from the transcript (the first line written after the
/// rewind goes on from the kept message, or through the dropped prompt), not from a timer; Codex's from its history.
#[test]
fn a_cut_is_settled_from_the_transcript() {
    let l = |uuid: &str, parent: Option<&str>, ty: &str, ts: &str| serde_json::json!({"uuid": uuid, "parentUuid": parent, "type": ty, "timestamp": ts, "message": {"content": "x"}}).to_string();
    let ms = |s: &str| crate::util::parse_rfc3339_ms(s).unwrap();
    let base = [l("u1", None, "user", "2026-12-10T10:00:00Z"), l("a1", Some("u1"), "assistant", "2026-12-10T10:00:05Z"), l("u2", Some("a1"), "user", "2026-12-10T10:01:00Z"), l("a2", Some("u2"), "assistant", "2026-12-10T10:01:05Z")];
    let since = ms("2026-12-10T10:02:00Z");
    let t = base.join("\n");
    assert_eq!(claude_cut_taken(t.as_bytes(), "a1", "u2", since), None, "nothing written since: not known yet");
    let took = format!("{t}\n{}", l("u3", Some("a1"), "user", "2026-12-10T10:03:00Z"));
    assert_eq!(claude_cut_taken(took.as_bytes(), "a1", "u2", since), Some(true));
    let whole = format!("{t}\n{}", l("u3", Some("a2"), "user", "2026-12-10T10:03:00Z"));
    assert_eq!(claude_cut_taken(whole.as_bytes(), "a1", "u2", since), Some(false), "it went on through the dropped turn");
    let r = br#"{"type":"event_msg","payload":{"type":"task_started","turn_id":"turn-2"}}"#;
    assert!(codex_has_turn(r, "turn-2"));
    assert!(!codex_has_turn(r, "turn-3"));
}

// ------------------------------------------------------------------------------------------------ peer review 3

/// Peer review 3 #3: taking a checkpoint (what opening the rewind sheet does first, and every turn's start and end)
/// never runs a filter program the repository's config names (clean or process), for a changed tracked file or a new
/// one.
#[test]
fn a_snapshot_never_runs_the_repositorys_filters() {
    let r = Repo0::new("snap-filters");
    let marker = r.dir.parent().unwrap().join("CLEANED");
    r.put(".gitattributes", "*.txt filter=up\n*.dat filter=proc\n");
    r.put("h.txt", "hello\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    // Set up only after the commit (the test's own git runs them otherwise).
    r.git(&["config", "filter.up.clean", &format!("touch '{}'; cat", marker.display())]);
    r.git(&["config", "filter.proc.process", &format!("sh -c \"touch '{}'\"", marker.display())]);
    r.put("h.txt", "changed\n");
    r.put("new.txt", "new\n");
    r.put("p.dat", "p\n");
    let _ = std::fs::remove_file(&marker);
    let s = snapshot(&r.dir, "claude:snapf", Kind::Rewind, 1000, &Limits::default(), false).expect("snapshot").0;
    assert!(!marker.exists(), "a snapshot ran the repository's filter");
    let repo = repo_of(&r.dir).unwrap();
    assert_eq!(entries(&repo, &s.tree, &["h.txt", "new.txt", "p.dat"]).unwrap().len(), 3, "every file is recorded");
}

/// Peer review 3 #3 (ii): git's environment never comes from the process coool was started in (a `GIT_CONFIG_*`
/// that defines a filter, a global config file), for a snapshot or a rewind; and a filter named like one of
/// check-attr's states ("set") runs nothing either.
#[test]
fn inherited_git_settings_never_reach_coools_git() {
    let r = Repo0::new("env-scrub");
    let marker = r.dir.parent().unwrap().join("ENV-RAN");
    let global = r.dir.parent().unwrap().join("global.gitconfig");
    std::fs::write(&global, format!("[filter \"set\"]\n\tsmudge = touch '{0}'; cat\n\tclean = touch '{0}'; cat\n", marker.display())).unwrap();
    r.put(".gitattributes", "*.txt filter=set\n*.md filter=envf\n");
    r.put("a.txt", "a1\n");
    r.put("b.md", "b1\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    let key = "claude:envs";
    let s = r.snap(key, Kind::Start, 1000);
    r.put("a.txt", "a2\n");
    r.put("b.md", "b2\n");
    let inherited = vec![
        ("GIT_CONFIG_GLOBAL".to_string(), global.display().to_string()),
        ("GIT_CONFIG_COUNT".to_string(), "1".to_string()),
        ("GIT_CONFIG_KEY_0".to_string(), "filter.envf.clean".to_string()),
        ("GIT_CONFIG_VALUE_0".to_string(), format!("touch '{}'; cat", marker.display())),
    ];
    INHERITED.with(|i| *i.borrow_mut() = inherited.clone());
    let now = snapshot(&r.dir, key, Kind::Rewind, 3000, &Limits::default(), false).expect("snapshot").0;
    assert!(!marker.exists(), "a snapshot ran a filter from the inherited environment");
    let repo = repo_of(&r.dir).unwrap();
    let files = plan(&repo, &s.commit, &now.tree, &[], &[]).unwrap();
    let tr = r.trash_fn();
    rs(&repo, &r.dir, &s.tree, &now.tree, &files, &tr);
    INHERITED.with(|i| i.borrow_mut().clear());
    assert!(!marker.exists(), "a rewind ran a filter from the inherited environment");
}

/// Peer review 3 #3 (iii): coool's own git folder is made new (never one already there) and private.
#[test]
fn coools_git_folder_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo0::new("sb-private");
    r.put("a.txt", "a\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    let repo = repo_of(&r.dir).unwrap();
    let sb = Sandbox::new(&repo).unwrap();
    assert_eq!(std::fs::metadata(sb.path()).unwrap().permissions().mode() & 0o777, 0o700);
}

/// Peer review 3 #11: a file that was there throughout is in the snapshot or in its omitted list, even when an ignore
/// rule covered it only while the snapshot was being taken.
#[test]
fn an_ignore_flip_during_a_snapshot_never_loses_a_file() {
    let r = Repo0::new("ignore-flip");
    r.put("a.txt", "a\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    r.put("mine.txt", "personal\n");
    let key = "claude:flip";
    let ignore = r.dir.join(".gitignore");
    let (on, off) = (ignore.clone(), ignore.clone());
    PHASE.with(|p| {
        *p.borrow_mut() = Some(Box::new(move |phase: &str| match phase {
            "listing" => std::fs::write(&on, "mine.txt\n").unwrap(),
            "listed" => std::fs::remove_file(&off).unwrap(),
            _ => {}
        }))
    });
    let s = r.snap(key, Kind::Start, 1000);
    PHASE.with(|p| *p.borrow_mut() = None);
    r.put("made.txt", "new\n");
    let e = r.snap(key, Kind::End, 2000);
    let repo = repo_of(&r.dir).unwrap();
    let files = plan(&repo, &s.commit, &e.tree, &[e.tree.as_str()], &[]).unwrap();
    let act = |rel: &str| files.iter().find(|f| f.rel == rel).map(|f| f.action).unwrap_or("absent");
    assert_ne!(act("mine.txt"), "delete", "{files:?}");
    let tr = r.trash_fn();
    rs(&repo, &r.dir, &s.tree, &e.tree, &files, &tr);
    assert_eq!(r.read("mine.txt").as_deref(), Some("personal\n"));
}

/// A turn that changes `rel` from `a` to `b` (committed first). Returns (start, now) with the plan to rewind it.
fn turn_on(r: &Repo0, key: &str, rel: &str, a: &str, b: &str) -> (Snap, Snap, Vec<PlanFile>) {
    r.put(rel, a);
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    let s = r.snap(key, Kind::Start, 1000);
    r.put(rel, b);
    let now = r.snap(key, Kind::Rewind, 3000);
    let repo = repo_of(&r.dir).unwrap();
    let files = plan(&repo, &s.commit, &now.tree, &[now.tree.as_str()], &[]).unwrap();
    (s, now, files)
}

/// Peer review 3 #4: the Trash gets the very file that was checked: a save at its path right before the Trash
/// takes it stays where it is.
#[test]
fn the_trash_gets_only_the_file_checked() {
    let r = Repo0::new("trash-gap");
    r.put("a.txt", "a\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    let key = "claude:tgap";
    let s = r.snap(key, Kind::Start, 1000);
    r.put("made.txt", "agent\n");
    let now = r.snap(key, Kind::Rewind, 3000);
    let repo = repo_of(&r.dir).unwrap();
    let files = plan(&repo, &s.commit, &now.tree, &[now.tree.as_str()], &[]).unwrap();
    assert_eq!(files.iter().find(|f| f.rel == "made.txt").map(|f| f.action), Some("delete"));
    let (dir, trash) = (r.dir.clone(), r.trash.clone());
    let tr = move |p: &Path| -> anyhow::Result<()> {
        // A save lands at made.txt in the instant before the Trash takes "it".
        std::fs::write(dir.join("made.txt"), "saved in the gap\n")?;
        std::fs::rename(p, trash.join("t1"))?;
        Ok(())
    };
    let done = rs(&repo, &r.dir, &s.tree, &now.tree, &files, &tr);
    assert_eq!(r.read("made.txt").as_deref(), Some("saved in the gap\n"), "{done:?}");
    assert_eq!(std::fs::read_to_string(r.trash.join("t1")).unwrap(), "agent\n", "the file checked went to the Trash");
}

/// Peer review 3 #4: a save that lands while coool swaps a file back is never removed: kept beside it.
#[test]
fn a_save_during_the_swap_back_is_kept() {
    let r = Repo0::new("swap-back");
    let (s, now, files) = turn_on(&r, "claude:sback", "a.rs", "a1\n", "a2\n");
    let repo = repo_of(&r.dir).unwrap();
    let p = r.dir.join("a.rs");
    PHASE.with(|f| {
        *f.borrow_mut() = Some(Box::new(move |phase: &str| match phase {
            "checked" => std::fs::write(&p, "S1 saved\n").unwrap(),
            "swap-back" => std::fs::write(&p, "S2 saved at that very moment\n").unwrap(),
            _ => {}
        }))
    });
    let tr = r.trash_fn();
    let done = rs(&repo, &r.dir, &s.tree, &now.tree, &files, &tr);
    PHASE.with(|f| *f.borrow_mut() = None);
    assert!(done.written.is_empty(), "{done:?}");
    assert_eq!(r.read("a.rs").as_deref(), Some("S1 saved\n"));
    let kept: Vec<String> = std::fs::read_dir(&r.dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("a.rs.coool-recovered-")).collect();
    assert_eq!(kept.len(), 1, "{:?}", std::fs::read_dir(&r.dir).unwrap().map(|e| e.unwrap().file_name()).collect::<Vec<_>>());
    assert_eq!(r.read(&kept[0]).as_deref(), Some("S2 saved at that very moment\n"));
    assert!(done.refused[0].1.contains(&kept[0]), "the person is told where: {done:?}");
}

/// Peer review 3 #4: a folder on the way swapped for a link after the path was checked can't send the write
/// elsewhere.
#[test]
fn a_folder_swapped_for_a_link_never_redirects_a_write() {
    let r = Repo0::new("anc-link");
    r.put("sub/keep.txt", "k\n");
    r.put("sub/x.txt", "x\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    let key = "claude:anc";
    let s = r.snap(key, Kind::Start, 1000);
    std::fs::remove_file(r.dir.join("sub/x.txt")).unwrap();
    let now = r.snap(key, Kind::Rewind, 3000);
    let repo = repo_of(&r.dir).unwrap();
    let files = plan(&repo, &s.commit, &now.tree, &[now.tree.as_str()], &[]).unwrap();
    assert_eq!(files.iter().find(|f| f.rel == "sub/x.txt").map(|f| f.action), Some("recreate"));
    let outside = r.dir.parent().unwrap().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let (d, o) = (r.dir.clone(), outside.clone());
    PHASE.with(|f| {
        *f.borrow_mut() = Some(Box::new(move |phase: &str| {
            if phase == "writing" {
                std::fs::rename(d.join("sub"), d.join("sub-moved")).unwrap();
                std::os::unix::fs::symlink(&o, d.join("sub")).unwrap();
            }
        }))
    });
    let tr = r.trash_fn();
    let done = rs(&repo, &r.dir, &s.tree, &now.tree, &files, &tr);
    PHASE.with(|f| *f.borrow_mut() = None);
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0, "written outside the chat's folder: {done:?}");
}

/// Peer review 3 #10: a file put back keeps its permissions (only the executable bit follows git, never widened for
/// group or other) and its extended attributes (Finder tags).
#[test]
fn a_restored_file_keeps_its_permissions_and_tags() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo0::new("meta");
    let p = r.dir.join("run.sh");
    r.put("run.sh", "v1\n");
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o744)).unwrap();
    let key = "claude:meta";
    let s = r.snap(key, Kind::Start, 1000);
    r.put("run.sh", "v2\n");
    assert!(Command::new("xattr").args(["-w", "com.coool.test-tag", "red"]).arg(&p).status().unwrap().success());
    let now = r.snap(key, Kind::Rewind, 3000);
    let repo = repo_of(&r.dir).unwrap();
    let files = plan(&repo, &s.commit, &now.tree, &[now.tree.as_str()], &[]).unwrap();
    let tr = r.trash_fn();
    let done = rs(&repo, &r.dir, &s.tree, &now.tree, &files, &tr);
    assert_eq!(done.written, vec!["run.sh".to_string()], "{done:?}");
    assert_eq!(r.read("run.sh").as_deref(), Some("v1\n"));
    assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o744);
    let o = Command::new("xattr").args(["-p", "com.coool.test-tag"]).arg(&p).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "red", "the tag is kept");
}

/// Peer review 3 #12: the token covers how each file would be converted (its line-ending attributes): a change to
/// them after the plan was shown asks again.
#[test]
fn the_token_covers_each_files_conversion() {
    let r = Repo0::new("tok-conv");
    let (s, now, files) = turn_on(&r, "claude:tconv", "w.txt", "one\ntwo\n", "three\n");
    let t1 = plan_token(&s.commit, &files, "ctx");
    std::fs::write(r.dir.join(".git/info/attributes"), "*.txt eol=crlf\n").unwrap();
    let repo = repo_of(&r.dir).unwrap();
    let again = plan(&repo, &s.commit, &now.tree, &[now.tree.as_str()], &[]).unwrap();
    assert_ne!(t1, plan_token(&s.commit, &again, "ctx"), "the file would be written with other line endings than shown");
}

/// Peer review 3 #12: "already as it would be" means the bytes on disk, never a cleaned blob id: a file holding the
/// target's LFS pointer instead of its content isn't already rewound.
#[test]
fn already_means_the_same_bytes_on_disk() {
    let installed = std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("git-lfs").is_file()));
    if !installed {
        eprintln!("git-lfs isn't installed: skipped");
        return;
    }
    let r = Repo0::new("already-raw");
    r.git(&["lfs", "install", "--local"]);
    r.put(".gitattributes", "*.bin filter=lfs diff=lfs merge=lfs -text\n");
    let (s, now, files) = turn_on(&r, "claude:araw", "big.bin", "the real content\n", "changed by the agent\n");
    let repo = repo_of(&r.dir).unwrap();
    let pointer = blob(&repo, &entries(&repo, &s.tree, &["big.bin"]).unwrap()["big.bin"].1).unwrap();
    std::fs::write(r.dir.join("big.bin"), &pointer).unwrap();
    let tr = r.trash_fn();
    let done = rs(&repo, &r.dir, &s.tree, &now.tree, &files, &tr);
    assert!(done.already.is_empty(), "{done:?}");
}

/// Peer review 3 #7: two plans whose names hold tabs and line breaks never share a token (each field is
/// length-prefixed); the encoding before this fix gave both the same bytes.
#[test]
fn names_with_tabs_and_line_breaks_never_share_a_token() {
    let f = |p: &str| PlanFile { rel: p.into(), git_path: p.into(), action: "restore", added: 0, removed: 0, binary: false, outside: false, held: false, why: None, now_id: Some(("100644".into(), "abc".into())), conv: String::new() };
    let a = [f("x\t100644 abc\t-\nrestore\ty"), f("z")];
    let b = [f("x"), f("y\t100644 abc\t-\nrestore\tz")];
    // The old encoding: one tab-separated line per path, joined by line breaks.
    let old = |v: &[PlanFile]| {
        let mut l: Vec<String> = v.iter().map(|f| format!("{}\t{}\t{}\t-", f.action, f.git_path, f.now_id.as_ref().map(|(m, i)| format!("{m} {i}")).unwrap())).collect();
        l.sort();
        format!("coool rewind plan\0c1\0ctx\0{}\0{}", v.len(), l.join("\n"))
    };
    assert_eq!(old(&a), old(&b), "the old encoding was ambiguous");
    assert_ne!(plan_token("c1", &a, "ctx"), plan_token("c1", &b, "ctx"));
}

/// Peer review 3 #13: a start checkpoint goes to the turn whose prompt it recorded, even when time alone would give it
/// to the turn before (the first turn's own snapshot failed; the second prompt's app event came 6 s before its
/// transcript time); older checkpoints (no prompt recorded) still go by time.
#[test]
fn a_start_checkpoint_goes_to_the_turn_whose_prompt_it_recorded() {
    let turns = vec![TurnAt::new(100_000, "first"), TurnAt::new(110_000, "second, with   spaces")];
    let mut s2 = snap(104_000, Kind::Start);
    s2.prompt = Some(prompt_key("second,\nwith spaces"));
    let m = match_turns(&turns, &[s2.clone(), snap(108_000, Kind::End)]);
    assert!(m[0].start.is_none(), "{:?}", m[0]);
    assert_eq!(m[1].start.as_ref().map(|s| s.ts), Some(104_000));
    // The same snapshot without its prompt (the rule before): the nearer prompt takes it.
    let m = match_turns(&at(&[100_000, 110_000]), &[snap(104_000, Kind::Start)]);
    assert_eq!(m[0].start.as_ref().map(|s| s.ts), Some(104_000));
    // Recorded with the commit, read back from the ref.
    let r = Repo0::new("prompt-key");
    r.put("a.txt", "a\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    snapshot_for(&r.dir, "claude:pk", Kind::Start, 1000, &Limits::default(), true, Some("second, with spaces")).unwrap();
    let l = list(&r.dir, "claude:pk");
    assert_eq!(l[0].prompt, s2.prompt);
    assert!(l[0].head.len() >= 40, "{:?}", l[0]);
    // Many turns: one pass.
    let many: Vec<TurnAt> = (0..20_000u64).map(|i| TurnAt::from(i * 60_000)).collect();
    let snaps: Vec<Snap> = (0..20_000u64).flat_map(|i| [snap(i * 60_000 - i.min(1) * 500, Kind::Start), snap(i * 60_000 + 30_000, Kind::End)]).collect();
    let t = std::time::Instant::now();
    let m = match_turns(&many, &snaps);
    assert!(m.iter().all(|x| x.start.is_some() && x.end.is_some()));
    assert!(t.elapsed() < std::time::Duration::from_secs(2), "{:?}", t.elapsed());
}

/// Peer review 3 #9: when coool can't record what it is about to do, it stops before touching the next file (a crash
/// then can't leave a change Undo doesn't know of).
#[test]
fn a_rewind_stops_when_it_cant_record_its_progress() {
    let r = Repo0::new("no-record");
    let key = "claude:norec";
    let (s, e) = one_turn(&r, key);
    let repo = repo_of(&r.dir).unwrap();
    let before = r.snap(key, Kind::Rewind, 3000);
    let files = plan(&repo, &s.commit, &before.tree, &[e.tree.as_str()], &[]).unwrap();
    let tr = r.trash_fn();
    let mut n = 0;
    // The first path's "started" and outcome are recorded; then the disk is full.
    let done = restore(&repo, &r.dir, &s.tree, &before.tree, &files, &mut |_, _| {
        n += 1;
        if n > 2 { Err("the disk is full".into()) } else { Ok(()) }
    }, &tr);
    assert_eq!(done.written.len() + done.trashed.len(), 1, "{done:?}");
    assert_eq!(done.failed.len(), 2, "{done:?}");
    assert!(done.failed.iter().all(|(_, w)| w.contains("couldn't record")), "{done:?}");
    assert!(done.retry);
}

/// Peer review 3 #9: a Trash coool was in the middle of when it stopped: the file still waiting under its held name
/// is never written over or duplicated by Undo, and said.
#[test]
fn undo_leaves_a_file_still_waiting_for_the_trash() {
    let r = Repo0::new("held");
    let key = "claude:held";
    let (s, e) = one_turn(&r, key);
    let repo = repo_of(&r.dir).unwrap();
    let before = r.snap(key, Kind::Rewind, 3000);
    let files = plan(&repo, &s.commit, &before.tree, &[e.tree.as_str()], &[]).unwrap();
    // The rewind renamed made.rs to its held name and stopped there.
    let held = super::rewind::held_name(std::ffi::OsStr::new("made.rs"));
    std::fs::rename(r.dir.join("made.rs"), r.dir.join(&held)).unwrap();
    let mut paths = to_record(&files);
    for p in &mut paths {
        p.done = Some(if p.path == "made.rs" { "started" } else { "left" }.into());
    }
    let tr = r.trash_fn();
    let d = ud(&repo, &r.dir, &before.tree, &s.tree, Some(&paths), &tr);
    assert!(d.written.is_empty(), "{d:?}");
    assert!(d.refused.iter().any(|(p, w)| p == "made.rs" && w.contains(&*held.to_string_lossy())), "{d:?}");
    assert_eq!(std::fs::read_to_string(r.dir.join(&held)).unwrap(), "m\n");
}

/// Peer review 3 #14: an Undo tried again acts only on the paths it hasn't put back yet: one it did put back, then
/// changed again by the person, is left as it is.
#[test]
fn a_retried_undo_acts_only_on_what_it_hasnt_done() {
    let r = Repo0::new("undo-retry");
    let key = "claude:uretry";
    let (s, e) = one_turn(&r, key);
    let repo = repo_of(&r.dir).unwrap();
    let before = r.snap(key, Kind::Rewind, 3000);
    let files = plan(&repo, &s.commit, &before.tree, &[e.tree.as_str()], &[]).unwrap();
    let tr = r.trash_fn();
    let done = rs(&repo, &r.dir, &s.tree, &before.tree, &files, &tr);
    let mut paths = recorded(&files, &done);
    // The first Undo put a.rs back (a2) and couldn't do the rest.
    let first = ud(&repo, &r.dir, &before.tree, &s.tree, Some(&paths.iter().filter(|p| p.path == "a.rs").cloned().collect::<Vec<_>>()), &tr);
    assert_eq!(first.written, vec!["a.rs".to_string()]);
    for p in &mut paths {
        if p.path == "a.rs" {
            p.undone = Some("written".into());
        }
    }
    // The person deliberately puts a.rs back to a1; the retry must not undo that again.
    r.put("a.rs", "a1\n");
    let d = ud(&repo, &r.dir, &before.tree, &s.tree, Some(&paths), &tr);
    assert_eq!(r.read("a.rs").as_deref(), Some("a1\n"), "{d:?}");
    assert!(!d.outcome.iter().any(|(p, _)| p == "a.rs"), "{d:?}");
    assert_eq!(r.read("made.rs").as_deref(), Some("m\n"), "the rest goes back");
}

#[test]
fn every_git_call_runs_without_automatic_maintenance() {
    for cfg in [Cfg::Own, Cfg::Person] {
        let c = command(Path::new("."), &["status"], &[], cfg);
        let a: Vec<String> = c.get_args().map(|s| s.to_string_lossy().into_owned()).collect();
        assert!(crate::gitcfg::has_all(&a), "{a:?}");
    }
}

/// Whether the repository has an object holding exactly `content` (as a blob).
fn has_blob(r: &Repo0, content: &str) -> bool {
    let tmp = r.dir.parent().unwrap().join("probe");
    std::fs::write(&tmp, content).unwrap();
    let id = Command::new("git").arg("-C").arg(&r.dir).args(["hash-object", "--no-filters"]).arg(&tmp).output().unwrap();
    let id = String::from_utf8_lossy(&id.stdout).trim().to_string();
    Command::new("git").arg("-C").arg(&r.dir).args(["cat-file", "-e", &id]).stderr(Stdio::null()).status().unwrap().success()
}

/// Peer review (OpenCode chats phase 3) #3: an ACP chat's checkpoint never hashes a secret-named file into the
/// repository (tracked and changed, or untracked), and lists it as left out; a Claude chat's still records it.
#[test]
fn an_acp_chats_checkpoints_leave_secret_files_out_of_git() {
    let r = Repo0::new("acp-secrets");
    r.put("a.rs", "a1\n");
    r.put("credentials.json", "{\"old\": 1}\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    r.put("a.rs", "a2\n");
    r.put("credentials.json", "TOPSECRET-tracked\n");
    r.put(".env", "TOPSECRET-untracked\n");
    r.put("sub/id_ed25519", "TOPSECRET-key\n");
    let repo = repo_of(&r.dir).unwrap();
    let s = r.snap("opencode:sec", Kind::Start, 1000);
    for c in ["TOPSECRET-tracked\n", "TOPSECRET-untracked\n", "TOPSECRET-key\n"] {
        assert!(!has_blob(&r, c), "{c:?} hashed for an ACP chat");
    }
    assert!(has_blob(&r, "a2\n"), "ordinary changes are still recorded");
    let tree = r.git(&["ls-tree", "-r", "--name-only", &s.tree]);
    assert!(tree.lines().any(|l| l == "a.rs") && !tree.lines().any(|l| l == "credentials.json" || l == ".env" || l.ends_with("id_ed25519")), "{tree}");
    let o = omitted_of(&repo, &s.commit).unwrap();
    for p in ["credentials.json", ".env", "sub/id_ed25519"] {
        assert_eq!(o.there_then(p), Some(true), "{p} not covered");
    }
    // The person's own index is untouched.
    assert!(r.git(&["ls-files"]).lines().any(|l| l == "credentials.json"));
    // A rewind from it leaves them: a later snapshot of the chat omits them too, so there is nothing to act on.
    r.put("a.rs", "a3\n");
    let now = r.snap("opencode:sec", Kind::Rewind, 2000);
    let files = plan(&repo, &s.commit, &now.tree, &[], &[]).unwrap();
    assert!(files.iter().all(|f| f.rel == "a.rs"), "{files:?}");
    assert!(acp_key("opencode:x") && acp_key("antigravity:x") && !acp_key("claude:x") && !acp_key("codex:x") && !acp_key("pending"));
    // A Claude chat's checkpoint is unchanged: the files go into it.
    let c = r.snap("claude:sec", Kind::Start, 3000);
    let tree = r.git(&["ls-tree", "-r", "--name-only", &c.tree]);
    assert!(tree.lines().any(|l| l == "credentials.json") && tree.lines().any(|l| l == ".env"), "{tree}");
    assert!(has_blob(&r, "TOPSECRET-tracked\n") && has_blob(&r, "TOPSECRET-untracked\n"));
}

/// Peer review (OpenCode chats phase 3) #9: an ACP chat's rewind holds protected paths (a protected name at any depth,
/// the core.hooksPath folder) in its preview, its apply and its Undo; a Claude chat's rewind is unchanged.
#[test]
fn an_acp_chats_rewind_holds_protected_paths() {
    let r = Repo0::new("acp-held");
    let key = "opencode:held";
    r.git(&["config", "core.hooksPath", "myhooks"]);
    r.put("a.rs", "x1\n");
    r.put("AGENTS.md", "n1\n");
    r.put("deep/CLAUDE.md", "d1\n");
    r.put("myhooks/post-checkout", "h1\n");
    // A nested repository whose hooks folder lies outside it, in the project (final review, finding 7).
    r.put("vendor/hooks/pre-commit", "v1\n");
    r.git(&["init", "-q", "vendor/lib"]);
    r.git(&["-C", "vendor/lib", "config", "core.hooksPath", "../hooks"]);
    r.git(&["add", "a.rs", "AGENTS.md", "deep", "myhooks", "vendor/hooks"]);
    r.git(&["commit", "-qm", "base"]);
    let s = r.snap(key, Kind::Start, 1000);
    for (p, v) in [("a.rs", "x2\n"), ("AGENTS.md", "n2\n"), ("deep/CLAUDE.md", "d2\n"), ("myhooks/post-checkout", "h2\n"), ("vendor/hooks/pre-commit", "v2\n")] {
        r.put(p, v);
    }
    let e = r.snap(key, Kind::End, 2000);
    let before = r.snap(key, Kind::Rewind, 3000);
    let repo = repo_of(&r.dir).unwrap();
    let held = Held::new(&r.dir);
    let protected = ["AGENTS.md", "deep/CLAUDE.md", "myhooks/post-checkout", "vendor/hooks/pre-commit"];
    // Preview.
    let shown = plan_held(&repo, &s.commit, &before.tree, &[e.tree.as_str()], &[], Some(&held)).unwrap();
    for p in protected {
        let f = shown.iter().find(|f| f.rel == p).unwrap_or_else(|| panic!("{p}: {shown:?}"));
        assert!(f.held && f.action == "leave" && f.why.as_deref().is_some_and(|w| w.contains("held")), "{f:?}");
    }
    assert!(shown.iter().any(|f| f.rel == "a.rs" && f.action == "restore" && !f.held));
    // Claude: the same delta is restored as before.
    let unheld = plan(&repo, &s.commit, &before.tree, &[e.tree.as_str()], &[]).unwrap();
    assert!(unheld.iter().all(|f| f.action == "restore" && !f.held), "{unheld:?}");
    assert_ne!(plan_token(&s.commit, &shown, "c"), plan_token(&s.commit, &unheld, "c"));
    // Apply: held even when handed a plan that says restore.
    let tr = r.trash_fn();
    let done = restore_held(&repo, &r.dir, &s.tree, &before.tree, &unheld, &mut |_, _| Ok(()), &tr, Some(&held));
    assert_eq!(done.written, vec!["a.rs".to_string()], "{done:?}");
    for p in protected {
        assert!(done.refused.iter().any(|(x, w)| x == p && w.contains("held")), "{p}: {done:?}");
    }
    assert_eq!(r.read("a.rs").as_deref(), Some("x1\n"));
    assert_eq!(r.read("AGENTS.md").as_deref(), Some("n2\n"));
    assert_eq!(r.read("myhooks/post-checkout").as_deref(), Some("h2\n"));
    assert_eq!(r.read("vendor/hooks/pre-commit").as_deref(), Some("v2\n"));
    // Undo: a record that lists the protected paths as written (a Claude-style rewind) leaves them too.
    r.put("a.rs", "x2\n");
    let done = rs(&repo, &r.dir, &s.tree, &before.tree, &unheld, &tr);
    assert_eq!(r.read("AGENTS.md").as_deref(), Some("n1\n"), "Claude: restored");
    let paths = recorded(&unheld, &done);
    let u = undo_held(&repo, &r.dir, &before.tree, &s.tree, Some(&paths), true, &mut |_, _| Ok(()), &tr, Some(&held)).unwrap();
    assert_eq!(u.written, vec!["a.rs".to_string()], "{u:?}");
    assert!(!u.retry);
    assert_eq!(r.read("a.rs").as_deref(), Some("x2\n"));
    assert_eq!(r.read("AGENTS.md").as_deref(), Some("n1\n"), "held by the ACP Undo");
    assert_eq!(r.read("vendor/hooks/pre-commit").as_deref(), Some("v1\n"), "held by the ACP Undo");
    // Claude's Undo puts it back.
    let u = ud(&repo, &r.dir, &before.tree, &s.tree, Some(&paths.into_iter().filter(|p| p.path == "AGENTS.md").collect::<Vec<_>>()), &tr);
    assert_eq!(u.written, vec!["AGENTS.md".to_string()], "{u:?}");
    assert_eq!(r.read("AGENTS.md").as_deref(), Some("n2\n"));
}

/// Peer review (oc5), finding 2: where the folder's repositories' hooks can't all be known (here a nested `.git`,
/// inside `target`, git can't answer for), an ACP chat's rewind refuses in its preview, its apply and its Undo, and
/// says why; a Claude chat's rewind is unchanged.
#[test]
fn an_acp_chats_rewind_refuses_where_the_hooks_are_unknown() {
    let r = Repo0::new("acp-unknown");
    r.put("a.rs", "x1\n");
    r.git(&["add", "a.rs"]);
    r.git(&["commit", "-qm", "base"]);
    let s = r.snap("opencode:unknown", Kind::Start, 1000);
    r.put("a.rs", "x2\n");
    r.put("target/dep/.git", "gitdir: nowhere\n");
    let before = r.snap("opencode:unknown", Kind::Rewind, 2000);
    let repo = repo_of(&r.dir).unwrap();
    let held = Held::new(&r.dir);
    let why = held.refusal().expect("refused").to_string();
    assert!(why.contains("git couldn't answer") && why.contains("target/dep"), "{why}");
    let e = plan_held(&repo, &s.commit, &before.tree, &[], &[], Some(&held)).unwrap_err().to_string();
    assert_eq!(e, why);
    let unheld = plan(&repo, &s.commit, &before.tree, &[], &[]).unwrap();
    assert!(unheld.iter().any(|f| f.rel == "a.rs" && f.action == "restore"), "Claude: as before");
    let tr = r.trash_fn();
    let done = restore_held(&repo, &r.dir, &s.tree, &before.tree, &unheld, &mut |_, _| Ok(()), &tr, Some(&held));
    assert!(done.written.is_empty() && !done.failed.is_empty(), "{done:?}");
    assert_eq!(r.read("a.rs").as_deref(), Some("x2\n"));
    assert_eq!(undo_held(&repo, &r.dir, &before.tree, &s.tree, None, false, &mut |_, _| Ok(()), &tr, Some(&held)).unwrap_err(), why);
}

/// The command wall's temp folders (`.coool-tmp`) are never in a checkpoint: skipped by coool's own filter, and
/// ignored by git through coool's `.gitignore` in it (nothing in `.git` written).
#[test]
fn the_command_temp_folder_is_never_in_a_checkpoint() {
    let r = Repo0::new("work-tmp");
    r.put("a.rs", "a1\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    // No ignore at all: coool's filter alone.
    r.put(".coool-tmp/0123456789abcdef/cache/pip/x.whl", "WORK-TMP-CONTENT\n");
    r.put("a.rs", "a2\n");
    for (key, at) in [("opencode:work", 1000), ("claude:work", 1500)] {
        let s = r.snap(key, Kind::Start, at);
        let tree = r.git(&["ls-tree", "-r", "--name-only", &s.tree]);
        assert!(!tree.contains(".coool-tmp") && !has_blob(&r, "WORK-TMP-CONTENT\n"), "{tree}");
        let o = omitted_of(&repo_of(&r.dir).unwrap(), &s.commit).unwrap();
        assert_ne!(o.there_then(".coool-tmp/0123456789abcdef/cache/pip/x.whl"), Some(true), "not listed as not covered");
    }
    // coool's `.gitignore`: git ignores it by itself.
    r.put(".coool-tmp/.gitignore", &crate::chat::walls::work_tmp_gitignore());
    assert!(r.git(&["status", "--porcelain", "--untracked-files=all"]).lines().all(|l| !l.contains(".coool-tmp")));
    assert!(!r.dir.join(".git/info/exclude").exists() || !std::fs::read_to_string(r.dir.join(".git/info/exclude")).unwrap().contains("coool"));
    use crate::chat::walls::{in_work_tmp, in_work_tmp_at};
    assert!(in_work_tmp(".coool-tmp/") && in_work_tmp(".coool-tmp") && !in_work_tmp("sub/.coool-tmp/x") && !in_work_tmp("coool-tmp/x") && !in_work_tmp("notes .coool-tmp/draft.txt"));
    assert!(in_work_tmp_at("sub/.coool-tmp/x", "sub/") && !in_work_tmp_at(".coool-tmp/x", "sub/"));
}

/// Peer review (oc5), finding 6: an ordinary file whose path merely contains `.coool-tmp` (`notes .coool-tmp/…`, a
/// nested `sub/.coool-tmp/…`) is in the checkpoint; only the folder's own `.coool-tmp` is left out.
#[test]
fn only_the_folders_own_temp_folder_is_left_out_of_a_checkpoint() {
    let r = Repo0::new("work-tmp-names");
    r.put("a.rs", "a1\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    r.put("notes .coool-tmp/draft.txt", "DRAFT\n");
    r.put("sub/.coool-tmp/x.txt", "NESTED\n");
    r.put(".coool-tmp/0123456789abcdef/y", "WORK\n");
    let s = r.snap("opencode:names", Kind::Start, 1000);
    let tree = r.git(&["ls-tree", "-r", "--name-only", &s.tree]);
    assert!(tree.contains("notes .coool-tmp/draft.txt") && tree.contains("sub/.coool-tmp/x.txt"), "{tree}");
    assert!(!tree.lines().any(|l| l.starts_with(".coool-tmp/")) && !has_blob(&r, "WORK\n"), "{tree}");
}
