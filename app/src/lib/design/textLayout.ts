// Text layout for the canvas, pure (no DOM): runs, case, lists, wrapping, alignment, justify, paragraph spacing and
// decoration offsets. The measuring function is injected (the canvas's measureText in the panel), so node can test it.
// `measureTexts` (stored boxes) and the drawing use this one layout, so a text's box always matches what is painted.

import type { Font, FontR, Paint, Run } from "./types.ts";

/** Width of `text` in font `f` in px, letter spacing included. */
export type Measure = (text: string, f: FontR) => number;

/** What a piece of text looks like: its font, and its own fills (null: the node's). */
export interface Style {
  font: FontR;
  fills: Paint[] | null;
}
export interface Seg {
  text: string;
  /** Left edge inside the box. */
  x: number;
  w: number;
  style: Style;
}
export interface Line {
  /** Top inside the box. */
  top: number;
  h: number;
  /** Where the text starts and how wide it is. */
  x: number;
  w: number;
  segs: Seg[];
  marker?: { text: string; x: number; style: Style };
  /** Largest font size on the line (the baseline follows it). */
  size: number;
}
export interface Layout {
  lines: Line[];
  /** The box the text needs: the widest line (or the given width) and the lines' height. */
  w: number;
  h: number;
}
export interface LayoutInput {
  text: string;
  font: FontR;
  runs?: Run[];
  list?: "none" | "bullet" | "number";
  /** Wrap width in px, or null for no wrapping (auto-width). */
  width: number | null;
}

/** Offset of the alphabetic baseline below the middle of the em box, in em (what textBaseline "middle" leaves). */
export const BASELINE_EM = 0.34;

/** A run's font over the base: only the fields it sets; a run's own size scales the line height unless it sets one. */
export function mergeFont(base: FontR, rf?: Font): FontR {
  if (!rf) return base;
  const f: FontR = { ...base };
  for (const [k, v] of Object.entries(rf)) if (v !== undefined && v !== null) (f as unknown as Record<string, unknown>)[k] = v;
  if (rf.size !== undefined) {
    f.size = Math.min(2000, Math.max(1, rf.size));
    if (rf.lineHeight === undefined) f.lineHeight = Math.round((f.size * base.lineHeight) / base.size);
  }
  return f;
}

/** One code point with the case of its style applied (`prev`: the one before it, for title case). */
export function caseChar(ch: string, mode: string, prev: string): string {
  if (mode === "upper") return ch.toUpperCase();
  if (mode === "lower") return ch.toLowerCase();
  if (mode === "title") return /[\p{L}\p{N}'’]/u.test(prev) ? ch : ch.toUpperCase();
  return ch;
}

/** A whole string in one case (title: each word's first letter up, the rest as it is). */
export function applyCase(s: string, mode: string): string {
  if (mode === "none" || !mode) return s;
  let prev = " ";
  let out = "";
  for (const ch of s) {
    out += caseChar(ch, mode, prev);
    prev = ch;
  }
  return out;
}

/** The marker of the `index`-th (0-based) paragraph of a list. */
export function listMarker(kind: "none" | "bullet" | "number" | undefined, index: number): string {
  return kind === "bullet" ? "•" : kind === "number" ? `${index + 1}.` : "";
}

/** The hanging indent for a list's text: the widest marker and a gap of ~0.45 em. */
export const listIndent = (markerWidth: number, size: number) => markerWidth + size * 0.45;

/** Underline and strikethrough: the line's centre relative to the baseline (positive: below) and its thickness. */
export function decorationLine(f: FontR, kind: "underline" | "strikethrough"): { off: number; th: number } {
  const th = Math.max(0.75, f.size / 16);
  return kind === "underline" ? { off: f.size * 0.12 + th / 2, th } : { off: -f.size * 0.28, th };
}

/** Where the alphabetic baseline of a line sits (from the box's top). */
export const baselineOf = (l: Line) => l.top + l.h / 2 + l.size * BASELINE_EM;

interface Piece {
  text: string;
  style: Style;
}

/** Lays out a text. Wrapping is greedy at spaces like `wrapText`; a word longer than the width stays whole. */
export function layoutText(inp: LayoutInput, measure: Measure): Layout {
  const base: Style = { font: inp.font, fills: null };
  const cps = Array.from(inp.text);
  // A style per code point: the base, then the runs in order (later runs win).
  const styles: Style[] = new Array(cps.length).fill(base);
  for (const r of inp.runs ?? []) {
    const st: Style = { font: mergeFont(inp.font, r.font), fills: r.fills ?? null };
    for (let i = Math.max(0, r.start); i < Math.min(cps.length, r.end); i++) styles[i] = st;
  }
  // The case each code point shows.
  const shown: string[] = cps.map((c, i) => caseChar(c, styles[i].font.case, i ? cps[i - 1] : " "));

  const kind = inp.list ?? "none";
  const paras: [number, number][] = [];
  let from = 0;
  for (let i = 0; i <= cps.length; i++) {
    if (i === cps.length || cps[i] === "\n") {
      paras.push([from, i]);
      from = i + 1;
    }
  }
  let indent = 0;
  if (kind !== "none") {
    let mw = 0;
    for (let p = 0; p < paras.length; p++) mw = Math.max(mw, measure(listMarker(kind, p), base.font));
    indent = listIndent(mw, base.font.size);
  }
  const avail = inp.width === null ? Infinity : Math.max(1, inp.width - indent);

  const pieces = (a: number, b: number): Piece[] => {
    const out: Piece[] = [];
    for (let i = a; i < b; i++) {
      const last = out[out.length - 1];
      if (last && last.style === styles[i]) last.text += shown[i];
      else out.push({ text: shown[i], style: styles[i] });
    }
    return out;
  };
  const width = (ps: Piece[]) => ps.reduce((s, p) => s + measure(p.text, p.style.font), 0);

  const lines: Line[] = [];
  const lastOfPara = new Set<Line>();
  let y = 0;
  paras.forEach(([a, b], pi) => {
    // Words split at single spaces (an empty word between two spaces, as `wrapText` does).
    const words: [number, number][] = [];
    let ws = a;
    for (let i = a; i <= b; i++) {
      if (i === b || cps[i] === " ") {
        words.push([ws, i]);
        ws = i + 1;
      }
    }
    const spaceW = (wi: number) => measure(" ", (styles[words[wi][1]] ?? base).font);
    const groups: [number, number][] = [];
    let gs = 0;
    let gw = 0;
    for (let wi = 0; wi < words.length; wi++) {
      const w = width(pieces(words[wi][0], words[wi][1]));
      if (wi === gs) gw = w;
      else {
        const next = gw + spaceW(wi - 1) + w;
        if (next <= avail + 0.5) gw = next;
        else {
          groups.push([gs, wi]);
          gs = wi;
          gw = w;
        }
      }
    }
    groups.push([gs, words.length]);
    groups.forEach(([g0, g1], gi) => {
      const ps = pieces(words[g0][0], words[g1 - 1][1]);
      const segs: Seg[] = [];
      let x = 0;
      for (const p of ps) {
        const w = measure(p.text, p.style.font);
        segs.push({ text: p.text, x, w, style: p.style });
        x += w;
      }
      const used = ps.length ? ps : [{ text: "", style: base }];
      const h = Math.max(...used.map((p) => p.style.font.lineHeight));
      const size = Math.max(...used.map((p) => p.style.font.size));
      const line: Line = { top: y, h, x: indent, w: x, segs, size };
      if (gi === 0 && kind !== "none") line.marker = { text: listMarker(kind, pi), x: 0, style: styles[a] ?? base };
      if (gi === groups.length - 1) lastOfPara.add(line);
      lines.push(line);
      y += h;
    });
    if (pi < paras.length - 1) y += base.font.paragraphSpacing;
  });

  const maxW = lines.reduce((m, l) => Math.max(m, l.x + l.w), 0);
  const boxW = inp.width ?? maxW;
  const align = base.font.align;
  for (const l of lines) {
    const room = boxW - l.x - l.w;
    if (align === "center") l.x += room / 2;
    else if (align === "right") l.x += room;
    else if (align === "justify" && inp.width !== null && !lastOfPara.has(l) && room > 0.01) justify(l, room, measure);
  }
  return { lines, w: boxW, h: y };
}

/** Spreads `extra` px over a line's spaces: every word and space becomes its own segment. */
function justify(l: Line, extra: number, measure: Measure) {
  const spaces = l.segs.reduce((n, s) => n + (s.text.match(/ /g)?.length ?? 0), 0);
  if (!spaces) return;
  const add = extra / spaces;
  const out: Seg[] = [];
  let x = 0;
  for (const s of l.segs) {
    for (const tok of s.text.split(/( )/)) {
      if (!tok) continue;
      const w = measure(tok, s.style.font) + (tok === " " ? add : 0);
      out.push({ text: tok, x, w, style: s.style });
      x += w;
    }
  }
  l.segs = out;
  l.w = x;
}
