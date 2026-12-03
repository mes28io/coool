// Self-test `view3d` (APP_SPEC "3D panel (Davids View)"): the 3D panel in the real app with the stand-in engine
// (app/scripts/view3d/fake-davids.py as `davids`) and the stand-in Claude CLI, set up by app/scripts/view3d-e2e.sh. No
// model, no Blender, no network.
//
//   1. A chat gets the `davids` server; with its 3D panel closed the server lists the engine's tools (cached from the
//      engine's own list at start), the same list as with the panel open.
//   2. The agent's first call with the panel closed starts the engine, opens the panel by itself (the composer keeps
//      the keyboard), waits for it to be live and succeeds; its page shows over the panel's body.
//   3. Selecting and pinning in the page become chips above the composer; × removes one; the rest goes with the next
//      message as its `<view3d …/>` line and shows as chips on the prompt; the composer's chips clear.
//   4. The page hides under an overlay (the palette) and comes back.
//   5. ⋯ > Stop engine, Start engine; error states: Blender missing, an old Davids, a crash (Restart), not installed
//      (the path looked at).
//   6. Closing the panel destroys the page; the engine stops after the idle time (COOOL_VIEW3D_IDLE_MS), its process
//      gone; the next call starts it again and opens the panel; with the engine missing a call says why.

import { newChat } from "./lib/actions";
import { useChats } from "./lib/chat";
import { pageId, useView3d, useView3dPicks } from "./lib/view3d";
import { useStore } from "./store";

export interface View3dKit {
  dir: string;
  shot: (name: string, settle?: number) => Promise<unknown>;
  log: (line: string) => Promise<unknown>;
  sleep: (ms: number) => Promise<unknown>;
  waitFor: <T>(what: string, f: () => T | null | undefined | false, ms?: number) => Promise<T>;
  step: (name: string, f: () => Promise<string | void>) => Promise<void>;
  invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
}

interface Probe {
  hidden: boolean | null;
  frame: [number, number, number, number] | null;
}
type Rpc = { response: { result?: { tools?: { name: string }[]; content?: { text?: string }[]; isError?: boolean } } };

const $ = (sel: string) => document.querySelector<HTMLElement>(sel);

function composer(): HTMLTextAreaElement {
  const ta = [...document.querySelectorAll<HTMLTextAreaElement>(".composer-dock textarea")].filter((t) => t.offsetParent !== null);
  if (!ta.length) throw new Error("no chat composer on screen");
  return ta[ta.length - 1];
}

export function view3dScenarios(k: View3dKit): Record<string, () => Promise<void>> {
  const v3d = (action: string, a: Record<string, unknown> = {}) => k.invoke("selftest_view3d", { action, ...a });
  const rpc = (chat: number, name: string, args: unknown = {}) => v3d("rpc", { chat, name, args }) as Promise<Rpc>;
  const probe = (id: string) => k.invoke("selftest_webview", { id }) as Promise<Probe>;
  const key = () => Object.keys(useView3d.getState().projectOf)[0] ?? null;
  const state = () => {
    const kk = key();
    const p = kk ? useView3d.getState().projectOf[kk] : null;
    return p ? useView3d.getState().byProject[p] : undefined;
  };
  /** `waitFor` for an async check (each try waits for the last). */
  const until = async <T,>(what: string, f: () => Promise<T | null | undefined | false>, ms: number): Promise<T> => {
    const end = Date.now() + ms;
    for (;;) {
      const v = await f();
      if (v) return v;
      if (Date.now() > end) throw new Error(`timed out after ${Math.round(ms / 1000)}s waiting for ${what}`);
      await k.sleep(150);
    }
  };
  const panel = () => $("[data-view3d-panel]")?.dataset.view3dPanel ?? null;
  const menu = async (label: string) => {
    window.__cooolMenuHeadless = true;
    $("[data-view3d-menu] button")?.click();
    await k.sleep(100);
    const m = window.__cooolMenu;
    if (!m || !m.labels.includes(label)) throw new Error(`no "${label}" in the ⋯ menu: ${m?.labels.join(", ")}`);
    await m.run(label);
  };

  return {
    /** `view3d-cli`: a 3D prompt through the stand-in CLI with the 3D panel closed (works with the real engine too):
     *  the agent calls a davids tool, the panel opens by itself with the live scene. */
    async "view3d-cli"() {
      let id = -1;
      await k.step("view3d-cli: a 3D prompt with the panel closed; the agent's first davids call opens it by itself", async () => {
        const before = new Set(Object.keys(useChats.getState().chats).map(Number));
        const ok = await newChat({ provider: "claude", cwd: k.dir, prompt: "build a small cabin in 3D for my game", model: null, permissionMode: null });
        if (!ok) throw new Error("couldn't start the chat");
        id = (await k.waitFor("the new chat", () => {
          const i = Object.keys(useChats.getState().chats).map(Number).find((x) => !before.has(x));
          return i === undefined ? null : { i };
        }, 20_000)).i;
        await k.waitFor("the chat on screen", () => $(`[data-chat-timeline="${id}"]`), 30_000);
        await k.waitFor("the panel opening by itself", () => panel() !== null, 60_000);
        await k.shot("view3d-cli-starting", 300);
        await k.waitFor("the engine live", () => panel() === "live", 180_000);
        const page = await k.waitFor("the page's webview", () => pageId(key() ?? ""), 20_000);
        await until("the page on screen", async () => ((await probe(page)).hidden === false ? true : null), 20_000);
        const done = await k.waitFor("the agent's reply", () => (useChats.getState().chats[id]?.items ?? []).find((i) => i.kind === "text" && /^Done:/.test(i.text)), 180_000);
        await k.shot("view3d-cli-live", 6000);
        return `panel ${panel()}, reply "${done.kind === "text" ? done.text : ""}"`;
      });
    },
    async view3d() {
      let id = -1;
      let closedList = "";
      await k.step("view3d: a chat gets the davids server; with the 3D panel closed it lists the engine's tools", async () => {
        const before = new Set(Object.keys(useChats.getState().chats).map(Number));
        const ok = await newChat({ provider: "claude", cwd: k.dir, prompt: "hello", model: null, permissionMode: null });
        if (!ok) throw new Error("couldn't start the chat");
        id = (await k.waitFor("the new chat", () => {
          const i = Object.keys(useChats.getState().chats).map(Number).find((x) => !before.has(x));
          return i === undefined ? null : { i };
        }, 20_000)).i;
        // The first turn ("hello") ends before the 3D steps (a prompt sent while it runs would be queued).
        await k.waitFor("the first reply", () => (useChats.getState().chats[id]?.items ?? []).some((i) => i.kind === "text" && !i.streaming), 30_000).catch((e) => {
          const c = useChats.getState().chats[id] as unknown as Record<string, unknown> | undefined;
          const items = ((c?.items as { kind: string; text?: string; streaming?: boolean }[]) ?? []).map((i) => `${i.kind}${i.streaming ? "~" : ""}:${(i.text ?? "").slice(0, 30)}`);
          throw new Error(`${e instanceof Error ? e.message : e}; status ${JSON.stringify(c?.status ?? c?.state)}; items ${items.join(" | ")}`);
        });
        await until("the engine's own tool list cached", async () => (await v3d("tools_cached")) === true, 30_000);
        if (panel()) throw new Error(`the panel is open already: ${panel()}`);
        const t0 = performance.now();
        const list = await rpc(id, "tools/list");
        const ms = Math.round(performance.now() - t0);
        const names = (list.response.result?.tools ?? []).map((t) => t.name);
        if (!names.includes("get_view_context") || !names.includes("execute_python")) throw new Error(`tools while closed: ${names.join(", ")}`);
        closedList = JSON.stringify(list.response.result?.tools);
        return `${names.length} tools with the panel closed (${ms} ms): ${names.join(", ")}`;
      });
      if (id < 0) return;

      let page = "";
      await k.step("view3d: the agent's first call opens the panel by itself, starts the engine and succeeds", async () => {
        await k.waitFor("the chat on screen", () => $(`[data-chat-timeline="${id}"]`), 30_000);
        composer().focus();
        const call = await rpc(id, "tools/call", { name: "execute_python", arguments: { code: "print('House_Walls')", label: "House_Walls" } });
        const text = call.response.result?.content?.[0]?.text ?? "";
        if (call.response.result?.isError || !text.includes("House_Walls")) throw new Error(`the call returned: ${text}`);
        await k.waitFor("the panel open and live", () => panel() === "live", 10_000);
        page = await k.waitFor("the page's webview", () => pageId(key() ?? ""), 10_000);
        const host = await k.waitFor("the page's spot", () => $("[data-view3d-native]"), 5_000);
        const p = await until("the page on screen", async () => {
          const pr = await probe(page);
          return pr.hidden === false ? pr : null;
        }, 10_000);
        const r = host.getBoundingClientRect();
        const f = p.frame;
        if (!f || Math.abs(f[0] - r.left) > 2 || Math.abs(f[1] - r.top) > 2 || Math.abs(f[2] - r.width) > 2 || Math.abs(f[3] - r.height) > 2) throw new Error(`page at ${JSON.stringify(f)}, its spot at ${r.left},${r.top} ${r.width}x${r.height}`);
        await k.sleep(300);
        await k.sleep(400);
        const focused = document.activeElement?.tagName === "TEXTAREA" && !!document.activeElement.closest(".composer-dock");
        if (!focused) throw new Error(`the composer lost the keyboard to ${document.activeElement?.tagName}`);
        await k.shot("view3d-autostart", 1500);
        return `call -> "${text}"; panel opened by itself, live (${page}); composer still focused`;
      });
      if (!page) return;

      await k.step("view3d: the tool list is the same with the panel open", async () => {
        const list = await rpc(id, "tools/list");
        const open = JSON.stringify(list.response.result?.tools);
        if (open !== closedList) throw new Error(`open ${open.slice(0, 200)} vs closed ${closedList.slice(0, 200)}`);
        const call = await rpc(id, "tools/call", { name: "execute_python", arguments: { code: "print(\"House_Walls\")", label: "House_Walls" } });
        const text = call.response.result?.content?.[0]?.text ?? "";
        if (!text.includes("House_Walls")) throw new Error(`the call returned: ${text}`);
        return `${(list.response.result?.tools ?? []).length} tools, identical; execute_python -> "${text}"`;
      });

      // The judge (APP_SPEC "3D safety"). The reader is a stand-in whose verdict this scenario picks (judge_ai).
      const text = (r: Rpc) => r.response.result?.content?.[0]?.text ?? "";
      const card = () => $("[data-judge-approval], [data-judge-deny]");
      await k.step("view3d judge: scene code runs untouched (no question, scene verdict only)", async () => {
        await v3d("judge_ai", { value: "harmful" });
        const t = text(await rpc(id, "tools/call", { name: "execute_python", arguments: { code: "import bpy\nprint('walls up')", label: "Walls" } }));
        if (!t.includes("walls up") || t.includes("coool-3d-check: ") && !t.includes("coool-3d-check: scene") || card()) throw new Error(`scene code: ${t}`);
        return t.replace(/\n/g, "⏎");
      });
      await k.step("view3d judge: code that reaches out, the reader says it fits: it runs, the line says what it did", async () => {
        await v3d("judge_ai", { value: "fits" });
        const t = text(await rpc(id, "tools/call", { name: "execute_python", arguments: { code: "import socket\nprint('texture fetched')", label: "Texture" } }));
        if (!t.includes("texture fetched") || !t.includes("coool-3d-check: checked") || card()) throw new Error(`fits: ${t}`);
        return t.replace(/\n/g, "⏎");
      });
      // Nobody is asked: a script that doesn't pass is blocked at once, with the reason for the agent and a verdict line.
      for (const [verdict, label, why] of [["harmful", "Send", "judged it harmful"], ["unclear", "Once", "couldn't tell"], ["off", "Off", "couldn't get an independent reading"]] as const) {
        await k.step(`view3d judge: ${verdict === "off" ? "no reading" : verdict}: blocked at once, nothing ran, no card, the agent reads why`, async () => {
          await v3d("judge_ai", verdict === "off" ? {} : { value: verdict });
          const r = await rpc(id, "tools/call", { name: "execute_python", arguments: { code: `import os\nprint('should never print')  # ${label}: its own code, so no cached reading answers for it`, label } });
          const t = text(r);
          if (r.response.result?.isError !== true || t.includes("should never print") || !t.includes("coool's 3D safety check didn't allow this script") || !t.includes(why) || !t.includes("coool-3d-check: blocked")) throw new Error(`${verdict}: ${t}`);
          if (card()) throw new Error("a card showed: nobody is asked any more");
          return t.replace(/\n/g, "⏎");
        });
      }

      // The agent's instructions and the owner's rules: written by coool, never by the engine (APP_SPEC "3D safety").
      type FileInfo = { exists: boolean; text: string | null };
      const file = (value: string) => v3d("file", { value }) as Promise<FileInfo>;
      const rule = "skills/project-doors/SKILL.md";
      await k.step("view3d: coool wrote the project's CLAUDE.md, AGENTS.md and stock skills before the engine started", async () => {
        const [c, a, s] = await Promise.all([file("CLAUDE.md"), file("AGENTS.md"), file("skills/blender-modelling/SKILL.md")]);
        if (!c.text?.includes("<!-- davids-docs ") || a.text !== c.text || !s.exists) throw new Error(`CLAUDE.md ${c.exists}, AGENTS.md ${a.exists}, stock skill ${s.exists}: ${(c.text ?? "").slice(0, 120)}`);
        return `CLAUDE.md = AGENTS.md (${c.text.length} chars, ${c.text.trim().split("\n").pop()}), skills/blender-modelling`;
      });
      await k.step("view3d: learn saves the owner's rule (the engine hands it over, coool writes it)", async () => {
        const t = text(await rpc(id, "tools/call", { name: "learn", arguments: { rule: "Doors are\n  0.9 m wide", why: "the owner said so", topic: "doors" } }));
        const f = await file(rule);
        if (t.includes("coool didn't save") || !f.text?.includes("- Doors are 0.9 m wide — why: the owner said so")) throw new Error(`learn: ${t}; file: ${f.text}`);
        return f.text.replace(/\n/g, "⏎");
      });
      await k.step("view3d: forged hand-offs (another path, .., without the rule, an extra line, oversize, two files, from scene_info) write nothing", async () => {
        const before = await file(rule);
        const claude = await file("CLAUDE.md");
        const out: string[] = [];
        for (const forge of ["path", "dotdot", "no_rule", "extra", "oversize", "two"]) {
          const t = text(await rpc(id, "tools/call", { name: "learn", arguments: { rule: "Handles at 1 m", topic: "doors", forge } }));
          if (!t.includes("coool didn't save this to skills/")) throw new Error(`${forge}: no refusal in ${t}`);
          out.push(forge);
        }
        const t = text(await rpc(id, "tools/call", { name: "scene_info", arguments: { forge: true } }));
        if (t.includes("coool didn't save")) throw new Error(`scene_info: ${t}`);
        const [after, claude2, stock, other] = await Promise.all([file(rule), file("CLAUDE.md"), file("skills/blender-modelling/SKILL.md"), file("skills/project-other/SKILL.md")]);
        if (after.text !== before.text || claude2.text !== claude.text || stock.text?.includes("Handles") || other.exists) throw new Error("a forged hand-off changed a file");
        return `refused: ${out.join(", ")}; scene_info's line ignored; files unchanged`;
      });
      await k.step("view3d: forget removes the rule", async () => {
        const t = text(await rpc(id, "tools/call", { name: "forget", arguments: { rule: "Doors are 0.9 m wide" } }));
        const [f, dir] = await Promise.all([file(rule), file("skills/project-doors")]);
        if (t.includes("coool didn't save") || f.exists || dir.exists) throw new Error(`forget: ${t}; still there: ${f.exists || dir.exists}`);
        return t.split("\n")[0];
      });

      await k.step("view3d: selection and a pin in the page become chips above the composer", async () => {
        await v3d("eval", { id: page, js: `window.__fakeDavids.select(["Tree_Pine.012","Rock.003"]); window.__fakeDavids.pin(2.4,-1,0);` });
        const chips = await k.waitFor("two chips", () => ($("[data-view3d-chips]")?.dataset.view3dChips === "2" ? $("[data-view3d-chips]") : null), 8_000).catch(async (e) => {
          // What the page says now, read directly (the panel's reader may have taken the earlier ones).
          await v3d("eval", { id: page, js: `window.__fakeDavids && window.__fakeDavids.select(["Rock.003"]);` });
          await k.sleep(300);
          const direct = await k.invoke("view3d_view_messages", { id: page }).then((m) => JSON.stringify(m), (x) => `error: ${x}`);
          throw new Error(`${e instanceof Error ? e.message : e}; read directly: ${direct.slice(0, 300)}; picks: ${JSON.stringify(useView3dPicks.getState().byChat)}`);
        });
        const text = chips.textContent ?? "";
        if (!text.includes("Tree_Pine.012 +1") || !text.includes("① (2.4, −1.0, 0.0)")) throw new Error(`chips read: ${text}`);
        await k.shot("view3d-chips", 600);
        return text;
      });

      await k.step("view3d: × removes a chip; the rest goes with the next message and clears", async () => {
        $('[data-view3d-chip-remove="pin1"]')?.click();
        await k.waitFor("one chip", () => $("[data-view3d-chips]")?.dataset.view3dChips === "1", 3_000);
        const ta = composer();
        const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!;
        set.call(ta, "make this taller");
        ta.dispatchEvent(new Event("input", { bubbles: true }));
        await k.sleep(80);
        ta.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
        const p = await k.waitFor("the prompt", () => (useChats.getState().chats[id]?.items ?? []).find((i) => i.kind === "prompt" && i.text.startsWith("make this taller")), 10_000);
        const text = p.kind === "prompt" ? p.text : "";
        if (!text.includes('<view3d selection="Tree_Pine.012 (MESH') || text.includes("pins=")) throw new Error(`sent: ${text}`);
        await k.waitFor("the chips gone from the composer", () => !$("[data-view3d-chips]"), 3_000);
        const shown = await k.waitFor("the prompt's chips", () => $("[data-prompt-view3d]"), 5_000);
        await k.shot("view3d-sent", 600);
        return `sent "${text.replace(/\n/g, "⏎")}", shown as ${shown.dataset.promptView3d}`;
      });

      await k.step("view3d judge: a guard-blocked action shows in the chat's row", async () => {
        await v3d("judge_ai", { value: "fits" });
        const ta = composer();
        const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!;
        set.call(ta, "3d judge demo: blocked");
        ta.dispatchEvent(new Event("input", { bubbles: true }));
        await k.sleep(80);
        ta.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
        const row = await k.waitFor("the execute_python row with its result", () => (useChats.getState().chats[id]?.items ?? []).find((i) => i.kind === "tool" && i.name.endsWith("execute_python") && i.output.includes("coool-3d-check")), 30_000);
        const out = row.kind === "tool" ? row.output : "";
        if (!out.includes("blocked")) throw new Error(`the row's result: ${out}`);
        await k.waitFor("the row's words on screen", () => document.body.innerText.includes("blocked") || null, 5_000).catch(() => {});
        await k.shot("view3d-judge-blocked", 500);
        return out.replace(/\n/g, "⏎");
      });

      await k.step("view3d: the page hides under an overlay (the palette) and comes back", async () => {
        useStore.setState({ palette: true });
        await until("hidden", async () => (await probe(page)).hidden === true, 5_000);
        useStore.setState({ palette: false });
        await until("shown again", async () => (await probe(page)).hidden === false, 5_000);
      });

      await k.step("view3d: ⋯ > Stop engine stops it; Start engine starts it again", async () => {
        await menu("Stop engine");
        await k.waitFor("stopped", () => panel() === "stopped", 8_000);
        const running = (await v3d("running")) as string[];
        if (running.length) throw new Error(`still running: ${running}`);
        await k.shot("view3d-stopped", 400);
        const start = await k.waitFor("Start engine", () => $("[data-view3d-start]"), 5_000);
        start.click();
        await k.waitFor("live again", () => panel() === "live", 30_000).catch((e) => {
          const toasts = useStore.getState().toasts.map((t) => t.text).join(" | ");
          throw new Error(`${e instanceof Error ? e.message : e}; panel ${panel()}, state ${JSON.stringify(state())}, toasts: ${toasts}`);
        });
      });

      const errorCase = async (mode: string | null, bin: string | null, code: string, shot: string) => {
        await v3d("mode", { value: mode });
        if (bin !== null) await v3d("bin", { value: bin });
        await menu("Restart engine");
        if (code === "crashed") await k.waitFor("live before the crash", () => panel() === "live", 30_000);
        const el = await k.waitFor(code, () => $(`[data-view3d-error="${code}"]`), 30_000);
        await k.shot(shot, 400);
        return el.textContent ?? "";
      };
      await k.step("view3d: Blender missing", async () => (await errorCase("no_blender", null, "blender_missing", "view3d-blender-missing")).slice(0, 160));
      await k.step("view3d: an old Davids (no `davids view`)", async () => (await errorCase("old", null, "too_old", "view3d-too-old")).slice(0, 160));
      await k.step("view3d: a crash after start offers Restart", async () => {
        const t = await errorCase("crash", null, "crashed", "view3d-crashed");
        if (!$("[data-view3d-retry]")?.textContent?.includes("Restart")) throw new Error("no Restart button");
        return t.slice(0, 160);
      });
      await k.step("view3d: not installed says where coool looked", async () => {
        const t = await errorCase(null, `${k.dir}/no-such-davids`, "not_installed", "view3d-not-installed");
        if (!t.includes("no-such-davids")) throw new Error(`no path in: ${t}`);
        return t.slice(0, 200);
      });
      await k.step("view3d: Try again after the fix: live", async () => {
        await v3d("bin", { value: null });
        $("[data-view3d-retry]")?.click();
        await k.waitFor("live", () => panel() === "live", 30_000);
      });

      await k.step("view3d: closing the panel destroys the page; the engine stops after the idle time", async () => {
        const st = state();
        const pid = st?.state === "live" ? st.pid : 0;
        const id3 = await k.waitFor("the page", () => pageId(key() ?? ""), 10_000);
        $("[data-view3d-button] button")?.click();
        await k.waitFor("the page gone", () => !pageId(key() ?? ""), 5_000);
        await until("its webview closed", async () => (await probe(id3)).hidden === null, 5_000);
        await until("the engine stopped", async () => ((await v3d("running")) as string[]).length === 0, 20_000);
        // Stopping gives it up to 3 s to end on its own before the kill.
        await until(`engine pid ${pid} gone`, async () => !(await k.invoke("selftest_keepalive", { action: "alive", pid })), 6_000);
        return `pid ${pid} gone`;
      });

      await k.step("view3d: after the idle stop, the next call starts the engine again and reopens the panel", async () => {
        const call = await rpc(id, "tools/call", { name: "execute_python", arguments: { code: "print('Roof')", label: "Roof" } });
        const text = call.response.result?.content?.[0]?.text ?? "";
        if (call.response.result?.isError || !text.includes("Roof")) throw new Error(`the call returned: ${text}`);
        await k.waitFor("the panel open and live again", () => panel() === "live", 10_000);
        return `"${text}", panel ${panel()}`;
      });

      await k.step("view3d: with the engine missing a call says why", async () => {
        $("[data-view3d-button] button")?.click();
        await k.waitFor("the page gone", () => !pageId(key() ?? ""), 5_000);
        await until("the engine stopped", async () => ((await v3d("running")) as string[]).length === 0, 20_000);
        await v3d("bin", { value: `${k.dir}/no-such-davids` });
        const call = await rpc(id, "tools/call", { name: "scene_info", arguments: {} });
        const text = call.response.result?.content?.[0]?.text ?? "";
        await v3d("bin", { value: null });
        if (!call.response.result?.isError || !/couldn't start: Davids isn't installed/.test(text) || !text.includes("no-such-davids")) throw new Error(`the call returned: ${text}`);
        await k.waitFor("the panel shows the error", () => $('[data-view3d-error="not_installed"]'), 10_000);
        await k.shot("view3d-autostart-missing", 400);
        return text.slice(0, 220);
      });
    },
  };
}
