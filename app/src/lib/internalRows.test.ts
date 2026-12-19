import test from "node:test";
import assert from "node:assert/strict";
import { internalFolder, internalLine, internalOf } from "./internalRows.ts";
import type { Shell } from "./types.ts";

const git: Shell = { pid: 73899, command: "git log --format=%H%n%s -n 5", started: 1, cpu: 0, internal: true, cwd: "/Users/mdapro" };

test("internal rows never come from an ended session", () => {
  assert.deepEqual(internalOf({ status: "idle", internal: [git] }), [git]);
  assert.deepEqual(internalOf({ status: "ended", internal: [git] }), []);
  assert.deepEqual(internalOf({ status: "idle" }), []);
  assert.deepEqual(internalOf(null), []);
});

test("folder reads short", () => {
  assert.equal(internalFolder("/Users/mdapro", "/Users/mdapro"), "~");
  assert.equal(internalFolder("/Users/mdapro/Desktop/coool/app"), "coool/app");
  assert.equal(internalFolder("/"), "/");
  assert.equal(internalFolder(undefined), "");
});

test("the line is the real command then the folder", () => {
  assert.equal(internalLine(git, "/Users/mdapro"), "git log --format=%H%n%s -n 5 · ~");
  assert.equal(internalLine({ command: "git status" }), "git status");
});
