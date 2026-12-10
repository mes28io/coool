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

fn snap(ts: u64, kind: Kind) -> Snap {
    Snap { ts, kind, commit: format!("c{ts}"), tree: format!("t{ts}"), head: "-".into(), refname: ref_name("claude:x", ts, kind) }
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
    let m = match_turns(&[100, 200, 300], &v);
    assert_eq!(m[0].start.as_ref().unwrap().ts, 98);
    assert_eq!(m[0].end.as_ref().unwrap().ts, 150);
    assert_eq!(m[1].start.as_ref().unwrap().ts, 199);
    assert_eq!(m[1].end.as_ref().unwrap().ts, 260);
    // No start snapshot for the third: the second's end stands in; no end yet.
    assert_eq!(m[2].start.as_ref().unwrap().ts, 260);
    assert!(m[2].end.is_none());
    let (t, later) = target_for(&[100, 200, 300], &v, 2).unwrap();
    assert_eq!(t.ts, 199);
    assert_eq!(later.iter().map(|s| s.ts).collect::<Vec<_>>(), vec![260, 270]);
}

#[test]
fn the_rule_for_each_path() {
    let later: HashSet<String> = ["made.txt".to_string()].into();
    let modes: HashMap<String, (String, String)> = [("link".to_string(), ("120000".to_string(), "x".to_string())), ("a.txt".to_string(), ("100644".to_string(), "y".to_string()))].into();
    let d = |s: char, p: &str| Delta { status: s, path: p.into() };
    assert_eq!(decide(&d('M', "a.txt"), &later, &modes, true), Act::Write);
    assert_eq!(decide(&d('D', "a.txt"), &later, &modes, false), Act::Write);
    assert!(matches!(decide(&d('D', "a.txt"), &later, &modes, true), Act::Leave(_)), "there but ignored now");
    assert_eq!(decide(&d('A', "made.txt"), &later, &modes, true), Act::Delete);
    assert!(matches!(decide(&d('A', "mine.txt"), &later, &modes, true), Act::Leave(_)), "made after the last checkpoint");
    assert!(matches!(decide(&d('M', "link"), &later, &modes, true), Act::Leave(_)));
    assert!(matches!(decide(&d('T', "a.txt"), &later, &modes, true), Act::Leave(_)));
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
    let (target, later) = target_for(&[1000], &snaps, 1).unwrap();
    assert_eq!(target.commit, s1.commit);
    let later_trees: Vec<&str> = later.iter().filter(|s| s.kind != Kind::Rewind).map(|s| s.tree.as_str()).collect();
    let pairs = outside_pairs(&[1000], &snaps, target.ts, &now.tree);
    let pairs: Vec<(&str, &str)> = pairs.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let files = plan(&repo, &target.tree, &now.tree, &later_trees, &pairs).unwrap();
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
    let done = restore(&repo, &r.dir, &target.tree, &files, &tr);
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
    // Undo rewind: back to the snapshot taken right before it.
    let back = r.snap(key, Kind::Start, 4000);
    // Files the rewind recreated go again: they are in its target and not in what it replaced.
    let undo = plan(&repo, &now.tree, &back.tree, &[&target.tree], &[]).unwrap();
    assert_eq!(undo.iter().find(|f| f.rel == "gone.txt").map(|f| f.action), Some("delete"));
    let d = restore(&repo, &r.dir, &now.tree, &undo, &tr);
    assert!(d.refused.is_empty(), "{:?}", d.refused);
    assert_eq!(r.read("a.txt").as_deref(), Some("a2\n"));
    assert_eq!(r.read("made.txt").as_deref(), Some("new\n"));
    assert_eq!(r.read("gone.txt"), None);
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
    let files = plan(&repo, &s.tree, &now.tree, &[], &[]).unwrap();
    assert_eq!(files.iter().map(|f| (f.rel.as_str(), f.action)).collect::<Vec<_>>(), vec![("x.txt", "restore")]);
    let tr = r.trash_fn();
    restore(&repo, &app, &s.tree, &files, &tr);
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
