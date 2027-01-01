//! The app's side of the chat host (APP_SPEC "Chats that outlive the app"; the host itself is
//! `coool_core::chat::host`): finding the hosts in coool's folder at launch, taking in their chats, starting one when
//! a chat needs it, draining a host of another version, and what a quit stops.
//!
//! "Keep chats running when coool quits" (Settings > General, on by default) decides whether new chats start in the
//! host. Hosted chats from an earlier run are always taken in, whatever the setting says.

use crate::{ChatStream, Core};
use coool_core::chat::host::{self, Client, PROTOCOL};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager};

/// The hosts this app is connected to (the current one first): kept so a draining host's chats stay reachable.
#[derive(Default)]
pub struct Hosts {
    dir: Mutex<Option<PathBuf>>,
    clients: Mutex<Vec<Arc<Client>>>,
    /// Held while a host is being started (one at a time).
    starting: Mutex<()>,
    /// When the last start failed.
    failed_at: Mutex<Option<std::time::Instant>>,
    /// The person was told once that a chat runs inside coool because the host couldn't start.
    told: std::sync::atomic::AtomicBool,
    /// Chats in the middle of a turn when they were taken in at launch.
    working: Mutex<Vec<cut::Cut>>,
    /// At launch: every host was asked for its chats.
    all_in: std::sync::atomic::AtomicBool,
}

/// Whether the chats that outlived the last run have been taken in (each host answered, or there was none).
pub fn all_in(core: &Core) -> bool {
    core.hosts.all_in.load(Ordering::SeqCst)
}

fn version(app: &AppHandle) -> String {
    app.package_info().version.to_string()
}

/// The host folder: `<app local data>/chat-host`, or in a debug build `COOOL_CHAT_HOST_DIR` under `/tmp/coool-host-…`.
/// A self-test uses a host only with that set, so it never finds the person's host (or they its).
fn host_dir(app: &AppHandle, core: &Core) -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(d) = std::env::var_os("COOOL_CHAT_HOST_DIR").map(PathBuf::from) {
        if host::test_dir_ok(&d) {
            return Some(d);
        }
        eprintln!("coool: COOOL_CHAT_HOST_DIR must be under /tmp/coool-host-…; the chat host is off");
        return None;
    }
    if core.selftest.is_some() {
        return None;
    }
    app.path().app_local_data_dir().ok().map(|d| d.join("chat-host"))
}

/// At launch: connects to every host in coool's folder and takes in their chats. A host of this version becomes the
/// one new chats start in (with the setting on); one of another version is told to drain (it ends with its last
/// chat). A host of a protocol this app doesn't speak is left alone.
///
/// It talks to the hosts on a thread of its own (a host that doesn't answer must never hold the window at launch);
/// a chat started meanwhile waits for it (`starting`), bounded by the hosts' own timeouts.
pub fn init(app: &AppHandle, core: &Arc<Core>) {
    let Some(dir) = host_dir(app, core) else {
        core.hosts.all_in.store(true, Ordering::SeqCst);
        return;
    };
    *core.hosts.dir.lock().unwrap() = Some(dir.clone());
    let (app, core) = (app.clone(), core.clone());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _one = core.hosts.starting.lock().unwrap_or_else(|e| e.into_inner());
        let _ = tx.send(());
        take_in(&app, &core, &dir);
        core.hosts.all_in.store(true, Ordering::SeqCst);
    });
    // Holding `starting` before setup goes on, so no chat can start a second host meanwhile.
    let _ = rx.recv_timeout(std::time::Duration::from_secs(2));
}

fn take_in(app: &AppHandle, core: &Core, dir: &std::path::Path) {
    let dir = dir.to_path_buf();
    let mine = version(app);
    let mut current = None;
    let mut taken = Vec::new();
    for hf in host::hosts(&dir) {
        if hf.protocol != PROTOCOL {
            eprintln!("coool: chat host {} speaks protocol {}, this app {PROTOCOL}: left alone", hf.pid, hf.protocol);
            continue;
        }
        let c = match Client::open(&dir, &hf, &format!("coool {mine}")) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("coool: chat host {} not reachable: {e:#}", hf.pid);
                continue;
            }
        };
        taken.extend(adopt(app, core, &c));
        if hf.version != mine || c.hello.draining {
            let _ = c.drain();
        } else if current.is_none() {
            current = Some(c.clone());
        }
        core.hosts.clients.lock().unwrap().push(c);
    }
    *core.hosts.working.lock().unwrap() = cut::now_working(core);
    link_helpers(core, &app.state::<Arc<crate::device::Devices>>(), &taken);
    // The host of this version watches the app and reopens it after an unclean end (life.rs).
    if let (Some(c), Some(l)) = (&current, crate::life::get()) {
        l.watch_with(c);
    }
    if core.keep_chats.load(Ordering::Relaxed) {
        core.hub.lock().unwrap().set_host(current);
    }
}

/// Links the helpers among the chats taken in to their leads: chats may have other ids now, and a lead may live in
/// another host than its helper. By the lead's session as remembered before the relaunch, else (closed before both had
/// one) by the id it had then. One whose lead isn't open any more never falls to the chat that has the lead's old id.
fn link_helpers(core: &Core, devices: &crate::device::Devices, taken: &[Taken]) {
    for (id, _) in taken {
        let Some(told) = core.ladder.helper_row(*id).map(|h| h.parent) else { continue };
        let lead = {
            let hub = core.hub.lock().unwrap();
            hub.helper_parent(*id).or_else(|| if hub.helper_noted(*id) { None } else { had_id(taken, told, *id) })
        };
        devices.mcp.helper_of(*id, lead);
        core.ladder.led_by(*id, lead);
    }
}

/// A chat taken in: its id now, and the one it had in the app that started it.
type Taken = (usize, Option<usize>);

/// The one chat other than `not` that had id `old` before; None when none or several did.
fn had_id(taken: &[Taken], old: usize, not: usize) -> Option<usize> {
    let mut all = taken.iter().filter(|(id, was)| *was == Some(old) && *id != not);
    all.next().filter(|_| all.next().is_none()).map(|(id, _)| *id)
}

/// Takes in a host's chats this app doesn't hold yet: the pump, notifications (quiet for what already happened), the
/// device and Ladder tokens their MCP proxies still hold, and Ladder's helper records.
fn adopt(app: &AppHandle, core: &Core, c: &Arc<Client>) -> Vec<Taken> {
    // The host's round trips run with the hub let go.
    let taken = match coool_core::hub::Hub::adopt_in(&core.hub, c) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("coool: chat host {}: {e:#}", c.hello.pid);
            return Vec::new();
        }
    };
    if taken.is_empty() {
        return Vec::new();
    }
    let devices = app.state::<Arc<crate::device::Devices>>();
    for (id, e) in &taken {
        let handle = core.hub.lock().unwrap().chat(*id).map(|x| x.handle());
        let Some(handle) = handle else { continue };
        // (Whose helper it is: [`link_helpers`], once every host's chats are in.)
        devices.mcp.helper_of(*id, None);
        devices.mcp.adopt(*id, coool_core::ladder::devices_of(e.opts.ladder.as_ref(), *id), &e.mcp, &e.opts.cwd, e.opts.provider);
        core.ladder.adopt(*id, &e.opts, &e.mcp, &e.meta, e.started_ms);
        if let Some(v) = app.try_state::<Arc<crate::view3d::Engines>>() {
            v.mcp.adopt(*id, &e.mcp, &e.opts.cwd);
            if e.mcp.iter().any(|m| m.name == crate::view3d::mcp::SERVER_NAME) {
                crate::view3d::mcp::ensure(v.inner());
            }
        }
        core.chats.lock().unwrap().insert(*id, ChatStream { handle, seq: 0, exit_sent: false, title: crate::chat_title(e.opts.provider, &e.opts.cwd), key: None, ask: None, quiet_until: e.last_seq });
    }
    core.pump_waker.kick();
    core.kick();
    taken.into_iter().map(|(id, e)| (id, e.meta["app_id"].as_u64().map(|i| i as usize))).collect()
}

/// Before a chat starts with the setting on: the host new chats go to, started when there is none (or it is gone).
/// None (the chat starts inside coool): the setting is off, there is no host folder, or the host can't start.
/// `Err`: the setting is on but no host could be reached or started; the chat starts inside coool, and the error is
/// what it says about that (only the first time in a launch: later ones start inside coool quietly, and the host is
/// tried again after a minute).
pub fn ensure(app: &AppHandle, core: &Core) -> Result<Option<Arc<Client>>, String> {
    if !core.keep_chats.load(Ordering::Relaxed) {
        core.hub.lock().unwrap().set_host(None);
        return Ok(None);
    }
    if let Some(h) = core.hub.lock().unwrap().host().filter(|h| h.is_alive()) {
        return Ok(Some(h));
    }
    let Some(dir) = core.hosts.dir.lock().unwrap().clone() else { return Ok(None) };
    // One start at a time; after a failure, chats start inside coool for a minute before the host is tried again.
    let _one = core.hosts.starting.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(h) = core.hub.lock().unwrap().host().filter(|h| h.is_alive()) {
        return Ok(Some(h));
    }
    if core.hosts.failed_at.lock().unwrap().is_some_and(|t| t.elapsed() < RETRY_AFTER) {
        return Ok(None);
    }
    let started = std::env::current_exe()
        .map_err(anyhow::Error::from)
        .and_then(|exe| host::spawn_host(&exe, &dir, &version(app)))
        .and_then(|hf| Client::open(&dir, &hf, &format!("coool {}", version(app))));
    match started {
        Ok(c) => {
            *core.hosts.failed_at.lock().unwrap() = None;
            core.hosts.clients.lock().unwrap().insert(0, c.clone());
            if let Some(l) = crate::life::get() {
                l.watch_with(&c);
            }
            core.hub.lock().unwrap().set_host(Some(c.clone()));
            Ok(Some(c))
        }
        Err(e) => {
            eprintln!("coool: chat host not started: {e:#}");
            *core.hosts.failed_at.lock().unwrap() = Some(std::time::Instant::now());
            if core.hosts.told.swap(true, Ordering::SeqCst) {
                return Ok(None);
            }
            Err(format!("coool's chat host couldn't start ({e:#}), so this chat runs inside coool and stops if coool quits. Chats started later try the host again."))
        }
    }
}

/// After a failed host start, chats start inside coool this long before the host is tried again.
const RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(60);

/// The setting changed: off, new chats start inside coool (hosted ones keep running until they end or coool quits);
/// on, the next chat starts in a host.
pub fn set_keep(core: &Core, on: bool) {
    core.keep_chats.store(on, Ordering::Relaxed);
    if !on {
        core.hub.lock().unwrap().set_host(None);
    }
}

/// What a quit stops: with the setting on, only what runs inside coool (terminal sessions, chats started while it
/// was off); off, everything, hosted chats too (as before).
/// Hosted chats' Stops and the wait for exits run with the hub let go.
pub fn stop_for_quit(core: &Core) {
    use coool_core::hub::Hub;
    cut::note(core);
    if core.keep_chats.load(Ordering::Relaxed) { Hub::kill_local_in(&core.hub) } else { Hub::kill_all_in(&core.hub) }
}

/// Chats a quit cut off in the middle of a turn after all (their host ended with the app, or couldn't be started):
/// what was working is noted as coool quits, and the next launch carries on with what isn't running any more.
pub mod cut {
    use super::*;
    use coool_core::chat::{ChatInfo, ChatState};
    use serde::{Deserialize, Serialize};
    use std::time::Duration;

    /// Reopened later than this, a chat waits for the person instead.
    const FRESH: Duration = Duration::from_secs(10 * 60);
    /// macOS ends what it ends about a second after the app; a chat still running then goes on by itself.
    const SETTLED: Duration = Duration::from_secs(3);
    const ALL_IN: Duration = Duration::from_secs(20);

    #[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
    pub struct Cut {
        pub provider: coool_core::model::Provider,
        pub session: String,
        pub permission_mode: String,
    }

    #[derive(Serialize, Deserialize)]
    struct Note {
        at_ms: u64,
        chats: Vec<Cut>,
    }

    fn now_ms() -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
    }

    /// The chats in the middle of a turn. Not helpers: their lead starts them again if it still needs them.
    fn working(chats: &[ChatInfo], helper: impl Fn(usize) -> bool) -> Vec<Cut> {
        let mut out: Vec<Cut> = Vec::new();
        for c in chats.iter().filter(|c| c.running && c.state != ChatState::Idle && !helper(c.id)) {
            if let Some(s) = c.session_id.as_ref().filter(|s| !out.iter().any(|o| o.provider == c.provider && o.session == **s)) {
                out.push(Cut { provider: c.provider, session: s.clone(), permission_mode: c.permission_mode.clone() });
            }
        }
        out
    }

    fn add(to: &mut Vec<Cut>, more: Vec<Cut>) {
        for c in more {
            if !to.iter().any(|t| t.provider == c.provider && t.session == c.session) {
                to.push(c);
            }
        }
    }

    /// Of a note, what to carry on with now.
    fn left(note: &[u8], now: u64, running: &[ChatInfo]) -> Vec<Cut> {
        let Ok(n) = serde_json::from_slice::<Note>(note) else { return Vec::new() };
        if now.saturating_sub(n.at_ms) > FRESH.as_millis() as u64 {
            return Vec::new();
        }
        n.chats.into_iter().filter(|c| !alive(c, running)).collect()
    }

    fn alive(c: &Cut, chats: &[ChatInfo]) -> bool {
        chats.iter().any(|r| r.running && r.provider == c.provider && r.session_id.as_deref() == Some(&c.session))
    }

    pub(super) fn now_working(core: &Core) -> Vec<Cut> {
        let infos: Vec<ChatInfo> = {
            let hub = core.hub.lock().unwrap_or_else(|e| e.into_inner());
            // One that was just told to stop stays stopped.
            hub.chats().into_iter().filter(|i| hub.chat(i.id).is_some_and(|c| !c.told_to_stop())).collect()
        };
        working(&infos, |id| core.ladder.helper_row(id).is_some())
    }

    /// The app's chats nothing is carried on in: running ones, and ones told to stop (however far that is).
    fn not_to_touch(core: &Core) -> Vec<ChatInfo> {
        let hub = core.hub.lock().unwrap_or_else(|e| e.into_inner());
        hub.chats()
            .into_iter()
            .map(|mut i| {
                i.running |= hub.chat(i.id).is_some_and(|c| c.told_to_stop());
                i
            })
            .collect()
    }

    /// Before a quit stops anything (the first call only: a later one would see chats already stopping).
    pub(super) fn note(core: &Core) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let Some(dir) = core.hosts.dir.lock().unwrap().clone() else { return };
            let file = dir.join("cut.json");
            // What an earlier quit noted and nobody carried on with yet (coool was open for a moment only).
            let old = std::fs::read(&file).unwrap_or_default();
            let _ = std::fs::remove_file(&file);
            // With the setting off the person chose that a quit stops chats.
            if !core.keep_chats.load(Ordering::Relaxed) {
                return;
            }
            let infos = not_to_touch(core);
            let mut chats = now_working(core);
            add(&mut chats, left(&old, now_ms(), &infos));
            if !chats.is_empty() && std::fs::create_dir_all(&dir).is_ok() {
                use std::io::Write;
                use std::os::unix::fs::OpenOptionsExt;
                let body = serde_json::to_vec(&Note { at_ms: now_ms(), chats }).unwrap_or_default();
                let _ = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&file).and_then(|mut f| f.write_all(&body));
            }
        });
    }

    /// Chats to carry on with after this launch; answered once.
    #[tauri::command(async)]
    pub fn chats_cut(core: tauri::State<'_, Arc<Core>>) -> Vec<Cut> {
        let Some(dir) = core.hosts.dir.lock().unwrap().clone() else { return Vec::new() };
        let asked = now_ms();
        let t = std::time::Instant::now();
        while !all_in(&core) && t.elapsed() < ALL_IN {
            std::thread::sleep(Duration::from_millis(100));
        }
        std::thread::sleep(SETTLED);
        // A host that is there but wasn't reached may still run them: nothing is started twice. The note stays.
        let reached = host_pids(&core);
        if !all_in(&core) || host::hosts(&dir).iter().any(|h| !reached.contains(&h.pid)) {
            return Vec::new();
        }
        // What the hosts themselves say runs (the app's copy of a chat can be wrong after a slow answer).
        let clients: Vec<_> = core.hosts.clients.lock().unwrap().iter().filter(|c| c.is_alive()).cloned().collect();
        let mut going = Vec::new();
        for c in clients {
            match c.list() {
                Ok(l) => going.extend(l.into_iter().map(|e| e.info)),
                Err(_) if !c.is_alive() => {}
                Err(_) => return Vec::new(),
            }
        }
        let file = dir.join("cut.json");
        let note = std::fs::read(&file).unwrap_or_default();
        // Taken: of two that ask, one gets it.
        let note = if std::fs::remove_file(&file).is_ok() { note } else { Vec::new() };
        let was = std::mem::take(&mut *core.hosts.working.lock().unwrap());
        going.extend(not_to_touch(&core));
        let infos = going;
        // And those taken in alive whose host ended right after.
        let mut chats = left(&note, asked, &infos);
        add(&mut chats, was.into_iter().filter(|c| !alive(c, &infos)).collect());
        chats
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn chat(id: usize, session: &str, state: &str, running: bool) -> ChatInfo {
            serde_json::from_value(serde_json::json!({"id": id, "provider": "claude", "cwd": "/", "session_id": session, "model": "m", "permission_mode": "plan", "state": state, "running": running})).unwrap()
        }

        #[test]
        fn only_what_was_working_and_ended_is_carried_on() {
            let before = [chat(0, "a", "working", true), chat(1, "b", "idle", true), chat(2, "c", "waiting_permission", true), chat(3, "d", "working", false), chat(4, "h", "working", true), chat(5, "a", "working", true)];
            let chats = working(&before, |id| id == 4);
            assert_eq!(chats.iter().map(|c| c.session.as_str()).collect::<Vec<_>>(), ["a", "c"]);
            assert_eq!(chats[0].permission_mode, "plan");
            let note = serde_json::to_vec(&Note { at_ms: 1_000_000, chats }).unwrap();
            let on = |now, infos: &[ChatInfo]| left(&note, now, infos).into_iter().map(|c| c.session).collect::<Vec<_>>();
            assert_eq!(on(1_005_000, &[]), ["a", "c"]);
            // Kept alive by its host: it goes on by itself. One taken in and ended since is cut off.
            assert_eq!(on(1_005_000, &[chat(7, "a", "working", true), chat(8, "c", "idle", false)]), ["c"]);
            assert!(on(1_000_000 + 11 * 60_000, &[]).is_empty(), "too long ago");
            assert!(left(b"half a fi", 0, &[]).is_empty());
        }
    }
}

/// (what a quit would stop, what keeps running).
pub fn counts(core: &Core) -> (usize, usize) {
    counts_of(&core.hub.lock().unwrap(), core)
}

/// [`counts`] when the hub is free right now.
pub fn try_counts(core: &Core) -> Option<(usize, usize)> {
    let hub = core.hub.try_lock().ok()?;
    Some(counts_of(&hub, core))
}

fn counts_of(hub: &coool_core::hub::Hub, core: &Core) -> (usize, usize) {
    let all = hub.running_count() + hub.running_chats();
    let kept = if core.keep_chats.load(Ordering::Relaxed) { hub.running_hosted() } else { 0 };
    (all - kept, kept)
}

/// The host processes this app is connected to (the self-test checks them).
pub fn host_pids(core: &Core) -> Vec<u32> {
    core.hosts.clients.lock().unwrap().iter().filter(|c| c.is_alive()).map(|c| c.hello.pid).collect()
}

#[cfg(test)]
mod tests {
    use super::had_id;

    #[test]
    fn a_lead_is_found_by_the_id_it_had() {
        // 2 was taken when the lead came back: it is 7 now. The helper (5) kept its id.
        let taken = [(5, Some(5)), (7, Some(2)), (9, None)];
        assert_eq!(had_id(&taken, 2, 5), Some(7));
        assert_eq!(had_id(&taken, 3, 5), None, "gone: nobody else's");
        assert_eq!(had_id(&taken, 5, 5), None, "never itself");
        // Two runs' chats had it: no telling which.
        assert_eq!(had_id(&[(5, Some(5)), (7, Some(2)), (8, Some(2))], 2, 5), None);
    }
}
