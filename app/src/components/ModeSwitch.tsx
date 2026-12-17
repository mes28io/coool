// The Code / Design switch in the title bar, right of the tabs (APP_SPEC "Design mode"). Same look as the session
// header's SegmentedMode, sized for the 44px bar; the thumb glides between the two.

import { motion } from "motion/react";
import { useId } from "react";
import { useDesign } from "../lib/design/store";
import { useStore, type AppMode } from "../store";
import { ICode, IDesign } from "./icons";
import { cx, spring } from "./primitives";

const OPTS: { v: AppMode; label: string; icon: typeof ICode; title: string }[] = [
  { v: "code", label: "Code", icon: ICode, title: "Code mode: chats, terminals and panels (⌘⇧D)" },
  { v: "design", label: "Design", icon: IDesign, title: "Design mode: the canvas for this chat (⌘⇧D)" },
];

export function ModeSwitch({ className }: { className?: string }) {
  const mode = useStore((s) => s.appMode);
  const setMode = useStore((s) => s.setAppMode);
  const uid = useId();
  // An agent changed a design the person hasn't looked at yet: a dot on Design (it was on the header button before).
  const unseen = useDesign((s) => Object.keys(s.unseen).length > 0);
  return (
    <div role="radiogroup" aria-label="Mode" data-mode-switch={mode} className={cx("relative inline-flex h-[28px] shrink-0 rounded-[9px] bg-[color-mix(in_oklab,var(--dim)_12%,transparent)] p-[2px]", className)}>
      {OPTS.map((o) => {
        const on = o.v === mode;
        return (
          <button
            key={o.v}
            type="button"
            role="radio"
            aria-checked={on}
            data-mode={o.v}
            title={o.v === "design" && unseen && mode !== "design" ? "Design mode: the agent changed a design (⌘⇧D)" : o.title}
            onClick={() => setMode(o.v)}
            className={cx(
              "relative z-0 flex items-center gap-1.5 rounded-[7px] px-2.5 text-small font-medium outline-none transition-colors duration-150 focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_60%,transparent)]",
              on ? "text-fg" : "text-dim hover:text-fg",
            )}
          >
            {on && (
              <motion.span
                layoutId={`mode-thumb-${uid}`}
                layoutDependency={mode}
                className="absolute inset-0 -z-10 rounded-[7px] bg-raised shadow-[0_1px_2px_rgb(0_0_0/0.12),0_0_0_0.5px_var(--border)]"
                transition={spring}
              />
            )}
            <o.icon size={14} />
            {o.label}
            {o.v === "design" && unseen && mode !== "design" && <span className="breathe absolute right-[3px] top-[3px] size-[6px] rounded-full bg-[var(--status-running)] ring-2 ring-[var(--bg)]" data-design-busy aria-hidden />}
          </button>
        );
      })}
    </div>
  );
}
