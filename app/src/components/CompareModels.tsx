// The New session sheet's "Compare models" (APP_SPEC "New session" > Compare models): the model picker in a mode where
// the person checks up to four models of either installed CLI; starting then makes one chat per model, each in its
// own new worktree (lib/compare.ts). Rules: lib/flowRules.ts.

import { nameOfModel } from "../lib/compare";
import { COMPARE_CAP, pickLabel, samePick, togglePick, type ModelPick } from "../lib/flowRules";
import { modelColor, modelLabel } from "../lib/models";
import { useSeenModels } from "../lib/prefs";
import type { Provider } from "../lib/types";
import { useStore } from "../store";
import { ICheck, IFanout } from "./icons";
import { cx, ProviderMark } from "./primitives";

const NAME: Record<Provider, string> = { claude: "Claude Code", codex: "Codex" };
const head = "px-2.5 pb-1 pt-1.5 font-mono text-micro font-semibold uppercase tracking-[0.06em] text-faint";

/** The row above the model list that turns compare on (with the model chosen so far as the first pick). */
export function CompareToggle({ onOn }: { onOn: () => void }) {
  return (
    <div className="px-1 pt-1">
      <button type="button" data-compare-toggle onClick={onOn} className="flex h-[40px] w-full items-center gap-2.5 rounded-[11px] px-2.5 text-left hover:bg-hover">
        <IFanout size={14} className="shrink-0 text-dim" />
        <span className="text-base font-medium text-fg">Compare models</span>
        <span className="min-w-0 flex-1 truncate text-small text-faint">same prompt, up to {COMPARE_CAP}</span>
      </button>
      <div className="mx-2.5 border-t border-hairline" />
    </div>
  );
}

/** The checks: every installed CLI's default and the models it reported. */
export function CompareMenu({ picks, setPicks, env, onOff, onDone }: { picks: ModelPick[]; setPicks: (p: ModelPick[]) => void; env: { claude: string | null; codex: string | null } | null; onOff: () => void; onDone: () => void }) {
  const seen = useSeenModels();
  const providers = (["claude", "codex"] as Provider[]).filter((p) => !env || !!env[p]);
  const full = picks.length >= COMPARE_CAP;
  const flip = (p: ModelPick) => {
    const r = togglePick(picks, p);
    if (r.full) useStore.getState().toast(`Compare up to ${COMPARE_CAP} models at once`, "info");
    setPicks(r.picks);
  };
  return (
    <div className="p-1" data-compare-menu>
      <div className={cx(head, "flex items-center")}>
        <span className="flex-1">Compare · up to {COMPARE_CAP}</span>
        <button type="button" data-compare-off onClick={onOff} className="rounded-[6px] px-1.5 font-sans text-small font-normal normal-case tracking-normal text-dim hover:bg-hover hover:text-fg">
          One model
        </button>
      </div>
      <div className="scroll max-h-[340px]">
        {providers.map((prov) => {
          const list: { id: string | null; label: string }[] = [{ id: null, label: "The CLI's default" }, ...(seen[prov] ?? []).map((m) => ({ id: m.id, label: m.label || modelLabel(m.id) }))];
          return (
            <div key={prov}>
              <div className="flex items-center gap-1.5 px-2.5 pb-0.5 pt-2 text-small font-medium text-dim">
                <ProviderMark provider={prov} size={12} />
                {NAME[prov]}
              </div>
              {list.map((o) => {
                const p: ModelPick = { provider: prov, model: o.id };
                const on = picks.some((x) => samePick(x, p));
                return (
                  <button
                    key={o.id ?? ""}
                    type="button"
                    data-compare-option={`${prov}:${o.id ?? ""}`}
                    aria-pressed={on}
                    onClick={() => flip(p)}
                    className={cx("flex h-[36px] w-full items-center gap-2.5 rounded-[10px] px-2.5 text-left hover:bg-hover", !on && full && "opacity-50")}
                  >
                    <span className={cx("flex size-[16px] shrink-0 items-center justify-center rounded-[5px] border", on ? "border-transparent bg-accent text-accent-ink" : "border-line")}>{on && <ICheck size={11} />}</span>
                    <span className="size-[7px] shrink-0 rounded-full" style={{ background: o.id ? modelColor(o.id) : "var(--faint)" }} />
                    <span className="text-base font-medium text-fg">{o.label}</span>
                    <span className="min-w-0 flex-1 truncate font-mono text-mono-small text-faint">{o.id && o.id !== o.label ? o.id : ""}</span>
                  </button>
                );
              })}
            </div>
          );
        })}
      </div>
      <div className="mt-1 flex items-center gap-2 border-t border-hairline px-2.5 pb-0.5 pt-1.5">
        <span className="min-w-0 flex-1 text-small leading-[16px] text-dim" data-compare-count={picks.length}>
          {picks.length < 2 ? "Check two or more" : `${picks.length} chats, each in its own worktree`}
        </span>
        <button type="button" onClick={onDone} className="h-[28px] shrink-0 rounded-[8px] px-2.5 text-small font-medium text-fg hover:bg-hover">
          Done
        </button>
      </div>
    </div>
  );
}

/** The chip's words for a compare set: "Opus + GPT-6.2", or "3 models". */
export function compareChipText(picks: ModelPick[]): string {
  if (!picks.length) return "Compare: pick models";
  const names = picks.map((p) => pickLabel(p, nameOfModel));
  const s = names.join(" + ");
  return s.length <= 28 ? s : `${picks.length} models`;
}
