import assert from "node:assert/strict";
import { test } from "node:test";
import { standInId } from "./standIn.ts";

test("an ended session keeps its stand-in, apart from every other and from real chats", () => {
  const a = standInId("claude", "a");
  assert.equal(standInId("claude", "a"), a);
  assert.notEqual(standInId("codex", "a"), a);
  assert.ok(a <= -1000);
});
