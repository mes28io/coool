// The stand-in phone itself, with no relay.

import assert from "node:assert/strict";
import test from "node:test";
import { Phone } from "../src/phone.mjs";
import * as P from "../src/protocol.mjs";

test("each push registration has a higher revision than the last, also after the pairing was saved and loaded", async () => {
  const [mac, id] = [P.newIdentity(), P.newIdentity()];
  const state = { v: 1, relay: "https://example.convex.cloud", name: "t", deviceId: P.randomId(), id, mac: { macId: P.randomId(), signPub: mac.signPub, boxPub: mac.boxPub }, sendCounter: 0, recvHighWater: 0 };
  const seen = [];
  const phone = (s) => Object.assign(new Phone(s), { relay: { setPush: async (...a) => seen.push(a) } });
  const a = phone(state);
  await a.setPush("ab".repeat(32));
  await a.setPush("");
  await phone(JSON.parse(JSON.stringify(a.toJSON()))).setPush("cd".repeat(32), "production");
  assert.deepEqual(seen.map((x) => x.slice(1, 5)), [
    [state.mac.macId, state.deviceId, "ab".repeat(32), "sandbox"],
    [state.mac.macId, state.deviceId, "", "sandbox"],
    [state.mac.macId, state.deviceId, "cd".repeat(32), "production"],
  ]);
  const revs = seen.map((x) => x[5]);
  assert.ok(revs.every(Number.isSafeInteger) && revs[0] < revs[1] && revs[1] < revs[2], revs.join());
});

test("a relay on this machine is taken only when the test says so", () => {
  const m = P.newIdentity();
  const url = (r) => `coool://pair?v=1&r=${encodeURIComponent(r)}&m=${P.randomId()}&p=${P.randomId()}&s=${P.b64u(Buffer.alloc(32, 1))}&ks=${m.signPub}&kx=${m.boxPub}`;
  assert.throws(() => P.parsePairUrl(url("http://127.0.0.1:3210")), /relay address/);
  assert.equal(P.parsePairUrl(url("http://127.0.0.1:3210"), { local: true }).relay, "http://127.0.0.1:3210");
  for (const r of ["http://127.0.0.1.evil.example:80", "http://evil.example:80", "http://127.0.0.1:80@evil.example"]) assert.throws(() => P.parsePairUrl(url(r), { local: true }), /relay address/);
});
