import { test } from "node:test";
import assert from "node:assert/strict";
import { agentTint, arrival, ARRIVE_MS, boxCentre, cardSide, createdIds, cursorGone, cursorKey, FADE_MS, IDLE_MS, idleAlpha, moveCursor, nodeBoxes, outermostIds, SAY_MS, sayVisible, tintFor, cursorPage, restCursors, useAgents, putCursor, pruneAgents } from "./presence.ts";
import type { Doc, DNode } from "./types.ts";

const n = (parent: string, x: number, y: number, w = 10, h = 10): DNode => ({ type: "rect", parent, x, y, w, h });
const doc: Doc = {
  format: "coool-design", version: 2, pages: [{ id: "p", name: "P", children: ["f"] }], styles: {},
  nodes: { f: { ...n("p", 100, 100, 200, 200), type: "frame", children: ["a", "b"] }, a: n("f", 10, 10, 20, 20), b: n("f", 50, 50, 40, 40) },
};

test("boxCentre is the centre of the union", () => {
  assert.equal(boxCentre([]), null);
  assert.deepEqual(boxCentre([{ x: 0, y: 0, w: 10, h: 10 }, { x: 30, y: 10, w: 10, h: 30 }]), { x: 20, y: 20 });
});
test("nodeBoxes uses absolute positions and skips missing nodes", () => {
  assert.deepEqual(nodeBoxes(doc, ["a", "zz"]), [{ x: 110, y: 110, w: 20, h: 20 }]);
  assert.deepEqual(boxCentre(nodeBoxes(doc, ["a", "b"])), { x: 150, y: 150 });
});
test("outermostIds drops children of listed nodes", () => {
  assert.deepEqual(outermostIds(doc, ["f", "a", "b"]), ["f"]);
  assert.deepEqual(outermostIds(doc, ["a", "b"]), ["a", "b"]);
});
test("idle fade: full for 8 s, then gone after the fade", () => {
  assert.equal(idleAlpha(0, IDLE_MS), 1);
  assert.ok(Math.abs(idleAlpha(0, IDLE_MS + FADE_MS / 2) - 0.5) < 1e-9);
  assert.equal(idleAlpha(0, IDLE_MS + FADE_MS + 1), 0);
  const c = moveCursor(undefined, { name: "Claude", provider: "claude" }, { x: 1, y: 2 }, 0);
  assert.equal(cursorGone(c, IDLE_MS), false);
  assert.equal(cursorGone(c, IDLE_MS + FADE_MS + 1), true);
});
test("tints: claude 0, codex 1, opencode 2, unknown 2; message authors", () => {
  assert.equal(tintFor("claude", "x"), 0);
  assert.equal(tintFor(null, "Codex"), 1);
  assert.equal(tintFor(undefined, "OpenCode"), 2);
  assert.equal(tintFor(null, "Someone"), 2);
  assert.equal(agentTint("You"), null);
  assert.equal(agentTint("Claude"), 0);
  assert.equal(agentTint("codex-2"), 1);
});
test("moveCursor keeps the bubble until replaced; it lasts 4 s", () => {
  const who = { name: "Claude", provider: "claude" };
  const a = moveCursor(undefined, who, { x: 0, y: 0, say: " Looking at the header " }, 1000);
  assert.equal(a.say, "Looking at the header");
  assert.equal(sayVisible(a, 1000 + SAY_MS - 1), true);
  assert.equal(sayVisible(a, 1000 + SAY_MS), false);
  const b = moveCursor(a, who, { x: 5, y: 5 }, 2000);
  assert.equal(b.say, "Looking at the header");
  assert.equal(b.sayAt, 1000);
  const c = moveCursor(b, who, { x: 5, y: 5, say: null }, 3000);
  assert.equal(c.say, null);
  assert.equal(c.key, cursorKey("Claude", "claude"));
  assert.deepEqual(moveCursor(c, who, { x: 1, y: 1, ids: ["a"] }, 4000).ids, ["a"]);
});
test("createdIds are the touched nodes the earlier document lacked", () => {
  const before: Doc = { ...doc, nodes: { f: doc.nodes.f, a: doc.nodes.a } };
  assert.deepEqual(createdIds(before, doc, ["a", "b", "gone"]), ["b"]);
  assert.deepEqual(createdIds(null, doc, ["a"]), []);
});
test("arrival: rises 4 px in 180 ms while fading in, then fades out", () => {
  assert.deepEqual(arrival(0), { opacity: 0, rise: 4 });
  const mid = arrival(90);
  assert.ok(mid.opacity > 0 && mid.opacity < 1 && mid.rise > 0 && mid.rise < 4);
  assert.deepEqual(arrival(180), { opacity: 1, rise: 0 });
  assert.ok(arrival(500).opacity < 1 && arrival(500).opacity > 0);
  assert.equal(arrival(ARRIVE_MS).opacity, 0);
});
test("cardSide flips near the right edge only when there is room on the left", () => {
  assert.equal(cardSide(100, 1000), "right");
  assert.equal(cardSide(800, 1000), "left");
  assert.equal(cardSide(200, 400), "right");
});

test("a canvas shows only its own chat's and helpers' agents (no owner known: shown)", async () => {
  const { forChat, cursorKey, moveCursor } = await import("./presence.ts");
  assert.equal(forChat(1, [1]), true);
  assert.equal(forChat(1, [2]), false);
  assert.equal(forChat(3, [2, 3]), true, "a helper of the chat on screen");
  assert.equal(forChat(null, [2]), true);
  assert.equal(forChat(undefined, [2]), true);
  assert.notEqual(cursorKey("Claude", "claude", 1), cursorKey("Claude", "claude", 2), "two chats' agents don't share a cursor");
  const c = moveCursor(undefined, { name: "Claude", provider: "claude", chat: 7 }, { x: 1, y: 2 }, 0);
  assert.equal(c.chat, 7);
  assert.equal(moveCursor(undefined, { name: "Claude", provider: "claude" }, { x: 1, y: 2 }, 0).chat, null);
});

test("a cursor's page: its layer's, else the sketch's it draws, else unknown", () => {
  const two = { pages: [{ id: "p", name: "", children: ["n"] }, { id: "q", name: "", children: [] }], nodes: { n: { type: "rect", parent: "p", x: 0, y: 0, w: 1, h: 1 } } } as never;
  const who = { name: "Claude", provider: "claude", chat: 501 };
  const at = (o: object) => {
    putCursor("/page", who, { x: 0, y: 0, ...o });
    return cursorPage(two, useAgents.getState().cursors["/page"]["501"]);
  };
  assert.equal(at({ ids: [] }), null);
  assert.equal(at({ ids: [], page: "q" }), "q");
  assert.equal(at({}), "q");
  assert.equal(at({ ids: ["n"] }), "p");
  // The layer is gone: unknown.
  assert.equal(at({ ids: ["gone"] }), null);
});

test("an agent that stops after a long think still rests before it fades", () => {
  putCursor("/rest", { name: "Claude", provider: "claude", chat: 502 }, { x: 0, y: 0, ids: [] }, 1000);
  const end = 1000 + IDLE_MS * 3;
  pruneAgents(end, new Set(["502"]));
  restCursors("/rest", ["502", "503"], end);
  pruneAgents(end + 100, new Set());
  const c = useAgents.getState().cursors["/rest"]["502"];
  assert.equal(idleAlpha(c.at, end + IDLE_MS), 1);
  assert.deepEqual(Object.keys(useAgents.getState().cursors["/rest"]), ["502"]);
});
