// The title-bar tab strip never scrolls and never overflows. Given the room it has, this decides each tab's form:
//   full     status mark + the whole title (every tab, while they all get at least FULL_MIN);
//   compact  the project's initials badge with the status on it, no title (the title is in the tooltip); the active
//            tab keeps its title and takes the room the others leave;
//   folded   too many even for that: the oldest tabs that are neither active nor working go behind a "+N" menu.

/** A tab with a readable title needs at least this much (pt). */
export const FULL_MIN = 96;
/** ... and never gets wider than this. */
export const TAB_MAX = 220;
/** A compact (badge-only) tab: its natural width, and the narrowest it is squeezed to. */
export const COMPACT = 32;
export const COMPACT_MIN = 28;
/** The space between tabs. */
export const GAP = 4;
/** The "+N" button (with its gap), reserved while any tab is folded. */
export const MORE_W = 40;

export type TabMode = "full" | "compact";
export interface TabSlot {
  /** Index into the tabs. */
  index: number;
  mode: TabMode;
  width: number;
}
export interface TabPlan {
  /** The tabs shown, in order. */
  slots: TabSlot[];
  /** The indices behind the "+N" button, in order. */
  folded: number[];
}

/**
 * `avail`: the strip's width; `count`: how many tabs; `active`: the active tab's index (-1: none, e.g. Home);
 * `pinned[i]`: tab i is working or needs the person, so it is folded last.
 */
export function planTabs(avail: number, count: number, active: number, pinned: readonly boolean[] = []): TabPlan {
  if (count <= 0) return { slots: [], folded: [] };
  const all = Array.from({ length: count }, (_, i) => i);
  const share = (avail - GAP * (count - 1)) / count;
  if (share >= FULL_MIN) return { slots: all.map((index) => ({ index, mode: "full", width: Math.min(TAB_MAX, share) })), folded: [] };

  // Oldest (leftmost) first; the active tab never folds, nor do tabs that are working or waiting on the person until nothing else is left.
  const order = [...all.filter((i) => i !== active && !pinned[i]), ...all.filter((i) => i !== active && pinned[i])];
  const folded = new Set<number>();
  for (;;) {
    const visible = all.filter((i) => !folded.has(i));
    const hasActive = visible.includes(active);
    const others = visible.length - (hasActive ? 1 : 0);
    const free = avail - (folded.size ? MORE_W : 0) - GAP * (visible.length - 1);
    const fits = free >= (hasActive ? FULL_MIN : 0) + others * COMPACT_MIN;
    const next = order.find((i) => !folded.has(i));
    if (!fits && next !== undefined) {
      folded.add(next);
      continue;
    }
    const c = others ? Math.max(Math.min(COMPACT, (free - (hasActive ? FULL_MIN : 0)) / others), 0) : 0;
    const slots = visible.map((index): TabSlot => (index === active ? { index, mode: "full", width: Math.min(TAB_MAX, Math.max(free - others * c, 0)) } : { index, mode: "compact", width: c }));
    return { slots, folded: [...folded].sort((a, b) => a - b) };
  }
}

/**
 * The store's tab order after a drag in a strip that shows only some of the tabs: the folded tabs keep their places,
 * the shown ones take the shown slots in their new order.
 */
export function mergeReorder<T>(all: readonly T[], shown: readonly T[], nextShown: readonly T[]): T[] {
  const set = new Set(shown);
  let k = 0;
  return all.map((id) => (set.has(id) ? (nextShown[k++] ?? id) : id));
}

/** The layout of the active tab for the split menu: one pane, or its root split's direction (the menu checks it). */
export function layoutOf(root: { type: string; dir?: "row" | "col" } | null | undefined): "single" | "row" | "col" {
  return root && root.type === "split" ? (root.dir ?? "row") : "single";
}
