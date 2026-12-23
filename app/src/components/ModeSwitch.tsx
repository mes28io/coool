// The Code / Design switch in the title bar, right of the tabs (APP_SPEC "Design mode"): a compact segmented pair of
// icons (tooltips and labels name them), the session header's SegmentedMode look; the thumb glides between the two.

import { useDesign } from "../lib/design/store";
import { designChat, useStore, type AppMode } from "../store";
import { ICode, IDesign } from "./icons";
import { cx } from "./primitives";

const OPTS: { v: AppMode; label: string; icon: typeof ICode; title: string }[] = [
  { v: "code", label: "Code", icon: ICode, title: "Code (⌘⇧D)" },
  { v: "design", label: "Design", icon: IDesign, title: "Design (⌘⇧D)" },
];

export function ModeSwitch({ className }: { className?: string }) {
  const mode = useStore((s) => s.appMode);
  const setMode = useStore((s) => s.setAppMode);
  // This chat's agent changed a design the person hasn't looked at yet: a dot on Design.
  const chat = useStore(designChat);
  const unseen = useDesign((s) => chat !== null && !!s.unseen[chat]);
  return (
    <div role="radiogroup" aria-label="Mode" data-mode-switch={mode} className={cx("relative inline-flex h-[28px] shrink-0 rounded-[9px] bg-[color-mix(in_oklab,var(--dim)_12%,transparent)] p-[2px]", className)}>
      {/* One thumb that slides under the current icon (a plain transform: no layout animation to get stuck mid-way). */}
      <span
        aria-hidden
        className="pointer-events-none absolute left-[2px] top-[2px] h-[24px] w-[30px] rounded-[7px] bg-raised shadow-[0_1px_2px_rgb(0_0_0/0.12),0_0_0_0.5px_var(--border)] transition-transform duration-200 ease-[cubic-bezier(0.22,0.8,0.3,1)] motion-reduce:transition-none"
        style={{ transform: `translateX(${mode === "design" ? 30 : 0}px)` }}
      />
      {OPTS.map((o) => {
        const on = o.v === mode;
        return (
          <button
            key={o.v}
            type="button"
            role="radio"
            aria-checked={on}
            aria-label={o.label}
            data-mode={o.v}
            title={o.v === "design" && unseen && mode !== "design" ? "Design: the agent changed a design (⌘⇧D)" : o.title}
            onClick={() => setMode(o.v)}
            className={cx(
              "relative z-[1] flex w-[30px] items-center justify-center rounded-[7px] outline-none transition-colors duration-150 focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_60%,transparent)]",
              on ? "text-fg" : "text-dim hover:text-fg",
            )}
          >
            <o.icon size={16} />
            {o.v === "design" && unseen && mode !== "design" && <span className="breathe absolute right-[3px] top-[3px] size-[6px] rounded-full bg-[var(--status-running)] ring-2 ring-[var(--bg)]" data-design-busy aria-hidden />}
          </button>
        );
      })}
    </div>
  );
}
