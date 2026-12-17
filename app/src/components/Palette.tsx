import { AnimatePresence, motion } from "motion/react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { displayTitle, folderName, homeShort, matchPrevious, previousTitles, projectOf } from "../lib/format";
import { sessionKey } from "../lib/types";
import { seenAt, isUnseen, leaves, resolveTarget, useStore } from "../store";
import { askRestart, openChatInTerminal } from "../lib/actions";
import { api } from "../lib/backend";
import { useChats } from "../lib/chat";
import { PROVIDER_CAPS } from "../lib/providers";
import { useOpenWithName } from "../lib/prefs";
import { openOnboarding } from "../lib/onboarding";
import { ICode, IDesign, IFolder, IGauge, IGear, IGrid, IMoon, IRefresh, ISpark, IPlus, ISearch, ISplitDown, ISplitRight, IStop, ISun, ITerminal } from "./icons";
import { cx, ease, Kbd, ProviderMark, StatusDot } from "./primitives";
import { askStop } from "./SessionView";
import { score } from "../lib/fuzzy";
import { byAgent, dayLabel, openHistoryRow, type HistoryRow } from "../lib/history";
import { IClock } from "./icons";

interface Item {
  id: string;
  group: "Sessions" | "History" | "Projects" | "Actions";
  label: string;
  hint?: string;
  /** Other names it is found by: a session's previous titles (CHAT_SPEC "Session titles"). */
  also?: string[];
  icon: ReactNode;
  keys?: string[];
  run: () => void;
}

export function Palette() {
  const open = useStore((s) => s.palette);
  const setPalette = useStore((s) => s.setPalette);
  return (
    <AnimatePresence>
      {open && (
        <motion.div
          key="pal"
          className="fixed inset-0 z-50 flex justify-center pt-[12vh]"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0, transition: { duration: 0.12 } }}
          transition={{ duration: 0.16 }}
        >
          <div className="absolute inset-0 bg-[var(--backdrop)] backdrop-blur-[2px]" onMouseDown={() => setPalette(false)} />
          <PaletteBody onClose={() => setPalette(false)} />
        </motion.div>
      )}
    </AnimatePresence>
  );
}

function PaletteBody({ onClose }: { onClose: () => void }) {
  const [q, setQ] = useState("");
  const [sel, setSel] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const st = useStore();
  const openWith = useOpenWithName();
  // Past sessions found by their words (lib/history.ts): any age, wherever they ran.
  const [hist, setHist] = useState<HistoryRow[]>([]);
  useEffect(() => {
    const t = q.trim();
    if (t.length < 2) {
      setHist([]);
      return;
    }
    let dead = false;
    const timer = setTimeout(() => {
      api()
        .historyQuery({ text: t, limit: 6 })
        .then((p) => !dead && setHist(p.rows))
        .catch(() => {});
    }, 120);
    return () => {
      dead = true;
      clearTimeout(timer);
    };
  }, [q]);

  const items = useMemo<Item[]>(() => {
    const done = (f: () => void) => () => {
      onClose();
      f();
    };
    const out: Item[] = [];
    for (const s of st.sessions) {
      out.push({
        id: `s:${sessionKey(s)}`,
        group: "Sessions",
        label: displayTitle(s),
        also: previousTitles(s),
        hint: byAgent(s) ? `${folderName(projectOf(s))} · started by an agent` : folderName(projectOf(s)),
        icon: (
          <span className="flex items-center gap-1.5">
            <StatusDot status={s.status === "idle" && !isUnseen(st.seen, sessionKey(s), seenAt(s)) ? "ended" : s.status} size={7} />
            <ProviderMark provider={s.provider} size={13} />
          </span>
        ),
        run: done(() => st.open({ kind: "session", key: sessionKey(s) })),
      });
    }
    const seen = new Set<string>();
    for (const s of st.sessions) {
      const proj = projectOf(s);
      if (!proj || seen.has(proj)) continue;
      seen.add(proj);
      out.push({
        id: `p:${proj}`,
        group: "Projects",
        label: `New session in ${folderName(proj)}`,
        hint: homeShort(proj),
        icon: <IFolder size={16} />,
        run: done(() => st.setSheet({ kind: "new", cwd: proj })),
      });
      // Settings > General > "Open files and folders in".
      out.push({
        id: `o:${proj}`,
        group: "Projects",
        label: `Open ${folderName(proj)} in ${openWith}`,
        hint: homeShort(proj),
        icon: <IFolder size={16} />,
        run: done(() => void api().openPath(proj).catch((e) => st.toast(String(e), "error"))),
      });
    }
    const tab = st.tabs.find((t) => t.id === st.activeTab);
    const leaf = tab ? leaves(tab.root).find((l) => l.id === tab.focus) : undefined;
    const r = resolveTarget(leaf?.target ?? null, st);
    out.push(
      { id: "a:new", group: "Actions", label: "New session", icon: <IPlus size={16} />, keys: ["⌘", "T"], run: done(() => st.setSheet({ kind: "new" })) },
      { id: "a:history", group: "Actions", label: "History", hint: "Every past session, wherever it ran", icon: <IClock size={16} />, keys: ["⌘", "Y"], run: done(() => st.openHistory()) },
      { id: "a:design", group: "Actions", label: "Design mode", hint: st.appMode === "design" ? "You are here" : "The canvas for the focused chat", icon: <IDesign size={16} />, keys: ["⌘", "⇧", "D"], run: done(() => st.setAppMode("design")) },
      { id: "a:code", group: "Actions", label: "Code mode", hint: st.appMode === "code" ? "You are here" : "Chats, terminals and panels", icon: <ICode size={16} />, keys: ["⌘", "⇧", "D"], run: done(() => st.setAppMode("code")) },
      { id: "a:usage", group: "Actions", label: "Show usage", icon: <IGauge size={16} />, run: done(() => st.openSettings("usage")) },
      { id: "a:home", group: "Actions", label: "Home", icon: <IGrid size={16} />, run: done(() => st.activate(null)) },
      { id: "a:onboarding", group: "Actions", label: "Show onboarding again", hint: "Project folder, notifications, open at login", icon: <ISpark size={16} />, run: done(openOnboarding) },
      { id: "a:settings", group: "Actions", label: "Settings", hint: "General, notifications, appearance, shortcuts, providers, devices, storage", icon: <IGear size={16} />, keys: ["⌘", ","], run: done(() => st.openSettings()) },
      {
        id: "a:theme",
        group: "Actions",
        label: `Switch to ${st.theme === "dark" ? "light" : "dark"} theme`,
        icon: st.theme === "dark" ? <ISun size={16} /> : <IMoon size={16} />,
        keys: ["⌘", "⇧", "L"],
        run: done(() => st.toggleTheme()),
      },
    );
    if (tab) {
      out.push(
        { id: "a:sr", group: "Actions", label: "Split right", icon: <ISplitRight size={16} />, keys: ["⌘", "\\"], run: done(() => st.split("row")) },
        { id: "a:sd", group: "Actions", label: "Split down", icon: <ISplitDown size={16} />, keys: ["⌘", "⇧", "\\"], run: done(() => st.split("col")) },
      );
    }
    const live = r.session ? r.session.status !== "ended" : !!r.starting || r.chat !== null;
    const label = r.session ? displayTitle(r.session) : "this session";
    if (r.chat !== null) {
      const chatId = r.chat;
      const provider = useChats.getState().chats[chatId]?.provider ?? r.session?.provider;
      if (!provider || PROVIDER_CAPS[provider].terminal)
        out.push({ id: "a:term", group: "Actions", label: `Open "${label}" in terminal`, icon: <ITerminal size={16} />, run: done(() => openChatInTerminal(chatId, r.session)) });
      // CHAT_SPEC "Restart": the CLI starts again on this conversation (settings, MCP, instructions read again).
      out.push({ id: "a:restart", group: "Actions", label: "Restart this chat", hint: "Starts the CLI again on this conversation: it reads its settings, MCP and instructions again", icon: <IRefresh size={16} />, run: done(() => askRestart(chatId)) });
    }
    if (live && (r.pty !== null || r.session?.pid || r.chat !== null)) {
      out.push({
        id: "a:stop",
        group: "Actions",
        label: `Stop "${label}"`,
        icon: <IStop size={16} />,
        run: done(() => askStop(r.session, r.pty !== null && st.ptys[r.pty]?.running ? r.pty : null, label, r.chat)),
      });
    }
    return out;
  }, [st, onClose, openWith]);

  const shown = useMemo(() => {
    const scored = items
      .map((it) => {
        // A previous title matches a little below the current one; the row then says which name it found.
        const s = Math.max(score(q, it.label), score(q, it.hint ?? "") * 0.7);
        const was = matchPrevious(q, it.also ?? [], s, score);
        return was ? { it: { ...it, hint: `was: ${was.title}` }, s: was.score } : { it, s };
      })
      .filter((x) => x.s > 0);
    if (q) scored.sort((a, b) => b.s - a.s);
    const order = { Sessions: 0, History: 1, Actions: 2, Projects: 3 } as const;
    const res = q ? scored.map((x) => x.it) : scored.map((x) => x.it).sort((a, b) => order[a.group] - order[b.group]);
    if (!q.trim()) return res.slice(0, 40);
    // Then what the words find in past sessions (those not listed above already), and the full search.
    const listed = new Set(useStore.getState().sessions.map((s) => sessionKey(s)));
    const done = (f: () => void) => () => {
      onClose();
      f();
    };
    const past: Item[] = hist
      .filter((r) => !listed.has(r.key))
      .map((r) => ({
        id: `h:${r.key}`,
        group: "History" as const,
        label: r.title,
        hint: `${folderName(r.project || r.cwd)} · ${dayLabel(r.last_ms)}`,
        icon: (
          <span className="flex items-center gap-1.5">
            <IClock size={12} className="text-faint" />
            <ProviderMark provider={r.provider} size={13} />
          </span>
        ),
        run: done(() => void openHistoryRow(r)),
      }));
    const all: Item = { id: "h:all", group: "History", label: `Search all history for “${q.trim()}”`, icon: <ISearch size={16} />, run: done(() => useStore.getState().openHistory({ text: q.trim() })) };
    return [...res.slice(0, 40 - past.length - 1), ...past, all];
  }, [items, q, hist, onClose]);

  useEffect(() => setSel(0), [q]);
  useEffect(() => {
    list.current?.querySelector(`[data-i="${sel}"]`)?.scrollIntoView({ block: "nearest" });
  }, [sel]);

  let lastGroup = "";
  return (
    <motion.div
      initial={{ opacity: 0, y: -10, scale: 0.98 }}
      animate={{ opacity: 1, y: 0, scale: 1 }}
      exit={{ opacity: 0, y: -6, scale: 0.985, transition: { duration: 0.12 } }}
      transition={{ duration: 0.2, ease }}
      className="relative flex h-fit max-h-[min(520px,70vh)] w-[600px] max-w-[calc(100vw-32px)] flex-col overflow-hidden rounded-[18px] border border-line bg-raised shadow-pop"
    >
      <div className="flex items-center gap-2.5 border-b border-hairline px-4">
        <ISearch size={17} className="text-dim" />
        <input
          autoFocus
          value={q}
          onChange={(e) => setQ(e.target.value)}
          placeholder="Jump to a session or project, search history, or run a command…"
          onKeyDown={(e) => {
            if (e.key === "ArrowDown") {
              e.preventDefault();
              setSel((v) => Math.min(shown.length - 1, v + 1));
            } else if (e.key === "ArrowUp") {
              e.preventDefault();
              setSel((v) => Math.max(0, v - 1));
            } else if (e.key === "Enter") {
              e.preventDefault();
              shown[sel]?.run();
            } else if (e.key === "Escape") {
              e.preventDefault();
              onClose();
            }
          }}
          className="h-[56px] flex-1 bg-transparent text-base outline-none placeholder:text-faint"
        />
        <Kbd>esc</Kbd>
      </div>
      <div ref={list} className="scroll min-h-0 flex-1 p-1.5">
        {shown.length === 0 && <div className="px-3 py-8 text-center text-base text-dim">Nothing matches “{q}”</div>}
        {shown.map((it, i) => {
          const header = (!q || it.group === "History") && it.group !== lastGroup;
          lastGroup = it.group;
          return (
            <div key={it.id}>
              {header && <div className="px-2.5 pb-1 pt-2.5 font-mono text-micro font-semibold uppercase tracking-[0.06em] text-faint">{it.group}</div>}
              <button
                type="button"
                data-i={i}
                data-palette-item={it.id}
                onMouseMove={() => sel !== i && setSel(i)}
                onClick={it.run}
                className={cx("relative flex h-[36px] w-full items-center gap-2.5 rounded-[10px] px-2.5 text-left text-base", i === sel ? "text-fg" : "text-fg/85")}
              >
                {i === sel && <motion.span layoutId="pal-sel" transition={{ type: "spring", stiffness: 700, damping: 45 }} className="absolute inset-0 rounded-[8px] bg-hover" />}
                <span className="relative flex w-[30px] shrink-0 items-center text-dim">{it.icon}</span>
                <span className="relative min-w-0 flex-1 truncate">{it.label}</span>
                {it.hint && <span className="relative max-w-[40%] shrink-0 truncate text-small text-faint">{it.hint}</span>}
                {it.keys && (
                  <span className="relative flex shrink-0 gap-0.5">
                    {it.keys.map((k) => (
                      <Kbd key={k}>{k}</Kbd>
                    ))}
                  </span>
                )}
              </button>
            </div>
          );
        })}
      </div>
    </motion.div>
  );
}
