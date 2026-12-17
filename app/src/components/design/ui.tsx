// Small controls shared by the Design panel's inspector and bars: number fields (commit on Enter / blur, scrub by
// dragging the label), colour fields (swatch, hex, colour style), selects, sections, icon toggles.

import { useEffect, useRef, useState, type ReactNode } from "react";
import { css } from "../../lib/design/doc";
import { fmtNum, parseHex, parseNum } from "../../lib/design/panelRules";
import type { Doc } from "../../lib/design/types";
import { ICaret, IClose, IPlus } from "../icons";
import { cx, Popover } from "../primitives";

export const fieldBox =
  "h-[26px] min-w-0 rounded-[6px] bg-[color-mix(in_oklab,var(--text)_5.5%,transparent)] px-2 text-[12px] text-fg outline-none ring-1 ring-inset ring-transparent transition-shadow placeholder:text-faint hover:bg-[color-mix(in_oklab,var(--text)_8%,transparent)] focus:ring-[color-mix(in_oklab,var(--status-running)_75%,transparent)]";

export const MIXED = "Mixed";

/** A number: Enter or blur commits, Escape puts the old value back, dragging the label scrubs (Shift ×10). */
export function NumField({
  label,
  value,
  onCommit,
  min,
  max,
  step = 1,
  suffix,
  className,
  title,
  data,
  placeholder,
}: {
  label?: ReactNode;
  value: number | undefined;
  /** `mixed`: the selection disagrees. */
  onCommit: (n: number) => void;
  min?: number;
  max?: number;
  step?: number;
  suffix?: string;
  className?: string;
  title?: string;
  data?: string;
  placeholder?: string;
}) {
  const [text, setText] = useState<string | null>(null);
  const [scrub, setScrub] = useState<number | null>(null);
  const ref = useRef<HTMLInputElement>(null);
  const shown = scrub !== null ? fmtNum(scrub) : text !== null ? text : value === undefined ? "" : fmtNum(value);
  const clampN = (n: number) => Math.min(max ?? Infinity, Math.max(min ?? -Infinity, n));
  const commit = (raw: string) => {
    setText(null);
    const n = parseNum(raw);
    if (n === null) return;
    const v = clampN(n);
    if (v !== value) onCommit(v);
  };
  const down = (e: React.PointerEvent) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const start = value ?? 0;
    const x0 = e.clientX;
    let cur = start;
    const el = e.currentTarget as HTMLElement;
    el.setPointerCapture(e.pointerId);
    const move = (m: PointerEvent) => {
      cur = clampN(Math.round((start + (m.clientX - x0) * step * (m.shiftKey ? 10 : 1)) / step) * step);
      setScrub(cur);
    };
    const up = () => {
      el.removeEventListener("pointermove", move);
      el.removeEventListener("pointerup", up);
      setScrub(null);
      if (cur !== start) onCommit(cur);
    };
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerup", up);
  };
  return (
    <label className={cx("relative flex min-w-0 items-center", className)} title={title} data-design-field={data}>
      {label !== undefined && (
        <span onPointerDown={down} className="absolute left-0 z-10 flex h-[26px] w-[22px] cursor-ew-resize select-none items-center justify-center text-[10.5px] font-medium text-faint hover:text-fg">
          {label}
        </span>
      )}
      <input
        ref={ref}
        value={shown}
        placeholder={placeholder ?? (value === undefined ? MIXED : "")}
        inputMode="decimal"
        spellCheck={false}
        onFocus={(e) => {
          setText(value === undefined ? "" : fmtNum(value));
          e.currentTarget.select();
        }}
        onChange={(e) => setText(e.target.value)}
        onBlur={(e) => commit(e.target.value)}
        onKeyDown={(e) => {
          e.stopPropagation();
          if (e.key === "Enter") {
            commit(e.currentTarget.value);
            e.currentTarget.blur();
          } else if (e.key === "Escape") {
            setText(null);
            e.currentTarget.blur();
          } else if (e.key === "ArrowUp" || e.key === "ArrowDown") {
            e.preventDefault();
            const d = (e.key === "ArrowUp" ? 1 : -1) * step * (e.shiftKey ? 10 : 1);
            const n = clampN((parseNum(e.currentTarget.value) ?? value ?? 0) + d);
            setText(fmtNum(n));
            onCommit(n);
          }
        }}
        className={cx(fieldBox, "w-full tnum", label !== undefined && "pl-[22px]", suffix && "pr-5")}
      />
      {suffix && <span className="pointer-events-none absolute right-2 text-[10.5px] text-faint">{suffix}</span>}
    </label>
  );
}

/** A line of text (a layer name, a font family, a hex): Enter or blur commits. */
export function TextField({ value, onCommit, placeholder, className, mono, error, data, title }: { value: string | undefined; onCommit: (s: string) => void; placeholder?: string; className?: string; mono?: boolean; error?: boolean; data?: string; title?: string }) {
  const [text, setText] = useState<string | null>(null);
  return (
    <input
      value={text ?? value ?? ""}
      placeholder={value === undefined ? MIXED : placeholder}
      spellCheck={false}
      title={title}
      data-design-field={data}
      onFocus={(e) => {
        setText(value ?? "");
        e.currentTarget.select();
      }}
      onChange={(e) => setText(e.target.value)}
      onBlur={(e) => {
        const t = e.target.value;
        setText(null);
        if (t !== (value ?? "")) onCommit(t);
      }}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Enter") e.currentTarget.blur();
        else if (e.key === "Escape") {
          setText(value ?? "");
          requestAnimationFrame(() => (document.activeElement as HTMLElement | null)?.blur());
        }
      }}
      className={cx(fieldBox, "w-full", mono && "font-mono text-[11.5px]", error && "ring-[var(--error)] focus:ring-[var(--error)]", className)}
    />
  );
}

/** A native select in the field's look. */
export function Select<T extends string>({ value, options, onChange, className, title, data }: { value: T | undefined; options: { value: T; label: string }[]; onChange: (v: T) => void; className?: string; title?: string; data?: string }) {
  return (
    <span className={cx("relative inline-flex min-w-0", className)} title={title}>
      <select
        value={value ?? ""}
        data-design-field={data}
        onChange={(e) => onChange(e.target.value as T)}
        onKeyDown={(e) => e.stopPropagation()}
        className={cx(fieldBox, "w-full cursor-default appearance-none pr-6")}
      >
        {value === undefined && (
          <option value="" disabled>
            {MIXED}
          </option>
        )}
        {options.map((o) => (
          <option key={o.value} value={o.value}>
            {o.label}
          </option>
        ))}
      </select>
      <ICaret size={12} className="pointer-events-none absolute right-1.5 top-1/2 -translate-y-1/2 text-faint" />
    </span>
  );
}

/** A colour: swatch (the system colour picker), hex field, and colour styles. `value` undefined = mixed, null = none. */
export function ColorField({ doc, value, onCommit, allowNone = true, allowStyles = true, data }: { doc: Doc; value: string | null | undefined; onCommit: (v: string | null) => void; allowNone?: boolean; allowStyles?: boolean; data?: string }) {
  const [err, setErr] = useState<string | null>(null);
  const [pick, setPick] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const styles = allowStyles ? (doc.styles.colors ?? []) : [];
  const style = value?.startsWith("@") ? styles.find((s) => s.id === value.slice(1)) : undefined;
  const resolved = value === undefined || value === null ? null : (css(doc, value) ?? null);
  const hex = value === undefined ? "" : value === null ? "" : style ? style.name : value;
  // The system picker answers on its own `change` (when it closes), not on every drag.
  useEffect(() => {
    const el = input.current;
    if (!el) return;
    const on = () => onCommit(el.value.toUpperCase());
    el.addEventListener("change", on);
    return () => el.removeEventListener("change", on);
  });
  const rgb = resolved && /^#[0-9a-f]{6}/i.test(resolved) ? resolved.slice(0, 7) : "#000000";
  return (
    <div className="relative" data-design-color={data}>
      <div className="flex items-center gap-1.5">
        <span className="relative size-[26px] shrink-0 overflow-hidden rounded-[6px] ring-1 ring-inset ring-[color-mix(in_oklab,var(--text)_16%,transparent)]" title="Pick a colour">
          <span className="absolute inset-0" style={{ background: resolved ?? "repeating-conic-gradient(#bbb 0% 25%, #fff 0% 50%) 50% / 8px 8px" }} />
          {resolved === null && value === null && <span className="absolute left-0 top-1/2 h-px w-full -rotate-45 bg-[var(--error)]" />}
          <input ref={input} type="color" value={rgb} onChange={() => {}} className="absolute inset-0 size-full cursor-default opacity-0" aria-label="Pick a colour" />
        </span>
        <div className="min-w-0 flex-1">
          <TextField
            value={value === undefined ? undefined : value === null ? "" : hex}
            placeholder={value === null ? "None" : "#RRGGBB"}
            mono
            error={!!err}
            data={data}
            onCommit={(t) => {
              const s = t.trim();
              if (!s) {
                if (allowNone) {
                  setErr(null);
                  onCommit(null);
                } else setErr("A colour is needed: use #RGB, #RRGGBB or #RRGGBBAA.");
                return;
              }
              const byName = styles.find((x) => x.name.toLowerCase() === s.toLowerCase());
              if (byName) {
                setErr(null);
                return onCommit(`@${byName.id}`);
              }
              const h = parseHex(s);
              if (!h) return setErr(`"${s}" isn't a colour: use #RGB, #RRGGBB or #RRGGBBAA.`);
              setErr(null);
              onCommit(h);
            }}
          />
        </div>
        {styles.length > 0 && (
          <button type="button" data-pop-anchor title="Use a colour style" onClick={() => setPick((p) => !p)} className="inline-flex size-[26px] shrink-0 items-center justify-center rounded-[6px] text-faint hover:bg-hover hover:text-fg">
            <ICaret size={13} />
          </button>
        )}
        {allowNone && value !== null && value !== undefined && (
          <button type="button" title="Remove" onClick={() => onCommit(null)} className="inline-flex size-[26px] shrink-0 items-center justify-center rounded-[6px] text-faint hover:bg-hover hover:text-fg">
            <IClose size={12} />
          </button>
        )}
      </div>
      {err && <div className="mt-1 text-[11px] leading-snug text-[var(--error-text)]">{err}</div>}
      <Popover open={pick} onClose={() => setPick(false)} width={200} align="end">
        <div className="max-h-[220px] overflow-auto p-1">
          {styles.map((s) => (
            <button
              key={s.id}
              type="button"
              onClick={() => {
                setPick(false);
                setErr(null);
                onCommit(`@${s.id}`);
              }}
              className={cx("flex h-7 w-full items-center gap-2 rounded-[7px] px-2 text-left text-[12px] hover:bg-hover", value === `@${s.id}` && "bg-hover")}
            >
              <span className="size-3.5 shrink-0 rounded-[4px] ring-1 ring-inset ring-[color-mix(in_oklab,var(--text)_16%,transparent)]" style={{ background: css(doc, s.value) ?? "transparent" }} />
              <span className="min-w-0 flex-1 truncate">{s.name}</span>
              <span className="font-mono text-[10.5px] text-faint">{s.value}</span>
            </button>
          ))}
        </div>
      </Popover>
    </div>
  );
}

/** An inspector section: a quiet title, an optional action on the right, and the body below a hairline. */
export function Section({ title, action, children, data }: { title: string; action?: ReactNode; children?: ReactNode; data?: string }) {
  return (
    <section className="border-t border-hairline px-3 pb-3 pt-2.5 first:border-t-0" data-design-section={data ?? title.toLowerCase()}>
      <div className="mb-2 flex h-5 items-center justify-between">
        <h3 className="text-[11px] font-medium text-dim">{title}</h3>
        {action}
      </div>
      {children !== undefined && <div className="flex flex-col gap-1.5">{children}</div>}
    </section>
  );
}

/** A small icon button inside the inspector (add, remove, align). */
export function MiniButton({ title, onClick, children, active, disabled, data }: { title: string; onClick: () => void; children: ReactNode; active?: boolean; disabled?: boolean; data?: string }) {
  return (
    <button
      type="button"
      title={title}
      aria-label={title}
      disabled={disabled}
      data-design-mini={data}
      onClick={onClick}
      className={cx("inline-flex size-[24px] shrink-0 items-center justify-center rounded-[6px] text-dim transition-colors hover:bg-hover hover:text-fg active:bg-press disabled:opacity-35 disabled:hover:bg-transparent", active && "bg-press text-fg")}
    >
      {children}
    </button>
  );
}

export const AddButton = ({ title, onClick }: { title: string; onClick: () => void }) => (
  <MiniButton title={title} onClick={onClick}>
    <IPlus size={13} />
  </MiniButton>
);

/** A segmented row of icons / words (direction, alignment). */
export function SegRow<T extends string>({ value, options, onChange }: { value: T | undefined; options: { value: T; label: ReactNode; title: string }[]; onChange: (v: T) => void }) {
  return (
    <div className="inline-flex h-[26px] rounded-[7px] bg-[color-mix(in_oklab,var(--text)_5.5%,transparent)] p-[2px]">
      {options.map((o) => (
        <button
          key={o.value}
          type="button"
          title={o.title}
          aria-label={o.title}
          aria-pressed={o.value === value}
          onClick={() => onChange(o.value)}
          className={cx("inline-flex min-w-[26px] items-center justify-center rounded-[5px] px-1.5 text-[11.5px] font-medium transition-colors", o.value === value ? "bg-[var(--raised)] text-fg shadow-card" : "text-dim hover:text-fg")}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}
