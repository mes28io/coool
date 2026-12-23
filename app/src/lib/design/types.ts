// The design document as the panel sees it (APP_SPEC "Design panel"). Mirrors crates/core/src/design/model.rs: Rust
// owns the document (ops, layout, instances, undo); the panel renders it and sends ops.

export type Kind = "frame" | "group" | "rect" | "ellipse" | "line" | "text" | "image" | "component" | "instance" | "vector" | "boolean" | "slice" | "variants";

/** A gradient stop. */
export interface Stop {
  at: number;
  color: string;
}
export type PaintType = "solid" | "linear" | "radial" | "angular" | "image";
export type ImageFit = "fill" | "fit" | "crop" | "tile";
export type BlendMode =
  | "normal" | "pass-through" | "multiply" | "screen" | "overlay" | "darken" | "lighten" | "color-dodge" | "color-burn" | "hard-light" | "soft-light" | "difference"
  | "exclusion" | "hue" | "saturation" | "color" | "luminosity";
/** A paint object (Rust `model::Paint`). */
export interface PaintObj {
  type: PaintType;
  /** `#RRGGBB`, `#RRGGBBAA`, `@colourStyle` or `$variable` (solid) */
  color?: string;
  stops?: Stop[];
  /** Gradient handles, fractions of the box: linear start/end; radial and angular centre/edge. */
  from?: [number, number];
  to?: [number, number];
  src?: string;
  fit?: ImageFit;
  /** x, y, w, h as fractions of the picture */
  crop?: [number, number, number, number];
  scale?: number;
  opacity?: number;
  visible?: boolean;
  blend?: BlendMode;
}
/** A paint: a plain colour string, or an object. */
export type Paint = string | PaintObj;
export type StrokeAlign = "inside" | "center" | "outside";
/** A stroke: a paint (its fields, or `color`) with a width and its placement. */
export type Stroke = Omit<PaintObj, "type"> & {
  type?: PaintType;
  width: number;
  align?: StrokeAlign;
  dash?: number[];
  cap?: "butt" | "round" | "square";
  join?: "miter" | "round" | "bevel";
};
export type EffectType = "drop-shadow" | "inner-shadow" | "layer-blur" | "background-blur";
export interface Effect {
  type: EffectType;
  x?: number;
  y?: number;
  blur?: number;
  spread?: number;
  color?: string;
  visible?: boolean;
}
/** A point of a vector path, its bézier handles relative to it. */
export interface PathPt {
  x: number;
  y: number;
  in?: [number, number];
  out?: [number, number];
}
export interface SubPath {
  points: PathPt[];
  closed?: boolean;
}
export interface Grid {
  type: "columns" | "rows" | "grid";
  count?: number;
  size?: number;
  gutter?: number;
  margin?: number;
  align?: "stretch" | "start" | "center" | "end";
  color?: string;
  visible?: boolean;
}
export type Transition = "instant" | "dissolve" | "slide-left" | "slide-right" | "slide-up" | "slide-down" | "push-left" | "push-right";
export interface Link {
  trigger: "click" | "hover" | "drag";
  /** A top-level frame's id, or "back". */
  to: string;
  transition: Transition;
  duration: number;
  easing?: "ease-out" | "ease-in" | "ease-in-out" | "linear" | "spring";
}
export interface ExportSet {
  format: "png" | "jpg" | "svg" | "pdf";
  scale: number;
  suffix?: string;
}
/** A range of a text in code points with its own style. */
export interface Run {
  start: number;
  end: number;
  font?: Font;
  fills?: Paint[];
}
export interface PropDef {
  type: "boolean" | "text" | "instance" | "variant";
  default?: unknown;
  options?: string[];
}
export interface Font {
  family?: string;
  size?: number;
  weight?: number;
  italic?: boolean;
  lineHeight?: number;
  letterSpacing?: number;
  align?: "left" | "center" | "right" | "justify";
  decoration?: "none" | "underline" | "strikethrough";
  case?: "none" | "upper" | "lower" | "title";
  paragraphSpacing?: number;
}
export interface FontR {
  family: string;
  size: number;
  weight: number;
  italic: boolean;
  lineHeight: number;
  letterSpacing: number;
  align: string;
  decoration: string;
  case: string;
  paragraphSpacing: number;
}
export interface Layout {
  dir: "row" | "column";
  gap: number;
  /** top, right, bottom, left */
  padding: [number, number, number, number];
  align: "start" | "center" | "end" | "stretch";
  justify: "start" | "center" | "end" | "between";
  wrap?: boolean;
  /** Between wrapped lines (default: gap). */
  crossGap?: number;
}
export type SizeMode = "fixed" | "hug" | "fill";
export interface Sizing {
  w: SizeMode;
  h: SizeMode;
}
export interface Constraints {
  h: "left" | "right" | "center" | "stretch" | "scale";
  v: "top" | "bottom" | "center" | "stretch" | "scale";
}

export interface DNode {
  type: Kind;
  name?: string;
  parent: string;
  x: number;
  y: number;
  w: number;
  h: number;
  visible?: boolean;
  locked?: boolean;
  opacity?: number;
  /** Degrees, clockwise on screen, about the box centre (x, y, w, h stay the unrotated box); (-180, 180], absent = 0. Children rotate with it. */
  rotation?: number;
  blend?: BlendMode;
  /** Bottom to top. For text, the text colour. */
  fills?: Paint[];
  strokes?: Stroke[];
  radius?: number | [number, number, number, number];
  /** Corner smoothing 0..1. */
  smoothing?: number;
  effects?: Effect[];
  effectStyle?: string;
  clip?: boolean;
  constraints?: Constraints;
  sizing?: Sizing;
  minW?: number;
  maxW?: number;
  minH?: number;
  maxH?: number;
  absolute?: boolean;
  layout?: Layout;
  grids?: Grid[];
  gridStyle?: string;
  text?: string;
  font?: Font;
  textStyle?: string;
  textSize?: "auto-width" | "auto-height" | "fixed";
  list?: "none" | "bullet" | "number";
  runs?: Run[];
  src?: string;
  fit?: "cover" | "contain" | "stretch";
  flip?: boolean;
  /** A vector's paths in its own coordinates. */
  paths?: SubPath[];
  winding?: "nonzero" | "evenodd";
  boolOp?: "union" | "subtract" | "intersect" | "exclude";
  preset?: string;
  component?: string;
  master?: string;
  overrides?: string[];
  /** A component in a variant set: its values. */
  variant?: Record<string, string>;
  /** On a component / variant set: definitions; on an instance: values. */
  props?: Record<string, PropDef | unknown>;
  /** Inside a component: `{text|visible|component: propName}`. */
  bind?: Partial<Record<"text" | "visible" | "component", string>>;
  /** Variable modes chosen here: `{collection: mode}`. */
  modes?: Record<string, string>;
  links?: Link[];
  exports?: ExportSet[];
  children?: string[];
}

export interface Guide {
  axis: "x" | "y";
  at: number;
}
export interface Page {
  id: string;
  name: string;
  children: string[];
  /** The prototype's first frame. */
  start?: string;
  guides?: Guide[];
  /** The canvas colour behind this page's frames; none: the theme's canvas. */
  background?: string;
}
export interface EffectStyle {
  id: string;
  name: string;
  effects: Effect[];
}
export interface GridStyle {
  id: string;
  name: string;
  grids: Grid[];
}
export interface Mode {
  id: string;
  name: string;
}
export interface Var {
  id: string;
  name: string;
  type: "color" | "number" | "string" | "boolean";
  values: Record<string, unknown>;
}
export interface Collection {
  id: string;
  name: string;
  modes: Mode[];
  vars: Var[];
}
export interface Message {
  by: string;
  text: string;
  /** Unix seconds. */
  at: number;
}
/** A comment thread: on a node (x, y inside it) or on a page (x, y on it). */
export interface Comment {
  id: string;
  page: string;
  node?: string;
  x: number;
  y: number;
  resolved?: boolean;
  thread: Message[];
}
export interface ColorStyle {
  id: string;
  name: string;
  value: string;
}
export interface TextStyle {
  id: string;
  name: string;
  font: Font;
}
export interface Styles {
  colors?: ColorStyle[];
  text?: TextStyle[];
  effects?: EffectStyle[];
  grids?: GridStyle[];
}

export interface Doc {
  format: "coool-design";
  version: number;
  pages: Page[];
  styles: Styles;
  variables?: Collection[];
  nodes: Record<string, DNode>;
  comments?: Comment[];
}

/** What a step changed (Rust `ops::Change`): a node, or null when it is gone. */
export interface Change {
  nodes: Record<string, DNode | null>;
  pages?: Page[];
  styles?: Styles;
  variables?: Collection[];
  comments?: Comment[];
}

/** Who made a step. */
export interface Author {
  /** "person" or "agent" */
  kind: "person" | "agent";
  /** "You", "Claude", "Codex", "OpenCode" */
  name: string;
  chat?: number | null;
  provider?: string | null;
  /** The tool call it came from, when the CLI says (which sub-agent of the chat it was). */
  call?: string | null;
}

/** `design-changed`: a step landed (any author), an undo / redo, a measure, or the file changed on disk. */
export interface DesignChanged {
  /** The document's real path. */
  path: string;
  version: number;
  change: Change;
  /** Whole document, when it was reloaded from disk (`change` is then empty). */
  doc?: Doc;
  author?: Author | null;
  label?: string;
  /** "step" | "undo" | "redo" | "measure" | "reload" */
  kind: string;
  canUndo: boolean;
  canRedo: boolean;
  /** Nodes the step created / touched, for the agent outline. */
  touched?: string[];
}

/** One layer of a step still being written (`design_preview`), page coordinates. */
export interface DraftBox {
  id: string;
  parent: string;
  type: Kind;
  name: string;
  x: number;
  y: number;
  w: number;
  h: number;
  radius: number;
  text?: string | null;
  /** Not in the document yet (else an existing layer the step changes). */
  new: boolean;
}
export interface DesignPreview {
  boxes: DraftBox[];
  /** How many of the ops could be laid out. */
  applied: number;
  page: string;
}

/** `design-note`: a write that replaced another author's recent change. */
export interface DesignNote {
  path: string;
  text: string;
}

/** `design_open`'s answer. */
export interface DesignOpened {
  /** Real path. */
  path: string;
  /** Project-relative path, e.g. design/main.coool-design.json */
  rel: string;
  doc: Doc;
  version: number;
  canUndo: boolean;
  canRedo: boolean;
}

/** One of the project's design files (`design_list`). */
export interface DesignFile {
  rel: string;
  name: string;
  modified: number;
}

/** A pin the person dropped: a numbered point (on a node or the canvas) with an optional note. */
export interface Pin {
  n: number;
  node?: string | null;
  /** Page coordinates. */
  x: number;
  y: number;
  note?: string;
}

/** What the panel tells the backend about the person's view (`design_sync`). */
export interface DesignView {
  chat: number;
  cwd: string;
  rel: string;
  page: string;
  selection: string[];
  pins: Pin[];
  /** The visible part of the page, in page coordinates. */
  viewport: { x: number; y: number; w: number; h: number; zoom: number };
}

/** `design-render`: the backend asks the panel's renderer for a PNG. */
export interface DesignRenderAsk {
  req: number;
  cwd: string;
  rel: string;
  node: string;
  scale: number;
  /** Longest side cap in px. */
  max: number;
  /** The picture's format (png when absent). */
  format?: "png" | "jpeg";
}

/** `design-open`: an agent's first design call; the chat's Design panel opens. */
export interface DesignOpenAsk {
  chat: number;
  rel: string;
}

export const PRESETS: { id: string; label: string; w: number; h: number }[] = [
  { id: "iphone", label: "iPhone", w: 402, h: 874 },
  { id: "iphone-se", label: "iPhone SE", w: 375, h: 667 },
  { id: "ipad", label: "iPad", w: 820, h: 1180 },
  { id: "android", label: "Android", w: 412, h: 917 },
  { id: "desktop", label: "Desktop", w: 1440, h: 1024 },
  { id: "laptop", label: "Laptop", w: 1280, h: 832 },
  { id: "watch", label: "Watch", w: 208, h: 248 },
];

/** An op as Rust takes it (crates/core/src/design/ops.rs). */
export type Op = { op: string } & Record<string, unknown>;

/** One of the system's font families (`design_fonts`). */
export interface FontFamily {
  family: string;
  styles: { name: string; postscript: string; weight: number; italic: boolean }[];
}

/** `design-presence`: an agent points at nodes or a page point without changing the file (`design_point`). */
export interface DesignPresence {
  chat: number;
  cwd: string;
  rel: string;
  author: Author;
  /** Page coordinates. */
  x: number;
  y: number;
  ids: string[];
  say?: string | null;
}
