// Rewind's rules (APP_SPEC "Checkpoints and rewind"): plain functions of data, no store or backend, so they are
// testable (`node --test app/src/lib/rewindRules.test.ts`). The engine is crates/core/src/checkpoints.

import type { ChatItem } from "./chat";

/** One path in a rewind (crates/core/src/checkpoints/rewind.rs PlanFile). */
export interface RewindFile {
  rel: string;
  git_path: string;
  action: "restore" | "recreate" | "delete" | "leave";
  added: number;
  removed: number;
  binary: boolean;
  outside: boolean;
  /** An OpenCode/Antigravity chat's protected path (agents' files, hooks): left as it is, never restored or trashed. */
  held?: boolean;
  why?: string;
}

/** What rewinding to before a turn would do (app/src-tauri/src/rewind.rs Plan). */
export interface RewindPlan {
  turn: number;
  leaving: number;
  prompt: string;
  ts: number;
  files: RewindFile[];
  files_blocked?: string;
  conversation_blocked?: string;
  /** What the person confirms (the full rewind as shown): Apply carries out this plan and nothing else. */
  token?: string;
  /** The same for "Restore files only". */
  token_files?: string;
}

/** A rewind of the chat, as recorded (crates/core/src/changes Rewound). */
export interface Rewound {
  turn: number;
  from: number;
  to: number;
  files_only: boolean;
  before?: string | null;
  target?: string | null;
  undone: boolean;
  /** coool stopped in the middle of it: Undo still puts back what it changed. */
  interrupted?: boolean;
  /** The agent was asked to drop the turns and hasn't answered yet. */
  pending?: boolean;
  /** The agent didn't drop the turns (why): only the files went back. */
  cut_refused?: string;
}

export interface CheckpointsState {
  on: boolean;
  reason?: string;
  count: number;
  rewinds: Rewound[];
}

/** What a rewind (or its undo) did. */
export interface RewindApplied {
  ok: boolean;
  message: string;
  written: string[];
  trashed: string[];
  refused: [string, string][];
  /** Tried and failed (an Undo then stays, to try again). */
  failed?: [string, string][];
  conversation: boolean;
  turn: number;
  from: number;
  to: number;
  /** The files changed since the plan was shown: nothing was done; this is the plan now, to confirm again. */
  changed?: RewindPlan;
}

const plural = (n: number, w: string) => `${n} ${w}${n === 1 ? "" : "s"}`;

/** The plan in words: the confirmation's lines. */
export function planLines(p: RewindPlan): { leave: string; files: string; outside: string | null; held: string | null; kept: string | null } {
  const moving = p.files.filter((f) => f.action !== "leave");
  const left = p.files.filter((f) => f.action === "leave");
  const outside = moving.filter((f) => f.outside).length;
  const held = left.filter((f) => f.held).length;
  const later = p.leaving - 1;
  return {
    // A blocked conversation part (the first turn, an old thread): nothing leaves, so don't say it does.
    leave: p.conversation_blocked ? "The conversation stays as it is." : later > 0 ? `Turn ${p.turn} and the ${plural(later, "turn")} after it leave the conversation.` : `Turn ${p.turn} leaves the conversation.`,
    files: p.files_blocked ? p.files_blocked : moving.length ? `${plural(moving.length, "file")} go${moving.length === 1 ? "es" : ""} back to how ${moving.length === 1 ? "it was" : "they were"} before it.` : "No files changed since then.",
    outside: outside ? `${plural(outside, "file")} changed outside the chat since then (by you, another tool or a branch switch): ${outside === 1 ? "it goes" : "they go"} back too.` : null,
    held: held ? `${plural(held, "protected file")} (the agents' instructions, hooks) ${held === 1 ? "is" : "are"} held: coool's walls keep this chat from changing ${held === 1 ? "it" : "them"}, so the rewind doesn't either.` : null,
    kept: left.length ? `${plural(left.length, "file")} ${left.length === 1 ? "is" : "are"} left as ${left.length === 1 ? "it is" : "they are"}.` : null,
  };
}

/** One file's change in the plan: "+3 −1", "deleted", "back". */
export function fileWord(f: RewindFile): string {
  if (f.action === "delete") return "to the Trash";
  if (f.action === "recreate") return "comes back";
  if (f.action === "leave") return "left as is";
  if (f.binary) return "binary";
  if (!f.added && !f.removed) return "mode";
  return "";
}

/** The files a rewind left as the later turns made them: those the plan left, and those it couldn't put back. */
export function stillThere(plan: RewindPlan | null, r: Pick<RewindApplied, "refused" | "failed">): string[] {
  const out = new Set<string>();
  for (const f of plan?.files ?? []) if (f.action === "leave") out.add(f.rel);
  for (const [p] of r.refused ?? []) out.add(p);
  for (const [p] of r.failed ?? []) out.add(p);
  return [...out];
}

/** The note for the agent after "Restore files only" (it still remembers the later turns), naming exactly the files
 *  left as they are (never saying who changed them last: one left because it changed meanwhile may be the person's
 *  own edit). */
export function filesOnlyNote(turn: number, prompt: string, still: string[] = []): string {
  const p = prompt.length > 80 ? prompt.slice(0, 79) + "…" : prompt;
  const head = `Note from coool: the person restored this project's files to how they were before turn ${turn} (“${p}”).`;
  if (!still.length) return `${head} Changes made from that turn on are gone from disk; look before relying on them.`;
  const shown = still.slice(0, 50).join(", ");
  const more = still.length > 50 ? ` and ${still.length - 50} more` : "";
  return `${head} Changes made from that turn on are gone from disk, except in ${still.length === 1 ? "this file, which was left as it is" : "these files, which were left as they are"}: ${shown}${more}. Look before relying on anything.`;
}

/** A notice standing in for the turns a rewind took out (`rewound` holds them, drawn greyed when unfolded). */
export type RewoundNotice = Extract<ChatItem, { kind: "notice" }> & { rewound: ChatItem[]; turns: number; at: number };

/**
 * The timeline with each full rewind's turns folded into one notice: items sent from the rewound turn's prompt up to
 * the rewind (`from` ≤ ts < `to`). Files-only rewinds keep their turns (the agent remembers them). The same array
 * when nothing is folded.
 */
export function foldRewound(items: ChatItem[], rewinds: Rewound[]): ChatItem[] {
  const full = rewinds.filter((r) => !r.files_only);
  if (!full.length || !items.length) return items;
  const out: ChatItem[] = [];
  let cur: { r: Rewound; hidden: ChatItem[] } | null = null;
  const flush = () => {
    if (!cur) return;
    const turns = cur.hidden.filter((i) => i.kind === "prompt").length;
    const notice: RewoundNotice = {
      kind: "notice",
      key: `rewound:${cur.r.from}`,
      level: "info",
      text: `${plural(turns, "turn")} rewound`,
      needsTerminal: false,
      ts: cur.r.from,
      rewound: cur.hidden,
      turns,
      at: cur.r.to,
    };
    out.push(notice);
    cur = null;
  };
  for (const it of items) {
    const r = full.find((x) => it.ts >= x.from && it.ts < x.to);
    if (r) {
      if (cur && cur.r !== r) flush();
      if (!cur) cur = { r, hidden: [] };
      cur.hidden.push(it);
      continue;
    }
    flush();
    out.push(it);
  }
  flush();
  return out.length === items.length && out.every((x, i) => x === items[i]) ? items : out;
}

/**
 * The timeline without the turns full rewinds took out (what the agent still remembers): what a handoff is written
 * from, so the other agent isn't told about turns this one forgot. Files-only rewinds keep their turns.
 */
export function dropRewound(items: ChatItem[], rewinds: Rewound[]): ChatItem[] {
  const full = rewinds.filter((r) => !r.files_only);
  if (!full.length) return items;
  return items.filter((it) => !full.some((r) => it.ts >= r.from && it.ts < r.to));
}

/** The rewind "Undo rewind" takes back: the latest one not undone yet (after two rewinds, the second, then the
 *  first), while its files can still come back. */
export function undoable(rewinds: Rewound[]): Rewound | null {
  for (let i = rewinds.length - 1; i >= 0; i--) {
    const r = rewinds[i];
    if (r.undone) continue;
    return r.before && r.target ? r : null;
  }
  return null;
}

/** A line about a rewind that isn't simply done: stopped part way, the agent still dropping the turns, or not. */
export function rewindNote(r: Rewound): string | null {
  if (r.interrupted) return "This rewind stopped part way. Undo rewind puts back the files it changed.";
  if (r.pending) return "The agent hasn't confirmed yet that it dropped the later turns. This says so once it has, or if it didn't.";
  if (r.cut_refused) return `Only the files went back: the agent couldn't drop the later turns (${r.cut_refused}), so it still remembers them.`;
  return null;
}

/** What "Undo rewind" does, in a tooltip. */
export const UNDO_TITLE = "Puts back the files this rewind changed, as they were before it. A file you changed since is left as it is.";
