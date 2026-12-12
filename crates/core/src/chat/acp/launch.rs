//! How an ACP chat's CLI is started: program, arguments and environment for each flavor (nothing runs here).
//!
//! - OpenCode 1.17 (`opencode acp --help`): `--cwd <dir>` (the working directory), `--port <n>` (its internal HTTP
//!   server, 0 = any), `--hostname` (127.0.0.1 by default), `--pure`, `--print-logs`, `--log-level`, `--mdns`, `--cors`.
//!   No model or agent flags: both are set over ACP (`session/set_model`, `session/set_mode`). The internal server is
//!   guarded by `OPENCODE_SERVER_PASSWORD`; `OPENCODE_CONFIG_CONTENT` (inline config, merged over the person's own)
//!   carries the permissions ([`opencode_config`]).
//! - Antigravity 1.5.29 (`agy acp --help`): `--add-dir`, `--agent`, `--sandbox`, `--process-per-session`, logging and
//!   telemetry flags, `--dangerously-skip-permissions` (never used). `agy acp` takes no `--model` or `--mode` (it prints
//!   its usage and exits for either): both are set over ACP after `session/new` (`session/set_model` with an id of
//!   `models.availableModels`, `session/set_mode` with `default | accept-edits | plan`; never `auto`).

use super::Flavor;
use crate::model::{Provider, Unsupported};
use serde_json::{Value, json};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub program: &'static str,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// OpenCode's permissions for a coool chat. Its own shell and anything outside the folder are refused by OpenCode
/// itself (coool's policy refuses them too, should it ask, and the wall holds whatever happens); fetches are allowed;
/// the `question` tool is off (OpenCode's ACP server has no way to put it to the person, so it would hang the turn).
/// Edits: a read-only chat (plan, phase 1) denies them; a build chat (`build`, phase 2) makes OpenCode *ask*, so every
/// edit reaches coool's policy ([`super::policy::decide`]: inside the project and not protected, allowed; else
/// refused), never the person. Set on the agents as well, since an agent's own `permission` wins over the top-level
/// one (plan's own rule would allow its plan files). The wall sets it ([`opencode_chat_config`], from its own mode),
/// whatever the caller passed.
pub fn opencode_config(build: bool) -> Value {
    let perms = json!({
        "bash": "deny",
        "external_directory": "deny",
        "edit": if build { "ask" } else { "deny" },
        "webfetch": "allow",
        "question": "deny",
        "doom_loop": "ask"
    });
    json!({
        "$schema": "https://opencode.ai/config.json",
        "permission": perms,
        "agent": {
            "build": {"permission": perms},
            "plan": {"permission": perms}
        }
    })
}

/// [`opencode_config`] as the text of `OPENCODE_CONFIG_CONTENT` (what the lane wall gives an OpenCode chat:
/// `build` when the wall runs it `workspace-write`).
pub fn opencode_chat_config(build: bool) -> String {
    opencode_config(build).to_string()
}

/// A random secret for OpenCode's internal server (64 hex digits from the OS's random source; an error when that
/// fails: the chat doesn't start, [`super::walls::secret`]).
pub fn password() -> std::io::Result<String> {
    super::walls::secret()
}

/// The program, arguments and environment of `flavor`'s ACP server for a chat in `cwd`. `port` and `password` are
/// OpenCode's (one of coool's chat ports, [`super::walls::claim_port`], and [`password`]); Antigravity ignores them and
/// `build` (its wall's mode is the whole difference). `build`: an OpenCode chat that edits.
pub fn launch(flavor: Flavor, cwd: &str, port: u16, password: &str, build: bool) -> Launch {
    match flavor {
        Flavor::OpenCode => Launch {
            program: "opencode",
            args: vec!["acp".into(), "--cwd".into(), cwd.into(), "--port".into(), port.to_string()],
            env: vec![("OPENCODE_SERVER_PASSWORD".into(), password.into()), ("OPENCODE_CONFIG_CONTENT".into(), opencode_config(build).to_string())],
        },
        Flavor::Antigravity => Launch { program: "agy", args: vec!["acp".into()], env: Vec::new() },
    }
}

/// The command that runs `l` inside coool's wall (program, arguments), or why there is none. An ACP chat never runs
/// its CLI bare: OpenCode has no sandbox and agy's covers only its shell commands (APP_SPEC "Ladder 3.3").
///
/// OpenCode: `<coool> --coool-lane-wall <read-only|workspace-write> <dir> -- opencode acp --cwd <dir> --port <n>`,
/// `<dir>` the folder, canonical; `workspace-write` only for a build chat (`write`, phase 2), read-only otherwise. `exe` is coool's own executable, which the app gives core (`chat::set_wall_program`); without
/// it nothing starts. The wall (app/src-tauri/src/lanewall.rs, `opencode_acp_args`) takes exactly this form and runs it
/// with the project read-only (or, `workspace-write`, writable but for its protected names), stdin the caller's pipe, listening on 127.0.0.1:<n> only, the server password passed
/// by name in the environment ([`launch`]) and the permission config set by the wall itself ([`opencode_chat_config`]).
///
/// Antigravity (APP_SPEC "Ladder 3.11"): `<coool> --coool-lane-wall <read-only|workspace-write> <dir> -- agy acp`,
/// exactly (`agy acp` takes its folder from `session/new`'s `cwd` and talks over stdio only), then its own state
/// folder ([`with_agy_state`], APP_SPEC "Ladder 3.14"). The wall (`agy_acp_args`) runs it with no program but agy
/// itself startable, so its own shell, hooks and MCP servers can't start anything; no port at all.
/// An Antigravity build chat's wall arguments with its `run` server's port (`--agy-run-port <n>` before `--`): the one
/// chat port the wall lets agy connect to (APP_SPEC "Ladder 3.11"); every other chat port is closed to it.
pub fn with_run_port(mut args: Vec<String>, port: u16) -> Vec<String> {
    if let Some(i) = args.iter().position(|a| a == "--") {
        args.splice(i..i, ["--agy-run-port".to_string(), port.to_string()]);
    }
    args
}

/// An Antigravity chat's wall arguments with its own state folder (`--gemini-dir <root>/.gemini` after `agy acp`;
/// `root` coool's [`crate::agyhome::chat_root`], the only one the wall takes; the wall also makes it agy's `HOME`).
pub fn with_agy_state(mut args: Vec<String>, root: &Path) -> Vec<String> {
    args.extend([crate::agyhome::STATE_FLAG.to_string(), crate::agyhome::gemini_dir(root).to_string_lossy().into_owned()]);
    args
}

pub fn walled(provider: Provider, l: &Launch, cwd: &str, exe: Option<&Path>, write: bool) -> Result<(String, Vec<String>), Unsupported> {
    let no = Err(Unsupported { provider, what: "starting inside coool's wall" });
    let Some(exe) = exe else { return no };
    let ok = match provider {
        Provider::OpenCode => l.program == "opencode" && l.args.first().map(String::as_str) == Some("acp"),
        Provider::Antigravity => l.program == "agy" && l.args == ["acp"] && l.env.is_empty(),
        _ => false,
    };
    if !ok {
        return no;
    }
    let mode = if write { "workspace-write" } else { "read-only" };
    let mut args = vec![crate::lanes::WALL_FLAG.to_string(), mode.into(), cwd.to_string(), "--".into(), l.program.to_string()];
    args.extend(l.args.iter().cloned());
    Ok((exe.to_string_lossy().into_owned(), args))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_bare_acp_launch() {
        let no = |p| Unsupported { provider: p, what: "starting inside coool's wall" };
        // Without coool's executable nothing starts.
        for (f, p) in [(Flavor::OpenCode, Provider::OpenCode), (Flavor::Antigravity, Provider::Antigravity)] {
            assert_eq!(walled(p, &launch(f, "/tmp", 0, "pw", false), "/tmp", None, false).unwrap_err(), no(p));
        }
        let exe = Path::new("/Applications/coool.app/Contents/MacOS/coool");
        // Antigravity (APP_SPEC "Ladder 3.11"): exactly `agy acp` behind the wall, read-only for plan, workspace-write
        // for build; no flag, no environment, never a bypass.
        for (write, mode) in [(false, "read-only"), (true, "workspace-write")] {
            let (prog, args) = walled(Provider::Antigravity, &launch(Flavor::Antigravity, "/private/tmp/p q", 0, "pw", write), "/private/tmp/p q", Some(exe), write).unwrap();
            assert_eq!(prog, exe.to_string_lossy());
            assert_eq!(args, ["--coool-lane-wall", mode, "/private/tmp/p q", "--", "agy", "acp"]);
            // Then its own state folder (APP_SPEC "Ladder 3.14"), after `acp`; the run port goes before `--`.
            let root = Path::new("/Users/dev/Library/Application Support/coool/agy/chats/0123456789abcdef0123456789abcdef");
            let a = with_run_port(with_agy_state(args, root), 61750);
            assert_eq!(a, ["--coool-lane-wall", mode, "/private/tmp/p q", "--agy-run-port", "61750", "--", "agy", "acp", "--gemini-dir", "/Users/dev/Library/Application Support/coool/agy/chats/0123456789abcdef0123456789abcdef/.gemini"]);
        }
        for odd in [
            Launch { program: "agy", args: vec!["acp".into(), "--dangerously-skip-permissions".into()], env: Vec::new() },
            Launch { program: "agy", args: vec!["-p".into(), "x".into()], env: Vec::new() },
            Launch { program: "agy", args: vec!["acp".into()], env: vec![("X".into(), "y".into())] },
            Launch { program: "opencode", args: vec!["acp".into()], env: Vec::new() },
        ] {
            assert_eq!(walled(Provider::Antigravity, &odd, "/tmp", Some(exe), false).unwrap_err(), no(Provider::Antigravity), "{odd:?}");
        }
        // Each provider only its own program.
        assert!(walled(Provider::OpenCode, &launch(Flavor::Antigravity, "/tmp", 0, "pw", false), "/tmp", Some(exe), false).is_err());
        assert!(walled(Provider::Claude, &launch(Flavor::OpenCode, "/tmp", 1, "pw", false), "/tmp", Some(exe), false).is_err());
        // OpenCode: coool's wrapper, read-only, the exact ACP form; the password rides in the environment only.
        let l = launch(Flavor::OpenCode, "/private/tmp/p q", 4123, "pw", false);
        let (prog, args) = walled(Provider::OpenCode, &l, "/private/tmp/p q", Some(exe), false).unwrap();
        assert_eq!(prog, exe.to_string_lossy());
        assert_eq!(args, ["--coool-lane-wall", "read-only", "/private/tmp/p q", "--", "opencode", "acp", "--cwd", "/private/tmp/p q", "--port", "4123"]);
        assert!(!args.iter().any(|a| a.contains("pw") || a.contains("auto") || a.contains("dangerously") || a == "workspace-write"));
        // A build chat (phase 2): workspace-write, the same exact form; never a bypass flag.
        let l = launch(Flavor::OpenCode, "/private/tmp/p q", 4123, "pw", true);
        let (_, args) = walled(Provider::OpenCode, &l, "/private/tmp/p q", Some(exe), true).unwrap();
        assert_eq!(args, ["--coool-lane-wall", "workspace-write", "/private/tmp/p q", "--", "opencode", "acp", "--cwd", "/private/tmp/p q", "--port", "4123"]);
        assert!(!args.iter().any(|a| a.contains("pw") || a.contains("auto") || a.contains("dangerously") || a.contains("yolo")));
        // Anything but `opencode acp` is never wrapped as a chat.
        let odd = Launch { program: "opencode", args: vec!["run".into()], env: Vec::new() };
        assert_eq!(walled(Provider::OpenCode, &odd, "/tmp", Some(exe), true).unwrap_err(), no(Provider::OpenCode));
    }

    #[test]
    fn opencode_launch() {
        let l = launch(Flavor::OpenCode, "/tmp/p q", 4123, "pw", false);
        assert_eq!(l.program, "opencode");
        assert_eq!(l.args, ["acp", "--cwd", "/tmp/p q", "--port", "4123"]);
        assert_eq!(l.env[0], ("OPENCODE_SERVER_PASSWORD".to_string(), "pw".to_string()));
        let (k, v) = &l.env[1];
        assert_eq!(k, "OPENCODE_CONFIG_CONTENT");
        let c: Value = serde_json::from_str(v).unwrap();
        // Phase 1: read-only everywhere (plan's own rule would allow its plan files).
        for p in [&c["permission"], &c["agent"]["build"]["permission"], &c["agent"]["plan"]["permission"]] {
            assert_eq!((p["bash"].as_str(), p["external_directory"].as_str(), p["edit"].as_str(), p["question"].as_str(), p["webfetch"].as_str()), (Some("deny"), Some("deny"), Some("deny"), Some("deny"), Some("allow")));
        }
        assert_eq!(opencode_chat_config(false), *v);
        // Build (phase 2): edits are asked (so coool's policy answers each one), the rest as before; nothing allowed
        // but fetches.
        let b: Value = serde_json::from_str(&opencode_chat_config(true)).unwrap();
        for p in [&b["permission"], &b["agent"]["build"]["permission"], &b["agent"]["plan"]["permission"]] {
            assert_eq!((p["bash"].as_str(), p["external_directory"].as_str(), p["edit"].as_str(), p["question"].as_str(), p["webfetch"].as_str()), (Some("deny"), Some("deny"), Some("ask"), Some("deny"), Some("allow")));
            let allowed: Vec<&String> = p.as_object().unwrap().iter().filter(|(_, v)| *v == "allow").map(|(k, _)| k).collect();
            assert_eq!(allowed, ["webfetch"]);
        }
        // The password never rides on the command line.
        assert!(!l.args.iter().any(|a| a.contains("pw")));
    }

    #[test]
    fn agy_launch() {
        let l = launch(Flavor::Antigravity, "/tmp/p", 1, "pw", false);
        assert_eq!((l.program, l.args.clone(), l.env.is_empty()), ("agy", vec!["acp".to_string()], true));
        assert!(!l.args.iter().any(|a| a.starts_with("--dangerously")));
    }

    #[test]
    fn secrets_and_ports() {
        let (a, b) = (password().unwrap(), password().unwrap());
        assert!(a.len() >= 32 && a != b && a.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
