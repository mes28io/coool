// Unit tests for lib/reaction.ts: `node --test app/src/lib/reaction.test.ts` (Node 22.6+ strips the types).

import { test } from "node:test";
import assert from "node:assert/strict";
import { loneEmoji } from "./reaction.ts";

test("one emoji counts, in every form", () => {
  assert.equal(loneEmoji("👍"), "👍");
  assert.equal(loneEmoji("🇳🇱"), "🇳🇱");
  assert.equal(loneEmoji("👨‍👩‍👧‍👦"), "👨‍👩‍👧‍👦");
  assert.equal(loneEmoji("👍🏽"), "👍🏽");
  assert.equal(loneEmoji("❤️"), "❤️");
  assert.equal(loneEmoji("🏳️‍🌈"), "🏳️‍🌈");
  assert.equal(loneEmoji("1️⃣"), "1️⃣");
});

test("whitespace around it is fine", () => {
  assert.equal(loneEmoji("  🙏\n"), "🙏");
});

test("anything more is a message", () => {
  assert.equal(loneEmoji("👍 thanks"), null);
  assert.equal(loneEmoji("thanks 👍"), null);
  assert.equal(loneEmoji("👍👍"), null);
  assert.equal(loneEmoji("👍 👍"), null);
  assert.equal(loneEmoji("👍\n\nDone."), null);
});

test("plain characters are not emoji", () => {
  for (const t of ["", "  ", "1", "#", "*", "a", "ok", "©", "."]) assert.equal(loneEmoji(t), null, JSON.stringify(t));
});
