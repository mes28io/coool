// Unit tests for lib/panelKeepRules.ts: `node --test app/src/lib/panelKeepRules.test.ts`.

import { test } from "node:test";
import assert from "node:assert/strict";
import { keepPanels, NO_PANELS, PANELS_MAX, type PanelState, readPanels, TABS_MAX } from "./panelKeepRules.ts";
import type { BrowserTab } from "../store.ts";

const web = (id: number, url: string, more: Partial<BrowserTab> = {}): BrowserTab => ({ id, page: { kind: "web", url, n: id }, url, ...more });
const state = (p: Partial<PanelState>): PanelState => ({ ...NO_PANELS, ...p });
const round = (s: PanelState, run = "a", next = "b", crashed = false, used = {}) => readPanels(JSON.stringify(keepPanels(s, used, run)), next, crashed)!;

test("a chat's panel and its browser come back at the page they had got to", () => {
  const s = state({
    rightPanel: { "claude:1": "browser", "claude:2": "closed", "chat:4": "changes" },
    browser: { "claude:1": { tabs: [web(1, "https://a.dev/", { url: "https://a.dev/deep", title: "Deep", agent: 7 }), web(2, "http://localhost:3000"), { id: 3, page: { kind: "start" } }], active: 2, current: 1 } },
    device: { "claude:1": { udid: "U" } },
    design: { "claude:1": { rel: "design/x.json", page: "p2" } },
    cams: { "claude:1|design/x.json#p2": { x: 1, y: 2, zoom: 0.5 }, "chat:4|d#p": { x: 0, y: 0, zoom: 1 } },
    contextWidth: 420,
  });
  const k = round(s);
  assert.deepEqual(k.rightPanel, { "claude:1": "browser", "claude:2": "closed" }, "a chat's number means nothing in the next run");
  const b = k.browser["claude:1"];
  assert.deepEqual([b.tabs.map((t) => (t.page.kind === "web" ? t.page.url : "start")), b.active, b.current, b.tabs[0].title], [["https://a.dev/deep", "http://localhost:3000", "start"], 2, undefined, "Deep"]);
  assert.equal(b.tabs[0].agent, 0, "an agent's, of no open request");
  assert.deepEqual([k.device, k.design, k.contextWidth], [s.device, s.design, 420]);
  assert.deepEqual(Object.keys(k.cams), ["claude:1|design/x.json#p2"]);
  const same = round(s, "a", "a");
  assert.equal(same.rightPanel["chat:4"], "changes", "only the page was reloaded");
  assert.equal(Object.keys(same.cams).length, 2);
});

test("only web pages open again, and the 3D panel waits after a crash", () => {
  const s = state({ rightPanel: { "claude:1": "browser", "claude:3": "view3d" }, browser: { "claude:1": { tabs: [web(1, "file:///etc/hosts"), web(2, "javascript:alert(1)")], active: 1 } } });
  assert.deepEqual(round(s).rightPanel, { "claude:1": "closed", "claude:3": "view3d" });
  assert.deepEqual(round(s).browser, {});
  assert.equal(round(s, "a", "b", true).rightPanel["claude:3"], "closed");
  assert.equal(round(s, "a", "a", true).rightPanel["claude:3"], "view3d", "its engine still runs");
});

test("the chats used last are kept, and the tab in front", () => {
  const rightPanel = Object.fromEntries(Array.from({ length: PANELS_MAX + 5 }, (_, i) => [`claude:${i}`, "changes" as const]));
  const used = Object.fromEntries(Object.keys(rightPanel).map((k, i) => [k, i]));
  const k = round(state({ rightPanel }), "a", "b", false, used);
  assert.equal(Object.keys(k.rightPanel).length, PANELS_MAX);
  assert.ok(!k.rightPanel["claude:0"] && k.rightPanel[`claude:${PANELS_MAX + 4}`]);
  const many = Array.from({ length: TABS_MAX + 10 }, (_, i) => web(i + 1, `https://a.dev/${i + 1}`));
  for (const active of [1, 15, TABS_MAX + 10]) {
    const b = round(state({ browser: { "claude:1": { tabs: many, active } } })).browser["claude:1"];
    assert.ok(b.tabs.length === TABS_MAX && b.active === active && b.tabs.some((t) => t.id === active), `tab ${active}`);
  }
});

test("broken or foreign data is left alone", () => {
  for (const bad of [null, "", "x", "[]", "{}", '{"v":2}']) assert.equal(readPanels(bad, "a", false), null);
  const k = readPanels('{"v":1,"rightPanel":{"claude:1":"evil","claude:2":"browser"},"browser":{"claude:2":{"tabs":[null,{"id":"x"},{"id":1}]}},"cams":{"claude:1|a#b":{"x":1}},"device":[1]}', "a", false)!;
  assert.deepEqual([k.rightPanel, k.browser, k.cams, k.device], [{ "claude:2": "closed" }, {}, {}, {}]);
});
