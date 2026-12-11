// A lead's OpenCode / Antigravity lane helpers in the sidebar (APP_SPEC "Ladder 3.4"): nested rows under the lead,
// like its Claude and Codex helpers, each with its CLI's mark, its title and a state dot; the model and age show
// on hover. A row opens the helper's read-only pane (LaneHelperView).

import { memo } from "react";
import { useClock } from "../lib/clock";
import { ago } from "../lib/format";
import { laneKey, laneModelLabel, laneStateWord, sortLanes, type LaneHelperRow } from "../lib/laneHelpers";
import { useStore } from "../store";
import { cx, ExtraMark, StatusDot } from "./primitives";
import type { Item } from "./Sidebar";

/** Finished lane helpers shown under the lead (the rest stay in its Jobs panel). */
const LANES_ENDED = 3;

/** The nested rows for a lead's lane helpers: running ones, then the latest finished ones (and the open one). */
export function laneItems(rows: LaneHelperRow[], selected: string | null): Item[] {
  const sorted = sortLanes(rows);
  let ended = 0;
  return sorted
    .filter((r) => r.state === "running" || laneKey(r.id) === selected || ended++ < LANES_ENDED)
    .map((r) => ({ key: laneKey(r.id), el: <LaneRow r={r} selected={selected === laneKey(r.id)} /> }));
}

const LaneRow = memo(function LaneRow({ r, selected }: { r: LaneHelperRow; selected: boolean }) {
  const age = useClock((now) => ago(r.ended ?? r.started, now));
  const model = laneModelLabel(r.cli, r.model);
  const state = laneStateWord(r.state);
  return (
    <button
      type="button"
      data-nav
      data-lane-row={r.id}
      data-state={r.state}
      onClick={() => useStore.getState().open({ kind: "session", key: laneKey(r.id) })}
      title={[r.title, model, state, r.why && r.state !== "stopped" ? r.why : null].filter(Boolean).join(" · ")}
      aria-label={`${r.title}, ${model}, ${state}`}
      className={cx(
        "group relative flex h-[30px] w-full items-center gap-1.5 rounded-[8px] pl-[54px] pr-2 text-left text-base",
        selected ? "[--row-tint:var(--hover)] text-fg" : "text-faint [--row-tint:transparent] hover:text-fg hover:[--row-tint:var(--hover)]",
      )}
      style={{ background: "linear-gradient(var(--row-tint), var(--row-tint)), var(--bg)" }}
    >
      {/* In the indent, so the title lines up with the lead's other helpers. */}
      <ExtraMark cli={r.cli} size={12} className={cx("absolute left-[36px] top-1/2 -translate-y-1/2", r.state !== "running" && !selected && "opacity-70")} />
      <span className="min-w-0 flex-1 truncate">{r.title}</span>
      {(r.state === "running" || r.state === "failed") && (
        <span className="ml-1 flex shrink-0 items-center pr-1 group-hover:invisible">
          {r.state === "running" ? <StatusDot status="busy" size={8} /> : <span className="size-[7px] rounded-full bg-err" title="Failed" />}
        </span>
      )}
      <span
        className="pointer-events-none absolute inset-y-0 right-2 hidden items-center gap-1.5 pl-7 text-small text-faint group-hover:flex"
        style={{
          background: "linear-gradient(var(--row-tint), var(--row-tint)), var(--bg)",
          maskImage: "linear-gradient(to right, transparent, black 22px)",
          WebkitMaskImage: "linear-gradient(to right, transparent, black 22px)",
        }}
      >
        <span className="whitespace-nowrap">{model}</span>
        <span className="tnum whitespace-nowrap">{r.state === "running" ? age : state.toLowerCase()}</span>
      </span>
    </button>
  );
});
