import { test } from "node:test";
import assert from "node:assert/strict";
import { isLadderWait, waitedHelpers, waitLabel } from "./ladderWait.ts";
import { toolRow } from "./toolNames.ts";
import type { HelperInfo } from "./ladderHelpers.ts";

const h = (parent: number, title: string, done = false): HelperInfo => ({ parent, depth: 1, model: "sonnet", title, worktree: null, done });

test("only coool's own wait tool is a ladder wait", () => {
  assert.ok(isLadderWait("mcp__coool-ladder__wait"));
  assert.ok(isLadderWait("coool-ladder.wait"));
  assert.ok(!isLadderWait("mcp__coool-ladder__spawn"));
  assert.ok(!isLadderWait("mcp__other__wait"));
  assert.ok(!isLadderWait("Wait"));
});

test("a wait waits for the ids it names, else every running helper of its lead", () => {
  const helpers = { 5: h(1, "Renders"), 6: h(1, "Docs", true), 7: h(2, "Other"), 8: h(1, "Tests") };
  assert.deepEqual(waitedHelpers({}, 1, helpers), [5, 8]);
  assert.deepEqual(waitedHelpers({ helpers: [6] }, 1, helpers), [6]);
  assert.deepEqual(waitedHelpers({ helpers: [7, 5] }, 1, helpers), [5], "never another lead's helper");
  assert.deepEqual(waitedHelpers(null, 3, helpers), []);
  assert.deepEqual(waitedHelpers({}, 1, helpers, '[{"helper": 6, "state": "done"}, {"helper": 6}]'), [6], "a finished wait names what it returned");
});

test("the row says who it waits for, and who needs the person", () => {
  assert.equal(waitLabel(["Renders"], [], true), "Waiting for Renders");
  assert.equal(waitLabel(["a", "b", "c"], [], true), "Waiting for 3 helpers");
  assert.equal(waitLabel(["Renders"], ["Renders"], true), "Renders needs you");
  assert.equal(waitLabel(["a", "b"], ["a", "b"], true), "2 helpers need you");
  assert.equal(waitLabel(["Renders"], ["Renders"], false), "Waited for Renders", "an ended wait never says needs you");
  assert.equal(waitLabel([], [], true), "Waiting for helpers");
  assert.equal(waitLabel(["Make the renders folder and copy every screenshot into it"], [], true), "Waiting for Make the renders folder and copy every…");
});

test("the wait step reads as waiting for helpers wherever its row is shown", () => {
  assert.equal(toolRow({ name: "mcp__coool-ladder__wait", input: {}, running: true }).label, "Waiting for helpers");
  assert.equal(toolRow({ name: "coool-ladder.wait", input: {}, running: false, ok: false }).label, "Waited for helpers");
  assert.equal(toolRow({ name: "mcp__coool-ladder__wait", input: {}, running: false }).soft, true, "a timed-out wait is nothing to act on");
});
