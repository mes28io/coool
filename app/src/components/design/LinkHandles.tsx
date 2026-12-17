// The prototype's wiring on the canvas while the Prototype tab is active: every link of the page as a calm curved
// arrow (layer → destination frame), and on the selected layer a round handle on its right edge that you drag onto a
// top-level frame to drop a click link (dissolve, 300 ms). Arrows are SVG paths repositioned from the camera store.

import { useEffect, useRef, useState } from "react";
import { absOf, subtree } from "../../lib/design/doc";
import type { Box } from "../../lib/design/geometry";
import { toPage, toScreen } from "../../lib/design/panelRules";
import { addLink, curvePath, frameAtPoint, linksValue, linkCurve, newLink, topFrames } from "../../lib/design/protoRules";
import type { DocEntry } from "../../lib/design/store";
import type { Camera } from "../../lib/design/panelRules";
import type { Actions } from "./actions";
import { camOf, PageBox, Pinned, useCamPlace } from "./camPlace";

const ACCENT = "var(--status-running)";

const screenBox = (cam: Camera, b: Box): Box => {
  const [x, y] = toScreen(cam, b.x, b.y);
  return { x, y, w: b.w * cam.zoom, h: b.h * cam.zoom };
};

function Arrow({ camKey, from, to, strong }: { camKey: string; from: Box; to: Box; strong: boolean }) {
  const ref = useCamPlace<SVGPathElement>(camKey, (cam, el) => el.setAttribute("d", curvePath(linkCurve(screenBox(cam, from), screenBox(cam, to)))));
  return <path ref={ref} fill="none" stroke={ACCENT} strokeWidth={strong ? 2 : 1.5} strokeLinecap="round" opacity={strong ? 0.95 : 0.5} markerStart="url(#proto-dot)" markerEnd="url(#proto-head)" data-proto-arrow />;
}

export function LinkHandles({ actions, entry, selection, camKey, page }: { actions: Actions; entry: DocEntry; selection: string[]; camKey: string; page: string }) {
  const doc = entry.doc;
  const pg = doc.pages.find((p) => p.id === page);
  const root = useRef<HTMLDivElement>(null);
  const [drag, setDrag] = useState<{ sx: number; sy: number; x: number; y: number; target: string | null } | null>(null);
  const sel = selection.length === 1 ? selection[0] : null;
  const node = sel ? doc.nodes[sel] : null;
  const frames = topFrames(doc, pg);
  const box = (id: string): Box => ({ ...absOf(doc, id), w: doc.nodes[id].w, h: doc.nodes[id].h });

  const arrows: { key: string; from: Box; to: Box; strong: boolean }[] = [];
  for (const f of frames) {
    for (const id of subtree(doc, f)) {
      (doc.nodes[id]?.links ?? []).forEach((l, i) => {
        if (l.to === "back" || doc.nodes[l.to]?.type !== "frame") return;
        arrows.push({ key: `${id}:${i}`, from: box(id), to: box(l.to), strong: id === sel });
      });
    }
  }

  const own = sel ? frames.find((f) => f === sel || subtree(doc, f).includes(sel)) ?? null : null;
  const canLink = !!node && !!own && !node.locked;

  useEffect(() => {
    if (!drag) return;
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setDrag(null);
      }
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  }, [drag]);

  const local = (e: React.PointerEvent) => {
    const r = root.current?.getBoundingClientRect();
    return { x: e.clientX - (r?.left ?? 0), y: e.clientY - (r?.top ?? 0) };
  };
  const down = (e: React.PointerEvent) => {
    if (e.button !== 0 || !sel) return;
    e.preventDefault();
    e.stopPropagation();
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    const p = local(e);
    setDrag({ sx: p.x, sy: p.y, x: p.x, y: p.y, target: null });
  };
  const move = (e: React.PointerEvent) => {
    if (!drag) return;
    const p = local(e);
    const [px, py] = toPage(camOf(camKey), p.x, p.y);
    setDrag({ ...drag, x: p.x, y: p.y, target: frameAtPoint(doc, pg, px, py, own) });
  };
  const up = (e: React.PointerEvent) => {
    if (!drag || !sel) return;
    (e.currentTarget as HTMLElement).releasePointerCapture?.(e.pointerId);
    const target = drag.target;
    setDrag(null);
    if (target) void actions.update([sel], { links: linksValue(addLink(node?.links, newLink(target))) }, `Link to ${doc.nodes[target]?.name || target}`);
  };

  const cam = camOf(camKey);
  const dragCurve = (() => {
    if (!drag || !sel) return null;
    const a = screenBox(cam, box(sel));
    const b = drag.target ? screenBox(cam, box(drag.target)) : { x: drag.x, y: drag.y, w: 0, h: 0 };
    return curvePath(linkCurve(a, b));
  })();

  return (
    <div ref={root} className="pointer-events-none absolute inset-0 overflow-hidden" data-proto-layer>
      <svg className="absolute inset-0 size-full overflow-visible" style={{ color: ACCENT }} aria-hidden>
        <defs>
          <marker id="proto-head" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="9" markerHeight="9" markerUnits="userSpaceOnUse" orient="auto">
            <path d="M1.5 1.5L8 5l-6.5 3.5" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
          </marker>
          <marker id="proto-dot" viewBox="0 0 8 8" refX="4" refY="4" markerWidth="7" markerHeight="7" markerUnits="userSpaceOnUse">
            <circle cx="4" cy="4" r="3" fill="currentColor" />
          </marker>
        </defs>
        {arrows.map((a) => (
          <Arrow key={a.key} camKey={camKey} from={a.from} to={a.to} strong={a.strong} />
        ))}
        {dragCurve && <path d={dragCurve} fill="none" stroke={ACCENT} strokeWidth={2} strokeLinecap="round" strokeDasharray={drag?.target ? undefined : "5 4"} markerEnd="url(#proto-head)" data-proto-drag />}
      </svg>
      {drag?.target && doc.nodes[drag.target] && (
        <PageBox camKey={camKey} box={box(drag.target)} className="rounded-[4px]" style={{ outline: `2px solid ${ACCENT}`, outlineOffset: 2, background: "color-mix(in oklab, var(--status-running) 8%, transparent)" }} data-proto-target={drag.target} />
      )}
      {canLink && sel && (
        <Pinned camKey={camKey} x={box(sel).x + box(sel).w} y={box(sel).y + box(sel).h / 2} className="pointer-events-none z-10">
          <button
            type="button"
            title="Drag onto a frame to link it"
            aria-label="Drag onto a frame to link this layer"
            data-proto-handle={sel}
            onPointerDown={down}
            onPointerMove={move}
            onPointerUp={up}
            onPointerCancel={() => setDrag(null)}
            className="pointer-events-auto absolute -left-[7px] -top-[7px] size-[14px] cursor-crosshair touch-none rounded-full border-2 bg-bg outline-none transition-transform duration-150 hover:scale-125 focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_60%,transparent)] active:scale-110"
            style={{ borderColor: ACCENT, boxShadow: "0 1px 4px rgb(0 0 0 / 0.3)" }}
          />
        </Pinned>
      )}
    </div>
  );
}
