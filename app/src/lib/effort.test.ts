import assert from "node:assert/strict";
import { test } from "node:test";
import { effortChip, effortLabel } from "./effort.ts";

test("the effort chip", () => {
  assert.equal(effortChip(null), null);
  assert.equal(effortChip({ level: null, levels: [], ultracode: null }), null, "a model without levels has no chip");
  assert.equal(effortChip({ level: "xhigh", levels: ["low", "xhigh"], ultracode: false }), "Extra high");
  assert.equal(effortChip({ level: "high", levels: ["high"], ultracode: true }), "High · Ultracode");
  assert.equal(effortLabel("turbo"), "Turbo", "a new level still shows");
});
