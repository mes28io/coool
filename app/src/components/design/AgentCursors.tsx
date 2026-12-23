// Agents over the canvas (APP_SPEC "Agents at work on the canvas"): each one's cursor stays for its whole turn and says
// what it does; it glides to where it works, layer by layer when a step lands, with its outline in its colour and a
// speech bubble (`design_point`); layers an agent just created get a brief tinted highlight; a step still being written
// shows as a sketch. DOM over the canvas, positioned from the camera store without re-rendering. `wirePresence` feeds
// the store from `design-presence` events and from the agent steps the design store already records (`touches`).

import { AnimatePresence, motion } from "motion/react";
import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../../lib/backend";
import type { DesignAgent } from "../../lib/design/agents";
import { planReveal, startAnims } from "../../lib/design/animIn";
import { agentWho, whoOf } from "../../lib/design/liveAgents";
import { reducedMotion } from "../../lib/motion";
import { pageOf as docPageOf } from "../../lib/design/doc";
import { ARRIVE_MS, boxCentre, colourOf, createdIds, cursorKey, cursorPage, forChat, GLIDE_MS, idleAlpha, nodeBoxes, outermostIds, pruneAgents, putArrival, putCursor, restCursors, RISE_MS, sayVisible, useAgents, type Cursor, type Who } from "../../lib/design/presence";
import { LAND_MS, useSketches, wasSketched, wireSketches, type Draft } from "../../lib/design/sketches";
import { findDoc, useDesign } from "../../lib/design/store";
import type { Doc } from "../../lib/design/types";
import { cx } from "../primitives";
import { camOf, PageBox, useCamPlace } from "./camPlace";

/** The cursors' ways through a step that is playing out: a newer step of the same agent takes over. */
const routes = new Map<string, ReturnType<typeof setTimeout>[]>();

/** Moves an agent's cursor now: whatever way through an earlier step it was still on ends. */
function moveTo(path: string, who: Who, at: Parameters<typeof putCursor>[2]) {
  const key = cursorKey(who.name, who.provider, who.chat, who.sub);
  routes.get(key)?.forEach(clearTimeout);
  routes.delete(key);
  putCursor(path, who, at);
}

let wired = false;
/** Listens for `design-presence` and for agent steps (once, at the app's start). */
export function wirePresence() {
  if (wired) return;
  wired = true;
  api().onDesignPresence((e) => {
    const path = findDoc(e.cwd, e.rel)?.path;
    if (!path) return;
    moveTo(path, whoOf(e.author.name, e.author.provider ?? null, e.chat, e.author.call), { x: e.x, y: e.y, ids: e.ids ?? [], say: e.say ?? undefined });
  });
  useDesign.subscribe((s, prev) => {
    for (const [path, list] of Object.entries(s.touches)) {
      const before = prev.touches[path];
      if (list === before) continue;
      const doc = s.docs[path]?.doc;
      if (!doc) continue;
      for (const t of list) {
        if (before?.includes(t) || !t.ids.length) continue;
        const who = whoOf(t.author, t.provider, t.chat, t.call);
        const ids = outermostIds(doc, t.ids).slice(0, 40);
        const c = boxCentre(nodeBoxes(doc, t.ids));
        if (!c) continue;
        // The step plays out layer by layer (drawn by the canvas), quickly when the person already saw it sketched, and
        // the cursor goes along; at the end it rests on the whole of it.
        const now = performance.now();
        const { anims, stops } = planReveal(prev.docs[path]?.doc, doc, t.ids, now, reducedMotion(), wasSketched(t.call));
        startAnims(path, anims);
        const key = cursorKey(who.name, who.provider, who.chat, who.sub);
        routes.get(key)?.forEach(clearTimeout);
        const way = stops.slice(0, -1).flatMap((stop) => {
          const at = boxCentre(nodeBoxes(doc, [stop.id]));
          return at ? [setTimeout(() => putCursor(path, who, { ...at, ids: [stop.id] }), Math.max(0, stop.at - now))] : [];
        });
        const last = stops.length ? stops[stops.length - 1].at - now : 0;
        if (way.length) way.push(setTimeout(() => { routes.delete(key); putCursor(path, who, { ...c, ids }); }, last));
        else putCursor(path, who, { ...c, ids });
        routes.set(key, way);
        const made = outermostIds(doc, createdIds(prev.docs[path]?.doc, doc, t.ids)).slice(0, 40);
        if (made.length) putArrival(path, { chat: t.chat ?? null, ids: made, tint: colourOf(who), at: t.at });
      }
    }
  });
  // After the subscription above, so a landing step still knows it was sketched.
  wireSketches();
}

const AGENT_VARS = ["--design-agent-claude", "--design-agent-codex", "--design-agent-opencode", "--design-agent-4", "--design-agent-5", "--design-agent-6"];
export const agentCol = (tint: number) => `var(${AGENT_VARS[tint % AGENT_VARS.length]})`;
const col = agentCol;

/** `path`: the document (or, before the first one exists, a name for the sketch); `home`: where an agent that hasn't
 *  touched anything yet waits, page coordinates. */
export function AgentCursors({ path, doc, camKey, page, family, agents, home }: { path: string; doc: Doc | null; camKey: string; page: string; family: number[]; agents: DesignAgent[]; home: (i: number) => { x: number; y: number } }) {
  const cursors = useAgents((s) => s.cursors[path]);
  const arrivals = useAgents((s) => s.arrivals[path]);
  const [now, setNow] = useState(() => Date.now());
  const by = new Map(agents.map((a) => [a.key, a]));
  const working = useRef(new Set<string>());
  // Those that just stopped rest where they are for a while, however long they had been thinking.
  useEffect(() => {
    const keys = new Set(agents.map((a) => a.key));
    const done = [...working.current].filter((k) => !keys.has(k));
    working.current = keys;
    if (done.length) restCursors(path, done);
  }, [agents, path]);
  const live = !!cursors || !!arrivals;
  useEffect(() => {
    if (!live) return;
    const t = setInterval(() => {
      pruneAgents(Date.now(), working.current);
      setNow(Date.now());
    }, 120);
    return () => clearInterval(t);
  }, [live]);
  // An agent at work is always somewhere on the canvas; one that looks at a layer goes there.
  useEffect(() => {
    const mine = useAgents.getState().cursors[path] ?? {};
    agents.forEach((a, i) => {
      const who = { name: a.name, provider: a.provider, chat: a.chat, sub: a.sub };
      const c = a.node && doc?.nodes[a.node] ? boxCentre(nodeBoxes(doc, [a.node])) : null;
      if (c && a.node && mine[a.key]?.ids[0] !== a.node) moveTo(path, who, { ...c, ids: [a.node] });
      else if (!mine[a.key]) putCursor(path, who, { ...home(i), ids: [] });
    });
  }, [agents, path]); // eslint-disable-line react-hooks/exhaustive-deps
  const nodes = doc?.nodes ?? {};
  const onPage = (c: Cursor) => !doc || (cursorPage(doc, c) ?? page) === page;
  const list = Object.values(cursors ?? {}).filter((c) => forChat(c.chat, family) && onPage(c));
  return (
    <>
      {list.map((c) => {
        const agent = by.get(c.key);
        const a = agent ? 1 : idleAlpha(c.at, now);
        const ids = c.ids.filter((i) => nodes[i]);
        return (
          <div key={c.key} style={{ opacity: a, transition: "opacity 300ms ease-out" }} className="absolute inset-0" data-agent-presence={agent?.name ?? c.name}>
            {doc &&
              nodeBoxes(doc, ids).map((b, i) => (
                <PageBox key={ids[i]} camKey={camKey} box={b} className="rounded-[3px]" style={{ outline: `1.5px solid ${col(c.tint)}`, outlineOffset: 0, boxShadow: `0 0 0 3px color-mix(in oklab, ${col(c.tint)} 14%, transparent)` }} data-agent-outline={ids[i]} />
              ))}
            <CursorView cursor={c} name={agent?.name ?? c.name} step={agent?.step ?? null} waits={!!agent?.needs} camKey={camKey} say={sayVisible(c, now)} />
          </div>
        );
      })}
      {doc && (arrivals ?? []).filter((ar) => forChat(ar.chat, family)).flatMap((ar) => ar.ids.map((id) => ({ ar, id }))).filter(({ id }) => nodes[id] && docPageOf(doc, id) === page).map(({ ar, id }) => {
        const b = nodeBoxes(doc, [id])[0];
        return (
          <PageBox key={`${ar.at}-${id}`} camKey={camKey} box={b} data-agent-arrival={id}>
            <motion.div
              initial={{ opacity: 0, y: 4 }}
              animate={{ opacity: [0, 1, 0], y: [4, 0, 0] }}
              transition={{ duration: ARRIVE_MS / 1000, times: [0, RISE_MS / ARRIVE_MS, 1], ease: "easeOut" }}
              className="size-full rounded-[4px]"
              style={{ outline: `2px solid ${col(ar.tint)}`, outlineOffset: 1, background: `color-mix(in oklab, ${col(ar.tint)} 8%, transparent)` }}
            />
          </PageBox>
        );
      })}
    </>
  );
}

/** The sketches of steps still being written, for the file on screen (null: the project has none yet, any). */
export function useSketchesOf(cwd: string, rel: string | null, family: number[]): Draft[] {
  const drafts = useSketches((s) => s.drafts);
  return useMemo(() => Object.values(drafts).filter((d) => d.cwd === cwd && (rel === null || d.file === rel) && family.includes(d.chat) && d.boxes.length > 0), [drafts, cwd, rel, family]);
}

/** The layers of a step its agent is still writing: tinted outlines, words as bars, each fading in as it is written. */
export function Sketches({ sketches, camKey, path, page }: { sketches: Draft[]; camKey: string; path: string; page: string | null }) {
  // The cursor draws along: at the corner of the newest layer.
  useEffect(() => {
    for (const d of sketches) {
      const b = d.boxes[d.boxes.length - 1];
      if (!d.landed && b) moveTo(path, agentWho(d.name, d.provider, d.chat, d.sub), { x: b.x + b.w, y: b.y + b.h, ids: [], page: page === null ? null : d.page });
    }
  }, [sketches, path, page === null]); // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <>
      {sketches
        .filter((d) => page === null || d.page === page)
        .map((d) => {
          const tint = col(colourOf(agentWho(d.name, d.provider, d.chat, d.sub)));
          const inside = new Set(d.boxes.map((b) => b.id));
          return (
            <div key={d.id} className="absolute inset-0" style={{ opacity: d.landed ? 0 : 1, transition: `opacity ${LAND_MS}ms ease-out` }} data-design-sketch={d.id} data-landed={d.landed ? "" : undefined}>
              {d.boxes.map((b) => {
                const top = !inside.has(b.parent);
                return (
                  <PageBox key={b.id} camKey={camKey} box={b} data-design-sketch-layer={b.id}>
                    <motion.div
                      initial={{ opacity: 0, scale: 0.985 }}
                      animate={{ opacity: 1, scale: 1 }}
                      transition={{ duration: 0.22, ease: [0.22, 0.8, 0.3, 1] }}
                      className="relative size-full"
                      style={
                        b.type === "text"
                          ? { borderRadius: 4, background: `color-mix(in oklab, ${tint} 26%, transparent)` }
                          : { borderRadius: Math.min(b.radius, 28), boxShadow: `inset 0 0 0 1px color-mix(in oklab, ${tint} ${top ? 75 : 45}%, transparent)`, background: `color-mix(in oklab, ${tint} ${b.new ? 5 : 0}%, transparent)` }
                      }
                    >
                      {top && b.name && (
                        <span className="absolute bottom-full left-0 mb-1 max-w-full truncate whitespace-nowrap text-[11px] font-medium" style={{ color: tint }}>
                          {b.name}
                        </span>
                      )}
                    </motion.div>
                  </PageBox>
                );
              })}
            </div>
          );
        })}
    </>
  );
}

/** The arrow: its tip is the origin. Coool's own shape: a soft-cornered pointer with a short tail. */
function Arrow({ tint }: { tint: number }) {
  return (
    <svg width="20" height="24" viewBox="0 0 20 24" className="absolute left-0 top-0 overflow-visible" style={{ transform: "translate(-3px, -2px)", filter: "drop-shadow(0 1px 2px rgb(0 0 0 / 0.35))" }} aria-hidden>
      <path d="M3.5 2.6c0-.7.8-1.1 1.4-.6l10.2 8.3c.7.6.3 1.7-.6 1.7H10l2.7 5.5c.2.5 0 1-.5 1.2l-1.3.6c-.5.2-1 0-1.2-.5L7.1 13.2l-2.6 2.9c-.6.6-1.6.2-1.6-.7z" fill={col(tint)} stroke="#fff" strokeWidth="1.5" strokeLinejoin="round" />
    </svg>
  );
}

function CursorView({ cursor: c, name, step, waits, camKey, say }: { cursor: Cursor; name: string; step: string | null; waits: boolean; camKey: string; say: boolean }) {
  // The displayed page position glides from where it was to the new target over GLIDE_MS.
  const anim = useRef({ fx: c.x, fy: c.y, tx: c.x, ty: c.y, t0: 0 });
  const raf = useRef(0);
  const at = (now: number) => {
    const a = anim.current;
    const t = a.t0 ? Math.min(1, (now - a.t0) / GLIDE_MS) : 1;
    const e = 1 - (1 - t) ** 3;
    return { x: a.fx + (a.tx - a.fx) * e, y: a.fy + (a.ty - a.fy) * e, done: t >= 1 };
  };
  const place = (cam: { x: number; y: number; zoom: number }, el: HTMLDivElement) => {
    const p = at(performance.now());
    const sx = (p.x - cam.x) * cam.zoom;
    el.style.transform = `translate3d(${sx}px, ${(p.y - cam.y) * cam.zoom}px, 0)`;
    // Its words stay on the canvas: on the pointer's left near the right edge.
    const room = el.offsetParent?.clientWidth ?? 0;
    el.toggleAttribute("data-flip", room > 0 && sx + 24 + (label.current?.offsetWidth ?? 0) > room);
    return !p.done;
  };
  const label = useRef<HTMLDivElement>(null);
  const ref = useCamPlace<HTMLDivElement>(camKey, (cam, el) => void place(cam, el));
  const placeNow = () => (ref.current ? place(camOf(camKey), ref.current) : false);
  useEffect(() => {
    const a = anim.current;
    if (a.tx === c.x && a.ty === c.y) return;
    const cur = at(performance.now());
    a.fx = cur.x;
    a.fy = cur.y;
    a.tx = c.x;
    a.ty = c.y;
    a.t0 = performance.now();
    cancelAnimationFrame(raf.current);
    const loop = () => {
      if (placeNow()) raf.current = requestAnimationFrame(loop);
    };
    loop();
    return () => cancelAnimationFrame(raf.current);
  }, [c.x, c.y]); // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <div ref={ref} className="group pointer-events-none absolute left-0 top-0" style={{ willChange: "transform" }} data-agent-cursor={name} data-agent-tint={c.tint}>
      <div className={cx(step && !waits && "design-agent-hover")}>
        <Arrow tint={c.tint} />
      </div>
      <div ref={label} className="absolute left-[11px] top-[17px] flex h-[20px] group-data-[flip]:left-auto group-data-[flip]:right-[2px] items-center whitespace-nowrap rounded-full px-2 text-[11px] font-semibold leading-none text-white shadow-[0_1px_3px_rgb(0_0_0/0.3)]" style={{ background: col(c.tint) }}>
        {name}
        {step && (
          <span className={cx("ml-1.5 max-w-[230px] truncate font-normal leading-[14px] text-white/90", !waits && "breathe")} data-agent-step>
            {step}
          </span>
        )}
      </div>
      <AnimatePresence>
        {say && c.say && (
          <motion.div
            key={c.sayAt}
            initial={{ opacity: 0, y: 4, scale: 0.97 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={{ opacity: 0, y: 2, transition: { duration: 0.14 } }}
            transition={{ type: "spring", stiffness: 520, damping: 38 }}
            style={{ transformOrigin: "top left", borderColor: `color-mix(in oklab, ${col(c.tint)} 45%, transparent)` }}
            className="absolute left-[11px] top-[42px] w-max group-data-[flip]:left-auto group-data-[flip]:right-[2px] max-w-[220px] rounded-[12px] rounded-tl-[4px] border bg-raised px-2.5 py-1.5 text-[12px] leading-snug text-fg shadow-[0_1px_2px_rgb(0_0_0/0.12),0_2px_6px_-2px_rgb(0_0_0/0.14)]"
            data-agent-say={name}
          >
            {c.say}
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}
