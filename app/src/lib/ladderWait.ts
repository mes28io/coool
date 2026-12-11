// A lead's `wait` step (APP_SPEC "Ladder": "A helper that needs you"): which helpers it waits for, how its row reads
// ("Waiting for Renders", "Waiting for 3 helpers", "Renders needs you"), and which of them are blocked on the person,
// so their approval card shows right under the step (answered there, it is answered in the helper's own chat: the
// card is the helper's, driven by the helper's chat state).
//
// Pure: unit-tested by ladderWait.test.ts.

import type { HelperInfo } from "./ladderHelpers";
import { parseMcp } from "./toolNames.ts";

/** coool's `wait` tool (`mcp__coool-ladder__wait`, Codex's `coool-ladder.wait`). */
export function isLadderWait(name: string): boolean {
  const m = parseMcp(name);
  return !!m && /^coool[-_]ladder$/i.test(m.server) && m.tool === "wait";
}

/** The helpers a `wait` call waits for: the ids it names, else every helper of `lead` (not finished, unless named). */
export function waitedHelpers(input: unknown, lead: number, helpers: Record<number, HelperInfo | null | undefined>, output?: string | null): number[] {
  const ids = (input as { helpers?: unknown } | null)?.helpers;
  if (Array.isArray(ids) && ids.length) return ids.filter((x): x is number => typeof x === "number" && helpers[x]?.parent === lead);
  // A finished wait: the helpers its result reports (they are done by now, so "every unfinished helper" would be none).
  if (output) {
    const seen = [...output.matchAll(/"helper"\s*:\s*(\d+)/g)].map((m) => Number(m[1])).filter((id) => helpers[id]?.parent === lead);
    if (seen.length) return [...new Set(seen)].sort((a, b) => a - b);
  }
  return Object.entries(helpers)
    .filter(([, h]) => h && h.parent === lead && !h.done)
    .map(([id]) => Number(id))
    .sort((a, b) => a - b);
}

const short = (t: string) => {
  const one = t.replace(/\s+/g, " ").trim();
  return one.length > 40 ? one.slice(0, 39).trimEnd() + "…" : one;
};

/** The step's row: "Waiting for <title>" / "Waiting for 3 helpers"; "<title> needs you" / "2 helpers need you" when blocked. */
export function waitLabel(titles: string[], blocked: string[], running: boolean): string {
  if (running && blocked.length === 1) return `${short(blocked[0]) || "A helper"} needs you`;
  if (running && blocked.length > 1) return `${blocked.length} helpers need you`;
  const verb = running ? "Waiting for" : "Waited for";
  if (titles.length === 1) return `${verb} ${short(titles[0]) || "a helper"}`;
  if (titles.length > 1) return `${verb} ${titles.length} helpers`;
  return running ? "Waiting for helpers" : "Waited for helpers";
}
