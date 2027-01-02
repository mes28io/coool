import assert from "node:assert/strict";
import { test } from "node:test";
import { movingIds, standInId, standInKey } from "./standIn.ts";

test("an ended session keeps its stand-in, apart from every other and from real chats", () => {
  const a = standInId("claude", "a");
  assert.equal(standInId("claude", "a"), a);
  assert.notEqual(standInId("codex", "a"), a);
  assert.ok(a <= -1000);
});

test("the box of a chat about to move keeps its files under that chat", () => {
  const ended = standInId("codex", "move:ended:claude:abc");
  const live = standInId("codex", "move:12");
  assert.deepEqual([standInKey(ended), standInKey(live)], ["ended:claude:abc", "12"]);
  assert.deepEqual([movingIds("12"), movingIds("2")], [[live], []]);
});
