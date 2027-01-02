use super::*;
use serde_json::json;
use std::io::Write;

const TS: &str = "2026-03-01T10:00:00.000Z";

struct Tmp(PathBuf);

impl Tmp {
    fn new(name: &str) -> Tmp {
        let d = std::env::temp_dir().join(format!("coool-talk-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }

    fn file(&self, name: &str, lines: &[Value]) -> PathBuf {
        let p = self.0.join(name);
        std::fs::write(&p, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
        p
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn append(p: &Path, s: &str) {
    std::fs::OpenOptions::new().append(true).open(p).unwrap().write_all(s.as_bytes()).unwrap();
}

fn user(content: Value) -> Value {
    json!({"type":"user","timestamp":TS,"message":{"role":"user","content":content}})
}

fn agent(blocks: Value) -> Value {
    json!({"type":"assistant","timestamp":TS,"message":{"role":"assistant","content":blocks}})
}

fn say(text: &str) -> Value {
    agent(json!([{"type":"text","text":text}]))
}

fn item(payload: Value) -> Value {
    json!({"timestamp":TS,"type":"response_item","payload":payload})
}

fn message(role: &str, text: &str) -> Value {
    item(json!({"type":"message","role":role,"content":[{"type":"input_text","text":text}]}))
}

fn whos(f: &Found) -> Vec<(usize, Who)> {
    f.lines.iter().map(|l| (l.n, l.who)).collect()
}

fn texts(f: &Found) -> Vec<&str> {
    f.lines.iter().map(|l| l.text.as_str()).collect()
}

#[test]
fn claude_entries_are_numbered_and_side_records_skipped() {
    let t = Tmp::new("claude");
    let mut side = say("side");
    side["isSidechain"] = json!(true);
    let mut meta = user(json!("Caveat"));
    meta["isMeta"] = json!(true);
    let mut summary = user(json!("This session is being continued"));
    summary["isCompactSummary"] = json!(true);
    let p = t.file(
        "c.jsonl",
        &[
            json!({"type":"api-request-blob","messages":[{"type":"user"}]}),
            user(json!("first prompt")),
            side,
            meta,
            summary,
            user(json!("<command-name>/clear</command-name>")),
            agent(json!([{"type":"thinking","thinking":"secret"},{"type":"text","text":"on it"},{"type":"tool_use","id":"a","name":"Bash","input":{"command":"ls -la"}},{"type":"tool_use","id":"b","name":"Read","input":{"file_path":"/x"}}])),
            user(json!([{"type":"tool_result","tool_use_id":"a","content":"total 0"},{"type":"tool_result","tool_use_id":"b","content":[{"type":"text","text":"body"},{"type":"image","source":{"type":"base64","data":"QUJD"}}]}])),
            json!({"type":"attachment","timestamp":TS,"attachment":{"type":"queued_command","commandMode":"prompt","prompt":"also this"}}),
            user(json!([{"type":"text","text":"look"},{"type":"image","source":{"type":"base64","data":"QUJD"}}])),
        ],
    );
    let f = read(Provider::Claude, &p, 1, 100).unwrap();
    assert_eq!(f.total, 8);
    assert!(!f.more);
    use Who::*;
    assert_eq!(whos(&f), [(1, Person), (2, Agent), (3, Step), (4, Step), (5, Result), (6, Result), (7, Person), (8, Person)]);
    assert_eq!(texts(&f), ["first prompt", "on it", "Bash: ls -la", r#"Read {"file_path":"/x"}"#, "total 0", "body\n[image]", "also this", "look\n[image]"]);
    assert_eq!(f.lines[0].at, local_minute(TS));
    assert_eq!(f.lines[0].at.len(), 16);
    // A range starting and ending inside lines.
    assert_eq!(whos(&read(Provider::Claude, &p, 3, 3).unwrap()), [(3, Step), (4, Step), (5, Result)]);
    assert_eq!(whos(&tail(Provider::Claude, &p, 2).unwrap()), [(7, Person), (8, Person)]);
    assert!(read(Provider::Claude, &p, 50, 5).unwrap().lines.is_empty());
}

#[test]
fn codex_entries() {
    let t = Tmp::new("codex");
    let p = t.file(
        "rollout-x.jsonl",
        &[
            json!({"timestamp":TS,"type":"session_meta","payload":{"id":"x"}}),
            message("developer", "rules"),
            message("user", "<environment_context>\n</environment_context>"),
            message("user", "# AGENTS.md instructions for /w\n\nx"),
            item(json!({"type":"message","role":"user","content":[{"type":"input_text","text":"<image name=[Image #1]>"},{"type":"input_image","image_url":"data:image/png;base64,QUJD"},{"type":"input_text","text":"</image>"},{"type":"input_text","text":"what is this"}]})),
            item(json!({"type":"reasoning","summary":[]})),
            item(json!({"type":"function_call","name":"exec_command","arguments":"{\"cmd\":\"pwd\"}","call_id":"1"})),
            item(json!({"type":"function_call_output","call_id":"1","output":"/w"})),
            item(json!({"type":"custom_tool_call","name":"exec","input":"text(1)","call_id":"2"})),
            item(json!({"type":"custom_tool_call_output","call_id":"2","output":[{"type":"input_text","text":"1"}]})),
            json!({"timestamp":TS,"type":"event_msg","payload":{"type":"agent_message","message":"done"}}),
            message("assistant", "done"),
        ],
    );
    let f = read(Provider::Codex, &p, 1, 100).unwrap();
    use Who::*;
    assert_eq!(whos(&f), [(1, Person), (2, Step), (3, Result), (4, Step), (5, Result), (6, Agent)]);
    assert_eq!(texts(&f), ["[image]\nwhat is this", "exec_command: pwd", "/w", "exec: text(1)", "1", "done"]);
}

#[test]
fn codex_history_from_an_earlier_file_is_included() {
    let t = Tmp::new("segments");
    let a = "01a26424-2922-71e1-a2c3-beb9e9a546a7";
    let base = t.file(&format!("rollout-1-{a}.jsonl"), &[json!({"timestamp":TS,"type":"session_meta","payload":{"id":a}}), message("user", "before the revert")]);
    let end = std::fs::metadata(&base).unwrap().len();
    let seg = t.file(
        &format!("rollout-2-{a}_01a26424-5c5d-7072-b40c-0b0c6d65b78b.jsonl"),
        &[json!({"timestamp":TS,"type":"session_meta","payload":{"id":a,"history_base":{"thread_id":a,"end_byte_offset":end}}}), message("user", "after it")],
    );
    assert_eq!(texts(&read(Provider::Codex, &seg, 1, 9).unwrap()), ["before the revert", "after it"]);
    append(&seg, &format!("{}\n", message("assistant", "grown")));
    assert_eq!(texts(&read(Provider::Codex, &seg, 2, 9).unwrap()), ["after it", "grown"]);
    assert_eq!(find(Provider::Codex, &seg, "revert", None, 5).unwrap().lines[0].n, 1);
}

#[test]
fn find_wants_all_words_newest_first() {
    let t = Tmp::new("find");
    let p = t.file("c.jsonl", &[user(json!("Işık İstanbul'da AÇIK")), say("ışık only"), user(json!("the IŞIK in istanbul, açık again"))]);
    let f = find(Provider::Claude, &p, "ışık İSTANBUL açık", None, 10).unwrap();
    assert_eq!(f.lines.iter().map(|l| l.n).collect::<Vec<_>>(), [3, 1]);
    assert_eq!((f.total, f.more), (3, false));
    let f = find(Provider::Claude, &p, "ışık", None, 2).unwrap();
    assert_eq!(f.lines.iter().map(|l| l.n).collect::<Vec<_>>(), [3, 2]);
    assert!(f.more);
    assert_eq!(whos(&find(Provider::Claude, &p, "ışık", Some(Who::Agent), 9).unwrap()), [(2, Who::Agent)]);
    assert!(find(Provider::Claude, &p, "nothing", None, 9).unwrap().lines.is_empty());
    assert_eq!(find(Provider::Claude, &p, "  ", Some(Who::Person), 1).unwrap().lines[0].n, 3);
}

#[test]
fn clipping_snippets_and_offsets_keep_characters_whole() {
    let t = Tmp::new("clip");
    let long = format!("{}İĞNE{}", "ş".repeat(25_000), "ö".repeat(5_000));
    let p = t.file("c.jsonl", &[user(json!(long))]);
    let s = &find(Provider::Claude, &p, "iğne", None, 1).unwrap().lines[0];
    assert_eq!((s.chars, s.text.chars().count()), (30_004, 302));
    assert!(s.text.starts_with('…') && s.text.ends_with('…') && s.text.contains("İĞNE"));
    let r = &read(Provider::Claude, &p, 1, 1).unwrap().lines[0];
    assert_eq!(r.text.chars().count(), 1501);
    let (a, more) = entry(Provider::Claude, &p, 1, 0).unwrap();
    assert!(more);
    assert_eq!(a.text.chars().count(), 20_000);
    let (b, more) = entry(Provider::Claude, &p, 1, 20_000).unwrap();
    assert!(!more);
    assert_eq!(format!("{}{}", a.text, b.text), long);
    assert_eq!(entry(Provider::Claude, &p, 1, 99_999).unwrap().0.text, "");
    assert!(entry(Provider::Claude, &p, 2, 0).is_err());
    assert!(entry(Provider::Claude, &p, 0, 0).is_err());
}

#[test]
fn an_answer_stays_within_its_size() {
    let t = Tmp::new("size");
    let p = t.file("c.jsonl", &(0..40).map(|i| say(&format!("{i:02}{}", "x".repeat(2000)))).collect::<Vec<_>>());
    let f = read(Provider::Claude, &p, 1, 40).unwrap();
    assert!(f.more && f.lines.len() == 15 && f.lines[0].n == 1);
    let f = tail(Provider::Claude, &p, 40).unwrap();
    assert!(f.more && f.lines.len() == 15 && f.lines[14].n == 40 && f.lines[0].n == 26);
}

#[test]
fn image_lines_are_cut_before_parsing_and_show_as_images() {
    let t = Tmp::new("image");
    let data = "QUJD".repeat(200_000);
    let mut result = user(json!([{"type":"tool_result","tool_use_id":"a","content":[{"type":"image","source":{"type":"base64","data":data}}]}]));
    result["toolUseResult"] = json!({"file":{"base64":data}});
    let p = t.file("c.jsonl", &[result]);
    let line = std::fs::read(&p).unwrap();
    assert!(elide(&line).len() < 1000);
    assert_eq!(texts(&read(Provider::Claude, &p, 1, 1).unwrap()), ["[image]"]);
    // Text that only looks like it keeps every character.
    let words = format!("\"data\":\"{}\" ;base64,{} end", "ab ".repeat(10_000), "x".repeat(10));
    let p = t.file("d.jsonl", &[user(json!(words))]);
    assert_eq!(entry(Provider::Claude, &p, 1, 0).unwrap().0.chars, words.chars().count());
}

#[test]
fn growth_rewrites_and_a_half_written_line() {
    let t = Tmp::new("grow");
    let p = t.file("c.jsonl", &[user(json!("one"))]);
    assert_eq!(tail(Provider::Claude, &p, 9).unwrap().total, 1);
    let two = format!("{}\n", say("two"));
    let (half, rest) = two.split_at(two.len() / 2);
    append(&p, half);
    assert_eq!(texts(&tail(Provider::Claude, &p, 9).unwrap()), ["one"]);
    append(&p, rest);
    append(&p, "{\"type\":\"user\",\"broken\n");
    append(&p, &format!("{}\n", say("three")));
    let f = tail(Provider::Claude, &p, 9).unwrap();
    assert_eq!(whos(&f), [(1, Who::Person), (2, Who::Agent), (3, Who::Agent)]);
    assert_eq!(texts(&f), ["one", "two", "three"]);
    // Rewritten, not appended to: read anew.
    t.file("c.jsonl", &vec![user(json!("another conversation altogether, longer than what was there before it")); 8]);
    assert_eq!(tail(Provider::Claude, &p, 99).unwrap().total, 8);
}

#[test]
fn a_large_file_is_the_same_read_in_parts() {
    let t = Tmp::new("parts");
    // One line longer than a part, among many.
    let mut lines: Vec<Value> = (0..3000).map(|i| say(&format!("n{i} {}", "word ".repeat(600)))).collect();
    lines.insert(1500, say(&"y".repeat(8 << 20)));
    let p = t.file("c.jsonl", &lines);
    let f = tail(Provider::Claude, &p, 1).unwrap();
    assert_eq!((f.total, f.lines[0].n), (3001, 3001));
    for (n, i) in [(1, 0), (1502, 1500), (3001, 2999)] {
        assert!(entry(Provider::Claude, &p, n, 0).unwrap().0.text.starts_with(&format!("n{i} ")));
    }
    let f = find(Provider::Claude, &p, "word", None, 100).unwrap();
    assert_eq!(f.lines.iter().map(|l| l.n).collect::<Vec<_>>(), (0..f.lines.len()).map(|i| 3001 - i).collect::<Vec<_>>());
    assert!(f.more && f.lines.len() >= 78);
    assert_eq!(find(Provider::Claude, &p, "n1499 word", None, 5).unwrap().lines[0].n, 1500);
}

#[test]
fn other_providers_and_missing_files_are_errors() {
    let t = Tmp::new("errors");
    let p = t.file("c.jsonl", &[user(json!("x"))]);
    assert!(tail(Provider::OpenCode, &p, 1).unwrap_err().to_string().contains("Claude Code and Codex"));
    assert!(tail(Provider::Claude, &t.0.join("gone.jsonl"), 1).is_err());
}

/// `COOOL_TALK_FILE=<transcript> [COOOL_TALK_PROVIDER=codex] cargo test … talk::tests::timing -- --ignored --nocapture`
#[test]
#[ignore]
fn timing() {
    let Ok(file) = std::env::var("COOOL_TALK_FILE") else { return };
    let provider = if std::env::var("COOOL_TALK_PROVIDER").is_ok_and(|p| p == "codex") { Provider::Codex } else { Provider::Claude };
    let path = Path::new(&file);
    let time = |name: &str, f: &dyn Fn() -> Found| {
        let t = std::time::Instant::now();
        let r = f();
        println!("{name}: {} ms, {} lines of {} entries, more {}", t.elapsed().as_millis(), r.lines.len(), r.total, r.more);
    };
    println!("file: {} bytes", std::fs::metadata(path).unwrap().len());
    time("first find", &|| find(provider, path, "the", None, 20).unwrap());
    time("second find", &|| find(provider, path, "the", None, 20).unwrap());
    time("rare find", &|| find(provider, path, "zzqx-no-such-word", None, 20).unwrap());
    time("read from the middle", &|| {
        let total = tail(provider, path, 0).unwrap().total;
        read(provider, path, total / 2, 30).unwrap()
    });
    time("tail", &|| tail(provider, path, 20).unwrap());
}

fn compacted(text: &str) -> Value {
    let mut v = user(json!(text));
    v["isCompactSummary"] = json!(true);
    v
}

const SUMMED: &str = "This session is being continued from a previous conversation.\n\nSummary:\n1. Green buttons.\nIf you need specific details from before compaction, read the full transcript at: /x\nContinue the conversation from where it left off without asking.";

#[test]
fn words_are_whole_and_the_summary_stands_for_what_is_older() {
    let t = Tmp::new("words");
    let long = "x".repeat(900);
    let p = t.file(
        "c.jsonl",
        &[user(json!("oldest")), compacted("an older summary"), user(json!("before the summary")), compacted(SUMMED), user(json!(long)), say("an answer"), agent(json!([{"type":"tool_use","id":"a","name":"Bash","input":{"command":"ls"}}])), user(json!([{"type":"tool_result","tool_use_id":"a","content":"never this"}])), user(json!("newest")), say("done")],
    );
    let w = words(Provider::Claude, &p, 0, &[], 100_000).unwrap();
    assert_eq!(w.said.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["oldest", "before the summary", &long, "an answer", "newest", "done"]);
    assert_eq!((w.short.len(), w.more), (0, false));
    assert_eq!(w.summary.unwrap().text, "1. Green buttons.", "the newest, without what its own model was told");
    // Too long for the room: shortened, and only what the summary doesn't cover.
    let w = words(Provider::Claude, &p, 0, &[], 3 * AROUND + 30).unwrap();
    assert_eq!(w.said.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["an answer", "newest", "done"]);
    assert_eq!(w.short.iter().map(|l| (l.text.chars().count(), l.chars)).collect::<Vec<_>>(), [(SHORT + 1, 900)]);
    assert!(w.more);
    // A summary written since is found in a file that only grew.
    append(&p, &format!("{}\n{}\n", compacted("newer"), user(json!("last"))));
    let w = words(Provider::Claude, &p, 0, &[], AROUND + 5).unwrap();
    assert_eq!((w.summary.unwrap().text.as_str(), w.said.len(), w.more), ("newer", 1, false));
}

fn at(ts: &str, mut v: Value) -> Value {
    v["timestamp"] = json!(ts);
    v
}

#[test]
fn words_since_a_time() {
    let t = Tmp::new("since");
    let sum = |ts: &str, m: &str| json!({"timestamp":ts,"type":"compacted","payload":{"message":m,"replacement_history":[]}});
    let (early, late) = ("2026-03-01T09:00:00.000Z", "2026-03-01T11:00:00.000Z");
    let p = t.file("rollout-m.jsonl", &[at(early, message("user", "one")), sum(early, "first stay"), message("user", "two"), at(late, message("user", "three")), at(late, message("assistant", "3")), sum(late, "")]);
    let said = |w: &Words| w.said.iter().map(|l| l.text.clone()).collect::<Vec<_>>();
    let w = words(Provider::Codex, &p, parse_rfc3339_ms(TS).unwrap(), &[], 1000).unwrap();
    assert_eq!((said(&w).join(" ").as_str(), w.more), ("three 3", false));
    assert_eq!(w.summary, None);
    let w = words(Provider::Codex, &p, 0, &[], 1000).unwrap();
    assert_eq!(said(&w), ["one", "two", "three", "3"]);
    assert_eq!(w.summary.unwrap().text, "first stay", "an encrypted one can't be read");
    assert_eq!(last_time(Provider::Codex, &p).unwrap(), parse_rfc3339_ms(late).unwrap());
}

/// The record coool keeps of an OpenCode or Gemini chat, written as its events are.
#[test]
fn cooools_own_record_reads_like_a_transcript() {
    use crate::chat::{ChatEvent, ChatEventKind as K};
    let t = Tmp::new("record");
    let ms = parse_rfc3339_ms(TS).unwrap() + 7;
    let kinds = vec![
        K::UserMessage { id: "u1".into(), text: "[Code mode]\n\nfix it\n\n<coool-carried to=\"opencode\">\nAdded by coool, not typed by the person.\n\nwhat was\n</coool-carried>".into(), steer: false, note_id: None, attachments: vec![] },
        K::ToolStart { id: "t".into(), name: "read".into(), summary: "read a".into(), input: json!({"path":"a"}), parent_tool_id: None },
        K::ToolEnd { id: "t".into(), ok: true, output: "body".into(), artifact: None, pictures: None },
        K::AssistantMessage { id: "m".into(), text: "fixed".into(), model: "glm".into(), parent_tool_id: None },
    ];
    let lines: Vec<Value> = kinds.into_iter().enumerate().map(|(i, kind)| serde_json::to_value(ChatEvent { seq: i as u64, ts: ms, kind }).unwrap()).collect();
    let p = t.file("events.jsonl", &lines);
    for who in [Provider::OpenCode, Provider::Antigravity] {
        let f = read(who, &p, 1, 9).unwrap();
        assert_eq!(texts(&f), ["fix it", r#"read {"path":"a"}"#, "body", "fixed"]);
        assert_eq!((f.lines[0].at.clone(), f.lines[0].ms, last_time(who, &p).unwrap()), (local_minute(TS), 0, ms));
        assert_eq!(words(who, &p, 0, &[], 1000).unwrap().said.iter().map(|l| (l.text.as_str(), l.ms)).collect::<Vec<_>>(), [("fix it", ms), ("fixed", ms)]);
    }
    assert_eq!(rfc3339(ms), "2026-03-01T10:00:00.007Z");
}

#[test]
fn words_keep_to_their_room_and_leave_out_what_was_taken_back() {
    let t = Tmp::new("room");
    let many: Vec<Value> = (0..1000).map(|i| user(json!(format!("{}", i % 10)))).collect();
    let p = t.file("many.jsonl", &many);
    let w = words(Provider::Claude, &p, 0, &[], 6100).unwrap();
    assert_eq!((w.said.len(), w.more), (100, true), "short messages cost what is shown round them");
    assert!(w.said.len() + w.short.len() < 1000);
    // No summary: a first message at the start of the file still shows up, shortened.
    let p = t.file("first.jsonl", &[user(json!("the first wish")), say("ok"), say("done")]);
    let w = words(Provider::Claude, &p, 0, &[], AROUND + 4).unwrap();
    assert_eq!((w.said.len(), w.short[0].text.as_str()), (1, "the first wish"));
    let p = t.file("back.jsonl", &[user(json!("keep")), at("2026-03-01T11:00:00.500Z", user(json!("taken back"))), at("2026-03-01T11:00:01.000Z", compacted("sums up what was taken back")), at("2026-03-01T12:00:00.000Z", user(json!("instead")))]);
    let from = parse_rfc3339_ms("2026-03-01T11:00:00.500Z").unwrap() as i64;
    let w = words(Provider::Claude, &p, 0, &[(from, from + 1000)], 1000).unwrap();
    assert_eq!(w.said.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["keep", "instead"]);
    assert_eq!(w.summary, None);
}

#[test]
fn a_half_written_long_line() {
    let t = Tmp::new("edge");
    // The last line spans several of the parts read side by side, and its end comes later.
    let p = t.file("h.jsonl", &[user(json!("one"))]);
    let long = user(json!("z".repeat(12 << 20))).to_string();
    append(&p, &long[..long.len() - 5]);
    assert_eq!(read(Provider::Claude, &p, 1, 9).unwrap().total, 1);
    append(&p, &format!("{}\n{}\n", &long[long.len() - 5..], say("three")));
    assert_eq!(read(Provider::Claude, &p, 1, 9).unwrap().total, 3);
}

/// Real transcripts, sizes and times only: `TALK_FILE=… cargo test -p coool-core words_of_a_real -- --ignored --nocapture`.
#[test]
#[ignore]
fn words_of_a_real_conversation() {
    let Ok(p) = std::env::var("TALK_FILE") else { return };
    let provider = if p.contains("/.codex/") { Provider::Codex } else { Provider::Claude };
    for _ in 0..2 {
        let t = std::time::Instant::now();
        let w = words(provider, Path::new(&p), 0, &[], 120_000).unwrap();
        let size = |l: &[Line]| l.iter().map(|l| l.text.chars().count()).sum::<usize>();
        eprintln!("{:?}: summary {:?}, short {} ({}), said {} ({}), more {}", t.elapsed(), w.summary.map(|s| s.text.chars().count()), w.short.len(), size(&w.short), w.said.len(), size(&w.said), w.more);
    }
}
