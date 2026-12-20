// Self-test `design` (APP_SPEC "Design mode" and "Design panel"): Design mode in the real app with the stand-in Claude
// CLI, set up by app/scripts/design-e2e.sh. No model, no network. The agent's side is the chat's own `coool-device`
// design tools, called as its CLI would call them (selftest_device_tool, the same path as tools/call); the person's
// side is clicks, keys and pointer events on the DOM (`[data-design-panel]` is DesignMode's root).
//
//   1. The agent's first change asks once (the Design gate, "this chat"); its step builds a phone frame with
//      auto-layout, a button component and two instances (one with an override), and offers Design mode in a toast.
//   2. Mode switch: Code mode first; the toast's "Open Design mode" (else ⌘⇧D) opens Design mode (appMode, the panel
//      visible, the sidebar inert, the composer hidden), shows the step live; ⌘⇧D goes back (the composer is visible
//      again), the title bar's switch returns to Design.
//   3. design_render returns a PNG drawn by the panel's renderer (kept in the capture folder).
//   4. The person selects an instance in the layers list; design_context reads that selection back, with a pin.
//   5. Floating chat: with a selection and a pin (and the selection's Snapshot chip plus a pasted picture) the person
//      types "make this bigger" and presses Enter; the chat's user message carries the "[Design mode ..." preamble,
//      the text and both pictures as attachments; the stand-in's reply shows in the card;
//      the card collapses to its pill and opens again.
//   6. The agent changes the frame again; the person's Undo undoes it, in the file too.
//   7. design_export writes PNG, JPG, PDF, SVG, React and SwiftUI files (the script lists them after the run and
//      draws the PDF's page with sips).
//   8. design_import_html turns a page of the project into an editable frame through the Browser panel.
//   9. Pen and boolean: the Pen tool and three clicks and a closing click make a closed three-point vector; two rects
//      (the agent's) are combined with ⌥⇧S into a "subtract" boolean; ⌘E flattens it into a vector.
//  10. Effects: a drop shadow from the inspector's Effects +; the agent adds an inner shadow, a background blur, a
//      linear gradient fill and a dashed outside stroke; design_render returns a PNG larger than 1 KB.
//  11. Variants: the agent builds a Button variant set (Size=sm / Size=lg, a bound Label) and an instance; the person
//      switches Size in the inspector's Component section: the instance follows lg and keeps its Label override.
//      Editing lg's own Size to sm is refused (a duplicate); adding a property puts it on both members.
//  11b. Rotation: the agent's new tag animates in; the person types 30° in the inspector; design_read shows rot=30,
//      the SVG export and the renderer's picture follow (its turned box); Rotate 90° makes it 120°.
//  12. Prototype and Present: Home and Detail frames, a click link with a slide-left transition and the start frame;
//      Present opens on Home (390x844), the hotspot leads to Detail (640x480, shown at its own size) within 2 s,
//      Escape closes it.
//  13. Comments: the Comment tool (C), a click on a node, a composer; a marker appears; the agent reads the thread
//      with design_comments, replies with the comment op, and the open card shows its reply.
//  14. The agent's cursor: design_point shows it with the agent's name (and its bubble); a design_apply shows it too.
//  15. Screenshots of Design mode in light and dark, the inspector with a gradient fill and effects, and rulers on.
//  16. 2,000 nodes: the canvas pans smoothly; PERF lines for the tiled path and the direct path (window.__designTiles
//      = false) with the max and p95 frame times.
//  17. The main file in both themes, a component selected.

import { newChat } from "./lib/actions";
import { useChats } from "./lib/chat";
import { camStoreKey, addPin, getUi, openFile, setUi, useCams, useDesign } from "./lib/design/store";
import { renderNodePng } from "./lib/design/scene";
import { reducedMotion, setMotionPref } from "./lib/motion";
import { useStore } from "./store";
import { absOf } from "./lib/design/doc";
import { canvasSizes } from "./components/design/actions";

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

/** A person's pointer event on the canvas element (pointer capture is faked: a synthetic pointer id isn't capturable). */
function ptr(el: HTMLElement, type: "pointerdown" | "pointerup", x: number, y: number) {
  el.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, button: 0, buttons: type === "pointerup" ? 0 : 1, pointerId: 1, isPrimary: true, pointerType: "mouse" }));
}
interface Mods {
  meta?: boolean;
  shift?: boolean;
  alt?: boolean;
}
/** A keydown as the person's keyboard sends it (on `el`, bubbling up to the app's handlers). */
function key(el: EventTarget, k: string, code: string, m: Mods = {}) {
  el.dispatchEvent(new KeyboardEvent("keydown", { key: k, code, metaKey: !!m.meta, shiftKey: !!m.shift, altKey: !!m.alt, bubbles: true, cancelable: true }));
}
/** Types into a React-controlled field (the native setter, then the event React listens to). */
function setValue(el: HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement, v: string) {
  const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : el instanceof HTMLSelectElement ? HTMLSelectElement.prototype : HTMLInputElement.prototype;
  Object.getOwnPropertyDescriptor(proto, "value")?.set?.call(el, v);
  el.dispatchEvent(new Event(el instanceof HTMLSelectElement ? "change" : "input", { bubbles: true }));
}
/** On screen: laid out, not inert, not hidden. */
function visible(el: Element | null | undefined): el is HTMLElement {
  return !!el && el.getClientRects().length > 0 && !el.closest("[inert]") && getComputedStyle(el).visibility !== "hidden";
}
/** Frame times of a pan on `canvas` for `ms`: the gaps between animation frames, and the scene's own draw times. */
async function pan(canvas: HTMLElement, ms: number) {
  const r0 = canvas.getBoundingClientRect();
  window.__designPerf = { frames: 0, lastMs: 0, maxMs: 0 };
  const start = performance.now();
  let frames = 0;
  const gaps: number[] = [];
  let last = performance.now();
  while (performance.now() - start < ms) {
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
  return { frames, draws: p.frames, drawMax: p.maxMs, drawLast: p.lastMs, p95: gaps[Math.floor(gaps.length * 0.95)] ?? 0, max: gaps[gaps.length - 1] ?? 0 };
}

export function designScenarios(k: DesignKit): Record<string, () => Promise<void>> {
  let chat = -1;
  const tool = (name: string, args: Record<string, unknown> = {}) => k.invoke("selftest_device_tool", { chat, name, args }) as Promise<string>;
  const panel = () => $("[data-design-panel]");
  const version = () => Number(panel()?.dataset.designVersion ?? 0);
  const selection = () => panel()?.dataset.designSelection ?? "";
  const items = () => useChats.getState().chats[chat]?.items ?? [];
  const mode = () => useStore.getState().appMode;
  const panelKey = () => panel()?.dataset.designKey ?? "";
  /** The open document of the person's panel (the store's copy, which follows Rust's events). */
  const cur = () => {
    const rel = panel()?.dataset.designRel;
    return rel ? Object.values(useDesign.getState().docs).find((e) => e.rel === rel) : undefined;
  };
  const node = (id: string) => cur()?.doc.nodes[id];
  const nodesOf = (type: string) => Object.entries(cur()?.doc.nodes ?? {}).filter(([, n]) => n.type === type);
  const pageId = () => getUi(panelKey()).page ?? cur()?.doc.pages[0]?.id ?? "";
  const canvasEl = () => $("[data-design-canvas]");
  /** A page point on screen, by the camera as it is now. */
  const screen = (px: number, py: number) => {
    const r = canvasEl()?.getBoundingClientRect();
    const e = cur();
    if (!r || !e) throw new Error("no canvas");
    const cam = useCams.getState().cams[camStoreKey(panelKey(), e.rel, pageId())] ?? { x: -200, y: -150, zoom: 1 };
    return { x: r.left + (px - cam.x) * cam.zoom, y: r.top + (py - cam.y) * cam.zoom };
  };
  /** A click on the canvas at a page point (down and up on the canvas element). */
  const clickAt = (px: number, py: number) => {
    const cv = canvasEl();
    if (!cv) throw new Error("no canvas");
    Object.assign(cv, { setPointerCapture() {}, releasePointerCapture() {} });
    const p = screen(px, py);
    ptr(cv, "pointerdown", p.x, p.y);
    ptr(cv, "pointerup", p.x, p.y);
  };
  /** Switches the person's panel to a design file of this project and waits for it. */
  const openRel = async (name: string) => {
    const rel = `design/${name}.coool-design.json`;
    await openFile(panelKey(), rel);
    await k.waitFor(`${name} in the panel`, () => panel()?.dataset.designRel === rel && cur()?.rel === rel, 10_000);
    await k.sleep(300);
  };
  const cmdShiftD = () => key(window, "D", "KeyD", { meta: true, shift: true });
  const composerShown = () => $$("[data-chat-composer]").some((c) => visible(c));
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
        useStore.getState().setAppMode("code");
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
        // The agent's first design call offers Design mode in a toast (the next step takes it).
        await k.waitFor("the Design mode toast", () => $("[data-toast-action='Open Design mode']"), 15_000);
        if (mode() !== "code") throw new Error(`the agent's call switched the mode itself: ${mode()}`);
        // A second change in this chat doesn't ask again.
        await tool("design_apply", { label: "Tint the title", ops: [{ op: "update", id: "title", fill: "@primary" }] });
        const asks = items().filter((i) => i.kind === "permission").length;
        if (asks !== 1) throw new Error(`${asks} requests`);
        return `${asked}; ${text.split("\n")[0]}`;
      });

      await k.step("design: Design mode opens from the toast, the sidebar goes inert, ⌘⇧D and the switch go back and forth", async () => {
        if (mode() !== "code") throw new Error(`started in ${mode()} mode`);
        if (!composerShown()) throw new Error("no chat composer in Code mode");
        const via: string[] = [];
        const act = $("[data-toast-action='Open Design mode']");
        if (act) {
          act.click();
          via.push("the toast");
        } else {
          cmdShiftD();
          via.push("⌘⇧D (the toast was gone)");
        }
        await k.waitFor("appMode design", () => mode() === "design", 5_000);
        const p = await k.waitFor("the Design mode panel on screen", () => (visible(panel()) ? panel() : null), 15_000);
        if (!$("[data-sidebar-open]")?.closest("[inert]")) throw new Error("the sidebar isn't inert in Design mode");
        if (composerShown()) throw new Error("the chat composer is still usable in Design mode");
        await k.waitFor("the step in the panel", () => p.dataset.designRel === "design/main.coool-design.json" && version() >= 2, 15_000);
        await k.shot("design-agent-step", 900);
        // ⌘⇧D back to Code: the chat and its composer are there again.
        cmdShiftD();
        await k.waitFor("appMode code", () => mode() === "code", 5_000);
        await k.waitFor("the chat composer back", () => (composerShown() ? true : null), 10_000);
        if (visible(panel())) throw new Error("the Design panel is still on screen in Code mode");
        via.push("⌘⇧D back");
        // The title bar's switch returns to Design mode, on the same file.
        const sw = await k.waitFor("the Design switch", () => $('[data-mode-switch] [data-mode="design"]'), 3_000);
        sw.click();
        await k.waitFor("appMode design again", () => mode() === "design", 5_000);
        await k.waitFor("the panel back", () => (visible(panel()) && panel()?.dataset.designRel === "design/main.coool-design.json" ? true : null), 10_000);
        via.push("the switch");
        return via.join(", ");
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

      await k.step("design: the floating chat sends the selection and pin with the person's text, shows the reply, collapses to a pill", async () => {
        const kk = panelKey();
        await k.waitFor("the chat card", () => $('[data-design-chat="card"]'), 5_000);
        // The floating chat in its four states, in both themes (idle first, before the selection and pin exist).
        const st0 = useStore.getState();
        const was0 = st0.theme;
        const both = async (name: string) => {
          for (const th of ["light", "dark"] as const) {
            st0.setThemePref(th);
            await k.shot(`floatchat-${name}-${th}`, 450);
          }
          st0.setThemePref(was0);
        };
        await both("idle");
        setUi(kk, { selection: ["b2"] });
        addPin(kk, { x: 80, y: 240, node: "b1", note: "bigger please" });
        await k.waitFor("the selection chip", () => $("[data-design-chat-chips]"), 5_000);
        const field = await k.waitFor("the chat's field", () => {
          const f = $("[data-design-chat-input]") as HTMLTextAreaElement | null;
          return f && !f.disabled ? f : null;
        }, 10_000);
        // A pasted picture and the selection's Snapshot chip ride along as attachments.
        await k.waitFor("the Snapshot chip", () => $("[data-design-chat-snapshot]"), 8_000);
        const png = Uint8Array.from(atob("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=="), (c) => c.charCodeAt(0));
        const paste = new Event("paste", { bubbles: true, cancelable: true });
        Object.defineProperty(paste, "clipboardData", { value: { files: [new File([png], "image.png", { type: "image/png" })], items: [], types: ["Files"], getData: () => "" } });
        field.dispatchEvent(paste);
        await k.waitFor("the pasted picture's chip", () => Number($("[data-design-chat-attachments]")?.dataset.designChatAttachments ?? 0) >= 2, 8_000);
        const nAtt = Number($("[data-design-chat-attachments]")?.dataset.designChatAttachments ?? 0);
        await both("chips");
        const before = items().length;
        setValue(field, "make this bigger");
        await k.waitFor("the send button enabled", () => ($("[data-design-chat-send]") as HTMLButtonElement | null)?.disabled === false, 3_000);
        key(field, "Enter", "Enter");
        if (await k.waitFor("the working line", () => $("[data-design-chat-status]"), 1_500).catch(() => null)) await both("working");
        const sent = await k.waitFor("the user message with the preamble", () => {
          const it = items().slice(before).find((i) => i.kind === "prompt" && i.text.includes("make this bigger"));
          return it && it.kind === "prompt" ? it : null;
        }, 15_000);
        for (const part of ["[Design mode", "[b2]", "bigger please", "make this bigger"]) if (!sent.text.includes(part)) throw new Error(`the message lacks ${part}: ${sent.text}`);
        const atts = (sent.attachments ?? []).map((a) => a.name);
        if (atts.length < 2) throw new Error(`the message carries ${atts.length} attachments (${atts.join(", ")}), wanted the picture and the snapshot`);
        // The stand-in's reply (its own text item after the message) shows in the card's reply area.
        const at = items().findIndex((i) => i.key === sent.key);
        await k.waitFor("the stand-in's reply", () => items().slice(at + 1).some((i) => i.kind === "text" && i.parent === null && !i.streaming && i.text.trim().length > 0), 30_000);
        await k.waitFor("the reply in the card", () => {
          const r = $("[data-design-chat-reply]");
          return visible(r) && (r.textContent ?? "").trim().length > 0 ? r : null;
        }, 10_000);
        const reply = ($("[data-design-chat-reply]")?.textContent ?? "").trim();
        await both("reply");
        // Collapse to the pill, open it again.
        $("[data-design-chat-collapse]")?.click();
        const pill = await k.waitFor("the pill", () => $('[data-design-chat="pill"]'), 5_000);
        const pillName = pill.getAttribute("aria-label") ?? "";
        if (!/^Ask /.test(pillName)) throw new Error(`the pill says "${pillName}"`);
        await both("pill");
        press(pill);
        await k.waitFor("the card again", () => $('[data-design-chat="card"]'), 5_000);
        return `${sent.text.split("\n")[0].slice(0, 100)} + ${nAtt} chips, attachments ${atts.join(", ")} -> reply "${reply.slice(0, 60)}"`;
      });

      await k.step("design: the person's Undo undoes the agent's latest step, in the file too", async () => {
        const v0 = version();
        await tool("design_apply", { label: "Dark background", ops: [{ op: "update", id: "home", fill: "#101114" }] });
        await k.waitFor("the change in the panel", () => version() > v0, 5_000);
        const before = await tool("design_read", { node: "home", depth: 0 });
        if (!before.includes("fills=#101114")) throw new Error(before);
        const undo = await k.waitFor("the Undo button", () => $("[data-design-undo]"), 3_000);
        undo.click();
        const after = await (async () => {
          for (let i = 0; i < 30; i++) {
            const t = await tool("design_read", { node: "home", depth: 0 });
            if (t.includes("fills=#F6F7F9")) return t;
            await k.sleep(150);
          }
          throw new Error("the fill didn't come back");
        })();
        return after.split("\n").find((l) => l.startsWith("[home]")) ?? after;
      });

      await k.step("design: a file edit from a shell reaches the open canvas within 1 s, with the note, and the history is cut", async () => {
        if (!panel()) throw new Error("no design panel is showing");
        const before = JSON.stringify(node("home")?.fills ?? null);
        // design-e2e.sh watches the log for this line and rewrites the open file with the shell, as an agent's file tool would.
        const t0 = performance.now();
        await k.log("OUTSIDE-READY");
        await k.waitFor("the shell's edit on the canvas", () => /AB12CD/i.test(JSON.stringify(node("home")?.fills ?? null)), 4_000);
        const ms = Math.round(performance.now() - t0);
        const noted = !!$("[data-design-outside]");
        await k.log(`OUTSIDE canvas updated ${ms} ms after the shell edit was asked for (before: ${before}); note shown: ${noted}`);
        if (!noted) throw new Error("no 'Updated from outside' note");
        if (ms > 1500) throw new Error(`the canvas took ${ms} ms`);
        if (cur()?.canUndo) throw new Error("undo still reaches across the reload");
        return `${ms} ms`;
      });

      await k.step("design: design_export writes PNG, JPG, PDF, SVG, React and SwiftUI", async () => {
        const out: string[] = [];
        for (const format of ["png", "jpg", "pdf", "svg", "react", "swiftui"]) {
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
        // Back to Design mode to see it.
        if (mode() !== "design") useStore.getState().setAppMode("design");
        await k.waitFor("the Design panel", () => (visible(panel()) ? panel() : null), 10_000);
        await k.shot("design-imported", 900);
        return `${r.split("(")[0]} · asked: ${asked.join(" / ") || "nothing"}`;
      });

      // ---- Design mode v2, on its own files (design/v2 and design/proto) so the steps above stay as they were ----
      await k.step("design: the Pen tool draws a closed triangle; ⌥⇧S subtracts two rects into a boolean; ⌘E flattens it", async () => {
        const made = await tool("design_apply", {
          file: "v2",
          label: "Stage and card",
          ops: [
            { op: "create", type: "frame", id: "stage", name: "Stage", x: 0, y: 0, w: 700, h: 500, fill: "#FFFFFF" },
            { op: "create", type: "frame", id: "card", name: "Card", x: 760, y: 0, w: 240, h: 160, fill: "#FFFFFF", radius: 16 },
          ],
        });
        if (!made.startsWith("Applied 2 ops to design/v2.coool-design.json")) throw new Error(made);
        await openRel("v2");
        $('[data-design-inspector-tab="design"]')?.click();
        setUi(panelKey(), { inspectorOpen: true, selection: [] });
        // The Pen tool from the top bar; three corner clicks and a click on the first point close the path.
        const penBtn = await k.waitFor("the Pen button", () => $('[data-design-tool="pen"]'), 5_000);
        penBtn.click();
        await k.waitFor("the Pen tool active", () => panel()?.dataset.designToolNow === "pen", 3_000);
        const before = new Set(nodesOf("vector").map(([id]) => id));
        for (const [x, y] of [[100, 100], [350, 100], [225, 300], [100, 100]]) {
          clickAt(x, y);
          await k.sleep(60);
        }
        const tri = await k.waitFor("the closed vector", () => nodesOf("vector").find(([id, n]) => !before.has(id) && n.paths?.[0]?.points.length === 3 && n.paths[0].closed), 10_000);
        const triId = tri[0];
        $('[data-design-tool="move"]')?.click();
        await k.waitFor("the Move tool back", () => panel()?.dataset.designToolNow === "move", 3_000);

        // Two rects from the agent, both selected by the person, then ⌥⇧S on the canvas root.
        await tool("design_apply", {
          file: "v2",
          label: "Two rects",
          ops: [
            { op: "create", type: "rect", id: "ba", name: "Base", x: 760, y: 220, w: 120, h: 120, fill: "#2F6BFF" },
            { op: "create", type: "rect", id: "bb", name: "Hole", x: 820, y: 260, w: 120, h: 120, fill: "#FF8A3D" },
          ],
        });
        await k.waitFor("both rects in the panel", () => node("ba") && node("bb"), 5_000);
        setUi(panelKey(), { selection: ["ba", "bb"] });
        await k.waitFor("both selected", () => selection() === "ba,bb", 3_000);
        const root = panel();
        if (!root) throw new Error("no panel");
        key(root, "S", "KeyS", { alt: true, shift: true });
        const bo = await k.waitFor("a subtract boolean", () => nodesOf("boolean").find(([, n]) => n.boolOp === "subtract"), 10_000);
        // Flatten it into a vector (⌘E).
        setUi(panelKey(), { selection: [bo[0]] });
        await k.waitFor("the boolean selected", () => selection() === bo[0], 3_000);
        key(root, "e", "KeyE", { meta: true });
        await k.waitFor("the boolean flattened into a vector", () => nodesOf("boolean").length === 0 && nodesOf("vector").some(([id]) => id !== triId && !before.has(id)), 10_000);
        await k.shot("design-pen-boolean", 700);
        return `triangle [${triId}] 3 points closed; boolean [${bo[0]}] subtract; flattened (${nodesOf("vector").length} vectors)`;
      });

      await k.step("design: effects: a drop shadow from the inspector, the agent's inner shadow, blur, gradient and dashed outside stroke, design_render > 1 KB", async () => {
        setUi(panelKey(), { selection: ["card"] });
        await k.waitFor("card selected", () => selection() === "card", 3_000);
        $('[data-design-inspector-tab="design"]')?.click();
        const add = await k.waitFor("the Effects +", () => $('[data-design-section="effects"] [data-design-mini="effect-add"]'), 5_000);
        add.click();
        const fx0 = await k.waitFor("the drop shadow on the card", () => (node("card")?.effects ?? []).find((e) => e.type === "drop-shadow"), 5_000);
        await k.waitFor("the effect row in the inspector", () => $("[data-design-effect='0']"), 3_000);
        // The agent adds the rest, keeping the person's shadow.
        const keep = (node("card")?.effects ?? []).map((e) => ({ ...e }));
        const r = await tool("design_apply", {
          file: "v2",
          label: "Dress the card",
          ops: [
            {
              op: "update", id: "card",
              fills: [{ type: "linear", stops: [{ at: 0, color: "#FFD9A8" }, { at: 1, color: "#F08A7E" }], from: [0, 0], to: [1, 1] }],
              strokes: [{ color: "#2F6BFF", width: 2, align: "outside", dash: [6, 4] }],
              effects: [...keep, { type: "inner-shadow", x: 0, y: 2, blur: 6, color: "#00000040" }, { type: "background-blur", blur: 12 }],
            },
          ],
        });
        if (!r.startsWith("Applied 1 op")) throw new Error(r);
        await k.waitFor("the agent's effects, fill and stroke", () => {
          const n = node("card");
          const types = (n?.effects ?? []).map((e) => e.type).join(",");
          const f = n?.fills?.[0];
          return types === "drop-shadow,inner-shadow,background-blur" && typeof f === "object" && f.type === "linear" && n?.strokes?.[0]?.align === "outside" && n.strokes[0].dash?.join() === "6,4";
        }, 8_000);
        // design_render: the saved PNG is named; the renderer's own picture of the card is a real PNG.
        const out = await tool("design_render", { file: "v2", node: "card" });
        const saved = /Screenshot saved: (.+\.png)/.exec(out)?.[1];
        if (!saved) throw new Error(`no picture: ${out}`);
        const e = cur();
        if (!e) throw new Error("no document");
        const b64 = await renderNodePng(e.doc, "card", 1, 1600, async () => null);
        const bytes = Math.floor((b64.length * 3) / 4);
        if (bytes <= 1024) throw new Error(`the card's PNG is ${bytes} bytes`);
        await k.log(`RENDER ${saved} (card ${bytes} bytes from the renderer)`);
        return `${fx0.type} then ${node("card")?.effects?.length} effects, linear fill, dashed outside stroke; PNG ${bytes} bytes`;
      });

      await k.step("design: variants: the agent builds Button sm / lg, the person switches Size in the inspector, the Label override survives", async () => {
        const r = await tool("design_apply", {
          file: "v2",
          label: "Button variants",
          ops: [
            { op: "create", type: "frame", id: "sm", name: "Size=sm", x: 0, y: 580, w: 80, h: 32, fill: "#2F6BFF", radius: 8, layout: { dir: "row", align: "center", justify: "center" }, children: [{ type: "text", id: "sm-label", name: "Label", text: "Button", fill: "#FFFFFF", font: { size: 13, weight: 600 }, bind: { text: "Label" } }] },
            { op: "create", type: "frame", id: "lg", name: "Size=lg", x: 160, y: 580, w: 120, h: 48, fill: "#2F6BFF", radius: 12, layout: { dir: "row", align: "center", justify: "center" }, children: [{ type: "text", id: "lg-label", name: "Label", text: "Button", fill: "#FFFFFF", font: { size: 16, weight: 600 }, bind: { text: "Label" } }] },
            { op: "component", ids: ["sm", "lg"] },
            { op: "variants", ids: ["sm", "lg"], id: "button", name: "Button" },
            { op: "update", id: "button", props: { Label: { type: "text", default: "Button" } } },
            { op: "instance", component: "sm", id: "b", x: 360, y: 580 },
            { op: "update", id: "b.sm-label", text: "Mine" },
          ],
        });
        if (!r.startsWith("Applied 7 ops")) throw new Error(r);
        await k.waitFor("the instance in the panel", () => node("b")?.component === "sm" && node("b.sm-label")?.text === "Mine", 8_000);
        setUi(panelKey(), { selection: ["b"] });
        $('[data-design-inspector-tab="design"]')?.click();
        const sel = await k.waitFor("the Size select", () => $('[data-design-field="prop-Size"]') as HTMLSelectElement | null, 8_000);
        await k.shot("design-variants", 500);
        setValue(sel, "lg");
        await k.waitFor("the instance on lg", () => node("b")?.component === "lg", 8_000);
        await k.waitFor("the Label override on lg", () => node("b.lg-label")?.text === "Mine", 5_000);
        const b = node("b");
        // Editing a member's variant values: lg can't also be sm (refused inline); a new property goes on every member.
        setUi(panelKey(), { selection: ["lg"] });
        const edit = await k.waitFor("the variant editor", () => $('[data-variant-edit="lg"]'), 8_000);
        const val = await k.waitFor("lg's Size value", () => edit.querySelector<HTMLSelectElement>('[data-design-field="variant-value-Size"] select, select[data-design-field="variant-value-Size"]'), 5_000);
        setValue(val, "sm");
        await k.waitFor("the duplicate refused", () => $("[data-variant-error]"), 5_000);
        if (node("lg")?.variant?.Size !== "lg") throw new Error(`lg's Size became ${node("lg")?.variant?.Size}`);
        const addProp = await k.waitFor("the add-property button", () => edit.querySelector<HTMLElement>('[data-design-mini="variant-add"]'), 3_000);
        addProp.click();
        await k.waitFor("a second property on both members", () => Object.keys(node("sm")?.variant ?? {}).length === 2 && Object.keys(node("lg")?.variant ?? {}).length === 2, 8_000);
        await k.shot("design-variant-edit", 500);
        return `b -> ${b?.component} (${b?.w}x${b?.h}), label "${node("b.lg-label")?.text}"; lg=sm refused; props now ${Object.keys(node("lg")?.variant ?? {}).join("/")}`;
      });

      await k.step("design: rotation: the person turns a layer in the inspector; the read, the SVG and the picture follow; the agent's change animates in", async () => {
        // Motion on for this step (the sandbox Mac's Auto reduces it), so the agent's new layer animates in.
        setMotionPref("off");
        await k.waitFor("motion on", () => !reducedMotion(), 2_000);
        const anim0 = window.__designAnim?.started ?? 0;
        const made = await tool("design_apply", { file: "v2", label: "A tilted tag", ops: [{ op: "create", type: "rect", id: "tilt", name: "Tag", x: 1060, y: 220, w: 120, h: 60, fill: "#7A5CFF", radius: 10 }] });
        if (!made.startsWith("Applied 1 op")) throw new Error(made);
        await k.waitFor("the tag in the panel", () => node("tilt"), 5_000);
        await k.waitFor("the agent's new layer animating in", () => (window.__designAnim?.started ?? 0) > anim0, 3_000);
        const animated = (window.__designAnim?.started ?? 0) - anim0;
        setMotionPref("auto");
        setUi(panelKey(), { selection: ["tilt"] });
        $('[data-design-inspector-tab="design"]')?.click();
        // An unturned layer keeps Rotation behind Position's ⋯.
        (await k.waitFor("Position's ⋯", () => $('[data-design-trigger="distribute"]'), 5_000)).click();
        (await k.waitFor("the Rotation row", () => $('[data-design-menu-item="rotation-show"]'), 3_000)).click();
        const input = await k.waitFor("the rotation field", () => $('[data-design-field="rotation"] input') as HTMLInputElement | null, 5_000);
        input.focus();
        setValue(input, "30");
        key(input, "Enter", "Enter");
        await k.waitFor("the tag turned 30°", () => node("tilt")?.rotation === 30, 5_000);
        const line = await tool("design_read", { file: "v2", node: "tilt", depth: 0 });
        if (!line.includes("rot=30")) throw new Error(line);
        const svg = await tool("design_export", { file: "v2", node: "tilt", format: "svg" });
        if (!svg.startsWith("Wrote design/exports/")) throw new Error(svg);
        const e = cur();
        if (!e) throw new Error("no document");
        // The picture is the box around the turned corners: 120cos30 + 60sin30 ≈ 134 by 120sin30 + 60cos30 ≈ 112.
        const b64 = await renderNodePng(e.doc, "tilt", 1, 1600, async () => null);
        const head = Uint8Array.from(atob(b64.slice(0, 44)), (c) => c.charCodeAt(0));
        const dv = new DataView(head.buffer);
        const pw = dv.getUint32(16), ph = dv.getUint32(20);
        if (Math.abs(pw - 134) > 1 || Math.abs(ph - 112) > 1) throw new Error(`the turned picture is ${pw}x${ph}`);
        // Rotate 90° from the inspector: 120°.
        const r90 = await k.waitFor("Rotate 90°", () => $("[data-design-rotation] button"), 3_000);
        r90.click();
        await k.waitFor("the tag at 120°", () => node("tilt")?.rotation === 120, 5_000);
        await k.shot("design-rotation", 600);
        return `rot=30 in the read, SVG ${svg.split(" (")[0].replace("Wrote ", "")}, picture ${pw}x${ph}; Rotate 90° -> ${node("tilt")?.rotation}; ${animated} layer(s) animated in`;
      });

      await k.step("design: prototype: Present plays Home, the hotspot slides to Detail, Escape closes", async () => {
        const r = await tool("design_apply", {
          file: "proto",
          label: "Home and Detail",
          ops: [
            {
              op: "create", type: "frame", id: "home", name: "Home", x: 0, y: 0, w: 390, h: 844, fill: "#F6F7F9",
              children: [
                { type: "text", id: "hello", text: "Home", fill: "#14161A", x: 24, y: 80, font: { size: 28, weight: 700 } },
                { type: "frame", id: "go", name: "Go", x: 40, y: 700, w: 310, h: 56, fill: "#2F6BFF", radius: 14, children: [{ type: "text", id: "go-label", text: "Open detail", fill: "#FFFFFF", x: 100, y: 16 }] },
              ],
            },
            { op: "create", type: "frame", id: "detail", name: "Detail", x: 500, y: 0, w: 640, h: 480, fill: "#101114", children: [{ type: "text", id: "dt", text: "Detail", fill: "#FFFFFF", x: 24, y: 80, font: { size: 28, weight: 700 } }] },
            { op: "update", id: "go", links: [{ trigger: "click", to: "detail", transition: "slide-left", duration: 200 }] },
            { op: "page", id: "page-1", start: "home" },
          ],
        });
        if (!r.startsWith("Applied 4 ops to design/proto.coool-design.json")) throw new Error(r);
        await openRel("proto");
        const present = await k.waitFor("the Present button", () => (($("[data-design-present]") as HTMLButtonElement | null)?.disabled === false ? $("[data-design-present]") : null), 5_000);
        present.click();
        const pres = await k.waitFor("the Present overlay", () => $("[data-present]"), 5_000);
        await k.waitFor("Home playing", () => pres.dataset.presentFrame === "home", 5_000);
        const size = () => $("[data-present-stage]")?.dataset.presentSize ?? "";
        await k.waitFor("Home's size on the stage", () => size() === "390x844" || size() === "390×844", 3_000);
        const hot = await k.waitFor("the hotspot", () => $("[data-present-hotspot]"), 10_000);
        const t0 = performance.now();
        hot.click();
        await k.waitFor("Detail playing within 2 s", () => pres.dataset.presentFrame === "detail", 2_000);
        const ms = Math.round(performance.now() - t0);
        await k.waitFor("Detail at its own size", () => size() === "640x480" || size() === "640×480", 3_000);
        await k.sleep(300);
        await k.shot("present", 300);
        key(window, "Escape", "Escape");
        await k.waitFor("Present closed", () => ($("[data-present]") ? null : true), 5_000);
        return `home (390x844) -> detail (${size() || "640x480"}) in ${ms} ms, closed with Escape`;
      });

      await k.step("design: Present shows a phone frame and a desktop frame in device mockups, both themes", async () => {
        const r = await tool("design_apply", {
          file: "proto",
          label: "A desktop frame",
          ops: [{ op: "create", type: "frame", id: "desk", name: "Desktop", x: 0, y: 1000, w: 1280, h: 832, fill: "#FFFFFF", children: [{ type: "text", id: "dk", text: "Dashboard", fill: "#14161A", x: 40, y: 60, font: { size: 40, weight: 700 } }] }],
        });
        if (!r.startsWith("Applied")) throw new Error(r);
        await openRel("proto");
        const st = useStore.getState();
        const was = st.theme;
        const present = await k.waitFor("the Present button", () => (($("[data-design-present]") as HTMLButtonElement | null)?.disabled === false ? $("[data-design-present]") : null), 5_000);
        present.click();
        const pres = await k.waitFor("the Present overlay", () => $("[data-present]"), 5_000);
        const thumb = (id: string) => $(`[data-present-thumb="${id}"]`) as HTMLButtonElement | null;
        const seen: string[] = [];
        for (const theme of ["light", "dark"] as const) {
          st.setThemePref(theme);
          for (const [id, want] of [["home", "phone"], ["desk", "laptop"]] as const) {
            if (pres.dataset.presentFrame !== id) (await k.waitFor(`the ${id} thumbnail`, () => thumb(id), 5_000)).click();
            await k.waitFor(`${id} playing`, () => pres.dataset.presentFrame === id, 3_000);
            await k.waitFor(`${id} in a ${want}`, () => pres.dataset.presentDevice === want, 3_000);
            await k.sleep(700);
            await k.shot(`present-${want}-${theme}`, 300);
            seen.push(`${want}/${theme}`);
          }
        }
        st.setThemePref(was);
        key(window, "Escape", "Escape");
        await k.waitFor("Present closed", () => ($("[data-present]") ? null : true), 5_000);
        return seen.join(", ");
      });

      await k.step("design: comments: the Comment tool, a thread on the card, the agent reads and replies", async () => {
        await openRel("v2");
        setUi(panelKey(), { selection: [] });
        const root = panel();
        if (!root) throw new Error("no panel");
        key(root, "c", "KeyC");
        await k.waitFor("the Comment tool", () => panel()?.dataset.designToolNow === "comment", 3_000);
        const o = node("card");
        if (!o) throw new Error("no card");
        clickAt(o.x + o.w / 2, o.y + o.h / 2);
        const composer = await k.waitFor("the comment composer", () => $('[data-comment-card="new"] textarea') as HTMLTextAreaElement | null, 5_000);
        setValue(composer, "Can this be warmer?");
        const send = await k.waitFor("Send comment enabled", () => {
          const b = $("[data-comment-send]") as HTMLButtonElement | null;
          return b && !b.disabled ? b : null;
        }, 3_000);
        send.click();
        await k.waitFor("the comment marker", () => $("[data-comment-marker]"), 8_000);
        const read = await tool("design_comments", { file: "v2" });
        if (!read.includes("Can this be warmer?")) throw new Error(`design_comments: ${read}`);
        const cid = /#(\S+) on \[card\]/.exec(read)?.[1];
        if (!cid) throw new Error(`no thread id: ${read}`);
        const rep = await tool("design_apply", { file: "v2", label: "Reply", ops: [{ op: "comment", reply: cid, text: "Warmed it up" }] });
        if (!rep.startsWith("Applied 1 op")) throw new Error(rep);
        await k.waitFor("the reply in the document", () => cur()?.doc.comments?.find((c) => c.id === cid)?.thread.some((m) => m.text === "Warmed it up"), 8_000);
        const m = await k.waitFor("the marker", () => $(`[data-comment-marker="${cid}"]`), 3_000);
        m.click();
        const card = await k.waitFor("the thread card", () => $(`[data-comment-card="${cid}"]`), 5_000);
        await k.waitFor("the agent's reply in the card", () => ((card.textContent ?? "").includes("Warmed it up") ? true : null), 5_000);
        await k.shot("design-comment-thread", 500);
        m.click();
        return `thread ${cid}: "Can this be warmer?" -> "Warmed it up"`;
      });

      await k.step("design: the agent's cursor shows with its name after design_point and after a design_apply", async () => {
        const say = await tool("design_point", { file: "v2", node: "card", say: "this one" });
        if (!/points at \[card\]/.test(say)) throw new Error(say);
        const c1 = await k.waitFor("the agent's cursor", () => $("[data-agent-cursor]"), 5_000);
        const who = c1.dataset.agentCursor ?? "";
        if (who !== "Claude") throw new Error(`the cursor's name: "${who}"`);
        await k.waitFor("the speech bubble", () => $("[data-agent-say]"), 3_000);
        await k.shot("design-agent-cursor", 400);
        // After a change the cursor follows the work.
        await tool("design_apply", { file: "v2", label: "Nudge the stage", ops: [{ op: "update", id: "stage", fill: "#FAFAFB" }] });
        await k.waitFor("the cursor after design_apply", () => $("[data-agent-cursor]"), 5_000);
        return `cursor "${who}" with a bubble, and after design_apply`;
      });

      await k.step("design: Design mode in both themes, the inspector with a gradient and effects, rulers on", async () => {
        setUi(panelKey(), { selection: ["card"] });
        await k.waitFor("card selected", () => selection() === "card", 3_000);
        $('[data-design-inspector-tab="design"]')?.click();
        const st = useStore.getState();
        const was = st.theme;
        st.setThemePref("light");
        await k.shot("design-v2-light", 900);
        st.setThemePref("dark");
        await k.shot("design-v2-dark", 900);
        // The inspector's Effects in view (the whole window is captured, the section scrolled to).
        const fx = await k.waitFor("the Effects section", () => $('[data-design-section="effects"]'), 5_000);
        fx.scrollIntoView({ block: "center" });
        await k.shot("design-inspector-gradient-effects-dark", 600);
        st.setThemePref("light");
        fx.scrollIntoView({ block: "center" });
        await k.shot("design-inspector-gradient-effects-light", 600);
        // Rulers on with ⇧R, off again after the shot.
        const root = panel();
        if (!root) throw new Error("no panel");
        if (!$("[data-design-rulers]")) key(root, "R", "KeyR", { shift: true });
        await k.waitFor("the rulers", () => $("[data-design-rulers]"), 3_000);
        await k.shot("design-rulers", 600);
        key(root, "R", "KeyR", { shift: true });
        await k.waitFor("the rulers off again", () => ($("[data-design-rulers]") ? null : true), 3_000);
        st.setThemePref(was);
        return "light, dark, inspector close-ups, rulers";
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
        const nodes = 1 + kids.length * 4;
        const line = (path: string, r: Awaited<ReturnType<typeof pan>>) =>
          `PERF ${path} nodes=${nodes} apply=${applyMs}ms frames=${r.frames} in 2.5s, frame gap p95=${r.p95.toFixed(1)}ms max=${r.max.toFixed(1)}ms, scene draws=${r.draws} max=${r.drawMax.toFixed(1)}ms last=${r.drawLast.toFixed(1)}ms`;
        // The tiled path (the default), then the direct path (no tile cache) on the same board.
        delete window.__designTiles;
        const tiled = await pan(canvas, 2500);
        await k.log(line("tiled", tiled));
        await k.shot("design-2000-nodes", 600);
        window.__designTiles = false;
        let direct: Awaited<ReturnType<typeof pan>>;
        try {
          await k.sleep(300);
          direct = await pan(canvas, 2500);
        } finally {
          delete window.__designTiles;
        }
        await k.log(line("direct", direct));
        if (tiled.draws === 0) throw new Error(`the scene never redrew while panning (tiled): ${line("tiled", tiled)}`);
        if (direct.draws === 0) throw new Error(`the scene never redrew while panning (direct): ${line("direct", direct)}`);
        return `${line("tiled", tiled)} | ${line("direct", direct)}`;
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

      await k.step("design: the look, beside Code mode (themes, selection, inspector per layer type, zoom, pixel grid)", async () => {
        const r = await tool("design_apply", {
          file: "look",
          label: "Look board",
          ops: [
            {
              op: "create", type: "frame", id: "phone", name: "Phone", x: 0, y: 0, w: 390, h: 844, fill: "#FFFFFF",
              children: [
                { type: "text", id: "lk-title", name: "Title", x: 24, y: 64, text: "Good morning", fill: "#14161A", font: { size: 28, weight: 700 } },
                { type: "rect", id: "lk-box", name: "Card", x: 24, y: 120, w: 200, h: 120, fill: "#FFFFFF", stroke: { color: "#000000", width: 1 } },
                { type: "image", id: "lk-pic", name: "Photo", x: 24, y: 264, w: 342, h: 220, src: "design/exports/SignIn.png" },
              ],
            },
            { op: "create", type: "frame", id: "tablet", name: "Tablet", x: 460, y: 0, w: 600, h: 440, fill: "#FFFFFF" },
          ],
        });
        if (!r.startsWith("Applied")) throw new Error(r);
        await openRel("look");
        const st = useStore.getState();
        const was = st.theme;
        const e = cur();
        if (!e) throw new Error("no look file");
        const camKey = camStoreKey(panelKey(), e.rel, pageId());
        const setCam = (x: number, y: number, zoom: number) => useCams.setState((c) => ({ cams: { ...c.cams, [camKey]: { x, y, zoom } } }));
        const sel = (ids: string[]) => setUi(panelKey(), { selection: ids });
        // The look on its own: no pins from the steps before.
        setUi(panelKey(), { pins: [] });
        for (const th of ["light", "dark"] as const) {
          st.setThemePref(th);
          st.setAppMode("code");
          await k.shot(`look-code-${th}`, 700);
          st.setAppMode("design");
          await k.waitFor("Design mode", () => visible(panel()), 5_000);
          setCam(-80, -60, 0.62);
          sel([]);
          await k.shot(`look-design-none-${th}`, 900);
          sel(["phone"]);
          await k.shot(`look-design-frame-${th}`, 700);
        }
        st.setThemePref("light");
        for (const [id, name] of [["lk-box", "rect"], ["lk-pic", "image"], ["lk-title", "text"], ["phone", "frame"]] as const) {
          sel([id]);
          await k.shot(`look-inspector-${name}`, 600);
        }
        sel([]);
        $('[data-design-rail-tab="assets"]')?.click();
        await k.shot("look-assets", 500);
        $('[data-design-rail-tab="layers"]')?.click();
        // Crisp edges at 100 %, 200 % and 50 % (nothing selected, so only the scene shows), and the pixel grid at 1000 %.
        sel([]);
        setCam(0, 90, 1);
        await k.shot("look-zoom-100", 900);
        setCam(14, 110, 2);
        await k.shot("look-zoom-200", 900);
        setCam(-200, -40, 0.5);
        await k.shot("look-zoom-50", 900);
        sel(["lk-box"]);
        setCam(0, 90, 1);
        await k.shot("look-selected-100", 700);
        sel([]);
        setCam(18, 114, 10);
        await k.shot("look-pixel-grid", 900);
        st.setThemePref(was);
        return "look shots";
      });

      await k.step("design: ⇧2 frames the selection in the middle of the canvas, whole", async () => {
        const e = cur();
        if (!e) throw new Error("no look file");
        const camKey = camStoreKey(panelKey(), e.rel, pageId());
        const stage = $("[data-design-panel] [data-design-stage] canvas");
        if (!stage) throw new Error("no canvas");
        const out: string[] = [];
        for (const id of ["tablet", "lk-box"]) {
          setUi(panelKey(), { selection: [id] });
          useCams.setState((c) => ({ cams: { ...c.cams, [camKey]: { x: -300, y: -200, zoom: 0.3 } } }));
          await new Promise((r) => setTimeout(r, 150));
          key(panel()!, "@", "Digit2", { shift: true });
          await new Promise((r) => setTimeout(r, 500));
          const cam = useCams.getState().cams[camKey];
          const r = stage.getBoundingClientRect();
          const a = absOf(e.doc, id);
          const n = e.doc.nodes[id];
          const sx = (a.x - cam.x) * cam.zoom, sy = (a.y - cam.y) * cam.zoom, sw = n.w * cam.zoom, sh = n.h * cam.zoom;
          const line = `${id}: canvas ${Math.round(r.width)}x${Math.round(r.height)} sizes ${JSON.stringify(canvasSizes.get(panelKey()))} zoom ${cam.zoom.toFixed(3)} box ${Math.round(sx)},${Math.round(sy)} ${Math.round(sw)}x${Math.round(sh)}`;
          out.push(line);
          const cx = sx + sw / 2 - r.width / 2, cy = sy + sh / 2 - r.height / 2;
          if (Math.abs(cx) > 2 || Math.abs(cy) > 2 || sx < 0 || sy < 0 || sx + sw > r.width || sy + sh > r.height) throw new Error(`off: ${line}`);
        }
        return out.join("; ");
      });
    },
  };
}
