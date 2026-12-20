// The two things typed on the canvas: a text layer edited in place (a textarea laid over the canvas in the layer's own
// font), and a pin's note (a small field next to the pin).

import { autoTextName } from "../../lib/design/textName";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { create } from "zustand";
import { absOf, css, cssFont, fillColor, fontOf, paintObj } from "../../lib/design/doc";
import { cpIndex, cpLen, normalizeRuns, shiftRuns } from "../../lib/design/inspectorRules";
import { findDoc, sendOps, useDesign } from "../../lib/design/store";
import { toScreen } from "../../lib/design/panelRules";
import type { Camera } from "../../lib/design/panelRules";
import type { Doc, Pin, Run } from "../../lib/design/types";

/**
 * What the inline editor has selected, for the inspector's Text section: a selected range (code points) is styled by
 * writing `runs` (applyRunStyle). `text` is what the box holds right now (possibly not saved yet): the inspector sends
 * it with the runs so the two never disagree.
 */
export const useTextSel = create<{ id: string | null; start: number; end: number; text: string }>(() => ({ id: null, start: 0, end: 0, text: "" }));

/** Presses inside the inspector keep the editor open (a press there is not "clicking away"). */
const inInspector = (t: EventTarget | null) => !!(t as HTMLElement | null)?.closest?.("[data-design-inspector], [data-floatpop]");

/** Edits a text layer where it is. Enter is a new line; Escape, ⌘Enter or a click away keeps the text; emptied text removes the layer. Styled ranges (`runs`) are kept as the text changes and drawn behind the box (colour and decoration; sizes and weights show once the edit is done, so the caret never drifts). */
let measurer: CanvasRenderingContext2D | null = null;
/** The widest line of `text` in a CSS font, with letter spacing (screen px). */
function measureLines(text: string, font: string, spacing: number): number {
  measurer ??= document.createElement("canvas").getContext("2d");
  if (!measurer) return text.length * 8;
  measurer.font = font;
  return text.split("\n").reduce((m, l) => Math.max(m, measurer!.measureText(l).width + spacing * [...l].length), 0);
}

export function TextEditor({ doc, id, cam, onDone }: { doc: Doc; id: string; cam: Camera; onDone: (text: string | null) => void }) {
  const n = doc.nodes[id];
  const ref = useRef<HTMLTextAreaElement>(null);
  const [value, setValue] = useState(n?.text ?? "");
  const [runs, setRuns] = useState<Run[]>(n?.runs ?? []);
  const runsRef = useRef(runs);
  runsRef.current = runs;
  const done = useRef(false);
  const lastInspector = useRef(0);
  const nodeRef = useRef(n);
  nodeRef.current = n;
  const finish = (v: string | null) => {
    if (done.current) return;
    done.current = true;
    const cur = nodeRef.current;
    // A text with styled ranges saves its text and its shifted ranges as one step.
    if (v !== null && cur && v.trim() && v !== (cur.text ?? "") && runsRef.current.length) {
      const e = Object.values(useDesign.getState().docs).find((d) => d.doc.nodes[id] === cur) ?? null;
      const entry = e ?? null;
      if (entry && findDoc(entry.cwd, entry.rel)) {
        const name = autoTextName(cur.name, cur.text ?? "", v);
        void sendOps(entry.cwd, entry.rel, [{ op: "update", ids: [id], text: v, runs: normalizeRuns(cpLen(v), runsRef.current), ...(name ? { name } : {}) }], `Edit text of ${cur.name || "Text"}`);
        return onDone(null);
      }
    }
    onDone(v);
  };
  const sync = (el: HTMLTextAreaElement) => useTextSel.setState({ id, start: cpIndex(el.value, el.selectionStart), end: cpIndex(el.value, el.selectionEnd), text: el.value });
  // The inspector changed the ranges (or an undo did): follow them.
  const runsKey = JSON.stringify(n?.runs ?? []);
  useEffect(() => setRuns(n?.runs ?? []), [runsKey]); // eslint-disable-line react-hooks/exhaustive-deps -- by value
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.focus({ preventScroll: true });
    el.select();
    sync(el);
    // A click anywhere else (the canvas takes pointer capture, so blur alone isn't enough) keeps the text. Presses in the inspector don't count: that is where a range gets its style.
    const away = (e: PointerEvent) => {
      if (inInspector(e.target)) lastInspector.current = Date.now();
      else if (e.target !== el) finish(el.value);
    };
    window.addEventListener("pointerdown", away, true);
    return () => {
      window.removeEventListener("pointerdown", away, true);
      useTextSel.setState({ id: null, start: 0, end: 0, text: "" });
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- once per editor
  }, []);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "0px";
    el.style.height = `${el.scrollHeight}px`;
  }, [value, cam.zoom]);
  if (!n) return null;
  const f = fontOf(doc, n);
  const a = absOf(doc, id);
  const [sx, sy] = toScreen(cam, a.x, a.y);
  const z = cam.zoom;
  const auto = (n.textSize ?? "auto-width") === "auto-width";
  // The box hugs the words as typed (measured in the real font), so the outline sits on the text like the layer's.
  const probe = auto ? measureLines(value, cssFont(f, z), f.letterSpacing * z) : 0;
  const fill = css(doc, fillColor(n)) ?? "#111";
  const box: React.CSSProperties = {
    position: "absolute",
    left: sx,
    top: sy,
    width: auto ? `${Math.ceil(Math.max(probe + 2 * z, 8))}px` : n.w * z,
    minHeight: f.lineHeight * z,
    font: cssFont(f, z),
    lineHeight: `${f.lineHeight * z}px`,
    letterSpacing: `${f.letterSpacing * z}px`,
    textAlign: f.align === "justify" ? "left" : (f.align as "left" | "center" | "right"),
    margin: 0,
    padding: 0,
    border: 0,
    whiteSpace: auto ? "pre" : "pre-wrap",
    overflowWrap: auto ? "normal" : "break-word",
  };
  const styled = runs.length > 0;
  return (
    <>
      {styled && <RunMirror doc={doc} value={value} runs={runs} style={box} fill={fill} />}
      <textarea
        ref={ref}
        value={value}
        data-design-text-editor={id}
        spellCheck={false}
        onChange={(e) => {
          const next = e.target.value;
          setRuns((r) => shiftRuns(value, next, r));
          setValue(next);
          sync(e.target);
        }}
        onSelect={(e) => sync(e.currentTarget)}
        onBlur={(e) => {
          if (Date.now() - lastInspector.current < 400 || inInspector(e.relatedTarget)) return;
          finish(e.target.value);
        }}
        onKeyDown={(e) => {
          e.stopPropagation();
          if (e.key === "Escape" || (e.key === "Enter" && (e.metaKey || e.ctrlKey))) {
            e.preventDefault();
            finish(e.currentTarget.value);
          }
        }}
        style={{
          ...box,
          color: styled ? "transparent" : fill,
          background: "transparent",
          outline: "1.5px solid var(--status-running)",
          outlineOffset: 1,
          resize: "none",
          overflow: "hidden",
          caretColor: "var(--status-running)",
        }}
      />
    </>
  );
}

/** The text drawn behind a transparent textarea with each run's colour and decoration. */
function RunMirror({ doc, value, runs, style, fill }: { doc: Doc; value: string; runs: Run[]; style: React.CSSProperties; fill: string }) {
  const chars = Array.from(value);
  const parts: { text: string; run?: Run }[] = [];
  let at = 0;
  for (const r of normalizeRuns(chars.length, runs)) {
    if (r.start > at) parts.push({ text: chars.slice(at, r.start).join("") });
    parts.push({ text: chars.slice(r.start, r.end).join(""), run: r });
    at = r.end;
  }
  if (at < chars.length) parts.push({ text: chars.slice(at).join("") });
  return (
    <div aria-hidden style={{ ...style, color: fill, pointerEvents: "none", height: "auto" }} data-design-run-mirror>
      {parts.map((p, i) => {
        const solid = p.run?.fills?.map(paintObj).find((x) => x.type === "solid" && x.visible !== false);
        const dec = p.run?.font?.decoration;
        return (
          <span key={i} style={{ color: (solid && css(doc, solid.color)) || undefined, textDecoration: dec === "underline" ? "underline" : dec === "strikethrough" ? "line-through" : undefined }}>
            {p.text}
          </span>
        );
      })}
      {"\u200b"}
    </div>
  );
}

/** A pin's note: one line next to the pin. Enter or a click away saves; an empty note is fine. */
export function PinNote({ pin, cam, onDone }: { pin: Pin; cam: Camera; onDone: (note: string) => void }) {
  const [value, setValue] = useState(pin.note ?? "");
  const ref = useRef<HTMLInputElement>(null);
  const done = useRef(false);
  const finish = (v: string) => {
    if (done.current) return;
    done.current = true;
    onDone(v.trim());
  };
  useEffect(() => ref.current?.focus({ preventScroll: true }), []);
  const [sx, sy] = toScreen(cam, pin.x, pin.y);
  return (
    <div className="absolute z-10 w-[240px] rounded-[10px] border border-line bg-raised p-1.5 shadow-pop" style={{ left: sx + 16, top: sy - 14 }} data-design-pin-note={pin.n}>
      <input
        ref={ref}
        value={value}
        placeholder="Tell your agent what you mean here"
        onChange={(e) => setValue(e.target.value)}
        onBlur={(e) => finish(e.target.value)}
        onKeyDown={(e) => {
          e.stopPropagation();
          if (e.key === "Enter" || e.key === "Escape") {
            e.preventDefault();
            finish(e.currentTarget.value);
          }
        }}
        className="h-7 w-full rounded-[7px] bg-[color-mix(in_oklab,var(--text)_6%,transparent)] px-2 text-[12px] text-fg outline-none placeholder:text-faint focus:ring-1 focus:ring-[color-mix(in_oklab,var(--status-running)_75%,transparent)]"
      />
      <div className="px-1 pb-0.5 pt-1 text-[10.5px] text-faint">Your agent reads pins with the rest of the design. Enter to save.</div>
    </div>
  );
}
