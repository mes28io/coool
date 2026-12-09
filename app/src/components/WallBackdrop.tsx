// The live wall behind a chat: ribbons of small coloured cells that drift while the chat's agent works, very dim,
// with no labels, under the timeline. Rules in lib/wallRules.ts. It fades in when work starts and out when it ends,
// then stops drawing; nothing runs for an idle chat, a hidden window, reduced motion, or with the setting off.

import { useEffect, useRef } from "react";
import { useMotion } from "../lib/motion";
import { useWall } from "../lib/prefs";
import { CELL_H, layoutCells, PALETTE, step, type Cell } from "../lib/wallRules";

const FULL = 0.42; // the ribbons' half-width in field units while working
const FRAME_MS = 33; // about 30 frames a second is enough for a slow drift
const SPEED = 0.6;

export function WallBackdrop({ active }: { active: boolean }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const on = useWall();
  const reduce = useMotion().reduce;
  const want = active && on && !reduce;
  const wantRef = useRef(want);
  wantRef.current = want;
  // Wakes the loop when work starts (the effect below owns it).
  const wake = useRef<() => void>(() => {});
  useEffect(() => {
    if (want) wake.current();
  }, [want]);

  useEffect(() => {
    const el = canvas.current;
    const ctx = el?.getContext("2d");
    if (!el || !ctx) return;
    let cells: Cell[] = [];
    let w = 0;
    let h = 0;
    let width = 0; // eased toward FULL or 0
    let raf = 0;
    let prev = 0;
    // Field time: a different place in the pattern for each chat opened, and it only advances while drawing.
    let t = 40 + Math.random() * 500;

    const layout = () => {
      const r = el.getBoundingClientRect();
      if (r.width === w && r.height === h) return;
      const d = window.devicePixelRatio || 1;
      w = r.width;
      h = r.height;
      el.width = Math.round(w * d);
      el.height = Math.round(h * d);
      ctx.setTransform(d, 0, 0, d, 0, 0);
      const old = new Map(cells.map((c) => [c.id, c]));
      cells = layoutCells(w, h).map((c) => {
        const o = old.get(c.id);
        return o ? { ...c, a: o.a, on: o.on, col: o.col, next: o.next } : c;
      });
    };

    const draw = () => {
      ctx.clearRect(0, 0, w, h);
      const light = document.documentElement.dataset.theme === "light";
      const alpha = light ? 0.14 : 0.13;
      const k = Math.min(1, width / FULL);
      // The few faint cells that show the grid, in the text colour so they sit right in either theme.
      ctx.fillStyle = getComputedStyle(document.documentElement).getPropertyValue("--text").trim() || "#888";
      for (const c of cells) {
        if (!c.ghost || c.a > 0.98) continue;
        ctx.globalAlpha = 0.035 * k * (1 - c.a);
        ctx.beginPath();
        ctx.roundRect(c.x, c.y, c.w, CELL_H, 4);
        ctx.fill();
      }
      for (const c of cells) {
        if (c.a <= 0) continue;
        ctx.globalAlpha = alpha * c.a;
        ctx.fillStyle = PALETTE[c.col];
        ctx.beginPath();
        ctx.roundRect(c.x, c.y, c.w, CELL_H, 4);
        ctx.fill();
      }
      ctx.globalAlpha = 1;
    };

    const frame = (now: number) => {
      raf = 0;
      if (document.hidden) return; // `visibilitychange` wakes it again
      if (now - prev < FRAME_MS) return void (raf = requestAnimationFrame(frame));
      const dt = Math.min(0.1, prev ? (now - prev) / 1000 : 0.033);
      prev = now;
      layout();
      t += dt * SPEED;
      width += ((wantRef.current ? FULL : 0) - width) * Math.min(1, dt * 1.2);
      if (!wantRef.current && width < 0.02) width = 0;
      const visible = step(cells, t, dt, width);
      draw();
      if (wantRef.current || visible || width > 0) raf = requestAnimationFrame(frame);
      else prev = 0;
    };
    const start = () => {
      if (!raf && !document.hidden) raf = requestAnimationFrame(frame);
    };
    wake.current = start;
    if (wantRef.current) start();
    document.addEventListener("visibilitychange", start);
    return () => {
      wake.current = () => {};
      document.removeEventListener("visibilitychange", start);
      if (raf) cancelAnimationFrame(raf);
    };
  }, []);

  return <canvas ref={canvas} aria-hidden="true" className="pointer-events-none absolute inset-0 size-full" data-wall={want ? "on" : "off"} />;
}
