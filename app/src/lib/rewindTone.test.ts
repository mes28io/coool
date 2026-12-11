import assert from "node:assert/strict";
import { test } from "node:test";
import { undoTone } from "./rewindTone.ts";

const r = (p: object) => ({ ok: false, written: [] as string[], trashed: [] as string[], refused: [] as [string, string][], ...p });

test("undoTone: a partial, safe undo is neutral; a failure or nothing put back is an error", () => {
  assert.equal(undoTone(r({ ok: true, written: ["a"] })), "info");
  assert.equal(undoTone(r({ written: ["a", "c"], refused: [["b.txt", "changed after"]] })), "info");
  assert.equal(undoTone(r({ trashed: ["n"], refused: [["b.txt", "x"]] })), "info");
  assert.equal(undoTone(r({ written: ["a"], refused: [["b.txt", "x"]], failed: [["c", "disk"]] })), "error");
  assert.equal(undoTone(r({ refused: [["b.txt", "x"]] })), "error");
  assert.equal(undoTone(r({})), "error");
});
