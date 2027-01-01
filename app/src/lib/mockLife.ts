// The browser mock of the lifecycle record (app/src-tauri/src/life.rs): `?life=relaunched` (the chat host reopened
// coool after a crash), `?life=hang` (after it stopped responding), `?life=reopened`, `?life=safe` (a safe start after
// two unexpected closes). Without it: a clean launch, with an older unexpected close for Settings > About.

import type { CutChat, LifeStatus } from "./lifeRules";

const knob = () => (typeof location !== "undefined" ? (/[?&]life=(\w+)/.exec(location.search)?.[1] ?? "") : "");

const DETAILS = `coool 0.9.0 stopped responding: the app's main thread stuck for 10 s

Time: 2026-12-11 14:05:12 UTC
Version: 0.9.0
Stuck: the app's main thread, no answer for 10 s

Last breadcrumbs:
  2026-12-11 13:58:40 UTC [4242] launch coool 0.9.0
  2026-12-11 13:58:41 UTC [4242] window-shown
  2026-12-11 14:05:12 UTC [4242] hang main thread, 10 s
  2026-12-11 14:05:40 UTC [4242] ended seen by the chat host 4100; relaunching it
`;

export function mockLife() {
  const k = knob();
  const ago = (min: number) => Date.now() - min * 60_000;
  let status: LifeStatus = { notice: null, safe: null, last: { when_ms: ago(60 * 26), reason: null, version: "0.9.0" } };
  if (k === "relaunched") status = { notice: { kind: "relaunched", hang: false, when_ms: ago(1) }, safe: null, last: { when_ms: ago(1), reason: "coool 0.9.0 panicked in thread 'main' at src/lib.rs:1:1: boom", version: "0.9.0" } };
  if (k === "hang") status = { notice: { kind: "relaunched", hang: true, when_ms: ago(2) }, safe: null, last: { when_ms: ago(2), reason: "coool 0.9.0 stopped responding: the app's main thread stuck for 10 s", version: "0.9.0" } };
  if (k === "reopened") status = { notice: { kind: "reopened", hang: false, when_ms: ago(30) }, safe: null, last: { when_ms: ago(30), reason: null, version: "0.9.0" } };
  if (k === "safe") status = { notice: { kind: "relaunched", hang: false, when_ms: ago(1) }, safe: "two_unclean", last: { when_ms: ago(1), reason: null, version: "0.9.0" } };
  // A reload of the demo is a reload of the page: the same run (`?run=…`: another one).
  status.run = (typeof location !== "undefined" && /[?&]run=(\w+)/.exec(location.search)?.[1]) || "demo";
  return {
    async lifeStatus(): Promise<LifeStatus | null> {
      return status;
    },
    /** `?cut=<session key>`: that chat was cut off by the restart. */
    async chatsCut(): Promise<CutChat[]> {
      const k = typeof location !== "undefined" ? new URLSearchParams(location.search).get("cut") : null;
      const i = k?.indexOf(":") ?? -1;
      if (!k || i < 0) return [];
      await new Promise((ok) => setTimeout(ok, 1500));
      return [{ provider: k.slice(0, i) as CutChat["provider"], session: k.slice(i + 1), permission_mode: "default" }];
    },
    async lifeDetails() {
      return DETAILS;
    },
    async lifeDismiss() {
      status = { ...status, notice: null };
    },
    async lifeStartNormally() {
      status = { ...status, safe: null };
    },
    async lifeBeat() {},
    async lifeSelftestInfo() {
      return null;
    },
  };
}
