import type { Box } from "./geometry.ts";
import type { Grid } from "./types.ts";

export const MAX_GRID_COUNT = 1000;
/** A square grid with more cells than this isn't drawn or snapped to (a tiny size on a big frame). */
const MAX_GRID_CELLS = 100_000;

export function gridLines(grid: Grid, frameW: number, frameH: number): Box[] {
  const { type, align = "stretch", size = 10, gutter = 0, margin = 0 } = grid;
  // A hand-edited file can hold any number: keep the work bounded (count 1..1000, size above 0).
  const count = Math.min(MAX_GRID_COUNT, Math.max(1, Math.floor(grid.count ?? 1)));
  if (![frameW, frameH, size, gutter, margin, count].every(Number.isFinite) || frameW <= 0 || frameH <= 0) return [];
  const boxes: Box[] = [];
  if (type === "grid") {
    if (size <= 0 || Math.ceil(frameH / size) * Math.ceil(frameW / size) > MAX_GRID_CELLS) return boxes;
    for (let row = 0; row < Math.ceil(frameH / size); row++) {
      for (let col = 0; col < Math.ceil(frameW / size); col++) {
        const x = col * size, y = row * size;
        boxes.push({ x, y, w: Math.min(size, frameW - x), h: Math.min(size, frameH - y) });
      }
    }
    return boxes;
  }

  const span = type === "columns" ? frameW : frameH;
  const gaps = (count - 1) * gutter;
  const width = align === "stretch" ? (span - 2 * margin - gaps) / count : size;
  if (count <= 0 || width <= 0 || gutter < 0) return boxes;
  const total = width * count + gaps;
  const start = align === "center" ? (span - total) / 2 : align === "end" ? span - margin - total : margin;
  for (let i = 0; i < count; i++) {
    const at = start + i * (width + gutter);
    boxes.push(type === "columns" ? { x: at, y: 0, w: width, h: frameH } : { x: 0, y: at, w: frameW, h: width });
  }
  return boxes;
}

export function snapToGrid(value: number, edges: readonly number[], tol: number): { value: number; edge: number | null } {
  let edge: number | null = null;
  for (const candidate of edges) {
    const distance = Math.abs(candidate - value);
    if (distance <= tol && (edge === null || distance < Math.abs(edge - value))) edge = candidate;
  }
  return { value: edge ?? value, edge };
}

export function nudgeStep(shift: boolean, big = 10): number {
  return shift ? big : 1;
}
