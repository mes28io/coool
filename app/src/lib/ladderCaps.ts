// Ladder's capability profiles (Settings > Ladder): what each lane and model can do, and where each fact came from
// (probed by a real request on this Mac, listed by the CLI, a shipped default, or changed by the person). The backend
// owns the book (crates/core/src/ladder/caps.rs); this file is its types, a small store, and the pure helpers the
// view uses (unit-tested by ladderCaps.test.ts).

import { useSyncExternalStore } from "react";

export type CapCli = "claude" | "codex" | "opencode" | "antigravity";
export const CAP_CLIS: CapCli[] = ["claude", "codex", "opencode", "antigravity"];
export type CapSrc = "probed" | "listed" | "default" | "set";
export interface Fact<T> {
  v: T;
  src: CapSrc;
  how: string;
}
export type Speed = "fast" | "medium" | "slow";
export interface ModelProfile {
  cli: CapCli;
  model: string;
  label: string;
  image_in: Fact<boolean>;
  video_in: Fact<boolean>;
  audio_in: Fact<boolean>;
  pdf_in: Fact<boolean>;
  image_out: Fact<boolean>;
  context_k: Fact<number>;
  speed: Fact<Speed>;
  best: Fact<string[]>;
}
export interface LaneProfile {
  cli: CapCli;
  form: string;
  shell: Fact<boolean>;
  file_search: Fact<boolean>;
  edit: Fact<boolean>;
  network: Fact<boolean>;
  names_files_only: Fact<boolean>;
  video_max_mb: Fact<number> | null;
}
export type ProbeName = "image" | "shell" | "list-files" | "pdf" | "video" | "video-limit";
export interface ProbeResult {
  probe: ProbeName;
  /** null: no answer. */
  ok: boolean | null;
  reply: string;
  note: string;
  limit_mb?: number;
  secs: number;
}
export interface ProbeRun {
  cli: CapCli;
  version: string | null;
  model: string;
  /** When the run happened (epoch ms). */
  ran_ms: number;
  error?: string;
  results: ProbeResult[];
}
export interface CapsView {
  book: { models: ModelProfile[]; lanes: LaneProfile[] };
  runs: ProbeRun[];
  probing: CapCli[];
  versions: Partial<Record<CapCli, string>>;
  overrides: Record<string, Record<string, unknown>>;
  best: string[];
  needs: string[];
}

export type ModelField = "image_in" | "video_in" | "audio_in" | "pdf_in" | "image_out" | "context_k" | "speed" | "best";
export type LaneField = "shell" | "file_search" | "edit" | "network" | "names_files_only" | "video_max_mb";

// ---------- store ----------

let view: CapsView | null = null;
const subs = new Set<() => void>();
export const capsNow = () => view;
export function setCaps(v: CapsView | null) {
  view = v;
  subs.forEach((f) => f());
}
export const useCaps = (): CapsView | null =>
  useSyncExternalStore(
    (f) => (subs.add(f), () => subs.delete(f)),
    () => view,
  );

// ---------- pure helpers ----------

/** Only a shipped guess or the person's own change can be edited; a probed or listed fact is a measurement. */
export const editable = (f: { src: CapSrc } | null | undefined): boolean => !!f && (f.src === "default" || f.src === "set");

export const CLI_WORD: Record<CapCli, string> = { claude: "Claude Code", codex: "Codex", opencode: "OpenCode", antigravity: "Antigravity" };
const PROBE_WORD: Record<ProbeName, string> = { image: "image", shell: "shell", "list-files": "list files", pdf: "pdf", video: "video", "video-limit": "video limit" };

export function ago(ms: number, now: number): string {
  const s = Math.max(0, Math.round((now - ms) / 1000));
  if (s < 45) return "just now";
  const m = Math.round(s / 60);
  if (m < 60) return `${m} min ago`;
  const h = Math.round(m / 60);
  if (h < 36) return `${h} h ago`;
  return `${Math.round(h / 24)} days ago`;
}

export const runFor = (v: CapsView | null, cli: CapCli): ProbeRun | undefined => v?.runs.find((r) => r.cli === cli);

/** A run on another version than the one installed now (both known). */
export function outdated(run: ProbeRun | undefined, versions: CapsView["versions"], cli: CapCli): boolean {
  const now = versions[cli];
  return !!run && !!run.version && !!now && run.version !== now;
}

export function resultWord(r: ProbeResult): string {
  const name = PROBE_WORD[r.probe];
  if (r.probe === "video-limit") return r.ok && r.limit_mb ? `${name} ${r.limit_mb} MB` : `${name} ${r.ok === null ? "no answer" : "unknown"}`;
  return `${name} ${r.ok === null ? "no answer" : r.ok ? "yes" : "no"}`;
}

/** The one line under a lane's Capabilities row. */
export function probeLine(v: CapsView | null, cli: CapCli, now: number): string {
  if (v?.probing.includes(cli)) return "Testing…";
  const run = runFor(v, cli);
  if (!run) return "Not tested yet";
  const on = run.version ? ` on ${run.version}` : "";
  const head = `Tested ${run.model}${on}, ${ago(run.ran_ms, now)}`;
  if (run.error) return `${head}: ${run.error}`;
  const res = run.results.map(resultWord).join(" · ");
  if (outdated(run, v?.versions ?? {}, cli)) return `${head}: outdated, this Mac has ${v?.versions[cli]}${res ? `. ${res}` : ""}`;
  return res ? `${head}: ${res}` : head;
}

/** "272k", "1M", "1.5M". */
export function contextLabel(k: number): string {
  if (k >= 1000) {
    // Lists say 1,048,576 tokens as 1048k: that is "1M", not "1.0M".
    const m = Math.round(k / 100) / 10;
    return `${Number.isInteger(m) ? m : m.toFixed(1)}M`;
  }
  return `${k}k`;
}
export const CONTEXT_CHOICES = [128, 200, 272, 400, 1000];
/** The sizes the menu offers, with the current one among them. */
export const contextChoices = (cur: number): number[] => (CONTEXT_CHOICES.includes(cur) ? CONTEXT_CHOICES : [...CONTEXT_CHOICES, cur].sort((a, b) => a - b));

export const SPEEDS: Speed[] = ["fast", "medium", "slow"];

/** The tooltip for a fact: where it came from. */
export function sourceTip(f: Fact<unknown>, cli: CapCli): string {
  if (f.src === "probed") return f.how || "probed on this Mac";
  if (f.src === "listed") return `from ${cli}'s model list`;
  if (f.src === "set") return "set by you, not tested";
  return "default, not tested";
}

export interface Item {
  field: ModelField | LaneField;
  label: string;
  on: boolean;
  fact: Fact<boolean>;
}

const MODEL_BOOLS: [ModelField, string][] = [
  ["image_in", "Image"],
  ["video_in", "Video"],
  ["audio_in", "Audio"],
  ["pdf_in", "PDF"],
  ["image_out", "Image out"],
];
/** A model's input and output items (every one, on or off, so a wrong default can be switched). */
export function modelItems(m: ModelProfile): Item[] {
  return MODEL_BOOLS.map(([field, label]) => {
    const fact = m[field as "image_in"];
    return { field, label, on: fact.v, fact };
  });
}

export function laneItems(l: LaneProfile): Item[] {
  const items: Item[] = [
    { field: "shell", label: "Shell", on: l.shell.v, fact: l.shell },
    { field: "file_search", label: "File search", on: l.file_search.v, fact: l.file_search },
    { field: "edit", label: "Edits", on: l.edit.v, fact: l.edit },
    { field: "network", label: "Network", on: l.network.v, fact: l.network },
    { field: "names_files_only", label: "Names files only", on: l.names_files_only.v, fact: l.names_files_only },
  ];
  // "Names files only" is a limit: it shows only on a lane that has it (or where it can still be changed).
  return items.filter((i) => i.field !== "names_files_only" || i.on);
}
export const videoLimitLabel = (l: LaneProfile): string | null => (l.video_max_mb ? `Video up to ${l.video_max_mb.v} MB` : null);

/** The models a lane's tiers use come first (in the order given), then any with a probed fact, then the rest; a short
 * list unless expanded. */
export function shownModels(models: ModelProfile[], tierIds: string[], expanded: boolean, short = 4): { shown: ModelProfile[]; hidden: number } {
  // A tier names a Claude alias (`haiku`) or a full id: either matches the profile's model.
  const probed = (m: ModelProfile) => [m.image_in, m.video_in, m.audio_in, m.pdf_in, m.image_out].some((f) => f.src === "probed");
  const rank = (m: ModelProfile) => {
    const i = tierIds.findIndex((id) => id === m.model || id.includes(m.model));
    return i >= 0 ? i : probed(m) ? tierIds.length : tierIds.length + 1;
  };
  const ordered = models
    .map((m, i) => ({ m, i }))
    .sort((a, b) => rank(a.m) - rank(b.m) || a.i - b.i)
    .map((x) => x.m);
  const inTier = ordered.filter((m) => rank(m) <= tierIds.length && (rank(m) < tierIds.length || probed(m))).length;
  const n = Math.max(short, inTier);
  if (expanded || ordered.length <= n + 1) return { shown: ordered, hidden: 0 };
  return { shown: ordered.slice(0, n), hidden: ordered.length - n };
}

/** The key the backend takes: `<cli>/<model>` for a model, `<cli>` for a lane. */
export const capKey = (cli: CapCli, model?: string) => (model ? `${cli}/${model}` : cli);

/** A best-at tag as words ("long-context" -> "long context"). */
export const bestWord = (t: string) => t.replace(/[-_]/g, " ");
