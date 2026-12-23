// CHAT_SPEC "Effort": the composer's effort menu. The levels are the ones the CLI lists for the chat's model.

import { type Effort, effortHint, effortLabel } from "../lib/effort";
import { ICheck } from "./icons";
import { Switch } from "./settings/ui";

export function EffortMenu({ effort, onPick }: { effort: Effort; onPick: (e: { level?: string; ultracode?: boolean }, close: boolean) => void }) {
  return (
    <div className="p-1" data-effort-menu>
      <div className="px-2.5 pb-1 pt-1.5 font-mono text-micro font-semibold uppercase tracking-[0.06em] text-faint">Effort in this chat</div>
      {effort.levels.map((l) => (
        <button key={l} type="button" data-effort-option={l} onClick={() => onPick({ level: l }, true)} className="flex h-[36px] w-full items-center gap-2.5 rounded-[11px] px-2.5 text-left hover:bg-hover">
          <span className="w-[74px] shrink-0 text-base font-medium text-fg">{effortLabel(l)}</span>
          <span className="min-w-0 flex-1 truncate text-small text-dim">{effortHint(l)}</span>
          {l === effort.level && <ICheck size={15} className="shrink-0 text-accent-text" />}
        </button>
      ))}
      {effort.ultracode !== null && (
        <div className="mt-1 flex items-center gap-3 border-t border-hairline px-2.5 pb-2 pt-2.5" data-effort-ultracode={effort.ultracode ? "on" : "off"}>
          <span className="min-w-0 flex-1">
            <span className="block text-base font-medium text-fg">Ultracode</span>
            <span className="block text-small text-dim">Claude runs many agents on every bigger task. Uses your limits much faster.</span>
          </span>
          <Switch label="Ultracode" on={effort.ultracode} onChange={(on) => onPick({ ultracode: on }, false)} />
        </div>
      )}
    </div>
  );
}
