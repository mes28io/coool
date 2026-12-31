// A project's creature (rules in lib/cellMark.ts): a body of melted cells in the project's colour and two eyes that
// show its chat's state. The only running motion is a transform on whole elements (styles.css `.cm-*`), so WebKit
// hands it to the compositor; reduced motion keeps the faces and drops the movement.
import { memo, useMemo } from "react";
import { bodyPath, eyesOf, GRID, markOf } from "../lib/cellMark";
import { cx } from "./primitives";

/** working: looks around. needs: eyes wide, with the needs-you dot. waiting: awake. new: awake, with the green dot. asleep: closed. */
export type MarkMood = "working" | "needs" | "new" | "waiting" | "asleep";

const VIEW = `-0.25 -0.25 ${GRID + 0.5} ${GRID + 0.5}`;

export const CellMark = memo(function CellMark({ project, size = 24, mood = "waiting", still, className }: { project: string; size?: number; mood?: MarkMood; still?: boolean; className?: string }) {
  const { body, hue } = markOf(project);
  const d = useMemo(() => bodyPath(body), [body]);
  const eyes = eyesOf(body);
  const cut = Math.max(7, Math.round(size * 0.32));
  return (
    <span aria-hidden data-project-mark={project} data-mood={mood} className={cx("cm relative inline-flex shrink-0", mood === "working" && !still && "cm-live", className)} style={{ width: size, height: size, ["--mark-h" as string]: hue }}>
      <svg viewBox={VIEW} width={size} height={size} className="cm-body absolute inset-0">
        <path d={d} fill="var(--mark)" />
      </svg>
      <svg viewBox={VIEW} width={size} height={size} className="cm-eyes absolute inset-0">
        {eyes.map(([x, y]) =>
          mood === "asleep" ? (
            <path key={x} d={`M${x - 0.34} ${y}q0.34 0.3 0.68 0`} fill="none" stroke="var(--mark-eye)" strokeWidth={0.26} strokeLinecap="round" />
          ) : (
            <ellipse key={x} cx={x} cy={y} rx={mood === "needs" ? 0.44 : 0.33} ry={mood === "needs" ? 0.5 : 0.42} fill="var(--mark-eye)" />
          ),
        )}
      </svg>
      {(mood === "needs" || mood === "new") && (
        <span className="absolute rounded-full" style={{ width: cut, height: cut, right: -cut * 0.3, bottom: -cut * 0.2, background: mood === "needs" ? "var(--status-needs)" : "var(--status-waiting)", boxShadow: "0 0 0 2px var(--mark-ground, var(--bg))" }} />
      )}
    </span>
  );
});
