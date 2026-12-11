//! What the app's hub holds in memory for huge sessions, and what it writes and sends.
//!
//! Runs the launch path of the desktop app (`Hub::with_cache` + `refresh` until loaded, then the app's per-session
//! JSON memo `wire::Sent` as `Published` keeps it) and then a few refresh ticks, reporting the live Rust heap (a
//! counting allocator: bytes and blocks), the physical footprint (current and peak), bytes written to disk, the
//! parse cache's size and the JSON the page gets.
//!
//! ```sh
//! # synthetic: an ~80 MB main transcript plus ~150 subagent transcripts (~100 MB) in a throwaway HOME
//! cargo run --release -p coool-core --example mem_probe synthetic
//! # this machine's ~/.claude and ~/.codex, read only (the parse cache is a throwaway folder)
//! cargo run --release -p coool-core --example mem_probe real
//! ```
use coool_core::hub::Hub;
use coool_core::wire::Sent;
use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant};

struct Counting;
static BYTES: AtomicI64 = AtomicI64::new(0);
static BLOCKS: AtomicI64 = AtomicI64::new(0);
static PEAK: AtomicI64 = AtomicI64::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            let now = BYTES.fetch_add(l.size() as i64, Ordering::Relaxed) + l.size() as i64;
            BLOCKS.fetch_add(1, Ordering::Relaxed);
            PEAK.fetch_max(now, Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        BYTES.fetch_sub(l.size() as i64, Ordering::Relaxed);
        BLOCKS.fetch_sub(1, Ordering::Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, l, n) };
        if !q.is_null() {
            let now = BYTES.fetch_add(n as i64 - l.size() as i64, Ordering::Relaxed) + n as i64 - l.size() as i64;
            PEAK.fetch_max(now, Ordering::Relaxed);
        }
        q
    }
}

#[global_allocator]
static A: Counting = Counting;

#[derive(Default, Clone, Copy)]
struct Proc {
    footprint: u64,
    peak: u64,
    written: u64,
}

#[cfg(target_os = "macos")]
fn proc() -> Proc {
    // SAFETY: plain libc call with a zeroed out-struct of the size the flavor names.
    unsafe {
        let mut info: libc::rusage_info_v4 = std::mem::zeroed();
        if libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V4, &mut info as *mut _ as *mut libc::rusage_info_t) != 0 {
            return Proc::default();
        }
        Proc { footprint: info.ri_phys_footprint, peak: info.ri_lifetime_max_phys_footprint, written: info.ri_diskio_byteswritten }
    }
}

#[cfg(not(target_os = "macos"))]
fn proc() -> Proc {
    Proc::default()
}

fn mb(b: impl Into<f64>) -> String {
    format!("{:.1} MB", b.into() / 1e6)
}

fn report(label: &str, t0: Proc) {
    let p = proc();
    let heap = BYTES.load(Ordering::Relaxed).max(0) as f64;
    let blocks = BLOCKS.load(Ordering::Relaxed).max(0);
    println!(
        "{label:<34} heap {:>10} in {blocks:>8} blocks (avg {:>5.0} B), peak heap {:>10}, footprint {:>10} (peak {:>10}), written {:>10}",
        mb(heap),
        heap / blocks.max(1) as f64,
        mb(PEAK.load(Ordering::Relaxed) as f64),
        mb(p.footprint as f64),
        mb(p.peak as f64),
        mb((p.written - t0.written) as f64)
    );
}

fn dir_size(p: &Path) -> u64 {
    std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| if e.path().is_dir() { dir_size(&e.path()) } else { e.metadata().map(|m| m.len()).unwrap_or(0) }).sum()
}

/// A small deterministic generator (no rand crate in the tree).
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + (self.next() as usize) % (hi - lo)
    }
}

const WORDS: &[&str] = &["the", "hub", "session", "fn", "let", "mut", "struct", "impl", "match", "Some", "None", "return", "error", "path", "file", "line", "value", "config", "render", "state", "index", "cache", "payload", "transcript", "agent", "tool", "result", "{", "}", "=>", "();", "//", "\\n", "\"quoted\""];

fn text(r: &mut Rng, bytes: usize) -> String {
    let mut s = String::with_capacity(bytes + 16);
    while s.len() < bytes {
        s.push_str(WORDS[r.range(0, WORDS.len())]);
        s.push(if r.range(0, 12) == 0 { '\n' } else { ' ' });
    }
    s
}

fn js(s: &str) -> String {
    serde_json::to_string(s).unwrap()
}

/// One Claude Code transcript of about `target` bytes: prompts, assistant text, tool calls with big results
/// (5-50 KB, repeated in `toolUseResult` as Claude Code does), and `agents` Agent calls launching subagents.
fn transcript(r: &mut Rng, sid: &str, cwd: &str, target: usize, agents: &[(String, String)], out: &mut impl std::io::Write) -> usize {
    let mut n = 0usize;
    let mut i = 0usize;
    let mut next_agent = 0usize;
    let ts = |i: usize| format!("2026-12-11T{:02}:{:02}:{:02}.000Z", 8 + (i / 3600) % 12, (i / 60) % 60, i % 60);
    let mut w = |l: String, n: &mut usize| {
        *n += l.len() + 1;
        let _ = writeln!(out, "{l}");
    };
    w(format!("{{\"type\":\"user\",\"sessionId\":\"{sid}\",\"cwd\":{},\"entrypoint\":\"cli\",\"timestamp\":\"{}\",\"uuid\":\"u0\",\"message\":{{\"role\":\"user\",\"content\":{}}}}}", js(cwd), ts(0), js(&text(r, 600))), &mut n);
    while n < target {
        i += 1;
        let t = ts(i);
        if i % 40 == 0 {
            w(format!("{{\"type\":\"user\",\"sessionId\":\"{sid}\",\"cwd\":{},\"timestamp\":\"{t}\",\"uuid\":\"u{i}\",\"message\":{{\"role\":\"user\",\"content\":{}}}}}", js(cwd), js(&{ let k = r.range(80, 3000); text(r, k) })), &mut n);
        }
        let usage = format!("{{\"input_tokens\":{},\"cache_creation_input_tokens\":{},\"cache_read_input_tokens\":{},\"output_tokens\":{}}}", r.range(1, 50), r.range(0, 4000), r.range(20000, 150000), r.range(20, 2000));
        // Assistant text (some long), then a tool call.
        if r.range(0, 3) == 0 {
            w(format!("{{\"type\":\"assistant\",\"sessionId\":\"{sid}\",\"cwd\":{},\"timestamp\":\"{t}\",\"uuid\":\"a{i}\",\"message\":{{\"id\":\"msg_{sid}_{i}\",\"model\":\"claude-opus-5-5\",\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":{}}}],\"usage\":{usage}}}}}", js(cwd), js(&{ let k = r.range(200, 6000); text(r, k) })), &mut n);
        }
        let tid = format!("toolu_{sid}_{i}");
        let agent = (i % 25 == 0 && next_agent < agents.len()).then(|| {
            next_agent += 1;
            &agents[next_agent - 1]
        });
        let (name, input) = match (agent, r.range(0, 4)) {
            (Some((_, desc)), _) => ("Agent", format!("{{\"description\":{},\"subagent_type\":\"general-purpose\",\"prompt\":{}}}", js(desc), js(&text(r, 2000)))),
            (None, 0) => ("Bash", format!("{{\"command\":{},\"description\":\"run it\"}}", js(&format!("cargo test -p x {}", r.range(0, 1000))))),
            (None, 1) => ("Edit", format!("{{\"file_path\":\"/w/src/lib.rs\",\"old_string\":{},\"new_string\":{}}}", js(&text(r, 1500)), js(&text(r, 1800)))),
            (None, 2) => ("Write", format!("{{\"file_path\":\"/w/src/new.rs\",\"content\":{}}}", js(&{ let k = r.range(2000, 12000); text(r, k) }))),
            _ => ("Read", "{\"file_path\":\"/w/src/hub.rs\"}".to_string()),
        };
        w(format!("{{\"type\":\"assistant\",\"sessionId\":\"{sid}\",\"cwd\":{},\"timestamp\":\"{t}\",\"uuid\":\"b{i}\",\"message\":{{\"id\":\"msg_{sid}_{i}b\",\"model\":\"claude-opus-5-5\",\"role\":\"assistant\",\"content\":[{{\"type\":\"tool_use\",\"id\":\"{tid}\",\"name\":\"{name}\",\"input\":{input}}}],\"usage\":{usage}}}}}", js(cwd)), &mut n);
        let body = { let k = r.range(5_000, 50_000); text(r, k) };
        let extra = match agent {
            Some((aid, _)) => format!("{{\"status\":\"completed\",\"agentId\":\"{aid}\",\"content\":[{{\"type\":\"text\",\"text\":{}}}]}}", js(&body[..body.len().min(4000)])),
            None => format!("{{\"stdout\":{},\"stderr\":\"\",\"interrupted\":false}}", js(&body)),
        };
        w(format!("{{\"type\":\"user\",\"sessionId\":\"{sid}\",\"cwd\":{},\"timestamp\":\"{t}\",\"uuid\":\"r{i}\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"{tid}\",\"content\":{}}}]}},\"toolUseResult\":{extra}}}", js(cwd), js(&body)), &mut n);
        if i % 40 == 39 {
            w(format!("{{\"type\":\"system\",\"subtype\":\"turn_duration\",\"timestamp\":\"{t}\",\"durationMs\":1000}}"), &mut n);
        }
    }
    w("{\"type\":\"ai-title\",\"aiTitle\":\"Memory probe\"}".into(), &mut n);
    n
}

/// `home/.claude/projects/-w/<sid>.jsonl` (`main_mb`) with `agents` subagents in `<sid>/subagents/` (`agents_mb` in all),
/// plus a registry entry naming this process, so the session is live like the owner's.
fn synthetic(home: &Path, main_mb: usize, agents: usize, agents_mb: usize) -> PathBuf {
    let proj = home.join(".claude/projects/-w");
    let sid = "5e5d2a1c-0000-4000-8000-000000000001";
    let sub = proj.join(sid).join("subagents");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::create_dir_all(home.join(".codex/sessions")).unwrap();
    let mut r = Rng(0x9e3779b97f4a7c15);
    let list: Vec<(String, String)> = (0..agents).map(|i| (format!("a{i:016x}"), format!("subtask {i}"))).collect();
    let main = proj.join(format!("{sid}.jsonl"));
    let mut f = std::io::BufWriter::new(std::fs::File::create(&main).unwrap());
    transcript(&mut r, sid, "/w", main_mb << 20, &list, &mut f);
    drop(f);
    for (aid, desc) in &list {
        let size = r.range((agents_mb << 20) / agents / 3, (agents_mb << 20) / agents * 5 / 3);
        let mut f = std::io::BufWriter::new(std::fs::File::create(sub.join(format!("agent-{aid}.jsonl"))).unwrap());
        transcript(&mut r, sid, "/w", size, &[], &mut f);
        std::fs::write(sub.join(format!("agent-{aid}.meta.json")), format!("{{\"agentType\":\"general-purpose\",\"description\":{},\"finished\":true}}", js(desc))).unwrap();
    }
    let reg = home.join(".claude/sessions");
    std::fs::create_dir_all(&reg).unwrap();
    let pid = std::process::id();
    std::fs::write(reg.join(format!("{pid}.json")), format!("{{\"pid\":{pid},\"sessionId\":\"{sid}\",\"cwd\":\"/w\",\"status\":\"busy\",\"startedAt\":1}}")).unwrap();
    main
}

fn keyed(all: Vec<coool_core::model::Session>) -> Vec<(String, coool_core::model::Session)> {
    all.into_iter().map(|s| (format!("{}:{}", s.provider.label(), s.id), s)).collect()
}

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_else(|| "synthetic".into());
    let ticks: usize = std::env::args().nth(2).and_then(|a| a.parse().ok()).unwrap_or(5);
    let scratch = std::env::temp_dir().join(format!("coool-mem-probe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).unwrap();
    if mode == "synthetic" {
        let home = scratch.join("home");
        let t = Instant::now();
        let main = synthetic(&home, 80, 150, 100);
        println!("synthetic: main {} , subagents {} , made in {:.1}s", mb(std::fs::metadata(&main).unwrap().len() as f64), mb(dir_size(&main.with_extension("").join("subagents")) as f64), t.elapsed().as_secs_f64());
        // SAFETY: single-threaded here, before the hub starts any thread.
        unsafe { std::env::set_var("HOME", &home) };
    }
    if mode == "chatlog" {
        // A chat's event log (written by the `chat_log_size` test) held as the app's mirror holds it, and what one
        // `chat_replay` costs on top: the clone `events_since(0)` makes, and its JSON.
        let p = std::env::args().nth(2).expect("chatlog <file>");
        let t0 = proc();
        let log: std::collections::VecDeque<coool_core::chat::ChatEvent> =
            std::fs::read_to_string(&p).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        report(&format!("log held ({} events)", log.len()), t0);
        let base = BYTES.load(Ordering::Relaxed);
        PEAK.store(base, Ordering::Relaxed);
        let t = Instant::now();
        let clone: Vec<coool_core::chat::ChatEvent> = log.iter().cloned().collect();
        let json = serde_json::to_string(&clone).unwrap();
        println!("chat_replay before (clone, then JSON): {} in {:.0} ms; heap on top of the log at peak {}", mb(json.len() as f64), t.elapsed().as_secs_f64() * 1e3, mb((PEAK.load(Ordering::Relaxed) - base) as f64));
        drop((clone, json));
        let base = BYTES.load(Ordering::Relaxed);
        PEAK.store(base, Ordering::Relaxed);
        let t = Instant::now();
        let json = coool_core::chat::replay_json(log.iter(), log.len() as u64);
        println!("chat_replay after (JSON from the log): {} in {:.0} ms; heap on top of the log at peak {}", mb(json.len() as f64), t.elapsed().as_secs_f64() * 1e3, mb((PEAK.load(Ordering::Relaxed) - base) as f64));
        return;
    }
    if mode == "earlier" {
        // `history_earlier`: a whole transcript's timeline, uncapped, as the app keeps it (one at a time).
        for p in std::env::args().skip(2) {
            let t0 = proc();
            let t = Instant::now();
            let f = Hub::full_activity(coool_core::model::Provider::Claude, Path::new(&p)).unwrap();
            let full: usize = f.iter().map(|a| a.full.as_deref().map_or(0, str::len)).sum();
            println!("{} entries ({} with full text, {}), {:.1}s", f.len(), f.iter().filter(|a| a.full.is_some()).count(), mb(full as f64), t.elapsed().as_secs_f64());
            report("  earlier held", t0);
            drop(f);
        }
        return;
    }
    let own = scratch.join("own-sessions.json");
    let t0 = proc();
    report("start", t0);
    for round in ["cold (empty cache)", "warm (from cache)"] {
        let cache = scratch.join("cache");
        let t = Instant::now();
        let w0 = proc();
        let mut hub = Hub::with_cache(Duration::from_secs(24 * 3600), Some(cache.clone()));
        hub.set_own_sessions_file(Some(own.clone()));
        let deadline = Instant::now() + Duration::from_secs(900);
        let mut all = hub.refresh(false);
        while hub.loading() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            all = hub.refresh(false);
        }
        let took = t.elapsed();
        report(&format!("{round}: loaded"), t0);
        println!("  {} sessions in {:.1}s; disk written this round {}; cache {}", all.len(), took.as_secs_f64(), mb((proc().written - w0.written) as f64), mb(dir_size(&cache) as f64));
        // The app's memo: every session's JSON in parts (`Published`).
        let mut memo: HashMap<String, Sent> = HashMap::new();
        let mut sizes: Vec<(usize, usize, usize, String)> = Vec::new();
        for (k, s) in keyed(all) {
            let n_agents = s.agents.len();
            let acts = s.activity.len() + s.agents.iter().map(|a| a.activity.len()).sum::<usize>();
            let sent = Sent::new(s, None, None);
            sizes.push((sent.to_json().len(), n_agents, acts, k.clone()));
            memo.insert(k, sent);
        }
        sizes.sort_by(|a, b| b.cmp(a));
        let total: usize = sizes.iter().map(|s| s.0).sum();
        report(&format!("{round}: + app JSON memo"), t0);
        let mut line = String::new();
        for (len, ag, acts, _) in sizes.iter().take(4) {
            let _ = write!(line, "{} ({ag} agents, {acts} entries); ", mb(*len as f64));
        }
        println!("  full `sessions` payload {}; biggest sessions: {line}", mb(total as f64));
        for i in 0..ticks {
            std::thread::sleep(Duration::from_millis(500));
            let all = hub.refresh(false);
            let mut changed = 0;
            for (k, s) in keyed(all) {
                let prev = memo.remove(&k);
                if prev.as_ref().is_some_and(|p| p.same(&s, &None)) {
                    memo.insert(k, prev.unwrap());
                    continue;
                }
                changed += 1;
                memo.insert(k, Sent::new(s, None, prev.as_ref()));
            }
            report(&format!("{round}: tick {i} ({changed} changed)"), t0);
        }
        drop(memo);
        drop(hub);
        report(&format!("{round}: dropped"), t0);
    }
    let _ = std::fs::remove_dir_all(&scratch);
}
