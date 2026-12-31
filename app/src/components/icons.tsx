import type { SVGProps } from "react";
import { AgentMark } from "./AgentMark";
import { parseMcp } from "../lib/toolNames";

/*
 * coool's icon set: original drawings, soft and round.
 * - 16x16 viewBox, 1.5 stroke in currentColor, round caps and joins; about 1px of air inside the box, frames on the
 *   1.75 / 14.25 lines, circles r 6.25 at the centre.
 * - No hard corners: a frame has radius 3.5 (`frame`), a small tile 1.75, and every bend of a drawn line is a curve
 *   (`soft`), arrowheads and chevrons too. A new icon with a bare corner looks like it came from another set.
 * - Two tones, one colour: a closed shape carries a soft fill of the same colour (`tone`), so an icon has a body and
 *   not only an outline. Never a second colour, never a tile behind it. A selected button deepens it (--icon-tone).
 * - Metaphors kept literal and minimal.
 * `?icons=demo` shows every icon: look at it in light and dark after any change here.
 */

type P = SVGProps<SVGSVGElement> & { size?: number };

const base = (size = 16, p: P) => ({
  width: size,
  height: size,
  viewBox: "0 0 16 16",
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 1.5,
  strokeLinecap: "round" as const,
  strokeLinejoin: "round" as const,
  ...p,
});

/** The soft body under the lines: a path, closed, in the icon's own colour. */
const Tone = ({ d }: { d: string }) => <path d={d} fill="currentColor" stroke="none" style={{ opacity: "var(--icon-tone, 0.16)" }} />;
const mk = (d: React.ReactNode, tone?: string) =>
  function Icon({ size, ...p }: P) {
    return (
      <svg {...base(size, p)}>
        {tone && <Tone d={tone} />}
        {d}
      </svg>
    );
  };
/**
 * A line through `pts` ("x y x y …") whose bends are curves: each starts `r` before its corner (at most half a side).
 * `r`: one for all, or one per point. `z`: closed.
 */
function soft(pts: string, r: number | number[] = 1.5, z = false): string {
  const n = pts.trim().split(/\s+/).map(Number);
  const p = Array.from({ length: n.length / 2 }, (_, i) => [n[2 * i], n[2 * i + 1]]);
  const f = (v: number) => +v.toFixed(3);
  const out: string[] = [];
  p.forEach((c, i) => {
    const a = p[i - 1] ?? (z ? p[p.length - 1] : null);
    const b = p[i + 1] ?? (z ? p[0] : null);
    if (!a || !b) return void out.push(`${out.length ? "L" : "M"}${f(c[0])} ${f(c[1])}`);
    const to = (q: number[]) => {
      const len = Math.hypot(q[0] - c[0], q[1] - c[1]);
      const d = Math.min(Array.isArray(r) ? r[i] : r, len / 2) / len;
      return `${f(c[0] + (q[0] - c[0]) * d)} ${f(c[1] + (q[1] - c[1]) * d)}`;
    };
    out.push(`${out.length ? "L" : "M"}${to(a)}Q${f(c[0])} ${f(c[1])} ${to(b)}`);
  });
  return out.join("") + (z ? "z" : "");
}
/** An icon that is one closed soft shape, with its body. */
const solid = (pts: string, r: number | number[], more?: string) => mk(<path d={soft(pts, r, true) + (more ?? "")} />, soft(pts, r, true));

/** Tone paths for the plain shapes. */
const box = (x: number, y: number, w: number, h: number, r = 3.5) => `M${x + r} ${y}h${w - 2 * r}a${r} ${r} 0 01${r} ${r}v${h - 2 * r}a${r} ${r} 0 01${-r} ${r}h${-(w - 2 * r)}a${r} ${r} 0 01${-r} ${-r}v${-(h - 2 * r)}a${r} ${r} 0 01${r} ${-r}z`;
const disc = (cx: number, cy: number, r: number) => `M${cx - r} ${cy}a${r} ${r} 0 10${2 * r} 0a${r} ${r} 0 10${-2 * r} 0z`;

/** A rounded frame, outline only. */
const frame = (x: number, y: number, w: number, h: number, r = 3.5) => <rect x={x} y={y} width={w} height={h} rx={r} />;

/** A filled dot (bullets, the point of "!"). */
const dot = (cx: number, cy: number, r = 0.9) => <circle cx={cx} cy={cy} r={r} fill="currentColor" stroke="none" />;

/* Shapes used twice: as the line and as its body. */
const MOON = "M13.95 9.9a6.2 6.2 0 11-7.8-7.85c.55-.17 1 .43.72.93a4.55 4.55 0 006.15 6.2c.5-.27 1.1.17.93.72z";
const FOLDER = soft("1.75 2.75 6.25 2.75 7.9 4.5 14.25 4.5 14.25 13.25 1.75 13.25", [2.25, 1.2, 1.2, 2.5, 2.75, 2.75], true);
const FLAP = "3.6 6.75 15 6.75 13.2 13.25 1.7 13.25";
const FLAP_R = [2, 1.7, 2, 1.7];
const SHEET = soft("2.75 1.5 8.75 1.5 13.25 6 13.25 14.5 2.75 14.5", [3, 1.3, 1.3, 3, 3], true);
const SPARK = "M7.3 2.1c.2-.8 1.2-.8 1.4 0 .75 2.9 2.3 4.45 5.2 5.2.8.2.8 1.2 0 1.4-2.9.75-4.45 2.3-5.2 5.2-.2.8-1.2.8-1.4 0-.75-2.9-2.3-4.45-5.2-5.2-.8-.2-.8-1.2 0-1.4 2.9-.75 4.45-2.3 5.2-5.2z";
const STACK_TOP = "8 1.5 14.6 5 8 8.5 1.4 5";
const STACK_R = [1.7, 1.1, 1.7, 1.1];
const HOUSE = "M2.25 7.3c0-.75.33-1.45.9-1.92l3.3-2.75a2.42 2.42 0 013.1 0l3.3 2.75c.57.47.9 1.17.9 1.92v3.7a3 3 0 01-3 3h-5.5a3 3 0 01-3-3z";
const BELL = "M8 1.75A4.6 4.6 0 003.4 6.35c0 1.9-.45 2.95-1 3.8-.6.95 0 2 1.1 2h9c1.1 0 1.7-1.05 1.1-2-.55-.85-1-1.9-1-3.8A4.6 4.6 0 008 1.75z";
const SHIELD = "M7.2 1.85a2.3 2.3 0 011.6 0l3.1 1.13c.8.3 1.35 1.05 1.35 1.92v2.85c0 2.95-1.85 5.15-4.5 6.3-.48.2-1.02.2-1.5 0-2.65-1.15-4.5-3.35-4.5-6.3V4.9c0-.87.55-1.62 1.35-1.92z";
const BIN = "M3.65 4.25l.5 7.2a2.6 2.6 0 002.6 2.4h2.5a2.6 2.6 0 002.6-2.4l.5-7.2";
const PLUG = "M4.75 4.75h6.5c.6 0 1 .4 1 1V7.25a4.25 4.25 0 01-8.5 0V5.75c0-.6.4-1 1-1z";

export const IPlus = mk(<path d="M8 2.25v11.5M2.25 8h11.5" />);
export const IClose = mk(<path d="M3.75 3.75l8.5 8.5M12.25 3.75l-8.5 8.5" />);
/** Points right; call sites rotate it. */
export const IChevron = mk(<path d={soft("6 3.5 10.5 8 6 12.5")} />);
export const ISearch = mk(
  <>
    <circle cx="7" cy="7" r="5.25" />
    <path d="M11 11l3.25 3.25" />
  </>, disc(7, 7, 5.25));
export const ITerminal = mk(
  <>
    {frame(1.75, 2.25, 12.5, 11.5)}
    <path d={soft("4.75 6 6.85 8 4.75 10", 0.9) + "M8.75 10.25h2.5"} />
  </>, box(1.75, 2.25, 12.5, 11.5));
export const IActivity = mk(<path d={soft("1.25 8.25 4 8.25 5.85 3 9.5 13 11.35 8.25 14.75 8.25", 1.5)} />);
export const IGrid = mk(
  <>
    {frame(1.75, 1.75, 5, 5, 1.75)}
    {frame(9.25, 1.75, 5, 5, 1.75)}
    {frame(1.75, 9.25, 5, 5, 1.75)}
    {frame(9.25, 9.25, 5, 5, 1.75)}
  </>, box(1.75, 1.75, 5, 5, 1.75) + box(9.25, 9.25, 5, 5, 1.75));
export const ISingle = mk(frame(1.75, 2.25, 12.5, 11.5), box(1.75, 2.25, 12.5, 11.5));
export const ISplitRight = mk(
  <>
    {frame(1.75, 2.25, 12.5, 11.5)}
    <path d="M8 2.25v11.5" />
  </>, "M8 2.25h2.75a3.5 3.5 0 013.5 3.5v4.5a3.5 3.5 0 01-3.5 3.5H8z");
export const ISplitDown = mk(
  <>
    {frame(1.75, 2.25, 12.5, 11.5)}
    <path d="M1.75 8h12.5" />
  </>, "M1.75 8h12.5v2.25a3.5 3.5 0 01-3.5 3.5h-5.5a3.5 3.5 0 01-3.5-3.5z");
export const ISun = mk(
  <>
    <circle cx="8" cy="8" r="3" />
    <path d="M8 1.25v1M8 13.75v1M1.25 8h1M13.75 8h1M3.23 3.23l.7.7M12.07 12.07l.7.7M3.23 12.77l.7-.7M12.07 3.93l.7-.7" />
  </>, disc(8, 8, 3));
export const IMoon = mk(<path d={MOON} />, MOON);
export const IStop = mk(frame(3, 3, 10, 10, 3), box(3, 3, 10, 10, 3));
export const IPlay = solid("4 1.5 14 8 4 14.5", 2.6);
export const IFolder = mk(<path d={FOLDER} />, FOLDER);
export const IFile = mk(<path d={SHEET + soft("8.75 1.75 8.75 6 13 6", 1.75)} />, SHEET);
/** What a chat starts with (the Context panel): a sheet of instructions behind another. */
export const IContext = mk(<path d={"M5.5 1.75h4.75a3 3 0 013 3v5.75" + box(2.75, 4, 7.75, 10.25, 2.5) + "M5.25 7.5h2.75M5.25 10.5h2.75"} />, box(2.75, 4, 7.75, 10.25, 2.5));
export const IGlobe = mk(
  <>
    <circle cx="8" cy="8" r="6.25" />
    {/* One wide pointed lens and the equator, drawn thinner and a touch lighter so the outline leads and it stays calm. */}
    <path d="M8 1.75c-2 2-3 3.9-3 6.25s1 4.25 3 6.25M8 1.75c2 2 3 3.9 3 6.25s-1 4.25-3 6.25M1.75 8h12.5" strokeWidth={1} opacity={0.8} />
  </>, disc(8, 8, 6.25));
/** No network (the sandbox Mac's network is off): the globe's outline, crossed out. */
export const IGlobeOff = mk(
  <>
    <path d="M12.42 12.42A6.25 6.25 0 013.58 3.58M5.1 2.47a6.25 6.25 0 018.43 8.43" />
    <path d="M2.25 2.25l11.5 11.5" />
  </>,
);
/** This computer only (the sandbox Mac's host-only network): the globe's outline around a small house. */
export const IGlobeLocal = mk(
  <>
    <circle cx="8" cy="8" r="6.25" />
    <path d={soft("5.4 8.1 8 5.6 10.6 8.1 10.6 10.9 5.4 10.9", [0.6, 1, 0.6, 1, 1], true)} strokeWidth={1.25} />
  </>,
);
/** iPhone (the right panel's device): a tall rounded frame, the dynamic-island pill drawn thinner and lighter like the globe's lines. */
export const IPhone = mk(
  <>
    {frame(3.75, 1.5, 8.5, 13, 2.75)}
    <path d="M7.25 3.9h1.5" strokeWidth={1.25} opacity={0.8} />
  </>, box(3.75, 1.5, 8.5, 13, 2.75));
/** Mac (a sandbox Mac, coming): a laptop, its screen frame over a wider base line. */
export const IMac = mk(
  <>
    {frame(2.75, 2.5, 10.5, 8.25, 2.5)}
    <path d="M1.75 13.25h12.5" />
  </>, box(2.75, 2.5, 10.5, 8.25, 2.5));
/** 3D (the 3D panel, Davids View): a cube seen from above a corner, its three visible faces' edges meeting in the middle. */
export const ICube = mk(<path d={soft("8 1.5 13.9 4.8 13.9 11.2 8 14.5 2.1 11.2 2.1 4.8", 1.8, true) + soft("2.6 5.1 8 8.1 13.4 5.1", 0.9) + "M8 8.1v6"} />, "M8 8.1l5.6-3.1.3.8v4.4a1.6 1.6 0 01-.9 1.5L8 14.3z");
/** More (a panel's ⋯ menu): three dots in a row. */
export const IMore = mk(<>{dot(3.5, 8, 1)}{dot(8, 8, 1)}{dot(12.5, 8, 1)}</>);
export const ISpark = mk(<path d={SPARK} />, SPARK);
export const IAlert = mk(
  <>
    <circle cx="8" cy="8" r="6.25" />
    <path d="M8 4.25v4.5" />
    {dot(8, 11.25)}
  </>, disc(8, 8, 6.25));
/** About / information: the alert circle turned over (dot on top). */
export const IKeyboard = mk(
  <>
    {frame(1.5, 3.25, 13, 9.5, 3)}
    <path d="M4.5 6.4h.01M7 6.4h.01M9.25 6.4h.01M11.5 6.4h.01M5.25 9.6h5.5" />
  </>, box(1.5, 3.25, 13, 9.5, 3));
export const IInfo = mk(
  <>
    <circle cx="8" cy="8" r="6.25" />
    <path d="M8 7.25v4" />
    {dot(8, 4.75)}
  </>, disc(8, 8, 6.25));
export const ICheck = mk(<path d={soft("2.75 8.4 6.25 12 13.25 4.5", 1.1)} />);
export const IReturn = mk(<path d={"M13.25 3v3.5a3 3 0 01-3 3H3.25" + soft("6.25 6.25 2.75 9.5 6.25 12.75", 1.3)} />);
export const IStack = mk(<path d={soft(STACK_TOP, STACK_R, true) + soft("2 8.1 8 11.4 14 8.1", 1.6) + soft("2 11.2 8 14.5 14 11.2", 1.6)} />, soft(STACK_TOP, STACK_R, true));
export const ICommand = mk(<path d="M5.75 5.75h4.5v4.5h-4.5zM5.75 5.75V3.9A1.95 1.95 0 103.8 5.75h1.95M10.25 5.75V3.9a1.95 1.95 0 111.95 1.85h-1.95M10.25 10.25v1.85a1.95 1.95 0 101.95-1.85h-1.95M5.75 10.25v1.85a1.95 1.95 0 11-1.95-1.85h1.95" />);
/** Settings: two sliders (minimal, as Geist draws settings). */
export const IGear = mk(
  <>
    <path d="M1.75 5h6.5M12.75 5h1.5M1.75 11h1.5M7.75 11h6.5" />
    <circle cx="10.5" cy="5" r="2.25" />
    <circle cx="5.5" cy="11" r="2.25" />
  </>, disc(10.5, 5, 2.25) + disc(5.5, 11, 2.25));
export const IArrowDown = mk(<path d={"M8 2.25V13" + soft("3.75 9 8 13.5 12.25 9", 1.5)} />);
export const IArrowUp = mk(<path d={"M8 13.75V3" + soft("3.75 7 8 2.5 12.25 7", 1.5)} />);

/** Home: a rounded house with a doorway. */
export const IHome = mk(<path d={HOUSE + "M6.25 14v-2.5a1.75 1.75 0 013.5 0V14"} />, HOUSE);
export const IBell = mk(<path d={BELL + "M6.6 14.4c.8.45 2 .45 2.8 0"} />, BELL);
export const ICompose = mk(<path d={"M7.25 2.5h-2a3.5 3.5 0 00-3.5 3.5v4.75a3.5 3.5 0 003.5 3.5H10a3.5 3.5 0 003.5-3.5v-2" + soft("12.1 1.25 14.75 3.9 8.9 9.75 6 10 6.25 7.1", [1.6, 1.6, 0.9, 0.9, 0.9], true)} />, box(1.75, 2.5, 11.75, 11.75));
export const IFolderOpen = mk(<path d={soft("2 11.5 1.75 2.75 6.25 2.75 7.9 4.5 12.75 4.5 12.75 6.75", [0, 2.25, 1.2, 1.2, 2, 0]) + soft(FLAP, FLAP_R, true)} />, soft(FLAP, FLAP_R, true));

export const IGauge = mk(<path d="M3.2 13a6.25 6.25 0 119.6 0M8 9.5l2.6-2.9" />);
export const IBack = mk(<path d={"M13.75 8H3" + soft("7 3.75 2.5 8 7 12.25", 1.5)} />);
export const IForward = mk(<path d={"M2.25 8H13" + soft("9 3.75 13.5 8 9 12.25", 1.5)} />);
/** Open elsewhere (the system browser). */
export const IExternal = mk(<path d={"M6.5 2.5h-1a3.25 3.25 0 00-3.25 3.25v4.75a3.25 3.25 0 003.25 3.25h4.75a3.25 3.25 0 003.25-3.25v-1" + soft("9.5 2.25 13.75 2.25 13.75 6.5", 1.5) + "M13.1 2.9L7.75 8.25"} />);
/** "Open": an arrow leaving up and to the right (Jobs cards). */
export const IArrowUpRight = mk(<path d={"M4 12l7.25-7.25" + soft("5.5 4.25 11.75 4.25 11.75 10.5", 1.75)} />);
/** The "!" of the Needs-you badge, without a frame. */
export const IExclaim = mk(
  <>
    <path d="M8 2v7.75" />
    {dot(8, 13, 1.1)}
  </>,
);
/** A small dropdown caret: a flatter open corner than IChevron, pointing down. */
export const ICaret = mk(<path d={soft("3.75 6 8 10.25 12.25 6", 1.6)} />);
export const IRefresh = mk(<path d={"M13.4 8.6a5.45 5.45 0 11-1.3-4.2" + soft("12.75 1.75 12.75 5 9.5 5", 1.2)} />);

/** The subagent mark (a cube), static, in the parent's colour. Takes the same props as the stroke icons. */
export function IAgent({ size = 14, className }: P) {
  return <AgentMark size={size} state="plain" className={className} />;
}

export function toolIcon(name: string) {
  const mcp = parseMcp(name);
  if (mcp) {
    if (/^davids$/i.test(mcp.server)) return ICube;
    if (!/^coool[-_]device$/i.test(mcp.server)) return IPlug;
    if (mcp.tool === "pilot_run") return IBolt;
    return mcp.tool.startsWith("browser_") ? IGlobe : mcp.tool.startsWith("mac_") ? IMac : IPhone;
  }
  const n = name.toLowerCase();
  if (/(bash|shell|exec|command)/.test(n)) return ITerminal;
  if (/(edit|write|notebook|apply_patch|patch)/.test(n)) return IPencil;
  if (/(read|view)/.test(n)) return IFile;
  if (/(grep|glob|search|find|rg)/.test(n)) return ISearch;
  if (/web|fetch|url/.test(n)) return IGlobe;
  if (/agent|task/.test(n)) return IAgent;
  return IStack;
}

/** Two nodes joined by a fork: checkpoints / branches. */
export const IBranch = mk(
  <>
    <circle cx="4.25" cy="3.75" r="2" />
    <circle cx="11.75" cy="12.25" r="2" />
    <path d="M4.25 5.75v2.5a4 4 0 004 4h1.5" />
  </>, disc(4.25, 3.75, 2) + disc(11.75, 12.25, 2));

export const IList = mk(
  <>
    <path d="M5.75 3.75h8.5M5.75 8h8.5M5.75 12.25h8.5" />
    {dot(2.5, 3.75)}
    {dot(2.5, 8)}
    {dot(2.5, 12.25)}
  </>,
);
/** Asks first: a shield. */
export const IShield = mk(<path d={SHIELD} />, SHIELD);
export const IBolt = solid("9.75 1 2.75 9.25 7.5 9.25 6.25 15 13.25 6.75 8.5 6.75", [1.1, 1.5, 0.8, 1.1, 1.5, 0.8]);

/** A commit: a node on a line. */
export const ICommit = mk(
  <>
    <circle cx="8" cy="8" r="3" />
    <path d="M1.75 8H5M11 8h3.25" />
  </>, disc(8, 8, 3));
/** Changes: a page with a line added and a line taken out (the Changes panel). */
export const IDiff = mk(<path d={SHEET + "M8 5v3.5M6.25 6.75h3.5M6.25 11.25h3.5"} />, SHEET);
/** A pull request: a branch that comes back with an arrowhead into its base. */
export const IPullRequest = mk(
  <>
    <circle cx="4.25" cy="3.75" r="2" />
    <circle cx="4.25" cy="12.25" r="2" />
    <circle cx="11.75" cy="12.25" r="2" />
    <path d={"M4.25 5.75v4.5M11.75 10.25V7a2.75 2.75 0 00-2.75-2.75H8" + soft("9.5 2.25 7.5 4.25 9.5 6.25", 0.9)} />
  </>, disc(4.25, 3.75, 2) + disc(4.25, 12.25, 2) + disc(11.75, 12.25, 2));
/** A deploy: an arrow leaving a base line. */
export const IDeploy = mk(<path d={"M8 10.25V2.75" + soft("4.75 5.5 8 2 11.25 5.5", 1.3) + "M2.25 10v.75a3 3 0 003 3h5.5a3 3 0 003-3V10"} />);
export const ITrash = mk(<path d={"M2.25 4.25h11.5M5.75 4.25V4A2.25 2.25 0 018 1.75 2.25 2.25 0 0110.25 4v.25" + BIN + "M6.6 7.25v3.5M9.4 7.25v3.5"} />, BIN + "z");
/** One job handed to many workers: a node fanning out to three. */
export const IFanout = mk(
  <>
    <circle cx="3.5" cy="8" r="1.75" />
    <path d="M5.25 8h2M7.25 8c0-3 1-4.25 3.5-4.25M7.25 8c0 3 1 4.25 3.5 4.25M7.25 8h3.5" />
    {dot(12.75, 3.75)}
    {dot(12.75, 8)}
    {dot(12.75, 12.25)}
  </>,
);
/** Connections (MCP servers, hooks, plugins): a plug, two prongs over a rounded body and its cord. */
export const IPlug = mk(<path d={"M5.75 1.75v2.75M10.25 1.75v2.75" + PLUG + "M8 11.5v2.75"} />, PLUG);
/** Storage: a drive, a wide frame with its light and a label line. */
export const IDisk = mk(
  <>
    {frame(1.5, 3.75, 13, 8.5, 3)}
    <path d="M4.5 8h3" />
    {dot(11.25, 8)}
  </>, box(1.5, 3.75, 13, 8.5, 3));
/** One file, two agents: two frames offset on the diagonal, overlapping in the middle. */
export const IOverlap = mk(
  <>
    {frame(1.75, 1.75, 8.5, 8.5, 2.75)}
    {frame(5.75, 5.75, 8.5, 8.5, 2.75)}
  </>, box(5.75, 5.75, 4.5, 4.5, 1.75));
/** Time away: a clock face with its hands at ten past. */
export const IClock = mk(
  <>
    <circle cx="8" cy="8" r="6.25" />
    <path d="M8 4.75V8l2.25 1.5" />
  </>, "M8 8V1.75A6.25 6.25 0 0113.4 11.1z");
/** Attach: a paper clip (the composer's attach button). */
export const IClip = mk(<path d="M13.25 7.5l-5.5 5.5a3.18 3.18 0 01-4.5-4.5l5.75-5.75a2.12 2.12 0 013 3l-5.5 5.5a1.06 1.06 0 01-1.5-1.5l5-5" />);
/** A picture: a frame with a sun and a hill. */
/** Zoom in / out: a lens with a plus or a minus. */
/** Fit to the window: four corners pointing out. */
/** Copy: two overlapping sheets. */
export const ICopy = mk(
  <>
    {frame(5.25, 5.25, 9, 9, 2.75)}
    <path d="M10.6 2.75a2.5 2.5 0 00-1.85-1h-4.5a2.5 2.5 0 00-2.5 2.5v4.5c0 .75.4 1.4 1 1.85" />
  </>, box(5.25, 5.25, 9, 9, 2.75));

/** A favourite (pinned) folder: a five-point star, its tips rounded. */
export const IStar = solid("8 1 10.1 5.5 15 6.1 11.4 9.4 12.3 14.3 8 11.9 3.7 14.3 4.6 9.4 1 6.1 5.9 5.5", [1.5, 1, 1.5, 1, 1.5, 1, 1.5, 1, 1.5, 1]);

/** A folder with a plus: New folder. */
export const IFolderPlus = mk(
  <>
    <path d={soft("8 13.25 1.75 13.25 1.75 2.75 6.25 2.75 7.9 4.5 14.25 4.5 14.25 7.75", [0, 2.75, 2.25, 1.2, 1.2, 2.5, 0])} />
    <path d="M12 10v4.5M9.75 12.25h4.5" />
  </>, soft("9 9.5 9 13.25 1.75 13.25 1.75 2.75 6.25 2.75 7.9 4.5 14.25 4.5 14.25 8", [1, 1, 2.75, 2.25, 1.2, 1.2, 2.5, 1], true));
/** Media: two stacked pictures (the Media panel). */
export const IGallery = mk(
  <>
    {frame(4, 1.75, 10.25, 9.25, 2.75)}
    <path d="M1.75 5.5v5.25a3.5 3.5 0 003.5 3.5h5.5" />
    <path d={soft("4.25 9.25 7 6 9.5 8.5 11 7.25 14 9.75", 1.1)} />
  </>, box(4, 1.75, 10.25, 9.25, 2.75));
/** A video: a frame with a play triangle. */
export const IFilm = mk(
  <>
    {frame(1.75, 2.25, 12.5, 11.5)}
    <path d={soft("6.35 4.9 11.1 8 6.35 11.1", 1.2, true)} />
  </>, box(1.75, 2.25, 12.5, 11.5));
/** A sound: a waveform. */
export const IWave = mk(<path d="M1.75 8h1M4.25 5.75v4.5M6.75 3v10M9.25 5v6M11.75 6.5v3M14.25 8h0" />);
/** Pause: two bars. */
export const IPause = mk(<path d="M5.5 3.25v9.5M10.5 3.25v9.5" />);

// ---- Design panel (APP_SPEC "Design panel"): the header button, the tools, the layer types and the inspector ----
/** Design (the panel's button): a square frame open at its corner, a pen nib laid over the gap. */
/** Design (the mode switch, Design mode's empty states): a frame with its four corner handles, as a selected board. */
/** Move tool: a cursor arrow with its tail. */
/** Frame (tool and layer): two vertical and two horizontal lines crossing, like crop marks (on the .75 lines: crisp at 2x). */
/** A circle a little larger than IRect's square, so both read the same size. */
/** Text (tool and layer): a plain capital T. */
/** Pin (the Design panel's note tool): a map pin with a hole. */
/** A group of layers: four rounded corner marks around the box. */
/** A component: four small diamonds in a square. */
/** An instance of a component: one diamond. */
/** Export: a tray with an arrow leaving upward. */
export const IExport = mk(<path d={"M8 10V2.5" + soft("4.75 5.25 8 1.75 11.25 5.25", 1.3) + "M2.25 9.5v1.25a3 3 0 003 3h5.5a3 3 0 003-3V9.5"} />);
/** Layers (the Design panel's list toggle): three stacked sheets. */
export const ILayers = IStack;
/** Sliders: the inspector's toggle. */

// ---- Design mode (APP_SPEC "Design mode"): the mode switch and the tools whose canvas work comes later ----
/** Code (the mode switch): angle brackets around a slash. */
export const ICode = mk(<path d={soft("5 4.25 1.5 8 5 11.75", 1.3) + soft("11 4.25 14.5 8 11 11.75", 1.3) + "M9.2 3L6.8 13"} />);
/** Pen (vector paths): a nib, point down, with its breather hole and the holder's edge above. */
/** Scale (resizing scales what is inside): a small square with an arrow growing out of its corner. */
/** Slice (an export region): a knife. */
/** Comment: a round bubble with a tail at the lower left. */
/** Hand (pan): three fingers and a thumb. */
/** Present: a screen with a play triangle. */

// ---- Design mode's icon set (Figma UI3 style): Lucide path data on a 24 grid, rendered at 16 (14 in the layer rows) ----
/*
 * Lucide (https://lucide.dev), ISC License. Copyright (c) for portions of Lucide are held by Cole Bemis 2013-2022
 * as part of Feather (MIT). All other copyright (c) for Lucide are held by Lucide Contributors 2022.
 * Permission to use, copy, modify, and/or distribute this software for any purpose with or without fee is hereby
 * granted, provided that the above copyright notice and this permission notice appear in all copies.
 * THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES WITH REGARD TO THIS SOFTWARE.
 * Glyphs marked "own" below are drawn on the same grid in Lucide's style (no Lucide match).
 * Rule: viewBox 0 0 24 24, stroke currentColor 2 (as heavy as the 16 grid's), round caps and joins, no fills unless the meaning needs one.
 */
const base24 = (size = 16, p: P) => ({
  width: size,
  height: size,
  viewBox: "0 0 24 24",
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 2,
  strokeLinecap: "round" as const,
  strokeLinejoin: "round" as const,
  "aria-hidden": true as const,
  ...p,
});
const mk24 = (d: React.ReactNode, tone?: string) =>
  function Icon({ size, ...p }: P) {
    return (
      <svg {...base24(size, p)}>
        {tone && <Tone d={tone} />}
        {d}
      </svg>
    );
  };

/** Design (the mode switch): a pen nib, point down, with its breather hole and slit (own). */
export const IDesign = mk24(
  <>
    <path d="M8.1 5.1A2.6 2.6 0 0 1 10.6 3.25h2.8a2.6 2.6 0 0 1 2.5 1.85l2.2 7.4a2.6 2.6 0 0 1-.55 2.45l-4.4 5a1.55 1.55 0 0 1-2.3 0l-4.4-5a2.6 2.6 0 0 1-.55-2.45z" />
    <path d="M12 12v7.5" />
    <circle cx="12" cy="9.5" r="1.5" />
  </>,
);
/** Move: Lucide mouse-pointer-2. */
export const IPointer = mk24(<path d="M4.037 4.688a.495.495 0 0 1 .651-.651l16 6.5a.5.5 0 0 1-.063.947l-6.124 1.58a2 2 0 0 0-1.438 1.435l-1.579 6.126a.5.5 0 0 1-.947.063z" />);
/** Move, solid silhouette (a filled cursor with a hairline outline, the Move tool's own look). */
export const IPointerSolid = (p: P) => (
  <svg {...base24(p.size, { ...p, fill: "currentColor", strokeWidth: 1.25 })}>
    <path d="M4.037 4.688a.495.495 0 0 1 .651-.651l16 6.5a.5.5 0 0 1-.063.947l-6.124 1.58a2 2 0 0 0-1.438 1.435l-1.579 6.126a.5.5 0 0 1-.947.063z" />
  </svg>
);
/** Hand (pan): Lucide hand. */
export const IHand = mk24(<path d="M18 11V6a2 2 0 0 0-2-2a2 2 0 0 0-2 2M14 10V4a2 2 0 0 0-2-2a2 2 0 0 0-2 2v2M10 10.5V6a2 2 0 0 0-2-2a2 2 0 0 0-2 2v8M18 8a2 2 0 1 1 4 0v6a8 8 0 0 1-8 8h-2c-2.8 0-4.5-.86-5.99-2.34l-3.6-3.6a2 2 0 0 1 2.83-2.82L7 15" />);
/** Scale: Lucide scaling. */
export const IScale = mk24(<path d="M11 3H8a5 5 0 0 0-5 5v8a5 5 0 0 0 5 5h8a5 5 0 0 0 5-5v-3M13.5 15H11a2 2 0 0 1-2-2v-2.5M16 3h3a2 2 0 0 1 2 2v3M20.4 3.6L9.6 14.4" />);
/** Frame: Lucide frame, the '#'. */
export const IFrame = mk24(<path d="M22 6H2M22 18H2M6 2v20M18 2v20" />);
/** Slice: Lucide crop. */
export const ISlice = mk24(<path d="M6 2v12a4 4 0 0 0 4 4h12M18 22V10a4 4 0 0 0-4-4H2" />);
/** Rectangle: Lucide square. */
export const IRect = mk24(<rect x="3" y="3" width="18" height="18" rx="5.25" />);
/** Ellipse: Lucide circle. */
export const IEllipse = mk24(<circle cx="12" cy="12" r="9" />);
/** Line: a diagonal (own). */
export const ILine = mk24(<path d="M5 19L19 5" />);
/** Pen (vector): Lucide pen-tool. */
export const IPen = mk24(
  <>
    <path d="M15.707 21.293a1 1 0 0 1-1.414 0l-1.586-1.586a1 1 0 0 1 0-1.414l5.586-5.586a1 1 0 0 1 1.414 0l1.586 1.586a1 1 0 0 1 0 1.414z" />
    <path d="m18 13-1.375-6.874a1 1 0 0 0-.746-.776L3.235 2.028a1 1 0 0 0-1.207 1.207L5.35 15.879a1 1 0 0 0 .776.746L13 18" />
    <path d="m2.3 2.3 7.286 7.286" />
    <circle cx="11" cy="11" r="2" />
  </>,
);
/** Pencil: Lucide pencil. */
export const IPencil = mk24(<path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497zM15 5l4 4" />, "M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z");
/** Text: Lucide type. */
export const IText = mk24(<path d="M12 4v16M4 7.5V7a3 3 0 0 1 3-3h10a3 3 0 0 1 3 3v.5M9 20h6" />);
/** Picture: Lucide image. */
export const IImage = mk24(
  <>
    <rect x="3" y="3" width="18" height="18" rx="5.25" />
    <circle cx="9" cy="9" r="2" />
    <path d="m20.75 14.75-2.836-2.836a2 2 0 0 0-2.828 0L6.6 20.4" />
  </>,
);
/** Pin a note: Lucide map-pin. */
export const IPin = mk24(
  <>
    <path d="M20 10c0 4.993-5.539 10.193-7.399 11.799a1 1 0 0 1-1.202 0C9.539 20.193 4 14.993 4 10a8 8 0 0 1 16 0" />
    <circle cx="12" cy="10" r="3" />
  </>,
);
/** Comment: Lucide message-circle. */
export const IComment = mk24(<path d="M8.4 20.2a9 9 0 1 0-4.6-4.6c.15.4.2.8.1 1.2l-.85 3.2a.8.8 0 0 0 1 1l3.2-.85c.4-.1.8-.1 1.15.05z" />);
/** Group: Lucide group. */
export const IGroup = mk24(
  <>
    <path d="M3 7.5V7a4 4 0 0 1 4-4h.5M16.5 3h.5a4 4 0 0 1 4 4v.5M21 16.5v.5a4 4 0 0 1-4 4h-.5M7.5 21H7a4 4 0 0 1-4-4v-.5" />
    <rect x="7" y="7" width="7" height="5" rx="2" />
    <rect x="10" y="12" width="7" height="5" rx="2" />
  </>,
);
/** Component: four diamonds (own, after Lucide component). */
export const IComponent = mk24(<path d={["12 2 15.5 5.5 12 9 8.5 5.5", "12 15 15.5 18.5 12 22 8.5 18.5", "5.5 8.5 9 12 5.5 15.5 2 12", "18.5 8.5 22 12 18.5 15.5 15 12"].map((d) => soft(d, 1.6, true)).join("")} />);
/** Instance: one diamond outline (own). */
export const IInstance = mk24(<path d={soft("12 2 22 12 12 22 2 12", 4, true)} />);
/** Eye / eye off: Lucide eye, eye-off. */
export const IEye = mk24(
  <>
    <path d="M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0" />
    <circle cx="12" cy="12" r="3" />
  </>,
);
export const IEyeOff = mk24(<path d="M10.733 5.076a10.744 10.744 0 0 1 11.205 6.575 1 1 0 0 1 0 .696 10.747 10.747 0 0 1-1.444 2.49M14.084 14.158a3 3 0 0 1-4.242-4.242M17.479 17.499a10.75 10.75 0 0 1-15.417-5.151 1 1 0 0 1 0-.696 10.75 10.75 0 0 1 4.446-5.143M2 2l20 20" />);
/** Lock / unlock: Lucide lock, lock-open. */
export const ILock = mk24(
  <>
    <rect x="3" y="11" width="18" height="11" rx="4" />
    <path d="M7 11V7a5 5 0 0 1 10 0v4" />
  </>,
);
export const IUnlock = mk24(
  <>
    <rect x="3" y="11" width="18" height="11" rx="4" />
    <path d="M7 11V7a5 5 0 0 1 9.9-1" />
  </>,
);
/** Undo / redo: Lucide undo-2, redo-2. */
export const IUndo = mk24(<path d="M8.5 13.5 4.9 9.9a1.3 1.3 0 0 1 0-1.8l3.6-3.6M4.75 9h9.75a5.5 5.5 0 0 1 5.5 5.5a5.5 5.5 0 0 1-5.5 5.5H11" />);
export const IRedo = mk24(<path d="m15.5 13.5 3.6-3.6a1.3 1.3 0 0 0 0-1.8l-3.6-3.6M19.25 9H9.5A5.5 5.5 0 0 0 4 14.5A5.5 5.5 0 0 0 9.5 20H13" />);
/** Present: Lucide presentation. */
export const IPresent = mk24(<path d="M2 3h20M21 3v9a4 4 0 0 1-4 4H7a4 4 0 0 1-4-4V3M7.5 21l3.6-3.8a1.25 1.25 0 0 1 1.8 0l3.6 3.8" />);
/** Sliders: Lucide sliders-horizontal. */
export const ISliders = mk24(<path d="M10 5H3M12 19H3M14 3v4M16 17v4M21 12h-9M21 19h-5M21 5h-7M8 10v4M8 12H3" />);
/** Sidebar: Lucide panel-left. */
export const ISidebar = mk24(
  <>
    <rect x="3" y="3" width="18" height="18" rx="5.25" />
    <path d="M9 3v18" />
  </>,
  "M9 3h-.75A5.25 5.25 0 003 8.25v7.5A5.25 5.25 0 008.25 21H9z",
);
/** Fit: Lucide maximize. */
export const IFit = mk24(<path d="M8 3a5 5 0 0 0-5 5M21 8a5 5 0 0 0-5-5M3 16a5 5 0 0 0 5 5M16 21a5 5 0 0 0 5-5" />);
/** Zoom: Lucide zoom-in, zoom-out. */
export const IZoomIn = mk24(<path d="M11 3a8 8 0 1 0 0 16 8 8 0 0 0 0-16zM21 21l-4.3-4.3M11 8v6M8 11h6" />);
export const IZoomOut = mk24(<path d="M11 3a8 8 0 1 0 0 16 8 8 0 0 0 0-16zM21 21l-4.3-4.3M8 11h6" />);
/** Align and distribute (own, in Lucide's align-* style). */
export const IAlignLeft = mk24(<><path d="M4 3v18" /><rect x="8" y="6" width="12" height="4" rx="2" /><rect x="8" y="14" width="7" height="4" rx="2" /></>);
export const IAlignHCenter = mk24(<><path d="M12 3v18" /><rect x="5" y="6" width="14" height="4" rx="2" /><rect x="8" y="14" width="8" height="4" rx="2" /></>);
export const IAlignRight = mk24(<><path d="M20 3v18" /><rect x="4" y="6" width="12" height="4" rx="2" /><rect x="9" y="14" width="7" height="4" rx="2" /></>);
export const IAlignTop = mk24(<><path d="M3 4h18" /><rect x="6" y="8" width="4" height="12" rx="2" /><rect x="14" y="8" width="4" height="7" rx="2" /></>);
export const IAlignVCenter = mk24(<><path d="M3 12h18" /><rect x="6" y="5" width="4" height="14" rx="2" /><rect x="14" y="8" width="4" height="8" rx="2" /></>);
export const IAlignBottom = mk24(<><path d="M3 20h18" /><rect x="6" y="4" width="4" height="12" rx="2" /><rect x="14" y="9" width="4" height="7" rx="2" /></>);
export const IDistH = mk24(<><path d="M4 3v18M20 3v18" /><rect x="9" y="7" width="6" height="10" rx="2" /></>);
export const IDistV = mk24(<><path d="M3 4h18M3 20h18" /><rect x="7" y="9" width="10" height="6" rx="2" /></>);

/** A dedicated 8 x 8 caret for split-tool menus: 1.25 stroke, pointing down. */
export function ICaretSmall({ size = 8, ...p }: P) {
  return (
    <svg width={size} height={size} viewBox="0 0 8 8" fill="none" stroke="currentColor" strokeWidth={1.25} strokeLinecap="round" strokeLinejoin="round" aria-hidden {...p}>
      <path d={soft("1.5 3 4 5.5 6.5 3", 0.9)} />
    </svg>
  );
}
/** A 12px disclosure chevron (layer rows, sections): 1.5 stroke, pointing right; rotate it to open. */
export function IDisclosure({ size = 12, ...p }: P) {
  return (
    <svg width={size} height={size} viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth={1.5} strokeLinecap="round" strokeLinejoin="round" aria-hidden {...p}>
      <path d={soft("4.5 2.5 8 6 4.5 9.5", 1.2)} />
    </svg>
  );
}
