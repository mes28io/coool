import assert from "node:assert/strict";
import { test } from "node:test";
import { dragEndKind } from "./assetDrag.ts";

test("only a pointerup drops; every other ending cancels", () => {
  assert.equal(dragEndKind({ type: "pointerup" }), "drop");
  for (const type of ["pointercancel", "lostpointercapture", "blur"]) assert.equal(dragEndKind({ type }), "cancel", type);
  assert.equal(dragEndKind({ type: "keydown", key: "Escape" }), "cancel");
  assert.equal(dragEndKind({ type: "keydown", key: "a" }), null);
  assert.equal(dragEndKind({ type: "pointermove", buttons: 0 }), "cancel");
  assert.equal(dragEndKind({ type: "pointermove", buttons: 1 }), null);
  assert.equal(dragEndKind({ type: "click" }), null);
});
