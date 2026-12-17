// Self-test `design` (APP_SPEC "Design panel"): the Design panel in the real app with the stand-in Claude CLI, set up
// by app/scripts/design-e2e.sh. No model, no network. The agent's side is the chat's own `coool-device` design tools,
// called as its CLI would call them (selftest_device_tool, the same path as tools/call); the person's side is clicks
// and keys in the panel.
//
//   1. The agent's first change asks once (the Design gate, "this chat"); its step builds a phone frame with
//      auto-layout, a button component and two instances (one with an override); the panel opens by itself and
//      shows it live, attributed.
//   2. design_render returns a PNG drawn by the panel's renderer (kept in the capture folder).
//   3. The person selects an instance in the layers list; design_context reads that selection back, with a pin.
//   4. The agent changes the frame again; the person's ⌘Z (the panel's Undo) undoes it, in the file too.
//   5. design_export writes PNG, SVG, React and SwiftUI files (the script lists them after the run).
//   6. design_import_html turns a page of the project into an editable frame through the Browser panel.
//   7. 2,000 nodes: the panel pans smoothly (the renderer's frame times are logged as PERF).

import { newChat } from "./lib/actions";
import { useChats } from "./lib/chat";
import { addPin, openFile, setUi } from "./lib/design/store";
import { useStore } from "./store";

export interface DesignKit {
  dir: string;
  shot: (name: string, settle?: number) => Promise<unknown>;
  log: (line: string) => Promise<unknown>;
  sleep: (ms: number) => Promise<unknown>;
  waitFor: <T>(what: string, f: () => T | null | undefined | false, ms?: number) => Promise<T>;
  step: (name: string, f: () => Promise<string | void>) => Promise<void>;
  invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
}

const $ = (sel: string) => document.querySelector<HTMLElement>(sel);
const $$ = (sel: string) => [...document.querySelectorAll<HTMLElement>(sel)];
/** A person's press (pointer down and up) in the middle of an element. */
function press(el: HTMLElement) {
  const r = el.getBoundingClientRect();
  const o = { bubbles: true, cancelable: true, clientX: r.left + r.width / 2, clientY: r.top + r.height / 2, button: 0, buttons: 1, pointerId: 1, isPrimary: true, pointerType: "mouse" };
  el.dispatchEvent(new PointerEvent("pointerdown", o));
  window.dispatchEvent(new PointerEvent("pointerup", { ...o, buttons: 0 }));
  el.dispatchEvent(new MouseEvent("click", o));
}

export function designScenarios(k: DesignKit): Record<string, () => Promise<void>> {
  let chat = -1;
  const tool = (name: string, args: Record<string, unknown> = {}) => k.invoke("selftest_device_tool", { chat, name, args }) as Promise<string>;
  const panel = () => $("[data-design-panel]");
  const version = () => Number(panel()?.dataset.designVersion ?? 0);
  const selection = () => panel()?.dataset.designSelection ?? "";
  const items = () => useChats.getState().chats[chat]?.items ?? [];
  /** Answers the chat's pending request with its "this chat" option (the Design gate). */
  const allowInChat = async (what: string) => {
    const req = await k.waitFor(`the ${what} request`, () => useChats.getState().chats[chat]?.pendingPermission, 20_000);
    const item = items().find((i) => i.kind === "permission" && i.requestId === req);
    if (!item || item.kind !== "permission") throw new Error("no permission card");
    const opt = item.remember.find((r) => r.id === "chat");
    const { answerPermission } = await import("./lib/actions");
    if (opt) answerPermission(chat, req, "always", opt);
    else answerPermission(chat, req, "allow");
    return `${item.tool}: ${item.summary}`;
  };

  return {
    async design() {
      await k.step("design: a chat in Ask mode gets the design tools", async () => {
        const before = new Set(Object.keys(useChats.getState().chats).map(Number));
        const ok = await newChat({ provider: "claude", cwd: k.dir, prompt: "hello", model: null, permissionMode: "default" });
        if (!ok) throw new Error("couldn't start the chat");
        chat = (await k.waitFor("the new chat", () => {
          const i = Object.keys(useChats.getState().chats).map(Number).find((x) => !before.has(x));
          return i === undefined ? null : { i };
        }, 20_000)).i;
        await k.waitFor("the first reply", () => items().some((i) => i.kind === "text" && !i.streaming), 30_000);
        await k.waitFor("the chat on screen", () => $(`[data-chat-timeline="${chat}"]`), 30_000);
        const r = await tool("design_read").catch((e) => String(e));
        if (!/no design file yet/.test(r)) throw new Error(`design_read on an empty project: ${r}`);
        return r;
      });
      if (chat < 0) return;

      await k.step("design: the agent's first change asks once, then builds a screen the panel shows live", async () => {
        const call = tool("design_apply", {
          label: "Sign-in screen",
          ops: [
            { op: "style", kind: "color", id: "primary", name: "Primary", value: "#2F6BFF" },
            { op: "style", kind: "color", id: "ink", name: "Ink", value: "#14161A" },
            { op: "style", kind: "text", id: "title", name: "Title", font: { size: 30, weight: 700 } },
            {
              op: "create", type: "frame", id: "home", name: "Sign in", preset: "iphone", x: 0, y: 0, fill: "#F6F7F9",
              layout: { dir: "column", gap: 16, padding: [72, 24, 24, 24], align: "stretch" },
              children: [
                { type: "text", id: "title", text: "Welcome back", textStyle: "title", fill: "@ink" },
                { type: "text", id: "sub", text: "Sign in to keep designing with your agent.", fill: "#5B6270", font: { size: 16, lineHeight: 22 } },
                { type: "rect", id: "field", name: "Email field", h: 52, fill: "#FFFFFF", radius: 12, stroke: { color: "#DDE1E6", width: 1 } },
                {
                  type: "frame", id: "btn", name: "Button", h: 52, fill: "@primary", radius: 12,
                  layout: { dir: "row", align: "center", justify: "center", padding: [14, 20] },
                  children: [{ type: "text", id: "label", name: "Label", text: "Continue", fill: "#FFFFFF", font: { size: 17, weight: 600 } }],
                },
              ],
            },
            { op: "component", id: "btn" },
            { op: "instance", component: "btn", id: "b1", parent: "home" },
            { op: "instance", component: "btn", id: "b2", parent: "home", fill: "#FFFFFF", stroke: { color: "#DDE1E6", width: 1 }, overrides: { label: { text: "Create account", fill: "@ink" } } },
          ],
        });
        const asked = await allowInChat("Design");
        if (!/Design/.test(asked)) throw new Error(`the request: ${asked}`);
        const text = await call;
        if (!text.startsWith("Applied 7 ops to design/main.coool-design.json as one step “Sign-in screen”")) throw new Error(text);
        // The agent's first design call offers Design mode in a toast; the person takes it.
        await k.waitFor("the Design mode toast", () => $("[data-toast-action='Open Design mode']"), 15_000);
        useStore.getState().setAppMode("design");
        await k.waitFor("Design mode open", () => panel(), 15_000);
        await k.waitFor("the step in the panel", () => panel()?.dataset.designRel === "design/main.coool-design.json" && version() >= 2, 15_000);
        await k.shot("design-agent-step", 900);
        // A second change in this chat doesn't ask again.
        await tool("design_apply", { label: "Tint the title", ops: [{ op: "update", id: "title", fill: "@primary" }] });
        const asks = items().filter((i) => i.kind === "permission").length;
        if (asks !== 1) throw new Error(`${asks} requests`);
        return `${asked}; ${text.split("\n")[0]}`;
      });

      await k.step("design: design_render returns a PNG drawn by the panel's renderer", async () => {
        const t0 = performance.now();
        const r = await tool("design_render", { node: "home" });
        const ms = Math.round(performance.now() - t0);
        const saved = /Screenshot saved: (.+\.png)/.exec(r)?.[1];
        if (!saved) throw new Error(`no picture: ${r}`);
        await k.log(`RENDER ${saved}`);
        return `${r.split("\n")[0]} (${ms} ms)`;
      });

      await k.step("design: the person's selection and pin are read back by design_context", async () => {
        // The layers list (hidden by default in a narrow panel): the person opens it.
        const pk = panel()?.dataset.designKey;
        if (pk) setUi(pk, { layersOpen: true });
        const row = await k.waitFor("b2's layer row", () => $('[data-design-layer="b2"]'), 5_000);
        press(row);
        await k.waitFor("b2 selected", () => selection() === "b2", 5_000);
        // A pin, as the Pin tool drops it (the panel's state; the sync carries it).
        const key = panel()?.dataset.designKey;
        if (key) addPin(key, { x: 60, y: 190, node: "field", note: "make this taller" });
        await k.sleep(500);
        const c = await tool("design_context");
        if (!/Selection \(1\):\n {2}\[b2\] instance of \[btn\]/.test(c)) throw new Error(c);
        if (!/#1 at 60,190 on the page on \[field\].*make this taller/.test(c)) throw new Error(`the pin: ${c}`);
        await k.shot("design-person-selection", 500);
        return c.replace(/\n/g, " | ");
      });

      await k.step("design: the person's Undo undoes the agent's latest step, in the file too", async () => {
        const v0 = version();
        await tool("design_apply", { label: "Dark background", ops: [{ op: "update", id: "home", fill: "#101114" }] });
        await k.waitFor("the change in the panel", () => version() > v0, 5_000);
        const before = await tool("design_read", { node: "home", depth: 0 });
        if (!before.includes("fill=#101114")) throw new Error(before);
        const undo = await k.waitFor("the Undo button", () => $("[data-design-undo]"), 3_000);
        undo.click();
        const after = await (async () => {
          for (let i = 0; i < 30; i++) {
            const t = await tool("design_read", { node: "home", depth: 0 });
            if (t.includes("fill=#F6F7F9")) return t;
            await k.sleep(150);
          }
          throw new Error("the fill didn't come back");
        })();
        return after.split("\n").find((l) => l.startsWith("[home]")) ?? after;
      });

      await k.step("design: design_export writes PNG, SVG, React and SwiftUI", async () => {
        const out: string[] = [];
        for (const format of ["png", "svg", "react", "swiftui"]) {
          const r = await tool("design_export", { node: "home", format });
          if (!r.startsWith("Wrote design/exports/")) throw new Error(`${format}: ${r}`);
          out.push(r.split(" (in the project)")[0].replace("Wrote ", ""));
        }
        await k.log(`EXPORTS ${out.join(", ")}`);
        return out.join(", ");
      });

      await k.step("design: design_import_html turns a project page into an editable frame (through the Browser panel)", async () => {
        const call = tool("design_import_html", { path: "landing.html" });
        // The Browser's own first-use and site rules ask in this chat's mode.
        const asked: string[] = [];
        for (let i = 0; i < 3; i++) {
          const done = await Promise.race([call.then(() => true, () => true), k.sleep(1500).then(() => false)]);
          if (done) break;
          if (useChats.getState().chats[chat]?.pendingPermission) asked.push(await allowInChat("Browser"));
        }
        const r = await call;
        if (!/^Imported .*landing\.html into \[import-\d+\]/.test(r)) throw new Error(r);
        await k.sleep(800);
        // Back to the Design panel to see it.
        const btn = $("[data-design-button] button");
        if (btn && !panel()) btn.click();
        await k.waitFor("the Design panel", () => panel(), 5_000);
        await k.shot("design-imported", 900);
        return `${r.split("(")[0]} · asked: ${asked.join(" / ") || "nothing"}`;
      });

      await k.step("design: 2,000 nodes pan smoothly", async () => {
        const kids = Array.from({ length: 500 }, (_, i) => ({
          type: "frame", x: (i % 25) * 140, y: (i / 25 | 0) * 140, w: 120, h: 120, fill: "#FFFFFF", radius: 10,
          layout: { dir: "column", gap: 6, padding: 10 },
          children: [
            { type: "rect", w: 100, h: 40, fill: i % 3 ? "#DCE6FF" : "#FFE3D6", radius: 6 },
            { type: "text", text: `Card ${i + 1}`, font: { size: 13, weight: 600 } },
            { type: "ellipse", w: 14, h: 14, fill: "#2F6BFF" },
          ],
        }));
        const t0 = performance.now();
        const r = await tool("design_apply", { file: "perf", label: "2,000 nodes", ops: [{ op: "create", type: "frame", id: "board", name: "Board", w: 3500, h: 2800, fill: "#F2F3F5", children: kids }] });
        const applyMs = Math.round(performance.now() - t0);
        if (!r.startsWith("Applied 1 op")) throw new Error(r);
        const key = panel()?.dataset.designKey;
        if (key) await openFile(key, "design/perf.coool-design.json");
        await k.waitFor("the perf file in the panel", () => panel()?.dataset.designRel === "design/perf.coool-design.json", 10_000);
        await k.sleep(1500);
        const canvas = await k.waitFor("the canvas", () => $("[data-design-canvas]"), 3_000);
        const r0 = canvas.getBoundingClientRect();
        window.__designPerf = { frames: 0, lastMs: 0, maxMs: 0 };
        const start = performance.now();
        let frames = 0;
        const gaps: number[] = [];
        let last = performance.now();
        while (performance.now() - start < 2500) {
          const back = Math.floor(frames / 40) % 2 ? -1 : 1;
          canvas.dispatchEvent(new WheelEvent("wheel", { deltaX: 9 * back, deltaY: 6 * back, clientX: r0.left + r0.width / 2, clientY: r0.top + r0.height / 2, bubbles: true, cancelable: true }));
          await new Promise((res) => requestAnimationFrame(() => res(null)));
          const now = performance.now();
          gaps.push(now - last);
          last = now;
          frames++;
        }
        const p = window.__designPerf ?? { frames: 0, lastMs: 0, maxMs: 0 };
        gaps.sort((a, b) => a - b);
        const p95 = gaps[Math.floor(gaps.length * 0.95)] ?? 0;
        const line = `PERF nodes=${1 + kids.length * 4} apply=${applyMs}ms frames=${frames} in 2.5s, frame gap p95=${p95.toFixed(1)}ms, scene draws=${p.frames} max=${p.maxMs.toFixed(1)}ms last=${p.lastMs.toFixed(1)}ms`;
        await k.log(line);
        await k.shot("design-2000-nodes", 600);
        if (p.frames === 0) throw new Error(`the scene never redrew while panning: ${line}`);
        return line;
      });

      await k.step("design: the panel in both themes, a component selected", async () => {
        const key = panel()?.dataset.designKey;
        if (key) await openFile(key, "design/main.coool-design.json");
        await k.waitFor("the main file back", () => panel()?.dataset.designRel === "design/main.coool-design.json", 10_000);
        const row = $('[data-design-layer="btn"]');
        if (row) press(row);
        const st = useStore.getState();
        const was = st.theme;
        st.setThemePref("dark");
        await k.shot("design-dark", 900);
        st.setThemePref("light");
        await k.shot("design-light", 900);
        st.setThemePref(was);
        return `layers: ${$$("[data-design-layer]").length}`;
      });
    },
  };
}
