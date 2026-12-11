// Settings > Ladder, capability profiles: per lane the facts (shell, file search, edits...), the last probe run, and a
// compact line per model (inputs, context, speed, best at). A fact's source shows in how it looks: probed has a check
// mark, listed is plain, a default is dim with a dotted underline, one you changed is marked "set". Defaults can be
// changed in place; probed and listed facts are measurements and can't.

import { useCallback, useEffect, useState, type ReactNode } from "react";
import { api } from "../../lib/backend";
import {
  CAP_CLIS,
  bestWord,
  capKey,
  capsNow,
  contextChoices,
  contextLabel,
  editable,
  laneItems,
  modelItems,
  probeLine,
  setCaps,
  shownModels,
  SPEEDS,
  sourceTip,
  useCaps,
  videoLimitLabel,
  type CapCli,
  type CapsView,
  type Fact,
  type Item,
  type ModelProfile,
} from "../../lib/ladderCaps";
import { ICheck } from "../icons";
import { Button, cx, Popover } from "../primitives";
import { Row } from "./ui";

let inflight = 0;
const run = async (f: () => Promise<CapsView>) => {
  inflight++;
  try {
    setCaps(await f());
  } catch {
    /* keep what is shown */
  } finally {
    inflight--;
  }
};
/** Saves a default fact (null resets it). */
export const setFact = (key: string, field: string, value: unknown) => run(() => api().ladderCapsSet(key, field, value));
/** Runs the probes now: marks the CLIs as testing at once, the answer replaces the view. */
export function testCaps(cli?: CapCli) {
  const v = capsNow();
  const which = cli ? [cli] : CAP_CLIS.filter((c) => v?.versions[c]);
  if (v) setCaps({ ...v, probing: [...new Set([...v.probing, ...which])] });
  return run(() => api().ladderCapsTest(cli));
}

/** Loads the profiles once, and watches them while the backend is probing. */
export function useCapsLoad(): CapsView | null {
  const v = useCaps();
  useEffect(() => {
    if (!capsNow()) void run(() => api().ladderCaps());
  }, []);
  const probing = !!v?.probing.length;
  useEffect(() => {
    if (!probing) return;
    const t = setInterval(() => {
      if (!inflight) void run(() => api().ladderCaps());
    }, 3000);
    return () => clearInterval(t);
  }, [probing]);
  return v;
}

/** The top group's button: every ready CLI, one go. */
export function TestAllButton() {
  const v = useCaps();
  const busy = !!v?.probing.length;
  return (
    <Button variant="outline" className="h-[30px] px-2.5 text-small" disabled={busy || !v} onClick={() => void testCaps()} data-ladder-caps-test="all">
      {busy ? "Testing…" : "Test capabilities"}
    </Button>
  );
}

// ---------- items ----------

/** The look of a fact by its source. */
function srcClass(f: Fact<unknown>): string {
  return f.src === "default" ? "text-faint underline decoration-dotted decoration-faint/60 underline-offset-[3px]" : f.src === "set" ? "text-dim underline decoration-dotted decoration-accent-text underline-offset-[3px]" : "text-fg";
}

/** A fact's value shown by its source; a default or set one is a button when it can change. */
function Chip({ fact, cli, children, onClick, off, label, reset }: { fact: Fact<unknown>; cli: CapCli; children: ReactNode; onClick?: () => void; off?: boolean; label: string; reset?: () => void }) {
  // A probed fact was tested: "yes" has a green check, "no" a small neutral cross; a default says it wasn't tested.
  const tested = fact.src === "probed";
  const tip = tested && off ? "Tested: can't" : fact.src === "default" ? "Not tested yet (default)" : sourceTip(fact, cli);
  const cls = cx("inline-flex items-center gap-1 rounded-[5px] text-small", srcClass(fact), off && "line-through decoration-1 opacity-70", onClick && "cursor-pointer hover:text-fg");
  return (
    <span className="inline-flex items-center gap-0.5" data-cap-src={fact.src} data-cap-on={!off}>
      {onClick ? (
        <button type="button" className={cls} title={`${tip}. Click to change`} aria-label={`${label}, ${tip}`} onClick={onClick}>
          {children}
        </button>
      ) : (
        <span className={cls} title={tip} aria-label={`${label}, ${tip}`}>
          {children}
          {tested && !off && <ICheck size={10} className="text-accent-text" />}
        </span>
      )}
      {tested && off && !onClick && (
        <span aria-hidden title={tip} className="text-micro leading-none text-faint">
          ✕
        </span>
      )}
      {fact.src === "set" && (
        <>
          <span className="rounded-[4px] bg-accent-soft px-1 font-mono text-micro text-accent-text" title="set by you, not tested">
            set
          </span>
          {reset && (
            <button type="button" className="px-0.5 text-micro text-faint hover:text-fg" title="Back to the default" aria-label={`Reset ${label}`} onClick={reset}>
              reset
            </button>
          )}
        </>
      )}
    </span>
  );
}

function FactItems({ items, keyOf, cli, hideOff }: { items: Item[]; keyOf: string; cli: CapCli; hideOff?: boolean }) {
  return (
    <>
      {items
        // A model's probed or listed "no" is just a fact, left out; a default's or set "no" shows struck so it can be switched on.
        .filter((i) => !hideOff || i.on || editable(i.fact))
        .map((i) => (
          <Chip
            key={i.field}
            fact={i.fact}
            cli={cli}
            label={i.label}
            off={!i.on}
            onClick={editable(i.fact) ? () => void setFact(keyOf, i.field, !i.on) : undefined}
            reset={() => void setFact(keyOf, i.field, null)}
          >
            {i.label}
          </Chip>
        ))}
    </>
  );
}

/** A small menu on a fact: a list of choices (one, or several ticked). */
function MiniMenu({ fact, cli, text, label, options, selected, multi, onPick, reset }: { fact: Fact<unknown>; cli: CapCli; text: string; label: string; options: { value: string; label: string }[]; selected: string[]; multi?: boolean; onPick: (v: string) => void; reset: () => void }) {
  const [open, setOpen] = useState(false);
  const close = useCallback(() => setOpen(false), []);
  const can = editable(fact);
  return (
    <span className="relative inline-flex">
      <Chip fact={fact} cli={cli} label={label} onClick={can ? () => setOpen((o) => !o) : undefined} reset={reset}>
        <span data-pop-anchor>{text}</span>
      </Chip>
      <Popover open={open} onClose={close} width={160}>
        <div role="listbox" aria-label={label} className="flex flex-col p-1">
          {options.map((o) => (
            <button
              key={o.value}
              type="button"
              role="option"
              aria-selected={selected.includes(o.value)}
              onClick={() => {
                onPick(o.value);
                if (!multi) close();
              }}
              className="flex items-center gap-2 rounded-[8px] px-2 py-1 text-left text-small text-fg transition-colors duration-100 hover:bg-hover"
            >
              <span className="min-w-0 flex-1 truncate">{o.label}</span>
              <ICheck size={12} className={cx("shrink-0 text-accent-text", !selected.includes(o.value) && "invisible")} />
            </button>
          ))}
        </div>
      </Popover>
    </span>
  );
}

function ModelLine({ m }: { m: ModelProfile }) {
  const k = capKey(m.cli, m.model);
  const name = m.label || m.model.replace(/^opencode-go\//, "");
  const best = m.best.v;
  return (
    <div className="flex flex-wrap items-baseline gap-x-2.5 gap-y-0.5 py-1" data-cap-model={m.model}>
      <span className="w-[170px] shrink-0 truncate text-small text-fg" title={m.model}>
        {name}
      </span>
      <FactItems items={modelItems(m)} keyOf={k} cli={m.cli} hideOff />
      <MiniMenu
        fact={m.context_k}
        cli={m.cli}
        label={`${name} context`}
        text={`${contextLabel(m.context_k.v)} context`}
        options={contextChoices(m.context_k.v).map((c) => ({ value: String(c), label: contextLabel(c) }))}
        selected={[String(m.context_k.v)]}
        onPick={(v) => void setFact(k, "context_k", Number(v))}
        reset={() => void setFact(k, "context_k", null)}
      />
      <MiniMenu
        fact={m.speed}
        cli={m.cli}
        label={`${name} speed`}
        text={m.speed.v}
        options={SPEEDS.map((s) => ({ value: s, label: s }))}
        selected={[m.speed.v]}
        onPick={(v) => void setFact(k, "speed", v)}
        reset={() => void setFact(k, "speed", null)}
      />
      <MiniMenu
        fact={m.best}
        cli={m.cli}
        label={`${name} best at`}
        text={best.length ? best.map(bestWord).join(", ") : "best at: none"}
        options={(capsNow()?.best ?? best).map((b) => ({ value: b, label: bestWord(b) }))}
        selected={best}
        multi
        onPick={(v) => void setFact(k, "best", best.includes(v) ? best.filter((b) => b !== v) : [...best, v])}
        reset={() => void setFact(k, "best", null)}
      />
    </div>
  );
}

/** The "Capabilities" row of one lane's group: facts, the last probe result, a Test button, and the model lines. */
export function CapsRows({ cli, tierIds }: { cli: CapCli; tierIds: string[] }) {
  const v = useCapsLoad();
  const [all, setAll] = useState(false);
  const lane = v?.book.lanes.find((l) => l.cli === cli);
  const models = v?.book.models.filter((m) => m.cli === cli) ?? [];
  const { shown, hidden } = shownModels(models, tierIds, all);
  const busy = !!v?.probing.includes(cli);
  const video = lane ? videoLimitLabel(lane) : null;
  if (!v || !lane) return null;
  return (
    <Row
      attr={`ladder-caps-${cli}`}
      label="Capabilities"
      k={`Ladder ${cli} capabilities probe test shell image pdf video context speed`}
      desc={<span data-ladder-caps-line={cli}>{probeLine(v, cli, Date.now())}</span>}
      control={
        <Button variant="outline" className="h-[30px] px-2.5 text-small" disabled={busy} onClick={() => void testCaps(cli)} data-ladder-caps-test={cli}>
          {busy ? "Testing…" : "Test"}
        </Button>
      }
    >
      <div className="flex flex-col gap-1" data-ladder-caps={cli}>
        <div className="flex flex-wrap items-baseline gap-x-2.5 gap-y-0.5 py-1" data-cap-lane={cli}>
          <span className="w-[170px] shrink-0 text-small text-dim">{lane.form}</span>
          <FactItems items={laneItems(lane)} keyOf={capKey(cli)} cli={cli} />
          {video && lane.video_max_mb && (
            <MiniMenu
              fact={lane.video_max_mb}
              cli={cli}
              label="Video size limit"
              text={video}
              options={[20, 100, 200, 500].map((n) => ({ value: String(n), label: `${n} MB` }))}
              selected={[String(lane.video_max_mb.v)]}
              onPick={(x) => void setFact(capKey(cli), "video_max_mb", Number(x))}
              reset={() => void setFact(capKey(cli), "video_max_mb", null)}
            />
          )}
        </div>
        <div className="flex flex-col divide-y divide-hairline border-t border-hairline">
          {shown.map((m) => (
            <ModelLine key={m.model} m={m} />
          ))}
        </div>
        {(hidden > 0 || (all && models.length > 5)) && (
          <button type="button" className="self-start text-small text-dim hover:text-fg" onClick={() => setAll((a) => !a)}>
            {all ? "Show fewer" : `Show all ${models.length}`}
          </button>
        )}
      </div>
    </Row>
  );
}
