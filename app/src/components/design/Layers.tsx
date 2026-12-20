// The layers list (left of the canvas): the page's tree with type icons, names (double-click renames), eye and lock on
// hover, click to select, drag to reorder or reparent. Rows are a fixed height and only the visible ones are in the
// DOM, so a 2,000-layer page stays light.

import { memo, useEffect, useMemo, useRef, useState } from "react";
import { layerRows, outermost, rowDrop, clickSelection, namesOf, stepLabel } from "../../lib/design/panelRules";
import type { Row } from "../../lib/design/panelRules";
import { setRowHover } from "../../lib/design/rowHover";
import { setUi } from "../../lib/design/store";
import type { DNode, Doc, Kind } from "../../lib/design/types";
import { IChevron, IComponent, IEllipse, IEye, IEyeOff, IFrame, IGroup, IImage, IInstance, ILine, ILock, IOverlap, IPen, IRect, ISlice, IText, IUnlock, IPlus } from "../icons";
import { cx } from "../primitives";
import { onContext } from "../../lib/contextMenu";
import type { Actions } from "./actions";
import { designMenu, RENAME_EVENT } from "./menus";

const ROW = 28;

export const KIND_ICON: Record<Kind, typeof IFrame> = {
  frame: IFrame,
  group: IGroup,
  rect: IRect,
  ellipse: IEllipse,
  line: ILine,
  text: IText,
  image: IImage,
  component: IComponent,
  instance: IInstance,
  vector: IPen,
  boolean: IOverlap,
  slice: ISlice,
  // A variant set is a component set, so it shares the component mark.
  variants: IComponent,
};

type Drop = { over: string; where: "above" | "inside" | "below" } | null;

export function Layers({ panelKey, actions, doc, page, selection, collapsed, onAddFrame }: { panelKey: string; actions: Actions; doc: Doc; page: string; selection: string[]; collapsed: string[]; onAddFrame: () => void }) {
  const rows = useMemo(() => layerRows(doc, page, new Set(collapsed)), [doc, page, collapsed]);
  const box = useRef<HTMLDivElement>(null);
  const [view, setView] = useState({ top: 0, h: 400 });
  const [renaming, setRenaming] = useState<string | null>(null);
  const [drag, setDrag] = useState<{ ids: string[]; drop: Drop } | null>(null);
  const dragRef = useRef<{ ids: string[]; x: number; y: number; started: boolean; drop: Drop } | null>(null);
  const sel = useMemo(() => new Set(selection), [selection]);

  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const on = () => setView({ top: el.scrollTop, h: el.clientHeight });
    on();
    el.addEventListener("scroll", on, { passive: true });
    const ro = new ResizeObserver(on);
    ro.observe(el);
    return () => {
      el.removeEventListener("scroll", on);
      ro.disconnect();
    };
  }, []);

  // The selection stays in view.
  const index = useMemo(() => new Map(rows.map((r, i) => [r.id, i])), [rows]);
  const lastShown = useRef("");
  useEffect(() => {
    const key = selection.join(" ");
    if (key === lastShown.current) return;
    lastShown.current = key;
    const el = box.current;
    const first = selection.map((s) => index.get(s)).filter((i): i is number => i !== undefined).sort((a, b) => a - b)[0];
    if (!el || first === undefined) return;
    const y = first * ROW;
    if (y < el.scrollTop) el.scrollTop = Math.max(0, y - ROW);
    else if (y + ROW > el.scrollTop + el.clientHeight) el.scrollTop = y + ROW * 2 - el.clientHeight;
  }, [selection, index]);

  // ⌘R (keys.ts) and the menus' Rename start the inline rename of the selected row.
  useEffect(() => {
    const on = (e: Event) => {
      const id = (e as CustomEvent<string>).detail;
      if (doc.nodes[id] && !doc.nodes[id].master) setRenaming(id);
    };
    window.addEventListener(RENAME_EVENT, on);
    return () => window.removeEventListener(RENAME_EVENT, on);
  }, [doc]);

  const rowMenu = (row: Row) =>
    onContext<HTMLDivElement>(() => {
      const n = doc.nodes[row.id];
      if (!n) return null;
      const now = sel.has(row.id) ? selection : [row.id];
      if (!sel.has(row.id)) actions.select(now);
      return designMenu(actions, doc, now, { rename: n.master ? undefined : () => setRenaming(row.id) });
    });

  const toggleCollapse = (id: string) => setUi(panelKey, (u) => ({ collapsed: u.collapsed.includes(id) ? u.collapsed.filter((c) => c !== id) : [...u.collapsed, id] }));

  const rowAt = (clientY: number): { row: Row; where: "above" | "inside" | "below" } | null => {
    const el = box.current;
    if (!el) return null;
    const y = clientY - el.getBoundingClientRect().top + el.scrollTop;
    const i = Math.floor(y / ROW);
    const row = rows[Math.max(0, Math.min(rows.length - 1, i))];
    if (!row) return null;
    const f = (y - i * ROW) / ROW;
    const n = doc.nodes[row.id];
    const container = !!n && (n.type === "frame" || n.type === "group" || n.type === "component") && !n.master;
    const where = container ? (f < 0.25 ? "above" : f > 0.75 ? "below" : "inside") : f < 0.5 ? "above" : "below";
    return { row, where };
  };

  const onRowDown = (e: React.PointerEvent, row: Row) => {
    if (e.button !== 0 || renaming) return;
    const n = doc.nodes[row.id];
    if (!n) return;
    const meta = e.shiftKey || e.metaKey || e.ctrlKey;
    if (meta) actions.select(clickSelection(selection, row.id, true));
    else if (!sel.has(row.id)) actions.select([row.id]);
    if (row.dim || n.master) return;
    const ids = outermost(doc, meta || !sel.has(row.id) ? (meta ? clickSelection(selection, row.id, true) : [row.id]) : selection).filter((i) => !doc.nodes[i]?.master && !doc.nodes[i]?.locked);
    if (!ids.length) return;
    dragRef.current = { ids, x: e.clientX, y: e.clientY, started: false, drop: null };
    const move = (m: PointerEvent) => {
      const d = dragRef.current;
      if (!d) return;
      if (!d.started && Math.hypot(m.clientX - d.x, m.clientY - d.y) < 5) return;
      d.started = true;
      const t = rowAt(m.clientY);
      let drop: Drop = null;
      if (t && !d.ids.some((id) => t.row.id === id)) {
        const ok = rowDrop(doc, d.ids[0], t.row.id, t.where);
        drop = ok ? { over: t.row.id, where: t.where } : null;
      }
      d.drop = drop;
      setDrag({ ids: d.ids, drop });
    };
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      const d = dragRef.current;
      dragRef.current = null;
      setDrag(null);
      if (!d?.started || !d.drop) return;
      const to = rowDrop(doc, d.ids[0], d.drop.over, d.drop.where);
      if (!to) return;
      void actions.send([{ op: "reparent", ids: d.ids, parent: to.parent, index: to.index }], stepLabel("Move", namesOf(doc, d.ids)));
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };

  const first = Math.max(0, Math.floor(view.top / ROW) - 6);
  const last = Math.min(rows.length, Math.ceil((view.top + view.h) / ROW) + 6);

  return (
    <div className="flex h-full min-h-0 w-full flex-col" data-design-layers>
      <div className="flex h-9 shrink-0 items-center justify-between pl-4 pr-3 pt-1 text-small font-medium text-fg">
        <span>Layers</span>
        <span className="text-micro font-normal text-faint tnum">{rows.length}</span>
      </div>
      <div ref={box} className="scroll relative min-h-0 flex-1 !overflow-x-hidden pb-2" onPointerDown={(e) => e.target === e.currentTarget && actions.select([])}>
        {rows.length === 0 ? (
          <div className="px-2">
            <button type="button" onClick={onAddFrame} title="Draw a frame (F)" className="inline-flex h-[28px] w-full items-center gap-2 rounded-[8px] px-2 text-small text-faint transition-colors duration-150 hover:bg-hover hover:text-fg">
              <IPlus size={13} /> Add a frame
            </button>
          </div>
        ) : (
          <div style={{ height: rows.length * ROW, position: "relative" }}>
            {rows.slice(first, last).map((r, k) => (
              <LayerRow
                key={r.id}
                row={r}
                n={doc.nodes[r.id]}
                top={(first + k) * ROW}
                selected={sel.has(r.id)}
                joined={sel.has(r.id) ? ((sel.has(rows[first + k - 1]?.id) ? 1 : 0) | (sel.has(rows[first + k + 1]?.id) ? 2 : 0)) : 0}
                collapsed={collapsed.includes(r.id)}
                renaming={renaming === r.id}
                dropWhere={drag?.drop?.over === r.id ? drag.drop.where : null}
                dragging={!!drag?.ids.includes(r.id)}
                onDown={onRowDown}
                onMenu={rowMenu(r)}
                onToggle={toggleCollapse}
                onRenameStart={setRenaming}
                onRename={(id, name) => {
                  setRenaming(null);
                  if (name !== null) actions.rename(id, name);
                }}
                onVisible={(id, shown) => void actions.update([id], { visible: shown ? false : null }, `${shown ? "Hide" : "Show"} ${doc.nodes[id]?.name ?? "layer"}`)}
                onLock={(id, locked) => void actions.update([id], { locked: locked ? null : true }, `${locked ? "Unlock" : "Lock"} ${doc.nodes[id]?.name ?? "layer"}`)}
              />
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

const LayerRow = memo(function LayerRow({
  row, n, top, selected, joined, collapsed, renaming, dropWhere, dragging, onDown, onMenu, onToggle, onRenameStart, onRename, onVisible, onLock,
}: {
  onMenu: (e: React.MouseEvent<HTMLDivElement>) => void;
  row: Row;
  n: DNode | undefined;
  top: number;
  selected: boolean;
  /** Selected neighbours (1 above, 2 below): a run of selected rows reads as one block, as in Figma. */
  joined: number;
  collapsed: boolean;
  renaming: boolean;
  dropWhere: "above" | "inside" | "below" | null;
  dragging: boolean;
  onDown: (e: React.PointerEvent, r: Row) => void;
  onToggle: (id: string) => void;
  onRenameStart: (id: string) => void;
  onRename: (id: string, name: string | null) => void;
  onVisible: (id: string, currentlyShown: boolean) => void;
  onLock: (id: string, currentlyLocked: boolean) => void;
}) {
  if (!n) return null;
  const Icon = KIND_ICON[n.type] ?? IRect;
  const hidden = n.visible === false;
  const locked = !!n.locked;
  const name = n.name?.trim() || n.type;
  const own = !n.master;
  return (
    <div
      data-design-layer={row.id}
      data-selected={selected ? "" : undefined}
      data-design-layer-type={n.type}
      onPointerDown={(e) => onDown(e, row)}
      onContextMenu={onMenu}
      onPointerEnter={() => setRowHover(row.id)}
      onPointerLeave={() => setRowHover(null)}
      onDoubleClick={() => own && onRenameStart(row.id)}
      style={{ top, height: ROW, paddingLeft: 4 + row.depth * 16 }}
      className={cx(
        "group absolute inset-x-2 flex items-center gap-1.5 rounded-[8px] pr-1 text-small transition-colors duration-150",
        // coool's sidebar rows: a soft grey pill for the selection, a lighter one on hover; top-level rows a touch stronger.
        selected ? "bg-press text-fg" : cx("hover:bg-hover hover:text-fg", row.depth === 0 ? "text-fg" : "text-dim"),
        row.depth === 0 && "font-medium",
        (joined & 1) !== 0 && "rounded-t-none",
        (joined & 2) !== 0 && "rounded-b-none",
        (hidden || row.dim) && "opacity-55",
        dragging && "opacity-40",
        dropWhere === "inside" && "ring-1 ring-inset ring-[var(--status-running)]",
      )}
    >
      {dropWhere === "above" && <span className="pointer-events-none absolute -top-px left-2 right-0 h-[2px] rounded bg-[var(--status-running)]" />}
      {dropWhere === "below" && <span className="pointer-events-none absolute -bottom-px left-2 right-0 h-[2px] rounded bg-[var(--status-running)]" />}
      <button
        type="button"
        tabIndex={-1}
        aria-label={collapsed ? "Expand" : "Collapse"}
        onPointerDown={(e) => e.stopPropagation()}
        onClick={() => row.hasKids && onToggle(row.id)}
        className={cx("-mr-1 inline-flex size-4 shrink-0 items-center justify-center rounded-[5px] text-faint opacity-60 transition-opacity hover:text-fg group-hover:opacity-100", !row.hasKids && "invisible")}
      >
        <IChevron size={11} className={cx("transition-transform duration-150", !collapsed && "rotate-90")} />
      </button>
      <Icon size={16} className={cx("shrink-0", n.type === "component" || n.type === "instance" || n.type === "variants" ? "text-[var(--presence-1)]" : selected ? "text-dim" : "text-faint")} />
      {renaming ? (
        <input
          autoFocus
          defaultValue={name}
          onPointerDown={(e) => e.stopPropagation()}
          onFocus={(e) => e.currentTarget.select()}
          onBlur={(e) => onRename(row.id, e.currentTarget.value)}
          onKeyDown={(e) => {
            e.stopPropagation();
            if (e.key === "Enter") onRename(row.id, e.currentTarget.value);
            else if (e.key === "Escape") onRename(row.id, null);
          }}
          className="h-6 min-w-0 flex-1 rounded-[6px] bg-bg px-1.5 text-small text-fg outline-none ring-1 ring-[color-mix(in_oklab,var(--status-running)_75%,transparent)]"
        />
      ) : (
        <span className="min-w-0 flex-1 truncate" title={name}>
          {name}
        </span>
      )}
      {own && (
        <>
          <button
            type="button"
            title={locked ? "Unlock" : "Lock"}
            aria-label={locked ? "Unlock" : "Lock"}
            onPointerDown={(e) => e.stopPropagation()}
            onClick={() => onLock(row.id, locked)}
            className={cx("size-6 shrink-0 items-center justify-center rounded-[6px] text-faint hover:bg-press hover:text-fg", locked ? "inline-flex" : "hidden group-hover:inline-flex")}
          >
            {locked ? <ILock size={13} /> : <IUnlock size={13} />}
          </button>
          <button
            type="button"
            title={hidden ? "Show" : "Hide"}
            aria-label={hidden ? "Show" : "Hide"}
            onPointerDown={(e) => e.stopPropagation()}
            onClick={() => onVisible(row.id, !hidden)}
            className={cx("size-6 shrink-0 items-center justify-center rounded-[6px] text-faint hover:bg-press hover:text-fg", hidden ? "inline-flex" : "hidden group-hover:inline-flex")}
          >
            {hidden ? <IEyeOff size={13} /> : <IEye size={13} />}
          </button>
        </>
      )}
    </div>
  );
});
