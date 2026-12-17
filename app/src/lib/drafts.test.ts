// The shared per-chat draft (lib/drafts.ts). Run: node --test app/src/lib/drafts.test.ts

import assert from "node:assert/strict";
import { test } from "node:test";
import { draftOf, onDraftChange, setDraft } from "./drafts.ts";

test("watchers hear each change once, per chat", () => {
  const seen: [number | string, string][] = [];
  const off = onDraftChange((c, t) => seen.push([c, t]));
  setDraft(7, "hello");
  setDraft(7, "hello");
  assert.equal(draftOf(7), "hello");
  assert.equal(draftOf(8), "");
  setDraft(7, "  ");
  off();
  setDraft(7, "later");
  assert.deepEqual(seen, [[7, "hello"], [7, ""]]);
  setDraft(7, "");
});
