// Lane helpers (APP_SPEC "Ladder 3.4"): `spawn` on OpenCode or Antigravity. coool runs the walled lane once and shows
// it as the lead's child: a row under the lead in the sidebar, a card in its Jobs panel, and a read-only transcript
// pane (components/LaneHelperView.tsx). It is not a chat: no composer, no follow-ups.
//
// The backend's rows come from `lane_helpers` (app/src-tauri/src/ladder/lanehelper.rs), the transcript from
// `lane_helper_log` read from an offset. Pure: unit-tested by laneHelpers.test.ts.

import type { AgentCardData } from "./agentCards";
import { agyLabel, EXTRA_NAME, opencodeLabel, type ExtraCli } from "./ladderTiers.ts";
import { modelLabel } from "./models.ts";
import type { ShellLane } from "./types";

export type LaneRunState = "running" | "done" | "failed" | "stopped";

/** One lane helper as the backend lists it (`LaneHelperRow`). */
export interface LaneHelperRow {
  id: number;
  /** The lead's chat id, and its session id once it has one. */
  parent: number;
  parent_session: string | null;
  depth: number;
  cli: ExtraCli;
  model: string;
  title: string;
  /** The whole brief as the lane got it. */
  brief: string;
  cwd: string;
  worktree: string | null;
  branch: string | null;
  /** It may edit files in its folder (`workspace-write`). */
  write: boolean;
  state: LaneRunState;
  /** Epoch ms. */
  started: number;
  ended: number | null;
  exit: number | null;
  /** Why it ended other than on its own, or how it failed ("stopped", "exited with status 3", the time limit). */
  why: string | null;
  /** A write run's changed files (null: not a write run, or not a git folder). */
  changed: string[] | null;
  /** The command as run (the brief shortened). */
  command: string;
  /** The log file on disk. */
  log: string | null;
  /** The last line of its transcript (its answer's last line once done). */
  last?: string | null;
}

/** A piece of a transcript (`lane_helper_log`). */
export interface LaneLogChunk {
  from: number;
  text: string;
  next: number;
  clipped: boolean;
  state: LaneRunState;
}

/** The pane key of a lane helper (a `session` target whose key isn't a session's). */
export const LANE_KEY = "lane:";
export const laneKey = (id: number) => `${LANE_KEY}${id}`;
export function laneIdOf(key: string | null | undefined): number | null {
  if (!key?.startsWith(LANE_KEY)) return null;
  const n = Number(key.slice(LANE_KEY.length));
  return Number.isInteger(n) && n > 0 ? n : null;
}

/** "OpenCode", "Antigravity". */
export const laneCliName = (c: ExtraCli) => EXTRA_NAME[c];

/** "opencode run", "agy -p": how it runs (the same words as a shell lane's card). */
export const laneHow = (c: ExtraCli) => (c === "opencode" ? "opencode run" : "agy -p");

/** "GLM 5.3"; "Gemini 4 Hydrogen low". */
export function laneModelLabel(c: ExtraCli, model: string): string {
  if (c === "opencode") return opencodeLabel(model);
  const effort = /-(x?high|medium|low|minimal)$/.exec(model)?.[1];
  return `${agyLabel(model)}${effort ? ` ${effort}` : ""}`;
}

/** The lane helpers a session leads: by its session id, else by its chat. */
export function lanesOf<R extends Pick<LaneHelperRow, "parent" | "parent_session">>(rows: R[], s: { id: string; chat?: number | null } | null | undefined): R[] {
  if (!s) return [];
  return rows.filter((r) => r.parent_session === s.id || (s.chat != null && r.parent === s.chat));
}

/** Running first, then the newest. */
export function sortLanes<R extends Pick<LaneHelperRow, "state" | "started">>(rows: R[]): R[] {
  return [...rows].sort((a, b) => Number(b.state === "running") - Number(a.state === "running") || b.started - a.started);
}

/** "Running", "Done", "Failed", "Stopped". */
export const laneStateWord = (s: LaneRunState) => s[0].toUpperCase() + s.slice(1);

/** The sidebar's dot for it: busy while it runs, a red dot when it failed, none once done or stopped. */
export function laneDot(s: LaneRunState): "busy" | "failed" | "ended" {
  return s === "running" ? "busy" : s === "failed" ? "failed" : "ended";
}

/** "read-only", "may edit · worktree coool-helper/3-2-1". */
export function laneAccess(r: Pick<LaneHelperRow, "write" | "branch">): string {
  return [r.write ? "may edit" : "read-only", r.branch ? `worktree ${r.branch}` : null].filter(Boolean).join(" · ");
}

const firstLine = (s: string | null | undefined) => (s ?? "").split("\n").find((l) => l.trim())?.trim() ?? "";

/** Its card in the lead's Jobs panel. */
export function laneCard(r: LaneHelperRow): AgentCardData {
  const running = r.state === "running";
  const failed = r.state === "failed" || r.state === "stopped";
  const dur = r.ended !== null ? Math.max(0, r.ended - r.started) : null;
  return {
    id: `lanehelper:${r.id}`,
    source: "job",
    ref: laneKey(r.id),
    // A stand-in (the card shows the CLI's own mark from `cli`).
    provider: "codex",
    model: r.model,
    kind: `${laneHow(r.cli)} · ${laneAccess(r)}`,
    description: r.title,
    state: running ? "running" : failed ? "failed" : "done",
    tokens: 0,
    label: r.last ? r.last : "Working",
    labelTool: null,
    since: r.started,
    startedAt: r.started,
    steps: [],
    active: -1,
    durationMs: dur,
    result: r.state === "done" ? r.last || (r.changed?.length ? `${r.changed.length} file${r.changed.length === 1 ? "" : "s"} changed` : null) : null,
    error: failed ? (r.state === "stopped" ? "Stopped" : r.why || "Failed") : null,
    stopped: r.state === "stopped",
    lastAt: r.ended ?? r.started,
    stoppable: running,
    fill: null,
    handoff: firstLine(r.brief) || null,
    handoffFull: r.brief || null,
    depth: 0,
    parentRef: null,
    helper: { model: r.model, title: r.title },
    cli: r.cli,
    modelText: laneModelLabel(r.cli, r.model),
  };
}

/**
 * A shell that runs a lane (the lead's own `opencode run`, `codex exec`, ...), as its Jobs card says it: the title (the
 * Bash call's description, else the brief) and the line under it ("GLM 5.2 · opencode run", "2 × codex exec").
 */
export function shellLaneText(lane: ShellLane, description?: string | null): { title: string; meta: string } {
  const how = lane.cli === "codex" ? "codex exec" : lane.cli === "claude" ? "claude -p" : laneHow(lane.cli);
  const model = !lane.model ? null : lane.cli === "codex" || lane.cli === "claude" ? modelLabel(lane.model) : laneModelLabel(lane.cli, lane.model);
  const title = description?.trim() || firstLine(lane.brief) || `${how} helper`;
  return { title, meta: [model, lane.count > 1 ? `${lane.count} × ${how}` : how].filter(Boolean).join(" · ") };
}

/**
 * Transcript text joined with a newer piece (`chunk`, asked for from `have.next`; offsets are the backend's bytes).
 * A piece that starts later than asked (the start was dropped from memory) replaces what was there.
 */
export function joinLog(have: { text: string; next: number; clipped: boolean }, chunk: LaneLogChunk): { text: string; next: number; clipped: boolean } {
  if (chunk.from > have.next) return { text: chunk.text, next: chunk.next, clipped: true };
  if (chunk.next <= have.next) return have;
  return { text: have.text + chunk.text, next: chunk.next, clipped: have.clipped || chunk.clipped };
}

/** The transcript kept on screen: at most `cap` characters, the end wins. */
export function capLog(text: string, cap = 200_000): { text: string; cut: boolean } {
  if (text.length <= cap) return { text, cut: false };
  const from = text.indexOf("\n", text.length - cap);
  return { text: text.slice(from < 0 ? text.length - cap : from + 1), cut: true };
}
