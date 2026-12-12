//! On real codex-cli 0.177.1 rollouts (crates/core/src/codex_fixtures/segments, sanitized: lines kept as Codex wrote
//! them minus reasoning, instructions and account fields, cwd `/w`, every `end_byte_offset` remapped to the kept
//! lines). One thread `T`: turns ALPHA, BETA, GAMMA; `thread/revert` before GAMMA (segment S1); DELTA; revert before
//! DELTA (segment S2, based on S1); EPSILON. Then `thread/fork` of T after ALPHA (thread F) with one turn.

use super::*;
use crate::changes::record::{Kind as RKind, Reader};

const T: &str = "01a26424-2922-71e1-a2c3-beb9e9a546a7";
const S1: &str = "01a26424-5c5d-7072-b40c-0b0c6d65b78b";
const _: &str = S1;
const S2: &str = "01a26424-72eb-7b30-bea0-bebc51b4dfc9";
const F: &str = "01a26424-8efc-7791-b3ee-1c6c7e6836df";
const ORIG: &str = "rollout-2026-12-11T11-07-01-01a26424-2922-71e1-a2c3-beb9e9a546a7.jsonl";
const SEG1: &str = "rollout-2026-12-11T11-07-14-01a26424-2922-71e1-a2c3-beb9e9a546a7_01a26424-5c5d-7072-b40c-0b0c6d65b78b.jsonl";
const SEG2: &str = "rollout-2026-12-11T11-07-20-01a26424-2922-71e1-a2c3-beb9e9a546a7_01a26424-72eb-7b30-bea0-bebc51b4dfc9.jsonl";
const FORK: &str = "rollout-2026-12-11T11-07-27-01a26424-8efc-7791-b3ee-1c6c7e6836df.jsonl";

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/codex_fixtures/segments").join(name)).unwrap()
}

/// A `~/.codex` under a scratch folder: the files in `day` (S2 in the next day's folder, as a resume the day after
/// files it), each as `edit` makes it.
struct Home {
    root: PathBuf,
}

impl Home {
    fn new(name: &str, files: &[&str], edit: impl Fn(&str, Vec<u8>) -> Vec<u8>) -> Self {
        let root = std::env::temp_dir().join(format!("coool-rollout-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for f in files {
            let day = if *f == SEG2 { "2026/12/12" } else { "2026/12/11" };
            let d = root.join("sessions").join(day);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join(f), edit(f, fixture(f))).unwrap();
        }
        Home { root }
    }
    fn all(name: &str) -> Self {
        Self::new(name, &[ORIG, SEG1, SEG2, FORK], |_, b| b)
    }
    fn path(&self, f: &str) -> PathBuf {
        let day = if f == SEG2 { "2026/12/12" } else { "2026/12/11" };
        self.root.join("sessions").join(day).join(f)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn reader(bytes: &[u8]) -> Reader {
    let mut r = Reader::new(RKind::Codex, None, Path::new("/w"));
    r.feed(bytes);
    r
}

fn words(r: &Reader) -> Vec<&'static str> {
    let all = ["ALPHA", "BETA", "GAMMA", "DELTA", "EPSILON", "List every"];
    r.turns.iter().map(|t| *all.iter().find(|w| t.prompt.contains(*w)).unwrap_or(&"?")).collect()
}

#[test]
fn names_give_the_thread_and_the_segment() {
    assert_eq!(ids(Path::new(ORIG)), Some((T.into(), None)));
    assert_eq!(ids(Path::new(SEG2)), Some((T.into(), Some(S2.into()))));
    assert_eq!(thread_of(Path::new(SEG1)).as_deref(), Some(T));
    assert_eq!(thread_of(Path::new(FORK)).as_deref(), Some(F));
    assert_eq!(ids(Path::new("rollout-x.jsonl")), None);
}

/// Duplicate rows: the first file and the first segment are replaced by the newest; the fork is a thread of its own.
#[test]
fn the_newest_file_of_a_thread_supersedes_the_others() {
    let h = Home::all("superseded");
    let all: Vec<PathBuf> = [ORIG, SEG1, SEG2, FORK].iter().map(|f| h.path(f)).collect();
    let old = superseded(&all);
    assert_eq!(old, [h.path(ORIG), h.path(SEG1)].into_iter().collect());
    assert_eq!(newest(&all[..3]), Some(&h.path(SEG2)));
}

/// The real offsets: each `end_byte_offset` lands on the line where the reverted turn starts (verified on the files
/// Codex wrote: GAMMA's `task_started` in the first file, DELTA's in S1; for the fork, BETA's).
#[test]
fn every_base_offset_is_where_the_dropped_turn_starts() {
    for (f, base, word) in [(SEG1, ORIG, "GAMMA"), (SEG2, SEG1, "DELTA"), (FORK, ORIG, "BETA")] {
        let (line, _) = first_line(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/codex_fixtures/segments").join(f).as_path()).unwrap();
        let (_, end) = base_of(&meta(&line).unwrap()).unwrap();
        let b = fixture(base);
        let at = &b[end as usize..];
        let next: Value = serde_json::from_slice(at.split(|&c| c == b'\n').next().unwrap()).unwrap();
        assert_eq!(next["payload"]["type"], "task_started", "{f}");
        assert!(b[end as usize - 1] == b'\n');
        let before = String::from_utf8_lossy(&b[..end as usize]);
        assert!(!before.contains(&format!("secret word {word}")), "{f}: {word} is after the offset");
        assert!(String::from_utf8_lossy(at).contains(&format!("secret word {word}")), "{f}");
    }
}

/// Missing turns / wrong segment: the newest segment's history is the three kept turns, in order; the reverted
/// ones (GAMMA, DELTA) aren't in it.
#[test]
fn a_twice_reverted_thread_reads_as_its_kept_turns() {
    let h = Home::all("chain");
    let r = reader(&read(&h.path(SEG2)).unwrap());
    assert_eq!(words(&r), ["ALPHA", "BETA", "EPSILON"]);
    let files: Vec<String> = r.edits.iter().map(|e| e.path.to_string_lossy().into_owned()).collect();
    assert_eq!(files, ["/w/one.txt", "/w/two.txt", "/w/five.txt"]);
    // After the first revert only.
    let r = reader(&read(&h.path(SEG1)).unwrap());
    assert_eq!(words(&r), ["ALPHA", "BETA", "DELTA"]);
    // Older single-file threads (and the first file itself) read as they are.
    assert_eq!(head(&h.path(ORIG)), None);
    assert_eq!(read(&h.path(ORIG)).unwrap(), fixture(ORIG));
    assert_eq!(len(&h.path(ORIG)), fixture(ORIG).len() as u64);
    // One `session_meta`, the thread's first (it keeps its start), at the top.
    let all = read(&h.path(SEG2)).unwrap();
    let metas: Vec<Value> = all.split(|&c| c == b'\n').filter_map(|l| meta(l)).collect();
    assert_eq!(metas.len(), 1);
    assert_eq!(metas[0]["payload"]["id"], T);
    assert!(metas[0]["payload"].get("history_base").is_none());
}

/// Read from an offset (as the Changes engine and the history index go on), the pieces add up to the whole.
#[test]
fn reading_on_from_an_offset_gives_the_rest() {
    let h = Home::all("offsets");
    let p = h.path(SEG2);
    let all = read(&p).unwrap();
    assert_eq!(len(&p), all.len() as u64);
    let hl = head(&p).unwrap().bytes.len() as u64;
    for at in [1, hl - 1, hl, hl + 10, all.len() as u64] {
        let mut v = all[..at as usize].to_vec();
        v.extend(read_from(&p, at).unwrap());
        assert_eq!(v, all, "at {at}");
    }
    // The Tail gives the same lines (the session list's and the context map's reader).
    let mut t = crate::tail::Tail::new(&p).rollout();
    let lines = t.read_lines();
    let want: Vec<String> = String::from_utf8(all).unwrap().lines().map(str::to_string).collect();
    assert_eq!(lines, want);
    assert!(t.read_lines().is_empty(), "nothing twice");
}

/// Second rewind: the turn ids `thread/revert` needs are found in the whole history (before: only S2's own turn).
#[test]
fn a_second_rewind_finds_its_turn() {
    let h = Home::all("cut");
    let bytes = read(&h.path(SEG2)).unwrap();
    let r = reader(&bytes);
    let cut = |i: usize| crate::checkpoints::rewind::codex_cut(&bytes, r.turns[i].ts).unwrap();
    assert_eq!(cut(1).turn.as_deref(), Some("01a26424-4172-7bf1-8874-4af4aa96418d"), "BETA's turn");
    assert_eq!(cut(2).turn.as_deref(), Some("01a26424-731d-7002-b047-69e3a16531f2"), "EPSILON's turn");
    assert!(cut(1).paginated);
    // The segment alone (what coool read before) doesn't have BETA.
    let own = reader(&fixture(SEG2));
    assert_eq!(words(&own), ["EPSILON"]);
}

/// A fork's Changes: the source's turn before the fork point, then the fork's own; it is its own thread.
#[test]
fn a_fork_reads_the_source_up_to_the_fork_point() {
    let h = Home::all("fork");
    let bytes = read(&h.path(FORK)).unwrap();
    assert_eq!(words(&reader(&bytes)), ["ALPHA", "List every"]);
    let mut p = crate::codex::Parsed::default();
    for l in String::from_utf8_lossy(&bytes).lines() {
        p.line(l);
    }
    let v = p.view();
    assert_eq!(v.id, F);
    assert_eq!(v.started, crate::util::parse_rfc3339("2026-12-11T08:07:27Z").map(|s| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s as u64)));
}

/// A base that is gone: what is there is read, and the transcript says what's missing; nothing panics.
#[test]
fn a_missing_base_reads_what_is_there_and_says_so() {
    let h = Home::new("missing", &[SEG1, SEG2], |_, b| b);
    let hd = head(&h.path(SEG2)).unwrap();
    assert_eq!(hd.notes.len(), 1, "{:?}", hd.notes);
    assert!(hd.notes[0].contains("missing"));
    let bytes = read(&h.path(SEG2)).unwrap();
    assert_eq!(words(&reader(&bytes)), ["EPSILON"]);
    assert_eq!(notes(&h.path(SEG2)), hd.notes);
    // The timeline shows it.
    let mut p = crate::codex::Parsed::default();
    for l in String::from_utf8_lossy(&bytes).lines() {
        p.line(l);
    }
    assert!(p.view().activity.iter().any(|a| a.kind == crate::model::ActivityKind::Error && a.text.contains("missing")));
    // And the Changes view.
    use crate::changes::{Changes, Request, Scope, Source};
    let src = [Source { kind: RKind::Codex, agent: None, path: h.path(SEG2) }];
    let w = Changes::new(None).load_wire(&Request { key: "codex:m", cwd: Path::new("/w"), sources: &src, scope: Scope::Chat, external: false }, 0, true);
    assert_eq!(w.set.unwrap().history_notes, hd.notes);
}

/// A base shorter than its offset: its whole lines are read, and the transcript says so.
#[test]
fn a_short_base_reads_what_it_holds_and_says_so() {
    let h = Home::new("short", &[ORIG, SEG1], |f, b| if f == ORIG { b[..b.len() / 2].to_vec() } else { b });
    let hd = head(&h.path(SEG1)).unwrap();
    assert!(hd.notes.iter().any(|n| n.contains("shorter")), "{:?}", hd.notes);
    let w = words(&reader(&read(&h.path(SEG1)).unwrap()));
    assert_eq!(w.last(), Some(&"DELTA"));
    assert!(w.contains(&"ALPHA"));
    // Garbage where a base should be: no panic either.
    let h = Home::new("garbage", &[ORIG, SEG1], |f, b| if f == ORIG { b"not json\n\0\0".to_vec() } else { b });
    assert_eq!(words(&reader(&read(&h.path(SEG1)).unwrap())), ["DELTA"]);
}

/// The session list: one row for the thread (its newest file, the whole history: first prompt, last prompt, counts,
/// tokens), one for the fork; usage isn't counted twice for the shared part.
#[test]
fn the_session_list_has_one_row_per_thread() {
    let h = Home::all("list");
    let mut src = crate::codex::CodexSource::with_root(h.root.clone(), std::time::Duration::from_secs(10 * 365 * 86400));
    let mut all = src.refresh();
    all.sort_by(|a, b| a.id.cmp(&b.id));
    let ids: Vec<&str> = all.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, [T, F]);
    let t = &all[0];
    assert!(t.last_prompt.as_deref().unwrap().contains("EPSILON"));
    let prompts: Vec<&str> = t.activity.iter().filter(|a| a.kind == crate::model::ActivityKind::Prompt).map(|a| a.text.as_str()).collect();
    assert_eq!(prompts.len(), 3, "{prompts:?}");
    assert!(prompts[0].contains("ALPHA") && prompts[1].contains("BETA"));
    assert_eq!(src.transcript(T), Some(h.path(SEG2)));
    assert_eq!(src.transcript(F), Some(h.path(FORK)));
    // The thread's tokens are its last cumulative count (EPSILON's turn), and the per-model rows add up to it: the
    // shared prefix is counted once.
    assert_eq!((t.tokens.input + t.tokens.cached, t.tokens.output), (91743, 274));
    let (i, o): (u64, u64) = t.models.iter().fold((0, 0), |(i, o), m| (i + m.input + m.cached, o + m.output));
    assert_eq!((i, o), (91743, 274));
}

/// The Changes engine (what the app's Changes view and rewind's `turns()` / `prepare` read): the reverted thread's
/// turns are its three kept ones, read on as the newest segment grows; the fork's are ALPHA and its own.
#[test]
fn changes_see_the_whole_history() {
    use crate::changes::{Changes, Request, Scope, Source};
    let h = Home::all("changes");
    let eng = Changes::new(None);
    let turns = |key: &str, f: &str| -> Vec<String> {
        let src = [Source { kind: RKind::Codex, agent: None, path: h.path(f) }];
        let w = eng.load_wire(&Request { key, cwd: Path::new("/w"), sources: &src, scope: Scope::Chat, external: false }, 0, true);
        w.set.and_then(|s| s.turns).unwrap_or_default().into_iter().map(|t| t.prompt).collect()
    };
    let t = turns("codex:t", SEG2);
    assert_eq!(t.len(), 3, "{t:?}");
    assert!(t[0].contains("ALPHA") && t[1].contains("BETA") && t[2].contains("EPSILON"));
    // The segment grows (a new turn): read on from where it was.
    let mut more = fixture(SEG2);
    let last = String::from_utf8(more.clone()).unwrap().lines().find(|l| l.contains("\"UserMessage\"")).unwrap().replace("EPSILON", "ZETA").replace("08:07:2", "08:09:2").replace("731d-7002", "9999-7002");
    more.extend_from_slice(last.as_bytes());
    more.push(b'\n');
    std::fs::write(h.path(SEG2), more).unwrap();
    let t = turns("codex:t", SEG2);
    assert_eq!(t.len(), 4, "{t:?}");
    assert!(t[3].contains("ZETA"));
    let f = turns("codex:f", FORK);
    assert_eq!(f.len(), 2, "{f:?}");
    assert!(f[0].contains("ALPHA") && f[1].contains("List every"));
}

/// History: one row per thread; the words of the reverted turns aren't found under it, the kept ones are.
#[test]
fn history_has_one_row_per_thread() {
    use crate::history::{Caps, History, Options, Query};
    let h = Home::all("history");
    // `Home` is a `.codex`: History wants the folder that holds `sessions`.
    let mut idx = History::open(Options { claude_root: h.root.join("no-claude"), codex_root: h.root.clone(), dir: None, caps: Caps::default(), own_sessions: None, acp_root: None });
    idx.request_scan();
    while idx.step(std::time::Duration::from_secs(5)) {}
    let q = |text: &str| Query { text: text.into(), agents: true, limit: 50, ..Query::default() };
    let page = idx.query(&q(""), &|_, _| None, None);
    let mut ids: Vec<String> = page.rows.iter().map(|r| r.id.clone()).collect();
    ids.sort();
    assert_eq!(ids, [T, F]);
    assert_eq!(idx.path_of(crate::model::Provider::Codex, T), Some(h.path(SEG2)));
    let mut found = |w: &str| idx.query(&q(w), &|_, _| None, None).rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>();
    assert_eq!(found("EPSILON"), [T]);
    assert_eq!(found("GAMMA"), Vec::<String>::new());
}
