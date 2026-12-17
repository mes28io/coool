// The canvas's rulers (⇧R): a 24 px strip along the top and the left, ticks in page units at the current zoom, the
// selection's extent highlighted, the page's guides marked. Dragging out of a ruler makes a guide: the canvas owns the
// guide drag (it draws the line and commits the page's `guides`), the rulers only report the pointer.

import { useEffect, useRef } from "react";
import { snapLine } from "../../lib/design/canvasTools";
import type { Camera } from "../../lib/design/panelRules";
import { rulerTicks } from "../../lib/design/measure";
import { themeColors } from "../../lib/design/render";
import type { Guide } from "../../lib/design/types";

export const RULER = 24;

export type GuidePhase = "start" | "move" | "end";

interface Props {
  cam: Camera;
  size: { w: number; h: number };
  /** The selection's extent on each ruler, in screen px along it (null: nothing selected). */
  band: { x: [number, number] | null; y: [number, number] | null };
  guides: Guide[];
  theme: string;
  /** A drag out of a ruler: `axis` "y" is a horizontal guide (from the top ruler), "x" a vertical one (from the left). */
  onGuide: (phase: GuidePhase, axis: "x" | "y", clientX: number, clientY: number) => void;
}

const FONT = `500 9.5px system-ui, -apple-system, "Helvetica Neue", sans-serif`;

export function Rulers({ cam, size, band, guides, theme, onGuide }: Props) {
  const top = useRef<HTMLCanvasElement>(null);
  const left = useRef<HTMLCanvasElement>(null);

  useEffect(() => {
    const colors = themeColors();
    const dpr = window.devicePixelRatio || 1;
    for (const axis of ["x", "y"] as const) {
      const c = axis === "x" ? top.current : left.current;
      if (!c) continue;
      const len = Math.max(0, (axis === "x" ? size.w : size.h) - RULER);
      c.width = Math.round((axis === "x" ? len : RULER) * dpr);
      c.height = Math.round((axis === "x" ? RULER : len) * dpr);
      const ctx = c.getContext("2d")!;
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, c.width, c.height);
      // `along`: screen px along the ruler from its start (after the corner).
      const origin = axis === "x" ? cam.x : cam.y;
      const toAlong = (page: number) => (page - origin) * cam.zoom - RULER;
      const start = origin + RULER / cam.zoom;
      const end = origin + (len + RULER) / cam.zoom;
      const line = (a: number, b: number, c0: number, c1: number) => {
        // `a` along, from cross `c0` to `c1`
        const p = snapLine(a, dpr);
        ctx.moveTo(axis === "x" ? p : c0, axis === "x" ? c0 : p);
        ctx.lineTo(axis === "x" ? p : c1, axis === "x" ? c1 : p);
        void b;
      };
      // The selection's extent.
      const b = band[axis];
      if (b) {
        const a0 = Math.max(0, b[0] - RULER);
        const a1 = Math.min(len, b[1] - RULER);
        if (a1 >= a0) {
          ctx.fillStyle = colors.accent;
          ctx.globalAlpha = 0.16;
          if (axis === "x") ctx.fillRect(a0, 0, Math.max(1, a1 - a0), RULER);
          else ctx.fillRect(0, a0, RULER, Math.max(1, a1 - a0));
          ctx.globalAlpha = 1;
        }
      }
      ctx.strokeStyle = colors.label;
      ctx.fillStyle = colors.label;
      ctx.lineWidth = 1;
      ctx.font = FONT;
      ctx.textBaseline = "alphabetic";
      ctx.globalAlpha = 0.55;
      ctx.beginPath();
      const ticks = rulerTicks(start, end, cam.zoom);
      for (const t of ticks) {
        const a = toAlong(t.at);
        line(a, 0, RULER - (t.major ? 9 : 4), RULER);
      }
      ctx.stroke();
      ctx.globalAlpha = 0.9;
      for (const t of ticks) {
        if (!t.major || t.label === undefined) continue;
        const a = toAlong(t.at);
        if (axis === "x") ctx.fillText(t.label, a + 3, 10);
        else {
          ctx.save();
          ctx.translate(10, a - 3);
          ctx.rotate(-Math.PI / 2);
          ctx.fillText(t.label, 0, 0);
          ctx.restore();
        }
      }
      // The selection's end lines, in the accent.
      if (b) {
        ctx.globalAlpha = 1;
        ctx.strokeStyle = colors.accent;
        ctx.beginPath();
        for (const v of b) if (v - RULER >= 0 && v - RULER <= len) line(v - RULER, 0, 0, RULER);
        ctx.stroke();
      }
      // The page's guides.
      ctx.strokeStyle = colors.accent;
      ctx.globalAlpha = 1;
      ctx.beginPath();
      for (const g of guides) {
        if (g.axis !== axis) continue;
        const a = toAlong(g.at);
        if (a >= 0 && a <= len) line(a, 0, RULER - 6, RULER);
      }
      ctx.stroke();
      ctx.globalAlpha = 1;
    }
  }, [cam, size, band, guides, theme]);

  const drag = (axis: "x" | "y") => ({
    onPointerDown: (e: React.PointerEvent) => {
      if (e.button !== 0) return;
      e.preventDefault();
      e.currentTarget.setPointerCapture(e.pointerId);
      onGuide("start", axis, e.clientX, e.clientY);
    },
    onPointerMove: (e: React.PointerEvent) => {
      if (e.currentTarget.hasPointerCapture(e.pointerId)) onGuide("move", axis, e.clientX, e.clientY);
    },
    onPointerUp: (e: React.PointerEvent) => {
      if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
      e.currentTarget.releasePointerCapture(e.pointerId);
      onGuide("end", axis, e.clientX, e.clientY);
    },
    onPointerCancel: (e: React.PointerEvent) => {
      if (e.currentTarget.hasPointerCapture(e.pointerId)) onGuide("end", axis, -1e6, -1e6);
    },
  });

  return (
    <div className="pointer-events-none absolute inset-0 z-[4]" data-design-rulers>
      <div className="pointer-events-auto absolute left-0 top-0 border-b border-r border-hairline bg-panel" style={{ width: RULER, height: RULER }} />
      <div className="pointer-events-auto absolute top-0 border-b border-hairline bg-panel" style={{ left: RULER, right: 0, height: RULER, cursor: "ns-resize" }} title="Drag down to add a guide" {...drag("y")}>
        <canvas ref={top} className="block" style={{ width: Math.max(0, size.w - RULER), height: RULER }} />
      </div>
      <div className="pointer-events-auto absolute left-0 border-r border-hairline bg-panel" style={{ top: RULER, bottom: 0, width: RULER, cursor: "ew-resize" }} title="Drag right to add a guide" {...drag("x")}>
        <canvas ref={left} className="block" style={{ width: RULER, height: Math.max(0, size.h - RULER) }} />
      </div>
    </div>
  );
}
