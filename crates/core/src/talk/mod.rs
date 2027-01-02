//! Looking things up in a chat's earlier conversation: when a chat moves from one model's CLI to another's, the new
//! model asks for what it needs instead of being handed everything. A read-only reader over the CLI's own
//! transcript (main thread only; no thinking).
//!
//! A conversation is a list of entries numbered from 1 in file order, so a number keeps naming the same entry
//! while the file grows. One transcript line can hold several. The files reach 1.5 GB with lines of several MB, so
//! nothing here loads one whole: a small index remembers where the lines with entries are, and the base64 of
//! images is cut out of a line before it is parsed.
//!
//! Codex is read through [`crate::rollout`], so a reverted or forked thread shows its whole history. Compressed
//! (`.zst`) rollouts are not read. OpenCode and Gemini chats are read from coool's own record of them
//! ([`crate::chat::acp_store`]), never from those CLIs' stores.

use crate::model::Provider;
use crate::util::{local_offset_secs, parse_rfc3339, parse_rfc3339_ms};
use anyhow::{Context, Result, bail};
use memchr::{memchr, memmem};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// [`find`]'s snippet, in characters, and how much of it comes before the hit.
const SNIPPET: usize = 300;
const SNIPPET_LEAD: usize = 100;
/// Each entry of [`read`] and [`tail`].
const CLIP: usize = 1500;
/// All the text of one answer.
const ANSWER: usize = 24_000;
/// One [`entry`] answer.
const ENTRY: usize = 20_000;
/// The most matches [`find`] returns.
const FIND_MAX: usize = 100;
/// Files whose index is kept.
const CACHED: usize = 4;
const THREADS: u64 = 4;
/// Below this many bytes one thread is as quick.
const PARALLEL_FROM: u64 = 8 << 20;
/// Lines longer than this have their base64 cut out before parsing.
const ELIDE_FROM: usize = 16 << 10;
/// [`words`]: one message at most, the older ones shortened, and all of those together.
const SAID: usize = 12_000;
const SHORT: usize = 300;
const SHORTS: usize = 24_000;
/// Who said it and when, as it is shown.
const AROUND: usize = 60;
/// How many of them are tried: Codex encrypts its own now.
const SUMMARIES: usize = 3;
/// A CLI's own summary of a conversation (Claude Code's are about 30,000).
const SUMMARY: usize = 48_000;
/// Bytes before the indexed end, compared to tell an append from a rewrite.
const SEAM: u64 = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    /// The person's message.
    Person,
    /// The agent's words.
    Agent,
    /// A tool call.
    Step,
    /// A tool result.
    Result,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Line {
    pub n: usize,
    /// Local "YYYY-MM-DD HH:MM" ("" when the record has no time).
    pub at: String,
    pub who: Who,
    /// Clipped (a '…' marks where).
    pub text: String,
    /// The entry's full length in characters.
    pub chars: usize,
    /// Epoch milliseconds (0: unknown); for putting the parts of one chat in order.
    #[serde(skip)]
    pub ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Found {
    pub lines: Vec<Line>,
    /// Entries in the whole conversation.
    pub total: usize,
    /// [`find`]: older matches were left out. [`read`] / [`tail`]: the answer was full before the range was done.
    pub more: bool,
}

/// The entries that contain all of `words` (any case), newest first, each as a snippet round the first hit. No
/// words: the newest entries (of `who`).
pub fn find(provider: Provider, path: &Path, words: &str, who: Option<Who>, limit: usize) -> Result<Found> {
    let idx = index(provider, path)?;
    let words: Vec<String> = words.split_whitespace().map(fold).collect();
    let limit = limit.clamp(1, FIND_MAX);
    let recs: Vec<Rec> = idx.recs.iter().filter(|r| who.is_none_or(|w| r.mask & bit(w) != 0)).copied().collect();
    // Each part keeps its own newest `limit` and says whether it had more.
    let scan = |part: &[Rec]| -> Result<(VecDeque<Line>, bool)> {
        let mut hits = VecDeque::new();
        let mut dropped = false;
        for_lines(provider, path, part, &[], |rec, at, entries| {
            for (k, (w, text)) in entries.into_iter().enumerate() {
                if who.is_some_and(|x| x != w) {
                    continue;
                }
                let folded = fold(&text);
                let mut first = usize::MAX;
                if !words.iter().all(|word| folded.find(word.as_str()).map(|i| first = first.min(i)).is_some()) {
                    continue;
                }
                let hit = if words.is_empty() { 0 } else { folded[..first].chars().count() };
                let chars = text.chars().count();
                hits.push_back(Line { n: rec.first as usize + k, at: at.clone(), who: w, text: snippet(&text, chars, hit), chars, ms: rec.ms });
                if hits.len() > limit {
                    hits.pop_front();
                    dropped = true;
                }
            }
            true
        })?;
        Ok((hits, dropped))
    };
    let parts = split(&recs, idx.head_len);
    let done: Vec<Result<(VecDeque<Line>, bool)>> = if parts.len() < 2 {
        parts.into_iter().map(scan).collect()
    } else {
        std::thread::scope(|s| {
            let running: Vec<_> = parts.into_iter().map(|p| s.spawn(move || scan(p))).collect();
            running.into_iter().map(|t| t.join().unwrap_or_else(|_| bail!("searching the conversation failed"))).collect()
        })
    };
    let mut lines = Vec::new();
    let mut more = false;
    let mut room = ANSWER;
    'answer: for part in done.into_iter().rev() {
        let (hits, dropped) = part?;
        for line in hits.into_iter().rev() {
            let size = line.text.chars().count();
            if lines.len() == limit || size > room {
                more = true;
                break 'answer;
            }
            room -= size;
            lines.push(line);
        }
        more |= dropped;
    }
    Ok(Found { lines, total: idx.total(), more })
}

/// Entries `from..from + count`, in order.
pub fn read(provider: Provider, path: &Path, from: usize, count: usize) -> Result<Found> {
    let idx = index(provider, path)?;
    let from = from.max(1);
    let to = from.saturating_add(count);
    let mut lines = Vec::new();
    let mut more = false;
    let mut room = ANSWER;
    for_lines(provider, path, idx.span(from, to), &[], |rec, at, entries| {
        for (k, (who, text)) in entries.into_iter().enumerate() {
            let n = rec.first as usize + k;
            if n < from || n >= to {
                continue;
            }
            let line = clipped(n, at.clone(), who, &text);
            let size = line.text.chars().count();
            if size > room {
                more = true;
                return false;
            }
            room -= size;
            lines.push(line);
        }
        true
    })?;
    Ok(Found { lines, total: idx.total(), more })
}

/// The last `count` entries, in order. When they don't all fit one answer, the oldest of them are left out.
pub fn tail(provider: Provider, path: &Path, count: usize) -> Result<Found> {
    let idx = index(provider, path)?;
    let total = idx.total();
    let from = total.saturating_sub(count) + 1;
    let mut lines: VecDeque<Line> = VecDeque::new();
    let mut more = false;
    let mut used = 0;
    for_lines(provider, path, idx.span(from, total + 1), &[], |rec, at, entries| {
        for (k, (who, text)) in entries.into_iter().enumerate() {
            let n = rec.first as usize + k;
            if n < from || n > total {
                continue;
            }
            let line = clipped(n, at.clone(), who, &text);
            used += line.text.chars().count();
            lines.push_back(line);
            while used > ANSWER {
                let Some(old) = lines.pop_front() else { break };
                used -= old.text.chars().count();
                more = true;
            }
        }
        true
    })?;
    Ok(Found { lines: lines.into(), total, more })
}

/// Entry `n` from character `offset` on, at most 20,000 characters of it; true when more follows.
pub fn entry(provider: Provider, path: &Path, n: usize, offset: usize) -> Result<(Line, bool)> {
    let idx = index(provider, path)?;
    let mut out = None;
    for_lines(provider, path, idx.span(n, n.saturating_add(1)), &[], |rec, at, entries| {
        let Some((who, text)) = n.checked_sub(rec.first as usize).and_then(|k| entries.into_iter().nth(k)) else { return true };
        let chars = text.chars().count();
        let part: String = text.chars().skip(offset).take(ENTRY).collect();
        out = Some((Line { n, at, who, text: part, chars, ms: rec.ms }, offset.saturating_add(ENTRY) < chars));
        false
    })?;
    out.with_context(|| format!("There is no entry {n}: this conversation has {} entries, numbered from 1.", idx.total()))
}

/// What another model gets to go on with a conversation: its words as they were said, as far back as `room` characters
/// go, and what there is about everything older.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Words {
    /// What the CLI itself wrote when it last summarized the conversation; it covers everything before then.
    pub summary: Option<Summary>,
    /// The person's messages between that and `said`, shortened.
    pub short: Vec<Line>,
    /// What the person and the agent said, to the end.
    pub said: Vec<Line>,
    /// Something said is in none of these.
    pub more: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Summary {
    pub at: String,
    pub text: String,
    #[serde(skip)]
    pub ms: u64,
}

/// `after`: only what came later than this time (ms; 0: all of it).
/// `gone`: times (ms, from..to) a rewind took out of the conversation; the transcript still has them. `room` counts bytes
/// and what each message costs to show, so the whole stays bounded in any language.
pub fn words(provider: Provider, path: &Path, after: u64, gone: &[(i64, i64)], room: usize) -> Result<Words> {
    let idx = index(provider, path)?;
    let spoken: Vec<Rec> = idx.recs.iter().filter(|r| r.mask & (bit(Who::Person) | bit(Who::Agent)) != 0).copied().collect();
    let (said, all) = newest(provider, path, &idx, &spoken, &[Who::Person, Who::Agent], after, gone, SAID, room)?;
    let mut out = Words { said, ..Words::default() };
    let mut covered = None;
    // For a model that was here before only when it's needed: it also sums up what that one knows.
    for &off in idx.summaries.iter().rev().take(if after > 0 && all { 0 } else { SUMMARIES }) {
        if let Some(s) = summary(provider, path, off, gone)?.filter(|s| s.ms > after) {
            (out.summary, covered) = (Some(s), Some(off));
            break;
        }
    }
    if !all {
        let first = out.said.first().map_or(usize::MAX, |l| l.n);
        let between: Vec<Rec> = spoken.iter().filter(|r| covered.is_none_or(|c| r.off > c) && (r.first as usize) < first).copied().collect();
        let asked: Vec<Rec> = between.iter().filter(|r| r.mask & bit(Who::Person) != 0).copied().collect();
        (out.short, _) = newest(provider, path, &idx, &asked, &[Who::Person], after, gone, SHORT, SHORTS)?;
        out.short.retain(|l| l.n < first);
        out.more = !between.is_empty();
    }
    Ok(out)
}

/// The last entries of `who` in `recs` that fit `room`, in order, each cut to `max`; whether that was all of them.
#[allow(clippy::too_many_arguments)]
fn newest(provider: Provider, path: &Path, idx: &Index, recs: &[Rec], who: &[Who], after: u64, gone: &[(i64, i64)], max: usize, mut room: usize) -> Result<(Vec<Line>, bool)> {
    let mut out = Vec::new();
    // From the end in steps: the file is read forwards, and most of it isn't needed. What an earlier file holds
    // (Codex) in one: every reader that starts there builds all of it anew.
    let (head, own) = recs.split_at(recs.partition_point(|r| r.off < idx.head_len));
    for part in own.rchunks(100).chain((!head.is_empty()).then_some(head)) {
        let mut lines = VecDeque::new();
        let (mut used, mut full) = (0, false);
        let mut reached = false;
        for_lines(provider, path, part, gone, |rec, at, entries| {
            for (k, (w, text)) in entries.into_iter().enumerate().filter(|(_, (w, _))| who.contains(w)) {
                let l = Line { ms: rec.ms, ..cut(rec.first as usize + k, at.clone(), w, &text, max) };
                if after > 0 && l.ms <= after {
                    reached = true;
                    continue;
                }
                used += cost(&l);
                lines.push_back(l);
                while used > room {
                    let Some(old) = lines.pop_front() else { break };
                    used -= cost(&old);
                    full = true;
                }
            }
            true
        })?;
        room -= used;
        out.extend(lines.into_iter().rev());
        if full {
            out.reverse();
            return Ok((out, false));
        }
        if reached {
            break;
        }
    }
    out.reverse();
    Ok((out, true))
}

/// `l` as the person's older messages go along: shortened.
pub fn short(l: Line) -> Line {
    Line { chars: l.chars, ms: l.ms, ..cut(l.n, l.at, l.who, &l.text, SHORT) }
}

/// What a message takes of the room, as it is shown.
pub fn cost(l: &Line) -> usize {
    l.text.len() + 2 * l.text.matches('\n').count() + AROUND
}

/// The summary in the line at `off`, without what the CLI tells its own model around it.
fn summary(provider: Provider, path: &Path, off: u64, gone: &[(i64, i64)]) -> Result<Option<Summary>> {
    let mut line = Vec::new();
    BufReader::new(open_at(provider, path, off)?).read_until(b'\n', &mut line)?;
    let Ok(v) = serde_json::from_slice::<Value>(&line) else { return Ok(None) };
    let text = match provider {
        Provider::Claude if v["isCompactSummary"] == true => result_text(&v["message"]["content"]),
        Provider::Codex if v["type"] == "compacted" => v["payload"]["message"].as_str().unwrap_or("").to_string(),
        _ => return Ok(None),
    };
    let mut t = text.as_str();
    if t.starts_with("This session is being continued") {
        t = t.split_once("\nSummary:\n").map_or(t, |(_, r)| r);
        // "… read the full transcript at" and "Continue the conversation …" are for the model it was written for.
        for end in ["\nIf you need specific details from before compaction", "\nContinue the conversation from where it left off"] {
            t = t.rfind(end).map_or(t, |i| &t[..i]);
        }
    }
    let t = t.trim();
    let at = v["timestamp"].as_str().unwrap_or("");
    if taken_back(at, gone) {
        return Ok(None);
    }
    let ms = parse_rfc3339_ms(at).unwrap_or(0);
    let at = local_minute(at);
    Ok((!t.is_empty()).then(|| Summary { at, text: cut(0, String::new(), Who::Agent, t, SUMMARY).text, ms }))
}

// ---------------------------------------------------------------- the index

/// A transcript line that holds entries.
#[derive(Clone, Copy, Debug)]
struct Rec {
    /// Offset in the (for Codex: logical) transcript.
    off: u64,
    /// The number of its first entry.
    first: u32,
    count: u32,
    /// Which kinds of entry it holds ([`bit`]).
    mask: u8,
    /// Its time (ms; 0: unknown).
    ms: u64,
}

#[derive(Debug, Default)]
struct Index {
    file_len: u64,
    mtime: Option<SystemTime>,
    ident: (u64, u64),
    /// Codex: the length of the history taken from earlier files (see [`crate::rollout`]).
    head_len: u64,
    /// After the last whole line indexed.
    end: u64,
    /// The bytes just before `end`.
    seam: Vec<u8>,
    recs: Vec<Rec>,
    /// Where the lines are in which the CLI summarized the conversation.
    summaries: Vec<u64>,
}

impl Index {
    fn total(&self) -> usize {
        self.recs.last().map_or(0, |r| (r.first + r.count - 1) as usize)
    }

    /// The lines holding any of the entries `from..to`.
    fn span(&self, from: usize, to: usize) -> &[Rec] {
        let a = self.recs.partition_point(|r| ((r.first + r.count) as usize) <= from);
        let b = self.recs.partition_point(|r| (r.first as usize) < to);
        &self.recs[a.min(b)..b]
    }
}

static CACHE: Mutex<Vec<(PathBuf, Arc<Index>)>> = Mutex::new(Vec::new());

#[cfg(unix)]
fn ident(m: &std::fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (m.dev(), m.ino())
}

#[cfg(not(unix))]
fn ident(_: &std::fs::Metadata) -> (u64, u64) {
    (0, 0)
}

fn open_at(provider: Provider, path: &Path, from: u64) -> std::io::Result<Box<dyn Read + Send>> {
    if provider == Provider::Codex {
        return crate::rollout::open_from(path, from);
    }
    let mut f = File::open(path)?;
    f.seek(SeekFrom::Start(from))?;
    Ok(Box::new(f))
}

fn seam(provider: Provider, path: &Path, end: u64) -> std::io::Result<Vec<u8>> {
    let from = end.saturating_sub(SEAM);
    let mut v = Vec::new();
    open_at(provider, path, from)?.take(end - from).read_to_end(&mut v)?;
    Ok(v)
}

/// `path`'s index: the remembered one while the file is unchanged, extended when it only grew, else built anew.
fn index(provider: Provider, path: &Path) -> Result<Arc<Index>> {
    if path.extension().is_some_and(|e| e == "zst") {
        bail!("This conversation's file is compressed; coool can't read it.");
    }
    let meta = std::fs::metadata(path).with_context(|| format!("The conversation's file can't be read: {}", path.display()))?;
    let (file_len, mtime, id) = (meta.len(), meta.modified().ok(), ident(&meta));
    let old = CACHE.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(p, _)| p == path).map(|(_, i)| i.clone());
    if let Some(i) = &old
        && i.file_len == file_len
        && i.mtime == mtime
        && i.ident == id
    {
        keep(path, i.clone());
        return Ok(i.clone());
    }
    let grown = old.filter(|i| i.ident == id && file_len > i.file_len && seam(provider, path, i.end).is_ok_and(|s| s == i.seam));
    let (head_len, from, mut recs, mut summaries) = match &grown {
        Some(i) => (i.head_len, i.end, i.recs.clone(), i.summaries.clone()),
        None => {
            let head = (provider == Provider::Codex).then(|| crate::rollout::head(path)).flatten();
            (head.map_or(0, |h| h.bytes.len() as u64), 0, Vec::new(), Vec::new())
        }
    };
    let to = if provider == Provider::Codex { crate::rollout::len(path) } else { file_len };
    let end = build(provider, path, from, to, head_len, &mut recs, &mut summaries)?;
    let seam = seam(provider, path, end)?;
    let made = Arc::new(Index { file_len, mtime, ident: id, head_len, end, seam, recs, summaries });
    keep(path, made.clone());
    Ok(made)
}

/// Puts `path` first among the remembered files.
fn keep(path: &Path, index: Arc<Index>) {
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    c.retain(|(p, _)| p != path);
    c.insert(0, (path.to_path_buf(), index));
    c.truncate(CACHED);
}

/// A part's lines with entries, its summaries' places and where it stopped.
type Scanned = (Vec<Rec>, Vec<u64>, u64);

/// Appends the lines with entries between `from` (a line start) and `to` to `recs`, and the summaries' places; returns where the last whole
/// line ends (a half-written one is left for next time).
fn build(provider: Provider, path: &Path, from: u64, to: u64, head_len: u64, recs: &mut Vec<Rec>, summaries: &mut Vec<u64>) -> Result<u64> {
    let span = to.saturating_sub(from);
    let parts = if span < PARALLEL_FROM { 1 } else { THREADS };
    // Only the first part may start inside the head: rollout builds the head anew for every reader that does.
    let mut cuts = vec![from];
    cuts.extend((1..parts).map(|k| from + span / parts * k).filter(|&c| c > head_len));
    cuts.push(to);
    let scan = |start: u64, stop: u64| -> std::io::Result<Scanned> {
        // A part that starts mid-line leaves that line to the part before.
        let mut pos = if start == from { start } else { start - 1 };
        let mut r = BufReader::with_capacity(1 << 20, open_at(provider, path, pos)?);
        let mut line = Vec::new();
        if start != from {
            pos += r.read_until(b'\n', &mut line)? as u64;
            // The file's last line, half written: the part it starts in says where it starts.
            if line.last() != Some(&b'\n') {
                return Ok((Vec::new(), Vec::new(), from));
            }
        }
        let mut found = Vec::new();
        let mut summed = Vec::new();
        while pos < stop {
            line.clear();
            let n = r.read_until(b'\n', &mut line)?;
            if line.last() != Some(&b'\n') {
                break;
            }
            let (at, entries) = parse(provider, &line).unwrap_or_default();
            if !entries.is_empty() {
                let mask = entries.iter().fold(0, |m, (w, _)| m | bit(*w));
                found.push(Rec { off: pos, first: 0, count: entries.len() as u32, mask, ms: parse_rfc3339_ms(&at).unwrap_or(0) });
            } else if is_summary(provider, &line) {
                summed.push(pos);
            }
            pos += n as u64;
        }
        Ok((found, summed, pos))
    };
    let done: Vec<std::io::Result<Scanned>> = if cuts.len() == 2 {
        vec![scan(from, to)]
    } else {
        std::thread::scope(|s| {
            let running: Vec<_> = cuts.windows(2).map(|w| (w[0], w[1])).map(|(a, b)| s.spawn(move || scan(a, b))).collect();
            running.into_iter().map(|t| t.join().unwrap_or_else(|_| Err(std::io::Error::other("reading the conversation failed")))).collect()
        })
    };
    let mut end = from;
    let mut next = recs.last().map_or(1, |r| r.first + r.count);
    for part in done {
        let (found, summed, stopped) = part?;
        summaries.extend(summed);
        // A part inside one very long line holds nothing and stops short.
        end = end.max(stopped);
        for mut r in found {
            r.first = next;
            next += r.count;
            recs.push(r);
        }
    }
    Ok(end)
}

/// `recs` cut into runs for up to [`THREADS`] threads, by bytes.
fn split(recs: &[Rec], head_len: u64) -> Vec<&[Rec]> {
    let (Some(a), Some(b)) = (recs.first(), recs.last()) else { return Vec::new() };
    let span = b.off - a.off;
    if span < PARALLEL_FROM {
        return vec![recs];
    }
    let mut out = Vec::new();
    let mut start = 0;
    for k in 1..THREADS {
        let cut = a.off + span / THREADS * k;
        let i = recs.partition_point(|r| r.off < cut.max(head_len));
        if i > start && i < recs.len() {
            out.push(&recs[start..i]);
            start = i;
        }
    }
    out.push(&recs[start..]);
    out
}

fn taken_back(ts: &str, gone: &[(i64, i64)]) -> bool {
    !gone.is_empty() && parse_rfc3339_ms(ts).is_some_and(|t| gone.iter().any(|(from, to)| (*from..*to).contains(&(t as i64))))
}

/// Reads the lines of `recs` in order (not those `gone`) and hands each one's time and entries to `f`, until it says stop.
fn for_lines(provider: Provider, path: &Path, recs: &[Rec], gone: &[(i64, i64)], mut f: impl FnMut(&Rec, String, Vec<(Who, String)>) -> bool) -> Result<()> {
    let Some(first) = recs.first() else { return Ok(()) };
    let mut pos = first.off;
    let mut r = BufReader::with_capacity(1 << 20, open_at(provider, path, pos)?);
    let mut line = Vec::new();
    for rec in recs {
        while pos < rec.off {
            let buf = r.fill_buf()?;
            if buf.is_empty() {
                return Ok(());
            }
            let n = (rec.off - pos).min(buf.len() as u64) as usize;
            r.consume(n);
            pos += n as u64;
        }
        line.clear();
        pos += r.read_until(b'\n', &mut line)? as u64;
        // A file rewritten since it was indexed can give something else here; that is left out.
        let Some((at, entries)) = parse(provider, &line) else { continue };
        if taken_back(&at, gone) {
            continue;
        }
        if !f(rec, local_minute(&at), entries) {
            break;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- a line's entries

fn bit(w: Who) -> u8 {
    1 << w as u8
}

/// Told from its bytes: the same words inside a message have their quotes escaped.
fn is_summary(provider: Provider, line: &[u8]) -> bool {
    match provider {
        Provider::Claude => memmem::find(line, b"\"isCompactSummary\":true").is_some(),
        Provider::Codex => memmem::find(&line[..line.len().min(300)], b"\"type\":\"compacted\"").is_some(),
        _ => false,
    }
}

/// Whether a line can hold entries at all, told from its bytes.
fn may_hold(provider: Provider, line: &[u8]) -> bool {
    let has = |k: &str| memmem::find(line, k.as_bytes()).is_some();
    match provider {
        // api-request records are huge and hold nothing of the conversation.
        Provider::Claude => {
            memmem::find(&line[..line.len().min(300)], b"\"type\":\"api-request").is_none()
                && (has("\"type\":\"user\"") || has("\"type\":\"assistant\"") || has("\"type\":\"queued_command\""))
        }
        Provider::Codex => has("\"response_item\""),
        _ => true,
    }
}

/// The line without its long base64 strings (images), which are slow to parse and never shown.
fn elide(line: &[u8]) -> Cow<'_, [u8]> {
    let mut out = Cow::Borrowed(line);
    if line.len() < ELIDE_FROM {
        return out;
    }
    for key in [&b"\"data\":\""[..], b"\"base64\":\"", b";base64,"] {
        let find = memmem::Finder::new(key);
        let mut kept = Vec::new();
        let (mut done, mut at) = (0, 0);
        while let Some(i) = find.find(&out[at..]) {
            let start = at + i + key.len();
            let Some(n) = memchr(b'"', &out[start..]) else { break };
            if n > 1024 && out[start..start + n].iter().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'=')) {
                kept.extend_from_slice(&out[done..start]);
                done = start + n;
            }
            at = start + n;
        }
        if done > 0 {
            kept.extend_from_slice(&out[done..]);
            out = Cow::Owned(kept);
        }
    }
    out
}

/// A line's time, as it says it, and entries; None for a line with none.
fn parse(provider: Provider, line: &[u8]) -> Option<(String, Vec<(Who, String)>)> {
    if !may_hold(provider, line) {
        return None;
    }
    let v: Value = serde_json::from_slice(&elide(line)).ok()?;
    let mut out = Vec::new();
    match provider {
        Provider::Claude => claude_entries(&v, &mut out),
        Provider::Codex => codex_entries(&v, &mut out),
        _ => record_entries(&v, &mut out),
    }
    out.retain(|(_, t)| !t.trim().is_empty());
    (!out.is_empty()).then(|| (v["timestamp"].as_str().map(str::to_string).or_else(|| v["ts"].as_u64().map(rfc3339)).unwrap_or_default(), out))
}

fn claude_entries(v: &Value, out: &mut Vec<(Who, String)>) {
    if ["isSidechain", "isMeta", "isCompactSummary"].iter().any(|k| v[*k].as_bool() == Some(true)) {
        return;
    }
    match v["type"].as_str() {
        // A message typed while the turn ran never appears as a `user` line of its own.
        Some("attachment") if v["attachment"]["type"] == "queued_command" && v["attachment"]["commandMode"].as_str().is_none_or(|m| m == "prompt") => {
            person(&v["attachment"]["prompt"], out);
        }
        Some("user") => {
            let content = &v["message"]["content"];
            for b in content.as_array().into_iter().flatten().filter(|b| b["type"] == "tool_result") {
                out.push((Who::Result, result_text(&b["content"])));
            }
            person(content, out);
        }
        Some("assistant") if v["isApiErrorMessage"].as_bool() != Some(true) => {
            for b in v["message"]["content"].as_array().into_iter().flatten() {
                match b["type"].as_str() {
                    Some("text") => out.push((Who::Agent, b["text"].as_str().unwrap_or("").to_string())),
                    Some("tool_use") => out.push((Who::Step, step(b["name"].as_str().unwrap_or("tool"), &b["input"]))),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

/// A line of coool's own record of an OpenCode or Gemini chat (a [`crate::chat::ChatEvent`]).
fn record_entries(v: &Value, out: &mut Vec<(Who, String)>) {
    let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
    match v["type"].as_str() {
        Some("user_message") if v["steer"] != true => out.push((Who::Person, crate::tags::message(&text("text")).to_string())),
        Some("assistant_message") if v["parent_tool_id"].is_null() => out.push((Who::Agent, text("text"))),
        Some("tool_start") if v["parent_tool_id"].is_null() => out.push((Who::Step, step(&text("name"), &v["input"]))),
        Some("tool_end") => out.push((Who::Result, text("output"))),
        _ => {}
    }
}

fn codex_entries(v: &Value, out: &mut Vec<(Who, String)>) {
    if v["type"] != "response_item" {
        return;
    }
    let p = &v["payload"];
    let name = || p["name"].as_str().unwrap_or("tool");
    match p["type"].as_str() {
        Some("message") => match p["role"].as_str() {
            Some("user") => person(&p["content"], out),
            Some("assistant") => {
                let text: Vec<&str> = p["content"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()).collect();
                out.push((Who::Agent, text.join("\n")));
            }
            _ => {}
        },
        Some("function_call") => {
            let input = p["arguments"].as_str().and_then(|a| serde_json::from_str(a).ok()).unwrap_or_else(|| p["arguments"].clone());
            out.push((Who::Step, step(name(), &input)));
        }
        Some("custom_tool_call") => out.push((Who::Step, step(name(), &p["input"]))),
        Some("local_shell_call") => out.push((Who::Step, step("shell", &p["action"]))),
        Some("web_search_call") => out.push((Who::Step, step("web_search", &p["action"]))),
        Some("function_call_output" | "custom_tool_call_output") => out.push((Who::Result, result_text(&p["output"]))),
        _ => {}
    }
}

/// The person's message, if `content` (a string or content blocks) is one. As in the CLIs' own parsers here, text
/// starting with `<` is the CLI's (commands, reminders, context) unless it names coool attachments.
fn person(content: &Value, out: &mut Vec<(Who, String)>) {
    let mut parts: Vec<&str> = Vec::new();
    if let Some(s) = content.as_str() {
        parts.push(s);
    }
    for b in content.as_array().into_iter().flatten() {
        match b["type"].as_str() {
            Some("image" | "input_image") => parts.push("[image]"),
            Some("text" | "input_text") => {
                let t = b["text"].as_str().unwrap_or("");
                // Codex puts `<image name=…>` and `</image>` round an image; those are not the person's words.
                let wrapper = t.trim();
                if !((wrapper.starts_with("<image") || wrapper.starts_with("</image")) && wrapper.ends_with('>') && !wrapper.contains('\n')) {
                    parts.push(t);
                }
            }
            _ => {}
        }
    }
    let text = parts.join("\n");
    let typed = text.trim_start();
    let cli = typed.starts_with("[Request interrupted by user") || typed.starts_with("# AGENTS.md instructions") || (typed.starts_with('<') && !typed.starts_with("<attachment "));
    if !cli {
        // Less what coool put around the words (the mode, what was carried over from another model).
        out.push((Who::Person, crate::tags::message(typed).to_string()));
    }
}

/// "name input": a shell call shows its command, anything else its input as compact JSON.
fn step(name: &str, input: &Value) -> String {
    let command = matches!(name, "Bash" | "shell" | "shell_command" | "exec_command").then(|| input["command"].as_str().or(input["cmd"].as_str())).flatten();
    match command.or_else(|| input.as_str()) {
        Some(s) => format!("{name}: {s}"),
        None => format!("{name} {input}"),
    }
}

/// A tool result: a string, or its text blocks with "[image]" for each image.
fn result_text(c: &Value) -> String {
    if let Some(s) = c.as_str() {
        return s.to_string();
    }
    let parts: Vec<&str> = c
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| match b["type"].as_str() {
            Some("image" | "input_image") => Some("[image]"),
            _ => b["text"].as_str(),
        })
        .collect();
    parts.join("\n")
}

// ---------------------------------------------------------------- text

/// Lower case, one character for one, so a position in the result is a position in the original. The four Turkish
/// and English i's (I ı İ i) are one letter: "IŞIK" finds "ışık", and "FILE" still finds "file".
fn fold(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'İ' | 'ı' => 'i',
            c if c.is_ascii() => c.to_ascii_lowercase(),
            c => c.to_lowercase().next().unwrap_or(c),
        })
        .collect()
}

fn snippet(text: &str, chars: usize, hit: usize) -> String {
    let start = hit.saturating_sub(SNIPPET_LEAD).min(chars.saturating_sub(SNIPPET));
    let mut s = String::new();
    if start > 0 {
        s.push('…');
    }
    s.extend(text.chars().skip(start).take(SNIPPET));
    if start + SNIPPET < chars {
        s.push('…');
    }
    s
}

fn clipped(n: usize, at: String, who: Who, text: &str) -> Line {
    cut(n, at, who, text, CLIP)
}

fn cut(n: usize, at: String, who: Who, text: &str, max: usize) -> Line {
    let chars = text.chars().count();
    let mut s: String = text.chars().take(max).collect();
    if chars > max {
        s.push('…');
    }
    Line { n, at, who, text: s, chars, ms: 0 }
}

/// When the last thing was said or done in a conversation (ms; 0: nothing, or unknown).
pub fn last_time(provider: Provider, path: &Path) -> Result<u64> {
    Ok(index(provider, path)?.recs.last().map_or(0, |r| r.ms))
}

fn local_minute(ts: &str) -> String {
    let Some(secs) = parse_rfc3339(ts) else { return String::new() };
    minute(secs + local_offset_secs(secs))
}

/// Milliseconds as the CLIs write them in their transcripts.
fn rfc3339(ms: u64) -> String {
    let t = (ms / 1000) as i64;
    format!("{}:{:02}.{:03}Z", minute(t).replacen(' ', "T", 1), t % 60, ms % 1000)
}

fn minute(t: i64) -> String {
    let (days, rest) = (t.div_euclid(86400), t.rem_euclid(86400));
    // Civil date from days since 1970-01-01 (the inverse of days-from-civil).
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", rest / 3600, rest / 60 % 60)
}

#[cfg(test)]
mod tests;
