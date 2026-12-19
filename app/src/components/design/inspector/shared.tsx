// What every inspector section gets: the document, the selected layers, and `set` (one `update` op over all of them,
// one undo step), plus helpers for "Mixed" values and for lists (fills, strokes, effects, grids) that are replaced whole.

import { useState, type ReactNode } from "react";
import { shared } from "../../../lib/design/panelRules";
import type { DNode, Doc, Op } from "../../../lib/design/types";
import { IEye, IEyeOff } from "../../icons";
import { cx } from "../../primitives";
import type { Actions } from "../actions";
import { MiniButton } from "../ui";

export interface Ctx {
  panelKey: string;
  actions: Actions;
  doc: Doc;
  ids: string[];
  nodes: DNode[];
  single: DNode | null;
  cwd: string;
  /** One `update` op over the selection: `what` finishes "Change … of <names>". */
  set: (props: Record<string, unknown>, what: string) => void;
  /** Any ops as one undo step. */
  send: (ops: Op[], label: string) => Promise<boolean>;
}

/** The selection's shared value of `f`, or undefined when the layers disagree. */
export function val<T>(c: Ctx, f: (n: DNode) => T): T | undefined {
  const s = shared(c.nodes.map(f));
  return s.mixed ? undefined : s.value;
}
export const isMixed = <T,>(c: Ctx, f: (n: DNode) => T) => shared(c.nodes.map(f)).mixed;
export const every = (c: Ctx, f: (n: DNode) => boolean) => c.nodes.every(f);

/** A list field of the selection: the shared list, or `mixed` when the layers' lists differ (then `list` is the first layer's). */
export function listOf<T>(c: Ctx, f: (n: DNode) => T[]): { list: T[]; mixed: boolean } {
  const s = shared(c.nodes.map(f));
  return { list: s.mixed ? f(c.nodes[0]) : (s.value ?? []), mixed: s.mixed };
}

/** The "Mixed" notice for a list the layers don't share, with a way to make them all like the first. */
export function MixedList({ onUnify, children }: { onUnify: () => void; children?: ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-2 rounded-[7px] bg-[color-mix(in_oklab,var(--text)_5.5%,transparent)] px-2 py-1.5 text-[11.5px] text-dim" data-design-mixed-list>
      <span>{children ?? "Mixed"}</span>
      <button type="button" onClick={onUnify} className="shrink-0 rounded-[5px] px-1.5 py-0.5 text-[11px] font-medium text-fg hover:bg-hover">
        Use the first layer's
      </button>
    </div>
  );
}

/** The eye of a list row. */
export const EyeButton = ({ visible, onChange, what }: { visible: boolean; onChange: (v: boolean) => void; what: string }) => (
  <MiniButton title={visible ? `Hide the ${what}` : `Show the ${what}`} onClick={() => onChange(!visible)} className={cx(!visible && "text-faint")}>
    {visible ? <IEye size={16} /> : <IEyeOff size={16} />}
  </MiniButton>
);

/** A row that can be dragged by its grip to a new place in its list. */
export function useReorder(count: number, move: (from: number, to: number) => void) {
  const [over, setOver] = useState<number | null>(null);
  const props = (i: number) => ({
    handle: {
      draggable: count > 1,
      onDragStart: (e: React.DragEvent) => {
        e.dataTransfer.setData("text/plain", String(i));
        e.dataTransfer.effectAllowed = "move";
      },
      onDragEnd: () => setOver(null),
    },
    row: {
      onDragOver: (e: React.DragEvent) => {
        if (count < 2) return;
        e.preventDefault();
        setOver(i);
      },
      onDrop: (e: React.DragEvent) => {
        e.preventDefault();
        setOver(null);
        const from = Number(e.dataTransfer.getData("text/plain"));
        if (Number.isFinite(from)) move(from, i);
      },
    },
    over: over === i,
  });
  return props;
}

/** The grip a list row is dragged by (hidden for a single row). */
export const Grip = ({ show, ...p }: { show: boolean } & React.HTMLAttributes<HTMLSpanElement> & { draggable?: boolean }) =>
  show ? (
    <span {...p} title="Drag to reorder" className="-ml-3 flex h-8 w-3 shrink-0 cursor-grab items-center justify-center text-faint opacity-0 transition-opacity group-hover/row:opacity-100 active:cursor-grabbing">
      <svg width="8" height="12" viewBox="0 0 8 12" fill="currentColor" aria-hidden>
        <circle cx="2" cy="2" r="1" />
        <circle cx="6" cy="2" r="1" />
        <circle cx="2" cy="6" r="1" />
        <circle cx="6" cy="6" r="1" />
        <circle cx="2" cy="10" r="1" />
        <circle cx="6" cy="10" r="1" />
      </svg>
    </span>
  ) : null;

export const rowDrop = (over: boolean) => cx("group/row relative flex flex-col gap-2 rounded-[7px]", over && "before:absolute before:-top-1 before:left-0 before:right-0 before:h-0.5 before:rounded before:bg-[var(--status-running)]");
