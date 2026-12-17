import type { Box } from "./geometry.ts";
import type { PathPt, SubPath } from "./types.ts";

type Vec = [number, number];
type Cubic = [Vec, Vec, Vec, Vec];
type Handle = "in" | "out";
export interface PointRef { sub: number; i: number }

const vec = ({ x, y }: PathPt): Vec => [x, y];
const point = ([x, y]: Vec): PathPt => ({ x, y });
const add = (a: Vec, b: Vec): Vec => [a[0] + b[0], a[1] + b[1]];
const sub = (a: Vec, b: Vec): Vec => [a[0] - b[0], a[1] - b[1]];
const scale = (a: Vec, s: number): Vec => [a[0] * s, a[1] * s];
const dot = (a: Vec, b: Vec) => a[0] * b[0] + a[1] * b[1];
const length = (a: Vec) => Math.hypot(...a);
const unit = (a: Vec) => scale(a, 1 / (length(a) || 1));
const lerp = (a: Vec, b: Vec, t: number) => add(a, scale(sub(b, a), t));

function controls(a: PathPt, b: PathPt): Cubic {
  return [vec(a), add(vec(a), a.out ?? [0, 0]), add(vec(b), b.in ?? [0, 0]), vec(b)];
}

function casteljau([a, b, c, d]: Cubic, t: number) {
  const ab = lerp(a, b, t), bc = lerp(b, c, t), cd = lerp(c, d, t);
  const left = lerp(ab, bc, t), right = lerp(bc, cd, t);
  return { ab, cd, left, right, at: lerp(left, right, t) };
}

export function segPoint(a: PathPt, b: PathPt, t: number): PathPt {
  return point(a.out || b.in ? casteljau(controls(a, b), t).at : lerp(vec(a), vec(b), t));
}

export function splitSegment(a: PathPt, b: PathPt, t: number) {
  if (!a.out && !b.in) return { a, b, point: segPoint(a, b, t) };
  const { ab, cd, left, right, at } = casteljau(controls(a, b), t);
  return {
    a: { ...a, out: sub(ab, vec(a)) },
    b: { ...b, in: sub(cd, vec(b)) },
    point: { ...point(at), in: sub(left, at), out: sub(right, at) },
  };
}

function* segments(paths: readonly SubPath[]) {
  for (const [sub, { points, closed }] of paths.entries()) {
    if (points.length < 2) continue;
    for (let seg = 0; seg < points.length - (closed ? 0 : 1); seg++) {
      yield { sub, seg, a: points[seg], b: points[(seg + 1) % points.length] };
    }
  }
}

const clamp = (t: number) => Math.max(0, Math.min(1, t));
function project(p: Vec, a: Vec, b: Vec) {
  const d = sub(b, a);
  return clamp(dot(sub(p, a), d) / (dot(d, d) || 1));
}

export interface PathHit { sub: number; seg: number; t: number; x: number; y: number; dist: number }

export function nearestOnPath(paths: readonly SubPath[], x: number, y: number): PathHit | null {
  let best: PathHit | null = null;
  for (const { sub, seg, a, b } of segments(paths)) {
    const distance = (t: number) => {
      const p = segPoint(a, b, t);
      return Math.hypot(p.x - x, p.y - y);
    };
    const consider = (t: number) => {
      const dist = distance(t);
      if (!best || dist < best.dist) best = { sub, seg, t, ...segPoint(a, b, t), dist };
    };
    if (!a.out && !b.in) {
      consider(project([x, y], vec(a), vec(b)));
      continue;
    }
    const steps = 32;
    const samples = Array.from({ length: steps + 1 }, (_, i) => distance(i / steps));
    consider(0);
    consider(1);
    for (let i = 0; i <= steps; i++) {
      if (samples[i] > (samples[i - 1] ?? Infinity) || samples[i] > (samples[i + 1] ?? Infinity)) continue;
      let lo = Math.max(0, i - 1) / steps, hi = Math.min(steps, i + 1) / steps;
      for (let iteration = 0; iteration < 28; iteration++) {
        const l = (2 * lo + hi) / 3, r = (lo + 2 * hi) / 3;
        if (distance(l) < distance(r)) hi = r;
        else lo = l;
      }
      consider((lo + hi) / 2);
    }
  }
  return best;
}

function hit<T extends PointRef>(paths: readonly SubPath[], x: number, y: number, radius: number,
  candidates: (p: PathPt, ref: PointRef) => { at: Vec; ref: T }[]): T | null {
  let best: T | null = null;
  for (const [sub, path] of paths.entries()) {
    for (const [i, p] of path.points.entries()) {
      for (const { at, ref } of candidates(p, { sub, i })) {
        const dist = Math.hypot(at[0] - x, at[1] - y);
        if (dist <= radius && (!best || dist < radius)) {
          best = ref;
          radius = dist;
        }
      }
    }
  }
  return best;
}

export function hitPoint(paths: readonly SubPath[], x: number, y: number, radius: number) {
  return hit(paths, x, y, radius, (p, ref) => [{ at: vec(p), ref }]);
}

export function hitHandle(paths: readonly SubPath[], x: number, y: number, radius: number) {
  return hit(paths, x, y, radius, (p, ref) => (["in", "out"] as const).flatMap((which) => {
    const offset = p[which];
    return offset ? [{ at: add(vec(p), offset), ref: { ...ref, which } }] : [];
  }));
}

function editPath(paths: readonly SubPath[], sub: number, edit: (path: SubPath) => SubPath): SubPath[] {
  return paths.map((path, index) => index === sub ? edit(path) : path);
}

export function insertPoint(paths: readonly SubPath[], sub: number, seg: number, t: number) {
  return editPath(paths, sub, (path) => {
    const points = [...path.points];
    if (!Number.isInteger(seg) || seg < 0 || points.length < 2 ||
        seg >= points.length - (path.closed ? 0 : 1) || !(t > 0 && t < 1)) return path;
    const next = (seg + 1) % points.length;
    const split = splitSegment(points[seg], points[next], t);
    points[seg] = split.a;
    points[next] = split.b;
    points.splice(seg + 1, 0, split.point);
    return { ...path, points };
  });
}

function selection(sel: readonly PointRef[]) {
  const keys = new Set(sel.map(({ sub, i }) => `${sub}:${i}`));
  return (sub: number, i: number) => keys.has(`${sub}:${i}`);
}

export function deletePoints(paths: readonly SubPath[], sel: readonly PointRef[]) {
  const selected = selection(sel);
  return paths.flatMap((path, sub) => {
    const points = path.points.filter((_, i) => !selected(sub, i));
    if (points.length < 2) return [];
    return [{ ...path, points, ...(path.closed && points.length === 2 ? { closed: false } : {}) }];
  });
}

export function movePoints(paths: readonly SubPath[], sel: readonly PointRef[], dx: number, dy: number) {
  const selected = selection(sel);
  return paths.map((path, sub) => ({
    ...path,
    points: path.points.map((p, i) => selected(sub, i) ? { ...p, x: p.x + dx, y: p.y + dy } : p),
  }));
}

/** Handle destinations are in path coordinates. */
export function moveHandle(paths: readonly SubPath[], sub: number, i: number, which: Handle,
  x: number, y: number, mode: "mirror" | "angle" | "free") {
  return editPath(paths, sub, (path) => ({
    ...path,
    points: path.points.map((p, index) => {
      if (index !== i) return p;
      const offset: Vec = [x - p.x, y - p.y];
      const opposite = which === "in" ? "out" : "in";
      const next = { ...p, [which]: offset };
      if (mode === "mirror") next[opposite] = scale(offset, -1);
      if (mode === "angle" && p[opposite] && length(offset)) {
        next[opposite] = scale(offset, -length(p[opposite]) / length(offset));
      }
      return next;
    }),
  }));
}

export function toggleSmooth(paths: readonly SubPath[], pathIndex: number, i: number) {
  return editPath(paths, pathIndex, (path) => {
    const { points, closed } = path;
    return { ...path, points: points.map((p, index) => {
      if (index !== i) return p;
      if (p.in || p.out) return point(vec(p));
      const prev = points[i - 1] ?? (closed ? points[points.length - 1] : undefined);
      const next = points[i + 1] ?? (closed ? points[0] : undefined);
      const before = prev ? vec(prev) : vec(p);
      const after = next ? vec(next) : vec(p);
      const size = Math.min(prev ? length(sub(vec(p), before)) : Infinity,
        next ? length(sub(vec(p), after)) : Infinity) / 3;
      const direction = sub(after, before);
      if (!Number.isFinite(size) || !size || !length(direction)) return p;
      const out = scale(unit(direction), size);
      return { ...p, ...(prev ? { in: scale(out, -1) } : {}), ...(next ? { out } : {}) };
    }) };
  });
}

export function closePath(paths: readonly SubPath[], sub = 0) {
  return editPath(paths, sub, (path) => path.points.length >= 3 ? { ...path, closed: true } : path);
}

export function reverse(paths: readonly SubPath[], sub?: number): SubPath[] {
  return paths.map((path, index) => {
    if (sub !== undefined && sub !== index) return path;
    return { ...path, points: [...path.points].reverse().map((p) => ({
      x: p.x, y: p.y, ...(p.out ? { in: p.out } : {}), ...(p.in ? { out: p.in } : {}),
    })) };
  });
}

function extrema(p0: number, p1: number, p2: number, p3: number): number[] {
  const d0 = p1 - p0, d1 = p2 - p1, d2 = p3 - p2;
  const a = d0 - 2 * d1 + d2, b = 2 * (d1 - d0), c = d0;
  if (a === 0) return b === 0 ? [] : [-c / b];
  const discriminant = b * b - 4 * a * c;
  if (discriminant < 0) return [];
  const q = -(b + (b < 0 ? -1 : 1) * Math.sqrt(discriminant)) / 2;
  return q === 0 ? [0] : [q / a, c / q];
}

export function bounds(paths: readonly SubPath[]): Box {
  let x = Infinity, y = Infinity, right = -Infinity, bottom = -Infinity;
  const include = (p: PathPt) => {
    x = Math.min(x, p.x);
    y = Math.min(y, p.y);
    right = Math.max(right, p.x);
    bottom = Math.max(bottom, p.y);
  };
  for (const path of paths) for (const p of path.points) include(p);
  for (const { a, b } of segments(paths)) {
    if (!a.out && !b.in) continue;
    const [p0, p1, p2, p3] = controls(a, b);
    for (const axis of [0, 1] as const) {
      for (const t of extrema(p0[axis], p1[axis], p2[axis], p3[axis])) {
        if (t > 0 && t < 1) include(segPoint(a, b, t));
      }
    }
  }
  return x === Infinity ? { x: 0, y: 0, w: 0, h: 0 } : { x, y, w: right - x, h: bottom - y };
}

export function normalize(paths: readonly SubPath[]) {
  const { x: dx, y: dy, w, h } = bounds(paths);
  return { paths: paths.map((path) => ({
    ...path, points: path.points.map((p) => ({ ...p, x: p.x - dx, y: p.y - dy })),
  })), dx, dy, w, h };
}

export interface PenState extends SubPath { dragging?: boolean }

export function penDown(state: PenState, x: number, y: number, tol = 6): PenState {
  if (state.closed || state.dragging) return state;
  const first = state.points[0];
  if (state.points.length >= 3 && Math.hypot(x - first.x, y - first.y) <= tol) {
    return { ...state, closed: true, dragging: false };
  }
  return { ...state, points: [...state.points, { x, y }], dragging: true };
}

export function penDrag(state: PenState, x: number, y: number): PenState {
  if (!state.dragging || state.closed || !state.points.length) return state;
  const p = state.points[state.points.length - 1];
  const out: Vec = [x - p.x, y - p.y];
  const last = length(out) ? { ...point(vec(p)), in: scale(out, -1), out } : point(vec(p));
  return { ...state, points: [...state.points.slice(0, -1), last] };
}

export function penUp(state: PenState): PenState {
  return state.dragging ? { ...state, dragging: false } : state;
}

export function penFinish({ points, closed }: PenState): SubPath | null {
  return points.length >= 2 ? { points, closed: !!closed } : null;
}

function simplify(points: Vec[], error: number): Vec[] {
  const keep = new Set([0, points.length - 1]);
  const pending: [number, number][] = [[0, points.length - 1]];
  while (pending.length) {
    const [first, last] = pending.pop()!;
    const a = points[first], b = points[last];
    let farthest = error, split = first;
    for (let i = first + 1; i < last; i++) {
      const p = points[i];
      const distance = length(sub(p, lerp(a, b, project(p, a, b))));
      if (distance > farthest) {
        farthest = distance;
        split = i;
      }
    }
    if (split !== first) {
      keep.add(split);
      pending.push([first, split], [split, last]);
    }
  }
  return points.filter((_, i) => keep.has(i));
}

/** Solve the least-squares system for the two control distances along the end tangents. */
function generate(points: Vec[], first: number, last: number, ts: number[], left: Vec, right: Vec): Cubic {
  const a = points[first], b = points[last];
  let c00 = 0, c01 = 0, c11 = 0, x0 = 0, x1 = 0;
  for (const [i, t] of ts.entries()) {
    const u = 1 - t;
    const b1 = 3 * u * u * t, b2 = 3 * u * t * t;
    const l = scale(left, b1), r = scale(right, b2);
    const residual = sub(points[first + i], add(scale(a, u ** 3 + b1), scale(b, b2 + t ** 3)));
    c00 += dot(l, l);
    c01 += dot(l, r);
    c11 += dot(r, r);
    x0 += dot(l, residual);
    x1 += dot(r, residual);
  }
  const det = c00 * c11 - c01 * c01;
  const chord = length(sub(b, a));
  let alpha = chord / 3, beta = alpha;
  if (det > Number.EPSILON * c00 * c11) {
    const l = (x0 * c11 - x1 * c01) / det;
    const r = (c00 * x1 - c01 * x0) / det;
    if (l > chord * 1e-6 && r > chord * 1e-6) {
      alpha = l;
      beta = r;
    }
  }
  return [a, add(a, scale(left, alpha)), add(b, scale(right, beta)), b];
}

function refine(cubic: Cubic, p: Vec, t: number): number {
  const [a, b, c, d] = cubic;
  const ab = scale(sub(b, a), 3), bc = scale(sub(c, b), 3), cd = scale(sub(d, c), 3);
  const velocity = lerp(lerp(ab, bc, t), lerp(bc, cd, t), t);
  const acceleration = scale(lerp(sub(bc, ab), sub(cd, bc), t), 2);
  const delta = sub(casteljau(cubic, t).at, p);
  const denominator = dot(velocity, velocity) + dot(delta, acceleration);
  return denominator ? clamp(t - dot(delta, velocity) / denominator) : t;
}

/** Schneider's cubic fitting with chord-length parameters and Newton refinement. */
export function fitCurve(input: readonly Vec[], error: number): PathPt[] {
  const tolerance = Number.isFinite(error) ? Math.max(0, error) : 0;
  const distinct = input.filter((p, i) => i === 0 || length(sub(p, input[i - 1])) > 0);
  if (distinct.length < 2) return distinct.map(point);
  const points = simplify(distinct, tolerance / 4);
  const result = [point(points[0])];
  const end = points.length - 1;
  // Keep the seam tangent continuous when the stroke returns to its start.
  const closed = length(sub(points[0], points[end])) === 0;
  const seam = unit(sub(points[1], points[end - 1]));
  const left = closed && length(seam) ? seam : unit(sub(points[1], points[0]));
  const right = closed && length(seam) ? scale(seam, -1) : unit(sub(points[end - 1], points[end]));
  const pending = [{ first: 0, last: end, left, right }];
  const budget = tolerance * 0.75;

  while (pending.length) {
    const { first, last, left, right } = pending.pop()!;
    let ts = [0];
    for (let i = first + 1; i <= last; i++) {
      ts.push(ts[ts.length - 1] + length(sub(points[i], points[i - 1])));
    }
    const total = ts[ts.length - 1];
    ts = ts.map((t) => t / total);
    let split = first + 1;
    for (let iteration = 0; ; iteration++) {
      const cubic = generate(points, first, last, ts, left, right);
      let max = 0;
      for (let i = first + 1; i < last; i++) {
        const distance = length(sub(casteljau(cubic, ts[i - first]).at, points[i]));
        if (distance >= max) {
          max = distance;
          split = i;
        }
      }
      if (max <= budget || last - first === 1) {
        const [a, b, c, d] = cubic;
        result[result.length - 1].out = sub(b, a);
        result.push({ ...point(d), in: sub(c, d) });
        break;
      }
      const refined = ts.map((t, i) => i === 0 || i === ts.length - 1 ? t : refine(cubic, points[first + i], t));
      if (iteration === 7 || max > budget * 4 || refined.some((t, i) => i > 0 && t <= refined[i - 1])) {
        const tangent = unit(sub(points[split - 1], points[split + 1]));
        const incoming = length(tangent) ? tangent : unit(sub(points[split - 1], points[split]));
        const outgoing = length(tangent) ? scale(tangent, -1) : unit(sub(points[split + 1], points[split]));
        pending.push({ first: split, last, left: outgoing, right }, { first, last: split, left, right: incoming });
        break;
      }
      ts = refined;
    }
  }
  return result;
}
