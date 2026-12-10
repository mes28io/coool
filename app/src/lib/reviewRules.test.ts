// Review notes on diff lines (lib/reviewRules.ts). Run: node --test app/src/lib/reviewRules.test.ts (Node 24 strips the types).

import assert from "node:assert/strict";
import { test } from "node:test";
import type { DiffLine } from "./changesRules.ts";
import { anchorOf, firstWords, formatReviewNotes, noteLabel, pickedLines, quoteLines, sortNotes, withReviewNotes, type ReviewAnchor, type ReviewNote } from "./reviewRules.ts";

// A hunk: two unchanged lines, two removed, three added, one unchanged (old 40.., new 40..).
const lines: DiffLine[] = [
  { k: " ", t: "fn search(q: &str) {", o: 40, n: 40 },
  { k: " ", t: "    let cfg = config();", o: 41, n: 41 },
  { k: "-", t: "    let lim = Limiter::new(10);", o: 42 },
  { k: "-", t: "    lim.check()?;", o: 43 },
  { k: "+", t: "    let lim = Limiter::new(20);", n: 42 },
  { k: "+", t: "    lim.check()?;", n: 43 },
  { k: "+", t: "    log::debug!(\"q={q}\");", n: 44 },
  { k: " ", t: "}", o: 44, n: 45 },
];
const h = { id: "h1", lines };

let seq = 0;
const note = (a: ReviewAnchor | null, text: string): ReviewNote => ({ ...a!, id: `n${++seq}`, text, at: seq });

test("a multi-line range on added lines: new side, new numbers, quoted", () => {
  const a = anchorOf("src/routes/search.rs", h, 4, 5)!;
  assert.equal(a.side, "new");
  assert.equal(a.start, 42);
  assert.equal(a.end, 43);
  assert.equal(noteLabel(a), "src/routes/search.rs:42-43");
  assert.equal(
    formatReviewNotes([note(a, "Use the limiter from config here, not a new one.")]),
    ["Review notes on your changes:", "1. src/routes/search.rs:42-43 (new side)", "   > let lim = Limiter::new(20);", "   > lim.check()?;", "   Use the limiter from config here, not a new one."].join("\n"),
  );
});

test("the drag direction doesn't matter", () => {
  assert.deepEqual(anchorOf("a.rs", h, 5, 4), anchorOf("a.rs", h, 4, 5));
});

test("removed lines only: old side, old numbers", () => {
  const a = anchorOf("src/routes/search.rs", h, 2, 3)!;
  assert.equal(a.side, "old");
  assert.equal(noteLabel(a), "src/routes/search.rs:42-43");
  const text = formatReviewNotes([note(a, "Why drop the check?")]);
  assert.match(text, /^1\. src\/routes\/search\.rs:42-43 \(old side, removed lines\)$/m);
  assert.match(text, /^ {3}> let lim = Limiter::new\(10\);$/m);
});

test("a selection over removed and added lines: new numbers, quote marked - and +", () => {
  const a = anchorOf("a.rs", h, 1, 4)!;
  assert.equal(a.side, "new");
  assert.equal(a.start, 41);
  assert.equal(a.end, 42);
  assert.deepEqual(quoteLines(a.quote), ["  let cfg = config();", "- let lim = Limiter::new(10);", "- lim.check()?;", "+ let lim = Limiter::new(20);"]);
  assert.match(formatReviewNotes([note(a, "x")]), /a\.rs:41-42 \(new side; quote marks removed lines -, added \+\)/);
});

test("side by side: a pick on one side keeps that side's lines", () => {
  assert.deepEqual(pickedLines(h, 1, 6, "+"), [1, 4, 5, 6]);
  assert.deepEqual(pickedLines(h, 1, 6, "-"), [1, 2, 3]);
  const left = anchorOf("a.rs", h, 1, 3, "-")!;
  // The old side's numbers, also for the unchanged line in it.
  assert.equal(left.side, "old");
  assert.equal(noteLabel(left), "a.rs:41-43");
  const right = anchorOf("a.rs", h, 2, 2, "+");
  assert.equal(right, null);
});

test("a single line reads as one number", () => {
  assert.equal(noteLabel(anchorOf("a.rs", h, 7, 7)!), "a.rs:45");
});

test("long selections are trimmed to six quoted lines, long lines cut", () => {
  const many: DiffLine[] = Array.from({ length: 20 }, (_, i) => ({ k: "+" as const, t: `  line ${i + 1}${i === 0 ? " " + "x".repeat(300) : ""}`, n: 100 + i }));
  const a = anchorOf("big.ts", { id: "h", lines: many }, 0, 19)!;
  const q = quoteLines(a.quote);
  assert.equal(q.length, 6);
  assert.equal(q[4], "… (15 more lines)");
  assert.equal(q[5], "line 20");
  assert.ok(q[0].length <= 160 && q[0].endsWith("…"));
  const text = formatReviewNotes([note(a, "Split this up.")]);
  assert.match(text, /big\.ts:100-119/);
  assert.equal(text.split("\n").filter((l) => l.startsWith("   > ")).length, 6);
});

test("odd file names are quoted; plain ones aren't", () => {
  assert.equal(noteLabel({ file: "docs/My Notes.md", start: 3, end: 3 }), '"docs/My Notes.md":3');
  assert.equal(noteLabel({ file: "a:b.ts", start: 1, end: 2 }), '"a:b.ts":1-2');
  assert.equal(noteLabel({ file: 'say "hi".txt', start: 1, end: 1 }), '"say \\"hi\\".txt":1');
  assert.equal(noteLabel({ file: "src/über/ñ-file.rs", start: 7, end: 9 }), "src/über/ñ-file.rs:7-9");
});

test("several files: ordered by path, then line", () => {
  const b9 = note({ ...anchorOf("b.rs", h, 7, 7)!, start: 9, end: 9 }, "third");
  const a40 = note(anchorOf("a.rs", h, 0, 0)!, "first");
  const b2 = note({ ...anchorOf("b.rs", h, 7, 7)!, start: 2, end: 2 }, "second");
  const text = formatReviewNotes([b9, a40, b2]);
  const heads = text.split("\n").filter((l) => /^\d+\. /.test(l));
  assert.deepEqual(heads, ["1. a.rs:40 (new side)", "2. b.rs:2 (new side)", "3. b.rs:9 (new side)"]);
  assert.deepEqual(sortNotes([b9, a40, b2]).map((n) => n.text), ["first", "second", "third"]);
});

test("the old side comes before the new on the same line number", () => {
  const n1 = note(anchorOf("a.rs", h, 4, 4)!, "new 42");
  const o1 = note(anchorOf("a.rs", h, 2, 2)!, "old 42");
  assert.deepEqual(sortNotes([n1, o1]).map((n) => n.text), ["old 42", "new 42"]);
});

test("a multi-line note keeps its lines, indented under its number", () => {
  const text = formatReviewNotes([note(anchorOf("a.rs", h, 0, 0)!, "One.\n\nTwo.  ")]);
  assert.deepEqual(text.split("\n").slice(-3), ["   One.", "", "   Two."]);
});

test("notes ride after the message, or alone", () => {
  const n = note(anchorOf("a.rs", h, 0, 0)!, "hi");
  assert.equal(withReviewNotes("Looks good otherwise.  ", [n]), `Looks good otherwise.\n\n${formatReviewNotes([n])}`);
  assert.equal(withReviewNotes("", [n]), formatReviewNotes([n]));
  assert.equal(withReviewNotes("same", []), "same");
  // An empty note is never sent.
  assert.equal(withReviewNotes("same", [note(anchorOf("a.rs", h, 0, 0)!, "  ")]), "same");
});

test("first words for the chip", () => {
  assert.equal(firstWords("Use the limiter"), "Use the limiter");
  assert.equal(firstWords("Use the limiter from config here, not a new one, and log it", 24), "Use the limiter from…");
  assert.equal(firstWords("  a\n b "), "a b");
});
