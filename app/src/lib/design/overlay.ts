// The Design canvas's overlay (APP_SPEC "Rendering and quality": every line crisp at every zoom): selection, handles,
// size label, hover, guides, rulers' page guides, measurement, slices, the pen and pencil previews, vector point
// editing, alt-drag ghosts, agent outlines and pins. Painted on its own canvas above the scene, so moving a selection
// never repaints the scene. Every 1px line sits on whole device pixels (`snapLine`), whatever the zoom and the dpr.

import type { Item } from "./doc.ts";
import type { Box, Guide } from "./geometry.ts";
import type { MeasureLine } from "./measure.ts";
import { crispRect, snapLine } from "./canvasTools.ts";
import type { Camera } from "./panelRules.ts";
import { HANDLE_SIZE, labelRect, themeColors } from "./render.ts";
import type { Colors } from "./render.ts";
import type { SceneSize } from "./scene.ts";
import type { Pin, SubPath } from "./types.ts";

export { HANDLE_SIZE };
/** Sides shorter than this (screen px) get a middle handle too. */
const SIDE_HANDLES_UNDER = 48;

export interface TouchOutline {
  boxes: Box[];
  label: string;
  /** 0..2: the presence tint */
  tint: number;
  alpha: number;
}

export interface OverlayModel {
  selection: Box[];
  /** Per selected node (same order as `selection`): its four corners on the page when it is turned, else null. */
  selQuads: ([number, number][] | null)[];
  /** The hovered node's corners when it is turned. */
  hoverQuad: [number, number][] | null;
  /** A single turned selection: its page corners (top-left first); the resize handles sit on these, not on the union. */
  orient: [number, number][] | null;
  union: Box | null;
  handles: boolean;
  hover: Box | null;
  /** Selected / hovered artboards: their names are drawn again in the accent over the scene's. */
  highlightLabels: { it: Item; accent: boolean }[];
  marquee: Box | null;
  guides: Guide[];
  line: { x1: number; y1: number; x2: number; y2: number } | null;
  drawing: Box | null;
  touches: TouchOutline[];
  pins: Pin[];
  pinActive: number | null;
  /** Show the pill under the union (W × H, or the scale factor). */
  sizeLabel: boolean;
  /** Replaces "W × H" in the pill (the Scale tool's "×1.5"). */
  sizeText: string | null;
  /** Alt measurement: lines in page units with their distances, and the two boxes they run between. */
  measure: MeasureLine[];
  measureBoxes: Box[];
  /** The page's guides (rulers); `active` is the one being dragged. */
  pageGuides: { axis: "x" | "y"; at: number; active: boolean }[];
  /** Slices are drawn only here, never in the scene. */
  slices: { box: Box; name: string; selected: boolean }[];
  /** Where an Alt-drag's copies will land. */
  ghosts: Box[];
  /** Vector point editing: the paths in page coordinates, the selected points as "sub:i". */
  edit: { paths: SubPath[]; selected: Set<string> } | null;
  /** The pen's path in progress (page coordinates), the pointer for the rubber band, and whether the next click closes. */
  pen: { paths: SubPath[]; pointer: [number, number] | null; closeHint: boolean } | null;
  /** The pencil's raw stroke in page coordinates. */
  pencil: [number, number][] | null;
  /** The eyedropper: a magnified swatch by the pointer (screen px) with the colour under it. */
  eyedrop: { x: number; y: number; color: string } | null;
  /** The pixel grid's strength, 0 (hidden) to 1: a hairline on every page unit when zoomed far in. */
  pixelGrid: number;
}

export const emptyOverlay = (): OverlayModel => ({
  selection: [], selQuads: [], hoverQuad: null, orient: null, union: null, handles: false, hover: null, highlightLabels: [], marquee: null, guides: [], line: null, drawing: null, touches: [], pins: [], pinActive: null,
  sizeLabel: false, sizeText: null, measure: [], measureBoxes: [], pageGuides: [], slices: [], ghosts: [], edit: null, pen: null, pencil: null, eyedrop: null, pixelGrid: 0,
});

const UI_FONT = `500 11px Geist, system-ui, -apple-system, "Helvetica Neue", sans-serif`;
const MEASURE = "#F5424D";

function pill(ctx: CanvasRenderingContext2D, text: string, x: number, y: number, bg: string, fg: string, anchor: "center" | "left" | "right" = "center", maxW = Infinity, weight = 500) {
  ctx.font = `${weight} 10.5px Geist, system-ui, -apple-system, "Helvetica Neue", sans-serif`;
  // Too wide: cut at a character with an ellipsis.
  let t = text;
  if (ctx.measureText(t).width + 10 > maxW) {
    while (t.length > 1 && ctx.measureText(t + "…").width + 10 > maxW) t = t.slice(0, -1);
    t = t.trimEnd() + "…";
  }
  const tw = ctx.measureText(t).width;
  const w = Math.round(tw + 10);
  const h = 16;
  const px = Math.round(anchor === "center" ? x - w / 2 : anchor === "right" ? x - w : x);
  const py = Math.round(y - h / 2);
  ctx.fillStyle = bg;
  ctx.beginPath();
  ctx.roundRect(px, py, w, h, 5);
  ctx.fill();
  ctx.fillStyle = fg;
  ctx.textBaseline = "middle";
  ctx.textAlign = "left";
  ctx.fillText(t, px + 5, py + h / 2 + 0.5);
}

const fmt = (n: number) => String(Math.round(n * 10) / 10);

/** A bézier sub-path in screen px. */
function trace(ctx: CanvasRenderingContext2D, p: SubPath, sx: (x: number) => number, sy: (y: number) => number) {
  const pts = p.points;
  if (!pts.length) return;
  ctx.moveTo(sx(pts[0].x), sy(pts[0].y));
  const seg = (a: SubPath["points"][number], b: SubPath["points"][number]) => {
    if (a.out || b.in) ctx.bezierCurveTo(sx(a.x + (a.out?.[0] ?? 0)), sy(a.y + (a.out?.[1] ?? 0)), sx(b.x + (b.in?.[0] ?? 0)), sy(b.y + (b.in?.[1] ?? 0)), sx(b.x), sy(b.y));
    else ctx.lineTo(sx(b.x), sy(b.y));
  };
  for (let i = 1; i < pts.length; i++) seg(pts[i - 1], pts[i]);
  if (p.closed && pts.length > 1) {
    seg(pts[pts.length - 1], pts[0]);
    ctx.closePath();
  }
}

export function drawOverlay(ctx: CanvasRenderingContext2D, m: OverlayModel, cam: Camera, size: SceneSize, colors: Colors = themeColors()) {
  const { w, h, dpr } = size;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, w, h);
  const z = cam.zoom;
  const sx = (px: number) => (px - cam.x) * z;
  const sy = (py: number) => (py - cam.y) * z;
  const sbox = (b: Box) => ({ x: sx(b.x), y: sy(b.y), w: b.w * z, h: b.h * z });
  const cx = (v: number) => snapLine(v, dpr);
  const strokeQuad = (q: [number, number][]) => {
    ctx.beginPath();
    q.forEach(([px, py], i) => (i ? ctx.lineTo(sx(px), sy(py)) : ctx.moveTo(sx(px), sy(py))));
    ctx.closePath();
    ctx.stroke();
  };
  const strokeBox = (b: Box) => {
    const c = crispRect(sbox(b), dpr);
    ctx.strokeRect(c.x, c.y, c.w, c.h);
  };
  // Hover and selection outlines sit just outside the layer's edge, so they never cover its own edge or content.
  // The layer's edges are found on the device pixels the scene snapped them to (same camera, same rounding), and the
  // line drawn on the pixels just outside them, the same on all four sides.
  const strokeOuter = (b: Box) => {
    const o = sbox(b);
    const d = Math.max(1, Math.round(ctx.lineWidth * dpr));
    const L = Math.round(o.x * dpr);
    const T = Math.round(o.y * dpr);
    const R = Math.max(L + 1, Math.round((o.x + o.w) * dpr));
    const B = Math.max(T + 1, Math.round((o.y + o.h) * dpr));
    ctx.strokeRect((L - d / 2) / dpr, (T - d / 2) / dpr, (R - L + d) / dpr, (B - T + d) / dpr);
  };
  ctx.lineJoin = "miter";
  ctx.lineCap = "butt";
  ctx.setLineDash([]);

  // The pixel grid: one device-pixel hairline on every whole page unit, over the content, under everything else.
  if (m.pixelGrid > 0 && z >= 2) {
    ctx.save();
    ctx.globalAlpha = m.pixelGrid;
    ctx.strokeStyle = colors.dark ? "rgba(255,255,255,0.09)" : "rgba(0,0,0,0.09)";
    ctx.lineWidth = 1 / dpr;
    ctx.beginPath();
    for (let x = Math.ceil(cam.x); x <= cam.x + w / z; x++) {
      const at = (Math.round(sx(x) * dpr) + 0.5) / dpr;
      ctx.moveTo(at, 0);
      ctx.lineTo(at, h);
    }
    for (let y = Math.ceil(cam.y); y <= cam.y + h / z; y++) {
      const at = (Math.round(sy(y) * dpr) + 0.5) / dpr;
      ctx.moveTo(0, at);
      ctx.lineTo(w, at);
    }
    ctx.stroke();
    ctx.restore();
  }

  // Artboard names, again in the accent where selected or hovered (over a patch of the canvas colour).
  for (const l of m.highlightLabels) {
    const r = labelRect(l.it, cam, ctx);
    if (!r) continue;
    ctx.fillStyle = colors.canvas;
    ctx.fillRect(r.x - 2, r.y, r.w + 4, r.h);
    ctx.font = UI_FONT;
    ctx.textBaseline = "middle";
    ctx.textAlign = "left";
    ctx.fillStyle = colors.accent;
    ctx.fillText(r.text, r.x, r.y + r.h / 2);
  }

  // Slices: dashed outline and name, only ever here.
  for (const s of m.slices) {
    const b = sbox(s.box);
    if (b.x > w || b.y > h || b.x + b.w < 0 || b.y + b.h < 0) continue;
    ctx.globalAlpha = s.selected ? 1 : 0.65;
    ctx.strokeStyle = colors.accent;
    ctx.fillStyle = colors.accent;
    ctx.lineWidth = 1;
    ctx.setLineDash([4, 3]);
    strokeBox(s.box);
    ctx.setLineDash([]);
    ctx.globalAlpha = (s.selected ? 0.1 : 0.05);
    ctx.fillRect(b.x, b.y, b.w, b.h);
    ctx.globalAlpha = s.selected ? 1 : 0.8;
    ctx.font = UI_FONT;
    ctx.textBaseline = "alphabetic";
    ctx.textAlign = "left";
    ctx.fillText(s.name, Math.round(b.x), Math.round(b.y) - 5);
    ctx.globalAlpha = 1;
  }

  // Hover: a thin outline.
  if (m.hover) {
    ctx.strokeStyle = colors.accent;
    ctx.globalAlpha = 1;
    ctx.lineWidth = 1;
    if (m.hoverQuad) strokeQuad(m.hoverQuad);
    else strokeOuter(m.hover);
    ctx.globalAlpha = 1;
  }

  // Agent outlines.
  for (const t of m.touches) {
    const col = colors.presence[t.tint % 3];
    ctx.globalAlpha = t.alpha;
    // The label sits on the top-right corner: frame names already own the top-left.
    let top: { x: number; y: number; w: number } | null = null;
    for (const b of t.boxes) {
      const s = sbox(b);
      ctx.fillStyle = col;
      ctx.globalAlpha = t.alpha * 0.08;
      ctx.fillRect(s.x, s.y, s.w, s.h);
      ctx.globalAlpha = t.alpha;
      ctx.strokeStyle = col;
      ctx.lineWidth = 1.5;
      ctx.strokeRect(s.x + 0.75, s.y + 0.75, Math.max(0, s.w - 1.5), Math.max(0, s.h - 1.5));
      if (!top || s.y < top.y || (s.y === top.y && s.x + s.w > top.x)) top = { x: s.x + s.w, y: s.y, w: s.w };
    }
    // A solid chip in the agent's colour (it fades only in the outline's last half), never wider than its box.
    ctx.globalAlpha = Math.min(1, t.alpha * 2);
    if (top) pill(ctx, t.label, Math.min(w - 2, top.x), Math.max(10, top.y - 11), col, "#FFFFFF", "right", Math.max(48, Math.min(240, top.w)), 600);
    ctx.globalAlpha = 1;
  }

  // Selection.
  if (m.selection.length) {
    ctx.strokeStyle = colors.accent;
    ctx.lineWidth = 1;
    m.selection.forEach((b, i) => {
      ctx.globalAlpha = m.selection.length > 1 ? 0.55 : 1;
      const q = m.selQuads[i];
      if (q) strokeQuad(q);
      else strokeOuter(b);
    });
    ctx.globalAlpha = 1;
  }
  if (m.union) {
    const u = sbox(m.union);
    if (m.selection.length > 1 && !m.orient) {
      ctx.strokeStyle = colors.accent;
      ctx.lineWidth = 1;
      strokeBox(m.union);
    }
    if (m.handles) {
      let pts: [number, number][] = [
        [u.x, u.y], [u.x + u.w / 2, u.y], [u.x + u.w, u.y], [u.x + u.w, u.y + u.h / 2],
        [u.x + u.w, u.y + u.h], [u.x + u.w / 2, u.y + u.h], [u.x, u.y + u.h], [u.x, u.y + u.h / 2],
      ];
      let uw = u.w;
      let uh = u.h;
      if (!m.orient) {
        // Centred on the outline's own pixels (strokeOuter), so the corners sit exactly on it.
        const x0 = (Math.round(u.x * dpr) - 0.5) / dpr;
        const y0 = (Math.round(u.y * dpr) - 0.5) / dpr;
        const x1 = (Math.round((u.x + u.w) * dpr) + 0.5) / dpr;
        const y1 = (Math.round((u.y + u.h) * dpr) + 0.5) / dpr;
        pts = [[x0, y0], [(x0 + x1) / 2, y0], [x1, y0], [x1, (y0 + y1) / 2], [x1, y1], [(x0 + x1) / 2, y1], [x0, y1], [x0, (y0 + y1) / 2]];
      }
      if (m.orient) {
        // A turned node: handles on its own corners and sides (same order), sizes in its own axes.
        const [a, b, c, d] = m.orient.map(([px, py]) => [sx(px), sy(py)] as [number, number]);
        const mid = (p: [number, number], q: [number, number]): [number, number] => [(p[0] + q[0]) / 2, (p[1] + q[1]) / 2];
        pts = [a, mid(a, b), b, mid(b, c), c, mid(c, d), d, mid(d, a)];
        uw = Math.hypot(b[0] - a[0], b[1] - a[1]);
        uh = Math.hypot(d[0] - a[0], d[1] - a[1]);
      }
      ctx.lineWidth = 1;
      for (let i = 0; i < pts.length; i++) {
        const [hx, hy] = pts[i];
        // As in Figma the sides have no handles (the whole edge resizes, the cursor shows it), except on a small box
        // whose edges are hard to find; never so small that they would sit on the corners.
        const side = i === 1 || i === 5 ? uw : uh;
        if (i % 2 === 1 && (side >= SIDE_HANDLES_UNDER || side < HANDLE_SIZE * 3)) continue;
        handle(ctx, hx, hy, dpr, colors);
      }
    }
    if (m.sizeLabel) pill(ctx, m.sizeText ?? `${fmt(m.union.w)} × ${fmt(m.union.h)}`, u.x + u.w / 2, u.y + u.h + (m.handles ? 17 : 14), colors.pill, colors.pillText);
  }

  // Alt-drag copies.
  for (const g of m.ghosts) {
    const b = sbox(g);
    ctx.fillStyle = colors.accent;
    ctx.globalAlpha = 0.07;
    ctx.fillRect(b.x, b.y, b.w, b.h);
    ctx.globalAlpha = 0.9;
    ctx.strokeStyle = colors.accent;
    ctx.lineWidth = 1;
    ctx.setLineDash([4, 3]);
    strokeBox(g);
    ctx.setLineDash([]);
    ctx.globalAlpha = 1;
  }

  // Page guides (from the rulers), crisp, in the accent.
  for (const g of m.pageGuides) {
    ctx.strokeStyle = colors.accent;
    ctx.lineWidth = 1;
    ctx.globalAlpha = g.active ? 1 : 0.8;
    ctx.beginPath();
    if (g.axis === "x") {
      const x = cx(sx(g.at));
      ctx.moveTo(x, 0);
      ctx.lineTo(x, h);
    } else {
      const y = cx(sy(g.at));
      ctx.moveTo(0, y);
      ctx.lineTo(w, y);
    }
    ctx.stroke();
    ctx.globalAlpha = 1;
    if (g.active) pill(ctx, String(Math.round(g.at)), g.axis === "x" ? sx(g.at) + 24 : 40, g.axis === "x" ? 40 : sy(g.at) - 14, colors.accent, "#FFFFFF");
  }

  // Smart guides (snapping).
  if (m.guides.length) {
    ctx.strokeStyle = colors.guide;
    ctx.fillStyle = colors.guide;
    ctx.lineWidth = 1;
    for (const g of m.guides) {
      ctx.beginPath();
      if (g.kind === "line") {
        if (g.axis === "x") {
          const x = cx(sx(g.at));
          ctx.moveTo(x, sy(g.from));
          ctx.lineTo(x, sy(g.to));
        } else {
          const y = cx(sy(g.at));
          ctx.moveTo(sx(g.from), y);
          ctx.lineTo(sx(g.to), y);
        }
        ctx.stroke();
      } else if (g.axis === "x") {
        const y = cx(sy(g.at));
        const a = cx(sx(g.a));
        const b = cx(sx(g.b));
        ctx.moveTo(a, y);
        ctx.lineTo(b, y);
        ctx.moveTo(a, y - 4);
        ctx.lineTo(a, y + 5);
        ctx.moveTo(b, y - 4);
        ctx.lineTo(b, y + 5);
        ctx.stroke();
        if (b - a > 14) pill(ctx, fmt(g.value), (a + b) / 2, y - 12, colors.guide, "#FFFFFF");
      } else {
        const x = cx(sx(g.at));
        const a = cx(sy(g.a));
        const b = cx(sy(g.b));
        ctx.moveTo(x, a);
        ctx.lineTo(x, b);
        ctx.moveTo(x - 4, a);
        ctx.lineTo(x + 5, a);
        ctx.moveTo(x - 4, b);
        ctx.lineTo(x + 5, b);
        ctx.stroke();
        if (b - a > 14) pill(ctx, fmt(g.value), x + 18, (a + b) / 2, colors.guide, "#FFFFFF");
      }
    }
  }

  // Alt measurement: the two boxes and the distances between them, red.
  if (m.measure.length || m.measureBoxes.length) {
    ctx.strokeStyle = MEASURE;
    ctx.lineWidth = 1;
    for (const b of m.measureBoxes) strokeBox(b);
    for (const l of m.measure) {
      const horizontal = l.y1 === l.y2;
      ctx.beginPath();
      if (horizontal) {
        const y = cx(sy(l.y1));
        const a = cx(sx(l.x1));
        const b = cx(sx(l.x2));
        ctx.moveTo(a, y);
        ctx.lineTo(b, y);
        ctx.moveTo(a, y - 3);
        ctx.lineTo(a, y + 4);
        ctx.moveTo(b, y - 3);
        ctx.lineTo(b, y + 4);
        ctx.stroke();
        pill(ctx, fmt(l.label), (a + b) / 2, y - 12, MEASURE, "#FFFFFF");
      } else {
        const x = cx(sx(l.x1));
        const a = cx(sy(l.y1));
        const b = cx(sy(l.y2));
        ctx.moveTo(x, a);
        ctx.lineTo(x, b);
        ctx.moveTo(x - 3, a);
        ctx.lineTo(x + 4, a);
        ctx.moveTo(x - 3, b);
        ctx.lineTo(x + 4, b);
        ctx.stroke();
        pill(ctx, fmt(l.label), x + 22, (a + b) / 2, MEASURE, "#FFFFFF");
      }
    }
  }

  if (m.line) {
    ctx.strokeStyle = colors.accent;
    ctx.fillStyle = colors.accent;
    ctx.lineWidth = 2;
    ctx.lineCap = "round";
    ctx.beginPath();
    ctx.moveTo(sx(m.line.x1), sy(m.line.y1));
    ctx.lineTo(sx(m.line.x2), sy(m.line.y2));
    ctx.stroke();
    for (const [px, py] of [[m.line.x1, m.line.y1], [m.line.x2, m.line.y2]]) {
      ctx.beginPath();
      ctx.arc(sx(px), sy(py), 3, 0, Math.PI * 2);
      ctx.fill();
    }
    ctx.lineCap = "butt";
  }

  if (m.drawing) {
    const b = sbox(m.drawing);
    ctx.strokeStyle = colors.accent;
    ctx.fillStyle = colors.accent;
    ctx.globalAlpha = 0.06;
    ctx.fillRect(b.x, b.y, b.w, b.h);
    ctx.globalAlpha = 1;
    ctx.lineWidth = 1;
    strokeBox(m.drawing);
    pill(ctx, `${fmt(m.drawing.w)} × ${fmt(m.drawing.h)}`, b.x + b.w / 2, b.y + b.h + 16, colors.pill, colors.pillText);
  }

  // Pencil: the raw stroke as it is drawn.
  if (m.pencil && m.pencil.length > 1) {
    ctx.strokeStyle = colors.accent;
    ctx.lineWidth = 2;
    ctx.lineCap = "round";
    ctx.lineJoin = "round";
    ctx.beginPath();
    ctx.moveTo(sx(m.pencil[0][0]), sy(m.pencil[0][1]));
    for (const p of m.pencil) ctx.lineTo(sx(p[0]), sy(p[1]));
    ctx.stroke();
    ctx.lineCap = "butt";
    ctx.lineJoin = "miter";
  }

  // Pen: the path so far, the rubber band to the pointer, the points.
  if (m.pen) {
    ctx.strokeStyle = colors.accent;
    ctx.lineWidth = 1.5;
    ctx.lineJoin = "round";
    for (const p of m.pen.paths) {
      ctx.beginPath();
      trace(ctx, p, sx, sy);
      ctx.stroke();
      const last = p.points[p.points.length - 1];
      if (m.pen.pointer && last && !p.closed) {
        ctx.globalAlpha = 0.6;
        ctx.lineWidth = 1;
        ctx.beginPath();
        const [px, py] = m.pen.pointer;
        trace(ctx, { points: [last, { x: px, y: py }] }, sx, sy);
        ctx.stroke();
        ctx.globalAlpha = 1;
        ctx.lineWidth = 1.5;
      }
      p.points.forEach((pt, i) => {
        if (pt.out || pt.in) {
          ctx.lineWidth = 1;
          for (const v of [pt.in, pt.out]) {
            if (!v) continue;
            ctx.beginPath();
            ctx.moveTo(cx(sx(pt.x)), cx(sy(pt.y)));
            ctx.lineTo(cx(sx(pt.x + v[0])), cx(sy(pt.y + v[1])));
            ctx.stroke();
            dot(ctx, sx(pt.x + v[0]), sy(pt.y + v[1]), 3, dpr, colors);
          }
          ctx.lineWidth = 1.5;
        }
        const first = i === 0;
        square(ctx, sx(pt.x), sy(pt.y), first && m.pen!.closeHint ? 9 : 7, i === p.points.length - 1 || (first && m.pen!.closeHint), dpr, colors);
      });
    }
    ctx.lineJoin = "miter";
  }

  // Vector point editing.
  if (m.edit) {
    ctx.strokeStyle = colors.accent;
    ctx.lineWidth = 1;
    for (const p of m.edit.paths) {
      ctx.beginPath();
      trace(ctx, p, sx, sy);
      ctx.stroke();
    }
    m.edit.paths.forEach((p, sub) =>
      p.points.forEach((pt, i) => {
        const on = m.edit!.selected.has(`${sub}:${i}`);
        if (!on) return;
        ctx.lineWidth = 1;
        for (const v of [pt.in, pt.out]) {
          if (!v) continue;
          ctx.strokeStyle = colors.accent;
          ctx.beginPath();
          ctx.moveTo(cx(sx(pt.x)), cx(sy(pt.y)));
          ctx.lineTo(cx(sx(pt.x + v[0])), cx(sy(pt.y + v[1])));
          ctx.stroke();
          dot(ctx, sx(pt.x + v[0]), sy(pt.y + v[1]), 3.5, dpr, colors);
        }
      }));
    m.edit.paths.forEach((p, sub) => p.points.forEach((pt, i) => square(ctx, sx(pt.x), sy(pt.y), 7, m.edit!.selected.has(`${sub}:${i}`), dpr, colors)));
  }

  if (m.eyedrop) {
    const { x, y, color } = m.eyedrop;
    const cxp = Math.min(w - 40, Math.max(40, x + 34));
    const cyp = Math.min(h - 40, Math.max(40, y + 34));
    ctx.save();
    ctx.shadowColor = "rgba(0,0,0,0.3)";
    ctx.shadowBlur = 6 * dpr;
    ctx.fillStyle = color;
    ctx.beginPath();
    ctx.arc(cxp, cyp, 22, 0, Math.PI * 2);
    ctx.fill();
    ctx.restore();
    ctx.strokeStyle = "#FFFFFF";
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.arc(cxp, cyp, 22, 0, Math.PI * 2);
    ctx.stroke();
    pill(ctx, color.toUpperCase(), cxp, cyp + 34, colors.pill, colors.pillText);
  }

  if (m.marquee) {
    const b = sbox(m.marquee);
    ctx.fillStyle = colors.accent;
    ctx.globalAlpha = 0.08;
    ctx.fillRect(b.x, b.y, b.w, b.h);
    ctx.globalAlpha = 1;
    ctx.strokeStyle = colors.accent;
    ctx.lineWidth = 1;
    strokeBox(m.marquee);
  }

  // Pins.
  for (const p of m.pins) {
    const px = sx(p.x);
    const py = sy(p.y);
    if (px < -20 || py < -20 || px > w + 20 || py > h + 20) continue;
    const active = p.n === m.pinActive;
    const r = active ? 11 : 10;
    ctx.fillStyle = colors.accent;
    ctx.strokeStyle = "#FFFFFF";
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.arc(px, py, r, 0, Math.PI * 2);
    ctx.fill();
    ctx.stroke();
    ctx.fillStyle = "#FFFFFF";
    ctx.font = `600 11px system-ui, -apple-system, sans-serif`;
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.fillText(String(p.n), px, py + 0.5);
    ctx.textAlign = "left";
  }
}

/** A resize handle as in Figma: a white square with square corners and a crisp 1px accent border, no shadow. */
function handle(ctx: CanvasRenderingContext2D, x: number, y: number, dpr: number, colors: Colors) {
  const half = HANDLE_SIZE / 2;
  const r = crispRect({ x: x - half, y: y - half, w: HANDLE_SIZE - 1, h: HANDLE_SIZE - 1 }, dpr);
  ctx.fillStyle = colors.handle;
  ctx.fillRect(r.x, r.y, r.w, r.h);
  ctx.strokeStyle = colors.accent;
  ctx.lineWidth = 1;
  ctx.strokeRect(r.x, r.y, r.w, r.h);
}

/** A path point: a small square, filled when selected. */
function square(ctx: CanvasRenderingContext2D, x: number, y: number, s: number, filled: boolean, dpr: number, colors: Colors) {
  const r = crispRect({ x: x - s / 2, y: y - s / 2, w: s, h: s }, dpr);
  ctx.lineWidth = 1;
  ctx.fillStyle = filled ? colors.accent : "#FFFFFF";
  ctx.strokeStyle = filled ? "#FFFFFF" : colors.accent;
  ctx.fillRect(r.x, r.y, r.w, r.h);
  ctx.strokeRect(r.x, r.y, r.w, r.h);
  if (filled) {
    ctx.strokeStyle = colors.accent;
    ctx.strokeRect(r.x - 1, r.y - 1, r.w + 2, r.h + 2);
  }
}

/** A handle end: a small circle, white with an accent border. */
function dot(ctx: CanvasRenderingContext2D, x: number, y: number, r: number, dpr: number, colors: Colors) {
  ctx.lineWidth = 1;
  ctx.fillStyle = "#FFFFFF";
  ctx.strokeStyle = colors.accent;
  ctx.beginPath();
  ctx.arc(snapLine(x, dpr), snapLine(y, dpr), r, 0, Math.PI * 2);
  ctx.fill();
  ctx.stroke();
}
