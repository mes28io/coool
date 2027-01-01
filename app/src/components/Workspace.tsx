import { useShallow } from "zustand/react/shallow";
import { AnimatePresence, motion, Reorder } from "motion/react";
import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { chatTitle, needsAnswer, useChats } from "../lib/chat";
import { displayTitle, folderName, previousTitles, projectOf } from "../lib/format";
import { attention, useAttention, useChatDigest, useUnseen } from "../lib/live";
import type { Session } from "../lib/types";
import { sessionKey } from "../lib/types";
import { leaves, resolveTarget, useStore, type Leaf, type Node, type Tab } from "../store";
import { ICheck, IClose, ISearch, ISingle, ISplitDown, ISplitRight } from "./icons";
import { doingOf } from "../lib/activityMood";
import { CellMark, type MarkMood } from "./CellMark";
import { MissionControl } from "./MissionControl";
import { cx, ease, IconButton, Kbd, Popover, ProviderMark, spring, StatusDot, type UiStatus } from "./primitives";
import { SessionView } from "./SessionView";
import { LaneHelperView } from "./LaneHelperView";
import { laneIdOf } from "../lib/laneHelpers";
import { useLaneHelpers } from "../lib/laneHelpersLive";
import { countRender } from "../lib/perfCount";
import { useLayoutMode } from "../lib/layout";
import { splitDir } from "../lib/layoutRules";
import { layoutOf, mergeReorder, planTabs, type TabMode } from "../lib/tabStripRules";
import { SHORTCUTS } from "../lib/shortcuts";
import { onContext } from "../lib/contextMenu";
import { tabMenu } from "../lib/menus/chatWired";
import { PROVIDER_NAME } from "../lib/providers";

export function Workspace() {
  countRender("Workspace");
  const tabs = useStore((s) => s.tabs);
  const activeTab = useStore((s) => s.activeTab);
  const tab = tabs.find((t) => t.id === activeTab) ?? null;

  return (
    <main data-main className="flex min-w-0 flex-1 flex-col">
      <div className="relative min-h-0 flex-1">
        <AnimatePresence initial={false} mode="popLayout">
          <motion.div
            key={tab ? tab.id : "home"}
            className="absolute inset-0"
            initial={{ opacity: 0, y: 4 }}
            animate={{ opacity: 1, y: 0 }}
            exit={{ opacity: 0 }}
            transition={{ duration: 0.18, ease }}
          >
            {tab ? <LayoutView tab={tab} node={tab.root} /> : <MissionControl />}
          </motion.div>
        </AnimatePresence>
      </div>
    </main>
  );
}

/** Rendered in the window title bar (see App.tsx). The strip never scrolls: `planTabs` decides each tab's form from the room. */
export function TabBar() {
  countRender("TabBar");
  const tabs = useStore((s) => s.tabs);
  const activeTab = useStore((s) => s.activeTab);
  const reorder = useStore((s) => s.reorder);
  const ids = useMemo(() => tabs.map((t) => t.id), [tabs]);
  const room = useRef<HTMLDivElement | null>(null);
  const [avail, setAvail] = useState(10_000);
  useLayoutEffect(() => {
    const el = room.current;
    if (!el) return;
    const measure = () => setAvail(Math.floor(el.clientWidth));
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const pins = useTabPins(tabs);
  const active = tabs.findIndex((t) => t.id === activeTab);
  const plan = useMemo(() => planTabs(avail, tabs.length, active, pins), [avail, tabs.length, active, pins]);
  const shown = useMemo(() => plan.slots.map((s) => ids[s.index]), [plan, ids]);
  const onReorder = useCallback((next: string[]) => reorder(mergeReorder(ids, shown, next)), [reorder, ids, shown]);
  const [more, setMore] = useState(false);
  const closeMore = useCallback(() => setMore(false), []);
  useEffect(() => {
    if (!plan.folded.length) setMore(false);
  }, [plan.folded.length]);

  return (
    <div data-tauri-drag-region className="flex h-full min-w-0 flex-1 items-center gap-1 pl-2">
      {/* No Home button here: the rail's Home is the one way back to Home (two looked like a duplicate). */}
      <div ref={room} data-tauri-drag-region className="flex h-full min-w-0 flex-1 items-center gap-1">
        <Reorder.Group axis="x" values={shown} onReorder={onReorder} className="flex min-w-0 items-center gap-1" data-tauri-drag-region>
          <AnimatePresence initial={false}>
            {plan.slots.map((s) => (
              <TabChip key={tabs[s.index].id} tab={tabs[s.index]} active={s.index === active} index={s.index} mode={s.mode} width={s.width} />
            ))}
          </AnimatePresence>
        </Reorder.Group>
        {plan.folded.length > 0 && (
          <div className="relative shrink-0">
            <button
              type="button"
              data-pop-anchor
              data-tab-more={plan.folded.length}
              title={`${plan.folded.length} more tab${plan.folded.length === 1 ? "" : "s"}`}
              aria-expanded={more}
              aria-haspopup="menu"
              onClick={() => setMore((o) => !o)}
              className={cx(
                "flex h-[28px] min-w-[32px] items-center justify-center rounded-[8px] px-1.5 text-small font-medium tnum transition-colors duration-150",
                more ? "bg-hover text-fg" : "text-dim hover:bg-hover hover:text-fg",
              )}
            >
              +{plan.folded.length}
            </button>
            <Popover open={more} onClose={closeMore} align="end" width={280} className="max-h-[min(420px,calc(100vh-80px))] overflow-y-auto">
              <div className="p-1" data-tab-more-list>
                {plan.folded.map((i) => (
                  <FoldedRow key={tabs[i].id} tab={tabs[i]} index={i} onDone={closeMore} />
                ))}
              </div>
            </Popover>
          </div>
        )}
      </div>
      <SplitMenu />
    </div>
  );
}

/** Which tabs are working or waiting on the person (those fold last), as one stable array per change. */
function useTabPins(tabs: Tab[]): boolean[] {
  const st = useStore(useShallow((s) => ({ allSessions: s.allSessions, ptyOwner: s.ptyOwner, sessionPty: s.sessionPty, ptys: s.ptys, chatOwner: s.chatOwner, chatInfos: s.chatInfos })));
  const digest = useChatDigest();
  const key = tabs
    .map((t) =>
      leaves(t.root).some((l) => {
        const r = resolveTarget(l.target, st);
        if (r.session) {
          const a = attention(r.session, digest);
          return !!a.needs && a.status !== "ended" ? true : a.status === "busy";
        }
        return r.chat !== null && (digest.status[r.chat] === "busy" || !!digest.needs[r.chat]);
      })
        ? "1"
        : "0",
    )
    .join("");
  return useMemo(() => [...key].map((c) => c === "1"), [key]);
}

/** The split menu: one icon button at the right end of the header; the current layout is checked. */
function SplitMenu() {
  const [open, setOpen] = useState(false);
  const close = useCallback(() => setOpen(false), []);
  const tab = useStore((s) => s.tabs.find((t) => t.id === s.activeTab) ?? null);
  const split = useStore((s) => s.split);
  const closePane = useStore((s) => s.closePane);
  const layout = layoutOf(tab?.root);
  const keys = (id: string) => SHORTCUTS.find((x) => x.id === id)?.keys ?? [];
  const run = (f: () => void) => () => {
    close();
    f();
  };
  const items: { id: string; label: string; icon: ReactNode; keys: string[]; checked: boolean; enabled: boolean; act: () => void }[] = [
    {
      id: "single",
      label: "Single view",
      icon: <ISingle size={16} />,
      keys: [],
      checked: layout === "single",
      enabled: layout !== "single",
      act: () => {
        const t = useStore.getState().tabs.find((x) => x.id === useStore.getState().activeTab);
        if (t) for (const l of leaves(t.root)) if (l.id !== t.focus) closePane(l.id);
      },
    },
    { id: "split-right", label: "Split right", icon: <ISplitRight size={16} />, keys: keys("split-right"), checked: layout === "row", enabled: !!tab, act: () => split("row") },
    { id: "split-down", label: "Split down", icon: <ISplitDown size={16} />, keys: keys("split-down"), checked: layout === "col", enabled: !!tab, act: () => split("col") },
  ];
  return (
    <div className="relative ml-1 shrink-0">
      <IconButton title="Layout: split the view" onClick={() => setOpen((o) => !o)} disabled={!tab} active={open}>
        <span data-pop-anchor className="flex">{layout === "col" ? <ISplitDown size={17} /> : layout === "row" ? <ISplitRight size={17} /> : <ISingle size={17} />}</span>
      </IconButton>
      <Popover open={open} onClose={close} align="end" width={220}>
        <div className="p-1" data-split-menu>
          {items.map((it) => (
            <button
              key={it.id}
              type="button"
              data-split-item={it.id}
              disabled={!it.enabled}
              onClick={run(it.act)}
              className="flex w-full items-center gap-2.5 rounded-[8px] px-2.5 py-1.5 text-left text-base text-fg hover:bg-hover disabled:text-faint disabled:hover:bg-transparent"
            >
              <span className="flex w-4 justify-center text-dim">{it.icon}</span>
              <span className="min-w-0 flex-1 font-medium">{it.label}</span>
              {it.keys.length > 0 && <span className="flex gap-0.5 text-small text-faint">{it.keys.join("")}</span>}
              <span className="flex w-4 justify-center">{it.checked && <ICheck size={15} className="text-accent-text" />}</span>
            </button>
          ))}
        </div>
      </Popover>
    </div>
  );
}

/** Everything a tab shows, from its focused pane: the title, the status mark, the project (for the badge). */
function useTabInfo(tab: Tab) {
  const panes = leaves(tab.root);
  const leaf = panes.find((l) => l.id === tab.focus) ?? panes[0];
  const r = useStore(useShallow((st) => resolveTarget(leaf.target, st)));
  const att = useAttention(r.session);
  const unseen = useUnseen(r.session);
  const chatBits = useChats(
    useShallow((st) => {
      const c = r.chat !== null ? st.chats[r.chat] : undefined;
      return { title: c ? chatTitle(c) : null, needs: needsAnswer(c), state: c ? (c.running ? c.state : "ended") : null, provider: c?.provider, cwd: c?.cwd ?? "" };
    }),
  );
  // Any pane in this tab blocked on the person marks the whole tab.
  const anyNeeds = useChats((st) => panes.some((p) => p.target?.kind === "chat" && needsAnswer(st.chats[p.target.id])));
  const laneId = leaf.target?.kind === "session" ? laneIdOf(leaf.target.key) : null;
  const lane = useLaneHelpers((st) => (laneId === null ? null : (st.rows.find((x) => x.id === laneId) ?? null)));
  const title = laneId !== null
    ? (lane?.title ?? "Helper")
    : r.session
    ? displayTitle(r.session)
    : chatBits.title
      ? chatBits.title
      : r.startingChat || r.chat !== null
        ? `New ${PROVIDER_NAME[chatBits.provider ?? r.startingChat?.provider ?? "claude"]} chat`
        : r.starting
          ? `New ${r.starting.provider} session`
          : leaf.target
            ? "Session"
            : "Empty pane";
  const exited = useStore((st) => (r.pty !== null ? !!st.exited[r.pty] : false));
  const needs = !!att?.needs || chatBits.needs || anyNeeds;
  const status: UiStatus = lane
    ? lane.state === "running"
      ? "busy"
      : "ended"
    : needs
    ? "needs"
    : r.session
      ? (att?.status === "idle" && !unseen ? "ended" : (att?.status ?? r.session.status))
      : chatBits.state
        ? chatBits.state === "ended"
          ? "ended"
          : chatBits.state === "idle"
            ? "idle"
            : "busy"
        : r.starting?.running && !exited
          ? "starting"
          : "ended";
  const project = r.session ? projectOf(r.session) : chatBits.cwd || r.startingChat?.cwd || r.starting?.cwd || "";
  // Its agent has answered and the chat is open: awake, like in its header.
  const awake = !!att && att.status === "idle";
  return { title, status, needs, awake, project, panes: panes.length, session: r.session, doing: doingOf(r.session, !!att?.background, status === "starting") };
}

/** A tab folded behind "+N": its badge, status and title; a click brings it back (the oldest quiet tab folds instead). */
function FoldedRow({ tab, index, onDone }: { tab: Tab; index: number; onDone: () => void }) {
  const activate = useStore((s) => s.activate);
  const closeTab = useStore((s) => s.closeTab);
  const info = useTabInfo(tab);
  return (
    <div className="group flex items-center rounded-[8px] hover:bg-hover" data-tab-more-row={tab.id}>
      <button
        type="button"
        title={`${info.title}${index < 9 ? `  (⌘${index + 1})` : ""}`}
        onClick={() => {
          activate(tab.id);
          onDone();
        }}
        className="flex min-w-0 flex-1 items-center gap-2.5 px-2.5 py-1.5 text-left text-base text-fg"
      >
        <CellMark project={info.project || "?"} size={18} />
        <span className="min-w-0 flex-1 truncate font-medium">{info.title}</span>
        {info.status !== "ended" && <StatusDot status={info.status} size={7} />}
      </button>
      <button type="button" title="Close tab" onClick={() => closeTab(tab.id)} className="mr-1 flex size-[24px] shrink-0 items-center justify-center rounded-[6px] text-faint opacity-0 hover:bg-press hover:text-fg group-hover:opacity-100">
        <IClose size={13} />
      </button>
    </div>
  );
}

/**
 * The draggable shell of a tab. It re-renders only when the tab itself or its form changes: a draggable motion element
 * re-measures every motion element in the window each time it renders, so what changes with every sessions
 * payload (title, status) lives in `TabChipBody`.
 */
const TabChip = memo(function TabChip({ tab, active, index, mode, width }: { tab: Tab; active: boolean; index: number; mode: TabMode; width: number }) {
  const activate = useStore((s) => s.activate);
  const closeTab = useStore((s) => s.closeTab);
  return (
    <Reorder.Item
      value={tab.id}
      initial={{ opacity: 0, scale: 0.94 }}
      animate={{ opacity: 1, scale: 1 }}
      exit={{ opacity: 0, scale: 0.94, transition: { duration: 0.16 } }}
      transition={spring}
      whileDrag={{ scale: 1.03, zIndex: 5 }}
      style={{ width }}
      className="relative shrink-0"
      onPointerDown={() => activate(tab.id)}
      onAuxClick={(e) => e.button === 1 && closeTab(tab.id)}
      onContextMenu={onContext(() => tabMenu(tab.id))}
      data-tab-active={active ? "" : undefined}
      data-tab-mode={mode}
    >
      {active && <motion.span layoutId="tab-active" transition={spring} className="absolute inset-0 rounded-[11px] bg-[var(--card)] shadow-[var(--shadow-lift)]" />}
      <TabChipBody tab={tab} active={active} index={index} mode={mode} />
    </Reorder.Item>
  );
});

// The title's last stretch fades out under the close button (literal class names: Tailwind reads them from source).
const TITLE_FADE = "[mask-image:linear-gradient(to_right,#000_calc(100%-24px),transparent_calc(100%-18px))]";
const TITLE_FADE_HOVER = "group-hover:[mask-image:linear-gradient(to_right,#000_calc(100%-24px),transparent_calc(100%-18px))]";

const tabMood = (status: string, needs: boolean, awake: boolean): MarkMood => (needs || status === "needs" ? "needs" : status === "busy" || status === "starting" ? "working" : status === "idle" ? "new" : awake ? "waiting" : "asleep");

function TabChipBody({ tab, active, index, mode }: { tab: Tab; active: boolean; index: number; mode: TabMode }) {
  const closeTab = useStore((s) => s.closeTab);
  const { title, status, needs, project, panes, session, doing, awake } = useTabInfo(tab);
  const tip = `${title}${index < 9 ? `  (⌘${index + 1})` : ""}`;
  const close = (
    <button
      type="button"
      title="Close tab (⌘W)"
      onPointerDown={(e) => e.stopPropagation()}
      onClick={() => closeTab(tab.id)}
      className={cx(
        "absolute flex items-center justify-center text-faint transition-[opacity,background-color,color] duration-150 hover:bg-press hover:text-fg",
        mode === "compact" ? "-right-1 -top-1 size-[15px] rounded-full border border-line bg-raised" : "right-1 top-1/2 size-[24px] -translate-y-1/2 rounded-[6px]",
        active && mode === "full" ? "opacity-100" : "opacity-0 group-hover:opacity-100",
      )}
    >
      <IClose size={mode === "compact" ? 9 : 13} />
    </button>
  );

  if (mode === "compact") {
    // Too narrow for a title: the project's badge with the status on its corner; the title is in the tooltip.
    return (
      <div
        title={tip}
        data-tab-session={session ? sessionKey(session) : undefined}
        className={cx("group relative flex h-[34px] w-full items-center justify-center rounded-[9px] transition-colors duration-150", "text-dim hover:bg-hover hover:text-fg")}
      >
        <CellMark project={project || "?"} size={20} mood={tabMood(status, !!needs, awake)} doing={doing} />
        {close}
      </div>
    );
  }

  return (
    <div
      title={tip}
      data-tab-session={session ? sessionKey(session) : undefined}
      className={cx(
        "group relative flex h-[34px] w-full min-w-0 items-center gap-1.5 rounded-[9px] pl-2 pr-2 text-[13px] transition-colors duration-150",
        active ? "text-fg" : "text-dim hover:bg-hover hover:text-fg",
      )}
    >
      <CellMark project={project || "?"} size={17} mood={tabMood(status, !!needs, awake)} doing={doing} className="mr-0.5" />
      {panes > 1 && <span className="relative shrink-0 rounded-[4px] bg-hover px-1 text-small text-dim tnum">{panes}</span>}
      {/* The close button floats over the title's end (hover, or the active tab), so a quiet tab gives its whole width to the title. */}
      <span className={cx("relative min-w-0 flex-1 truncate font-medium", active ? TITLE_FADE : TITLE_FADE_HOVER)}>{title}</span>
      {close}
    </div>
  );
}

function LayoutView({ tab, node }: { tab: Tab; node: Node }) {
  if (node.type === "leaf") return <Pane tab={tab} leaf={node} />;
  return <SplitView tab={tab} node={node} />;
}

function SplitView({ tab, node }: { tab: Tab; node: Extract<Node, { type: "split" }> }) {
  const setRatio = useStore((s) => s.setRatio);
  const box = useRef<HTMLDivElement>(null);
  const [dragging, setDragging] = useState(false);
  // On a portrait window a narrow side-by-side split shows its panes top / bottom (lib/layoutRules.ts `splitDir`);
  // the tree keeps its direction, so landscape gets it back as it was.
  const layout = useLayoutMode();
  const [boxW, setBoxW] = useState(0);
  useLayoutEffect(() => {
    const el = box.current;
    if (!el || layout !== "stacked") return;
    const ro = new ResizeObserver(() => setBoxW(el.clientWidth));
    ro.observe(el);
    setBoxW(el.clientWidth);
    return () => ro.disconnect();
  }, [layout]);
  const row = splitDir(layout, node.dir, boxW) === "row";
  const t = dragging ? { duration: 0 } : spring;

  return (
    <div ref={box} className={cx("flex h-full w-full min-h-0 min-w-0", row ? "flex-row" : "flex-col")} data-split={row ? "row" : "col"}>
      <motion.div className="relative min-h-0 min-w-0 overflow-hidden" style={{ flexBasis: 0 }} initial={false} animate={{ flexGrow: node.ratio }} transition={t}>
        <LayoutView tab={tab} node={node.a} />
      </motion.div>
      <div
        className={cx("group relative z-10 shrink-0 bg-hairline", row ? "w-px cursor-col-resize" : "h-px cursor-row-resize")}
        onPointerDown={(e) => {
          (e.target as HTMLElement).setPointerCapture(e.pointerId);
          setDragging(true);
        }}
        onPointerMove={(e) => {
          if (!dragging || !box.current) return;
          const r = box.current.getBoundingClientRect();
          const v = row ? (e.clientX - r.left) / r.width : (e.clientY - r.top) / r.height;
          setRatio(node.id, Math.min(0.82, Math.max(0.18, v)));
        }}
        onPointerUp={() => setDragging(false)}
        onDoubleClick={() => setRatio(node.id, 0.5)}
      >
        <div className={cx("absolute", row ? "inset-y-0 -left-[3px] -right-[3px]" : "inset-x-0 -top-[3px] -bottom-[3px]")} />
        <div className={cx("absolute bg-accent opacity-0 transition-opacity duration-150 group-hover:opacity-50", dragging && "opacity-70", row ? "inset-y-0 -left-px w-[3px]" : "inset-x-0 -top-px h-[3px]")} />
      </div>
      <motion.div
        className="relative min-h-0 min-w-0 overflow-hidden"
        style={{ flexBasis: 0 }}
        initial={{ flexGrow: 0.0001 }}
        animate={{ flexGrow: 1 - node.ratio }}
        transition={t}
      >
        <LayoutView tab={tab} node={node.b} />
      </motion.div>
    </div>
  );
}

function Pane({ tab, leaf }: { tab: Tab; leaf: Leaf }) {
  const focusPane = useStore((s) => s.focusPane);
  const closePane = useStore((s) => s.closePane);
  const split = tab.root.type === "split";
  const focused = tab.focus === leaf.id;
  // An OpenCode / Antigravity lane helper's read-only pane (components/LaneHelperView.tsx).
  const lane = leaf.target?.kind === "session" ? laneIdOf(leaf.target.key) : null;
  return (
    <div className="relative h-full w-full" onMouseDownCapture={() => !focused && focusPane(tab.id, leaf.id)}>
      {lane !== null ? (
        <LaneHelperView id={lane} compact={split} onClosePane={() => closePane(leaf.id)} />
      ) : leaf.target ? (
        <SessionView target={leaf.target} leaf={leaf.id} focused={focused} compact={split} onClosePane={split ? () => closePane(leaf.id) : undefined} />
      ) : (
        <PanePicker leaf={leaf} />
      )}
      {split && (
        <>
          <motion.div
            className="pointer-events-none absolute inset-0 z-20 rounded-[2px]"
            initial={false}
            animate={{ boxShadow: focused ? "inset 0 0 0 1px color-mix(in oklab, var(--accent) 38%, transparent)" : "inset 0 0 0 1px rgba(0,0,0,0)" }}
            transition={{ duration: 0.2 }}
          />
          {!leaf.target && (
            <IconButton title="Close pane" onClick={() => closePane(leaf.id)} className="absolute right-2 top-2 z-30">
              <IClose size={14} />
            </IconButton>
          )}
        </>
      )}
    </div>
  );
}

function PanePicker({ leaf }: { leaf: Leaf }) {
  const sessions = useStore((s) => s.sessions);
  const setPaneTarget = useStore((s) => s.setPaneTarget);
  const setSheet = useStore((s) => s.setSheet);
  const [q, setQ] = useState("");
  const list = useMemo(() => {
    const ql = q.toLowerCase();
    return sessions.filter((s) => !ql || displayTitle(s).toLowerCase().includes(ql) || previousTitles(s).some((p) => p.toLowerCase().includes(ql)) || s.cwd.toLowerCase().includes(ql)).slice(0, 8);
  }, [sessions, q]);
  const pick = (s: Session) => setPaneTarget(leaf.id, { kind: "session", key: sessionKey(s) });

  return (
    <div className="flex h-full items-center justify-center p-6">
      <motion.div initial={{ opacity: 0, scale: 0.98 }} animate={{ opacity: 1, scale: 1 }} transition={{ duration: 0.22, ease }} className="w-full max-w-[360px]">
        <div className="mb-2 text-center text-title font-semibold tracking-[-0.01em]">Open in this pane</div>
        <div className="overflow-hidden rounded-[14px] border border-line bg-raised shadow-card">
          <div className="flex items-center gap-2 border-b border-hairline px-3">
            <ISearch size={15} className="text-faint" />
            <input
              autoFocus
              value={q}
              onChange={(e) => setQ(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && list[0] && pick(list[0])}
              placeholder="Find a session…"
              className="h-[42px] flex-1 bg-transparent text-base outline-none placeholder:text-faint"
            />
          </div>
          <div className="max-h-[300px] overflow-auto p-1">
            {list.map((s) => (
              <button
                key={sessionKey(s)}
                type="button"
                onClick={() => pick(s)}
                className="flex w-full items-center gap-2 rounded-[7px] px-2 py-1.5 text-left transition-colors duration-150 hover:bg-hover"
              >
                <StatusDot status={s.status} size={7} />
                <ProviderMark provider={s.provider} size={13} />
                <span className="min-w-0 flex-1 truncate text-base">{displayTitle(s)}</span>
                <span className="shrink-0 text-small text-faint">{folderName(projectOf(s))}</span>
              </button>
            ))}
            {list.length === 0 && <div className="px-2 py-3 text-center text-base text-dim">No matches</div>}
          </div>
          <button
            type="button"
            onClick={() => setSheet({ kind: "new" })}
            className="flex w-full items-center gap-2 border-t border-hairline px-3 py-2 text-left text-base text-dim transition-colors duration-150 hover:bg-hover hover:text-fg"
          >
            New session
            <span className="ml-auto flex gap-0.5">
              <Kbd>⌘</Kbd>
              <Kbd>T</Kbd>
            </span>
          </button>
        </div>
      </motion.div>
    </div>
  );
}
