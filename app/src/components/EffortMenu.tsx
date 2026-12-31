// CHAT_SPEC "Effort": the composer's effort menu. The levels are the ones the CLI lists for the chat's model.

import { useEffect, useState } from "react";
import { type Effort, effortHint, effortLabel } from "../lib/effort";
import { cx } from "./primitives";
import { Switch } from "./settings/ui";

/** The level as rising bars, one per level the model has (at most five). */
export function EffortBars({ effort }: { effort: Effort }) {
  const n = Math.min(5, effort.levels.length);
  if (n < 2) return null;
  const at = effort.level ? effort.levels.indexOf(effort.level) : -1;
  const lit = Math.ceil(((at + 1) / effort.levels.length) * n);
  return (
    <svg width={n * 3.5 - 1.5} height="12" viewBox={`0 0 ${n * 3.5 - 1.5} 12`} aria-hidden className="shrink-0">
      {Array.from({ length: n }, (_, i) => {
        const h = 4 + (8 * i) / (n - 1);
        return <rect key={i} x={i * 3.5} y={12 - h} width="2" height={h} rx="1" fill="currentColor" opacity={i < lit ? 1 : 0.28} />;
      })}
    </svg>
  );
}

export function EffortMenu({ effort, onPick }: { effort: Effort; onPick: (e: { level?: string; ultracode?: boolean }, close: boolean) => void }) {
  const [over, setOver] = useState<string | null>(null);
  // Shown at once; the CLI's own answer takes over (or, when it says nothing, what it was).
  const [picked, setPicked] = useState<string | null>(null);
  useEffect(() => setPicked(null), [effort.level]);
  useEffect(() => {
    if (!picked) return;
    const t = setTimeout(() => setPicked(null), 4000);
    return () => clearTimeout(t);
  }, [picked]);
  const now = picked ?? effort.level;
  const shown = over ?? now;
  const at = now ? effort.levels.indexOf(now) : -1;
  const n = effort.levels.length;
  return (
    <div className="p-1.5" data-effort-menu>
      <div className="px-3 pb-1.5 pt-2 text-small font-medium text-faint">Effort in this chat</div>
      {n > 0 && (
        <div className="px-3 pb-2.5">
          <div className="text-title font-semibold text-fg">{shown ? effortLabel(shown) : "Not set"}</div>
          <div className="min-h-[18px] text-small text-dim">{shown ? effortHint(shown) : "The model's own"}</div>
          <div className="relative mt-3 flex h-[34px] items-stretch rounded-full bg-hover p-[3px]" onMouseLeave={() => setOver(null)}>
            {/* Filled up to the level, its end a knob. */}
            {at >= 0 && (
              <span aria-hidden className="absolute inset-y-[3px] left-[3px] flex justify-end rounded-full bg-press transition-[width] duration-300 ease-out" style={{ width: `calc((100% - 6px) * ${(at + 1) / n})` }}>
                <span className="flex h-full items-center justify-center" style={{ width: `${100 / (at + 1)}%` }}>
                  <span className="size-[22px] rounded-full bg-fg shadow-card" />
                </span>
              </span>
            )}
            {effort.levels.map((l, i) => (
              <button
                key={l}
                type="button"
                data-effort-option={l}
                aria-label={effortLabel(l)}
                aria-pressed={l === now}
                onMouseEnter={() => setOver(l)}
                onFocus={() => setOver(l)}
                onBlur={() => setOver(null)}
                onClick={() => {
                  setPicked(l);
                  onPick({ level: l }, false);
                }}
                className="group relative flex flex-1 items-center justify-center rounded-full"
              >
                {i !== at && <span className={cx("size-[5px] rounded-full transition-transform duration-150 group-hover:scale-[1.8]", i < at ? "bg-fg/50" : "bg-faint")} />}
              </button>
            ))}
          </div>
          <div className="mt-1.5 flex justify-between px-1 text-small text-faint">
            <span>Faster</span>
            <span>Thinks more</span>
          </div>
        </div>
      )}
      {effort.ultracode !== null && (
        <div className="flex items-center gap-3 rounded-[14px] bg-hover px-3 py-2.5" data-effort-ultracode={effort.ultracode ? "on" : "off"}>
          <span className="min-w-0 flex-1">
            <span className="block text-base font-medium text-fg">Ultracode</span>
            <span className="block text-small text-dim">Many agents on every bigger task. Uses your limits much faster.</span>
          </span>
          <Switch label="Ultracode" on={effort.ultracode} onChange={(on) => onPick({ ultracode: on }, false)} />
        </div>
      )}
    </div>
  );
}
