// The protocol library against the shared vectors (the Rust side checks the same file), plus its local refusals.

import assert from "node:assert/strict";
import fs from "node:fs";
import { test } from "node:test";
import * as P from "../src/protocol.mjs";
import { vectors } from "./vectors.mjs";

const file = new URL("../../../crates/remote/tests/vectors.json", import.meta.url);

test("produces exactly the shared vectors", () => {
  assert.deepEqual(vectors(), JSON.parse(fs.readFileSync(file, "utf8")));
});

test("a sealed message opens only with its own key, counter and routing fields", () => {
  const v = vectors();
  const k = (s) => P.unb64u(s, 32);
  assert.equal(JSON.stringify(P.open(k(v.d2m), "d2m", v.macId, v.deviceId, v.counter, v.sealedD2m)), v.envelope);
  assert.throws(() => P.open(k(v.m2d), "d2m", v.macId, v.deviceId, v.counter, v.sealedD2m));
  assert.throws(() => P.open(k(v.d2m), "m2d", v.macId, v.deviceId, v.counter, v.sealedD2m));
  assert.throws(() => P.open(k(v.d2m), "d2m", v.macId, v.deviceId, v.counter + 1, v.sealedD2m));
  assert.throws(() => P.open(k(v.d2m), "d2m", v.macId, P.randomId(), v.counter, v.sealedD2m));
  const b = Buffer.from(v.sealedD2m, "base64url");
  b[3] ^= 1;
  assert.throws(() => P.open(k(v.d2m), "d2m", v.macId, v.deviceId, v.counter, P.b64u(b)));
});

test("a replayed or older counter is refused by the receiver", () => {
  const g = new P.ReplayGuard();
  assert.ok(g.accept(10));
  assert.ok(!g.accept(10));
  assert.ok(!g.accept(9));
  assert.ok(g.accept(11));
});

test("counters keep rising across a lost state", () => {
  const a = P.nextCounter(0, 1_000);
  assert.ok(P.nextCounter(0, 1_001) > a);
  assert.ok(P.nextCounter(a, 1_000) > a);
  assert.ok(Number.isSafeInteger(P.nextCounter(0)));
});

test("a pairing URL round-trips and a malformed one is refused", () => {
  const v = vectors();
  const q = P.parsePairUrl(v.pairUrl);
  assert.equal(q.macId, v.macId);
  assert.throws(() => P.parsePairUrl(v.pairUrl.replace("v=1", "v=2")));
  assert.throws(() => P.parsePairUrl(v.pairUrl.replace("https%3A%2F%2F", "http%3A%2F%2F")));
});

test("minor 3: the kept always-allow signatures verify over exactly these bytes, and over nothing else", () => {
  const v = vectors();
  const { key, at, need, sig, enrolSig, open, nonce } = v.always;
  const rule = need.always[0];
  const ok = (n, r, nonce, t, dev = v.deviceId) => P.p256Verify(key, sig, P.alwaysBytes(v.macId, dev, n, r, nonce, t));
  assert.ok(ok(need, rule, need.always_nonce, at));
  assert.ok(!ok({ ...need, command: "rm -rf /" }, rule, need.always_nonce, at));
  assert.ok(!ok({ ...need, input: "5f".repeat(32) }, rule, need.always_nonce, at));
  // Nothing the phone shows of it can be swapped on the way.
  const other = {
    id: "3:req-1:58-9f3c2a1b7d5e4f60",
    kind: "plan",
    summary: "x",
    explanation: "x",
    risk: undefined,
    what: "x",
    plan: "x",
    questions: [{ ...need.questions[0], options: ["A", "C"] }],
    diff: { ...need.diff, after: "x" },
    read: { ...need.read, check: [] },
    details: [need.details[0]],
    cut: true,
  };
  for (const [k, x] of Object.entries(other)) assert.ok(!ok({ ...need, [k]: x }, rule, need.always_nonce, at), k);
  assert.ok(!ok(need, { ...rule, update: undefined }, need.always_nonce, at));
  assert.ok(!ok(need, { ...rule, rules: ["Bash"] }, need.always_nonce, at));
  assert.ok(!ok(need, { ...rule, scope: "user" }, need.always_nonce, at));
  assert.ok(!ok(need, rule, P.randomId(), at));
  assert.ok(!ok(need, rule, need.always_nonce, at + 1));
  assert.ok(!ok(need, rule, need.always_nonce, at, P.randomId()));
  assert.ok(P.p256Verify(key, enrolSig, P.enrolBytes(v.macId, v.deviceId, key, open, nonce, at)));
  assert.ok(!P.p256Verify(key, enrolSig, P.enrolBytes(v.macId, v.deviceId, key, open, P.randomId(), at)));
  assert.ok(!P.p256Verify(key, sig, P.enrolBytes(v.macId, v.deviceId, key, open, nonce, at)));
});

test("minor 3: the code to compare hangs on both ends' random parts", () => {
  const { macId, deviceId, always: a } = vectors();
  const code = (key, open, nonce) => P.enrolCode(macId, deviceId, key, open, nonce);
  assert.equal(code(a.key, a.open, a.nonce), a.code);
  assert.match(a.code, /^[0-9]{6}$/);
  // Over many nonces or openings the same key gives many codes: there is none to aim for beforehand.
  for (const f of [() => code(a.key, a.open, P.randomId()), () => code(a.key, P.randomId(), a.nonce)]) assert.ok(new Set(Array.from({ length: 64 }, f)).size > 60);
  assert.notEqual(P.enrolCommit(macId, deviceId, P.p256Key().pub, a.open), a.commit);
});
