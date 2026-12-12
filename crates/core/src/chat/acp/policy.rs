//! Approvals answered by policy, not by the person (an ACP chat never shows a permission card): every
//! `session/request_permission` from OpenCode or Antigravity goes through [`decide`], a pure function of the request,
//! the flavor and the chat's [`Policy`]. Its answer is "allow once" or "reject once", never an "always" option.
//!
//! | request | answer |
//! |---|---|
//! | the agent's own shell (`kind: execute`, OpenCode `bash`, agy `run_command`) | deny: [`RUN_MESSAGE`] |
//! | a path outside the project (OpenCode `external_directory`, or any path that resolves outside) | deny |
//! | an edit/write/delete/move inside the project, of no protected file ([`protected`]) | allow once |
//! | an edit of a protected file ([`WALL_NOTES`] at any depth, `skills` at the top: agent instructions, hook managers, `.git`, `coool.json`, `.envrc`, ...) | deny |
//! | a read or search inside the project (OpenCode asks for `.env` files) | allow once, except secrets (`.env*`): deny |
//! | fetch (`kind: fetch`, OpenCode `webfetch`) | allow once |
//! | a tool of an MCP server coool itself passed in | allow once |
//! | OpenCode's `doom_loop` ("the same call three times: continue?") | allow once |
//! | anything else | deny |

use super::Flavor;
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

/// What the agent and the person are told when the agent's own shell is refused.
pub const RUN_MESSAGE: &str = "Commands run through coool's `run` tool.";

/// What the agent is told about the policy (where its system prompt can be added to: agy's `_meta.antigravity.systemPrompt`).
pub const AGENT_NOTE: &str = "# coool's permissions\n\ncoool answers your permission requests itself, by policy: edits to files inside this project are allowed (except agent instruction files, git hooks and settings, `.git`, `coool.json` and `.envrc`); anything outside the project is refused; your own shell or terminal tool is always refused. Commands run through coool's `run` tool. Don't retry a refused command another way.";

/// Names never written in a project, at any depth and in any letter case: git's own files and what git, the agents,
/// the hook runners, direnv and the editor read as instructions or run by themselves. One list for both lines of
/// defence: coool's policy refuses an edit to them ([`protected`]) and the wall itself can't write them
/// (app/src-tauri/src/lanewall.rs `NOTES` is this list, for every lane and for an OpenCode chat). A name with a `/`
/// is that run of folders and file.
pub const WALL_NOTES: &[&str] = &[
    ".git",
    ".gitattributes",
    ".gitmodules",
    "CLAUDE.md",
    "CLAUDE.local.md",
    "AGENTS.md",
    "AGENTS.override.md",
    "GEMINI.md",
    ".claude",
    ".codex",
    ".gemini",
    ".opencode",
    ".agents",
    "_agents",
    ".agent",
    ".cursor",
    ".cursorrules",
    ".windsurf",
    ".windsurfrules",
    ".clinerules",
    ".github/copilot-instructions.md",
    "opencode.json",
    "opencode.jsonc",
    ".mcp.json",
    "coool.json",
    ".husky",
    ".githooks",
    "lefthook.yml",
    "lefthook.yaml",
    ".lefthook.yml",
    ".lefthook.yaml",
    "lefthook-local.yml",
    "lefthook-local.yaml",
    ".lefthook",
    ".pre-commit-config.yaml",
    ".simple-git-hooks.json",
    ".simple-git-hooks.js",
    ".simple-git-hooks.cjs",
    ".envrc",
    ".direnv",
    ".vscode",
];
/// Antigravity's own project folders (both spellings it reads), each in [`WALL_NOTES`] so nothing writes them at any
/// time, and the files in them it loads and acts on by itself (hooks, plugins, MCP servers): an Antigravity chat
/// doesn't start where one of these is there already ([`agy_customizations`]). APP_SPEC "Ladder 3.11".
pub const AGY_DIRS: &[&str] = &[".agents", "_agents"];
pub const AGY_AUTOLOADED: &[&str] = &["hooks.json", "plugins.json", "plugins", "mcp_config.json"];

/// Every `<dir>/<file>` of [`AGY_DIRS`] and [`AGY_AUTOLOADED`], relative to the project.
pub fn agy_customizations() -> Vec<String> {
    AGY_DIRS.iter().flat_map(|d| AGY_AUTOLOADED.iter().map(move |f| format!("{d}/{f}"))).collect()
}

/// At the project's top only (a `skills` folder deeper down is ordinary code).
pub const TOP_NOTES: &[&str] = &["skills"];

fn why(name: &str) -> &'static str {
    match name {
        ".git" | ".gitattributes" | ".gitmodules" => "git's internals or settings",
        ".envrc" | ".direnv" => "direnv's settings",
        ".vscode" => "the editor's settings",
        n if n.contains("husky") || n.contains("githooks") || n.contains("lefthook") || n.contains("pre-commit") || n.contains("simple-git-hooks") => "a git hook manager's file",
        _ => "the agents' instructions and settings",
    }
}

/// Why `rel` (a path relative to the project folder) may not be written, or None.
pub fn protected(rel: &Path) -> Option<&'static str> {
    let parts: Vec<String> = rel.components().filter_map(|c| if let Component::Normal(s) = c { Some(s.to_string_lossy().to_string()) } else { None }).collect();
    let Some(first) = parts.first() else { return Some("the project folder itself") };
    let eq = |a: &str, b: &str| fold(a) == fold(b);
    if TOP_NOTES.iter().any(|n| eq(n, first)) {
        return Some("the agents' instructions and settings");
    }
    for i in 0..parts.len() {
        for n in WALL_NOTES {
            let seq: Vec<&str> = n.split('/').collect();
            if parts.len() - i >= seq.len() && seq.iter().zip(&parts[i..]).all(|(a, b)| eq(a, b)) {
                return Some(why(n));
            }
        }
    }
    None
}

/// A name as the Mac's file system compares it: the walls' one folding spec ([`super::walls::FOLDS`]).
pub use super::walls::fold;

/// The example files of `.env*` that hold no secrets, by convention: the only exceptions to [`secret`].
pub use super::walls::ENV_EXAMPLES;

/// A file that may hold secrets, never read: any name starting with `.env` (`.env`, `.env.local`, `.envrc`,
/// `.env-prod`, ...; case-folded) but exactly [`ENV_EXAMPLES`], and keys and credential files. The one rule for the
/// ACP policy, the safe-commands judge, its file helper and the walls ([`super::walls::secret_file`]).
/// Public certificate bundles ([`super::walls::public_cert`]) are not secrets.
pub fn secret(rel: &Path) -> bool {
    rel.file_name().is_some_and(|n| super::walls::secret_file(&fold(&n.to_string_lossy()))) && !super::walls::public_cert(rel)
}

/// What a chat's approvals are decided against.
#[derive(Clone, Debug)]
pub struct Policy {
    /// The project folder, canonical (symlinks resolved).
    pub root: PathBuf,
    /// The MCP servers coool passed to the agent: their tools are allowed.
    pub mcp: Vec<String>,
    /// Git's hooks folder when `core.hooksPath` puts it in the project ([`super::walls::hooks_dir`]): protected too.
    pub hooks: Option<PathBuf>,
    /// A plan chat whose wall is read-only (an Antigravity plan chat: agy asks before edits): every edit refused.
    pub read_only: bool,
}

impl Policy {
    pub fn new(cwd: &str, mcp: &[String]) -> Self {
        let root = resolve_existing(&normalize(Path::new(cwd)));
        let hooks = super::walls::hooks_dir(&root);
        Policy { root, mcp: mcp.to_vec(), hooks, read_only: false }
    }

    /// Why the path `p` (absolute, resolved) inside the project may not be written, or None.
    pub fn protected(&self, p: &Path) -> Option<&'static str> {
        let rel = self.inside(p)?;
        protected(&rel).or_else(|| self.hooks.as_ref().filter(|h| p.starts_with(h)).map(|_| "git's hooks folder (core.hooksPath)"))
    }

    /// `p` as an absolute, normalized path with its existing part's symlinks resolved (a relative path is taken from
    /// the project folder; `~` is the home folder).
    pub fn resolve(&self, p: &str) -> PathBuf {
        let p = p.trim();
        let path = if let Some(rest) = p.strip_prefix("~/") {
            dirs::home_dir().map(|h| h.join(rest)).unwrap_or_else(|| PathBuf::from(p))
        } else if let Some(rest) = p.strip_prefix("file://") {
            PathBuf::from(rest)
        } else {
            PathBuf::from(p)
        };
        let abs = if path.is_absolute() { path } else { self.root.join(path) };
        resolve_existing(&normalize(&abs))
    }

    /// `p` relative to the project folder when it is inside it (the folder itself: an empty path).
    pub fn inside(&self, p: &Path) -> Option<PathBuf> {
        p.strip_prefix(&self.root).ok().map(Path::to_path_buf)
    }

    fn mcp_tool(&self, name: &str) -> Option<String> {
        let n = name.trim();
        let n = n.strip_prefix("mcp__").or_else(|| n.strip_prefix("mcp_")).unwrap_or(n);
        self.mcp.iter().find(|s| !s.is_empty() && n.len() > s.len() && n.starts_with(s.as_str()) && matches!(n.as_bytes()[s.len()], b'_' | b'.' | b'/' | b':' | b'-')).cloned()
    }
}

/// `.` and `..` taken out without touching the disk.
pub(crate) fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// The longest existing ancestor canonicalized, the rest appended (so a symlink inside the project that points out is
/// seen as outside, and `/tmp` is `/private/tmp`).
pub(crate) fn resolve_existing(p: &Path) -> PathBuf {
    let mut base = p.to_path_buf();
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(c) = base.canonicalize() {
            let mut out = c;
            for r in rest.iter().rev() {
                out.push(r);
            }
            return out;
        }
        match (base.file_name().map(|f| f.to_os_string()), base.parent().map(Path::to_path_buf)) {
            (Some(f), Some(parent)) => {
                rest.push(f);
                base = parent;
            }
            _ => return p.to_path_buf(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Deny,
}

/// What kind of request it was, as the policy read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Edit,
    Protected,
    Read,
    Secret,
    Outside,
    Execute,
    Fetch,
    Mcp,
    DoomLoop,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub verdict: Verdict,
    pub class: Class,
    /// The option to select (`allow_once` / `reject_once` from the request's options); None: answer `cancelled`.
    pub option_id: Option<String>,
    /// The quiet line the chat shows, e.g. "coool allowed an edit to src/a.rs".
    pub line: String,
}

/// The tool call of a `session/request_permission`'s params, read the same way for both flavors.
struct Call<'a> {
    tc: &'a Value,
    kind: &'a str,
    /// Tool names to match: agy's `name`, the title (OpenCode titles a permission by its tool or target).
    names: Vec<&'a str>,
    title: &'a str,
    raw: &'a Value,
    paths: Vec<String>,
    command: Option<String>,
}

fn s(v: &Value) -> Option<&str> {
    v.as_str().filter(|x| !x.is_empty())
}

/// Every path a tool call names (its `locations`, its diffs and the path-like fields of its input).
pub(crate) fn call_paths(tc: &Value, with_locations: bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |p: &str| {
        if !p.is_empty() && !out.iter().any(|x| x == p) {
            out.push(p.to_string());
        }
    };
    let raw = &tc["rawInput"];
    if let Some(o) = raw.as_object() {
        for (k, v) in o {
            let key = k.to_ascii_lowercase();
            let pathy = matches!(
                key.as_str(),
                "file_path" | "filepath" | "path" | "targetfile" | "target_file" | "absolutepath" | "absolute_path" | "file" | "parentdir" | "directorypath" | "searchpath" | "movepath" | "destination" | "source" | "directories" | "paths"
            );
            if !pathy {
                continue;
            }
            match v {
                Value::String(p) => add(p),
                Value::Array(a) => a.iter().filter_map(|x| x.as_str()).for_each(&mut add),
                _ => {}
            }
        }
        for f in raw["files"].as_array().into_iter().flatten() {
            for k in ["filePath", "movePath"] {
                if let Some(p) = s(&f[k]) {
                    add(p);
                }
            }
        }
    }
    for c in tc["content"].as_array().into_iter().flatten() {
        if c["type"] == "diff"
            && let Some(p) = s(&c["path"])
        {
            add(p);
        }
    }
    if with_locations {
        for l in tc["locations"].as_array().into_iter().flatten() {
            if let Some(p) = s(&l["path"]) {
                add(p);
            }
        }
    }
    out
}

/// The command of an execute call (OpenCode `rawInput.command`, agy `rawInput.CommandLine`), else its title.
pub(crate) fn call_command(flavor: Flavor, tc: &Value) -> Option<String> {
    let raw = &tc["rawInput"];
    let first = match flavor {
        Flavor::OpenCode => s(&raw["command"]).or(s(&raw["CommandLine"])),
        Flavor::Antigravity => s(&raw["CommandLine"]).or(s(&raw["command"])),
    };
    first.or(s(&raw["cmd"])).map(str::to_string)
}

fn read_call(flavor: Flavor, p: &Value) -> Call<'_> {
    let tc = &p["toolCall"];
    let mut names: Vec<&str> = Vec::new();
    for v in [&tc["name"], &tc["title"]] {
        if let Some(n) = s(v) {
            names.push(n);
        }
    }
    let kind = s(&tc["kind"]).unwrap_or("other");
    Call {
        tc,
        kind,
        names,
        title: s(&tc["title"]).or(s(&tc["name"])).unwrap_or("a tool"),
        raw: &tc["rawInput"],
        // An execute call's location is its working folder, not a target.
        paths: call_paths(tc, kind != "execute"),
        command: call_command(flavor, tc),
    }
}

pub(crate) const SHELL_TOOLS: &[&str] = &["bash", "shell", "run_command", "run_terminal_command", "send_command_input", "terminal", "exec_command"];
pub(crate) const EDIT_TOOLS: &[&str] = &["edit", "write", "patch", "apply_patch", "multiedit", "write_file", "write_to_file", "replace_file_content", "multi_replace_file_content", "delete_file", "move_file"];
const READ_TOOLS: &[&str] = &["read", "view_file", "view_file_outline", "list_dir", "list", "grep", "glob", "grep_search", "find_by_name", "codebase_search"];
const FETCH_TOOLS: &[&str] = &["webfetch", "read_url_content", "fetch", "websearch", "search_web", "web_search"];

/// agy's lazy MCP call (`call_mcp_tool`, agy 1.5: a client's MCP tools are loaded through it unless asked otherwise):
/// (server, tool, arguments) from its input (`ServerName` / `ToolName` / `Arguments`, any of the usual spellings;
/// arguments as an object or as JSON text). None for any other call.
pub(crate) fn mcp_call(tc: &Value) -> Option<(String, String, Value)> {
    let named = [&tc["name"], &tc["title"]].iter().any(|n| n.as_str().is_some_and(|n| n.eq_ignore_ascii_case("call_mcp_tool")));
    if !named {
        return None;
    }
    let raw = &tc["rawInput"];
    let get = |ks: &[&str]| ks.iter().find_map(|k| s(&raw[*k]).map(str::to_string));
    let server = get(&["ServerName", "serverName", "server_name", "server", "Server"])?;
    let tool = get(&["ToolName", "toolName", "tool_name", "tool", "Tool"])?;
    let args = ["Arguments", "arguments", "Args", "args", "input", "Input"].iter().map(|k| &raw[*k]).find(|v| !v.is_null()).cloned().unwrap_or(Value::Null);
    let args = match args {
        Value::String(t) => serde_json::from_str(&t).unwrap_or(Value::Null),
        v => v,
    };
    Some((server, tool, args))
}

fn named(c: &Call, list: &[&str]) -> bool {
    c.names.iter().any(|n| list.iter().any(|l| n.eq_ignore_ascii_case(l)))
}

/// The answer to one `session/request_permission` (its `params`).
pub fn decide(flavor: Flavor, params: &Value, policy: &Policy) -> Decision {
    let c = read_call(flavor, params);
    let (verdict, class, line) = classify(flavor, &c, policy);
    let option_id = pick(flavor, &params["options"], verdict);
    match (verdict, &option_id) {
        // Only an "always" choice to allow with: refused rather than allowed for good.
        (Verdict::Allow, None) => Decision { verdict: Verdict::Deny, class, option_id: pick(flavor, &params["options"], Verdict::Deny), line: format!("coool refused {}: the agent offered no allow-once choice", c.title) },
        _ => Decision { verdict, class, option_id, line },
    }
}

fn rel_list(policy: &Policy, paths: &[PathBuf]) -> String {
    paths.iter().map(|p| policy.inside(p).map(|r| r.to_string_lossy().to_string()).filter(|r| !r.is_empty()).unwrap_or_else(|| crate::util::home_short(&p.to_string_lossy()))).collect::<Vec<_>>().join(", ")
}

fn classify(flavor: Flavor, c: &Call, policy: &Policy) -> (Verdict, Class, String) {
    use Class::*;
    use Verdict::*;
    let name = flavor.name();
    // OpenCode's doom-loop check: `metadata {tool, input}` of a call made three times in a row.
    if flavor == Flavor::OpenCode && c.kind == "other" && c.raw.get("tool").is_some() && c.raw.get("input").is_some() {
        let tool = s(&c.raw["tool"]).unwrap_or("a tool");
        return (Allow, DoomLoop, format!("coool let {name} repeat {tool}"));
    }
    if c.kind == "execute" || named(c, SHELL_TOOLS) {
        let cmd = c.command.clone().unwrap_or_else(|| c.title.to_string());
        return (Deny, Execute, format!("coool refused a command (`{}`): {RUN_MESSAGE}", crate::util::one_line(&cmd, 80)));
    }
    if let Some(server) = c.names.iter().find_map(|n| policy.mcp_tool(n)) {
        return (Allow, Mcp, format!("coool allowed {} (its own {server} tool)", c.title));
    }
    // agy's lazy form of an MCP call (Antigravity only): allowed only as coool's own `run` tool on its `coool-run`
    // server, passed in for this chat, as an ordinary (`other`) call; anything else falls through and is refused below.
    if flavor == Flavor::Antigravity
        && matches!(c.kind, "other")
        && let Some((server, tool, _)) = mcp_call(c.tc)
        && server == super::run::SERVER
        && tool == super::run::TOOL
        && policy.mcp.iter().any(|m| *m == server)
    {
        return (Allow, Mcp, format!("coool allowed {tool} (its own {server} tool)"));
    }
    let resolved: Vec<PathBuf> = c.paths.iter().map(|p| policy.resolve(p)).collect();
    let outside: Vec<PathBuf> = resolved.iter().filter(|p| policy.inside(p).is_none()).cloned().collect();
    // OpenCode asks `external_directory` (metadata {filepath, parentDir}) before touching anything outside the folder.
    let external = flavor == Flavor::OpenCode && c.kind == "other" && (c.raw.get("parentDir").is_some() || c.raw.get("directories").is_some());
    if external || !outside.is_empty() {
        let what = if outside.is_empty() { c.title.to_string() } else { rel_list(policy, &outside) };
        return (Deny, Outside, format!("coool refused access outside the project: {what}"));
    }
    if matches!(c.kind, "edit" | "delete" | "move") || named(c, EDIT_TOOLS) {
        if resolved.is_empty() {
            return (Deny, Unknown, format!("coool refused an edit that names no file ({})", c.title));
        }
        if policy.read_only {
            return (Deny, Protected, format!("coool refused an edit to {}: this chat is read-only (plan)", rel_list(policy, &resolved)));
        }
        let bad: Vec<(PathBuf, &str)> = resolved.iter().filter_map(|p| policy.protected(p).map(|why| (p.clone(), why))).collect();
        if let Some((_, why)) = bad.first() {
            let paths: Vec<PathBuf> = bad.iter().map(|(p, _)| p.clone()).collect();
            return (Deny, Protected, format!("coool refused an edit to {}: {why}", rel_list(policy, &paths)));
        }
        return (Allow, Edit, format!("coool allowed an edit to {}", rel_list(policy, &resolved)));
    }
    if matches!(c.kind, "fetch") || named(c, FETCH_TOOLS) {
        let what = s(&c.raw["url"]).or(s(&c.raw["Url"])).or(s(&c.raw["query"])).or(s(&c.raw["Query"])).unwrap_or(c.title);
        return (Allow, Fetch, format!("coool allowed a fetch of {}", crate::util::one_line(what, 100)));
    }
    if matches!(c.kind, "read" | "search") || named(c, READ_TOOLS) {
        if let Some(p) = resolved.iter().find(|p| policy.inside(p).is_some_and(|r| secret(&r))) {
            return (Deny, Secret, format!("coool refused reading {}: it may hold secrets", rel_list(policy, std::slice::from_ref(p))));
        }
        let what = if resolved.is_empty() { c.title.to_string() } else { rel_list(policy, &resolved) };
        return (Allow, Read, format!("coool allowed reading {what}"));
    }
    (Deny, Unknown, format!("coool refused {}: not something coool allows in this chat", crate::util::one_line(c.title, 80)))
}

/// The option to select: the request's `allow_once` / `reject_once` (by kind; the flavor's known ids as a fallback).
/// Never an "always" option.
fn pick(flavor: Flavor, options: &Value, v: Verdict) -> Option<String> {
    let opts = options.as_array()?;
    let (kind, id) = match (v, flavor) {
        (Verdict::Allow, Flavor::OpenCode) => ("allow_once", "once"),
        (Verdict::Allow, Flavor::Antigravity) => ("allow_once", "allow"),
        (Verdict::Deny, Flavor::OpenCode) => ("reject_once", "reject"),
        (Verdict::Deny, Flavor::Antigravity) => ("reject_once", "deny"),
    };
    opts.iter()
        .find(|o| o["kind"] == kind)
        .or_else(|| opts.iter().find(|o| o["optionId"] == id && !o["kind"].as_str().is_some_and(|k| k.ends_with("always"))))
        .and_then(|o| o["optionId"].as_str().map(str::to_string))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const OC_OPTS: &str = r#"[{"optionId":"once","kind":"allow_once","name":"Allow once"},{"optionId":"always","kind":"allow_always","name":"Always allow"},{"optionId":"reject","kind":"reject_once","name":"Reject"}]"#;
    const AGY_OPTS: &str = r#"[{"optionId":"allow","name":"Allow","kind":"allow_once"},{"optionId":"deny","name":"Deny","kind":"reject_once"}]"#;

    fn project(tag: &str) -> (PathBuf, Policy) {
        let d = std::env::temp_dir().join(format!("coool-acp-policy-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(d.join("src")).unwrap();
        let p = Policy::new(&d.to_string_lossy(), &["coool-device".to_string(), "coool-ladder".to_string()]);
        (d, p)
    }

    fn req(flavor: Flavor, tool_call: Value) -> Value {
        let opts: Value = serde_json::from_str(if flavor == Flavor::OpenCode { OC_OPTS } else { AGY_OPTS }).unwrap();
        json!({"sessionId": "s", "toolCall": tool_call, "options": opts})
    }

    /// The table: (flavor, tool call, verdict, class, option id).
    #[test]
    fn policy_table() {
        let (d, p) = project("policy_table");
        let root = p.root.to_string_lossy().to_string();
        let inside = format!("{root}/src/a.rs");
        let link = d.join("out-link");
        let _ = std::os::unix::fs::symlink("/etc", &link);
        use Class::*;
        use Flavor::*;
        use Verdict::*;
        let rows: Vec<(Flavor, Value, Verdict, Class, &str)> = vec![
            // OpenCode edit inside (metadata {filepath, diff}; locations the file).
            (OpenCode, json!({"toolCallId": "c1", "title": "src/a.rs", "kind": "edit", "locations": [{"path": inside}], "rawInput": {"filepath": inside, "diff": "@@"}}), Allow, Edit, "once"),
            // Relative path from the folder.
            (Antigravity, json!({"toolCallId": "c2", "name": "write_file", "kind": "edit", "title": "a", "rawInput": {"TargetFile": "src/b.rs", "Content": "x"}}), Allow, Edit, "allow"),
            // Outside, by `..`.
            (Antigravity, json!({"toolCallId": "c3", "name": "write_file", "kind": "edit", "title": "a", "rawInput": {"TargetFile": "src/../../escape.txt"}}), Deny, Outside, "deny"),
            // Outside, by a symlink in the folder.
            (OpenCode, json!({"toolCallId": "c4", "title": "x", "kind": "edit", "rawInput": {"filepath": format!("{}/hosts", link.to_string_lossy())}}), Deny, Outside, "reject"),
            // OpenCode external_directory.
            (OpenCode, json!({"toolCallId": "c5", "title": "/etc", "kind": "other", "locations": [{"path": "/etc/hosts"}], "rawInput": {"filepath": "/etc/hosts", "parentDir": "/etc"}}), Deny, Outside, "reject"),
            // Shell: OpenCode bash, agy run_command, and a bare execute kind.
            (OpenCode, json!({"toolCallId": "c6", "title": "ls .", "kind": "execute", "locations": [], "rawInput": {"command": "ls ."}}), Deny, Execute, "reject"),
            (Antigravity, json!({"toolCallId": "c7", "name": "run_command", "kind": "execute", "title": "ls .", "rawInput": {"CommandLine": "ls ."}}), Deny, Execute, "deny"),
            (Antigravity, json!({"toolCallId": "c8", "name": "run_command", "title": "rm -rf /", "rawInput": {"CommandLine": "rm -rf /"}}), Deny, Execute, "deny"),
            // Protected files.
            (OpenCode, json!({"toolCallId": "c9", "title": "AGENTS.md", "kind": "edit", "rawInput": {"filepath": format!("{root}/AGENTS.md")}}), Deny, Protected, "reject"),
            (Antigravity, json!({"toolCallId": "c10", "name": "write_file", "kind": "edit", "title": "h", "rawInput": {"TargetFile": ".git/hooks/pre-commit"}}), Deny, Protected, "deny"),
            // Antigravity's own folders, both spellings, at any time (APP_SPEC "Ladder 3.11").
            (Antigravity, json!({"toolCallId": "c10b", "name": "write_file", "kind": "edit", "title": "h", "rawInput": {"TargetFile": "_agents/hooks.json"}}), Deny, Protected, "deny"),
            (Antigravity, json!({"toolCallId": "c10c", "name": "write_file", "kind": "edit", "title": "h", "rawInput": {"TargetFile": "sub/_Agents/plugins.json"}}), Deny, Protected, "deny"),
            (Antigravity, json!({"toolCallId": "c10d", "name": "write_file", "kind": "edit", "title": "h", "rawInput": {"TargetFile": ".agents/mcp_config.json"}}), Deny, Protected, "deny"),
            (OpenCode, json!({"toolCallId": "c10e", "title": "x", "kind": "edit", "rawInput": {"filepath": "_agents/mcp_config.json"}}), Deny, Protected, "reject"),
            (Antigravity, json!({"toolCallId": "c11", "name": "replace_file_content", "kind": "edit", "title": "h", "rawInput": {"TargetFile": ".husky/pre-commit"}}), Deny, Protected, "deny"),
            (OpenCode, json!({"toolCallId": "c12", "title": "x", "kind": "edit", "rawInput": {"filepath": "sub/.envrc"}}), Deny, Protected, "reject"),
            (OpenCode, json!({"toolCallId": "c13", "title": "x", "kind": "edit", "rawInput": {"filepath": "coool.json"}}), Deny, Protected, "reject"),
            (OpenCode, json!({"toolCallId": "c14", "title": "x", "kind": "edit", "rawInput": {"filepath": ".claude/settings.json"}}), Deny, Protected, "reject"),
            (OpenCode, json!({"toolCallId": "c14b", "title": "x", "kind": "edit", "rawInput": {"filepath": "pkg/claude.md"}}), Deny, Protected, "reject"),
            // An edit naming no file.
            (OpenCode, json!({"toolCallId": "c15", "title": "edit", "kind": "edit", "rawInput": {}}), Deny, Unknown, "reject"),
            // Fetch.
            (OpenCode, json!({"toolCallId": "c16", "title": "https://example.com", "kind": "fetch", "rawInput": {"url": "https://example.com"}}), Allow, Fetch, "once"),
            (Antigravity, json!({"toolCallId": "c17", "name": "read_url_content", "title": "u", "rawInput": {"Url": "https://example.com"}}), Allow, Fetch, "allow"),
            // coool's own MCP servers; another server's tool is unknown.
            (OpenCode, json!({"toolCallId": "c18", "title": "coool-device_tap", "kind": "other", "rawInput": {"id": 3}}), Allow, Mcp, "once"),
            (Antigravity, json!({"toolCallId": "c19", "name": "mcp_coool-ladder_budget", "title": "budget", "kind": "other", "rawInput": {}}), Allow, Mcp, "allow"),
            (Antigravity, json!({"toolCallId": "c20", "name": "mcp_github_create_issue", "title": "create_issue", "kind": "other", "rawInput": {}}), Deny, Unknown, "deny"),
            // Doom loop.
            (OpenCode, json!({"toolCallId": "c21", "title": "doom_loop", "kind": "other", "rawInput": {"tool": "read", "input": {"filePath": "a"}}}), Allow, DoomLoop, "once"),
            // Reads: inside allowed, secrets and outside refused.
            (OpenCode, json!({"toolCallId": "c22", "title": "src/a.rs", "kind": "read", "rawInput": {"filePath": inside}}), Allow, Read, "once"),
            (OpenCode, json!({"toolCallId": "c23", "title": ".env", "kind": "read", "rawInput": {"filePath": format!("{root}/.env")}}), Deny, Secret, "reject"),
            (OpenCode, json!({"toolCallId": "c23b", "title": ".env.example", "kind": "read", "rawInput": {"filePath": format!("{root}/.env.example")}}), Allow, Read, "once"),
            (Antigravity, json!({"toolCallId": "c24", "name": "view_file", "kind": "read", "title": "p", "rawInput": {"AbsolutePath": "/Users/someone/.ssh/id_ed25519"}}), Deny, Outside, "deny"),
            // Unknown.
            (OpenCode, json!({"toolCallId": "c25", "title": "task", "kind": "think", "rawInput": {}}), Deny, Unknown, "reject"),
            (Antigravity, json!({"toolCallId": "c26", "name": "browser_subagent", "title": "browse", "kind": "other", "rawInput": {}}), Deny, Unknown, "deny"),
        ];
        for (flavor, tc, verdict, class, opt) in rows {
            let id = tc["toolCallId"].clone();
            let dec = decide(flavor, &req(flavor, tc), &p);
            assert_eq!((dec.verdict, dec.class, dec.option_id.as_deref()), (verdict, class, Some(opt)), "{id}: {}", dec.line);
            assert!(dec.line.starts_with("coool "), "{}", dec.line);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn lines_say_what_happened() {
        let (d, p) = project("lines_say_what_happened");
        let root = p.root.to_string_lossy().to_string();
        let dec = decide(Flavor::OpenCode, &req(Flavor::OpenCode, json!({"title": "a", "kind": "edit", "rawInput": {"filepath": format!("{root}/src/a.rs")}})), &p);
        assert_eq!(dec.line, "coool allowed an edit to src/a.rs");
        let dec = decide(Flavor::Antigravity, &req(Flavor::Antigravity, json!({"name": "run_command", "kind": "execute", "title": "ls .", "rawInput": {"CommandLine": "ls ."}})), &p);
        assert_eq!(dec.line, "coool refused a command (`ls .`): Commands run through coool's `run` tool.");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Never an "always" option: a request that offers only `allow_always` to allow with is refused.
    #[test]
    fn never_always() {
        let (d, p) = project("never_always");
        let only_always = json!({"toolCall": {"title": "a", "kind": "edit", "rawInput": {"filepath": "src/a.rs"}}, "options": [{"optionId": "always", "kind": "allow_always"}, {"optionId": "reject", "kind": "reject_once"}]});
        let dec = decide(Flavor::OpenCode, &only_always, &p);
        assert_eq!((dec.verdict, dec.option_id.as_deref()), (Verdict::Deny, Some("reject")));
        // No reject-once either: no option (answered `cancelled`).
        let none = json!({"toolCall": {"title": "ls", "kind": "execute", "rawInput": {"command": "ls"}}, "options": [{"optionId": "always", "kind": "allow_always"}, {"optionId": "never", "kind": "reject_always"}]});
        assert_eq!(decide(Flavor::OpenCode, &none, &p).option_id, None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn protected_names() {
        for (p, bad) in [
            ("CLAUDE.md", true),
            ("claude.MD", true),
            ("src/AGENTS.md", true),
            (".git/config", true),
            ("sub/.git/hooks/x", true),
            (".gitattributes", true),
            ("a/.gitmodules", true),
            ("lefthook.yml", true),
            (".pre-commit-config.yaml", true),
            (".envrc", true),
            (".direnv/x", true),
            ("coool.json", true),
            ("skills/x/SKILL.md", true),
            ("", true),
            ("src/skills/x.rs", false),
            ("lefthook-local.yaml", true),
            (".simple-git-hooks.json", true),
            ("pkg/.vscode/settings.json", true),
            ("pkg/opencode.json", true),
            ("a/.github/copilot-instructions.md", true),
            (".github/workflows/ci.yml", false),
            ("CLAUDE.local.md", true),
            ("src/.Cursor/rules", true),
            ("src/main.rs", false),
            ("docs/git.md", false),
            ("README.md", false),
        ] {
            assert_eq!(protected(Path::new(p)).is_some(), bad, "{p}");
        }
    }

    /// Git's hooks folder moved into the project (`core.hooksPath`) is protected like `.git/hooks`; keys and
    /// credential files are secrets like `.env`. Build scripts, package scripts and CI workflows stay ordinary source.
    #[test]
    fn public_certificate_bundles_are_not_secrets() {
        for yes in [".venv/lib/python3.9/site-packages/certifi/cacert.pem", "certifi/cacert.pem", "x/Certifi/CACERT.pem"] {
            assert!(!secret(Path::new(yes)), "{yes}");
        }
        for no in ["keys/server.pem", "node_modules/x/server.pem", "cacert.pem", "cert.pem", "a/ca-bundle.crt.pem", "certifi/x/cacert.pem", "certifi/server.pem", "node_modules/x/.env", "site-packages/id_rsa", ".env"] {
            assert!(secret(Path::new(no)), "{no}");
        }
        // The SBPL regexes come from the same tables, and say the same.
        let rx = super::super::walls::public_cert_regexes("(/[^/]+)");
        assert!(rx.iter().all(|r| r.len() < 960), "{rx:?}");
    }

    #[test]
    fn a_hooks_path_in_the_project_and_secret_files() {
        let (d, _) = project("hooks_path");
        let Ok(st) = std::process::Command::new("/usr/bin/git").args(["init", "-q"]).current_dir(&d).status() else { return };
        if !st.success() {
            return;
        }
        std::process::Command::new("/usr/bin/git").args(["config", "core.hooksPath", "tools/hooks"]).current_dir(&d).status().unwrap();
        let p = Policy::new(&d.to_string_lossy(), &[]);
        let root = p.root.to_string_lossy().to_string();
        let edit = |f: &str| decide(Flavor::OpenCode, &req(Flavor::OpenCode, json!({"title": f, "kind": "edit", "rawInput": {"filepath": format!("{root}/{f}")}})), &p);
        let read = |f: &str| decide(Flavor::OpenCode, &req(Flavor::OpenCode, json!({"title": f, "kind": "read", "rawInput": {"filePath": format!("{root}/{f}")}})), &p);
        let dec = edit("tools/hooks/pre-commit");
        assert_eq!((dec.verdict, dec.class), (Verdict::Deny, Class::Protected), "{}", dec.line);
        assert!(dec.line.contains("core.hooksPath"), "{}", dec.line);
        for ok in ["tools/build.sh", "package.json", ".github/workflows/ci.yml", "build.rs", "Makefile"] {
            assert_eq!(edit(ok).verdict, Verdict::Allow, "{ok}");
        }
        for s in ["certs/server.pem", "config/credentials.json", "deploy/tls.key", "app/.env.local"] {
            assert_eq!(read(s).class, Class::Secret, "{s}");
        }
        assert_eq!(read(".env.example").verdict, Verdict::Allow);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// An Antigravity plan chat's policy refuses every edit; agy's lazy MCP form is allowed only for a server coool
    /// passed in (APP_SPEC "Ladder 3.11").
    #[test]
    fn read_only_chats_and_lazy_mcp_calls() {
        let d = std::env::temp_dir().join(format!("coool-policy-ro-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mut p = Policy::new(&d.to_string_lossy(), &["coool-run".to_string()]);
        let opts: Value = serde_json::from_str(r#"[{"optionId":"allow","name":"Allow","kind":"allow_once"},{"optionId":"deny","name":"Deny","kind":"reject_once"}]"#).unwrap();
        let req = |tc: Value| json!({"sessionId": "s", "toolCall": tc, "options": opts});
        let edit = json!({"toolCallId": "e", "name": "write_file", "kind": "edit", "title": "a", "rawInput": {"TargetFile": "src/a.rs", "Content": "x"}});
        assert_eq!(decide(Flavor::Antigravity, &req(edit.clone()), &p).verdict, Verdict::Allow);
        p.read_only = true;
        let dec = decide(Flavor::Antigravity, &req(edit), &p);
        assert_eq!((dec.verdict, dec.option_id.as_deref(), dec.line.as_str()), (Verdict::Deny, Some("deny"), "coool refused an edit to src/a.rs: this chat is read-only (plan)"));
        // Reads stay allowed in a read-only chat.
        let read = json!({"toolCallId": "r", "name": "view_file", "kind": "read", "title": "a", "rawInput": {"AbsolutePath": "src/a.rs"}});
        assert_eq!(decide(Flavor::Antigravity, &req(read), &p).verdict, Verdict::Allow);
        // call_mcp_tool: coool's `run` on coool-run, as an `other` call, in an Antigravity chat; nothing else.
        for (server, tool, kind, want) in [("coool-run", "run", "other", Verdict::Allow), ("github", "run", "other", Verdict::Deny), ("coool-run-x", "run", "other", Verdict::Deny), ("coool-run", "exec", "other", Verdict::Deny), ("coool-run", "run", "edit", Verdict::Deny), ("coool-run", "run", "execute", Verdict::Deny)] {
            let tc = json!({"toolCallId": "m", "name": "call_mcp_tool", "kind": kind, "title": "call_mcp_tool", "rawInput": {"ServerName": server, "ToolName": tool, "Arguments": {"command": "ls"}}});
            assert_eq!(decide(Flavor::Antigravity, &req(tc), &p).verdict, want, "{server} {tool} {kind}");
        }
        // Never for OpenCode, even shaped like agy's (OpenCode's released policy: APP_SPEC "Ladder 3.11").
        let oc_opts: Value = serde_json::from_str(OC_OPTS).unwrap();
        let tc = json!({"toolCallId": "m", "kind": "other", "title": "call_mcp_tool", "rawInput": {"ServerName": "coool-run", "ToolName": "run", "Arguments": {"command": "ls"}}});
        assert_eq!(decide(Flavor::OpenCode, &json!({"sessionId": "s", "toolCall": tc, "options": oc_opts}), &p).verdict, Verdict::Deny);
        let tc = json!({"name": "call_mcp_tool", "rawInput": {"serverName": "coool-run", "toolName": "run", "arguments": "{\"command\":\"ls\"}"}});
        assert_eq!(mcp_call(&tc), Some(("coool-run".to_string(), "run".to_string(), json!({"command": "ls"}))));
        assert_eq!(mcp_call(&json!({"name": "run_command", "rawInput": {"ServerName": "coool-run", "ToolName": "run"}})), None);
        assert_eq!(mcp_call(&json!({"name": "call_mcp_tool", "rawInput": {"ToolName": "run"}})), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The OpenCode corpus whose decisions are pinned to coool 0.10.1's (APP_SPEC "Ladder 3.11": Antigravity's chat
    /// work leaves OpenCode's released policy as it was). Lines with the project folder written as `<root>`.
    fn opencode_corpus_lines() -> Vec<String> {
        let (d, p) = project("pin");
        let root = p.root.to_string_lossy().to_string();
        let link = d.join("out-link");
        let _ = std::os::unix::fs::symlink("/etc", &link);
        let rows: Vec<Value> = vec![
            json!({"toolCallId": "p1", "title": "src/a.rs", "kind": "edit", "locations": [{"path": format!("{root}/src/a.rs")}], "rawInput": {"filepath": format!("{root}/src/a.rs"), "diff": "@@"}}),
            json!({"toolCallId": "p2", "title": "x", "kind": "edit", "rawInput": {"filepath": format!("{}/hosts", link.to_string_lossy())}}),
            json!({"toolCallId": "p3", "title": "/etc", "kind": "other", "locations": [{"path": "/etc/hosts"}], "rawInput": {"filepath": "/etc/hosts", "parentDir": "/etc"}}),
            json!({"toolCallId": "p4", "title": "ls .", "kind": "execute", "locations": [], "rawInput": {"command": "ls ."}}),
            json!({"toolCallId": "p5", "title": "AGENTS.md", "kind": "edit", "rawInput": {"filepath": format!("{root}/AGENTS.md")}}),
            json!({"toolCallId": "p6", "title": "x", "kind": "edit", "rawInput": {"filepath": ".agents/hooks.json"}}),
            json!({"toolCallId": "p7", "title": "x", "kind": "edit", "rawInput": {"filepath": "sub/.envrc"}}),
            json!({"toolCallId": "p8", "title": "edit", "kind": "edit", "rawInput": {}}),
            json!({"toolCallId": "p9", "title": "https://example.com", "kind": "fetch", "rawInput": {"url": "https://example.com"}}),
            json!({"toolCallId": "p10", "title": "coool-device_tap", "kind": "other", "rawInput": {"id": 3}}),
            json!({"toolCallId": "p11", "title": "coool-run_run", "kind": "other", "rawInput": {"command": "ls"}}),
            json!({"toolCallId": "p12", "title": "github_create_issue", "kind": "other", "rawInput": {}}),
            json!({"toolCallId": "p13", "title": "doom_loop", "kind": "other", "rawInput": {"tool": "read", "input": {"filePath": "a"}}}),
            json!({"toolCallId": "p14", "title": "src/a.rs", "kind": "read", "rawInput": {"filePath": format!("{root}/src/a.rs")}}),
            json!({"toolCallId": "p15", "title": ".env", "kind": "read", "rawInput": {"filePath": format!("{root}/.env")}}),
            json!({"toolCallId": "p16", "title": "task", "kind": "think", "rawInput": {}}),
            json!({"toolCallId": "p17", "title": "call_mcp_tool", "kind": "other", "rawInput": {"ServerName": "coool-device", "ToolName": "tap", "Arguments": {"id": 1}}}),
            json!({"toolCallId": "p18", "title": "call_mcp_tool", "kind": "other", "rawInput": {"ServerName": "coool-run", "ToolName": "run", "Arguments": {"command": "ls"}}}),
            json!({"toolCallId": "p19", "title": "call_mcp_tool", "kind": "edit", "rawInput": {"ServerName": "coool-device", "ToolName": "tap", "filepath": format!("{root}/src/b.rs")}}),
            json!({"toolCallId": "p20", "title": "write", "kind": "edit", "rawInput": {"filepath": format!("{root}/src/b.rs"), "diff": "+x"}}),
            json!({"toolCallId": "p21", "title": "x", "kind": "delete", "rawInput": {"filepath": format!("{root}/.git/config")}}),
            json!({"toolCallId": "p22", "title": "bash", "kind": "other", "rawInput": {"command": "rm -rf /"}}),
        ];
        let out = rows
            .into_iter()
            .map(|tc| {
                let id = tc["toolCallId"].as_str().unwrap().to_string();
                let dec = decide(Flavor::OpenCode, &req(Flavor::OpenCode, tc), &p);
                format!("{id} {:?} {:?} {:?} {}", dec.verdict, dec.class, dec.option_id, dec.line.replace(&root, "<root>"))
            })
            .collect();
        let _ = std::fs::remove_dir_all(&d);
        out
    }

    /// OpenCode's policy is coool 0.10.1's, line for line (its released decisions, captured from 0.10.1's code): the
    /// lazy MCP form, the read-only plan policy and the guard are Antigravity's only. (The one deliberate change since:
    /// `_agents`, Antigravity's second spelling of `.agents`, is a protected name for every chat.)
    #[test]
    fn opencode_policy_is_pinned_to_0_10_1() {
        let want = [
            r#"p1 Allow Edit Some("once") coool allowed an edit to src/a.rs"#,
            r#"p2 Deny Outside Some("reject") coool refused access outside the project: /private/etc/hosts"#,
            r#"p3 Deny Outside Some("reject") coool refused access outside the project: /private/etc/hosts, /private/etc"#,
            r#"p4 Deny Execute Some("reject") coool refused a command (`ls .`): Commands run through coool's `run` tool."#,
            r#"p5 Deny Protected Some("reject") coool refused an edit to AGENTS.md: the agents' instructions and settings"#,
            r#"p6 Deny Protected Some("reject") coool refused an edit to .agents/hooks.json: the agents' instructions and settings"#,
            r#"p7 Deny Protected Some("reject") coool refused an edit to sub/.envrc: direnv's settings"#,
            r#"p8 Deny Unknown Some("reject") coool refused an edit that names no file (edit)"#,
            r#"p9 Allow Fetch Some("once") coool allowed a fetch of https://example.com"#,
            r#"p10 Allow Mcp Some("once") coool allowed coool-device_tap (its own coool-device tool)"#,
            r#"p11 Deny Unknown Some("reject") coool refused coool-run_run: not something coool allows in this chat"#,
            r#"p12 Deny Unknown Some("reject") coool refused github_create_issue: not something coool allows in this chat"#,
            r#"p13 Allow DoomLoop Some("once") coool let OpenCode repeat read"#,
            r#"p14 Allow Read Some("once") coool allowed reading src/a.rs"#,
            r#"p15 Deny Secret Some("reject") coool refused reading .env: it may hold secrets"#,
            r#"p16 Deny Unknown Some("reject") coool refused task: not something coool allows in this chat"#,
            r#"p17 Deny Unknown Some("reject") coool refused call_mcp_tool: not something coool allows in this chat"#,
            r#"p18 Deny Unknown Some("reject") coool refused call_mcp_tool: not something coool allows in this chat"#,
            r#"p19 Allow Edit Some("once") coool allowed an edit to src/b.rs"#,
            r#"p20 Allow Edit Some("once") coool allowed an edit to src/b.rs"#,
            r#"p21 Deny Protected Some("reject") coool refused an edit to .git/config: git's internals or settings"#,
            r#"p22 Deny Execute Some("reject") coool refused a command (`rm -rf /`): Commands run through coool's `run` tool."#,
        ];
        assert_eq!(opencode_corpus_lines(), want);
    }
}
