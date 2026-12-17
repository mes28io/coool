// The minimap (⌥M, off by default): a 180 × 120 card in the canvas's bottom-right corner. The page's top-level boxes
// are drawn as small filled rectangles (cheap at any size) and the viewport as an outlined rectangle; pressing or
// dragging anywhere in the card moves the camera there.

import { useEffect, useMemo, useRef } from "react";
import { fromMini, miniContent, miniMap, snapLine, toMini } from "../../lib/design/canvasTools";
import { absOf, childrenOf } from "../../lib/design/doc";
import { worldBox } from "../../lib/design/rotate";
import type { Box } from "../../lib/design/geometry";
import type { Camera } from "../../lib/design/panelRules";
import { themeColors } from "../../lib/design/render";
import type { Doc } from "../../lib/design/types";

export const MINI = { w: 180, h: 120 };

interface Props {
  doc: Doc;
  page: string;
  cam: Camera;
  size: { w: number; h: number };
  selection: string[];
  theme: string;
  onCamera: (cam: Camera) => void;
}

export function Minimap({ doc, page, cam, size, selection, theme, onCamera }: Props) {
  const ref = useRef<HTMLCanvasElement>(null);
  const boxes = useMemo(
    () =>
      childrenOf(doc, page)
        .filter((id) => doc.nodes[id] && doc.nodes[id].visible !== false)
        .map((id) => {
          const n = doc.nodes[id];
          if (n.rotation) return { id, box: worldBox(doc, id) as Box };
          const a = absOf(doc, id);
          return { id, box: { x: a.x, y: a.y, w: n.w, h: n.h } as Box };
        }),
    [doc, page],
  );
  const view: Box = { x: cam.x, y: cam.y, w: size.w / cam.zoom, h: size.h / cam.zoom };
  const content = miniContent(boxes.map((b) => b.box), view);
  // While the viewport is dragged the mapping stays as it was at the press (the view is part of it, so it would chase the pointer).
  const frozen = useRef<ReturnType<typeof miniMap> | null>(null);
  const map = frozen.current ?? miniMap(content, MINI, 10);

  useEffect(() => {
    const c = ref.current;
    if (!c) return;
    const dpr = window.devicePixelRatio || 1;
    c.width = Math.round(MINI.w * dpr);
    c.height = Math.round(MINI.h * dpr);
    const ctx = c.getContext("2d")!;
    const colors = themeColors();
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, MINI.w, MINI.h);
    const sel = new Set(selection);
    for (const b of boxes) {
      const [x, y] = toMini(map, b.box.x, b.box.y);
      const w = Math.max(1, b.box.w * map.k);
      const h = Math.max(1, b.box.h * map.k);
      ctx.fillStyle = colors.dark ? "rgba(255,255,255,0.22)" : "rgba(0,0,0,0.16)";
      ctx.fillRect(x, y, w, h);
      if (sel.has(b.id)) {
        ctx.strokeStyle = colors.accent;
        ctx.lineWidth = 1;
        ctx.strokeRect(snapLine(x, dpr), snapLine(y, dpr), Math.round(w), Math.round(h));
      }
    }
    // The viewport.
    const [vx, vy] = toMini(map, view.x, view.y);
    const vw = view.w * map.k;
    const vh = view.h * map.k;
    ctx.fillStyle = colors.accent;
    ctx.globalAlpha = 0.1;
    ctx.fillRect(vx, vy, vw, vh);
    ctx.globalAlpha = 1;
    ctx.strokeStyle = colors.accent;
    ctx.lineWidth = 1;
    ctx.strokeRect(snapLine(vx, dpr), snapLine(vy, dpr), Math.round(vw), Math.round(vh));
  });
  void theme;

  /** Where inside the viewport rectangle the press landed (page units from its centre): dragging the rectangle keeps its grip. */
  const grip = useRef<[number, number]>([0, 0]);
  const aim = (e: React.PointerEvent, press = false) => {
    const r = e.currentTarget.getBoundingClientRect();
    const [px, py] = fromMini(map, e.clientX - r.left, e.clientY - r.top);
    if (press) {
      const inside = px >= view.x && px <= view.x + view.w && py >= view.y && py <= view.y + view.h;
      grip.current = inside ? [px - (view.x + view.w / 2), py - (view.y + view.h / 2)] : [0, 0];
    }
    const [gx, gy] = grip.current;
    onCamera({ zoom: cam.zoom, x: px - gx - size.w / 2 / cam.zoom, y: py - gy - size.h / 2 / cam.zoom });
  };

  return (
    <div
      className="absolute bottom-3 right-3 z-[5] overflow-hidden rounded-[10px] border border-line bg-raised shadow-card"
      style={{ width: MINI.w, height: MINI.h, cursor: "grab" }}
      data-design-minimap
      title="Drag to move around (⌥M hides this)"
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        e.currentTarget.setPointerCapture(e.pointerId);
        frozen.current = map;
        aim(e, true);
      }}
      onPointerMove={(e) => e.currentTarget.hasPointerCapture(e.pointerId) && aim(e)}
      onPointerUp={(e) => {
        if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
        frozen.current = null;
      }}
    >
      <canvas ref={ref} className="block" style={{ width: MINI.w, height: MINI.h }} />
    </div>
  );
}
