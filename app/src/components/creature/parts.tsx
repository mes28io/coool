// What every activity of a creature is made of (CellMark.tsx draws the body; one file here per activity).
import type { ReactNode } from "react";
import { GRID } from "../../lib/cellMark";
import { cx } from "../primitives";

export interface ActProps {
  /** The creature's size in px. Under 24 leave fine detail out: it only blurs. */
  size: number;
  /** It stands on legs (gaps in its lowest row). */
  legs: boolean;
  /** The centres of its two eyes, in cells. */
  eyes: number[][];
}

/** How a creature acts out one activity. Its motion is in the .css of the same name, under `.cm-live[data-do="…"]`. */
export interface Act {
  /** Moves with the body, drawn behind it. */
  Behind?: (p: ActProps) => ReactNode;
  /** Moves with the body, drawn in front of it. */
  Held?: (p: ActProps) => ReactNode;
  /** Stands in the room, in front of the creature: it doesn't lean or squash with it. */
  Front?: (p: ActProps) => ReactNode;
  /** Eyes lower than this come up to it, to look over what is in front. */
  eyesUpTo?: number;
  wideEyes?: boolean;
  /** Its own legs are not drawn: paws are its feet. */
  noLegs?: boolean;
}

const VIEW = `-0.25 -0.25 ${GRID + 0.5} ${GRID + 0.5}`;

/**
 * One moving part: a full-size layer in the creature's own cells (0 to 5 each way, y down, the floor at 5). Anything
 * drawn outside -0.25 to 5.25 is cut off: what flies out is a `Bit`.
 */
export function Layer({ size, className, children }: { size: number; className?: string; children: ReactNode }) {
  return (
    <svg viewBox={VIEW} width={size} height={size} className={cx("absolute inset-0", className)}>
      {children}
    </svg>
  );
}

/** A small rounded cell of its own, placed by its class (left, top, width, height in %): may fly outside. */
export function Bit({ className }: { className: string }) {
  return <span className={cx("cm-bit cm-fx absolute", className)} />;
}

export function Paw({ x, y }: { x: number; y: number }) {
  return <rect x={x} y={y} width={1.1} height={1.1} rx={0.42} fill="var(--mark-paw)" stroke="var(--mark-eye)" strokeOpacity={0.35} strokeWidth={0.12} />;
}
