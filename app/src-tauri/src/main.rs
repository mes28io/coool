// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // coool's file helper for judged commands (CHAT_SPEC "Harmless file commands"): checks and does one cp, mv, mkdir
    // or touch inside a project, never the UI; reads nothing from its environment.
    if std::env::args_os().nth(1).is_some_and(|a| a == coool_core::safefs::FLAG) {
        let rest: Option<Vec<String>> = std::env::args_os().skip(2).map(|a| a.into_string().ok()).collect();
        std::process::exit(match rest {
            Some(r) => coool_core::safefs::main(&r),
            None => {
                eprintln!("coool refused this file command: a path that isn't text. Ask the person if it is still needed.");
                2
            }
        });
    }
    // The judge's commands that write call this executable (the app and the chat host alike).
    if let Ok(exe) = std::env::current_exe().and_then(|e| e.canonicalize()) {
        coool_core::chat::judge::set_executor(exe);
    }
    // Claude Platform: a chat's CLI runs coool's executable as its `apiKeyHelper` to get the chat's API key (printed
    // on stdout, read from the Keychain); nothing else starts.
    if std::env::args().nth(1).as_deref() == Some(coool_app_lib::API_KEY_HELPER_FLAG) {
        std::process::exit(coool_app_lib::api_key_helper(std::env::args().nth(2).as_deref()));
    }
    // A chat's CLI runs coool's executable as its `coool-device` MCP server: relay to the app and never start the UI.
    if std::env::args().nth(1).as_deref() == Some(coool_app_lib::DEVICE_MCP_FLAG) {
        std::process::exit(coool_app_lib::device_mcp_proxy());
    }
    // A frame of a movie an agent showed, for a paired phone: decoded here, so it can be stopped.
    if std::env::args().nth(1).as_deref() == Some(coool_app_lib::MOVIE_STILL_FLAG) {
        let rest: Vec<String> = std::env::args().skip(2).collect();
        std::process::exit(coool_app_lib::movie_still(&rest));
    }
    if std::env::args().nth(1).as_deref() == Some(coool_app_lib::LADDER_MCP_FLAG) {
        std::process::exit(coool_app_lib::ladder_mcp_proxy());
    }
    // A Ladder lane inside coool's wall (OpenCode): sandbox-exec with coool's profile, never the UI.
    if std::env::args().nth(1).as_deref() == Some(coool_app_lib::LANE_WALL_FLAG) {
        let rest: Vec<String> = std::env::args().skip(2).collect();
        std::process::exit(coool_app_lib::lane_wall(&rest));
    }
    // The person's "Sign in to Antigravity for coool" (in the terminal coool opened): agy's sign-in in its own wall.
    if std::env::args().nth(1).as_deref() == Some(coool_app_lib::AGY_LOGIN_FLAG) && std::env::args().count() == 2 {
        std::process::exit(coool_app_lib::agy_login());
    }
    if std::env::args().nth(1).as_deref() == Some(coool_app_lib::COMMAND_WALL_FLAG) {
        let rest: Vec<String> = std::env::args().skip(2).collect();
        std::process::exit(coool_app_lib::command_wall(&rest));
    }
    // A chat's `davids` MCP server (its 3D panel's tools): relay to the app.
    if std::env::args().nth(1).as_deref() == Some(coool_app_lib::DAVIDS_MCP_FLAG) {
        std::process::exit(coool_app_lib::davids_mcp_proxy());
    }
    // The chat host: owns chats' CLIs so they keep running when the app quits (started by the app, detached).
    if std::env::args().nth(1).as_deref() == Some(coool_app_lib::CHAT_HOST_FLAG) {
        let dir = std::env::args().nth(2).expect("usage: coool --coool-chat-host <dir>");
        let version = std::env::args().nth(3);
        // Started by launchd: the app's environment comes over a private socket.
        let sock = std::env::args().nth(4);
        if let Some(Err(e)) = sock.map(|s| {
            // SAFETY: nothing above started a thread.
            unsafe { coool_core::chat::host::job::take_env(std::path::Path::new(&s)) }
        }) {
            eprintln!("coool chat host: not started: {e:#}");
            std::process::exit(1);
        }
        std::process::exit(coool_app_lib::chat_host(std::path::Path::new(&dir), version.as_deref()));
    }
    if std::env::args().nth(1).as_deref() == Some("--coool-device-serve") {
        let dir = std::env::args().nth(2).expect("usage: coool --coool-device-serve <dir>");
        std::process::exit(coool_app_lib::device_serve_headless(std::path::Path::new(&dir)));
    }
    // The device pilot's decision log, summarised for a future fine-tune's eval (device/pilot/dataset.rs).
    if std::env::args().nth(1).as_deref() == Some("--coool-pilot-eval") {
        let file = std::env::args().nth(2).expect("usage: coool --coool-pilot-eval <file.decisions.jsonl>");
        println!("{}", coool_app_lib::pilot_eval_report(std::path::Path::new(&file)));
        return;
    }
    // The in-app update's steps without the UI, for the end-to-end test (debug builds only; update.rs).
    #[cfg(debug_assertions)]
    if std::env::args().nth(1).as_deref() == Some("--coool-update-selftest") {
        let rest: Vec<String> = std::env::args().skip(2).collect();
        std::process::exit(coool_app_lib::update_selftest(&rest));
    }
    coool_app_lib::run()
}
