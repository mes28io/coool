//! The design document (APP_SPEC "Design panel"): pages, a flat map of nodes, colour and text styles. Stored as
//! readable JSON (`design/<name>.coool-design.json`) with a fixed field order, defaults left out, whole numbers without
//! `.0`, and short scalar arrays and small objects on one line, so a git diff says what changed.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const FORMAT: &str = "coool-design";
pub const VERSION: u32 = 1;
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
            _ => return None,
        })
    }
    /// Holds children.
    pub fn container(self) -> bool {
        matches!(self, Kind::Frame | Kind::Group | Kind::Component | Kind::Instance)
    }
    /// Can lay its children out (auto-layout) and clips by default.
    pub fn framelike(self) -> bool {
        matches!(self, Kind::Frame | Kind::Component | Kind::Instance)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Stroke {
    #[serde(default = "black")]
    pub color: String,
    #[serde(default = "one")]
    pub width: f64,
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Shadow {
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default)]
    pub blur: f64,
    #[serde(default = "shadow_color")]
    pub color: String,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<Stroke>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<Radius>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<Shadow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constraints: Option<Constraints>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sizing: Option<Sizing>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub absolute: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<Layout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<Font>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_style: Option<String>,
    /// auto-width (default), auto-height, fixed
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_size: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
    /// cover (default), contain, stretch
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub flip: bool,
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
        self.clip.unwrap_or(self.kind.framelike())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Page {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub children: Vec<String>,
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
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Doc {
    pub format: String,
    pub version: u32,
    pub pages: Vec<Page>,
    #[serde(default)]
    pub styles: Styles,
    #[serde(default)]
    pub nodes: BTreeMap<String, Node>,
}

impl Default for Doc {
    fn default() -> Self {
        Doc { format: FORMAT.into(), version: VERSION, pages: vec![Page { id: "page-1".into(), name: "Page 1".into(), children: vec![] }], styles: Styles::default(), nodes: BTreeMap::new() }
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
        let d: Doc = serde_json::from_str(text).map_err(|e| format!("not a design file: {e}"))?;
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

    /// A colour (`#…`) for a paint (`#…` or `@style`).
    pub fn paint(&self, p: &str) -> Option<String> {
        match p.strip_prefix('@') {
            Some(id) => self.styles.colors.iter().find(|s| s.id == id).map(|s| s.value.clone()),
            None => Some(p.to_string()),
        }
    }

    /// The node's font with its text style and the defaults under it.
    pub fn font(&self, n: &Node) -> FontR {
        let style = n.text_style.as_deref().and_then(|id| self.styles.text.iter().find(|s| s.id == id)).map(|s| s.font.clone()).unwrap_or_default();
        n.font.clone().unwrap_or_default().over(&style).resolved()
    }
}

/// A paint is `#RGB`, `#RRGGBB`, `#RRGGBBAA` or `@style`.
pub fn valid_paint(p: &str) -> bool {
    if let Some(id) = p.strip_prefix('@') {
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
pub fn numbers_ok(n: &Node) -> Result<(), String> {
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
    if let Some(s) = &n.stroke {
        big("stroke.width", s.width, MAX_SPACING)?;
    }
    if let Some(r) = &n.radius {
        for c in r.corners() {
            big("radius", c, MAX_SPACING)?;
        }
    }
    if let Some(s) = &n.shadow {
        for (what, v) in [("shadow.x", s.x), ("shadow.y", s.y), ("shadow.blur", s.blur)] {
            big(what, v, MAX_SPACING)?;
        }
    }
    if let Some(f) = &n.font {
        for (what, v) in [("font.size", f.size), ("font.lineHeight", f.line_height), ("font.letterSpacing", f.letter_spacing)] {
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
fn shadow_color() -> String {
    "#00000033".into()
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
