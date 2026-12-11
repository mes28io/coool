// Self-tests `projectfile` and `ship`, on a scratch git repository (COOOL_SELFTEST_DIR) with the stand-in Claude CLI of
// app/scripts/readme-shots (no model calls, no network). app/scripts/flow2/ship-fixture.sh prepares each one's files
// before the launch and checks the disk afterwards (ship_fixture / ship_check / ship_mid; its header lists the launch
// environment).
//
// `projectfile` (coool.json, app/src-tauri/src/projectfile.rs): the main checkout holds a coool.json (setup writes
//   `.setup-marker` into the worktree, cleanup prints `cleanup-ran <worktree folder name>`, read by the driver in coool's
//   run logs: the setup wall lets a command write only in the worktree). Before any approval a new worktree gets no
//   setup (the outcome says skipped); Settings > Git & worktrees shows the exact commands and an Approve button;
//   Approve (the real button) approves; later worktrees are set up; Clean (Settings) and Remove (Settings) run the
//   cleanup; the driver then rewrites coool.json (marker PF-CHANGE-JSON) and coool asks again: not approved, a new worktree gets no setup, removing a worktree runs no cleanup.
//   Worktrees (made through worktreeStart, the New session sheet's own path): pf-before (pre-approval, kept),
//   pf-approved (kept; Clean once), pf-removed (removed from Settings: cleanup runs), pf-late (made approved, removed
//   after the file changed: cleanup skipped), pf-changed (made after the change, kept).
// `ship` (crates/core/src/pr, app/src-tauri/src/pr.rs, PrShip.tsx): a chat on branch feature/x with one commit the
//   remote doesn't have; the remote is git@github.com:coool-test/repo.git, which git reaches through a fake ssh that serves
//   a local bare repository, `gh` is a fake script. Switching the branch while the PR sheet is open sends nothing (markers
//   SHIP-SWITCH-AWAY / SHIP-SWITCH-BACK, the driver checks the branch out); a remote with two push URLs is refused
//   (SHIP-URLS-TWO / SHIP-URLS-ONE). Push (Changes panel), then Create pull request (the sheet with the PR text
//   template, the edited title), then a second chat on the default branch (main, a worktree at ../repo-main): its
//   Push asks for a second confirmation; Cancel pushes nothing (marker SHIP-MAIN-CANCELLED, the driver reads the
//   bare repository), then the confirmed push goes through.

import { newChat } from "./lib/actions";
import { useChats } from "./lib/chat";
import { worktreeStart } from "./lib/compare";
import { refreshShip } from "./lib/pr";
import { seenOf, type RepoState } from "./lib/prRules";
import { useStore } from "./store";

export interface ShipKit {
  dir: string;
  shot: (name: string, settle?: number) => Promise<unknown>;
  log: (line: string) => Promise<unknown>;
  sleep: (ms: number) => Promise<unknown>;
  waitFor: <T>(what: string, f: () => T | null | undefined | false, ms?: number) => Promise<T>;
  step: (name: string, f: () => Promise<string | void>) => Promise<void>;
  invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
}

const $ = (s: string, root: ParentNode = document) => root.querySelector<HTMLElement>(s);
const $all = (s: string, root: ParentNode = document) => [...root.querySelectorAll<HTMLElement>(s)];
const text = (el: Element | null) => (el?.textContent ?? "").replace(/\s+/g, " ").trim();
const setInput = (el: HTMLInputElement, v: string) => {
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(el, v);
  el.dispatchEvent(new Event("input", { bubbles: true }));
};

interface PfRun {
  kind: string;
  worktree: string;
  state: string;
  summary: string;
  at: number;
}
interface PfStatus {
  root: string | null;
  exists: boolean;
  lists: { setup: string[]; cleanup: string[]; copy: string[] } | null;
  error: string | null;
  approved: boolean;
  key: string | null;
  runs: PfRun[];
}
interface ShipState {
  repo: RepoState & { branch: string | null; github: boolean; gh: string; default_branch: string | null; ahead: number; upstream_branch: string | null; upstream_known: boolean; remote: string | null; remote_url: string | null; pr: { number: number; url: string; state: string; title: string; head: string; base: string } | null };
  offers: { kind: string; label: string; why: string | null; confirm_default: boolean }[];
  pr_error: string | null;
}

/** What the fixture commits on feature/x and what the template must make of it. */
export const SHIP_SUBJECT = "Add the feature x note";
export const SHIP_BODY = "## Changes\n\n- Add the feature x note\n\n## Files (1)\n\n- `feature.txt`\n";
export const SHIP_TITLE = "Feature x: ship the note";
export const PF_SETUP = "echo setup-ran > .setup-marker";

export function shipScenarios(k: ShipKit): Record<string, () => Promise<void>> {
  const { dir, shot, sleep, waitFor, step, log, invoke } = k;
  const chats = () => useChats.getState().chats;
  const sibling = (name: string) => `${dir.replace(/\/[^/]+\/?$/, "")}/${name}`;

  async function start(prompt: string, cwd = dir): Promise<number> {
    const before = new Set(Object.keys(chats()).map(Number));
    await newChat({ provider: "claude", cwd, model: "opus", permissionMode: "acceptEdits", prompt });
    const found = await waitFor("the new chat", () => {
      const id = Object.keys(chats()).map(Number).find((i) => !before.has(i));
      return id === undefined ? null : { id };
    }, 20_000);
    useStore.getState().open({ kind: "chat", id: found.id });
    await waitFor("the turn to end", () => chats()[found.id]?.items.some((i) => i.kind === "turn"), 60_000);
    return found.id;
  }

  return {
    // ------------------------------------------------------------------------------------------------ projectfile
    async projectfile() {
      const status = () => invoke("project_file_status", { project: dir }) as Promise<PfStatus>;
      const runOf = (s: PfStatus, kind: string, name: string) => s.runs.filter((r) => r.kind === kind && r.worktree.endsWith(`/${name}`)).sort((a, b) => b.at - a.at)[0];
      // A settings row, or one of the project file's lists (data-attr: they sit inside the row with Approve).
      const rowOf = (a: string) => $(`[data-setting="${a}"]`) ?? $(`[data-attr="${a}"]`);
      const openGit = async () => {
        useStore.getState().openSettings("git");
        await waitFor("the settings page", () => $("[data-settings-page]"), 10_000);
        await waitFor("the project file row (needs a session in the project)", () => rowOf("project-file-state"), 25_000);
        await sleep(500);
      };
      // The page keeps what it loaded (a per-key cache), so a change made behind its back shows after Check again.
      const checkAgain = async () => {
        const b = $all("[data-settings-page] button").find((x) => x.getAttribute("title") === "Check again");
        if (!b) throw new Error("no Check again button on the Git & worktrees page");
        b.click();
        await sleep(1_800);
      };
      const worktreeRow = (name: string) => waitFor(`the ${name} row`, () => rowOf(`worktree-${name}`), 15_000);

      await step("projectfile: a chat in the repository (Settings lists projects from sessions); status before approval", async () => {
        await start("Say hello");
        const s = await status();
        if (!s.exists || s.error || !s.lists) throw new Error(`status: ${JSON.stringify(s)}`);
        if (s.lists.setup.join("|") !== PF_SETUP) throw new Error(`setup list ${JSON.stringify(s.lists.setup)}`);
        if (s.lists.cleanup.length !== 1 || !s.lists.cleanup[0].includes("cleanup-ran")) throw new Error(`cleanup list ${JSON.stringify(s.lists.cleanup)}`);
        if (s.approved || !s.key) throw new Error(`approved=${s.approved} key=${s.key}`);
        return `root ${s.root}; setup ${JSON.stringify(s.lists.setup)}; cleanup ${JSON.stringify(s.lists.cleanup)}; approved ${s.approved}; no runs yet: ${s.runs.length}`;
      });

      await step("projectfile: a worktree made before approval is not set up (outcome skipped, the agent gets the note)", async () => {
        const w = await worktreeStart(dir, "pf-before", "hello");
        const s = await status();
        const r = runOf(s, "setup", "pf-before");
        if (!r || r.state !== "skipped") throw new Error(`run record ${JSON.stringify(r)}`);
        if (!w.first.startsWith("coool: setup skipped")) throw new Error(`first message ${JSON.stringify(w.first)}`);
        if (!w.setup?.error || !/approve coool\.json/i.test(w.setup.text)) throw new Error(`toast ${JSON.stringify(w.setup)}`);
        return `${w.cwd} on ${w.branch}; run ${r.state} "${r.summary}"; toast "${w.setup.text}"; first message starts "${w.first.split("\n")[0]}" (the driver checks that .setup-marker is absent)`;
      });

      await step("projectfile: Settings > Git & worktrees shows the file as not approved with the exact commands and an Approve button", async () => {
        await openGit();
        const s = await status();
        const row = rowOf("project-file-state")!;
        if (!/not approved/.test(text(row))) throw new Error(`state row: ${text(row)}`);
        const approve = $('[data-attr="project-file-approve"]');
        if (!approve) throw new Error("no Approve button");
        const setupRow = text(rowOf("project-file-setup"));
        const cleanRow = text(rowOf("project-file-cleanup"));
        for (const c of s.lists!.setup) if (!setupRow.includes(c)) throw new Error(`setup row lacks ${JSON.stringify(c)}: ${setupRow}`);
        for (const c of s.lists!.cleanup) if (!cleanRow.includes(c)) throw new Error(`cleanup row lacks ${JSON.stringify(c)}: ${cleanRow}`);
        await shot("projectfile-settings-before", 600);
        return `state row "${text(row).slice(0, 160)}"; setup row "${setupRow.slice(0, 160)}"; cleanup row "${cleanRow.slice(0, 200)}"; worktree row for pf-before: ${text(rowOf("worktree-pf-before")).slice(0, 200) || "(not listed yet: the list loads with the page)"}`;
      });

      await step("projectfile: Approve (the real button) approves exactly these lists; the page offers Revoke", async () => {
        ($('[data-attr="project-file-approve"]') as HTMLButtonElement).click();
        await waitFor("Revoke in place of Approve", () => $('[data-attr="project-file-revoke"]'), 15_000);
        const s = await status();
        if (!s.approved) throw new Error("the backend still says not approved");
        const row = text(rowOf("project-file-state"));
        if (/not approved/.test(row) || !/approved/.test(row)) throw new Error(`state row ${row}`);
        await shot("projectfile-settings-after", 600);
        return `state row "${row.slice(0, 160)}"; backend approved=${s.approved}`;
      });

      await step("projectfile: a worktree made after approval is set up (outcome ok), and Settings shows its Setup line", async () => {
        const w = await worktreeStart(dir, "pf-approved", "hello");
        const s = await status();
        const r = runOf(s, "setup", "pf-approved");
        if (!r || r.state !== "ok") throw new Error(`run record ${JSON.stringify(r)}; toast ${JSON.stringify(w.setup)}`);
        if (w.first.startsWith("coool:")) throw new Error(`the agent got a note: ${w.first}`);
        await openGit();
        await checkAgain();
        const row = await worktreeRow("pf-approved");
        if (!/Setup ok/.test(text(row))) throw new Error(`row: ${text(row)}`);
        return `${w.cwd}; run ${r.state} "${r.summary}"; toast "${w.setup?.text}"; row "${text(row).slice(0, 200)}" (the driver checks .setup-marker holds setup-ran)`;
      });

      await step("projectfile: Clean on that worktree (Settings) runs the cleanup and keeps the worktree", async () => {
        const ask = $('[data-ask="wt-clean-pf-approved"]');
        if (!ask) throw new Error("no Clean button on the pf-approved row");
        ask.click();
        const go = await waitFor("the Run cleanup confirmation", () => $('[data-confirm="wt-clean-pf-approved"]'), 5_000);
        go.click();
        const line = await waitFor("the row's Clean line", () => {
          const l = $('[data-setting="worktree-pf-approved"] [data-run="cleanup"]');
          return l && /Clean/.test(text(l)) ? l : null;
        }, 30_000);
        const r = runOf(await status(), "cleanup", "pf-approved");
        if (!r || r.state !== "ok") throw new Error(`cleanup record ${JSON.stringify(r)}`);
        return `line "${text(line)}"; record ${r.state} "${r.summary}" (the driver checks the cleanup logs name pf-approved)`;
      });

      let removedBefore = "";
      await step("projectfile: Remove (Settings) on a merged, clean worktree runs the cleanup first, then removes it", async () => {
        await worktreeStart(dir, "pf-removed", "hello");
        await openGit();
        await checkAgain();
        await worktreeRow("pf-removed");
        const ask = $('[data-ask="wt-remove-pf-removed"]');
        if (!ask) throw new Error(`no Remove button: ${text(rowOf("worktree-pf-removed"))}`);
        ask.click();
        const go = await waitFor("the Remove worktree confirmation", () => $('[data-confirm="wt-remove-pf-removed"]'), 5_000);
        removedBefore = text(rowOf("worktree-pf-removed"));
        go.click();
        await waitFor("the row gone", () => !rowOf("worktree-pf-removed"), 30_000);
        const r = runOf(await status(), "cleanup", "pf-removed");
        if (!r || r.state !== "ok") throw new Error(`cleanup record ${JSON.stringify(r)}`);
        return `row before "${removedBefore.slice(0, 200)}"; cleanup record ${r.state} "${r.summary}" (the driver checks the folder is gone and cleanup-ran has pf-removed)`;
      });

      await step("projectfile: a worktree for the removal after the change (made while approved)", async () => {
        await worktreeStart(dir, "pf-late", "hello");
        const r = runOf(await status(), "setup", "pf-late");
        if (!r || r.state !== "ok") throw new Error(`run record ${JSON.stringify(r)}`);
        return `setup ${r.state}`;
      });

      await step("projectfile: the driver rewrites coool.json (marker PF-CHANGE-JSON); coool.json's setup changed, so the status asks again", async () => {
        await log("PF-CHANGE-JSON");
        let changed: PfStatus | null = null;
        const end = Date.now() + 60_000;
        while (Date.now() < end && !changed) {
          const v = await status();
          if (v.lists && v.lists.setup[0] !== PF_SETUP) changed = v;
          else await sleep(500);
        }
        if (!changed) throw new Error("coool.json was not rewritten within 60 s (the driver must rewrite it at PF-CHANGE-JSON: ship_mid)");
        if (changed.approved) throw new Error("the changed file still counts as approved");
        return `setup now ${JSON.stringify(changed.lists!.setup)}; approved ${changed.approved}; key ${changed.key !== null ? "set" : "none"}`;
      });

      await step("projectfile: the Settings page, as it shows after the change (before and after Check again), asks for Approve again", async () => {
        await openGit();
        const before = text(rowOf("project-file-state"));
        const stale = !/not approved/.test(before);
        await checkAgain();
        const row = rowOf("project-file-state")!;
        if (!/not approved/.test(text(row))) throw new Error(`after Check again: ${text(row)}`);
        if (!$('[data-attr="project-file-approve"]')) throw new Error("no Approve button after the change");
        if (!text(rowOf("project-file-setup")).includes("setup-ran-v2")) throw new Error(`setup row: ${text(rowOf("project-file-setup"))}`);
        await shot("projectfile-settings-changed", 600);
        return `without Check again the page said "${before.slice(0, 120)}"${stale ? " (STALE: it still showed the old approval until Check again; the backend gate was already closed)" : ""}; after: "${text(row).slice(0, 120)}"`;
      });

      await step("projectfile: a worktree made after the change is not set up (skipped), nothing runs", async () => {
        const w = await worktreeStart(dir, "pf-changed", "hello");
        const r = runOf(await status(), "setup", "pf-changed");
        if (!r || r.state !== "skipped") throw new Error(`run record ${JSON.stringify(r)}`);
        if (!w.first.startsWith("coool: setup skipped")) throw new Error(`first message ${JSON.stringify(w.first)}`);
        return `run ${r.state}; first message starts "${w.first.split("\n")[0]}" (the driver checks .setup-marker is absent)`;
      });

      await step("projectfile: removing a worktree after the change runs no cleanup (skipped), the worktree is still removed", async () => {
        await openGit();
        await checkAgain();
        await worktreeRow("pf-late");
        if ($('[data-ask="wt-clean-pf-late"]')) throw new Error("Clean is offered although the file isn't approved");
        const ask = $('[data-ask="wt-remove-pf-late"]');
        if (!ask) throw new Error(`no Remove button: ${text(rowOf("worktree-pf-late"))}`);
        ask.click();
        (await waitFor("the Remove worktree confirmation", () => $('[data-confirm="wt-remove-pf-late"]'), 5_000)).click();
        await waitFor("the row gone", () => !rowOf("worktree-pf-late"), 30_000);
        const r = runOf(await status(), "cleanup", "pf-late");
        if (!r || r.state !== "skipped") throw new Error(`cleanup record ${JSON.stringify(r)}`);
        return `cleanup record ${r.state} "${r.summary}"; Clean wasn't offered (the driver checks cleanup-ran has no pf-late)`;
      });
    },

    // ------------------------------------------------------------------------------------------------------ ship
    async ship() {
      const mainDir = sibling("repo-main");
      const state = (cwd: string) => invoke("pr_state", { cwd, fresh: true }) as Promise<ShipState>;
      const buttons = () => $all("[data-ship] [data-ship-action]");
      const kinds = () => buttons().map((b) => b.dataset.shipAction ?? "");
      async function openChanges() {
        const line = await waitFor("the files-changed line", () => $("[data-turn-files]"), 30_000);
        line.click();
        await waitFor("the Changes panel", () => $("[data-changes-panel]"), 20_000);
        await waitFor("the ship buttons", () => $("[data-ship]"), 20_000);
        await sleep(500);
      }
      async function untilState(what: string, ok: (s: ShipState) => boolean, cwd: string, ms = 20_000) {
        const end = Date.now() + ms;
        let last: ShipState | null = null;
        while (Date.now() < end) {
          last = await state(cwd);
          if (ok(last)) return last;
          await sleep(400);
        }
        throw new Error(`${what}: last state ${JSON.stringify(last?.repo)} offers ${JSON.stringify(last?.offers.map((o) => o.kind))}`);
      }

      let idF = -1;
      await step("ship: a chat on feature/x (one commit the remote lacks) opens its Changes panel; the ship buttons offer Push and Open a PR", async () => {
        idF = await start("Run the changes demo");
        await openChanges();
        const s = await state(dir);
        const r = s.repo;
        if (r.branch !== "feature/x") throw new Error(`branch ${r.branch}`);
        if (!r.github || r.gh !== "ready") throw new Error(`github ${r.github}, gh ${r.gh} (url ${r.remote_url}); the fake gh must be first on PATH`);
        if (r.default_branch !== "main" || r.ahead !== 1 || r.upstream_branch !== null) throw new Error(`state ${JSON.stringify(r)}`);
        const ks = s.offers.map((o) => o.kind).join(",");
        if (ks !== "push,open_pr") throw new Error(`offers ${ks}`);
        if (s.offers.some((o) => o.why || o.confirm_default)) throw new Error(`offers ${JSON.stringify(s.offers)}`);
        const dom = kinds().join(",");
        if (dom !== "push,open_pr") throw new Error(`buttons in the panel: ${dom}`);
        await shot("ship-buttons", 600);
        return `chat ${idF}; labels ${JSON.stringify(s.offers.map((o) => o.label))}; buttons "${buttons().map((b) => text(b)).join(" | ")}"; line "${text($("[data-ship-line]"))}"; remote url ${r.remote_url}`;
      });

      await step("ship: Push sends feature/x with -u (first time), no force, no tags; the page says so", async () => {
        const btn = buttons().find((b) => b.dataset.shipAction === "push") as HTMLButtonElement | undefined;
        if (!btn || btn.disabled) throw new Error("no usable Push button");
        btn.click();
        const note = await waitFor("the result line", () => {
          const t = text($("[data-changes-panel]"));
          return /Pushed 1 commit to origin\/feature\/x/.test(t) ? t : null;
        }, 30_000).catch(() => null);
        const s = await untilState("the branch to have its upstream", (v) => v.repo.ahead === 0 && v.repo.upstream_branch === "feature/x" && v.repo.upstream_known, dir);
        await log("SHIP-PUSHED");
        await sleep(1_500);
        return `ahead ${s.repo.ahead}, upstream ${s.repo.remote}/${s.repo.upstream_branch}; result line ${note ? (/now its upstream/.test(note) ? "seen, says (now its upstream)" : "seen without (now its upstream)") : "not seen (it may have faded; state above is read from git)"} (the driver checks the bare repository and git's trace)`;
      });

      await step("ship: after the push only Open a pull request is offered", async () => {
        const s = await untilState("only open_pr", (v) => v.offers.map((o) => o.kind).join(",") === "open_pr", dir);
        await waitFor("the button in the panel", () => (kinds().join(",") === "open_pr" ? true : null), 15_000);
        if (s.offers[0].label !== "Open a pull request into main") throw new Error(`label ${s.offers[0].label}`);
        return `label "${s.offers[0].label}"; button "${text(buttons()[0])}"`;
      });

      await step("ship: Open a pull request shows the sheet with the PR text template; the edited title is what is sent", async () => {
        (buttons()[0] as HTMLButtonElement).click();
        const sheet = await waitFor("the PR sheet", () => $("[data-pr-sheet]"), 10_000);
        const title = (await waitFor("the drafted title", () => {
          const t = $("[data-pr-title]") as HTMLInputElement | null;
          return t && !t.disabled && t.value ? t : null;
        }, 15_000)) as HTMLInputElement;
        const body = $("[data-pr-body]") as HTMLTextAreaElement;
        if (title.value !== SHIP_SUBJECT) throw new Error(`title ${JSON.stringify(title.value)}`);
        if (body.value !== SHIP_BODY) throw new Error(`body ${JSON.stringify(body.value)}`);
        const steps = text($("[data-pr-steps]", sheet));
        if (!/Open a pull request:? (feature\/x )?into main on (GitHub|coool-test\/repo)/.test(steps)) throw new Error(`steps ${steps}`);
        const head = text(sheet).slice(0, 260);
        if (!/feature\/x into main on coool-test\/repo/.test(head)) throw new Error(`sheet head ${head}`);
        await shot("ship-pr-sheet", 600);
        setInput(title, SHIP_TITLE);
        await sleep(300);
        if ((title.value as string) !== SHIP_TITLE) throw new Error("the title field didn't take the edit");
        return `title ${JSON.stringify(SHIP_SUBJECT)} -> edited; body ${JSON.stringify(body.value)}; steps "${steps}"; head "${head.slice(0, 120)}"; Create button "${text($("[data-pr-create]", sheet))}"`;
      });

      await step("ship: the branch switched after the sheet opened: Create sends nothing and says why; the sheet stays", async () => {
        await log("SHIP-SWITCH-AWAY");
        await untilState("the driver to check out side/switched", (v) => v.repo.branch === "side/switched", dir, 30_000);
        const create = $("[data-pr-create]") as HTMLButtonElement;
        if (!create || create.disabled) throw new Error("no usable Create button in the open sheet");
        create.click();
        const said = await waitFor("the refusal", () => {
          const t = text(document.body);
          const i = t.indexOf("Nothing was sent");
          return i >= 0 ? t.slice(i, i + 200) : null;
        }, 20_000);
        if (!/the branch changed since you looked/.test(said)) throw new Error(`refusal: ${said}`);
        if (!$("[data-pr-sheet]")) throw new Error("the sheet closed after the refusal");
        await shot("ship-branch-switched-refused", 600);
        const s = await state(dir);
        if (s.repo.pr) throw new Error(`a PR exists: ${JSON.stringify(s.repo.pr)}`);
        await log("SHIP-SWITCH-BACK");
        await untilState("the driver to check feature/x out again", (v) => v.repo.branch === "feature/x", dir, 30_000);
        await sleep(2_000);
        return `said "${said}"; sheet still open; no PR (the driver checks: no gh pr create, nothing pushed from side/switched)`;
      });

      await step("ship: Create pull request closes the sheet, the PR shows as a chip, nothing more is offered", async () => {
        const create = $("[data-pr-create]") as HTMLButtonElement;
        if ((($("[data-pr-title]") as HTMLInputElement | null)?.value ?? "") !== SHIP_TITLE) throw new Error("the sheet lost the edited title");
        if (create.disabled) throw new Error("Create is disabled");
        create.click();
        await waitFor("the sheet to close", () => !$("[data-pr-sheet]"), 30_000);
        const s = await untilState("the open PR", (v) => !!v.repo.pr, dir);
        const pr = s.repo.pr!;
        if (pr.number !== 1 || pr.state !== "open" || pr.title !== SHIP_TITLE || pr.head !== "feature/x" || pr.base !== "main") throw new Error(`pr ${JSON.stringify(pr)}`);
        if (s.offers.length) throw new Error(`offers after the PR: ${JSON.stringify(s.offers)}`);
        const chip = await waitFor("the PR chip", () => $("[data-pr-chip]"), 30_000);
        await shot("ship-pr-opened", 600);
        await log("SHIP-PR-CREATED");
        return `PR #${pr.number} ${pr.state} "${pr.title}" ${pr.url}; chip "${text(chip)}" (data-pr-chip=${chip.dataset.prChip}); ship buttons now: ${kinds().length ? kinds().join(",") : "none"} (the driver reads what the fake gh was asked)`;
      });

      let idM = -1;
      await step("ship: a chat on the default branch (main, one commit ahead of origin/main): its Push is marked as needing a confirmation", async () => {
        idM = await start("Run the changes demo", mainDir);
        await openChanges();
        const s = await state(mainDir);
        if (s.repo.branch !== "main" || s.repo.ahead !== 1) throw new Error(`state ${JSON.stringify(s.repo)}`);
        const ks = s.offers.map((o) => o.kind).join(",");
        if (ks !== "push" || !s.offers[0].confirm_default) throw new Error(`offers ${JSON.stringify(s.offers)}`);
        if (kinds().join(",") !== "push") throw new Error(`buttons ${kinds().join(",")}`);
        return `chat ${idM}; label "${s.offers[0].label}"; confirm_default ${s.offers[0].confirm_default}; no pull request offered on the default branch`;
      });

      await step("ship: the backend itself refuses a push to main without the confirmation (what the page sends when unconfirmed)", async () => {
        const err = await invoke("pr_push", { cwd: mainDir, confirmDefault: false, seen: seenOf((await state(mainDir)).repo) }).then(() => null, (e) => String(e));
        if (!err) throw new Error("pr_push to main went through without confirm_default");
        if (!/default branch/.test(err)) throw new Error(`error ${err}`);
        return `refused: ${err}`;
      });

      await step("ship: a remote with two push URLs is refused (the offer says why; the backend sends nothing even when asked)", async () => {
        await log("SHIP-URLS-TWO");
        const s = await untilState("the offer to say several push URLs", (v) => (v.offers[0]?.why ?? "").includes("several push URLs"), mainDir, 30_000);
        const why = s.offers[0].why!;
        const err = await invoke("pr_push", { cwd: mainDir, confirmDefault: true, seen: seenOf(s.repo) }).then(() => null, (e) => String(e));
        if (!err) throw new Error("pr_push went through with two push URLs");
        await log("SHIP-URLS-ONE");
        await untilState("one push URL again", (v) => !v.offers[0]?.why && v.repo.push_urls === 1, mainDir, 30_000);
        await refreshShip(mainDir, true);
        await sleep(1_500);
        return `push_urls ${s.repo.push_urls}; why "${why}"; pr_push refused: ${err}`;
      });

      await step("ship: Push on main asks a second question; Cancel pushes nothing", async () => {
        (buttons()[0] as HTMLButtonElement).click();
        const conf = await waitFor("the default-branch confirmation", () => $("[data-ship-confirm-default]"), 10_000);
        const said = text(conf);
        if (!/Push to the default branch\?/.test(said)) throw new Error(`confirmation: ${said}`);
        const go = $("[data-ship-confirm-go]", conf);
        if (!go) throw new Error("no confirm button");
        await shot("ship-default-confirm", 600);
        const cancel = $all("button", conf).find((b) => text(b) === "Cancel");
        if (!cancel) throw new Error("no Cancel button");
        cancel.click();
        await waitFor("the confirmation to close", () => !$("[data-ship-confirm-default]"), 10_000);
        await sleep(1_500);
        const s = await state(mainDir);
        if (s.repo.ahead !== 1) throw new Error(`ahead ${s.repo.ahead} after Cancel`);
        await log("SHIP-MAIN-CANCELLED");
        await sleep(4_000);
        return `confirmation "${said.slice(0, 300)}"; confirm button "${text(go)}"; after Cancel ahead still ${s.repo.ahead} (the driver reads the bare repository's main now)`;
      });

      await step("ship: Push on main, then the confirmed push (Yes, push to origin/main) goes through", async () => {
        (buttons()[0] as HTMLButtonElement).click();
        const go = await waitFor("the confirm button", () => $("[data-ship-confirm-go]"), 10_000);
        go.click();
        const s = await untilState("main to be pushed", (v) => v.repo.ahead === 0, mainDir, 30_000);
        await log("SHIP-MAIN-PUSHED");
        await sleep(1_500);
        return `ahead ${s.repo.ahead}; offers ${JSON.stringify(s.offers.map((o) => o.kind))}`;
      });
    },
  };
}
