// The two things typed on the canvas: a text layer edited in place (a textarea laid over the canvas in the layer's own
// font), and a pin's note (a small field next to the pin).

import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { absOf, css, cssFont, fillColor, fontOf } from "../../lib/design/doc";
import { toScreen } from "../../lib/design/panelRules";
import type { Camera } from "../../lib/design/panelRules";
import type { Doc, Pin } from "../../lib/design/types";

/** Edits a text layer where it is. Enter is a new line; Escape, ⌘Enter or a click away keeps the text; emptied text removes the layer. */
export function TextEditor({ doc, id, cam, onDone }: { doc: Doc; id: string; cam: Camera; onDone: (text: string | null) => void }) {
  const n = doc.nodes[id];
  const ref = useRef<HTMLTextAreaElement>(null);
  const [value, setValue] = useState(n?.text ?? "");
  const done = useRef(false);
  const finish = (v: string | null) => {
    if (done.current) return;
    done.current = true;
    onDone(v);
  };
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.focus({ preventScroll: true });
    el.select();
    // A click anywhere else (the canvas takes pointer capture, so blur alone isn't enough) keeps the text.
    const away = (e: PointerEvent) => {
      if (e.target !== el) finish(el.value);
    };
    window.addEventListener("pointerdown", away, true);
    return () => window.removeEventListener("pointerdown", away, true);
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
  const probe = value.split("\n").reduce((m, l) => Math.max(m, l.length), 1);
  return (
    <textarea
      ref={ref}
      value={value}
      data-design-text-editor={id}
      spellCheck={false}
      onChange={(e) => setValue(e.target.value)}
      onBlur={(e) => finish(e.target.value)}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Escape" || (e.key === "Enter" && (e.metaKey || e.ctrlKey))) {
          e.preventDefault();
          finish(e.currentTarget.value);
        }
      }}
      style={{
        position: "absolute",
        left: sx,
        top: sy,
        width: auto ? `${Math.max(probe * f.size * 0.62 * z + 24, 40)}px` : n.w * z,
        minHeight: f.lineHeight * z,
        font: cssFont(f, z),
        lineHeight: `${f.lineHeight * z}px`,
        letterSpacing: `${f.letterSpacing * z}px`,
        textAlign: f.align === "justify" ? "left" : (f.align as "left" | "center" | "right"),
        color: css(doc, fillColor(n)) ?? "#111",
        background: "transparent",
        outline: "1.5px solid var(--status-running)",
        outlineOffset: 1,
        border: 0,
        margin: 0,
        padding: 0,
        resize: "none",
        overflow: "hidden",
        whiteSpace: auto ? "pre" : "pre-wrap",
        caretColor: "var(--status-running)",
      }}
    />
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
