//! The one-line tags coool puts before a person's words, so the agent knows where they are: `[Code mode]` (plus the open
//! panel) and `[Design mode · …]` from the Mac's composers (app/src/lib/design/chatContext.ts), `[From iPhone]` from
//! coool Remote. They are for the agent only: bubbles and titles, on the Mac and on the phone, never show them.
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

const CODE: &[&str] = &["[Code mode]", "[Code mode · Browser panel open]", "[Code mode · iPhone panel open]", "[Code mode · Mac panel open]", "[Code mode · 3D panel open]"];

/// A message from the phone as the agent gets it. A slash command must stay the first thing in the message, and an empty
/// text (only attachments) stays empty.
pub fn from_phone(text: &str) -> String {
    if text.trim().is_empty() || text.starts_with('/') { text.to_string() } else { format!("{FROM_PHONE}\n\n{text}") }
}

/// A sent message without coool's tag: the person's own words.
pub fn message(t: &str) -> &str {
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
