// What the person picked in the chat's 3D panel, above its composer (APP_SPEC "3D panel (Davids View)"): the
// selection as one chip ("Tree_Pine.012 +3") and one chip per pin ("① (2.4, −1.0, 0.0)"), each with ×. They go with
// the next message as a `<view3d …/>` line (lib/view3dRules.ts) and clear once it is sent.

import { AnimatePresence, motion } from "motion/react";
import { setPick, useView3dPicks } from "../lib/view3d";
import { pinChip, selectionChip } from "../lib/view3dRules";
import { IClose, ICube } from "./icons";
import { ease } from "./primitives";

function Chip({ label, title, onRemove, mark }: { label: string; title: string; onRemove: () => void; mark: string }) {
  return (
    <motion.span
      layout
      initial={{ opacity: 0, scale: 0.9 }}
      animate={{ opacity: 1, scale: 1 }}
      exit={{ opacity: 0, scale: 0.9, transition: { duration: 0.12 } }}
      transition={{ type: "spring", stiffness: 620, damping: 40 }}
      className="inline-flex h-[24px] max-w-[260px] items-center gap-1 rounded-[8px] bg-[color-mix(in_oklab,var(--dim)_11%,transparent)] pl-1.5 pr-0.5 text-small text-fg"
      title={title}
      data-view3d-chip={mark}
    >
      <ICube size={12} className="shrink-0 text-dim" />
      <span className="min-w-0 truncate font-mono text-mono-small">{label}</span>
      <button type="button" aria-label={`Remove ${label}`} onClick={onRemove} className="flex size-[18px] shrink-0 items-center justify-center rounded-[5px] text-dim hover:bg-hover hover:text-fg" data-view3d-chip-remove={mark}>
        <IClose size={10} />
      </button>
    </motion.span>
  );
}

export function View3dChips({ chat }: { chat: number }) {
  const pick = useView3dPicks((s) => s.byChat[chat]);
  const sel = pick?.selection ?? [];
  const pins = pick?.pins ?? [];
  const any = sel.length > 0 || pins.length > 0;
  return (
    <AnimatePresence initial={false}>
      {any && (
        <motion.div key="v3d" initial={{ height: 0, opacity: 0 }} animate={{ height: "auto", opacity: 1 }} exit={{ height: 0, opacity: 0 }} transition={{ duration: 0.2, ease }} className="overflow-hidden" data-view3d-chips={sel.length + pins.length}>
          <div className="flex flex-wrap items-center gap-1.5 px-3.5 pt-3">
            <AnimatePresence initial={false} mode="popLayout">
              {sel.length > 0 && (
                <Chip key="sel" mark="selection" label={selectionChip(sel)} title={`Selected in the 3D view: ${sel.map((o) => o.name).join(", ")}. Goes with your next message.`} onRemove={() => setPick(chat, (p) => ({ ...p, selection: [] }))} />
              )}
              {pins.map((p) => (
                <Chip key={`pin${p.n}`} mark={`pin${p.n}`} label={pinChip(p)} title="A pin in the 3D view (world metres). Goes with your next message." onRemove={() => setPick(chat, (x) => ({ ...x, pins: x.pins.filter((y) => y.n !== p.n) }))} />
              ))}
            </AnimatePresence>
          </div>
        </motion.div>
      )}
    </AnimatePresence>
  );
}
