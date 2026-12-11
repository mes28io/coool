// The browser mock's checkpoints and rewind: a plan made up from the chat's own prompts, rewinds kept in memory.

import type { RewindTarget } from "./backend";
import { useChats } from "./chat";
import { type CheckpointsState, type RewindApplied, type RewindPlan, type Rewound, undoable } from "./rewindRules";

const rewinds = new Map<string, Rewound[]>();
const key = (t: RewindTarget) => `${t.provider}:${t.sessionId}`;
const delay = (ms: number) => new Promise((r) => setTimeout(r, ms));

function prompts(t: RewindTarget) {
  const c = t.chat !== null ? useChats.getState().chats[t.chat] : undefined;
  const done = rewinds.get(key(t)) ?? [];
  return (c?.items ?? []).filter((i) => i.kind === "prompt" && !done.some((r) => !r.files_only && i.ts >= r.from && i.ts < r.to)) as { ts: number; text: string }[];
}

export const mockRewind = {
  async state(t: RewindTarget): Promise<CheckpointsState> {
    await delay(30);
    if (/\/tmp\b|nogit/.test(t.cwd)) return { on: false, reason: "This folder isn't in a git repository, so coool can't keep checkpoints of its files.", count: 0, rewinds: [] };
    return { on: true, count: prompts(t).length * 2, rewinds: rewinds.get(key(t)) ?? [] };
  },
  async plan(t: RewindTarget, at: number): Promise<RewindPlan> {
    await delay(160);
    const ps = prompts(t);
    const i = Math.max(0, ps.findIndex((p) => Math.abs(p.ts - at) < 2000));
    return {
      turn: i + 1,
      leaving: ps.length - i,
      prompt: ps[i]?.text ?? "",
      ts: ps[i]?.ts ?? at,
      files: [
        { rel: "src/lib/parser.ts", git_path: "src/lib/parser.ts", action: "restore", added: 12, removed: 31, binary: false, outside: false },
        { rel: "src/lib/parser.test.ts", git_path: "src/lib/parser.test.ts", action: "delete", added: 0, removed: 48, binary: false, outside: false },
        { rel: "src/main.ts", git_path: "src/main.ts", action: "restore", added: 2, removed: 2, binary: false, outside: true },
        { rel: "README.md", git_path: "README.md", action: "recreate", added: 20, removed: 0, binary: false, outside: false },
        { rel: "notes/todo.md", git_path: "notes/todo.md", action: "leave", added: 0, removed: 0, binary: false, outside: true, why: "made after the last checkpoint, not during the turns being rewound" },
      ],
      token: "mock-plan",
      token_files: "mock-plan-files",
      // `/legacy` in the folder: a Codex thread in the older format, which can't be reverted.
      conversation_blocked:
        i === 0
          ? "This is the first turn: start a new chat to start over."
          : t.provider === "codex" && /legacy/.test(t.cwd)
            ? "Codex keeps this conversation in its older format, whose turns can't be dropped (only threads with a paginated history can be reverted)."
            : undefined,
    };
  },
  async apply(t: RewindTarget, at: number, filesOnly: boolean, token?: string): Promise<RewindApplied> {
    const p = await this.plan(t, at);
    await delay(400);
    if (!filesOnly && p.conversation_blocked) throw new Error(p.conversation_blocked);
    if (token !== (filesOnly ? p.token_files : p.token)) return { ok: false, message: "Files changed since you looked, so nothing was done. This is what a rewind would do now.", written: [], trashed: [], refused: [], conversation: false, turn: p.turn, from: p.ts, to: Date.now(), changed: p };
    const r: Rewound = { turn: p.turn, from: Math.min(p.ts, at), to: Date.now(), files_only: filesOnly, before: "mock-before", target: "mock-target", undone: false };
    rewinds.set(key(t), [...(rewinds.get(key(t)) ?? []), r]);
    const moved = p.files.filter((f) => f.action !== "leave");
    return {
      ok: true,
      message: filesOnly ? `${moved.length} files back to before turn ${p.turn}` : `Rewound to before turn ${p.turn}: ${p.leaving} turns left the conversation; ${moved.length} files restored`,
      written: moved.filter((f) => f.action !== "delete").map((f) => f.rel),
      trashed: moved.filter((f) => f.action === "delete").map((f) => f.rel),
      refused: [],
      conversation: !filesOnly,
      turn: p.turn,
      from: r.from,
      to: r.to,
    };
  },
  async undo(t: RewindTarget, to?: number): Promise<RewindApplied> {
    await delay(300);
    const last = undoable(rewinds.get(key(t)) ?? []);
    if (!last) throw new Error("There is no rewind to undo.");
    if (to !== undefined && to !== last.to) throw new Error("Undo the later rewind first: rewinds are undone newest first.");
    last.undone = true;
    return { ok: true, message: `4 files back as before the rewind${last.files_only ? "" : "; the conversation stays rewound"}`, written: [], trashed: [], refused: [], conversation: false, turn: last.turn, from: last.from, to: last.to };
  },
};
