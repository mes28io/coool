// APP_SPEC "Agent presence": draws lib/edgeGlow.ts over a device's screen while an agent works with it. A small canvas
// stretched over the screen; it draws only while it shows. For who asked for less motion (Reduce motion On, or macOS's
// own setting) the light stands still; coool's Auto for a busy Mac doesn't stop it: agents at work is when it is busy.

import { useEffect, useRef, useState } from "react";
import { GLOW_CELL, paintGlow } from "../lib/edgeGlow";
import { useMotion } from "../lib/motion";

const FADE = 450;
/** Slow light: 30 pictures a second are plenty. */
const FRAME_MS = 33;

/** `quiet`: thinner and paler, for the design canvas, whose colours the light mustn't tint. */
export function EdgeGlow({ on, radius, quiet = false }: { on: boolean; radius: number; quiet?: boolean }) {
  const ref = useRef<HTMLCanvasElement>(null);
  const [drawing, setDrawing] = useState(on);
  if (on && !drawing) setDrawing(true);
  const m = useMotion();
  const still = m.reduce && (m.pref === "on" || m.reason === "macOS Reduce motion");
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
      // Its panel is there but covered (Design mode, Settings): nothing to draw.
      if (getComputedStyle(el).visibility === "hidden") return;
      const w = el.clientWidth;
      const h = el.clientHeight;
      if (!w || !h) return;
      const cols = Math.ceil(w / GLOW_CELL);
      const rows = Math.ceil(h / GLOW_CELL);
      const fresh = !img || el.width !== cols || el.height !== rows;
      if (still && !fresh) return;
      if (!img || fresh) {
        el.width = cols;
        el.height = rows;
        img = ctx.createImageData(cols, rows);
      }
      paintGlow(img.data, cols, rows, w, h, radius, still ? 0 : now / 1000, quiet ? 0.42 : 1);
      ctx.putImageData(img, 0, 0);
    };
    raf = requestAnimationFrame(draw);
    return () => cancelAnimationFrame(raf);
  }, [drawing, radius, quiet, still]);
  return <canvas ref={ref} className="pointer-events-none absolute inset-0 z-[3] size-full" style={{ opacity: on ? (quiet ? 0.6 : 1) : 0, transition: `opacity ${FADE}ms ease-out` }} data-presence-beam data-active={on ? "" : undefined} aria-hidden />;
}
