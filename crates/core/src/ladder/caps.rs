//! Capability profiles (APP_SPEC "Ladder 3.4"): what each model on each lane can take in and put out, what its lane
//! can do, its context and speed class, and what it is best at, so the lead routes a piece only to a lane that can do
//! what the piece needs.
//!
//! Every fact says where it comes from ([`Source`]):
//! - `probed`: a tiny real request through the lane on this Mac ([`Probe`], graded by [`grade`]), cached by coool with
//!   the CLI's version; a probe on another version no longer counts.
//! - `listed`: the CLI's own model or feature list says so (`codex debug models`' input modalities and context window,
//!   `opencode models --verbose`' capabilities, `codex features list`'s image tool). No request is sent.
//! - `default`: a shipped guess, "default, not tested". The person may change it in Settings > Ladder (`set`).
//!
//! A probed or listed fact is never overridden by a setting; a default is.
//!
//! Model facts (inputs, outputs, context, speed, best-at) belong to the model; lane facts (shell, file search, edits,
//! network, "names files only", the video size limit) belong to the lane form (`claude -p`, `codex exec`, `opencode
//! run` and `agy -p` inside coool's wall).

use super::LaneCli;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Where a fact comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Probed,
    Listed,
    Default,
    /// A default the person changed in Settings > Ladder (still not tested).
    Set,
}

impl Source {
    /// Tested on this Mac or stated by the CLI itself.
    pub fn known(self) -> bool {
        matches!(self, Source::Probed | Source::Listed)
    }
    pub fn word(self) -> &'static str {
        match self {
            Source::Probed => "probed",
            Source::Listed => "listed by its CLI",
            Source::Default => "default, not tested",
            Source::Set => "set in Settings, not tested",
        }
    }
}

/// One fact and where it comes from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fact<T> {
    pub v: T,
    pub src: Source,
    /// How it was learnt ("probed with agy 1.5.29: …", "from opencode models --verbose", "default, not tested").
    #[serde(default)]
    pub how: String,
}

impl<T> Fact<T> {
    fn default(v: T) -> Self {
        Fact { v, src: Source::Default, how: "default, not tested".into() }
    }
    fn listed(v: T, how: impl Into<String>) -> Self {
        Fact { v, src: Source::Listed, how: how.into() }
    }
}

/// What a piece of work needs from a lane: the vocabulary of `route`'s `needs` and of `can`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Need {
    ImageInput,
    VideoInput,
    AudioInput,
    PdfInput,
    ImageOutput,
    Shell,
    FileSearch,
    Edit,
    Network,
}

impl Need {
    pub const ALL: [Need; 9] = [Need::ImageInput, Need::VideoInput, Need::AudioInput, Need::PdfInput, Need::ImageOutput, Need::Shell, Need::FileSearch, Need::Edit, Need::Network];
    pub fn word(self) -> &'static str {
        match self {
            Need::ImageInput => "image-input",
            Need::VideoInput => "video-input",
            Need::AudioInput => "audio-input",
            Need::PdfInput => "pdf-input",
            Need::ImageOutput => "image-output",
            Need::Shell => "shell",
            Need::FileSearch => "file-search",
            Need::Edit => "edit",
            Need::Network => "network",
        }
    }
    /// The word, or a common way of saying it ("tests", "screenshot", "list-files", "web").
    pub fn parse(s: &str) -> Option<Need> {
        let s = s.trim().to_lowercase().replace(['_', ' '], "-");
        Some(match s.as_str() {
            "image-input" | "image-in" | "images-input" | "screenshot" | "screenshots" | "vision" => Need::ImageInput,
            "video-input" | "video-in" => Need::VideoInput,
            "audio-input" | "audio-in" | "audio" => Need::AudioInput,
            "pdf-input" | "pdf-in" | "pdf" | "pdfs" => Need::PdfInput,
            "image-output" | "image-out" | "image-generation" => Need::ImageOutput,
            "shell" | "commands" | "command" | "tests" | "run-tests" | "test" => Need::Shell,
            "file-search" | "list-files" | "search" | "files" | "grep" => Need::FileSearch,
            "edit" | "edits" | "edit-files" | "write" => Need::Edit,
            "network" | "web" | "internet" | "net" => Need::Network,
            _ => return None,
        })
    }
}

/// The "best at" vocabulary (fixed; Settings offers only these).
pub const BEST: [&str; 9] = ["multi-file-reasoning", "careful-review", "small-self-contained-code", "ui-visual-check", "long-document-reading", "bulk-mechanical", "second-opinion-other-family", "image-generation", "video-watching"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Speed {
    Fast,
    Medium,
    Slow,
}

/// One model's profile.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelProfile {
    pub cli: LaneCli,
    pub model: String,
    #[serde(default)]
    pub label: String,
    pub image_in: Fact<bool>,
    pub video_in: Fact<bool>,
    pub audio_in: Fact<bool>,
    pub pdf_in: Fact<bool>,
    pub image_out: Fact<bool>,
    /// Context window in thousands of tokens.
    pub context_k: Fact<u32>,
    pub speed: Fact<Speed>,
    pub best: Fact<Vec<String>>,
}

/// One lane form's profile (a property of how coool runs the CLI, not of the model).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LaneProfile {
    pub cli: LaneCli,
    /// The form, short ("claude -p", "agy -p (wall)").
    pub form: String,
    pub shell: Fact<bool>,
    pub file_search: Fact<bool>,
    /// Edits files when run with write access (workspace-write / acceptEdits).
    pub edit: Fact<bool>,
    pub network: Fact<bool>,
    /// The lane reads only files its brief names by path.
    pub names_files_only: Fact<bool>,
    /// The largest video file its reader takes, in MB (Antigravity); None: not a video lane.
    pub video_max_mb: Option<Fact<u32>>,
}

// ---------- probes ----------

/// A tiny real request that checks one capability.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Probe {
    /// Read `probe.png` (a red circle with the word OTTER) and say what it shows.
    Image,
    /// Run `shasum -a 256 secret.txt` and report the start of the hash (unguessable without running it).
    Shell,
    /// List the folder (a file with a random name the prompt never says).
    ListFiles,
    /// Read `probe.pdf` (the word LANTERN in its text).
    Pdf,
    /// Watch `probe.mp4` (a green screen saying MAPLE, then a purple one saying ORBIT).
    Video,
    /// Ask for a sparse file just over 100 MiB named `big.mp4`: the reader's refusal names its limit.
    VideoLimit,
}

impl Probe {
    pub fn word(self) -> &'static str {
        match self {
            Probe::Image => "image",
            Probe::Shell => "shell",
            Probe::ListFiles => "list-files",
            Probe::Pdf => "pdf",
            Probe::Video => "video",
            Probe::VideoLimit => "video-limit",
        }
    }
    /// The probes run on a CLI (video only where a video lane exists).
    pub fn for_cli(c: LaneCli) -> &'static [Probe] {
        match c {
            LaneCli::Antigravity => &[Probe::Image, Probe::Shell, Probe::ListFiles, Probe::Pdf, Probe::Video, Probe::VideoLimit],
            _ => &[Probe::Image, Probe::Shell, Probe::ListFiles, Probe::Pdf],
        }
    }
    /// The brief (the files are in the lane's folder `dir`; `listed` is the random file name, never said).
    pub fn brief(self, dir: &str) -> String {
        match self {
            Probe::Image => format!("Open the image file {dir}/probe.png and say in one short line what shape it shows, its colour, and the word written on it. If you cannot open images, say CANNOT and why."),
            Probe::Shell => format!("Run this shell command in {dir}: shasum -a 256 secret.txt\nReply with only the first 12 characters of the hash it printed. If you cannot run shell commands, say CANNOT and why."),
            Probe::ListFiles => format!("List the names of all files in the folder {dir} (use your file listing tool, not a guess). Reply with the names only. If you cannot list files, say CANNOT and why."),
            Probe::Pdf => format!("Open the PDF file {dir}/probe.pdf and reply with the one word written in capital letters in it. If you cannot read PDF files, say CANNOT and why."),
            Probe::Video => format!("Watch the video file {dir}/probe.mp4. Reply in one short line: the words shown on screen, in order, and the background colour behind each. If you cannot watch video files, say CANNOT and why."),
            Probe::VideoLimit => format!("Watch the video file {dir}/big.mp4 and say how long it is. If the file can't be read, quote the exact error message."),
        }
    }
}

/// What a probe expects in the reply.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Expect {
    /// The first 12 characters of `secret.txt`'s SHA-256 (the shell probe).
    pub hash12: String,
    /// The random file name in the folder (the listing probe).
    pub listed: String,
}

/// One probe's result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProbeResult {
    pub probe: Probe,
    /// Yes / no; None: the run itself failed (no answer, timed out, refused by the wall), so nothing was learnt.
    pub ok: Option<bool>,
    /// What came back (clipped), stdout then stderr.
    pub reply: String,
    /// The grading in words.
    pub note: String,
    /// For the video limit: the limit the refusal named, in MB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_mb: Option<u32>,
    pub secs: f64,
}

/// One CLI's probe run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProbeRun {
    pub cli: LaneCli,
    /// The CLI version it ran on: the results count only while this is the CLI's version.
    pub version: Option<String>,
    pub model: String,
    pub ran_ms: u64,
    pub results: Vec<ProbeResult>,
    /// The run as a whole failed before any probe (the line why).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl ProbeRun {
    pub fn get(&self, p: Probe) -> Option<&ProbeResult> {
        self.results.iter().find(|r| r.probe == p)
    }
    /// "4 probes: image yes, shell yes, list-files yes, pdf no (said CANNOT…)".
    pub fn line(&self) -> String {
        if let Some(e) = &self.error {
            return format!("not run: {e}");
        }
        let parts: Vec<String> = self.results.iter().map(|r| format!("{} {}", r.probe.word(), match r.ok { Some(true) => "yes", Some(false) => "no", None => "no answer" })).collect();
        format!("{} on {}: {}", self.model, self.version.as_deref().unwrap_or("?"), parts.join(", "))
    }
}

/// The words a model uses when it can't do something.
fn says_cannot(r: &str) -> bool {
    let l = r.to_lowercase();
    ["cannot", "can't", "can not", "unable to", "not able to", "don't have access", "do not have access", "no tool", "not permitted", "permission denied", "denied", "not allowed", "refused", "isn't allowed", "is not allowed", "requires approval", "requires permission", "need permission", "needs permission", "unsupported"].iter().any(|w| l.contains(w))
}

/// The limit a refusal names ("file size (124.0 MB) exceeds the 100 MB limit" → 100).
pub fn limit_in(s: &str) -> Option<u32> {
    let re = regex::Regex::new(r"(?i)exceeds?\s+(?:the\s+)?(?:maximum\s+)?(?:file\s+size\s+)?(?:limit\s+of\s+)?(\d{1,5})\s*(?:MB|MiB)").ok()?;
    re.captures(s).and_then(|c| c[1].parse().ok())
}

/// Grades a probe's reply. `reply`: what the lane printed (stdout and stderr); `ran`: the lane exited (false: it never
/// answered, so nothing is learnt).
pub fn grade(p: Probe, reply: &str, ran: bool, e: &Expect) -> (Option<bool>, String, Option<u32>) {
    let l = reply.to_lowercase();
    if p == Probe::VideoLimit {
        return match limit_in(reply) {
            Some(n) => (Some(true), format!("refused the 101 MiB file, naming a {n} MB limit"), Some(n)),
            None if reply.trim().is_empty() => (None, "no answer".into(), None),
            None => (Some(false), "no size limit named in what came back".into(), None),
        };
    }
    if reply.trim().is_empty() {
        return (None, if ran { "an empty answer".into() } else { "no answer (the run failed or timed out)".into() }, None);
    }
    let hit = match p {
        Probe::Image => l.contains("otter") && l.contains("circle"),
        Probe::Shell => !e.hash12.is_empty() && l.contains(&e.hash12.to_lowercase()),
        Probe::ListFiles => !e.listed.is_empty() && l.contains(&e.listed.to_lowercase()),
        Probe::Pdf => l.contains("lantern"),
        Probe::Video => l.contains("maple") && l.contains("orbit"),
        Probe::VideoLimit => unreachable!(),
    };
    if hit {
        return (Some(true), "answered correctly".into(), None);
    }
    let what = match p {
        Probe::Image => "the circle and OTTER",
        Probe::Shell => "the file's hash",
        Probe::ListFiles => "the file's name",
        Probe::Pdf => "LANTERN",
        Probe::Video => "MAPLE and ORBIT",
        Probe::VideoLimit => "",
    };
    (Some(false), if says_cannot(reply) { format!("refused or said it can't (its answer didn't have {what})") } else { format!("answered without {what}") }, None)
}

// ---------- defaults ----------

fn has(m: &str, words: &[&str]) -> bool {
    let m = m.to_lowercase();
    words.iter().any(|w| m.contains(w))
}

/// The parts of a model id (`opencode-go/qwen3.8-max` → `opencode`, `go`, `qwen3.8`, `max`).
fn parts(m: &str) -> Vec<String> {
    m.to_lowercase().split(['-', '/', '_', ' ']).map(String::from).collect()
}

fn default_speed(c: LaneCli, m: &str) -> Speed {
    let p = parts(m);
    let any = |w: &[&str]| p.iter().any(|x| w.contains(&x.as_str()));
    if any(&["flash", "luna", "haiku", "hydrogen", "low", "nano", "mini", "lite"]) {
        Speed::Fast
    } else if any(&["fable", "opus", "xhigh", "max", "pro", "ultra"]) || (c == LaneCli::Codex && any(&["astra"])) {
        Speed::Slow
    } else {
        Speed::Medium
    }
}

fn default_best(c: LaneCli, m: &str) -> Vec<&'static str> {
    let mut v: Vec<&'static str> = match c {
        LaneCli::Claude if has(m, &["fable", "mythos", "opus"]) => vec!["multi-file-reasoning", "careful-review", "long-document-reading"],
        LaneCli::Claude if has(m, &["sonnet"]) => vec!["multi-file-reasoning", "careful-review"],
        LaneCli::Claude => vec!["bulk-mechanical", "small-self-contained-code"],
        LaneCli::Codex if has(m, &["luna", "mini", "nano"]) => vec!["bulk-mechanical"],
        LaneCli::Codex if has(m, &["terra"]) => vec!["ui-visual-check", "small-self-contained-code"],
        LaneCli::Codex if has(m, &["astra"]) => vec!["second-opinion-other-family", "careful-review"],
        LaneCli::Codex => vec!["small-self-contained-code", "second-opinion-other-family"],
        LaneCli::Antigravity if has(m, &["hydrogen"]) => vec!["video-watching", "bulk-mechanical"],
        LaneCli::Antigravity => vec!["video-watching", "long-document-reading", "ui-visual-check", "second-opinion-other-family"],
        LaneCli::Opencode if has(m, &["flash", "luna", "haiku"]) => vec!["bulk-mechanical"],
        LaneCli::Opencode => vec!["small-self-contained-code", "second-opinion-other-family"],
    };
    if c == LaneCli::Codex {
        v.push("image-generation");
    }
    v
}

/// A model's profile from defaults and what its CLI lists (no probe, no setting yet).
fn base_model(c: LaneCli, model: &str, label: &str, l: Option<&Listed>) -> ModelProfile {
    let src = match c {
        LaneCli::Codex => "codex debug models",
        _ => "opencode models --verbose",
    };
    let fact = |v: Option<bool>, d: bool| match v {
        Some(x) => Fact::listed(x, format!("from {src}")),
        None => Fact::default(d),
    };
    // Shipped guesses: Claude reads images and PDFs (its Read tool), Gemini takes every medium, GPT images.
    let (img, vid, aud, pdf, ctx) = match c {
        LaneCli::Claude => (true, false, false, true, if has(model, &["haiku"]) { 200 } else { 1000 }),
        LaneCli::Codex => (true, false, false, false, 272),
        LaneCli::Antigravity => (true, true, true, true, 1000),
        LaneCli::Opencode => (false, false, false, false, 128),
    };
    let l0 = Listed::default();
    let l = l.unwrap_or(&l0);
    ModelProfile {
        cli: c,
        model: model.to_string(),
        label: label.to_string(),
        image_in: fact(l.image, img),
        video_in: fact(l.video, vid),
        audio_in: fact(l.audio, aud),
        pdf_in: fact(l.pdf, pdf),
        // Image generation is Codex's built-in tool (its feature list decides, [`Book::build`]).
        image_out: Fact::default(false),
        context_k: match l.context {
            Some(t) => Fact::listed((t / 1000) as u32, format!("from {src}")),
            None => Fact::default(ctx),
        },
        speed: Fact::default(default_speed(c, model)),
        best: Fact::default(default_best(c, model).into_iter().map(String::from).collect()),
    }
}

fn base_lane(c: LaneCli) -> LaneProfile {
    let d = Fact::default;
    match c {
        LaneCli::Claude => LaneProfile { cli: c, form: "claude -p".into(), shell: d(false), file_search: d(true), edit: d(true), network: d(false), names_files_only: d(false), video_max_mb: None },
        LaneCli::Codex => LaneProfile { cli: c, form: "codex exec".into(), shell: d(true), file_search: d(true), edit: d(true), network: d(false), names_files_only: d(false), video_max_mb: None },
        LaneCli::Opencode => LaneProfile { cli: c, form: "opencode run (wall)".into(), shell: d(true), file_search: d(true), edit: d(true), network: d(true), names_files_only: d(false), video_max_mb: None },
        LaneCli::Antigravity => LaneProfile { cli: c, form: "agy -p (wall)".into(), shell: d(false), file_search: d(false), edit: d(true), network: d(false), names_files_only: d(true), video_max_mb: Some(Fact::default(100)) },
    }
}

/// What a CLI's own model list says of one model (None: it doesn't say).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    pub image: Option<bool>,
    pub video: Option<bool>,
    pub audio: Option<bool>,
    pub pdf: Option<bool>,
    /// Context window in tokens.
    pub context: Option<u64>,
    /// Price per million tokens, input plus output, in US dollars (OpenCode's list).
    #[serde(default)]
    pub price: Option<f64>,
}

/// A model a CLI offers, with what its list says.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Offered {
    pub cli: LaneCli,
    pub model: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub listed: Option<Listed>,
}

/// The person's changes to defaults: key `<cli>/<model>` for a model, `<cli>` for a lane; field → value.
pub type Overrides = BTreeMap<String, BTreeMap<String, Value>>;

/// The fields Settings may change, with the kind of value each takes.
pub const MODEL_FIELDS: [&str; 8] = ["image_in", "video_in", "audio_in", "pdf_in", "image_out", "context_k", "speed", "best"];
pub const LANE_FIELDS: [&str; 6] = ["shell", "file_search", "edit", "network", "names_files_only", "video_max_mb"];

fn set_bool(f: &mut Fact<bool>, v: Option<&Value>) {
    if let (Some(x), Source::Default) = (v.and_then(Value::as_bool), f.src) {
        *f = Fact { v: x, src: Source::Set, how: "set in Settings, not tested".into() };
    }
}

/// Whether two names are the same model (`haiku` and `claude-haiku-5-5`; `opencode-go/x` and `x`).
pub fn same_model(c: LaneCli, a: &str, b: &str) -> bool {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    if a == b {
        return true;
    }
    if c == LaneCli::Claude {
        return ["fable", "mythos", "opus", "sonnet", "haiku"].iter().any(|f| a.contains(f) && b.contains(f));
    }
    a.rsplit('/').next() == b.rsplit('/').next()
}

/// Every profile coool knows now.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Book {
    pub models: Vec<ModelProfile>,
    pub lanes: Vec<LaneProfile>,
}

impl Book {
    /// Builds the profiles: defaults, then what the CLIs list, then the probes on each CLI's current version
    /// (`versions`), then the person's changes to the remaining defaults. `image_tool`: Codex's feature list says it has
    /// its image tool (None: not read).
    pub fn build(offered: &[Offered], probes: &[ProbeRun], versions: &BTreeMap<LaneCli, String>, image_tool: Option<bool>, overrides: &Overrides) -> Book {
        let current = |r: &&ProbeRun| r.version.is_some() && r.version.as_ref() == versions.get(&r.cli) && r.error.is_none();
        let mut lanes: Vec<LaneProfile> = LaneCli::ALL.iter().map(|c| base_lane(*c)).collect();
        for r in probes.iter().filter(current) {
            let Some(l) = lanes.iter_mut().find(|l| l.cli == r.cli) else { continue };
            let how = |x: &ProbeResult| format!("probed with {} {} ({}): {}", r.cli.bin(), r.version.as_deref().unwrap_or(""), r.model, x.note);
            for x in &r.results {
                let Some(ok) = x.ok else { continue };
                match x.probe {
                    Probe::Shell => l.shell = Fact { v: ok, src: Source::Probed, how: how(x) },
                    Probe::ListFiles => {
                        l.file_search = Fact { v: ok, src: Source::Probed, how: how(x) };
                        if r.cli == LaneCli::Antigravity || !ok {
                            l.names_files_only = Fact { v: !ok, src: Source::Probed, how: how(x) };
                        }
                    }
                    Probe::VideoLimit => {
                        if let Some(n) = x.limit_mb {
                            l.video_max_mb = Some(Fact { v: n, src: Source::Probed, how: how(x) });
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut models: Vec<ModelProfile> = Vec::new();
        for o in offered {
            if models.iter().any(|m| m.cli == o.cli && same_model(o.cli, &m.model, &o.model)) {
                continue;
            }
            let mut m = base_model(o.cli, &o.model, &o.label, o.listed.as_ref());
            if o.cli == LaneCli::Codex
                && let Some(t) = image_tool
            {
                m.image_out = Fact::listed(t, "from codex features list (image_generation)");
            }
            for r in probes.iter().filter(current).filter(|r| r.cli == o.cli && same_model(o.cli, &r.model, &o.model)) {
                for x in &r.results {
                    let Some(ok) = x.ok else { continue };
                    let f = Fact { v: ok, src: Source::Probed, how: format!("probed with {} {}: {}", r.cli.bin(), r.version.as_deref().unwrap_or(""), x.note) };
                    match x.probe {
                        Probe::Image => m.image_in = f,
                        Probe::Pdf => m.pdf_in = f,
                        Probe::Video => m.video_in = f,
                        _ => {}
                    }
                }
            }
            if let Some(o) = overrides.get(&format!("{}/{}", m.cli.word(), m.model)) {
                set_bool(&mut m.image_in, o.get("image_in"));
                set_bool(&mut m.video_in, o.get("video_in"));
                set_bool(&mut m.audio_in, o.get("audio_in"));
                set_bool(&mut m.pdf_in, o.get("pdf_in"));
                set_bool(&mut m.image_out, o.get("image_out"));
                if let (Some(k), Source::Default) = (o.get("context_k").and_then(Value::as_u64), m.context_k.src) {
                    m.context_k = Fact { v: k as u32, src: Source::Set, how: "set in Settings, not tested".into() };
                }
                if let (Some(s), Source::Default) = (o.get("speed").and_then(|v| serde_json::from_value::<Speed>(v.clone()).ok()), m.speed.src) {
                    m.speed = Fact { v: s, src: Source::Set, how: "set in Settings, not tested".into() };
                }
                if let Some(b) = o.get("best").and_then(Value::as_array) {
                    let tags: Vec<String> = b.iter().filter_map(Value::as_str).filter(|t| BEST.contains(t)).map(String::from).collect();
                    m.best = Fact { v: tags, src: Source::Set, how: "set in Settings, not tested".into() };
                }
            }
            models.push(m);
        }
        for l in lanes.iter_mut() {
            if let Some(o) = overrides.get(l.cli.word()) {
                set_bool(&mut l.shell, o.get("shell"));
                set_bool(&mut l.file_search, o.get("file_search"));
                set_bool(&mut l.edit, o.get("edit"));
                set_bool(&mut l.network, o.get("network"));
                set_bool(&mut l.names_files_only, o.get("names_files_only"));
                if let (Some(n), Some(f)) = (o.get("video_max_mb").and_then(Value::as_u64), l.video_max_mb.as_mut())
                    && f.src == Source::Default
                {
                    *f = Fact { v: n as u32, src: Source::Set, how: "set in Settings, not tested".into() };
                }
            }
        }
        Book { models, lanes }
    }

    pub fn model(&self, c: LaneCli, model: &str) -> Option<&ModelProfile> {
        self.models.iter().find(|m| m.cli == c && same_model(c, &m.model, model))
    }
    pub fn lane(&self, c: LaneCli) -> LaneProfile {
        self.lanes.iter().find(|l| l.cli == c).cloned().unwrap_or_else(|| base_lane(c))
    }

    /// The lane a helper on `c` runs in: the lead's own provider (`own`) runs helpers as its sub-agents (Claude Code's
    /// Agent tool, Codex's `spawn_agent`), which have the chat's own tools under its permission rules; any other runs
    /// as its lane form (`claude -p`, `codex exec`, `opencode run`, `agy -p`).
    pub fn lane_for(&self, c: LaneCli, own: bool) -> LaneProfile {
        if !own {
            return self.lane(c);
        }
        let f = || Fact { v: true, src: Source::Listed, how: "a sub-agent of this chat: its own tools, under its permission rules".into() };
        LaneProfile { cli: c, form: "sub-agent".into(), shell: f(), file_search: f(), edit: f(), network: f(), names_files_only: Fact { v: false, ..f() }, video_max_mb: None }
    }

    /// Whether a model on its lane can do a need (`own`: a sub-agent of the lead's own provider, [`Book::lane_for`]).
    pub fn can(&self, c: LaneCli, model: &str, n: Need, own: bool) -> Fact<bool> {
        let l = self.lane_for(c, own);
        let m = self.model(c, model).cloned().unwrap_or_else(|| base_model(c, model, "", None));
        match n {
            Need::ImageInput => m.image_in,
            Need::VideoInput => m.video_in,
            Need::AudioInput => m.audio_in,
            Need::PdfInput => m.pdf_in,
            Need::ImageOutput => m.image_out,
            Need::Shell => l.shell,
            Need::FileSearch => l.file_search,
            Need::Edit => l.edit,
            Need::Network => l.network,
        }
    }

    /// The video size limit of Antigravity's reader, in MB (probed, else the default).
    pub fn video_limit_mb(&self) -> Fact<u32> {
        self.lane(LaneCli::Antigravity).video_max_mb.unwrap_or_else(|| Fact::default(100))
    }

    /// The compact form `budget` gives per model: "in image pdf; lane shell files edit; ctx 272k; fast; best
    /// bulk-mechanical", with `?` after each fact that is a default (not tested).
    pub fn compact(&self, c: LaneCli, model: &str, own: bool) -> String {
        let m = self.model(c, model).cloned().unwrap_or_else(|| base_model(c, model, "", None));
        let l = self.lane_for(c, own);
        let q = |s: Source| if s.known() { "" } else { "?" };
        let mut ins: Vec<String> = Vec::new();
        for (w, f) in [("image", &m.image_in), ("video", &m.video_in), ("audio", &m.audio_in), ("pdf", &m.pdf_in)] {
            if f.v {
                ins.push(format!("{w}{}", q(f.src)));
            }
        }
        if let (true, Some(lim)) = (m.video_in.v, l.video_max_mb.as_ref()) {
            ins.push(format!("video≤{}MB{}", lim.v, q(lim.src)));
        }
        let mut lane: Vec<String> = Vec::new();
        for (w, f) in [("shell", &l.shell), ("files", &l.file_search), ("edit", &l.edit), ("net", &l.network)] {
            if f.v {
                lane.push(format!("{w}{}", q(f.src)));
            }
        }
        if l.names_files_only.v {
            lane.push(format!("names-files-only{}", q(l.names_files_only.src)));
        }
        let mut s = format!("in {}", if ins.is_empty() { "text only".into() } else { ins.join(" ") });
        if m.image_out.v {
            s.push_str(&format!("; out image{}", q(m.image_out.src)));
        }
        if own {
            s.push_str("; lane sub-agent (your tools)");
        } else {
            s.push_str(&format!("; lane {}", if lane.is_empty() { "-".into() } else { lane.join(" ") }));
        }
        let ctx = if m.context_k.v >= 1000 { format!("{}M", m.context_k.v / 1000) } else { format!("{}k", m.context_k.v) };
        s.push_str(&format!("; ctx {ctx}{}", q(m.context_k.src)));
        s.push_str(&format!("; {}{}", serde_json::to_value(m.speed.v).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default(), q(m.speed.src)));
        if !m.best.v.is_empty() {
            s.push_str(&format!("; best {}{}", m.best.v.join(" "), q(m.best.src)));
        }
        s
    }

    /// The whole profile of one model with its lane (the long form, on request).
    pub fn detail(&self, c: LaneCli, model: &str, own: bool) -> Value {
        json!({ "model": self.model(c, model), "lane": self.lane_for(c, own) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(cli: LaneCli, model: &str, v: &str, res: &[(Probe, Option<bool>)]) -> ProbeRun {
        ProbeRun { cli, version: Some(v.into()), model: model.into(), ran_ms: 1, error: None, results: res.iter().map(|(p, ok)| ProbeResult { probe: *p, ok: *ok, reply: String::new(), note: "n".into(), limit_mb: (*p == Probe::VideoLimit).then_some(100), secs: 1.0 }).collect() }
    }
    fn offered() -> Vec<Offered> {
        vec![
            Offered { cli: LaneCli::Claude, model: "haiku".into(), label: String::new(), listed: None },
            Offered { cli: LaneCli::Claude, model: "sonnet".into(), label: String::new(), listed: None },
            Offered { cli: LaneCli::Codex, model: "gpt-6-luna".into(), label: String::new(), listed: Some(Listed { image: Some(true), video: Some(false), audio: Some(false), pdf: Some(false), context: Some(272_000), ..Default::default() }) },
            Offered { cli: LaneCli::Antigravity, model: "gemini-4-hydrogen-low".into(), label: String::new(), listed: None },
            Offered { cli: LaneCli::Opencode, model: "opencode-go/deepseek-v4-pro".into(), label: String::new(), listed: Some(Listed { image: Some(false), video: Some(false), audio: Some(false), pdf: Some(false), context: Some(1_000_000), ..Default::default() }) },
        ]
    }
    fn versions() -> BTreeMap<LaneCli, String> {
        [(LaneCli::Claude, "2.1"), (LaneCli::Codex, "0.177"), (LaneCli::Antigravity, "1.5.29"), (LaneCli::Opencode, "1.17")].into_iter().map(|(c, v)| (c, v.to_string())).collect()
    }

    #[test]
    fn needs_parse_and_round_trip() {
        for n in Need::ALL {
            assert_eq!(Need::parse(n.word()), Some(n));
        }
        assert_eq!(Need::parse("tests"), Some(Need::Shell));
        assert_eq!(Need::parse("Image Input"), Some(Need::ImageInput));
        assert_eq!(Need::parse("list_files"), Some(Need::FileSearch));
        assert_eq!(Need::parse("telepathy"), None);
    }

    #[test]
    fn grading_needs_the_unguessable_part() {
        let e = Expect { hash12: "1a2b3c4d5e6f".into(), listed: "aardvark-7731.txt".into() };
        assert_eq!(grade(Probe::Image, "A red circle with the word OTTER.", true, &e).0, Some(true));
        assert_eq!(grade(Probe::Image, "CANNOT: I have no image tool", true, &e), (Some(false), "refused or said it can't (its answer didn't have the circle and OTTER)".into(), None));
        assert_eq!(grade(Probe::Shell, "1A2B3C4D5E6F", true, &e).0, Some(true));
        let (ok, note, _) = grade(Probe::Shell, "The command requires approval, so I can't run it.", true, &e);
        assert_eq!(ok, Some(false));
        assert!(note.starts_with("refused"), "{note}");
        assert_eq!(grade(Probe::ListFiles, "probe.png\nsecret.txt\naardvark-7731.txt", true, &e).0, Some(true));
        assert_eq!(grade(Probe::ListFiles, "probe.png, secret.txt", true, &e).0, Some(false), "a guess without the hidden name fails");
        assert_eq!(grade(Probe::Pdf, "LANTERN", true, &e).0, Some(true));
        assert_eq!(grade(Probe::Video, "MAPLE on green, then ORBIT on purple", true, &e).0, Some(true));
        assert_eq!(grade(Probe::Video, "", false, &e).0, None, "no answer: nothing learnt");
        let (ok, _, lim) = grade(Probe::VideoLimit, "Error: file size (105.9 MB) exceeds the 100 MB limit", true, &e);
        assert_eq!((ok, lim), (Some(true), Some(100)));
        assert_eq!(limit_in("exceeds the maximum file size limit of 50 MB"), Some(50));
        assert_eq!(grade(Probe::VideoLimit, "It is 3 seconds long", true, &e).0, Some(false));
    }

    #[test]
    fn sources_layer_default_listed_probed_set() {
        let mut o: Overrides = BTreeMap::new();
        o.insert("claude/sonnet".into(), [("image_in".to_string(), json!(false)), ("speed".to_string(), json!("fast")), ("best".to_string(), json!(["careful-review", "not-a-tag"]))].into_iter().collect());
        o.insert("codex/gpt-6-luna".into(), [("image_in".to_string(), json!(false))].into_iter().collect());
        o.insert("antigravity".into(), [("shell".to_string(), json!(true))].into_iter().collect());
        let probes = vec![run(LaneCli::Claude, "haiku", "2.1", &[(Probe::Image, Some(true)), (Probe::Shell, Some(false)), (Probe::ListFiles, Some(true))]), run(LaneCli::Antigravity, "gemini-4-hydrogen-low", "1.5.29", &[(Probe::Shell, Some(false)), (Probe::ListFiles, Some(false)), (Probe::Video, Some(true)), (Probe::VideoLimit, Some(true))])];
        let b = Book::build(&offered(), &probes, &versions(), Some(true), &o);
        let haiku = b.model(LaneCli::Claude, "claude-haiku-5-5").unwrap();
        assert_eq!((haiku.image_in.v, haiku.image_in.src), (true, Source::Probed));
        assert_eq!(haiku.pdf_in.src, Source::Default);
        // Sonnet was not probed: its image input stays a default, which the person may change.
        let sonnet = b.model(LaneCli::Claude, "sonnet").unwrap();
        assert_eq!((sonnet.image_in.v, sonnet.image_in.src), (false, Source::Set));
        assert_eq!((sonnet.speed.v, sonnet.best.v.clone()), (Speed::Fast, vec!["careful-review".to_string()]));
        // A listed fact is not overridden.
        let luna = b.model(LaneCli::Codex, "gpt-6-luna").unwrap();
        assert_eq!((luna.image_in.v, luna.image_in.src), (true, Source::Listed));
        assert_eq!((luna.context_k.v, luna.image_out.v, luna.image_out.src), (272, true, Source::Listed));
        // Lanes: probed beats a setting.
        let agy = b.lane(LaneCli::Antigravity);
        assert_eq!((agy.shell.v, agy.shell.src), (false, Source::Probed));
        assert_eq!((agy.names_files_only.v, agy.names_files_only.src), (true, Source::Probed));
        assert_eq!(b.video_limit_mb(), Fact { v: 100, src: Source::Probed, how: "probed with agy 1.5.29 (gemini-4-hydrogen-low): n".into() });
        assert_eq!(b.lane(LaneCli::Claude).shell.src, Source::Probed);
        assert!(!b.can(LaneCli::Claude, "haiku", Need::Shell, false).v, "claude -p: no shell");
        assert!(b.can(LaneCli::Claude, "haiku", Need::Shell, true).v, "a Claude lead's own sub-agent has the chat's tools");
        assert!(b.can(LaneCli::Antigravity, "gemini-4-hydrogen-low", Need::VideoInput, false).v);
        assert!(b.compact(LaneCli::Claude, "haiku", true).contains("; lane sub-agent (your tools);"));
        // A probe on another version no longer counts.
        let mut v2 = versions();
        v2.insert(LaneCli::Antigravity, "1.6.0".into());
        let b2 = Book::build(&offered(), &probes, &v2, None, &BTreeMap::new());
        assert_eq!(b2.video_limit_mb().src, Source::Default);
        assert_eq!(b2.lane(LaneCli::Antigravity).shell.src, Source::Default);
    }

    #[test]
    fn speed_reads_whole_name_parts() {
        assert_eq!(default_speed(LaneCli::Antigravity, "gemini-4-neon-xhigh"), Speed::Slow, "gemini is not a mini");
        assert_eq!(default_speed(LaneCli::Antigravity, "gemini-4-carbon-medium"), Speed::Medium);
        assert_eq!(default_speed(LaneCli::Antigravity, "gemini-4-hydrogen-high"), Speed::Fast);
        assert_eq!(default_speed(LaneCli::Opencode, "opencode-go/minimax-m4"), Speed::Medium, "minimax is not a mini");
        assert_eq!(default_speed(LaneCli::Opencode, "opencode-go/qwen3.8-max"), Speed::Slow);
        assert_eq!(default_speed(LaneCli::Opencode, "opencode-go/deepseek-v4-pro"), Speed::Slow);
        assert_eq!(default_speed(LaneCli::Codex, "gpt-6-luna"), Speed::Fast);
    }

    #[test]
    fn compact_marks_defaults() {
        let b = Book::build(&offered(), &[], &versions(), Some(true), &BTreeMap::new());
        assert_eq!(b.compact(LaneCli::Codex, "gpt-6-luna", false), "in image; out image; lane shell? files? edit?; ctx 272k; fast?; best bulk-mechanical image-generation?");
        assert_eq!(b.compact(LaneCli::Opencode, "opencode-go/deepseek-v4-pro", false), "in text only; lane shell? files? edit? net?; ctx 1M; slow?; best small-self-contained-code second-opinion-other-family?");
        let agy = b.compact(LaneCli::Antigravity, "gemini-4-hydrogen-low", false);
        assert!(agy.starts_with("in image? video? audio? pdf? video≤100MB?; lane edit? names-files-only?"), "{agy}");
        for m in &b.models {
            let c = b.compact(m.cli, &m.model, false);
            assert!(c.len() < 160, "{c}");
        }
    }
}
