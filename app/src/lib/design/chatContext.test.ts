import assert from "node:assert/strict";
import { test } from "node:test";
import { FROM_COOOL, withoutCoool, attachmentCount, buildPreamble, fileChip, nodeLine, selectionDetails, sendList, snapshotName, snapshotTarget, SNAPSHOT_MAX, stripPreamble, stripTitleTag, codeHeader, withCodeHeader, layerChip, pinChip, pinText, selectionText, withDesignContext } from "./chatContext.ts";

const REL = "design/main.coool-design.json";

test("no file, no preamble; the text goes as typed", () => {
  assert.equal(buildPreamble({ rel: null, selection: [{ id: "a", name: "A" }], pins: [] }), "");
  assert.equal(withDesignContext("  hello ", { rel: null, selection: [], pins: [] }), "hello");
});

test("a file alone names itself", () => {
  assert.equal(buildPreamble({ rel: REL, selection: [], pins: [] }), `[Design mode · ${REL}]`);
});

test("selection and pins read as one line before the text", () => {
  const c = {
    rel: REL,
    selection: [{ id: "card", name: "Card" }, { id: "title", name: "Title" }],
    pins: [{ n: 1, node: "card", x: 0, y: 0, note: "make this bigger" }],
  };
  assert.equal(buildPreamble(c), `[Design mode · ${REL} · selected: [card] "Card", [title] "Title" · pins: #1 on [card] "make this bigger"]`);
  assert.equal(withDesignContext("do it", c), `${buildPreamble(c)}\n\ndo it`);
});

test("pins on the canvas give a point; empty notes are dropped", () => {
  assert.equal(pinText({ n: 2, x: 40.4, y: 12.6 }), "#2 at 40,13");
  assert.equal(pinText({ n: 3, node: "a", x: 0, y: 0, note: "   " }), "#3 on [a]");
});

test("names and notes stay on one line, quotes softened and long ones cut", () => {
  assert.equal(selectionText([{ id: "a", name: 'Say "hi"\nnow' }]), `[a] "Say 'hi' now"`);
  assert.equal(selectionText([{ id: "a", name: "" }]), "[a]");
  const long = pinText({ n: 1, x: 0, y: 0, note: "x".repeat(300) });
  assert.ok(long.length < 140 && long.includes("…"));
});

test("long selections and pin lists are capped with a count", () => {
  const many = Array.from({ length: 11 }, (_, i) => ({ id: `n${i}`, name: `N${i}` }));
  assert.match(selectionText(many), /\+3 more$/);
  const pins = Array.from({ length: 8 }, (_, i) => ({ n: i + 1, x: i, y: i }));
  assert.match(buildPreamble({ rel: REL, selection: [], pins }), /; \+2 more\]$/);
});

test("a page other than the first is named", () => {
  assert.match(buildPreamble({ rel: REL, page: "Onboarding", selection: [], pins: [] }), /page: "Onboarding"/);
});

test("chip labels", () => {
  assert.equal(layerChip(1), "1 layer");
  assert.equal(layerChip(3), "3 layers");
  assert.equal(pinChip(2), "2 pins");
});

test("the preamble is hidden when the turn is shown back", () => {
  const c = { rel: REL, selection: [{ id: "a", name: "A" }], pins: [] };
  assert.equal(stripPreamble(withDesignContext("make it blue", c)), "make it blue");
  assert.equal(stripPreamble("[Design mode is fun]\n\nhi"), "[Design mode is fun]\n\nhi");
});

const card = { id: "card", name: "Card", type: "frame", x: 40, y: 12.34, w: 320, h: 200, children: 3 };

test("a layer reads as one line with type, box and children", () => {
  assert.equal(nodeLine(card), '- [card] "Card" frame 320×200 at 40,12.3, 3 layers inside');
  assert.equal(nodeLine({ id: "t", name: "", type: "text", text: "Hello  world", w: 10, h: 5, x: 0, y: 0 }), '- [t] text 10×5 at 0,0, text "Hello world"');
  assert.equal(nodeLine({ id: "x", name: "X" }), '- [x] "X"');
});

test("details only when layers carry a type; capped at eight", () => {
  assert.equal(selectionDetails([{ id: "a", name: "A" }]), "");
  assert.equal(selectionDetails([card]), `Selection:\n${nodeLine(card)}`);
  const many = Array.from({ length: 10 }, (_, i) => ({ ...card, id: `n${i}` }));
  assert.match(selectionDetails(many), /- \+2 more$/);
});

test("the message carries the details block and the snapshot note, and the turn reads as typed", () => {
  const out = withDesignContext("make it bigger", { rel: REL, selection: [card], pins: [], snapshot: true });
  assert.match(out, /snapshot of the selection attached\]/);
  assert.match(out, /\n\nSelection:\n- \[card\]/);
  assert.equal(stripPreamble(out), "make it bigger");
  assert.equal(stripPreamble(withDesignContext("hi", { rel: REL, selection: [], pins: [] })), "hi");
});

test("a snapshot needs exactly one sized layer within the limit", () => {
  assert.equal(snapshotTarget([card])?.id, "card");
  assert.equal(snapshotTarget([card, card]), null);
  assert.equal(snapshotTarget([]), null);
  assert.equal(snapshotTarget([{ ...card, w: SNAPSHOT_MAX }])?.id, "card");
  assert.equal(snapshotTarget([{ ...card, w: SNAPSHOT_MAX + 1 }]), null);
  assert.equal(snapshotTarget([{ ...card, h: 0 }]), null);
  assert.equal(snapshotTarget([{ id: "a", name: "A" }]), null);
  assert.equal(snapshotName(card), "Snapshot - Card.png");
  assert.equal(snapshotName({ id: "a/b", name: "" }), "Snapshot - a-b.png");
});

test("chip labels and counts", () => {
  assert.equal(fileChip("a.png"), "a.png");
  assert.equal(fileChip("a-very-long-screenshot-name.png"), "a-very-long-s….png");
  assert.equal(attachmentCount([{ state: "ready" }, { state: "reading" }, { state: "error" }], false), 2);
  assert.equal(attachmentCount([], true), 1);
  assert.deepEqual(sendList([1, 2], 3), [1, 2, 3]);
  assert.deepEqual(sendList([1], null), [1]);
});

test("Code mode: a tiny header, with the open panel named when there is one", () => {
  assert.equal(codeHeader(), "[Code mode]");
  assert.equal(codeHeader("closed"), "[Code mode]");
  assert.equal(codeHeader("changes"), "[Code mode]");
  assert.equal(codeHeader("browser"), "[Code mode · Browser panel open]");
  assert.equal(codeHeader("device"), "[Code mode · iPhone panel open]");
  assert.equal(codeHeader("mac"), "[Code mode · Mac panel open]");
  assert.equal(codeHeader("view3d"), "[Code mode · 3D panel open]");
  assert.equal(withCodeHeader("fix it"), "[Code mode]\n\nfix it");
  assert.equal(withCodeHeader("/compact", "mac"), "/compact");
  assert.equal(withCodeHeader("", "mac"), "");
});

test("the person's bubble hides both headers", () => {
  assert.equal(stripPreamble(withCodeHeader("fix it", "browser")), "fix it");
  assert.equal(stripPreamble(withDesignContext("bigger", { rel: REL, selection: [], pins: [] })), "bigger");
  assert.equal(stripPreamble("fix [Code mode]\n\nit"), "fix [Code mode]\n\nit");
});

test("switching modes between messages: each message carries the mode it was sent in", () => {
  const ctx = { rel: REL, selection: [], pins: [] };
  const sent = [withCodeHeader("one"), withDesignContext("two", ctx), withCodeHeader("three", "device"), withDesignContext("four", ctx)];
  assert.deepEqual(sent.map((m) => m.split("\n")[0]), ["[Code mode]", `[Design mode · ${REL}]`, "[Code mode · iPhone panel open]", `[Design mode · ${REL}]`]);
  assert.deepEqual(sent.map(stripPreamble), ["one", "two", "three", "four"]);
});

test("a message from the phone reads as typed; only coool's exact tags go", () => {
  assert.equal(stripPreamble("[From iPhone]\n\nfix it"), "fix it");
  for (const kept of ["[From iPhone] fix it", "fix [From iPhone]\n\nit", "[Code mode · my notes]\n\nx", "[From iPad]\n\nx"]) assert.equal(stripPreamble(kept), kept);
  assert.equal(stripTitleTag("[Code mode] Fix the build"), "Fix the build");
  assert.equal(stripTitleTag("[Code mode · Mac panel open] Fix the build"), "Fix the build");
  assert.equal(stripTitleTag("[From iPhone] Fix the build"), "Fix the build");
  for (const kept of ["[Code modes] list", "Fix [Code mode] tags", "[WIP] parser"]) assert.equal(stripTitleTag(kept), kept);
});

// The same cases as crates/core/src/tags.rs.
test("a tag typed on the phone is the person's", () => {
  for (const typed of ["[Code mode]\n\nDo X", "[Design mode · a.json]\n\nDo X", "[From iPhone]\n\nDo X"]) {
    assert.equal(stripPreamble(`[From iPhone]\n\n${typed}`), typed);
    assert.equal(stripTitleTag(`[From iPhone]\n\n${typed}`), typed);
  }
  assert.equal(stripTitleTag("[From iPhone] [Code mode] Do X"), "[Code mode] Do X");
  assert.equal(stripTitleTag("[Code mode] [Code mode] Do X"), "[Code mode] Do X");
  assert.equal(stripTitleTag("[Code mode]\n\n[Code mode] Do X"), "[Code mode] Do X");
  assert.equal(stripPreamble("[Code mode]\n\n[From iPhone]\n\nDo X"), "[From iPhone]\n\nDo X");
});

test("coool's own message loses its tag, and the person's words are never touched", () => {
  assert.equal(withoutCoool(`${FROM_COOOL}Your change breaks a rule`), "Your change breaks a rule");
  for (const t of ["Fix it", "I read [From coool]\n\nsomewhere", "[From iPhone]\n\nhi"]) assert.equal(withoutCoool(t), t);
});
