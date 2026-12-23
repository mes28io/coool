//! Rewind, fork and checkpoints against the real CLIs (APP_SPEC "Checkpoints and rewind", CHAT_SPEC "Carrying a chat
//! on"), driven through the hub as the app drives them. They spend a little of the logged-in accounts (smallest
//! models, secret-word prompts), so they are ignored:
//!
//! ```sh
//! COOOL_LIVE_DIR=/tmp/coool-real-x cargo test -p coool-core --test rewind_live -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Each test makes its own git repository under `COOOL_LIVE_DIR`.

use coool_core::changes::{now_ms, record};
use coool_core::chat::{ChatEventKind, ChatOptions, Fork};
use coool_core::checkpoints::rewind as rw;
use coool_core::checkpoints::{self as cp, Kind, Limits};
use coool_core::hub::Hub;
use coool_core::model::Provider;
use std::path::{Path, PathBuf};
use std::process::Command;
use coool_core::hublock::HubMutex;
use std::thread;
use std::time::{Duration, Instant};

const CODEX_MODEL: &str = "gpt-5.6-luna";

fn base() -> PathBuf {
    let d = PathBuf::from(std::env::var("COOOL_LIVE_DIR").expect("set COOOL_LIVE_DIR to an empty scratch folder"));
    std::fs::create_dir_all(&d).unwrap();
    d.canonicalize().unwrap()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// A new repository `name` under the base, with one commit.
fn repo(name: &str) -> PathBuf {
    let d = base().join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    git(&d, &["init", "-q"]);
    std::fs::write(d.join("README"), "scratch\n").unwrap();
    git(&d, &["add", "-A"]);
    git(&d, &["commit", "-qm", "init"]);
    d
}

fn hub() -> HubMutex {
    let mut h = Hub::new(Duration::from_secs(600));
    h.set_own_sessions_file(None);
    h.set_client_name(coool_core::origin::TEST_CLIENT_NAME);
    HubMutex::new(h)
}

fn opts(provider: Provider, cwd: &Path) -> ChatOptions {
    let (model, mode) = match provider {
        Provider::Claude => ("haiku", "bypassPermissions"),
        Provider::Codex => (CODEX_MODEL, "never"),
        p @ (Provider::OpenCode | Provider::Antigravity) => panic!("no live rewind test for {p:?}: it can't rewind"),
    };
    ChatOptions { provider, cwd: cwd.to_string_lossy().into_owned(), resume: None, model: Some(model.into()), permission_mode: Some(mode.into()), ladder: None, context: None, account: None, fork: None, safe_commands: None, effort: None, ultracode: None }
}

/// One chat's events as they come.
struct Watch {
    id: usize,
    seq: u64,
    all: Vec<ChatEventKind>,
}

impl Watch {
    fn new(id: usize) -> Self {
        Self { id, seq: 0, all: Vec::new() }
    }

    fn until(&mut self, hub: &HubMutex, secs: u64, what: &str, pred: impl Fn(&ChatEventKind) -> bool) -> ChatEventKind {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            {
                let h = hub.lock().unwrap();
                let (evs, _) = h.chat(self.id).unwrap().events_since(self.seq);
                for e in evs {
                    self.seq = e.seq;
                    if !matches!(e.kind, ChatEventKind::TextDelta { .. } | ChatEventKind::ThinkingDelta { .. } | ChatEventKind::State { .. }) {
                        println!("[{}] {}", self.id, serde_json::to_string(&e.kind).unwrap().chars().take(300).collect::<String>());
                    }
                    self.all.push(e.kind.clone());
                    if pred(&e.kind) {
                        return e.kind;
                    }
                }
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn ready(&mut self, hub: &HubMutex) {
        self.until(hub, 90, "ready", |e| matches!(e, ChatEventKind::Ready { .. }));
    }

    /// Sends `text` and waits for the turn's end: (fork point, the turn's assistant text).
    fn turn(&mut self, hub: &HubMutex, text: &str) -> (Option<String>, String) {
        let from = self.all.len();
        hub.lock().unwrap().chat_mut(self.id).unwrap().send(text).unwrap();
        let ok = matches!(self.until(hub, 300, "turn_end", |e| matches!(e, ChatEventKind::TurnEnd { .. })), ChatEventKind::TurnEnd { ok: true, .. });
        assert!(ok, "turn failed");
        let mut fp = None;
        let mut said = String::new();
        for e in &self.all[from..] {
            match e {
                ChatEventKind::ForkPoint { at } => fp = Some(at.clone()),
                ChatEventKind::AssistantMessage { text, parent_tool_id: None, .. } => {
                    said.push_str(text);
                    said.push('\n');
                }
                _ => {}
            }
        }
        println!("[{}] >>> {text}\n[{}] <<< {}", self.id, self.id, said.trim());
        (fp, said)
    }
}

fn session(hub: &HubMutex, id: usize) -> String {
    hub.lock().unwrap().chat(id).unwrap().session_id().expect("session id")
}

fn find(dir: &Path, suffix: &str, depth: usize) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() && depth > 0 {
            if let Some(f) = find(&p, suffix, depth - 1) {
                return Some(f);
            }
        } else if p.file_name().is_some_and(|n| n.to_string_lossy().ends_with(suffix)) {
            return Some(p);
        }
    }
    None
}

/// The session's transcript (Claude Code) or rollout (Codex).
fn transcript(provider: Provider, sid: &str) -> PathBuf {
    let home = dirs::home_dir().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let f = match provider {
            Provider::Claude => find(&home.join(".claude/projects"), &format!("{sid}.jsonl"), 1),
            Provider::Codex => find(&home.join(".codex/sessions"), &format!("{sid}.jsonl"), 3),
            Provider::OpenCode | Provider::Antigravity => None,
        };
        if let Some(f) = f {
            return f;
        }
        assert!(Instant::now() < deadline, "no transcript for {sid}");
        thread::sleep(Duration::from_millis(200));
    }
}

/// The chat's turns as the Changes reader sees them (what the app's rewind matches `at` against). A Codex rollout is
/// read as its thread's whole history (`coool_core::rollout`).
fn turns(provider: Provider, path: &Path, cwd: &Path) -> Vec<record::Turn> {
    let kind = if provider == Provider::Claude { record::Kind::Claude } else { record::Kind::Codex };
    let mut r = record::Reader::new(kind, None, cwd);
    r.feed(&history(provider, path));
    r.turns
}

fn history(provider: Provider, path: &Path) -> Vec<u8> {
    match provider {
        Provider::Claude => std::fs::read(path).unwrap(),
        Provider::Codex => coool_core::rollout::read(path).unwrap(),
        Provider::OpenCode | Provider::Antigravity => Vec::new(),
    }
}

/// The Codex thread `sid` as the hub lists it: (its rows in the session list, the transcript it gives for it), once
/// the hub has seen `files` rollouts of the thread.
fn listed(sid: &str, files: usize) -> (usize, PathBuf) {
    let mut h = Hub::new(Duration::from_secs(3600));
    h.set_own_sessions_file(None);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let all = h.refresh(false);
        let on_disk = codex_files(sid).len();
        if !h.loading() && on_disk >= files {
            let rows = all.iter().filter(|s| s.provider == Provider::Codex && s.id == sid).count();
            if let Some(p) = h.transcript_path(Provider::Codex, sid, None) {
                return (rows, p);
            }
        }
        assert!(Instant::now() < deadline, "the hub doesn't list {sid} ({on_disk} files)");
        thread::sleep(Duration::from_millis(300));
    }
}

/// Every rollout file of Codex thread `sid` (its first and its segments).
fn codex_files(sid: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let root = dirs::home_dir().unwrap().join(".codex/sessions");
    let sub = |p: &Path| -> Vec<PathBuf> { std::fs::read_dir(p).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default() };
    for y in sub(&root) {
        for m in sub(&y) {
            for d in sub(&m) {
                out.extend(sub(&d).into_iter().filter(|p| coool_core::rollout::thread_of(p).as_deref() == Some(sid)));
            }
        }
    }
    out
}

/// Rewinds chat `id` (thread `sid`) to before the turn whose prompt is at `ts`, as the app does, and waits for Codex.
fn codex_rewind(hub: &HubMutex, id: usize, _sid: &str, path: &Path, ts: u64) {
    let cut = rw::codex_cut(&history(Provider::Codex, path), ts).expect("cut");
    println!("codex_cut = {cut:?}");
    assert!(cut.paginated);
    let ticket = Hub::rewind_chat_in(hub, id, cut.turn.as_deref().expect("turn id")).unwrap().expect("a Codex rewind has a ticket");
    let deadline = Instant::now() + Duration::from_secs(60);
    let outcome = loop {
        if let Some(r) = coool_core::chat::take_revert_outcome(ticket) {
            break r;
        }
        assert!(Instant::now() < deadline, "no thread/revert answer");
        thread::sleep(Duration::from_millis(100));
    };
    println!("thread/revert outcome: {outcome:?}");
    assert_eq!(outcome, Ok(()));
}

fn knows(said: &str, w: &str) -> bool {
    said.to_uppercase().contains(w)
}

const ASK: &str = "List every secret word I have asked you to remember in this conversation, in capitals, separated by spaces. If none, say NONE. Nothing else.";

/// Item 1: a Codex rewind as the app does it: the turn id from the rollout (`codex_cut`), a restart that resumes the
/// thread and sends `thread/revert` before anything else; the thread forgets the later turn.
#[test]
#[ignore]
fn live_codex_rewind() {
    let d = repo("codex-rewind");
    let hub = hub();
    let id = Hub::start_chat_in(&hub, opts(Provider::Codex, &d)).unwrap();
    let mut w = Watch::new(id);
    w.ready(&hub);
    let (fp1, _) = w.turn(&hub, "Remember the secret word ALPHA. Reply with just OK.");
    let (fp2, _) = w.turn(&hub, "Remember the secret word BETA. Reply with just OK.");
    let sid = session(&hub, id);
    let path = transcript(Provider::Codex, &sid);
    let bytes = std::fs::read(&path).unwrap();
    let ts = turns(Provider::Codex, &path, &d);
    println!("rollout {}\nturns {:?}\nfork points {fp1:?} {fp2:?}", path.display(), ts.iter().map(|t| (t.ts, t.prompt.clone())).collect::<Vec<_>>());
    assert_eq!(ts.len(), 2);
    let cut = rw::codex_cut(&bytes, ts[1].ts).expect("cut");
    println!("codex_cut(turn 2) = {cut:?}");
    assert!(cut.paginated, "a new thread is paginated");
    assert_eq!(cut.turn, fp2, "the rollout's turn id is the turn's id");
    let first = rw::codex_cut(&bytes, ts[0].ts).unwrap();
    assert_eq!(first.turn, fp1);

    codex_rewind(&hub, id, &sid, &path, ts[1].ts);
    assert_eq!(session(&hub, id), sid, "same thread");
    w.ready(&hub);
    w.turn(&hub, "Remember the secret word GAMMA. Reply with just OK.");
    // Codex wrote a second file for the thread: the hub lists it once, and its Changes are ALPHA, GAMMA.
    let (rows, seg) = listed(&sid, 2);
    println!("after the first rewind: files {:?}, listed {rows}x, transcript {}", codex_files(&sid), seg.display());
    assert_eq!(rows, 1, "one row for the thread");
    assert_ne!(seg, path, "the newest file");
    let after = turns(Provider::Codex, &seg, &d);
    println!("Changes after the first rewind: {:?}", after.iter().map(|t| t.prompt.clone()).collect::<Vec<_>>());
    assert_eq!(after.len(), 2);
    assert!(after[0].prompt.contains("ALPHA") && after[1].prompt.contains("GAMMA"));

    // A second rewind on the same chat: before GAMMA (a turn in the new file; the cut needs the whole history).
    codex_rewind(&hub, id, &sid, &seg, after[1].ts);
    w.ready(&hub);
    let (_, said) = w.turn(&hub, ASK);
    assert!(knows(&said, "ALPHA") && !knows(&said, "BETA") && !knows(&said, "GAMMA"), "after the second rewind: {said}");
    let (rows, seg2) = listed(&sid, 3);
    println!("after the second rewind: files {:?}, listed {rows}x, transcript {}", codex_files(&sid), seg2.display());
    assert_eq!(rows, 1);
    let after = turns(Provider::Codex, &seg2, &d);
    println!("Changes after the second rewind: {:?}", after.iter().map(|t| t.prompt.clone()).collect::<Vec<_>>());
    assert_eq!(after.len(), 2);
    assert!(after[0].prompt.contains("ALPHA") && after[1].prompt.contains("List every secret word"));
    println!("thread to delete: {sid}");
    hub.lock().unwrap().kill_all();
}

/// Item 2: a Codex fork through turn 1 knows only turn 1; the source thread is untouched and goes on as it was.
#[test]
#[ignore]
fn live_codex_fork() {
    let d = repo("codex-fork");
    let hub = hub();
    let src = Hub::start_chat_in(&hub, opts(Provider::Codex, &d)).unwrap();
    let mut w = Watch::new(src);
    w.ready(&hub);
    let (fp1, _) = w.turn(&hub, "Remember the secret word ALPHA. Reply with just OK.");
    w.turn(&hub, "Remember the secret word BETA. Reply with just OK.");
    let sid = session(&hub, src);
    let path = transcript(Provider::Codex, &sid);
    let before = std::fs::read(&path).unwrap();

    let mut o = opts(Provider::Codex, &d);
    o.resume = Some(sid.clone());
    o.fork = Some(Fork { at: fp1.clone() });
    let f = Hub::start_chat_in(&hub, o).unwrap();
    let mut wf = Watch::new(f);
    wf.ready(&hub);
    let fsid = session(&hub, f);
    println!("source {sid} fork {fsid} (at {fp1:?})");
    assert_ne!(fsid, sid);
    let (_, said) = wf.turn(&hub, ASK);
    assert!(knows(&said, "ALPHA") && !knows(&said, "BETA"), "fork: {said}");
    let after = std::fs::read(&path).unwrap();
    assert_eq!(before, after, "the fork wrote nothing to the source's rollout");
    let (_, said) = w.turn(&hub, ASK);
    assert!(knows(&said, "ALPHA") && knows(&said, "BETA"), "source: {said}");
    hub.lock().unwrap().kill_all();
}

/// Item 3: a Claude Code fork at turn 1 knows only turn 1; the original session is untouched and goes on as it was.
#[test]
#[ignore]
fn live_claude_fork() {
    let d = repo("claude-fork");
    let hub = hub();
    let src = Hub::start_chat_in(&hub, opts(Provider::Claude, &d)).unwrap();
    let mut w = Watch::new(src);
    let (fp1, _) = w.turn(&hub, "Remember the secret word ALPHA. Reply with just OK.");
    w.turn(&hub, "Remember the secret word BETA. Reply with just OK.");
    let sid = session(&hub, src);
    let path = transcript(Provider::Claude, &sid);
    let before = std::fs::read(&path).unwrap();

    let mut o = opts(Provider::Claude, &d);
    o.resume = Some(sid.clone());
    o.fork = Some(Fork { at: fp1.clone() });
    let f = Hub::start_chat_in(&hub, o).unwrap();
    let mut wf = Watch::new(f);
    let (_, said) = wf.turn(&hub, ASK);
    let fsid = session(&hub, f);
    println!("source {sid} fork {fsid} (at {fp1:?})");
    assert_ne!(fsid, sid);
    assert!(knows(&said, "ALPHA") && !knows(&said, "BETA"), "fork: {said}");
    let mid = std::fs::read(&path).unwrap();
    assert_eq!(before, mid, "the fork wrote nothing to the original's transcript");
    let (_, said) = w.turn(&hub, ASK);
    assert!(knows(&said, "ALPHA") && knows(&said, "BETA"), "original: {said}");
    assert_eq!(session(&hub, src), sid);
    let fpath = transcript(Provider::Claude, &fsid);
    println!("fork transcript {}", fpath.display());
    hub.lock().unwrap().kill_all();
}

/// What the hub's session scan makes of a Codex thread (`COOOL_PROBE_THREAD`) that has more than one rollout file (a
/// reverted thread: Codex writes a new segment `rollout-…-<thread>_<segment>.jsonl` per revert).
#[test]
#[ignore]
fn probe_codex_thread_files() {
    let sid = std::env::var("COOOL_PROBE_THREAD").expect("COOOL_PROBE_THREAD");
    let mut h = Hub::new(Duration::from_secs(3600));
    h.set_own_sessions_file(None);
    let mut all = h.refresh(false);
    for _ in 0..20 {
        if !h.loading() {
            break;
        }
        thread::sleep(Duration::from_millis(500));
        all = h.refresh(false);
    }
    let same: Vec<_> = all.iter().filter(|s| s.provider == Provider::Codex && s.id.starts_with(&sid[..8])).collect();
    println!("sessions whose id starts like the thread's: {}", same.len());
    for s in &same {
        println!("  id={} title={:?} last_prompt={:?}", s.id, s.title, s.last_prompt);
    }
    for _ in 0..5 {
        println!("transcript_path -> {:?}", h.transcript_path(Provider::Codex, &sid, None));
    }
    if let Some(p) = h.transcript_path(Provider::Codex, &sid, None) {
        let cwd = PathBuf::from("/");
        println!("turns the Changes reader sees there: {:?}", turns(Provider::Codex, &p, &cwd).iter().map(|t| t.prompt.clone()).collect::<Vec<_>>());
    }
}

fn read(d: &Path, rel: &str) -> Option<String> {
    std::fs::read_to_string(d.join(rel)).ok()
}

fn trash_dir() -> PathBuf {
    base().join("trash")
}

/// What the app's trash does, into a scratch folder instead of the Trash.
fn trash(p: &Path) -> anyhow::Result<()> {
    let t = trash_dir();
    std::fs::create_dir_all(&t)?;
    std::fs::rename(p, t.join(format!("{}-{}", now_ms(), p.file_name().unwrap().to_string_lossy())))?;
    Ok(())
}

fn snap(d: &Path, key: &str, kind: Kind) -> cp::Snap {
    let (s, _) = cp::snapshot(d, key, kind, now_ms(), &Limits::default(), true).expect("snapshot");
    s
}

fn state(d: &Path) -> String {
    let mut names: Vec<String> = Vec::new();
    for e in std::fs::read_dir(d).unwrap().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n == ".git" {
            continue;
        }
        names.push(n);
    }
    names.sort();
    let mut s = String::new();
    for n in names {
        s.push_str(&format!("  {n:?}: {:?}\n", read(d, &n).unwrap_or_else(|| "<dir or unreadable>".into())));
    }
    s.push_str(&format!("  git status: {:?}\n  index (staged.txt): {:?}\n", git(d, &["status", "--porcelain=v1", "--untracked-files=all", "--ignored"]), git(d, &["show", ":staged.txt"])));
    s
}

/// Item 4: the files side of a rewind with a real agent (Claude Code), checkpoints taken as the app's recorder takes
/// them, the rewind and its undo as `rewind_apply` / `rewind_undo` do them; the conversation is rewound too.
#[test]
#[ignore]
fn live_claude_files_rewind() {
    let d = repo("files");
    let _ = std::fs::remove_dir_all(trash_dir());
    // Before the chat: tracked, a staged change, an untracked file, an ignored file, a name with spaces and unicode.
    std::fs::write(d.join(".gitignore"), "*.log\n").unwrap();
    std::fs::write(d.join("app.txt"), "v0\n").unwrap();
    std::fs::write(d.join("notes.md"), "notes\n").unwrap();
    std::fs::write(d.join("staged.txt"), "base\n").unwrap();
    std::fs::write(d.join("my notes ü.txt"), "one\n").unwrap();
    git(&d, &["add", "-A"]);
    git(&d, &["commit", "-qm", "files"]);
    std::fs::write(d.join("staged.txt"), "staged by the person\n").unwrap();
    git(&d, &["add", "staged.txt"]);
    std::fs::write(d.join("scratch.txt"), "untracked, from before\n").unwrap();
    std::fs::write(d.join("debug.log"), "ignored, from before\n").unwrap();
    println!("at the start:\n{}", state(&d));

    let hub = hub();
    let id = Hub::start_chat_in(&hub, opts(Provider::Claude, &d)).unwrap();
    let mut w = Watch::new(id);
    // The recorder snapshots under "pending" until the session id is known, then puts the ref (as the app does).
    let (first, _) = cp::snapshot(&d, "pending", Kind::Start, now_ms(), &Limits::default(), false).unwrap();
    w.turn(&hub, "Remember the secret word ALPHA. Also, using your file tools only (no shell): create created1.txt containing exactly the line `made in turn 1`, and append the line `turn1` to app.txt. Then reply OK.");
    let sid = session(&hub, id);
    let key = format!("claude:{sid}");
    cp::put_ref(&d, &key, &first).unwrap();
    snap(&d, &key, Kind::End);
    println!("after turn 1:\n{}", state(&d));

    // The person, between turns.
    std::fs::write(d.join("notes.md"), "notes\nperson edit between turns\n").unwrap();

    snap(&d, &key, Kind::Start);
    w.turn(&hub, "Remember the secret word BETA. Also: create a file named `new ü file.txt` containing `made in turn 2`; append the line `turn2` to app.txt; replace the content of `my notes ü.txt` with `two`; replace the content of staged.txt with `agent changed`; append the line `agent wrote` to debug.log; delete scratch.txt (you may use the shell for the delete: rm scratch.txt). Then reply OK.");
    snap(&d, &key, Kind::End);
    println!("after turn 2:\n{}", state(&d));

    // The person, after the last turn and before the rewind.
    std::fs::write(d.join("notes.md"), "notes\nperson edit between turns\nperson edit after turn 2\n").unwrap();
    std::fs::write(d.join("person.txt"), "the person's new file\n").unwrap();
    let index_before = git(&d, &["ls-files", "-s"]);

    // rewind_plan / rewind_apply for "before turn 2".
    let path = transcript(Provider::Claude, &sid);
    let ts = turns(Provider::Claude, &path, &d);
    assert_eq!(ts.len(), 2, "{:?}", ts.iter().map(|t| &t.prompt).collect::<Vec<_>>());
    let tts: Vec<u64> = ts.iter().map(|t| t.ts).collect();
    let tat: Vec<coool_core::checkpoints::TurnAt> = ts.iter().map(|t| coool_core::checkpoints::TurnAt::new(t.ts, &t.prompt)).collect();
    let snaps = cp::list(&d, &key);
    println!("snapshots: {:?}", snaps.iter().map(|s| (s.ts, s.kind)).collect::<Vec<_>>());
    let repo = cp::repo_of(&d).unwrap();
    let (then, later) = rw::target_for(&tat, &snaps, 2).expect("a checkpoint from before turn 2");
    let (preview, _) = cp::snapshot(&d, &key, Kind::Rewind, now_ms(), &Limits::default(), false).unwrap();
    let pairs = rw::outside_pairs(&tat, &snaps, then.ts, &preview.tree);
    let pairs: Vec<(&str, &str)> = pairs.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let lt: Vec<&str> = later.iter().map(|x| x.tree.as_str()).collect();
    let shown = rw::plan(&repo, &then.tree, &preview.tree, &lt, &pairs).unwrap();
    println!("the plan:");
    for f in &shown {
        println!("  {:?} {} outside={} why={:?}", f.rel, f.action, f.outside, f.why);
    }
    let cut = rw::claude_cut(&std::fs::read(&path).unwrap(), tts[1]).expect("claude cut");
    println!("claude_cut(turn 2) = {cut:?}");

    let before = snap(&d, &key, Kind::Rewind);
    let files = rw::plan(&repo, &then.tree, &before.tree, &lt, &[]).unwrap();
    let root = coool_core::changes::canonical_root(&d);
    let done = rw::restore(&repo, &root, &then.tree, &before.tree, &files, &mut |_, _| Ok(()), &trash);
    println!("restored: {done:?}");
    Hub::rewind_chat_in(&hub, id, cut.keep.as_deref().unwrap()).unwrap();
    println!("after the rewind:\n{}", state(&d));
    assert_eq!(git(&d, &["ls-files", "-s"]), index_before, "the person's index is untouched");

    assert!(read(&d, "created1.txt").is_some(), "turn 1's file stays");
    assert!(read(&d, "app.txt").unwrap().contains("turn1") && !read(&d, "app.txt").unwrap().contains("turn2"));
    assert!(read(&d, "new ü file.txt").is_none(), "turn 2's file goes to the trash");
    assert_eq!(read(&d, "my notes ü.txt").as_deref(), Some("one\n"));
    assert_eq!(read(&d, "staged.txt").as_deref(), Some("staged by the person\n"));
    assert_eq!(read(&d, "scratch.txt").as_deref(), Some("untracked, from before\n"), "the deleted untracked file is back");
    assert_eq!(read(&d, "notes.md").as_deref(), Some("notes\nperson edit between turns\n"));
    assert_eq!(read(&d, "person.txt").as_deref(), Some("the person's new file\n"), "a file made after the last checkpoint stays");

    let (_, said) = w.turn(&hub, ASK);
    assert!(knows(&said, "ALPHA") && !knows(&said, "BETA"), "after the rewind: {said}");

    // rewind_undo.
    let (now, _) = cp::snapshot(&d, &key, Kind::Rewind, now_ms(), &Limits::default(), false).unwrap();
    let files = rw::plan(&repo, &before.tree, &now.tree, &[then.tree.as_str()], &[]).unwrap();
    println!("undo plan:");
    for f in &files {
        println!("  {:?} {} why={:?}", f.rel, f.action, f.why);
    }
    let done = rw::restore(&repo, &root, &before.tree, &now.tree, &files, &mut |_, _| Ok(()), &trash);
    println!("undone: {done:?}\nafter the undo:\n{}", state(&d));
    assert!(read(&d, "app.txt").unwrap().contains("turn2"));
    assert!(read(&d, "new ü file.txt").is_some());
    assert_eq!(read(&d, "notes.md").as_deref(), Some("notes\nperson edit between turns\nperson edit after turn 2\n"));
    assert!(read(&d, "scratch.txt").is_none(), "the undo deletes what the rewind recreated");
    println!("trash: {:?}", std::fs::read_dir(trash_dir()).map(|r| r.flatten().map(|e| e.file_name()).collect::<Vec<_>>()).unwrap_or_default());
    hub.lock().unwrap().kill_all();
}
