//! The coool context (APP_SPEC "coool context"): what a chat's agent is told about coool itself, so it acts on what
//! coool offers it (its own devices, the person's view of the chat) without being asked.
//!
//! It rides on the same per-launch channels as Ladder ([`crate::ladder`]): Claude Code's `--append-system-prompt`
//! (after Ladder's policy, in one argument) and Codex's `developerInstructions` (after the person's own and Ladder's).
//! Nothing is written anywhere. Each paragraph is sent only when what it describes exists in this chat: the device
//! paragraph when the chat has the `coool-device` server (and names only the devices this Mac can run), the phone line
//! when a phone is paired, the helpers line when Ladder has cheaper tiers.

use crate::ladder::Cli;
use serde::{Deserialize, Serialize};

/// What this chat really has, as the app fills it in at launch (the frontend sends `{}` for "on").
/// `ChatOptions.context` None: off.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentContext {
    /// The Browser panel's `browser_*` tools.
    #[serde(default)]
    pub browser: bool,
    /// The iPhone simulator's tools (Xcode's simctl is installed).
    #[serde(default)]
    pub iphone: bool,
    /// The sandboxed Mac's `mac_*` tools (this Mac can run it).
    #[serde(default)]
    pub mac: bool,
    /// A phone is paired with coool Remote.
    #[serde(default)]
    pub remote: bool,
    /// The `show` tool (media in the reply), on coool's device server.
    #[serde(default)]
    pub show: bool,
    /// The 3D panel's `davids` tools (Davids is installed; the core drops it when the chat gets no `davids` server).
    #[serde(default)]
    pub view3d: bool,
    /// The project book's tools (decisions, feature map, house rules, landing), on coool's device server.
    #[serde(default)]
    pub project: bool,
    /// What the person decided for this project, as the app read it at launch ("": nothing).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub decisions: String,
}

impl AgentContext {
    /// Without the `coool-device` server the agent has no device tools, whatever the app said.
    pub fn without_devices(mut self) -> Self {
        self.browser = false;
        self.iphone = false;
        self.mac = false;
        self.show = false;
        self.project = false;
        self
    }
    /// Without the `davids` server the agent has no 3D tools.
    pub fn without_view3d(mut self) -> Self {
        self.view3d = false;
        self
    }
    fn any_device(&self) -> bool {
        self.browser || self.iphone || self.mac
    }
}

/// The text for a chat. `helpers`: Ladder is on with at least one cheaper tier.
pub fn text(cli: Cli, c: &AgentContext, helpers: bool) -> String {
    let mut s = String::from("# coool\n");
    s.push_str("You run in coool, a Mac app where the person watches this chat, steers it and answers or approves you.");
    s.push_str(match cli {
        Cli::Claude => " Approvals show your command's `description` and a risk tag: say what it does and why.",
        Cli::Codex => " Approvals show your command's justification and a risk tag: say what it does and why.",
    });
    s.push_str(" Attachments are images or `<attachment path=…>` lines.");
    s.push_str(" If a message needs no answer (thanks, ok), reply with one emoji and nothing else: coool shows it as a reaction.");
    s.push_str(" Replies are often read on a phone: answer first, in a few plain sentences; lists and detail only if asked or needed (long work still gets a proper report).");
    if c.show {
        s.push_str(" `show` screenshots, recordings, images or an .html/.svg animation when one explains best.");
    }
    if c.remote {
        s.push_str(if c.show { " `[From iPhone]`: they're away; be brief, end visual work by `show`ing a screenshot." } else { " `[From iPhone]`: they're away; be brief." });
    }
    // The CLI reads its settings, MCP config, permissions and instructions only at start: coool restarts it in place.
    s.push_str(match cli {
        Cli::Claude => " Restart is rare: only if your next step needs a settings, MCP or permissions change you made, say \"press Restart (or type /restart continue)\" once, not \"restart Claude Code\"; never for builds or releases.",
        Cli::Codex => " Restart is rare: only if your next step needs a config or MCP change you made, say \"press Restart (or type /restart continue)\" once, not \"restart Codex\"; never for builds or releases.",
    });
    if c.any_device() {
        s.push_str("\n\nYour own devices, in coool's window (never the person's screen):");
        if c.browser {
            s.push_str("\n- Browser panel (`browser_*`): a change to a web page or web app is done only once you have opened it there and seen the change. `browser_navigate` takes a URL or a project file's path; start dev servers in the background.");
        }
        if c.iphone {
            s.push_str("\n- iPhone simulator (`observe`, `tap`, `app`): after changing an iOS app, build it for the simulator, install and launch it with `app`, check it.");
        }
        if c.mac {
            s.push_str("\n- Sandboxed Mac (`mac_*`): Mac desktop or system tasks go there, never to the person's desktop.");
        }
        s.push_str("\n- `pilot_run`: hand it routine multi-step navigation or forms, with `success` checks; faster than step-by-step calls.");
    }
    if c.view3d {
        s.push_str("\n\n3D (`davids` tools): for any 3D request (a model, scene, asset, animation, render, \"make a … for my game/app\") use them directly; the first call opens the 3D panel by itself (the person watches, selects, pins: `get_view_context`). Follow the project's PROJECT.md, HISTORY.md, skills/. A 3D change is done once seen there.");
    }
    if c.project {
        s.push_str("\n\nThe project book (the person sees it on Home): before asking about taste, priorities or what is allowed, look in `decisions`; keep a new answer with `decision_add`. After changing what a user can do, `features_touched` names what to click through; record what you saw. Corrected twice on the same thing: `rule_add`. Where landing is set up, a branch gets into the main branch only through `land_submit`.");
    }
    if c.project {
        s.push_str("\n\n`earlier_chat` looks up anything said or done earlier in this chat, also before it was summarized or moved between Claude and GPT.");
        if cli == Cli::Codex {
            s.push_str(" `project_notes` has what Claude Code remembers about this project and the person: read it before work that depends on either.");
        }
    }
    if !c.decisions.is_empty() {
        s.push_str("\n\n");
        s.push_str(c.decisions.trim());
    }
    if helpers {
        s.push_str("\n\nHelpers show in the person's Jobs panel; parallel helpers that change files each get their own git worktree.");
    }
    s.push('\n');
    s
}

/// Claude Code: one `--append-system-prompt` carrying Ladder's policy (if any) then this text. The CLI keeps only one
/// value of the flag, so the two are joined here.
pub fn join_prompts(ladder: Option<&str>, context: Option<&str>) -> Option<String> {
    match (ladder, context) {
        (Some(l), Some(c)) => Some(format!("{}\n\n{c}", l.trim_end())),
        (Some(l), None) => Some(l.to_string()),
        (None, Some(c)) => Some(c.to_string()),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ladder::approx_tokens;

    fn all() -> AgentContext {
        AgentContext { browser: true, iphone: true, mac: true, remote: true, show: true, view3d: true, project: true, decisions: String::new() }
    }

    #[test]
    fn paragraphs_only_for_what_the_chat_has() {
        let bare = text(Cli::Claude, &AgentContext::default(), false);
        assert!(bare.starts_with("# coool\nYou run in coool"));
        assert!(bare.contains("`description`") && bare.contains("<attachment"));
        assert!(!bare.contains("`show`"));
        assert!(bare.contains("press Restart (or type /restart continue)") && bare.contains("not \"restart Claude Code\""));
        assert!(text(Cli::Codex, &AgentContext::default(), false).contains("not \"restart Codex\""));
        for absent in ["Browser panel", "iPhone", "Sandboxed Mac", "pilot_run", "project book", "Jobs panel", "3D panel", "davids"] {
            assert!(!bare.contains(absent), "{absent} in {bare}");
        }
        let full = text(Cli::Claude, &all(), true);
        for present in ["`show` screenshots", "Browser panel", "is done only once you have opened it there", "a project file's path", "iPhone simulator", "Sandboxed Mac", "never to the person's desktop", "pilot_run", "`success`", "Jobs panel", "git worktree", "one emoji", "answer first", "3D (`davids` tools)", "any 3D request", "use them directly", "opens the 3D panel by itself", "`get_view_context`", "PROJECT.md, HISTORY.md, skills/", "done once seen there"] {
            assert!(full.contains(present), "{present} missing");
        }
        // The phone: only while one is paired, and `show` only where the chat has it.
        assert!(full.contains("`[From iPhone]`") && full.contains("`show`ing a screenshot") && !bare.contains("[From iPhone]"));
        assert!(full.contains(crate::tags::FROM_PHONE));
        let phone = text(Cli::Codex, &all().without_devices(), false);
        assert!(phone.contains("[From iPhone]") && !phone.contains("`show`"));
        // Only the browser: no iPhone or Mac line, the pilot still (it drives the browser too).
        let web = text(Cli::Codex, &AgentContext { browser: true, ..Default::default() }, false);
        assert!(web.contains("Browser panel") && web.contains("pilot_run") && !web.contains("iPhone") && !web.contains("mac_"));
        assert!(web.contains("justification") && !web.contains("`description`"));
        assert_eq!(all().without_devices(), AgentContext { remote: true, view3d: true, ..Default::default() });
        assert!(!all().without_view3d().view3d);
        // The person's decisions go to every chat that has some, with or without the tools.
        let told = text(Cli::Claude, &AgentContext { decisions: "Decided:\n- Never a pop-up\n".into(), ..Default::default() }, true);
        assert!(told.contains("\n\nDecided:\n- Never a pop-up\n\nHelpers show") && !told.contains("project book"));
        assert!(full.contains("project book") && full.contains("`land_submit`"));
        // Only the 3D panel: its paragraph, no device list.
        let d3 = text(Cli::Claude, &AgentContext { view3d: true, ..Default::default() }, false);
        assert!(d3.contains("3D panel") && d3.contains("game/app") && !d3.contains("Your own devices"));
    }

    #[test]
    fn small() {
        let full = text(Cli::Claude, &all(), true);
        let bare = text(Cli::Claude, &AgentContext::default(), false);
        // The project book's paragraph is about 100 (only with the device server). 340 until the `show` sentence (about 15 tokens, only with the device server); the 3D paragraph about 70 more
        // (only while Davids is installed); the phone line about 20 more (only while a phone is paired).
        assert!(approx_tokens(&full) < 650, "{} tokens", approx_tokens(&full));
        assert!(approx_tokens(&text(Cli::Claude, &all().without_view3d(), true)) < 570);
        assert!(approx_tokens(&bare) < 190, "{} tokens", approx_tokens(&bare));
    }

    #[test]
    fn joined_after_the_ladder_policy() {
        assert_eq!(join_prompts(None, None), None);
        assert_eq!(join_prompts(Some("L\n"), None).as_deref(), Some("L\n"));
        assert_eq!(join_prompts(None, Some("C")).as_deref(), Some("C"));
        assert_eq!(join_prompts(Some("L\n"), Some("C")).as_deref(), Some("L\n\nC"));
    }
}
