// A creature (rules in lib/cellMark.ts): a body of melted cells and two eyes that show how a chat is doing. A project's
// main agent has the project's creature; a sub-agent (`kid`) has its own body in the project's colour.
//
// While it works it acts out what the agent does (`doing`, lib/activityMood.ts): one file for each
// activity in creature/. Three things keep that from looking like a
// loop: the eyes travel further than the body, so it seems to turn; blinking has its own clock; every creature has its
// own pace. Each moving part is a whole element moved by transform or opacity (cellMark.css), so WebKit hands it to
// the compositor. A creature that isn't working is still; reduced motion keeps the faces and drops the movement.
import { createContext, memo, useContext, useEffect, useMemo, useRef, useState } from "react";
import type { Mood } from "../lib/activityMood";
import { bodyPath, END_MS, eyesOf, GRID, hasLegs, justEnded, kidOf, markOf, paceOf, strengthOf } from "../lib/cellMark";
import { ACTS } from "./creature";
import "./creature/ends.css";
import { Bit, Layer, Paw, type Act } from "./creature/parts";
import { cx } from "./primitives";
import "./cellMark.css";

/** working: acts out `doing`. needs: eyes wide, with the needs-you dot. waiting: awake. new: awake, with the green dot.
 *  done: happy. failed: eyes squeezed shut. asleep: closed. */
export type MarkMood = "working" | "needs" | "new" | "waiting" | "asleep" | "done" | "failed";

/** The project whose colour the sub-agents of this pane wear. */
export const Family = createContext<string>("?");

const seen = new Map<string, { mood: string; ended: number }>();

type Props = { project?: string; kid?: string; size?: number; mood?: MarkMood; doing?: Mood; still?: boolean; className?: string };

export const CellMark = memo(function CellMark({ project, kid, size = 24, mood = "waiting", doing = "other", still, className }: Props) {
  const family = useContext(Family);
  const home = project ?? family;
  const { body, hue, shade } = useMemo(() => (kid ? kidOf(home, kid) : { ...markOf(home), shade: 0 }), [home, kid]);
  const { pace, blink } = useMemo(() => paceOf(kid ?? home), [home, kid]);
  const legs = hasLegs(body);
  const d = useMemo(() => [bodyPath(body, 0.42, 0.2, legs ? "top" : "all"), legs ? bodyPath(body, 0.42, 0.2, "legs") : ""], [body, legs]);
  const { move, squash } = strengthOf(size);
  const cut = Math.max(7, Math.round(size * 0.32));
  const live = mood === "working" && !still;
  const act: Act = live ? ACTS[doing] : {};
  const eyes = eyesOf(body).map(([x, y]) => [x, Math.min(y, act.eyesUpTo ?? GRID)]);
  const own = { size, legs, eyes };
  const end = useEnding(kid, mood) && !still;
  const cheer = end && mood !== "failed";
  return (
    <span
      aria-hidden
      data-project-mark={kid ? undefined : home}
      data-kid={kid}
      data-mood={mood}
      data-do={live ? doing : undefined}
      className={cx("cm relative inline-flex shrink-0", live && "cm-live", cheer && "cm-cheer", end && !cheer && "cm-shake", className)}
      style={{ width: size, height: size, ["--mark-h" as string]: hue, ["--mark-l" as string]: shade * 0.065, ["--cm-k" as string]: move, ["--cm-s" as string]: squash, ["--cm-sx" as string]: legs ? 0 : squash, ["--cm-waist" as string]: legs ? "77%" : "95%", ["--cm-sink" as string]: legs ? 1 : 0, ["--cm-t" as string]: pace, ["--cm-b" as string]: `${blink}s`, ["--cm-eye-y" as string]: `${((eyes[0][1] + 0.25) / (GRID + 0.5)) * 100}%` }}
    >
      <span className="cm-act absolute inset-0">
        {legs && (
          <Layer size={size}>
            <path d={d[1]} fill="var(--mark)" />
          </Layer>
        )}
        {act.Behind?.(own)}
        <span className="cm-body absolute inset-0">
          <Layer size={size}>
            <path d={d[0]} fill="var(--mark)" />
          </Layer>
          <span className="cm-gaze absolute inset-0">
            {/* Keyed by the face: a new activity opens its eyes with a blink, which hides the change of movement. */}
            <Layer size={size} key={live ? doing : mood} className="cm-eyes">
              {eyes.map(([x, y], i) => (
                <Eye key={x} x={x} y={y} left={i === 0} glint={size >= 20} mood={mood} wide={mood === "needs" || !!act.wideEyes} />
              ))}
            </Layer>
          </span>
        </span>
        {act.Held?.(own)}
        {cheer && [0.05, 3.85].map((x, i) => (
          <Layer key={x} size={size} className={cx("cm-fist cm-fx", i === 1 && "cm-fist-2")}>
            <Paw x={x} y={1.7} />
          </Layer>
        ))}
      </span>
      {act.Front?.(own)}
      {cheer && [0, 1, 2].map((i) => <Bit key={i} className={`cm-spark cm-spark-${i}`} />)}
      {(mood === "needs" || mood === "new") && (
        <span className="absolute rounded-full" style={{ width: cut, height: cut, right: -cut * 0.3, bottom: -cut * 0.2, background: mood === "needs" ? "var(--status-needs)" : "var(--status-waiting)", boxShadow: "0 0 0 2px var(--mark-ground, var(--bg))" }} />
      )}
    </span>
  );
});

function Eye({ x, y, left, glint, mood, wide }: { x: number; y: number; left: boolean; glint: boolean; mood: MarkMood; wide: boolean }) {
  const line = { fill: "none", stroke: "var(--mark-eye)", strokeWidth: 0.27, strokeLinecap: "round", strokeLinejoin: "round" } as const;
  if (mood === "asleep") return <path d={`M${x - 0.34} ${y}q0.34 0.3 0.68 0`} {...line} />;
  if (mood === "done") return <path d={`M${x - 0.36} ${y + 0.16}q0.36 -0.52 0.72 0`} {...line} />;
  if (mood === "failed") {
    const s = left ? 1 : -1;
    return <path d={`M${x - 0.24 * s} ${y - 0.32}L${x + 0.24 * s} ${y}L${x - 0.24 * s} ${y + 0.32}`} {...line} />;
  }
  return (
    <>
      <ellipse cx={x} cy={y} rx={wide ? 0.47 : 0.36} ry={wide ? 0.55 : 0.49} fill="var(--mark-eye)" />
      {glint && <circle cx={x + 0.11} cy={y - 0.2} r={wide ? 0.15 : 0.12} fill="#fff" fillOpacity={0.9} />}
    </>
  );
}

/** True for the moment after the work ended. */
function useEnding(kid: string | undefined, mood: MarkMood): boolean {
  const was = useRef(mood);
  const [on, setOn] = useState(false);
  useEffect(() => {
    const own = !kid && was.current === "working" && mood === "new";
    was.current = mood;
    if (!(kid ? justEnded(seen, kid, mood, Date.now()) : own)) return setOn(false);
    setOn(true);
    const t = setTimeout(() => setOn(false), END_MS);
    return () => clearTimeout(t);
  }, [kid, mood]);
  return on;
}
