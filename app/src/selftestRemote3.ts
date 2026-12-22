// The `remote3` self-test scenario (COOOL_SELFTEST=remote3): coool Remote's minor 3 end to end in the real app, with
// the stand-in phone (remote/phone/e2e3.mjs), a local relay and the stand-in Claude Code: no account, no network, no
// model. Run by remote/e2e/sandbox.sh, in the sandbox Mac only.
//
// The phone leads and writes how each step went on its side (remote-phone-<step>.txt); each step here waits for that,
// then checks this side: Settings' rows, the chat's bubbles and lines, what is recorded.

import { useChats, type ChatItem } from "./lib/chat";
import { remoteApi } from "./lib/remote";
import { useStore } from "./store";

interface H {
  step: (name: string, f: () => Promise<string | void>) => Promise<void>;
  shot: (name: string) => Promise<void>;
  sleep: (ms: number) => Promise<unknown>;
  waitFor: <T>(what: string, f: () => T | null | undefined | false, ms?: number) => Promise<T>;
  fail: (msg: string) => Error;
  invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
  startIn: (cwd: string, mode: string | null) => Promise<number>;
  send: (id: number, text: string) => Promise<void>;
}

const $ = (sel: string) => document.querySelector(sel) as HTMLElement | null;

export function remote3Scenarios(h: H): Record<string, (ctx: { cfg: { dir: string } }) => Promise<void>> {
  const status = async () => (await remoteApi()).status();
  const write = (name: string, text: string) => h.invoke("remote_selftest_write", { name, text });
  async function until<T>(what: string, f: () => Promise<T | null | undefined | false>, ms = 20_000): Promise<T> {
    const end = Date.now() + ms;
    for (;;) {
      const v = await f();
      if (v) return v;
      if (Date.now() > end) throw h.fail(`timed out waiting for ${what}`);
      await h.sleep(200);
    }
  }
  /** What the phone said of a step of its own; a failure there is one here. */
  async function phone(step: string, ms = 180_000): Promise<string> {
    const v = await until(`the phone's ${step}`, () => h.invoke("remote_selftest_read", { name: `remote-phone-${step}.txt` }) as Promise<string | null>, ms);
    if (v.startsWith("FAIL")) throw h.fail(`the phone: ${v.slice(5)}`);
    return v.trim();
  }
  const notices = (id: number) => (useChats.getState().chats[id]?.items ?? []).filter((i) => i.kind === "notice").map((i) => (i as Extract<ChatItem, { kind: "notice" }>).text);
  const line = (id: number, text: string) => h.waitFor(`"${text}" in the chat`, () => notices(id).some((n) => n.includes(text)), 10_000);

  /** Settings > Remote: Pair, the same code on both sides, the click. */
  async function pair(seenCode: string): Promise<{ id: string; code: string }> {
    const before = new Set((await status()).devices.map((d) => d.id));
    useStore.getState().openSettings("remote");
    (await h.waitFor("Pair an iPhone, enabled", () => $("[data-remote-pair-start]:not([disabled])"), 20_000)).click();
    const code = await h.waitFor("the code to compare", () => $("[data-remote-code]")?.getAttribute("data-remote-code"), 60_000);
    await until("the phone's code", async () => {
      const c = (await phone("code")).trim();
      return c !== seenCode && c;
    }).then((c) => {
      if (c !== code) throw h.fail(`codes differ: Mac ${code}, phone ${c}`);
    });
    $("[data-remote-pair-confirm]")!.click();
    const d = await until("the device after Pair", async () => (await status()).devices.find((d) => !before.has(d.id)));
    return { id: d.id, code };
  }
  async function remove(id: string) {
    useStore.getState().openSettings("remote");
    (await h.waitFor("Remove", () => $(`[data-ask="remote-remove-${id}"]`), 10_000)).click();
    (await h.waitFor("confirm Remove", () => $(`[data-confirm="remote-remove-${id}"]`), 5_000)).click();
    await until("the device gone", async () => !(await status()).devices.some((d) => d.id === id));
  }

  return {
    async remote3(ctx) {
      let one = { id: "", code: "" };
      let two = { id: "", code: "" };
      let chat = -1;

      await h.step("remote3: on in Settings, connected to the relay", async () => {
        useStore.getState().openSettings("remote");
        const sw = await h.waitFor("the Remote switch", () => $('[data-setting="remote-enabled"] [role="switch"]'), 10_000);
        if ((await status()).enabled) throw h.fail("Remote was on before the test turned it on");
        sw.click();
        const s = await until("the connection", async () => {
          const s = await status();
          return s.connected && s;
        }, 30_000).catch(async (e) => {
          throw h.fail(`${e.message}: ${(await status()).error}`);
        });
        return `relay ${s.relay}`;
      });

      await h.step("remote3: pair a phone that says minor 3", async () => {
        one = await pair("");
        const said = await phone("pair");
        return `code ${one.code}; ${said}`;
      });

      await h.step("remote3: the phone's snapshot and live view hold no tags", async () => {
        chat = await h.startIn(ctx.cfg.dir, "default");
        await h.send(chat, "remote demo: hello from the Mac");
        await h.waitFor("the turn to end", () => (useChats.getState().chats[chat]?.items ?? []).some((i) => i.kind === "turn"), 60_000);
        await write("remote-app-chat.txt", String(chat));
        return await phone("snapshot");
      });

      await h.step("remote3: a message from the phone: [From iPhone] at the CLI, not in the bubble", async () => {
        const said = await phone("send");
        useStore.getState().open({ kind: "chat", id: chat });
        const shown = await h.waitFor("the message on screen", () => {
          const t = $("[data-chat-timeline]")?.innerText ?? "";
          return t.includes("hello from the phone") && t;
        }, 15_000);
        if (/\[From iPhone\]|\[Code mode/.test(shown)) throw h.fail("a tag shows in the chat");
        await line(chat, "Sent from Phone three");
        await h.shot("remote3-chat");
        return said;
      });

      await h.step("remote3: allow once, and deny", async () => {
        const said = await phone("once");
        await line(chat, "Allowed Bash from Phone three");
        await line(chat, "Denied Bash from Phone three");
        return said;
      });

      await h.step("remote3: a request replaced while the phone answers", async () => await phone("replaced"));

      await h.step("remote3: always allow: the phone's key waits for the click here", async () => {
        useStore.getState().openSettings("remote");
        const row = await h.waitFor("the row", () => $(`[data-setting="remote-always-${one.id}"]`), 180_000);
        const seen = Date.now();
        const btn = () => $(`[data-remote-always-confirm="${one.id}"]`) as HTMLButtonElement | null;
        if (!btn()?.disabled) throw h.fail("Allow takes a click at once");
        btn()!.click();
        const theirs = await phone("always-code", 120_000);
        if (!row.innerText.includes(`${theirs.slice(0, 3)} ${theirs.slice(3)}`)) throw h.fail(`codes differ: ${row.innerText.slice(0, 80)} / ${theirs}`);
        await h.waitFor("Allow, enabled", () => btn() && !btn()!.disabled, 5_000);
        const d = async () => (await status()).devices.find((x) => x.id === one.id)!;
        if ((await d()).always !== "off") throw h.fail("on before the click");
        await h.shot("remote3-always");
        btn()!.click();
        await until("always allow on", async () => (await d()).always === "on" && !(await d()).always_request);
        const said = await phone("enrol");
        await h.waitFor("the switch to turn it off", () => $(`[data-ask="remote-always-off-${one.id}"]`), 10_000);
        return `${said}; the row was up ${((Date.now() - seen) / 1000).toFixed(0)} s, no click taken at first`;
      });

      await h.step("remote3: a signed always allow saves the rule; bad signatures don't", async () => {
        const said = await phone("always");
        await line(chat, "chosen from Phone three with Face ID or Touch ID");
        const s = await status();
        if (!s.actions.some((a) => a.kind === "always" && a.ok)) throw h.fail(`not recorded: ${s.actions.map((a) => `${a.kind}/${a.ok}`).join(" ")}`);
        if (s.actions.filter((a) => !a.ok).length < 4) throw h.fail("the refused ones aren't recorded");
        return said;
      });

      await h.step("remote3: a cut request offers no always allow", async () => await phone("cut"));

      await h.step("remote3: a picture the agent shows arrives as bytes", async () => {
        const said = await phone("picture");
        useStore.getState().open({ kind: "chat", id: chat });
        await h.sleep(800);
        await h.shot("remote3-picture");
        return said;
      });

      await h.step("remote3: presence and push (a stand-in for Apple's service)", async () => await phone("push", 360_000));

      await h.step("remote3: a phone that says minor 2 works as before", async () => {
        await phone("pair2");
        two = await pair(one.code);
        const said = await phone("minor2");
        await line(chat, "Allowed Bash from Phone two");
        return said;
      });

      await h.step("remote3: Remove: the phone is refused, the other goes on", async () => {
        await remove(one.id);
        await write("remote-app-removed.txt", one.id);
        const said = await phone("revoke");
        await h.shot("remote3-removed");
        return said;
      });

      await h.step("remote3: the second removed, Remote off", async () => {
        await remove(two.id);
        const s = await (await remoteApi()).setEnabled(false);
        if (s.enabled || s.connected || s.devices.length) throw h.fail("still on");
      });
    },
  };
}
