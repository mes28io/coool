import { animate, AnimatePresence, motion, useMotionValue, useTransform } from "motion/react";
import { memo, useEffect, useLayoutEffect, useId, useRef, useState, type ReactNode } from "react";
import type { Provider, Status } from "../lib/types";
import { folderName, homeShort, fmtApprox, fmtClock, fmtElapsed, fmtTokens } from "../lib/format";
import { badgeHue, badgeInitials } from "../lib/sidebarRules";
import { useClock } from "../lib/clock";
import { nextFrame } from "../lib/frame";
import { reducedMotion } from "../lib/motion";
import { registerOverlay } from "../lib/overlays";
import { contextWindow } from "../lib/models";
import claudeSvg from "../assets/brands/claude.svg?raw";
import openaiSvg from "../assets/brands/openai.svg?raw";
import opencodeSvg from "../assets/brands/opencode.svg?raw";
import antigravitySvg from "../assets/brands/antigravity.svg?raw";
import { IArrowDown, IExclaim } from "./icons";

export type UiStatus = Status | "starting" | "needs";

export const spring = { type: "spring", stiffness: 520, damping: 42, mass: 0.9 } as const;
export const softSpring = { type: "spring", stiffness: 340, damping: 34 } as const;
export const ease = [0.22, 0.8, 0.3, 1] as const;

export function cx(...c: (string | false | null | undefined)[]) {
  return c.filter(Boolean).join(" ");
}

/**
 * A session at work: a spinning ring in the running blue (a faint track and a rounded arc), drawn at ~13px but keeping
 * the dot's footprint (`size`), so rows never shift between states. Reduce motion holds it still.
 */
function WorkSpinner({ size, className }: { size: number; className?: string }) {
  const px = Math.max(13, size + 5);
  return (
    <span className={cx("relative inline-flex shrink-0 items-center justify-center", className)} style={{ width: size, height: size }}>
      <svg aria-hidden width={px} height={px} viewBox="0 0 16 16" className="work-spin absolute text-running" style={{ left: (size - px) / 2, top: (size - px) / 2 }}>
        <circle cx="8" cy="8" r="6" fill="none" stroke="currentColor" strokeOpacity="0.22" strokeWidth="2.8" />
        <path d="M8 2a6 6 0 016 6" fill="none" stroke="currentColor" strokeWidth="2.8" strokeLinecap="round" />
      </svg>
    </span>
  );
}

export const StatusDot = memo(function StatusDot({ status, size = 7, className }: { status: UiStatus; size?: number; className?: string }) {
  const color = status === "busy" ? "var(--status-running)" : status === "idle" ? "var(--status-waiting)" : status === "needs" ? "var(--status-needs)" : "var(--dim)";
  if (status === "busy") return <WorkSpinner size={size} className={className} />;
  return (
    <span className={cx("relative inline-flex shrink-0", status === "needs" && "mx-[2px]", className)} style={{ width: size, height: size }}>
      {/* Only "needs you" pulses (working is a stepped spinner, in StatusDot above): waiting and starting are steady dots (calmer, and far less repaint). */}
      {status === "needs" && <span className="needs-ring absolute -inset-[2.5px] rounded-full" />}
      <motion.span
        className="relative rounded-full"
        initial={false}
        animate={{
          backgroundColor: status === "ended" ? "rgba(0,0,0,0)" : color,
          boxShadow: status === "ended" ? `inset 0 0 0 1.4px ${color}` : `inset 0 0 0 0px ${color}`,
        }}
        transition={{ duration: 0.25 }}
        style={{ width: size, height: size }}
      />
    </span>
  );
});

export const statusLabel = (s: UiStatus) =>
  s === "busy" ? "Working" : s === "idle" ? "Waiting" : s === "starting" ? "Starting" : s === "needs" ? "Needs you" : "Ended";

/** `background`: idle, but child runs or background shells still work ("Background", blue spinner; the detail in the tooltip). */
export function StatusPill({ status, background }: { status: UiStatus; background?: string | null }) {
  if (status === "needs") return <NeedsBadge />;
  if (background)
    return (
      <span className="inline-flex h-[24px] shrink-0 items-center gap-1.5 rounded-full border border-line bg-raised pl-[7px] pr-2 text-small font-medium text-fg/85" data-status-pill="background" title={`Working in background · ${background}`}>
        <StatusDot status="busy" size={7} />
        Background
      </span>
    );
  // Neutral pill; only the dot carries the state colour.
  const tone = status === "idle" || status === "busy" || status === "starting" ? "border border-line bg-raised text-fg/85" : "border border-hairline bg-raised text-dim";
  return (
    <span className={cx("inline-flex h-[24px] shrink-0 items-center gap-1.5 rounded-full pl-[7px] pr-2 text-small font-medium", tone)} data-status-pill={status}>
      <StatusDot status={status} size={7} />
      {statusLabel(status)}
    </span>
  );
}

/**
 * A folder path that shortens from the middle: home as `~`, and when space
 * runs out the parent part ellipsizes while the last folder stays whole
 * ("~/Desktop/clients/acm…/coool").
 */
export function PathText({ path, className }: { path: string; className?: string }) {
  const p = homeShort(path);
  const i = p.lastIndexOf("/");
  const head = i > 0 ? p.slice(0, i) : "";
  const tail = i > 0 ? p.slice(i) : p;
  return (
    <span className={cx("flex min-w-0 font-mono", className)} title={path} data-path>
      {head && <span className="min-w-[2ch] shrink-[100] truncate">{head}</span>}
      {/* Never shrinks while the parent part can (even 1px would ellipsize it), within reason. */}
      <span className="max-w-[70%] shrink-0 truncate">{tail}</span>
    </span>
  );
}

/**
 * The provider's own mark (first-party artwork, see assets/brands/README.md):
 * Claude in its orange, the monochrome OpenAI mark in the current text colour.
 */
export function ProviderMark({ provider, size = 13, className }: { provider: Provider; size?: number; className?: string }) {
  if (provider === "opencode" || provider === "antigravity") return <ExtraMark cli={provider} size={size} className={className} />;
  return (
    <span
      role="img"
      aria-label={provider === "claude" ? "Claude" : "Codex (OpenAI)"}
      className={cx("inline-flex shrink-0 [&>svg]:block [&>svg]:size-full", provider === "codex" && "text-fg", className)}
      style={{ width: size, height: size }}
      dangerouslySetInnerHTML={{ __html: provider === "claude" ? claudeSvg : openaiSvg }}
    />
  );
}

/**
 * The helper-only CLIs' marks (assets/brands/README.md): OpenCode's frame in the current text colour, Antigravity's
 * arch in its own blue. Same box as ProviderMark, so the two sit in the same rows.
 */
export function ExtraMark({ cli, size = 13, className }: { cli: "opencode" | "antigravity"; size?: number; className?: string }) {
  return (
    <span
      role="img"
      aria-label={cli === "opencode" ? "OpenCode" : "Antigravity"}
      className={cx("inline-flex shrink-0 [&>svg]:block [&>svg]:size-full", cli === "opencode" && "text-fg", className)}
      style={{ width: size, height: size }}
      dangerouslySetInnerHTML={{ __html: cli === "opencode" ? opencodeSvg : antigravitySvg }}
    />
  );
}

/** Animated count: glides from the previous value instead of jumping. */
export function Ticker({ value, format = fmtTokens, className }: { value: number; format?: (n: number) => string; className?: string }) {
  const mv = useMotionValue(value);
  const text = useTransform(mv, (v) => format(v));
  useEffect(() => {
    const c = animate(mv, value, { duration: 0.7, ease: [0.16, 1, 0.3, 1] });
    return () => c.stop();
  }, [value, mv]);
  return <motion.span className={cx("tnum", className)}>{text}</motion.span>;
}

/**
 * A live timer. `approx` marks a start time that was estimated rather than
 * observed: it renders coarse ("~3m", "<1m") and never ticks seconds.
 */
/**
 * Exact elapsed time as m:ss (h:mm:ss past an hour), ticking every second. Hidden, never guessed, when there is
 * no start, or the start is in the future by more than a few seconds (clock skew); a small future skew clamps to 0.
 */
export function LiveClock({ since, className, title }: { since: number | null; className?: string; title?: string }) {
  // Re-renders only when the shown text changes (see useClock).
  const text = useClock((now) => (since === null || !Number.isFinite(since) || since > now + 5000 ? null : fmtClock(now - since)));
  if (text === null) return null;
  return (
    <span className={cx("tnum", className)} title={title}>
      {text}
    </span>
  );
}

/**
 * Counts a growing number up smoothly. The transcript lands a whole message at a time (456 → 567 → 644), while Claude
 * Code's own counter ticks as it streams; so on each rise the shown value runs up to the new one over ~1 s, stepped
 * (~12 updates/s, like the app's other motion). The first value shows as is; Reduce motion jumps straight to it.
 */
function useCountUp(n: number): number {
  const [shown, setShown] = useState(n);
  const from = useRef(n);
  useEffect(() => {
    const start = from.current;
    from.current = n;
    if (n <= start || reducedMotion()) {
      setShown(n);
      return;
    }
    const t0 = performance.now();
    const ms = Math.min(1200, 300 + (n - start) * 4);
    // Each step in the shared frame (lib/frame.ts): while a chat streams, painted with its text, not on a frame of its own.
    let id = 0;
    let cancel = () => {};
    const step = () => {
      const k = Math.min(1, (performance.now() - t0) / ms);
      setShown(Math.round(start + (n - start) * (1 - (1 - k) * (1 - k))));
      if (k < 1) id = window.setTimeout(() => (cancel = nextFrame(step)), 83);
    };
    id = window.setTimeout(() => (cancel = nextFrame(step)), 83);
    return () => {
      window.clearTimeout(id);
      cancel();
    };
  }, [n]);
  return shown;
}

/** "↓ 3.2k tokens": output tokens (`total`: a subagent's context plus output, Claude Code's count), dim, next to a timer. Nothing when 0/unknown. Rises count up (see useCountUp). */
export function TokenCount({ n, what = "this turn", total, className }: { n: number | null | undefined; what?: string; total?: boolean; className?: string }) {
  const shown = useCountUp(n && n > 0 ? n : 0);
  if (!n || n <= 0) return null;
  return (
    <span className={cx("tnum", className)} title={total ? `${Math.round(n).toLocaleString("en-US")} tokens: the agent's context plus its output, as Claude Code counts it` : `${Math.round(n).toLocaleString("en-US")} output tokens ${what}`} data-token-count>
      ↓ {fmtTokens(shown)} tokens
    </span>
  );
}

export function Elapsed({ since, approx, className }: { since: number | null; approx?: boolean; className?: string }) {
  const text = useClock((now) => (since === null ? null : approx ? fmtApprox(now - since) : fmtElapsed(now - since)));
  if (text === null) return null;
  if (approx)
    return (
      <span className={cx("tnum", className)} title="Approximate: started before coool was watching">
        {text}
      </span>
    );
  return <span className={cx("tnum", className)}>{text}</span>;
}

/**
 * Context used against the model's real window. The window comes from the CLI
 * when reported, else the family table, else an assumed 200k. Only a reported
 * window can turn the meter red; an estimate caps at the warning colour.
 */
export function ContextRing({ context, model, window: reported, size = 13 }: { context: number; model?: string | null; window?: number | null; size?: number }) {
  const w = contextWindow(model, reported);
  const pct = Math.min(1, context / w.tokens);
  const r = 5;
  const c = 2 * Math.PI * r;
  const known = w.source !== "assumed";
  return (
    <svg width={size} height={size} viewBox="0 0 14 14" aria-hidden className="shrink-0 -rotate-90">
      <circle cx="7" cy="7" r={r} fill="none" stroke="color-mix(in oklab, var(--dim) 30%, transparent)" strokeWidth="2" />
      <motion.circle
        cx="7"
        cy="7"
        r={r}
        fill="none"
        stroke={known && pct >= 1 ? "var(--error)" : known && pct >= 0.75 ? "var(--busy)" : "var(--dim)"}
        strokeWidth="2"
        strokeLinecap="round"
        strokeDasharray={c}
        initial={false}
        animate={{ strokeDashoffset: c * (1 - Math.max(0.03, pct)) }}
        transition={{ duration: reducedMotion() ? 0 : 0.6, ease }}
      />
    </svg>
  );
}

export function ContextMeter({
  context,
  model,
  window: reported,
  compact,
  hideValues,
  className,
}: {
  context: number;
  model?: string | null;
  window?: number | null;
  compact?: boolean;
  /** Ring only (tight panes). */
  hideValues?: boolean;
  className?: string;
}) {
  const w = contextWindow(model, reported);
  const exact = w.source === "reported";
  const raw = context / w.tokens;
  const pct = Math.min(1, raw);
  const known = w.source !== "assumed";
  // Neutral unless it is actually high (>= 75% of a known window) or over it.
  const color = known && raw > 1 ? "var(--error)" : known && pct >= 0.75 ? "var(--busy)" : "var(--dim)";
  const tip =
    `Context ${fmtTokens(context)} of ${fmtTokens(w.tokens)}` +
    (w.source === "reported" ? " (reported by the CLI)" : w.source === "family" ? ` (estimated for ${model})` : " (window unknown; 200k assumed)");
  return (
    <div className={cx("flex items-center gap-2", className)} title={tip}>
      {compact ? (
        <>
          <div className="relative h-[4px] w-14 overflow-hidden rounded-full bg-[color-mix(in_oklab,var(--dim)_20%,transparent)]">
            <motion.div
              className="absolute inset-y-0 left-0 rounded-full"
              initial={false}
              animate={{ width: `${Math.max(2, pct * 100)}%`, backgroundColor: color }}
              transition={{ duration: 0.8, ease: [0.16, 1, 0.3, 1] }}
            />
            {!exact && <span className="absolute inset-y-0 right-0 w-[3px] bg-[repeating-linear-gradient(90deg,var(--dim)_0_1px,transparent_1px_2px)] opacity-60" />}
          </div>
          <span className="tnum text-small text-fg/80">{Math.round(raw * 100)}%</span>
        </>
      ) : (
        <>
          <ContextRing context={context} model={model} window={reported} size={16} />
          {!hideValues && (
            <span className="whitespace-nowrap text-small text-dim">
              <Ticker value={context} className="text-fg/80" />
              <span className="text-faint">
                {" / "}
                {exact ? "" : "~"}
                {fmtTokens(w.tokens)}
              </span>
            </span>
          )}
        </>
      )}
    </div>
  );
}

/** A compare chat's model, in its own chip: the title beside it truncates, this never does. */
export function ModelTag({ model, className }: { model: string; className?: string }) {
  return (
    <span title={`Compared on ${model}`} data-model-tag className={cx("inline-flex h-[15px] shrink-0 items-center whitespace-nowrap rounded-[4px] bg-hover px-1 text-micro font-medium text-dim", className)}>
      {model}
    </span>
  );
}

/** Marks one chat of a Compare models set: the rows of a set share it. */
export function CompareTag({ className }: { className?: string }) {
  return (
    <span title="One of a set started to compare models" data-compare-tag className={cx("inline-flex h-[15px] shrink-0 items-center rounded-[4px] border border-hairline px-1 font-mono text-micro uppercase tracking-[0.06em] text-faint", className)}>
      compare
    </span>
  );
}

/** Marks a session another tool or agent started (shown only when such runs are listed). */
export function AutoTag({ className }: { className?: string }) {
  return (
    <span
      title="Started by another tool or agent"
      className={cx("inline-flex h-[15px] shrink-0 items-center rounded-[4px] border border-hairline px-1 font-mono text-micro uppercase tracking-[0.06em] text-faint", className)}
    >
      auto
    </span>
  );
}

/** The distinct "blocked on you" badge: solid yellow with dark ink, so it reads differently from "Waiting". */
export function NeedsBadge({ small, className }: { small?: boolean; className?: string }) {
  return (
    <span
      className={cx(
        "needs-badge inline-flex shrink-0 items-center gap-1 rounded-full bg-needs font-semibold text-needs-ink",
        small ? "h-[15px] px-1.5 font-mono text-micro uppercase tracking-[0.06em]" : "h-[24px] pl-[6px] pr-2 text-small",
        className,
      )}
    >
      <IExclaim size={small ? 8 : 10} strokeWidth={2.25} aria-hidden />
      Needs you
    </span>
  );
}

/**
 * Anchored popover. Render inside a `relative` wrapper; it positions itself
 * against that wrapper. Closes on outside pointer-down and Escape.
 */
export function Popover({
  open,
  onClose,
  children,
  side = "bottom",
  align = "start",
  className,
  width,
}: {
  open: boolean;
  onClose: () => void;
  children: ReactNode;
  side?: "top" | "bottom";
  align?: "start" | "end";
  className?: string;
  width?: number;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const down = (e: PointerEvent) => {
      const el = ref.current;
      if (el && !el.contains(e.target as Node) && !(el.parentElement?.contains(e.target as Node) && (e.target as HTMLElement).closest("[data-pop-anchor]"))) onClose();
    };
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    const t = setTimeout(() => window.addEventListener("pointerdown", down, true), 0);
    window.addEventListener("keydown", key, true);
    return () => {
      clearTimeout(t);
      window.removeEventListener("pointerdown", down, true);
      window.removeEventListener("keydown", key, true);
    };
  }, [open, onClose]);
  // A native browser webview it overlaps hides meanwhile (it would draw over the popover).
  useEffect(() => {
    if (open && ref.current) return registerOverlay(ref.current);
  }, [open]);
  // In a chat pane it stays inside the pane: a narrow one has little room beside the button.
  const [fit, setFit] = useState({ x: 0, max: undefined as number | undefined, tall: undefined as number | undefined });
  useLayoutEffect(() => {
    const host = ref.current?.closest("[data-chat-pane]");
    const size = () => {
    const box = ref.current?.parentElement?.getBoundingClientRect();
    const pane = host?.getBoundingClientRect();
    if (!box) return;
    // A long one scrolls inside itself, below the pane's header (without a pane: the window's).
    const tall = Math.max(72, Math.round(side === "top" ? box.top - Math.max(0, pane?.top ?? 0) - 64 : Math.min(window.innerHeight, pane?.bottom ?? Infinity) - box.bottom - 16));
    if (!pane) return setFit({ x: 0, max: undefined, tall });
    const max = pane.width - 16;
    const w = Math.min(ref.current?.offsetWidth ?? 0, max);
    const left = align === "start" ? box.left : box.right - w;
    setFit({ x: Math.round(Math.max(pane.left + 8, Math.min(left, pane.right - 8 - w)) - left), max, tall });
    };
    if (!open) return;
    size();
    const seen = new ResizeObserver(size);
    if (host) seen.observe(host);
    window.addEventListener("resize", size);
    return () => {
      seen.disconnect();
      window.removeEventListener("resize", size);
    };
  }, [open, align, side]);
  const y = side === "bottom" ? -6 : 6;
  return (
    <AnimatePresence>
      {open && (
        <motion.div
          ref={ref}
          initial={{ opacity: 0, y, scale: 0.98 }}
          animate={{ opacity: 1, y: 0, scale: 1 }}
          exit={{ opacity: 0, y: y / 2, scale: 0.985, transition: { duration: 0.12 } }}
          transition={{ type: "spring", stiffness: 620, damping: 40 }}
          style={{ width, x: fit.x, maxWidth: fit.max, maxHeight: fit.tall, transformOrigin: `${side === "bottom" ? "top" : "bottom"} ${align === "start" ? "left" : "right"}` }}
          className={cx(
            "absolute z-40 overflow-y-auto overflow-x-hidden overscroll-contain rounded-[14px] border border-line bg-raised shadow-pop",
            side === "bottom" ? "top-full mt-1.5" : "bottom-full mb-1.5",
            align === "start" ? "left-0" : "right-0",
            className,
          )}
        >
          {children}
        </motion.div>
      )}
    </AnimatePresence>
  );
}

/** A small chip button used for model / mode pickers. */
export function Chip({
  children,
  onClick,
  active,
  title,
  className,
  disabled,
}: {
  children: ReactNode;
  onClick?: () => void;
  active?: boolean;
  title?: string;
  className?: string;
  /** Shown but not usable; still hoverable, so its `title` can say why (a disabled button gets no pointer events). */
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      data-pop-anchor
      title={title}
      aria-disabled={disabled || undefined}
      data-chip-disabled={disabled || undefined}
      onClick={disabled ? undefined : onClick}
      className={cx(
        "inline-flex h-[28px] shrink-0 items-center gap-1.5 whitespace-nowrap rounded-[8px] px-2 text-small font-medium transition-[background-color,color] duration-150",
        disabled ? "cursor-default text-faint opacity-70" : active ? "bg-press text-fg" : "text-dim hover:bg-hover hover:text-fg",
        className,
      )}
    >
      {children}
    </button>
  );
}

export function Kbd({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <kbd
      className={cx(
        "inline-flex h-[24px] min-w-[20px] items-center justify-center rounded-[6px] border border-line bg-raised px-1 font-mono text-micro font-medium text-dim",
        className,
      )}
    >
      {children}
    </kbd>
  );
}

export function IconButton({
  children,
  onClick,
  title,
  className,
  active,
  disabled,
}: {
  children: ReactNode;
  onClick?: (e: React.MouseEvent) => void;
  title?: string;
  className?: string;
  active?: boolean;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      title={title}
      aria-label={title}
      disabled={disabled}
      onClick={onClick}
      className={cx(
        "inline-flex size-7 shrink-0 items-center justify-center rounded-[8px] text-dim transition-[background-color,color] duration-150",
        "hover:bg-hover hover:text-fg active:bg-press disabled:opacity-40 disabled:hover:bg-transparent",
        active && "bg-[var(--card)] text-fg shadow-[var(--shadow-lift)]",
        className,
      )}
    >
      {children}
    </button>
  );
}

export function Segmented<T extends string>({
  value,
  options,
  onChange,
  size = "md",
}: {
  value: T;
  options: { value: T; label: ReactNode; disabled?: boolean; title?: string }[];
  onChange: (v: T) => void;
  size?: "sm" | "md";
}) {
  const id = useId();
  return (
    <div className={cx("relative inline-flex rounded-[8px] bg-[color-mix(in_oklab,var(--dim)_12%,transparent)] p-[2px]", size === "sm" ? "h-[30px]" : "h-[36px]")}>
      {options.map((o) => {
        const on = o.value === value;
        return (
          <button
            key={o.value}
            type="button"
            title={o.title}
            disabled={o.disabled}
            onClick={() => onChange(o.value)}
            className={cx(
              "relative z-0 flex items-center gap-1.5 rounded-[6px] font-medium transition-colors duration-150 disabled:opacity-40",
              size === "sm" ? "px-2 text-small" : "px-2.5 text-base",
              on ? "text-fg" : "text-dim hover:text-fg",
            )}
          >
            {on && (
              <motion.span
                layoutId={`seg-${id}`}
                layoutDependency={value}
                className="absolute inset-0 -z-10 rounded-[6px] bg-raised shadow-[0_1px_2px_rgb(0_0_0/0.12),0_0_0_0.5px_var(--border)]"
                transition={spring}
              />
            )}
            {o.label}
          </button>
        );
      })}
    </div>
  );
}

export function Button({
  children,
  onClick,
  variant = "ghost",
  className,
  disabled,
  title,
  type = "button",
  ...data
}: {
  children: ReactNode;
  onClick?: () => void;
  variant?: "primary" | "ghost" | "outline" | "danger";
  className?: string;
  disabled?: boolean;
  title?: string;
  type?: "button" | "submit";
  /** `data-*` attributes (hooks for the self-test and styling). */
  [data: `data-${string}`]: string | boolean | undefined;
}) {
  return (
    <button
      {...data}
      type={type}
      title={title}
      disabled={disabled}
      onClick={onClick}
      className={cx(
        "inline-flex h-[34px] shrink-0 items-center justify-center gap-1.5 rounded-[9px] px-3 text-base font-medium transition-[background-color,color,border-color,opacity,transform] duration-150 active:scale-[0.98] disabled:opacity-45 disabled:active:scale-100",
        variant === "primary" && "bg-fg text-bg hover:opacity-85",
        variant === "ghost" && "text-dim hover:bg-hover hover:text-fg",
        variant === "outline" && "border border-line bg-raised text-fg shadow-card hover:border-[color-mix(in_oklab,var(--dim)_45%,var(--border))]",
        variant === "danger" && "bg-err text-white hover:brightness-110",
        className,
      )}
    >
      {children}
    </button>
  );
}

/**
 * "Scroll to bottom" for a timeline the reader has scrolled up in. Floats centred over the bottom edge of the timeline
 * (just above the composer): a small solid pill, just above the composer dock's fade (`.composer-dock`). `fresh`: new output arrived while away (dot + label); `needs`: an approval/question
 * arrived (yellow, "Needs you"). Place it in a zero-height `relative` box right after the scroller.
 */
export function JumpToBottom({ away, fresh, needs, onClick }: { away: boolean; fresh: boolean; needs: boolean; onClick: () => void }) {
  const label = needs ? "Needs you" : fresh ? "New output" : null;
  return (
    <div className="pointer-events-none absolute inset-x-0 bottom-0 z-30 flex justify-center pb-2">
      <button
        type="button"
        onClick={onClick}
        tabIndex={away ? 0 : -1}
        aria-hidden={!away}
        title={label ?? "Scroll to bottom"}
        data-jump-bottom={needs ? "needs" : fresh ? "new" : "idle"}
        className={cx(
          "relative inline-flex h-[30px] items-center gap-1.5 rounded-full border bg-bg px-2.5 text-small font-medium shadow-pop transition-[opacity,transform] duration-200",
          away ? "pointer-events-auto translate-y-0 opacity-100" : "translate-y-1 opacity-0",
          needs ? "border-[color-mix(in_oklab,var(--status-needs)_45%,var(--border))] text-needs-text" : "border-line text-dim hover:text-fg",
        )}
      >
        <IArrowDown size={13} />
        {label}
        {fresh && !needs && <span className="size-[6px] rounded-full bg-running" />}
      </button>
    </div>
  );
}

/** A rounded square with the project's first letter or two, in the project's own colour. */
export function Badge({ project, size = 16 }: { project: string; size?: number }) {
  const name = folderName(project);
  return (
    <span
      aria-hidden
      className="proj-badge flex shrink-0 items-center justify-center rounded-[5px] font-semibold leading-none"
      style={{ width: size, height: size, fontSize: Math.round(size * 0.56), ["--badge-h" as string]: badgeHue(project) }}
      data-project-badge={project}
    >
      {badgeInitials(name)}
    </span>
  );
}
