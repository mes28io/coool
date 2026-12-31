// A creature (rules in lib/cellMark.ts): a body of melted cells and two eyes that show how a chat is doing. A project's
// main agent has the project's creature; a sub-agent (`kid`) has its own body in the project's colour.
//
// While it works it acts out what the agent does (`doing`, lib/activityMood.ts): it reads line by line, taps with two
// paws while writing, hops while a command runs, looks up while it thinks. Three things keep that from looking like a
// loop: the eyes travel further than the body, so it seems to turn; blinking has its own clock; every creature has its
// own pace. Each moving part is a whole element moved by transform or opacity (cellMark.css), so WebKit hands it to
// the compositor. A creature that isn't working is still; reduced motion keeps the faces and drops the movement.
import { createContext, memo, useContext, useEffect, useMemo, useRef, useState } from "react";
import type { Mood } from "../lib/activityMood";
import { bodyPath, END_MS, eyesOf, GRID, hasLegs, justEnded, kidOf, markOf, paceOf, strengthOf } from "../lib/cellMark";
import { cx } from "./primitives";
import "./cellMark.css";

/** working: acts out `doing`. needs: eyes wide, with the needs-you dot. waiting: awake. new: awake, with the green dot.
 *  done: happy. failed: eyes squeezed shut. asleep: closed. */
export type MarkMood = "working" | "needs" | "new" | "waiting" | "asleep" | "done" | "failed";

/** The project whose colour the sub-agents of this pane wear. */
export const Family = createContext<string>("?");

const VIEW = `-0.25 -0.25 ${GRID + 0.5} ${GRID + 0.5}`;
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
  const typing = live && doing === "write";
  // Low eyes come up while it types, to look over its paws.
  const eyes = eyesOf(body).map(([x, y]) => [x, typing ? Math.min(y, 2.65) : y]);
  const end = useEnding(kid, mood) && !still;
  const cheer = end && mood !== "failed";
  const svg = { viewBox: VIEW, width: size, height: size };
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
          <svg {...svg} className="absolute inset-0">
            <path d={d[1]} fill="var(--mark)" />
          </svg>
        )}
        {/* Behind the keyboard its legs would leave holes to see through. */}
        {typing && legs && (
          <svg {...svg} className="absolute inset-0">
            <rect x={0.95} y={3.6} width={3.1} height={1.1} fill="var(--mark)" />
          </svg>
        )}
        <span className="cm-body absolute inset-0">
          <svg {...svg} className="absolute inset-0">
            <path d={d[0]} fill="var(--mark)" />
          </svg>
          <span className="cm-gaze absolute inset-0">
            {/* Keyed by the face: a new activity opens its eyes with a blink, which hides the change of movement. */}
            <svg {...svg} key={live ? doing : mood} className="cm-eyes absolute inset-0">
              {eyes.map(([x, y], i) => (
                <Eye key={x} x={x} y={y} left={i === 0} glint={size >= 20} mood={mood} wide={mood === "needs" || (live && doing === "search")} />
              ))}
            </svg>
          </span>
        </span>
        {cheer && [0.05, 3.85].map((x, i) => (
          <svg key={x} {...svg} className={cx("cm-fist absolute inset-0", i === 1 && "cm-fist-2")}>
            <Paw x={x} y={1.7} />
          </svg>
        ))}
      </span>
      {/* Not part of the body: the keyboard lies still while it leans. */}
      {typing && (
        <svg {...svg} className="absolute inset-0">
          <rect x={-0.1} y={4.3} width={5.2} height={0.95} rx={0.34} fill="var(--mark-desk)" />
          {size >= 24 && [0.45, 1.3, 2.15, 3, 3.85].map((x) => <rect key={x} x={x} y={4.62} width={0.5} height={0.32} rx={0.12} fill="var(--mark-paw)" fillOpacity={0.45} />)}
        </svg>
      )}
      {typing && [0.55, 3.35].map((x, i) => (
        <svg key={x} {...svg} className={cx("cm-paw absolute inset-0", i === 1 && "cm-paw-2")}>
          <Paw x={x} y={3.75} />
        </svg>
      ))}
      {cheer && [0, 1, 2].map((i) => <span key={i} className={`cm-spark cm-spark-${i} absolute`} />)}
      {typing && [0, 1].map((i) => <span key={i} className={cx("cm-ink absolute", i === 1 && "cm-ink-2")} />)}
      {live && doing === "think" && [0, 1].map((i) => (
        <svg key={i} {...svg} className={cx("cm-thought absolute inset-0", i === 1 && "cm-thought-2")}>
          <rect x={4.35} y={-0.1} width={0.95} height={0.95} rx={0.36} fill="var(--mark)" />
        </svg>
      ))}
      {live && doing === "delegate" && (
        // Its own small box, not a full-size layer: it flies above the creature, where such a layer would cut it off.
        <span className="cm-toss absolute" />
      )}
      {(mood === "needs" || mood === "new") && (
        <span className="absolute rounded-full" style={{ width: cut, height: cut, right: -cut * 0.3, bottom: -cut * 0.2, background: mood === "needs" ? "var(--status-needs)" : "var(--status-waiting)", boxShadow: "0 0 0 2px var(--mark-ground, var(--bg))" }} />
      )}
    </span>
  );
});

function Paw({ x, y }: { x: number; y: number }) {
  return <rect x={x} y={y} width={1.1} height={1.1} rx={0.42} fill="var(--mark-paw)" stroke="var(--mark-eye)" strokeOpacity={0.35} strokeWidth={0.12} />;
}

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
