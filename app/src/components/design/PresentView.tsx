// Present (APP_SPEC "Tools on the canvas"): a full-window mockup preview. The selected frame, or the page's frames, sit
// inside a generic device (phone, tablet, laptop, monitor, watch, window; lib/design/device.ts picks it from the frame's
// preset or size, the picker overrides it per file). The current frame is drawn once with renderNodePng at device scale
// (cached per frame, document version and size) onto a canvas clipped to the device's screen; arrows, swipes and the
// thumbnail strip move between frames. Old files' links still fire (invisible buttons over the screen) with their
// transitions, which run on requestAnimationFrame with present.ts's maths inside the screen. Escape closes.

import { motion } from "motion/react";
import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { backdrop, DEVICE_CHOICES, deviceKey, inkFor, loadPrefs, luminance, place, resolveDevice, roundedPath, savePrefs, type DeviceChoice, type FilePrefs, type Finish, type Orientation } from "../../lib/design/device";
import { ease, follow, linksAt, sizeLabel, startFrame, transitionFrames } from "../../lib/design/present";
import { byAreaDesc, frameOf, isDrag, stepFrame, topFrames } from "../../lib/design/protoRules";
import { assetsFor, renderNodePng } from "../../lib/design/render";
import type { DocEntry } from "../../lib/design/store";
import type { Link } from "../../lib/design/types";
import { overlayRef } from "../../lib/overlays";
import { IBack, IChevron, IClose, IMoon, IMore, ISun } from "../icons";
import { cx } from "../primitives";
import { DeviceBody, DeviceScreen } from "./DeviceChrome";

interface Anim {
  from: string;
  to: string;
  transition: Link["transition"];
  easing: Link["easing"];
  t0: number;
  dur: number;
  next: string[];
}

interface Pic {
  key: string;
  img: HTMLImageElement;
  /** Luminance of the frame's top edge, for the status bar's ink. */
  lum: number;
}

const reduced = () => typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
/** The overlay's look: dark frosted pills on a dark backdrop, light frosted pills with dark text on a light one. */
const look = (dark: boolean) => {
  const hv = dark ? "hover:bg-[rgb(255_255_255/0.12)] active:bg-[rgb(255_255_255/0.18)]" : "hover:bg-[rgb(0_0_0/0.07)] active:bg-[rgb(0_0_0/0.11)]";
  const focus = "outline-none focus-visible:ring-2 focus-visible:ring-[var(--status-running)]";
  return {
    pill: dark
      ? "rounded-full bg-[rgb(28_28_30/0.82)] text-[rgb(235_235_240)] shadow-[0_8px_28px_rgb(0_0_0/0.3),0_0_0_1px_rgb(255_255_255/0.07)] backdrop-blur-xl"
      : "rounded-full bg-[rgb(255_255_255/0.74)] text-[rgb(28_28_30)] shadow-[0_8px_28px_rgb(30_40_60/0.14),0_0_0_1px_rgb(0_0_0/0.07)] backdrop-blur-xl",
    barBtn: `inline-flex size-8 items-center justify-center rounded-full ${focus} transition-[background-color,opacity] duration-150 ${hv} disabled:opacity-35 disabled:hover:bg-transparent`,
    seg: `inline-flex h-7 items-center rounded-full px-2.5 text-[12px] font-medium ${focus} transition-[background-color] duration-150 ${hv}`,
    on: dark ? "bg-[rgb(255_255_255/0.18)]" : "bg-[rgb(0_0_0/0.1)]",
    line: dark ? "bg-[rgb(255_255_255/0.18)]" : "bg-[rgb(0_0_0/0.14)]",
    dim: dark ? "text-[rgb(160_160_168)]" : "text-[rgb(100_100_108)]",
    ring: dark ? "ring-[rgb(255_255_255/0.9)]" : "ring-[rgb(28_28_30/0.85)]",
    thumb: dark ? "bg-[rgb(255_255_255/0.08)]" : "bg-[rgb(0_0_0/0.06)]",
    menu: dark ? "bg-[rgb(36_36_40/0.94)] text-[rgb(235_235_240)] shadow-[0_14px_40px_rgb(0_0_0/0.45),0_0_0_1px_rgb(255_255_255/0.08)]" : "bg-[rgb(255_255_255/0.94)] text-[rgb(28_28_30)] shadow-[0_14px_40px_rgb(30_40_60/0.2),0_0_0_1px_rgb(0_0_0/0.08)]",
  };
};
const THUMB = 52;

const clock = () => {
  const d = new Date();
  return `${d.getHours() % 12 || 12}:${String(d.getMinutes()).padStart(2, "0")}`;
};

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
  const [prefs, setPrefsState] = useState<FilePrefs>(() => loadPrefs(entry.path));
  const [scroll, setScroll] = useState({ x: 0, y: 0 });
  const [thumbs, setThumbs] = useState<Record<string, string>>({});
  const [time] = useState(clock);
  const [awake, setAwake] = useState(true);
  const [menu, setMenu] = useState(false);
  const menuOpen = useRef(false);
  menuOpen.current = menu;
  useEffect(() => {
    if (!menu) hold.current = false;
  }, [menu]);
  const oneToOne = prefs.scale === "full";
  const setPrefs = (patch: Partial<FilePrefs>) => {
    const next = { ...L.current.prefs, ...patch };
    L.current.prefs = next;
    setPrefsState(next);
    savePrefs(entry.path, next);
  };
  const canvas = useRef<HTMLCanvasElement>(null);
  const S = useRef({ imgs: new Map<string, Pic>(), pending: new Map<string, Promise<HTMLImageElement>>(), anim: null as Anim | null, raf: 0, armedAt: 0, swipe: 0, swipeAt: 0 });
  const L = useRef({ doc, version: entry.version, size, cwd, oneToOne, scroll, prefs });
  L.current = { doc, version: entry.version, size, cwd, oneToOne, scroll, prefs };

  const cur = hist.current[hist.current.length - 1] ?? null;
  const curOk = cur && doc.nodes[cur]?.type === "frame" ? cur : (pg ? startFrame(doc, pg) : null);

  /** The device a frame sits in and where, in window px. */
  const placeOf = (id: string) => {
    const { doc: d, size: z, oneToOne: one, scroll: sc, prefs: pf } = L.current;
    const n = d.nodes[id];
    const node = { w: n?.w ?? 0, h: n?.h ?? 0, preset: n?.preset };
    return place(resolveDevice(pf.device, node), node, z, one, sc, pf.orientation);
  };
  /** Where a frame is drawn (css px), `s` being px per design unit; hotspots and the picture's scale come from it. */
  const rectOf = (id: string) => placeOf(id).content;
  const keyOf = (id: string) => {
    const p = placeOf(id);
    return deviceKey(p.layout.kind, p.layout.screen.w, p.layout.screen.h);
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
        S.current.imgs.set(id, { key, img, lum: topLum(img) });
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
    const a = S.current.anim;
    const shown = a ? a.to : hist.current[hist.current.length - 1];
    if (!shown || !d.nodes[shown]) return;
    const pl = placeOf(shown);
    const bare = pl.layout.kind === "none";
    const draw = (id: string, dx: number, dy: number, alpha: number) => {
      const im = S.current.imgs.get(id)?.img;
      if (!im || !d.nodes[id] || alpha <= 0) return;
      const r = rectOf(id);
      ctx.save();
      ctx.globalAlpha = alpha;
      if (bare) {
        ctx.shadowColor = "rgba(0,0,0,0.5)";
        ctx.shadowBlur = 36;
        ctx.shadowOffsetY = 10;
      }
      ctx.drawImage(im, r.x + dx, r.y + dy, r.w, r.h);
      ctx.restore();
    };
    // Everything, transitions included, stays inside the device's screen.
    ctx.save();
    ctx.beginPath();
    const sc = pl.screen;
    roundedPath(ctx, sc.x, sc.y, sc.w, sc.h, sc.r);
    ctx.clip();
    if (!bare) {
      ctx.fillStyle = "#050506";
      ctx.fillRect(sc.x, sc.y, sc.w, sc.h);
    }
    if (!a) {
      draw(shown, 0, 0, 1);
      ctx.restore();
      return;
    }
    const t = a.dur > 0 ? (performance.now() - a.t0) / a.dur : 1;
    const vertical = a.transition.endsWith("up") || a.transition.endsWith("down");
    const e = ease(a.easing, t);
    const f = transitionFrames(a.transition, e, vertical ? sc.h : sc.w);
    draw(a.from, vertical ? 0 : f.from.x, vertical ? f.from.x : 0, f.from.opacity);
    draw(a.to, vertical ? 0 : f.to.x, vertical ? f.to.x : 0, f.to.opacity);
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
      if (link.to === "back") setNote("This is where the preview starts, so there is nothing to go back to.");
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
    // A different device (or screen) swaps whole; the same one animates inside its screen.
    if (link.transition === "instant" || dur <= 0 || keyOf(from) !== keyOf(to)) return setHistory(next);
    S.current.anim = { from, to, transition: link.transition, easing: link.easing, t0: performance.now(), dur, next };
    setMoving(true);
    run();
  };
  const toggleZoom = () => {
    setScroll({ x: 0, y: 0 });
    setPrefs({ scale: L.current.prefs.scale === "full" ? "fit" : "full" });
  };
  const goLatest = useRef(go);
  goLatest.current = go;

  /** A jump to a frame of the page (arrows, swipes, the strip): a quick dissolve that starts a fresh history. */
  const jump = (id: string | null) => {
    if (!id || id === hist.current[hist.current.length - 1] || S.current.anim) return;
    void goLatest.current({ trigger: "click", to: id, transition: "dissolve", duration: 160, easing: "ease-out" }, true);
  };
  const stepBy = (d: 1 | -1) => jump(stepFrame(topFrames(L.current.doc, L.current.doc.pages.find((p) => p.id === page)), hist.current[hist.current.length - 1] ?? null, d));

  const wheel = (e: { deltaX: number; deltaY: number }) => {
    const f = hist.current[hist.current.length - 1];
    if (!f || S.current.anim) return;
    if (L.current.oneToOne) {
      const r = rectOf(f);
      const cur = L.current.scroll;
      const next = { x: Math.max(0, Math.min(r.maxX, cur.x + e.deltaX)), y: Math.max(0, Math.min(r.maxY, cur.y + e.deltaY)) };
      if (next.x !== cur.x || next.y !== cur.y) {
        L.current.scroll = next;
        setScroll(next);
      }
      return;
    }
    // Fit mode: a two-finger horizontal swipe steps through the frames.
    const now = performance.now();
    if (now - S.current.swipeAt < 450 || Math.abs(e.deltaX) < Math.abs(e.deltaY)) return;
    S.current.swipe += e.deltaX;
    if (Math.abs(S.current.swipe) > 70) {
      stepBy(S.current.swipe > 0 ? 1 : -1);
      S.current.swipe = 0;
      S.current.swipeAt = now;
    }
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
  }, [curOk, entry.version, size.w, size.h, oneToOne, prefs.device, prefs.orientation, dests.join(",")]);
  useEffect(() => {
    if (!S.current.anim) paint();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [loaded, size, curOk, entry.version, oneToOne, scroll, prefs.device, prefs.orientation]);
  useEffect(() => () => cancelAnimationFrame(S.current.raf), []);
  useEffect(() => {
    if (!note) return;
    const t = setTimeout(() => setNote(null), 2600);
    return () => clearTimeout(t);
  }, [note]);

  // The thumbnail strip: small pictures of the page's frames, drawn one after another.
  const frameIds = frames.join(",");
  useEffect(() => {
    let dead = false;
    const dir = L.current.cwd;
    const assets = assetsFor(dir);
    (async () => {
      for (const id of frames.slice(0, 60)) {
        const n = L.current.doc.nodes[id];
        if (dead || !n) continue;
        const key = `${id}@${entry.version}`;
        if (thumbsKey.current.get(id) === key) continue;
        try {
          const q = Math.min(1, (THUMB * 2) / Math.max(1, Math.min(n.w, n.h)) / 1.6, (THUMB * 3) / Math.max(1, Math.max(n.w, n.h)));
          const b64 = await renderNodePng(L.current.doc, id, Math.max(0.05, q), 4096, (src) => assets.load(src));
          if (dead) return;
          thumbsKey.current.set(id, key);
          setThumbs((t) => ({ ...t, [id]: `data:image/png;base64,${b64}` }));
        } catch {
          // a thumbnail that doesn't draw just stays a name
        }
      }
    })();
    return () => {
      dead = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [frameIds, entry.version]);
  const thumbsKey = useRef(new Map<string, string>());

  // The overlay hides itself when the pointer rests; any movement, key or focus brings it back.
  const hold = useRef(false);
  const timer = useRef(0);
  const wake = () => {
    setAwake(true);
    clearTimeout(timer.current);
    timer.current = window.setTimeout(() => {
      if (!hold.current) setAwake(false);
    }, 2600);
  };
  useEffect(() => {
    wake();
    return () => clearTimeout(timer.current);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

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
      if (e.target instanceof HTMLInputElement && e.key !== "Escape") return;
      wake();
      let took = true;
      if (e.key === "Escape") (menuOpen.current ? setMenu(false) : onClose());
      else if (e.key === "ArrowRight" || e.key === "PageDown") stepBy(1);
      else if (e.key === "ArrowLeft" || e.key === "PageUp") stepBy(-1);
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
  const n = curOk ? doc.nodes[curOk] : null;
  const pl = curOk ? placeOf(curOk) : null;
  const r = pl?.content ?? null;
  const index = curOk ? frames.indexOf(curOk) : -1;
  const drag = useRef<{ x: number; y: number; fired: boolean } | null>(null);
  const swipe = useRef<{ x: number; y: number } | null>(null);
  const armed = () => performance.now() >= S.current.armedAt;
  const pick = (links: Link[], t: Link["trigger"]) => links.find((l) => l.trigger === t);
  const pic = curOk ? S.current.imgs.get(curOk) : undefined;
  const ready = pic !== undefined;

  const themeDark = document.documentElement.dataset.theme !== "light";
  const bd = backdrop(prefs.bg, themeDark);
  const finish: Finish = prefs.finish === "auto" ? (bd.dark ? "dark" : "light") : prefs.finish;
  const kind = pl?.layout.kind ?? "none";
  // The status bar sits over the frame's top edge; if the frame is letterboxed the edge is the screen's black.
  const letterTop = !!pl && !!r && r.y - pl.screen.y > 1;
  const ink = letterTop || !pic ? "light" : inkFor(pic.lum);
  const U = look(bd.dark);
  const { pill, barBtn, seg } = U;
  const pe = awake ? "pointer-events-auto" : "pointer-events-none";
  const turnable = kind === "phone" || kind === "tablet";

  return createPortal(
    <motion.div
      ref={(el) => {
        root.current = el;
        return el ? overlayRef(el) : undefined;
      }}
      tabIndex={-1}
      role="dialog"
      aria-label="Preview"
      aria-modal="true"
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0, transition: { duration: 0.14 } }}
      transition={{ duration: 0.18, ease: "easeOut" }}
      className="fixed inset-0 z-[200] select-none overflow-hidden text-[rgb(235_235_240)] outline-none"
      style={{ background: bd.css }}
      data-present
      data-present-device={kind}
      onWheel={wheel}
      onPointerMove={wake}
      onPointerDown={(e) => menu && !(e.target as Element).closest("[data-present-menu],[data-present-more]") && setMenu(false)}
      data-present-frame={curOk ?? ""}
      data-present-zoom={oneToOne ? "1:1" : "fit"}
      data-present-index={index + 1}
      data-present-count={frames.length}
    >
      {pl && n && <DeviceBody placed={pl} finish={finish} name={n.name || curOk || ""} />}
      <canvas ref={canvas} className="absolute inset-0 size-full" style={{ width: size.w, height: size.h }} />
      {pl && n && <DeviceScreen placed={pl} ink={ink} preset={n.preset} time={time} />}

      {!curOk && (
        <div className="absolute inset-0 flex flex-col items-center justify-center gap-3 text-center" data-present-empty>
          <div className={cx("text-[15px] font-semibold", !bd.dark && "text-[rgb(30_30_34)]")}>Nothing to preview on this page</div>
          <div className={cx("max-w-[320px] text-[13px]", bd.dark ? "text-[rgb(160_160_168)]" : "text-[rgb(90_90_98)]")}>Draw a frame and it shows here inside a device.</div>
          <button type="button" onClick={onClose} className={cx("mt-1 h-8 rounded-full px-4 text-[13px] font-medium outline-none focus-visible:ring-2 focus-visible:ring-[var(--status-running)]", pill)}>
            Back to the canvas
          </button>
        </div>
      )}

      {curOk && n && r && !ready && !err && (
        <div className={cx("absolute inset-0 flex items-center justify-center text-[13px]", bd.dark || ready ? "text-[rgb(160_160_168)]" : "text-[rgb(235_235_240)]")} data-present-loading>
          Drawing {n.name || curOk}…
        </div>
      )}
      {err && (
        <div className="absolute inset-x-0 top-[40%] flex flex-col items-center gap-2 text-center" data-present-error>
          <div className="text-[15px] font-semibold">This frame didn&apos;t draw</div>
          <div className="max-w-[360px] text-[13px] text-[rgb(160_160_168)]">{err}</div>
          <button type="button" onClick={() => curOk && (setErr(null), ensure(curOk).catch((e) => setErr(e instanceof Error ? e.message : String(e))))} className={cx("mt-1 h-8 rounded-full px-4 text-[13px] font-medium outline-none focus-visible:ring-2 focus-visible:ring-[var(--status-running)]", pill)}>
            Try again
          </button>
        </div>
      )}

      {curOk && r && n && (
        <div className="absolute" style={{ left: r.x, top: r.y, width: r.w, height: r.h, pointerEvents: moving ? "none" : "auto" }} data-present-surface data-present-stage data-present-size={sizeLabel(n.w, n.h)}>
          {/* The screen itself: a press or drag on it swipes between frames; links of older files sit on top. */}
          <div
            className="absolute inset-0"
            onPointerDown={(e) => {
              swipe.current = { x: e.clientX, y: e.clientY };
              if (hot.length) setFlash((f) => f + 1);
            }}
            onPointerUp={(e) => {
              const s0 = swipe.current;
              swipe.current = null;
              if (!s0 || L.current.oneToOne) return;
              const dx = e.clientX - s0.x;
              if (Math.abs(dx) > 70 && Math.abs(dx) > Math.abs(e.clientY - s0.y) * 2) stepBy(dx < 0 ? 1 : -1);
            }}
          />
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

      {/* The quiet overlay: picker and options at the top, the strip at the bottom. It fades out while the pointer rests. */}
      <div
        className={cx("absolute inset-0 transition-opacity duration-300", awake ? "opacity-100" : "pointer-events-none opacity-0")}
        data-present-overlay
        data-awake={awake ? "1" : "0"}
        style={{ pointerEvents: "none" }}
        onFocusCapture={wake}
      >
        <div className="pointer-events-none absolute inset-x-0 top-4 flex items-start justify-center px-16">
          <div className="relative">
            <div className={cx(pe, "flex h-9 items-center gap-0.5 px-1", pill)} onPointerEnter={() => (hold.current = true)} onPointerLeave={() => ((hold.current = false), wake())} role="group" aria-label="Device" data-present-picker>
              {DEVICE_CHOICES.filter((c) => ["auto", "phone", "tablet", "laptop"].includes(c.id)).map((c) => (
                <button key={c.id} type="button" className={cx(seg, prefs.device === c.id && U.on)} aria-pressed={prefs.device === c.id} data-present-device-choice={c.id} onClick={() => setPrefs({ device: c.id as DeviceChoice })}>
                  {c.label}
                </button>
              ))}
              <div className={cx("mx-1 h-4 w-px", U.line)} />
              {turnable && (
                <button type="button" className={barBtn} title={pl?.layout.landscape ? "Landscape: turn to portrait" : "Portrait: turn to landscape"} aria-label="Rotate the device" data-present-orientation={pl?.layout.landscape ? "landscape" : "portrait"} onClick={() => setPrefs({ orientation: (pl?.layout.landscape ? "portrait" : "landscape") as Orientation })}>
                  <span className={cx("inline-block rounded-[2px] border-[1.5px] border-current transition-transform duration-200", pl?.layout.landscape ? "h-2.5 w-3.5" : "h-3.5 w-2.5")} />
                </button>
              )}
              <button type="button" className={barBtn} title={finish === "dark" ? "Light finish" : "Dark finish"} aria-label="Switch the device finish" data-present-finish-toggle onClick={() => setPrefs({ finish: finish === "dark" ? "light" : "dark" })}>
                {finish === "dark" ? <ISun size={14} /> : <IMoon size={14} />}
              </button>
              <button type="button" className={cx(barBtn, (menu || prefs.device === "window" || prefs.device === "none") && U.on)} title="More" aria-label="More options" aria-expanded={menu} data-present-more onClick={() => setMenu((v) => !v)}>
                <IMore size={14} />
              </button>
            </div>
            {menu && (
              <div
                className={cx(pe, "absolute right-0 top-11 z-10 w-[220px] rounded-2xl p-2 text-[12.5px] backdrop-blur-xl", U.menu)}
                data-present-menu
                onPointerEnter={() => (hold.current = true)}
                onPointerLeave={() => ((hold.current = false), wake())}
              >
                <div className={cx("px-2 pb-1 pt-0.5 text-[11px] font-medium uppercase tracking-wide", U.dim)}>Show in</div>
                <div className="flex gap-1 pb-2">
                  {DEVICE_CHOICES.filter((c) => c.id === "window" || c.id === "none").map((c) => (
                    <button key={c.id} type="button" className={cx(seg, "flex-1 justify-center", prefs.device === c.id && U.on)} aria-pressed={prefs.device === c.id} data-present-device-choice={c.id} onClick={() => setPrefs({ device: c.id as DeviceChoice })}>
                      {c.label}
                    </button>
                  ))}
                </div>
                <div className={cx("px-2 pb-1 text-[11px] font-medium uppercase tracking-wide", U.dim)}>Size</div>
                <div className="flex gap-1 pb-2">
                  <button type="button" className={cx(seg, "flex-1 justify-center", !oneToOne && U.on)} aria-pressed={!oneToOne} title="Fit the device in the window" data-present-fit onClick={() => oneToOne && toggleZoom()}>
                    Fit
                  </button>
                  <button type="button" className={cx(seg, "flex-1 justify-center", oneToOne && U.on)} aria-pressed={oneToOne} title="Show at full size and scroll (Z)" aria-label="Show at actual size" data-present-actual onClick={() => !oneToOne && toggleZoom()}>
                    Full
                  </button>
                </div>
                <div className={cx("px-2 pb-1 text-[11px] font-medium uppercase tracking-wide", U.dim)}>Background</div>
                <div className="flex items-center gap-2 px-1 pb-0.5">
                  <label className="relative inline-flex h-7 flex-1 cursor-pointer items-center gap-2 rounded-full px-2 hover:bg-[rgb(128_128_128/0.14)]" title="Background colour" onDoubleClick={() => setPrefs({ bg: null })}>
                    <span className="size-4 rounded-full ring-1 ring-[rgb(128_128_128/0.5)]" style={{ background: prefs.bg ?? "conic-gradient(#ff6b6b, #ffd93d, #6bcf7f, #4d96ff, #b36bff, #ff6b6b)" }} />
                    {prefs.bg ?? "Theme"}
                    <input type="color" value={prefs.bg ?? (bd.dark ? "#16171a" : "#e3e6ec")} onChange={(e) => setPrefs({ bg: e.target.value })} onFocus={() => (hold.current = true)} onBlur={() => (hold.current = false)} className="absolute inset-0 size-full cursor-pointer opacity-0" data-present-bg />
                  </label>
                  {prefs.bg && (
                    <button type="button" className={cx(seg, "px-2")} onClick={() => setPrefs({ bg: null })}>
                      Reset
                    </button>
                  )}
                </div>
              </div>
            )}
          </div>
        </div>

        <button type="button" onClick={onClose} title="Close (Esc)" aria-label="Close the preview" data-present-close className={cx(pe, "absolute right-4 top-4 flex h-9 items-center gap-1.5 pl-3 pr-2.5 text-[12.5px] font-medium outline-none transition-[background-color] duration-150 focus-visible:ring-2 focus-visible:ring-[var(--status-running)]", pill)}>
          Close <IClose size={11} />
        </button>

        <div className="absolute inset-x-0 bottom-4 flex flex-col items-center gap-2">
          {note && (
            <div className={cx("px-3.5 py-1.5 text-[12.5px]", pill)} role="status" data-present-note>
              {note}
            </div>
          )}
          <div
            className={cx(pe, "flex max-w-[calc(100%-32px)] items-center gap-1 px-1.5 py-1", pill)}
            data-present-bar
            onPointerEnter={() => (hold.current = true)}
            onPointerLeave={() => ((hold.current = false), wake())}
          >
            {/* Back (the prototype's history) shows once there is somewhere to go back to, so it never sits greyed beside Previous. */}
            {hist.current.length >= 2 && (
              <button type="button" className={barBtn} disabled={moving} onClick={() => void go({ trigger: "click", to: "back", transition: "dissolve", duration: 160, easing: "ease-out" })} title="Back (Backspace)" aria-label="Back to the previous frame" data-present-back>
                <IBack size={14} />
              </button>
            )}
            <button type="button" className={barBtn} disabled={index <= 0 || moving} onClick={() => stepBy(-1)} title="Previous frame (Left)" aria-label="Previous frame">
              <IChevron size={14} className="rotate-180" />
            </button>
            {frames.length > 1 && (
              <div className="flex max-w-[min(560px,60vw)] items-center gap-1.5 overflow-x-auto px-1 py-0.5" data-present-strip>
                {frames.map((id, i) => (
                  <button
                    key={id}
                    type="button"
                    title={doc.nodes[id]?.name || id}
                    aria-label={`Show ${doc.nodes[id]?.name || id}`}
                    aria-current={id === curOk}
                    data-present-thumb={id}
                    onClick={() => jump(id)}
                    ref={(el) => {
                      if (id === curOk) el?.scrollIntoView({ block: "nearest", inline: "center" });
                    }}
                    className={cx("flex shrink-0 items-center justify-center overflow-hidden rounded-[7px] outline-none transition-[box-shadow,opacity] duration-150 focus-visible:ring-2 focus-visible:ring-[var(--status-running)]", U.thumb, id === curOk ? cx("opacity-100 ring-2", U.ring) : "opacity-60 hover:opacity-100")}
                    style={{ height: THUMB, minWidth: 30, maxWidth: 96 }}
                  >
                    {thumbs[id] ? <img src={thumbs[id]} alt="" draggable={false} className="block h-full w-auto max-w-full object-contain" /> : <span className="px-2 text-[10.5px]">{i + 1}</span>}
                  </button>
                ))}
              </div>
            )}
            <div className="flex min-w-[110px] max-w-[240px] items-baseline justify-center gap-2 px-1.5 text-[12.5px]" aria-live="polite">
              <span className="truncate font-medium" data-present-name>{n?.name || curOk || "No frame"}</span>
              <span className={cx("shrink-0 tabular-nums", U.dim)} data-present-position>{index >= 0 ? `${index + 1} / ${frames.length}` : `${frames.length}`}</span>
            </div>
            <button type="button" className={barBtn} disabled={index < 0 || index >= frames.length - 1 || moving} onClick={() => stepBy(1)} title="Next frame (Right)" aria-label="Next frame">
              <IChevron size={14} />
            </button>
          </div>
        </div>
      </div>
    </motion.div>,
    document.body,
  );
}

/** Luminance of a picture's top edge (a few rows), 0..1. */
function topLum(img: HTMLImageElement): number {
  try {
    const c = document.createElement("canvas");
    c.width = 16;
    c.height = 2;
    const ctx = c.getContext("2d", { willReadFrequently: true });
    if (!ctx) return 1;
    const rows = Math.max(1, Math.min(img.naturalHeight, Math.round(img.naturalHeight * 0.05)));
    ctx.drawImage(img, 0, 0, img.naturalWidth, rows, 0, 0, 16, 2);
    const d = ctx.getImageData(0, 0, 16, 2).data;
    let r = 0, g = 0, b = 0, a = 0;
    for (let i = 0; i < d.length; i += 4) {
      r += d[i] * d[i + 3];
      g += d[i + 1] * d[i + 3];
      b += d[i + 2] * d[i + 3];
      a += d[i + 3];
    }
    return a ? luminance(r / a, g / a, b / a) : 1;
  } catch {
    return 1;
  }
}
