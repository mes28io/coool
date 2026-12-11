// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Claude Platform: a chat's CLI runs coool's executable as its `apiKeyHelper` to get the chat's API key (printed
    // on stdout, read from the Keychain); nothing else starts.
    if std::env::args().nth(1).as_deref() == Some(coool_app_lib::API_KEY_HELPER_FLAG) {
        std::process::exit(coool_app_lib::api_key_helper(std::env::args().nth(2).as_deref()));
    }
    // A chat's CLI runs coool's executable as its `coool-device` MCP server: relay to the app and never start the UI.
    if std::env::args().nth(1).as_deref() == Some(coool_app_lib::DEVICE_MCP_FLAG) {
        std::process::exit(coool_app_lib::device_mcp_proxy());
    }
    if std::env::args().nth(1).as_deref() == Some(coool_app_lib::LADDER_MCP_FLAG) {
        std::process::exit(coool_app_lib::ladder_mcp_proxy());
    }
    // A Ladder lane inside coool's wall (OpenCode): sandbox-exec with coool's profile, never the UI.
    if std::env::args().nth(1).as_deref() == Some(coool_app_lib::LANE_WALL_FLAG) {
        let rest: Vec<String> = std::env::args().skip(2).collect();
        std::process::exit(coool_app_lib::lane_wall(&rest));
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
