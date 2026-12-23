import assert from "node:assert/strict";
import test from "node:test";
import type { ChatItem } from "../chat.ts";
import type { ChatInfo } from "../types.ts";
import { agentColour, agentKey, canvasFamily, designAgents, designTool, stepWords, subName, subOf, TINTS } from "./agents.ts";

const info = (id: number, o: { parent?: number; worktree?: boolean; title?: string; cwd?: string } = {}) =>
  ({ id, cwd: o.cwd ?? "/p", provider: "claude", helper: o.parent === undefined ? undefined : { parent: o.parent, title: o.title ?? "", worktree: o.worktree ? "/w" : undefined } }) as unknown as ChatInfo;
const infos = (...list: ChatInfo[]) => Object.fromEntries(list.map((i) => [i.id, i]));
const tool = (id: string, name: string, o: Record<string, unknown> = {}) => ({ kind: "tool", id, name, summary: "", input: {}, parent: null, ts: 10, endTs: null, ...o }) as unknown as ChatItem;
const chat = (id: number, items: ChatItem[], o: Record<string, unknown> = {}) => ({ id, provider: "claude", items, state: "working", running: true, turnStart: 5, background: [], pendingPermission: null, pendingQuestion: null, ...o }) as never;
const D = (t: string) => `mcp__coool-device__design_${t}`;
const list = (o: { chat?: number; infos: Record<number, ChatInfo>; chats: Record<number, never>; drafting?: Record<string, string | null> }) =>
  designAgents({ chat: 1, drafting: {}, providerName: () => "Claude", other: (t) => `Runs ${t.name}`, ...o });

test("design tools by any server's name, and what a step is called", () => {
  assert.equal(designTool(D("apply")), "apply");
  assert.equal(designTool("coool-device.design_render"), "render");
  assert.equal(designTool("mcp__figma__design_read"), null);
  assert.equal(designTool("mcp__coool-device__browser_click"), null);
  const words = (name: string, input: unknown = {}) => stepWords({ name, input, summary: "" } as never, () => "x".repeat(80));
  assert.equal(words(D("apply"), { label: "Sign-in" }), "Drawing: Sign-in");
  assert.equal(words(D("apply")), "Drawing");
  assert.equal(words(D("render")), "Checking how it looks");
  assert.equal(words("Bash").length, 60);
});

test("a canvas is shared by the whole tree of helpers in the same folder", () => {
  const all = infos(info(1), info(2, { parent: 1 }), info(3, { parent: 2 }), info(4, { parent: 1, worktree: true }), info(5, { parent: 1, cwd: "/other" }), info(6));
  assert.deepEqual(canvasFamily(1, all), [1, 2, 3]);
  assert.deepEqual(canvasFamily(3, all), [3, 1, 2]);
  assert.deepEqual(canvasFamily(6, all), [6]);
  assert.deepEqual(canvasFamily(9, all), [9]);
  // A broken chain (a chat that is its own ancestor) ends.
  assert.ok(canvasFamily(1, infos(info(1, { parent: 2 }), info(2, { parent: 1 }))).includes(1));
});

test("the chat's own agent shows for its whole turn, a helper once it designs", () => {
  const all = infos(info(1), info(2, { parent: 1, title: "Library screen" }), info(3, { parent: 1, title: "Tests" }));
  const chats = { 1: chat(1, []), 2: chat(2, [tool("t", D("apply"), { input: { label: "Rows" } })]), 3: chat(3, [tool("b", "Bash")]) };
  const a = list({ infos: all, chats });
  assert.deepEqual(a.map((x) => [x.key, x.name, x.step, x.draws]), [["1", "Claude", "Thinking", false], ["2", "Library screen", "Drawing: Rows", true]]);
  // Seen from the helper's own chat: itself first, and the lead only once it has designed.
  assert.deepEqual(designAgents({ chat: 2, infos: all, chats, drafting: {}, providerName: () => "Claude", other: () => "" }).map((x) => x.key), ["2"]);
  // Writing its first step counts before the call is made.
  assert.deepEqual(list({ infos: all, chats, drafting: { "3": "Footer" } }).map((x) => x.key), ["1", "2", "3"]);
  // A turn that ended, or the calls of an earlier turn, don't.
  assert.deepEqual(list({ infos: all, chats: { 1: chat(1, [], { turnStart: null, state: "idle" }), 2: chat(2, [tool("t", D("apply"))], { turnStart: 20 }) } }), []);
});

test("sub-agents inside a chat are agents of their own", () => {
  const items = [
    tool("s1", "Agent", { agent: { type: "x" }, input: { description: "Profile screen" } }),
    tool("s2", "Agent", { agent: { type: "x" }, input: { description: "Research" } }),
    tool("t1", D("read"), { parent: "s1", input: { node: "[hero]" } }),
    tool("t2", "WebSearch", { parent: "s2" }),
  ];
  const a = list({ infos: infos(info(1)), chats: { 1: chat(1, items) } });
  assert.deepEqual(a.map((x) => [x.key, x.name, x.step, x.node]), [["1", "Claude", "Thinking", null], ["1|s1", "Profile screen", "Looking over the design", "hero"]]);
  // Writing its first step counts too.
  assert.deepEqual(list({ infos: infos(info(1)), chats: { 1: chat(1, items) }, drafting: { "1|s2": "Footer" } }).map((x) => [x.key, x.step])[2], ["1|s2", "Runs WebSearch"]);
  assert.equal(subOf(items, "t1"), "s1");
  assert.equal(subOf(items, "nope"), null);
  // Once its call ended it is gone.
  assert.equal(list({ infos: infos(info(1)), chats: { 1: chat(1, items.map((i) => (i.kind === "tool" && i.id === "s1" ? { ...i, endTs: 12 } : i))) } }).length, 1);
});

test("background sub-agents stay until they end, also when the turn is over", () => {
  // As Claude Code does it: the Agent call answers at once, the turn ends, the sub-agents draw on.
  const items = [
    tool("t0", D("apply"), { ts: 6, endTs: 7 }),
    tool("s1", "Agent", { ts: 10, endTs: 10, agent: { type: "x" }, input: { description: "Profile screen" } }),
    tool("s2", "Agent", { ts: 10, endTs: 10, agent: { type: "x" }, input: { description: "Settings screen" } }),
    tool("a1", D("read"), { ts: 12, endTs: 13, parent: "s1" }),
    tool("a2", D("apply"), { ts: 20, parent: "s2", input: { label: "Rows" } }),
  ];
  const at = (background: string[], o: Record<string, unknown> = {}) => list({ infos: infos(info(1)), chats: { 1: chat(1, items, { background, ...o }) } }).map((x) => [x.key, x.name, x.step]);
  const both = [["1|s1", "Profile screen", "Thinking"], ["1|s2", "Settings screen", "Drawing: Rows"]];
  assert.deepEqual(at(["s1", "s2"]), [["1", "Claude", "Thinking"], ...both]);
  const over = { state: "idle", turnStart: null };
  assert.deepEqual(at(["s1", "s2"], over), both);
  assert.deepEqual(at(["s2"], over), [both[1]]);
  assert.deepEqual(at([], over), []);
  // The next turn: the lead is back, what it drew in the last one doesn't count as its drawing now.
  const next = list({ infos: infos(info(1)), chats: { 1: chat(1, items, { background: ["s2"], turnStart: 30 }) } });
  assert.deepEqual(next.map((x) => [x.key, x.draws]), [["1", false], ["1|s2", true]]);
  // The process is gone: so are they.
  assert.deepEqual(at(["s1"], { ...over, running: false }), []);
  assert.equal(subName(items, "s1"), "Profile screen");
  assert.equal(subName(items, "nope"), "");
});

test("an agent waiting for the person says so", () => {
  const a = list({ infos: infos(info(1)), chats: { 1: chat(1, [tool("t", D("export"))], { state: "waiting_permission", pendingPermission: { request_id: "r" } }) } });
  assert.deepEqual([a[0].step, a[0].needs, a[0].busy], ["Needs your answer", true, false]);
});

test("colours: the CLI's own first, a free one for the next agent, and it keeps it", () => {
  const first = agentColour(agentKey(101, null), 0);
  const second = agentColour(agentKey(102, null), 0);
  assert.equal(first, 0);
  assert.notEqual(second, 0);
  assert.equal(agentColour(agentKey(101, null), 0), first);
  const more = [103, 104, 105, 106].map((k) => agentColour(agentKey(k, null), 0));
  assert.equal(new Set([first, second, ...more]).size, TINTS);
});
