// Unit tests for lib/rewindRules.ts: `node --test app/src/lib/rewindRules.test.ts`.

import { test } from "node:test";
import assert from "node:assert/strict";
import { dropRewound, filesOnlyNote, fileWord, foldRewound, planLines, rewindNote, stillThere, undoable, type RewindFile, type RewindPlan, type Rewound } from "./rewindRules.ts";
import type { ChatItem } from "./chat";

const prompt = (ts: number, text: string): ChatItem => ({ kind: "prompt", key: `p${ts}`, id: `u${ts}`, text, ts });
const reply = (ts: number, text: string): ChatItem => ({ kind: "text", key: `t${ts}`, id: `a${ts}`, text, ts, streaming: false, parent: null, model: null });
const rw = (from: number, to: number, files_only = false): Rewound => ({ turn: 2, from, to, files_only, before: "b", target: "t", undone: false });

test("a full rewind folds its turns into one notice; later turns and files-only rewinds stay", () => {
  const items = [prompt(10, "one"), reply(11, "ok"), prompt(20, "two"), reply(21, "ok"), prompt(30, "three"), reply(31, "ok"), prompt(50, "two again"), reply(51, "ok")];
  assert.equal(foldRewound(items, []), items, "nothing to fold: the same array");
  assert.equal(foldRewound(items, [rw(20, 40, true)]), items, "files only: the agent remembers them");
  const f = foldRewound(items, [rw(20, 40)]);
  assert.deepEqual(f.map((i) => i.key), ["p10", "t11", "rewound:20", "p50", "t51"]);
  const n = f[2] as ChatItem & { rewound: ChatItem[]; turns: number };
  assert.equal(n.kind, "notice");
  assert.equal(n.turns, 2);
  assert.equal((n as { text: string }).text, "2 turns rewound");
  assert.deepEqual(n.rewound.map((i) => i.key), ["p20", "t21", "p30", "t31"]);
  // Two rewinds side by side are two notices.
  const g = foldRewound(items, [rw(20, 25), rw(30, 40)]);
  assert.deepEqual(g.map((i) => i.key), ["p10", "t11", "rewound:20", "rewound:30", "p50", "t51"]);
});

test("a handoff's timeline leaves out what full rewinds took out (the agent forgot it)", () => {
  const items = [prompt(10, "one"), reply(11, "ok"), prompt(20, "two"), reply(21, "ok"), prompt(50, "two again"), reply(51, "ok")];
  assert.equal(dropRewound(items, []), items);
  assert.deepEqual(dropRewound(items, [rw(20, 40, true)]).map((i) => i.key), ["p10", "t11", "p20", "t21", "p50", "t51"], "files only: kept");
  assert.deepEqual(dropRewound(items, [rw(20, 40)]).map((i) => i.key), ["p10", "t11", "p50", "t51"]);
});

const file = (rel: string, action: RewindFile["action"], extra: Partial<RewindFile> = {}): RewindFile => ({ rel, git_path: rel, action, added: 1, removed: 2, binary: false, outside: false, ...extra });

test("the plan in words", () => {
  const p: RewindPlan = { turn: 4, leaving: 3, prompt: "fix it", ts: 1, files: [file("a.ts", "restore"), file("b.ts", "delete", { outside: true }), file("mine.txt", "leave", { why: "made after" })] };
  const l = planLines(p);
  assert.equal(l.leave, "Turn 4 and the 2 turns after it leave the conversation.");
  assert.equal(l.files, "2 files go back to how they were before it.");
  assert.match(l.outside!, /^1 file changed outside the chat/);
  assert.equal(l.kept, "1 file is left as it is.");
  assert.equal(planLines({ ...p, leaving: 1, files: [] }).leave, "Turn 4 leaves the conversation.");
  assert.equal(planLines({ ...p, files: [], files_blocked: "No checkpoint." }).files, "No checkpoint.");
  assert.equal(l.held, null, "nothing held (a Claude or Codex chat)");
  const h = planLines({ ...p, files: [...p.files, file("AGENTS.md", "leave", { held: true, why: "held" })] });
  assert.match(h.held!, /^1 protected file .* is held/);
  assert.equal(h.kept, "2 files are left as they are.");
  assert.equal(fileWord(file("x", "delete")), "to the Trash");
  assert.equal(fileWord(file("x", "restore", { added: 0, removed: 0 })), "mode");
});

test("the agent's note after files only, and what undo can take back", () => {
  assert.match(filesOnlyNote(3, "add the parser"), /before turn 3 \(“add the parser”\)/);
  assert.equal(filesOnlyNote(3, "x".repeat(200)).includes("x".repeat(80)), false);
  // Peer review 2 #10: after a partial rewind the note names exactly the files still as the later turns left them.
  const plan: RewindPlan = { turn: 3, leaving: 1, prompt: "p", ts: 1, files: [file("a.ts", "restore"), file("sub", "leave", { why: "a submodule" })] };
  const still = stillThere(plan, { refused: [["b.ts", "changed"]], failed: [["c.ts", "no"]] });
  assert.deepEqual(still, ["sub", "b.ts", "c.ts"]);
  const n = filesOnlyNote(3, "add the parser", still);
  // Peer review 3 #14: "left as it is", never a claim about who changed it (a refusal may mean the person just did).
  assert.match(n, /except in these files, which were left as they are: sub, b\.ts, c\.ts\./);
  assert.doesNotMatch(n, /later turns left/);
  assert.match(filesOnlyNote(3, "p", ["one.ts"]), /except in this file, which was left as it is: one\.ts\./);
  assert.doesNotMatch(filesOnlyNote(3, "p", ["one.ts"]), /these files/);
  assert.equal(undoable([]), null);
  assert.equal(undoable([rw(1, 2)])?.from, 1);
});

test("after two rewinds, Undo takes back the second, then the first", () => {
  const two = [rw(1, 2), rw(3, 4)];
  assert.equal(undoable(two)?.to, 4);
  assert.equal(undoable([rw(1, 2), { ...rw(3, 4), undone: true }])?.to, 2, "the second undone: the first is next");
  assert.equal(undoable([{ ...rw(1, 2), undone: true }, { ...rw(3, 4), undone: true }]), null);
  assert.equal(undoable([rw(1, 2), { ...rw(3, 4), before: null }]), null, "never past the latest one not undone");
});

test("a rewind that isn't simply done says so", () => {
  assert.equal(rewindNote(rw(1, 2)), null);
  assert.match(rewindNote({ ...rw(1, 2), interrupted: true })!, /stopped part way\. Undo rewind puts back the files it changed/);
  assert.match(rewindNote({ ...rw(1, 2), pending: true })!, /hasn't confirmed yet that it dropped the later turns/);
  const refused = rewindNote({ ...rw(1, 2), files_only: true, cut_refused: "Codex stopped before it answered" })!;
  assert.match(refused, /^Only the files went back/);
  assert.match(refused, /still remembers them/);
});
