//! Editable React and SwiftUI exports of a design subtree.

use super::model::{DEFAULT_FAMILY, Dir, Doc, Kind, Layout, Node, Paint, Radius, rgba};
use super::svg::{decoration, esc, handles, runs, text_case};
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write;
use std::path::Path;

// Match the SVG export's two decimal places.
fn n(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    if rounded.fract() == 0.0 {
        format!("{}", rounded as i64)
    } else {
        format!("{rounded}")
    }
}

fn words(name: &str) -> Vec<String> {
    let mut words = Vec::new();
    for part in name.split(|c: char| !c.is_ascii_alphanumeric()).filter(|p| !p.is_empty()) {
        let bytes = part.as_bytes();
        let mut start = 0;
        for i in 1..bytes.len() {
            if bytes[i].is_ascii_uppercase()
                && (bytes[i - 1].is_ascii_lowercase()
                    || bytes.get(i + 1).is_some_and(u8::is_ascii_lowercase))
            {
                words.push(part[start..i].to_ascii_lowercase());
                start = i;
            }
        }
        words.push(part[start..].to_ascii_lowercase());
    }
    words
}

fn pascal(name: &str) -> String {
    words(name).into_iter().map(|mut word| {
        word[..1].make_ascii_uppercase();
        word
    }).collect()
}

fn type_name(name: &str) -> String {
    let name = pascal(name);
    if name.is_empty() {
        "Design".into()
    } else if name.as_bytes()[0].is_ascii_digit() {
        format!("View{name}")
    } else {
        name
    }
}

fn unique(used: &mut HashSet<String>, base: String, separator: &str) -> String {
    if used.insert(base.clone()) {
        return base;
    }
    for i in 2.. {
        let candidate = format!("{base}{separator}{i}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
    }
    unreachable!()
}

fn children<'a>(doc: &'a Doc, node: &'a Node) -> impl Iterator<Item = &'a Node> {
    node.children.iter().filter_map(|id| doc.nodes.get(id)).filter(|node| node.visible && node.kind != Kind::Slice)
}

fn line(out: &mut String, indent: usize, content: impl std::fmt::Display) {
    let _ = writeln!(out, "{:indent$}{content}", "");
}

struct Export<'a> {
    doc: &'a Doc,
    ids: BTreeMap<*const Node, &'a str>,
    vars: BTreeMap<&'a str, String>,
    styles: BTreeMap<&'a str, String>,
}

impl<'a> Export<'a> {
    fn new(doc: &'a Doc, swift: bool) -> Self {
        let mut used = HashSet::new();
        let styles = doc.styles.colors.iter().map(|style| {
            let name = if swift {
                format!("ds{}", pascal(&style.id))
            } else {
                let slug = words(&style.id).join("-");
                if slug.is_empty() { "--color".into() } else { format!("--{slug}") }
            };
            (style.id.as_str(), unique(&mut used, name, if swift { "" } else { "-" }))
        }).collect();
        let ids = doc.nodes.iter().map(|(id, node)| (node as *const Node, id.as_str())).collect();
        let vars = doc.variables.iter().flat_map(|c| &c.vars).map(|v| {
            let stem = format!("--{}", v.id);
            (v.id.as_str(), unique(&mut used, stem, "-"))
        }).collect();
        Self { doc, ids, vars, styles }
    }

    fn id(&self, node: &Node) -> &str {
        self.ids[&(node as *const Node)]
    }

    fn css_paint(&self, paint: &str) -> Option<String> {
        if let Some(id) = paint.strip_prefix('@') {
            return self.styles.get(id).map(|name| format!("var({name})"));
        }
        if let Some(id) = paint.strip_prefix('$') {
            return self.vars.get(id).map(|name| format!("var({name})"));
        }
        self.doc.paint(paint)
    }

    fn swift_paint(&self, node: &Node, paint: &str) -> Option<String> {
        if let Some(id) = paint.strip_prefix('@') {
            return self.styles.get(id).map(|name| format!("Color.{name}"));
        }
        swift_color(&self.doc.color_at(Some(self.id(node)), paint)?)
    }
}

/// React + CSS for node `id`: (component name, `Name.tsx`, `Name.css`).
pub fn react(doc: &Doc, id: &str) -> Result<(String, String, String), String> {
    let root = doc.nodes.get(id).ok_or_else(|| format!("no node [{id}]"))?;
    let name = type_name(&root.name);
    let mut output = React {
        export: Export::new(doc, false),
        prefix: words(&name).join("-"),
        used: HashSet::new(),
        jsx: format!("import \"./{name}.css\";\n\nexport default function {name}() {{\n  return (\n"),
        css: String::new(),
    };
    for col in &doc.variables {
        for (i, mode) in col.modes.iter().enumerate() {
            let selector = format!("[data-mode~={}]", css_string(&mode.id));
            let base = &output.prefix;
            let scope = if i == 0 { format!(".{base}, .{base}{selector}, .{base} {selector}") }
                else { format!(".{base}{selector}, .{base} {selector}") };
            line(&mut output.css, 0, format_args!("{scope} {{"));
            for var in col.vars.iter().filter(|v| v.kind == "color") {
                if let Some(value) = var.values.get(&mode.id).or_else(|| var.values.values().next()).and_then(|v| v.as_str()).and_then(|c| output.export.css_paint(c)) {
                    line(&mut output.css, 2, format_args!("{}: {value};", output.export.vars[var.id.as_str()]));
                }
            }
            line(&mut output.css, 0, "}");
        }
    }
    if root.visible && root.kind != Kind::Slice {
        output.node(root, None, true, 4);
    } else {
        output.jsx.push_str("    null\n");
    }
    output.jsx.push_str("  );\n}\n");
    Ok((name, output.jsx, output.css))
}

struct React<'a> {
    export: Export<'a>,
    prefix: String,
    used: HashSet<String>,
    jsx: String,
    css: String,
}

fn flex_alignment(value: &str) -> &str {
    match value {
        "start" => "flex-start",
        "end" => "flex-end",
        "between" => "space-between",
        other => other,
    }
}

impl React<'_> {
    fn node(&mut self, node: &Node, parent: Option<&Layout>, root: bool, indent: usize) {
        let doc = self.export.doc;
        let slug = words(&node.name).join("-");
        let slug = if slug.is_empty() { node.kind.name() } else { &slug };
        let base = if root { self.prefix.clone() } else { format!("{}-{slug}", self.prefix) };
        let class = unique(&mut self.used, base, "-");
        if !self.css.is_empty() {
            self.css.push('\n');
        }
        line(&mut self.css, 0, format_args!(".{class} {{"));
        let mut property = |key: &str, value: &str| {
            line(&mut self.css, 2, format_args!("{key}: {value};"));
        };
        let flow = parent.filter(|_| !node.absolute);
        property("box-sizing", "border-box");
        if root {
            for style in &doc.styles.colors {
                property(&self.export.styles[style.id.as_str()], &style.value);
            }
        }
        if !root && flow.is_none() {
            property("position", "absolute");
            property("left", &format!("{}px", n(node.x)));
            property("top", &format!("{}px", n(node.y)));
        } else if root || children(doc, node).any(|child| child.absolute || node.layout.is_none()) {
            property("position", "relative");
        }
        for (axis, size, sizing, main) in [
            ("width", node.w, node.sizing_w(), Dir::Row),
            ("height", node.h, node.sizing_h(), Dir::Column),
        ] {
            match (flow, sizing) {
                (Some(_), "hug") => {}
                (Some(layout), "fill") if layout.dir == main => property("flex", "1 1 0"),
                (Some(_), "fill") => property("align-self", "stretch"),
                _ => property(axis, &format!("{}px", n(size))),
            }
        }
        for (key, value) in dimensions(node) {
            if let Some(v) = value { property(key, &format!("{}px", n(v))); }
        }
        if let Some(layout) = &node.layout {
            property("display", "flex");
            property("flex-direction", if layout.dir == Dir::Row { "row" } else { "column" });
            property("gap", &format!("{}px", n(layout.gap)));
            if layout.wrap {
                property("flex-wrap", "wrap");
                let cross = if layout.dir == Dir::Row { "row-gap" } else { "column-gap" };
                property(cross, &format!("{}px", n(layout.cross_gap.unwrap_or(layout.gap))));
                property("align-content", "flex-start");
            }
            property("padding", &layout.padding.map(|v| format!("{}px", n(v))).join(" "));
            property("align-items", flex_alignment(&layout.align));
            property("justify-content", flex_alignment(&layout.justify));
        }
        let vector = matches!(node.kind, Kind::Vector | Kind::Boolean);
        let fills = node.fills.iter().rev().filter(|p| p.visible).collect::<Vec<_>>();
        if node.kind == Kind::Text {
            if let Some(fill) = fills.first().and_then(|p| self.export.css_solid(p)) {
                property("color", &fill);
            } else if let Some(background) = fills.first().and_then(|p| self.export.css_background(p)) {
                property("background", &background);
                property("background-clip", "text");
                property("color", "transparent");
            } else {
                property("color", "#111111");
            }
        } else if !vector {
            self.export.css_fills(&fills, &mut property);
        }
        if let Some(blend) = &node.blend { property("mix-blend-mode", css_blend(blend)); }
        if node.kind == Kind::Ellipse {
            property("border-radius", "50%");
        } else if let Some(radius) = &node.radius {
            let value = match radius {
                Radius::All(r) => format!("{}px", n(*r)),
                Radius::Corners(c) => c.map(|v| format!("{}px", n(v))).join(" "),
            };
            property("border-radius", &value);
        }
        let mut shadows = Vec::new();
        let mut stroke_rules = Vec::new();
        if node.kind != Kind::Line && !vector {
            for stroke in node.strokes.iter().rev().filter(|s| s.paint.visible && s.width > 0.0) {
                let width = n(stroke.width);
                if stroke.align == "inside" && stroke.dash.is_empty()
                    && let Some(color) = self.export.css_solid(&stroke.paint)
                {
                    shadows.push(format!("inset 0 0 0 {width}px {color}"));
                } else {
                    stroke_rules.push(stroke);
                }
            }
        }
        let mut blur = Vec::new();
        for e in doc.effects_of(node).iter().filter(|e| e.visible) {
            match e.kind.as_str() {
                "layer-blur" => blur.push(format!("blur({}px)", n(e.blur))),
                "background-blur" => property("backdrop-filter", &format!("blur({}px)", n(e.blur))),
                _ => if let Some(color) = self.export.css_paint(e.color()) {
                    let inset = if e.kind == "inner-shadow" { "inset " } else { "" };
                    let spread = if e.spread == 0.0 { String::new() } else { format!(" {}px", n(e.spread)) };
                    shadows.push(format!("{inset}{}px {}px {}px{spread} {color}", n(e.x), n(e.y), n(e.blur)));
                }
            }
        }
        if !blur.is_empty() { property("filter", &blur.join(" ")); }
        if !shadows.is_empty() {
            property("box-shadow", &shadows.join(", "));
        }
        if node.opacity != 1.0 {
            property("opacity", &n(node.opacity));
        }
        if node.rotation != 0.0 {
            // About the box centre, as in the design (CSS's default transform-origin).
            property("transform", &format!("rotate({}deg)", n(node.rotation)));
        }
        if node.kind.framelike() && node.clips() {
            property("overflow", "hidden");
        }
        if node.kind == Kind::Text {
            let font = doc.font(node);
            let family = if font.family == DEFAULT_FAMILY {
                "system-ui, -apple-system, sans-serif".into()
            } else {
                css_string(&font.family)
            };
            property("margin", "0");
            property("font-family", &family);
            property("font-size", &format!("{}px", n(font.size)));
            property("font-weight", &n(font.weight));
            property("line-height", &format!("{}px", n(font.line_height)));
            property("letter-spacing", &format!("{}px", n(font.letter_spacing)));
            property("text-align", &font.align);
            if font.italic {
                property("font-style", "italic");
            }
            property("white-space", "pre-wrap");
            property("text-decoration", decoration(&font.decoration));
            property("text-transform", css_case(&font.case));
        }
        if node.kind == Kind::Image {
            property("object-fit", match node.fit.as_deref() {
                Some("contain") => "contain",
                Some("stretch") => "fill",
                _ => "cover",
            });
        }
        if node.kind == Kind::Line && !root && flow.is_some() {
            property("position", "relative");
        }
        if !stroke_rules.is_empty() && flow.is_some() && node.kind != Kind::Image {
            property("position", "relative");
        }
        line(&mut self.css, 0, "}");
        for (index, stroke) in stroke_rules.iter().enumerate() {
            let width = n(stroke.width);
            let style = if stroke.dash.is_empty() { "solid" } else { "dashed" };
            let color = self.export.css_solid(&stroke.paint).unwrap_or_else(|| "transparent".into());
            line(&mut self.css, 0, format_args!(".{class} > .design-stroke-{index} {{"));
            line(&mut self.css, 2, "position: absolute; inset: 0; pointer-events: none; border-radius: inherit;");
            if stroke.align == "inside" {
                line(&mut self.css, 2, format_args!("border: {width}px {style} {color}; border-style: {style};"));
            } else {
                let offset = if stroke.align == "center" { -stroke.width / 2.0 } else { 0.0 };
                line(&mut self.css, 2, format_args!("outline: {width}px {style} {color}; outline-offset: {}px;", n(offset)));
            }
            if let Some(bg) = self.export.css_background(&stroke.paint).filter(|_| stroke.paint.kind != "solid") {
                line(&mut self.css, 2, format_args!("border-image: {bg} 1; border-width: {width}px; border-style: {style};"));
            }
            line(&mut self.css, 0, "}");
        }
        if vector {
            line(&mut self.css, 0, format_args!(".{class} .design-vector-fills {{"));
            line(&mut self.css, 2, "width: 100%; height: 100%;");
            self.export.css_fills(&fills, &mut |key, value| line(&mut self.css, 2, format_args!("{key}: {value};")));
            line(&mut self.css, 0, "}");
        }
        let overlays = stroke_rules.iter().enumerate().map(|(i, _)| format!(r#"<span aria-hidden="true" className="design-stroke-{i}" />"#)).collect::<String>();
        if node.kind == Kind::Line && !svg_line(node) {
            let (color, width) = line_stroke(node);
            let color = self.export.css_paint(color).unwrap_or_else(|| "transparent".into());
            let angle = node.h.atan2(node.w).to_degrees() * if node.flip { -1.0 } else { 1.0 };
            line(&mut self.css, 0, format_args!(".{class}::before {{"));
            line(&mut self.css, 2, "content: \"\";");
            line(&mut self.css, 2, "position: absolute;");
            line(&mut self.css, 2, "left: 0;");
            line(&mut self.css, 2, format_args!("top: {}px;", n(if node.flip { node.h } else { 0.0 })));
            line(&mut self.css, 2, format_args!("width: {}px;", n(node.w.hypot(node.h))));
            line(&mut self.css, 2, format_args!("border-top: {}px solid {color};", n(width)));
            if angle != 0.0 {
                line(&mut self.css, 2, "transform-origin: top left;");
                line(&mut self.css, 2, format_args!("transform: rotate({}deg);", n(angle)));
            }
            line(&mut self.css, 0, "}");
        }

        // A root instance needs a fragment so the comment is inside JSX.
        let mut depth = indent;
        if node.kind == Kind::Instance {
            if root {
                line(&mut self.jsx, depth, "<>");
                depth += 2;
            }
            let component = node.component.as_deref().and_then(|id| doc.nodes.get(id));
            let name = type_name(component.map_or("", |master| &master.name));
            line(&mut self.jsx, depth, format_args!("{{/* instance of {name} */}}"));
        }
        let mut attrs = format!("className=\"{class}\"");
        let modes = doc.variables.iter().filter_map(|col| {
            if root || node.modes.contains_key(&col.id) { doc.mode_at(self.export.id(node), &col.id) } else { None }
        }).collect::<Vec<_>>().join(" ");
        if !modes.is_empty() { let _ = write!(attrs, r#" data-mode="{}""#, esc(&modes)); }
        match node.kind {
            Kind::Text => {
                let tag = if flow.is_some_and(|layout| layout.dir == Dir::Row) { "span" } else { "p" };
                let text = runs(node, node.text.as_deref().unwrap_or(""), 0).into_iter().map(|(part, run)| {
                    let part = jsx_text(part);
                    let Some(run) = run else { return part };
                    let mut props = Vec::new();
                    if let Some(f) = &run.font {
                        if let Some(v) = f.size { props.push(format!("fontSize: {}", n(v))); }
                        if let Some(v) = f.weight { props.push(format!("fontWeight: {}", n(v))); }
                        if let Some(v) = f.letter_spacing { props.push(format!("letterSpacing: {}", n(v))); }
                        if let Some(v) = f.line_height { props.push(format!("lineHeight: \"{}px\"", n(v))); }
                        if let Some(v) = f.italic { props.push(format!("fontStyle: \"{}\"", if v { "italic" } else { "normal" })); }
                        if let Some(v) = &f.family { props.push(format!("fontFamily: {}", js_string(v))); }
                        if let Some(v) = &f.decoration { props.push(format!("textDecoration: {}", js_string(decoration(v)))); }
                        if let Some(v) = &f.case { props.push(format!("textTransform: {}", js_string(css_case(v)))); }
                    }
                    if let Some(color) = run.fills.iter().flatten().rev().find(|p| p.visible).and_then(|p| self.export.css_solid(p)) {
                        props.push(format!("color: {}", js_string(&color)));
                    }
                    format!("<span style={{{{{}}}}}>{part}</span>", props.join(", "))
                }).collect::<String>();
                line(&mut self.jsx, depth, format_args!("<{tag} {attrs}>{text}{overlays}</{tag}>"));
            }
            Kind::Vector | Kind::Boolean => self.vector(node, &class, &attrs, depth),
            Kind::Line if svg_line(node) => self.vector(node, &class, &attrs, depth),
            Kind::Image => {
                // Only a project path or a data URI is written out (a file edited by hand may hold anything).
                let src = esc(node.src.as_deref().filter(|s| super::model::safe_src(s)).unwrap_or(""));
                let alt = esc(&node.name);
                line(&mut self.jsx, depth, format_args!(r#"<img {attrs} src="{src}" alt="{alt}" />"#));
            }
            _ => {
                let mut kids = children(doc, node).peekable();
                if kids.peek().is_none() && overlays.is_empty() {
                    line(&mut self.jsx, depth, format_args!("<div {attrs} />"));
                } else {
                    line(&mut self.jsx, depth, format_args!("<div {attrs}>"));
                    for child in kids {
                        self.node(child, node.layout.as_ref(), false, depth + 2);
                    }
                    if !overlays.is_empty() { line(&mut self.jsx, depth + 2, overlays); }
                    line(&mut self.jsx, depth, "</div>");
                }
            }
        }
        if root && node.kind == Kind::Instance {
            line(&mut self.jsx, indent, "</>");
        }
    }

    fn vector(&mut self, node: &Node, class: &str, attrs: &str, depth: usize) {
        let path = super::vector::svg_d(&super::vector::outline(self.export.doc, self.export.id(node)));
        let rule = winding(node);
        let (w, h) = (n(node.w), n(node.h));
        line(&mut self.jsx, depth, format_args!(r#"<svg {attrs} viewBox="0 0 {w} {h}" overflow="visible">"#));
        line(&mut self.jsx, depth + 2, "<defs>");
        line(&mut self.jsx, depth + 4, format_args!(r#"<clipPath id="{class}-inside"><path d="{path}" clipRule="{rule}" /></clipPath>"#));
        line(&mut self.jsx, depth + 4, format_args!(r#"<mask id="{class}-outside" maskUnits="userSpaceOnUse" x="-100%" y="-100%" width="300%" height="300%"><rect x="-100%" y="-100%" width="300%" height="300%" fill="white" /><path d="{path}" fill="black" fillRule="{rule}" /></mask>"#));
        line(&mut self.jsx, depth + 2, "</defs>");
        if node.fills.iter().any(|p| p.visible) {
            line(&mut self.jsx, depth + 2, format_args!(r#"<foreignObject width="{w}" height="{h}" clipPath="url(#{class}-inside)"><div className="design-vector-fills" /></foreignObject>"#));
        }
        for stroke in node.strokes.iter().filter(|s| s.paint.visible && s.width > 0.0) {
            let Some(color) = self.export.css_solid(&stroke.paint) else { continue };
            let (width, align) = match if node.kind == Kind::Line { "center" } else { &stroke.align } {
                "inside" => (stroke.width * 2.0, format!(r#" clipPath="url(#{class}-inside)""#)),
                "outside" => (stroke.width * 2.0, format!(r#" mask="url(#{class}-outside)""#)),
                _ => (stroke.width, String::new()),
            };
            let dash = if stroke.dash.is_empty() { String::new() } else {
                format!(r#" strokeDasharray="{}""#, stroke.dash.iter().copied().map(n).collect::<Vec<_>>().join(" "))
            };
            let cap = esc(stroke.cap.as_deref().unwrap_or("butt"));
            let join = esc(stroke.join.as_deref().unwrap_or("miter"));
            line(&mut self.jsx, depth + 2, format_args!(r#"<path d="{path}" fill="none" fillRule="{rule}" stroke="{color}" strokeWidth="{}" strokeLinecap="{cap}" strokeLinejoin="{join}"{dash}{align} />"#, n(width)));
        }
        line(&mut self.jsx, depth, "</svg>");
    }

}

fn css_string(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        if c.is_control() || matches!(c, '"' | '\\') {
            let _ = write!(out, "\\{:x} ", u32::from(c));
        } else {
            out.push(c);
        }
    }
    out.push('"');
    out
}

fn svg_line(node: &Node) -> bool {
    node.strokes.len() > 1 || node.strokes.first().is_some_and(|s|
        !s.paint.plain() || !s.dash.is_empty() || s.cap.is_some() || s.join.is_some() || s.width != 1.0)
}

fn line_stroke(node: &Node) -> (&str, f64) {
    node.stroke().map_or(("#000000", 1.0), |s| (s.paint.color.as_deref().unwrap_or("#000000"), s.width.max(1.0)))
}

fn swift_color(value: &str) -> Option<String> {
    let (r, g, b, alpha) = rgba(value)?;
    let alpha = if alpha == 1.0 { String::new() } else { format!(", alpha: {}", n(alpha)) };
    Some(format!("Color(hex: 0x{r:02X}{g:02X}{b:02X}{alpha})"))
}

fn swift_string(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => {
                let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn swift_shape(node: &Node) -> String {
    if node.kind == Kind::Ellipse {
        return "Ellipse()".into();
    }
    let [tl, tr, br, bl] = node.radius.as_ref().map_or([0.0; 4], Radius::corners);
    let style = if node.smoothing.unwrap_or(0.0) > 0.0 { ", style: .continuous" } else { "" };
    if tl == tr && tl == br && tl == bl {
        if tl == 0.0 {
            "Rectangle()".into()
        } else {
            format!("RoundedRectangle(cornerRadius: {}{style})", n(tl))
        }
    } else {
        format!(
            "UnevenRoundedRectangle(topLeadingRadius: {}, bottomLeadingRadius: {}, bottomTrailingRadius: {}, topTrailingRadius: {}{style})",
            n(tl), n(bl), n(br), n(tr)
        )
    }
}

/// SwiftUI for node `id`: (view name, `Name.swift`).
pub fn swiftui(doc: &Doc, id: &str) -> Result<(String, String), String> {
    let root = doc.nodes.get(id).ok_or_else(|| format!("no node [{id}]"))?;
    let name = type_name(&root.name);
    let view = if name == "View" { "SwiftUI.View" } else { "View" };
    let identifier = if matches!(name.as_str(), "Any" | "Self") {
        format!("`{name}`")
    } else {
        name.clone()
    };
    let mut output = Swift {
        export: Export::new(doc, true),
        code: format!("import SwiftUI\n\nstruct {identifier}: {view} {{\n    var body: some {view} {{\n"),
    };
    if root.visible && root.kind != Kind::Slice {
        output.node(root, false, false, 8);
    } else {
        line(&mut output.code, 8, "EmptyView()");
    }
    let _ = write!(
        output.code,
        "    }}\n}}\n\n#Preview {{\n    {identifier}()\n}}\n\n"
    );
    output.code.push_str(
        "extension Color {\n    init(hex: UInt32, alpha: Double = 1) {\n        self.init(\n            red: Double((hex >> 16) & 0xFF) / 255,\n            green: Double((hex >> 8) & 0xFF) / 255,\n            blue: Double(hex & 0xFF) / 255,\n            opacity: alpha\n        )\n    }\n}\n",
    );
    if !doc.styles.colors.is_empty() {
        output.code.push_str("\nextension Color {\n");
        for style in &doc.styles.colors {
            if let Some(color) = swift_color(&style.value) {
                let member = &output.export.styles[style.id.as_str()];
                line(&mut output.code, 4, format_args!("static let {member} = {color}"));
            }
        }
        output.code.push_str("}\n");
    }
    if !doc.variables.is_empty() {
        output.code.push_str("\nextension Color {\n");
        for col in &doc.variables {
            for var in &col.vars {
                line(&mut output.code, 4, format_args!("// {}.{} {}", col.id, var.id, serde_json::to_string(&var.values).unwrap()));
            }
        }
        output.code.push_str("}\n");
    }
    // Qualify SwiftUI types if the exported struct would shadow them.
    let code = qualify_swift_types(output.code, &name);
    Ok((name, code))
}

fn qualify_swift_types(code: String, name: &str) -> String {
    // Keep string literals and the generated struct and preview references intact.
    if !matches!(name, "Color" | "Text" | "Image" | "Path" | "Rectangle" | "Ellipse"
        | "RoundedRectangle" | "UnevenRoundedRectangle" | "VStack" | "HStack"
        | "ZStack" | "Spacer" | "EmptyView" | "EdgeInsets" | "CGPoint" | "Double")
    {
        return code;
    }
    let mut start = 0;
    let mut quoted = false;
    let mut escaped = false;
    let mut result = String::new();
    for (i, c) in code.char_indices() {
        if !quoted && (c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        if !quoted && &code[start..i] == name
            && !code[..start].ends_with("struct ")
            && !code[..start].ends_with("#Preview {\n    ")
        {
            result.push_str(if name == "Double" { "Swift." } else { "SwiftUI." });
        }
        result.push_str(&code[start..i + c.len_utf8()]);
        start = i + c.len_utf8();
        if c == '"' && !escaped {
            quoted = !quoted;
        }
        escaped = quoted && c == '\\' && !escaped;
    }
    result.push_str(&code[start..]);
    result
}

struct Swift<'a> {
    export: Export<'a>,
    code: String,
}

impl Swift<'_> {
    fn node(&mut self, node: &Node, flow: bool, offset: bool, indent: usize) {
        let doc = self.export.doc;
        let fills = node.fills.iter().filter(|p| p.visible).collect::<Vec<_>>();
        let fill = fills.last().and_then(|p| self.export.swift_style(node, p));
        let shape = if matches!(node.kind, Kind::Vector | Kind::Boolean) {
            swift_path(&super::vector::outline(doc, self.export.id(node)))
        } else { swift_shape(node) };
        match node.kind {
            Kind::Rect | Kind::Ellipse | Kind::Vector | Kind::Boolean => {
                if let ([paint], Some(color)) = (fills.as_slice(), fill.as_deref())
                    && paint.kind != "image"
                {
                    let rule = if winding(node) == "evenodd" { ", style: FillStyle(eoFill: true)" } else { "" };
                    line(&mut self.code, indent, format_args!("{shape}.fill({color}{rule})"));
                } else {
                    line(&mut self.code, indent, "Color.clear");
                }
            }
            Kind::Text => self.text(node, fill.as_deref(), indent),
            Kind::Image => {
                let asset = node.src.as_deref().and_then(|src| Path::new(src).file_stem())
                    .and_then(|stem| stem.to_str()).unwrap_or("");
                line(&mut self.code, indent, format_args!("Image({})", swift_string(asset)));
                line(&mut self.code, indent + 4, ".resizable()");
                let mode = match node.fit.as_deref() {
                    Some("contain") => Some("fit"),
                    Some("stretch") => None,
                    _ => Some("fill"),
                };
                if let Some(mode) = mode {
                    line(&mut self.code, indent + 4, format_args!(".aspectRatio(contentMode: .{mode})"));
                }
            }
            Kind::Line if svg_line(node) => {
                let path = swift_path(&super::vector::outline(doc, self.export.id(node)));
                line(&mut self.code, indent, "ZStack {");
                for s in node.strokes.iter().filter(|s| s.paint.visible && s.width > 0.0) {
                    if let Some(style) = self.export.swift_style(node, &s.paint) {
                        line(&mut self.code, indent + 4, format_args!("{path}.stroke({style}, style: {})", swift_stroke(s, s.width)));
                    }
                }
                line(&mut self.code, indent, "}");
            }
            Kind::Line => {
                let (color, width) = line_stroke(node);
                let color = self.export.swift_paint(node, color).unwrap_or_else(|| "Color.clear".into());
                let (start, end) = if node.flip { (node.h, 0.0) } else { (0.0, node.h) };
                line(&mut self.code, indent, "Path { path in");
                line(&mut self.code, indent + 4, format_args!("path.move(to: CGPoint(x: 0, y: {}))", n(start)));
                line(&mut self.code, indent + 4, format_args!("path.addLine(to: CGPoint(x: {}, y: {}))", n(node.w), n(end)));
                line(&mut self.code, indent, "}");
                line(&mut self.code, indent + 4, format_args!(".stroke({color}, lineWidth: {})", n(width)));
            }
            _ => self.container(node, indent),
        }

        let depth = indent + 4;
        let mut fixed = Vec::new();
        let mut flexible = Vec::new();
        for (axis, max_axis, value, sizing) in [
            ("width", "maxWidth", node.w, node.sizing_w()),
            ("height", "maxHeight", node.h, node.sizing_h()),
        ] {
            let max = if axis == "width" { node.max_w } else { node.max_h };
            match (flow, sizing) {
                (true, "hug") => {}
                (true, "fill") if max.is_none() => flexible.push(format!("{max_axis}: .infinity")),
                (true, "fill") => {},
                _ => fixed.push(format!("{axis}: {}", n(value))),
            }
        }
        let alignment = if node.kind == Kind::Text {
            match doc.font(node).align.as_str() {
                "center" => ".top",
                "right" => ".topTrailing",
                _ => ".topLeading",
            }
        } else {
            ".topLeading"
        };
        for args in [fixed, flexible] {
            if !args.is_empty() {
                line(&mut self.code, depth, format_args!(".frame({}, alignment: {alignment})", args.join(", ")));
            }
        }
        let limits = [("minWidth", node.min_w), ("maxWidth", node.max_w), ("minHeight", node.min_h), ("maxHeight", node.max_h)]
            .into_iter().filter_map(|(key, v)| Some(format!("{key}: {}", n(v?)))).collect::<Vec<_>>();
        if !limits.is_empty() {
            line(&mut self.code, depth, format_args!(".frame({}, alignment: {alignment})", limits.join(", ")));
        }
        if !fills.is_empty() && !matches!(node.kind, Kind::Line | Kind::Text)
            && (node.kind.container() || fills.len() > 1 || fill.is_none() || node.kind == Kind::Image)
        {
            line(&mut self.code, depth, ".background {");
            line(&mut self.code, depth + 4, "ZStack {");
            for p in fills {
                if let Some(style) = self.export.swift_style(node, p) {
                    let rule = if winding(node) == "evenodd" { ", style: FillStyle(eoFill: true)" } else { "" };
                    line(&mut self.code, depth + 8, format_args!("{shape}.fill({style}{rule})"));
                } else if let Some(src) = p.src.as_deref() {
                    let asset = Path::new(src).file_stem().and_then(|s| s.to_str()).unwrap_or("");
                    let image = format!("Image({})", swift_string(asset));
                    let view = match p.fit.as_deref() {
                        Some("fit") => format!("{image}.resizable().scaledToFit()"),
                        Some("tile") => format!("{image}.resizable(resizingMode: .tile)"),
                        Some("crop") => {
                            let [x, y, w, h] = p.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]);
                            let (iw, ih) = (node.w / w.max(0.01), node.h / h.max(0.01));
                            format!("{image}.resizable().scaledToFill().frame(width: {}, height: {}).offset(x: {}, y: {}).frame(width: {}, height: {}, alignment: .topLeading).clipped()",
                                n(iw), n(ih), n(-x * iw), n(-y * ih), n(node.w), n(node.h))
                        }
                        _ => format!("{image}.resizable().scaledToFill()"),
                    };
                    line(&mut self.code, depth + 8, format_args!("{view}.frame(width: {}, height: {}).clipShape({shape}).opacity({})", n(node.w), n(node.h), n(p.opacity)));
                }
                if let Some(blend) = &p.blend {
                    line(&mut self.code, depth + 12, format_args!(".blendMode(.{})", swift_blend(blend)));
                }
            }
            line(&mut self.code, depth + 4, "}");
            line(&mut self.code, depth, "}");
        }
        if node.layout.is_some() && children(doc, node).any(|child| child.absolute) {
            line(&mut self.code, depth, ".overlay(alignment: .topLeading) {");
            line(&mut self.code, depth + 4, "ZStack(alignment: .topLeading) {");
            line(&mut self.code, depth + 8, "Color.clear");
            for child in children(doc, node).filter(|child| child.absolute) {
                self.node(child, false, true, depth + 8);
            }
            line(&mut self.code, depth + 4, "}");
            line(&mut self.code, depth, "}");
        }
        if node.kind == Kind::Image || node.kind.framelike() && node.clips() {
            line(&mut self.code, depth, format_args!(".clipShape({shape})"));
        }
        for stroke in node.strokes.iter().filter(|s| s.paint.visible && s.width > 0.0 && node.kind != Kind::Line) {
            if let Some(color) = self.export.swift_style(node, &stroke.paint) {
                let path = matches!(node.kind, Kind::Vector | Kind::Boolean);
                let width = n(stroke.width);
                let args = if stroke.dash.is_empty() && stroke.cap.is_none() && stroke.join.is_none() {
                    format!("lineWidth: {width}")
                } else {
                    format!("style: {}", swift_stroke(stroke, stroke.width))
                };
                let view = match stroke.align.as_str() {
                    "inside" if !path => format!("{shape}.strokeBorder({color}, {args})"),
                    "inside" => format!("{shape}.stroke({color}, style: {}).clipShape({shape})", swift_stroke(stroke, stroke.width * 2.0)),
                    "outside" if !path => format!("{shape}.inset(by: -{}).stroke({color}, {args})", n(stroke.width / 2.0)),
                    "outside" => format!("{shape}.stroke({color}, style: {}).overlay {{ {shape}.fill(.black).blendMode(.destinationOut) }}.compositingGroup()", swift_stroke(stroke, stroke.width * 2.0)),
                    _ => format!("{shape}.stroke({color}, {args})"),
                };
                line(&mut self.code, depth, format_args!(".overlay({view})"));
            }
        }
        for e in doc.effects_of(node).iter().filter(|e| e.visible) {
            match e.kind.as_str() {
                "background-blur" => line(&mut self.code, depth, ".background(.ultraThinMaterial) // Approximate background blur with a material."),
                "layer-blur" => line(&mut self.code, depth, format_args!(".blur(radius: {})", n(e.blur))),
                _ => if let Some(color) = self.export.swift_paint(node, e.color()) {
                    let args = format!("color: {color}, radius: {}, x: {}, y: {}", n(e.blur), n(e.x), n(e.y));
                    if e.kind == "inner-shadow" {
                        let width = n((e.spread + e.blur + e.x.abs().max(e.y.abs())).max(1.0));
                        let rule = if winding(node) == "evenodd" { ", style: FillStyle(eoFill: true)" } else { "" };
                        line(&mut self.code, depth, format_args!(".overlay {{ // Approximate the inner shadow with a clipped blurred edge."));
                        line(&mut self.code, depth + 4, format_args!("{shape}.stroke({color}, lineWidth: {width}).offset(x: {}, y: {}).blur(radius: {}).mask({shape}.fill(Color.white{rule}))", n(e.x), n(e.y), n(e.blur)));
                        line(&mut self.code, depth, "}");
                    } else {
                        line(&mut self.code, depth, format_args!(".shadow({args})"));
                    }
                }
            }
        }
        if let Some(blend) = &node.blend {
            line(&mut self.code, depth, format_args!(".blendMode(.{})", swift_blend(blend)));
        }
        if node.opacity != 1.0 {
            line(&mut self.code, depth, format_args!(".opacity({})", n(node.opacity)));
        }
        if node.rotation != 0.0 {
            line(&mut self.code, depth, format_args!(".rotationEffect(.degrees({}))", n(node.rotation)));
        }
        if offset {
            line(&mut self.code, depth, format_args!(".offset(x: {}, y: {})", n(node.x), n(node.y)));
        }
    }

    fn container(&mut self, node: &Node, indent: usize) {
        let doc = self.export.doc;
        if let Some(layout) = &node.layout {
            let (stack, start, end) = match layout.dir {
                Dir::Row => ("HStack", "top", "bottom"),
                Dir::Column => ("VStack", "leading", "trailing"),
            };
            let alignment = match layout.align.as_str() {
                "center" => "center",
                "end" => end,
                _ => start,
            };
            if layout.wrap {
                let minimum = children(doc, node).filter(|c| !c.absolute).map(|c| c.w).reduce(f64::min).unwrap_or(1.0).max(1.0);
                line(&mut self.code, indent, "// Use a flow layout for variable-width wrapping.");
                line(&mut self.code, indent, format_args!("LazyVGrid(columns: [GridItem(.adaptive(minimum: {}), spacing: {})], spacing: {}) {{", n(minimum), n(layout.gap), n(layout.cross_gap.unwrap_or(layout.gap))));
            } else {
                line(&mut self.code, indent, format_args!("{stack}(alignment: .{alignment}, spacing: {}) {{", n(layout.gap)));
            }
            let depth = indent + 4;
            let justify = if layout.wrap { "start" } else { layout.justify.as_str() };
            let mut kids = children(doc, node).filter(|child| !child.absolute).peekable();
            if kids.peek().is_none() {
                line(&mut self.code, depth, "EmptyView()");
            } else {
                if matches!(justify, "center" | "end") {
                    line(&mut self.code, depth, "Spacer(minLength: 0)");
                }
                while let Some(child) = kids.next() {
                    self.node(child, true, false, depth);
                    if justify == "between" && kids.peek().is_some() {
                        line(&mut self.code, depth, "Spacer(minLength: 0)");
                    }
                }
                if justify == "center" {
                    line(&mut self.code, depth, "Spacer(minLength: 0)");
                }
            }
            line(&mut self.code, indent, "}");
            let [t, r, b, l] = layout.padding.map(n);
            line(&mut self.code, depth, format_args!(".padding(EdgeInsets(top: {t}, leading: {l}, bottom: {b}, trailing: {r}))"));
        } else {
            line(&mut self.code, indent, "ZStack(alignment: .topLeading) {");
            let mut kids = children(doc, node).peekable();
            if kids.peek().is_none() {
                line(&mut self.code, indent + 4, "Color.clear");
            }
            for child in kids {
                self.node(child, false, true, indent + 4);
            }
            line(&mut self.code, indent, "}");
        }
    }

    fn text(&mut self, node: &Node, fill: Option<&str>, indent: usize) {
        let font = self.export.doc.font(node);
        let pieces = runs(node, node.text.as_deref().unwrap_or(""), 0);
        let depth = indent + 4;
        if pieces.len() > 1 { line(&mut self.code, indent, "("); }
        for (i, (part, run)) in pieces.iter().enumerate() {
            let mut styled = node.clone();
            if let Some(f) = run.and_then(|r| r.font.as_ref()) {
                styled.font = Some(f.over(&node.font.clone().unwrap_or_default()));
            }
            let rf = self.export.doc.font(&styled);
            let color = run.and_then(|r| r.fills.as_ref()).and_then(|ps| ps.iter().rev().find(|p| p.visible))
                .and_then(|p| self.export.swift_style(node, p));
            let own_fill = color.as_deref().or(fill).unwrap_or("Color(hex: 0x111111)");
            let at = if pieces.len() > 1 { depth } else { indent };
            let value = text_case(part, &rf.case);
            let plus = if i == 0 { "" } else { "+ " };
            line(&mut self.code, at, format_args!("{plus}Text({})", swift_string(&value)));
            let weights = ["ultraLight", "thin", "light", "regular", "medium", "semibold", "bold", "heavy", "black"];
            let weight = weights[((rf.weight / 100.0).round() as usize).clamp(1, 9) - 1];
            let size = n(rf.size);
            if rf.family == DEFAULT_FAMILY {
                line(&mut self.code, at + 4, format_args!(".font(.system(size: {size}, weight: .{weight}))"));
            } else {
                line(&mut self.code, at + 4, format_args!(".font(.custom({}, size: {size}).weight(.{weight}))", swift_string(&rf.family)));
            }
            if rf.italic { line(&mut self.code, at + 4, ".italic()"); }
            if rf.letter_spacing != 0.0 {
                line(&mut self.code, at + 4, format_args!(".tracking({})", n(rf.letter_spacing)));
            }
            match rf.decoration.as_str() {
                "underline" => line(&mut self.code, at + 4, ".underline()"),
                "strikethrough" => line(&mut self.code, at + 4, ".strikethrough()"),
                _ => {}
            }
            line(&mut self.code, at + 4, format_args!(".foregroundStyle({own_fill})"));
        }
        if pieces.len() > 1 { line(&mut self.code, indent, ")"); }
        match font.case.as_str() {
            "upper" => line(&mut self.code, depth, ".textCase(.uppercase)"),
            "lower" => line(&mut self.code, depth, ".textCase(.lowercase)"),
            _ => {}
        }
        let alignment = match font.align.as_str() {
            "center" => "center",
            "right" => "trailing",
            _ => "leading",
        };
        line(&mut self.code, depth, format_args!(".multilineTextAlignment(.{alignment})"));
        let spacing = font.line_height - font.size * 1.2;
        if spacing > 0.0 {
            line(&mut self.code, depth, format_args!(".lineSpacing({})", n(spacing)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::ops::apply;
    use serde_json::json;

    fn sample() -> Doc {
        let ops = vec![
            json!({ "op": "style", "kind": "color", "id": "primary", "name": "Primary", "value": "#2F6BFF" }),
            json!({ "op": "style", "kind": "text", "id": "title", "name": "Title", "font": { "size": 24, "weight": 700, "lineHeight": 32 } }),
            json!({ "op": "create", "type": "frame", "id": "home", "name": "2 Home Screen", "w": 320, "h": 480,
              "layout": { "dir": "column", "gap": 12, "padding": [8, 10, 14, 16] }, "children": [
                { "type": "text", "id": "title-text", "name": "Title", "text": "A & <B> {C}\n\"quote\"", "textStyle": "title" },
                { "type": "frame", "id": "button", "name": "Button", "w": 100, "h": 40, "fill": "@primary",
                  "layout": { "dir": "row", "justify": "center" }, "children": [
                    { "type": "text", "id": "label", "name": "Label", "text": "Save" }
                  ] },
                { "type": "frame", "id": "art", "name": "Art", "w": 150, "h": 80, "children": [
                    { "type": "rect", "id": "rect", "name": "Card", "x": 3, "y": 4, "w": 50, "h": 40,
                      "radius": [1, 2, 3, 4], "fill": "@primary", "stroke": { "width": 2, "color": "#FFFFFF" },
                      "shadow": { "x": 1, "y": 2, "blur": 3, "color": "#00000080" } },
                    { "type": "ellipse", "id": "oval", "name": "Card", "x": 60, "w": 16, "h": 12, "fill": "#ABC" },
                    { "type": "line", "id": "line", "w": 20, "h": 20, "flip": true },
                    { "type": "image", "id": "image", "name": "Artwork", "w": 30, "h": 30, "src": "design/assets/art.png", "fit": "contain" },
                    { "type": "text", "id": "hidden", "name": "Hidden item", "visible": false, "text": "Secret text" }
                  ] },
                { "type": "rect", "id": "pin", "name": "Pin", "absolute": true, "x": 91, "y": 7, "w": 5, "h": 6 },
                { "type": "rect", "id": "fill", "name": "Fill", "w": 30, "h": 10, "sizing": { "w": "fill", "h": "fill" } }
              ] }),
            json!({ "op": "component", "id": "button" }),
            json!({ "op": "instance", "component": "button", "id": "copy", "parent": "home", "overrides": { "label": { "text": "Save a copy" } } }),
        ];
        apply(&Doc::default(), &ops, None).unwrap().doc
    }

    #[test]
    fn react_exports_layout_styles_and_instance_contents() {
        let doc = sample();
        let (name, tsx, css) = react(&doc, "home").unwrap();
        assert_eq!(name, "View2HomeScreen");
        for expected in [
            "import \"./View2HomeScreen.css\"",
            "export default function View2HomeScreen()",
            "A &amp; &lt;B&gt; &#123;C&#125;<br />&quot;quote&quot;",
            "{/* instance of Button */}", "Save a copy</span>",
            r#"src="design/assets/art.png" alt="Artwork""#,
        ] {
            assert!(tsx.contains(expected), "missing {expected:?}\n{tsx}");
        }
        for expected in [
            "display: flex;", "flex-direction: column;", "gap: 12px;", "padding: 8px 10px 14px 16px;",
            "--primary: #2F6BFF;", "background-color: var(--primary);", "font-size: 24px;",
            "position: absolute;\n  left: 91px;\n  top: 7px;", "position: relative;", "flex: 1 1 0;",
            "align-self: stretch;", "border-radius: 1px 2px 3px 4px;", "border-radius: 50%;",
            "box-shadow: inset 0 0 0 2px #FFFFFF, 1px 2px 3px #00000080;",
            ".view2-home-screen-card-2", "border-top: 1px solid #000000;", "transform: rotate(-45deg);",
            "object-fit: contain;",
        ] {
            assert!(css.contains(expected), "missing {expected:?}\n{css}");
        }
        assert!(!tsx.contains("Secret text") && !css.contains("hidden-item"));
        assert_eq!(react(&doc, "home").unwrap(), (name, tsx, css));
    }

    #[test]
    fn swiftui_exports_layout_styles_and_instance_contents() {
        let doc = sample();
        let (name, swift) = swiftui(&doc, "home").unwrap();
        assert_eq!(name, "View2HomeScreen");
        for expected in [
            "struct View2HomeScreen: View", "#Preview {\n    View2HomeScreen()",
            "VStack(alignment: .leading, spacing: 12)", "HStack(alignment: .top, spacing: 0)",
            "ZStack(alignment: .topLeading)", ".padding(EdgeInsets(top: 8, leading: 16, bottom: 14, trailing: 10))",
            ".offset(x: 91, y: 7)", ".offset(x: 3, y: 4)", "Spacer(minLength: 0)",
            ".frame(maxWidth: .infinity, maxHeight: .infinity", ".font(.system(size: 24, weight: .bold))",
            r#"Text("A & <B> {C}\n\"quote\"")"#, r#"Text("Save a copy")"#,
            "static let dsPrimary = Color(hex: 0x2F6BFF)", ".fill(Color.dsPrimary)",
            "UnevenRoundedRectangle(topLeadingRadius: 1, bottomLeadingRadius: 4, bottomTrailingRadius: 3, topTrailingRadius: 2)",
            ".strokeBorder(Color(hex: 0xFFFFFF), lineWidth: 2)", ".shadow(color: Color(hex: 0x000000, alpha: 0.5), radius: 3, x: 1, y: 2)",
            "Ellipse()", "path.move(to: CGPoint(x: 0, y: 20))", r#"Image("art")"#, ".aspectRatio(contentMode: .fit)",
        ] {
            assert!(swift.contains(expected), "missing {expected:?}\n{swift}");
        }
        assert!(!swift.contains("Secret text"));
    }

    #[test]
    fn missing_nodes_have_the_same_error_in_both_formats() {
        let doc = Doc::default();
        assert_eq!(react(&doc, "missing").unwrap_err(), "no node [missing]");
        assert_eq!(swiftui(&doc, "missing").unwrap_err(), "no node [missing]");
    }
}

fn dimensions(node: &Node) -> [(&'static str, Option<f64>); 4] {
    [("min-width", node.min_w), ("max-width", node.max_w), ("min-height", node.min_h), ("max-height", node.max_h)]
}

fn winding(node: &Node) -> &str {
    if node.kind == Kind::Boolean || node.winding.as_deref() == Some("evenodd") { "evenodd" } else { "nonzero" }
}

fn css_case(case: &str) -> &str {
    match case {
        "upper" => "uppercase",
        "lower" => "lowercase",
        "title" => "capitalize",
        _ => "none",
    }
}

fn css_blend(blend: &str) -> &str {
    if blend == "pass-through" { "normal" } else { blend }
}

fn js_string(s: &str) -> String {
    serde_json::Value::String(s.into()).to_string()
}

fn jsx_text(s: &str) -> String {
    esc(s).replace('{', "&#123;").replace('}', "&#125;")
        .replace("\r\n", "\n").replace('\r', "\n").replace('\n', "<br />")
}

impl Export<'_> {
    fn css_alpha(&self, color: &str, opacity: f64) -> Option<String> {
        let c = self.css_paint(color)?;
        Some(if opacity == 1.0 { c } else { format!("color-mix(in srgb, {c} {}%, transparent)", n(opacity * 100.0)) })
    }

    fn css_solid(&self, paint: &Paint) -> Option<String> {
        self.css_alpha(paint.color.as_deref()?, paint.opacity)
    }

    fn css_fills(&self, fills: &[&Paint], property: &mut impl FnMut(&str, &str)) {
        if let [paint] = fills
            && let Some(fill) = self.css_solid(paint)
        {
            property("background-color", &fill);
        } else if !fills.is_empty() {
            let backgrounds = fills.iter().filter_map(|p| self.css_background(p)).collect::<Vec<_>>();
            property("background", &backgrounds.join(", "));
            property("background-blend-mode", &fills.iter().map(|p| css_blend(p.blend.as_deref().unwrap_or("normal"))).collect::<Vec<_>>().join(", "));
        }
    }

    fn css_background(&self, paint: &Paint) -> Option<String> {
        if paint.kind == "solid" {
            let solid = self.css_solid(paint)?;
            return Some(format!("linear-gradient({solid}, {solid})"));
        }
        if paint.kind == "image" {
            let src = css_string(paint.src.as_deref().filter(|s| super::model::safe_src(s))?);
            let (position, size, repeat) = match paint.fit.as_deref() {
                Some("tile") => ("0 0".into(), paint.scale.map(|s| format!("{}% auto", n(s * 100.0))).unwrap_or("auto".into()), "repeat"),
                Some("crop") => {
                    let [x, y, w, h] = paint.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]);
                    let pos = |origin, size: f64| n(if size < 1.0 { origin * 100.0 / (1.0 - size) } else { 0.0 });
                    (format!("{}% {}%", pos(x, w), pos(y, h)), format!("{}% {}%", n(100.0 / w.max(0.01)), n(100.0 / h.max(0.01))), "no-repeat")
                }
                Some("fit") => ("center".into(), "contain".into(), "no-repeat"),
                _ => ("center".into(), "cover".into(), "no-repeat"),
            };
            let url = format!("url({src})");
            let image = if paint.opacity == 1.0 { url } else { format!("cross-fade({url} {}%, transparent)", n(paint.opacity * 100.0)) };
            return Some(format!("{image} {position} / {size} {repeat}"));
        }
        let ([x, y], [u, v]) = handles(paint);
        let angle = ((v - y).atan2(u - x).to_degrees() + 90.0).rem_euclid(360.0);
        let center = format!("{}% {}%", n(x * 100.0), n(y * 100.0));
        let stops = paint.stops.iter().filter_map(|s| Some(format!("{} {}%", self.css_alpha(&s.color, paint.opacity)?, n(s.at * 100.0)))).collect::<Vec<_>>().join(", ");
        Some(match paint.kind.as_str() {
            "linear" => format!("linear-gradient({}deg, {stops})", n(angle)),
            "radial" => {
                let radius = (u-x).hypot(v-y) * 100.0;
                format!("radial-gradient(ellipse {}% {}% at {center}, {stops})", n(radius), n(radius))
            }
            _ => format!("conic-gradient(from {}deg at {center}, {stops})", n(angle)),
        })
    }

    fn swift_style(&self, node: &Node, paint: &Paint) -> Option<String> {
        if paint.kind == "solid" {
            let c = self.swift_paint(node, paint.color.as_deref()?)?;
            return Some(if paint.opacity == 1.0 { c } else { format!("{c}.opacity({})", n(paint.opacity)) });
        }
        if paint.kind == "image" { return None; }
        let ([x, y], [u, v]) = handles(paint);
        let start = format!("UnitPoint(x: {}, y: {})", n(x), n(y));
        let end = format!("UnitPoint(x: {}, y: {})", n(u), n(v));
        let angle = (v - y).atan2(u - x).to_degrees();
        let stops = paint.stops.iter().filter_map(|s| {
            let mut c = self.swift_paint(node, &s.color)?;
            if paint.opacity != 1.0 { let _ = write!(c, ".opacity({})", n(paint.opacity)); }
            Some(format!(".init(color: {c}, location: {})", n(s.at)))
        }).collect::<Vec<_>>().join(", ");
        Some(match paint.kind.as_str() {
            "linear" => format!("LinearGradient(stops: [{stops}], startPoint: {start}, endPoint: {end})"),
            "radial" => format!("RadialGradient(stops: [{stops}], center: {start}, startRadius: 0, endRadius: {})", n(((u-x)*node.w).hypot((v-y)*node.h))),
            _ => format!("AngularGradient(gradient: Gradient(stops: [{stops}]), center: {start}, angle: .degrees({}))", n(angle)),
        })
    }
}

fn swift_blend(blend: &str) -> String {
    let name = pascal(css_blend(blend));
    let mut chars = name.chars();
    chars.next().map(|c| c.to_ascii_lowercase().to_string() + chars.as_str()).unwrap_or("normal".into())
}

fn swift_stroke(s: &super::model::Stroke, width: f64) -> String {
    let cap = s.cap.as_deref().unwrap_or("butt");
    let join = s.join.as_deref().unwrap_or("miter");
    let dash = s.dash.iter().copied().map(n).collect::<Vec<_>>().join(", ");
    format!("StrokeStyle(lineWidth: {}, lineCap: .{cap}, lineJoin: .{join}, dash: [{dash}])", n(width))
}

fn swift_path(paths: &[super::model::SubPath]) -> String {
    let mut out = String::from("Path { p in\n");
    let point = |x, y| format!("CGPoint(x: {}, y: {})", n(x), n(y));
    for path in paths {
        let Some(first) = path.points.first() else { continue };
        let _ = writeln!(out, "    p.move(to: {})", point(first.x, first.y));
        let next = path.points.iter().skip(1).chain(path.closed.then_some(first));
        for (a, b) in path.points.iter().zip(next) {
            let end = point(b.x, b.y);
            if a.hout.is_some() || b.hin.is_some() {
                let [ax, ay] = a.hout.unwrap_or([0.0, 0.0]);
                let [bx, by] = b.hin.unwrap_or([0.0, 0.0]);
                let _ = writeln!(out, "    p.addCurve(to: {end}, control1: {}, control2: {})", point(a.x + ax, a.y + ay), point(b.x + bx, b.y + by));
            } else {
                let _ = writeln!(out, "    p.addLine(to: {end})");
            }
        }
        if path.closed { out.push_str("    p.closeSubpath()\n"); }
    }
    out.push('}');
    out
}
