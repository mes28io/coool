// The live wall behind a chat: ribbons of small coloured cells that drift behind the whole timeline while the chat's
// agent, a helper or a background job works. Rules in lib/wallRules.ts. The cells show the chat's real latest tool
// calls (its helpers' too): each tool and file has its own colour (red: it failed), and a cell clear of the text
// (under the last line, beside the column) carries the word itself: the tool's name, the file or command it
// touched. It is one even strength everywhere, as the chat's background; the text over it gets a soft edge in the
// background colour so it stays easy to read. The busier the agent, the thicker the ribbons. It fades in when work
// starts and out when it ends, then stops drawing; nothing runs for an idle chat, a hidden window, reduced motion,
// or with the setting off.

import { useEffect, useRef } from "react";
import { useChats } from "../lib/chat";
import { useMotion } from "../lib/motion";
import { useWall } from "../lib/prefs";
import { CELL_H, chipsOf, free, layoutCells, step, widthFor, type Cell, type Chip, type TextBox, type WallTool } from "../lib/wallRules";

const FRAME_MS = 33; // about 30 frames a second is enough for a slow drift
const SPEED = 0.6;
const READ_MS = 400; // how often the chat's tool calls and the text's place are read again

export function WallBackdrop({ chat, active }: { chat: number; active: boolean }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const on = useWall();
  const reduce = useMotion().reduce;
  const want = active && on && !reduce;
  const wantRef = useRef(want);
  wantRef.current = want;
  // Wakes the loop when work starts (the effect below owns it).
  const wake = useRef<() => void>(() => {});
  useEffect(() => {
    if (want) wake.current();
    // While the wall shows, the chat's text gets a soft edge in the background colour (styles.css), so words stay
    // easy to read over a coloured cell.
    const host = canvas.current?.parentElement;
    host?.toggleAttribute("data-wall-on", want);
    return () => host?.removeAttribute("data-wall-on");
  }, [want]);

  useEffect(() => {
    const el = canvas.current;
    const ctx = el?.getContext("2d");
    if (!el || !ctx) return;
    let cells: Cell[] = [];
    let w = 0;
    let h = 0;
    let width = 0; // the ribbons' half-width, eased toward its goal (0 when nothing works)
    let goal = widthFor(0);
    let chips: Chip[] = chipsOf([]);
    let box: TextBox | null = null;
    let read = 0;
    let raf = 0;
    let prev = 0;
    // Field time: a different place in the pattern for each chat opened, and it only advances while drawing.
    let t = 40 + Math.random() * 500;

    const layout = () => {
      const r = el.getBoundingClientRect();
      if (r.width === w && r.height === h) return;
      const d = window.devicePixelRatio || 1;
      w = r.width;
      h = r.height;
      el.width = Math.round(w * d);
      el.height = Math.round(h * d);
      ctx.setTransform(d, 0, 0, d, 0, 0);
      const old = new Map(cells.map((c) => [c.id, c]));
      cells = layoutCells(w, h).map((c) => {
        const o = old.get(c.id);
        return o ? { ...c, a: o.a, on: o.on, pick: o.pick, next: o.next } : c;
      });
    };

    /** The chat's latest tool calls, and where its text is on screen. */
    const readChat = (now: number) => {
      read = now;
      const items = useChats.getState().chats[chat]?.items ?? [];
      const tools: WallTool[] = [];
      for (let i = items.length - 1; i >= 0 && tools.length < 40; i--) {
        const it = items[i];
        if (it.kind === "tool") tools.unshift(it);
      }
      chips = chipsOf(tools);
      const since = Date.now() - 30_000;
      goal = widthFor(tools.filter((x) => x.ts >= since).length);
      const mine = el.getBoundingClientRect();
      // The text: the timeline's content (its bottom is the last line or the live status row), as wide as a block.
      const content = el.parentElement?.querySelector<HTMLElement>("[data-chat-timeline] > div");
      const block = content?.querySelector<HTMLElement>("[data-block]");
      const c = content?.getBoundingClientRect();
      const b = block?.getBoundingClientRect();
      box = c && b && b.width > 0 ? { left: b.left - mine.left, right: b.right - mine.left, bottom: c.bottom - mine.top } : null;
    };

    const draw = () => {
      ctx.clearRect(0, 0, w, h);
      const light = document.documentElement.dataset.theme === "light";
      const alpha = light ? 0.3 : 0.26; // one strength everywhere: it is the chat's background
      const k = Math.min(1, width / 0.32);
      // The few faint cells that show the grid, in the text colour so they sit right in either theme.
      ctx.fillStyle = getComputedStyle(document.documentElement).getPropertyValue("--text").trim() || "#888";
      for (const c of cells) {
        if (!c.ghost || c.a > 0.98) continue;
        ctx.globalAlpha = 0.035 * k * (1 - c.a);
        ctx.beginPath();
        ctx.roundRect(c.x, c.y, c.w, CELL_H, 4);
        ctx.fill();
      }
      ctx.font = "600 10px ui-monospace, SFMono-Regular, Menlo, monospace";
      ctx.textBaseline = "middle";
      ctx.textAlign = "center";
      for (const c of cells) {
        if (c.a <= 0) continue;
        const chip = chips[Math.min(chips.length - 1, Math.floor(c.pick * chips.length))];
        ctx.globalAlpha = alpha * c.a;
        ctx.fillStyle = chip.col;
        ctx.beginPath();
        ctx.roundRect(c.x, c.y, c.w, CELL_H, 4);
        ctx.fill();
        // A word only on a cell clear of the chat's text, when it fits: in the cell's own colour, like a tag.
        if (chip.label && free(c.x, c.y, c.w, box) && ctx.measureText(chip.label).width <= c.w - 6) {
          ctx.globalAlpha = c.a * (light ? 1 : 0.9);
          if (light) {
            // The cell's colour is too pale to read on a light ground: the same hue, darkened.
            ctx.fillStyle = "#000";
            ctx.globalAlpha = c.a * 0.55;
          }
          ctx.fillText(chip.label, c.x + c.w / 2, c.y + CELL_H / 2 + 0.5);
        }
      }
      ctx.globalAlpha = 1;
    };

    const frame = (now: number) => {
      raf = 0;
      if (document.hidden) return; // `visibilitychange` wakes it again
      if (now - prev < FRAME_MS) return void (raf = requestAnimationFrame(frame));
      const dt = Math.min(0.1, prev ? (now - prev) / 1000 : 0.033);
      prev = now;
      layout();
      if (now - read > READ_MS) readChat(now);
      t += dt * SPEED;
      width += ((wantRef.current ? goal : 0) - width) * Math.min(1, dt * 1.2);
      if (!wantRef.current && width < 0.02) width = 0;
      const visible = step(cells, t, dt, width);
      draw();
      if (wantRef.current || visible || width > 0) raf = requestAnimationFrame(frame);
      else prev = 0;
    };
    const start = () => {
      if (!raf && !document.hidden) raf = requestAnimationFrame(frame);
    };
    wake.current = start;
    if (wantRef.current) start();
    document.addEventListener("visibilitychange", start);
    return () => {
      wake.current = () => {};
      document.removeEventListener("visibilitychange", start);
      if (raf) cancelAnimationFrame(raf);
    };
  }, [chat]);

  return <canvas ref={canvas} aria-hidden="true" className="pointer-events-none absolute inset-0 size-full" data-wall={want ? "on" : "off"} />;
}
