//! Editable React and SwiftUI exports of a design subtree.

use super::model::{DEFAULT_FAMILY, Dir, Doc, Kind, Layout, Node, Radius, rgba};
use super::svg::esc;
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
    node.children.iter().filter_map(|id| doc.nodes.get(id)).filter(|node| node.visible)
}

fn line(out: &mut String, indent: usize, content: impl std::fmt::Display) {
    let _ = writeln!(out, "{:indent$}{content}", "");
}

struct Export<'a> {
    doc: &'a Doc,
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
        Self { doc, styles }
    }

    fn css_paint(&self, paint: &str) -> Option<String> {
        if let Some(id) = paint.strip_prefix('@') {
            return self.styles.get(id).map(|name| format!("var({name})"));
        }
        self.doc.paint(paint)
    }

    fn swift_paint(&self, paint: &str) -> Option<String> {
        if let Some(id) = paint.strip_prefix('@') {
            return self.styles.get(id).map(|name| format!("Color.{name}"));
        }
        swift_color(&self.doc.paint(paint)?)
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
    if root.visible {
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
        if let Some(layout) = &node.layout {
            property("display", "flex");
            property("flex-direction", if layout.dir == Dir::Row { "row" } else { "column" });
            property("gap", &format!("{}px", n(layout.gap)));
            property("padding", &layout.padding.map(|v| format!("{}px", n(v))).join(" "));
            property("align-items", flex_alignment(&layout.align));
            property("justify-content", flex_alignment(&layout.justify));
        }
        if let Some(fill) = node.fill_color().and_then(|p| self.export.css_paint(p)) {
            property(if node.kind == Kind::Text { "color" } else { "background-color" }, &fill);
        } else if node.kind == Kind::Text {
            property("color", "#111111");
        }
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
        if let Some(stroke) = node.stroke() {
            if node.kind != Kind::Line && stroke.width > 0.0 {
                if let Some(color) = self.export.css_paint(stroke.paint.color.as_deref().unwrap_or("#000000")) {
                    shadows.push(format!("inset 0 0 0 {}px {color}", n(stroke.width)));
                }
            }
        }
        if let Some(shadow) = node.effects.iter().find(|e| e.kind == "drop-shadow" && e.visible) {
            if let Some(color) = self.export.css_paint(shadow.color()) {
                shadows.push(format!("{}px {}px {}px {color}", n(shadow.x), n(shadow.y), n(shadow.blur)));
            }
        }
        if !shadows.is_empty() {
            property("box-shadow", &shadows.join(", "));
        }
        if node.opacity != 1.0 {
            property("opacity", &n(node.opacity));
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
        line(&mut self.css, 0, "}");
        if node.kind == Kind::Line {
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
        let attrs = format!("className=\"{class}\"");
        match node.kind {
            Kind::Text => {
                let tag = if flow.is_some_and(|layout| layout.dir == Dir::Row) { "span" } else { "p" };
                let text = esc(node.text.as_deref().unwrap_or(""))
                    .replace('{', "&#123;").replace('}', "&#125;")
                    .replace("\r\n", "\n").replace('\r', "\n").replace('\n', "<br />");
                line(&mut self.jsx, depth, format_args!("<{tag} {attrs}>{text}</{tag}>"));
            }
            Kind::Image => {
                let src = esc(node.src.as_deref().unwrap_or(""));
                let alt = esc(&node.name);
                line(&mut self.jsx, depth, format_args!(r#"<img {attrs} src="{src}" alt="{alt}" />"#));
            }
            _ => {
                let mut kids = children(doc, node).peekable();
                if kids.peek().is_none() {
                    line(&mut self.jsx, depth, format_args!("<div {attrs} />"));
                } else {
                    line(&mut self.jsx, depth, format_args!("<div {attrs}>"));
                    for child in kids {
                        self.node(child, node.layout.as_ref(), false, depth + 2);
                    }
                    line(&mut self.jsx, depth, "</div>");
                }
            }
        }
        if root && node.kind == Kind::Instance {
            line(&mut self.jsx, indent, "</>");
        }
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
    if tl == tr && tl == br && tl == bl {
        if tl == 0.0 {
            "Rectangle()".into()
        } else {
            format!("RoundedRectangle(cornerRadius: {})", n(tl))
        }
    } else {
        format!(
            "UnevenRoundedRectangle(topLeadingRadius: {}, bottomLeadingRadius: {}, bottomTrailingRadius: {}, topTrailingRadius: {})",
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
    if root.visible {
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
        let fill = node.fill_color().and_then(|p| self.export.swift_paint(p));
        let shape = swift_shape(node);
        match node.kind {
            Kind::Rect | Kind::Ellipse => {
                let color = fill.as_deref().unwrap_or("Color.clear");
                line(&mut self.code, indent, format_args!("{shape}.fill({color})"));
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
            Kind::Line => {
                let (color, width) = line_stroke(node);
                let color = self.export.swift_paint(color).unwrap_or_else(|| "Color.clear".into());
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
            match (flow, sizing) {
                (true, "hug") => {}
                (true, "fill") => flexible.push(format!("{max_axis}: .infinity")),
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
        if node.kind.container() {
            if let Some(color) = fill {
                line(&mut self.code, depth, format_args!(".background({shape}.fill({color}))"));
            }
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
        if let Some(stroke) = node.stroke() {
            if node.kind != Kind::Line && stroke.width > 0.0 {
                if let Some(color) = self.export.swift_paint(stroke.paint.color.as_deref().unwrap_or("#000000")) {
                    line(&mut self.code, depth, format_args!(".overlay({shape}.strokeBorder({color}, lineWidth: {}))", n(stroke.width)));
                }
            }
        }
        if let Some(shadow) = node.effects.iter().find(|e| e.kind == "drop-shadow" && e.visible) {
            if let Some(color) = self.export.swift_paint(shadow.color()) {
                line(&mut self.code, depth, format_args!(".shadow(color: {color}, radius: {}, x: {}, y: {})", n(shadow.blur), n(shadow.x), n(shadow.y)));
            }
        }
        if node.opacity != 1.0 {
            line(&mut self.code, depth, format_args!(".opacity({})", n(node.opacity)));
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
            line(&mut self.code, indent, format_args!("{stack}(alignment: .{alignment}, spacing: {}) {{", n(layout.gap)));
            let depth = indent + 4;
            let justify = layout.justify.as_str();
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
        let weights = ["ultraLight", "thin", "light", "regular", "medium", "semibold", "bold", "heavy", "black"];
        let weight = weights[((font.weight / 100.0).round() as usize).clamp(1, 9) - 1];
        let size = n(font.size);
        let text = swift_string(node.text.as_deref().unwrap_or(""));
        line(&mut self.code, indent, format_args!("Text({text})"));
        let depth = indent + 4;
        if font.family == DEFAULT_FAMILY {
            line(&mut self.code, depth, format_args!(".font(.system(size: {size}, weight: .{weight}))"));
        } else {
            line(&mut self.code, depth, format_args!(".font(.custom({}, size: {size}).weight(.{weight}))", swift_string(&font.family)));
        }
        if font.italic {
            line(&mut self.code, depth, ".italic()");
        }
        if font.letter_spacing != 0.0 {
            line(&mut self.code, depth, format_args!(".tracking({})", n(font.letter_spacing)));
        }
        let fill = fill.unwrap_or("Color(hex: 0x111111)");
        line(&mut self.code, depth, format_args!(".foregroundStyle({fill})"));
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
