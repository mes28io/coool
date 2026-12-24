//! What the Changes engine holds in memory for real transcripts, and its peak while it reads them (Claude Code's
//! `.jsonl`, with the session's `subagents/`; a `rollout-*.jsonl` is Codex's). Reads only.
//!
//!     cargo run --release -p coool-core --example changes_mem -- <transcript.jsonl>...

use coool_core::changes::record::Kind;
use coool_core::changes::{Changes, Request, Scope, Source};
use std::alloc::{GlobalAlloc, Layout, System};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
struct Counting;

fn grow(n: usize) {
    PEAK.fetch_max(LIVE.fetch_add(n, Relaxed) + n, Relaxed);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        grow(l.size());
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        grow(n);
        LIVE.fetch_sub(l.size(), Relaxed);
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static A: Counting = Counting;

fn mb(n: usize) -> usize {
    n >> 20
}

fn main() {
    let eng = Changes::new(None);
    // An empty folder: no git commands, nothing of the projects themselves is changed or listed.
    let cwd = std::env::temp_dir().join(format!("coool-changes-mem-{}", std::process::id()));
    std::fs::create_dir_all(&cwd).unwrap();
    for a in std::env::args().skip(1) {
        let path = PathBuf::from(&a);
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let kind = if name.starts_with("rollout-") { Kind::Codex } else { Kind::Claude };
        let mut sources = vec![Source { kind, agent: None, path: path.clone() }];
        let subs = path.parent().unwrap_or(Path::new(".")).join(&name).join("subagents");
        for e in std::fs::read_dir(&subs).into_iter().flatten().flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "jsonl") {
                sources.push(Source { kind, agent: Some(p.file_stem().unwrap().to_string_lossy().into_owned()), path: p });
            }
        }
        let size: u64 = sources.iter().filter_map(|s| std::fs::metadata(&s.path).ok()).map(|m| m.len()).sum();
        let before = LIVE.load(Relaxed);
        PEAK.store(before, Relaxed);
        let t = Instant::now();
        let w = eng.load_wire(&Request { key: &name, cwd: &cwd, sources: &sources, scope: Scope::Chat, external: true }, 0, true);
        let took = t.elapsed().as_millis();
        let (total, turns) = w.set.map(|s| (s.total, s.turns.map_or(0, |t| t.len()))).unwrap_or_default();
        println!(
            "{:.8} files {} ({} MB) | held {} MB | peak {} MB | {took} ms | {total} changed files, {turns} turns",
            name,
            sources.len(),
            size >> 20,
            mb(LIVE.load(Relaxed).saturating_sub(before)),
            mb(PEAK.load(Relaxed).saturating_sub(before))
        );
    }
    let _ = std::fs::remove_dir(&cwd);
}
