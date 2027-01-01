// What the person wrote and hasn't arrived anywhere yet, kept so a stuck, reloaded or ended window loses none of it
// (APP_SPEC "When coool closes unexpectedly"): the shape on disk, what belongs where after a reload or a relaunch, and
// whether a message that was on its way got there. Pure: no store, no backend (lib/keep.ts does the rest).

import type { Attachment } from "./attachRules";
import type { ReviewNote } from "./reviewRules";

export const KEEP_KEY = "coool.unsent";
/** localStorage holds about 5 MB for the whole page: this much (in characters) at most is unsent text. */
export const KEEP_MAX = 1_500_000;
export const KEEP_DAYS = 14;
/** The New session sheet's box (its number for attachments too: NewSession.tsx `SHEET_DRAFT`). */
export const SHEET_KEY = "-4242";

/** One message box. `key`: a chat's id, `pty:<id>`, `ended:<provider>:<session>`, or the New session sheet's own (`SHEET_KEY`). */
export interface KeptBox {
  key: string;
  /** The chat's session (`provider:id`), which outlives the chat's number. */
  session?: string;
  cwd?: string;
  text: string;
  atts: Attachment[];
  notes: ReviewNote[];
  /** When it last changed. */
  at: number;
}

/** A message that left its box and isn't known to have arrived. */
export interface KeptSend {
  id: string;
  key: string;
  session?: string;
  cwd?: string;
  text: string;
  atts: Attachment[];
  at: number;
}

export interface Kept {
  v: 1;
  /** The app's run that wrote it: chat and terminal numbers mean something only within one. */
  run: string | null;
  boxes: KeptBox[];
  sends: KeptSend[];
}

export const emptyKept = (run: string | null = null): Kept => ({ v: 1, run, boxes: [], sends: [] });

const str = (v: unknown): v is string => typeof v === "string";
const list = <T>(v: unknown): T[] => (Array.isArray(v) ? (v as T[]) : []);

/** What was kept, without anything too old or not understood. */
export function parseKept(raw: string | null, now: number): Kept {
  let k: Kept;
  try {
    k = JSON.parse(raw ?? "null");
  } catch {
    return emptyKept();
  }
  if (!k || k.v !== 1) return emptyKept();
  const fresh = (x: KeptBox | KeptSend) => !!x && str(x.key) && str(x.text) && typeof x.at === "number" && now - x.at < KEEP_DAYS * 86_400_000;
  return {
    v: 1,
    run: str(k.run) ? k.run : null,
    boxes: list<KeptBox>(k.boxes).filter(fresh).map((b) => ({ ...b, atts: list(b.atts), notes: list(b.notes) })),
    sends: list<KeptSend>(k.sends).filter(fresh).map((s) => ({ ...s, atts: list(s.atts) })),
  };
}

/** As text to store; over the limit the oldest go, whole (a message is never cut). */
export function packKept(k: Kept, max = KEEP_MAX): string {
  let out = JSON.stringify(k);
  if (out.length <= max) return out;
  const all = [...k.boxes, ...k.sends].sort((a, b) => a.at - b.at);
  const gone = new Set<KeptBox | KeptSend>();
  for (const x of all) {
    gone.add(x);
    out = JSON.stringify({ ...k, boxes: k.boxes.filter((b) => !gone.has(b)), sends: k.sends.filter((s) => !gone.has(s)) });
    if (out.length <= max) break;
  }
  return out;
}

const isChat = (key: string) => /^\d+$/.test(key);

/**
 * Where a kept box goes when the page starts. The same run: where it was. A new run: a session's box waits under the
 * session (`ended:…`) until a chat of that session is open; a chat that never had a session waits for its number
 * (null: not known yet, keep it aside).
 */
export function placeFor(x: { key: string; session?: string }, sameRun: boolean): string | null {
  if (sameRun || x.key.startsWith("ended:") || x.key === SHEET_KEY) return x.key;
  return x.session ? `ended:${x.session}` : null;
}

/** A live chat is the one a kept item set aside was written in (a chat kept running outside the app keeps its number). */
export function isItsChat(x: { key: string; session?: string; cwd?: string }, c: { id: number; session: string | null; cwd: string }): boolean {
  if (x.session) return x.session === c.session;
  return isChat(x.key) && x.key === String(c.id) && !!x.cwd && x.cwd === c.cwd;
}

interface Said {
  kind: string;
  text?: string;
  ts?: number;
  attachments?: unknown[];
}

/** Whether the chat shows the message: as a prompt of that time, or as a note for the turn. */
export function arrived(s: Pick<KeptSend, "text" | "atts" | "at">, items: Said[], notes: Said[]): boolean {
  // The chat's own clock can be a little behind.
  const from = s.at - 10_000;
  const t = s.text.trim();
  const has = (x: Said) => (x.ts ?? 0) >= from && (t ? (x.text ?? "").includes(t) : !!x.attachments?.length);
  return items.some((i) => i.kind === "prompt" && has(i)) || notes.some(has);
}

/** A message that comes back to a box goes before what was typed since, and never twice. */
export function joinText(back: string, typed: string): string {
  const a = back.trim();
  const b = typed.trim();
  if (!a || b.includes(a)) return typed;
  return b ? `${a}\n\n${typed}` : back;
}
