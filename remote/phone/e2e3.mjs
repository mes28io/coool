#!/usr/bin/env node
// The phone's half of the `remote3` self-test (minor 3, app/src/selftestRemote3.ts), run by remote/e2e/sandbox.sh in the
// sandbox Mac: the real app, the relay's real functions on a local Convex backend, the stand-in Claude Code
// (app/scripts/readme-shots/standin-claude.py, "remote demo") and this phone, all on one machine. As it is the test too,
// it also looks at what only the test may see: what the CLI was sent and ran (files in the throwaway HOME), and what a
// stand-in for Apple's push service got.
//
//   HOME=<throwaway home> E2E_RELAY_DIR=<remote/relay> E2E_APNS_PORT=<port> node e2e3.mjs <self-test folder>
//
// Each step's outcome goes to remote-phone-<step>.txt, "FAIL ..." when it failed; the app's half reads and reports them.

import { execFileSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import http2 from "node:http2";
import path from "node:path";
import { Phone } from "./src/phone.mjs";
import * as P from "./src/protocol.mjs";

const dir = process.argv[2];
const { HOME, E2E_RELAY_DIR, E2E_APNS_PORT } = process.env;
if (!dir || !fs.existsSync(dir) || !E2E_RELAY_DIR || !HOME?.includes("coool-remote3")) {
  console.error("run me with remote/e2e/sandbox.sh");
  process.exit(64);
}
const base = path.basename(dir);
const put = (n, text) => fs.writeFileSync(path.join(dir, n), text);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const log = (...a) => console.log(new Date().toISOString(), ...a);
const readText = (f) => (fs.existsSync(f) ? fs.readFileSync(f, "utf8") : "");
/** What the stand-in CLI was sent, and what it ran or was denied. */
const prompts = () => readText(path.join(HOME, "standin-prompts.jsonl")).split("\n").filter(Boolean).map((l) => JSON.parse(l));
const ran = () => readText(path.join(HOME, "standin-ran.log")).split("\n").filter(Boolean);

function check(ok, what) {
  if (!ok) throw new Error(what);
}
async function until(what, f, ms = 45_000) {
  const end = Date.now() + ms;
  for (;;) {
    const v = await f();
    if (v) return v;
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
    await sleep(100);
  }
}
const appFile = (n, ms = 180_000) => until(n, () => readText(path.join(dir, n)), ms);

let failed = 0;
async function step(name, f) {
  try {
    const said = await f();
    log("PASS", name, said ?? "");
    put(`remote-phone-${name}.txt`, said || "ok");
  } catch (e) {
    failed++;
    log("FAIL", name, e.stack ?? e);
    put(`remote-phone-${name}.txt`, `FAIL ${e.message ?? e}`);
  }
}

/** A paired phone with all it received. */
class Tester {
  constructor(name, minor) {
    Object.assign(this, { name, minor, phone: new Phone(), got: [], events: [], session: null, lease: null });
  }
  async pair(notUrl = "") {
    const qr = await until("a pairing code", () => {
      const u = readText(path.join(dir, "remote-pair-url.txt")).trim();
      return u !== notUrl && u;
    }, 240_000);
    put("remote-phone-code.txt", await this.phone.claim(qr, this.name, { local: true }));
    check(await this.phone.waitPaired({ timeoutMs: 90_000 }), "not paired (refused or expired)");
    await this.phone.connect(
      (m) => {
        this.got.push(m);
        log(this.name, "<-", m.t, JSON.stringify(m.b).slice(0, 220));
      },
      (e) => {
        this.events.push(e);
        if (e.kind !== "presence") log(this.name, "event", JSON.stringify(e));
      },
    );
    await this.phone.hello(this.minor);
    await this.wait("snapshot");
    return qr;
  }
  of(t) {
    return this.got.filter((m) => m.t === t).map((m) => m.b);
  }
  /** The first message `t` that fits, from the `from`th of its kind on. */
  wait(t, fits = () => true, from = 0, ms) {
    return until(`${this.name}: ${t}`, () => this.of(t).slice(from).find(fits), ms);
  }
  async command(promise) {
    const { env } = await promise;
    return await this.wait("result", (r) => r.of === env.id);
  }
  async ok(promise, what) {
    const r = await this.command(promise);
    check(r.ok, `${what}: ${r.error}`);
    return r;
  }
  async refused(promise, what, words) {
    const r = await this.command(promise);
    check(!r.ok, `${what} was accepted`);
    check(words.test(r.error), `${what}: refused with "${r.error}"`);
    return r.error;
  }
  /** Keeps the chat's live view, as the app does while the chat is on screen. */
  async watch() {
    await this.phone.watch(this.session, true);
    clearInterval(this.lease);
    this.lease = setInterval(() => this.phone.watch(this.session).catch(() => {}), 10_000);
  }
  async unwatch() {
    clearInterval(this.lease);
    await this.phone.unwatch();
  }
  /** The chat's items as they stand. */
  items() {
    const all = new Map();
    for (const c of this.of("chat").filter((c) => c.session === this.session)) {
      if (c.reset) all.clear();
      for (const i of c.items ?? []) all.set(i.k, i);
    }
    return [...all.values()];
  }
  say(text) {
    return this.ok(this.phone.sendText(this.session, `remote demo: ${text}`), `sending "${text}"`);
  }
  /** The request for `make <word>` as last said, once nothing more is said about it (the Mac may add a risk tag). */
  async need(word) {
    const at = (b) => b.command?.startsWith(`make ${word}`);
    await this.wait("need", at);
    for (let n = -1; n !== this.of("need").length; ) {
      n = this.of("need").length;
      await sleep(1_500);
    }
    return this.of("need").filter(at).at(-1);
  }
  gone(id) {
    return this.of("need_gone").some((g) => (g.need ?? g.id) === id);
  }
  ranLine(line) {
    return until(`the CLI's "${line}" (it has: ${ran().join(", ")})`, () => ran().includes(line));
  }
  /** The turn's last words are in the chat's live view. */
  async done(marker) {
    await until(`the end of "${marker}"`, () => this.items().some((i) => (i.text ?? "").includes(`REMOTE-DONE ${marker}`)));
    await sleep(1_500);
  }
}

const one = new Tester("Phone three", 3);
const two = new Tester("Phone two", 2);
const p = one.phone;
const key = P.p256Key();

// ---- a stand-in for Apple's push service
const pushes = [];
const apns = http2.createServer();
apns.on("stream", (st, headers) => {
  let body = "";
  st.on("data", (d) => (body += d));
  st.on("end", () => {
    pushes.push({ headers, body });
    log("APNs got", headers[":path"].slice(0, 20), headers["apns-topic"], body);
    st.respond({ ":status": 200 });
    st.end();
  });
});
await new Promise((r) => apns.listen(Number(E2E_APNS_PORT), "127.0.0.1", r));
const relayEnv = (name, value) => execFileSync(process.execPath, ["node_modules/convex/bin/main.js", "env", "set", name], { cwd: E2E_RELAY_DIR, input: value, stdio: ["pipe", "pipe", "pipe"], timeout: 60_000 });

/** The Mac takes six always-allow answers a minute from a phone, good or bad. */
const limitOver = () => sleep(61_000);

let firstUrl = "";
await step("pair", async () => {
  firstUrl = await one.pair();
  return `paired as ${p.s.deviceId}`;
});

await step("snapshot", async () => {
  await appFile("remote-app-chat.txt");
  const raw = await until("the Mac's own message at the CLI", () => prompts()[0]);
  check(/^\[Code mode[^\]]*\]\n\n/.test(raw), `the CLI got no tag from the Mac, so this proves nothing: ${raw.slice(0, 60)}`);
  let s = null;
  await until("the chat in a snapshot", async () => {
    const n = one.of("snapshot").length;
    await p.getSnapshot();
    const snap = await one.wait("snapshot", undefined, n);
    const foreign = snap.sessions.filter((x) => x.project !== base && x.project !== "invented-project");
    check(!foreign.length, `sessions not of this test: ${foreign.length}`);
    s = snap.sessions.find((x) => x.project === base && x.id.startsWith("claude:") && /remote demo/.test(x.title));
    if (!s) await sleep(1_000);
    return s;
  });
  check(s.title.startsWith("remote demo: hello from the Mac"), `the title: ${s.title}`);
  one.session = s.id;
  await one.watch();
  const mine = await until("the message in the live view", () => one.items().find((i) => i.role === "user"));
  check(mine.text === "remote demo: hello from the Mac", `the message: ${mine.text}`);
  check(one.of("snapshot").at(-1).minor === 3, `the Mac says minor ${one.of("snapshot").at(-1).minor}`);
  return `the CLI got "${raw.split("\n")[0]}"; the phone got the title "${s.title}" and the message without it`;
});

await step("send", async () => {
  await one.say("hello from the phone");
  const raw = await until("the message at the CLI", () => prompts().find((x) => x.includes("hello from the phone")));
  check(raw === "[From iPhone]\n\nremote demo: hello from the phone", `the CLI got ${JSON.stringify(raw)}`);
  await one.done("hello from the phone");
  const item = one.items().find((i) => i.role === "user" && i.text.includes("hello from the phone"));
  check(item.text === "remote demo: hello from the phone", `the phone's own bubble: ${item.text}`);
  return "the CLI got [From iPhone], a blank line, the text; the phone's live view shows the text alone";
});

await step("once", async () => {
  await one.say("run once1");
  const n = await one.need("once1");
  check(!n.cut && n.input && n.always?.length && n.always_nonce, `the request: ${JSON.stringify(n)}`);
  const plain = await one.refused(p.answer(n.id, "always"), "an unsigned always allow", /./);
  await one.ok(p.answer(n.id, "allow_once", { input: n.input }), "allow once");
  await one.ranLine("asked make once1");
  await until("need_gone", () => one.gone(n.id));
  await one.done("run once1");
  await one.say("run once1");
  const again = await one.need("once1");
  check(again.id !== n.id, "allow once was remembered");
  await one.ok(p.answer(again.id, "deny", { input: again.input }), "deny");
  await one.ranLine("denied make once1");
  await one.done("run once1");
  return `allowed once, asked again the next time and denied; unsigned always allow: "${plain}"`;
});

await step("replaced", async () => {
  await one.say("swap old1 new1");
  const old = await one.need("old1");
  // The CLI puts another request in its place under the same id, and the phone's answer to the one it shows is sent at
  // that very moment, before it can have heard.
  fs.writeFileSync(path.join(HOME, "swap-now"), "1");
  await until("the replacement", () => fs.existsSync(path.join(HOME, "swapped")));
  const early = await one.refused(p.answer(old.id, "allow_once", { input: old.input }), "the answer to the replaced request", /no such request|changed/);
  const now = await one.need("new1");
  check(now.id !== old.id, "the replacement has the old one's id");
  check(now.id.split(":")[1] === old.id.split(":")[1], "the CLI's id isn't the same, so this proves nothing");
  await until("need_gone for the old one", () => one.gone(old.id));
  const late = await one.refused(p.answer(old.id, "allow_once"), "a late answer without the digest", /no such request/);
  check(!ran().some((l) => /old1|new1/.test(l)), `the CLI was answered: ${ran().at(-1)}`);
  await one.ok(p.answer(now.id, "allow_once", { input: now.input }), "allow the new one");
  await one.ranLine("asked make new1");
  await one.done("swap old1 new1");
  return `the old one's answers: "${early}", then "${late}"; the new one, asked for by itself, was allowed`;
});

await step("enrol", async () => {
  const k = one.of("always_key").at(-1);
  check(k && !k.confirmed && !k.pending, `before: ${JSON.stringify(k)}`);
  await one.ok(p.enrolAlways(key), "enrol_always");
  const c = await one.wait("always_challenge", (c) => c.commit === p.enrolment.commit);
  const { code } = await p.finishEnrol(c);
  const digest = P.sha256Hex(key.pub);
  await one.wait("always_key", (k) => k.pending === digest);
  const busy = await one.refused(p.enrolAlways(P.p256Key()), "a second request while one waits", /already waiting/);
  // Not yet in force: a good signature by it is worth nothing before the click.
  await one.say("run early1");
  const n = await one.need("early1");
  const early = await one.refused(p.answerAlways(n, n.always[0].id, key), "always allow before the click", /./);
  await one.ok(p.answer(n.id, "deny"), "deny");
  await one.ranLine("denied make early1");
  await one.done("run early1");
  put("remote-phone-always-code.txt", code);
  await one.wait("always_key", (k) => k.confirmed === digest && !k.pending, 0, 90_000);
  return `code ${code}; second request: "${busy}"; signed before the click: "${early}"`;
});

await step("always", async () => {
  await limitOver();
  await one.say("run saved1");
  const cur = () => one.need("saved1");
  let n = await cur();
  const rule = n.always.find((r) => r.scope === "user");
  const other = n.always.find((r) => r.scope === "project");
  check(rule && other, `offered: ${JSON.stringify(n.always)}`);
  const signed = (n, r, k, at = Date.now()) => ({ rule: r.id, nonce: n.always_nonce, at, sig: P.p256Sign(k, P.alwaysBytes(p.s.mac.macId, p.s.deviceId, n, r, n.always_nonce, at)) });
  const said = [];
  const bad = async (what, make) => {
    n = await cur();
    said.push(`${what}: "${await one.refused(p.answer(n.id, "always", make(n)), what, /./)}"`);
  };
  await bad("another key's signature", (n) => signed(n, rule, P.p256Key()));
  await bad("a signature for another rule", (n) => ({ ...signed(n, other, key), rule: rule.id }));
  await bad("a signature for other words", (n) => signed({ ...n, command: "make something else" }, rule, key));
  await bad("a signature from two minutes ago", (n) => signed(n, rule, key, Date.now() - 120_000));
  await sleep(1_000);
  const file = path.join(HOME, ".claude", "settings.json");
  check(!ran().some((l) => l.includes("saved1")) && !readText(file).includes("saved1"), "a refused signature had an effect");
  n = await cur();
  const good = signed(n, n.always.find((r) => r.scope === "user"), key);
  await one.ok(p.answer(n.id, "always", good), "the signed always allow");
  await one.ranLine("asked make saved1");
  const allow = JSON.parse(readText(file)).permissions.allow;
  check(allow.length === 1 && allow[0] === "Bash(make saved1:*)", `saved: ${allow}`);
  check(!fs.existsSync(path.join(dir, ".claude", "settings.local.json")), "the project's rules changed too");
  await one.done("run saved1");
  said.push(`the good one sent again: "${await one.refused(p.answer(n.id, "always", good), "the same answer again", /no such request/)}"`);
  const needs = one.of("need").length;
  await one.say("run saved1");
  await one.ranLine("rule make saved1");
  await sleep(2_000);
  check(one.of("need").length === needs, "it was asked again");
  return `saved ${allow[0]} in ~/.claude/settings.json; the next one ran unasked. ${said.join("; ")}`;
});

await step("cut", async () => {
  await limitOver();
  await one.say("long");
  const n = await one.need("xxx");
  check(n.cut === true && !n.always && !n.always_nonce, `a cut request: ${JSON.stringify({ cut: n.cut, always: n.always, nonce: n.always_nonce })}`);
  check(/only on the Mac\)$/.test(n.command), "the cut isn't said in the text");
  const made = { id: "0", label: "x", detail: "", scope: "chat", rules: ["Bash"] };
  const no = await one.refused(p.answerAlways({ ...n, always: [made], always_nonce: "0".repeat(32) }, "0", key), "an always allow for a cut request", /./);
  await one.ok(p.answer(n.id, "allow_once", { input: n.input }), "allow once");
  await until("it ran", () => ran().some((l) => l.startsWith("asked make xxx")));
  await one.done("long");
  return `no rule offered, an invented one: "${no}"; allow once worked`;
});

await step("picture", async () => {
  await one.say("show");
  await one.done("show");
  const item = await until("the item with its picture", () => one.items().find((i) => i.role === "tool" && i.images?.length));
  check(item.images.length === 1 && !item.shot && !item.images[0].video && item.caption === "The chart, for the phone", `the item: ${JSON.stringify(item)}`);
  const k = item.images[0].key;
  await p.getImage(one.session, k);
  const parts = await until("all its parts", () => {
    const c = one.of("image").filter((c) => c.key === k);
    return c.length && c.length === c[0].parts && c;
  });
  const bytes = Buffer.concat(parts.sort((a, b) => a.part - b.part).map((c) => Buffer.from(c.data, "base64url")));
  check(bytes.length === parts[0].size && bytes.length <= 600_000, `${bytes.length} bytes of ${parts[0].size}`);
  check(bytes.subarray(0, 3).equals(Buffer.from([0xff, 0xd8, 0xff])), "not a JPEG");
  const jpg = path.join(HOME, "got.jpg");
  fs.writeFileSync(jpg, bytes);
  const size = execFileSync("/usr/bin/sips", ["-g", "pixelWidth", "-g", "pixelHeight", jpg], { encoding: "utf8" }).match(/\d+$/gm)?.join("x");
  check(size === "640x400", `it reads as ${size}`);
  const no = await one.refused(p.getImage(one.session, "0123456789abcdef"), "a picture nothing names", /./);
  return `${item.tool}: ${bytes.length} bytes of JPEG, ${size}, "${item.caption}"; an invented key: "${no}"`;
});

const token = crypto.randomBytes(32).toString("hex");
await step("push", async () => {
  const without = await p.setPush(token);
  check(without.ok && without.push === "unavailable", `a relay with no Apple key: ${JSON.stringify(without)}`);
  const { privateKey } = crypto.generateKeyPairSync("ec", { namedCurve: "P-256" });
  relayEnv("APNS_KEY_P8", privateKey.export({ format: "pem", type: "pkcs8" }));
  relayEnv("APNS_KEY_ID", "KEYID12345");
  relayEnv("APNS_TEAM_ID", "TEAMID1234");
  const on = await p.setPush(token);
  check(on.ok && on.push === "on", `with a key: ${JSON.stringify(on)}`);
  const s = p.s;
  const old = await p.relay.setPush(s.id.signPriv, s.mac.macId, s.deviceId, "", "sandbox", s.pushRev - 1);
  check(!old.ok && old.code === "superseded", `an older change: ${JSON.stringify(old)}`);
  await one.unwatch();
  await p.pushPrefs(true, true);

  // Using the app: nothing.
  await p.presence(true);
  await one.say("run open1");
  const a = await one.need("open1");
  await sleep(12_000);
  check(!pushes.length, `pushed while the phone was using the app: ${pushes.map((x) => x.body)}`);
  await one.ok(p.answer(a.id, "deny"), "deny");
  await one.ranLine("denied make open1");
  await p.presence(true);
  await sleep(8_000);

  // Away: one for the request, then one for the end of a turn.
  const want = { aps: { sound: "default" }, c: P.pushRef(p.keys.push, a.session) };
  const push = async (text, ms) => {
    const n = pushes.length;
    const x = await until(`a push "${text}"`, () => pushes[n], ms);
    const b = JSON.parse(x.body);
    check(JSON.stringify(b) === JSON.stringify({ aps: { alert: { body: text }, ...want.aps }, c: want.c }), `the push: ${x.body}`);
    check(x.headers[":path"] === `/3/device/${token}` && x.headers["apns-topic"] === "sh.coool.remote", "sent to the wrong place");
  };
  await one.say("run away1 after 8");
  await p.presence(false);
  await push("A chat needs you", 60_000);
  const b = await one.need("away1");
  await one.ok(p.answer(b.id, "allow_once", { input: b.input }), "allow once");
  await one.ranLine("asked make away1");
  await sleep(8_000);
  await one.say("quiet after 8");
  await p.presence(false);
  await push("A chat finished", 90_000);
  await sleep(6_000);
  check(pushes.length === 2, `${pushes.length} pushes`);
  await p.presence(true);
  const off = await p.setPush("");
  check(off.ok && off.push === "off", `off: ${JSON.stringify(off)}`);
  return `no key at the relay: unavailable; using the app: none; away: "A chat needs you", then "A chat finished", with the chat's opaque id`;
});

await step("minor2", async () => {
  put("remote-phone-pair2.txt", "ready");
  await two.pair(firstUrl);
  two.session = one.session;
  await two.watch();
  await one.watch();
  const shown = await until("the picture's step in its view", () => two.items().find((i) => i.role === "tool" && /show/.test(`${i.tool} ${i.text}`)));
  check(!two.items().some((i) => i.role === "tool" && (i.images || i.caption)), `an agent's picture went to minor 2: ${JSON.stringify(shown)}`);
  await two.say("run older1");
  const n = await two.need("older1");
  const three = await one.need("older1");
  await sleep(2_000);
  check(two.of("need").filter((x) => x.id === n.id).length === 1, "a need came more than once");
  check(three.id === n.id && three.always?.length && !("always" in n) && !("always_nonce" in n), `its request: ${JSON.stringify(n)}`);
  const no = await two.refused(two.phone.answer(n.id, "always"), "always allow", /./);
  await two.ok(two.phone.answer(n.id, "allow_once"), "allow once");
  await two.ranLine("asked make older1");
  await until("need_gone on both", () => one.gone(n.id) && two.gone(n.id));
  await two.done("run older1");
  const extra = [...new Set(two.got.map((m) => m.t))].filter((t) => t.startsWith("always"));
  check(!extra.length, `messages of minor 3: ${extra}`);
  return `got ${[...new Set(two.got.map((m) => m.t))].join(", ")}; allowed once; always: "${no}"`;
});

await step("revoke", async () => {
  await appFile("remote-app-removed.txt");
  await one.unwatch().catch(() => {});
  const s = p.s;
  const code = await p.sendText(one.session, "remote demo: after removal").then(() => "ACCEPTED", (e) => e.code ?? String(e));
  // The live connection loses its session at once; opening another says why.
  await until("its live connection cut", () => one.events.some((e) => e.kind === "session" || e.kind === "revoked"));
  const open = await p.relay.openSession(s.id.signPriv, "device", s.mac.macId, s.deviceId);
  const push = await p.setPush(token);
  check(code === "revoked" && open.code === "revoked" && push.code === "revoked", `send ${code}, session ${open.code}, push ${push.code}`);
  await two.say("hello from the one that stays");
  await until("the other phone's message at the CLI", () => prompts().some((x) => x.includes("hello from the one that stays")));
  check(!prompts().some((x) => x.includes("after removal")), "the removed phone's message reached the CLI");
  return "sends, sessions and push refused as revoked, its open connection cut; the other phone goes on";
});

await one.phone.close();
await two.unwatch().catch(() => {});
await two.phone.close();
apns.close();
log("done, failed:", failed);
process.exit(failed ? 1 : 0);
