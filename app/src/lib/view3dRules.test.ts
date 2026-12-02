import { test } from "node:test";
import assert from "node:assert/strict";
import { applyMessage, contextLine, EMPTY_PICK, errorHint, errorTitle, isEmpty, metres, pinChip, pinMark, selectionChip, splitContext, withContext } from "./view3dRules.ts";

test("selection and pins from the page's messages", () => {
  let p = applyMessage(EMPTY_PICK, { type: "selection", objects: [{ name: "Tree_Pine.012", type: "MESH", dimensions: [2, 2, 6.1] }, { name: "Rock.003" }, { nope: 1 }, "Fence"] });
  assert.deepEqual(
    p.selection.map((o) => o.name),
    ["Tree_Pine.012", "Rock.003", "Fence"],
  );
  assert.deepEqual(p.selection[0].dimensions, [2, 2, 6.1]);
  p = applyMessage(p, { type: "pins", pins: [{ n: 1, position: [2.4, -1, 0] }, { n: 2, position: [1, "x", 0] }, { position: [0, 0, 1] }] });
  assert.deepEqual(p.pins, [
    { n: 1, position: [2.4, -1, 0] },
    { n: 3, position: [0, 0, 1] },
  ]);
  assert.equal(applyMessage(p, { type: "stats", fps: 60 }), p);
  assert.equal(isEmpty(applyMessage(applyMessage(p, { type: "selection", objects: [] }), { type: "pins", pins: [] })), true);
});

test("chips read as the brief shows them", () => {
  assert.equal(selectionChip([{ name: "Tree_Pine.012" }, { name: "a" }, { name: "b" }, { name: "c" }]), "Tree_Pine.012 +3");
  assert.equal(selectionChip([{ name: "Rock" }]), "Rock");
  assert.equal(selectionChip([]), "");
  assert.equal(pinChip({ n: 1, position: [2.4, -1, 0] }), "① (2.4, −1.0, 0.0)");
  assert.equal(pinMark(20), "⑳");
  assert.equal(pinMark(21), "#21");
  assert.equal(metres(-0.04), "0.0");
  assert.equal(metres(-0.06), "−0.1");
});

test("the context line rides with the prompt and comes back as chips", () => {
  const p = { selection: [{ name: "Tree_Pine.012", type: "MESH", dimensions: [2, 2, 6.1] as [number, number, number] }, { name: 'Odd "name"' }], pins: [{ n: 1, position: [2.4, -1, 0] as [number, number, number] }] };
  const line = contextLine(p);
  assert.equal(line, '<view3d selection="Tree_Pine.012 (MESH, 2 × 2 × 6.1 m), Odd &quot;name&quot;" pins="1 at (2.4, -1, 0) m"/>');
  assert.equal(contextLine(EMPTY_PICK), "");
  const sent = withContext("make this taller ", p);
  assert.equal(sent, `make this taller\n\n${line}`);
  assert.equal(withContext("hi", EMPTY_PICK), "hi");
  assert.equal(withContext("", p), line);
  const back = splitContext(sent);
  assert.equal(back.text, "make this taller");
  assert.deepEqual(back.chips, ["Tree_Pine.012 +1", "① (2.4, −1.0, 0.0)"]);
  // Attachment lines after it stay where they are; text without one is untouched.
  const withAtt = `${sent}\n<attachment kind="file" name="a" type="t" size="1"/>`;
  assert.equal(splitContext(withAtt).text, 'make this taller\n\n<attachment kind="file" name="a" type="t" size="1"/>');
  assert.deepEqual(splitContext("plain <view3d/> inline"), { text: "plain <view3d/> inline", chips: [] });
  assert.deepEqual(splitContext('<view3d pins="2 at (0, 0, 1) m"/>'), { text: "", chips: ["② (0.0, 0.0, 1.0)"] });
});

test("error headings", () => {
  assert.equal(errorTitle("not_installed"), "Davids isn't installed");
  assert.equal(errorTitle("blender_missing"), "Blender is missing");
  assert.equal(errorTitle("crashed"), "The 3D engine crashed");
  assert.equal(errorTitle("whatever"), "The 3D engine couldn't start");
});

test("error headings and next steps for the engine's start errors", () => {
  assert.equal(errorTitle("daemon_missing"), "Davids is missing a file");
  assert.equal(errorHint("daemon_missing"), "Some of the files Davids needs are missing. Reinstall Davids.");
  assert.equal(errorTitle("project_error"), "The project folder can't be used");
  assert.match(errorHint("project_error"), /exists/);
  assert.equal(errorTitle("port_in_use"), "A connection is busy");
  assert.match(errorHint("port_in_use"), /Restart the 3D panel/);
  assert.equal(errorTitle("engine_error"), "The 3D engine failed to start");
  assert.equal(errorHint("engine_error"), "Restart the 3D panel. The details are in the log.");
  assert.equal(errorHint("whatever"), "");
  for (const c of ["daemon_missing", "project_error", "port_in_use", "engine_error"]) assert.doesNotMatch(errorTitle(c) + errorHint(c), /port\b|daemon|commit|branch/i);
});
