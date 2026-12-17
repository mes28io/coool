// Text on the canvas: the layout from textLayout.ts painted with the node's fills (runs bring their own), decoration
// lines, list markers; and `measureTexts`, which stores the boxes of auto-sized texts from the same layout.

import { cssFont, fontOf } from "./doc.ts";
import type { Layout, Measure, Seg, Style } from "./textLayout.ts";
import { BASELINE_EM, baselineOf, decorationLine, layoutText } from "./textLayout.ts";
import { styleOf, visiblePaints } from "./paint.ts";
import type { PaintEnv, Rect } from "./paint.ts";
import type { DNode, Doc, FontR } from "./types.ts";

export const setSpacing = (ctx: CanvasRenderingContext2D, px: number) => {
  if ("letterSpacing" in ctx) (ctx as unknown as { letterSpacing: string }).letterSpacing = `${px}px`;
};

let mctx: CanvasRenderingContext2D | null = null;
/** The canvas's own measuring (font and letter spacing set per call). */
export const canvasMeasure: Measure = (text: string, f: FontR) => {
  if (!mctx) mctx = document.createElement("canvas").getContext("2d")!;
  mctx.font = cssFont(f);
  setSpacing(mctx, f.letterSpacing);
  return mctx.measureText(text).width;
};

const cache = new WeakMap<DNode, { sig: string; layout: Layout }>();

/** The node's text laid out (kept per node object; a font, width or style change makes a new one). */
export function layoutOf(doc: Doc, n: DNode, measure: Measure = canvasMeasure): Layout {
  const font = fontOf(doc, n);
  const width = (n.textSize ?? "auto-width") === "auto-width" ? null : n.w;
  const sig = JSON.stringify([font, width]);
  const hit = cache.get(n);
  if (hit && hit.sig === sig && measure === canvasMeasure) return hit.layout;
  const layout = layoutText({ text: n.text ?? "", font, runs: n.runs, list: n.list, width }, measure);
  if (measure === canvasMeasure) cache.set(n, { sig, layout });
  return layout;
}

/** Real sizes for the auto-sized texts (all of the document's, or `ids`): `[w, h]` as the canvas draws them. */
export function measureTexts(doc: Doc, ids?: string[]): Record<string, [number, number]> {
  const out: Record<string, [number, number]> = {};
  const r2 = (v: number) => Math.round(v * 100) / 100;
  for (const id of ids ?? Object.keys(doc.nodes)) {
    const n = doc.nodes[id];
    if (!n || n.type !== "text" || n.master) continue;
    const mode = n.textSize ?? "auto-width";
    if (mode === "fixed") continue;
    const l = layoutOf(doc, n);
    const h = Math.max(1, l.h || fontOf(doc, n).lineHeight);
    out[id] = mode === "auto-height" ? [n.w, r2(h)] : [r2(Math.max(1, l.w)), r2(h)];
  }
  return out;
}

/**
 * Paints a text node. `silhouette` draws every glyph in the current fill style only (for shadows); otherwise each
 * visible fill paints the text, a run's own fills over the node's.
 */
export function paintText(c: CanvasRenderingContext2D, pe: PaintEnv, n: DNode, x: number, y: number, box: Rect, alpha: number, silhouette = false) {
  const layout = layoutOf(pe.doc, n);
  const nodePaints = visiblePaints(n.fills?.length ? n.fills : ["#111111"]);
  c.textBaseline = "middle";
  c.textAlign = "left";
  const drawSeg = (text: string, st: Style, sx: number, sy: number, w: number, line: (typeof layout.lines)[number]) => {
    const paints = silhouette ? null : st.fills ? visiblePaints(st.fills) : nodePaints;
    c.font = cssFont(st.font);
    setSpacing(c, st.font.letterSpacing);
    const ty = sy + (line.size - st.font.size) * BASELINE_EM;
    const each = (fill: string | CanvasGradient | CanvasPattern, a: number, op?: GlobalCompositeOperation) => {
      c.globalAlpha = a;
      if (op) c.globalCompositeOperation = op;
      c.fillStyle = fill;
      c.fillText(text, sx, ty);
      if (st.font.decoration !== "none") {
        const d = decorationLine(st.font, st.font.decoration as "underline" | "strikethrough");
        c.fillRect(sx, y + baselineOf(line) + d.off - d.th / 2, w, d.th);
      }
      if (op) c.globalCompositeOperation = "source-over";
    };
    if (!paints) return each("#000", alpha);
    for (const p of paints) {
      const s = styleOf(c, pe, p, box);
      if (s) each(s, alpha * (p.opacity ?? 1), p.blend && p.blend !== "normal" && p.blend !== "pass-through" ? (p.blend as GlobalCompositeOperation) : undefined);
    }
  };
  for (const line of layout.lines) {
    const mid = y + line.top + line.h / 2;
    if (line.marker) drawSeg(line.marker.text, line.marker.style, x + line.marker.x, mid, 0, { ...line, size: line.size });
    for (const s of line.segs as Seg[]) if (s.text) drawSeg(s.text, s.style, x + line.x + s.x, mid, s.w, line);
  }
  c.globalAlpha = 1;
  setSpacing(c, 0);
}
