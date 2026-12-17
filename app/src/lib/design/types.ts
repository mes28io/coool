// The design document as the panel sees it (APP_SPEC "Design panel"). Mirrors crates/core/src/design/model.rs: Rust
// owns the document (ops, layout, instances, undo); the panel renders it and sends ops.

export type Kind = "frame" | "group" | "rect" | "ellipse" | "line" | "text" | "image" | "component" | "instance";

export interface Stroke {
  color: string;
  width: number;
}
export interface Shadow {
  x: number;
  y: number;
  blur: number;
  color: string;
}
export interface Font {
  family?: string;
  size?: number;
  weight?: number;
  italic?: boolean;
  lineHeight?: number;
  letterSpacing?: number;
  align?: "left" | "center" | "right" | "justify";
}
export interface FontR {
  family: string;
  size: number;
  weight: number;
  italic: boolean;
  lineHeight: number;
  letterSpacing: number;
  align: string;
}
export interface Layout {
  dir: "row" | "column";
  gap: number;
  /** top, right, bottom, left */
  padding: [number, number, number, number];
  align: "start" | "center" | "end" | "stretch";
  justify: "start" | "center" | "end" | "between";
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
  /** `#RRGGBB`, `#RRGGBBAA` or `@<colour style id>` */
  fill?: string;
  stroke?: Stroke;
  radius?: number | [number, number, number, number];
  shadow?: Shadow;
  clip?: boolean;
  constraints?: Constraints;
  sizing?: Sizing;
  absolute?: boolean;
  layout?: Layout;
  text?: string;
  font?: Font;
  textStyle?: string;
  textSize?: "auto-width" | "auto-height" | "fixed";
  src?: string;
  fit?: "cover" | "contain" | "stretch";
  flip?: boolean;
  preset?: string;
  component?: string;
  master?: string;
  overrides?: string[];
  children?: string[];
}

export interface Page {
  id: string;
  name: string;
  children: string[];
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
}

export interface Doc {
  format: "coool-design";
  version: number;
  pages: Page[];
  styles: Styles;
  nodes: Record<string, DNode>;
}

/** What a step changed (Rust `ops::Change`): a node, or null when it is gone. */
export interface Change {
  nodes: Record<string, DNode | null>;
  pages?: Page[];
  styles?: Styles;
}

/** Who made a step. */
export interface Author {
  /** "person" or "agent" */
  kind: "person" | "agent";
  /** "You", "Claude", "Codex", "OpenCode" */
  name: string;
  chat?: number | null;
  provider?: string | null;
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
