// Fixed-input vectors of the protocol, so the Rust side (crates/remote/tests/vectors.json) and this one agree byte
// for byte. `node test/vectors.mjs > ../../crates/remote/tests/vectors.json` rewrites them; vectors.test.mjs checks
// this library still produces exactly that file.

import * as P from "./../src/protocol.mjs";

const ENROL_SIG = "7mudpmd7S7XbvKeb6iybKMpNm1WCc6ph6MXxY9eB8S7sDK7DdKOZy3pV5Wvejei1YhTck8hCsR_cq680x--JwA";
const ALWAYS_SIG = "my_zVtdFuyTEmrE5HnpI5aLWrb-bJ_ANbZXk6YntptpDbwU0PuXk4ZxxnYqlvAPE2JBEYZnyHAeWcV2j9DdenA";
const raw = (n) => P.b64u(Buffer.alloc(32, n));
export function vectors() {
  const mac = { boxPriv: raw(1), signPriv: raw(2) };
  const dev = { boxPriv: raw(3), signPriv: raw(4) };
  for (const k of [mac, dev]) {
    k.boxPub = P.publicOf("box", k.boxPriv);
    k.signPub = P.publicOf("sign", k.signPriv);
  }
  const macId = "00112233445566778899aabbccddeeff";
  const deviceId = "ffeeddccbbaa99887766554433221100";
  const pairingId = "0123456789abcdef0123456789abcdef";
  const secret = Buffer.alloc(32, 9);
  const k = P.pairingKeys(secret);
  const nameBox = P.sealName(k.nameKey, pairingId, deviceId, "Ada's iPhone", Buffer.alloc(12, 5));
  const claim = { pairingId, deviceId, signPub: dev.signPub, boxPub: dev.boxPub, nameBox };
  const shared = P.sharedSecret(mac.boxPriv, dev.boxPub);
  const sk = P.sessionKeys(shared, { macId, deviceId, macBoxPub: mac.boxPub, devBoxPub: dev.boxPub });
  const env = { v: 1, id: "8c1d6c2e-0b5c-4c43-9d7e-2f1a3b4c5d6e", t: "send", at: 1763640000000, b: { session: "claude:abc", text: "hi" } };
  const counter = 1763640000000123;
  const uploadId = "0f0e0d0c0b0a09080706050403020100";
  const uploadBytes = Buffer.concat([Buffer.from("89504e470d0a1a0a", "hex"), Buffer.alloc(P.CHUNK, 7)]);
  const uploadEnv = { v: 1, id: "1d2c3b4a-5f6e-4d7c-8b9a-0a1b2c3d4e5f", t: "upload", at: 1763640000000, b: P.uploadParts(uploadId, uploadBytes)[1] };
  // Minor 3: always allow. ECDSA signatures are random, so these two are kept (each side verifies them).
  const p256 = P.p256Key(raw(6));
  const need = {
    id: "3:req-1:57-9f3c2a1b7d5e4f60",
    session: "claude:abc",
    kind: "permission",
    tool: "Bash",
    summary: "Run the tests\n(all of them)",
    command: "npm test -- --watch=false",
    explanation: "Runs the tests once",
    risk: "Runs a script of the project",
    what: "Run a command",
    diff: { path: "/Users/ada/p/a.txt", before: "one\n", after: "zwei – ü\n" },
    plan: "1. Test\n2. Ship",
    questions: [{ question: "Which?", options: ["A", "B"], multi: true, allow_other: false }],
    read: { what: "Runs npm test.", why: "To check the change.", check: ["the script in package.json"] },
    details: [
      { name: "timeout", value: "5000" },
      { name: "run_in_background", value: "false" },
    ],
    input: "5e".repeat(32),
    always: [{ id: "1", label: "Always allow `npm test` commands in this project", detail: "Saved to .claude/settings.local.json – für später", scope: "project", file: ".claude/settings.local.json", rules: ["Bash(npm test *)"], update: "a7".repeat(32) }],
    always_nonce: "00f1e2d3c4b5a69788796a5b4c3d2e1f",
  };
  // One with little in it, and what is there cut.
  const cut = { id: "4:0:3-9f3c2a1b7d5e4f60", session: "chat:4", kind: "permission", tool: "Edit", summary: "Edit a.txt", diff: { path: "/a.txt", before: "", after: "x", cut: true }, cut: true };
  const at = 1763640000000;
  const open = "0a1b2c3d4e5f60718293a4b5c6d7e8f9";
  const nonce = "f0e1d2c3b4a5968778695a4b3c2d1e0f";
  const enrol = [macId, deviceId, p256.pub, open, nonce];
  const always = {
    priv: p256.priv,
    key: p256.pub,
    at,
    open,
    commit: P.enrolCommit(macId, deviceId, p256.pub, open),
    nonce,
    enrolBytesSha256: P.sha256Hex(P.enrolBytes(...enrol, at).toString()),
    enrolSig: ENROL_SIG,
    code: P.enrolCode(...enrol),
    need,
    needDigest: P.needDigest(need),
    cutNeed: cut,
    cutNeedDigest: P.needDigest(cut),
    ruleDigest: P.ruleDigest(need.always[0]),
    bytesSha256: P.sha256Hex(P.alwaysBytes(macId, deviceId, need, need.always[0], need.always_nonce, at).toString()),
    sig: ALWAYS_SIG,
  };
  return {
    mac,
    dev,
    macId,
    deviceId,
    pairingId,
    secret: P.b64u(secret),
    relayKey: P.b64u(k.relayKey),
    nameBox,
    proofRelay: P.proof(k.relayKey, claim),
    proofMac: P.proof(k.macKey, claim),
    code: P.pairingCode(k.codeKey, { pairingId, macId, macSignPub: mac.signPub, macBoxPub: mac.boxPub, deviceId, devSignPub: dev.signPub, devBoxPub: dev.boxPub }),
    shared: P.b64u(shared),
    m2d: P.b64u(sk.m2d),
    d2m: P.b64u(sk.d2m),
    envelope: JSON.stringify(env),
    counter,
    sealedD2m: P.seal(sk.d2m, "d2m", macId, deviceId, counter, env),
    requestSig: P.signRequest(mac.signPriv, "send", [macId, deviceId, "m2d", counter, P.sha256Hex("abc")], 1763640000000),
    // Minor 1: an image as upload parts (the data by its SHA-256), and its last part sealed.
    uploadParts: P.uploadParts(uploadId, uploadBytes).map(({ data, ...rest }) => ({ ...rest, dataSha256: P.sha256Hex(data) })),
    uploadEnvelope: JSON.stringify(uploadEnv),
    sealedUpload: P.seal(sk.d2m, "d2m", macId, deviceId, counter + 1, uploadEnv),
    always,
    pushKey: P.b64u(sk.push),
    pushRef: P.pushRef(sk.push, "claude:abc"),
    pairUrl: P.pairUrl({ relay: "https://example.convex.cloud", macId, pairingId, secret: P.b64u(secret), macSignPub: mac.signPub, macBoxPub: mac.boxPub }),
  };
}

if (import.meta.url === `file://${process.argv[1]}`) console.log(JSON.stringify(vectors(), null, 2));
