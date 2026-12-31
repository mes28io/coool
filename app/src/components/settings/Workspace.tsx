// Settings > Git & worktrees and Settings > Connections: both about one project at a time (the picker on top).

import { useEffect, useMemo, useState, useSyncExternalStore } from "react";
import { api } from "../../lib/backend";
import { onContext } from "../../lib/contextMenu";
import { configFileMenu } from "../../lib/menus/misc";
import { folderName, homeShort, projectOf } from "../../lib/format";
import type { McpServer, ProviderConn, Worktree, Worktrees } from "../../lib/settingsTypes";
import type { Provider } from "../../lib/types";
import { useStore } from "../../store";
import { IExternal, IRefresh } from "../icons";
import { Button, IconButton, ProviderMark } from "../primitives";
import { approveRowText, fileState, lastRun, runLine, type ProjectFileStatus, type ProjectRun } from "../../lib/projectFileRules";
import { ConfirmButton, ErrorLine, errText, fmtBytes, Group, Mono, Note, Row, Select, Tag, useLoad, useSearching, type Option } from "./ui";

// ---------- the project ----------

let picked: string | null = null;
const subs = new Set<() => void>();
const pick = (p: string) => {
  picked = p;
  subs.forEach((f) => f());
};

/** The projects coool knows (most recent first) and the one these sections look at. */
function useProject(): [string | null, string[]] {
  const sessions = useStore((s) => s.sessions);
  const projects = useMemo(() => {
    const seen: string[] = [];
    for (const s of [...sessions].sort((a, b) => (b.updated ?? 0) - (a.updated ?? 0))) {
      const p = projectOf(s);
      if (p && !seen.includes(p)) seen.push(p);
    }
    return seen;
  }, [sessions]);
  const cur = useSyncExternalStore(
    (f) => (subs.add(f), () => subs.delete(f)),
    () => picked,
  );
  const project = cur && projects.includes(cur) ? cur : (projects[0] ?? null);
  // Keep to the first project shown: the list reorders as sessions update.
  useEffect(() => {
    if (!picked && project) picked = project;
  }, [project]);
  return [project, projects];
}

function ProjectPicker({ project, projects, what }: { project: string | null; projects: string[]; what: string }) {
  if (useSearching()) return null;
  const opts: Option<string>[] = projects.map((p) => ({ value: p, label: folderName(p), hint: homeShort(p) }));
  return (
    <div className="mb-5 flex items-center gap-3">
      <p className="min-w-0 flex-1 text-small text-faint">{what}</p>
      {project && <Select label="Project" value={project} options={opts} width={300} onChange={pick} />}
    </div>
  );
}

// ---------- Git & worktrees ----------

/** "Open log" for a setup or cleanup run. */
function LogLink({ path }: { path: string | null }) {
  if (!path) return null;
  return (
    <button type="button" className="text-accent-text hover:underline" onClick={() => void api().openPath(path)}>
      Open log
    </button>
  );
}

/** A run's line under a worktree row, with its log. */
function RunLine({ kind, r }: { kind: ProjectRun["kind"]; r: { state: ProjectRun["state"]; summary: string; freed: number | null; log: string | null } }) {
  const tone = r.state === "failed" || r.state === "refused" ? "text-err-text" : r.state === "skipped" ? "text-busy-text" : "text-faint";
  return (
    <span className={`block ${tone}`} data-run={kind}>
      {runLine(kind, r, fmtBytes)}
      {r.log && (
        <>
          {" · "}
          <LogLink path={r.log} />
        </>
      )}
    </span>
  );
}

/** The project file: where it is, its exact lists, and Approve / Revoke. */
function ProjectFile({ project, pf, set }: { project: string; pf: ProjectFileStatus | undefined; set: (v: ProjectFileStatus) => void }) {
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const state = fileState(pf);
  const act = (f: () => Promise<ProjectFileStatus>) => {
    setBusy(true);
    setErr(null);
    void f()
      .then(set)
      .catch((e) => setErr(errText(e)))
      .finally(() => setBusy(false));
  };
  const tag = { none: <Tag tone="off">none</Tag>, empty: <Tag tone="off">empty</Tag>, refused: <Tag tone="err">refused</Tag>, waiting: <Tag tone="warn">not approved</Tag>, approved: <Tag tone="ok">approved</Tag> }[state];
  const lists = pf?.lists;
  // The lists live inside the same row as Approve, so a search can never show the button without every command it
  // approves; the row matches any word of any command.
  const block = (title: string, attr: string, items: string[] | undefined, what: string) =>
    items && items.length > 0 ? (
      <div data-attr={attr} className="flex flex-col gap-1">
        <div className="text-small text-fg">
          {title} <span className="text-dim">· {what}</span>
        </div>
        {items.map((c, i) => (
          <Mono key={i} className="whitespace-pre-wrap rounded-[6px] border border-line bg-bg px-2 py-1 text-fg/90">
            {c}
          </Mono>
        ))}
      </div>
    ) : null;
  const lastSetup = pf?.runs.filter((r) => r.kind === "setup").sort((a, b) => b.at - a.at)[0];
  return (
    <Group
      attr="project-file"
      label="Project file"
      footer={
        state === "none"
          ? undefined
          : "These commands run walled off from your files and logins: they can only change the worktree and the package caches, and use the network. They can't read your ~/.npmrc, so a private registry needs its token passed another way (for example a project .npmrc listed under copy). coool asks again when the lists change or the folder holds another repository. Agents can't approve. At most 15 min per setup command, 40 min per check and 5 min per cleanup command."
      }
    >
      <Row
        attr="project-file-state"
        label={
          <span className="flex items-center gap-2">
            <span className="font-mono text-mono-base">coool.json</span>
            {pf && tag}
          </span>
        }
        k={approveRowText(lists)}
        desc={
          !pf ? (
            "…"
          ) : state === "none" ? (
            pf.root ? (
              <>
                None at <Mono>{homeShort(pf.path ?? project)}</Mono>. Add one to prepare new worktrees (setup, copy) and clean old ones.
              </>
            ) : (
              "Only for git repositories."
            )
          ) : (
            <Mono className="text-dim">{homeShort(pf.path ?? "")}</Mono>
          )
        }
        control={
          state === "waiting" ? (
            <Button variant="outline" className="h-[30px] px-2.5 text-small" disabled={busy} data-attr="project-file-approve" onClick={() => pf?.key && act(() => api().projectFileApprove(project, pf.key!))}>
              Approve
            </Button>
          ) : state === "approved" ? (
            <Button variant="ghost" className="h-[30px] px-2.5 text-small" disabled={busy} data-attr="project-file-revoke" onClick={() => act(() => api().projectFileRevoke(project))}>
              Revoke
            </Button>
          ) : undefined
        }
      >
        {state === "refused" && <Note tone="err">coool won’t run this file: {pf?.error}</Note>}
        {state === "waiting" && <Note tone="warn">Once you approve, coool runs these by itself in the worktrees it makes, tests and cleans, walled off from your files and logins.</Note>}
        {block("Setup", "project-file-setup", lists?.setup, "runs in each new worktree coool makes, before the agent starts")}
        {block("Copy", "project-file-copy", lists?.copy, "copied from the main checkout into each new worktree")}
        {block("Checks", "project-file-checks", lists?.checks, `must pass before coool adds finished work to ${lists?.branch ?? "the main branch"}`)}
        {block("Cleanup", "project-file-cleanup", lists?.cleanup, "runs when coool removes a worktree, or on Clean")}
        <ErrorLine>{err}</ErrorLine>
      </Row>
      {lastSetup && <Row attr="project-file-last" label="Last setup" k="setup log" desc={<RunLine kind="setup" r={lastSetup} />} dense />}
    </Group>
  );
}

function WtRow({ w, project, onDone, runs, canClean, onCleaned }: { w: Worktree; project: string; onDone: (v: Worktrees) => void; runs: ProjectRun[]; canClean: boolean; onCleaned: () => void }) {
  const [err, setErr] = useState<string | null>(null);
  const [cleaned, setCleaned] = useState<ProjectRun | null>(null);
  const setup = lastRun(runs, w.path, "setup");
  const clean = cleaned ?? lastRun(runs, w.path, "cleanup");
  const tags = (
    <span className="flex flex-wrap items-center gap-1">
      {w.main && <Tag>main</Tag>}
      {w.agent && <Tag>agent</Tag>}
      {!w.main && (w.merged ? <Tag tone="ok">merged</Tag> : <Tag tone="warn">not merged</Tag>)}
      {w.dirty && <Tag tone="warn">uncommitted</Tag>}
      {w.locked && <Tag>locked</Tag>}
    </span>
  );
  return (
    <Row
      attr={`worktree-${folderName(w.path)}`}
      label={
        <span className="flex flex-wrap items-center gap-2">
          <span className="font-mono text-mono-base">{w.branch ?? `detached ${w.head}`}</span>
          {tags}
        </span>
      }
      k={`${w.branch ?? ""} ${w.path} worktree branch`}
      desc={
        <>
          <Mono className="text-dim">{homeShort(w.path)}</Mono>
          <span className="block text-faint">
            {fmtBytes(w.bytes)} · {w.head}
            {!w.removable && !w.main && w.why_not ? ` · ${w.why_not}` : ""}
          </span>
          {setup && <RunLine kind="setup" r={setup} />}
          {clean && <RunLine kind="cleanup" r={clean} />}
        </>
      }
      control={
        canClean || w.removable ? (
          <>
            {canClean && (
              <ConfirmButton
                label="Clean"
                confirm="Run cleanup"
                attr={`wt-clean-${folderName(w.path)}`}
                onConfirm={() =>
                  api()
                    .worktreeClean(project, w.path)
                    .then((o) => {
                      setCleaned({ kind: "cleanup", project, worktree: w.path, state: o.state, summary: o.summary, log: o.log, freed: o.freed, at: Date.now() });
                      onCleaned();
                    })
                    .catch((e) => setErr(errText(e)))
                }
              />
            )}
            {w.removable && (
              <ConfirmButton
                label="Remove…"
                confirm="Remove worktree"
                attr={`wt-remove-${folderName(w.path)}`}
                onConfirm={() =>
                  api()
                    .worktreeRemove(project, w.path)
                    .then(onDone)
                    .catch((e) => setErr(errText(e)))
                }
              />
            )}
          </>
        ) : undefined
      }
    >
      <ErrorLine>{err}</ErrorLine>
    </Row>
  );
}

export function Git() {
  const [project, projects] = useProject();
  const { data, err, loading, reload, set } = useLoad<Worktrees>(project ? `wt:${project}` : null, () => api().worktreesList(project!));
  const agents = (data?.list ?? []).filter((w) => !w.main);
  const removable = agents.filter((w) => w.removable);
  const pf = useLoad<ProjectFileStatus>(project ? `pf:${project}` : null, () => api().projectFileStatus(project!));
  // coool.json is a file on disk: read it again when this page is opened over a kept answer and whenever the window is focused
  // again (the person edits it in an editor, then comes back), so the approval shown is never an old one.
  const reloadFile = pf.reload;
  const kept = pf.data !== undefined;
  useEffect(() => {
    if (!project) return;
    if (kept) reloadFile();
    const again = () => document.visibilityState !== "hidden" && reloadFile();
    window.addEventListener("focus", again);
    document.addEventListener("visibilitychange", again);
    return () => {
      window.removeEventListener("focus", again);
      document.removeEventListener("visibilitychange", again);
    };
    // `kept` is read once, on opening or when the project changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [project, reloadFile]);
  const canClean = fileState(pf.data) === "approved" && (pf.data?.lists?.cleanup.length ?? 0) > 0;
  return (
    <>
      <ProjectPicker project={project} projects={projects} what="Worktrees agents made in a project, how much disk each takes, and which are safe to remove." />
      {!project ? (
        <Note>No project yet. Start a session in a folder and it shows here.</Note>
      ) : (
        <>
          <Group label="Repository">
            <Row attr="git-version" label="Git" k="git version installed" desc={data ? (data.git ?? "Not installed") : "…"} />
            <Row attr="git-root" label="Main worktree" k="repository root" desc={data?.root ? <Mono>{homeShort(data.root)}</Mono> : data?.error ? data.error : "…"} />
            <Row attr="git-main" label="Compared against" k="main branch merged" desc={data ? (data.main_branch ? `${data.main_branch}: a worktree is merged when its last commit is in it.` : "No main branch found.") : "…"} />
          </Group>
          <ProjectFile project={project} pf={pf.data} set={pf.set} />
          <Group
            label={
              <span className="flex w-full items-center">
                <span className="flex-1">Worktrees {data ? `· ${agents.length}` : ""}</span>
                <IconButton
                  title="Check again"
                  onClick={() => {
                    reload();
                    pf.reload();
                  }}
                  disabled={loading} className="-my-1 size-6 normal-case">
                  <IRefresh size={12} className={loading ? "animate-spin" : undefined} />
                </IconButton>
              </span>
            }
            footer={
              data && agents.length
                ? `${removable.length} of ${agents.length} can be removed. Remove only offers merged agent worktrees with nothing uncommitted, then deletes their branch with git branch -d; git refuses anything that would lose work.${canClean ? " Clean runs coool.json's cleanup in the worktree and keeps it." : ""}`
                : undefined
            }
          >
            {data ? agents.map((w) => <WtRow key={w.path} w={w} project={project} onDone={set} runs={pf.data?.runs ?? []} canClean={canClean} onCleaned={reload} />) : null}
            {data && agents.length === 0 && <Row attr="wt-none" label="No other worktrees" desc="Agents that work in their own worktree show up here." k="worktree" />}
            {!data && <Row label="Worktrees" desc={err ?? "Reading git…"} k="worktree" />}
          </Group>
        </>
      )}
    </>
  );
}

// ---------- Connections ----------

function OpenFile({ path, project }: { path: string; project: string | null }) {
  const [err, setErr] = useState<string | null>(null);
  const open = () =>
    void api()
      .openConfigFile(path, project)
      .catch((e) => setErr(errText(e)));
  return (
    <span className="flex items-center gap-1" onContextMenu={onContext(() => configFileMenu(path, { open, reveal: (p) => void api().attachReveal(p).catch((e) => setErr(errText(e))) }))} title={err ?? undefined}>
      <IconButton
        title="Open file"
        onClick={open}
      >
        <IExternal size={14} />
      </IconButton>
    </span>
  );
}

function serverDesc(m: McpServer) {
  return (
    <>
      <Mono className="text-dim">{m.command ?? m.url ?? ""}</Mono>
      {(m.env_keys.length > 0 || m.header_keys.length > 0) && (
        <span className="mt-0.5 block text-faint">
          {m.env_keys.length > 0 && <>env {m.env_keys.join(", ")}</>}
          {m.env_keys.length > 0 && m.header_keys.length > 0 && " · "}
          {m.header_keys.length > 0 && <>headers {m.header_keys.join(", ")}</>} · values hidden
        </span>
      )}
    </>
  );
}

function ProviderConnections({ provider, c, project }: { provider: Provider; c: ProviderConn; project: string | null }) {
  const name = provider === "claude" ? "Claude Code" : "Codex";
  const mark = <ProviderMark provider={provider} size={12} />;
  return (
    <>
      <Group
        attr={`mcp-${provider}`}
        label={
          <>
            {mark} {name} · MCP servers
          </>
        }
      >
        {c.mcp.map((m) => (
          <Row
            key={`${m.scope}:${m.name}`}
            attr={`mcp-${provider}-${m.name}`}
            label={
              <span className="flex flex-wrap items-center gap-2">
                {m.name}
                <Tag>{m.scope}</Tag>
                <Tag>{m.transport}</Tag>
                {m.disabled && <Tag tone="off">disabled</Tag>}
              </span>
            }
            k={`${m.name} ${m.scope} ${m.transport} ${m.command ?? ""} ${m.url ?? ""} mcp server`}
            desc={serverDesc(m)}
            control={<OpenFile path={m.file} project={project} />}
          />
        ))}
        {c.mcp.length === 0 && <Row attr={`mcp-${provider}-none`} label="No MCP servers" desc={provider === "claude" ? "Add one with claude mcp add." : "Add one under [mcp_servers] in ~/.codex/config.toml."} k="mcp" />}
      </Group>
      <Group
        attr={`hooks-${provider}`}
        label={
          <>
            {mark} {name} · {provider === "claude" ? "Hooks" : "Notify command"}
          </>
        }
      >
        {c.hooks.map((h, i) => (
          <Row
            key={i}
            attr={`hook-${provider}-${i}`}
            label={
              <span className="flex flex-wrap items-center gap-2">
                {h.event}
                {h.matcher && <Tag>{h.matcher}</Tag>}
              </span>
            }
            k={`${h.event} ${h.matcher ?? ""} ${h.command} hook`}
            desc={<Mono className="text-dim">{h.command}</Mono>}
            control={<OpenFile path={h.file} project={project} />}
          />
        ))}
        {c.hooks.length === 0 && <Row attr={`hooks-${provider}-none`} label={provider === "claude" ? "No hooks" : "No notify command"} desc={provider === "claude" ? "Shell commands Claude Code runs on events like PreToolUse." : "The program Codex runs when a turn ends."} k="hooks" />}
      </Group>
      {provider === "claude" && (
        <Group
          attr="plugins-claude"
          label={
            <>
              {mark} {name} · Plugins
            </>
          }
        >
          {c.plugins.map((p) => (
            <Row
              key={p.name + (p.source ?? "")}
              attr={`plugin-${p.name}`}
              label={
                <span className="flex flex-wrap items-center gap-2">
                  {p.name}
                  {p.enabled ? <Tag tone="ok">on</Tag> : <Tag tone="off">off</Tag>}
                </span>
              }
              k={`${p.name} ${p.source ?? ""} plugin`}
              desc={[p.source && `from ${p.source}`, p.version && `version ${p.version}`].filter(Boolean).join(" · ") || undefined}
              control={<OpenFile path={p.file} project={project} />}
            />
          ))}
          {c.plugins.length === 0 && <Row attr="plugins-none" label="No plugins" desc="Install some with /plugin in Claude Code." k="plugins" />}
        </Group>
      )}
      <Group
        attr={`files-${provider}`}
        label={
          <>
            {mark} {name} · Files read
          </>
        }
      >
        {c.files.map((f) => (
          <Row key={f.path} attr={`file-${f.path}`} label={f.label} k={`${f.path} config file`} desc={<Mono className={f.exists ? "text-dim" : "text-faint"}>{homeShort(f.path)}{f.exists ? "" : " (none)"}</Mono>} control={f.exists ? <OpenFile path={f.path} project={project} /> : undefined} />
        ))}
        {c.errors.map((e) => (
          <Row key={e} attr={`conn-error-${provider}`} label="Couldn’t read" desc={<span className="text-err-text">{e}</span>} k="error" />
        ))}
      </Group>
    </>
  );
}

export function Connections() {
  const [project, projects] = useProject();
  const { data, err } = useLoad(`conn:${project ?? ""}`, () => api().connections(project));
  return (
    <>
      <ProjectPicker project={project} projects={projects} what="What your Claude Code and Codex are set up with, read from their own config files. coool never changes them; values of env vars, headers and tokens are hidden." />
      {data ? (
        <>
          <ProviderConnections provider="claude" c={data.claude} project={project} />
          <ProviderConnections provider="codex" c={data.codex} project={project} />
        </>
      ) : (
        <div className="px-1 text-small text-faint">{err ?? "Reading…"}</div>
      )}
    </>
  );
}
