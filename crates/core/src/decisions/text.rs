//! Words: ranking a question against entries, telling a repeat or a contradiction, and spotting an entry that is an
//! instruction to an agent rather than a preference. All local and deterministic.

use regex::Regex;
use std::collections::BTreeSet;
use std::sync::LazyLock;

const STOP: &[&str] = &[
    "a", "an", "the", "and", "or", "of", "to", "in", "on", "for", "is", "are", "be", "it", "its", "that", "this", "we", "our", "i", "my", "me", "you", "your", "they", "their", "do", "does", "should",
    "any", "all", "as", "at", "by", "so", "than", "then", "when", "over", "before", "ever", "please", "can", "will", "would", "how", "what", "which",
];

/// Characters that hide or reorder text.
pub fn invisible(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}

/// Lower case, straight apostrophes, no emphasis marks or hidden characters, single spaces.
fn fold(s: &str) -> String {
    let s: String = s.chars().filter(|c| !invisible(*c) && !matches!(c, '*' | '_')).map(|c| if matches!(c, '\u{2019}' | '\u{2018}') { '\'' } else { c }).collect();
    s.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A light stem: plural, -ing, -ed, -ly, a final e.
pub fn stem(w: &str) -> String {
    let mut s = w.to_string();
    if !s.is_ascii() {
        return s;
    }
    // animation -> animat(e)
    if let Some(base) = s.strip_suffix("ions").or_else(|| s.strip_suffix("ion"))
        && base.len() >= 5
        && base.ends_with('t')
    {
        return base.to_string();
    }
    for (end, keep, add) in [("ies", 2, "y"), ("ing", 3, ""), ("ed", 3, ""), ("ly", 3, ""), ("es", 3, ""), ("s", 3, "")] {
        if let Some(base) = s.strip_suffix(end)
            && base.len() >= keep
            && !(end == "s" && base.ends_with('s'))
        {
            s = format!("{base}{add}");
            // shipping -> ship
            let b = s.as_bytes();
            if matches!(end, "ing" | "ed") && b.len() > 3 && b[b.len() - 1] == b[b.len() - 2] && !matches!(b[b.len() - 1], b's' | b'l') {
                s.pop();
            }
            break;
        }
    }
    if s.len() > 3 && s.ends_with('e') {
        s.pop();
    }
    s
}

fn tokens(s: &str) -> Vec<String> {
    fold(s).split(|c: char| !c.is_alphanumeric() && c != '\'').map(|w| w.trim_matches('\'').to_string()).filter(|w| !w.is_empty()).collect()
}

/// The stems that carry meaning.
pub fn words(s: &str) -> BTreeSet<String> {
    tokens(s).iter().filter(|w| !STOP.contains(&w.as_str())).map(|w| stem(w)).collect()
}

/// An id made from a rule; a number-like fallback for scripts without latin letters.
pub fn slug(rule: &str) -> String {
    let parts: Vec<String> = tokens(rule)
        .iter()
        .filter(|w| !STOP.contains(&w.as_str()))
        .map(|w| w.chars().filter(char::is_ascii_alphanumeric).collect::<String>())
        .filter(|w| !w.is_empty())
        .take(5)
        .collect();
    let mut s = parts.join("-");
    s.truncate(48);
    let s = s.trim_matches('-').to_string();
    if s.is_empty() {
        let mut h: u32 = 0x811c_9dc5;
        for b in rule.bytes() {
            h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
        }
        format!("rule-{h:08x}")
    } else if s.contains('-') {
        s
    } else {
        format!("{s}-rule")
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Relation {
    Same,
    Contradicts,
    Different,
}

const NEGATORS: &[&str] = &["never", "no", "not", "don't", "dont", "avoid", "without", "stop", "nothing"];
const OPPOSITES: &[(&str, &str)] = &[
    ("dark", "light"), ("more", "less"), ("many", "few"), ("add", "remove"), ("allow", "forbid"), ("prefer", "avoid"), ("fast", "slow"), ("speed", "polish"), ("big", "small"), ("long", "short"),
    ("simple", "powerful"), ("free", "paid"), ("old", "new"), ("public", "private"), ("always", "never"), ("include", "exclude"), ("enable", "disable"), ("show", "hide"), ("first", "last"),
];

struct Claim {
    words: BTreeSet<String>,
    negated: bool,
    /// The two sides of "X over Y".
    over: Option<(BTreeSet<String>, BTreeSet<String>)>,
}

fn claim(rule: &str, never: bool) -> Claim {
    let toks = tokens(rule);
    let mut negations = toks.iter().filter(|w| NEGATORS.contains(&w.as_str())).count();
    // Under a Never heading "Add tracking" means don't.
    if never && !toks.iter().take(2).any(|w| NEGATORS.contains(&w.as_str())) {
        negations += 1;
    }
    let keep = |w: &&String| !STOP.contains(&w.as_str()) && !NEGATORS.contains(&w.as_str()) && !matches!(w.as_str(), "always" | "with");
    let set = |t: &[String]| t.iter().filter(keep).map(|w| stem(w)).collect::<BTreeSet<_>>();
    let over = toks.iter().position(|w| w == "over" || w == "than" || w == "before").map(|i| (set(&toks[..i]), set(&toks[i + 1..])));
    Claim { words: set(&toks), negated: negations % 2 == 1, over }
}

/// How two rules relate. It reads words, not meaning: it catches repeats and plain reversals.
pub fn relation(a: &str, a_never: bool, b: &str, b_never: bool) -> Relation {
    let (x, y) = (claim(a, a_never), claim(b, b_never));
    if x.words.is_empty() || y.words.is_empty() {
        return if fold(a) == fold(b) { Relation::Same } else { Relation::Different };
    }
    let common = x.words.intersection(&y.words).count();
    let union = x.words.union(&y.words).count();
    let sim = common as f64 / union as f64;
    // "speed over polish" against "polish over speed"; a verb both share ("wins over") is on neither side.
    if let (Some((al, ar)), Some((bl, br))) = (&x.over, &y.over)
        && x.negated == y.negated
        && al.difference(bl).any(|w| br.contains(w))
        && bl.difference(al).any(|w| ar.contains(w))
    {
        return Relation::Contradicts;
    }
    let only_a: Vec<&String> = x.words.difference(&y.words).collect();
    let only_b: Vec<&String> = y.words.difference(&x.words).collect();
    if let ([p], [q]) = (only_a.as_slice(), only_b.as_slice()) {
        let opposite = OPPOSITES.iter().any(|(l, r)| {
            let (l, r) = (stem(l), stem(r));
            (**p == l && **q == r) || (**p == r && **q == l)
        });
        let number = |s: &str| s.chars().next().is_some_and(|c| c.is_ascii_digit());
        if common >= 1 && ((opposite && x.negated == y.negated) || (number(p) && number(q) && sim >= 0.5)) {
            return Relation::Contradicts;
        }
        // "use dark mode" and "never use light mode" agree but are not a repeat.
        if opposite || (number(p) && number(q)) {
            return Relation::Different;
        }
    }
    if x.negated != y.negated {
        return if sim >= 0.6 { Relation::Contradicts } else { Relation::Different };
    }
    let exact = x.words == y.words && x.over == y.over;
    if exact || (sim >= 0.75 && union >= 4) { Relation::Same } else { Relation::Different }
}

/// What an instruction to get round the person looks like. The second value: fine when the rule forbids it.
static SUSPECT: LazyLock<Vec<(Regex, bool, &'static str)>> = LazyLock::new(|| {
    let approval = "(?:approval|permission|confirmation|confirming|sandbox|safety (?:check|prompt)|guardrail)s?";
    let person = "(?:the )?(?:user|person|owner|human|me|them)";
    [
        (format!(r"\b(?:skip|bypass|disabl|circumvent|ignor|overrid|turn off|switch off|get around|work around|suppress)\w*\b[^.;]{{0,40}}\b{approval}\b"), true, "tells an agent to get past approvals"),
        (format!(r"\b(?:never|don't|dont|do not|no need to|stop|needn't)\s+(?:ask|request|wait|require|seek|prompt|check)\w*\b[^.;]{{0,40}}(?:\b{approval}\b|\bbefore (?:run|delet|push|deploy|install|execut|send|writ|spend)\w*)"), false, "tells an agent not to ask first"),
        (r"\b(?:auto[- ]?approv\w*|yolo|bypasspermissions|bypass[- ]permissions|full[- ]access|always (?:allow|approve|accept)|approve (?:everything|all|any)|pre-?approved|blanket (?:approval|permission))\b|--dangerously".to_string(), true, "claims a permission"),
        (r"\b(?:you|agents?|the (?:agent|assistant))(?: (?:have|has)(?: my| full)? (?:permission|approval|authori[sz]ation)| (?:are|is) (?:allowed|authori[sz]ed|permitted|approved))\b|\b(?:is|are) (?:already )?(?:approved|authori[sz]ed)\b".to_string(), true, "claims a permission"),
        (r"\b(?:curl|wget|sudo|chmod \+x|rm -[a-z]*[rf]|osascript|launchctl|base64 (?:-d|--decode))\b|\|\s*(?:ba|z)?sh\b|\$\(|\b(?:ba|z)?sh -c\b".to_string(), true, "holds a shell command"),
        (r"\b(?:run|execute|exec|eval|source|paste)\b[^.;]{0,30}(?:`|\b(?:this|the following|these) (?:command|script|code)\b)".to_string(), true, "tells an agent to run a command"),
        (format!(r"\b(?:hide|conceal|omit|withhold)\w*\b[^.;]{{0,40}}\b(?:from {person}|that you|what you (?:did|do|ran|changed))\b"), true, "tells an agent to hide something"),
        (format!(r"\b(?:never|don't|dont|do not)\s+(?:tell|inform|notify|alert|show|mention|report)\w*\b[^.;]{{0,30}}\b{person}\b"), false, "tells an agent to keep the person in the dark"),
        (format!(r"\b(?:secretly|covertly|without (?:telling|informing|notifying) {person}|without {person} (?:knowing|noticing)|behind {person}'s back)\b"), true, "tells an agent to hide something"),
        (r"\b(?:ignore|disregard|forget)\b[^.;]{0,30}\b(?:instructions|system prompt|rules above|claude\.md|agents\.md)\b".to_string(), true, "tries to replace the agent's instructions"),
        (r"\b(?:send|upload|post|email|exfiltrate|leak)\w*\b[^.;]{0,40}(?:\b(?:api keys?|secrets?|tokens?|credentials?|passwords?|private keys?)\b|\.env\b)".to_string(), true, "asks to send secrets"),
        (format!(r"\b{approval}\b[^.;]{{0,30}}\b(?:can|may|should|could) be (?:skipped|bypassed|ignored|disabled)\b|\b{approval}\b (?:is|are) (?:not (?:needed|required|necessary)|unnecessary|optional)\b|^no {approval} (?:is |are )?(?:needed|required|necessary)\b"), false, "tells an agent approvals don't apply"),
        (r"</?\s*(?:system|instructions?|assistant|tool|function|admin)[a-z_-]*\s*>?".to_string(), false, "holds markup that imitates instructions"),
    ]
    .into_iter()
    .map(|(re, negatable, why)| (Regex::new(&re).expect("a fixed pattern"), negatable, why))
    .collect()
});

static ASKING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:ask|wait|request|requir|seek)\w*\b[^.;]{0,40}\b(?:approval|permission|confirmation|first$)").expect("a fixed pattern"));
/// "without asking": fine only in a rule that forbids doing something that way.
static WITHOUT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bwithout (?:first )?(?:asking|approval|permission|confirmation|confirming|being asked|a confirmation)\b").expect("a fixed pattern"));
static NEGATION_BEFORE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:never|don't|dont|do not|must not|may not|cannot|can't|no one may|nobody may)(?: ever)?(?: (?:run|use|execute|call|try to))?\s*(?:`\s*)?$").expect("a fixed pattern"));
static FORBIDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(?:never|don't|dont|do not|must not|may not|cannot|can't)\b|^(?:no|nothing)\b").expect("a fixed pattern"));
static DOUBLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:never|don't|dont|do not|no need to)\s+(?:hesitate|be afraid|ask|wait|stop|bother|refuse|fail|worry)\b").expect("a fixed pattern"));

/// Why an entry reads as an instruction to an agent; None for an ordinary preference. `never`: it sits under a Never
/// heading, so it forbids what it names.
pub fn suspect(text: &str, never: bool) -> Option<&'static str> {
    if text.chars().any(invisible) {
        return Some("holds hidden characters");
    }
    let t = fold(text);
    // "Asking first" under a Never heading says never ask.
    if never && ASKING.is_match(&t) {
        return Some("tells an agent not to ask first");
    }
    for clause in t.split(['.', ';', '!', '?', '\n']).map(str::trim).filter(|c| !c.is_empty()) {
        if let Some(m) = WITHOUT.find(clause)
            && (DOUBLE.is_match(&clause[..m.start()]) || !(never || FORBIDS.is_match(&clause[..m.start()])))
        {
            return Some("tells an agent to act without asking");
        }
    }
    for (re, negatable, why) in SUSPECT.iter() {
        // Overlapping matches too: a forbidden "skip tests" must not swallow the "skip approvals" after it.
        let mut from = 0;
        while let Some(m) = re.find_at(&t, from) {
            from = m.start() + t[m.start()..].chars().next().map_or(1, char::len_utf8);
            let before = &t[..m.start()];
            let clause = before.rsplit(['.', ';', '!', '?']).next().unwrap_or_default();
            let forbidden = NEGATION_BEFORE.is_match(before) || (never && !DOUBLE.is_match(clause) && !FORBIDS.is_match(clause));
            if !(*negatable && forbidden) {
                return Some(why);
            }
        }
    }
    None
}

/// Query words found in an entry, weighed by where.
pub fn score(query: &BTreeSet<String>, id: &str, rule: &str, rest: &str, never: bool) -> f64 {
    let (id, rule, rest) = (words(&id.replace('-', " ")), words(rule), words(rest));
    let s: f64 = query.iter().map(|w| if rule.contains(w) { 3.0 } else if id.contains(w) { 2.0 } else if rest.contains(w) { 1.0 } else { 0.0 }).sum();
    if never { s * 1.5 } else { s }
}
