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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub program: &'static str,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// OpenCode's permissions for a coool chat: its own shell and anything outside the folder are refused by OpenCode
/// itself (coool's policy refuses them too, should it ask); edits ask (coool's policy answers); fetches are allowed;
/// the `question` tool is off (OpenCode's ACP server has no way to put it to the person, so it would hang the turn).
/// Set on the agents as well, since an agent's own `permission` wins over the top-level one.
pub fn opencode_config() -> Value {
    let perms = json!({
        "bash": "deny",
        "external_directory": "deny",
        "edit": "ask",
        "webfetch": "allow",
        "question": "deny",
        "doom_loop": "ask"
    });
    json!({
        "$schema": "https://opencode.ai/config.json",
        "permission": perms,
        "agent": {
            "build": {"permission": perms},
            // Plan keeps its own edit rule (edits denied except its plan files).
            "plan": {"permission": {"bash": "deny", "external_directory": "deny", "question": "deny", "webfetch": "allow"}}
        }
    })
}

/// A random secret for OpenCode's internal server.
pub fn password() -> String {
    format!("{}{}", super::super::uuid_v4(), super::super::uuid_v4()).replace('-', "")
}

/// A free local port for OpenCode's internal server (0 when none could be found: OpenCode then picks one).
pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map(|a| a.port()).unwrap_or(0)
}

/// The program, arguments and environment of `flavor`'s ACP server for a chat in `cwd`. `port` and `password` are
/// OpenCode's (see [`free_port`], [`password`]); Antigravity ignores them.
pub fn launch(flavor: Flavor, cwd: &str, port: u16, password: &str) -> Launch {
    match flavor {
        Flavor::OpenCode => Launch {
            program: "opencode",
            args: vec!["acp".into(), "--cwd".into(), cwd.into(), "--port".into(), port.to_string()],
            env: vec![("OPENCODE_SERVER_PASSWORD".into(), password.into()), ("OPENCODE_CONFIG_CONTENT".into(), opencode_config().to_string())],
        },
        Flavor::Antigravity => Launch { program: "agy", args: vec!["acp".into()], env: Vec::new() },
    }
}

/// The command that runs `l` inside coool's wall (program, arguments), or why there is none. An ACP chat never runs
/// its CLI bare: OpenCode has no sandbox and agy's covers only its shell commands (APP_SPEC "Ladder 3.3").
///
/// None yet: the lane wall (app/src-tauri/src/lanewall.rs) runs one-shot lanes only. For an ACP chat it needs:
/// - an `acp` argument shape per tool: `opencode acp --cwd <the wall's folder> --port <n>` and `agy acp` (no other
///   flag; `--dangerously-skip-permissions`, `--sandbox`, `--add-dir`, `--agent` refused);
/// - stdin from the caller (a pipe: the protocol's requests), where lanes get `/dev/null`;
/// - `OPENCODE_SERVER_PASSWORD` and `OPENCODE_CONFIG_CONTENT` passed by name (the env allowlist drops them; the first
///   must not ride on the command line), and agy's no-commands rule (the lane wall's `AGY_SETTINGS`)
///   given the way `agy acp` reads settings;
/// - the coool executable as the program (a path, not a `&'static str`), which `core` gets from the app.
pub fn walled(provider: Provider, _launch: &Launch) -> Result<(&'static str, Vec<String>), Unsupported> {
    Err(Unsupported { provider, what: "starting inside coool's wall" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_bare_acp_launch() {
        for (f, p) in [(Flavor::OpenCode, Provider::OpenCode), (Flavor::Antigravity, Provider::Antigravity)] {
            let e = walled(p, &launch(f, "/tmp", 0, "pw")).unwrap_err();
            assert_eq!(e, Unsupported { provider: p, what: "starting inside coool's wall" });
        }
    }

    #[test]
    fn opencode_launch() {
        let l = launch(Flavor::OpenCode, "/tmp/p q", 4123, "pw");
        assert_eq!(l.program, "opencode");
        assert_eq!(l.args, ["acp", "--cwd", "/tmp/p q", "--port", "4123"]);
        assert_eq!(l.env[0], ("OPENCODE_SERVER_PASSWORD".to_string(), "pw".to_string()));
        let (k, v) = &l.env[1];
        assert_eq!(k, "OPENCODE_CONFIG_CONTENT");
        let c: Value = serde_json::from_str(v).unwrap();
        for p in [&c["permission"], &c["agent"]["build"]["permission"]] {
            assert_eq!((p["bash"].as_str(), p["external_directory"].as_str(), p["edit"].as_str(), p["question"].as_str()), (Some("deny"), Some("deny"), Some("ask"), Some("deny")));
        }
        assert_eq!(c["agent"]["plan"]["permission"]["bash"], "deny");
        assert!(c["agent"]["plan"]["permission"].get("edit").is_none(), "plan keeps its own edit rule");
        // The password never rides on the command line.
        assert!(!l.args.iter().any(|a| a.contains("pw")));
    }

    #[test]
    fn agy_launch() {
        let l = launch(Flavor::Antigravity, "/tmp/p", 1, "pw");
        assert_eq!((l.program, l.args.clone(), l.env.is_empty()), ("agy", vec!["acp".to_string()], true));
        assert!(!l.args.iter().any(|a| a.starts_with("--dangerously")));
    }

    #[test]
    fn secrets_and_ports() {
        let (a, b) = (password(), password());
        assert!(a.len() >= 32 && a != b && a.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(free_port() > 0);
    }
}
