//! The feature map (docs/FEATURE_MAP.md): what a person can do in the project, one Markdown file per area in
//! `.coool/features/`, which agents click through after a change. Results of those click-throughs are kept outside
//! the project and count only for the exact state of the area's files they were taken on.

pub(crate) mod fsx;
mod tools;
pub use tools::{Ctx, call, tools};

#[cfg(test)]
pub(crate) mod tests;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_AREAS: usize = 200;
const MAX_STEPS: usize = 60;
const MAX_EVIDENCE: usize = 50;
/// Results kept per area.
const KEEP: usize = 100;
const DEVICES: [&str; 4] = ["browser", "iphone", "mac", "none"];
const INDEX: &str = "INDEX.md";
const SECTIONS: [&str; 4] = ["What it is", "How a user gets there", "Steps", "What usually lies"];

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Step {
    pub n: usize,
    pub action: String,
    /// What must be seen after it.
    pub see: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Area {
    pub area: String,
    pub title: String,
    pub paths: Vec<String>,
    pub start: String,
    pub device: String,
    pub what: String,
    pub how: String,
    pub steps: Vec<Step>,
    pub lies: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Problem {
    pub area: String,
    /// "error": the area can't be used as written. "warning": worth fixing.
    pub level: &'static str,
    pub message: String,
}

fn problem(area: &str, level: &'static str, message: impl Into<String>) -> Problem {
    Problem { area: area.into(), level, message: message.into() }
}

#[derive(Debug, Default, Serialize)]
pub struct Map {
    pub areas: Vec<Area>,
    pub problems: Vec<Problem>,
}

// ------------------------------------------------------------------------------------------------ parsing

fn unquote(s: &str) -> String {
    let s = s.trim();
    let q = s.len() >= 2 && (s.starts_with('"') && s.ends_with('"') || s.starts_with('\'') && s.ends_with('\''));
    if q { s[1..s.len() - 1].to_string() } else { s.to_string() }
}

/// The line ranges of a file's parts, so an edit can replace one and keep every other byte.
struct Shape<'a> {
    lines: Vec<&'a str>,
    /// The closing `---`.
    close: usize,
}

fn shape(text: &str) -> Result<Shape<'_>, String> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    if lines.first().map(|l| l.trim_start_matches('\u{feff}').trim_end()) != Some("---") {
        return Err("no front matter: the file must start with a `---` line".into());
    }
    let close = lines.iter().skip(1).position(|l| l.trim_end() == "---").ok_or("the front matter has no closing `---` line")? + 1;
    Ok(Shape { lines, close })
}

impl Shape<'_> {
    /// (heading line, end) of `## name`.
    fn section(&self, name: &str) -> Option<(usize, usize)> {
        let at = (self.close + 1..self.lines.len()).find(|&i| self.lines[i].trim_end().strip_prefix("## ") == Some(name))?;
        let end = (at + 1..self.lines.len()).find(|&i| self.lines[i].starts_with("## ")).unwrap_or(self.lines.len());
        Some((at, end))
    }

    fn body(&self, name: &str) -> Option<String> {
        self.section(name).map(|(a, b)| self.lines[a + 1..b].concat().replace("\r\n", "\n").trim().to_string())
    }

    /// (number as written, first line, end, text) of each numbered step.
    fn steps(&self) -> Vec<(usize, usize, usize, String)> {
        let Some((a, b)) = self.section("Steps") else { return Vec::new() };
        let mut out: Vec<(usize, usize, usize, String)> = Vec::new();
        for i in a + 1..b {
            let l = self.lines[i].trim_end();
            let digits = l.chars().take_while(char::is_ascii_digit).count();
            if let Some(rest) = l[digits..].strip_prefix(". ").filter(|_| digits > 0) {
                out.push((l[..digits].parse().unwrap_or(0), i, i + 1, rest.trim().to_string()));
            } else if let Some(s) = out.last_mut().filter(|s| s.2 == i && l.starts_with([' ', '\t'])) {
                s.3.push(' ');
                s.3.push_str(l.trim());
                s.2 = i + 1;
            }
        }
        out
    }
}

/// One area file. The errors say what to change; the area is None only when nothing could be read.
fn parse(slug: &str, text: &str) -> (Option<Area>, Vec<String>) {
    let s = match shape(text) {
        Ok(s) => s,
        Err(e) => return (None, vec![e]),
    };
    let mut a = Area { area: slug.into(), ..Area::default() };
    let mut errors = Vec::new();
    let mut key = String::new();
    for l in &s.lines[1..s.close] {
        let l = l.trim_end();
        if let Some(item) = l.trim_start().strip_prefix("- ") {
            if key == "paths" {
                a.paths.push(unquote(item));
            }
        } else if let Some((k, v)) = l.split_once(':').filter(|_| !l.starts_with([' ', '\t', '#'])) {
            key = k.trim().to_string();
            match key.as_str() {
                "title" => a.title = unquote(v),
                "start" => a.start = unquote(v),
                "device" => a.device = unquote(v),
                "paths" => {
                    let v = v.trim();
                    if let Some(inline) = v.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
                        a.paths.extend(inline.split(',').map(unquote).filter(|p| !p.is_empty()));
                    } else if !v.is_empty() {
                        a.paths.push(unquote(v));
                    }
                }
                _ => {}
            }
        }
    }
    for (name, v) in [("title", &a.title), ("start", &a.start), ("device", &a.device)] {
        if v.is_empty() {
            errors.push(format!("front matter has no `{name}`"));
        }
    }
    if !a.device.is_empty() && !DEVICES.contains(&a.device.as_str()) {
        errors.push(format!("device `{}` is not one of {}", a.device, DEVICES.join(", ")));
    }
    if a.paths.is_empty() {
        errors.push("front matter has no `paths` (the source files that can affect this area)".into());
    }
    errors.extend(a.paths.iter().filter_map(|p| fsx::glob(p).err()));
    for name in SECTIONS {
        if s.body(name).is_none_or(|b| b.is_empty()) {
            errors.push(format!("missing or empty section `## {name}`"));
        }
    }
    a.what = s.body(SECTIONS[0]).unwrap_or_default();
    a.how = s.body(SECTIONS[1]).unwrap_or_default();
    a.lies = s.body(SECTIONS[3]).unwrap_or_default();
    let steps = s.steps();
    if steps.is_empty() {
        errors.push("no numbered steps (`1. <what the user does>. See: <what must be seen>`)".into());
    }
    if steps.len() > MAX_STEPS {
        errors.push(format!("over {MAX_STEPS} steps: split the area"));
    }
    for (i, (n, _, _, body)) in steps.into_iter().take(MAX_STEPS).enumerate() {
        if n != i + 1 {
            errors.push(format!("step numbers must run 1, 2, 3: found {n} where {} belongs", i + 1));
        }
        let (action, see) = body.split_once("See:").unwrap_or((&body, ""));
        if action.trim().is_empty() || see.trim().is_empty() {
            errors.push(format!("step {} needs an action and `See:` with what must be seen", i + 1));
        }
        a.steps.push(Step { n: i + 1, action: action.trim().into(), see: see.trim().into() });
    }
    (Some(a), errors)
}

fn features_dir(root: &Path, create: bool) -> Result<Option<PathBuf>, String> {
    fsx::sub_dir(root, &[".coool", "features"], create)
}

fn read_area(root: &Path, slug: &str) -> Result<String, String> {
    let rel = format!(".coool/features/{slug}.md");
    let bytes = fsx::read_capped(root, &rel, fsx::MAX_DEF).ok_or_else(|| format!("{rel} can't be read (a link, not a file, or over 64 KB)"))?;
    String::from_utf8(bytes).map_err(|_| format!("{rel} is not UTF-8 text"))
}

/// Every area file, with what's wrong in each. A project without the folder has an empty map.
pub fn load(root: &Path) -> Result<Map, String> {
    let root = fsx::root_of(root)?;
    let mut map = Map::default();
    let Some(dir) = features_dir(&root, false)? else { return Ok(map) };
    let names: Vec<String> = fsx::defs(&dir, ".md").into_iter().filter(|n| format!("{n}.md") != INDEX).collect();
    if names.len() > MAX_AREAS {
        map.problems.push(problem("", "error", format!("{} area files, only the first {MAX_AREAS} are read", names.len())));
    }
    let mut titles: BTreeMap<String, String> = BTreeMap::new();
    for slug in names.into_iter().take(MAX_AREAS) {
        if !fsx::valid_slug(&slug) {
            map.problems.push(problem(&slug, "error", "file name must be lowercase letters, digits and `-` (48 at most)"));
            continue;
        }
        let (area, errors) = match read_area(&root, &slug) {
            Ok(t) => parse(&slug, &t),
            Err(e) => (None, vec![e]),
        };
        map.problems.extend(errors.into_iter().map(|e| problem(&slug, "error", e)));
        if let Some(a) = area {
            if let Some(other) = titles.insert(a.title.to_lowercase(), slug.clone()).filter(|_| !a.title.is_empty()) {
                map.problems.push(problem(&slug, "error", format!("duplicate area: same title as `{other}`")));
            }
            map.areas.push(a);
        }
    }
    Ok(map)
}

// ------------------------------------------------------------------------------------------------ index and checks

/// The index file's text, made from the areas.
pub fn index(map: &Map) -> String {
    let mut s = String::from("# Feature map\n\nMade by coool from the files beside it: don't edit.\n\n| Area | Title | Device | Steps | Start |\n|---|---|---|---|---|\n");
    let cell = |t: &str| t.replace('|', "\\|");
    for a in &map.areas {
        s += &format!("| [{0}]({0}.md) | {1} | {2} | {3} | {4} |\n", a.area, cell(&a.title), cell(&a.device), a.steps.len(), cell(&a.start));
    }
    s
}

pub fn write_index(root: &Path) -> Result<(), String> {
    let root = fsx::root_of(root)?;
    let dir = features_dir(&root, true)?.ok_or("no features folder")?;
    let _l = fsx::lock(&dir)?;
    fsx::write_atomic(&dir, INDEX, index(&load(&root)?).as_bytes())
}

fn is_source(p: &str) -> bool {
    let ext = p.rsplit_once('.').map(|x| x.1).unwrap_or("");
    let test = p.split('/').any(|s| matches!(s, "tests" | "fixtures" | "examples" | "spikes")) || p.ends_with("tests.rs") || p.contains(".test.");
    !test && matches!(ext, "rs" | "ts" | "tsx" | "js" | "jsx" | "swift" | "kt" | "java" | "py" | "go" | "vue" | "svelte" | "m" | "c" | "cpp")
}

fn matchers(a: &Area) -> Vec<(String, regex::Regex)> {
    a.paths.iter().filter_map(|p| fsx::glob(p).ok().map(|r| (p.clone(), r))).collect()
}

/// [`load`]'s problems, and what only the project's files can show: globs that match nothing, source folders no
/// area covers, a stale index.
pub fn validate(root: &Path) -> Result<Vec<Problem>, String> {
    let root = fsx::root_of(root)?;
    let map = load(&root)?;
    if map.areas.is_empty() {
        return Ok(map.problems);
    }
    let files = fsx::list_files(&root)?;
    let mut problems = map.problems.clone();
    let mut all = Vec::new();
    for a in &map.areas {
        for (pat, re) in matchers(a) {
            if !files.iter().any(|f| re.is_match(f)) {
                problems.push(problem(&a.area, "warning", format!("dead glob: `{pat}` matches no file")));
            }
            all.push(re);
        }
    }
    let folder = |f: &String| f.rsplit_once('/').map(|x| x.0.to_string()).unwrap_or_else(|| ".".into());
    let (mut covered, mut bare) = (BTreeSet::new(), BTreeSet::new());
    for f in files.iter().filter(|f| is_source(f) && !f.starts_with(".coool/")) {
        if all.iter().any(|r| r.is_match(f)) { covered.insert(folder(f)) } else { bare.insert(folder(f)) };
    }
    let bare: Vec<&String> = bare.difference(&covered).collect();
    if !bare.is_empty() {
        let shown = bare.iter().take(20).map(|s| s.as_str()).collect::<Vec<_>>().join(", ");
        problems.push(problem("", "warning", format!("{} source folders no area covers: {shown}", bare.len())));
    }
    if fsx::read_capped(&root, ".coool/features/INDEX.md", 1 << 20).is_none_or(|b| b != index(&map).as_bytes()) {
        problems.push(problem("", "warning", "INDEX.md is missing or out of date (any feature_write remakes it)"));
    }
    Ok(problems)
}

// ------------------------------------------------------------------------------------------------ touched

/// The exact state of an area: its steps and globs, and the name and content of every file they match.
fn fingerprint(root: &Path, a: &Area, files: &[String]) -> String {
    let mut h = Sha256::new();
    h.update(format!("on\0{}\0{}\0", a.device, a.start));
    for p in &a.paths {
        h.update(format!("glob\0{p}\0"));
    }
    for s in &a.steps {
        h.update(format!("step\0{}\0{}\0{}\0", s.n, s.action, s.see));
    }
    let res = matchers(a);
    for f in files.iter().filter(|f| res.iter().any(|(_, r)| r.is_match(f))) {
        let Ok(meta) = std::fs::symlink_metadata(root.join(f)) else { continue };
        use std::os::unix::fs::PermissionsExt;
        h.update(format!("file\0{f}\0{}\0", !meta.is_symlink() && meta.permissions().mode() & 0o100 != 0));
        if meta.is_symlink() {
            h.update(std::fs::read_link(root.join(f)).map(|t| t.into_os_string().into_encoded_bytes()).unwrap_or_default());
        } else if let Some(mut file) = fsx::open_inside(root, f) {
            let mut c = Sha256::new();
            let mut buf = [0u8; 64 * 1024];
            while let Ok(n @ 1..) = file.read(&mut buf) {
                c.update(&buf[..n]);
            }
            h.update(c.finalize());
        } else {
            h.update(b"unreadable");
        }
    }
    h.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// The current fingerprint of one area.
pub fn fingerprint_of(root: &Path, area: &str) -> Result<String, String> {
    let root = fsx::root_of(root)?;
    let a = find(&root, area)?;
    Ok(fingerprint(&root, &a, &fsx::list_files(&root)?))
}

fn find(root: &Path, area: &str) -> Result<Area, String> {
    if !fsx::valid_slug(area) {
        return Err(format!("not an area name: {area:?}"));
    }
    let (a, errors) = parse(area, &read_area(root, area)?);
    match a {
        Some(a) if errors.is_empty() => Ok(a),
        _ => Err(format!("area `{area}` is broken: {}", errors.join("; "))),
    }
}

#[derive(Debug, Serialize)]
pub struct TouchedArea {
    pub area: String,
    pub title: String,
    pub device: String,
    pub start: String,
    /// Why: which changed file matched which glob.
    pub reasons: Vec<String>,
    pub steps: Vec<Step>,
    pub what_usually_lies: String,
    /// Give this to `features_record`: the state the click-through is about.
    pub fingerprint: String,
}

#[derive(Debug, Serialize)]
pub struct Touched {
    pub areas: Vec<TouchedArea>,
    /// Changed files no area covers.
    pub uncovered: Vec<String>,
    /// Broken area files, so none is skipped silently.
    pub problems: Vec<Problem>,
}

/// The areas to click through after `changed` (paths in the project) changed.
pub fn touched(root: &Path, changed: &[String]) -> Result<Touched, String> {
    let root = fsx::root_of(root)?;
    if changed.len() > fsx::MAX_FILES {
        return Err("too many changed files".into());
    }
    let map = load(&root)?;
    let changed: BTreeSet<String> = changed.iter().map(|c| fsx::rel(&root, c)).collect::<Result<_, _>>()?;
    let mut reasons: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut covered = BTreeSet::new();
    for a in &map.areas {
        let own = format!(".coool/features/{}.md", a.area);
        let res = matchers(a);
        for f in &changed {
            let why = if *f == own { Some("its own steps changed".to_string()) } else { res.iter().find(|(_, r)| r.is_match(f)).map(|(p, _)| format!("{f} matches `{p}`")) };
            if let Some(why) = why {
                reasons.entry(&a.area).or_default().push(why);
                covered.insert(f);
            }
        }
    }
    let files = if reasons.is_empty() { Vec::new() } else { fsx::list_files(&root)? };
    let areas = map
        .areas
        .iter()
        .filter_map(|a| {
            let mut why = reasons.remove(a.area.as_str())?;
            let n = why.len();
            why.truncate(10);
            if n > 10 {
                why.push(format!("and {} more files", n - 10));
            }
            Some(TouchedArea { area: a.area.clone(), title: a.title.clone(), device: a.device.clone(), start: a.start.clone(), reasons: why, steps: a.steps.clone(), what_usually_lies: a.lies.clone(), fingerprint: fingerprint(&root, a, &files) })
        })
        .collect();
    let uncovered = changed.iter().filter(|f| !covered.contains(f) && !f.starts_with(".coool/")).take(200).cloned().collect();
    Ok(Touched { areas, uncovered, problems: map.problems })
}

/// The files that differ from `base` now.
pub fn changed_since(root: &Path, base: &str) -> Result<Vec<String>, String> {
    fsx::changed_since(&fsx::root_of(root)?, base)
}

// ------------------------------------------------------------------------------------------------ results

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Pass,
    Fail,
    Skipped,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StepResult {
    pub n: usize,
    pub result: Outcome,
    #[serde(default)]
    pub note: String,
}

#[derive(Clone, Debug)]
pub struct Input {
    pub area: String,
    pub steps: Vec<StepResult>,
    /// Screenshots, logs: files that exist (absolute, or from the project's top).
    pub evidence: Vec<String>,
    /// As [`touched`] gave it before the click-through.
    pub fingerprint: String,
    pub chat: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Record {
    pub area: String,
    pub ms: u64,
    pub chat: String,
    pub commit: String,
    pub fingerprint: String,
    pub passed: bool,
    pub steps: Vec<StepResult>,
    pub evidence: Vec<String>,
}

/// The folder results go to, refused inside the project (a result must never be committed as if it were source).
fn store_area(root: &Path, store: &Path, area: &str) -> Result<PathBuf, String> {
    if !store.is_absolute() || store.components().any(|c| c == std::path::Component::ParentDir) {
        return Err("the results folder must be an absolute path".into());
    }
    let existing = store.ancestors().find(|a| a.exists()).ok_or("no results folder")?;
    let real = existing.canonicalize().map_err(|e| e.to_string())?.join(store.strip_prefix(existing).map_err(|e| e.to_string())?);
    if real.starts_with(root) {
        return Err("the results folder must be outside the project".into());
    }
    Ok(real.join(area))
}

/// Keeps a click-through's result. A pass needs every step marked `pass` and evidence that exists.
pub fn record(root: &Path, store: &Path, input: Input) -> Result<Record, String> {
    let root = fsx::root_of(root)?;
    let a = find(&root, &input.area)?;
    let mut marked = BTreeSet::new();
    for s in &input.steps {
        if s.n == 0 || s.n > a.steps.len() {
            return Err(format!("`{}` has no step {}", a.area, s.n));
        }
        if !marked.insert(s.n) {
            return Err(format!("step {} is marked twice", s.n));
        }
    }
    let failed = input.steps.iter().any(|s| s.result == Outcome::Fail);
    if !failed {
        let missed: Vec<String> = (1..=a.steps.len()).filter(|n| !input.steps.iter().any(|s| s.n == *n && s.result == Outcome::Pass)).map(|n| n.to_string()).collect();
        if !missed.is_empty() {
            return Err(format!("not a pass: step {} not done. Do every step, or mark the one that doesn't work as `fail` with what you saw", missed.join(", ")));
        }
        if input.evidence.is_empty() {
            return Err("a pass needs evidence: give the paths of screenshots or logs you took".into());
        }
    }
    if input.evidence.len() > MAX_EVIDENCE {
        return Err(format!("{MAX_EVIDENCE} evidence files at most"));
    }
    let mut evidence = Vec::new();
    for e in &input.evidence {
        let p = root.join(e);
        if !std::fs::metadata(&p).is_ok_and(|m| m.is_file() && m.len() > 0) {
            return Err(format!("evidence {e} is not a file with something in it"));
        }
        evidence.push(p.to_string_lossy().into_owned());
    }
    let now = fingerprint(&root, &a, &fsx::list_files(&root)?);
    if now != input.fingerprint {
        return Err(format!("`{}`'s files or steps changed since you clicked through (or the fingerprint is wrong): call features_touched again and redo the steps", a.area));
    }
    let dir = store_area(&root, store, &a.area)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("can't make {}: {e}", dir.display()))?;
    let mut steps = input.steps;
    steps.sort_by_key(|s| s.n);
    for s in &mut steps {
        s.note = crate::util::truncate(&s.note, 500);
    }
    let r = Record { area: a.area, ms: fsx::now_ms(), chat: input.chat, commit: fsx::head(&root), fingerprint: now, passed: !failed, steps, evidence };
    // Each result is a file of its own, so two chats recording at once can't lose one.
    static N: AtomicU64 = AtomicU64::new(0);
    let name = format!("{:013}-{:06}-{:05}.json", r.ms, std::process::id(), N.fetch_add(1, Ordering::Relaxed));
    fsx::write_atomic(&dir, &name, &serde_json::to_vec_pretty(&r).map_err(|e| e.to_string())?)?;
    let all = fsx::defs(&dir, ".json");
    for old in all.iter().take(all.len().saturating_sub(KEEP)) {
        let _ = std::fs::remove_file(dir.join(format!("{old}.json")));
    }
    Ok(r)
}

#[derive(Debug, Serialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Checked,
    Failed,
    Stale,
    Never,
}

/// Where the area stands for its files as they are now: the newest result taken on exactly this state, else stale.
pub fn state(root: &Path, store: &Path, area: &str) -> Result<State, String> {
    let root = fsx::root_of(root)?;
    let a = find(&root, area)?;
    Ok(state_of(&root, &store_area(&root, store, area)?, &a, &fsx::list_files(&root)?))
}

fn state_of(root: &Path, dir: &Path, a: &Area, files: &[String]) -> State {
    let records: Vec<Record> = fsx::defs(dir, ".json").iter().rev().take(KEEP).filter_map(|n| serde_json::from_slice(&std::fs::read(dir.join(format!("{n}.json"))).ok()?).ok()).collect();
    if records.is_empty() {
        return State::Never;
    }
    let now = fingerprint(root, a, files);
    match records.iter().find(|r| r.fingerprint == now) {
        Some(r) if r.passed => State::Checked,
        Some(_) => State::Failed,
        None => State::Stale,
    }
}

// ------------------------------------------------------------------------------------------------ writing

/// A create or an update: what is None stays as written.
#[derive(Debug, Default, Deserialize)]
pub struct Write {
    pub area: String,
    pub title: Option<String>,
    pub paths: Option<Vec<String>>,
    pub start: Option<String>,
    pub device: Option<String>,
    pub what: Option<String>,
    pub how: Option<String>,
    pub lies: Option<String>,
    pub steps: Option<Vec<NewStep>>,
    /// Drift: correct one step, keeping the rest of the file.
    pub step: Option<FixStep>,
}

#[derive(Debug, Deserialize)]
pub struct NewStep {
    pub action: String,
    pub see: String,
}

#[derive(Debug, Deserialize)]
pub struct FixStep {
    pub n: usize,
    pub action: String,
    pub see: String,
}

fn one_line(name: &str, v: &str) -> Result<String, String> {
    let v = v.trim();
    if v.is_empty() || v.contains(['\n', '\r']) || v.len() > 2000 {
        return Err(format!("`{name}` must be one non-empty line"));
    }
    Ok(v.to_string())
}

fn step_line(n: usize, action: &str, see: &str) -> Result<String, String> {
    let (a, s) = (one_line("action", action)?, one_line("see", see)?);
    if a.contains("See:") {
        return Err("`action` must not contain \"See:\"".into());
    }
    let dot = if a.ends_with(['.', '!', '?']) { "" } else { "." };
    Ok(format!("{n}. {a}{dot} See: {s}\n"))
}

fn body_text(name: &str, v: &str) -> Result<String, String> {
    let v = v.replace("\r\n", "\n");
    let v = v.trim();
    if v.is_empty() || v.lines().any(|l| l.starts_with("## ")) {
        return Err(format!("`{name}` must have text and no `## ` headings of its own"));
    }
    Ok(format!("\n{v}\n\n"))
}

/// Replaces (or adds) one front matter key in `text`.
fn set_key(text: &str, key: &str, lines: &str) -> Result<String, String> {
    let s = shape(text)?;
    let start = (1..s.close).find(|&i| s.lines[i].split_once(':').is_some_and(|(k, _)| k == key));
    let (a, b) = match start {
        Some(a) => (a, (a + 1..s.close).find(|&i| !s.lines[i].starts_with([' ', '\t', '-'])).unwrap_or(s.close)),
        None => (s.close, s.close),
    };
    Ok([&s.lines[..a].concat(), lines, &s.lines[b..].concat()].concat())
}

fn set_section(text: &str, name: &str, body: &str) -> Result<String, String> {
    let s = shape(text)?;
    Ok(match s.section(name) {
        Some((a, b)) => [&s.lines[..=a].concat(), body, &s.lines[b..].concat()].concat(),
        None => format!("{}\n\n## {name}\n{body}", text.trim_end()),
    })
}

/// Creates or updates an area file, keeping everything the update doesn't name. A result that wouldn't load is
/// refused and nothing is written.
pub fn write(root: &Path, w: Write) -> Result<Area, String> {
    let root = fsx::root_of(root)?;
    if !fsx::valid_slug(&w.area) || w.area == "index" {
        return Err(format!("area name {:?}: lowercase letters, digits and `-` (48 at most)", w.area));
    }
    let dir = features_dir(&root, true)?.ok_or("no features folder")?;
    let _l = fsx::lock(&dir)?;
    let name = format!("{}.md", w.area);
    let exists = std::fs::symlink_metadata(dir.join(&name)).is_ok();
    let mut text = if exists { read_area(&root, &w.area)? } else { "---\n---\n".to_string() };
    let was = text.clone();
    for (key, v) in [("title", &w.title), ("start", &w.start), ("device", &w.device)] {
        if let Some(v) = v {
            text = set_key(&text, key, &format!("{key}: {}\n", one_line(key, v)?))?;
        }
    }
    if let Some(paths) = &w.paths {
        let items = paths.iter().map(|p| Ok(format!("  - {}\n", one_line("paths", p)?))).collect::<Result<String, String>>()?;
        text = set_key(&text, "paths", &format!("paths:\n{items}"))?;
    }
    for (section, v) in [(SECTIONS[0], &w.what), (SECTIONS[1], &w.how)] {
        if let Some(v) = v {
            text = set_section(&text, section, &body_text(section, v)?)?;
        }
    }
    if let Some(steps) = &w.steps {
        let body = steps.iter().enumerate().map(|(i, s)| step_line(i + 1, &s.action, &s.see)).collect::<Result<String, String>>()?;
        text = set_section(&text, SECTIONS[2], &format!("\n{body}\n"))?;
    }
    if let Some(fix) = &w.step {
        let s = shape(&text)?;
        let (_, a, b, _) = *s.steps().iter().find(|x| x.0 == fix.n).ok_or_else(|| format!("`{}` has no step {}", w.area, fix.n))?;
        text = format!("{}{}{}", s.lines[..a].concat(), step_line(fix.n, &fix.action, &fix.see)?, s.lines[b..].concat());
    }
    if let Some(v) = &w.lies {
        text = set_section(&text, SECTIONS[3], &body_text(SECTIONS[3], v)?)?;
    }
    let (area, errors) = parse(&w.area, &text);
    let area = area.filter(|_| errors.is_empty()).ok_or_else(|| format!("not written: {}", errors.join("; ")))?;
    if text.len() as u64 > fsx::MAX_DEF {
        return Err("not written: over 64 KB, split the area".into());
    }
    if let Some(other) = load(&root)?.areas.iter().find(|o| o.area != area.area && o.title.eq_ignore_ascii_case(&area.title)) {
        return Err(format!("not written: area `{}` already has the title {:?}", other.area, area.title));
    }
    // Saved in an editor meanwhile: that stays.
    if exists != std::fs::symlink_metadata(dir.join(&name)).is_ok() || (exists && read_area(&root, &w.area)? != was) {
        return Err(format!("not written: {name} changed just now. Read it again and repeat."));
    }
    fsx::write_atomic(&dir, &name, text.as_bytes())?;
    fsx::write_atomic(&dir, INDEX, index(&load(&root)?).as_bytes())?;
    Ok(area)
}
