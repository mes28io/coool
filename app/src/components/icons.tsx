import type { SVGProps } from "react";
import { AgentMark } from "./AgentMark";
import { parseMcp } from "../lib/toolNames";

/*
 * coool's icon set: original drawings made in the style of Vercel's Geist icons (no Geist paths are copied).
 * Rules inferred from that set and used for every icon here:
 * - 16x16 viewBox, drawn with a 1.5 stroke in currentColor, no fills (except tiny dots, which are filled r=.75-1 circles).
 * - Round ends: round caps and round joins everywhere, as in Geist (soft line ends and corners, never spiky).
 * - Big and quiet: ~1px of air inside the box; frames run on the 1.75 / 14.25 lines, circles are r 6.25 at the centre.
 * - Small corner radii: 1-1.5 on frames, 1 on small tiles; geometry is straight lines, 45-degree diagonals and arcs.
 * - Pixel grid: straight strokes sit on .25 / .75 centre lines so both edges land on whole device pixels at 2x;
 *   symmetric marks (plus, arrows, dividers) stay on the true centre (8) instead.
 * - Two tones, one colour: a closed shape carries a soft fill of the same colour (`tone`), so an icon has a body and
 *   not only an outline. Never a second colour, never a tile behind it. A selected button deepens it (--icon-tone).
 * - Metaphors kept literal and minimal: chevrons are open 90-degree corners, arrows are a shaft + open corner head,
 *   containers (terminal, split, sidebar) are a rounded frame with one divider.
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
/** Tone paths for the plain shapes. */
const box = (x: number, y: number, w: number, h: number, r = 1.5) => `M${x + r} ${y}h${w - 2 * r}a${r} ${r} 0 01${r} ${r}v${h - 2 * r}a${r} ${r} 0 01${-r} ${r}h${-(w - 2 * r)}a${r} ${r} 0 01${-r} ${-r}v${-(h - 2 * r)}a${r} ${r} 0 01${r} ${-r}z`;
const disc = (cx: number, cy: number, r: number) => `M${cx - r} ${cy}a${r} ${r} 0 10${2 * r} 0a${r} ${r} 0 10${-2 * r} 0z`;

/** A filled dot (bullets, the point of "!"). */
const dot = (cx: number, cy: number, r = 0.9) => <circle cx={cx} cy={cy} r={r} fill="currentColor" stroke="none" />;

export const IPlus = mk(<path d="M8 1.75v12.5M1.75 8h12.5" />);
export const IClose = mk(<path d="M3.25 3.25l9.5 9.5M12.75 3.25l-9.5 9.5" />);
/** Points right; call sites rotate it. */
export const IChevron = mk(<path d="M5.75 3.25L10.5 8l-4.75 4.75" />);
export const ISearch = mk(
  <>
    <circle cx="6.75" cy="6.75" r="5" />
    <path d="M10.5 10.5l3.75 3.75" />
  </>, disc(6.75, 6.75, 5));
export const ITerminal = mk(
  <>
    <rect x="1.75" y="2.75" width="12.5" height="10.5" rx="1.5" />
    <path d="M4.75 6l2 2-2 2M8.25 10.25h3" />
  </>, box(1.75, 2.75, 12.5, 10.5));
export const IActivity = mk(<path d="M1 8.25h3l1.75-4.5 3.5 8.5 1.75-4H15" strokeLinejoin="round" />);
export const IGrid = mk(
  <>
    <rect x="1.75" y="1.75" width="4.5" height="4.5" rx="1" />
    <rect x="9.75" y="1.75" width="4.5" height="4.5" rx="1" />
    <rect x="1.75" y="9.75" width="4.5" height="4.5" rx="1" />
    <rect x="9.75" y="9.75" width="4.5" height="4.5" rx="1" />
  </>, box(1.75, 1.75, 4.5, 4.5, 1) + box(9.75, 9.75, 4.5, 4.5, 1));
export const ISingle = mk(<rect x="1.75" y="2.75" width="12.5" height="10.5" rx="1.5" />);
export const ISplitRight = mk(
  <>
    <rect x="1.75" y="2.75" width="12.5" height="10.5" rx="1.5" />
    <path d="M8 2.75v10.5" />
  </>, "M8 2.75h4.75a1.5 1.5 0 011.5 1.5v7.5a1.5 1.5 0 01-1.5 1.5H8z");
export const ISplitDown = mk(
  <>
    <rect x="1.75" y="2.75" width="12.5" height="10.5" rx="1.5" />
    <path d="M1.75 8h12.5" />
  </>, "M1.75 8h12.5v3.75a1.5 1.5 0 01-1.5 1.5h-9.5a1.5 1.5 0 01-1.5-1.5z");
export const ISun = mk(
  <>
    <circle cx="8" cy="8" r="2.75" />
    <path d="M8 1v1.75M8 13.25V15M1 8h1.75M13.25 8H15M3.05 3.05l1.24 1.24M11.71 11.71l1.24 1.24M3.05 12.95l1.24-1.24M11.71 4.29l1.24-1.24" />
  </>, disc(8, 8, 2.75));
export const IMoon = mk(<path d="M14 9.75A6 6 0 016.25 2 6.25 6.25 0 1014 9.75z" />, "M14 9.75A6 6 0 016.25 2 6.25 6.25 0 1014 9.75z");
export const IStop = mk(<rect x="3.75" y="3.75" width="8.5" height="8.5" rx="1.25" />, box(3.75, 3.75, 8.5, 8.5, 1.25));
export const IPlay = mk(<path d="M4.75 2.75v10.5L12.75 8z" />, "M4.75 2.75v10.5L12.75 8z");
export const IFolder = mk(<path d="M1.75 3.75a1 1 0 011-1h3.69l1.5 1.5h5.31a1 1 0 011 1v7a1 1 0 01-1 1H2.75a1 1 0 01-1-1z" />, "M1.75 6.25h12.5v6a1 1 0 01-1 1H2.75a1 1 0 01-1-1z");
export const IFile = mk(<path d="M2.75 1.75h6l4.5 4.5v8H2.75zM8.75 1.75v4.5h4.5" />, "M2.75 1.75h6v4.5h4.5v8H2.75z");
/** What a chat starts with (the Context panel): a sheet of instructions behind another. */
export const IContext = mk(<path d="M4.75 1.75h7.5a1 1 0 011 1v8.5M2.75 4.75a1 1 0 011-1h6.5a1 1 0 011 1v8.5a1 1 0 01-1 1h-6.5a1 1 0 01-1-1zM5.25 7.25h3.5M5.25 9.75h3.5M5.25 12.25h2" />, box(2.75, 3.75, 8.5, 10.5, 1));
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
    <path d="M5.5 8.5L8 6.25l2.5 2.25v2.25h-5z" strokeWidth={1.25} />
  </>,
);
/** iPhone (the right panel's device): a tall rounded frame, the dynamic-island pill drawn thinner and lighter like the globe's lines. */
export const IPhone = mk(
  <>
    <rect x="4.25" y="1.75" width="7.5" height="12.5" rx="2" />
    <path d="M7 3.75h2" strokeWidth={1} opacity={0.8} />
  </>, box(4.25, 1.75, 7.5, 12.5, 2));
/** Mac (a sandbox Mac, coming): a laptop, its screen frame over a wider base line. */
export const IMac = mk(
  <>
    <rect x="3.25" y="2.75" width="9.5" height="8" rx="1.25" />
    <path d="M1.75 12.75h12.5" />
  </>, box(3.25, 2.75, 9.5, 8, 1.25));
/** 3D (the 3D panel, Davids View): a cube seen from above a corner, its three visible faces' edges meeting in the middle. */
export const ICube = mk(<path d="M8 1.75l5.75 3.25v6L8 14.25 2.25 11V5zM2.25 5L8 8.25 13.75 5M8 8.25v6" />, "M8 8.25l5.75-3.25v6L8 14.25z");
/** More (a panel's ⋯ menu): three dots in a row. */
export const IMore = mk(<>{dot(3.5, 8, 1)}{dot(8, 8, 1)}{dot(12.5, 8, 1)}</>);
export const ISpark = mk(<path d="M8 1.75l1.5 4.75 4.75 1.5-4.75 1.5L8 14.25 6.5 9.5 1.75 8 6.5 6.5z" strokeLinejoin="round" />, "M8 1.75l1.5 4.75 4.75 1.5-4.75 1.5L8 14.25 6.5 9.5 1.75 8 6.5 6.5z");
export const IAlert = mk(
  <>
    <circle cx="8" cy="8" r="6.25" />
    <path d="M8 4.25v4.5" />
    {dot(8, 11.25)}
  </>, disc(8, 8, 6.25));
/** About / information: the alert circle turned over (dot on top). */
export const IKeyboard = mk(
  <>
    <rect x="1.75" y="3.75" width="12.5" height="8.5" rx="1.75" />
    <path d="M4.5 6.5h.01M7 6.5h.01M9.5 6.5h.01M11.5 6.5h.01M5 9.5h6" />
  </>,
);
export const IInfo = mk(
  <>
    <circle cx="8" cy="8" r="6.25" />
    <path d="M8 7.25v4" />
    {dot(8, 4.75)}
  </>, disc(8, 8, 6.25));
export const ICheck = mk(<path d="M2.75 8.5L6.25 12l7-7.5" />);
export const IReturn = mk(<path d="M13.25 2.75v5a1.5 1.5 0 01-1.5 1.5H3.25M6.25 6.25l-3 3 3 3" />);
export const IStack = mk(<path d="M8 1.75l6 3.25-6 3.25L2 5zM2 8l6 3.25L14 8M2 11l6 3.25L14 11" />, "M8 1.75l6 3.25-6 3.25L2 5z");
export const ICommand = mk(
  <path d="M5.75 5.75h4.5v4.5h-4.5zM5.75 5.75V4A1.75 1.75 0 104 5.75h1.75M10.25 5.75V4A1.75 1.75 0 1112 5.75h-1.75M10.25 10.25V12A1.75 1.75 0 1012 10.25h-1.75M5.75 10.25V12A1.75 1.75 0 114 10.25h1.75" />,
);
/** Settings: two sliders (minimal, as Geist draws settings). */
export const IGear = mk(
  <>
    <path d="M1.75 5h6.5M12.75 5h1.5M1.75 11h1.5M7.75 11h6.5" />
    <circle cx="10.5" cy="5" r="2.25" />
    <circle cx="5.5" cy="11" r="2.25" />
  </>, disc(10.5, 5, 2.25) + disc(5.5, 11, 2.25));
export const IArrowDown = mk(<path d="M8 1.75V13M3.75 9.25L8 13.5l4.25-4.25" />);
export const IArrowUp = mk(<path d="M8 14.25V3M3.75 6.75L8 2.5l4.25 4.25" />);

/** Home: a rounded house with a doorway. */
export const IHome = mk(<path d="M2.25 7.1a1.5 1.5 0 01.54-1.15l4.25-3.54a1.5 1.5 0 011.92 0l4.25 3.54a1.5 1.5 0 01.54 1.15v5.65a1.5 1.5 0 01-1.5 1.5h-8.5a1.5 1.5 0 01-1.5-1.5zM6.25 14.25v-3a1.75 1.75 0 013.5 0v3" />, "M2.25 7.1a1.5 1.5 0 01.54-1.15l4.25-3.54a1.5 1.5 0 011.92 0l4.25 3.54a1.5 1.5 0 01.54 1.15v5.65a1.5 1.5 0 01-1.5 1.5h-8.5a1.5 1.5 0 01-1.5-1.5z");
export const IBell = mk(<path d="M3.5 6.5a4.5 4.5 0 019 0c0 2.6.65 3.9 1.3 4.7a.65.65 0 01-.5 1.05H2.7a.65.65 0 01-.5-1.05c.65-.8 1.3-2.1 1.3-4.7zM6.5 14.5h3" />, "M3.5 6.5a4.5 4.5 0 019 0c0 2.6.65 3.9 1.3 4.7a.65.65 0 01-.5 1.05H2.7a.65.65 0 01-.5-1.05c.65-.8 1.3-2.1 1.3-4.7z");
export const ICompose = mk(<path d="M7.25 2.75h-4a1.5 1.5 0 00-1.5 1.5v8.5a1.5 1.5 0 001.5 1.5h8.5a1.5 1.5 0 001.5-1.5v-4M11.75 1.75l2.5 2.5L8.5 10H6V7.5z" />, box(1.75, 2.75, 11.5, 11.5));
export const IFolderOpen = mk(<path d="M1.75 13.25v-9.5a1 1 0 011-1h3.69l1.5 1.5h4.31a1 1 0 011 1v2M1.75 13.25l1.75-6h10.75l-1.75 6z" />, "M1.75 13.25l1.75-6h10.75l-1.75 6z");

export const IGauge = mk(<path d="M2.59 12.63a6.25 6.25 0 1110.82 0M8 9.5l2.75-3" />);
export const IBack = mk(<path d="M14.25 8H3M6.75 3.75L2.5 8l4.25 4.25" />);
export const IForward = mk(<path d="M1.75 8H13M9.25 3.75L13.5 8l-4.25 4.25" />);
/** Open elsewhere (the system browser). */
export const IExternal = mk(<path d="M6.75 2.75h-3.5a1 1 0 00-1 1v9a1 1 0 001 1h9a1 1 0 001-1v-3.5M9.25 2.25h4.5v4.5M13.75 2.25l-6 6" />);
/** "Open": an arrow leaving up and to the right (Jobs cards). */
export const IArrowUpRight = mk(<path d="M3.75 12.25l8-8M5.25 4.25h6.5v6.5" />);
/** The "!" of the Needs-you badge, without a frame. */
export const IExclaim = mk(
  <>
    <path d="M8 2v7.75" />
    {dot(8, 13, 1.1)}
  </>,
);
/** A small dropdown caret: a flatter open corner than IChevron, pointing down. */
export const ICaret = mk(<path d="M3.75 6l4.25 4.25L12.25 6" />);
export const IRefresh = mk(<path d="M13.25 8a5.25 5.25 0 11-1.54-3.71M12.25 1.75v3h-3" />);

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
    <circle cx="4.25" cy="3.75" r="1.75" />
    <circle cx="11.75" cy="12.25" r="1.75" />
    <path d="M4.25 5.5v3.25a3.5 3.5 0 003.5 3.5H10" />
  </>, disc(4.25, 3.75, 1.75) + disc(11.75, 12.25, 1.75));

export const IList = mk(
  <>
    <path d="M5.75 3.75h8.5M5.75 8h8.5M5.75 12.25h8.5" />
    {dot(2.5, 3.75)}
    {dot(2.5, 8)}
    {dot(2.5, 12.25)}
  </>,
);
/** Asks first: a shield. */
export const IShield = mk(<path d="M8 1.75l5.25 2v4c0 3.1-2.1 5.4-5.25 6.5-3.15-1.1-5.25-3.4-5.25-6.5v-4z" />, "M8 1.75l5.25 2v4c0 3.1-2.1 5.4-5.25 6.5-3.15-1.1-5.25-3.4-5.25-6.5v-4z");
export const IBolt = mk(<path d="M9.25 1.75l-6 7.5h4.5l-1 5 6-7.5h-4.5z" strokeLinejoin="round" />, "M9.25 1.75l-6 7.5h4.5l-1 5 6-7.5h-4.5z");

/** A commit: a node on a line. */
export const ICommit = mk(
  <>
    <circle cx="8" cy="8" r="2.75" />
    <path d="M1.75 8h3.5M10.75 8h3.5" />
  </>, disc(8, 8, 2.75));
/** Changes: a page with a line added and a line taken out (the Changes panel). */
export const IDiff = mk(
  <>
    <path d="M4 1.75h5.5l3 3v8.5a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-10.5a1 1 0 0 1 1-1Z" />
    <path d="M8 5.5v4M6 7.5h4M6 11.75h4" />
  </>, box(3, 1.75, 9.5, 12.5, 1));
/** A pull request: a branch that comes back with an arrowhead into its base. */
export const IPullRequest = mk(
  <>
    <circle cx="4.25" cy="3.75" r="1.75" />
    <circle cx="4.25" cy="12.25" r="1.75" />
    <circle cx="11.75" cy="12.25" r="1.75" />
    <path d="M4.25 5.5v5M11.75 10.5V6.25a1.5 1.5 0 00-1.5-1.5H7.5M9 3.25L7.5 4.75 9 6.25" />
  </>, disc(4.25, 3.75, 1.75) + disc(4.25, 12.25, 1.75) + disc(11.75, 12.25, 1.75));
/** A deploy: an arrow leaving a base line. */
export const IDeploy = mk(<path d="M8 10.75V2.25M4.75 5.5L8 2.25l3.25 3.25M2.25 10.25v2.5a1 1 0 001 1h9.5a1 1 0 001-1v-2.5" />);
export const ITrash = mk(<path d="M2.25 4.25h11.5M6.25 4.25v-2h3.5v2M3.75 4.25l.75 9.5h7l.75-9.5M6.5 7v4M9.5 7v4" />, "M3.75 4.25l.75 9.5h7l.75-9.5z");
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
export const IPlug = mk(<path d="M5.75 1.75v3M10.25 1.75v3M3.75 4.75h8.5v2a4.25 4.25 0 01-8.5 0zM8 11v3.25" />, "M3.75 4.75h8.5v2a4.25 4.25 0 01-8.5 0z");
/** Storage: a drive, a wide frame with its light and a label line. */
export const IDisk = mk(
  <>
    <rect x="1.75" y="4.25" width="12.5" height="7.5" rx="1.5" />
    <path d="M4.25 8h3.5" />
    {dot(11.25, 8)}
  </>, box(1.75, 4.25, 12.5, 7.5));
/** One file, two agents: two frames offset on the diagonal, overlapping in the middle. */
export const IOverlap = mk(
  <>
    <rect x="1.75" y="1.75" width="8.5" height="8.5" rx="1.25" />
    <rect x="5.75" y="5.75" width="8.5" height="8.5" rx="1.25" />
  </>, box(5.75, 5.75, 4.5, 4.5, 0.5));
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
    <rect x="5.25" y="5.25" width="9" height="9" rx="1.5" />
    <path d="M10.75 2.75v-.25a.75.75 0 00-.75-.75H2.5a.75.75 0 00-.75.75V10a.75.75 0 00.75.75h.25" />
  </>, box(5.25, 5.25, 9, 9));

/** A favourite (pinned) folder: a five-point star, its tips rounded. */
export const IStar = mk(<path d="M8 1.9l1.8 3.75 4.1.55-3 2.85.75 4.1L8 11.15l-3.65 2 .75-4.1-3-2.85 4.1-.55z" />, "M8 1.9l1.8 3.75 4.1.55-3 2.85.75 4.1L8 11.15l-3.65 2 .75-4.1-3-2.85 4.1-.55z");

/** A folder with a plus: New folder. */
export const IFolderPlus = mk(
  <>
    <path d="M14.25 8V5.25a1 1 0 00-1-1H8L6.5 2.5H2.75a1 1 0 00-1 1v8.75a1 1 0 001 1H8" />
    <path d="M12 10.25v4M10 12.25h4" />
  </>,
);
/** Media: two stacked pictures (the Media panel). */
export const IGallery = mk(
  <>
    <rect x="3.75" y="1.75" width="10.5" height="9" rx="1.25" />
    <path d="M1.75 5.25v7.75a1.25 1.25 0 001.25 1.25h8.25" />
    <path d="M3.75 9l2.75-2.5 2.25 2 1.5-1.25 4 3.25" />
  </>,
);
/** A video: a frame with a play triangle. */
export const IFilm = mk(
  <>
    <rect x="1.75" y="2.75" width="12.5" height="10.5" rx="1.5" />
    <path d="M6.5 5.75v4.5l3.75-2.25z" />
  </>,
);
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
export const IExport = mk(<path d="M8 10V1.75M5 4.5l3-2.75 3 2.75M2.75 9v4.25h10.5V9" />);
/** Layers (the Design panel's list toggle): three stacked sheets. */
export const ILayers = mk(<path d="M8 2l6 3.25-6 3.25-6-3.25zM2 8.25l6 3.25 6-3.25M2 11.25L8 14.5l6-3.25" />);
/** Sliders: the inspector's toggle. */

// ---- Design mode (APP_SPEC "Design mode"): the mode switch and the tools whose canvas work comes later ----
/** Code (the mode switch): angle brackets around a slash. */
export const ICode = mk(<path d="M5.25 4.5L1.75 8l3.5 3.5M10.75 4.5L14.25 8l-3.5 3.5M9.25 2.75l-2.5 10.5" />);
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
 * Rule: viewBox 0 0 24 24, stroke currentColor 1.75, round caps and joins, no fills unless the meaning needs one.
 */
const base24 = (size = 16, p: P) => ({
  width: size,
  height: size,
  viewBox: "0 0 24 24",
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 1.75,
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
    <path d="M5.5 14L8.5 3.5h7L18.5 14 12 21.5z" />
    <path d="M12 12.5v9" />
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
export const IScale = mk24(<path d="M12 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7M14 15H9v-5M16 3h5v5M21 3L9 15" />);
/** Frame: Lucide frame, the '#'. */
export const IFrame = mk24(<path d="M22 6H2M22 18H2M6 2v20M18 2v20" />);
/** Slice: Lucide crop. */
export const ISlice = mk24(<path d="M6 2v14a2 2 0 0 0 2 2h14M18 22V8a2 2 0 0 0-2-2H2" />);
/** Rectangle: Lucide square. */
export const IRect = mk24(<rect x="3" y="3" width="18" height="18" rx="2" />);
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
export const IPencil = mk24(<path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497zM15 5l4 4" />);
/** Text: Lucide type. */
export const IText = mk24(<path d="M12 4v16M4 7V5a1 1 0 0 1 1-1h14a1 1 0 0 1 1 1v2M9 20h6" />);
/** Picture: Lucide image. */
export const IImage = mk24(
  <>
    <rect x="3" y="3" width="18" height="18" rx="2" />
    <circle cx="9" cy="9" r="2" />
    <path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21" />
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
export const IComment = mk24(<path d="M7.9 20A9 9 0 1 0 4 16.1L2 22z" />);
/** Group: Lucide group. */
export const IGroup = mk24(
  <>
    <path d="M3 7V5a2 2 0 0 1 2-2h2M17 3h2a2 2 0 0 1 2 2v2M21 17v2a2 2 0 0 1-2 2h-2M7 21H5a2 2 0 0 1-2-2v-2" />
    <rect x="7" y="7" width="7" height="5" rx="1" />
    <rect x="10" y="12" width="7" height="5" rx="1" />
  </>,
);
/** Component: four diamonds (own, after Lucide component). */
export const IComponent = mk24(<path d="M12 2.5l3 3-3 3-3-3zM12 15.5l3 3-3 3-3-3zM5.5 9l3 3-3 3-3-3zM18.5 9l3 3-3 3-3-3z" />);
/** Instance: one diamond outline (own). */
export const IInstance = mk24(<path d="M12 3l9 9-9 9-9-9z" />);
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
    <rect x="3" y="11" width="18" height="11" rx="2" />
    <path d="M7 11V7a5 5 0 0 1 10 0v4" />
  </>,
);
export const IUnlock = mk24(
  <>
    <rect x="3" y="11" width="18" height="11" rx="2" />
    <path d="M7 11V7a5 5 0 0 1 9.9-1" />
  </>,
);
/** Undo / redo: Lucide undo-2, redo-2. */
export const IUndo = mk24(<path d="M9 14 4 9l5-5M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5a5.5 5.5 0 0 1-5.5 5.5H11" />);
export const IRedo = mk24(<path d="m15 14 5-5-5-5M20 9H9.5A5.5 5.5 0 0 0 4 14.5A5.5 5.5 0 0 0 9.5 20H13" />);
/** Present: Lucide presentation. */
export const IPresent = mk24(<path d="M2 3h20M21 3v11a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V3M7 21l5-5 5 5" />);
/** Sliders: Lucide sliders-horizontal. */
export const ISliders = mk24(<path d="M10 5H3M12 19H3M14 3v4M16 17v4M21 12h-9M21 19h-5M21 5h-7M8 10v4M8 12H3" />);
/** Sidebar: Lucide panel-left. */
export const ISidebar = mk24(
  <>
    <rect x="3" y="3" width="18" height="18" rx="2" />
    <path d="M9 3v18" />
  </>,
  "M9 3H5a2 2 0 00-2 2v14a2 2 0 002 2h4z",
);
/** Fit: Lucide maximize. */
export const IFit = mk24(<path d="M8 3H5a2 2 0 0 0-2 2v3M21 8V5a2 2 0 0 0-2-2h-3M3 16v3a2 2 0 0 0 2 2h3M16 21h3a2 2 0 0 0 2-2v-3" />);
/** Zoom: Lucide zoom-in, zoom-out. */
export const IZoomIn = mk24(<path d="M11 3a8 8 0 1 0 0 16 8 8 0 0 0 0-16zM21 21l-4.3-4.3M11 8v6M8 11h6" />);
export const IZoomOut = mk24(<path d="M11 3a8 8 0 1 0 0 16 8 8 0 0 0 0-16zM21 21l-4.3-4.3M8 11h6" />);
/** Align and distribute (own, in Lucide's align-* style). */
export const IAlignLeft = mk24(<><path d="M4 3v18" /><rect x="8" y="6" width="12" height="4" rx="1" /><rect x="8" y="14" width="7" height="4" rx="1" /></>);
export const IAlignHCenter = mk24(<><path d="M12 3v18" /><rect x="5" y="6" width="14" height="4" rx="1" /><rect x="8" y="14" width="8" height="4" rx="1" /></>);
export const IAlignRight = mk24(<><path d="M20 3v18" /><rect x="4" y="6" width="12" height="4" rx="1" /><rect x="9" y="14" width="7" height="4" rx="1" /></>);
export const IAlignTop = mk24(<><path d="M3 4h18" /><rect x="6" y="8" width="4" height="12" rx="1" /><rect x="14" y="8" width="4" height="7" rx="1" /></>);
export const IAlignVCenter = mk24(<><path d="M3 12h18" /><rect x="6" y="5" width="4" height="14" rx="1" /><rect x="14" y="8" width="4" height="8" rx="1" /></>);
export const IAlignBottom = mk24(<><path d="M3 20h18" /><rect x="6" y="4" width="4" height="12" rx="1" /><rect x="14" y="9" width="4" height="7" rx="1" /></>);
export const IDistH = mk24(<><path d="M4 3v18M20 3v18" /><rect x="9" y="7" width="6" height="10" rx="1" /></>);
export const IDistV = mk24(<><path d="M3 4h18M3 20h18" /><rect x="7" y="9" width="10" height="6" rx="1" /></>);

/** A dedicated 8 x 8 caret for split-tool menus: 1.25 stroke, pointing down. */
export function ICaretSmall({ size = 8, ...p }: P) {
  return (
    <svg width={size} height={size} viewBox="0 0 8 8" fill="none" stroke="currentColor" strokeWidth={1.25} strokeLinecap="round" strokeLinejoin="round" aria-hidden {...p}>
      <path d="M1.5 3 4 5.5 6.5 3" />
    </svg>
  );
}
/** A 12px disclosure chevron (layer rows, sections): 1.5 stroke, pointing right; rotate it to open. */
export function IDisclosure({ size = 12, ...p }: P) {
  return (
    <svg width={size} height={size} viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth={1.5} strokeLinecap="round" strokeLinejoin="round" aria-hidden {...p}>
      <path d="M4.5 2.5 8 6 4.5 9.5" />
    </svg>
  );
}
