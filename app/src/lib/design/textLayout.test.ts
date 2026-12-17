import { test } from "node:test";
import assert from "node:assert/strict";
import { applyCase, baselineOf, decorationLine, layoutText, listMarker, mergeFont } from "./textLayout.ts";
import type { FontR } from "./types.ts";

const base: FontR = { family: "x", size: 10, weight: 400, italic: false, lineHeight: 12, letterSpacing: 0, align: "left", decoration: "none", case: "none", paragraphSpacing: 0 };
/** Every character is `size` × 0.5 wide, so a 10 px font is 5 px per character. */
const measure = (t: string, f: FontR) => Array.from(t).length * f.size * 0.5;
const texts = (l: ReturnType<typeof layoutText>) => l.lines.map((x) => x.segs.map((s) => s.text).join(""));

test("plain text wraps at spaces like wrapText", () => {
  const l = layoutText({ text: "aaa bbb ccc", font: base, width: 20 }, measure);
  assert.deepEqual(texts(l), ["aaa", "bbb", "ccc"]);
  assert.equal(l.h, 36);
  const wide = layoutText({ text: "aaa bbb ccc", font: base, width: 40 }, measure);
  assert.deepEqual(texts(wide), ["aaa bbb", "ccc"]);
});

test("auto-width keeps lines whole and measures the widest", () => {
  const l = layoutText({ text: "ab\nabcd", font: base, width: null }, measure);
  assert.deepEqual(texts(l), ["ab", "abcd"]);
  assert.equal(l.w, 20);
  assert.equal(l.h, 24);
});

test("an empty text is one empty line", () => {
  const l = layoutText({ text: "", font: base, width: null }, measure);
  assert.equal(l.lines.length, 1);
  assert.equal(l.h, 12);
});

test("a long word stays whole", () => {
  assert.deepEqual(texts(layoutText({ text: "abcdefgh ab", font: base, width: 10 }, measure)), ["abcdefgh", "ab"]);
});

test("runs give pieces their own font, and the line takes the tallest", () => {
  const l = layoutText({ text: "ab cd", font: base, width: null, runs: [{ start: 3, end: 5, font: { size: 20, weight: 700 } }] }, measure);
  const segs = l.lines[0].segs;
  assert.deepEqual(segs.map((s) => s.text), ["ab ", "cd"]);
  assert.deepEqual(segs.map((s) => s.style.font.size), [10, 20]);
  assert.equal(segs[1].style.font.weight, 700);
  assert.equal(segs[1].x, 15);
  assert.equal(l.lines[0].h, 24);
  assert.equal(l.lines[0].size, 20);
  assert.equal(l.w, 15 + 20);
});

test("later runs win and runs count code points", () => {
  const l = layoutText({ text: "😀ab", font: base, width: null, runs: [{ start: 0, end: 4, font: { size: 20 } }, { start: 1, end: 2, font: { size: 30 } }] }, measure);
  assert.deepEqual(l.lines[0].segs.map((s) => [s.text, s.style.font.size]), [["😀", 20], ["a", 30], ["b", 20]]);
});

test("a run's own size scales the line height unless it sets one", () => {
  assert.equal(mergeFont(base, { size: 20 }).lineHeight, 24);
  assert.equal(mergeFont(base, { size: 20, lineHeight: 30 }).lineHeight, 30);
  assert.equal(mergeFont(base, undefined), base);
});

test("case transforms", () => {
  assert.equal(applyCase("hello world", "upper"), "HELLO WORLD");
  assert.equal(applyCase("Hello World", "lower"), "hello world");
  assert.equal(applyCase("hello wORLD it's", "title"), "Hello WORLD It's");
  assert.equal(applyCase("same", "none"), "same");
  const l = layoutText({ text: "ab cd", font: base, width: null, runs: [{ start: 3, end: 5, font: { case: "upper" } }] }, measure);
  assert.deepEqual(texts(l), ["ab CD"]);
});

test("list markers and the hanging indent", () => {
  assert.equal(listMarker("bullet", 3), "•");
  assert.equal(listMarker("number", 0), "1.");
  assert.equal(listMarker("number", 11), "12.");
  assert.equal(listMarker("none", 0), "");
  const l = layoutText({ text: "aaa bbb\ncc", font: base, width: 30, list: "number" }, measure);
  // "1." is 10 px wide, plus a 4.5 px gap: text starts at 14.5 and wraps in the 15.5 px left.
  assert.deepEqual(texts(l), ["aaa", "bbb", "cc"]);
  assert.equal(l.lines[0].x, 14.5);
  assert.equal(l.lines[0].marker?.text, "1.");
  assert.equal(l.lines[1].marker, undefined);
  assert.equal(l.lines[2].marker?.text, "2.");
});

test("paragraph spacing goes between paragraphs only", () => {
  const l = layoutText({ text: "a\nb\nc", font: { ...base, paragraphSpacing: 5 }, width: null }, measure);
  assert.deepEqual(l.lines.map((x) => x.top), [0, 17, 34]);
  assert.equal(l.h, 46);
});

test("alignment inside the box", () => {
  const c = layoutText({ text: "ab\nabcd", font: { ...base, align: "center" }, width: 40 }, measure);
  assert.deepEqual(c.lines.map((x) => x.x), [15, 10]);
  const r = layoutText({ text: "ab", font: { ...base, align: "right" }, width: 40 }, measure);
  assert.equal(r.lines[0].x, 30);
});

test("justify spreads the spaces of every line but the last of a paragraph", () => {
  const l = layoutText({ text: "aa bb cc dd", font: { ...base, align: "justify" }, width: 30 }, measure);
  assert.deepEqual(texts(l), ["aa bb", "cc dd"]);
  assert.equal(l.lines[0].w, 30);
  assert.equal(l.lines[1].w, 25);
  assert.deepEqual(l.lines[0].segs.map((s) => s.text), ["aa", " ", "bb"]);
  assert.equal(l.lines[0].segs[1].w, 10);
});

test("decoration lines sit at the baseline", () => {
  const u = decorationLine(base, "underline");
  const s = decorationLine(base, "strikethrough");
  assert.ok(u.off > 0 && s.off < 0);
  assert.ok(u.th >= 0.75);
  const l = layoutText({ text: "a", font: base, width: null }, measure);
  assert.ok(baselineOf(l.lines[0]) > l.lines[0].top + l.lines[0].h / 2);
});
