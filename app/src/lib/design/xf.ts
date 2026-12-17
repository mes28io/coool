// 2D affine matrices for rotation (canvas convention: x' = a x + c y + e, y' = b x + d y + f). Pure; used by the draw
// list, hit testing, the scene and the overlay.

export type Mat = readonly [number, number, number, number, number, number];
export const IDENT: Mat = [1, 0, 0, 1, 0, 0];

/** `a` after `b`: the matrix that applies `b` first, then `a`. */
export function mul(a: Mat, b: Mat): Mat {
  return [
    a[0] * b[0] + a[2] * b[1],
    a[1] * b[0] + a[3] * b[1],
    a[0] * b[2] + a[2] * b[3],
    a[1] * b[2] + a[3] * b[3],
    a[0] * b[4] + a[2] * b[5] + a[4],
    a[1] * b[4] + a[3] * b[5] + a[5],
  ];
}

export const translateMat = (x: number, y: number): Mat => [1, 0, 0, 1, x, y];

/** Rotation by `deg` (clockwise on a y-down screen) about (cx, cy). */
export function rotAbout(cx: number, cy: number, deg: number): Mat {
  const r = (deg * Math.PI) / 180;
  const c = Math.cos(r);
  const s = Math.sin(r);
  return [c, s, -s, c, cx - c * cx + s * cy, cy - s * cx - c * cy];
}

export function invert(m: Mat): Mat {
  const det = m[0] * m[3] - m[1] * m[2];
  if (!det) return IDENT;
  const a = m[3] / det;
  const b = -m[1] / det;
  const c = -m[2] / det;
  const d = m[0] / det;
  return [a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])];
}

export const apply = (m: Mat, x: number, y: number): [number, number] => [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];

export interface Rect4 { x: number; y: number; w: number; h: number }

/** The four corners of a box through `m` (top-left, top-right, bottom-right, bottom-left). */
export function quadOf(b: Rect4, m: Mat): [number, number][] {
  return [apply(m, b.x, b.y), apply(m, b.x + b.w, b.y), apply(m, b.x + b.w, b.y + b.h), apply(m, b.x, b.y + b.h)];
}

/** The axis-aligned box around a box seen through `m`. */
export function aabbThrough(b: Rect4, m: Mat | null | undefined): Rect4 {
  if (!m) return b;
  const q = quadOf(b, m);
  let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
  for (const [x, y] of q) {
    x0 = Math.min(x0, x);
    y0 = Math.min(y0, y);
    x1 = Math.max(x1, x);
    y1 = Math.max(y1, y);
  }
  return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
}

export const sameMat = (a: Mat | null | undefined, b: Mat | null | undefined) => a === b || (!!a && !!b && a.every((v, i) => v === b[i]));

const inverses = new WeakMap<Mat, Mat>();
/** The inverse of a matrix, remembered by object. */
export function inverseOf(m: Mat): Mat {
  let i = inverses.get(m);
  if (!i) inverses.set(m, (i = invert(m)));
  return i;
}
