// A creature (rules in lib/cellMark.ts): a plain circle with a big body looking in from below, and two eyes that show how
// a chat is doing. A project's main agent has the project's creature; a sub-agent (`kid`) has its own body in the
// project's colours. Its body stays inside the circle; what it holds stands in front and may stick out.
//
// While it works it acts out what the agent does (`doing`, lib/activityMood.ts): one file for each
// activity in creature/. Three things keep that from looking like a
// loop: the eyes travel further than the body, so it seems to turn; blinking has its own clock; every creature has its
// own pace. Each moving part is a whole element moved by transform or opacity (cellMark.css), so WebKit hands it to
// the compositor. Between jobs it only breathes and blinks; asleep, failed or `still` it doesn't move; reduced motion
// keeps the faces and drops the movement.
//
// Changes: an activity stays for a moment (`useSteady`), then the creature ducks and comes back up with the next thing
// in its paws; a new state brings its badge in with a small pop.
import { createContext, memo, useContext, useEffect, useMemo, useRef, useState } from "react";
import type { Mood } from "../lib/activityMood";
import { bodyOf, type EyeKind, coloursOf, END_MS, eyesOf, GRID, holdLeft, justEnded, kidOf, markOf, paceOf, strengthOf } from "../lib/cellMark";
import { ACTS } from "./creature";
import "./creature/ends.css";
import { Bit, Layer, Paw, type Act } from "./creature/parts";
import { cx } from "./primitives";
import "./cellMark.css";
import { STATES, type MarkMood } from "../lib/markMood";

/** working: acts out `doing`. needs: eyes wide and a paw up, with the needs-you badge. waiting: awake. new: happy, with
 *  the green badge. done: happy. failed: eyes squeezed shut and a plaster. asleep: faded, eyes closed. Which of them a
 *  chat or a job is in: lib/markMood.ts. */
export type { MarkMood };

/** The project whose colour the sub-agents of this pane wear. */
export const Family = createContext<string>("?");

const seen = new Map<string, { mood: string; ended: number }>();
/** Who has already come up into its circle: each does it once, the first time it is seen. */
const met = new Set<string>();

type Props = { project?: string; kid?: string; size?: number; mood?: MarkMood; doing?: Mood; still?: boolean; className?: string };

export const CellMark = memo(function CellMark({ project, kid, size = 24, mood = "waiting", doing: asked = "other", still, className }: Props) {
  const doing = useSteady(asked);
  const family = useContext(Family);
  const home = project ?? family;
  const mark = useMemo(() => (kid ? kidOf(home, kid) : markOf(home)), [home, kid]);
  const { disc, skin, eye } = useMemo(() => coloursOf(mark), [mark]);
  const { pace, blink } = useMemo(() => paceOf(kid ?? home), [home, kid]);
  const shape = bodyOf(mark.body);
  const { move, squash } = strengthOf(size);
  const cut = Math.max(7, Math.round(size * 0.32));
  const live = mood === "working" && !still;
  const act: Act = live ? ACTS[doing] : {};
  const look = eyesOf(mark.body, act.eyesUpTo);
  const own = { size, eyes: look.at };
  const turn = useTurn(kid, mood);
  const now = still ? null : turn;
  const rests = !still && !now && (mood === "done" || mood === "waiting" || mood === "new");
  // Counts the changes of what it does: each one ducks it once. The states with a move of their own (`useTurn`) don't.
  const face = live ? doing : mood;
  const changes = useRef({ face, n: 0 });
  if (changes.current.face !== face) changes.current = { face, n: changes.current.n + 1 };
  const n = changes.current.n;
  const swaps = n > 0 && !still && (live || mood === "waiting");
  // How a job ended shows on its face; its badge only where there is room for the sign in it.
  const sign = STATES[mood].badge;
  const badge = sign === "needs" || sign === "new" || cut >= 10 ? sign : null;
  const id = kid ?? home;
  const [rises] = useState(() => !still && !met.has(id));
  useEffect(() => void met.add(id), [id]);
  return (
    <span
      aria-hidden
      data-project-mark={kid ? undefined : home}
      data-kid={kid}
      data-mood={mood}
      data-do={live ? doing : undefined}
      className={cx("cm relative inline-flex shrink-0", live && "cm-live", rests && "cm-idle", now && `cm-${now}`, className)}
      style={{ width: size, height: size, ["--cm-disc" as string]: disc, ["--cm-skin" as string]: skin, ["--cm-ink" as string]: eye, ["--cm-k" as string]: move, ["--cm-s" as string]: squash, ["--cm-t" as string]: pace, ["--cm-b" as string]: `${blink}s`, ["--cm-eye-y" as string]: `${((look.y + 0.25) / (GRID + 0.5)) * 100}%` }}
    >
      <span className="cm-disc absolute inset-0">
        <span className={cx("absolute inset-0", rises && "cm-rise")}>
          <span key={n} className={cx("absolute inset-0", swaps && "cm-duck")}>
          <span className="cm-act absolute inset-0">
            <span className="cm-body absolute inset-0">
              <Layer size={size} className="overflow-visible">
                <path d={shape.d} transform={`rotate(${shape.lean} 2.5 2.5)`} fill="var(--mark)" stroke="var(--mark)" strokeWidth={0.24} strokeLinejoin="round" />
              </Layer>
              <span className="cm-gaze absolute inset-0">
                {/* Keyed by the face: a new activity opens its eyes with a blink, which hides the change of movement. */}
                <Layer size={size} key={live ? doing : mood} className="cm-eyes">
                  {look.at.map(([x, y], i) => (
                    <g key={i} transform={`translate(${x} ${y}) rotate(${look.lean}) scale(${size < 30 ? 1.25 : 1})`}>
                      <Eye left={i === 0} mood={mood} kind={shape.eyes} wide={mood === "needs" || !!act.wideEyes} />
                    </g>
                  ))}
                </Layer>
              </span>
            </span>
          </span>
          </span>
        </span>
      </span>
      {/* What it holds moves with it, but in front of the circle. */}
      {(act.Held || now === "cheer" || mood === "needs" || mood === "failed") && (
        <span className="cm-act absolute inset-0">
          {act.Held && (
            <span key={n} className={cx("absolute inset-0", swaps && "cm-bring")}>
              {act.Held(own)}
            </span>
          )}
          {now === "cheer" && [0.05, 3.85].map((x, i) => (
            <Layer key={x} size={size} className={cx("cm-fist cm-fx", i === 1 && "cm-fist-2")}>
              <Paw x={x} y={1.7} />
            </Layer>
          ))}
          {/* It puts its paw up, and keeps it up until you come. */}
          {mood === "needs" && (
            <Layer size={size} className="cm-hand">
              <Paw x={-0.2} y={0.75} />
            </Layer>
          )}
          {mood === "failed" && size >= 22 && (
            <Layer size={size}>
              <Plaster />
            </Layer>
          )}
        </span>
      )}
      {act.Front && (
        <span key={n} className={cx("absolute inset-0", swaps && "cm-bring")}>
          {act.Front(own)}
        </span>
      )}
      {now === "shake" && <Bit className="cm-drop" />}
      {now === "doze" && [0, 1].map((i) => <Bit key={i} className={cx("cm-z", i === 1 && "cm-z-2")} />)}
      {now === "cheer" && [0, 1, 2].map((i) => <Bit key={i} className={`cm-spark cm-spark-${i}`} />)}
      {badge && <Badge key={badge} kind={badge} cut={cut} />}
    </span>
  );
});

/** The state in the corner, as in any list of people: a dot when it is small, with a sign in it when there is room. */
function Badge({ kind, cut }: { kind: "needs" | "new" | "done" | "failed"; cut: number }) {
  const colour = kind === "needs" ? "var(--status-needs)" : kind === "failed" ? "var(--error)" : "var(--status-waiting)";
  const sign = kind === "needs" ? "M5 2.6V5.4M5 7.3V7.35" : kind === "done" ? "M3 5.2L4.4 6.6L7 3.7" : kind === "failed" ? "M3.1 5H6.9" : "";
  return (
    <span className="cm-badge absolute rounded-full" style={{ width: cut, height: cut, right: -cut * 0.1, bottom: -cut * 0.1, background: colour, boxShadow: "0 0 0 2px var(--mark-ground, var(--bg))" }}>
      {cut >= 10 && sign && (
        <svg viewBox="0 0 10 10" className="absolute inset-0 h-full w-full">
          <path d={sign} fill="none" stroke="#fff" strokeWidth={1.5} strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      )}
    </span>
  );
}

/** What it is shown doing: the first activity at once, a later one only when this one had its moment (`holdLeft`). */
function useSteady<T>(asked: T): T {
  const [shown, setShown] = useState(asked);
  const since = useRef(0);
  useEffect(() => {
    if (asked === shown) return;
    const t = setTimeout(() => {
      since.current = Date.now();
      setShown(asked);
    }, holdLeft(since.current, Date.now()));
    return () => clearTimeout(t);
  }, [asked, shown]);
  return shown;
}

/** One eye, drawn round 0,0. */
function Eye({ left, mood, kind, wide }: { left: boolean; mood: MarkMood; kind?: EyeKind; wide: boolean }) {
  const line = { fill: "none", stroke: "var(--mark-eye)", strokeWidth: 0.24, strokeLinecap: "round", strokeLinejoin: "round" } as const;
  if (mood === "asleep") return <path d="M-0.32 0q0.32 0.26 0.64 0" {...line} />;
  if (mood === "done" || mood === "new" || (mood === "waiting" && kind === "wink" && !left)) return <path d="M-0.34 0.16q0.34 -0.52 0.68 0" {...line} />;
  if (mood === "failed") {
    const s = left ? 1 : -1;
    return <path d={`M${-0.22 * s} -0.28L${0.22 * s} 0L${-0.22 * s} 0.28`} {...line} />;
  }
  if (mood === "waiting" && kind === "cool") return <path d="M-0.34 -0.12H0.34A0.34 0.38 0 0 1 -0.34 -0.12Z" fill="var(--mark-eye)" />;
  if (wide) return <ellipse rx={0.33} ry={0.5} fill="var(--mark-eye)" />;
  if (kind === "dots") return <circle r={0.29} fill="var(--mark-eye)" />;
  return <ellipse rx={0.23} ry={0.42} transform={kind === "slant" ? "rotate(14)" : undefined} fill="var(--mark-eye)" />;
}

/** A small plaster on its head: it hurt itself. */
function Plaster() {
  return (
    <g transform="rotate(-24 3.9 1.55)">
      <rect x={3.1} y={1.2} width={1.6} height={0.7} rx={0.3} fill="var(--mark-paw)" stroke="var(--mark-rim)" strokeWidth={0.1} />
      <rect x={3.68} y={1.36} width={0.44} height={0.38} rx={0.1} fill="var(--mark-line)" fillOpacity={0.3} />
    </g>
  );
}

/** What it does once when its state changes, before it is still again; each has its motion in creature/ends.css. */
type Turn = "cheer" | "shake" | "call" | "doze";
const TURN_MS: Record<Turn, number> = { cheer: END_MS, shake: END_MS, call: 1700, doze: 2600 };

function turnOf(was: MarkMood, mood: MarkMood, kid: string | undefined): Turn | null {
  // Its places share one memory of how a sub-agent ended (lib/cellMark.ts), so they show it together.
  if (kid && justEnded(seen, kid, mood, Date.now())) return mood === "failed" ? "shake" : "cheer";
  if (was === mood) return null;
  if (mood === "needs") return "call";
  if (mood === "asleep") return "doze";
  return !kid && was === "working" && mood === "new" ? "cheer" : null;
}

function useTurn(kid: string | undefined, mood: MarkMood): Turn | null {
  const was = useRef(mood);
  const [turn, setTurn] = useState<Turn | null>(null);
  useEffect(() => {
    const next = turnOf(was.current, mood, kid);
    was.current = mood;
    setTurn(next);
    if (!next) return;
    const t = setTimeout(() => setTurn(null), TURN_MS[next]);
    return () => clearTimeout(t);
  }, [kid, mood]);
  return turn;
}
