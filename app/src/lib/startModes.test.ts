// Unit tests for lib/startModes.ts: `node --test app/src/lib/startModes.test.ts` (Node 22.6+ strips the types).

import { test } from "node:test";
import assert from "node:assert/strict";
import { AGY_MODE_NOTE, modeWords, OPENCODE_MODE_NOTE, PERMISSION_MODES, sameKindOfChat, START_MODES, startMode, startProvider } from "./startModes.ts";

const inst = (claude: boolean, codex: boolean) => ({ claude, codex, opencode: false, antigravity: false });
const both = inst(true, true);

test("the caller's choice wins, then the chosen default, then the folder's, then Claude Code", () => {
  assert.equal(startProvider("codex", "claude", "claude", both), "codex");
  assert.equal(startProvider(undefined, "codex", "claude", both), "codex");
  assert.equal(startProvider(undefined, null, "codex", both), "codex");
  assert.equal(startProvider(undefined, null, undefined, both), "claude");
});

test("a CLI that isn't installed gives way to one that is; unknown keeps the choice", () => {
  assert.equal(startProvider(undefined, "codex", undefined, inst(true, false)), "claude");
  assert.equal(startProvider(undefined, null, undefined, inst(false, true)), "codex");
  assert.equal(startProvider(undefined, "codex", undefined, inst(false, false)), "codex");
  assert.equal(startProvider(undefined, "codex", undefined, null), "codex");
});

test("onboarding modes never include the never-ask ones", () => {
  const ids = [...START_MODES.claude, ...START_MODES.codex].map((m) => m.id);
  assert.deepEqual(ids, ["default", "acceptEdits", "plan", "untrusted", "on-request"]);
  assert.equal(modeWords("claude", "acceptEdits"), "Edit files freely, ask before commands");
  assert.equal(modeWords("claude", null), null);
  assert.equal(modeWords("claude", "bypassPermissions"), "bypassPermissions");
});

test("OpenCode offers plan and build, never a bypass", () => {
  assert.deepEqual(START_MODES.opencode.map((m) => m.id), ["plan", "build"]);
  assert.deepEqual(PERMISSION_MODES.opencode.map((m) => m.id).sort(), ["build", "plan"]);
  assert.equal(modeWords("opencode", "plan"), "Read and answer only, change nothing");
  assert.equal(modeWords("opencode", "build"), "Edit files and run commands inside coool's walls");
});

test("the sheet's OpenCode line says what build does without asking, and what its walls stop", () => {
  assert.match(OPENCODE_MODE_NOTE.build, /without asking/);
  for (const w of ["other folders", ".git", "secrets", "agent instruction files", "internet"]) assert.ok(OPENCODE_MODE_NOTE.build.includes(w), w);
  assert.match(OPENCODE_MODE_NOTE.plan, /read-only/);
});

test("a new OpenCode chat starts in build only when build was chosen, else plan; the others keep theirs", () => {
  assert.equal(startMode("opencode", "build"), "build");
  assert.equal(startMode("opencode", "auto"), "plan");
  assert.equal(startMode("opencode", "bypassPermissions"), "plan");
  assert.equal(startMode("opencode", null), "plan");
  assert.equal(startMode("opencode", undefined), "plan");
  assert.equal(startMode("claude", "acceptEdits"), "acceptEdits");
  assert.equal(startMode("codex", null), null);
  assert.equal(startMode("claude", undefined), undefined);
});

test("New chat in this folder keeps the provider and mode: an OpenCode build chat starts another", () => {
  assert.deepEqual(sameKindOfChat({ provider: "opencode", cwd: "/w", permissionMode: "build" }), { provider: "opencode", cwd: "/w", permissionMode: "build" });
  assert.deepEqual(sameKindOfChat({ provider: "opencode", cwd: "/w", permissionMode: "plan" }).permissionMode, "plan");
  assert.equal(startMode("opencode", sameKindOfChat({ provider: "opencode", cwd: "/w", permissionMode: "build" }).permissionMode), "build");
  assert.deepEqual(sameKindOfChat({ provider: "claude", cwd: "/w", permissionMode: "acceptEdits" }), { provider: "claude", cwd: "/w", permissionMode: "acceptEdits" });
  // Unknown or unlisted: Settings' default decides (and OpenCode never gets past build).
  assert.equal(sameKindOfChat({ provider: "opencode", cwd: "/w", permissionMode: null }).permissionMode, undefined);
  assert.equal(sameKindOfChat({ provider: "opencode", cwd: "/w", permissionMode: "bypassPermissions" }).permissionMode, undefined);
  assert.equal(sameKindOfChat({ provider: "codex", cwd: "/w", permissionMode: "on-failure" }).permissionMode, undefined);
});

test("Antigravity offers plan and its default (build), never accept-edits or auto", () => {
  assert.deepEqual(START_MODES.antigravity.map((m) => m.id), ["plan", "default"]);
  assert.deepEqual(PERMISSION_MODES.antigravity.map((m) => m.id).sort(), ["default", "plan"]);
  assert.equal(modeWords("antigravity", "default"), "Edit files and run commands inside coool's walls");
  assert.match(AGY_MODE_NOTE.default, /without asking/);
  for (const w of ["other folders", ".git", "secrets", "agent instruction files", "shell starts nothing", "internet"]) assert.ok(AGY_MODE_NOTE.default.includes(w), w);
  assert.match(AGY_MODE_NOTE.plan, /read-only/);
  assert.equal(startMode("antigravity", "default"), "default");
  for (const m of ["accept-edits", "auto", "build", null, undefined]) assert.equal(startMode("antigravity", m), "plan", String(m));
});
