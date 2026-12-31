//! Written rules as automatic checks (docs/RULES.md): `.coool/rules/<id>.json`. A rule only matches text, so running
//! one someone else wrote is safe; it counts only while it catches every `bad` sample and passes every `good` one.

mod tools;
pub use tools::{Ctx, call, tools};

#[cfg(test)]
mod tests;

use crate::features::fsx;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const MAX_RULES: usize = 200;
const MAX_SAMPLES: usize = 20;
const MAX_SAMPLE: usize = 4096;
/// Source files bigger than this are skipped (and listed).
const MAX_FILE: u64 = 2 << 20;
/// Findings returned (all are counted).
const MAX_FINDINGS: usize = 200;
/// Matches per rule and file that are looked at.
const PER_FILE: usize = 2000;
/// Matches a thread collects before it stops and says so.
const PER_RUN: usize = 20_000;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Forbid,
    Require,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Line,
    File,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Retired {
    /// The person's words.
    pub said: String,
    pub ms: u64,
}

/// A misspelt key must not quietly widen or narrow a rule, so unknown ones break it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    /// The sentence.
    pub rule: String,
    pub why: String,
    pub on: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub except: Vec<String>,
    pub kind: Kind,
    pub regex: String,
    #[serde(default)]
    pub mode: Mode,
    pub bad: Vec<String>,
    pub good: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired: Option<Retired>,
}

struct Compiled {
    rule: Rule,
    re: regex::Regex,
    on: Vec<regex::Regex>,
    except: Vec<regex::Regex>,
}

impl Compiled {
    fn applies(&self, path: &str) -> bool {
        self.on.iter().any(|g| g.is_match(path)) && !self.except.iter().any(|g| g.is_match(path))
    }

    /// Where `text` breaks the rule: (line from 1, or 0 for "the file lacks it"; that line).
    fn hits<'a>(&self, text: &'a str) -> Vec<(usize, &'a str)> {
        match (self.rule.kind, self.rule.mode) {
            (Kind::Forbid, Mode::Line) => text.lines().enumerate().filter(|(_, l)| self.re.is_match(l)).map(|(i, l)| (i + 1, l)).take(PER_FILE + 1).collect(),
            (Kind::Forbid, Mode::File) => {
                let (mut line, mut seen) = (1, 0);
                let mut out = Vec::new();
                for m in self.re.find_iter(text).take(PER_FILE + 1) {
                    line += text.as_bytes()[seen..m.start()].iter().filter(|b| **b == b'\n').count();
                    seen = m.start();
                    let from = text[..m.start()].rfind('\n').map_or(0, |i| i + 1);
                    out.push((line, text[from..].lines().next().unwrap_or("")));
                }
                out
            }
            (Kind::Require, Mode::Line) if text.lines().any(|l| self.re.is_match(l)) => Vec::new(),
            (Kind::Require, Mode::File) if self.re.is_match(text) => Vec::new(),
            (Kind::Require, _) => vec![(0, "")],
        }
    }
}

/// Checks a rule and proves it on its samples; the error says exactly which one failed.
fn compile(rule: Rule) -> Result<Compiled, String> {
    if !fsx::valid_slug(&rule.id) {
        return Err(format!("id {:?}: lowercase letters, digits and `-` (48 at most)", rule.id));
    }
    for (name, v) in [("rule", &rule.rule), ("why", &rule.why), ("regex", &rule.regex)] {
        if v.trim().is_empty() || v.len() > 500 {
            return Err(format!("`{name}` must have 1 to 500 characters"));
        }
    }
    if rule.on.is_empty() || rule.on.len() > 50 || rule.except.len() > 50 {
        return Err("`on` needs 1 to 50 globs (`except` at most 50)".into());
    }
    for (name, v) in [("bad", &rule.bad), ("good", &rule.good)] {
        if v.is_empty() || v.len() > MAX_SAMPLES || v.iter().any(|s| s.len() > MAX_SAMPLE) {
            return Err(format!("`{name}` needs 1 to {MAX_SAMPLES} samples of at most {MAX_SAMPLE} characters"));
        }
    }
    let re = regex::RegexBuilder::new(&rule.regex).size_limit(1 << 20).dfa_size_limit(1 << 20).build().map_err(|e| format!("regex: {e}"))?;
    let globs = |v: &[String]| v.iter().map(|g| fsx::glob(g)).collect::<Result<Vec<_>, _>>();
    let c = Compiled { on: globs(&rule.on)?, except: globs(&rule.except)?, re, rule };
    for (i, s) in c.rule.bad.iter().enumerate() {
        if c.hits(s).is_empty() {
            return Err(format!("it does not catch bad sample {}: {s:?}", i + 1));
        }
    }
    for (i, s) in c.rule.good.iter().enumerate() {
        if !c.hits(s).is_empty() {
            return Err(format!("it flags good sample {}: {s:?}", i + 1));
        }
    }
    Ok(c)
}

#[derive(Debug, Serialize)]
pub struct Broken {
    pub id: String,
    pub why: String,
}

#[derive(Default)]
pub struct Loaded {
    active: Vec<Compiled>,
    pub retired: Vec<Rule>,
    /// Never skipped silently: every answer carries these.
    pub broken: Vec<Broken>,
    lost: Vec<String>,
}

impl Loaded {
    pub fn rules(&self) -> Vec<&Rule> {
        self.active.iter().map(|c| &c.rule).collect()
    }
}

fn rules_dir(root: &Path, create: bool) -> Result<Option<PathBuf>, String> {
    fsx::sub_dir(root, &[".coool", "rules"], create)
}

fn read_rule(root: &Path, id: &str) -> Result<Rule, String> {
    let bytes = fsx::read_capped(root, &format!(".coool/rules/{id}.json"), fsx::MAX_DEF).ok_or("can't be read (a link, not a file, or over 64 KB)")?;
    let r: Rule = serde_json::from_slice(&bytes).map_err(|e| format!("not a rule: {e}"))?;
    if r.id != id {
        return Err(format!("its id {:?} is not its file name", r.id));
    }
    Ok(r)
}

/// Every rule of the project, each proven again.
pub fn load(root: &Path) -> Result<Loaded, String> {
    let root = fsx::root_of(root)?;
    let mut out = Loaded::default();
    let Some(dir) = rules_dir(&root, false)? else { return Ok(out) };
    let ids = fsx::defs(&dir, ".json");
    if ids.len() > MAX_RULES {
        out.broken.push(Broken { id: String::new(), why: format!("{} rule files, only the first {MAX_RULES} are read", ids.len()) });
    }
    for id in ids.into_iter().take(MAX_RULES) {
        match read_rule(&root, &id) {
            Ok(r) if r.retired.is_some() => out.retired.push(r),
            Ok(r) => match compile(r) {
                Ok(c) => out.active.push(c),
                Err(why) => out.broken.push(Broken { id, why }),
            },
            Err(why) => out.broken.push(Broken { id, why }),
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------------------------------------ checking

#[derive(Debug, Default, Clone)]
pub struct Options {
    /// Only these files (None: the whole tree).
    pub files: Option<Vec<String>>,
    /// Tell what was added since this commit from what was there before.
    pub base: Option<String>,
    /// The base's rules hold as they were there: a change can't edit, break, retire or delete a rule and pass by it.
    pub hold: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Finding {
    pub rule: String,
    pub file: String,
    /// 0: a `require` rule the file doesn't meet.
    pub line: usize,
    pub excerpt: String,
    pub text: String,
    pub why: String,
    /// None: no base to compare with.
    pub new: Option<bool>,
    #[serde(skip)]
    key: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Allowed {
    pub rule: String,
    pub file: String,
    pub line: usize,
    pub reason: String,
}

#[derive(Debug, Serialize)]
pub struct Skipped {
    pub file: String,
    pub why: &'static str,
}

#[derive(Debug, Default, Serialize)]
pub struct Report {
    /// New ones first; at most 200 of `total`.
    pub findings: Vec<Finding>,
    pub total: usize,
    /// So many matches that not all were looked at: fix the rule or the files and check again.
    pub truncated: bool,
    pub new: usize,
    pub old: usize,
    /// Exceptions taken (`coool-allow`), with their reasons.
    pub allowed_count: usize,
    pub allowed: Vec<Allowed>,
    pub broken: Vec<Broken>,
    /// Rules whose `on` matches no file: they check nothing.
    pub dead: Vec<String>,
    /// Rule files changed or removed since the base.
    pub rules_changed: Vec<String>,
    /// With [`Options::hold`]: the base's rules that are gone, broken or check something else now. (A retired one isn't
    /// here: that is how a rule ends.)
    pub lost: Vec<String>,
    pub skipped: Vec<Skipped>,
    pub files_checked: usize,
    pub ms: u64,
}

static ALLOW: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"coool-allow:[ \t]*([a-z0-9-]+)(.*)").unwrap());

/// The reason of an exception for `id` on this line, if it gives one.
fn allows(line: &str, id: &str) -> Option<String> {
    let c = ALLOW.captures(line)?;
    let reason = c[2][..c[2].floor_char_boundary(500)].trim().trim_end_matches("*/").trim_end_matches("-->").trim_end_matches('}').trim_matches(|x: char| x.is_whitespace() || ":-".contains(x));
    (&c[1] == id && reason.chars().filter(|c| c.is_alphanumeric()).count() >= 3).then(|| reason.to_string())
}

fn skip_by_name(p: &str) -> bool {
    let name = p.rsplit('/').next().unwrap_or(p);
    matches!(name, "Cargo.lock" | "package-lock.json" | "pnpm-lock.yaml" | "yarn.lock")
        || [".min.js", ".min.css", ".map"].iter().any(|e| name.ends_with(e))
        || p.split('/').rev().skip(1).any(|d| matches!(d, "node_modules" | "target" | "dist" | "generated"))
}

/// A file's text, or why it isn't checked (None: gone or a link, nothing to say).
fn text_of(root: &Path, p: &str) -> Result<String, Option<&'static str>> {
    if skip_by_name(p) {
        return Err(Some("generated"));
    }
    let meta = std::fs::symlink_metadata(root.join(p)).map_err(|_| None)?;
    if !meta.is_file() {
        return Err(meta.is_symlink().then_some("a link"));
    }
    let bytes = fsx::read_capped(root, p, MAX_FILE).ok_or(Some("too big or unreadable"))?;
    if bytes[..bytes.len().min(8192)].contains(&0) {
        return Err(Some("binary"));
    }
    let text = String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
    if text.lines().take(3).any(|l| l.contains("@generated")) {
        return Err(Some("marked @generated"));
    }
    Ok(text)
}

/// A line's own text, as a number: one very long line can match thousands of times.
fn line_key(line: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    line.trim().hash(&mut h);
    h.finish()
}

fn excerpt(line: &str) -> String {
    let line = line.trim();
    crate::util::truncate(&crate::util::redact(&line[..line.floor_char_boundary(2000)]), 160)
}

/// One file against the rules that apply to it. False: it has more matches than are looked at.
fn check_text(rules: &[Compiled], path: &str, text: &str, findings: &mut Vec<Finding>, allowed: &mut Vec<Allowed>) -> bool {
    let mut lines: Option<Vec<&str>> = None;
    let mut all = true;
    for c in rules.iter().filter(|c| c.applies(path)) {
        let mut hits = c.hits(text);
        all &= hits.len() <= PER_FILE;
        hits.truncate(PER_FILE);
        // Many matches on one very long line: looked at once.
        let mut last: Option<(usize, Option<String>, u64, String)> = None;
        for (line, src) in hits {
            let lines = lines.get_or_insert_with(|| text.lines().collect());
            let at: Vec<usize> = if line == 0 { (0..lines.len().min(5)).collect() } else { [line.checked_sub(1), line.checked_sub(2)].into_iter().flatten().collect() };
            if last.as_ref().is_none_or(|l| l.0 != line) {
                last = Some((line, at.iter().filter_map(|&i| lines.get(i)).find_map(|l| allows(l, &c.rule.id)), line_key(src), excerpt(src)));
            }
            let Some((_, reason, key, excerpt)) = last.clone() else { continue };
            match reason {
                Some(reason) => allowed.push(Allowed { rule: c.rule.id.clone(), file: path.into(), line, reason }),
                None => findings.push(Finding { rule: c.rule.id.clone(), file: path.into(), line, excerpt, text: c.rule.rule.clone(), why: c.rule.why.clone(), new: None, key }),
            }
        }
    }
    all
}

/// Marks each finding new or old against commit `sha`: old ones are those the base already had, matched by the line's
/// own text (so lines moving, or a file renamed, don't make them new).
fn mark_new(root: &Path, rules: &[Compiled], sha: &str, findings: &mut [Finding]) -> Result<(), String> {
    let mut flagged: Vec<String> = findings.iter().map(|f| f.file.clone()).collect();
    flagged.dedup();
    let was = fsx::blobs_at(root, sha, &flagged)?;
    // Files gone since the base: what they had may have moved.
    let gone: Vec<String> = if flagged.iter().all(|f| was.contains_key(f)) { Vec::new() } else { fsx::files_at(root, sha)?.into_iter().filter(|f| std::fs::symlink_metadata(root.join(f)).is_err()).take(2000).collect() };
    let moved = fsx::blobs_at(root, sha, &gone)?;
    // (rule, file or "" for moved, line text) -> the base's line numbers.
    let mut before: HashMap<(String, String, u64), Vec<usize>> = HashMap::new();
    for (path, bytes, as_moved) in was.iter().map(|(p, b)| (p, b, false)).chain(moved.iter().map(|(p, b)| (p, b, true))) {
        let text = String::from_utf8_lossy(bytes);
        for c in rules.iter().filter(|c| c.applies(path)) {
            let mut last = (0, 0);
            for (line, src) in c.hits(&text) {
                let file = if as_moved { String::new() } else { path.clone() };
                if last.0 != line || line == 0 {
                    last = (line, line_key(src));
                }
                before.entry((c.rule.id.clone(), file, last.1)).or_default().push(line);
            }
        }
    }
    // Same line first, so a copy of an old line is the one called new.
    for exact in [true, false] {
        for f in findings.iter_mut().filter(|f| f.new.is_none()) {
            let file = if was.contains_key(&f.file) { f.file.clone() } else { String::new() };
            // A missing requirement moves with no file of its own.
            if file.is_empty() && f.line == 0 {
                continue;
            }
            if let Some(v) = before.get_mut(&(f.rule.clone(), file, f.key)) {
                if let Some(i) = v.iter().position(|&l| !exact || l == f.line) {
                    v.swap_remove(i);
                    f.new = Some(false);
                }
            }
        }
    }
    for f in findings.iter_mut() {
        f.new.get_or_insert(true);
    }
    Ok(())
}

/// Rule files the base had that now differ or are gone. A new rule only adds a check; these can take one away.
fn rules_changed(root: &Path, sha: &str) -> Result<Vec<String>, String> {
    let paths: Vec<String> = fsx::files_at(root, sha)?.into_iter().filter(|f| f.starts_with(".coool/rules/") && f.ends_with(".json")).take(MAX_RULES * 2).collect();
    let was = fsx::blobs_at(root, sha, &paths)?;
    Ok(paths.iter().filter(|p| was.get(*p) != fsx::read_capped(root, p, fsx::MAX_DEF).as_ref()).map(|p| p[".coool/rules/".len()..p.len() - ".json".len()].to_string()).collect())
}

fn run(root: &Path, loaded: Loaded, opts: &Options) -> Result<Report, String> {
    let started = std::time::Instant::now();
    let sha = opts.base.as_deref().map(|b| fsx::commit_of(root, b)).transpose()?;
    let mut report = Report::default();
    let all = fsx::list_files(root)?;
    let rules = &loaded.active;
    report.dead = rules.iter().filter(|c| !all.iter().any(|f| c.applies(f))).map(|c| c.rule.id.clone()).collect();
    let chosen: Vec<String> = match &opts.files {
        None => all,
        Some(v) => {
            if v.len() > fsx::MAX_FILES {
                return Err("too many files".into());
            }
            let mut out = Vec::new();
            for f in v {
                let f = fsx::rel(root, f)?;
                if all.binary_search(&f).is_ok() {
                    out.push(f);
                } else {
                    report.skipped.push(Skipped { file: f, why: "not a file of the project (ignored or gone)" });
                }
            }
            out.sort();
            out.dedup();
            out
        }
    };
    // The rule files quote the very text they forbid.
    let todo: Vec<&String> = chosen.iter().filter(|f| !f.starts_with(".coool/") && rules.iter().any(|c| c.applies(f))).collect();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    let chunk = todo.len().div_ceil(threads).max(1);
    let parts = std::thread::scope(|s| {
        let handles: Vec<_> = todo
            .chunks(chunk)
            .map(|files| {
                s.spawn(move || {
                    let (mut found, mut allowed, mut skipped, mut read) = (Vec::new(), Vec::new(), Vec::new(), 0);
                    let mut all = true;
                    for f in files {
                        if found.len() + allowed.len() >= PER_RUN {
                            all = false;
                            break;
                        }
                        match text_of(root, f) {
                            Ok(t) => {
                                read += 1;
                                all &= check_text(rules, f, &t, &mut found, &mut allowed);
                            }
                            Err(Some(why)) => skipped.push(Skipped { file: (*f).clone(), why }),
                            Err(None) => {}
                        }
                    }
                    (found, allowed, skipped, read, all)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join()).collect::<Vec<_>>()
    });
    let mut findings = Vec::new();
    for p in parts {
        let (found, allowed, skipped, read, all) = p.map_err(|_| "the check stopped unexpectedly")?;
        report.truncated |= !all;
        findings.extend(found);
        report.allowed.extend(allowed);
        report.skipped.extend(skipped);
        report.files_checked += read;
    }
    if let Some(sha) = &sha {
        mark_new(root, rules, sha, &mut findings)?;
        report.rules_changed = rules_changed(root, sha)?;
    }
    report.total = findings.len();
    report.new = findings.iter().filter(|f| f.new == Some(true)).count();
    report.old = findings.iter().filter(|f| f.new == Some(false)).count();
    // Stable: new first, then as found (by file).
    findings.sort_by_key(|f| f.new == Some(false));
    findings.truncate(MAX_FINDINGS);
    report.findings = findings;
    report.allowed_count = report.allowed.len();
    report.allowed.truncate(50);
    report.skipped.truncate(50);
    report.broken = loaded.broken;
    report.lost = loaded.lost;
    report.ms = started.elapsed().as_millis() as u64;
    Ok(report)
}

/// Runs the project's rules.
pub fn check(root: &Path, opts: &Options) -> Result<Report, String> {
    let root = fsx::root_of(root)?;
    let mut loaded = load(&root)?;
    if opts.hold {
        hold(&root, &mut loaded, opts.base.as_deref().ok_or("nothing to hold the rules against")?)?;
    }
    run(&root, loaded, opts)
}

/// Puts the base's own rules in the place of what became of them since.
fn hold(root: &Path, now: &mut Loaded, base: &str) -> Result<(), String> {
    let sha = fsx::commit_of(root, base)?;
    let paths: Vec<String> = fsx::files_at(root, &sha)?.into_iter().filter(|f| f.starts_with(".coool/rules/") && f.ends_with(".json")).take(MAX_RULES).collect();
    for (path, bytes) in fsx::blobs_at(root, &sha, &paths)? {
        let id = path[".coool/rules/".len()..path.len() - ".json".len()].to_string();
        let Ok(rule) = serde_json::from_slice::<Rule>(&bytes) else { continue };
        if rule.id != id || rule.retired.is_some() {
            continue;
        }
        let Ok(c) = compile(rule) else { continue };
        let same = |a: &Rule| a.kind == c.rule.kind && a.mode == c.rule.mode && a.regex == c.rule.regex && a.on == c.rule.on && a.except == c.rule.except;
        if !now.retired.iter().any(|r| r.id == id) && !now.active.iter().any(|a| a.rule.id == id && same(&a.rule)) {
            now.lost.push(id.clone());
        }
        now.active.retain(|a| a.rule.id != id);
        now.active.push(c);
    }
    now.active.sort_by(|a, b| a.rule.id.cmp(&b.rule.id));
    Ok(())
}

/// What an agent is told when its turn broke a rule: only what it added. None: nothing to say.
pub fn fix_message(findings: &[Finding]) -> Option<String> {
    let mine: Vec<&Finding> = findings.iter().filter(|f| f.new != Some(false)).collect();
    if mine.is_empty() {
        return None;
    }
    // The project's words, each kept to its own line.
    let flat = |s: &str| s.split(char::is_control).filter(|p| !p.trim().is_empty()).collect::<Vec<_>>().join(" ");
    let mut by_rule: BTreeMap<&str, Vec<&Finding>> = BTreeMap::new();
    for f in &mine {
        by_rule.entry(&f.rule).or_default().push(f);
    }
    let mut s = String::from("Your change breaks this project's rules:\n");
    for (id, found) in by_rule.iter().take(8) {
        s += &format!("\n[{id}] {} ({})\n", flat(&found[0].text), flat(&found[0].why));
        for f in found.iter().take(5) {
            s += &if f.line == 0 { format!("  {}: missing what the rule requires\n", flat(&f.file)) } else { format!("  {}:{}: {}\n", flat(&f.file), f.line, flat(&f.excerpt)) };
        }
        if found.len() > 5 {
            s += &format!("  and {} more\n", found.len() - 5);
        }
    }
    if by_rule.len() > 8 {
        s += &format!("\nand {} more rules (call rules_check).\n", by_rule.len() - 8);
    }
    s += "\nFix these. Only where a line is right as it is, put `coool-allow: <rule id> <reason>` on it or the line above.";
    Some(s)
}

// ------------------------------------------------------------------------------------------------ writing

/// Adds a rule, proven; refused with exactly which sample failed. Returns what it finds in the tree today.
pub fn add(root: &Path, mut rule: Rule) -> Result<Report, String> {
    let root = fsx::root_of(root)?;
    rule.retired = None;
    let c = compile(rule).map_err(|e| format!("not added: {e}"))?;
    let json = serde_json::to_string_pretty(&c.rule).map_err(|e| e.to_string())? + "\n";
    if json.len() as u64 > fsx::MAX_DEF {
        return Err("not added: the rule is over 64 KB".into());
    }
    let dir = rules_dir(&root, true)?.ok_or("no rules folder")?;
    {
        let _l = fsx::lock(&dir)?;
        let name = format!("{}.json", c.rule.id);
        if std::fs::symlink_metadata(dir.join(&name)).is_ok() {
            return Err(format!("not added: a rule `{}` is there already (retired ones keep their name)", c.rule.id));
        }
        fsx::write_atomic(&dir, &name, json.as_bytes())?;
    }
    run(&root, Loaded { active: vec![c], ..Loaded::default() }, &Options::default())
}

/// Stops a rule, keeping it in its file with the person's words.
pub fn retire(root: &Path, id: &str, said: &str) -> Result<(), String> {
    let root = fsx::root_of(root)?;
    if !fsx::valid_slug(id) {
        return Err(format!("no rule {id:?}"));
    }
    if said.chars().filter(|c| c.is_alphanumeric()).count() < 2 {
        return Err("`said` must hold the person's own words asking for this".into());
    }
    let dir = rules_dir(&root, false)?.ok_or("this project has no rules")?;
    let _l = fsx::lock(&dir)?;
    let mut r = read_rule(&root, id).map_err(|e| format!("rule `{id}` {e}"))?;
    if r.retired.is_some() {
        return Err(format!("`{id}` is retired already"));
    }
    r.retired = Some(Retired { said: crate::util::truncate(said.trim(), 1000), ms: fsx::now_ms() });
    fsx::write_atomic(&dir, &format!("{id}.json"), (serde_json::to_string_pretty(&r).map_err(|e| e.to_string())? + "\n").as_bytes())
}
