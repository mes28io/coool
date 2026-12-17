import { test } from "node:test";
import assert from "node:assert/strict";
import { createGate, isBusy } from "./outside.ts";

const idle = { pointerDown: false, focus: null };

test("busy while a pointer is down or a text field has focus", () => {
  assert.equal(isBusy(idle), false);
  assert.equal(isBusy({ pointerDown: true, focus: null }), true);
  assert.equal(isBusy({ pointerDown: false, focus: { tag: "TEXTAREA", editable: false } }), true);
  assert.equal(isBusy({ pointerDown: false, focus: { tag: "DIV", editable: true } }), true);
  assert.equal(isBusy({ pointerDown: false, focus: { tag: "BUTTON", editable: false } }), false);
});

test("a reload lands at once when idle, waits out a drag, and later deltas follow it in order", () => {
  let busy = false;
  const seen: string[] = [];
  const g = createGate<{ path: string; kind: string; n: number }>(() => busy, (e, late) => seen.push(`${e.n}${late ? "*" : ""}`));
  g.push({ path: "a", kind: "reload", n: 1 });
  assert.deepEqual(seen, ["1"]);
  busy = true;
  g.push({ path: "a", kind: "step", n: 2 }); // not a reload: goes through
  g.push({ path: "a", kind: "reload", n: 3 });
  g.push({ path: "a", kind: "step", n: 4 }); // a delta on the reloaded document: waits behind it
  g.push({ path: "b", kind: "step", n: 5 }); // another file is unaffected
  assert.deepEqual(seen, ["1", "2", "5"]);
  assert.equal(g.waiting("a"), true);
  assert.equal(g.flush(), true, "still busy");
  assert.deepEqual(seen, ["1", "2", "5"]);
  busy = false;
  assert.equal(g.flush(), false);
  assert.deepEqual(seen, ["1", "2", "5", "3*", "4*"]);
  assert.equal(g.waiting("a"), false);
});
