// Review notes on diff lines (APP_SPEC "Changes" > Review notes): the pure part. A note is made from a run of lines
// of one hunk (unified view; or one side of the side-by-side view), quotes those lines so it still reads after the
// agent edits the file again, and goes to the agent as plain text appended to the person's message
// (`withReviewNotes`). No runtime imports, so node can test it (reviewRules.test.ts).

import type { DiffLine, HunkView } from "./changesRules";

export type ReviewSide = "new" | "old";

/** Where a note sits and what it quotes (everything but the person's words). */
export interface ReviewAnchor {
  /** The file, relative to the project (as the Changes panel shows it). */
  file: string;
  /** The hunk it was made on, and the first and last selected line's index in it (to draw it under its lines). */
  hunk: string;
  from: number;
  to: number;
  /** Side-by-side view: the side the lines were picked on; unified: null. */
  pick: "-" | "+" | null;
  /** "new": line numbers of the file as it is now (added and unchanged lines); "old": of the file before (removed lines only). */
  side: ReviewSide;
  start: number;
  end: number;
  /** The selected lines, as they were: sign and text. */
  quote: { k: DiffLine["k"]; t: string }[];
}

export interface ReviewNote extends ReviewAnchor {
  id: string;
  text: string;
  /** When it was made (keeps notes on the same line in the order written). */
  at: number;
}

/** The lines of `h` from index `a` to `b` (either order) that a note covers; in a side-by-side pick, only that side's. */
export function pickedLines(h: Pick<HunkView, "lines">, a: number, b: number, pick: "-" | "+" | null): number[] {
  const lo = Math.max(0, Math.min(a, b));
  const hi = Math.min(h.lines.length - 1, Math.max(a, b));
  const out: number[] = [];
  for (let i = lo; i <= hi; i++) {
    const k = h.lines[i].k;
    if (pick === "-" && k === "+") continue;
    if (pick === "+" && k === "-") continue;
    out.push(i);
  }
  return out;
}

/** The anchor of a note on lines `a`..`b` of hunk `h` of `file`, or null when nothing is selected there. */
export function anchorOf(file: string, h: Pick<HunkView, "id" | "lines">, a: number, b: number, pick: "-" | "+" | null = null): ReviewAnchor | null {
  const idx = pickedLines(h, a, b, pick);
  if (!idx.length) return null;
  const lines = idx.map((i) => h.lines[i]);
  // Removed lines only (or the old side of the split view): old numbers. Anything else: the new file's numbers.
  const old = pick === "-" ? true : lines.every((l) => l.k === "-");
  const nums = lines.map((l) => (old ? l.o : l.k === "-" ? undefined : l.n)).filter((n): n is number => typeof n === "number");
  if (!nums.length) return null;
  return {
    file,
    hunk: h.id,
    from: idx[0],
    to: idx[idx.length - 1],
    pick,
    side: old ? "old" : "new",
    start: Math.min(...nums),
    end: Math.max(...nums),
    quote: lines.map((l) => ({ k: l.k, t: l.t })),
  };
}

/** "src/a.ts:42" or "src/a.ts:42-47"; a path with spaces, colons or quotes is quoted. */
export function noteLabel(n: Pick<ReviewAnchor, "file" | "start" | "end">): string {
  const f = /[\s:"'`]/.test(n.file) ? JSON.stringify(n.file) : n.file;
  return `${f}:${n.start === n.end ? n.start : `${n.start}-${n.end}`}`;
}

/** The first few words of a note, for its chip. */
export function firstWords(text: string, max = 48): string {
  const t = text.replace(/\s+/g, " ").trim();
  if (t.length <= max) return t;
  const cut = t.slice(0, max);
  const sp = cut.lastIndexOf(" ");
  return (sp > max * 0.6 ? cut.slice(0, sp) : cut).trimEnd() + "…";
}

/** Notes in reading order: by path, then line, old side before new on the same line, then as written. */
export function sortNotes<T extends Pick<ReviewNote, "file" | "start" | "end" | "side" | "at">>(notes: T[]): T[] {
  return [...notes].sort((a, b) => (a.file < b.file ? -1 : a.file > b.file ? 1 : 0) || a.start - b.start || (a.side === b.side ? 0 : a.side === "old" ? -1 : 1) || a.end - b.end || a.at - b.at);
}

/** At most this many quoted lines per note; longer selections keep their first and last lines. */
export const QUOTE_MAX = 6;
/** A quoted line longer than this is cut. */
export const QUOTE_WIDTH = 160;

/** The quote's lines as sent: common indentation removed, long lines cut, a long selection trimmed in the middle. */
export function quoteLines(quote: ReviewAnchor["quote"]): string[] {
  const mixed = quote.some((l) => l.k === "-") && quote.some((l) => l.k !== "-");
  const texts = quote.map((l) => l.t.replace(/\r$/, "").replace(/\s+$/, ""));
  const indents = texts.filter((t) => t.trim()).map((t) => /^[ \t]*/.exec(t)![0].length);
  const cut = indents.length ? Math.min(...indents) : 0;
  const lines = texts.map((t, i) => {
    let s = t.slice(Math.min(cut, /^[ \t]*/.exec(t)![0].length));
    if (s.length > QUOTE_WIDTH) s = s.slice(0, QUOTE_WIDTH - 1) + "…";
    // A selection over removed and added lines marks which is which, as a diff does.
    return mixed ? `${quote[i].k === "-" ? "-" : quote[i].k === "+" ? "+" : " "} ${s}` : s;
  });
  if (lines.length <= QUOTE_MAX) return lines;
  const head = QUOTE_MAX - 2;
  const tail = 1;
  const skipped = lines.length - head - tail;
  return [...lines.slice(0, head), `… (${skipped} more lines)`, ...lines.slice(lines.length - tail)];
}

function sideLabel(n: ReviewAnchor): string {
  if (n.side === "old") return "old side, removed lines";
  return n.quote.some((l) => l.k === "-") ? "new side; quote marks removed lines -, added +" : "new side";
}

/** The block the agent receives (empty when there are no notes). */
export function formatReviewNotes(notes: ReviewNote[]): string {
  const ns = sortNotes(notes.filter((n) => n.text.trim()));
  if (!ns.length) return "";
  const out = ["Review notes on your changes:"];
  ns.forEach((n, i) => {
    const head = `${i + 1}. `;
    const pad = " ".repeat(head.length);
    out.push(`${head}${noteLabel(n)} (${sideLabel(n)})`);
    for (const q of quoteLines(n.quote)) out.push(`${pad}> ${q}`.trimEnd());
    for (const t of n.text.trim().split(/\r?\n/)) out.push(t.trim() ? `${pad}${t.trimEnd()}` : "");
  });
  return out.join("\n");
}

/** The person's message with the notes after it (or the notes alone). */
export function withReviewNotes(text: string, notes: ReviewNote[]): string {
  const block = formatReviewNotes(notes);
  if (!block) return text;
  const t = text.trimEnd();
  return t ? `${t}\n\n${block}` : block;
}
