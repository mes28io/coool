import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import test from "node:test";

// Exercise the real store without loading Tauri or the UI.
const hooks = registerHooks({
  resolve(name, context, next) {
    if (name === "./lib/backend" || name === "./backend" || name === "./backend.ts") {
      return { shortCircuit: true, url: "data:text/javascript,export const fake={},api=()=>fake,isTauri=false" };
    }
    return next(name.startsWith(".") && !name.endsWith(".ts") && context.parentURL?.endsWith(".ts") ? name + ".ts" : name, context);
  },
});
Object.defineProperty(globalThis, "matchMedia", { configurable: true, value: () => ({ matches: false }) });
const { useStore } = await import("../store.ts");
const { api } = await import("./backend.ts");
const { place, nativeId, closeNative } = await import("./browser.ts");
hooks.deregister();
Reflect.deleteProperty(globalThis, "matchMedia");

const st = useStore.getState;
const page = { kind: "web", url: "https://example.com/東京" } as const;

test("only the first agent page in an unused panel becomes visible", () => {
  const key = "chat:1";
  st().openBrowser(key, page, { agent: 1 });
  const first = st().browser[key].active;
  assert.equal(st().rightPanel[key], "browser");
  assert.equal(st().browser[key].current, first);
  st().openBrowser(key, page, { agent: 2 });
  const b = st().browser[key];
  assert.equal(b.tabs.length, 2);
  assert.equal(b.active, first);
  assert.equal(b.current, b.tabs[1].id);
  st().closeBrowserTab(key, b.current!);
  assert.equal(st().browser[key].current, undefined);
  st().closeBrowserTab(key, b.current!);
  assert.equal(st().browser[key].active, first);
});

test("a start view, a personal page and a hidden panel keep the person's selection", () => {
  const key = "chat:2";
  st().openBrowser(key, { kind: "start" });
  const first = st().browser[key].active;
  st().openBrowser(key, page, { agent: 3 });
  assert.equal(st().browser[key].active, first);
  assert.equal(st().browser[key].tabs[0].page.kind, "start");
  st().navigateBrowserTab(key, first, page.url);
  st().setRightPanel(key, "device");
  st().openBrowser(key, page, { agent: 4 });
  const b = st().browser[key];
  assert.equal(st().rightPanel[key], "device");
  assert.equal(b.active, first);
  assert.deepEqual(b.tabs.map((t) => t.agent), [undefined, 3, 4]);
  st().selectBrowserTab(key, b.tabs[1].id);
  assert.equal(st().browser[key].current, b.current);
  st().closeBrowser(key);
  st().openBrowser(key, page, { agent: 5 });
  assert.equal(st().rightPanel[key], "closed");
  assert.equal(st().browser[key].active, b.tabs[1].id);
});

test("an eviction or a personal close can beat the native open reply", async () => {
  let evict!: (id: string) => void;
  let opened!: (id: string) => void;
  const closed: string[] = [];
  Object.assign(api(), {
    onBrowserClosed: (cb: typeof evict) => (evict = cb),
    onBrowserState() {},
    onBrowserNewTab() {},
    browserOpen: () => new Promise<string>((resolve) => (opened = resolve)),
    browserClose: async (id: string) => closed.push(id),
  });
  const key = "chat:3#tab1";
  const open = () => place(key, { ...page, n: 1 }, { visible: false, x: 0, y: 0, w: 600, h: 800 });
  open();
  evict("browser-1");
  opened("browser-1");
  await Promise.resolve();
  assert.equal(nativeId(key), null);
  open();
  closeNative(key);
  opened("browser-2");
  await Promise.resolve();
  assert.equal(nativeId(key), null);
  assert.deepEqual(closed, ["browser-2"]);
});
