//! One decision file as a person writes it: the lines, kept byte for byte, and which of them make each entry.
//! An entry is a list item. What we don't understand stays where it is.

/// A decision file's lines, each with its own ending.
#[derive(Clone)]
pub struct Doc {
    pub lines: Vec<String>,
}

/// An entry's place and contents.
#[derive(Clone, Debug, Default)]
pub struct Raw {
    /// Lines `start..end`.
    pub start: usize,
    pub end: usize,
    /// The id written in the file, when there is one.
    pub id: Option<String>,
    pub rule: String,
    pub why: Option<String>,
    pub said: Option<String>,
    pub topic: Option<String>,
    pub date: Option<String>,
    pub source: Option<String>,
    /// Indented lines that are none of the above: part of the entry, shown with it.
    pub notes: Vec<String>,
    pub never: bool,
    pub retired: bool,
}

/// A heading and the lines it covers.
pub struct Section {
    pub title: String,
    pub level: usize,
    pub line: usize,
}

pub struct Parsed {
    pub entries: Vec<Raw>,
    pub sections: Vec<Section>,
    /// Why part of the file isn't read, so it must not be written either.
    pub broken: Option<&'static str>,
}

fn indent(s: &str) -> usize {
    s.chars().take_while(|c| *c == ' ' || *c == '\t').map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

/// The text after a list marker (`-`, `*`, `+`, `1.`, `1)`), checkbox dropped.
fn bullet(s: &str) -> Option<&str> {
    let t = s.trim_start();
    // `---` and `* * *` are rules across the page, not items.
    if t.chars().all(|c| matches!(c, '-' | '*' | '_' | ' ')) {
        return None;
    }
    let rest = if let Some(r) = t.strip_prefix(['-', '*', '+']) {
        r
    } else {
        let digits = t.len() - t.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits == 0 || digits > 4 {
            return None;
        }
        t[digits..].strip_prefix(['.', ')'])?
    };
    let rest = rest.strip_prefix([' ', '\t'])?.trim_start();
    let rest = ["[ ] ", "[x] ", "[X] "].iter().find_map(|b| rest.strip_prefix(b)).unwrap_or(rest);
    Some(rest)
}

/// `**some-id**: rule`. The hyphen is required, so `**never**: ...` stays part of the rule.
fn split_id(s: &str) -> (Option<String>, &str) {
    if let Some(r) = s.strip_prefix("**")
        && let Some((id, rest)) = r.split_once("**:")
        && valid_id(id)
    {
        return (Some(id.to_string()), rest.trim_start());
    }
    (None, s)
}

pub fn valid_id(id: &str) -> bool {
    id.len() <= 64 && id.contains('-') && !id.starts_with('-') && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn heading(s: &str) -> Option<(usize, &str)> {
    if indent(s) > 3 {
        return None;
    }
    let t = s.trim();
    let level = t.len() - t.trim_start_matches('#').len();
    if level == 0 || level > 6 {
        return None;
    }
    let rest = &t[level..];
    (rest.is_empty() || rest.starts_with(' ')).then(|| (level, rest.trim().trim_end_matches('#').trim()))
}

fn fence(s: &str) -> Option<&'static str> {
    let t = s.trim_start();
    if t.starts_with("```") { Some("```") } else if t.starts_with("~~~") { Some("~~~") } else { None }
}

/// `why: text` of a sub-item.
fn field<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    let (k, v) = s.split_once(':')?;
    k.trim().eq_ignore_ascii_case(key).then(|| v.trim())
}

impl Doc {
    pub fn new(text: &str) -> Doc {
        Doc { lines: text.split_inclusive('\n').map(str::to_string).collect() }
    }

    pub fn text(&self) -> String {
        self.lines.concat()
    }

    /// The file's own line ending.
    pub fn eol(&self) -> &'static str {
        if self.lines.iter().any(|l| l.ends_with("\r\n")) { "\r\n" } else { "\n" }
    }

    /// A line without its ending (and without a byte order mark).
    fn bare(&self, i: usize) -> &str {
        let s = self.lines[i].trim_end_matches(['\n', '\r']);
        if i == 0 { s.trim_start_matches('\u{feff}') } else { s }
    }

    pub fn parse(&self) -> Parsed {
        let mut p = Parsed { entries: Vec::new(), sections: Vec::new(), broken: None };
        let (mut open_fence, mut comment) = (None, false);
        // The open entry and its head's indent.
        let mut open: Option<(Raw, usize)> = None;
        // The (level, is never) of the Never and Retired headings we are under.
        let (mut never, mut retired): (Option<usize>, Option<usize>) = (None, None);
        let n = self.lines.len();
        let mut i = 0;
        while i < n {
            let s = self.bare(i);
            let t = s.trim();
            if ["<<<<<<< ", ">>>>>>> "].iter().any(|m| s.starts_with(m)) {
                p.broken = Some("has merge conflict markers");
            }
            if let Some(f) = open_fence {
                if t.starts_with(f) {
                    open_fence = None;
                }
                i += 1;
                continue;
            }
            if comment {
                comment = !t.contains("-->");
                i += 1;
                continue;
            }
            // An underlined heading ("Never" over "-----").
            let under = |j: usize| {
                let u = self.bare(j).trim();
                u.len() >= 3 && (u.chars().all(|c| c == '-') || u.chars().all(|c| c == '='))
            };
            let setext = i + 1 < n && !t.is_empty() && indent(s) < 2 && bullet(s).is_none() && heading(s).is_none() && under(i + 1) && (i == 0 || self.bare(i - 1).trim().is_empty());
            let head = if setext { Some((if self.bare(i + 1).contains('=') { 1 } else { 2 }, t)) } else { heading(s) };
            if let Some((level, title)) = head {
                close(&mut p, &mut open);
                let low = title.to_lowercase();
                for (slot, word) in [(&mut never, "never"), (&mut retired, "retired")] {
                    if slot.is_some_and(|l| level <= l) {
                        *slot = None;
                    }
                    if slot.is_none() && low.starts_with(word) {
                        *slot = Some(level);
                    }
                }
                p.sections.push(Section { title: low, level, line: i });
                i += if setext { 2 } else { 1 };
                continue;
            }
            if fence(s).is_some() || (t.starts_with("<!--") && !t.contains("-->")) {
                close(&mut p, &mut open);
                open_fence = fence(s);
                comment = open_fence.is_none();
                i += 1;
                continue;
            }
            if t.is_empty() {
                // A blank line ends the entry unless indented text follows.
                let next = (i + 1..n).find(|&j| !self.bare(j).trim().is_empty());
                if let Some((_, ind)) = open
                    && next.is_none_or(|j| indent(self.bare(j)) <= ind)
                {
                    close(&mut p, &mut open);
                }
                i += 1;
                continue;
            }
            let ind = indent(s);
            let item = bullet(s);
            let starts = item.is_some() && open.as_ref().map_or(ind < 4, |(_, head)| ind <= *head);
            if starts {
                close(&mut p, &mut open);
                let (id, rule) = split_id(item.unwrap_or_default());
                let raw = Raw { start: i, end: i + 1, id, rule: rule.trim().to_string(), never: never.is_some(), retired: retired.is_some(), ..Raw::default() };
                open = Some((raw, ind));
            } else if let Some((e, head)) = &mut open {
                let after_blank = self.bare(i - 1).trim().is_empty();
                if ind > *head || !after_blank {
                    e.end = i + 1;
                    let sub = item.unwrap_or(t);
                    if let Some(v) = item.and_then(|x| field(x, "why")) {
                        e.why = Some(v.to_string());
                    } else if let Some(v) = item.and_then(|x| field(x, "said")) {
                        e.said = Some(v.trim_matches('"').to_string());
                    } else if let Some(v) = item.and_then(|x| field(x, "topic")) {
                        e.topic = Some(v.to_string());
                    } else if let Some(v) = item.and_then(|x| field(x, "added")) {
                        let (date, source) = v.split_once(',').unwrap_or((v, ""));
                        e.date = Some(date.trim().to_string());
                        e.source = Some(source.trim().to_string()).filter(|x| !x.is_empty());
                    } else if item.is_none() && e.notes.is_empty() && e.why.is_none() && e.said.is_none() && e.date.is_none() && !after_blank {
                        // A wrapped rule.
                        e.rule = format!("{} {t}", e.rule).trim().to_string();
                    } else {
                        e.notes.push(sub.to_string());
                    }
                }
            }
            i += 1;
        }
        close(&mut p, &mut open);
        if open_fence.is_some() {
            p.broken = Some("has a code block that is never closed, so nothing after it is read");
        } else if comment {
            p.broken = Some("has a comment that is never closed, so nothing after it is read");
        }
        p
    }

    /// Makes line `i` end with a newline before something goes after it.
    fn terminate(&mut self, i: usize) {
        let eol = self.eol();
        if let Some(l) = self.lines.get_mut(i)
            && !l.ends_with('\n')
        {
            l.push_str(eol);
        }
    }

    /// Adds `block` (lines without endings) at the end of the first section titled like one of `titles`, making
    /// `## new_title` when there is none. Sections made here stay above Retired.
    pub fn insert(&mut self, titles: &[&str], new_title: &str, block: &[String]) {
        let eol = self.eol();
        let parsed = self.parse();
        // Titles in order of preference: "## Defaults" before the file's own "# Principles".
        let found = titles.iter().find_map(|t| parsed.sections.iter().position(|s| s.title.starts_with(t)));
        // A section also ends where Never or Retired begins, however deep, so nothing joins those by accident.
        let fenced = |s: &Section| s.title.starts_with("never") || s.title.starts_with("retired");
        let (mut at, need_heading) = match found {
            Some(k) => {
                let me = &parsed.sections[k];
                let end = parsed.sections[k + 1..].iter().find(|s| s.level <= me.level || fenced(s) && !fenced(me)).map_or(self.lines.len(), |s| s.line);
                (end, false)
            }
            None => {
                let retired = parsed.sections.iter().find(|s| s.title.starts_with("retired") && new_title != "Retired");
                (retired.map_or(self.lines.len(), |s| s.line), true)
            }
        };
        // A new heading must not fall inside a top-level "# Never".
        let hashes = if parsed.sections.iter().any(|s| s.level == 1 && fenced(s)) { "#" } else { "##" };
        let floor = found.map_or(0, |k| parsed.sections[k].line + 1);
        while at > floor && self.lines[at - 1].trim().is_empty() {
            at -= 1;
        }
        let mut new: Vec<String> = Vec::new();
        if at > 0 {
            self.terminate(at - 1);
            // Items of a list sit together; anything else gets a blank line first.
            let in_list = !need_heading && parsed.entries.iter().any(|e| e.end == at);
            if !in_list {
                new.push(eol.to_string());
            }
        }
        if need_heading {
            new.push(format!("{hashes} {new_title}{eol}"));
            new.push(eol.to_string());
        }
        new.extend(block.iter().map(|l| format!("{l}{eol}")));
        if self.lines.get(at).is_some_and(|l| !l.trim().is_empty()) {
            new.push(eol.to_string());
        }
        self.lines.splice(at..at, new);
    }

    /// Takes the entry's lines out, returning them without endings.
    pub fn take(&mut self, e: &Raw) -> Vec<String> {
        let out: Vec<String> = self.lines.drain(e.start..e.end).map(|l| l.trim_end_matches(['\n', '\r']).trim_start_matches('\u{feff}').to_string()).collect();
        // No doubled blank line where it was.
        if e.start > 0 && e.start < self.lines.len() && self.lines[e.start].trim().is_empty() && self.lines[e.start - 1].trim().is_empty() {
            self.lines.remove(e.start);
        }
        out
    }

    /// Writes the entry again with `new`'s head and fields; lines we don't know stay, after them.
    pub fn rewrite(&mut self, e: &Raw, new: &Raw) {
        let eol = self.eol();
        let mut keep: Vec<String> = Vec::new();
        // Past the head and the rule's wrapped lines.
        let mut wrapped = true;
        for i in e.start + 1..e.end {
            let s = self.bare(i);
            let item = bullet(s);
            let known = item.is_some_and(|x| ["why", "said", "topic", "added"].iter().any(|k| field(x, k).is_some()));
            wrapped = wrapped && item.is_none() && !s.trim().is_empty();
            if !known && !wrapped {
                keep.push(format!("{s}{eol}"));
            }
        }
        let mut block: Vec<String> = render(new).into_iter().map(|l| format!("{l}{eol}")).collect();
        // A note kept right under the head would read as a wrapped rule; the fields above it prevent that.
        block.extend(keep);
        if e.start == 0 && self.lines[0].starts_with('\u{feff}') {
            block[0].insert(0, '\u{feff}');
        }
        self.lines.splice(e.start..e.end, block);
    }
}

fn close(p: &mut Parsed, open: &mut Option<(Raw, usize)>) {
    if let Some((e, _)) = open.take()
        && !e.rule.is_empty()
    {
        p.entries.push(e);
    }
}

/// How many lines after the head are the rest of a wrapped rule.
pub fn wrapped(block: &[String]) -> usize {
    block.iter().skip(1).take_while(|l| !l.trim().is_empty() && bullet(l).is_none()).count()
}

/// The lines of an entry as coool writes it.
pub fn render(e: &Raw) -> Vec<String> {
    let mut out = vec![match &e.id {
        Some(id) => format!("- **{id}**: {}", e.rule),
        None => format!("- {}", e.rule),
    }];
    if let Some(v) = &e.why {
        out.push(format!("  - why: {v}"));
    }
    if let Some(v) = &e.said {
        out.push(format!("  - said: \"{v}\""));
    }
    if let Some(v) = &e.topic {
        out.push(format!("  - topic: {v}"));
    }
    if let Some(v) = &e.date {
        out.push(match &e.source {
            Some(s) => format!("  - added: {v}, {s}"),
            None => format!("  - added: {v}"),
        });
    }
    out
}
