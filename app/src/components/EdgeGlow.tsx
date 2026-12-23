// APP_SPEC "Agent presence": draws lib/edgeGlow.ts over a device's screen while an agent works with it. A small canvas
// stretched over the screen; it draws only while it shows.

import { useEffect, useRef, useState } from "react";
import { GLOW_CELL, paintGlow } from "../lib/edgeGlow";

const FADE = 450;
/** Slow light: 30 pictures a second are plenty. */
const FRAME_MS = 33;

export function EdgeGlow({ on, radius }: { on: boolean; radius: number }) {
  const ref = useRef<HTMLCanvasElement>(null);
  const [drawing, setDrawing] = useState(on);
  if (on && !drawing) setDrawing(true);
  useEffect(() => {
    if (on) return;
    const t = setTimeout(() => setDrawing(false), FADE);
    return () => clearTimeout(t);
  }, [on]);
  useEffect(() => {
    const el = ref.current;
    const ctx = el?.getContext("2d");
    if (!drawing || !el || !ctx) return;
    let raf = 0;
    let last = 0;
    let img: ImageData | null = null;
    const draw = (now: number) => {
      raf = requestAnimationFrame(draw);
      if (now - last < FRAME_MS - 4) return;
      last = now;
      const w = el.clientWidth;
      const h = el.clientHeight;
      if (!w || !h) return;
      const cols = Math.ceil(w / GLOW_CELL);
      const rows = Math.ceil(h / GLOW_CELL);
      if (!img || el.width !== cols || el.height !== rows) {
        el.width = cols;
        el.height = rows;
        img = ctx.createImageData(cols, rows);
      }
      paintGlow(img.data, cols, rows, w, h, radius, now / 1000);
      ctx.putImageData(img, 0, 0);
    };
    raf = requestAnimationFrame(draw);
    return () => cancelAnimationFrame(raf);
  }, [drawing, radius]);
  return <canvas ref={ref} className="pointer-events-none absolute inset-0 z-[3] size-full" style={{ opacity: on ? 1 : 0, transition: `opacity ${FADE}ms ease-out` }} data-presence-beam data-active={on ? "" : undefined} aria-hidden />;
}
