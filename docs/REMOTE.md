# coool Remote: design

Status: steps 1 and 2 built (the relay, the Mac side, a command-line stand-in phone, the iPhone app); TestFlight is next. This file is the contract between the three parts (relay, Mac app, iPhone app). Where building refined the first design, the change is marked **Changed in step 1** or **Changed in step 2**.

Where things live: the relay is `remote/relay/` (Convex), the Mac side `crates/remote/` (protocol, rules, engine) and `app/src-tauri/src/remote.rs` (the app's side and Settings > Remote's commands), the stand-in phone `remote/phone/` (`src/protocol.mjs` is the reference the iPhone app follows; `crates/remote/tests/vectors.json` holds fixed-input results both implementations must reproduce), the end-to-end runs `remote/e2e/run.sh` (dev deployment, real Claude) and `remote/e2e/sandbox.sh` (minor 3, all of it in the sandbox Mac: the relay's functions on a local Convex backend, stand-ins for Claude Code, the phone and Apple's push service); the iPhone app `remote/ios/` (its protocol module `remote/ios/RemoteProtocol/` reproduces the same vectors; its end-to-end run `remote/ios/e2e/run.sh`).

## What it is

An iPhone app that watches and steers the coool running on your Mac, from anywhere. First version:

- See every session and its state, live.
- See, live while the app is open, when an agent needs you.
- Allow or deny a permission request, answer a question, approve a plan.
- Send a message to a chat, stop a chat.
- Start a new chat in a project folder the Mac already knows.

Not in the first version: accounts and sign-in, a terminal, file browsing, the device panels, changing settings, Bypass / full-access modes. "Always allow" answers and push notifications came with minor 3 (below). Minor 1 (below) adds a live chat view, Mission control, usage, diffs and plans, images both ways, view-only device pictures, and starting with a model and an asking mode.

## Decisions

1. **Pair by QR, no account.** The Mac shows a QR code; the phone scans it once. That pairing is the identity. Accounts can be layered on later (several Macs, a web client) without changing the message format.
2. **It works away from home through a relay.** The QR code is only the introduction. Afterwards both sides connect outwards to the relay; the Mac opens no ports and needs no router setup.
3. **The relay is a Convex project you deploy yourself** (see "Your own relay"). The app has no built-in relay.
4. **End-to-end encrypted.** The relay stores and forwards ciphertext. It never sees session titles, prompts, commands, paths, answers or the phone's name. It knows: which Mac id talks to which device id, when, and message sizes; and, for a phone with notifications on, its Apple push token and when it was notified.
5. **Off by default.** Nothing connects to the relay until the user turns Remote on in Settings and pairs a phone.

## Your own relay

coool ships with no relay. Remote is a self-hosted feature: it appears in Settings only on a Mac that names a relay,
and each person who wants it runs their own (a free Convex project is enough for one person).

1. In `remote/relay`: `npm ci`, then `npx convex deploy` into a Convex project of yours.
2. Make it private: `npx convex env set RELAY_ACCESS "$(openssl rand -hex 32)" --prod`. With that variable set, the
   relay refuses any Mac it hasn't seen unless the Mac presents the same value.
3. On the Mac, write `~/Library/Application Support/coool/remote/relay.json` (mode 600):
   `{"relay": "https://<your-deployment>.convex.cloud", "access": "<the same value>"}`.
4. For push notifications (optional), set the relay's Apple key: see "Push notifications" below.
5. Restart coool. Settings > Remote appears. The iPhone app (`remote/ios`) learns the relay from the pairing code.

The access key only gates who may use the relay. It is not part of the encryption: the relay can't read messages
with or without it.

## Threat model

Remote can run commands on the Mac (by approving them or starting chats), so it is treated as a remote-control channel, not a notification feature.

| Attacker | Must not be able to |
|---|---|
| The relay operator, or someone who breaches the relay | Read anything, forge a message either way, replay an old approval |
| Someone who photographs the QR code later | Pair (the code is single-use and expires in 2 minutes) |
| Someone on the network | Read, alter or replay traffic |
| A lost or stolen phone | Keep access after the Mac revokes that device |
| A second device that pairs silently | Exist: every pairing needs a confirm click on the Mac with a matching 6-digit code |

| Someone holding the unlocked, paired phone, or its stored keys | Make a lasting permission (minor 3: that needs the owner's face or finger each time), or have a key of their own confirmed by matching the code the owner compares |
| Apple, or someone who sees a notification | Learn anything but that a chat needs you or finished |

Out of scope: an attacker who already runs code as the user on the Mac. Someone with the unlocked phone in hand can do
what the app does without Face ID (allow once, send, start a chat in an asking mode) until the Mac removes the device.

## Pairing

All HKDF calls below are HKDF-SHA256 with salt `coool-remote/1` and info `coool-remote/1 <label>`; transcripts are their parts joined by newlines.

1. Mac creates a long-term identity on first enable: an X25519 key (encryption) and an Ed25519 key (signing), private halves in the macOS Keychain. Its `macId` is a random 128-bit id. It registers with the relay (`registerMac`); the first registration of a `macId` wins.
   As built: a generic password, service `coool-remote-identity`, account `coool`, value `v1.<x25519 private>.<ed25519 seed>` (base64url), written through `/usr/bin/security -i` on stdin as `crates/core/src/insights.rs` does, so the key never appears in a process's arguments and reading it never raises a prompt. The known weakness of that pattern applies: the item trusts `/usr/bin/security`, so any process running as the user can read it (the out-of-scope attacker). Self-tests keep the key in a file in their own folder and never touch the Keychain.
2. "Pair an iPhone" creates a pairing: random `pairingId`, random 32-byte `pairingSecret`, expiry now + 2 minutes (the relay caps it there). **Changed in step 1:** the relay gets `pairingId`, the expiry and `relayKey` = HKDF(secret, "relay-proof") rather than a plain hash of the secret, because a keyed proof can't be checked against a hash. One open pairing per Mac: a new one cancels the last.
3. QR payload: `coool://pair?v=1&r=<relay URL>&m=<macId>&p=<pairingId>&s=<secret>&ks=<Mac Ed25519 public>&kx=<Mac X25519 public>`, URL-encoded as `URLSearchParams` encodes it.
4. The phone generates its own two keys and a random 128-bit `deviceId` (private halves in the iOS Keychain, device-only, not synced), then claims the pairing at the relay (`claimPairing`, signed with its new key): `pairingId`, `deviceId`, its public keys, the sealed device name and two proofs. **Changed in step 1:**
   - The device name is sealed for the Mac: `nameBox` = nonce ‖ ChaCha20-Poly1305 under HKDF(secret, "claim-name"), associated data `coool-remote/1`, `name`, pairingId, deviceId. The relay never sees the name.
   - Two proofs over the claim transcript (`coool-remote/1`, `claim`, pairingId, deviceId, signPub, boxPub, nameBox): `proofRelay` = HMAC-SHA256(relayKey, ·), checked by the relay; `proofMac` = HMAC-SHA256(HKDF(secret, "mac-proof"), ·), checked by the Mac. The relay holds only `relayKey`, so it can neither forge `proofMac` nor swap the phone's keys.
   - A pairing takes one claim, only while open and before it expires, and five attempts at most.
5. Both sides compute the 6-digit code: HMAC-SHA256(HKDF(secret, "code"), transcript `coool-remote/1`, `code`, pairingId, macId, Mac signPub, Mac boxPub, deviceId, device signPub, device boxPub), the first 4 bytes big-endian mod 1 000 000, zero-padded. The phone shows it; the Mac shows "Pair *Name*?" with the code, Pair and Cancel. Only the Mac's click completes the pairing: `confirmPairing` (signed by the Mac, within 10 minutes of the pairing's creation) is what creates the device row at the relay, and the Mac adds the device to its own list only then. The phone polls `claimStatus` until `paired`, `refused` (Cancel) or `expired`.
6. The relay marks the pairing used. The device is now in the Mac's device list (name, added date, last seen) with a Remove button.

## Messages

- Session key: X25519(mac, device) through HKDF with info `coool-remote/1 session <dir> <macId> <deviceId> <Mac X25519 public> <device X25519 public>`. Separate keys per direction (`m2d`, `d2m`). A low-order peer key (an all-zero shared secret) is refused.
- Each message: ChaCha20-Poly1305, a 64-bit counter per direction as the nonce (4 zero bytes ‖ the counter big-endian), the routing fields as associated data (`coool-remote/1`, `msg`, dir, macId, deviceId, counter). A receiver rejects any counter it has already seen or that is lower than its high-water mark. **Changed in step 1:** the next counter is max(last + 1, now in microseconds), so a counter never repeats under a key even if the stored one is lost (a reinstall); it stays below 2^53, which JavaScript numbers and Convex's float64 carry exactly.
- Each request to the relay is signed with the sender's Ed25519 key; the relay checks the signature against the key registered at pairing and refuses revoked devices. This is what stops a stranger from filling a Mac's queue. The relay also keeps the highest counter it accepted per device and direction and refuses a `send` at or below it, so a replay is refused at the relay as well as by the receiver.
- Plaintext is JSON `{v, id, t, at, b}`: version, a random id (what a `result` names), type, the sender's clock in epoch ms, and the body. Unknown types are ignored, so either side can be newer.

Mac → phone: `snapshot` (all sessions: id, title, project name, CLI, state, model, last activity; sent on connect and when asked), `session` (one changed), `need` (a pending request with what the Needs-you page shows: kind, tool, command or question, the explanation, the risk tag), `need_gone`, `chat_tail` (the last N items of one chat, on request), `result` (ok or error for a command), `projects` (folders that can start a chat).

Phone → Mac: `hello`, `get_snapshot`, `get_chat`, `answer` (need id, allow once / deny / the chosen option / text), `send` (session id, text), `stop` (session id), `start` (project id, CLI, text), `ack`.

As built:

- Session ids are the app's session keys (`claude:<id>`, `codex:<id>`; `chat:<n>` for a chat started a moment ago). States are `working`, `waiting`, `idle`, `ended`.
- `answer` is `{need, choice}`, `choice` one of `allow_once`, `deny`, `option` (with `option`: a label of the first question) or `answers` (with `answers`: one list of picks per question).
- `result` is `{of, t, ok, error?}`, plus `session` and `mode` for a `start`.
- `stop` is the app's Stop button: the turn ends, the chat stays open.
- A `need` carries the agent's own description of a command as its explanation; the risk tag and the AI read are not sent yet (the page computes them).
- Live changes (`session`, `need`, `need_gone`) go to devices the relay saw in the last 10 minutes (a phone in use acknowledges what it gets, which counts); the rest get a fresh `snapshot` on their next `hello`.
- A project id is 128 bits of SHA-256 of the folder's path: opaque. No path ever goes to the phone.

## Rules on the Mac

All of these are enforced in Rust (`crates/remote/src/rules.rs` and `mac.rs`), before anything reaches the app; the UI only shows them.

- A remote `answer` can allow once or deny. From minor 3 it can also choose one of the rules the Mac's own page offers for that request, only with a signature by the device's confirmed Face ID key (below). It can never write a rule or change a permission mode. (The app only ever receives allow once, deny, a question's picks, or such a rule; anything else is refused before it reaches the app.)
- `start` only accepts a project id from the Mac's own `projects` list (folders coool already knows), never a path (a body naming `path`, `cwd`, `dir` or `folder` is refused outright). The new chat uses that CLI's default mode with Bypass and full-access excluded: if the default is one of those, the chat starts in the asking mode instead. As built this is a list of allowed modes rather than a list of excluded ones: Claude `default`, `acceptEdits`, `plan`; Codex `untrusted`, `on-request`. Anything else (Bypass, `danger-full-access`, `never`, an unknown or empty mode) becomes Claude `default` / Codex `untrusted`. Ladder stays off; the model is the app's default for new chats.
- `send`, `stop` and `get_chat` reach only chats coool runs, not terminal sessions or ones from other tools.
- Every remote action is recorded with the device name and shown where it happened: a line in the chat ("Allowed Bash from *iPhone name*", "Sent from …", "Stopped from …", "Started from …"), the recent ones in Settings > Remote, and all of them in `remote-actions.jsonl` beside the Mac's Remote state. Refused messages are recorded too.
- Rate limits: on the Mac, per device per minute: answers 30, sends 20, stops 20, starts 5; requests to turn on always allow 5 per hour. At the relay: messages from a phone 120 per minute; pairings per Mac 20 per hour; claims per Mac 30 per hour, five attempts per pairing; read sessions 60 per hour; pushes 6 per minute and 60 per hour per phone, push token changes 60 per hour.
- Removing a device deletes its keys on the Mac and marks it revoked at the relay; anything it sends afterwards is refused at both. If the relay can't be reached, the Mac still forgets the device at once and retries the revocation on its next connect. If the Mac can't save the change to its disk, it says so instead of "done" (the device stays removed while coool runs, and coool keeps trying): otherwise it would be back after a restart. The same holds for pairing and for turning always allow on or off.
- If coool isn't running, or the Mac is asleep, the phone shows the Mac as offline with the time it was last seen. Nothing is queued for later execution on the Mac: a command older than 60 seconds when it arrives is dropped and reported as expired. "Older" by either clock: the phone's `at`, or when the relay took it (`createdAt`); one more than 60 seconds ahead of the Mac's clock is dropped too.

## Relay (Convex)

Tables: `macs` (macId, signing key, encryption key, created), `devices` (macId, deviceId, signing key, encryption key, revoked, lastSeen, the highest counter accepted each way), `pairings` (pairingId, macId, relayKey, expiry, state open / claimed / used / cancelled, attempts, the claim), `messages` (macId, deviceId, direction, counter, ciphertext, createdAt), `sessions` (token hash, role, macId, deviceId, expiry), `presence` (macId, lastSeen), `pushTokens` (macId, deviceId, token, environment, revision; minor 3), `rateLimits`.

- Messages are deleted when acknowledged, and by a scheduled sweep after 24 hours. The sweep (every 30 minutes) also clears pairings an hour past expiry, expired read sessions and old rate-limit windows.
- Both clients subscribe to their own queue (Convex live queries). **Changed in step 1:** a live query can't carry a fresh signature on each update, so a client first opens a read session with a signed `openSession`, presenting the SHA-256 of a random 32-byte token only it knows (no randomness is needed on the relay); its subscription (`macInbox` / `deviceInbox`) then passes the token. Sessions last 12 hours; revoking a device deletes its sessions, which ends its subscription at once. `macInbox` holds the devices' messages and the claims waiting for the click; the devices' last-seen times are a separate query (`macDevices`), which the Mac reads at connect and every minute, so its own sends don't re-run its live query.
- No user table and no email addresses anywhere.

### Relay requests

Every mutation is signed: Ed25519 over the UTF-8 of `coool-remote/1`, the function name, its fields in this order, and `ts` (epoch ms), joined by newlines; `ts` must be within 120 seconds of the relay's clock. Every field is checked against a pattern without newlines first. Answers are `{ok: true, ...}` or `{ok: false, code}`, returned rather than thrown, so a refused request still counts against its rate limit.

| Function | Signed by | Fields |
|---|---|---|
| `registerMac` | the key in the request | macId, signPub, boxPub |
| `createPairing` | Mac | macId, pairingId, relayKey, expiresAt |
| `cancelPairing` | Mac | macId, pairingId |
| `confirmPairing` | Mac | macId, pairingId, deviceId |
| `revokeDevice` | Mac | macId, deviceId |
| `heartbeat` | Mac | macId |
| `claimPairing` | the device's new key | pairingId, deviceId, signPub, boxPub, nameBox, proofRelay, proofMac |
| `claimStatus` (query) | the claimant | pairingId, deviceId |
| `openSession` | Mac or device | role, macId, deviceId ("" for the Mac), tokenHash |
| `send` | Mac for `m2d`, device for `d2m` | macId, deviceId, dir, counter, SHA-256 hex of the ciphertext |
| `ack` | the receiver of `dir` | macId, deviceId, dir, upTo |
| `setPush` (minor 3) | device | macId, deviceId, token (hex, "" for off), env (`sandbox` / `production`), rev (a whole number, higher with every change) |
| `push` (minor 3) | Mac | macId, deviceId, kind (`need` / `done`), chat (the opaque id, or "") |

`debug:dump` is an internal query (no client can call it; the Convex CLI's admin access can). The tests use it to check that the stored rows hold no plaintext.

## The iPhone app (step 2)

- `remote/ios/`: a SwiftUI app (iOS 17 or later, bundle id `sh.coool.remote`, no development team set), its Xcode project generated from `project.yml` with XcodeGen and checked in. Built for the smallest phone first (iPhone SE, 375 × 667 points). Screens: pairing (camera QR scanner, a pasted `coool://pair?...` link, or the link opened from the Camera app through the `coool` URL scheme; then the 6-digit code), home, a project (its chats, files two chats edit, changes, commits), a need, a chat, new chat, settings (this Mac, the in-app haptic and sound, unpair; the version, relay and ids one level down).
- **Look** (`App/UI/Theme.swift`): the Mac's neutral greys (`app/src/styles.css`; light page `#F4F4F4` with white cards, dark `#171717` with `#212121` cards; the faint grey is `#737373` in light rather than the Mac's `#8F8F8F`, for 4.5:1 on white), the three state colours (blue working, yellow needs you, green done), system type (Dynamic Type), SF Symbols, the Mac's provider marks (`ClaudeMark` in its orange, `OpenAIMark` for Codex and `OpenCodeMark` in the text colour, `AntigravityMark` in its blue; copied from `app/src/assets/brands`, same terms as its README, see `remote/ios/BRANDS.md`) wherever a session, a model or an account is named.
- **Home** (`SessionsView`): one plain list, what matters first: Needs you, Working, Chats (finished ones not opened yet are bold), Ended, Projects, Usage. The bar says whether the Mac is reachable; a line under it appears only when it isn't, and says whose side it is on (this iPhone is offline, the Mac is asleep). Search, and a project filter in the bar. A chat's row: title, project, the step in plain words and the time while it works; swipe to stop.
- **Usage** (`App/UI/Usage.swift`), from `overview.usage`: one row per account the Mac reports (Claude, Codex, OpenCode, Antigravity, in that order; an account this app doesn't know keeps its own key as its name): provider mark, name, plan, the percent, a full-width meter and the window closest to its limit with its reset (the Mac's "ends first"; the later reset wins a tie). Meter tones as on the Mac: neutral below 75 %, yellow from 75 %, red from 90 %. A row opens a sheet with every window of every account.
- **Chat** (`ChatView`): the agent's steps between two replies are one quiet line ("Ran 2 commands, read 3 files · 1 failed"; `Steps.swift`), a tap lists them, a tap on one shows its whole command or change. Replies are Markdown with real tables and copyable code (`MarkdownView.swift`). A request waits docked above the message box: a short command can be allowed right there, an edit, a risky or a long one is opened first. The tag coool puts before a prompt for the agent (`[Code mode]`, `[Design mode · …]`) is taken off titles and messages.
- **What a message says about itself**, only as far as the Mac confirmed it: Sending (after 8 s: your Mac hasn't answered yet), Sent (the Mac's `result`), then from the chat's `live.state` "Claude is working" or "Waiting for your answer" until something of the agent's follows it; Queued for a note the Mac lists; Not sent with the reason and Try again. A send is given up after 65 s (the Mac drops commands older than 60 s, so it can't still run), and a text that wasn't sent is still there after the app was closed.
- **Pictures** (`Pictures.swift`): an item's `images` from the agent show under its step or reply: one at its own shape, several as a grid; full screen with zoom, swiping, sharing and saving. The keys and `get_image` are the ones the person's own pictures use. An optional `caption` on the item or on an image shows under it.
- **New chat**: the prompt first, then project (searchable), agent, model and permissions (the asking modes by their plain labels), Start in reach above the keyboard.
- UI tests with invented data (`--demo`, debug builds): `UITests/ScreenshotTests.swift` opens every screen, also at large text sizes, and fails if anything is wider than the phone (COOOL_SHOTS and COOOL_APPEARANCE keep the PNGs); `UITests/FeelTests.swift` works the controls, with `--net slow|offline|fail` for a bad connection.
- `remote/ios/RemoteProtocol/`: the protocol as a Swift package with no UI and no I/O, on CryptoKit (X25519, Ed25519, HKDF-SHA256, HMAC-SHA256, ChaCha20-Poly1305). Its tests read `crates/remote/tests/vectors.json` from the repository and check the refusals (replays and lower counters, tampered and misrouted messages, unknown types, a revoked device). `xcodebuild test -scheme RemoteProtocol` in that folder, or the app's scheme, runs them.
- **Changed in step 2:** CryptoKit's Ed25519 signatures are randomized (hedged), so the Swift side can't reproduce `requestSig` byte for byte. Its test verifies the vector's signature over the bytes it builds (which proves the signed bytes are identical) and checks that its own signatures verify. Every other vector is reproduced exactly. The relay only ever verifies, so nothing else changes.
- The relay client is Convex's official Swift client (`ConvexMobile`, get-convex/convex-swift, pinned to 0.8.2): signed mutations, the read-session token in the `deviceInbox` subscription, and `claimStatus` read through a short subscription (the client has no one-shot query). Numbers go to the relay as float64 (`Double`), as `v.number()` expects. The relay URL comes from the pairing link. No other SDK and no other network calls.
- Keys: one Keychain item (generic password, service `sh.coool.remote`, account `pairing`, `kSecAttrAccessibleWhenUnlockedThisDeviceOnly`, not synchronizable: never in iCloud Keychain, never restored to another device) holding the identity and the pairing; the counters, which are not secret, in the app's defaults.
- The link is open only while the app is in the foreground: a read session and the live query on `deviceInbox`, `hello` on connect (the Mac answers with `snapshot` and `projects`); everything taken is acknowledged. When the live query reports its session gone, the app opens a new one; if that is refused as `revoked` (or a `send` is), the app forgets the pairing and returns to the pairing screen saying the Mac removed it. Unpair on the phone forgets the Mac locally only (the relay has no device-side revoke); the Mac lists the phone until it is removed there.
- What the phone can say is typed: `answer` takes allow once, deny, a question's option or picks, or a signed always allow (no mode); `start` takes a `Project` from the Mac's list, never a path. A chat's tail is asked for with `get_chat` when the chat opens, when its state changes, and every few seconds while it works.

## Minor 1: richer watching and building

The envelope stays `v: 1`. A minor adds message types and optional fields only. The phone says `minor: 1` in `hello`;
the Mac answers `snapshot` with `minor: 1` and sends the new types only to a phone that said it.

**Mixed versions.** Unknown types are ignored both ways, and every new field is optional:
- A new phone with an older Mac: `watch` and the other new commands are ignored. The phone sees no `chat`, `overview`
  or `options` and falls back to polling `get_chat` and to the old start (the Mac's default model and mode). A send
  with `when` or `attachments` arrives as a plain send (the older Mac ignores both fields).
- An older phone with a new Mac: it never says `minor`, so it gets no `options`, `overview`, `chat`, `image` or
  `frame`. Its `start` has no `mode` or `model`, so the old rule applies (the default mode, or the asking mode if
  that is Bypass or full access).

Mac → phone (new): `options` (per CLI: the models Settings > General offers, the modes a phone may start in, the
defaults), `overview` (Mission control: per project the live sessions, sub-agents and their steps, the Changes
ledger, files two sessions edit within an hour, the last commits and branch; plan usage per provider: `claude` and `codex` from coool's usage monitor, `opencode`
and `antigravity` from Ladder's cached CLI status, each only when that CLI is installed and signed in and has a window
with a number, `overview::extra_usage`; `null` otherwise), `chat` (a
chat's live view: items upserted by key, `cursor`, `reset`, and `live`: state, the text streaming in, thinking, the
step, sub-agents with their steps, the turn's tally, the device panels its agent uses), `image` (a chat's image in
chunks), `frame` (a device panel's picture). `session` gains `step`, `agents`, `steps`, `turn_started`; `need` gains
`what`, `risk` (the page's risk tag), `read` (the AI read, when the page has one), `diff` (an Edit / MultiEdit / Write
request's change) and `plan` (an ExitPlanMode request's Markdown); `result` gains `model` and `upload`.

Phone → Mac (new): `watch` / `unwatch` (a chat's live view, a 30 s lease renewed every 10 s while it is on screen),
`watch_device` / `unwatch_device` (`browser`, `simulator` or `mac`; same lease), `get_image` (session, key),
`upload` (one part of an image). `send` gains `when` (`send`, `next`: a note taken in at the next step, `interrupt`:
cut the step in progress, as the Mac's composer) and `attachments` (upload ids); `start` gains `model`, `mode` and
`attachments`; `answer` on a plan gains `keep_planning` with an optional `note` (the Mac's Keep planning; the note
goes in as a steering note).

Rules (crates/remote `rules.rs`, `live.rs`, `mac.rs`, all tested):
- `start`: a `mode` must be one of the asking modes (Claude `default`, `acceptEdits`, `plan`; Codex `untrusted`,
  `on-request`). Anything else, Bypass and full access included, is refused with "a chat started from the phone
  can't use that mode" (not swapped for another). A `model` must be one of the ids the Mac offers for that CLI.
- No message can change a running chat's mode: `send` carries no mode, and a mode field on it is ignored.
- `upload`: no name or path field exists; the upload id is 128 bits of hex; parts must add up to the declared size
  (at most 2 MB, 48 KiB per part), at most four open per device, two minutes to finish; the bytes must be PNG, JPEG,
  GIF or WebP by their first bytes (checked on the first part and again on the whole), then again by the app, which
  stores them with `attach::store_bytes` in coool's own attachment store, named by hash, as a pasted image. A finished
  upload is usable once, by the device that sent it, for ten minutes. Recorded as "sent an image (N KB)".
- `watch`, `watch_device`, `get_image` reach only chats coool runs. Images go only by a key that chat's own messages
  hold, from the attachment store (minor 3: or its agent's pictures, below); diffs and plans come only from that chat's requests and steps; never from a path
  the phone names. Frames are view only: there is no message that sends input to a device, and a new frame stream is
  recorded ("watched the Browser panel (view only)").
- Per device per minute on the Mac: image parts 90, images asked for 24 (12 before minor 3), watch renewals 30. Uploads are commands:
  older than 60 seconds, dropped.

Sizes and rates (the relay takes a ciphertext of at most 131 072 base64url characters per message, about 98 KB):
- A chunk carries 48 KiB of image bytes (65 536 base64url characters in the JSON); sealed, about 87 600 characters.
- Phone → Mac images: scaled to at most 1600 px and JPEG 0.72 (typically 150-400 KB: 4-9 messages); at most 2 MB (42
  messages). At most four per message. The relay's own limit is 120 messages a minute from a phone.
- Mac → phone images: scaled to at most 1024 px JPEG, at most 600 KB (13 messages), only when a chat item showing it is
  on screen, each asked for once.
- Device frames: at most 420 px on the long side, JPEG 0.45 (typically 15-40 KB, at most 60 KB: one message), at most
  one every 2.5 s, only while the device view is open and only when the picture changed. Worst case 24 messages and
  about 1.4 MB of ciphertext a minute; a static page sends one. Plus 6 lease renewals a minute.
- A watched chat: at most one `chat` message a second while something changes (items packed under 60 KB of JSON per
  message), none when nothing does; 6 lease renewals a minute.
- `overview`: looked at every 3 s, sent only when it changed, only to phones in use.
- Every message is deleted at the relay as soon as the phone acknowledges it, so the stored total stays small; each
  document is far under Convex's 1 MiB limit.

No relay function or schema changed for minor 1.

## Minor 2: a message box with what the Mac's has

The phone says `minor: 2` in `hello`; the Mac answers `snapshot` with its own minor. Still envelope `v: 1`, new types
and optional fields only.

Phone → Mac (new): `note` (`{session, note, do: "cancel" | "now"}`: withdraw a queued steering note, or deliver it
now by interrupting the step, as the Mac's strip does; only a note that chat lists as queued), `set_model`
(`{session, model}`), `transcribe` (`{upload, session?}`: a recording sent first with `upload`). `upload` gains `kind`
(`image` when absent, `file`, `audio`) and, for a file, `ext` (a suggested ending, used only if it is on the Mac's
fixed list). Mac → phone (new fields): `chat` gains `meta` (`cli`, `model`, `models` the chat can switch to,
`model_locked` when it can't, `mode` and `mode_label` (read only on the phone), `context` and `window`, `commands`:
the CLI's slash commands with `kind` `command`, `skill`, `terminal` (works only in the CLI's own UI) or `app` (the
Mac's composer answers it itself; the phone opens its own equivalent)), sent only to a minor 2 phone and only when it
changed; `live` gains `notes` (the strip's queued and unused notes: id, text, state, attachments); `result` gains
`note` (a send that went in as a note), `text` and `heard` (a transcription).

Rules (crates/remote, tested):
- `note`: the id must be a note of that chat that is still queued (the app checks its events); `cancel` or `now`
  only. Recorded ("removed a queued note", "delivered a queued note now").
- `set_model`: only a model the Mac offers for that chat (the CLI's own list for it, else Settings > General's list
  for its CLI), through the Mac's own path (`chat_set_model`: Claude switches at once; Codex from its next turn). The
  body's other fields are never read: there is still no message that changes a running chat's permission mode, and
  the phone shows the mode read only, saying it can be changed on the Mac.
- Files: a PDF (by `%PDF-`) or UTF-8 text without control bytes, checked on the first part and again whole, at most
  2 MB, four attachments per message as before. The Mac stores it with `attach::store_bytes` in coool's own store as
  `iPhone file.<ending>` (the ending from a fixed list, `.pdf` for a PDF, else `.txt`); the agent gets its path, as
  the Mac's own attachments. Recorded ("sent a file (N KB)").
- Recordings: AAC in MPEG-4 or WAV by their bytes, at most 1 MB and 120 s (checked once decoded), kept in the engine's
  memory until their `transcribe` (two minutes at most), used once, never stored as an attachment. The Mac decodes
  AAC with macOS's `afconvert` in a private temporary folder (mode 700) deleted as soon as it is read, runs the
  samples through its own dictation (`voice::transcribe_samples`: the person's model, translate or transcribe,
  language and guards), and the page cleans the text and applies the person's word memory as a dictation on the Mac
  is. The samples are dropped when the job ends (or after two minutes without the page); nothing is written to the
  voice folder. The text goes back as the `transcribe`'s `result`, to the phone's field for review: never sent
  without the person. Recorded ("sent a recording to transcribe (N KB)", "asked for a transcription").
- Per device per minute: notes 30, model switches 10, transcriptions 6; their parts count as uploads (90). Like every
  command, older than 60 s: dropped.

Sizes: a recording is AAC at 16 kHz mono, about 24 kbit/s (3 KB a second: a 10 s request is about 30 KB, one
message; two minutes about 360 KB, eight messages). Files as images: 48 KiB per message, at most 42 messages.

Mixed versions: a minor 1 Mac ignores `note`, `set_model` and `transcribe` and sends no `meta` or `notes`: the phone
then shows no model, mode or command chips and no notes strip, and offers dictation only when the Mac's snapshot says
minor 2 or later (nothing is sent to a Mac that can't transcribe). A file sent to a minor 1 Mac is refused there as
"not an image". A minor 1 phone (or remote/phone, the stand-in) gets nothing new from a minor 2 Mac.

The phone (remote/ios): the chat's message box is a compact bar (add, the field with the microphone, one button that
morphs between send and stop), the notes strip above it, the chat's state as chips (model, mode, context; commands are under +)
and a tray for pictures, files and commands. With a note half written Stop moves to the row above the field, away from Send. Messages appear at once and settle into the Mac's
copy; replies stream a word at a time. Drafts are kept per chat. On-device speech recognition is not used: dictation
needs the Mac.

Not in minor 2: the Ladder chip (its per-chat state lives in the Mac's page, not in the backend; the phone shows a
`ladder` field if the Mac ever sends one), changing a running chat's mode (deliberately), on-device speech
recognition.

No relay function or limit changed for minor 2.

## Minor 3: always allow with Face ID, push notifications, the agent's pictures

The phone says `minor: 3` in `hello`. Still envelope `v: 1`, new types and optional fields only.

### Always allow, signed behind Face ID or Touch ID

The threat: someone holding the unlocked, paired phone, or anyone who can alter a message, must not be able to make a
lasting permission. A "Face ID passed" flag would prove nothing, so the phone signs with a key only Face ID can use
and the Mac checks the signature.

1. **The key.** P-256, made in the phone's Secure Enclave (`AlwaysAllowKey` in RemoteProtocol) with the access control
   `biometryCurrentSet` and no passcode fallback: every use needs a face or finger that was enrolled when the key was
   made; adding one (which the passcode allows) makes the key unusable for good.
2. **Enrolment**, in two steps, so that the 6 digits the person compares can't be aimed for. Both ends know the key's
   text `key` (the 65-byte public point, base64url) and the two ids:
   - Phone → Mac `enrol_always` `{commit}`: SHA-256 (hex) of `coool-remote/1`, `enrol-commit`, macId, deviceId, key, open,
     joined by newlines; `open` is 32 random hex digits. The key itself isn't sent yet.
   - Mac → phone `always_challenge` `{commit, nonce}`: 128 random bits, good for one answer within two minutes.
   - Phone → Mac `enrol_always_key` `{key, open, at, sig}`: the key's own signature (the one Face ID prompt) over
     `coool-remote/1`, `enrol-always`, macId, deviceId, key, open, nonce, at. A phone answers one challenge per commitment.
   - Each end works out the code itself: the first 4 bytes (big-endian) of the SHA-256 of `coool-remote/1`, `enrol-code`,
     macId, deviceId, key, open, nonce, modulo 1,000,000. The Mac never sends it.
   - While a request waits for the click, both are refused ("a request is already waiting on your Mac: …"): nothing takes its
     place under the person's pointer. It goes when it is refused on the Mac, lapses, or is withdrawn by the phone:
     `unenrol_always` `{pending: true}` drops only what waits, and a key in force stays. The row's Allow also takes no click
     in its first 1.5 seconds on screen.

   The key is good for nothing until the person clicks Allow in Settings > Remote on the Mac, where the row shows the code.
   The click names that one request and the SHA-256 of the whole key, not the code. A request lapses after 15 minutes (it is
   kept in memory only). A key already confirmed stays in force until a new one is, and "Don't allow" leaves it alone.
   This is the same step for existing and new pairings: pairing alone never turns it on.

   Why a commitment and not a longer code: a code made from the key alone can be ground offline by someone who has the
   device's stored keys (about a million tries for 6 digits), and a longer code is one people don't compare. Here whoever
   sends the key fixes it before the Mac draws its nonce, and the Mac draws before it sees the key, so each try is one
   chance in a million, with a new code on the Mac's screen, five times an hour.
3. **What is offered.** `need` gains `always`: the "don't ask again" options of the Mac's own approval page for that
   request, in its words (`id`, `label`, `detail`, `scope`: `chat`, `project` or `user`, `file`, `rules`), and
   `always_nonce`, 128 random bits the Mac makes per request. Options that change the permission mode ("Allow all edits
   in this chat") are left out. Plans, questions and requests with nothing to remember have none, and neither has one the
   phone can't show whole (`cut`, below).
4. **The answer.** `answer` `{need, choice: "always", rule, nonce, at, sig}`: `rule` is the id of one of those options
   (there is no field for a rule's text). The signature covers `coool-remote/1`, `always-allow`, macId, deviceId, the
   request's digest, the rule's digest, the nonce and the time. The request's digest covers **everything the phone presents**:
   id, session, kind, tool, summary, command, explanation, risk, what, plan, questions, diff (with its `cut`), read, details,
   cut and input; each end computes it from the fields it holds or received, so a request altered on the way breaks the
   signature. The rule's covers id, label, detail, scope, file, `update` (SHA-256 of the exact permission update or
   amendment the CLI would be sent) and rules. A digest is the SHA-256 (hex) of its fields' SHA-256s (hex) joined by newlines,
   an absent field as an empty one; `Need::digest` is the reference and the shared vectors pin it. The Mac recomputes both digests from what it holds now, so the signature is good only for the rule and request the phone
   showed, on that Mac, from that device, once (the nonce is spent), within 60 seconds.
5. **On the Mac** (`rules::check_always`): only this function makes `Answer::Always`. The app then applies it as the request's
   own option, whole: when the answer is consumed, the backend (Claude Code's and Codex's alike, `Chat::answer_pending`)
   compares the request (which instance it is, its tool and full input) and the complete option (label, detail, scope, file,
   rules, mode, update) with what was signed for. Any failure reaches nothing, is recorded as refused, and sends the phone the
   request again with its current nonce. Six a minute.
6. **Seen and undone.** The chat gets a line ("Always allow `npm test` commands in this project · chosen from *iPhone*
   with Face ID or Touch ID"); Settings > Remote lists it, and turns always allow off per device (a key in force and a new one asking are shown apart). Removing the device
   removes the key. `unenrol_always` gives it up from the phone (no click needed: it only takes power away).

**What a request shows** (every permission request, for "allow once" as well). The backend runs the whole request, so the
phone must never look as if it showed all of it when it doesn't. Three more fields of `need`:
- `details` `[{name, value}]`: every field of the tool's input that `command`, `explanation`, `diff` and `plan` don't show
  (a timeout, `replace_all`, an MCP tool's arguments), as text; JSON when it isn't a string. At most 24, 2,000 characters
  in all. The phone shows them.
- The path of a `diff` is the whole path, from the root. (In a chat's items it is relative to the chat's folder.)
- `cut: true`: something didn't fit (a path over 1,024 characters or one that isn't from the root, a command or description over 2,000 characters, a summary over 500, a side of a
  diff over 6,000, a plan over 16,000, `details` over its limit). The phone says so before any answer. A cut text also
  ends with "… (cut: N more characters, only on the Mac)", which a phone from before minor 3 shows too. "Allow once"
  still works; no `always` is offered, and the Mac refuses one.
- `input`: SHA-256 over the tool and its full input as the Mac holds them. It is part of what an always-allow answer signs.
  The phone also sends it back as an optional `input` with **every** `answer`: when it is there and isn't the digest of
  what is pending now, the Mac refuses the answer, whatever the choice (`rules::check_same`), and sends the request again
  as it is. An older Mac ignores it.

**Which request an answer is for.** A CLI can use a request id again (after a restart, or at once), so the CLI's id names
nothing by itself. A need's `id` is `<chat>:<the CLI's id>:<seq>-<launch>`: `seq` is the number of the event that announced
the request, given where it comes in from the CLI (the chat host, when the chat runs in one) and never used twice in a
chat; `launch` is 64 random bits made each time coool starts. To a phone the whole is opaque, and every phone, of any
minor, sends it back as it came, so an old phone's answer names its request exactly as well. A request that takes another's
place under the same CLI id is another need: `need_gone` for the old one, `need` for the new. An answer to the old one is
"no such request". The same number is checked once more where the answer is consumed (`Chat::answer_pending`, in the process
that talks to the CLI), for allow, deny, picks and always allow alike, so nothing can slip in between.

`need` also comes again, with the same id, when the Mac has something else to say about a request that still waits (the AI
read arrives, a risk tag): the signature covers those words, so a phone that signs must hold the latest. Minor 3 phones
only; for the ones before it a need comes once. The notification isn't sent again.

A chat host left from an earlier coool can't check the number, and what coool has heard from it may be a moment behind.
There a phone's answer goes by the CLI's id only when that id is a random UUID, which never comes to name another request:
Claude Code's control requests, so those chats keep working from the phone right after an update. Codex and the agents over
ACP number their requests, from 0 again in each process: there every answer from a phone is refused ("Restart this chat in
coool to answer it from the phone, or answer on your Mac"). Always allow is refused in both. Answers given on the Mac are
as before.

Mac → phone: `always_key` `{confirmed, pending}` (SHA-256 hex of the key's base64url text, or null), after each
`snapshot` and on every change: the phone compares with its own key.

What the Mac can't check: that the key really is in a Secure Enclave behind biometrics (Apple's App Attest could, with a
server). A modified app could enrol an ordinary key, but only the click on the Mac gives any key force; enrol only from
a phone you hold. The nonce replaces the plain timestamp first proposed: a signature can't be collected ahead of time.

### Push notifications

Optional, per phone, off until the person turns them on there. They pass through Apple, so they say nothing: the text is
"A chat needs you" or "A chat finished", and the only other thing in the payload is `c`, an opaque id for the chat (32
hex characters: HMAC-SHA256 of the session id under HKDF of the pairing's shared secret with info `coool-remote/1
session push <macId> <deviceId> <Mac X25519 public> <device X25519 public>`, the first 16 bytes), so that a tap opens
the right one. Neither Apple nor the relay can tell what it stands for.

**The Mac decides** (`crates/remote/src/push.rs`, tested):
- Never while the phone is using the app. The phone says so: `presence` `{active, minor}` on connect, every 30 s while
  open, and `active: false` when it leaves; any other message counts as well. Silence for 75 s ends it, and what came up
  since the phone was last heard from is then sent.
- A request waits 5 s to be answered first, 30 s while the person is at the Mac (coool in front and the Mac touched in the
  last minute). A chat has finished when its turn ended and it is still not working 5 s later; nothing is sent for one
  that ends while the person is at the Mac, or if they are there at any moment before it would go.
- "Heard from" counts from when the phone said it (the earliest of its clock, the relay's and the Mac's): a message that
  took its time says nothing of what came up after it was sent, or in the 5 s before.
- What is due together goes out as one (what isn't due yet waits its turn), requests first; at most one per 30 s and 30 an hour per phone. What was already
  waiting when coool started is not news: nothing counts as new until the sessions are read and the chats that kept
  running are back with their requests (two minutes at most).
- A push the relay didn't take stays due and is tried again every 30 s while it is still true, for half an hour at most.
- `push_prefs` `{needs, done}` from the phone chooses which of the two it wants (both, unless it says). Turning one off
  drops what was waiting to be sent of it.
- The phone gives its token to the relay, not to the Mac, so the Mac may hear of it late: it keeps what is due for every
  paired phone meanwhile, and reads `macDevices` again within seconds of a `hello`, `presence` or `push_prefs` from a phone
  it knows no token of.

**The relay sends** (`convex/apns.ts`): `setPush` (signed by the device) stores the phone's token and whether it is a
`sandbox` or `production` one; `push` (signed by the Mac) names the device, one of the two kinds and the opaque id, and
can carry no text. Delivery is token-authenticated HTTP/2 to that token's own service, topic `sh.coool.remote`. The
token is forgotten when the phone turns notifications off, when the Mac removes the phone, when the same phone pairs
again, and when Apple answers 410 or BadDeviceToken (not for DeviceTokenNotForTopic: that is a wrong `APNS_TOPIC` here). `macDevices` says per device whether it can be pushed to; a Mac
asks for a push only then. The Mac never sees the token.

**The newest change holds.** Every `setPush` carries `rev`, which the phone raises with each change and saves before
sending; it is signed. The relay keeps the highest per pairing, also after "off" (the row stays, without a token, until
the Mac removes the phone), and refuses an older one as `superseded`: a registration held back or replayed can't turn
notifications on again. The very same request sent again is answered as before.

**The key** lives only in the relay deployment's environment variables: `APNS_KEY_P8` (the .p8 file's text),
`APNS_KEY_ID`, `APNS_TEAM_ID`, and `APNS_TOPIC` for an app with another bundle id. Without them `setPush` and `push`
answer `unavailable`, no token is kept (only the revision), and everything else works. The key is never logged, returned or sent anywhere.
The provider token made from it is the same for 40 minutes (its time rounded down, a deterministic signature), so
nothing needs storing and Apple's limit on changing it is kept.

A key file goes in without touching the shell history: `npx convex env set APNS_KEY_P8 --prod < AuthKey_XXXXXXXXXX.p8`.

### Pictures the agent shows

Away from the Mac, the person sees what the agent did in the Browser, the Simulator or the sandbox Mac. A `chat` item of
role `tool` can now carry `images`, in the shape of the person's own: `[{key, name}]`, with `video: true` for the still of a
movie (the movie stays on the Mac), and `caption`, the agent's line under them (at most 600 characters). Bytes come
through `get_image` as before: JPEG, at most 1024 px and 600 KB.

- **Shown on purpose**: each `show` call of the chat's main agent that worked. The item is the call's own (`t:<id>`),
  sent again with the pictures when the call ends. Pictures and movies only: a PDF, a sound or an animation has no image
  (its caption still comes).
- **Taken for itself**: only the last screenshot of coool's device tools in a finished turn that showed no picture or
  movie, on that tool's item, marked `shot: true`. So at most one a turn, and none while the turn runs.
- **What counts as shown**: only what coool's device server opened and showed when the call ran. It puts a record in the
  tool result's `_meta` (`sh.coool/pictures`: per picture its name, resolved path and key), which both CLIs hand to the
  Mac beside the text and never to the model; the chat's event keeps it. Any MCP server could send such data, so the record
  also names the tool and the one call (random) and is sealed: HMAC-SHA256 keyed with the token coool gave its own server
  for that chat. It counts only if the seal is that very chat's (`Mcp::made`), the event's tool is coool's (its server's whole
  name, `media::device_tool`) and the sealed one, and no other call of the chat had it before. After coool restarts, a chat
  that kept running is known by the token its server still holds; pictures from before that chat was itself restarted
  are then no longer shown. Nothing is worked out from a call's input or its
  output text: a file that failed to show, a page that prints coool's own words, or a call without a record gives no
  picture. So calls from before this version have none.
- **Which files** (`app/src-tauri/src/remote/shots.rs`): the Mac's own check of a `show` path, and more strictly for links.
  The file is opened first; then the open handle is asked where it really is (`F_GETPATH`). If that isn't the path as
  named (some part of it, a parent folder included, was a link), it must be in the chat's folder, as that was when the chat
  came in, or in coool's stores. All is read from that same handle: the first bytes must be a picture's (at most 40 MB) or a
  movie's. Read again later, the file must still be at that real path, with no link anywhere. A movie's still is taken from
  a private copy made from the open file (a clone; at most 200 MB where the disk can't clone).
- **Where decoders work**: a folder per picture with a random name and mode 0700, in Remote's own state folder (`work/`; not
  the temporary folder, which an agent's sandbox may let it write to), deleted after. What a decoder wrote goes to the
  phone only if it is a plain file, starts as a JPEG and is within the limit.
- **As it was shown**: a key is a hash of the picture's bytes (of a movie: which file it is, its size, and its change
  times), fixed when it was shown. While a phone is paired, the scaled copy is made at once and kept in memory (32 MB in
  all), so a file written over later still reads as it was. A copy belongs to the call it was made for. Without a copy (dropped, or coool restarted), the file is used
  only if its key is still the same, else `get_image` answers "that picture has changed since it was shown". A key works
  only in a chat with an item that holds it.
- **How much work**: a view reads no files, only the records. A picture's decoders (`sips`, and for a movie coool's own
  executable as `--coool-movie-still`) run as processes of their own and are killed after 10 s; such a picture isn't tried
  again. The copies of one `show` get 30 s together. `get_image` is answered from at most two threads of its own, so a slow
  picture holds up no other message and no click on the Mac; the phone must still be paired when it is done.
- Only a phone that said minor 3 gets them.

### Messages say where they come from

A `send` or `start` reaches the agent as "[From iPhone]", a blank line, then the text, as the Mac's composer writes
"[Code mode]"; slash commands stay as they are. The coool context tells agents that the person is then away: be brief,
and end visual work by `show`ing a screenshot. These tags are for the agent only (`crates/core/src/tags.rs`): the Mac
takes them off titles, messages and notes before the phone gets them, and its own bubbles and titles hide them. Only
the exact tags coool writes, at the very start, and only one: a tag the person typed after it stays. The phone has
nothing to strip.

### The iPhone app

`remote/ios/App/Model/AlwaysAllow.swift`, `PushCenter.swift`; tests in `UITests/MinorThreeTests.swift` (stand-in data).
- A request with `cut` or `details` can't be allowed from the small card in the chat: it opens first. `cut` is said right
  above the answers.
- "Always allow…" is a quiet line under Deny and Allow once, there only while the phone's key is in force and the Mac
  offers something. It opens the options (label, detail, scope, rules, file, as signed); with more than one, none is chosen.
- The key's blob is in the Keychain (this device only) with iOS's hash of the enrolled faces and fingers. When that
  changes, the key is dropped and the app says to turn it on again. Unpairing and turning it off delete it at once, whether
  or not the Mac answers.
- Turning it on while an earlier request still waits on the Mac withdraws that one first (`unenrol_always` with `pending`).
- A change is shown whole: 40 lines, then 400 more a tap, however many there are, with the file's path from the root and
  whatever else the command says.
- Everything awaited belongs to one pairing: a late answer, failure or "revoked" from a Mac the phone was unpaired from is
  dropped, and nothing meant for it goes to the next. Drafts, recent prompts and consent to notifications end with the
  pairing (`Tests/PairingTests.swift`).
- Only iOS's "no such item" means unpaired. When the Keychain can't be read (before the iPhone is unlocked, or an error),
  nothing is deleted: the app says so and looks again when the keys become available and every 2 s while open. The
  always-allow key likewise: one that can't be read is never replaced by a new one.
- iOS is asked about notifications only when the person turns them on. The token goes again on each launch. `env` comes
  from the build's embedded provisioning profile (`Signing.swift`); without one (TestFlight, App Store) it is production.
- `project.yml` holds the `aps-environment` entitlement. Building for a device needs an App ID with Push Notifications on.

### Mixed versions

- A new phone with an older Mac: no `always` on a need and no `always_key`, so nothing to offer (an `always` answer
  would be refused: "a remote answer can only allow once or deny"). `presence`, `push_prefs` and `enrol_always` are
  ignored (so no challenge comes: after some seconds, say the Mac needs an update). No push is ever asked for.
- An older phone with a new Mac gets none of the new fields or messages, and has no token, so no push.
- `caption`, `shot` and `video` are extra fields and `images` sits on a role that had none: an older phone shows the
  tool's line as before. An older Mac sends none of them.
- A relay without `setPush` answers the phone with an error: it shows notifications as unavailable. `macDevices` there
  has no `push`, so the Mac asks for none.

## Build order

1. Relay and the Mac side, tested with a command-line stand-in for the phone (pair, snapshot, answer, send, stop, start, revoke, replay refused). Built. Tests: `cd remote/relay && npm test` (minor 3's push functions, in memory, against a stand-in for Apple's service), `cd remote/phone && npm test` (the relay's threat model against the dev deployment, and the shared vectors), `cargo test -p coool-remote` (the Mac's half and the rules), `remote/e2e/run.sh` (the real app and the stand-in phone, three Haiku turns). Before the iPhone app ships: deploy the relay to the production deployment and point the app's default relay at it (`DEFAULT_RELAY` in app/src-tauri/src/remote.rs; it is the dev deployment's URL today).
2. The iPhone app (SwiftUI): pairing scanner, session list, need detail with answer buttons, chat view with composer, settings. Built. Tests: `RemoteProtocol`'s unit tests (the vectors and the refusals), and `remote/ios/e2e/run.sh` (the real Mac app and this app in the Simulator, driven by XCUITest through the same self-test scenario as step 1).
3. TestFlight.
