// APP_SPEC "Agent presence": the light on the edge of a device's screen while an agent works with it. The chat wall's
// drifting field and its colours (lib/wallRules.ts), so the two belong together: the light swells into the screen
// here and thins out there, never the same width all round. Pure; components/EdgeGlow.tsx draws it.

import { field, PALETTE } from "./wallRules.ts";

/** One drawn pixel per this many px of screen: the light is soft, the browser smooths it up. */
export const GLOW_CELL = 4;
/** How far in the light reaches, px on a 330 px wide screen: where it is thinnest, and where it swells most. */
const THIN = 10;
const DEEP = 74;
const STRONGEST = 0.62;

/** The palette in an order whose neighbours blend cleanly. */
const RGB = [0, 4, 3, 1, 2].map((i) => [1, 3, 5].map((k) => parseInt(PALETTE[i].slice(k, k + 2), 16)));

/** Distance in from the edge of a rounded `w` x `h` box; negative outside it. */
export function inside(x: number, y: number, w: number, h: number, r: number): number {
  const qx = Math.abs(x - w / 2) - w / 2 + r;
  const qy = Math.abs(y - h / 2) - h / 2 + r;
  return r - Math.hypot(Math.max(qx, 0), Math.max(qy, 0)) - Math.min(Math.max(qx, qy), 0);
}

const smooth = (v: number) => {
  const c = Math.min(1, Math.max(0, v));
  return c * c * (3 - 2 * c);
};

/** 0..1: how far the light has swelled at a point, at `t` seconds. */
export const swell = (x: number, y: number, t: number) => smooth((field(x + 90, y - 40, t * 5, 150) + 1.7) / 3.4);

/** Paints the light at `t` seconds into `out` (RGBA, `cols` x `rows`) for a `w` x `h` px screen with corners `r`; `reach`
 *  scales how far in it comes. */
export function paintGlow(out: Uint8ClampedArray, cols: number, rows: number, w: number, h: number, r: number, t: number, reach = 1) {
  const k = Math.min(1.5, Math.max(0.7, Math.min(w, h) / 330)) * reach;
  for (let j = 0, o = 0; j < rows; j++) {
    for (let i = 0; i < cols; i++, o += 4) {
      const x = ((i + 0.5) / cols) * w;
      const y = ((j + 0.5) / rows) * h;
      // Past the rounded corner it goes on as at the edge: the screen's own clip cuts it, with no pale rim.
      const d = Math.max(0, inside(x, y, w, h, r));
      if (d > DEEP * k) {
        out[o + 3] = 0;
        continue;
      }
      const s = swell(x, y, t);
      const a = Math.max(0, 1 - d / ((THIN + (DEEP - THIN) * s) * k));
      const c = (((field(x, y, t * 2.5 + 40, 210) * 0.8 + t * 0.08) % RGB.length) + RGB.length) % RGB.length;
      const n = Math.floor(c) % RGB.length;
      const f = smooth(c - Math.floor(c));
      const A = RGB[n];
      const B = RGB[(n + 1) % RGB.length];
      out[o] = A[0] + (B[0] - A[0]) * f;
      out[o + 1] = A[1] + (B[1] - A[1]) * f;
      out[o + 2] = A[2] + (B[2] - A[2]) * f;
      out[o + 3] = 255 * STRONGEST * (0.45 + 0.55 * s) * a * a;
    }
  }
}
