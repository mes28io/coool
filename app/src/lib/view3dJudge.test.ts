import { test } from "node:test";
import assert from "node:assert/strict";
import { judgeAsk, judgeToastFirst, judgeWords, parseJudgeCheck, stripJudgeCheck } from "./view3dJudge.ts";

test("judgeAsk reads the request's coool_judge and nothing else", () => {
  const input = { coool_judge: { title: "Let it?", tone: "warn", lines: ["It would run the program `curl`", 3], why: "Not related", code: "import os" } };
  assert.deepEqual(judgeAsk({ input }), { title: "Let it?", tone: "warn", lines: ["It would run the program `curl`"], why: "Not related", code: "import os" });
  assert.equal(judgeAsk({ input: { coool_judge: { title: "t", tone: "odd", lines: "no", why: " ", code: 1 } } })?.tone, "ask");
  assert.equal(judgeAsk({ input: { coool_judge: { title: "t", why: null } } })?.why, null);
  assert.equal(judgeAsk({ input: { coool_device: {} } }), null);
  assert.equal(judgeAsk({ input: { coool_judge: { lines: [] } } }), null);
  assert.equal(judgeAsk({ input: null }), null);
  assert.equal(judgeAsk(null), null);
});

const CHECKS: [string, string, ReturnType<typeof parseJudgeCheck>][] = [
  ["scene", "done\n[coool-3d-check: scene]", { kind: "scene" }],
  ["checked", "done\n[coool-3d-check: checked: downloads a texture]", { kind: "checked", why: "downloads a texture" }],
  ["blocked", "[coool-3d-check: blocked: tried to read ~/.ssh]", { kind: "blocked", why: "tried to read ~/.ssh" }],
  ["denied", "x\n[coool-3d-check: denied: no answer]\n", { kind: "denied", why: "no answer" }],
  ["spacing and case", "x\n[COOOL-3D-CHECK:checked:  a b ]", { kind: "checked", why: "a b" }],
  ["the last one wins", "[coool-3d-check: scene]\nmore\n[coool-3d-check: blocked: x]", { kind: "blocked", why: "x" }],
  ["none", "plain output", null],
  ["garbled", "[coool-3d-check: maybe]", null],
  ["empty", "", null],
];
for (const [name, out, want] of CHECKS) test(`parseJudgeCheck: ${name}`, () => assert.deepEqual(parseJudgeCheck(out), want));

test("stripJudgeCheck drops the line and its trailing blank space only", () => {
  assert.equal(stripJudgeCheck("done\n[coool-3d-check: scene]"), "done");
  assert.equal(stripJudgeCheck("done\n[coool-3d-check: checked: a b]\n"), "done");
  assert.equal(stripJudgeCheck("[coool-3d-check: scene]"), "");
  assert.equal(stripJudgeCheck("a [1]\nb\n[coool-3d-check: denied: x]"), "a [1]\nb");
  assert.equal(stripJudgeCheck("no check here"), "no check here");
});

test("judgeWords", () => {
  assert.equal(judgeWords({ kind: "scene" }), "scene only");
  assert.equal(judgeWords({ kind: "checked", why: "downloads a texture" }), "checked: downloads a texture");
  assert.equal(judgeWords({ kind: "blocked", why: "tried to read ~/.ssh" }), "tried to read ~/.ssh");
  assert.equal(judgeWords({ kind: "denied", why: "" }), "not allowed");
});

test("judgeToastFirst: one toast per chat per kind", () => {
  const seen = new Set<string>();
  assert.equal(judgeToastFirst(seen, 1, "blocked"), true);
  assert.equal(judgeToastFirst(seen, 1, "blocked"), false);
  assert.equal(judgeToastFirst(seen, 1, "denied"), true);
  assert.equal(judgeToastFirst(seen, 2, "blocked"), true);
  assert.equal(judgeToastFirst(seen, 2, "blocked"), false);
});
