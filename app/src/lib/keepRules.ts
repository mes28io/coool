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
export const PROMPTED_KEY = "-4243";

/** One message box. `key`: a chat's id, `pty:<id>`, `ended:<provider>:<session>`, or the New session sheet's own (`SHEET_KEY`, or `PROMPTED_KEY` when it was opened with a prompt). */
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

/**
 * Where a kept item goes when the page starts. The same run: where it was. A new run: a session's waits under the
 * session (`ended:…`) until a chat of that session is open. Numbers are handed out anew in each run, so what never had
 * a session goes to the New session sheet, never to whichever chat has its number now.
 */
export function placeFor(x: { key: string; session?: string }, sameRun: boolean): string {
  if (x.key === PROMPTED_KEY) return SHEET_KEY;
  if (sameRun || x.key.startsWith("ended:")) return x.key;
  return x.session ? `ended:${x.session}` : SHEET_KEY;
}

/** A live chat is the one a message was sent in: by its session, else (the same run only) by its number. */
export function isItsChat(x: { key: string; session?: string }, c: { id: number; session: string | null }, sameRun: boolean): boolean {
  if (x.session) return x.session === c.session;
  return sameRun && x.key === String(c.id);
}

interface Said {
  kind: string;
  text?: string;
  ts?: number;
  attachments?: { name?: string }[];
}

/** Every line of `t`, together, somewhere in `whole` (coool writes its own lines before and after the person's). */
const within = (whole: string, t: string) => `\n${whole.trim()}\n`.includes(`\n${t}\n`);

/**
 * The messages the chat doesn't show: neither as a prompt since then nor as a note for the turn. Each prompt answers
 * for one message. In doubt a message counts as not arrived: it only comes back to the box.
 */
export function notArrived<S extends Pick<KeptSend, "text" | "atts" | "at">>(sends: S[], items: Said[], notes: Said[]): S[] {
  const said = [...items.filter((i) => i.kind === "prompt"), ...notes];
  const used = new Set<Said>();
  return [...sends]
    .sort((a, b) => a.at - b.at)
    .filter((s) => {
      const t = s.text.trim();
      const hit = said.find((x) => {
        // Times may be whole seconds.
        if (used.has(x) || (x.ts ?? 0) < Math.floor(s.at / 1000) * 1000) return false;
        const names = (x.attachments ?? []).map((a) => a.name);
        const files = s.atts.every((a) => names.splice(names.indexOf(a.name) >>> 0, 1).length > 0);
        return files && (t ? within(x.text ?? "", t) : s.atts.length > 0);
      });
      if (hit) used.add(hit);
      return !hit;
    });
}

/** A message that comes back to a box goes before what was typed since, and never twice. */
export function joinText(back: string, typed: string): string {
  const a = back.trim();
  const b = typed.trim();
  if (!a || within(b, a)) return typed;
  return b ? `${a}\n\n${typed}` : back;
}
