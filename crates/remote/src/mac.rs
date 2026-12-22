//! The Mac's Remote engine: its identity, the paired devices, pairing, and every message in and out.
//!
//! [`Engine`] is the logic, driven synchronously and talking to the relay only through [`RelayApi`] (so the tests
//! run it against a fake relay); [`crate::Remote`] runs it against the real one. What reaches the app goes through
//! [`Host`] in the narrow forms of [`crate::rules`].

use crate::proto::{self, Claim, CodeInput, Dir, Envelope, Identity, SessionKeys};
use crate::live::{self, Uploads};
use crate::push::{self, Planner};
use crate::rules::{self, Answer, Cli, Delivery, Limiter, Need, Project, SessionInfo, Start};
use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use zeroize::Zeroizing;

/// Pairing codes live two minutes (the relay caps it there too).
pub const PAIRING_TTL_MS: u64 = 120_000;
/// Live changes (`session`, `need`, `need_gone`) go to devices the relay saw within this long; others get a fresh
/// `snapshot` when they next say `hello`.
pub const ACTIVE_MS: u64 = 10 * 60_000;
/// An always-allow key waits this long for the click on the Mac: the person has both screens in front of them.
pub const ENROL_MS: u64 = 15 * 60_000;
/// What was there at the start counts as seen after this long, also if the app never says it has loaded it all.
pub const PRIME_MS: u64 = 2 * 60_000;
/// The phone has this long to answer the Mac's nonce with its key.
pub const CHALLENGE_MS: u64 = 2 * 60_000;
const MAX_SESSIONS: usize = 100;
const MAX_ACTIONS: usize = 100;
/// The overview (minor 1) is looked at again at most this often.
pub const OVERVIEW_MS: u64 = 3_000;

/// A chat's live view (minor 1, `watch`), as the app gives it: the items changed after a cursor, the new cursor, and
/// what is happening now (streaming text, the step, sub-agents, the turn's tally, the device panels in use).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatView {
    pub items: Vec<Value>,
    pub cursor: u64,
    pub live: Value,
    /// Minor 2: what the Mac's composer shows for the chat (model and the models it can switch to, mode, context,
    /// Ladder, slash commands). Sent when it changed.
    pub meta: Value,
}

/// Minor 2: a recording the phone sent, to transcribe with the Mac's own dictation. The app answers later through
/// [`Host::outbox`] with a `result` for `of` (the `transcribe` command's id).
#[derive(Debug)]
pub struct Transcribe {
    pub device: String,
    pub of: String,
    pub session: Option<String>,
    pub audio: Vec<u8>,
    pub mime: &'static str,
}

/// The app's side: what the phone may see, and the app's own paths for what it may do.
pub trait Host: Send + Sync + 'static {
    fn sessions(&self) -> Vec<SessionInfo>;
    fn needs(&self) -> Vec<Need>;
    fn projects(&self) -> Vec<Project>;
    /// The CLI's default permission mode for a new chat, as the person set it (filtered by [`rules::start_mode`]).
    fn default_mode(&self, cli: Cli) -> Option<String>;
    fn chat_tail(&self, session: &str, n: usize) -> Result<Value, String>;
    /// Each action below names the device (`by`) so the app can show "Allowed from <name>" where it happened.
    fn answer(&self, need: &Need, answer: &Answer, by: &str) -> Result<(), String>;
    /// `atts`: images the phone sent first, as [`Host::store_image`] returned them. Returns the note's id for a note.
    fn send(&self, session: &str, text: &str, how: Delivery, atts: &[Value], by: &str) -> Result<Option<String>, String>;
    fn stop(&self, session: &str, by: &str) -> Result<(), String>;
    /// Starts a chat as checked by [`rules::check_start_with`] (that mode and model, nothing else); `atts` as for
    /// `send`. Returns its session id or key.
    fn start(&self, start: &Start, atts: &[Value], by: &str) -> Result<String, String>;

    // Minor 1. Defaults: the feature isn't there (an app that doesn't offer it answers as an older Mac would).

    /// What a new chat can start with, per CLI: `{claude: {models: [{id, label}], modes: [{id, label}], model, mode}, codex: …}`.
    fn options(&self) -> Value {
        Value::Null
    }
    /// The model ids the Mac offers for a CLI (a `start` naming another is refused).
    fn models(&self, _cli: Cli) -> Vec<String> {
        Vec::new()
    }
    /// Mission control for the phone: per project, its sessions' steps, the changes ledger, the commit trail, files
    /// two sessions edit; and plan usage.
    fn overview(&self) -> Value {
        Value::Null
    }
    /// A chat's live view after `since` (None: from the start). Only chats coool runs.
    /// `pictures`: the phone takes those the agent shows (minor 3).
    fn chat_view(&self, _session: &str, _since: Option<u64>, _pictures: bool) -> Result<ChatView, String> {
        Err("this Mac can't show a live chat".into())
    }
    /// An image of that chat (an attachment by its key), scaled for the phone. Never a path: only keys the chat holds.
    fn chat_image(&self, _session: &str, _key: &str) -> Result<Vec<u8>, String> {
        Err("no such image".into())
    }
    /// The latest picture of a device panel the chat's agent uses (`browser`, `simulator`, `mac`), as a small JPEG;
    /// None when nothing new. View only.
    fn device_frame(&self, _session: &str, _device: &str) -> Result<Option<Vec<u8>>, String> {
        Err("no such device panel".into())
    }
    /// Stores an image the phone sent in coool's attachment store (as a pasted image is), returning the attachment.
    fn store_image(&self, _img: &live::Image) -> Result<Value, String> {
        Err("this Mac can't take images from the phone".into())
    }
    // Minor 2.

    /// A queued note of that chat: withdraw it, or deliver it now (interrupting the step), as the Mac's strip does.
    fn note(&self, _session: &str, _note: &rules::NoteAction, _by: &str) -> Result<(), String> {
        Err("this Mac can't change notes from the phone".into())
    }
    /// The models that chat can switch to (empty: none, so nothing switches).
    fn chat_models(&self, _session: &str) -> Vec<String> {
        Vec::new()
    }
    /// Switches the chat's model through the app's own path (as checked by [`rules::check_set_model`]).
    fn set_model(&self, _session: &str, _model: &str, _by: &str) -> Result<(), String> {
        Err("this Mac can't switch a chat's model from the phone".into())
    }
    /// Starts transcribing a recording; the answer comes later through [`Host::outbox`].
    fn transcribe(&self, _job: Transcribe) -> Result<(), String> {
        Err("this Mac can't transcribe".into())
    }
    /// Messages the app has for devices (device id, type, body): a transcription's `result`. Taken every tick.
    fn outbox(&self) -> Vec<(String, String, Value)> {
        Vec::new()
    }
    // Minor 3.

    /// The person is using coool on the Mac right now (it is in front, and they touched the Mac within a minute).
    fn at_mac(&self) -> bool {
        false
    }
    /// The app has loaded what was going on before it started (sessions, chats kept running and their requests), so
    /// what comes up from here on is news.
    fn ready(&self) -> bool {
        true
    }
    /// Remote's status changed (devices, pairing, connection, a new action): the UI should look again.
    fn changed(&self);
}

/// The relay, as the engine uses it.
pub trait RelayApi {
    fn mutation(&self, name: &str, args: Value) -> Result<Value>;
}

impl RelayApi for crate::relay::Transport {
    fn mutation(&self, name: &str, args: Value) -> Result<Value> {
        crate::relay::Transport::mutation(self, name, args)
    }
}

fn ok_or_refused(r: Value) -> Result<Value> {
    if r.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(r)
    } else {
        Err(anyhow!("the relay refused: {}", r.get("code").and_then(Value::as_str).unwrap_or("unknown")))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Device {
    pub device_id: String,
    pub name: String,
    pub sign_pub: String,
    pub box_pub: String,
    pub added: u64,
    #[serde(default)]
    pub last_seen: u64,
    #[serde(default)]
    pub send_counter: u64,
    #[serde(default)]
    pub recv_high_water: u64,
    /// Minor 3: the key whose signatures may choose always allow, confirmed on this Mac.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub always: Option<DeviceKey>,
    /// Minor 3: what this phone wants to be notified of.
    #[serde(default = "yes")]
    pub push_needs: bool,
    #[serde(default = "yes")]
    pub push_done: bool,
}

fn yes() -> bool {
    true
}

/// A phone's P-256 key (65-byte point, base64url) and when it was confirmed.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DeviceKey {
    pub key: String,
    pub at: u64,
}

impl Device {
    /// "on" (a confirmed key is in force) or "off".
    pub fn always_state(&self) -> &'static str {
        if self.always.is_some() { "on" } else { "off" }
    }
}

/// The Mac's nonce for a key the phone has committed to but not shown yet. Used once.
struct Challenge {
    commit: String,
    nonce: String,
    at: u64,
}

/// A key the phone asked to use, waiting for the click on this Mac. Good for nothing until then, and never saved.
struct Request {
    id: String,
    key: String,
    code: String,
    at: u64,
}

/// What `remote.json` holds. No private key: those are in the key store.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Saved {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub relay: String,
    #[serde(default)]
    pub mac_id: Option<String>,
    #[serde(default)]
    pub devices: Vec<Device>,
    /// Devices removed here whose revocation the relay hasn't confirmed yet (retried on connect).
    #[serde(default)]
    pub pending_revokes: Vec<String>,
}

/// One remote action, as recorded (`remote-actions.jsonl`) and shown.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Action {
    pub at: u64,
    pub device_id: String,
    pub device: String,
    /// "answer", "send", "stop", "start", or "refused" (a message the Mac would not act on).
    pub kind: String,
    pub session: Option<String>,
    pub detail: String,
    pub ok: bool,
}

struct Pairing {
    pairing_id: String,
    secret: Zeroizing<String>,
    keys: proto::PairingKeys,
    url: String,
    expires_at: u64,
    claim: Option<(Claim, String, String)>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct PairingView {
    pub url: String,
    pub expires_at: u64,
    /// Set once a phone claimed it: the name it gave and the code to compare.
    pub claim: Option<ClaimView>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct ClaimView {
    pub name: String,
    pub code: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct DeviceView {
    pub id: String,
    pub name: String,
    pub added: u64,
    pub last_seen: u64,
    /// Minor 3: "on" (a confirmed key is in force) or "off".
    pub always: String,
    /// A key waiting for the click here, whether or not another is in force.
    pub always_request: Option<AlwaysRequest>,
    /// The relay holds a push token for it.
    pub push: bool,
}

/// What the click on the Mac names: this one request and the whole key (its SHA-256), not only the code compared.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct AlwaysRequest {
    pub id: String,
    pub key: String,
    pub code: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Status {
    pub enabled: bool,
    pub connected: bool,
    pub error: Option<String>,
    pub relay: String,
    pub devices: Vec<DeviceView>,
    pub pairing: Option<PairingView>,
    pub actions: Vec<Action>,
}

/// A picture a phone asked for, to be read and scaled off the engine's thread ([`Engine::take_images`]).
#[derive(Clone, Debug, PartialEq)]
pub struct ImageJob {
    pub session: String,
    pub key: String,
    device: String,
    /// When that phone was paired: one paired again under the same id is another.
    added: u64,
    of: String,
}

struct Watch {
    session: String,
    until: u64,
    cursor: Option<u64>,
    live: Value,
    checked: u64,
    /// The `meta` last sent (minor 2), as JSON.
    meta: String,
}

struct FrameWatch {
    session: String,
    device: String,
    until: u64,
    at: u64,
    seq: u64,
    hash: String,
}

pub struct Engine {
    pub saved: Saved,
    /// Minor 1: each device's protocol minor, from its `hello` (0 before minor 1).
    minor: HashMap<String, u32>,
    uploads: Uploads,
    /// Finished uploads by (device, id): the stored attachment, and when it finished.
    uploaded: HashMap<(String, String), (Value, u64)>,
    /// Minor 2: finished recordings by (device, id), waiting for their `transcribe` (two minutes at most; never
    /// written to disk here).
    recordings: HashMap<(String, String), (Vec<u8>, &'static str, u64)>,
    watches: HashMap<String, Watch>,
    frames: HashMap<String, FrameWatch>,
    overview: (String, u64),
    dir: Option<PathBuf>,
    identity: Identity,
    pairing: Option<Pairing>,
    keys: HashMap<String, SessionKeys>,
    limiter: Limiter,
    last_sessions: HashMap<String, SessionInfo>,
    last_needs: HashMap<String, Need>,
    /// When the relay last saw each device (its `devices` list).
    seen: HashMap<String, u64>,
    /// Minor 3: per pending request, its digest and the nonce an always-allow answer must sign (used once).
    nonces: HashMap<String, (String, String)>,
    /// Requests to send a device again (its always-allow answer didn't go through).
    resend: Vec<(String, String)>,
    /// Always-allow keys on their way in, by device: committed to, then shown.
    challenges: HashMap<String, Challenge>,
    requests: HashMap<String, Request>,
    /// Why the state in memory isn't on disk (retried every tick, and shown).
    unsaved: Option<String>,
    planner: Planner,
    /// Devices the relay holds a push token for (`macDevices`, so it can be a minute behind the phone).
    push_on: std::collections::HashSet<String>,
    /// A phone that may just have turned notifications on was heard from: `macDevices` is due now.
    ask_devices: bool,
    images: Vec<ImageJob>,
    /// A tick has seen everything there was when the app started ([`Host::ready`]): what it saw isn't news.
    primed: bool,
    first_tick: Option<u64>,
    pub actions: Vec<Action>,
    pub connected: bool,
    pub error: Option<String>,
    /// The relay's access key, when the relay is a private one.
    pub access: Option<String>,
}

/// Taking something away that couldn't be saved: gone from memory, but still on the disk.
pub(crate) fn off_unsaved(e: anyhow::Error) -> anyhow::Error {
    anyhow!("it is off now, but that couldn't be saved on this Mac ({e}), so it may be back when coool restarts: try again")
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

impl Engine {
    /// `dir`: where `remote.json` and the action record live (None: nowhere, for tests).
    pub fn new(saved: Saved, identity: Identity, dir: Option<PathBuf>) -> Self {
        let mut saved = saved;
        if saved.mac_id.is_none() {
            saved.mac_id = Some(proto::random_id());
        }
        Engine { saved, minor: HashMap::new(), uploads: Uploads::default(), uploaded: HashMap::new(), recordings: HashMap::new(), watches: HashMap::new(), frames: HashMap::new(), overview: (String::new(), 0), dir, identity, pairing: None, keys: HashMap::new(), limiter: Limiter::default(), last_sessions: HashMap::new(), last_needs: HashMap::new(), seen: HashMap::new(), nonces: HashMap::new(), resend: Vec::new(), challenges: HashMap::new(), requests: HashMap::new(), unsaved: None, planner: Planner::default(), push_on: Default::default(), ask_devices: false, images: Vec::new(), primed: false, first_tick: None, actions: Vec::new(), connected: false, error: None, access: None }
    }

    pub fn load_saved(dir: &std::path::Path) -> Saved {
        std::fs::read(dir.join("remote.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Saves the state; a failure is shown in the status and tried again every tick.
    pub fn save(&mut self) {
        self.unsaved = self.write(false).err().map(|e| e.to_string());
    }

    /// The same for what decides who may do what (a pairing, an always-allow key, and taking either away): it is on
    /// the disk when this returns Ok, and the caller must not say it is done otherwise.
    pub(crate) fn save_now(&mut self) -> Result<()> {
        let r = self.write(true);
        self.unsaved = r.as_ref().err().map(|e| e.to_string());
        r
    }

    /// Whole or not at all: a file of its own, renamed over the old one.
    fn write(&self, sync: bool) -> Result<()> {
        use std::io::Write;
        let Some(dir) = &self.dir else { return Ok(()) };
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join(format!("remote.json.{}.tmp", proto::random_id()));
        let r = (|| {
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
            let mut f = o.open(&tmp)?;
            f.write_all(&serde_json::to_vec_pretty(&self.saved)?)?;
            if sync {
                f.sync_all()?;
            }
            std::fs::rename(&tmp, dir.join("remote.json"))?;
            if sync {
                std::fs::File::open(dir)?.sync_all()?;
            }
            Ok(())
        })();
        if r.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        r
    }

    pub fn mac_id(&self) -> &str {
        self.saved.mac_id.as_deref().unwrap_or_default()
    }

    /// `args` plus `ts` and the signature over `fields` (remote/relay/convex/lib.ts `signedBytes`).
    fn signed(&self, fun: &str, fields: &[&str], mut args: Value, now: u64) -> Value {
        let sig = self.identity.sign(&proto::request_bytes(fun, fields, now));
        args["ts"] = json!(now);
        args["sig"] = json!(sig);
        args
    }

    fn call(&self, relay: &dyn RelayApi, fun: &str, fields: &[&str], args: Value, now: u64) -> Result<Value> {
        ok_or_refused(relay.mutation(fun, self.signed(fun, fields, args, now))?)
    }

    pub fn status(&self, now: u64) -> Status {
        Status {
            enabled: self.saved.enabled,
            connected: self.connected,
            error: self.unsaved.as_ref().map(|e| format!("Couldn't save Remote's settings on this Mac ({e}). A change made now may be lost when coool restarts; coool keeps trying.")).or_else(|| self.error.clone()),
            relay: self.saved.relay.clone(),
            devices: self.saved.devices.iter().map(|d| self.device_view(d, now)).collect(),
            pairing: self.pairing.as_ref().filter(|p| p.expires_at > now || p.claim.is_some()).map(|p| PairingView { url: p.url.clone(), expires_at: p.expires_at, claim: p.claim.as_ref().map(|(_, name, code)| ClaimView { name: name.clone(), code: code.clone() }) }),
            actions: self.actions.iter().rev().take(20).cloned().collect(),
        }
    }

    fn device_view(&self, d: &Device, now: u64) -> DeviceView {
        DeviceView {
            id: d.device_id.clone(),
            name: d.name.clone(),
            added: d.added,
            last_seen: self.seen.get(&d.device_id).copied().unwrap_or(d.last_seen).max(d.last_seen),
            always: d.always_state().into(),
            always_request: self.request(&d.device_id, now).map(|r| AlwaysRequest { id: r.id.clone(), key: proto::sha256_hex(&r.key), code: r.code.clone() }),
            push: self.push_on.contains(&d.device_id),
        }
    }

    // ------------------------------------------------------------ setup and session

    pub fn register(&self, relay: &dyn RelayApi, now: u64) -> Result<()> {
        let (m, s, b) = (self.mac_id().to_string(), self.identity.sign_pub(), self.identity.box_pub());
        let mut args = json!({"macId": m, "signPub": s, "boxPub": b});
        // A private relay asks a Mac it hasn't seen for its access key (relay.json beside the saved state).
        if let Some(a) = &self.access {
            args["access"] = json!(a);
        }
        self.call(relay, "registerMac", &[&m, &s, &b], args, now).map(|_| ())
    }

    /// Opens a read session; returns the token for `macInbox`.
    pub fn open_session(&self, relay: &dyn RelayApi, now: u64) -> Result<String> {
        let token = proto::b64u(&proto::random_bytes::<32>());
        let hash = proto::sha256_hex(&token);
        let m = self.mac_id().to_string();
        self.call(relay, "openSession", &["mac", &m, "", &hash], json!({"role": "mac", "macId": m, "deviceId": "", "tokenHash": hash}), now)?;
        Ok(token)
    }

    pub fn heartbeat(&self, relay: &dyn RelayApi, now: u64) -> Result<()> {
        let m = self.mac_id().to_string();
        self.call(relay, "heartbeat", &[&m], json!({"macId": m}), now).map(|_| ())
    }

    /// Retries revocations the relay hasn't confirmed.
    pub fn flush_revokes(&mut self, relay: &dyn RelayApi, now: u64) {
        let pending = std::mem::take(&mut self.saved.pending_revokes);
        for id in pending {
            if self.revoke_at_relay(relay, &id, now).is_err() {
                self.saved.pending_revokes.push(id);
            }
        }
        self.save();
    }

    fn revoke_at_relay(&self, relay: &dyn RelayApi, device_id: &str, now: u64) -> Result<()> {
        let m = self.mac_id().to_string();
        match self.call(relay, "revokeDevice", &[&m, device_id], json!({"macId": m, "deviceId": device_id}), now) {
            Ok(_) => Ok(()),
            // Never got as far as the relay (a pairing that wasn't confirmed there): nothing to revoke.
            Err(e) if e.to_string().contains("unknown_device") => Ok(()),
            Err(e) => Err(e),
        }
    }

    // ------------------------------------------------------------ pairing

    pub fn pair_start(&mut self, relay: &dyn RelayApi, now: u64) -> Result<PairingView> {
        let secret = Zeroizing::new(proto::b64u(&proto::random_bytes::<32>()));
        let keys = proto::pairing_keys(&proto::unb64u(&secret, Some(32))?);
        let pairing_id = proto::random_id();
        let expires_at = now + PAIRING_TTL_MS;
        let m = self.mac_id().to_string();
        let relay_key = proto::b64u(keys.relay.as_ref());
        let exp = expires_at.to_string();
        let r = self.call(relay, "createPairing", &[&m, &pairing_id, &relay_key, &exp], json!({"macId": m, "pairingId": pairing_id, "relayKey": relay_key, "expiresAt": expires_at}), now)?;
        let expires_at = r.get("expiresAt").and_then(Value::as_f64).map(|x| x as u64).unwrap_or(expires_at);
        let url = proto::pair_url(&self.saved.relay, &m, &pairing_id, &secret, &self.identity.sign_pub(), &self.identity.box_pub());
        self.pairing = Some(Pairing { pairing_id, secret, keys, url, expires_at, claim: None });
        Ok(self.status(now).pairing.expect("just made"))
    }

    /// A claim the relay holds for the open pairing: kept only if its proof checks, with the name and code to show.
    fn on_claim(&mut self, c: Claim, now: u64) {
        let mac_id = self.mac_id().to_string();
        let (sign_pub, box_pub) = (self.identity.sign_pub(), self.identity.box_pub());
        let Some(p) = self.pairing.as_mut() else { return };
        if c.pairing_id != p.pairing_id || p.claim.is_some() {
            return;
        }
        if !proto::proof_ok(p.keys.mac.as_ref(), &c) || !proto::is_id(&c.device_id) {
            self.error = Some("A pairing attempt failed its check and was ignored.".into());
            return;
        }
        let Ok(name) = proto::open_name(p.keys.name.as_ref(), &c.pairing_id, &c.device_id, &c.name_box) else {
            self.error = Some("A pairing attempt failed its check and was ignored.".into());
            return;
        };
        let name: String = name.chars().filter(|ch| !ch.is_control()).take(60).collect();
        let name = if name.trim().is_empty() { "iPhone".to_string() } else { name.trim().to_string() };
        let code = proto::pairing_code(p.keys.code.as_ref(), &CodeInput { pairing_id: &c.pairing_id, mac_id: &mac_id, mac_sign_pub: &sign_pub, mac_box_pub: &box_pub, device_id: &c.device_id, dev_sign_pub: &c.sign_pub, dev_box_pub: &c.box_pub });
        let _ = now;
        p.claim = Some((c, name, code));
    }

    /// The click on Pair: only now does the relay create the device, and only now is it on the Mac's list.
    pub fn pair_confirm(&mut self, relay: &dyn RelayApi, now: u64) -> Result<DeviceView> {
        let p = self.pairing.as_ref().ok_or_else(|| anyhow!("no pairing in progress"))?;
        let Some((c, name, _)) = p.claim.clone() else { bail!("no phone has scanned the code yet") };
        let m = self.mac_id().to_string();
        self.call(relay, "confirmPairing", &[&m, &p.pairing_id, &c.device_id], json!({"macId": m, "pairingId": p.pairing_id, "deviceId": c.device_id}), now)?;
        let d = Device { device_id: c.device_id.clone(), name: name.clone(), sign_pub: c.sign_pub, box_pub: c.box_pub, added: now, last_seen: now, send_counter: 0, recv_high_water: 0, always: None, push_needs: true, push_done: true };
        let view = self.device_view(&d, now);
        let before = self.saved.devices.clone();
        self.saved.devices.retain(|x| x.device_id != d.device_id);
        self.saved.devices.push(d);
        self.pairing = None;
        if let Err(e) = self.save_now() {
            // Not paired after all: the relay forgets it too (now, or on the next connect).
            self.saved.devices = before;
            if self.revoke_at_relay(relay, &c.device_id, now).is_err() {
                self.saved.pending_revokes.push(c.device_id);
            }
            self.save();
            bail!("couldn't save the pairing on this Mac ({e}): pair again");
        }
        Ok(view)
    }

    pub fn pair_cancel(&mut self, relay: &dyn RelayApi, now: u64) {
        if let Some(p) = self.pairing.take() {
            let m = self.mac_id().to_string();
            let _ = self.call(relay, "cancelPairing", &[&m, &p.pairing_id], json!({"macId": m, "pairingId": p.pairing_id}), now);
            drop(p.secret);
        }
    }

    /// Remove: the device's keys go from the Mac at once (anything it sends is refused here from now on), then the
    /// relay revokes it; if the relay can't be reached the revocation is retried on the next connect.
    pub fn remove_device(&mut self, relay: Option<&dyn RelayApi>, device_id: &str, now: u64) -> Result<()> {
        let before = self.saved.devices.len();
        self.saved.devices.retain(|d| d.device_id != device_id);
        if self.saved.devices.len() == before {
            // Removed already, but that isn't on the disk yet: this is the click again.
            if self.unsaved.is_some() {
                return self.save_now().map_err(off_unsaved);
            }
            bail!("no such device");
        }
        self.challenges.remove(device_id);
        self.requests.remove(device_id);
        self.keys.remove(device_id);
        self.seen.remove(device_id);
        self.watches.remove(device_id);
        self.frames.remove(device_id);
        self.uploads.forget_device(device_id);
        self.uploaded.retain(|(d, _), _| d != device_id);
        self.recordings.retain(|(d, _), _| d != device_id);
        self.planner.forget(device_id);
        self.push_on.remove(device_id);
        self.images.retain(|j| j.device != device_id);
        let revoked = relay.map(|r| self.revoke_at_relay(r, device_id, now).is_ok()).unwrap_or(false);
        if !revoked && !self.saved.pending_revokes.iter().any(|x| x == device_id) {
            self.saved.pending_revokes.push(device_id.to_string());
        }
        self.save_now().map_err(off_unsaved)
    }

    // ------------------------------------------------------------ always allow (minor 3)

    fn device_mut(&mut self, device_id: &str) -> Result<&mut Device> {
        self.saved.devices.iter_mut().find(|d| d.device_id == device_id).ok_or_else(|| anyhow!("no such device"))
    }

    /// The key waiting for the click, if it hasn't lapsed.
    fn request(&self, device_id: &str, now: u64) -> Option<&Request> {
        self.requests.get(device_id).filter(|r| now.saturating_sub(r.at) < ENROL_MS)
    }

    /// One request at a time: the one waiting for the click is never replaced under it. It goes when it is refused
    /// here, cancelled on the phone (`unenrol_always`) or lapses.
    fn none_waits(&self, device_id: &str, now: u64) -> Result<(), String> {
        match self.request(device_id, now) {
            Some(_) => Err("a request is already waiting on your Mac: answer it there, or cancel it first".into()),
            None => Ok(()),
        }
    }

    /// `enrol_always`: the phone commits to a key without showing it, and gets a nonce to sign with it.
    fn enrol(&mut self, device_id: &str, b: &Value, now: u64) -> Result<Value, String> {
        self.none_waits(device_id, now)?;
        let commit = b.get("commit").and_then(Value::as_str).filter(|c| c.len() == 64 && c.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))).ok_or("missing commitment (update coool on the iPhone)")?;
        let nonce = proto::random_id();
        self.challenges.insert(device_id.into(), Challenge { commit: commit.into(), nonce: nonce.clone(), at: now });
        Ok(json!({"commit": commit, "nonce": nonce}))
    }

    /// `enrol_always_key`: the key it committed to, signed by itself over the nonce. It waits for the click on this
    /// Mac; a key already confirmed stays in force until then. The nonce is spent whatever comes of it.
    fn enrol_key(&mut self, device_id: &str, b: &Value, now: u64) -> Result<(), String> {
        self.none_waits(device_id, now)?;
        let c = self.challenges.remove(device_id).filter(|c| now.saturating_sub(c.at) < CHALLENGE_MS).ok_or("expired: ask again on the iPhone")?;
        let s = |k: &str| b.get(k).and_then(Value::as_str).unwrap_or("");
        let at = b.get("at").and_then(Value::as_u64).ok_or("missing time")?;
        if rules::expired(at, now, now) {
            return Err("expired".into());
        }
        let (key, open) = (s("key"), s("open"));
        if !proto::is_id(open) || proto::enrol_commit(self.mac_id(), device_id, key, open) != c.commit {
            return Err("not the key the iPhone committed to".into());
        }
        if !proto::verify_p256(key, s("sig"), &proto::enrol_bytes(self.mac_id(), device_id, key, open, &c.nonce, at)) {
            return Err("the Face ID signature doesn't match".into());
        }
        let code = proto::enrol_code(self.mac_id(), device_id, key, open, &c.nonce);
        if self.device_mut(device_id).map_err(|e| e.to_string())?.always.as_ref().is_some_and(|k| k.key == key) {
            self.requests.remove(device_id);
        } else {
            self.requests.insert(device_id.into(), Request { id: proto::random_id(), key: key.into(), code, at: now });
        }
        Ok(())
    }

    /// The click on this Mac. `request` and `key`: the ones shown with the code the person compared, so another key
    /// is never the one confirmed, whatever its code.
    pub fn always_confirm(&mut self, relay: Option<&dyn RelayApi>, host: &dyn Host, device_id: &str, request: &str, key: &str, now: u64) -> Result<()> {
        let Some(r) = self.request(device_id, now) else { bail!("this iPhone isn't asking for that (ask again on the iPhone)") };
        if r.id != request || proto::sha256_hex(&r.key) != key {
            bail!("the iPhone asked again since: compare the new code");
        }
        let k = DeviceKey { key: r.key.clone(), at: now };
        let d = self.device_mut(device_id)?;
        let before = d.always.replace(k);
        let r = self.save_now();
        if r.is_err() {
            // Not on: it still waits, for the click again.
            self.device_mut(device_id)?.always = before;
            self.save();
        } else {
            self.requests.remove(device_id);
        }
        self.always_done(relay, host, device_id, "always allow turned on, on this Mac", r.map_err(|e| anyhow!("couldn't save it on this Mac ({e}), so it isn't on: try again")), now)
    }

    /// "Don't Allow" on this Mac: that request goes, and a key already in force stays.
    pub fn always_refuse(&mut self, relay: Option<&dyn RelayApi>, host: &dyn Host, device_id: &str, request: &str, now: u64) -> Result<()> {
        self.device_mut(device_id)?;
        if self.requests.get(device_id).is_none_or(|r| r.id != request) {
            bail!("the iPhone asked again since, or stopped asking");
        }
        self.requests.remove(device_id);
        self.always_done(relay, host, device_id, "a request to turn on always allow refused, on this Mac", Ok(()), now)
    }

    /// Off: the confirmed key and any on its way in are forgotten at once. An error: that isn't on the disk yet.
    pub fn always_remove(&mut self, relay: Option<&dyn RelayApi>, host: &dyn Host, device_id: &str, now: u64) -> Result<()> {
        let r = self.always_off(device_id);
        self.always_done(relay, host, device_id, "always allow turned off, on this Mac", r, now)
    }

    fn always_off(&mut self, device_id: &str) -> Result<()> {
        self.device_mut(device_id)?.always = None;
        self.challenges.remove(device_id);
        self.requests.remove(device_id);
        self.save_now().map_err(off_unsaved)
    }

    /// Records what was done here (or that it failed) and tells the phone where its keys stand.
    fn always_done(&mut self, relay: Option<&dyn RelayApi>, host: &dyn Host, device_id: &str, what: &str, r: Result<()>, now: u64) -> Result<()> {
        let device = self.device_mut(device_id)?.name.clone();
        let detail = r.as_ref().map_or_else(|e| format!("{what}: {e}"), |_| what.to_string());
        self.record(host, Action { at: now, device_id: device_id.into(), device, kind: "always".into(), session: None, detail, ok: r.is_ok() });
        if let Some(relay) = relay {
            self.send_always(relay, device_id, now);
        }
        r
    }

    /// `always_key`: which key the Mac takes signatures from and which one waits, by their SHA-256. Never the code:
    /// the phone shows the one it worked out itself, or comparing them would prove nothing.
    fn send_always(&mut self, relay: &dyn RelayApi, device_id: &str, now: u64) {
        if self.minor_of(device_id) < 3 {
            return;
        }
        let Some(d) = self.saved.devices.iter().find(|d| d.device_id == device_id) else { return };
        let b = json!({
            "confirmed": d.always.as_ref().map(|k| proto::sha256_hex(&k.key)),
            "pending": self.request(device_id, now).map(|r| proto::sha256_hex(&r.key)),
        });
        let _ = self.send_to(relay, device_id, "always_key", b, now);
    }

    fn minor_of(&self, device_id: &str) -> u32 {
        self.minor.get(device_id).copied().unwrap_or(0)
    }

    /// A request as a device gets it: with the rules it may choose and the nonce to sign, from minor 3 on.
    fn need_for(&mut self, device_id: &str, n: &Need) -> Value {
        let mut v = json!(n);
        if self.minor_of(device_id) < 3 {
            v.as_object_mut().expect("a need is an object").remove("always");
        } else if !n.always.is_empty() {
            let d = n.digest();
            if self.nonces.get(&n.id).is_none_or(|(of, _)| *of != d) {
                self.nonces.insert(n.id.clone(), (d, proto::random_id()));
            }
            v["always_nonce"] = json!(self.nonces[&n.id].1);
        }
        v
    }

    /// An always-allow answer, checked before anything reaches the app. Its nonce is spent whatever happens next.
    fn check_always(&mut self, need: &Need, device_id: &str, b: &Value, now: u64) -> Result<Answer, String> {
        if !self.limiter.allow(device_id, "always", now) {
            return Err("rate_limited".into());
        }
        let digest = need.digest();
        let key = self.saved.devices.iter().find(|d| d.device_id == device_id).and_then(|d| d.always.as_ref()).map(|k| k.key.as_str());
        let nonce = self.nonces.get(&need.id).filter(|(of, _)| *of == digest).map(|(_, n)| n.as_str());
        let r = rules::check_always(need, b, self.mac_id(), device_id, key, nonce, now);
        if r.is_ok() {
            self.nonces.remove(&need.id);
        }
        r
    }

    // ------------------------------------------------------------ push notifications (minor 3)

    /// What the tick saw, to the phones that want it, as docs/REMOTE.md "Push notifications" says.
    fn tick_push(&mut self, relay: &dyn RelayApi, host: &dyn Host, sessions: &HashMap<String, SessionInfo>, needs: &HashMap<String, Need>, ready: bool, now: u64) {
        // Also for a phone the relay has no token for, as far as the Mac knows: it may have given it one since.
        let to: Vec<(String, bool, bool)> = self.saved.devices.iter().map(|d| (d.device_id.clone(), d.push_needs, d.push_done)).collect();
        if self.primed && !to.is_empty() {
            let live = |s: &SessionInfo| matches!(s.state.as_str(), "working" | "waiting");
            let ended: Vec<&String> = sessions.iter().filter(|(id, s)| s.chat && !live(s) && self.last_sessions.get(*id).is_some_and(live)).map(|(id, _)| id).collect();
            let busy = sessions.iter().filter(|(_, s)| live(s)).map(|(id, _)| id.as_str()).collect();
            let pending = needs.keys().map(String::as_str).collect();
            let at_mac = host.at_mac();
            for (d, want_needs, want_done) in &to {
                if *want_needs {
                    for n in needs.values().filter(|n| !self.last_needs.contains_key(&n.id)) {
                        self.planner.add(d, push::Kind::Need, &n.id, &n.session, now);
                    }
                }
                if *want_done {
                    for id in &ended {
                        self.planner.add(d, push::Kind::Done, id, id, now);
                    }
                }
                if let Some(x) = self.planner.due(d, &pending, &busy, at_mac, now)
                    && self.push_on.contains(d)
                {
                    self.send_push(relay, d, &x, now);
                }
            }
        }
        self.primed |= ready || now.saturating_sub(*self.first_tick.get_or_insert(now)) >= PRIME_MS;
    }

    fn send_push(&mut self, relay: &dyn RelayApi, device_id: &str, x: &push::Due, now: u64) {
        let Ok(chat) = self.keys_for(device_id).map(|k| proto::push_ref(k.push.as_ref(), &x.session)) else { return };
        let m = self.mac_id().to_string();
        let k = x.kind.as_str();
        let r = self.call(relay, "push", &[&m, device_id, k, &chat], json!({"macId": m, "deviceId": device_id, "kind": k, "chat": chat}), now);
        let Ok(r) = r else {
            self.planner.failed(device_id, now);
            return;
        };
        self.planner.sent(device_id, x, now);
        if r.get("push").and_then(Value::as_str) != Some("queued") {
            // Off, or no key at the relay: nothing more until `macDevices` says otherwise.
            self.push_on.remove(device_id);
        }
    }

    // ------------------------------------------------------------ messages

    fn keys_for(&mut self, device_id: &str) -> Result<&SessionKeys> {
        if !self.keys.contains_key(device_id) {
            let d = self.saved.devices.iter().find(|d| d.device_id == device_id).ok_or_else(|| anyhow!("unknown device"))?;
            let shared = self.identity.shared(&d.box_pub)?;
            let k = proto::session_keys(shared.as_ref(), self.saved.mac_id.as_deref().unwrap_or_default(), device_id, &self.identity.box_pub(), &d.box_pub);
            self.keys.insert(device_id.to_string(), k);
        }
        Ok(&self.keys[device_id])
    }

    /// Seals and sends one message to a device.
    pub fn send_to(&mut self, relay: &dyn RelayApi, device_id: &str, t: &str, b: Value, now: u64) -> Result<()> {
        let env = serde_json::to_vec(&Envelope::new(t, b, now))?;
        let mac_id = self.mac_id().to_string();
        let last = self.saved.devices.iter().find(|d| d.device_id == device_id).ok_or_else(|| anyhow!("unknown device"))?.send_counter;
        let counter = proto::next_counter(last, now);
        let key = self.keys_for(device_id)?.m2d.clone();
        let ct = proto::seal(key.as_ref(), Dir::M2d, &mac_id, device_id, counter, &env)?;
        if let Some(d) = self.saved.devices.iter_mut().find(|d| d.device_id == device_id) {
            d.send_counter = counter;
        }
        let (c, h) = (counter.to_string(), proto::sha256_hex(&ct));
        self.call(relay, "send", &[&mac_id, device_id, "m2d", &c, &h], json!({"macId": mac_id, "deviceId": device_id, "dir": "m2d", "counter": counter, "ciphertext": ct}), now)?;
        Ok(())
    }

    fn record(&mut self, host: &dyn Host, a: Action) {
        if let Some(dir) = &self.dir {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("remote-actions.jsonl"))
                && let Ok(line) = serde_json::to_string(&a)
            {
                let _ = writeln!(f, "{line}");
            }
        }
        self.actions.push(a);
        if self.actions.len() > MAX_ACTIONS {
            self.actions.remove(0);
        }
        host.changed();
    }

    /// One answer of the live `macInbox` query: claims for the open pairing, the devices' last-seen times, and the
    /// devices' messages (each handled at most once, then acknowledged so the relay deletes it).
    /// `clock`: read anew for each message, as handling one can take a while and the next must still be fresh then.
    pub fn handle_inbox(&mut self, relay: &dyn RelayApi, host: &dyn Host, inbox: &Value, clock: &dyn Fn() -> u64) {
        let now = clock();
        if let Some(cs) = inbox.get("claims").and_then(Value::as_array) {
            let had = self.pairing.as_ref().is_some_and(|p| p.claim.is_some());
            for c in cs {
                if let Ok(c) = serde_json::from_value::<Claim>(c.clone()) {
                    self.on_claim(c, now);
                }
            }
            if !had && self.pairing.as_ref().is_some_and(|p| p.claim.is_some()) {
                host.changed();
            }
        }
        self.note_devices(inbox);
        let mut msgs: Vec<&Value> = inbox.get("messages").and_then(Value::as_array).map(|a| a.iter().collect()).unwrap_or_default();
        msgs.sort_by_key(|m| m.get("counter").and_then(Value::as_f64).unwrap_or(0.0) as u64);
        let mut acks: HashMap<String, u64> = HashMap::new();
        for m in msgs {
            let (Some(device_id), Some(counter), Some(ct)) = (m.get("deviceId").and_then(Value::as_str), m.get("counter").and_then(Value::as_f64), m.get("ciphertext").and_then(Value::as_str)) else { continue };
            let counter = counter as u64;
            let queued = m.get("createdAt").and_then(Value::as_f64).unwrap_or(0.0) as u64;
            let a = acks.entry(device_id.to_string()).or_default();
            *a = (*a).max(counter);
            self.take_message(relay, host, device_id, counter, ct, queued, clock());
        }
        let now = clock();
        for (device_id, up_to) in acks {
            let m = self.mac_id().to_string();
            let u = up_to.to_string();
            let _ = self.call(relay, "ack", &[&m, &device_id, "d2m", &u], json!({"macId": m, "deviceId": device_id, "dir": "d2m", "upTo": up_to}), now);
        }
        self.save();
    }

    /// The relay's `macDevices` answer (or any with a `devices` list): when it last saw each device.
    pub fn note_devices(&mut self, v: &Value) {
        if let Some(ds) = v.get("devices").and_then(Value::as_array) {
            for d in ds {
                if let (Some(id), Some(t)) = (d.get("deviceId").and_then(Value::as_str), d.get("lastSeen").and_then(Value::as_f64)) {
                    self.seen.insert(id.to_string(), t as u64);
                    // Minor 3 (a relay before it says nothing: no push).
                    if d.get("push").and_then(Value::as_bool) == Some(true) {
                        self.push_on.insert(id.to_string());
                    } else {
                        self.push_on.remove(id);
                    }
                }
            }
        }
    }

    fn refuse(&mut self, host: &dyn Host, device_id: &str, detail: &str, now: u64) {
        let device = self.saved.devices.iter().find(|d| d.device_id == device_id).map(|d| d.name.clone()).unwrap_or_else(|| "a removed device".into());
        self.record(host, Action { at: now, device_id: device_id.into(), device, kind: "refused".into(), session: None, detail: detail.into(), ok: false });
    }

    /// One message from a device: refused unless the device is on the Mac's list, its counter is new, it decrypts,
    /// and it is fresh. Returns whether it was acted on.
    pub fn take_message(&mut self, relay: &dyn RelayApi, host: &dyn Host, device_id: &str, counter: u64, ct: &str, queued: u64, now: u64) -> bool {
        let Some(hw) = self.saved.devices.iter().find(|d| d.device_id == device_id).map(|d| d.recv_high_water) else {
            self.refuse(host, device_id, "a message from a device that is not paired", now);
            return false;
        };
        if counter <= hw {
            // Already handled (the live query shows a message until it is acknowledged), or replayed.
            return false;
        }
        let mac_id = self.mac_id().to_string();
        let Ok(key) = self.keys_for(device_id).map(|k| k.d2m.clone()) else { return false };
        let Ok(pt) = proto::open(key.as_ref(), Dir::D2m, &mac_id, device_id, counter, ct) else {
            self.refuse(host, device_id, "a message that does not decrypt", now);
            return false;
        };
        if let Some(d) = self.saved.devices.iter_mut().find(|d| d.device_id == device_id) {
            d.recv_high_water = counter;
            d.last_seen = d.last_seen.max(now);
        }
        let Ok(env) = serde_json::from_slice::<Envelope>(&pt) else { return false };
        if env.v != proto::VERSION {
            return false;
        }
        self.dispatch(relay, host, device_id, env, queued, now)
    }

    fn reply(&mut self, relay: &dyn RelayApi, device_id: &str, of: &str, t: &str, r: Result<Value, String>, now: u64) {
        let b = match r {
            Ok(extra) => {
                let mut b = json!({"of": of, "t": t, "ok": true});
                if let Value::Object(m) = extra {
                    b.as_object_mut().unwrap().extend(m);
                }
                b
            }
            Err(e) => json!({"of": of, "t": t, "ok": false, "error": e}),
        };
        let _ = self.send_to(relay, device_id, "result", b, now);
    }

    fn snapshot_to(&mut self, relay: &dyn RelayApi, host: &dyn Host, device_id: &str, now: u64) {
        let mut sessions = host.sessions();
        sessions.sort_by(|a, b| b.last_activity.cmp(&a.last_activity));
        sessions.truncate(MAX_SESSIONS);
        let needs: Vec<Value> = host.needs().iter().map(|n| self.need_for(device_id, n)).collect();
        let projects: Vec<Value> = host.projects().into_iter().map(|p| json!({"id": p.id, "name": p.name})).collect();
        let _ = self.send_to(relay, device_id, "snapshot", json!({"sessions": sessions, "needs": needs, "minor": proto::MINOR}), now);
        let _ = self.send_to(relay, device_id, "projects", json!({"projects": projects}), now);
        self.send_always(relay, device_id, now);
        if self.minor.get(device_id).copied().unwrap_or(0) >= 1 {
            let o = host.options();
            if !o.is_null() {
                let _ = self.send_to(relay, device_id, "options", o, now);
            }
            let o = host.overview();
            if !o.is_null() {
                let _ = self.send_to(relay, device_id, "overview", o, now);
            }
        }
    }

    /// The chat a device watches, from the start (`reset`) or after its cursor, packed into messages.
    fn send_chat(&mut self, relay: &dyn RelayApi, host: &dyn Host, device_id: &str, now: u64, reset: bool) -> Result<(), String> {
        let Some(w) = self.watches.get(device_id) else { return Ok(()) };
        let (session, since) = (w.session.clone(), if reset { None } else { w.cursor });
        let v = host.chat_view(&session, since, self.minor_of(device_id) >= 3)?;
        let meta = if v.meta.is_null() { String::new() } else { v.meta.to_string() };
        let meta_changed = reset || w.meta != meta;
        let changed = reset || !v.items.is_empty() || v.live != w.live || meta_changed;
        if let Some(w) = self.watches.get_mut(device_id) {
            w.cursor = Some(v.cursor);
            w.live = v.live.clone();
            w.checked = now;
            w.meta = meta;
        }
        if !changed {
            return Ok(());
        }
        let groups = live::pack(v.items);
        let n = groups.len();
        for (i, items) in groups.into_iter().enumerate() {
            let last = i + 1 == n;
            let mut b = json!({"session": session, "items": items, "cursor": v.cursor, "reset": reset && i == 0});
            if last {
                b["live"] = v.live.clone();
                if meta_changed && !v.meta.is_null() && self.minor.get(device_id).copied().unwrap_or(0) >= 2 {
                    b["meta"] = v.meta.clone();
                }
            } else {
                b["more"] = json!(true);
            }
            let _ = self.send_to(relay, device_id, "chat", b, now);
        }
        Ok(())
    }

    fn dispatch(&mut self, relay: &dyn RelayApi, host: &dyn Host, device_id: &str, env: Envelope, queued: u64, now: u64) -> bool {
        let t = env.t.as_str();
        let acting = matches!(t, "answer" | "send" | "stop" | "start" | "upload" | "note" | "set_model" | "transcribe" | "enrol_always" | "enrol_always_key");
        if acting && rules::expired(env.at, queued, now) {
            self.refuse(host, device_id, &format!("an expired {t} (older than 60 seconds)"), now);
            self.reply(relay, device_id, &env.id, t, Err("expired".into()), now);
            return false;
        }
        let name = self.saved.devices.iter().find(|d| d.device_id == device_id).map(|d| d.name.clone()).unwrap_or_default();
        // Any fresh message means the app is open on the phone (minor 3's push stays quiet), but for the one that
        // says it is closing.
        if !rules::expired(env.at, queued, now) {
            // When it was said, by the earliest of the three clocks.
            let sent = env.at.min(now).min(if queued > 0 { queued } else { now });
            self.planner.heard(device_id, t == "presence" && env.b.get("active").and_then(Value::as_bool) == Some(false), sent);
            // It gives its token to the relay, not here: these are when it may have.
            self.ask_devices |= matches!(t, "hello" | "presence" | "push_prefs") && !self.push_on.contains(device_id);
        }
        match t {
            "hello" | "get_snapshot" => {
                if t == "hello" {
                    let m = env.b.get("minor").and_then(Value::as_u64).unwrap_or(0).min(u32::MAX as u64) as u32;
                    self.minor.insert(device_id.to_string(), m);
                }
                self.snapshot_to(relay, host, device_id, now);
                true
            }
            // Minor 1: a chat's live view while the phone shows it (a lease, renewed every 10 s or so).
            "watch" | "unwatch" | "watch_device" | "unwatch_device" | "get_image" => self.view_command(relay, host, device_id, &env, &name, now),
            "upload" => {
                if !self.limiter.allow(device_id, "upload", now) {
                    self.refuse(host, device_id, "too many image parts in a minute", now);
                    self.reply(relay, device_id, &env.id, t, Err("rate_limited".into()), now);
                    return false;
                }
                let upload = env.b.get("upload").and_then(Value::as_str).unwrap_or("").to_string();
                match self.uploads.take(device_id, &env.b, now) {
                    Ok(live::Step::More) => true,
                    Ok(live::Step::Done(img)) if img.kind == live::Kind::Audio => {
                        // A recording: kept here (in memory) until its `transcribe`, never stored as an attachment.
                        let kb = img.bytes.len().div_ceil(1024);
                        self.recordings.retain(|_, (_, _, at)| now.saturating_sub(*at) < live::OPEN_MS);
                        self.recordings.insert((device_id.to_string(), img.id.clone()), (img.bytes, img.mime, now));
                        self.record(host, Action { at: now, device_id: device_id.into(), device: name, kind: "upload".into(), session: None, detail: format!("sent a recording to transcribe ({kb} KB)"), ok: true });
                        self.reply(relay, device_id, &env.id, t, Ok(json!({"upload": upload})), now);
                        true
                    }
                    Ok(live::Step::Done(img)) => {
                        let kb = img.bytes.len().div_ceil(1024);
                        let r = host.store_image(&img);
                        let ok = r.is_ok();
                        let what = if img.kind == live::Kind::File { "a file" } else { "an image" };
                        let detail = match &r {
                            Ok(_) => format!("sent {what} ({kb} KB)"),
                            Err(e) => format!("{} refused: {e}", if img.kind == live::Kind::File { "file" } else { "image" }),
                        };
                        if let Ok(a) = &r {
                            self.uploaded.retain(|_, (_, at)| now.saturating_sub(*at) < live::DONE_MS);
                            self.uploaded.insert((device_id.to_string(), img.id.clone()), (a.clone(), now));
                        }
                        self.record(host, Action { at: now, device_id: device_id.into(), device: name, kind: "upload".into(), session: None, detail, ok });
                        self.reply(relay, device_id, &env.id, t, r.map(|_| json!({"upload": upload})), now);
                        ok
                    }
                    Err(e) => {
                        self.record(host, Action { at: now, device_id: device_id.into(), device: name, kind: "upload".into(), session: None, detail: format!("upload refused: {e}"), ok: false });
                        self.reply(relay, device_id, &env.id, t, Err(e), now);
                        false
                    }
                }
            }
            "ack" => true,
            // Minor 3: the app is open (every 30 s) or closing. It says its minor too, so a Mac restarted meanwhile
            // knows what this phone takes without waiting for its next `hello`.
            "presence" => {
                if let Some(m) = env.b.get("minor").and_then(Value::as_u64)
                    && !self.minor.contains_key(device_id)
                    && env.b.get("active").and_then(Value::as_bool) != Some(false)
                {
                    self.minor.insert(device_id.to_string(), m.min(u32::MAX as u64) as u32);
                    self.snapshot_to(relay, host, device_id, now);
                }
                true
            }
            // Minor 3: what to notify this phone of.
            "push_prefs" => {
                let want = |k: &str| env.b.get(k).and_then(Value::as_bool).unwrap_or(true);
                let (n, f) = (want("needs"), want("done"));
                if let Ok(d) = self.device_mut(device_id) {
                    (d.push_needs, d.push_done) = (n, f);
                }
                for (on, kind) in [(n, push::Kind::Need), (f, push::Kind::Done)] {
                    if !on {
                        self.planner.unwanted(device_id, kind);
                    }
                }
                self.save();
                self.reply(relay, device_id, &env.id, t, Ok(json!({})), now);
                true
            }
            // Minor 3: the phone asks to use a key for always allow (it waits for the click here), in two steps, or
            // gives it up, which no limit on asking may hold back.
            "enrol_always" => {
                let r = if self.limiter.allow(device_id, "enrol", now) { self.enrol(device_id, &env.b, now) } else { Err("rate_limited".into()) };
                let ok = r.is_ok();
                match &r {
                    Ok(c) => {
                        let _ = self.send_to(relay, device_id, "always_challenge", c.clone(), now);
                    }
                    Err(e) => self.refuse(host, device_id, &format!("always allow change refused: {e}"), now),
                }
                self.reply(relay, device_id, &env.id, t, r.map(|_| json!({})), now);
                ok
            }
            "enrol_always_key" | "unenrol_always" => {
                let (r, what) = if t == "enrol_always_key" {
                    (self.enrol_key(device_id, &env.b, now), "asked to turn on always allow (confirm it in Settings > Remote)")
                } else if env.b.get("pending").and_then(Value::as_bool) == Some(true) {
                    // Only what waits for the click: a key in force stays.
                    self.challenges.remove(device_id);
                    self.requests.remove(device_id);
                    (Ok(()), "cancelled its request to turn on always allow")
                } else {
                    (self.always_off(device_id).map_err(|e| e.to_string()), "turned off always allow")
                };
                let ok = r.is_ok();
                let detail = r.as_ref().map_or_else(|e| format!("always allow change refused: {e}"), |_| what.to_string());
                self.record(host, Action { at: now, device_id: device_id.into(), device: name, kind: "always".into(), session: None, detail, ok });
                self.reply(relay, device_id, &env.id, t, r.map(|_| json!({})), now);
                self.send_always(relay, device_id, now);
                ok
            }
            "get_chat" => {
                let s = env.b.get("session").and_then(Value::as_str).unwrap_or("").to_string();
                let n = env.b.get("n").and_then(Value::as_u64).unwrap_or(30).min(50) as usize;
                match host.chat_tail(&s, n) {
                    Ok(items) => {
                        let _ = self.send_to(relay, device_id, "chat_tail", json!({"session": s, "items": items}), now);
                    }
                    Err(e) => self.reply(relay, device_id, &env.id, t, Err(e), now),
                }
                true
            }
            "transcribe" => {
                if !self.limiter.allow(device_id, "transcribe", now) {
                    self.refuse(host, device_id, "too many recordings in a minute", now);
                    self.reply(relay, device_id, &env.id, t, Err("rate_limited".into()), now);
                    return false;
                }
                let id = env.b.get("upload").and_then(Value::as_str).unwrap_or("").to_string();
                let session = env.b.get("session").and_then(Value::as_str).map(str::to_string);
                let r = match self.recordings.remove(&(device_id.to_string(), id)) {
                    None => Err("a recording that hasn't arrived (or has expired): record it again".to_string()),
                    Some((audio, mime, _)) => host.transcribe(Transcribe { device: device_id.to_string(), of: env.id.clone(), session: session.clone(), audio, mime }),
                };
                let ok = r.is_ok();
                let detail = match &r {
                    Ok(()) => "asked for a transcription".to_string(),
                    Err(e) => format!("transcription refused: {e}"),
                };
                self.record(host, Action { at: now, device_id: device_id.into(), device: name, kind: "transcribe".into(), session, detail, ok });
                // Done: the answer comes from the app's outbox when the dictation finishes.
                if let Err(e) = r {
                    self.reply(relay, device_id, &env.id, t, Err(e), now);
                }
                ok
            }
            "answer" | "send" | "stop" | "start" | "note" | "set_model" => {
                let kind: &'static str = match t {
                    "answer" => "answer",
                    "send" => "send",
                    "stop" => "stop",
                    "note" => "note",
                    "set_model" => "set_model",
                    _ => "start",
                };
                if !self.limiter.allow(device_id, kind, now) {
                    self.refuse(host, device_id, &format!("too many {t} commands in a minute"), now);
                    self.reply(relay, device_id, &env.id, t, Err("rate_limited".into()), now);
                    return false;
                }
                let (session, detail, r) = self.act(host, device_id, kind, &env.b, &name, now);
                for (d, id) in std::mem::take(&mut self.resend) {
                    if let Some(n) = host.needs().iter().find(|n| n.id == id) {
                        let v = self.need_for(&d, n);
                        let _ = self.send_to(relay, &d, "need", v, now);
                    }
                }
                let ok = r.is_ok();
                self.record(host, Action { at: now, device_id: device_id.into(), device: name, kind: kind.into(), session, detail, ok });
                self.reply(relay, device_id, &env.id, t, r, now);
                ok
            }
            // Unknown types are ignored, so either side can be newer.
            _ => false,
        }
    }

    /// The images a `send` or `start` names: this device's own finished uploads, each used once.
    fn attachments_of(&mut self, device_id: &str, b: &Value) -> Result<Vec<Value>, String> {
        let ids = rules::check_attachments(b)?;
        let mut out = Vec::new();
        for id in &ids {
            let k = (device_id.to_string(), id.clone());
            let (a, _) = self.uploaded.get(&k).ok_or("an image that hasn't arrived (or has expired): send it again")?;
            out.push(a.clone());
        }
        for id in ids {
            self.uploaded.remove(&(device_id.to_string(), id));
        }
        Ok(out)
    }

    /// Minor 1's views: a chat's live view, a device panel's frames, an image of a chat. Reads only; each reaches
    /// only chats coool runs. A new frame stream is recorded (view only, but the person sees it was watched).
    fn view_command(&mut self, relay: &dyn RelayApi, host: &dyn Host, device_id: &str, env: &Envelope, name: &str, now: u64) -> bool {
        let t = env.t.as_str();
        let b = &env.b;
        if matches!(t, "unwatch" | "unwatch_device") {
            if t == "unwatch" {
                self.watches.remove(device_id);
            } else {
                self.frames.remove(device_id);
            }
            return true;
        }
        let kind: &'static str = if t == "get_image" { "get_image" } else { "watch" };
        if !self.limiter.allow(device_id, kind, now) {
            self.reply(relay, device_id, &env.id, t, Err("rate_limited".into()), now);
            return false;
        }
        let raw = b.get("session").and_then(Value::as_str).unwrap_or("");
        let session = match self.known_chat(host, Some(raw)) {
            Ok(s) => s,
            // A chat started a moment ago is `chat:<n>` until the Mac lists it; the app checks it is one it runs.
            Err(_) if raw.strip_prefix("chat:").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) => raw.to_string(),
            Err(e) => {
                self.reply(relay, device_id, &env.id, t, Err(e), now);
                return false;
            }
        };
        match t {
            "watch" => {
                let same = self.watches.get(device_id).is_some_and(|w| w.session == session);
                if same {
                    if let Some(w) = self.watches.get_mut(device_id) {
                        w.until = now + live::LEASE_MS;
                    }
                    // A renewal with `reset` asks for the whole view again (the phone lost track).
                    if b.get("reset").and_then(Value::as_bool) != Some(true) {
                        return true;
                    }
                }
                self.watches.insert(device_id.to_string(), Watch { session, until: now + live::LEASE_MS, cursor: None, live: Value::Null, checked: now, meta: String::new() });
                if let Err(e) = self.send_chat(relay, host, device_id, now, true) {
                    self.watches.remove(device_id);
                    self.reply(relay, device_id, &env.id, t, Err(e), now);
                    return false;
                }
                true
            }
            "watch_device" => {
                let device = b.get("device").and_then(Value::as_str).unwrap_or("");
                if !matches!(device, "browser" | "simulator" | "mac") {
                    self.reply(relay, device_id, &env.id, t, Err("unknown device panel".into()), now);
                    return false;
                }
                let renew = self.frames.get(device_id).is_some_and(|f| f.session == session && f.device == device);
                if renew {
                    if let Some(f) = self.frames.get_mut(device_id) {
                        f.until = now + live::LEASE_MS;
                    }
                } else {
                    let label = match device {
                        "browser" => "the Browser panel",
                        "simulator" => "the iPhone simulator",
                        _ => "the sandbox Mac",
                    };
                    self.record(host, Action { at: now, device_id: device_id.into(), device: name.into(), kind: "watch".into(), session: Some(session.clone()), detail: format!("watched {label} (view only)"), ok: true });
                    self.frames.insert(device_id.to_string(), FrameWatch { session, device: device.into(), until: now + live::LEASE_MS, at: 0, seq: 0, hash: String::new() });
                }
                true
            }
            _ => {
                let key = b.get("key").and_then(Value::as_str).unwrap_or("").to_string();
                let Some(added) = self.saved.devices.iter().find(|d| d.device_id == device_id).map(|d| d.added) else { return false };
                self.images.push(ImageJob { session, key, device: device_id.into(), added, of: env.id.clone() });
                true
            }
        }
    }

    /// The pictures asked for since. Getting one can take seconds (decoders read files an agent made), so
    /// [`Host::chat_image`] is called for them elsewhere, without the engine, and [`Self::image_ready`] sends them.
    pub fn take_images(&mut self) -> Vec<ImageJob> {
        std::mem::take(&mut self.images)
    }

    /// A picture is there, or why it isn't: sent only if the phone that asked is still paired.
    pub fn image_ready(&mut self, relay: &dyn RelayApi, j: &ImageJob, r: Result<Vec<u8>, String>, now: u64) {
        if !self.saved.enabled || !self.saved.devices.iter().any(|d| d.device_id == j.device && d.added == j.added) {
            return;
        }
        match r {
            Ok(bytes) => {
                for c in live::chunks(&bytes, &json!({"session": j.session, "key": j.key})) {
                    let _ = self.send_to(relay, &j.device, "image", c, now);
                }
            }
            Err(e) => self.reply(relay, &j.device, &j.of, "get_image", Err(e), now),
        }
        self.save();
    }

    /// Whether the relay's list of devices should be read again now rather than at its next turn.
    pub fn wants_devices(&mut self) -> bool {
        std::mem::take(&mut self.ask_devices)
    }

    /// Minor 1, every tick: the chats and device panels the phones look at, and the overview when it changed.
    fn tick_views(&mut self, relay: &dyn RelayApi, host: &dyn Host, active: &[String], now: u64) {
        self.watches.retain(|_, w| w.until > now);
        self.frames.retain(|_, f| f.until > now);
        let watching: Vec<String> = self.watches.iter().filter(|(_, w)| now.saturating_sub(w.checked) >= live::CHAT_TICK_MS).map(|(d, _)| d.clone()).collect();
        for d in watching {
            if self.send_chat(relay, host, &d, now, false).is_err() {
                self.watches.remove(&d);
            }
        }
        let due: Vec<String> = self.frames.iter().filter(|(_, f)| now.saturating_sub(f.at) >= live::FRAME_MS).map(|(d, _)| d.clone()).collect();
        for d in due {
            let Some(f) = self.frames.get_mut(&d) else { continue };
            f.at = now;
            let (session, device) = (f.session.clone(), f.device.clone());
            match host.device_frame(&session, &device) {
                Ok(Some(jpeg)) if jpeg.len() <= live::MAX_FRAME => {
                    let h = proto::sha256_hex(&proto::b64u(&jpeg));
                    let Some(f) = self.frames.get_mut(&d) else { continue };
                    if f.hash == h {
                        continue;
                    }
                    f.hash = h;
                    f.seq += 1;
                    let seq = f.seq;
                    let _ = self.send_to(relay, &d, "frame", json!({"session": session, "device": device, "seq": seq, "data": proto::b64u(&jpeg)}), now);
                }
                Ok(_) => {}
                Err(e) => {
                    let _ = self.send_to(relay, &d, "frame", json!({"session": session, "device": device, "error": e}), now);
                    self.frames.remove(&d);
                }
            }
        }
        if now.saturating_sub(self.overview.1) >= OVERVIEW_MS {
            self.overview.1 = now;
            let o = host.overview();
            let s = o.to_string();
            if !o.is_null() && s != self.overview.0 {
                self.overview.0 = s;
                let to: Vec<String> = active.iter().filter(|d| self.minor.get(*d).copied().unwrap_or(0) >= 1).cloned().collect();
                for d in to {
                    let _ = self.send_to(relay, &d, "overview", o.clone(), now);
                }
            }
        }
    }

    /// The four commands that act, after the checks: (session, what, outcome).
    fn act(&mut self, host: &dyn Host, device_id: &str, kind: &str, b: &Value, by: &str, now: u64) -> (Option<String>, String, Result<Value, String>) {
        let session = b.get("session").and_then(Value::as_str).map(str::to_string);
        match kind {
            "answer" => {
                let id = b.get("need").and_then(Value::as_str).unwrap_or("");
                let Some(need) = host.needs().into_iter().find(|n| n.id == id) else {
                    return (None, "answer to a request that is no longer pending".into(), Err("no such request".into()));
                };
                let always = b.get("choice").and_then(Value::as_str) == Some("always");
                let same = rules::check_same(&need, b);
                let changed = same.is_err();
                let checked = same.and_then(|_| if always { self.check_always(&need, device_id, b, now) } else { rules::check_answer(&need, b) });
                let r = checked.and_then(|a| {
                    host.answer(&need, &a, by)?;
                    Ok(a)
                });
                if changed || (always && r.is_err()) {
                    // Still pending: with a new nonce if that one was spent, or as it is now.
                    self.resend.push((device_id.to_string(), need.id.clone()));
                }
                let what = match &r {
                    Ok(Answer::Always(rule)) => format!("chose “{}” (Face ID or Touch ID)", rule.label),
                    Ok(Answer::AllowOnce) => format!("allowed {}", need.tool),
                    Ok(Answer::Deny) => format!("denied {}", need.tool),
                    Ok(Answer::Picks(_)) => "answered a question".into(),
                    Ok(Answer::KeepPlanning(_)) => "asked to keep planning".into(),
                    Err(e) => format!("answer refused: {e}"),
                };
                (Some(need.session.clone()), what, r.map(|_| json!({})))
            }
            "send" => {
                let r = (|| {
                    let text = rules::check_text(b)?;
                    let how = rules::check_delivery(b)?;
                    let atts = self.attachments_of(device_id, b)?;
                    let s = self.known_chat(host, session.as_deref())?;
                    let note = host.send(&s, &text, how, &atts, by)?;
                    Ok::<_, String>((how, atts.len(), note))
                })();
                let what = match &r {
                    Ok((Delivery::Next, _, _)) => "sent a note for the next step".to_string(),
                    Ok((Delivery::Interrupt, _, _)) => "interrupted and sent a message".to_string(),
                    Ok((_, 0, _)) => "sent a message".to_string(),
                    Ok((_, n, _)) => format!("sent a message with {n} attachment{}", if *n == 1 { "" } else { "s" }),
                    Err(e) => format!("send refused: {e}"),
                };
                (session, what, r.map(|(_, _, note)| note.map(|n| json!({"note": n})).unwrap_or_else(|| json!({}))))
            }
            "note" => {
                let r = rules::check_note(b).and_then(|n| {
                    let s = self.known_chat(host, session.as_deref())?;
                    host.note(&s, &n, by)?;
                    Ok(n)
                });
                let what = match &r {
                    Ok(n) if n.now => "delivered a queued note now".to_string(),
                    Ok(_) => "removed a queued note".to_string(),
                    Err(e) => format!("note refused: {e}"),
                };
                (session, what, r.map(|_| json!({})))
            }
            "set_model" => {
                let r = self.known_chat(host, session.as_deref()).and_then(|s| {
                    let m = rules::check_set_model(b, &host.chat_models(&s))?;
                    host.set_model(&s, &m, by)?;
                    Ok(m)
                });
                let what = match &r {
                    Ok(m) => format!("switched the model to {m}"),
                    Err(e) => format!("model switch refused: {e}"),
                };
                (session, what, r.map(|m| json!({"model": m})))
            }
            "stop" => {
                let r = self.known_chat(host, session.as_deref()).and_then(|s| host.stop(&s, by));
                (session, "stopped the chat".into(), r.map(|_| json!({})))
            }
            _ => {
                let projects = host.projects();
                match rules::check_start_with(b, &projects, |cli| host.default_mode(cli), |cli| host.models(cli)) {
                    Ok(s) => {
                        let what = format!("started a chat in {} ({}{})", s.project.name, s.mode, s.model.as_deref().map(|m| format!(", {m}")).unwrap_or_default());
                        let r = self.attachments_of(device_id, &json!({"attachments": s.attachments})).and_then(|atts| host.start(&s, &atts, by)).map(|id| json!({"session": id, "mode": s.mode, "model": s.model}));
                        (r.as_ref().ok().and_then(|v| v["session"].as_str().map(str::to_string)), what, r)
                    }
                    Err(e) => (None, format!("start refused: {e}"), Err(e)),
                }
            }
        }
    }

    fn known_chat(&self, host: &dyn Host, session: Option<&str>) -> Result<String, String> {
        let s = session.ok_or("missing session")?;
        match host.sessions().into_iter().find(|x| x.id == s) {
            Some(x) if x.chat => Ok(x.id),
            Some(_) => Err("only chats coool runs can be reached from the phone".into()),
            None => Err("no such session".into()),
        }
    }

    /// Sends what changed since the last tick (`session`, `need`, `need_gone`) to the devices in use.
    pub fn tick(&mut self, relay: &dyn RelayApi, host: &dyn Host, now: u64) {
        if self.unsaved.is_some() {
            self.save();
            if self.unsaved.is_none() {
                host.changed();
            }
        }
        // Asked first: what is read after a yes is all of it.
        let ready = host.ready();
        let sessions: HashMap<String, SessionInfo> = host.sessions().into_iter().map(|s| (s.id.clone(), s)).collect();
        let needs: HashMap<String, Need> = host.needs().into_iter().map(|n| (n.id.clone(), n)).collect();
        self.nonces.retain(|id, _| needs.contains_key(id));
        self.tick_push(relay, host, &sessions, &needs, ready, now);
        let mut out: Vec<(&str, Value)> = Vec::new();
        // (the request, whether it is new rather than one the Mac says something else about now)
        let mut new_needs: Vec<(Need, bool)> = Vec::new();
        for (id, s) in &sessions {
            if self.last_sessions.get(id) != Some(s) {
                out.push(("session", json!(s)));
            }
        }
        for id in self.last_sessions.keys() {
            if !sessions.contains_key(id) {
                out.push(("session", json!({"id": id, "gone": true})));
            }
        }
        for (id, n) in &needs {
            let was = self.last_needs.get(id);
            if was != Some(n) {
                new_needs.push((n.clone(), was.is_none()));
            }
        }
        for id in self.last_needs.keys() {
            if !needs.contains_key(id) {
                out.push(("need_gone", json!({"id": id})));
            }
        }
        self.last_sessions = sessions;
        self.last_needs = needs;
        let active: Vec<String> = self.saved.devices.iter().filter(|d| now.saturating_sub(self.seen.get(&d.device_id).copied().unwrap_or(0).max(d.last_seen)) < ACTIVE_MS).map(|d| d.device_id.clone()).collect();
        self.tick_views(relay, host, &active, now);
        for (d, t, b) in host.outbox() {
            if self.saved.devices.iter().any(|x| x.device_id == d) {
                let _ = self.send_to(relay, &d, &t, b, now);
            }
        }
        if out.is_empty() && new_needs.is_empty() {
            return;
        }
        for d in active {
            for (n, new) in &new_needs {
                // Minor 3: also when the Mac's words about it came later, or what it signs would no longer be what
                // the Mac checks. Phones before it get a request once, as they always did.
                if !new && self.minor_of(&d) < 3 {
                    continue;
                }
                let v = self.need_for(&d, n);
                let _ = self.send_to(relay, &d, "need", v, now);
            }
            for (t, b) in &out {
                let _ = self.send_to(relay, &d, t, b.clone(), now);
            }
        }
        self.save();
    }

    #[cfg(test)]
    pub fn reset_limits(&mut self) {
        self.limiter = Limiter::default();
    }
    #[cfg(test)]
    pub fn sign_pub(&self) -> String {
        self.identity.sign_pub()
    }

    pub fn now() -> u64 {
        now_ms()
    }
}
