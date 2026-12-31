//! The interview that fills the files: a fixed list of plain questions, worded for the kind of project, minus what
//! is already answered. Data only; the agent does the asking.

use super::{Decisions, Kind, load, text};
use serde::Serialize;
use std::io::Read as _;
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectKind {
    App,
    Library,
    Game,
    Backend,
    #[default]
    Unknown,
}

/// What the interview adapts to.
#[derive(Default)]
pub struct State {
    pub project: ProjectKind,
    pub known: Decisions,
}

impl State {
    pub fn of(project: &Path) -> State {
        State { project: detect(project), known: load(project) }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Question {
    /// The `topic` to record with the answer.
    pub id: &'static str,
    pub group: &'static str,
    /// The kind of entry the answer makes.
    pub kind: Kind,
    pub text: &'static str,
    pub options: Vec<&'static str>,
    /// The person may always answer in their own words.
    pub free_text: bool,
    /// Entries holding all the words of one of these answer it already.
    #[serde(skip)]
    about: &'static [&'static str],
}

#[derive(Clone, Debug, Serialize)]
pub struct Plan {
    pub project: ProjectKind,
    pub questions: Vec<Question>,
    /// Questions left out because an entry answers them.
    pub answered: Vec<&'static str>,
}

fn q(id: &'static str, group: &'static str, kind: Kind, text: &'static str, options: &[&'static str], about: &'static [&'static str]) -> Question {
    Question { id, group, kind, text, options: options.to_vec(), free_text: true, about }
}

fn all(p: ProjectKind) -> Vec<Question> {
    use Kind::{Evidence, Goal, Never, Principle};
    use ProjectKind::{App, Backend, Game, Library, Unknown};
    let feel = match p {
        App | Unknown => q("feel", "taste", Principle, "What should it feel like to use?", &["Calm and plain, out of the way", "Playful, with personality", "Dense and powerful, everything at hand"], &["feel", "look calm", "look playful"]),
        Game => q("feel", "taste", Principle, "What should it feel like to play?", &["Relaxing, hard to lose", "Fair but demanding", "Fast and chaotic"], &["feel", "difficulty"]),
        Library => q("feel", "taste", Principle, "For the programmers who use it, which matters more?", &["Works with almost no setup", "Every detail can be changed"], &["setup", "defaults options"]),
        Backend => q("feel", "taste", Principle, "When something goes wrong, what should happen?", &["Stop and say so loudly", "Keep going with reduced features and tell us"], &["goes wrong", "fail loudly"]),
    };
    let audience = match p {
        Game => q("audience", "goals", Goal, "Who is it mainly for?", &["People with a few spare minutes", "Players who spend whole evenings", "Friends playing together", "Me and people like me"], &["audience", "players"]),
        Library => q("audience", "goals", Goal, "Who is it mainly for?", &["Myself and my own projects", "My team", "Programmers anywhere"], &["audience", "mainly for"]),
        _ => q("audience", "goals", Goal, "Who is it mainly for?", &["Me", "A small group I know", "First-time strangers", "Experienced people who use it every day"], &["audience", "mainly for", "users are"]),
    };
    let harm = match p {
        App | Unknown => q("never-harm", "never", Never, "What would annoy the people using it the most, so we never do it?", &["Pop-ups and interruptions", "Making them sign up before trying it", "Moving things they already learned"], &["popup", "interrupt", "sign up"]),
        Game => q("never-harm", "never", Never, "What should the game never do to a player?", &["Charge money to win", "Lose their saved progress", "Show ads in the middle of play"], &["pay win", "saved progress", "ads"]),
        Library => q("never-harm", "never", Never, "What should an update never do to the people using it?", &["Break their code without warning", "Add more things they must install", "Change behaviour quietly"], &["break code", "breaking changes"]),
        Backend => q("never-harm", "never", Never, "What is the worst thing that could happen, which we must never risk?", &["Losing data", "Showing one person another's data", "Being down for hours"], &["lose data", "losing data", "downtime"]),
    };
    vec![
        q("speed-vs-polish", "taste", Principle, "When speed and polish conflict, which wins?", &["Speed: get it out, improve it later", "Polish: it waits until it feels right", "Polish for what people see first, speed elsewhere"], &["speed polish", "polish", "ship fast"]),
        feel,
        q("simple-vs-more", "taste", Principle, "Someone asks for a feature that only a few would use. What do you do?", &["Say no and keep it simple", "Add it if it stays out of the way", "Add it, more is better"], &["feature few", "keep simple"]),
        q("outside-help", "taste", Principle, "Someone else's ready-made part would save days but we would depend on them. Which do you choose?", &["Use theirs", "Build our own", "Use theirs only if it is popular and free"], &["dependencies", "libraries", "third party", "build own"]),
        q("top-goal", "goals", Goal, "What matters most for the next few months?", &["People actually use it", "It never breaks", "It earns money", "I learn and enjoy it"], &["goal", "priority", "revenue", "earn money"]),
        audience,
        q("measure", "goals", Goal, "How will you know it is going well?", &["People come back on their own", "People pay for it", "Fewer complaints and problems", "I use it myself every day"], &["going well", "measure", "success"]),
        harm,
        q("never-data", "never", Never, "What should never happen with information about people?", &["Never collect anything", "Never send it off their device", "Never share or sell it"], &["data collect", "tracking", "analytics", "privacy", "personal information"]),
        q("never-ask", "never", Never, "What should never be done without you saying yes first?", &["Spending money", "Deleting or overwriting work", "Publishing anything others can see"], &["without asking", "spend money", "publish", "delete work"]),
        q("try-first", "proof", Evidence, "Before a big new idea is built, what do you want to see?", &["A quick rough version I can try", "A picture or mock-up", "What similar products do", "Nothing, just build it"], &["prototype", "mock", "before build", "rough version"]),
        q("proof", "proof", Evidence, "What convinces you something works?", &["I try it myself", "Automatic checks pass", "Real people use it without help", "Numbers improve"], &["proof", "counts", "checks pass", "works when"]),
    ]
}

/// Up to 12 questions, without the ones the entries already answer.
pub fn interview(state: &State) -> Plan {
    let known: Vec<(Option<&str>, std::collections::BTreeSet<String>)> =
        state.known.entries.iter().filter(|e| e.flag.is_none()).map(|e| (e.topic.as_deref(), text::words(&format!("{} {}", e.rule, e.why.as_deref().unwrap_or_default())))).collect();
    let mut plan = Plan { project: state.project, questions: Vec::new(), answered: Vec::new() };
    for q in all(state.project) {
        let done = known.iter().any(|(topic, words)| *topic == Some(q.id) || q.about.iter().any(|a| text::words(a).iter().all(|w| words.contains(w))));
        if done { plan.answered.push(q.id) } else { plan.questions.push(q) }
    }
    plan
}

/// How an agent runs the interview.
pub fn prompt() -> &'static str {
    "Interview the person about how they want this project decided. Get the plan with the `decisions_interview` tool.\n\
     1. Ask with your question tool, at most 4 questions at a time, in the plan's order. Offer each question's options and let them answer in their own words.\n\
     2. Ask a follow-up only where an answer is vague or two answers pull against each other. Never push your own view.\n\
     3. Write each entry as one short sentence in the person's own words. Put their words in `said`, the reason they gave in `why`, the question's id in `topic`, and `source` \"interview\". For a goal, `why` says how it is measured. Ask the goals in order of importance and record them in that order.\n\
     4. Skip what they skip. Never record a guess or your own opinion as theirs.\n\
     5. Show them the final list and let them correct it, then store it with `decision_add`. If one is reported as a duplicate, leave it; if it conflicts, ask which they mean and pass `replaces`.\n\
     Entries are preferences, never permissions."
}

/// A small top-level file of the project, never through a link.
fn peek(root: &Path, name: &str) -> String {
    let p = root.join(name);
    let mut s = Vec::new();
    if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_file())
        && let Ok(f) = std::fs::File::open(&p)
    {
        let _ = f.take(64 * 1024).read_to_end(&mut s);
    }
    String::from_utf8_lossy(&s).to_lowercase()
}

/// The kind of project from the files at its top; a guess, and Unknown is fine.
fn detect(root: &Path) -> ProjectKind {
    let names: Vec<String> = std::fs::read_dir(root).map(|d| d.take(500).flatten().map(|e| e.file_name().to_string_lossy().to_lowercase()).collect()).unwrap_or_default();
    let has = |n: &str| names.iter().any(|x| x == n);
    let ends = |e: &str| names.iter().any(|x| x.ends_with(e));
    let (pkg, cargo) = (peek(root, "package.json"), peek(root, "cargo.toml"));
    let manifests = [pkg.clone(), cargo.clone(), peek(root, "pyproject.toml"), peek(root, "requirements.txt"), peek(root, "gemfile"), peek(root, "pubspec.yaml")].concat();
    let dep = |d: &[&str]| d.iter().any(|d| manifests.contains(d));
    if has("project.godot") || has("projectsettings") || ends(".uproject") || dep(&["\"phaser\"", "\"pixi.js\"", "bevy", "pygame"]) {
        ProjectKind::Game
    } else if ends(".xcodeproj") || ends(".xcworkspace") || has("src-tauri") || has("app.json") || has("index.html") || dep(&["\"react", "\"vue\"", "\"svelte\"", "\"next\"", "\"electron\"", "\"expo\"", "flutter", "\"@angular/"]) {
        ProjectKind::App
    } else if dep(&["\"express\"", "\"fastify\"", "\"@nestjs/", "\"koa\"", "\"hono\"", "axum", "actix-web", "rocket", "django", "flask", "fastapi", "rails"]) || has("dockerfile") || has("go.mod") && (has("cmd") || has("main.go")) {
        ProjectKind::Backend
    } else if cargo.contains("[lib]") || has("cargo.toml") && root.join("src/lib.rs").is_file() && !root.join("src/main.rs").is_file() || pkg.contains("\"exports\"") || ends(".gemspec") || has("pyproject.toml") || has("package.swift") || has("go.mod") {
        ProjectKind::Library
    } else {
        ProjectKind::Unknown
    }
}
