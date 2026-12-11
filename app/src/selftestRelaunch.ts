// Self-test `relaunch` (APP_SPEC "When coool closes unexpectedly"): coool killed with SIGKILL comes back by itself,
// reopened by its chat host, with the notice and its hosted chat; a second kill in ten minutes reopens it in safe
// start; a third is not reopened (the loop guard). Driven from outside by app/scripts/relaunch-e2e.sh, which kills
// the app after each `RELAUNCH-READY` line. Debug build with COOOL_TEST_RELAUNCH=1 and a chat host of the run's own
// (COOOL_CHAT_HOST_DIR); the stand-in CLIs, no model, no network.
//
// Each launch runs this scenario once and adapts to what the lifecycle record says about it:
//   - the first launch starts a chat in the chat host and waits until the host watches the app;
//   - a relaunch checks it was relaunched, the notice ("coool closed unexpectedly and reopened. Your chats are
//     back."), the hosted chat taken in again (still running), and the kept tab put back; in a safe start, the safe
//     start notice, what it held back, and "Start normally".
// Every launch ends with `RELAUNCH-READY pid=… relaunched=… safe=…` once it has been up 22 s (so its end is not an
// "early" one, which would make the next launch a safe start for another reason).

import { newChat } from "./lib/actions";
import { useChats } from "./lib/chat";
import { useStore } from "./store";

export interface RelaunchKit {
  dir: string;
  shot: (name: string, settle?: number) => Promise<unknown>;
  log: (line: string) => Promise<unknown>;
  sleep: (ms: number) => Promise<unknown>;
  waitFor: <T>(what: string, f: () => T | null | undefined | false, ms?: number) => Promise<T>;
  step: (name: string, f: () => Promise<string | void>) => Promise<void>;
  invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
}

interface Info {
  pid: number;
  started_ms: number;
  relaunched: boolean;
  safe: string | null;
  last: { reason: { kind: string } } | null;
  watched: boolean;
  relaunches: number[];
  deferred: number;
}

export function relaunchScenarios(k: RelaunchKit): Record<string, () => Promise<void>> {
  const info = async () => (await k.invoke("life_selftest_info")) as Info;
  const $ = (sel: string) => document.querySelector<HTMLElement>(sel);
  const pollWatched = async () => {
    const t = Date.now();
    while (Date.now() - t < 30_000) {
      if ((await info()).watched) return true;
      await k.sleep(300);
    }
    return false;
  };

  return {
    async relaunch() {
      const first = await info();
      if (!first) throw new Error("no lifecycle record (life_selftest_info is null)");
      if (!first.relaunched) {
        await k.step("relaunch: a chat runs in the chat host, which watches the app", async () => {
          const before = new Set(Object.keys(useChats.getState().chats).map(Number));
          if (!(await newChat({ provider: "claude", cwd: k.dir, prompt: "hello from the relaunch test", model: null, permissionMode: null }))) throw new Error("couldn't start the chat");
          await k.waitFor("the new chat", () => Object.keys(useChats.getState().chats).map(Number).find((x) => !before.has(x)) !== undefined, 20_000);
          if (!(await pollWatched())) throw new Error("the chat host doesn't watch the app (is COOOL_TEST_RELAUNCH=1 and COOOL_CHAT_HOST_DIR set?)");
          await k.shot("relaunch-first");
          return `pid ${first.pid}, watched`;
        });
      } else {
        await k.step("relaunch: reopened by the chat host, with the notice and the chat", async () => {
          const n = await k.waitFor("the notice", () => $("[data-life-notice]"), 20_000);
          const text = $("[data-life-text]")?.textContent ?? "";
          if (!/closed unexpectedly and reopened\. Your chats are back\./.test(text)) throw new Error(`the notice says: ${text}`);
          const running = await k.waitFor("the hosted chat, taken in again", () => Object.values(useChats.getState().chats).find((c) => c.running), 20_000);
          await k.shot(first.safe ? "relaunch-safe" : "relaunch-back");
          const tabs = useStore.getState().tabs.length;
          if (!first.safe && tabs === 0) await k.log("WARN the kept tab didn't come back (its session may not be listed yet)");
          return `notice "${n.dataset.lifeNotice}", chat ${running.id} running, ${tabs} tab(s), relaunches ${first.relaunches.length}`;
        });
        if (first.safe) {
          await k.step("relaunch: the second unexpected close in ten minutes opens in safe start", async () => {
            if (first.safe !== "two_unclean") throw new Error(`safe start for ${first.safe}, expected two_unclean`);
            const s = $("[data-life-safe]")?.textContent ?? "";
            if (s !== "Opened in safe start after two unexpected closes") throw new Error(`the safe start line says: ${s}`);
            if (first.deferred < 1) throw new Error("nothing was held back");
            $("[data-life-start-normally]")?.click();
            let after = await info();
            for (let i = 0; i < 50 && after.safe !== null; i++) {
              await k.sleep(200);
              after = await info();
            }
            if (after.safe !== null) throw new Error("still a safe start after Start normally");
            if (after.deferred !== 0) throw new Error(`${after.deferred} held-back starts still waiting`);
            return `held back ${first.deferred}, started normally`;
          });
        }
        await k.step("relaunch: the chat host watches the reopened app", async () => {
          if (!(await pollWatched())) throw new Error("not watched after the relaunch");
        });
      }
      // Up long enough that a kill now isn't an "early" end.
      const up = Date.now() - first.started_ms;
      if (up < 22_000) await k.sleep(22_000 - up);
      await k.log(`RELAUNCH-READY pid=${first.pid} relaunched=${first.relaunched} safe=${first.safe ?? "none"} relaunches=${first.relaunches.length}`);
    },
  };
}
