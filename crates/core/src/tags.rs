//! The one-line tags coool puts before a person's words, so the agent knows where they are: `[Code mode]` (plus the open
//! panel) and `[Design mode · …]` from the Mac's composers (app/src/lib/design/chatContext.ts), `[From iPhone]` from
//! coool Remote. A model that takes a chat over gets what came before it after the words
//! (`<coool-carried …>`, app/src/lib/carried.ts). They are for the agent only: bubbles and titles, on the Mac and on the phone, never show them.
//! Only the exact tags coool writes, at the very start, are taken off; the same words anywhere else are the person's.

/// Before a message sent from the phone.
pub const FROM_PHONE: &str = "[From iPhone]";

/// Before a message coool itself sends the agent (work that came back from landing, a broken house rule). Unlike the
/// others it stays: the words after it are not the person's.
pub const FROM_COOOL: &str = "[From coool]";

/// What coool itself told the agent, without its tag; None: the message is the person's.
pub fn by_coool(t: &str) -> Option<&str> {
    t.strip_prefix(FROM_COOOL)?.strip_prefix("\n\n")
}

/// After a person's message to a model that just took the chat over from another (CHAT_SPEC "Changing the model's
/// company"): what coool tells it about the chat so far. At the end, so a message cut short still starts with the
/// person's words. Written by app/src/lib/carried.ts; the same words are looked for here and there.
const CARRIED: &str = "<coool-carried to=\"";
const CARRIED_SAYS: &str = "Added by coool, not typed by the person.";

/// Where coool's carried block starts in a message (also one joined into one line), and who the chat went to.
fn carried(t: &str) -> Option<(usize, &str)> {
    let at = t.rfind(CARRIED)?;
    let (to, rest) = t[at + CARRIED.len()..].split_once("\">")?;
    let ours = crate::model::Provider::parse(to).is_some() && rest.starts_with(char::is_whitespace) && rest.trim_start().starts_with(CARRIED_SAYS);
    let before = &t[..at];
    (ours && (before.ends_with("\n\n") || before.ends_with(' '))).then(|| (before.trim_end_matches([' ', '\n']).len(), to))
}

/// A message without what coool carried over after it; the tag before it stays.
pub fn without_carried(t: &str) -> &str {
    carried(t).map_or(t, |(end, _)| &t[..end])
}

/// The provider a message handed the chat to.
pub fn carried_to(t: &str) -> Option<&str> {
    carried(t).map(|c| c.1)
}

const CODE: &[&str] = &["[Code mode]", "[Code mode · Browser panel open]", "[Code mode · iPhone panel open]", "[Code mode · Mac panel open]", "[Code mode · 3D panel open]"];

/// A message from the phone as the agent gets it. A slash command must stay the first thing in the message, and an empty
/// text (only attachments) stays empty.
pub fn from_phone(text: &str) -> String {
    if text.trim().is_empty() || text.starts_with('/') { text.to_string() } else { format!("{FROM_PHONE}\n\n{text}") }
}

/// A sent message without coool's tag: the person's own words.
pub fn message(t: &str) -> &str {
    let t = match carried(t) {
        // Only attachments were sent: nothing but the tag is left.
        Some((end, _)) if CODE.contains(&&t[..end]) => return "",
        Some((end, _)) => &t[..end],
        None => t,
    };
    // coool writes one tag: what follows the phone's, a tag's words too, is what the person typed there.
    if let Some(r) = t.strip_prefix(FROM_PHONE).and_then(|r| r.strip_prefix("\n\n")) {
        return r;
    }
    if let Some(r) = CODE.iter().find_map(|c| t.strip_prefix(c)).and_then(|r| r.strip_prefix("\n\n")) {
        return r;
    }
    let Some(rest) = t.strip_prefix("[Design mode · ") else { return t };
    // The design header is one line.
    let Some(end) = rest.find('\n').filter(|&i| rest[..i].ends_with(']') && rest[i..].starts_with("\n\n")) else { return t };
    let body = &rest[end + 2..];
    let Some(mut r) = body.strip_prefix("Selection:\n") else { return body };
    while let Some(l) = r.strip_prefix("- ") {
        r = l.find('\n').map_or("", |i| &l[i + 1..]);
    }
    r.strip_prefix('\n').unwrap_or(r)
}

/// A title without coool's tag. A CLI names a chat after its first message with the lines joined, so here a tag may be
/// followed by a space. A design header with a selection in it can't be told from the words after it once joined: it
/// stays.
pub fn title(t: &str) -> &str {
    let s = t.trim_start();
    let s = carried(s).map_or(s, |(end, _)| &s[..end]);
    let m = message(s);
    if m.len() != s.len() {
        return m.trim_start();
    }
    let after = |r: &'_ str| r.is_empty() || r.starts_with(char::is_whitespace);
    if let Some(r) = std::iter::once(&FROM_PHONE).chain(CODE).find_map(|tag| s.strip_prefix(tag).filter(|r| after(r))) {
        return r.trim_start();
    }
    if let Some(r) = s.strip_prefix("[Design mode · ")
        && let Some(end) = r.find(']')
        && !r[..end].contains('[')
        && after(&r[end + 1..])
        && !r[end + 1..].trim_start().starts_with("Selection:")
    {
        return r[end + 1..].trim_start();
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coools_own_words_are_not_the_persons() {
        let m = format!("{FROM_COOOL}\n\nYour change breaks a rule");
        assert_eq!(by_coool(&m), Some("Your change breaks a rule"));
        assert_eq!(message(&m), m, "the tag stays: the words are nobody's prompt");
        assert_eq!(by_coool(&from_phone(&m)), None);
    }

    #[test]
    fn a_phone_message_says_so_and_reads_as_typed() {
        assert_eq!(from_phone("Fix it"), "[From iPhone]\n\nFix it");
        assert_eq!(message(&from_phone("Fix it")), "Fix it");
        for asis in ["/compact", "", "  "] {
            assert_eq!(from_phone(asis), asis);
        }
        assert_eq!(message(&from_phone("[From iPhone]\n\nis what I typed")), "[From iPhone]\n\nis what I typed", "one tag is coool's");
    }

    /// The same cases as app/src/lib/design/chatContext.test.ts.
    #[test]
    fn a_tag_typed_on_the_phone_is_the_persons() {
        for typed in ["[Code mode]\n\nDo X", "[Design mode · a.json]\n\nDo X", "[From iPhone]\n\nDo X"] {
            assert_eq!(message(&from_phone(typed)), typed);
            assert_eq!(title(&from_phone(typed)), typed);
        }
        for (joined, want) in [("[From iPhone] [Code mode] Do X", "[Code mode] Do X"), ("[Code mode] [Code mode] Do X", "[Code mode] Do X"), ("[Code mode]\n\n[Code mode] Do X", "[Code mode] Do X")] {
            assert_eq!(title(joined), want);
        }
        assert_eq!(message("[Code mode]\n\n[From iPhone]\n\nDo X"), "[From iPhone]\n\nDo X");
    }

    /// The same cases as app/src/lib/carried.test.ts.
    #[test]
    fn what_was_carried_over_is_not_the_persons() {
        let block = "<coool-carried to=\"codex\">\nAdded by coool, not typed by the person. x\n\n> quoted\n</coool-carried>";
        let m = format!("[Code mode]\n\nGo on\n\n{block}");
        assert_eq!((message(&m), carried_to(&m)), ("Go on", Some("codex")));
        let joined = m.split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!((title(&joined), carried_to(&joined)), ("Go on", Some("codex")));
        assert_eq!(message(&format!("[Code mode]\n\n{block}")), "", "attachments only");
        for typed in ["why <coool-carried to=\"codex\"> here", "a\n\n<coool-carried to=\"x\">\nAdded by coool, not typed by the person."] {
            assert_eq!((message(typed), carried_to(typed)), (typed, None));
        }
    }

    #[test]
    fn only_exact_tags_at_the_very_start() {
        assert_eq!(message("[Code mode]\n\nFix it"), "Fix it");
        assert_eq!(message("[Code mode · 3D panel open]\n\nFix it"), "Fix it");
        assert_eq!(message("[Design mode · d.json · selected: [a]]\n\nSelection:\n- [a] \"Card\" frame\n\nMake it blue"), "Make it blue");
        for kept in ["fix [Code mode]\n\nit", " [Code mode]\n\nx", "[Code mode] x", "[Code mode · my notes]\n\nx", "[Code modern]\n\nx", "[From iPhone] x", "[From iPad]\n\nx", "[Design mode is fun]\n\nhi", "[Design mode · a\nb]\n\nhi"] {
            assert_eq!(message(kept), kept);
        }
    }

    #[test]
    fn titles_lose_a_joined_tag_too() {
        for t in ["[Code mode] Fix the build", "[Code mode]\n\nFix the build", "[Code mode · iPhone panel open] Fix the build", "[From iPhone] Fix the build", "[Design mode · design/a.json] Fix the build", " [Code mode] Fix the build"] {
            assert_eq!(title(t), "Fix the build", "{t}");
        }
        for t in ["Fix [Code mode] tags", "[Code mode]x", "[Code modes] list", "[WIP] parser"] {
            assert_eq!(title(t), t);
        }
        assert_eq!(title("[Code mode]"), "");
    }
}
