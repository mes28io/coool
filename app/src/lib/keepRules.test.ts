// Unit tests for lib/keepRules.ts: `node --test app/src/lib/keepRules.test.ts`.

import { test } from "node:test";
import assert from "node:assert/strict";
import { isItsChat, joinText, type Kept, KEEP_DAYS, notArrived, packKept, parseKept, placeFor, SHEET_KEY } from "./keepRules.ts";

const box = (key: string, text: string, at: number, more = {}) => ({ key, text, atts: [], notes: [], at, ...more });
const send = (key: string, text: string, at: number, more = {}) => ({ id: key + at, key, text, atts: [], at, ...more });

test("what was kept is read back; old and broken things are not", () => {
  const now = 100 * 86_400_000;
  const k: Kept = { v: 1, run: "a", boxes: [box("3", "hi", now), box("4", "old", now - (KEEP_DAYS + 1) * 86_400_000)], sends: [send("3", "go", now)] };
  assert.deepEqual(parseKept(packKept(k), now), { ...k, boxes: [k.boxes[0]] });
  for (const bad of [null, "", "not json", "[]", "{}", '{"v":2}']) assert.deepEqual(parseKept(bad, now), { v: 1, run: null, boxes: [], sends: [] });
  assert.deepEqual(parseKept('{"v":1,"boxes":[null,{"key":"1"},{"key":"2","text":"x","at":' + now + '}]}', now).boxes, [box("2", "x", now)]);
});

test("over the limit the oldest go, whole", () => {
  const k: Kept = { v: 1, run: null, boxes: [box("1", "a".repeat(500), 1), box("2", "b".repeat(500), 3)], sends: [send("3", "c".repeat(500), 2)] };
  const back = JSON.parse(packKept(k, 900)) as Kept;
  assert.deepEqual([back.boxes.map((b) => b.key), back.sends.length], [["2"], 0]);
  assert.equal(back.boxes[0].text.length, 500);
});

test("the same run: where it was; another run: under the session, or in the sheet", () => {
  assert.equal(placeFor({ key: "3", session: "claude:a" }, true), "3");
  assert.equal(placeFor({ key: "pty:3" }, true), "pty:3");
  assert.equal(placeFor({ key: "3", session: "claude:a" }, false), "ended:claude:a");
  assert.equal(placeFor({ key: "ended:claude:a" }, false), "ended:claude:a");
  assert.equal(placeFor({ key: SHEET_KEY }, false), SHEET_KEY);
  assert.equal(placeFor({ key: "3" }, false), SHEET_KEY);
  assert.equal(placeFor({ key: "pty:3" }, false), SHEET_KEY);
  assert.equal(placeFor({ key: "-4243" }, true), SHEET_KEY);
});

test("a chat is found by its session, else by its number in the same run", () => {
  const c = { id: 3, session: "claude:a" };
  assert.ok(isItsChat({ key: "9", session: "claude:a" }, c, false));
  assert.ok(!isItsChat({ key: "3", session: "claude:b" }, c, true), "the number now belongs to another chat");
  assert.ok(isItsChat({ key: "3" }, c, true));
  assert.ok(!isItsChat({ key: "3" }, c, false), "numbers are handed out anew");
});

test("a message arrived when the chat shows it since", () => {
  const s = (text: string, at = 50_000, names: string[] = []) => ({ text, at, atts: names.map((name) => ({ name, mime: "", size: 1, kind: "file" as const })) });
  const p = (text: string, ts: number, names: string[] = []) => ({ kind: "prompt", text, ts, attachments: names.map((name) => ({ name })) });
  const left = (x: ReturnType<typeof s>[], items: { kind: string }[], notes: { kind: string }[] = []) => notArrived(x, items, notes).map((y) => y.text);
  assert.deepEqual(left([s("fix the bug ")], [p("[Code mode]\n\nfix the bug\n\n<view3d/>", 51_000)]), []);
  assert.deepEqual(left([s("fix the bug")], [], [{ kind: "note", text: "fix the bug", ts: 50_500 } as never]), []);
  assert.deepEqual(left([s("fix")], [p("please fix this", 50_500)]), ["fix"], "only part of another message");
  assert.deepEqual(left([s("go")], [p("go", 20_000)]), ["go"], "the same words, sent earlier");
  assert.deepEqual(left([s("go"), s("go", 52_000)], [p("go", 52_500)]), ["go"], "one prompt answers for one message");
  assert.deepEqual(left([s("go")], [{ ...p("go", 51_000), kind: "text" }]), ["go"], "the agent repeating it");
  assert.deepEqual(left([s("", 50_000, ["a.png"])], [p("", 51_000, ["a.png"])]), []);
  assert.equal(left([s("", 50_000, ["a.png"])], [p("", 51_000, ["b.png"])]).length, 1, "another file");
  assert.deepEqual(left([s("review", 50_000, ["b.png"])], [p("review", 50_500, ["a.png"])]), ["review"], "the same words with another file");
  assert.deepEqual(left([s("review", 50_000, ["a.png", "a.png"])], [p("review", 50_500, ["a.png"])]), ["review"]);
});

test("text comes back before what was typed since, never twice", () => {
  assert.equal(joinText("lost", ""), "lost");
  assert.equal(joinText("lost", "  "), "lost");
  assert.equal(joinText("lost", "new"), "lost\n\nnew");
  assert.equal(joinText("lost", "lost\n\nand more"), "lost\n\nand more");
  assert.equal(joinText("fix", "please fix this"), "fix\n\nplease fix this");
  assert.equal(joinText("", "new"), "new");
});
