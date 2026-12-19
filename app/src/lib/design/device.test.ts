const D = { device: "auto", finish: "auto", orientation: "auto", scale: "fit", bg: null };
import { test } from "node:test";
import assert from "node:assert/strict";
import { backdrop, contentRect, screenSize, deviceFor, deviceKey, deviceLayout, fitDevice, inkFor, luminance, parsePrefs, place, resolveDevice, roundedD, type DeviceKind } from "./device.ts";

test("presets pick their device", () => {
  const k = (preset: string, w: number, h: number) => deviceFor({ preset, w, h });
  assert.equal(k("iphone", 402, 874), "phone");
  assert.equal(k("iphone-se", 375, 667), "phone");
  assert.equal(k("android", 412, 917), "phone");
  assert.equal(k("ipad", 820, 1180), "tablet");
  assert.equal(k("ipad", 1180, 820), "tablet");
  assert.equal(k("desktop", 1440, 1024), "monitor");
  assert.equal(k("laptop", 1280, 832), "laptop");
  assert.equal(k("watch", 208, 248), "watch");
});

test("a preset that no longer matches the frame's shape falls back to its size", () => {
  assert.equal(deviceFor({ preset: "iphone", w: 1280, h: 800 }), "laptop");
  assert.equal(deviceFor({ preset: "unknown", w: 390, h: 844 }), "phone");
});

test("sizes without a preset", () => {
  assert.equal(deviceFor({ w: 390, h: 844 }), "phone");
  assert.equal(deviceFor({ w: 200, h: 230 }), "watch");
  assert.equal(deviceFor({ w: 820, h: 1180 }), "tablet");
  assert.equal(deviceFor({ w: 1440, h: 900 }), "laptop");
  assert.equal(deviceFor({ w: 640, h: 480 }), "window");
  assert.equal(deviceFor({ w: 300, h: 300 }), "window");
  assert.equal(deviceFor({ w: 0, h: 10 }), "none");
  assert.equal(deviceFor(undefined), "none");
});

test("the picker overrides auto", () => {
  assert.equal(resolveDevice("auto", { w: 390, h: 844 }), "phone");
  assert.equal(resolveDevice("laptop", { w: 390, h: 844 }), "laptop");
  assert.equal(resolveDevice("none", { w: 390, h: 844 }), "none");
  assert.notEqual(deviceKey("phone", 390, 844), deviceKey("phone", 375, 667));
});

const KINDS: DeviceKind[] = ["phone", "tablet", "laptop", "monitor", "watch", "window", "none"];

test("the screen is the frame's size and sits inside the device", () => {
  for (const kind of KINDS) {
    const l = deviceLayout(kind, 402, 874);
    assert.equal(l.screen.w, 402);
    assert.equal(l.screen.h, 874);
    assert.ok(l.screen.x >= 0 && l.screen.y >= 0, kind);
    assert.ok(l.screen.x + l.screen.w <= l.W + 1e-9 && l.screen.y + l.screen.h <= l.H + 1e-9, kind);
  }
});

test("fit scales the device into the window with margin and centres it", () => {
  for (const kind of KINDS) {
    const win = { w: 1000, h: 700 };
    const p = place(kind, { w: 390, h: 844 }, win);
    assert.ok(p.dev.x >= 0 && p.dev.y >= 0, kind);
    assert.ok(p.dev.x + p.dev.w <= win.w + 1e-6 && p.dev.y + p.dev.h <= win.h - (kind === "none" ? 72 : 96) + 1e-6, kind);
    assert.ok(Math.abs(p.dev.x + p.dev.w / 2 - win.w / 2) < 1e-6, kind);
    assert.ok(Math.abs(p.dev.w / p.dev.h - p.layout.W / p.layout.H) < 1e-9, kind);
    assert.ok(p.content.w <= p.screen.w + 1e-6 && p.content.h <= p.screen.h + 1e-6, kind);
  }
});

test("fit never exceeds the cap, and 1:1 is 1x and scrolls", () => {
  assert.equal(fitDevice(100, 100, { w: 2000, h: 2000 }, 40, 80).s, 2);
  assert.equal(fitDevice(100, 100, { w: 2000, h: 2000 }, 40, 80, false, undefined, 1).s, 1);
  const f = fitDevice(1000, 2000, { w: 800, h: 600 }, 40, 80, true, { x: 9999, y: 50 });
  assert.equal(f.s, 1);
  assert.equal(f.maxX, 1000 - 720);
  assert.equal(f.x, 40 - f.maxX);
  assert.equal(f.y, 40 - 50);
  const small = fitDevice(300, 200, { w: 800, h: 600 }, 40, 80, true);
  assert.equal(small.x, 250);
  assert.equal(small.maxX, 0);
});

test("a tiny window still gives a positive scale", () => {
  const f = fitDevice(500, 900, { w: 50, h: 50 }, 44, 88);
  assert.ok(f.s > 0 && Number.isFinite(f.s));
});

test("status bar ink follows the screen's top", () => {
  assert.equal(inkFor(luminance(255, 255, 255)), "dark");
  assert.equal(inkFor(luminance(16, 17, 20)), "light");
});

test("per-file prefs are read defensively", () => {
  assert.deepEqual(parsePrefs({ "/a.json": { device: "tablet", finish: "dark" } }, "/a.json"), { device: "tablet", finish: "dark", orientation: "auto", scale: "fit", bg: null });
  assert.deepEqual(parsePrefs({ "/a.json": { device: "toaster", finish: 3 } }, "/a.json"), D);
  assert.deepEqual(parsePrefs(null, "/a.json"), D);
  assert.deepEqual(parsePrefs({ "/b.json": { device: "phone" } }, "/a.json"), D);
});

test("rounded path clamps radii", () => {
  assert.match(roundedD(0, 0, 10, 10, [99, 0, 0, 0]), /^M5 0H10/);
});

test("a frame shaped for the device is the screen; others are fitted inside the native screen", () => {
  assert.deepEqual(screenSize("phone", { w: 390, h: 844 }), { w: 390, h: 844 });
  assert.deepEqual(screenSize("phone", { w: 390, h: 844 }, "landscape"), { w: 874, h: 402 });
  assert.deepEqual(screenSize("phone", { w: 844, h: 390 }), { w: 844, h: 390 });
  assert.deepEqual(screenSize("laptop", { w: 390, h: 844 }), { w: 1280, h: 832 });
  assert.deepEqual(screenSize("window", { w: 390, h: 844 }), { w: 390, h: 844 });
});

test("content is contained and centred inside the screen, filled when the shapes nearly match", () => {
  assert.deepEqual(contentRect({ w: 100, h: 200 }, { w: 101, h: 200 }), { x: 0, y: 0, w: 100, h: 200 });
  const c = contentRect({ w: 1000, h: 500 }, { w: 100, h: 200 });
  assert.deepEqual(c, { x: 375, y: 0, w: 250, h: 500 });
});

test("place keeps the frame inside the screen at any orientation", () => {
  for (const o of ["auto", "portrait", "landscape"] as const) {
    const p = place("tablet", { w: 390, h: 844 }, { w: 1200, h: 800 }, false, undefined, o);
    assert.ok(p.content.x >= p.screen.x - 1e-6 && p.content.x + p.content.w <= p.screen.x + p.screen.w + 1e-6);
    assert.ok(p.content.y >= p.screen.y - 1e-6 && p.content.y + p.content.h <= p.screen.y + p.screen.h + 1e-6);
    assert.ok(Math.abs(p.content.w / 390 - p.content.s) < 1e-9);
  }
});

test("backdrop follows the theme or a custom colour", () => {
  assert.equal(backdrop(null, true).dark, true);
  assert.equal(backdrop("#ffffff", true).dark, false);
  assert.match(backdrop("#102030", false).css, /#102030/);
  assert.equal(parsePrefs({ "/a": { bg: "#ABCDEF" } }, "/a").bg, "#abcdef");
  assert.equal(parsePrefs({ "/a": { bg: "red" } }, "/a").bg, null);
});
