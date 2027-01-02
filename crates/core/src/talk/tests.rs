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
