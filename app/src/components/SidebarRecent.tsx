// The sidebar's Recent view (APP_SPEC "Sidebar"): one flat list of sessions, newest activity first, no folders. The
import { stripPreamble } from "../lib/design/chatContext";
import { splitCompareTitle } from "../lib/flowRules";
// store's sessions come first-hand (live state, child runs under their parent); the list then continues into History
// (lib/history.ts `historyQuery`) in the same rows, so a session that leaves the store (older than a day) stays at
// its place in time and nothing leaves without a trace. What needs the person and what works
// stand first, each under its own heading; a chat is listed once. The pure rules (order, merge, badge, short times) are lib/sidebarRules.ts.

import { AnimatePresence, motion } from "motion/react";
import { memo, useCallback, useEffect, useMemo, useReducer, useRef, useState, type ReactNode } from "react";
import { api } from "../lib/backend";
import { useChats } from "../lib/chat";
import { useClock } from "../lib/clock";
import { onContext } from "../lib/contextMenu";
import { displayTitle, folderName, homeShort, isThinking, projectOf, shortDetail, titleWas } from "../lib/format";
import { openHistoryRow, type HistoryRow } from "../lib/history";
import { attention, sameAttention, useChatDigest, useUnseen, type Attention, type ChatDigest } from "../lib/live";
import { historyMenu } from "../lib/menus/misc";
import { countRender } from "../lib/perfCount";
import { appendRows, hiddenFromRecent, historyNeeded, mergeRecent, RECENT_PAGE, recentCut, reuseRows, shortAge, shortPath, stampOrder, groupFor, turnBegan, workingFor, type Entry, type Group, type Stamp } from "../lib/sidebarRules";
import { useMoveKeys, useStableOrder } from "../lib/stable";
import type { ChatInfo, Provider, PtyInfo, Session } from "../lib/types";
import { sessionKey } from "../lib/types";
import { isUnseen, leaves, seenAt, useStore } from "../store";
import { jobsOnly } from "../lib/agentState";
import { limitStatusWord } from "../lib/limitRules";
import { IBack, ICheck, IChevron } from "./icons";
import {
  bringBack,
  DAY,
  factsOfRow,
  FOLD_PAGE,
  HOUR,
  isSettled,
  noteRows,
  placeOf,
  pruneTriage,
  reconcileTriage,
  rowOfMark,
  settle,
  settledCount,
  subjectOfRow,
  subjectOfSession,
  triageMenu,
  untilShort,
  useMinute,
  useStorePlaces,
  useTriage,
  type Place,
  type Subject,
} from "../lib/triage";
import { doingOf, type Mood } from "../lib/activityMood";
import { stepParts } from "../lib/toolNames";
import { CellMark, type MarkMood } from "./CellMark";
import { AutoTag, CompareTag, ModelTag, cx, ease, ProviderMark, statusLabel, type UiStatus } from "./primitives";
import { childItems, disclosure, OtherToolsLine, OverlapMark, Slot, useSelectedKey, type Item } from "./Sidebar";
import { laneKey, lanesOf } from "../lib/laneHelpers";
import { useLaneRows } from "../lib/laneHelpersLive";
import { laneItems } from "./LaneHelperRows";
import { SidebarSkeleton } from "./Skeletons";
import { reducedMotion } from "./StepRail";
import { TitleInput, useTitleEdit } from "./TitleEdit";
import { PROVIDER_NAME } from "../lib/providers";

// ---------- the store's part ----------

interface StoreSide {
  /** Top-level sessions with their sort time (see `stampOrder`). */
  top: { key: string; at: number; s: Session }[];
  att: Map<Session, Attention>;
  children: Map<string, Session[]>;
  /** Every session key the store has (hidden runs too): History never lists these again. */
  known: Set<string>;
  startingChats: ChatInfo[];
  starting: PtyInfo[];
}

/** Sort times kept across renders (the "order changes only when a status changes" rule). */
let stamps = new Map<string, Stamp>();
/** A session's sort time in Recent (lib/flow.ts walks the list in this order), or null before the view has listed it. */
export const recentStampAt = (key: string): number | null => stamps.get(key)?.at ?? null;

function useStoreSide(digest: ChatDigest): StoreSide {
  const sessions = useStore((s) => s.sessions);
  const all = useStore((s) => s.allSessions);
  const pending = useStore((s) => s.pending);
  const ptys = useStore((s) => s.ptys);
  const pendingChats = useStore((s) => s.pendingChats);
  const chatInfos = useStore((s) => s.chatInfos);
  const known = useMemo(() => new Set(all.map(sessionKey)), [all]);
  const side = useMemo(() => {
    const att = new Map<Session, Attention>();
    const parentOf = new Map(sessions.filter((s) => !s.nested).map((s) => [s.id, s]));
    const children = new Map<string, Session[]>();
    const top: Session[] = [];
    for (const s of sessions) {
      att.set(s, attention(s, digest));
      const parent = s.nested && s.parent ? parentOf.get(s.parent) : undefined;
      if (parent) {
        const list = children.get(parent.id) ?? [];
        list.push(s);
        children.set(parent.id, list);
      } else top.push(s);
    }
    stamps = stampOrder(
      stamps,
      top.map((s) => {
        const a = att.get(s)!;
        return { key: sessionKey(s), sig: `${a.status}|${a.needs ? 1 : 0}|${s.last_prompt ?? ""}`, at: s.last_event ?? s.updated };
      }),
    );
    return {
      top: top.map((s) => ({ key: sessionKey(s), at: stamps.get(sessionKey(s))!.at, s })),
      att,
      children,
      startingChats: pendingChats.map((id) => chatInfos[id]).filter(Boolean),
      starting: pending.map((id) => ptys[id]).filter(Boolean),
    };
  }, [sessions, digest, pending, ptys, pendingChats, chatInfos]);
  return useMemo(() => ({ ...side, known }), [side, known]);
}

// ---------- History's part ----------

/** Rows asked for per page. */
const FETCH = 40;
/** The last answer, kept across switches of the view (no empty flash when it comes back). `ready`: History's index was complete. */
const tail: { rows: HistoryRow[]; total: number; ready?: boolean } = { rows: [], total: -1 };

/**
 * History's rows after the store's: loads pages until `want` rows the store does not know are loaded (or History has
 * no more), and refreshes from the top when the sidebar opens or a session ends or leaves the store. A refresh keeps
 * the old rows on screen until the answer is in, and keeps the objects of unchanged rows.
 */
function useHistoryTail(known: Set<string>, want: number, open: boolean) {
  const [st, setSt] = useState(tail);
  const seq = useRef(0);
  const busy = useRef(false);
  // A request finished: look again whether more is wanted.
  const [, bump] = useReducer((x: number) => x + 1, 0);
  const set = useCallback((v: { rows: HistoryRow[]; total: number }) => {
    tail.rows = v.rows;
    tail.total = v.total;
    setSt({ ...v });
  }, []);

  const refresh = useCallback(() => {
    const my = ++seq.current;
    busy.current = true;
    const limit = Math.min(500, Math.max(FETCH, tail.rows.length));
    api()
      .historyQuery({ limit })
      .then((p) => {
        if (my !== seq.current) return;
        tail.ready = p.status.ready;
        set({ rows: reuseRows(tail.rows, p.rows), total: p.total });
        // The index is still being built: ask again shortly.
        if (!p.status.ready) setTimeout(() => my === seq.current && refresh(), 3000);
      })
      .catch(() => my === seq.current && set({ rows: tail.rows, total: tail.rows.length }))
      .finally(() => {
        if (my === seq.current) busy.current = false;
        bump();
      });
  }, [set]);

  // Refresh when the sidebar opens, and (a moment later, once) when a session ends or leaves the store.
  const endedSig = useStore((s) => `${s.sessions.length}:${s.sessions.reduce((n, x) => n + (x.status === "ended" ? 1 : 0), 0)}`);
  const first = useRef(true);
  useEffect(() => {
    if (!open) return;
    const now = first.current && tail.total < 0;
    first.current = false;
    const t = setTimeout(refresh, now ? 0 : 900);
    return () => clearTimeout(t);
  }, [open, endedSig, refresh]);

  const unknown = useMemo(() => st.rows.filter((r) => !known.has(r.key) && !hiddenFromRecent(r)).length, [st.rows, known]);
  const more = st.total < 0 || st.rows.length < st.total;
  useEffect(() => {
    if (!open || busy.current || unknown >= want || !more || st.total < 0) return;
    const my = seq.current;
    busy.current = true;
    api()
      .historyQuery({ offset: tail.rows.length, limit: Math.max(FETCH, want - unknown + 10) })
      .then((p) => {
        if (my !== seq.current) return;
        // Nothing new came back: stop asking (the total is what was found).
        const rows = appendRows(tail.rows, p.rows);
        set({ rows, total: rows.length === tail.rows.length ? rows.length : p.total });
      })
      .catch(() => my === seq.current && set({ rows: tail.rows, total: tail.rows.length }))
      .finally(() => {
        if (my === seq.current) busy.current = false;
        bump();
      });
  }, [open, unknown, want, more, st, set]);

  return { rows: st.rows, more, loading: more && unknown < want, ready: !!tail.ready };
}

// ---------- the view ----------

const GROUPS: Group[] = ["needs", "working", "active", "rest"];
const GROUP_NAME: Record<Group, string> = { needs: "Needs you", working: "Working", active: "Active", rest: "Earlier" };

function GroupHead({ group, n }: { group: Group; n: number }) {
  return (
    <div className="flex items-center gap-1.5 px-2.5 pb-1 pt-3 text-small" data-side-group={group} data-count={n}>
      <span className={cx("font-medium", group === "needs" ? "text-needs-text" : "text-dim")}>{GROUP_NAME[group]}</span>
      {group !== "rest" && <span className={cx("tnum", group === "needs" ? "text-needs-text" : "text-faint")}>{n}</span>}
    </div>
  );
}

type Line =
  | { kind: "chat"; key: string; c: ChatInfo }
  | { kind: "pty"; key: string; p: PtyInfo }
  | { kind: "entry"; key: string; e: Entry<Session, HistoryRow> };

export function RecentView({ open, onKeyDown }: { open: boolean; onKeyDown: (e: React.KeyboardEvent) => void }) {
  countRender("Sidebar.Recent");
  const digest = useChatDigest();
  const side = useStoreSide(digest);
  const ready = useStore((s) => s.ready);
  const loading = useStore((s) => s.loading);
  const selected = useSelectedKey();
  const showAutomation = useStore((s) => s.showAutomation);
  const kidsOpen = useStore((s) => s.kidsOpen);
  const [hover, setHover] = useState(false);
  // Rows wanted in all (store and History); "Show older" adds a page. This run only.
  const [wanted, setWanted] = useState(RECENT_PAGE);
  // History rows (the store does not know) to have loaded: set after each render from what the lists need.
  const [want, setWant] = useState(() => historyNeeded(side.top.length, RECENT_PAGE));
  const history = useHistoryTail(side.known, want, open);
  const all = useMemo(() => mergeRecent(side.top, history.rows, side.known), [side.top, history.rows, side.known]);
  // Settled, snoozed and archived chats leave the list (lib/triage.ts): to the folded lines at its end.
  const tri = useTriageSplit(all, side, digest, history, open);
  const entries = tri.main;
  const cut = recentCut(entries, wanted);
  const [settledOpen, setSettledOpen] = useState(false);
  const [settledShown, setSettledShown] = useState(FOLD_PAGE);
  const [snoozedOpen, setSnoozedOpen] = useState(false);
  const loadedUnknown = all.length - side.top.length;
  // Main list: enough History rows for `wanted` visible ones, but not past the auto-settle cutoff (all settled
  // there). The open Settled line: enough for its page.
  const mainHist = entries.reduce((n, e) => n + (e.from === "history" ? 1 : 0), 0);
  const mainWant = tri.pastCutoff ? 0 : historyNeeded(entries.length - mainHist, wanted) + (loadedUnknown - mainHist);
  const settledWant = settledOpen && settledShown > tri.settled.length ? loadedUnknown + (settledShown - tri.settled.length) : 0;
  const nextWant = Math.max(mainWant, settledWant);
  useEffect(() => setWant(nextWant), [nextWant]);
  // The chats open in a tab, by session.
  const openSig = useStore((s) =>
    s.tabs
      .flatMap((t) => leaves(t.root).map((l) => (l.target?.kind === "session" ? l.target.key : l.target?.kind === "chat" ? s.chatOwner[l.target.id] : l.target?.kind === "pty" ? s.ptyOwner[l.target.id] : null) ?? ""))
      .sort()
      .join("\n"),
  );
  const openKeys = useMemo(() => new Set(openSig.split("\n").filter(Boolean)), [openSig]);
  const lines: Line[] = useMemo(
    () => [...side.startingChats.map((c) => ({ kind: "chat" as const, key: `chat:${c.id}`, c })), ...side.starting.map((p) => ({ kind: "pty" as const, key: `pty:${p.id}`, p })), ...entries.filter((e, i) => i < cut || openKeys.has(e.key) || (e.from === "store" && (!!side.att.get(e.s)?.needs || side.att.get(e.s)?.status === "busy"))).map((e) => ({ kind: "entry" as const, key: e.key, e }))],
    [side.startingChats, side.starting, side.att, entries, cut, openKeys],
  );
  // Each chat once, in four groups: what needs you, what works, what is open or has just answered, then the rest. Order inside a
  // group is Recent's.
  const seen = useStore((s) => s.seen);
  const groupAt = (l: Line, now: number): Group => {
    if (l.kind === "chat") return l.c.state === "idle" ? "active" : "working";
    if (l.kind === "pty") return "working";
    if (l.e.from === "history") return openKeys.has(l.key) ? "active" : "rest";
    const s = l.e.s;
    const a = side.att.get(s)!;
    return groupFor({ needs: !!a.needs, status: a.status, jobsOnly: jobsOnly(s, a), open: openKeys.has(l.key), unseen: isUnseen(seen, l.key, seenAt(s)), last: s.last_event ?? s.updated }, now);
  };
  // One letter a row, so the list renders again only when a chat changes its group.
  const groupSig = useClock((now) => lines.map((l) => GROUPS.indexOf(groupAt(l, now))).join(""));
  const groups = new Map(lines.map((l, i) => [l.key, GROUPS[Number(groupSig[i])]]));
  const groupOf = (l: Line): Group => groups.get(l.key) ?? "rest";
  // Rows hold still under the pointer (useStableOrder); the new order lands when it leaves.
  const grouped = GROUPS.flatMap((g) => lines.filter((l) => groupOf(l) === g));
  const shown = useStableOrder(grouped, (l) => l.key, hover);
  const count = { needs: 0, working: 0, active: 0, rest: 0 };
  for (const l of lines) count[groupOf(l)]++;
  const [allJobs, setAllJobs] = useState<Record<string, boolean>>({});
  const laneRows = useLaneRows();

  const items: Item[] = [];
  // A heading goes before the first row of its group. Under the pointer the order holds still, so a row can change
  // its group in place; its heading follows once the pointer leaves.
  let last = -1;
  for (const l of shown) {
    const g = GROUPS.indexOf(groupOf(l));
    if (g > last) {
      last = g;
      if (count.needs + count.working + count.active > 0) items.push({ key: `group:${GROUPS[g]}`, el: <GroupHead group={GROUPS[g]} n={count[GROUPS[g]]} /> });
    }
    if (l.kind === "chat") {
      const c = l.c;
      const proj = c.project || c.cwd;
      items.push({
        key: l.key,
        el: <RecentRow selected={selected === l.key} onClick={() => useStore.getState().open({ kind: "chat", id: c.id })} project={proj} title={`New ${PROVIDER_NAME[c.provider]} chat`} status={c.state === "idle" ? "idle" : "starting"} provider={c.provider} age="now" path={pathOf(c.cwd)} />,
      });
    } else if (l.kind === "pty") {
      const p = l.p;
      items.push({
        key: l.key,
        el: <RecentRow selected={selected === l.key} onClick={() => useStore.getState().open({ kind: "pty", id: p.id })} project={p.project || p.cwd} title={`New ${p.provider} session`} status="starting" provider={p.provider} age="now" path={pathOf(p.cwd)} />,
      });
    } else if (l.e.from === "history") {
      items.push({ key: l.key, el: <HistoryLine r={l.e.r} /> });
    } else {
      const s = l.e.s;
      const key = l.key;
      const kids = side.children.get(s.id) ?? [];
      const lanes = lanesOf(laneRows, s);
      const liveKids = kids.some((k) => side.att.get(k)?.status !== "ended") || lanes.some((l) => l.state === "running");
      const kOpen = kidsOpen[key] ?? (liveKids || kids.some((k) => sessionKey(k) === selected) || lanes.some((l) => laneKey(l.id) === selected));
      items.push({ key, el: <RecentSessionRow s={s} att={side.att.get(s)!} selected={selected === key} auto={showAutomation && s.origin === "automation"} active={groupOf(l) === "active"} nest={kids.length || lanes.length ? (kOpen ? "open" : "closed") : undefined} /> });
      if (kOpen && kids.length) items.push(...childItems(key, projectOf(s) || s.cwd, kids, selected, digest, !!allJobs[key], (all) => setAllJobs((m) => ({ ...m, [key]: all }))));
      if (kOpen && lanes.length) items.push(...laneItems(projectOf(s) || s.cwd, lanes, selected));
    }
  }
  const slotKey = useMoveKeys(items.map((it) => it.key));
  const older = entries.length > cut || (history.more && !tri.pastCutoff);
  const empty = items.length === 0 && !history.more && tri.settled.length === 0 && tri.snoozed.length === 0;
  const foldRow = (e: Entry<Session, HistoryRow>, place: Place, until?: number | null) =>
    e.from === "store" ? (
      <RecentSessionRow s={e.s} att={side.att.get(e.s)!} selected={selected === e.key} auto={showAutomation && e.s.origin === "automation"} place={place} until={until} />
    ) : (
      <HistoryLine r={e.r} place={place} until={until} />
    );

  return (
    <>
      <div className="scroll min-h-0 flex-1 px-2 pb-3" onKeyDown={onKeyDown} onPointerEnter={() => setHover(true)} onPointerLeave={() => setHover(false)} data-recent-list>
        {!ready || (loading && items.length === 0) ? (
          <SidebarSkeleton />
        ) : empty ? (
          <div className="mx-1 mt-2 rounded-[10px] border border-dashed border-line px-3 py-4 text-center text-base text-dim">
            No sessions yet.
            <br />
            <button className="mt-1 font-medium text-fg hover:underline" onClick={() => useStore.getState().setSheet({ kind: "new" })}>
              Start one
            </button>
          </div>
        ) : (
          <div className="flex flex-col" data-recent-rows>
            <AnimatePresence initial={false}>
              {items.map((it) => (
                <Slot key={slotKey(it.key)}>{it.el}</Slot>
              ))}
            </AnimatePresence>
            {older && (
              <button
                type="button"
                data-nav
                data-show-older
                disabled={history.loading && entries.length <= cut}
                onClick={() => setWanted((w) => w + RECENT_PAGE)}
                title="Older sessions, from History"
                className={cx(disclosure, "mt-px w-full pl-[46px]")}
              >
                {history.loading && entries.length <= cut ? "Loading older sessions…" : "Show older"}
              </button>
            )}
            {tri.snoozed.length > 0 && (
              <Fold label="Snoozed" count={tri.snoozed.length} open={snoozedOpen} onToggle={() => setSnoozedOpen(!snoozedOpen)} data={{ "data-snoozed-line": String(tri.snoozed.length) }}>
                {tri.snoozed.map((x) => (
                  <Slot key={x.e.key}>{foldRow(x.e, "snoozed", x.until)}</Slot>
                ))}
              </Fold>
            )}
            {tri.count > 0 && (
              <Fold label="Settled" count={tri.count} open={settledOpen} onToggle={() => setSettledOpen(!settledOpen)} data={{ "data-settled-line": String(tri.count) }}>
                {tri.settled.slice(0, settledShown).map((x) => (
                  <Slot key={x.e.key}>{foldRow(x.e, x.place)}</Slot>
                ))}
                {(tri.settled.length > settledShown || (history.more && tri.count > tri.settled.length)) && (
                  <button key="more" type="button" data-nav data-settled-more onClick={() => setSettledShown((n) => n + FOLD_PAGE)} className={cx(disclosure, "mt-px w-full pl-[46px]")}>
                    {history.loading && settledShown > tri.settled.length ? "Loading…" : "Show more settled"}
                  </button>
                )}
              </Fold>
            )}
          </div>
        )}
      </div>
      <div className="shrink-0 px-2 empty:hidden">
        <OtherToolsLine />
      </div>
    </>
  );
}

const pathOf = (cwd: string) => shortPath(homeShort(cwd), "~");

// ---------- settled, snoozed, archived (lib/triage.ts) ----------

type Folded = { e: Entry<Session, HistoryRow>; place: Place; until?: number | null };

/** History's count of sessions older than the auto-settle cutoff (the Settled line stands for them too). */
function useOldTotal(cutoff: number | null, open: boolean): number | null {
  const [n, setN] = useState<number | null>(null);
  useEffect(() => {
    if (cutoff === null || !open) return;
    let live = true;
    api()
      .historyQuery({ to_ms: cutoff, limit: 1 })
      .then((p) => live && setN(p.total))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [cutoff, open]);
  return cutoff === null ? null : n;
}

/**
 * The list split by place: what stays in Recent, the Snoozed line (soonest back first) and the Settled line (newest
 * first; by hand or by auto-settle), archived ones nowhere. Chats in neither the store nor the loaded History rows are
 * listed from their mark's snapshot. Also keeps the marks of History rows in step, and the stored map bounded.
 */
function useTriageSplit(all: Entry<Session, HistoryRow>[], side: StoreSide, digest: ChatDigest, history: { rows: HistoryRow[]; more: boolean; ready: boolean }, open: boolean) {
  const { places } = useStorePlaces(digest);
  const marks = useTriage((t) => t.marks);
  const auto = useTriage((t) => t.auto);
  const minute = useMinute();
  const { rows, more, ready } = history;
  // On the hour, so the count below is asked again at most hourly.
  const cutoff = auto > 0 ? Math.floor((minute * 60_000 - auto * DAY) / HOUR) * HOUR : null;
  const oldTotal = useOldTotal(cutoff, open);
  const rowFacts = useMemo(() => new Map(rows.filter((r) => !side.known.has(r.key)).map((r) => [r.key, factsOfRow(r)])), [rows, side.known]);
  useEffect(() => reconcileTriage(rowFacts), [rowFacts]);
  useEffect(() => noteRows(rows), [rows]);
  useEffect(() => {
    if (!open) return;
    const have = new Set(rows.map((r) => r.key));
    const oldest = rows.reduce((m, r) => Math.min(m, r.last_ms), Infinity);
    pruneTriage((k) => side.known.has(k) || have.has(k), !ready ? null : more ? (Number.isFinite(oldest) ? oldest : null) : 0);
  }, [open, rows, side.known, ready, more]);

  return useMemo(() => {
    const t = Math.max(Date.now(), minute * 60_000);
    const main: Entry<Session, HistoryRow>[] = [];
    const settled: Folded[] = [];
    const snoozed: Folded[] = [];
    const old = new Set<string>();
    for (const e of all) {
      const place = e.from === "store" ? (places.get(e.key) ?? "recent") : placeOf(marks[e.key], rowFacts.get(e.key) ?? factsOfRow(e.r), t, auto);
      if (cutoff !== null && e.at < cutoff) old.add(e.key);
      if (place === "recent") main.push(e);
      else if (place === "snoozed") snoozed.push({ e, place, until: marks[e.key]?.until ?? null });
      else if (isSettled(place)) settled.push({ e, place });
    }
    for (const r of rows) if (cutoff !== null && r.last_ms < cutoff) old.add(r.key);
    const have = new Set(all.map((e) => e.key));
    for (const [key, m] of Object.entries(marks)) {
      if (have.has(key) || side.known.has(key)) continue;
      if (cutoff !== null && m.act < cutoff) old.add(key);
      if (m.k !== "settled" && m.k !== "snoozed") continue;
      const place = placeOf(m, { needs: false, busy: false, act: m.act }, t, auto);
      if (place !== m.k) continue;
      const e = { key, at: m.act, from: "history" as const, r: rowOfMark(key, m) };
      if (m.k === "snoozed") snoozed.push({ e, place, until: m.until ?? null });
      else settled.push({ e, place });
    }
    settled.sort((a, b) => b.e.at - a.e.at || (a.e.key < b.e.key ? -1 : 1));
    snoozed.sort((a, b) => (a.until ?? Infinity) - (b.until ?? Infinity) || b.e.at - a.e.at);
    const pastCutoff = cutoff !== null && rows.some((r) => !side.known.has(r.key) && r.last_ms < cutoff);
    const count = cutoff === null ? settled.length : settledCount(settled.length, oldTotal, old.size);
    return { main, settled, snoozed, count, pastCutoff };
  }, [all, places, marks, auto, minute, rows, rowFacts, side.known, cutoff, oldTotal]);
}

/** A folded line at the end of the list ("Snoozed 1", "Settled 214"): the `disclosure` style, opening in place. */
function Fold({ label, count, open, onToggle, data, children }: { label: string; count: number; open: boolean; onToggle: () => void; data: Record<string, string>; children: ReactNode }) {
  return (
    <div className="mt-px flex flex-col">
      <button type="button" data-nav {...data} aria-expanded={open} onClick={onToggle} className={cx(disclosure, "w-full gap-1.5 pl-[46px] pr-2.5")}>
        <span>{label}</span>
        <span className="tnum">{count}</span>
        <motion.span animate={{ rotate: open ? 90 : 0 }} transition={{ duration: reducedMotion() ? 0 : 0.18, ease }} className="ml-auto flex">
          <IChevron size={12} />
        </motion.span>
      </button>
      <AnimatePresence initial={false}>
        {open && (
          <motion.div key="rows" initial={{ height: 0, opacity: 0 }} animate={{ height: "auto", opacity: 1 }} exit={{ height: 0, opacity: 0 }} transition={{ duration: reducedMotion() ? 0 : 0.2, ease }} className="overflow-hidden">
            <div className="flex flex-col">
              <AnimatePresence initial={false}>{children}</AnimatePresence>
            </div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}

/** The row's one hover action: settle (a check), or for a settled row, back to Recent. */
function quickFor(place: Place, needs: boolean, sub: () => Subject): RowQuick | undefined {
  if (needs || place === "archived") return undefined;
  if (place === "settled" || place === "auto") return { kind: "back", run: () => bringBack(sub()) };
  return { kind: "settle", run: () => settle(sub()) };
}

// ---------- rows ----------

/**
 * One session in two lines: its project's creature (whose face says how the chat is doing), the title with its time,
 * and under it the project and what is happening now. The folder is in the tooltip.
 */
function RecentRow({
  selected,
  onClick,
  onAux,
  project,
  title,
  status,
  provider,
  age,
  path,
  line,
  ended,
  auto,
  missing,
  tip,
  mark,
  nest,
  doing,
  awake,
  data,
  quick,
}: {
  selected: boolean;
  onClick: () => void;
  /** Middle click: open in a new tab. */
  onAux?: () => void;
  project: string;
  title: string;
  status: UiStatus;
  provider: Provider;
  age: string;
  path: string;
  /** What it does now, or what it needs from the person; after the project's name. */
  line?: string | null;
  ended?: boolean;
  auto?: boolean;
  /** Its folder is gone (from History). */
  missing?: boolean;
  tip?: string | null;
  mark?: ReactNode;
  nest?: { open: boolean; onToggle: () => void };
  /** What the agent does now: its creature acts it out. */
  doing?: Mood;
  /** Its agent has answered and the chat is still active: its creature stays awake. */
  awake?: boolean;
  data?: Record<string, string | undefined>;
  /** The hover action at the right of the first line (settle, or back to Recent). */
  quick?: RowQuick;
}) {
  const name = folderName(project);
  const cmp = splitCompareTitle(title);
  const quickLabel = quick?.kind === "back" ? "Move back to Recent" : "Settle: done with this chat (E)";
  const mood: MarkMood = status === "needs" ? "needs" : status === "busy" || status === "starting" ? "working" : status === "idle" ? "new" : awake ? "waiting" : "asleep";
  return (
    <button
      type="button"
      data-nav
      data-recent-row
      data-row-selected={selected || undefined}
      {...data}
      onClick={onClick}
      onAuxClick={(e) => {
        if (e.button === 1 && onAux) {
          e.preventDefault();
          onAux();
        }
      }}
      title={[title, line, tip, `${name} · ${path}`, missing && "Its folder isn't there any more"].filter(Boolean).join(" · ")}
      aria-label={[title, name, statusLabel(status), line, tip].filter(Boolean).join(", ")}
      className={cx(
        "group relative flex w-full items-center gap-3 rounded-[13px] px-2.5 py-[8px] text-left transition-[background-color,box-shadow] duration-200",
        selected ? "bg-[var(--card)] shadow-[var(--shadow-lift)]" : "hover:bg-hover",
      )}
    >
      <CellMark project={project} size={26} mood={mood} doing={doing} className={cx("transition-opacity duration-150", nest && "group-hover:opacity-0", (auto || missing) && "opacity-60")} />
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="flex min-w-0 items-center gap-1.5">
          <span className={cx("min-w-0 flex-1 truncate text-base", selected ? "font-medium text-fg" : ended ? "text-fg/75 group-hover:text-fg" : "text-fg", auto && "opacity-80")}>{cmp ? cmp.head : title}</span>
          {cmp && <ModelTag model={cmp.model} />}
          <span className={cx("ml-1 flex shrink-0 items-center gap-1.5", quick && "group-hover:invisible")}>
            {mark}
            <span className={cx("tnum whitespace-nowrap text-small", status === "busy" ? "text-running-text" : "text-faint")}>{age}</span>
          </span>
        </span>
        <span className="flex min-w-0 items-center gap-1.5 text-small leading-[18px] text-faint">
          <span className={cx("truncate", line ? "max-w-[45%] shrink-0" : "min-w-0 flex-1")}>{name}</span>
          {line && <span className={cx("min-w-0 flex-1 truncate", status === "needs" ? "text-needs-text" : "text-dim")}>{line}</span>}
          {missing && (
            <span className="shrink-0 rounded-[4px] bg-[color-mix(in_oklab,var(--busy)_16%,transparent)] px-1 text-micro font-medium text-busy-text" data-recent-missing>
              folder gone
            </span>
          )}
          {auto && <AutoTag />}
          {cmp && <CompareTag />}
          <ProviderMark provider={provider} size={12} className="shrink-0 opacity-70" />
        </span>
      </span>
      {nest && (
        <span
          role="button"
          tabIndex={-1}
          aria-label={nest.open ? "Hide agents and jobs" : "Show agents and jobs"}
          aria-expanded={nest.open}
          title={nest.open ? "Hide agents and jobs" : "Show agents and jobs"}
          data-nest-toggle
          onClick={(e) => {
            e.stopPropagation();
            nest.onToggle();
          }}
          className="absolute left-[13px] top-1/2 -mt-[10px] flex size-[20px] items-center justify-center rounded-[6px] text-faint opacity-0 transition-[opacity,background-color,color] duration-150 hover:bg-press hover:text-fg group-hover:opacity-100"
        >
          <motion.span animate={{ rotate: nest.open ? 90 : 0 }} transition={{ duration: 0.18, ease }} className="flex">
            <IChevron size={13} />
          </motion.span>
        </span>
      )}
      {quick && (
        <span
          role="button"
          tabIndex={-1}
          aria-label={quickLabel}
          title={quickLabel}
          data-settle={quick.kind}
          onClick={(e) => {
            e.stopPropagation();
            e.preventDefault();
            quick.run();
          }}
          onDoubleClick={(e) => e.stopPropagation()}
          className="absolute right-[6px] top-[6px] flex size-[22px] items-center justify-center rounded-[6px] text-faint opacity-0 transition-[opacity,background-color,color] duration-150 hover:bg-press hover:text-fg group-hover:opacity-100"
        >
          {quick.kind === "back" ? <IBack size={13} /> : <ICheck size={13} />}
        </span>
      )}
    </button>
  );
}

type RowQuick = { kind: "settle" | "back"; run: () => void };

/** `place`: where the row is listed (Recent, or a folded line); `until`: a snoozed row's wake time (null: when it needs you). */
type SessionRowProps = { s: Session; att: Attention; selected: boolean; auto?: boolean; nest?: "open" | "closed"; place?: Place; until?: number | null; active?: boolean };
const sameRow = (a: SessionRowProps, b: SessionRowProps) =>
  a.s === b.s && a.selected === b.selected && a.auto === b.auto && a.nest === b.nest && a.place === b.place && a.until === b.until && a.active === b.active && sameAttention(a.att, b.att);

const RecentSessionRow = memo(function RecentSessionRow({ s, att, selected, auto, nest, place = "recent", until, active }: SessionRowProps) {
  countRender("Sidebar.RecentRow");
  const open = useStore((st) => st.open);
  const setKidsOpen = useStore((st) => st.setKidsOpen);
  const key = sessionKey(s);
  // The age re-renders the row only when its text changes. A snoozed row shows when it comes back instead.
  const age = useClock((now) => (place === "snoozed" ? untilShort(until, now) : shortAge(s.last_event ?? s.updated, now)));
  const unseen = useUnseen(s);
  // CHAT_SPEC "Usage limits": a chat waiting for its plan's limit to reset reads as waiting, "resumes 21:19" where the age goes.
  const resumes = useClock((now) => (s.chat == null ? null : limitStatusWord(useStore.getState().chatInfos[s.chat]?.limit, now)));
  // Only a shell still runs: the row says so, but the agent is done.
  const answered = jobsOnly(s, att);
  const status = resumes && !att.needs ? "ended" : att.needs ? "needs" : (att.status === "idle" || answered) && !unseen ? "ended" : answered ? "idle" : att.status;
  const edit = useTitleEdit(s);
  // What it does now, in words; how long this turn has run stands where the age does.
  const busy = status === "busy";
  const cur = busy && !att.background && s.current && !isThinking(s.current) ? stepParts(s.current) : null;
  const line = att.needs ?? (busy ? (att.background ?? (cur ? [cur.name, cur.detail && shortDetail(cur.detail)].filter(Boolean).join(" ") : "Thinking")) : answered ? att.background : null);
  const turnStart = useChats((st) => turnBegan(s.chat != null ? st.chats[s.chat] : null, !!att.background, s.tokens?.turn_start));
  const awake = !resumes && !!active;
  const ran = useClock((now) => (busy && turnStart !== null ? workingFor(now - turnStart) : null));
  const tip = [att.needs ?? att.background, resumes && `Usage limit reached; ${resumes}`, titleWas(s)].filter(Boolean).join(" · ") || null;
  return (
    <div className="relative" onDoubleClick={edit.start} onContextMenu={edit.onContextMenu}>
      <RecentRow
        selected={selected}
        onClick={() => open({ kind: "session", key })}
        onAux={() => open({ kind: "session", key }, { newTab: true })}
        project={projectOf(s) || s.cwd}
        title={displayTitle(s)}
        status={status}
        provider={s.provider}
        age={ran ?? resumes ?? age}
        line={line}
        doing={busy ? doingOf(s, !!att.background) : undefined}
        awake={awake}
        path={pathOf(s.cwd)}
        ended={att.status === "ended"}
        auto={auto}
        tip={tip}
        nest={nest ? { open: nest === "open", onToggle: () => setKidsOpen(key, nest !== "open") } : undefined}
        mark={<OverlapMark sessionKey={key} />}
        quick={quickFor(place, !!att.needs, () => subjectOfSession(s, att))}
        data={{ "data-session-row": key, "data-limit-resumes": resumes ?? undefined, "data-needs": att.needs ? "1" : undefined, "data-origin": s.origin ?? "user", "data-background": att.background ?? undefined, "data-title-source": s.name?.source, "data-place": place, "data-snooze": place === "snoozed" ? String(until ?? "needs") : undefined }}
      />
      {edit.editing && <TitleInput s={s} onDone={edit.stop} className="absolute left-[46px] right-2 top-[7px] h-[22px] text-base" />}
    </div>
  );
}, sameRow);

const reveal = (path: string) => void api().attachReveal(path).catch(() => {});
const makeFolder = (cwd: string) =>
  void api()
    .historyMakeFolder(cwd)
    .then(() => useStore.getState().toast("Folder made again", "info"))
    .catch((e) => useStore.getState().toast(String(e), "error"));

/** An older session from History, in the same row; opening it does what History's rows do. */
const HistoryLine = memo(function HistoryLine({ r, place = "recent", until }: { r: HistoryRow; place?: Place; until?: number | null }) {
  countRender("Sidebar.RecentHistoryRow");
  const age = useClock((now) => (place === "snoozed" ? untilShort(until, now) : shortAge(r.last_ms, now)));
  const [opening, setOpening] = useState(false);
  const go = (newTab: boolean) => {
    setOpening(true);
    void openHistoryRow(r, { newTab }).finally(() => setOpening(false));
  };
  return (
    <div className="relative" onContextMenu={onContext(() => [...triageMenu(subjectOfRow(r)), "-", ...historyMenu({ row: r, open: go, reveal, makeFolder })])}>
      <RecentRow
        selected={false}
        onClick={() => go(false)}
        onAux={() => go(true)}
        project={r.project || r.cwd}
        title={r.title || stripPreamble(r.prompt) || folderName(r.cwd)}
        status={opening ? "starting" : "ended"}
        provider={r.provider}
        age={age}
        path={pathOf(r.cwd)}
        ended
        missing={r.missing}
        tip={r.missing ? null : r.via ? `last in ${r.via}` : null}
        quick={quickFor(place, false, () => subjectOfRow(r))}
        data={{ "data-session-row": r.key, "data-from-history": "", "data-origin": "user", "data-place": place, "data-snooze": place === "snoozed" ? String(until ?? "needs") : undefined }}
      />
    </div>
  );
});
