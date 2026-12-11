// A lane helper's pane (APP_SPEC "Ladder 3.4"): an OpenCode or Antigravity run coool started for a lead's `spawn`.
// Read-only: the brief, then what the lane printed, streamed while it runs. It runs once and reports back to its
// lead, so there is no composer; Stop ends its whole process group (app/src-tauri/src/ladder/lanehelper.rs).

import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { api } from "../lib/backend";
import { useClock } from "../lib/clock";
import { displayTitle, fmtElapsed, homeShort } from "../lib/format";
import { capLog, joinLog, laneAccess, laneCliName, laneHow, laneModelLabel, laneStateWord, type LaneHelperRow } from "../lib/laneHelpers";
import { stopLaneHelper, useLaneRows } from "../lib/laneHelpersLive";
import { sessionKey } from "../lib/types";
import { useStore } from "../store";
import { Button, cx, ExtraMark, StatusDot } from "./primitives";

/** How often the transcript is read while the helper runs. */
const LOG_MS = 700;

export function LaneHelperView({ id, compact, onClosePane }: { id: number; compact?: boolean; onClosePane?: () => void }) {
  const rows = useLaneRows();
  const row = rows.find((r) => r.id === id) ?? null;
  const lead = useStore(
    useShallow((st) => {
      if (!row) return { title: null, key: null };
      const s = st.allSessions.find((x) => x.id === row.parent_session || (x.chat != null && x.chat === row.parent));
      return { title: s ? displayTitle(s) : null, key: s ? sessionKey(s) : null };
    }),
  );
  const openLead = () => {
    if (!row) return;
    useStore.getState().open(lead.key ? { kind: "session", key: lead.key } : { kind: "chat", id: row.parent });
  };
  const log = useLaneLog(id, row?.state ?? null);

  if (!row)
    return (
      <div className="flex h-full flex-col items-center justify-center gap-2 px-6 text-center" data-lane-helper-missing={id}>
        <div className="text-base font-medium text-fg">This helper is gone</div>
        <div className="max-w-[360px] text-small text-dim">OpenCode and Antigravity helpers live while coool runs; this one ended with an earlier run of the app.</div>
        {onClosePane && (
          <Button variant="outline" onClick={onClosePane} className="mt-2">
            Close pane
          </Button>
        )}
      </div>
    );

  const running = row.state === "running";
  return (
    <div className="flex h-full min-w-0 flex-col" data-lane-helper-pane={row.id} data-state={row.state}>
      <div className={cx("flex shrink-0 items-center gap-3 border-b border-hairline", compact ? "h-[48px] px-3" : "h-[52px] px-4")}>
        <ExtraMark cli={row.cli} size={16} />
        <div className="min-w-0 flex-1">
          <div className="truncate text-base font-semibold leading-[20px] text-fg" title={row.title}>
            {row.title}
          </div>
          <div className="truncate text-small leading-[16px] text-dim" title={`${row.model} · ${row.cwd}`}>
            {[`${laneCliName(row.cli)} · ${laneModelLabel(row.cli, row.model)}`, laneAccess(row), row.worktree ? null : homeShort(row.cwd)].filter(Boolean).join(" · ")}
          </div>
        </div>
        <StatePill row={row} />
        {running && (
          <Button variant="outline" onClick={() => void stopLaneHelper(row.id)} data-lane-stop>
            Stop
          </Button>
        )}
      </div>
      <Transcript row={row} log={log} leadTitle={lead.title} onLead={openLead} />
    </div>
  );
}

function StatePill({ row }: { row: LaneHelperRow }) {
  const took = useClock((now) => fmtElapsed(Math.max(0, (row.ended ?? now) - row.started)));
  const dot =
    row.state === "running" ? <StatusDot status="busy" size={7} /> : row.state === "failed" ? <span className="size-[7px] rounded-full bg-err" /> : row.state === "done" ? <span className="size-[7px] rounded-full bg-[var(--status-done)]" /> : <span className="size-[7px] rounded-full bg-faint" />;
  return (
    <span className="flex h-[24px] shrink-0 items-center gap-1.5 rounded-full border border-hairline px-2.5 text-small text-dim" data-lane-state={row.state} title={row.why ?? undefined}>
      {dot}
      <span className="font-medium text-fg">{laneStateWord(row.state)}</span>
      <span className="tnum text-faint">{took}</span>
    </span>
  );
}

function Transcript({ row, log, leadTitle, onLead }: { row: LaneHelperRow; log: { text: string; clipped: boolean }; leadTitle: string | null; onLead?: () => void }) {
  const box = useRef<HTMLDivElement>(null);
  // Follows the end while the reader is at the end; scrolling up stops following.
  const stick = useRef(true);
  useLayoutEffect(() => {
    const el = box.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [log.text]);
  const shown = capLog(log.text);
  const lead = leadTitle ? `“${leadTitle}”` : "the chat that started it";
  return (
    <div
      ref={box}
      onScroll={(e) => {
        const el = e.currentTarget;
        stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
      }}
      className="min-h-0 flex-1 overflow-y-auto"
      data-lane-transcript
    >
      <div className="mx-auto flex w-full max-w-[820px] flex-col gap-4 px-5 py-5">
        <div className="text-small text-dim" data-lane-once>
          This helper runs once and reports back to{" "}
          {onLead ? (
            <button type="button" onClick={onLead} className="font-medium text-fg underline-offset-2 hover:underline">
              {lead}
            </button>
          ) : (
            <span className="font-medium text-fg">{lead}</span>
          )}
          .
        </div>
        <section className="rounded-[12px] border border-hairline bg-raised px-3.5 py-3" data-lane-brief>
          <div className="mb-1 text-small font-medium text-faint">Brief</div>
          <div className="whitespace-pre-wrap break-words text-base leading-[21px] text-fg select-text">{row.brief}</div>
        </section>
        <section data-lane-output>
          <div className="mb-1.5 flex items-center gap-2 text-small text-faint">
            <span className="font-medium">{laneHow(row.cli)}</span>
            {(log.clipped || shown.cut) && <span title="Only the end is kept on screen; the whole run is in the log file">· earlier output in the log</span>}
          </div>
          {shown.text ? (
            <pre className="whitespace-pre-wrap break-words font-mono text-mono-small leading-[19px] text-fg/90 select-text">{shown.text}</pre>
          ) : (
            <div className="text-small text-faint">{row.state === "running" ? "Waiting for its first output…" : "It printed nothing."}</div>
          )}
        </section>
        {row.state !== "running" && <Footer row={row} />}
      </div>
    </div>
  );
}

function Footer({ row }: { row: LaneHelperRow }) {
  const took = row.ended !== null ? fmtElapsed(Math.max(0, row.ended - row.started)) : null;
  const facts = [row.state === "failed" ? row.why : null, row.exit !== null && !row.why?.startsWith("exited with status") ? `exit ${row.exit}` : null, took ? `took ${took}` : null, row.branch ? `branch ${row.branch}` : null].filter(Boolean).join(" · ");
  return (
    <section className={cx("rounded-[12px] border px-3.5 py-3 text-small", row.state === "failed" ? "border-err/40" : "border-hairline")} data-lane-footer>
      <div className="flex items-center gap-2">
        <span className="font-medium text-fg">{row.state === "done" ? "Finished" : row.state === "stopped" ? "Stopped" : "Failed"}</span>
        {facts && <span className="tnum text-dim">{facts}</span>}
      </div>
      {row.changed && (
        <div className="mt-2" data-lane-changed={row.changed.length}>
          <div className="text-faint">{row.changed.length ? `Changed ${row.changed.length} file${row.changed.length === 1 ? "" : "s"}` : "Changed no files"}</div>
          {row.changed.slice(0, 40).map((f) => (
            <div key={f} className="truncate font-mono text-mono-small text-dim" title={f}>
              {f}
            </div>
          ))}
        </div>
      )}
      {row.log && (
        <div className="mt-2 truncate text-faint" title={row.log}>
          Log: <span className="font-mono text-mono-small select-text">{homeShort(row.log)}</span>
        </div>
      )}
    </section>
  );
}

/** Its transcript: read from the backend by offset, often while it runs, once more after it ends. */
function useLaneLog(id: number, state: LaneHelperRow["state"] | null): { text: string; clipped: boolean } {
  const [log, setLog] = useState({ text: "", next: 0, clipped: false });
  const have = useRef(log);
  have.current = log;
  useEffect(() => {
    setLog({ text: "", next: 0, clipped: false });
    have.current = { text: "", next: 0, clipped: false };
  }, [id]);
  useEffect(() => {
    if (state === null) return;
    const read = api().laneHelperLog;
    if (!read) return;
    let alive = true;
    let timer: ReturnType<typeof setTimeout> | null = null;
    const tick = async () => {
      try {
        const chunk = await read(id, have.current.next);
        if (!alive) return;
        const next = joinLog(have.current, chunk);
        if (next !== have.current) {
          have.current = next;
          setLog(next);
        }
        if (chunk.state === "running") timer = setTimeout(tick, LOG_MS);
      } catch {
        if (alive && state === "running") timer = setTimeout(tick, LOG_MS * 3);
      }
    };
    void tick();
    return () => {
      alive = false;
      if (timer) clearTimeout(timer);
    };
    // Read again when it ends: the last lines arrive with the end.
  }, [id, state]);
  return log;
}
