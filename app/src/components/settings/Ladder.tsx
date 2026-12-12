// Settings > Ladder: the default for new chats, per CLI the helper tier table and its lanes to the other CLI, how
// helpers work (same-tier helpers, cross-provider lanes, images, nesting, swarm, coool's tools, the reserve), and the
// budget picture the lead plans with.

import { DEPTHS, LADDER, MAX_PARALLEL, RESERVES, defaultLead, setLadderCap, setLadderPick, setLadderPrefs, useLadderPrefs, useLadderPreview, useLadderStatus } from "../../lib/ladder";
import { antigravityTable, candidates, EXTRA_NAME, modelRank, opencodeTable, ROLE_LINE, ROLE_WORK, ROLES, roleWord, rolesWord, tierRows, tierTable, type ExtraCli, type LadderCap, type LadderRole } from "../../lib/ladderTiers";
import { useSeenModels } from "../../lib/prefs";
import { LadderBudget } from "../LadderBudget";
import { CONTEXT_LABEL, CONTEXT_LINE, setContextPref, useContextPref } from "../../lib/agentContext";
import { PROVIDER_NAME } from "../../lib/providers";
import type { Provider } from "../../lib/types";
import { useState } from "react";
import { copyText } from "../../lib/contextMenu";
import { AGY_SIGN_IN, cliState, SETUP, STATE_WORD } from "../../lib/planRows";
import { ICheck, ICopy } from "../icons";
import { ExtraMark, IconButton, ProviderMark } from "../primitives";
import { CapsRows, TestAllButton } from "./LadderCaps";
import { AgySignInButton } from "../AgySignIn";
import { Group, Note, Row, Select, Switch, type Option } from "./ui";

const AUTO = "__auto__";
const NAME = PROVIDER_NAME;

function ProviderRows({ provider }: { provider: Provider }) {
  const prefs = useLadderPrefs();
  const seen = useSeenModels()[provider];
  const lead = defaultLead(provider);
  const pick = prefs.pick[provider];
  const cap = prefs.cap[provider];
  const auto = tierTable(provider, lead, seen);
  const cands = candidates(provider, seen);
  const leadR = modelRank(provider, lead) ?? (provider === "claude" ? 4 : Math.max(0, ...cands.map((c) => c.rank)));
  const below = cands.filter((c) => c.rank < leadR);
  const name = NAME[provider];
  const preview = useLadderPreview(provider, lead, { on: true });
  const other = provider === "claude" ? "Codex" : "Claude";
  return (
    <Group
      label={
        <>
          <ProviderMark provider={provider} size={13} /> {name}
        </>
      }
      attr={`ladder-${provider}`}
    >
      {!below.length && !cands.length ? (
        <Row label="Tiers appear after a chat" k={`${LADDER} ${name} tiers`} desc={`The tiers come from the models ${name} reports when a chat starts.`} />
      ) : !below.length ? (
        <Row label="No cheaper model"k={`${LADDER} ${name} tiers`} desc="No model in this CLI is cheaper than the default one: the lead works alone, with the same checks." />
      ) : (
        <>
          {ROLES.map((r: LadderRole) => {
            const a = auto.find((t) => t.role === r);
            const options: Option<string>[] = [{ value: AUTO, label: `Automatic${a ? ` (${a.label})` : ""}` }, ...below.map((c) => ({ value: c.model, label: c.label }))];
            const cur = pick[r];
            return (
              <Row
                key={r}
                attr={`ladder-pick-${provider}-${r}`}
                label={`${roleWord(r)} tier`}
                desc={ROLE_WORK[r]}
                k={`${LADDER} ${name} delegate model tier`}
                control={<Select label={`${name} ${r} tier model`} value={cur && below.some((c) => c.model === cur) ? cur : AUTO} options={options} width={220} onChange={(v) => setLadderPick(provider, r, v === AUTO ? null : v)} />}
              />
            );
          })}
          <Row
            attr={`ladder-cap-${provider}`}
            label="Highest delegate tier"
            desc="Small gives the mid tier's work to the small tier's model."
            k={`${LADDER} ${name} cap`}
            control={
              <Select<LadderCap>
                label={`${name} highest delegate tier`}
                value={cap}
                width={220}
                options={[
                  { value: "mid", label: "Mid" },
                  { value: "small", label: "Small" },
                ]}
                onChange={(v) => setLadderCap(provider, v)}
              />
            }
          />
        </>
      )}
      {preview && (preview.tiers.some((t) => t.role === "same") || preview.cross?.length || preview.image) ? (
        <Row
          attr={`ladder-lanes-${provider}`}
          label={`With ${lead ? (preview.lead || lead) : "the default model"} leading`}
          k={`${LADDER} ${name} lanes cross provider image same tier`}
          desc={[
            ...(preview.tiers.filter((t) => t.role === "same").map((t) => `Same: ${t.label} (parallel work only)`)),
            ...tierRows(preview.cross ?? []).map((r) => `${other} ${rolesWord(r.roles).toLowerCase()}: ${r.label} (${r.roles.map((x) => ROLE_LINE[x]).join("; ").toLowerCase()})`),
            ...(preview.image ? [provider === "claude" ? `Image: a GPT helper on ${preview.image.label || preview.image.model}` : "Image: its own image tool"] : []),
          ].join(" · ")}
        />
      ) : null}
      <CapsRows cli={provider} tierIds={auto.map((t) => t.model)} />
    </Group>
  );
}

/** What a helper-only CLI's lanes are for, and how they run. */
const EXTRA_LINE: Record<ExtraCli, string> = {
  opencode: "opencode run on your OpenCode Go plan, always inside coool's wall: it writes only the chat's folder (never git's settings or hooks, nor CLAUDE.md, AGENTS.md or skills) and never reads ~/.ssh, cloud or CLI logins.",
  antigravity:
    "agy -p on your Google account (Free, AI Pro or Ultra), always inside coool's wall: it reads and edits the files a brief names and runs no shell command at all. It runs on coool's own sign-in, each run in a folder of its own: never your agy login, ~/.gemini or the Keychain. Video files go to it too: Claude and GPT can't watch video, Gemini can.",
};

/** A command with a copy button (the install and sign-in steps). */
function CopyLine({ label, cmd, note }: { label: string; cmd: string; note?: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <div className="flex items-center gap-2" data-ladder-setup-step={label}>
      <span className="w-[52px] shrink-0 text-small text-dim">{label}</span>
      <code className="min-w-0 flex-1 truncate rounded-[6px] border border-line bg-bg px-2 py-1 font-mono text-mono-small text-fg/90" title={cmd}>
        {cmd}
      </code>
      <IconButton
        title={copied ? "Copied" : `Copy: ${cmd}`}
        onClick={() =>
          void copyText(cmd).then(() => {
            setCopied(true);
            setTimeout(() => setCopied(false), 1500);
          })
        }
      >
        {copied ? <ICheck size={13} /> : <ICopy size={13} />}
      </IconButton>
      {note && <span className="hidden shrink-0 text-small text-faint sm:inline">{note}</span>}
    </div>
  );
}

/** One helper-only CLI (OpenCode, Antigravity): its switch, its status (Ready / Not installed / Not signed in) with the
 * exact steps when it isn't ready, and its tiers with the default lead. */
function ExtraRows({ cli }: { cli: ExtraCli }) {
  const prefs = useLadderPrefs();
  const st = useLadderStatus();
  const s = st?.[cli];
  const name = EXTRA_NAME[cli];
  const lead = defaultLead("claude");
  const tiers = cli === "opencode" ? opencodeTable("claude", lead, st?.opencode_models ?? []) : antigravityTable("claude", lead, st?.antigravity_models ?? []);
  const state = cliState(st, cli);
  const setup = SETUP[cli];
  const ready = state === "ready";
  const detail = ready
    ? `${s?.version ? `Version ${s.version}` : "Installed"}${s?.plan ? ` · ${s.plan}` : ""}. Usage unknown to the lead: small pieces first, and it stops on the first limit error.`
    : state === "missing"
      ? `Install it, then sign in${setup.signInNote ? ` (${setup.signInNote})` : ""}. Its lanes are offered once it is ready.`
      : state === "signed-out"
        ? cli === "antigravity" && s?.expired
          ? `${AGY_SIGN_IN.expired} Its lanes are offered once it is ready.`
          : `Installed. Sign in${setup.signInNote ? ` (${setup.signInNote})` : ""}; its lanes are offered once it is ready.`
        : state === "unknown"
          ? `Installed, but coool couldn't tell whether it is signed in (it reads that from ${cli === "antigravity" ? "agy usage and agy models" : "opencode auth list"}). Sign in again if its lanes don't appear.`
          : "coool reads it shortly after launch.";
  return (
    <Group
      label={
        <>
          <ExtraMark cli={cli} size={13} /> {name}
        </>
      }
      attr={`ladder-${cli}`}
    >
      <Row
        attr={`ladder-${cli}-on`}
        label={`${name} lanes`}
        desc={EXTRA_LINE[cli]}
        k={`${LADDER} ${name} lanes helper ${cli}`}
        control={<Switch label={`${name} lanes`} on={prefs[cli]} onChange={(v) => setLadderPrefs(cli === "opencode" ? { opencode: v } : { antigravity: v })} />}
      />
      <Row
        attr={`ladder-${cli}-state`}
        label={<span data-ladder-cli-state={state}>{STATE_WORD[state]}</span>}
        desc={detail}
        k={`${LADDER} ${name} status installed signed in install sign in`}
      >
        {(state === "missing" || state === "signed-out" || state === "unknown") && (
          <div className="flex flex-col gap-1.5" data-ladder-setup={cli}>
            {state === "missing" && <CopyLine label="Install" cmd={setup.install} />}
            {cli === "antigravity" ? state !== "missing" && <AgySignInButton /> : <CopyLine label="Sign in" cmd={setup.signIn} />}
          </div>
        )}
      </Row>
      {tiers.length ? (
        <Row
          attr={`ladder-${cli}-tiers`}
          label={`With ${lead ? lead : "the default model"} leading`}
          k={`${LADDER} ${name} tiers models`}
          desc={
            tierRows(tiers)
              .map((r) => `${rolesWord(r.roles)}: ${r.label} (${r.roles.map((x) => ROLE_LINE[x]).join("; ").toLowerCase()})`)
              .join(" · ") + (cli === "antigravity" && !(st?.antigravity_models ?? []).length ? ". The documented models until agy models lists this account's." : "")
          }
        />
      ) : null}
      <CapsRows cli={cli} tierIds={tiers.map((t) => t.model)} />
    </Group>
  );
}

export function LadderSettings() {
  const prefs = useLadderPrefs();
  const context = useContextPref();
  return (
    <div data-ladder-settings>
      <Group label={LADDER}>
        <Row
          attr="ladder-on"
          label="On for new chats"
          desc="New chats start with the Ladder on. You can switch it per chat."
          k={`${LADDER} delegate cheaper models subagents`}
          control={<Switch label={`${LADDER} on for new chats`} on={prefs.on} onChange={(v) => setLadderPrefs({ on: v })} />}
        />
        <Row
          attr="context-on"
          label={CONTEXT_LABEL}
          desc={CONTEXT_LINE}
          k="coool context agents devices browser iphone mac pilot instructions"
          control={<Switch label={CONTEXT_LABEL} on={context} onChange={setContextPref} />}
        />
        <Row
          attr="ladder-caps-test"
          label="Capabilities"
          desc="coool checks what each lane really does with a tiny request on its cheapest model (an image, a shell command, a file list, a PDF; a video for Antigravity), once per CLI version. Test again here."
          k={`${LADDER} capabilities test probe lanes models`}
          control={<TestAllButton />}
        />
      </Group>
      {(["claude", "codex"] as Provider[]).map((p) => (
        <ProviderRows key={p} provider={p} />
      ))}
      {(["opencode", "antigravity"] as ExtraCli[]).map((c) => (
        <ExtraRows key={c} cli={c} />
      ))}
      <Group label="Helpers">
        <Row
          attr="ladder-parallel"
          label="Max parallel helpers"
          desc="How many helpers the chat may run at once. coool lowers it while the machine is busy or a usage window is past 80%."
          k={`${LADDER} parallel subagents helpers`}
          control={<Select<string> label="Max parallel helpers" value={String(prefs.maxParallel)} options={MAX_PARALLEL.map((n) => ({ value: String(n), label: String(n) }))} width={110} onChange={(v) => setLadderPrefs({ maxParallel: Number(v) })} />}
        />
        <Row
          attr="ladder-same"
          label="Helpers on the lead’s own model"
          desc="For medium-high pieces that can run in parallel; never above the lead."
          k={`${LADDER} same tier opus helpers`}
          control={<Switch label="Helpers on the lead's own model" on={prefs.same} onChange={(v) => setLadderPrefs({ same: v })} />}
        />
        <Row
          attr="ladder-cross"
          label="Use the other CLI too"
          desc="A Claude lead hands small self-contained parts, second opinions, diff reviews and bulk work to Codex (codex exec), and a Codex lead to Claude (claude -p), when it is installed and logged in. Pieces go to whichever plan has the most room for its window, not only when the lead's is tight."
          k={`${LADDER} cross provider codex exec claude gpt`}
          control={<Switch label="Use the other CLI too" on={prefs.cross} onChange={(v) => setLadderPrefs({ cross: v })} />}
        />
        <Row
          attr="ladder-image"
          label="Image generation"
          desc="Claude has no image model: images go to a GPT helper through Codex’s built-in image tool (your ChatGPT plan, no API key), after coool checks it is available."
          k={`${LADDER} image generation gpt codex icon`}
          control={<Switch label="Image generation" on={prefs.image} onChange={(v) => setLadderPrefs({ image: v })} />}
        />
        <Row
          attr="ladder-depth"
          label="Helpers start helpers"
          desc="How deep helpers may nest, so each context stays small on big jobs."
          k={`${LADDER} nested subagents depth`}
          control={<Select<string> label="Helper nesting depth" value={String(prefs.depth)} options={DEPTHS.map((n) => ({ value: String(n), label: n === 1 ? "No" : `${n} levels` }))} width={110} onChange={(v) => setLadderPrefs({ depth: Number(v) })} />}
        />
        <Row
          attr="ladder-swarm"
          label="Swarm mode for big jobs"
          desc="Three or more independent parts on separate files: split with file ownership, one worktree each, waves under the cap, each part checked as it lands, merged and tested once."
          k={`${LADDER} swarm big jobs worktrees waves`}
          control={<Switch label="Swarm mode for big jobs" on={prefs.swarm} onChange={(v) => setLadderPrefs({ swarm: v })} />}
        />
        <Row
          attr="ladder-verify"
          label="Helpers run the project’s tests before they report"
          k={`${LADDER} verify tests`}
          control={<Switch label="Helpers run the project's tests before they report" on={prefs.verifyTests} onChange={(v) => setLadderPrefs({ verifyTests: v })} />}
        />
      </Group>
      <Group label="Budget">
        <div className="py-3" data-setting="ladder-budget-now">
          <LadderBudget reserve={prefs.reserve} />
        </div>
        <Row
          attr="ladder-tools"
          label="coool’s planning tools"
          desc="The lead reads plans, usage, resets and load (budget), checks a lane before using it (can), and can start helpers as chats you see in the sidebar (spawn)."
          k={`${LADDER} budget tool spawn mcp`}
          control={<Switch label="coool's planning tools" on={prefs.tools} onChange={(v) => setLadderPrefs({ tools: v })} />}
        />
        <Row
          attr="ladder-reserve"
          label="Keep in reserve"
          desc="No new helper or lane starts on an account once a usage window has less than this left."
          k={`${LADDER} reserve usage limit`}
          control={<Select<string> label="Keep in reserve" value={String(prefs.reserve)} options={RESERVES.map((n) => ({ value: String(n), label: `${n}%` }))} width={110} onChange={(v) => setLadderPrefs({ reserve: Number(v) })} />}
        />
        <Row
          attr="ladder-bypass"
          label="Helpers may use Bypass"
          desc="Only for a chat already in Bypass. Off: its helpers run in Accept edits. Helpers never get wider permissions than their chat."
          k={`${LADDER} bypass permissions helpers`}
          control={<Switch label="Helpers may use Bypass" on={prefs.bypassHelpers} onChange={(v) => setLadderPrefs({ bypassHelpers: v })} />}
        />
        <div className="py-3.5" data-setting="ladder-note">
          <Note>Sent at launch as the CLI’s own per-chat instructions: about 1,050 tokens in a Claude Code chat with every lane on (measured with its context report; fewer with fewer lanes); the full playbook (about 3,500 tokens) loads only when the lead asks for it. Nothing in ~/.claude, ~/.codex or your project is changed. Chats you run in your own terminal are not changed.</Note>
        </div>
      </Group>
    </div>
  );
}
