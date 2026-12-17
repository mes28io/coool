// Agent presence over the canvas (APP_SPEC "Presence and comments"): each acting agent's cursor glides to where it
// works, with a name pill and a speech bubble; its selection outline is drawn in its tint around the nodes it points
// at; nodes an agent just created get a brief tinted highlight. DOM over the canvas, positioned from the camera store
// without re-rendering. `wirePresence` feeds the store from `design-presence` events and from the agent steps the
// design store already records (`touches`).

import { AnimatePresence, motion } from "motion/react";
import { useEffect, useRef, useState } from "react";
import { api } from "../../lib/backend";
import { planAnims, startAnims } from "../../lib/design/animIn";
import { reducedMotion } from "../../lib/motion";
import { pageOf as docPageOf } from "../../lib/design/doc";
import { ARRIVE_MS, boxCentre, createdIds, forChat, GLIDE_MS, idleAlpha, nodeBoxes, outermostIds, pruneAgents, putArrival, putCursor, RISE_MS, sayVisible, tintFor, useAgents, type Cursor } from "../../lib/design/presence";
import { findDoc, useDesign, type DocEntry } from "../../lib/design/store";
import { camOf, PageBox, useCamPlace } from "./camPlace";

let wired = false;
/** Listens for `design-presence` and for agent steps (once, from DesignMode). */
export function wirePresence() {
  if (wired) return;
  wired = true;
  api().onDesignPresence((e) => {
    const path = findDoc(e.cwd, e.rel)?.path;
    if (!path) return;
    putCursor(path, { name: e.author.name, provider: e.author.provider ?? null, chat: typeof e.chat === "number" ? e.chat : null }, { x: e.x, y: e.y, ids: e.ids ?? [], say: e.say ?? undefined });
  });
  useDesign.subscribe((s, prev) => {
    for (const [path, list] of Object.entries(s.touches)) {
      const before = prev.touches[path];
      if (list === before) continue;
      const doc = s.docs[path]?.doc;
      if (!doc) continue;
      for (const t of list) {
        if (before?.includes(t) || !t.ids.length) continue;
        const ids = outermostIds(doc, t.ids).slice(0, 40);
        const c = boxCentre(nodeBoxes(doc, t.ids));
        if (!c) continue;
        putCursor(path, { name: t.author, provider: t.provider, chat: t.chat ?? null }, { ...c, ids });
        // What the step created or changed fades in; what it moved glides from its old box (drawn by the canvas).
        startAnims(path, planAnims(prev.docs[path]?.doc, doc, t.ids, performance.now(), reducedMotion()));
        const made = outermostIds(doc, createdIds(prev.docs[path]?.doc, doc, t.ids)).slice(0, 40);
        if (made.length) putArrival(path, { chat: t.chat ?? null, ids: made, tint: tintFor(t.provider, t.author), at: t.at });
      }
    }
  });
}

const AGENT_VARS = ["--design-agent-claude", "--design-agent-codex", "--design-agent-opencode"];
const col = (tint: number) => `var(${AGENT_VARS[tint % 3]})`;

export function AgentCursors({ entry, camKey, page, chat }: { entry: DocEntry; camKey: string; page: string; chat: number }) {
  const cursors = useAgents((s) => s.cursors[entry.path]);
  const arrivals = useAgents((s) => s.arrivals[entry.path]);
  const [now, setNow] = useState(() => Date.now());
  const live = !!cursors || !!arrivals;
  useEffect(() => {
    if (!live) return;
    const t = setInterval(() => {
      pruneAgents();
      setNow(Date.now());
    }, 120);
    return () => clearInterval(t);
  }, [live]);
  const doc = entry.doc;
  const onPage = (c: Cursor) => !c.ids.length || !doc.nodes[c.ids[0]] || docPageOf(doc, c.ids[0]) === page;
  const list = Object.values(cursors ?? {}).filter((c) => forChat(c.chat, chat) && onPage(c));
  return (
    <>
      {list.map((c) => {
        const a = idleAlpha(c.at, now);
        const ids = c.ids.filter((i) => doc.nodes[i]);
        return (
          <div key={c.key} style={{ opacity: a, transition: "opacity 300ms ease-out" }} className="absolute inset-0" data-agent-presence={c.name}>
            {nodeBoxes(doc, ids).map((b, i) => (
              <PageBox key={ids[i]} camKey={camKey} box={b} className="rounded-[3px]" style={{ outline: `1.5px solid ${col(c.tint)}`, outlineOffset: 0, boxShadow: `0 0 0 3px color-mix(in oklab, ${col(c.tint)} 14%, transparent)` }} data-agent-outline={ids[i]} />
            ))}
            <CursorView cursor={c} camKey={camKey} say={sayVisible(c, now)} />
          </div>
        );
      })}
      {(arrivals ?? []).filter((ar) => forChat(ar.chat, chat)).flatMap((ar) => ar.ids.map((id) => ({ ar, id }))).filter(({ id }) => doc.nodes[id] && docPageOf(doc, id) === page).map(({ ar, id }) => {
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

/** The arrow: its tip is the origin. Coool's own shape: a soft-cornered pointer with a short tail. */
function Arrow({ tint }: { tint: number }) {
  return (
    <svg width="20" height="24" viewBox="0 0 20 24" className="absolute left-0 top-0 overflow-visible" style={{ transform: "translate(-3px, -2px)", filter: "drop-shadow(0 1px 2px rgb(0 0 0 / 0.35))" }} aria-hidden>
      <path d="M3.5 2.6c0-.7.8-1.1 1.4-.6l10.2 8.3c.7.6.3 1.7-.6 1.7H10l2.7 5.5c.2.5 0 1-.5 1.2l-1.3.6c-.5.2-1 0-1.2-.5L7.1 13.2l-2.6 2.9c-.6.6-1.6.2-1.6-.7z" fill={col(tint)} stroke="#fff" strokeWidth="1.5" strokeLinejoin="round" />
    </svg>
  );
}

function CursorView({ cursor: c, camKey, say }: { cursor: Cursor; camKey: string; say: boolean }) {
  // The displayed page position glides from where it was to the new target over GLIDE_MS.
  const anim = useRef({ fx: c.x, fy: c.y, tx: c.x, ty: c.y, t0: 0 });
  const raf = useRef(0);
  const at = (now: number) => {
    const a = anim.current;
    const t = a.t0 ? Math.min(1, (now - a.t0) / GLIDE_MS) : 1;
    const e = 1 - (1 - t) ** 3;
    return { x: a.fx + (a.tx - a.fx) * e, y: a.fy + (a.ty - a.fy) * e, done: t >= 1 };
  };
  const ref = useCamPlace<HTMLDivElement>(camKey, (cam, el) => {
    const p = at(performance.now());
    el.style.transform = `translate3d(${(p.x - cam.x) * cam.zoom}px, ${(p.y - cam.y) * cam.zoom}px, 0)`;
  });
  const placeNow = () => {
    const el = ref.current;
    if (!el) return false;
    const cam = camOf(camKey);
    const p = at(performance.now());
    el.style.transform = `translate3d(${(p.x - cam.x) * cam.zoom}px, ${(p.y - cam.y) * cam.zoom}px, 0)`;
    return !p.done;
  };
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
    <div ref={ref} className="pointer-events-none absolute left-0 top-0" style={{ willChange: "transform" }} data-agent-cursor={c.name} data-agent-tint={c.tint}>
      <Arrow tint={c.tint} />
      <div className="absolute left-[11px] top-[17px] flex h-[20px] items-center whitespace-nowrap rounded-full px-2 text-[11px] font-semibold leading-none text-white shadow-[0_1px_3px_rgb(0_0_0/0.3)]" style={{ background: col(c.tint) }}>
        {c.name}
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
            className="absolute left-[11px] top-[42px] w-max max-w-[220px] rounded-[12px] rounded-tl-[4px] border bg-raised px-2.5 py-1.5 text-[12px] leading-snug text-fg shadow-[0_1px_2px_rgb(0_0_0/0.12),0_2px_6px_-2px_rgb(0_0_0/0.14)]"
            data-agent-say={c.name}
          >
            {c.say}
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}
