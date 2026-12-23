// The agents at work on this canvas, top left (APP_SPEC "Agents at work on the canvas"): who, in which colour, doing
// what; a click glides the canvas to where that agent works. Shown when there is more than one, or when the only one
// works outside the part of the canvas on screen or on another page (the floating chat says the rest).

import { AnimatePresence, motion } from "motion/react";
import { colourOf, cursorPage, useAgents, type Cursor } from "../../lib/design/presence";
import { useCams } from "../../lib/design/store";
import type { DesignAgent } from "../../lib/design/agents";
import type { Doc } from "../../lib/design/types";
import { useStore } from "../../store";
import { cx } from "../primitives";
import { agentCol } from "./AgentCursors";
import { DEF_CAM } from "./camPlace";

const outside = (c: Cursor | undefined, cam: { x: number; y: number; zoom: number }, size: { w: number; h: number } | undefined) => {
  if (!c || !size || !(size.w > 0)) return false;
  const x = (c.x - cam.x) * cam.zoom;
  const y = (c.y - cam.y) * cam.zoom;
  return x < 0 || y < 0 || x > size.w || y > size.h;
};

export function AgentStrip({ agents, path, doc, page, camKey, size, inset, onGo }: { agents: DesignAgent[]; path: string; doc: Doc; page: string; camKey: string; size: { w: number; h: number } | undefined; inset: number; onGo: (at: { x: number; y: number }, page: string) => void }) {
  const cursors = useAgents((s) => s.cursors[path]);
  // Which agents are out of view, as one string: panning re-renders this only when that changes.
  const pageOf = (c: Cursor | undefined) => (c && cursorPage(doc, c)) ?? page;
  const away = useCams((s) => agents.filter((a) => pageOf(cursors?.[a.key]) !== page || outside(cursors?.[a.key], s.cams[camKey] ?? DEF_CAM, size)).map((a) => a.key).join(" "));
  const off = new Set(away.split(" "));
  const shown = agents.length > 1 ? agents : agents.filter((a) => off.has(a.key));
  return (
    <div className="pointer-events-none absolute z-[6] flex max-w-[280px] flex-col items-start gap-1.5" style={{ left: 12 + inset, top: 12 + inset }} data-design-agents={shown.length}>
      <AnimatePresence initial={false}>
        {shown.map((a) => {
          const at = cursors?.[a.key];
          const tint = agentCol(colourOf({ name: a.name, provider: a.provider, chat: a.chat, sub: a.sub }));
          return (
            <motion.button
              key={a.key}
              type="button"
              layout="position"
              initial={{ opacity: 0, x: -6 }}
              animate={{ opacity: 1, x: 0 }}
              exit={{ opacity: 0, x: -6, transition: { duration: 0.15 } }}
              transition={{ duration: 0.22, ease: [0.22, 0.8, 0.3, 1] }}
              // A helper that asks something is answered in its own chat.
              onClick={() => (a.needs ? useStore.getState().open({ kind: "chat", id: a.chat }) : at && onGo(at, pageOf(at)))}
              title={a.needs ? `Open ${a.name} to answer` : `Go to ${a.name}`}
              className="pointer-events-auto flex h-7 max-w-full items-center gap-2 rounded-full border border-hairline bg-raised pl-2.5 pr-3 text-[12px] leading-none text-fg shadow-[0_1px_2px_rgb(0_0_0/0.08),0_2px_8px_-2px_rgb(0_0_0/0.12)] outline-none transition-colors duration-150 hover:bg-hover focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_60%,transparent)]"
              data-design-agent={a.key}
            >
              <span className={cx("size-2 shrink-0 rounded-full", a.busy && "breathe")} style={{ background: a.needs ? "var(--status-needs)" : tint }} aria-hidden />
              <span className="max-w-[130px] shrink-0 truncate font-medium leading-[16px]">{a.name}</span>
              <span className="min-w-0 truncate leading-[16px] text-dim">{a.step}</span>
            </motion.button>
          );
        })}
      </AnimatePresence>
    </div>
  );
}
