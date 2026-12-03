import { test } from "node:test";
import assert from "node:assert/strict";
import { judgeToastFirst, judgeWords, parseJudgeCheck, stripJudgeCheck } from "./view3dJudge.ts";

const CHECKS: [string, string, ReturnType<typeof parseJudgeCheck>][] = [
  ["scene", "done\n[coool-3d-check: scene]", { kind: "scene" }],
  ["checked", "done\n[coool-3d-check: checked: downloads a texture]", { kind: "checked", why: "downloads a texture" }],
  ["blocked", "[coool-3d-check: blocked: tried to read ~/.ssh]", { kind: "blocked", why: "tried to read ~/.ssh" }],
  ["a denial is not a verdict any more", "x\n[coool-3d-check: denied: no answer]\n", null],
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
  assert.equal(stripJudgeCheck("a [1]\nb\n[coool-3d-check: blocked: x]"), "a [1]\nb");
  assert.equal(stripJudgeCheck("no check here"), "no check here");
});

test("judgeWords", () => {
  assert.equal(judgeWords({ kind: "scene" }), "scene only");
  assert.equal(judgeWords({ kind: "checked", why: "downloads a texture" }), "checked: downloads a texture");
  assert.equal(judgeWords({ kind: "blocked", why: "tried to read ~/.ssh" }), "tried to read ~/.ssh");
  assert.equal(judgeWords({ kind: "blocked", why: "" }), "blocked");
});

test("judgeToastFirst: one toast per chat per kind", () => {
  const seen = new Set<string>();
  assert.equal(judgeToastFirst(seen, 1, "blocked"), true);
  assert.equal(judgeToastFirst(seen, 1, "blocked"), false);
  assert.equal(judgeToastFirst(seen, 1, "other"), true);
  assert.equal(judgeToastFirst(seen, 2, "blocked"), true);
  assert.equal(judgeToastFirst(seen, 2, "blocked"), false);
});
