// Present (APP_SPEC "Tools on the canvas"): a full-window overlay that plays the page's flow. The current frame is
// drawn once with renderNodePng at device scale (cached per frame, document version and size) onto a canvas and fitted
// to the window; links are invisible buttons over it; transitions run on requestAnimationFrame with present.ts's
// maths. Escape closes, arrows step through the page's frames, Back follows the history.

import { motion } from "motion/react";
import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { ease, follow, linksAt, morphStage, sizeLabel, stageRect, startFrame, transitionFrames } from "../../lib/design/present";
import { byAreaDesc, frameOf, isDrag, stepFrame, topFrames } from "../../lib/design/protoRules";
import { assetsFor, renderNodePng } from "../../lib/design/render";
import type { DocEntry } from "../../lib/design/store";
import type { Link } from "../../lib/design/types";
import { overlayRef } from "../../lib/overlays";
import { IBack, IChevron, IClose } from "../icons";
import { cx } from "../primitives";

const PAD = 28;
const BAR = 72;

interface Anim {
  from: string;
  to: string;
  transition: Link["transition"];
  easing: Link["easing"];
  t0: number;
  dur: number;
  next: string[];
}

const reduced = () => typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
const pill = "rounded-full bg-[rgb(28_28_30/0.82)] text-[rgb(235_235_240)] shadow-[0_8px_28px_rgb(0_0_0/0.45),0_0_0_1px_rgb(255_255_255/0.07)] backdrop-blur-xl";
const barBtn = "inline-flex size-8 items-center justify-center rounded-full outline-none transition-[background-color,opacity] duration-150 hover:bg-[rgb(255_255_255/0.12)] focus-visible:ring-2 focus-visible:ring-[var(--status-running)] active:bg-[rgb(255_255_255/0.18)] disabled:opacity-35 disabled:hover:bg-transparent";

export function PresentView({ entry, cwd, page, selection, onClose }: { entry: DocEntry; cwd: string; page: string; selection: string[]; onClose: () => void }) {
  const doc = entry.doc;
  const pg = doc.pages.find((p) => p.id === page);
  const frames = topFrames(doc, pg);
  const [first] = useState(() => {
    const sel = selection[0] ? frameOf(doc, selection[0]) : null;
    return sel ?? (pg ? startFrame(doc, pg) : null);
  });
  const hist = useRef<string[]>(first ? [first] : []);
  const [, setH] = useState(0);
  const setHistory = (h: string[]) => {
    hist.current = h;
    S.current.armedAt = performance.now() + 380;
    setH((n) => n + 1);
  };
  const [size, setSize] = useState({ w: window.innerWidth, h: window.innerHeight });
  const [loaded, setLoaded] = useState(0);
  const [err, setErr] = useState<string | null>(null);
  const [flash, setFlash] = useState(0);
  const [note, setNote] = useState<string | null>(null);
  const [moving, setMoving] = useState(false);
  const [oneToOne, setOneToOne] = useState(false);
  const [scroll, setScroll] = useState({ x: 0, y: 0 });
  const canvas = useRef<HTMLCanvasElement>(null);
  const S = useRef({ imgs: new Map<string, { key: string; img: HTMLImageElement }>(), pending: new Map<string, Promise<HTMLImageElement>>(), anim: null as Anim | null, raf: 0, armedAt: 0 });
  const L = useRef({ doc, version: entry.version, size, cwd, oneToOne, scroll });
  L.current = { doc, version: entry.version, size, cwd, oneToOne, scroll };

  const cur = hist.current[hist.current.length - 1] ?? null;
  const curOk = cur && doc.nodes[cur]?.type === "frame" ? cur : (pg ? startFrame(doc, pg) : null);

  /** Where a frame sits in the window (css px): its own size, fitted (or 1:1 and scrolled). */
  const rectOf = (id: string) => {
    const { doc: d, size: z, oneToOne: one, scroll: sc } = L.current;
    const n = d.nodes[id];
    return stageRect(n?.w ?? 0, n?.h ?? 0, z, PAD, BAR, one, sc);
  };

  /** The picture of a frame at the current size, drawn once and cached. */
  const ensure = (id: string): Promise<HTMLImageElement> => {
    const { doc: d, version, cwd: dir } = L.current;
    const r = rectOf(id);
    const q = Math.max(0.25, Math.ceil(r.s * (window.devicePixelRatio || 1) * 4) / 4);
    const key = `${id}@${version}@${q}`;
    const have = S.current.imgs.get(id);
    if (have?.key === key) return Promise.resolve(have.img);
    const busy = S.current.pending.get(key);
    if (busy) return busy;
    const assets = assetsFor(dir);
    const p = renderNodePng(d, id, q, 4096, (src) => assets.load(src))
      .then(
        (b64) =>
          new Promise<HTMLImageElement>((res, rej) => {
            const im = new Image();
            im.onload = () => res(im);
            im.onerror = () => rej(new Error("The picture of this frame didn't decode."));
            im.src = `data:image/png;base64,${b64}`;
          }),
      )
      .then((img) => {
        S.current.imgs.set(id, { key, img });
        setLoaded((n) => n + 1);
        return img;
      })
      .finally(() => S.current.pending.delete(key));
    S.current.pending.set(key, p);
    return p;
  };

  const paint = () => {
    const c = canvas.current;
    if (!c) return;
    const { size: z, doc: d } = L.current;
    const dpr = window.devicePixelRatio || 1;
    if (c.width !== Math.round(z.w * dpr) || c.height !== Math.round(z.h * dpr)) {
      c.width = Math.round(z.w * dpr);
      c.height = Math.round(z.h * dpr);
    }
    const ctx = c.getContext("2d");
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, z.w, z.h);
    ctx.imageSmoothingQuality = "high";
    const draw = (id: string, dx: number, dy: number, alpha: number, at?: { x: number; y: number; w: number; h: number }) => {
      const im = S.current.imgs.get(id)?.img;
      if (!im || !d.nodes[id] || alpha <= 0) return;
      const r = at ?? rectOf(id);
      ctx.save();
      ctx.globalAlpha = alpha;
      ctx.shadowColor = "rgba(0,0,0,0.5)";
      ctx.shadowBlur = 36;
      ctx.shadowOffsetY = 10;
      ctx.drawImage(im, r.x + dx, r.y + dy, r.w, r.h);
      ctx.restore();
    };
    const a = S.current.anim;
    if (!a) {
      const id = hist.current[hist.current.length - 1];
      if (id) draw(id, 0, 0, 1);
      return;
    }
    const t = a.dur > 0 ? (performance.now() - a.t0) / a.dur : 1;
    const vertical = a.transition.endsWith("up") || a.transition.endsWith("down");
    const r = rectOf(a.to);
    const e = ease(a.easing, t);
    const f = transitionFrames(a.transition, e, vertical ? r.h : r.w);
    // The stage changes size with the frames: each frame keeps its own shape while scale and centre blend.
    const rf = rectOf(a.from);
    const at = (id: string) => morphStage(rf, r, e, d.nodes[id]?.w ?? 0, d.nodes[id]?.h ?? 0);
    ctx.save();
    if (a.transition.startsWith("slide") || a.transition.startsWith("push")) {
      ctx.beginPath();
      ctx.rect(r.x - 40, r.y - 40, r.w + 80, r.h + 80);
      ctx.clip();
    }
    draw(a.from, vertical ? 0 : f.from.x, vertical ? f.from.x : 0, f.from.opacity, at(a.from));
    draw(a.to, vertical ? 0 : f.to.x, vertical ? f.to.x : 0, f.to.opacity, at(a.to));
    ctx.restore();
  };

  const run = () => {
    cancelAnimationFrame(S.current.raf);
    const step = () => {
      const a = S.current.anim;
      paint();
      if (!a) return;
      if (performance.now() - a.t0 >= a.dur) {
        S.current.anim = null;
        setMoving(false);
        setHistory(a.next);
        paint();
        return;
      }
      S.current.raf = requestAnimationFrame(step);
    };
    step();
  };

  const go = async (link: Link, reset = false) => {
    if (S.current.anim) return;
    const h = hist.current;
    const next = reset ? [link.to] : follow(h, link);
    const to = next[next.length - 1];
    const from = h[h.length - 1];
    if (!to || (to === from && next.length === h.length)) {
      if (link.to === "back") setNote("This is where the flow starts, so there is nothing to go back to.");
      return;
    }
    if (L.current.doc.nodes[to]?.type !== "frame") return setNote("That link points at a frame that no longer exists.");
    try {
      await ensure(to);
      await ensure(from);
    } catch (e) {
      return setErr(e instanceof Error ? e.message : String(e));
    }
    if (S.current.anim) return;
    const dur = reduced() ? 0 : link.duration;
    if (link.transition === "instant" || dur <= 0) return setHistory(next);
    S.current.anim = { from, to, transition: link.transition, easing: link.easing, t0: performance.now(), dur, next };
    setMoving(true);
    run();
  };
  const toggleZoom = () => {
    setScroll({ x: 0, y: 0 });
    setOneToOne((v) => !v);
  };
  const wheel = (e: { deltaX: number; deltaY: number }) => {
    const f = hist.current[hist.current.length - 1];
    if (!L.current.oneToOne || !f || S.current.anim) return;
    const r = rectOf(f);
    const cur = L.current.scroll;
    const next = { x: Math.max(0, Math.min(r.maxX, cur.x + e.deltaX)), y: Math.max(0, Math.min(r.maxY, cur.y + e.deltaY)) };
    if (next.x !== cur.x || next.y !== cur.y) {
      L.current.scroll = next;
      setScroll(next);
    }
  };
  const goLatest = useRef(go);
  goLatest.current = go;

  /** A jump to a frame of the page (arrows, the bar): a quick dissolve that starts a fresh history. */
  const jump = (id: string | null) => {
    if (!id || id === hist.current[hist.current.length - 1] || S.current.anim) return;
    void goLatest.current({ trigger: "click", to: id, transition: "dissolve", duration: 160, easing: "ease-out" }, true);
  };

  // Window size, the first picture and the ones the current frame leads to.
  useEffect(() => {
    const on = () => setSize({ w: window.innerWidth, h: window.innerHeight });
    window.addEventListener("resize", on);
    return () => window.removeEventListener("resize", on);
  }, []);
  const dests = curOk ? [...new Set(linksAt(doc, curOk).flatMap((h) => h.links.map((l) => l.to)))].filter((t) => doc.nodes[t]?.type === "frame") : [];
  useEffect(() => {
    if (!curOk) return;
    setErr(null);
    ensure(curOk).catch((e) => setErr(e instanceof Error ? e.message : String(e)));
    for (const t of dests) ensure(t).catch(() => {});
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [curOk, entry.version, size.w, size.h, oneToOne, dests.join(",")]);
  useEffect(() => {
    if (!S.current.anim) paint();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [loaded, size, curOk, entry.version, oneToOne, scroll]);
  useEffect(() => () => cancelAnimationFrame(S.current.raf), []);
  useEffect(() => {
    if (!note) return;
    const t = setTimeout(() => setNote(null), 2600);
    return () => clearTimeout(t);
  }, [note]);

  // Keys: the overlay owns the keyboard while it is open, so nothing reaches the canvas behind it.
  const back = useRef<HTMLElement | null>(null);
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => {
    back.current = document.activeElement as HTMLElement | null;
    root.current?.focus({ preventScroll: true });
    const key = (e: KeyboardEvent) => {
      if (e.metaKey || e.ctrlKey) {
        e.stopPropagation();
        return;
      }
      const f = hist.current[hist.current.length - 1] ?? null;
      const list = topFrames(L.current.doc, L.current.doc.pages.find((p) => p.id === page));
      let took = true;
      if (e.key === "Escape") onClose();
      else if (e.key === "ArrowRight" || e.key === "PageDown") jump(stepFrame(list, f, 1));
      else if (e.key === "ArrowLeft" || e.key === "PageUp") jump(stepFrame(list, f, -1));
      else if (e.key === "z" || e.key === "Z") toggleZoom();
      else if (e.key === "Backspace") void goLatest.current({ trigger: "click", to: "back", transition: "dissolve", duration: 160, easing: "ease-out" });
      else took = false;
      e.stopPropagation();
      if (took) e.preventDefault();
    };
    window.addEventListener("keydown", key, true);
    return () => {
      window.removeEventListener("keydown", key, true);
      back.current?.focus?.({ preventScroll: true });
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const hot = curOk ? byAreaDesc(linksAt(doc, curOk)) : [];
  const r = curOk ? rectOf(curOk) : null;
  const n = curOk ? doc.nodes[curOk] : null;
  const index = curOk ? frames.indexOf(curOk) : -1;
  const drag = useRef<{ x: number; y: number; fired: boolean } | null>(null);
  const armed = () => performance.now() >= S.current.armedAt;
  const pick = (links: Link[], t: Link["trigger"]) => links.find((l) => l.trigger === t);
  const ready = !!curOk && S.current.imgs.get(curOk)?.key !== undefined;

  return createPortal(
    <motion.div
      ref={(el) => {
        root.current = el;
        return el ? overlayRef(el) : undefined;
      }}
      tabIndex={-1}
      role="dialog"
      aria-label="Prototype"
      aria-modal="true"
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0, transition: { duration: 0.14 } }}
      transition={{ duration: 0.18, ease: "easeOut" }}
      className="fixed inset-0 z-[200] select-none overflow-hidden bg-[#0b0b0c] text-[rgb(235_235_240)] outline-none"
      data-present
      onWheel={wheel}
      data-present-frame={curOk ?? ""}
      data-present-zoom={oneToOne ? "1:1" : "fit"}
      data-present-index={index + 1}
      data-present-count={frames.length}
    >
      <canvas ref={canvas} className="absolute inset-0 size-full" style={{ width: size.w, height: size.h }} />

      {!curOk && (
        <div className="absolute inset-0 flex flex-col items-center justify-center gap-3 text-center" data-present-empty>
          <div className="text-[15px] font-semibold">Nothing to present on this page</div>
          <div className="max-w-[320px] text-[13px] text-[rgb(160_160_168)]">Prototypes play top-level frames. Draw a frame, then link it to another.</div>
          <button type="button" onClick={onClose} className="mt-1 h-8 rounded-full bg-[rgb(255_255_255/0.12)] px-4 text-[13px] font-medium outline-none hover:bg-[rgb(255_255_255/0.18)] focus-visible:ring-2 focus-visible:ring-[var(--status-running)]">
            Back to the canvas
          </button>
        </div>
      )}

      {curOk && n && r && !ready && !err && (
        <div className="absolute inset-0 flex items-center justify-center text-[13px] text-[rgb(160_160_168)]" data-present-loading>
          Drawing {n.name || curOk}…
        </div>
      )}
      {err && (
        <div className="absolute inset-x-0 top-[40%] flex flex-col items-center gap-2 text-center" data-present-error>
          <div className="text-[15px] font-semibold">This frame didn&apos;t draw</div>
          <div className="max-w-[360px] text-[13px] text-[rgb(160_160_168)]">{err}</div>
          <button type="button" onClick={() => curOk && (setErr(null), ensure(curOk).catch((e) => setErr(e instanceof Error ? e.message : String(e))))} className="mt-1 h-8 rounded-full bg-[rgb(255_255_255/0.12)] px-4 text-[13px] font-medium outline-none hover:bg-[rgb(255_255_255/0.18)] focus-visible:ring-2 focus-visible:ring-[var(--status-running)]">
            Try again
          </button>
        </div>
      )}

      {curOk && r && n && (
        <div className="absolute" style={{ left: r.x, top: r.y, width: r.w, height: r.h, pointerEvents: moving ? "none" : "auto" }} data-present-surface data-present-stage data-present-size={sizeLabel(n.w, n.h)}>
          {/* Presses outside any hotspot show where the hotspots are. */}
          <div className="absolute inset-0" onPointerDown={() => (setFlash((f) => f + 1), hot.length === 0 && setNote("No links on this frame. Add one in the Prototype tab."))} />
          {hot.map((h) => {
            const click = pick(h.links, "click");
            const hover = pick(h.links, "hover");
            const dragL = pick(h.links, "drag");
            const label = `${doc.nodes[h.id]?.name || h.id}: ${h.links.map((l) => `${l.trigger} to ${l.to === "back" ? "back" : doc.nodes[l.to]?.name || l.to}`).join(", ")}`;
            return (
              <button
                key={h.id}
                type="button"
                aria-label={label}
                title={label}
                data-present-hotspot={h.id}
                onClick={() => {
                  if (drag.current?.fired) return;
                  if (click) void go(click);
                }}
                onPointerEnter={() => hover && armed() && void go(hover)}
                onPointerDown={(e) => {
                  e.stopPropagation();
                  drag.current = { x: e.clientX, y: e.clientY, fired: false };
                  if (dragL) e.currentTarget.setPointerCapture(e.pointerId);
                }}
                onPointerMove={(e) => {
                  const d = drag.current;
                  if (dragL && d && !d.fired && e.buttons && isDrag(e.clientX - d.x, e.clientY - d.y)) {
                    d.fired = true;
                    void go(dragL);
                  }
                }}
                onPointerUp={() => setTimeout(() => (drag.current = null), 0)}
                className="absolute cursor-pointer rounded-[2px] border-0 bg-transparent p-0 outline-none focus-visible:ring-2 focus-visible:ring-[var(--status-running)]"
                style={{ left: h.box.x * r.s, top: h.box.y * r.s, width: h.box.w * r.s, height: h.box.h * r.s }}
              />
            );
          })}
          {flash > 0 &&
            hot.map((h) => (
              <motion.div
                key={`${flash}-${h.id}`}
                initial={{ opacity: 0.95 }}
                animate={{ opacity: 0 }}
                transition={{ duration: 0.7, ease: "easeOut" }}
                className="pointer-events-none absolute rounded-[3px]"
                style={{ left: h.box.x * r.s, top: h.box.y * r.s, width: h.box.w * r.s, height: h.box.h * r.s, background: "rgb(10 132 255 / 0.28)", boxShadow: "0 0 0 1.5px rgb(10 132 255 / 0.9)" }}
                data-present-flash={h.id}
              />
            ))}
        </div>
      )}

      <button type="button" onClick={onClose} title="Close (Esc)" aria-label="Close the prototype" data-present-close className={cx("absolute right-4 top-4 flex h-8 items-center gap-1.5 pl-3 pr-2.5 text-[12.5px] font-medium outline-none transition-[background-color] duration-150 hover:bg-[rgb(60_60_64/0.9)] focus-visible:ring-2 focus-visible:ring-[var(--status-running)]", pill)}>
        Close <IClose size={11} />
      </button>

      <div className="pointer-events-none absolute inset-x-0 bottom-4 flex flex-col items-center gap-2">
        {note && (
          <div className={cx("px-3.5 py-1.5 text-[12.5px]", pill)} role="status" data-present-note>
            {note}
          </div>
        )}
        <div className={cx("pointer-events-auto flex h-10 items-center gap-1 px-1.5", pill)} data-present-bar>
          <button type="button" className={barBtn} disabled={hist.current.length < 2 || moving} onClick={() => void go({ trigger: "click", to: "back", transition: "dissolve", duration: 160, easing: "ease-out" })} title="Back (Backspace)" aria-label="Back to the previous frame" data-present-back>
            <IBack size={14} />
          </button>
          <button type="button" className={barBtn} disabled={index <= 0 || moving} onClick={() => jump(stepFrame(frames, curOk, -1))} title="Previous frame (Left)" aria-label="Previous frame">
            <IChevron size={14} className="rotate-180" />
          </button>
          <div className="flex min-w-[120px] max-w-[280px] items-baseline justify-center gap-2 px-1.5 text-[12.5px]" aria-live="polite">
            <span className="truncate font-medium" data-present-name>{n?.name || curOk || "No frame"}</span>
            <span className="shrink-0 tabular-nums text-[rgb(160_160_168)]" data-present-position>{index >= 0 ? `${index + 1} / ${frames.length}` : `${frames.length}`}</span>
          </div>
          <button type="button" className={barBtn} disabled={index < 0 || index >= frames.length - 1 || moving} onClick={() => jump(stepFrame(frames, curOk, 1))} title="Next frame (Right)" aria-label="Next frame">
            <IChevron size={14} />
          </button>
          <button type="button" className={cx(barBtn, "w-auto px-2 text-[11.5px] font-medium", oneToOne && "bg-[rgb(255_255_255/0.16)]")} onClick={toggleZoom} title="Show at 1:1 and scroll (Z)" aria-pressed={oneToOne} aria-label="Show at actual size" data-present-actual>
            1:1
          </button>
        </div>
      </div>
    </motion.div>,
    document.body,
  );
}
