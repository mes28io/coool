// Mock lane helpers (APP_SPEC "Ladder 3.4") for `?agents=jobs&lanes=demo`: the lighting lead's `spawn`ed OpenCode and
// Antigravity runs. One runs and keeps printing, one is done, one failed, one was stopped. Shapes as in
// app/src-tauri/src/ladder/lanehelper.rs (`LaneHelperRow`, `LogChunk`).

import { AGENTS_JOBS_ID } from "./agentsDemo";
import type { LaneHelperRow, LaneLogChunk } from "./laneHelpers";

const HOME = "/Users/you";
const P3D = `${HOME}/code/project-3d`;
const LOGS = `${HOME}/Library/Application Support/coool/ladder/lane-helpers`;

const enc = new TextEncoder();
const bytes = (s: string) => enc.encode(s).length;

interface Mock {
  row: LaneHelperRow;
  /** What it has printed so far; a running one adds `more` a line at a time. */
  text: string;
  more: string[];
}

/** The running one's lines, printed one every ~1.4 s (then it starts over, so the demo keeps moving). */
const OC_LINES = [
  "> plan · glm-5.3",
  "",
  "→ Read rig/src/probe.rs",
  "→ Grep \"fn bake\" in rig/src",
  "→ Read rig/src/denoise.rs",
  "→ Read rig/tests/probe_bake.rs",
  "",
  "The attic probe crashes in `denoise::filter` when the probe's",
  "bounds have a zero-size axis: `probe.rs:212` divides by",
  "`extent.z` without a guard, and the attic probe is flat (its",
  "box is 6 × 4 × 0 m in attic.blend).",
  "",
  "Fix: clamp the extent to 1 cm in `ProbeBox::new` (probe.rs:88),",
  "and add a case to tests/probe_bake.rs with a flat box.",
];

function seed(now: number): Mock[] {
  const lead = { parent: 41, parent_session: AGENTS_JOBS_ID, depth: 1 };
  const running: Mock = {
    row: {
      id: 1_000_004,
      ...lead,
      cli: "opencode",
      model: "opencode-go/glm-5.3",
      title: "Find why the attic probe segfaults",
      brief:
        "The attic probe bake crashes with exit 139 in the denoiser (see the job \"Bake the attic probe\"). Read rig/src/probe.rs and rig/src/denoise.rs and find the cause. Don't edit anything. Answer in under 120 words: the cause with file:line, and the smallest fix.",
      cwd: P3D,
      worktree: null,
      branch: null,
      write: false,
      state: "running",
      started: now - 9_000,
      ended: null,
      exit: null,
      why: null,
      changed: null,
      command: `coool --coool-lane-wall read-only ${P3D} -- opencode run -m opencode-go/glm-5.3 --dir ${P3D} --agent plan --format default "The attic probe bake crashes…"`,
      log: `${LOGS}/1000004.log`,
      last: "→ Read rig/src/denoise.rs",
    },
    text: OC_LINES.slice(0, 5).join("\n") + "\n",
    more: OC_LINES.slice(5),
  };
  const done: Mock = {
    row: {
      id: 1_000_003,
      ...lead,
      cli: "antigravity",
      model: "gemini-4-hydrogen-low",
      title: "List the textures over 4K",
      brief: "List every texture in assets/textures larger than 4096 px on a side, one per line as `path WxH`. Nothing else.",
      cwd: P3D,
      worktree: null,
      branch: null,
      write: false,
      state: "done",
      started: now - 4 * 60_000,
      ended: now - 4 * 60_000 + 11_400,
      exit: 0,
      why: null,
      changed: null,
      command: `coool --coool-lane-wall read-only ${P3D} -- agy -p "List every texture…" --model gemini-4-hydrogen-low --output-format text --print-timeout 840s`,
      log: `${LOGS}/1000003.log`,
      last: "assets/textures/hall_floor_albedo.png 8192x8192",
    },
    text: "assets/textures/attic_beams_normal.png 8192x4096\nassets/textures/garden_hedge_albedo.exr 6144x6144\nassets/textures/hall_floor_albedo.png 8192x8192\n",
    more: [],
  };
  const failed: Mock = {
    row: {
      id: 1_000_002,
      ...lead,
      cli: "opencode",
      model: "opencode-go/deepseek-v4-pro",
      title: "Add the flat-box test",
      brief: "In rig/tests/probe_bake.rs add a test that bakes a probe whose box has a zero-size axis and expects no panic. Run `cargo test -p rig probe_bake`.",
      cwd: `${HOME}/code/project-3d-wt/flat-box`,
      worktree: `${HOME}/code/project-3d-wt/flat-box`,
      branch: "coool-helper/41-1",
      write: true,
      state: "failed",
      started: now - 7 * 60_000,
      ended: now - 7 * 60_000 + 52_000,
      exit: 1,
      why: "exited with status 1",
      changed: ["rig/tests/probe_bake.rs"],
      command: `coool --coool-lane-wall workspace-write ${HOME}/code/project-3d-wt/flat-box -- opencode run -m opencode-go/deepseek-v4-pro --dir … --agent build --format default "In rig/tests/probe_bake.rs…"`,
      log: `${LOGS}/1000002.log`,
      last: "error: could not compile `rig` (test \"probe_bake\") due to 1 previous error",
    },
    text: "> build · deepseek-v4-pro\n\n→ Read rig/tests/probe_bake.rs\n→ Edit rig/tests/probe_bake.rs\n$ cargo test -p rig probe_bake\n   Compiling rig v0.3.1\nerror[E0061]: this function takes 3 arguments but 2 arguments were supplied\n  --> rig/tests/probe_bake.rs:41:15\nerror: could not compile `rig` (test \"probe_bake\") due to 1 previous error\n",
    more: [],
  };
  const stopped: Mock = {
    row: {
      id: 1_000_001,
      ...lead,
      cli: "antigravity",
      model: "gemini-4-neon-medium",
      title: "Survey the bake settings",
      brief: "Compare the Cycles bake settings across the three probe .blend files and say which differ.",
      cwd: P3D,
      worktree: null,
      branch: null,
      write: false,
      state: "stopped",
      started: now - 12 * 60_000,
      ended: now - 12 * 60_000 + 31_000,
      exit: 1,
      why: "stopped",
      changed: null,
      command: `coool --coool-lane-wall read-only ${P3D} -- agy -p "Compare the Cycles bake settings…" --model gemini-4-neon-medium --output-format text --print-timeout 840s`,
      log: `${LOGS}/1000001.log`,
      last: "[coool] stopped",
    },
    text: "error: interrupted\n[coool] stopped\n",
    more: [],
  };
  return [running, done, failed, stopped];
}

/** The lane-helper part of the mock backend; empty unless the URL asks for the demo. */
export function mockLaneHelpers() {
  const on = typeof location !== "undefined" && location.search.includes("lanes=demo") && location.search.includes("agents=jobs");
  const all: Mock[] = on ? seed(Date.now()) : [];
  // The running one prints a line now and then; it loops so a screenshot can be taken any time.
  if (on)
    setInterval(() => {
      const m = all.find((x) => x.row.state === "running");
      if (!m) return;
      if (!m.more.length) {
        m.text = OC_LINES.slice(0, 5).join("\n") + "\n";
        m.more = OC_LINES.slice(5);
        m.row.started = Date.now() - 9_000;
      }
      const line = m.more.shift()!;
      m.text += `${line}\n`;
      if (line.trim()) m.row.last = line;
    }, 1400);
  return {
    async laneHelpers(): Promise<LaneHelperRow[]> {
      return all.map((m) => ({ ...m.row }));
    },
    async laneHelperLog(id: number, from: number): Promise<LaneLogChunk> {
      const m = all.find((x) => x.row.id === id);
      if (!m) throw new Error(`no helper ${id}`);
      const b = enc.encode(m.text);
      const start = Math.min(from, b.length);
      return { from: start, text: new TextDecoder().decode(b.slice(start)), next: bytes(m.text), clipped: false, state: m.row.state };
    },
    async laneHelperStop(id: number): Promise<boolean> {
      const m = all.find((x) => x.row.id === id);
      if (!m || m.row.state !== "running") return false;
      m.text += "\n[coool] stopped\n";
      m.more = [];
      Object.assign(m.row, { state: "stopped", ended: Date.now(), why: "stopped", last: "[coool] stopped" });
      return true;
    },
  };
}
