// Design mode in the browser mock (`pnpm dev`): an in-memory document per file. The real document logic (ops, layout,
// instances, undo) is Rust's (crates/core/src/design); this stand-in applies `create` (with children, absolute places)
// and `update`, so the canvas and the agents on it can be worked on in a browser. `?designAgents=demo` (runAgentsDemo):
// a lead writes a screen live, then two helpers and it draw on the same canvas; `&first=1`: in a project with no design file; `&subs=1`: its own sub-agents,
// which draw on after its turn is over.
import type { Backend } from "./backend";
import type { MockChat } from "./mockChat";
import type { DesignChanged, DesignOpenAsk, DesignPresence, DNode, Doc, DraftBox } from "./design/types";

type DesignApi = Pick<
  Backend,
  | "designList" | "designOpen" | "designApply" | "designPreview" | "designUndo" | "designRedo" | "designMeasure" | "designCheck" | "designSync" | "designUnsync" | "designAsset"
  | "designImportImage" | "designExport" | "designRenderDone" | "designReveal" | "onDesignChanged" | "onDesignNote" | "onDesignRender" | "onDesignOpenAsk" | "designFonts" | "onDesignPresence"
>;
type Raw = Record<string, unknown>;

const docs = new Map<string, Doc>();
const versions = new Map<string, number>();
const changed = new Set<(e: DesignChanged) => void>();
const presence = new Set<(e: DesignPresence) => void>();
const asks = new Set<(e: DesignOpenAsk) => void>();
const sub = <T,>(set: Set<(e: T) => void>) => (cb: (e: T) => void) => {
  set.add(cb);
  return () => void set.delete(cb);
};

const empty = (): Doc => ({ format: "coool-design", version: 1, pages: [{ id: "page-1", name: "Page 1", children: [] }], styles: {}, nodes: {} }) as unknown as Doc;
const pathOf = (cwd: string, rel: string) => `${cwd}/${rel}`;

/** `fill: "#…"` as the document keeps it. */
const paints = ({ fill, ...n }: Raw): Raw => (typeof fill === "string" ? { ...n, fills: [{ type: "solid", color: fill }] } : n);

/** The ops on a copy: the new document and the ids created and changed, parents before children. */
function run(doc: Doc, ops: Raw[]): { doc: Doc; ids: string[]; made: Set<string> } {
  const d = structuredClone(doc);
  const nodes = d.nodes as Record<string, DNode & { children?: string[] }>;
  const ids: string[] = [];
  const made = new Set<string>();
  const create = (n: Raw, parent: string, path: string) => {
    const { op: _op, id: given, children, parent: _p, ...rest } = paints(n);
    const id = typeof given === "string" ? given : path;
    nodes[id] = { x: 0, y: 0, w: 100, h: 20, ...rest, parent, ...(Array.isArray(children) || n.type === "frame" ? { children: [] } : {}) } as unknown as DNode;
    const list = nodes[parent] ? (nodes[parent].children ??= []) : d.pages[0].children;
    if (!list.includes(id)) list.push(id);
    ids.push(id);
    made.add(id);
    (children as Raw[] | undefined)?.forEach((c, i) => create(c, id, `${id}.${i}`));
  };
  ops.forEach((o, i) => {
    if (o.op === "create") create(o, typeof o.parent === "string" && nodes[o.parent] ? o.parent : d.pages[0].id, `n${Object.keys(doc.nodes).length}-${i}`);
    else if (o.op === "update" && typeof o.id === "string" && nodes[o.id]) {
      const { op: _op, id, ...rest } = paints(o);
      Object.assign(nodes[id as string], rest);
      ids.push(id as string);
    }
  });
  return { doc: d, ids, made };
}

export function applyAs(cwd: string, rel: string, ops: Raw[], label: string, author: DesignChanged["author"]) {
  const k = pathOf(cwd, rel);
  const r = run(docs.get(k) ?? empty(), ops);
  docs.set(k, r.doc);
  const version = (versions.get(k) ?? 0) + 1;
  versions.set(k, version);
  const nodes = Object.fromEntries(Object.entries(r.doc.nodes).filter(([id, n]) => r.ids.includes(id) || n.children?.some((c) => r.made.has(c))));
  changed.forEach((f) => f({ path: k, version, change: { nodes, pages: r.doc.pages }, author, label, kind: "step", canUndo: true, canRedo: false, touched: r.ids }));
  return { version };
}

export function mockDesign(): DesignApi {
  const no = async () => {
    throw new Error("This needs the coool app");
  };
  return {
    designList: async (cwd) => [...docs.keys()].filter((k) => k.startsWith(`${cwd}/`)).map((k) => ({ rel: k.slice(cwd.length + 1), name: k.slice(k.lastIndexOf("/") + 1).replace(".coool-design.json", ""), modified: Date.now() })) as unknown as Awaited<ReturnType<Backend["designList"]>>,
    designOpen: async (cwd, rel, create) => {
      const r = rel ?? "design/main.coool-design.json";
      const k = pathOf(cwd, r);
      if (!docs.has(k)) {
        if (!create) throw new Error("No such design file");
        docs.set(k, empty());
      }
      return { path: k, rel: r, doc: structuredClone(docs.get(k)!), version: versions.get(k) ?? 1, canUndo: false, canRedo: false } as unknown as Awaited<ReturnType<Backend["designOpen"]>>;
    },
    designApply: async (cwd, rel, ops, label) => applyAs(cwd, rel, ops as unknown as Raw[], label, { kind: "person", name: "You" }),
    designPreview: async (cwd, rel, ops) => {
      const { doc, ids, made } = run(docs.get(pathOf(cwd, rel)) ?? empty(), ops);
      const at = (id: string): { x: number; y: number } => {
        const n = doc.nodes[id];
        const p = n && doc.nodes[n.parent] ? at(n.parent) : { x: 0, y: 0 };
        return { x: p.x + (n?.x ?? 0), y: p.y + (n?.y ?? 0) };
      };
      const boxes = ids.map((id): DraftBox => {
        const n = doc.nodes[id] as DNode & { radius?: number; text?: string };
        return { id, parent: n.parent, type: n.type, name: n.name ?? "", ...at(id), w: n.w, h: n.h, radius: typeof n.radius === "number" ? n.radius : 0, text: n.text ?? null, new: made.has(id) };
      });
      return { boxes, applied: ops.length, page: doc.pages[0].id };
    },
    designUndo: async () => null,
    designRedo: async () => null,
    designMeasure: async () => {},
    designCheck: async () => true,
    designSync: async () => {},
    designUnsync: async () => {},
    designAsset: no,
    designImportImage: no,
    designExport: no,
    designRenderDone: async () => {},
    designReveal: async () => {},
    onDesignChanged: sub(changed),
    onDesignNote: () => () => {},
    onDesignRender: () => () => {},
    onDesignOpenAsk: sub(asks),
    designFonts: async () => [],
    onDesignPresence: sub(presence),
  };
}

// ---------- the agents' demo ----------

const TOOL = (t: string) => `mcp__coool-device__design_${t}`;
const REL = "design/main.coool-design.json";
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

const words = (id: string, x: number, y: number, w: number, h: number, text: string, size: number, fill: string, weight = 400): Raw => ({ type: "text", id, name: text, x, y, w, h, text, fill, font: { size, weight } });
const box = (id: string, name: string, x: number, y: number, w: number, h: number, fill: string, radius = 12): Raw => ({ type: "rect", id, name, x, y, w, h, fill, radius });

function screen(id: string, name: string, x: number, accent: string, title: string, rows: string[]): Raw {
  return {
    op: "create", type: "frame", id, name, x, y: 0, w: 390, h: 760, fill: "#F6F7F9", radius: 28,
    children: [
      words(`${id}-t`, 24, 72, 320, 38, title, 30, "#14161A", 700),
      words(`${id}-s`, 24, 116, 330, 22, "Everything in one calm place.", 16, "#5B6270"),
      box(`${id}-hero`, "Hero", 24, 160, 342, 168, accent, 20),
      ...rows.flatMap((r, i) => [box(`${id}-c${i}`, r, 24, 350 + i * 84, 342, 72, "#FFFFFF", 16), box(`${id}-i${i}`, "Icon", 40, 366 + i * 84, 40, 40, accent, 12), words(`${id}-r${i}`, 96, 376 + i * 84, 220, 20, r, 16, "#14161A", 600)]),
      box(`${id}-b`, "Button", 24, 684, 342, 52, accent, 14),
      words(`${id}-bt`, 160, 700, 80, 20, "Continue", 16, "#FFFFFF", 600),
    ],
  };
}

/** One step as a real agent makes it: the call streams in, starts, lands and ends. */
async function step(c: MockChat, n: number, label: string, ops: Raw[], ms = 3200) {
  const id = `d-${c.id}-${n}`;
  const json = JSON.stringify({ label, file: REL, ops });
  const parts = Math.ceil(ms / 120);
  for (let i = 0; i < parts; i++) {
    c.emit({ type: "tool_input", id, name: TOOL("apply"), delta: json.slice(Math.floor((json.length * i) / parts), Math.floor((json.length * (i + 1)) / parts)), parent_tool_id: null });
    await wait(120);
  }
  c.emit({ type: "tool_start", id, name: TOOL("apply"), summary: label, input: { label, file: REL, ops }, parent_tool_id: null });
  await wait(150);
  applyAs(c.cwd, REL, ops, label, { kind: "agent", name: "Claude", provider: "claude", chat: c.id, call: id });
  c.emit({ type: "tool_end", id, ok: true, output: `Applied ${ops.length} op` });
}
async function look(c: MockChat, n: number, tool: "read" | "render", node: string, ms: number) {
  const id = `l-${c.id}-${n}`;
  c.emit({ type: "tool_start", id, name: TOOL(tool), summary: tool, input: { node }, parent_tool_id: null });
  await wait(ms);
  c.emit({ type: "tool_end", id, ok: true, output: "" });
}

/** The lead's own sub-agents, as Claude Code runs them: their Agent calls answer at once, the lead's turn ends, they draw
 *  on (a sub-agent's calls come whole, never in pieces). */
async function runSubAgents(lead: MockChat, refresh: () => void) {
  const plan = [
    { id: "ag-1", title: "Library screen", accent: "#12A594", x: 460, rows: ["Recent", "Starred", "Archive"] },
    { id: "ag-2", title: "Profile screen", accent: "#8E4EC6", x: 920, rows: ["Account", "Sync", "Privacy"] },
  ];
  const at = new Set<string>();
  const say = () => lead.emit({ type: "agents_running", tool_ids: [...at] });
  const call = async (sub: string, n: number, tool: string, input: Raw, ms: number, then?: (id: string) => void) => {
    const id = `${sub}-${n}`;
    lead.emit({ type: "tool_start", id, name: TOOL(tool), summary: tool, input, parent_tool_id: sub });
    await wait(ms);
    then?.(id);
    lead.emit({ type: "tool_end", id, ok: true, output: "" });
  };
  for (const p of plan) {
    lead.emit({ type: "tool_start", id: p.id, name: "Agent", summary: p.title, input: { description: p.title, prompt: `Draw the ${p.title}` }, parent_tool_id: null });
    at.add(p.id);
    say();
    lead.emit({ type: "tool_end", id: p.id, ok: true, output: "Async agent launched successfully." });
  }
  const work = Promise.all(
    plan.map(async (p, i) => {
      await wait(800 + i * 1200);
      await call(p.id, 1, "read", { node: "start" }, 1500);
      await wait(3000);
      const ops = [screen(`s${i}`, p.title, p.x, p.accent, p.title.split(" ")[0], p.rows)];
      await call(p.id, 2, "apply", { label: p.title, file: REL, ops }, 400, (id) => applyAs(lead.cwd, REL, ops, p.title, { kind: "agent", name: "Claude", provider: "claude", chat: lead.id, call: id }));
      await wait(2000);
      await call(p.id, 3, "render", { node: `s${i}` }, 2500);
      await wait(1500 + i * 3000);
      at.delete(p.id);
      say();
    }),
  );
  await wait(2000);
  lead.emit({ type: "turn_end", duration_ms: 4_000, ok: true });
  lead.setState("idle");
  refresh();
  await work;
}

export async function runAgentsDemo(lead: MockChat, helpers: MockChat[], first: boolean, refresh: () => void, subs = false) {
  if (!first) applyAs(lead.cwd, REL, [screen("start", "Start", 0, "#7A8699", "Fieldnotes", ["Today", "Places"])], "Start", { kind: "person", name: "You" });
  lead.emit({ type: "user_message", id: "u1", text: "Design the onboarding, and the library and profile screens", steer: false });
  lead.setState("working");
  await wait(2500);
  if (subs) return runSubAgents(lead, refresh);
  if (!first) await look(lead, 0, "read", "start", 1800);
  await step(lead, 1, "Onboarding screen", [screen("onb", "Onboarding", 460, "#2F6BFF", "Welcome", ["Capture anything", "Find it again", "Share a trip"])], 5000);
  await wait(1500);
  const plan = [
    { title: "Library screen", accent: "#12A594", x: 920, rows: ["Recent", "Starred", "Archive"] },
    { title: "Profile screen", accent: "#8E4EC6", x: 1380, rows: ["Account", "Sync", "Privacy"] },
  ];
  await Promise.all([
    ...helpers.map(async (h, i) => {
      const p = plan[i];
      h.helper = { parent: lead.id, depth: 1, model: "sonnet", title: p.title, worktree: null, done: false };
      h.emit({ type: "user_message", id: "u1", text: `Draw the ${p.title}`, steer: false });
      h.setState("working");
      refresh();
      await wait(600 + i * 900);
      await step(h, 1, p.title, [screen(`h${i}`, p.title, p.x, p.accent, p.title.split(" ")[0], p.rows)], 5200 + i * 1500);
      await look(h, 2, "render", `h${i}`, 2500);
      await step(h, 3, "Warmer hero", [{ op: "update", id: `h${i}-hero`, h: 150, fill: "#FFB454" }], 900);
      await wait(4000);
      h.emit({ type: "turn_end", duration_ms: 20_000, ok: true });
      h.setState("idle");
      refresh();
    }),
    (async () => {
      await look(lead, 2, "render", "onb", 3000);
      presence.forEach((f) => f({ chat: lead.id, cwd: lead.cwd, rel: REL, author: { kind: "agent", name: "Claude", provider: "claude", chat: lead.id }, x: 655, y: 244, ids: ["onb-hero"], say: "A photo would sit well here." }));
      await wait(5000);
      await step(lead, 3, "Onboarding: page dots", [box("dots", "Page dots", 620, 640, 70, 8, "#C9CFDA", 4)].map((b) => ({ op: "create", ...b })), 1500);
      await wait(9000);
    })(),
  ]);
  lead.emit({ type: "turn_end", duration_ms: 60_000, ok: true });
  lead.setState("idle");
  refresh();
}
