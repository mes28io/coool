// The browser preview's Ladder capability profiles (Settings > Ladder). The book and probe runs are the real ones
// from the developer's Mac (mockLadderCapsBook.json, written by `ladder::tests::real_caps_book` from the CLIs' own
// lists and `capprobe::tests::real_capability_probes`; OpenCode and Antigravity trimmed to a few models each), plus two
// defaults "set by you" so every source shows. "Test" waits a moment and re-dates the runs.

import REAL from "./mockLadderCapsBook.json";
import type { CapCli, CapsView, Fact, LaneProfile, ModelProfile, ProbeRun, Speed } from "./ladderCaps";

const BEST = ["multi-file-reasoning", "careful-review", "small-self-contained-code", "ui-visual-check", "long-document-reading", "bulk-mechanical", "second-opinion-other-family", "image-generation", "video-watching"];
const NEEDS = ["image-input", "video-input", "audio-input", "pdf-input", "image-output", "shell", "file-search", "edit", "network"];
const SET = "set in Settings, not tested";

interface Real {
  book: { models: ModelProfile[]; lanes: LaneProfile[] };
  runs: ProbeRun[];
  versions: Partial<Record<CapCli, string>>;
}

function book(): { models: ModelProfile[]; lanes: LaneProfile[] } {
  const b = JSON.parse(JSON.stringify((REAL as unknown as Real).book)) as Real["book"];
  const sonnet = b.models.find((m) => m.cli === "claude" && m.model === "sonnet");
  if (sonnet) sonnet.speed = { v: "fast" as Speed, src: "set", how: SET };
  const claude = b.lanes.find((l) => l.cli === "claude");
  if (claude) claude.network = { v: true, src: "set", how: SET };
  return b;
}

function runs(): ProbeRun[] {
  const t = Date.now();
  return (REAL as unknown as Real).runs.map((r, i) => ({ ...r, ran_ms: t - (3 + i * 2) * 60_000 }));
}

export function mockLadderCaps(delay: (ms: number) => Promise<unknown>): { caps(): Promise<CapsView>; set(key: string, field: string, value: unknown): Promise<CapsView>; test(cli?: CapCli): Promise<CapsView> } {
  const base = JSON.parse(JSON.stringify((REAL as unknown as Real).book)) as Real["book"];
  const cur = book();
  let allRuns = runs();
  let probing: CapCli[] = [];
  const versions = (REAL as unknown as Real).versions;
  const view = (): CapsView => ({
    book: JSON.parse(JSON.stringify(cur)),
    runs: JSON.parse(JSON.stringify(allRuns)),
    probing: [...probing],
    versions: { ...versions },
    overrides: { "claude/sonnet": { speed: "fast" }, claude: { network: true } },
    best: BEST,
    needs: NEEDS,
  });
  return {
    async caps() {
      return view();
    },
    async set(key, field, value) {
      const i = key.indexOf("/");
      const cli = (i < 0 ? key : key.slice(0, i)) as CapCli;
      const fact = (a: Record<string, unknown> | undefined) => a?.[field] as Fact<unknown> | undefined;
      const pick = (b: Real["book"]) => (i < 0 ? b.lanes.find((l) => l.cli === cli) : b.models.find((m) => m.cli === cli && m.model === key.slice(i + 1))) as unknown as Record<string, unknown> | undefined;
      const target = pick(cur);
      const fa = fact(target);
      if (target && fa && (fa.src === "default" || fa.src === "set")) target[field] = value === null ? fact(pick(base)) : { v: value, src: "set", how: SET };
      return view();
    },
    async test(cli) {
      const which: CapCli[] = cli ? [cli] : ["claude", "codex", "opencode", "antigravity"];
      probing = which;
      await delay(1500);
      probing = [];
      const t = Date.now();
      allRuns = [...allRuns.filter((r) => !which.includes(r.cli)), ...runs().filter((r) => which.includes(r.cli)).map((r) => ({ ...r, ran_ms: t }))];
      return view();
    },
  };
}
