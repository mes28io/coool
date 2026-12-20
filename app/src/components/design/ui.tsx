// Small controls shared by the Design inspector and bars: number fields (expressions, scrubbing, arrow keys), text
// fields, selects and grouped menus, floating popovers, collapsible sticky sections, switches, icon toggles.

import { Children, useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { createPortal } from "react-dom";
import { arrowDelta, evalNumber, scrubValue } from "../../lib/design/inspectorRules";
import { fmtNum } from "../../lib/design/panelRules";
import { registerOverlay } from "../../lib/overlays";
import { ICaret, ICheck, IPlus } from "../icons";
import { cx } from "../primitives";

export const fieldBox =
  "h-[32px] min-w-0 rounded-[8px] bg-[color-mix(in_oklab,var(--text)_5%,transparent)] px-2.5 !text-[12px] text-fg outline-none ring-1 ring-inset ring-transparent transition-shadow placeholder:text-faint hover:bg-[color-mix(in_oklab,var(--text)_8%,transparent)] focus:ring-[color-mix(in_oklab,var(--status-running)_75%,transparent)]";

export const MIXED = "Mixed";

/**
 * A click into a field selects all of it, as design tools do (the mouse-up of the focusing click would otherwise put
 * the caret where it landed and undo the select-all of onFocus, so typing "28" made "1628"). A second click, with the
 * field already focused, places the caret as usual.
 */
/** Gives the keyboard back to the canvas (the mode's root takes the shortcuts) after a field is done: Enter, Escape, a
 * menu pick. The field blurs first, so it commits as on any blur. */
export function backToCanvas(el: HTMLElement | null) {
  const root = (el?.closest("[data-design-panel]") ?? document.querySelector("[data-design-panel]")) as HTMLElement | null;
  el?.blur();
  root?.focus({ preventScroll: true });
}

export const selectOnClick = {
  onMouseDown: (e: React.MouseEvent<HTMLInputElement>) => {
    (e.currentTarget as HTMLInputElement & { _fresh?: boolean })._fresh = document.activeElement !== e.currentTarget;
  },
  onMouseUp: (e: React.MouseEvent<HTMLInputElement>) => {
    const el = e.currentTarget as HTMLInputElement & { _fresh?: boolean };
    if (!el._fresh) return;
    el._fresh = false;
    const all = () => {
      if (document.activeElement === el && el.selectionStart === el.selectionEnd) el.select();
    };
    e.preventDefault();
    all();
    // WebKit can still drop the caret where a quick click landed after mouseup: select again once it has.
    setTimeout(all, 0);
    requestAnimationFrame(all);
  },
};

// ---------- number field ----------

/**
 * A number. Typing takes expressions ("12*2", "(4+4)/2", and "+8" / "*2" relative to the value); Enter commits, Escape
 * puts the old value back, Up/Down step (Shift ×10, Alt ×0.1), and dragging the label scrubs (Shift ×10, Alt ×0.1):
 * a scrub shows live in the field and sends one commit on release, so each edit is one undo step.
 */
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
  disabled,
}: {
  label?: ReactNode;
  /** undefined: the selection disagrees ("Mixed"). */
  value: number | undefined;
  onCommit: (n: number) => void;
  min?: number;
  max?: number;
  step?: number;
  suffix?: string;
  className?: string;
  title?: string;
  data?: string;
  placeholder?: string;
  disabled?: boolean;
}) {
  const [text, setText] = useState<string | null>(null);
  const [scrub, setScrub] = useState<number | null>(null);
  const cancel = useRef(false);
  const shown = scrub !== null ? fmtNum(scrub) : text !== null ? text : value === undefined ? "" : fmtNum(value);
  const clampN = (n: number) => Math.min(max ?? Infinity, Math.max(min ?? -Infinity, n));
  const commit = (raw: string) => {
    setText(null);
    if (cancel.current) {
      cancel.current = false;
      return;
    }
    const n = evalNumber(raw, value ?? 0);
    if (n === null) return;
    const v = clampN(Math.round(n * 1000) / 1000);
    if (v !== value) onCommit(v);
  };
  const down = (e: React.PointerEvent) => {
    if (e.button !== 0 || disabled) return;
    e.preventDefault();
    const start = value ?? 0;
    const x0 = e.clientX;
    let cur = start;
    let moved = false;
    const el = e.currentTarget as HTMLElement;
    el.setPointerCapture(e.pointerId);
    const move = (m: PointerEvent) => {
      if (!moved && Math.abs(m.clientX - x0) < 2) return;
      moved = true;
      cur = scrubValue(start, m.clientX - x0, step, { shift: m.shiftKey, alt: m.altKey }, min, max);
      setScrub(cur);
    };
    const up = () => {
      el.removeEventListener("pointermove", move);
      el.removeEventListener("pointerup", up);
      el.removeEventListener("pointercancel", up);
      setScrub(null);
      if (moved && cur !== start) onCommit(cur);
    };
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerup", up);
    el.addEventListener("pointercancel", up);
  };
  return (
    <label className={cx("group/num relative flex min-w-0 items-center", className)} title={title} data-design-field={data}>
      {label !== undefined && (
        <span
          onPointerDown={down}
          className={cx(
            "absolute left-0 z-10 flex h-[32px] min-w-[28px] select-none items-center justify-center pl-1.5 pr-0.5 text-[11px] font-medium text-faint transition-colors",
            disabled ? "" : "cursor-ew-resize hover:text-fg",
          )}
        >
          {label}
        </span>
      )}
      <input
        value={shown}
        disabled={disabled}
        placeholder={placeholder ?? (value === undefined ? MIXED : "")}
        inputMode="decimal"
        spellCheck={false}
        {...selectOnClick}
        onFocus={(e) => {
          cancel.current = false;
          setText(value === undefined ? "" : fmtNum(value));
          e.currentTarget.select();
        }}
        onChange={(e) => setText(e.target.value)}
        onBlur={(e) => commit(e.target.value)}
        onKeyDown={(e) => {
          e.stopPropagation();
          if (e.key === "Enter") {
            backToCanvas(e.currentTarget);
          } else if (e.key === "Escape") {
            cancel.current = true;
            backToCanvas(e.currentTarget);
          } else if (e.key === "ArrowUp" || e.key === "ArrowDown") {
            e.preventDefault();
            const base = evalNumber(e.currentTarget.value, value ?? 0) ?? value ?? 0;
            const n = clampN(Math.round((base + arrowDelta(e.key === "ArrowUp", step, { shift: e.shiftKey, alt: e.altKey })) * 1000) / 1000);
            setText(fmtNum(n));
            onCommit(n);
          }
        }}
        className={cx(fieldBox, "w-full tnum disabled:opacity-40", label !== undefined && "pl-[30px]", suffix && "pr-5")}
      />
      {suffix && (
        // Right after the number (an invisible copy of it sets where), not floating at the field's edge.
        <span className="pointer-events-none absolute inset-y-0 left-0 flex items-center text-[12px] text-faint" style={{ paddingLeft: label !== undefined ? 30 : 10 }} aria-hidden>
          <span className="invisible whitespace-pre tnum">{shown}</span>
          {suffix}
        </span>
      )}
    </label>
  );
}

/** A line of text (a layer name, a hex): Enter or blur commits, Escape reverts. */
export function TextField({ value, onCommit, placeholder, className, mono, error, data, title, disabled }: { value: string | undefined; onCommit: (s: string) => void; placeholder?: string; className?: string; mono?: boolean; error?: boolean; data?: string; title?: string; disabled?: boolean }) {
  const [text, setText] = useState<string | null>(null);
  const cancel = useRef(false);
  return (
    <input
      value={text ?? value ?? ""}
      placeholder={value === undefined ? MIXED : placeholder}
      spellCheck={false}
      disabled={disabled}
      title={title}
      data-design-field={data}
      {...selectOnClick}
      onFocus={(e) => {
        cancel.current = false;
        setText(value ?? "");
        e.currentTarget.select();
      }}
      onChange={(e) => setText(e.target.value)}
      onBlur={(e) => {
        const t = e.target.value;
        setText(null);
        if (cancel.current) {
          cancel.current = false;
          return;
        }
        if (t !== (value ?? "")) onCommit(t);
      }}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Enter") backToCanvas(e.currentTarget);
        else if (e.key === "Escape") {
          cancel.current = true;
          backToCanvas(e.currentTarget);
        }
      }}
      className={cx(fieldBox, "w-full disabled:opacity-40", mono && "font-mono text-[11.5px]", error && "ring-[var(--error)] focus:ring-[var(--error)]", className)}
    />
  );
}

/** A native select in the field's look. */
export function Select<T extends string>({ value, options, onChange, className, title, data, disabled }: { value: T | undefined; options: { value: T; label: string }[]; onChange: (v: T) => void; className?: string; title?: string; data?: string; disabled?: boolean }) {
  return (
    <span className={cx("relative inline-flex min-w-0", className)} title={title}>
      <select
        value={value ?? ""}
        disabled={disabled}
        data-design-field={data}
        onChange={(e) => {
          onChange(e.target.value as T);
          backToCanvas(e.target);
        }}
        onKeyDown={(e) => e.stopPropagation()}
        className={cx(fieldBox, "w-full cursor-default appearance-none pr-6 disabled:opacity-40")}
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
      <ICaret size={12} className="pointer-events-none absolute right-2 top-1/2 -translate-y-1/2 text-faint" />
    </span>
  );
}

// ---------- floating popovers ----------

const levels: number[] = [];
let nextLevel = 1;

/**
 * A popover drawn in a portal at a fixed position next to its anchor, so the inspector's scrolling never clips it.
 * `side="left"` opens to the left of the whole inspector (where pickers belong); the default opens below the anchor
 * (above when there is no room). Escape and an outside press close it; stacked popovers close top-down.
 */
export function FloatPop({ anchor, open, onClose, width, side = "below", className, children, data }: { anchor: RefObject<HTMLElement | null>; open: boolean; onClose: () => void; width: number; side?: "below" | "left"; className?: string; children: ReactNode; data?: string }) {
  const ref = useRef<HTMLDivElement>(null);
  const level = useRef(0);
  const [pos, setPos] = useState<{ left: number; top: number; maxH: number } | null>(null);
  const [shown, setShown] = useState(false);
  const close = useRef(onClose);
  close.current = onClose;
  if (open && !level.current) level.current = nextLevel++;
  if (!open) level.current = 0;
  useLayoutEffect(() => {
    if (!open) {
      setPos(null);
      setShown(false);
      return;
    }
    const a = anchor.current;
    if (!a) return;
    const r = a.getBoundingClientRect();
    const vw = window.innerWidth, vh = window.innerHeight;
    const h = ref.current?.offsetHeight ?? 320;
    let left: number, top: number;
    if (side === "left") {
      const panel = (a.closest("[data-design-inspector]") as HTMLElement | null)?.getBoundingClientRect() ?? r;
      left = panel.left - width - 8;
      if (left < 8) left = Math.min(vw - width - 8, r.left);
      top = Math.min(Math.max(8, r.top - 8), Math.max(8, vh - h - 8));
    } else {
      left = Math.min(Math.max(8, r.left), vw - width - 8);
      top = r.bottom + 4;
      if (top + h > vh - 8) top = Math.max(8, r.top - h - 4);
    }
    setPos({ left, top, maxH: vh - 16 });
    const t = requestAnimationFrame(() => setShown(true));
    return () => cancelAnimationFrame(t);
  }, [open, anchor, width, side]);
  useEffect(() => {
    if (!open) return;
    const me = level.current;
    levels.push(me);
    const down = (e: PointerEvent) => {
      const t = e.target as HTMLElement;
      if (anchor.current?.contains(t)) return;
      for (const el of document.querySelectorAll<HTMLElement>("[data-floatpop]")) if (el.contains(t) && Number(el.dataset.floatpop) >= me) return;
      close.current();
    };
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape" && levels[levels.length - 1] === me) {
        e.stopPropagation();
        e.preventDefault();
        close.current();
      }
    };
    const t = setTimeout(() => window.addEventListener("pointerdown", down, true), 0);
    window.addEventListener("keydown", key, true);
    return () => {
      clearTimeout(t);
      window.removeEventListener("pointerdown", down, true);
      window.removeEventListener("keydown", key, true);
      levels.splice(levels.indexOf(me), 1);
    };
  }, [open, anchor]);
  useEffect(() => {
    if (open && ref.current) return registerOverlay(ref.current);
  }, [open, pos !== null]);
  if (!open) return null;
  return createPortal(
    <div
      ref={ref}
      data-floatpop={level.current}
      data-design-pop={data}
      style={{ left: pos?.left ?? -9999, top: pos?.top ?? -9999, width, maxHeight: pos?.maxH, opacity: shown ? 1 : 0, transform: shown ? "none" : "translateY(-4px) scale(0.985)" }}
      className={cx("fixed z-50 overflow-y-auto overflow-x-hidden rounded-[12px] border border-line bg-raised text-fg shadow-pop transition-[opacity,transform] duration-100 ease-out", className)}
    >
      {children}
    </div>,
    document.body,
  );
}

/** A trigger button with its own popover state: `children` of the popover get a `close` function. */
export function PopButton({ trigger, width, side, className, title, data, popClassName, children, triggerClassName }: { trigger: ReactNode; width: number; side?: "below" | "left"; className?: string; title?: string; data?: string; popClassName?: string; triggerClassName?: string; children: (close: () => void) => ReactNode }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLButtonElement>(null);
  const close = useCallback(() => setOpen(false), []);
  return (
    <span className={cx("relative inline-flex min-w-0", className)}>
      <button type="button" ref={ref} title={title} data-design-trigger={data} aria-expanded={open} onClick={() => setOpen((o) => !o)} className={cx(triggerClassName ?? cx(fieldBox, "flex w-full items-center gap-1 text-left"), open && "ring-[color-mix(in_oklab,var(--status-running)_75%,transparent)]")}>
        {trigger}
      </button>
      <FloatPop anchor={ref} open={open} onClose={close} width={width} side={side} className={popClassName} data={data}>
        {children(close)}
      </FloatPop>
    </span>
  );
}

export interface MenuGroup<T extends string> {
  label?: string;
  items: { value: T; label: string; hint?: string }[];
}

/** A dropdown of grouped items with a check on the current one (blend modes, caps, joins). */
export function Menu<T extends string>({ value, groups, onChange, placeholder, className, title, data }: { value: T | undefined; groups: MenuGroup<T>[]; onChange: (v: T) => void; placeholder?: string; className?: string; title?: string; data?: string }) {
  const label = groups.flatMap((g) => g.items).find((i) => i.value === value)?.label;
  return (
    <PopButton
      width={188}
      className={className}
      title={title}
      data={data}
      trigger={
        <>
          <span className={cx("min-w-0 flex-1 truncate", label === undefined && "text-faint")}>{label ?? (value === undefined ? MIXED : (placeholder ?? ""))}</span>
          <ICaret size={12} className="shrink-0 text-faint" />
        </>
      }
    >
      {(close) => (
        <div className="max-h-[320px] overflow-auto p-1" role="menu">
          {groups.map((g, gi) => (
            <div key={gi} className={cx(gi > 0 && "mt-1 border-t border-hairline pt-1")}>
              {g.label && <div className="px-2 pb-0.5 pt-1 text-[10.5px] font-medium text-faint">{g.label}</div>}
              {g.items.map((it) => (
                <button
                  key={it.value}
                  type="button"
                  role="menuitem"
                  onClick={() => {
                    close();
                    onChange(it.value);
                  }}
                  className="relative flex h-7 w-full items-center gap-2 rounded-[7px] pl-6 pr-2 text-left text-[12px] hover:bg-hover"
                >
                  {it.value === value && <ICheck size={12} className="absolute left-1.5 text-fg" />}
                  <span className="min-w-0 flex-1 truncate">{it.label}</span>
                  {it.hint && <span className="text-[10.5px] text-faint">{it.hint}</span>}
                </button>
              ))}
            </div>
          ))}
        </div>
      )}
    </PopButton>
  );
}

// ---------- sections ----------

/**
 * An inspector section: a title row (medium weight; dim when the section is empty) with its actions on the right, a
 * full-width hairline above, and the body under it. No collapsing and no help paragraphs: a `hint` becomes the title's
 * tooltip.
 */
export function Section({ title, action, children, data, hint }: { title: ReactNode; action?: ReactNode; children?: ReactNode; data?: string; count?: number; hint?: ReactNode }) {
  const key = data ?? String(title).toLowerCase();
  const hasBody = Children.toArray(children).length > 0;
  return (
    <section className="shrink-0 border-t border-hairline first:border-t-0" data-design-section={key} data-open={hasBody ? "true" : "false"}>
      <div className={cx("flex items-center justify-between gap-2 pl-4 pr-3", hasBody ? "h-[42px]" : "h-[44px]")}>
        <span className={cx("min-w-0 truncate text-[12.5px] font-medium", hasBody ? "text-fg" : "text-dim")} title={typeof hint === "string" ? hint : undefined}>
          {title}
        </span>
        <div className="flex shrink-0 items-center gap-0.5">{action}</div>
      </div>
      {hasBody && <div className="flex flex-col gap-2 px-4 pb-4">{children}</div>}
    </section>
  );
}

/** A small grey label over a group of fields ("Position", "Rotation", "Dimensions"). */
export const SubLabel = ({ children, className }: { children: ReactNode; className?: string }) => <div className={cx("-mb-1 text-[11px] text-faint", className)}>{children}</div>;

/** A grouped strip of icon buttons on one filled rounded rect, split by hairline gaps (alignment, rotate and flip). */
export function Strip({ items, className, data }: { items: { key: string; title: string; icon: ReactNode; onClick: () => void; active?: boolean; disabled?: boolean; data?: string }[]; className?: string; data?: string }) {
  return (
    <div className={cx("inline-flex h-[32px] gap-px overflow-hidden rounded-[8px]", className)} role="group" data-design-strip={data}>
      {items.map((it) => (
        <button
          key={it.key}
          type="button"
          title={it.title}
          aria-label={it.title}
          aria-pressed={it.active}
          disabled={it.disabled}
          data-design-mini={it.data}
          onClick={it.onClick}
          className={cx(
            "inline-flex min-w-0 flex-1 items-center justify-center outline-none transition-colors duration-150 focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-[color-mix(in_oklab,var(--status-running)_75%,transparent)] disabled:opacity-35",
            it.active ? "bg-press text-fg" : "bg-[color-mix(in_oklab,var(--text)_5%,transparent)] text-dim hover:bg-[color-mix(in_oklab,var(--text)_9%,transparent)] hover:text-fg disabled:hover:bg-[color-mix(in_oklab,var(--text)_5%,transparent)] disabled:hover:text-dim",
          )}
        >
          {it.icon}
        </button>
      ))}
    </div>
  );
}

/** A menu of actions behind an icon button (the ⋯ of a section, the blend droplet). */
export function IconMenu({ title, icon, data, width = 196, active, children }: { title: string; icon: ReactNode; data?: string; width?: number; active?: boolean; children: (close: () => void) => ReactNode }) {
  return (
    <PopButton
      width={width}
      title={title}
      data={data}
      triggerClassName={cx("inline-flex size-[28px] shrink-0 items-center justify-center rounded-[7px] outline-none transition-colors duration-150 hover:bg-hover hover:text-fg focus-visible:ring-1 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_75%,transparent)]", active ? "bg-press text-fg" : "text-dim")}
      trigger={icon}
    >
      {children}
    </PopButton>
  );
}

/** A row in a popover menu: an optional check, the label, a hint on the right. */
export function MenuRow({ children, onClick, checked, hint, disabled, data }: { children: ReactNode; onClick: () => void; checked?: boolean; hint?: string; disabled?: boolean; data?: string }) {
  return (
    <button type="button" role="menuitem" disabled={disabled} onClick={onClick} data-design-menu-item={data} className="relative flex h-7 w-full items-center gap-2 rounded-[7px] pl-6 pr-2 text-left text-[12px] text-fg hover:bg-hover disabled:opacity-40 disabled:hover:bg-transparent">
      {checked && <ICheck size={12} className="absolute left-1.5 text-fg" />}
      <span className="min-w-0 flex-1 truncate">{children}</span>
      {hint && <span className="shrink-0 text-[10.5px] text-faint">{hint}</span>}
    </button>
  );
}

/** A small icon button inside the inspector (add, remove, align). */
export function MiniButton({ title, onClick, children, active, disabled, data, className }: { title: string; onClick: () => void; children: ReactNode; active?: boolean; disabled?: boolean; data?: string; className?: string }) {
  return (
    <button
      type="button"
      title={title}
      aria-label={title}
      aria-pressed={active}
      disabled={disabled}
      data-design-mini={data}
      // Tab walks the fields (W → H, X → Y) as in design tools; the small icon buttons are for the pointer.
      tabIndex={-1}
      onClick={onClick}
      className={cx("inline-flex size-[28px] shrink-0 items-center justify-center rounded-[7px] text-dim outline-none transition-colors hover:bg-hover hover:text-fg focus-visible:ring-1 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_75%,transparent)] active:bg-press disabled:opacity-35 disabled:hover:bg-transparent", active && "bg-press text-fg", className)}
    >
      {children}
    </button>
  );
}

export const AddButton = ({ title, onClick, data }: { title: string; onClick: () => void; data?: string }) => (
  <MiniButton title={title} onClick={onClick} data={data}>
    <IPlus size={16} />
  </MiniButton>
);

export const MinusButton = ({ title, onClick, data }: { title: string; onClick: () => void; data?: string }) => (
  <MiniButton title={title} onClick={onClick} data={data}>
    <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" aria-hidden>
      <path d="M3.25 8h9.5" />
    </svg>
  </MiniButton>
);

/** A segmented row of icons / words (direction, alignment). */
export function SegRow<T extends string>({ value, options, onChange, className, data }: { value: T | undefined; options: { value: T; label: ReactNode; title: string }[]; onChange: (v: T) => void; className?: string; data?: string }) {
  return (
    <div className={cx("inline-flex h-[32px] rounded-[8px] bg-[color-mix(in_oklab,var(--text)_5%,transparent)] p-[2px]", className)} data-design-seg={data} role="group">
      {options.map((o) => (
        <button
          key={o.value}
          type="button"
          title={o.title}
          aria-label={o.title}
          aria-pressed={o.value === value}
          onClick={() => onChange(o.value)}
          className={cx("inline-flex min-w-[26px] flex-1 items-center justify-center rounded-[6px] px-1.5 text-[11.5px] font-medium outline-none transition-colors focus-visible:ring-1 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_75%,transparent)]", o.value === value ? "bg-[var(--raised)] text-fg shadow-card" : "text-dim hover:text-fg")}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

/** An on/off switch (28×16). */
export function Switch({ checked, onChange, title, data }: { checked: boolean; onChange: (v: boolean) => void; title?: string; data?: string }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      title={title}
      data-design-switch={data}
      onClick={() => onChange(!checked)}
      className={cx("relative inline-flex h-[16px] w-[28px] shrink-0 items-center rounded-full outline-none transition-colors focus-visible:ring-1 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_75%,transparent)]", checked ? "bg-[var(--status-running)]" : "bg-[color-mix(in_oklab,var(--text)_18%,transparent)]")}
    >
      <span className={cx("inline-block size-[12px] rounded-full bg-white shadow-sm transition-transform duration-150", checked ? "translate-x-[14px]" : "translate-x-[2px]")} />
    </button>
  );
}

/** A label and its control on one 28px row. */
export function FieldRow({ label, children, title }: { label: string; children: ReactNode; title?: string }) {
  return (
    <div className="flex min-h-[32px] items-center gap-2" title={title}>
      <span className="w-[72px] shrink-0 truncate text-[11.5px] text-faint">{label}</span>
      <div className="flex min-w-0 flex-1 items-center gap-1.5">{children}</div>
    </div>
  );
}

/** Retired: the inspector shows no help paragraphs (hints are tooltips). Kept so a stray use renders nothing. */
export const Help = (_: { children?: ReactNode }) => null;

/** A name chip for a colour style (@) or variable ($). */
export function RefChip({ kind, name }: { kind: "style" | "variable"; name: string }) {
  return (
    <span className="inline-flex h-[18px] min-w-0 items-center gap-1 rounded-[5px] bg-[color-mix(in_oklab,var(--text)_8%,transparent)] px-1.5 text-[11px] text-fg" title={kind === "style" ? `Colour style ${name}` : `Variable ${name}`}>
      <span className="text-faint">{kind === "style" ? "@" : "$"}</span>
      <span className="truncate">{name}</span>
    </span>
  );
}
