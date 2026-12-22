// Minor 3's push functions, run in memory (convex-test) against a stand-in for Apple's service on this machine, with
// a throwaway key made here. Nothing talks to a deployment or to Apple.

import { ed25519 } from "@noble/curves/ed25519.js";
import { convexTest } from "convex-test";
import { generateKeyPairSync, randomBytes, verify } from "node:crypto";
import http2 from "node:http2";
import type { AddressInfo } from "node:net";
import { afterAll, afterEach, beforeAll, beforeEach, expect, test, vi } from "vitest";
import { api, internal } from "../convex/_generated/api";
import { HOSTS, payload, providerToken } from "../convex/apns";
import { sha256Hex, signedBytes } from "../convex/lib";
import schema from "../convex/schema";

const modules = import.meta.glob("../convex/**/*.ts");
const b64u = (b: Uint8Array) => Buffer.from(b).toString("base64url");
const id = () => randomBytes(16).toString("hex");
const { privateKey, publicKey } = generateKeyPairSync("ec", { namedCurve: "P-256" });
const P8 = privateKey.export({ format: "pem", type: "pkcs8" }) as string;
const TOKEN = "ab".repeat(32);

// ---- Apple's stand-in
const got: { headers: http2.IncomingHttpHeaders; body: string }[] = [];
let answer: { status: number; body?: object } = { status: 200 };
const server = http2.createServer();
const sessions = new Set<http2.ServerHttp2Session>();
server.on("session", (s) => sessions.add(s));
server.on("stream", (st, headers) => {
  let body = "";
  st.on("data", (d) => (body += d));
  st.on("end", () => {
    got.push({ headers, body });
    st.respond({ ":status": answer.status });
    st.end(answer.body ? JSON.stringify(answer.body) : undefined);
  });
});
const real = { ...HOSTS };
beforeAll(async () => {
  await new Promise<void>((r) => server.listen(0, "127.0.0.1", r));
  const at = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  HOSTS.sandbox = `${at}`;
  // A production token must never go to the sandbox host or the other way round: only one of them is served here.
  HOSTS.production = "http://127.0.0.1:1";
});
afterAll(() => {
  for (const s of sessions) s.destroy();
  server.close();
});

const errors = vi.spyOn(console, "error").mockImplementation(() => {});
beforeEach(() => {
  got.length = 0;
  answer = { status: 200 };
  errors.mockClear();
  vi.stubEnv("APNS_KEY_P8", P8);
  vi.stubEnv("APNS_KEY_ID", "KEYID12345");
  vi.stubEnv("APNS_TEAM_ID", "TEAMID1234");
});
afterEach(() => {
  vi.unstubAllEnvs();
});

/** A Mac and a phone paired as the relay sees them, and their signed requests. */
async function paired() {
  const t = convexTest(schema, modules);
  const mac = ed25519.utils.randomSecretKey();
  const dev = ed25519.utils.randomSecretKey();
  const macId = id();
  const deviceId = id();
  const pub = (k: Uint8Array) => b64u(ed25519.getPublicKey(k));
  const row = (deviceId: string, k: Uint8Array) => ({ macId, deviceId, signPub: pub(k), boxPub: pub(k), revoked: false, createdAt: 1, lastSeen: 1, hwM2d: 0, hwD2m: 0 });
  await t.run(async (ctx) => {
    await ctx.db.insert("macs", { macId, signPub: pub(mac), boxPub: pub(mac), createdAt: 1 });
    await ctx.db.insert("devices", row(deviceId, dev));
  });
  const signed = (k: Uint8Array, fn: string, fields: string[], ts = Date.now()) => ({ ts, sig: b64u(ed25519.sign(signedBytes(fn, fields, ts), k)) });
  type Env = "sandbox" | "production";
  let rev = 0;
  return {
    t,
    macId,
    deviceId,
    mac,
    dev,
    row,
    signed,
    setPush: (token = TOKEN, env: Env = "sandbox", k = dev, d = deviceId, at = ++rev) => t.mutation(api.relay.setPush, { macId, deviceId: d, token, env, rev: at, ...signed(k, "setPush", [macId, d, token, env, String(at)]) }),
    push: (kind: "need" | "done" = "need", chat = "", k = mac) => t.mutation(api.relay.push, { macId, deviceId, kind, chat, ...signed(k, "push", [macId, deviceId, kind, chat]) }),
    rows: () => t.run((ctx) => ctx.db.query("pushTokens").collect()),
    /** The rows that hold a token. */
    tokens: async () => (await t.run((ctx) => ctx.db.query("pushTokens").collect())).filter((x) => x.token !== ""),
    /** Runs what was scheduled now (not the retry half a minute later). */
    async settle() {
      await new Promise((r) => setTimeout(r, 20));
      await t.finishInProgressScheduledFunctions();
    },
    async macDevices() {
      const token = b64u(randomBytes(32));
      const h = sha256Hex(token);
      await t.mutation(api.relay.openSession, { role: "mac", macId, deviceId: "", tokenHash: h, ...signed(mac, "openSession", ["mac", macId, "", h]) });
      return await t.query(api.relay.macDevices, { token });
    },
  };
}

test("a push reaches Apple with a valid token and only the generic text", async () => {
  const p = await paired();
  expect(await p.setPush()).toEqual({ ok: true, push: "on" });
  const chat = id();
  expect(await p.push("need", chat)).toEqual({ ok: true, push: "queued" });
  await p.settle();
  expect(got.length).toBe(1);
  const h = got[0].headers;
  expect(h[":path"]).toBe(`/3/device/${TOKEN}`);
  expect(h["apns-topic"]).toBe("sh.coool.remote");
  expect(h["apns-push-type"]).toBe("alert");
  expect(h["apns-collapse-id"]).toBe(chat);
  expect(JSON.parse(got[0].body)).toEqual({ aps: { alert: { body: "A chat needs you" }, sound: "default" }, c: chat });
  // The provider token: ES256 over exactly these claims, by the key.
  const [head, claims, sig] = String(h.authorization).replace(/^bearer /, "").split(".");
  const part = (s: string) => JSON.parse(Buffer.from(s, "base64url").toString());
  expect(part(head)).toEqual({ alg: "ES256", kid: "KEYID12345" });
  expect(part(claims).iss).toBe("TEAMID1234");
  expect(Date.now() / 1000 - part(claims).iat).toBeLessThan(3600);
  expect(verify("sha256", Buffer.from(`${head}.${claims}`), { key: publicKey, dsaEncoding: "ieee-p1363" }, Buffer.from(sig, "base64url"))).toBe(true);
  expect(payload("done", "")).toEqual({ aps: { alert: { body: "A chat finished" }, sound: "default" } });
});

test("the provider token stays the same for 40 minutes, and takes a key stored with \\n", () => {
  const w = 40 * 60_000;
  const t0 = w * 700_000;
  const a = providerToken(P8, "K", "T", t0);
  expect(providerToken(P8.replace(/\n/g, "\\n"), "K", "T", t0 + w - 1)).toBe(a);
  expect(providerToken(P8, "K", "T", t0 + w)).not.toBe(a);
});

test("Apple's real hosts are the ones for each kind of token", async () => {
  expect(real).toEqual({ sandbox: "https://api.sandbox.push.apple.com", production: "https://api.push.apple.com" });
  const p = await paired();
  await p.setPush(TOKEN, "production");
  await p.push();
  await p.settle();
  expect(got.length).toBe(0);
});

test("a token Apple calls gone is deleted; a newer registration is not", async () => {
  for (const a of [{ status: 410, body: { reason: "Unregistered", timestamp: Date.now() + 60_000 } }, { status: 400, body: { reason: "BadDeviceToken" } }]) {
    const p = await paired();
    await p.setPush();
    answer = a;
    await p.push();
    await p.settle();
    expect(await p.tokens()).toEqual([]);
    expect(await p.push()).toEqual({ ok: true, push: "off" });
  }
  // Gone since before this phone registered it again: it stays.
  const p = await paired();
  await p.setPush();
  answer = { status: 410, body: { reason: "Unregistered", timestamp: Date.now() - 60_000 } };
  await p.push();
  await p.settle();
  expect((await p.tokens()).length).toBe(1);
});

test("other refusals keep the token and log nothing secret", async () => {
  const p = await paired();
  await p.setPush();
  answer = { status: 403, body: { reason: "InvalidProviderToken" } };
  await p.push();
  await p.settle();
  expect((await p.tokens()).length).toBe(1);
  // A wrong APNS_TOPIC here: put right, the same token works.
  answer = { status: 400, body: { reason: "DeviceTokenNotForTopic" } };
  await p.push();
  await p.settle();
  expect((await p.tokens()).length).toBe(1);
  vi.stubEnv("APNS_KEY_P8", "not a key");
  await p.push();
  await p.settle();
  const log = errors.mock.calls.flat().join("\n");
  expect(log).toContain("InvalidProviderToken");
  expect(log).toContain("DeviceTokenNotForTopic");
  expect(log).toContain("not a readable");
  for (const s of [TOKEN, "KEYID12345", "TEAMID1234", "PRIVATE KEY", "bearer", "not a key"]) expect(log).not.toContain(s);
});

test("a busy Apple is tried once more, half a minute later", async () => {
  const p = await paired();
  await p.setPush();
  answer = { status: 503, body: { reason: "ServiceUnavailable" } };
  const [row] = await p.tokens();
  expect(await p.t.action(internal.apns.deliver, { id: row._id, kind: "need", chat: "", attempt: 0 })).toBe("retry");
  const jobs = await p.t.run((ctx) => ctx.db.system.query("_scheduled_functions").collect());
  expect(jobs.length).toBe(1);
  expect(jobs[0].args[0]).toMatchObject({ attempt: 1 });
  expect(await p.t.action(internal.apns.deliver, { id: row._id, kind: "need", chat: "", attempt: 1 })).toBe("failed");
});

test("off, revoked and re-paired phones have no token here", async () => {
  const p = await paired();
  await p.setPush();
  expect(await p.setPush("")).toEqual({ ok: true, push: "off" });
  expect(await p.tokens()).toEqual([]);
  // Turned off between the Mac's request and the delivery: nothing goes.
  await p.setPush();
  const [row] = await p.tokens();
  await p.setPush("");
  expect(await p.t.action(internal.apns.deliver, { id: row._id, kind: "need", chat: "", attempt: 0 })).toBe("off");
  expect(got.length).toBe(0);
  // The same phone paired again (a new device id, the same Apple token): one row, the new one.
  await p.setPush();
  const k = ed25519.utils.randomSecretKey();
  const d2 = id();
  await p.t.run((ctx) => ctx.db.insert("devices", p.row(d2, k)).then(() => {}));
  await p.setPush(TOKEN, "sandbox", k, d2);
  expect((await p.tokens()).map((x) => x.deviceId)).toEqual([d2]);
  // The Mac removes it: the token goes with it, and it can't come back.
  await p.setPush("cd".repeat(32));
  await p.t.mutation(api.relay.revokeDevice, { macId: p.macId, deviceId: p.deviceId, ...p.signed(p.mac, "revokeDevice", [p.macId, p.deviceId]) });
  expect((await p.tokens()).map((x) => x.deviceId)).toEqual([d2]);
  expect(await p.setPush()).toEqual({ ok: false, code: "revoked" });
  expect(await p.push()).toEqual({ ok: false, code: "revoked" });
});

test("an older registration that arrives late can't undo turning notifications off", async () => {
  const p = await paired();
  const at = (rev: number, token = TOKEN) => p.setPush(token, "sandbox", p.dev, p.deviceId, rev);
  // Signed and fresh, held back on the way: turned off first, then the older "on" lands. Sent again, the same.
  expect(await at(8, "")).toEqual({ ok: true, push: "off" });
  for (let i = 0; i < 2; i++) expect(await at(7)).toEqual({ ok: false, code: "superseded" });
  expect(await p.tokens()).toEqual([]);
  expect(await p.push()).toEqual({ ok: true, push: "off" });
  expect(await p.macDevices()).toMatchObject({ devices: [{ push: false }] });
  // The same revision may not say something else; said again word for word (a lost answer) it is fine.
  expect(await at(8)).toEqual({ ok: false, code: "superseded" });
  expect(await at(8, "")).toEqual({ ok: true, push: "off" });
  expect(await at(9)).toEqual({ ok: true, push: "on" });
  expect(await at(9)).toEqual({ ok: true, push: "on" });
  expect(await at(8, "")).toEqual({ ok: false, code: "superseded" });
  expect((await p.rows()).map((x) => [x.token, x.rev])).toEqual([[TOKEN, 9]]);
  // The revision outlives a token Apple calls gone and a relay without its key, and counts under the signature.
  answer = { status: 400, body: { reason: "BadDeviceToken" } };
  await p.push();
  await p.settle();
  expect((await p.rows()).map((x) => [x.token, x.rev])).toEqual([["", 9]]);
  expect(await at(9)).toEqual({ ok: false, code: "superseded" });
  vi.stubEnv("APNS_KEY_P8", "");
  expect(await at(10)).toEqual({ ok: true, push: "unavailable" });
  vi.stubEnv("APNS_KEY_P8", P8);
  expect(await at(10)).toEqual({ ok: false, code: "superseded" });
  const s = p.signed(p.dev, "setPush", [p.macId, p.deviceId, TOKEN, "sandbox", "10"]);
  expect(await p.t.mutation(api.relay.setPush, { macId: p.macId, deviceId: p.deviceId, token: TOKEN, env: "sandbox", rev: 11, ...s })).toEqual({ ok: false, code: "bad_signature" });
  for (const bad of [0, 1.5, 2 ** 53]) expect(await at(bad)).toEqual({ ok: false, code: "bad_args" });
});

test("only the phone sets its token and only its Mac asks for a push", async () => {
  const p = await paired();
  const stranger = ed25519.utils.randomSecretKey();
  expect(await p.setPush(TOKEN, "sandbox", stranger)).toEqual({ ok: false, code: "bad_signature" });
  expect(await p.setPush(TOKEN, "sandbox", p.mac)).toEqual({ ok: false, code: "bad_signature" });
  await p.setPush();
  expect(await p.push("need", "", stranger)).toEqual({ ok: false, code: "bad_signature" });
  expect(await p.push("need", "", p.dev)).toEqual({ ok: false, code: "bad_signature" });
  // The signature covers what is said: another kind, chat or environment under it is refused, and so is an old one.
  const s = p.signed(p.mac, "push", [p.macId, p.deviceId, "need", ""]);
  expect(await p.t.mutation(api.relay.push, { macId: p.macId, deviceId: p.deviceId, kind: "done", chat: "", ...s })).toEqual({ ok: false, code: "bad_signature" });
  const e = p.signed(p.dev, "setPush", [p.macId, p.deviceId, TOKEN, "sandbox", "9"]);
  expect(await p.t.mutation(api.relay.setPush, { macId: p.macId, deviceId: p.deviceId, token: TOKEN, env: "production", rev: 9, ...e })).toEqual({ ok: false, code: "bad_signature" });
  const old = p.signed(p.mac, "push", [p.macId, p.deviceId, "need", ""], Date.now() - 200_000);
  expect(await p.t.mutation(api.relay.push, { macId: p.macId, deviceId: p.deviceId, kind: "need", chat: "", ...old })).toEqual({ ok: false, code: "stale" });
  // Nothing readable fits in `chat`, and a token is hex.
  expect(await p.push("need", "My secret project")).toEqual({ ok: false, code: "bad_args" });
  expect(await p.setPush("../../x")).toEqual({ ok: false, code: "bad_args" });
  expect(got.length).toBe(0);
});

test("pushes are rate limited at the relay", async () => {
  const p = await paired();
  await p.setPush();
  // Six a minute: fourteen in a row are at most two minutes' worth, whenever the minute turns.
  const r = [];
  for (let i = 0; i < 14; i++) r.push(await p.push());
  const sent = r.filter((x) => x.ok).length;
  expect(sent).toBeGreaterThanOrEqual(6);
  expect(sent).toBeLessThanOrEqual(12);
  expect(r).toContainEqual({ ok: false, code: "rate_limited" });
  await p.settle();
  expect(got.length).toBe(sent);
});

test("without a key: push is unavailable, no token is kept, the rest works", async () => {
  const p = await paired();
  await p.setPush();
  expect(await p.macDevices()).toMatchObject({ ok: true, devices: [{ push: true }] });
  for (const k of ["APNS_KEY_P8", "APNS_KEY_ID", "APNS_TEAM_ID"]) {
    vi.stubEnv(k, "");
    expect(await p.push()).toEqual({ ok: true, push: "unavailable" });
    expect(await p.macDevices()).toMatchObject({ ok: true, devices: [{ push: false }] });
    expect(await p.setPush()).toEqual({ ok: true, push: "unavailable" });
    expect(await p.tokens()).toEqual([]);
    vi.stubEnv(k, { APNS_KEY_P8: P8, APNS_KEY_ID: "KEYID12345", APNS_TEAM_ID: "TEAMID1234" }[k]!);
    await p.setPush();
  }
});
