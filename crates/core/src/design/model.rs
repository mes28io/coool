//! The design document (APP_SPEC "Design panel"): pages, a flat map of nodes, colour and text styles. Stored as
//! readable JSON (`design/<name>.coool-design.json`) with a fixed field order, defaults left out, whole numbers without
//! `.0`, and short scalar arrays and small objects on one line, so a git diff says what changed.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const FORMAT: &str = "coool-design";
pub const VERSION: u32 = 2;
/// The file name suffix of a design document.
pub const SUFFIX: &str = ".coool-design.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Frame,
    Group,
    Rect,
    Ellipse,
    Line,
    Text,
    Image,
    Component,
    Instance,
    /// A vector path (`paths`).
    Vector,
    /// Its children combined (`boolOp`).
    Boolean,
    /// An export area, never drawn.
    Slice,
    /// A set of components that differ by `variant`.
    Variants,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Frame => "frame",
            Kind::Group => "group",
            Kind::Rect => "rect",
            Kind::Ellipse => "ellipse",
            Kind::Line => "line",
            Kind::Text => "text",
            Kind::Image => "image",
            Kind::Component => "component",
            Kind::Instance => "instance",
            Kind::Vector => "vector",
            Kind::Boolean => "boolean",
            Kind::Slice => "slice",
            Kind::Variants => "variants",
        }
    }
    pub fn parse(s: &str) -> Option<Kind> {
        Some(match s {
            "frame" => Kind::Frame,
            "group" => Kind::Group,
            "rect" | "rectangle" => Kind::Rect,
            "ellipse" | "circle" => Kind::Ellipse,
            "line" => Kind::Line,
            "text" => Kind::Text,
            "image" => Kind::Image,
            "component" => Kind::Component,
            "instance" => Kind::Instance,
            "vector" | "path" => Kind::Vector,
            "boolean" => Kind::Boolean,
            "slice" => Kind::Slice,
            "variants" | "componentSet" | "component-set" => Kind::Variants,
            _ => return None,
        })
    }
    /// Holds children.
    pub fn container(self) -> bool {
        matches!(self, Kind::Frame | Kind::Group | Kind::Component | Kind::Instance | Kind::Boolean | Kind::Variants)
    }
    /// Can lay its children out (auto-layout) and clips by default.
    pub fn framelike(self) -> bool {
        matches!(self, Kind::Frame | Kind::Component | Kind::Instance | Kind::Variants)
    }
}

/// A gradient stop: where (0..1) and the colour there.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Stop {
    #[serde(default)]
    pub at: f64,
    #[serde(default = "black")]
    pub color: String,
}

/// A paint (a fill, or a stroke's paint): solid, linear / radial / angular gradient, or an image. Written as its colour
/// string when it is a plain solid colour.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "PaintRepr", into = "PaintRepr")]
pub struct Paint {
    /// solid, linear, radial, angular, image
    pub kind: String,
    /// `#RRGGBB`, `#RRGGBBAA`, `@colourStyle` or `$variable` (solid).
    pub color: Option<String>,
    pub stops: Vec<Stop>,
    /// Gradient handles as fractions of the box: linear start / end; radial and angular centre / edge.
    pub from: Option<[f64; 2]>,
    pub to: Option<[f64; 2]>,
    /// Image: a project-relative path.
    pub src: Option<String>,
    /// Image: fill (cover, default), fit (contain), crop, tile.
    pub fit: Option<String>,
    /// Image crop: x, y, w, h as fractions of the picture.
    pub crop: Option<[f64; 4]>,
    /// Image tile scale.
    pub scale: Option<f64>,
    pub opacity: f64,
    pub visible: bool,
    pub blend: Option<String>,
}

impl Default for Paint {
    fn default() -> Self {
        Paint { kind: "solid".into(), color: None, stops: vec![], from: None, to: None, src: None, fit: None, crop: None, scale: None, opacity: 1.0, visible: true, blend: None }
    }
}

impl Paint {
    pub fn solid(c: &str) -> Paint {
        Paint { color: Some(c.into()), ..Default::default() }
    }
    /// Just a colour: written as its string.
    pub fn plain(&self) -> bool {
        self.kind == "solid" && self.color.is_some() && self.stops.is_empty() && self.from.is_none() && self.to.is_none() && self.src.is_none() && self.fit.is_none() && self.crop.is_none() && self.scale.is_none() && is_one(&self.opacity) && self.visible && self.blend.is_none()
    }
    /// Every colour string in it.
    pub fn colors_mut(&mut self, f: &mut dyn FnMut(&mut String)) {
        if let Some(c) = self.color.as_mut() {
            f(c);
        }
        for s in &mut self.stops {
            f(&mut s.color);
        }
    }
    pub fn colors(&self) -> Vec<&str> {
        self.color.iter().map(|c| c.as_str()).chain(self.stops.iter().map(|s| s.color.as_str())).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PaintBody {
    #[serde(rename = "type", default = "solid")]
    kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    color: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    stops: Vec<Stop>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    to: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    src: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    crop: Option<[f64; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scale: Option<f64>,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    opacity: f64,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    visible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    blend: Option<String>,
}

impl From<PaintBody> for Paint {
    fn from(b: PaintBody) -> Paint {
        Paint { kind: b.kind, color: b.color, stops: b.stops, from: b.from, to: b.to, src: b.src, fit: b.fit, crop: b.crop, scale: b.scale, opacity: b.opacity, visible: b.visible, blend: b.blend }
    }
}
impl From<Paint> for PaintBody {
    fn from(p: Paint) -> PaintBody {
        PaintBody { kind: p.kind, color: p.color, stops: p.stops, from: p.from, to: p.to, src: p.src, fit: p.fit, crop: p.crop, scale: p.scale, opacity: p.opacity, visible: p.visible, blend: p.blend }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
#[allow(clippy::large_enum_variant)] // only while (de)serializing
enum PaintRepr {
    Color(String),
    Body(PaintBody),
}

impl From<PaintRepr> for Paint {
    fn from(r: PaintRepr) -> Paint {
        match r {
            PaintRepr::Color(c) => Paint::solid(&c),
            PaintRepr::Body(b) => b.into(),
        }
    }
}
impl From<Paint> for PaintRepr {
    fn from(p: Paint) -> PaintRepr {
        if p.plain() { PaintRepr::Color(p.color.unwrap_or_default()) } else { PaintRepr::Body(p.into()) }
    }
}

/// A stroke: a paint with a width, where it sits on the outline, dashes, caps and joins.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "StrokeRepr", into = "StrokeBody")]
pub struct Stroke {
    pub paint: Paint,
    pub width: f64,
    /// inside (default), center, outside
    pub align: String,
    pub dash: Vec<f64>,
    /// butt (default), round, square
    pub cap: Option<String>,
    /// miter (default), round, bevel
    pub join: Option<String>,
}

impl Default for Stroke {
    fn default() -> Self {
        Stroke { paint: Paint::solid("#000000"), width: 1.0, align: "inside".into(), dash: vec![], cap: None, join: None }
    }
}

impl Stroke {
    pub fn solid(c: &str, width: f64) -> Stroke {
        Stroke { paint: Paint::solid(c), width, ..Default::default() }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StrokeBody {
    #[serde(flatten)]
    paint: PaintBody,
    #[serde(default = "one")]
    width: f64,
    #[serde(default = "inside", skip_serializing_if = "is_inside")]
    align: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    dash: Vec<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cap: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    join: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
#[allow(clippy::large_enum_variant)] // only while deserializing
enum StrokeRepr {
    Color(String),
    Body(StrokeBody),
}

impl From<StrokeRepr> for Stroke {
    fn from(r: StrokeRepr) -> Stroke {
        match r {
            StrokeRepr::Color(c) => Stroke::solid(&c, 1.0),
            StrokeRepr::Body(b) => Stroke { paint: b.paint.into(), width: b.width, align: b.align, dash: b.dash, cap: b.cap, join: b.join },
        }
    }
}
impl From<Stroke> for StrokeBody {
    fn from(s: Stroke) -> StrokeBody {
        StrokeBody { paint: s.paint.into(), width: s.width, align: s.align, dash: s.dash, cap: s.cap, join: s.join }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Radius {
    All(f64),
    Corners([f64; 4]),
}

impl Radius {
    pub fn corners(&self) -> [f64; 4] {
        match self {
            Radius::All(r) => [*r; 4],
            Radius::Corners(c) => *c,
        }
    }
}

/// An effect: drop-shadow, inner-shadow, layer-blur, background-blur.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Effect {
    #[serde(rename = "type", default = "drop_shadow")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub x: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub y: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub blur: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub spread: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub visible: bool,
}

impl Effect {
    pub fn shadow(&self) -> bool {
        self.kind.ends_with("shadow")
    }
    /// The shadow colour (default a soft black).
    pub fn color(&self) -> &str {
        self.color.as_deref().unwrap_or("#00000033")
    }
}

/// A point of a vector path in the node's own coordinates, with its bézier handles relative to it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct PathPt {
    pub x: f64,
    pub y: f64,
    #[serde(rename = "in", default, skip_serializing_if = "Option::is_none")]
    pub hin: Option<[f64; 2]>,
    #[serde(rename = "out", default, skip_serializing_if = "Option::is_none")]
    pub hout: Option<[f64; 2]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct SubPath {
    #[serde(default)]
    pub points: Vec<PathPt>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub closed: bool,
}

/// A layout grid: columns, rows or a square grid.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Grid {
    #[serde(rename = "type", default = "columns")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    /// A cell's size (grid), or a column / row's fixed size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub gutter: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub margin: f64,
    /// stretch (default), start, center, end
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub visible: bool,
}

/// A prototype link.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Link {
    /// click (default), hover, drag
    #[serde(default = "click")]
    pub trigger: String,
    /// A top-level frame's id, or `back`.
    pub to: String,
    /// instant, dissolve (default), slide-left, slide-right, slide-up, slide-down, push-left, push-right
    #[serde(default = "dissolve")]
    pub transition: String,
    #[serde(default = "ms300")]
    pub duration: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub easing: Option<String>,
}

/// An export setting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExportSet {
    #[serde(default = "png")]
    pub format: String,
    #[serde(default = "one")]
    pub scale: f64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub suffix: String,
}

/// A range of a text with its own style (code points of `text`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Run {
    pub start: usize,
    pub end: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<Font>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fills: Option<Vec<Paint>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Font {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_height: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub letter_spacing: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<String>,
    /// none, underline, strikethrough
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decoration: Option<String>,
    /// none, upper, lower, title
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub case: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paragraph_spacing: Option<f64>,
}

/// A font with every field known (the node's own fields over its text style's over the defaults).
#[derive(Clone, Debug, PartialEq)]
pub struct FontR {
    pub family: String,
    pub size: f64,
    pub weight: f64,
    pub italic: bool,
    pub line_height: f64,
    pub letter_spacing: f64,
    pub align: String,
    pub decoration: String,
    pub case: String,
    pub paragraph_spacing: f64,
}

pub const DEFAULT_FAMILY: &str = "system-ui";

impl Font {
    /// `self` over `under`.
    pub fn over(&self, under: &Font) -> Font {
        Font {
            family: self.family.clone().or_else(|| under.family.clone()),
            size: self.size.or(under.size),
            weight: self.weight.or(under.weight),
            italic: self.italic.or(under.italic),
            line_height: self.line_height.or(under.line_height),
            letter_spacing: self.letter_spacing.or(under.letter_spacing),
            align: self.align.clone().or_else(|| under.align.clone()),
            decoration: self.decoration.clone().or_else(|| under.decoration.clone()),
            case: self.case.clone().or_else(|| under.case.clone()),
            paragraph_spacing: self.paragraph_spacing.or(under.paragraph_spacing),
        }
    }
    pub fn resolved(&self) -> FontR {
        let size = self.size.unwrap_or(16.0).clamp(1.0, 2000.0);
        FontR {
            family: self.family.clone().unwrap_or_else(|| DEFAULT_FAMILY.into()),
            size,
            weight: self.weight.unwrap_or(400.0),
            italic: self.italic.unwrap_or(false),
            line_height: self.line_height.unwrap_or((size * 1.25).round()),
            letter_spacing: self.letter_spacing.unwrap_or(0.0),
            align: self.align.clone().unwrap_or_else(|| "left".into()),
            decoration: self.decoration.clone().unwrap_or_else(|| "none".into()),
            case: self.case.clone().unwrap_or_else(|| "none".into()),
            paragraph_spacing: self.paragraph_spacing.unwrap_or(0.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Dir {
    #[default]
    Row,
    Column,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Layout {
    #[serde(default)]
    pub dir: Dir,
    #[serde(default)]
    pub gap: f64,
    /// top, right, bottom, left (a single number on input means all four).
    #[serde(default, deserialize_with = "de_padding")]
    pub padding: [f64; 4],
    /// Cross axis: start, center, end, stretch.
    #[serde(default = "start")]
    pub align: String,
    /// Main axis: start, center, end, between.
    #[serde(default = "start")]
    pub justify: String,
    /// Rows (or columns) wrap onto new lines.
    #[serde(default, skip_serializing_if = "is_false")]
    pub wrap: bool,
    /// The gap between wrapped lines (default: `gap`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cross_gap: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Sizing {
    /// fixed, hug, fill
    #[serde(default = "fixed")]
    pub w: String,
    #[serde(default = "fixed")]
    pub h: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Constraints {
    /// left, right, center, stretch, scale
    #[serde(default = "left")]
    pub h: String,
    /// top, bottom, center, stretch, scale
    #[serde(default = "top")]
    pub v: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    #[serde(rename = "type")]
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default)]
    pub parent: String,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default)]
    pub w: f64,
    #[serde(default)]
    pub h: f64,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub visible: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub opacity: f64,
    /// normal, multiply, … ; pass-through (groups' default)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<String>,
    /// Bottom to top.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fills: Vec<Paint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strokes: Vec<Stroke>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<Radius>,
    /// Degrees, clockwise on screen, about the box centre; x/y/w/h stay the unturned box. (-180, 180], 0 = none.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotation: f64,
    /// Corner smoothing 0..1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smoothing: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<Effect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constraints: Option<Constraints>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sizing: Option<Sizing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_w: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_w: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_h: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_h: Option<f64>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub absolute: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<Layout>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grids: Vec<Grid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<Font>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_style: Option<String>,
    /// auto-width (default), auto-height, fixed
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_size: Option<String>,
    /// none, bullet, number
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list: Option<String>,
    /// Mixed styles inside the text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<Run>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
    /// cover (default), contain, stretch
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub flip: bool,
    /// A vector's paths in its own coordinates.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<SubPath>,
    /// nonzero (default), evenodd
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub winding: Option<String>,
    /// A boolean's operation: union, subtract, intersect, exclude.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bool_op: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// An instance's component.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component: Option<String>,
    /// An instance child's node in the component it mirrors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master: Option<String>,
    /// Properties of an instance (child) set here rather than taken from the component.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<String>,
    /// A component in a variant set: its values (`{Size: "sm"}`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub variant: BTreeMap<String, String>,
    /// On a component or variant set: property definitions `{name: {type, default, options?}}`; on an instance: the
    /// values it sets `{name: value}`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub props: BTreeMap<String, Value>,
    /// Inside a component: which of its properties drive this node (`{text|visible|component: prop}`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bind: BTreeMap<String, String>,
    /// Variable modes chosen here for the subtree: `{collection: mode}`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub modes: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Link>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exports: Vec<ExportSet>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<String>,
}

impl Node {
    pub fn new(kind: Kind, parent: &str) -> Node {
        Node { kind, parent: parent.into(), visible: true, opacity: 1.0, ..Default::default() }
    }
    pub fn sizing_w(&self) -> &str {
        self.sizing.as_ref().map(|s| s.w.as_str()).unwrap_or("fixed")
    }
    pub fn sizing_h(&self) -> &str {
        self.sizing.as_ref().map(|s| s.h.as_str()).unwrap_or("fixed")
    }
    pub fn text_size(&self) -> &str {
        self.text_size.as_deref().unwrap_or("auto-width")
    }
    pub fn clips(&self) -> bool {
        self.clip.unwrap_or(self.kind.framelike() && self.kind != Kind::Variants)
    }
    /// The first visible solid fill's colour (`#…`, `@style` or `$var`), the v1 "fill".
    pub fn fill_color(&self) -> Option<&str> {
        self.fills.iter().find(|p| p.visible && p.kind == "solid").and_then(|p| p.color.as_deref())
    }
    /// The first visible stroke.
    pub fn stroke(&self) -> Option<&Stroke> {
        self.strokes.iter().find(|s| s.paint.visible)
    }
    /// Every colour string the node paints with (fills, strokes, effects, runs).
    pub fn colors_mut(&mut self, f: &mut dyn FnMut(&mut String)) {
        for p in &mut self.fills {
            p.colors_mut(f);
        }
        for s in &mut self.strokes {
            s.paint.colors_mut(f);
        }
        for e in &mut self.effects {
            if let Some(c) = e.color.as_mut() {
                f(c);
            }
        }
        for g in &mut self.grids {
            if let Some(c) = g.color.as_mut() {
                f(c);
            }
        }
        for r in &mut self.runs {
            for p in r.fills.iter_mut().flatten() {
                p.colors_mut(f);
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Page {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub children: Vec<String>,
    /// The prototype's first frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guides: Vec<Guide>,
    /// The canvas colour behind this page's frames (#RRGGBB); none: the app theme's canvas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Guide {
    /// x (a vertical line at x = at) or y
    pub axis: String,
    pub at: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct EffectStyle {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub effects: Vec<Effect>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct GridStyle {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub grids: Vec<Grid>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Mode {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Var {
    pub id: String,
    pub name: String,
    /// color, number, string, boolean
    #[serde(rename = "type", default = "color_t")]
    pub kind: String,
    /// By mode id.
    #[serde(default)]
    pub values: BTreeMap<String, Value>,
}

/// A variable collection with its modes (Light / Dark).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Collection {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub modes: Vec<Mode>,
    #[serde(default)]
    pub vars: Vec<Var>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Message {
    pub by: String,
    pub text: String,
    /// Unix seconds.
    #[serde(default)]
    pub at: u64,
}

/// A comment thread on a node (x, y inside it) or on a page (x, y on it).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Comment {
    pub id: String,
    pub page: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub resolved: bool,
    #[serde(default)]
    pub thread: Vec<Message>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct ColorStyle {
    pub id: String,
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct TextStyle {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub font: Font,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Styles {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colors: Vec<ColorStyle>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text: Vec<TextStyle>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<EffectStyle>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grids: Vec<GridStyle>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Doc {
    pub format: String,
    pub version: u32,
    pub pages: Vec<Page>,
    #[serde(default)]
    pub styles: Styles,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<Collection>,
    #[serde(default)]
    pub nodes: BTreeMap<String, Node>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<Comment>,
}

impl Default for Doc {
    fn default() -> Self {
        Doc {
            format: FORMAT.into(),
            version: VERSION,
            pages: vec![Page { id: "page-1".into(), name: "Page 1".into(), ..Default::default() }],
            styles: Styles::default(),
            variables: vec![],
            nodes: BTreeMap::new(),
            comments: vec![],
        }
    }
}

/// Device presets for frames: (id, label, w, h).
pub const PRESETS: &[(&str, &str, f64, f64)] = &[
    ("iphone", "iPhone", 402.0, 874.0),
    ("iphone-se", "iPhone SE", 375.0, 667.0),
    ("ipad", "iPad", 820.0, 1180.0),
    ("android", "Android", 412.0, 917.0),
    ("desktop", "Desktop", 1440.0, 1024.0),
    ("laptop", "Laptop", 1280.0, 832.0),
    ("watch", "Watch", 208.0, 248.0),
];

pub fn preset(id: &str) -> Option<(f64, f64)> {
    PRESETS.iter().find(|p| p.0 == id).map(|p| (p.2, p.3))
}

impl Doc {
    pub fn parse(text: &str) -> Result<Doc, String> {
        let mut v: Value = serde_json::from_str(text).map_err(|e| format!("not a design file: {e}"))?;
        if v["version"].as_u64().is_some_and(|x| x > VERSION as u64) {
            return Err(format!("this design file is version {}, newer than this coool reads ({VERSION}); update coool", v["version"]));
        }
        migrate(&mut v);
        let d: Doc = serde_json::from_value(v).map_err(|e| format!("not a design file: {e}"))?;
        if d.format != FORMAT {
            return Err(format!("not a design file: format is {:?}, expected {FORMAT:?}", d.format));
        }
        if d.version > VERSION {
            return Err(format!("this design file is version {}, newer than this coool reads ({VERSION}); update coool", d.version));
        }
        if d.pages.is_empty() {
            return Err("not a design file: it has no pages".into());
        }
        d.check()?;
        Ok(d)
    }

    /// Structural checks: parents and children agree, no cycles.
    pub fn check(&self) -> Result<(), String> {
        for p in &self.pages {
            for c in &p.children {
                let n = self.nodes.get(c).ok_or_else(|| format!("page {} lists a missing node {c}", p.id))?;
                if n.parent != p.id {
                    return Err(format!("node {c} is on page {} but its parent is {}", p.id, n.parent));
                }
            }
        }
        for g in &self.styles.grids {
            grids_ok(&g.grids).map_err(|e| format!("grid style {}: {e}", g.id))?;
        }
        for (id, n) in &self.nodes {
            numbers_ok(n).map_err(|e| format!("node {id}: {e}"))?;
            if let Some(p) = self.nodes.get(&n.parent) {
                if !p.children.contains(id) {
                    return Err(format!("node {id}'s parent {} doesn't list it", n.parent));
                }
            } else if let Some(p) = self.pages.iter().find(|p| p.id == n.parent) {
                if !p.children.contains(id) {
                    return Err(format!("node {id}'s page {} doesn't list it", p.id));
                }
            } else {
                return Err(format!("node {id} has a missing parent {:?}", n.parent));
            }
            for c in &n.children {
                let cn = self.nodes.get(c).ok_or_else(|| format!("node {id} lists a missing child {c}"))?;
                if cn.parent != *id {
                    return Err(format!("node {id} lists {c}, whose parent is {}", cn.parent));
                }
            }
            // Walk up: a cycle never reaches a page.
            let mut at = n.parent.as_str();
            let mut steps = 0;
            while let Some(p) = self.nodes.get(at) {
                at = p.parent.as_str();
                steps += 1;
                if steps > self.nodes.len() {
                    return Err(format!("node {id} is inside itself"));
                }
            }
        }
        Ok(())
    }

    /// The readable JSON text (see the module's doc).
    pub fn to_text(&self) -> String {
        let v = serde_json::to_value(self).unwrap_or(Value::Null);
        let mut out = String::new();
        write_value(&mut out, &tidy(v), 0);
        out.push('\n');
        out
    }

    pub fn page_of(&self, id: &str) -> Option<&Page> {
        let mut at = id;
        let mut steps = 0;
        loop {
            if let Some(p) = self.pages.iter().find(|p| p.id == at) {
                return Some(p);
            }
            at = &self.nodes.get(at)?.parent;
            steps += 1;
            if steps > self.nodes.len() + 1 {
                return None;
            }
        }
    }

    pub fn is_page(&self, id: &str) -> bool {
        self.pages.iter().any(|p| p.id == id)
    }

    /// The children of a node or page.
    pub fn children_of(&self, id: &str) -> &[String] {
        if let Some(n) = self.nodes.get(id) {
            return &n.children;
        }
        self.pages.iter().find(|p| p.id == id).map(|p| p.children.as_slice()).unwrap_or(&[])
    }

    /// The node's top-left on its page.
    pub fn abs(&self, id: &str) -> (f64, f64) {
        let (mut x, mut y) = (0.0, 0.0);
        let mut at = id;
        let mut steps = 0;
        while let Some(n) = self.nodes.get(at) {
            x += n.x;
            y += n.y;
            at = &n.parent;
            steps += 1;
            if steps > self.nodes.len() {
                break;
            }
        }
        (x, y)
    }

    /// `id` and every node under it, depth first (parents before children).
    pub fn subtree(&self, id: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![id.to_string()];
        while let Some(i) = stack.pop() {
            if let Some(n) = self.nodes.get(&i) {
                for c in n.children.iter().rev() {
                    stack.push(c.clone());
                }
                out.push(i);
            }
        }
        out
    }

    /// Whether `a` is `b` or under it.
    pub fn within(&self, a: &str, b: &str) -> bool {
        let mut at = a;
        let mut steps = 0;
        loop {
            if at == b {
                return true;
            }
            match self.nodes.get(at) {
                Some(n) => at = &n.parent,
                None => return false,
            }
            steps += 1;
            if steps > self.nodes.len() + 1 {
                return false;
            }
        }
    }

    /// The component a node belongs to (itself or an ancestor), if any.
    pub fn component_of(&self, id: &str) -> Option<String> {
        let mut at = id;
        let mut steps = 0;
        while let Some(n) = self.nodes.get(at) {
            if n.kind == Kind::Component {
                return Some(at.to_string());
            }
            at = &n.parent;
            steps += 1;
            if steps > self.nodes.len() {
                break;
            }
        }
        None
    }

    /// A colour (`#…`) for a colour string (`#…`, `@style`, or `$variable` in its collection's first mode).
    pub fn paint(&self, p: &str) -> Option<String> {
        self.color_at(None, p)
    }

    /// A colour string resolved for the node `at` (whose ancestors choose the variable modes).
    pub fn color_at(&self, at: Option<&str>, p: &str) -> Option<String> {
        self.color_at_depth(at, p, 0)
    }

    /// `color_at` following at most 16 aliases (a hand-made loop `$a` → `$b` → `$a` resolves to nothing).
    fn color_at_depth(&self, at: Option<&str>, p: &str, depth: usize) -> Option<String> {
        if depth > 16 {
            return None;
        }
        if let Some(id) = p.strip_prefix('@') {
            return self.styles.colors.iter().find(|s| s.id == id).map(|s| s.value.clone());
        }
        if let Some(id) = p.strip_prefix('$') {
            let (col, var) = self.variables.iter().find_map(|c| c.vars.iter().find(|v| v.id == id).map(|v| (c, v)))?;
            let mode = at.and_then(|a| self.mode_at(a, &col.id)).or_else(|| col.modes.first().map(|m| m.id.clone()))?;
            let val = var.values.get(&mode).or_else(|| var.values.values().next())?.as_str()?;
            // A variable may alias another (`$other`) or a style.
            return if val.starts_with(['$', '@']) && val != p { self.color_at_depth(at, val, depth + 1) } else { Some(val.to_string()) };
        }
        Some(p.to_string())
    }

    /// A variable whose values lead back to itself through aliases (`$a` → `$b` → `$a`), if any.
    pub fn var_cycle(&self) -> Option<String> {
        let target = |v: &Value| v.as_str().and_then(|s| s.strip_prefix('$')).map(String::from);
        let edges: BTreeMap<String, Vec<String>> = self.variables.iter().flat_map(|c| c.vars.iter()).map(|v| (v.id.clone(), v.values.values().filter_map(target).collect())).collect();
        // Depth-first with colours: 1 on the path, 2 done.
        fn visit(at: &str, edges: &BTreeMap<String, Vec<String>>, state: &mut BTreeMap<String, u8>) -> bool {
            match state.get(at) {
                Some(1) => return true,
                Some(2) => return false,
                _ => {}
            }
            state.insert(at.to_string(), 1);
            for t in edges.get(at).into_iter().flatten() {
                if visit(t, edges, state) {
                    return true;
                }
            }
            state.insert(at.to_string(), 2);
            false
        }
        let mut state = BTreeMap::new();
        edges.keys().find(|k| visit(k, &edges, &mut state)).cloned()
    }

    /// The mode the nearest ancestor (or the node) picks for a collection.
    pub fn mode_at(&self, id: &str, collection: &str) -> Option<String> {
        let mut at = id;
        let mut steps = 0;
        while let Some(n) = self.nodes.get(at) {
            if let Some(m) = n.modes.get(collection) {
                return Some(m.clone());
            }
            at = &n.parent;
            steps += 1;
            if steps > self.nodes.len() {
                break;
            }
        }
        None
    }

    /// The node's effects: its own, else its effect style's.
    pub fn effects_of<'a>(&'a self, n: &'a Node) -> &'a [Effect] {
        if !n.effects.is_empty() {
            return &n.effects;
        }
        n.effect_style.as_deref().and_then(|id| self.styles.effects.iter().find(|s| s.id == id)).map(|s| s.effects.as_slice()).unwrap_or(&[])
    }

    /// The node's layout grids: its own, else its grid style's.
    pub fn grids_of<'a>(&'a self, n: &'a Node) -> &'a [Grid] {
        if !n.grids.is_empty() {
            return &n.grids;
        }
        n.grid_style.as_deref().and_then(|id| self.styles.grids.iter().find(|s| s.id == id)).map(|s| s.grids.as_slice()).unwrap_or(&[])
    }

    /// The node's font with its text style and the defaults under it.
    pub fn font(&self, n: &Node) -> FontR {
        let style = n.text_style.as_deref().and_then(|id| self.styles.text.iter().find(|s| s.id == id)).map(|s| s.font.clone()).unwrap_or_default();
        n.font.clone().unwrap_or_default().over(&style).resolved()
    }
}

/// A colour string is `#RGB`, `#RRGGBB`, `#RRGGBBAA`, `@style` or `$variable`.
pub fn valid_paint(p: &str) -> bool {
    if let Some(id) = p.strip_prefix('@').or_else(|| p.strip_prefix('$')) {
        return valid_id(id);
    }
    let Some(h) = p.strip_prefix('#') else { return false };
    matches!(h.len(), 3 | 6 | 8) && h.chars().all(|c| c.is_ascii_hexdigit())
}

/// Largest coordinate or size a node may have; larger (or not finite) would not survive the file (JSON has no
/// infinity) and nobody draws that far.
pub const MAX_COORD: f64 = 1e7;
/// Largest gap, padding, radius, stroke or shadow size.
pub const MAX_SPACING: f64 = 1e5;

/// Every number of `n` finite and in range, so the file always reads back.
/// Layout grids a canvas can draw and snap to: count 1..1000, size at least 1, gutter and margin in range.
pub fn grids_ok(gs: &[Grid]) -> Result<(), String> {
    for g in gs {
        if g.count.is_some_and(|c| c == 0 || c > 1000) {
            return Err("grids.count is 1 to 1000".into());
        }
        if g.size.is_some_and(|s| !s.is_finite() || !(1.0..=MAX_COORD).contains(&s)) {
            return Err("grids.size is at least 1".into());
        }
        if !g.gutter.is_finite() || !g.margin.is_finite() || g.gutter.abs() > MAX_COORD || g.margin.abs() > MAX_COORD {
            return Err("grids.gutter and margin are out of range".into());
        }
    }
    Ok(())
}

pub fn numbers_ok(n: &Node) -> Result<(), String> {
    grids_ok(&n.grids)?;
    let big = |what: &str, v: f64, max: f64| if v.is_finite() && v.abs() <= max { Ok(()) } else { Err(format!("{what} {v} is out of range (at most {max})")) };
    for (what, v) in [("x", n.x), ("y", n.y), ("w", n.w), ("h", n.h)] {
        big(what, v, MAX_COORD)?;
    }
    big("opacity", n.opacity, 1.0)?;
    if let Some(l) = &n.layout {
        big("layout.gap", l.gap, MAX_SPACING)?;
        for p in l.padding {
            big("layout.padding", p, MAX_SPACING)?;
        }
    }
    for s in &n.strokes {
        big("strokes.width", s.width, MAX_SPACING)?;
        for d in &s.dash {
            big("strokes.dash", *d, MAX_SPACING)?;
        }
    }
    for p in n.fills.iter().chain(n.strokes.iter().map(|s| &s.paint)) {
        big("opacity", p.opacity, 1.0)?;
        for st in &p.stops {
            big("stops.at", st.at, 1.0)?;
        }
        for v in p.from.iter().chain(p.to.iter()).flatten().chain(p.crop.iter().flatten()) {
            big("gradient handle", *v, 1000.0)?;
        }
        if let Some(sc) = p.scale {
            big("scale", sc, 1000.0)?;
        }
    }
    big("rotation", n.rotation, 1e6)?;
    for (what, v) in [("minW", n.min_w), ("maxW", n.max_w), ("minH", n.min_h), ("maxH", n.max_h), ("smoothing", n.smoothing)] {
        if let Some(v) = v {
            big(what, v, MAX_COORD)?;
        }
    }
    for p in &n.paths {
        for pt in &p.points {
            for v in [pt.x, pt.y].into_iter().chain(pt.hin.into_iter().flatten()).chain(pt.hout.into_iter().flatten()) {
                big("path point", v, MAX_COORD)?;
            }
        }
    }
    for g in &n.grids {
        for (what, v) in [("grids.gutter", g.gutter), ("grids.margin", g.margin), ("grids.size", g.size.unwrap_or(0.0))] {
            big(what, v, MAX_SPACING)?;
        }
    }
    for l in &n.links {
        big("links.duration", l.duration, 60_000.0)?;
    }
    if let Some(r) = &n.radius {
        for c in r.corners() {
            big("radius", c, MAX_SPACING)?;
        }
    }
    for e in &n.effects {
        for (what, v) in [("effects.x", e.x), ("effects.y", e.y), ("effects.blur", e.blur), ("effects.spread", e.spread)] {
            big(what, v, MAX_SPACING)?;
        }
    }
    if let Some(f) = &n.font {
        for (what, v) in [("font.size", f.size), ("font.lineHeight", f.line_height), ("font.letterSpacing", f.letter_spacing), ("font.paragraphSpacing", f.paragraph_spacing)] {
            if let Some(v) = v {
                big(what, v, MAX_SPACING)?;
            }
        }
    }
    Ok(())
}

/// Ids people and agents choose: letters, digits, `-` and `_` (instance children add `.`).
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

/// `#RRGGBBAA` → (r, g, b, a 0..1).
pub fn rgba(hex: &str) -> Option<(u8, u8, u8, f64)> {
    let h = hex.strip_prefix('#')?;
    let p = |s: &str| u8::from_str_radix(s, 16).ok();
    match h.len() {
        3 => {
            let d = |i: usize| p(&h[i..i + 1].repeat(2));
            Some((d(0)?, d(1)?, d(2)?, 1.0))
        }
        6 => Some((p(&h[0..2])?, p(&h[2..4])?, p(&h[4..6])?, 1.0)),
        8 => Some((p(&h[0..2])?, p(&h[2..4])?, p(&h[4..6])?, p(&h[6..8])? as f64 / 255.0)),
        _ => None,
    }
}

// ---- the readable JSON ----

/// Whole numbers without `.0`, the rest to two decimals.
fn tidy(v: Value) -> Value {
    match v {
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() => {
                let r = (f * 100.0).round() / 100.0;
                if r.fract() == 0.0 && r.abs() < 1e15 {
                    Value::from(r as i64)
                } else {
                    serde_json::Number::from_f64(r).map(Value::Number).unwrap_or(Value::Null)
                }
            }
            _ => Value::Number(n),
        },
        Value::Array(a) => Value::Array(a.into_iter().map(tidy).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, tidy(v))).collect()),
        v => v,
    }
}

fn scalar(v: &Value) -> bool {
    !matches!(v, Value::Array(_) | Value::Object(_))
}

/// One line: scalar arrays, and objects of up to five scalar fields (a stroke, a font, padding).
fn inline(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.iter().all(scalar) && a.len() <= 8 && a.iter().map(|x| x.to_string().len()).sum::<usize>() < 90,
        Value::Object(o) => o.len() <= 7 && o.values().all(|x| scalar(x) || (matches!(x, Value::Array(a) if a.len() <= 4 && a.iter().all(scalar)))) && v.to_string().len() < 110,
        _ => true,
    }
}

fn write_inline(out: &mut String, v: &Value) {
    match v {
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_inline(out, x);
            }
            out.push(']');
        }
        Value::Object(o) => {
            out.push_str("{ ");
            for (i, (k, x)) in o.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&Value::String(k.clone()).to_string());
                out.push_str(": ");
                write_inline(out, x);
            }
            out.push_str(" }");
        }
        v => out.push_str(&v.to_string()),
    }
}

fn write_value(out: &mut String, v: &Value, depth: usize) {
    let pad = |d: usize| "  ".repeat(d);
    match v {
        Value::Array(a) if a.is_empty() => out.push_str("[]"),
        Value::Object(o) if o.is_empty() => out.push_str("{}"),
        // Nodes (depth 2 under "nodes") always open up, one field per line, so a diff names the field.
        _ if inline(v) && depth >= 3 => write_inline(out, v),
        Value::Array(a) if a.iter().all(scalar) => write_inline(out, v),
        Value::Array(a) => {
            out.push_str("[\n");
            for (i, x) in a.iter().enumerate() {
                out.push_str(&pad(depth + 1));
                write_value(out, x, depth + 1);
                out.push_str(if i + 1 < a.len() { ",\n" } else { "\n" });
            }
            out.push_str(&pad(depth));
            out.push(']');
        }
        Value::Object(o) => {
            out.push_str("{\n");
            for (i, (k, x)) in o.iter().enumerate() {
                out.push_str(&pad(depth + 1));
                out.push_str(&Value::String(k.clone()).to_string());
                out.push_str(": ");
                write_value(out, x, depth + 1);
                out.push_str(if i + 1 < o.len() { ",\n" } else { "\n" });
            }
            out.push_str(&pad(depth));
            out.push('}');
        }
        v => out.push_str(&v.to_string()),
    }
}

// ---- serde helpers ----

fn yes() -> bool {
    true
}
fn one() -> f64 {
    1.0
}
fn is_true(b: &bool) -> bool {
    *b
}
fn is_false(b: &bool) -> bool {
    !*b
}
fn is_one(f: &f64) -> bool {
    (*f - 1.0).abs() < 1e-9
}
fn black() -> String {
    "#000000".into()
}
fn solid() -> String {
    "solid".into()
}
fn inside() -> String {
    "inside".into()
}
fn is_inside(s: &str) -> bool {
    s == "inside"
}
/// A picture source a file may hold: a project-relative path (letters, digits, space and `._-/@+,`; no empty or `..`
/// segment, no leading `/`, no `:` or `\\`) or a base64 `data:image/…` URI. Anything else (URLs, `https:\\host`,
/// CSS or markup breakers) is refused on apply and left out of exports.
pub fn safe_src(src: &str) -> bool {
    if let Some(rest) = src.strip_prefix("data:image/") {
        let Some((mime, body)) = rest.split_once(";base64,") else { return false };
        return matches!(mime, "png" | "jpeg" | "jpg" | "gif" | "webp" | "svg+xml") && !body.is_empty() && body.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
    }
    !src.is_empty()
        && src.len() <= 512
        && !src.starts_with('/')
        && src.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-' | '/' | '@' | '+' | ','))
        && src.split('/').all(|seg| !seg.is_empty() && seg != "." && seg != ".." && seg.trim() == seg)
}

/// An angle in degrees brought into (-180, 180]; near-whole values are rounded to 1/1000 degree.
pub fn norm_angle(a: f64) -> f64 {
    if !a.is_finite() {
        return 0.0;
    }
    let mut r = a % 360.0;
    if r <= -180.0 {
        r += 360.0;
    } else if r > 180.0 {
        r -= 360.0;
    }
    let r = (r * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}

/// The axis-aligned box around (x, y, w, h) turned by `deg` about its centre: (x0, y0, x1, y1).
pub fn turned_box(x: f64, y: f64, w: f64, h: f64, deg: f64) -> (f64, f64, f64, f64) {
    if deg == 0.0 {
        return (x, y, x + w, y + h);
    }
    let (s, c) = deg.to_radians().sin_cos();
    let hw = (w * c.abs() + h * s.abs()) / 2.0;
    let hh = (w * s.abs() + h * c.abs()) / 2.0;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    (cx - hw, cy - hh, cx + hw, cy + hh)
}

/// Where a turned box's top-left goes when its contents shift by (dx, dy) in its own axes and it becomes nw × nh,
/// so what is inside stays where it shows. Unturned, that is just (x + dx, y + dy).
#[allow(clippy::too_many_arguments)]
pub fn reframe_turned(x: f64, y: f64, w: f64, h: f64, dx: f64, dy: f64, nw: f64, nh: f64, deg: f64) -> (f64, f64) {
    if deg == 0.0 {
        return (x + dx, y + dy);
    }
    let (s, c) = deg.to_radians().sin_cos();
    let (ux, uy) = (dx + nw / 2.0 - w / 2.0, dy + nh / 2.0 - h / 2.0);
    (x + w / 2.0 - nw / 2.0 + ux * c - uy * s, y + h / 2.0 - nh / 2.0 + ux * s + uy * c)
}

fn is_zero(f: &f64) -> bool {
    *f == 0.0
}
fn drop_shadow() -> String {
    "drop-shadow".into()
}
fn columns() -> String {
    "columns".into()
}
fn click() -> String {
    "click".into()
}
fn dissolve() -> String {
    "dissolve".into()
}
fn ms300() -> f64 {
    300.0
}
fn png() -> String {
    "png".into()
}
fn color_t() -> String {
    "color".into()
}

/// A version 1 document (or v1 fields in a node) as version 2: `fill` → `fills`, `stroke` → `strokes` (inside),
/// `shadow` → `effects` (drop-shadow). Idempotent.
pub fn migrate(v: &mut Value) {
    if let Some(nodes) = v.get_mut("nodes").and_then(|n| n.as_object_mut()) {
        for n in nodes.values_mut() {
            if let Some(o) = n.as_object_mut() {
                migrate_node(o);
            }
        }
    }
    if v.get("version").is_some() {
        v["version"] = Value::from(VERSION);
    }
}

/// v1 node fields to v2 in place (also used for ops' shorthands).
pub fn migrate_node(o: &mut serde_json::Map<String, Value>) {
    // An instance child's overrides name v1 fields too: they follow the rename, or the next sync drops the override.
    if let Some(Value::Array(ov)) = o.get_mut("overrides") {
        for k in ov.iter_mut() {
            let renamed = match k.as_str() {
                Some("fill") => "fills",
                Some("stroke") => "strokes",
                Some("shadow") => "effects",
                _ => continue,
            };
            *k = Value::from(renamed);
        }
        let mut seen = std::collections::BTreeSet::new();
        ov.retain(|k| seen.insert(k.to_string()));
    }
    if let Some(f) = o.remove("fill")
        && !f.is_null()
        && !o.contains_key("fills")
    {
        o.insert("fills".into(), Value::Array(vec![f]));
    }
    if let Some(s) = o.remove("stroke")
        && !s.is_null()
        && !o.contains_key("strokes")
    {
        o.insert("strokes".into(), Value::Array(vec![s]));
    }
    if let Some(Value::Object(mut sh)) = o.remove("shadow")
        && !o.contains_key("effects")
    {
        sh.insert("type".into(), Value::from("drop-shadow"));
        sh.entry("color").or_insert(Value::from("#00000033"));
        o.insert("effects".into(), Value::Array(vec![Value::Object(sh)]));
    }
}
fn start() -> String {
    "start".into()
}
fn fixed() -> String {
    "fixed".into()
}
fn left() -> String {
    "left".into()
}
fn top() -> String {
    "top".into()
}

fn de_padding<'de, D: serde::Deserializer<'de>>(d: D) -> Result<[f64; 4], D::Error> {
    let v = Value::deserialize(d)?;
    padding_of(&v).ok_or_else(|| serde::de::Error::custom("padding is a number or [top, right, bottom, left]"))
}

/// A number (all four), `[v, h]`, or `[t, r, b, l]`.
pub fn padding_of(v: &Value) -> Option<[f64; 4]> {
    match v {
        Value::Number(n) => Some([n.as_f64()?; 4]),
        Value::Array(a) if a.len() == 2 => {
            let (v, h) = (a[0].as_f64()?, a[1].as_f64()?);
            Some([v, h, v, h])
        }
        Value::Array(a) if a.len() == 4 => Some([a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?, a[3].as_f64()?]),
        Value::Null => Some([0.0; 4]),
        _ => None,
    }
}
