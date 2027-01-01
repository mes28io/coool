// Unit tests for lib/keepRules.ts: `node --test app/src/lib/keepRules.test.ts`.

import { test } from "node:test";
import assert from "node:assert/strict";
import { arrived, isItsChat, joinText, type Kept, KEEP_DAYS, packKept, parseKept, placeFor, SHEET_KEY } from "./keepRules.ts";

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

test("the same run: where it was; another run: under the session, or set aside", () => {
  assert.equal(placeFor({ key: "3", session: "claude:a" }, true), "3");
  assert.equal(placeFor({ key: "pty:3" }, true), "pty:3");
  assert.equal(placeFor({ key: "3", session: "claude:a" }, false), "ended:claude:a");
  assert.equal(placeFor({ key: "ended:claude:a" }, false), "ended:claude:a");
  assert.equal(placeFor({ key: SHEET_KEY }, false), SHEET_KEY);
  assert.equal(placeFor({ key: "3" }, false), null);
  assert.equal(placeFor({ key: "pty:3" }, false), null);
});

test("a chat is found by its session, else by number and folder", () => {
  const c = { id: 3, session: "claude:a", cwd: "/p" };
  assert.ok(isItsChat({ key: "9", session: "claude:a" }, c));
  assert.ok(!isItsChat({ key: "3", session: "claude:b", cwd: "/p" }, c), "the number now belongs to another chat");
  assert.ok(isItsChat({ key: "3", cwd: "/p" }, { ...c, session: null }));
  assert.ok(!isItsChat({ key: "3", cwd: "/q" }, c));
  assert.ok(!isItsChat({ key: "3" }, c));
});

test("a message arrived when the chat shows it since", () => {
  const s = { text: "fix the bug ", atts: [], at: 50_000 };
  const p = (text: string, ts: number, more = {}) => ({ kind: "prompt", text, ts, ...more });
  assert.ok(arrived(s, [p("fix the bug\n\n[context]", 51_000)], []));
  assert.ok(arrived(s, [], [{ kind: "note", text: "fix the bug", ts: 50_500 }]));
  assert.ok(!arrived(s, [p("fix the bug", 20_000)], []), "the same words, sent earlier");
  assert.ok(!arrived(s, [{ kind: "text", text: "fix the bug", ts: 51_000 }], []), "the agent repeating it");
  const pic = { text: "", atts: [], at: 50_000 };
  assert.ok(arrived(pic, [p("", 51_000, { attachments: [{}] })], []));
  assert.ok(!arrived(pic, [p("other", 51_000)], []));
});

test("text comes back before what was typed since, never twice", () => {
  assert.equal(joinText("lost", ""), "lost");
  assert.equal(joinText("lost", "  "), "lost");
  assert.equal(joinText("lost", "new"), "lost\n\nnew");
  assert.equal(joinText("lost", "lost and more"), "lost and more");
  assert.equal(joinText("", "new"), "new");
});
