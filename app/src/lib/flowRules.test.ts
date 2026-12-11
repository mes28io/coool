// Unit tests for lib/flowRules.ts: `node --test app/src/lib/flowRules.test.ts` (Node 22.6+ strips the types).

import { test } from "node:test";
import assert from "node:assert/strict";
import { COMPARE_CAP, carriedTitle, splitCompareTitle, compareProblem, compareTitle, compareWorktreeName, flowQueue, nextAfterSend, pickLabel, pickLabels, stepQueue, togglePick, type FlowChat, type ModelPick } from "./flowRules.ts";

const c = (key: string, o: Partial<FlowChat> = {}): FlowChat => ({ key, needs: false, unread: false, hidden: false, since: 0, at: 0, ...o });

test("queue: needs you oldest first, then unread finished chats newest first", () => {
  const q = flowQueue([
    c("u-old", { unread: true, at: 10 }),
    c("n-new", { needs: true, since: 50 }),
    c("u-new", { unread: true, at: 30 }),
    c("n-old", { needs: true, since: 20 }),
    c("read", { at: 99 }),
  ]);
  assert.deepEqual(
    q.map((x) => x.key),
    ["n-old", "n-new", "u-new", "u-old"],
  );
});

test("queue: settled, snoozed and archived unread chats are skipped; a hidden chat that needs you is not", () => {
  const q = flowQueue([c("hid", { unread: true, hidden: true, at: 5 }), c("hid-needs", { needs: true, hidden: true }), c("u", { unread: true })]);
  assert.deepEqual(
    q.map((x) => x.key),
    ["hid-needs", "u"],
  );
});

test("queue: ties keep a fixed order by key", () => {
  const q = flowQueue([c("b", { needs: true, since: 1 }), c("a", { needs: true, since: 1 }), c("d", { unread: true, at: 2 }), c("c", { unread: true, at: 2 })]);
  assert.deepEqual(
    q.map((x) => x.key),
    ["a", "b", "c", "d"],
  );
});

test("send and go to next: the head of the queue, never the chat just sent from", () => {
  const chats = [c("me", { needs: true, since: 1 }), c("other", { needs: true, since: 2 }), c("u", { unread: true })];
  assert.equal(nextAfterSend(chats, "me"), "other");
  assert.equal(nextAfterSend(chats, "u"), "me");
  assert.equal(nextAfterSend(chats, null), "me");
  assert.equal(nextAfterSend([c("u", { unread: true, at: 2 }), c("v", { unread: true, at: 1 })], "x"), "u");
});

test("send and go to next: nothing else wants the person, stay", () => {
  assert.equal(nextAfterSend([], "me"), null);
  assert.equal(nextAfterSend([c("me", { needs: true })], "me"), null);
  assert.equal(nextAfterSend([c("read"), c("hid", { unread: true, hidden: true })], "me"), null);
});

test("next / previous: steps through the queue and round its ends", () => {
  const chats = [c("a", { needs: true, since: 1 }), c("b", { needs: true, since: 2 }), c("u", { unread: true })];
  assert.equal(stepQueue(chats, "a", 1), "b");
  assert.equal(stepQueue(chats, "b", 1), "u");
  assert.equal(stepQueue(chats, "u", 1), "a");
  assert.equal(stepQueue(chats, "a", -1), "u");
  assert.equal(stepQueue(chats, "u", -1), "b");
});

test("next / previous: from outside the queue, ⌘] opens its head and ⌘[ its tail", () => {
  const chats = [c("a", { needs: true, since: 1 }), c("u", { unread: true })];
  assert.equal(stepQueue(chats, "elsewhere", 1), "a");
  assert.equal(stepQueue(chats, "elsewhere", -1), "u");
  assert.equal(stepQueue(chats, null, 1), "a");
});

test("next / previous: an empty queue, or only the current chat, goes nowhere", () => {
  assert.equal(stepQueue([], "a", 1), null);
  assert.equal(stepQueue([c("a", { needs: true })], "a", 1), null);
  assert.equal(stepQueue([c("a", { needs: true })], "a", -1), null);
  assert.equal(stepQueue([c("a", { needs: true })], "b", -1), "a");
});

const opus: ModelPick = { provider: "claude", model: "claude-opus-4-1" };
const gpt: ModelPick = { provider: "codex", model: "gpt-6.2" };
const label = (id: string) => (id.includes("opus") ? "Opus" : id);

test("picks: toggled on and off, at most COMPARE_CAP", () => {
  let r = togglePick([], opus);
  assert.deepEqual(r.picks, [opus]);
  r = togglePick(r.picks, gpt);
  assert.deepEqual(r.picks, [opus, gpt]);
  r = togglePick(r.picks, { ...opus });
  assert.deepEqual(r.picks, [gpt]);
  const full = Array.from({ length: COMPARE_CAP }, (_, i) => ({ provider: "claude" as const, model: `m${i}` }));
  const over = togglePick(full, gpt);
  assert.equal(over.full, true);
  assert.equal(over.picks.length, COMPARE_CAP);
  // The same model id under another CLI is another pick.
  assert.equal(togglePick([{ provider: "claude", model: "x" }], { provider: "codex", model: "x" }).picks.length, 2);
});

test("compare: refused outside a git repository, in a terminal, or over the cap; a single pick is a normal start", () => {
  assert.equal(compareProblem({ picks: 1, repo: false, terminal: true }), null);
  assert.equal(compareProblem({ picks: 2, repo: true, terminal: false }), null);
  assert.match(compareProblem({ picks: 2, repo: false, terminal: false })!, /git repository/);
  assert.match(compareProblem({ picks: 3, repo: true, terminal: true })!, /terminal/);
  assert.match(compareProblem({ picks: COMPARE_CAP + 1, repo: true, terminal: false })!, /up to 4/);
});

test("compare: labels and titles read as a set", () => {
  assert.equal(pickLabel(opus, label), "Opus");
  assert.equal(pickLabel(gpt, label), "GPT-6.2");
  assert.equal(pickLabel({ provider: "codex", model: null }, label), "Codex");
  assert.equal(pickLabel({ provider: "claude", model: null }, label), "Claude");
  assert.deepEqual(pickLabels([opus, gpt, { provider: "claude", model: "claude-opus-4-1[1m]" }], label), ["Opus", "GPT-6.2", "Opus 2"]);
  assert.equal(compareTitle("Fix the login bug", "Opus"), "Fix the login bug · Opus");
  assert.equal(compareTitle("  ", "GPT-6.2"), "Compare · GPT-6.2");
  const long = compareTitle("x".repeat(200), "GPT-6.2", 40);
  assert.ok(long.length <= 40, long);
  assert.ok(long.endsWith("… · GPT-6.2"), long);
});

test("compare: worktree names carry the model so a set's branches differ", () => {
  assert.equal(compareWorktreeName("Fix the login bug on Android please", "Opus"), "Fix the login bug Opus");
  assert.equal(compareWorktreeName("", "GPT-6.2"), "compare GPT-6.2");
});

test("splitCompareTitle: a compare chat's title and its model, nothing else", () => {
  assert.deepEqual(splitCompareTitle("Run the changes demo · Opus 5.5"), { head: "Run the changes demo", model: "Opus 5.5" });
  assert.deepEqual(splitCompareTitle(compareTitle("Fix it", "GPT-6.2")), { head: "Fix it", model: "GPT-6.2" });
  assert.equal(splitCompareTitle("Fix the bug · urgent"), null);
  assert.equal(splitCompareTitle("Opus 5.5"), null);
});

test("carriedTitle: a continued or forked chat is named from its source", () => {
  assert.equal(carriedTitle("Fix the login bug", "continue"), "Fix the login bug (continued)");
  assert.equal(carriedTitle("Fix the login bug", "fork"), "Fix the login bug (fork)");
  assert.equal(carriedTitle("  ", "fork"), null);
  assert.equal(carriedTitle(null, "continue"), null);
  const long = carriedTitle("x".repeat(200), "continue")!;
  assert.ok(long.length <= 72 && long.endsWith("… (continued)"));
});
