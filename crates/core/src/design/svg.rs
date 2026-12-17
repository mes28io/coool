//! A node as SVG (`design_export` format `svg`): the node's box at 0,0, its subtree drawn in order, frames clipped,
//! text wrapped as the panel wraps it (by the same estimate the layout uses when nothing better is known), images
//! referenced by their project path relative to the SVG's folder.

use super::model::{Doc, Kind, Node, Paint, Run, rgba};
use std::fmt::Write;

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn n(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    if r.fract() == 0.0 { format!("{}", r as i64) } else { format!("{r}") }
}

/// (colour as `#RRGGBB`, opacity) for a paint.
fn color(doc: &Doc, id: &str, p: &str) -> Option<(String, f64)> {
    let c = doc.color_at(Some(id), p)?;
    let (r, g, b, a) = rgba(&c)?;
    Some((format!("#{r:02X}{g:02X}{b:02X}"), a))
}

/// The SVG for node `id`. `asset`: how an image's project path is written (relative to where the SVG goes).
pub fn export(doc: &Doc, id: &str, asset: &dyn Fn(&str) -> String) -> Result<String, String> {
    let root = doc.nodes.get(id).ok_or_else(|| format!("no node [{id}]"))?;
    let mut defs = String::new();
    let mut body = String::new();
    let mut ctx = Ctx { doc, defs: &mut defs, next: 0, asset };
    // A turned node is drawn as it shows: the picture is the box around its turned corners.
    let (x0, y0, x1, y1) = super::model::turned_box(root.x, root.y, root.w, root.h, root.rotation);
    ctx.node(id, -x0, -y0, &mut body);
    let (w, h) = (x1 - x0, y1 - y0);
    let mut out = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{}" height="{}" viewBox="0 0 {} {}">"#, n(w), n(h), n(w), n(h));
    out.push('\n');
    if !defs.is_empty() {
        let _ = writeln!(out, "<defs>\n{defs}</defs>");
    }
    out.push_str(&body);
    out.push_str("</svg>\n");
    Ok(out)
}

struct Ctx<'a> {
    doc: &'a Doc,
    defs: &'a mut String,
    next: usize,
    asset: &'a dyn Fn(&str) -> String,
}

/// A rounded rectangle path (each corner its own radius).
pub fn rrect(x: f64, y: f64, w: f64, h: f64, r: [f64; 4]) -> String {
    let m = (w.min(h) / 2.0).max(0.0);
    let [a, b, c, d] = r.map(|v| v.clamp(0.0, m));
    format!(
        "M{} {}H{}A{b} {b} 0 0 1 {} {}V{}A{c} {c} 0 0 1 {} {}H{}A{d} {d} 0 0 1 {} {}V{}A{a} {a} 0 0 1 {} {}Z",
        n(x + a),
        n(y),
        n(x + w - b),
        n(x + w),
        n(y + b),
        n(y + h - c),
        n(x + w - c),
        n(y + h),
        n(x + d),
        n(x),
        n(y + h - d),
        n(y + a),
        n(x + a),
        n(y),
        a = n(a),
        b = n(b),
        c = n(c),
        d = n(d)
    )
}

/// Lines of a text as wrapped in its box (character estimate).
pub fn wrap(doc: &Doc, node: &Node) -> Vec<String> {
    let f = doc.font(node);
    let size = node.runs.iter().filter_map(|r| r.font.as_ref()?.size).fold(f.size, f64::max);
    let cw = (size * if f.case == "upper" { 0.594 } else { 0.55 } + f.letter_spacing).max(0.01);
    let indent = if matches!(node.list.as_deref(), Some("bullet" | "number")) { size * 1.2 } else { 0.0 };
    let text = node.text.as_deref().unwrap_or("");
    let width = if node.text_size() == "auto-width" { None } else { Some(node.w) };
    let Some(w) = width.filter(|w| *w > cw) else {
        return text.split('\n').map(String::from).collect();
    };
    // The estimate (0.55em a character) can wrap more than the panel's real measure did: its height says how
    // many lines the text took there, so allow more characters a line until it fits in those.
    let fits = if f.line_height > 0.0 { (node.h / f.line_height).round().max(1.0) as usize } else { usize::MAX };
    let mut low = ((w - indent) / cw).floor().max(1.0) as usize;
    let mut high = low.max(text.chars().count());
    while low < high {
        let mid = low + (high - low) / 2;
        if wrap_at(text, mid).len() <= fits {
            high = mid;
        } else {
            low = mid + 1;
        }
    }
    wrap_at(text, low)
}

fn wrap_at(text: &str, per: usize) -> Vec<String> {
    let mut out = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para.split(' ') {
            if line.is_empty() {
                line = word.to_string();
            } else if line.chars().count() + 1 + word.chars().count() <= per {
                line.push(' ');
                line.push_str(word);
            } else {
                out.push(std::mem::take(&mut line));
                line = word.to_string();
            }
        }
        out.push(line);
    }
    out
}

/// Splits text at run boundaries using the document's character offsets.
pub(super) fn runs<'a>(node: &'a Node, text: &'a str, offset: usize) -> Vec<(&'a str, Option<&'a Run>)> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut active = None;
    for (i, (byte, _)) in text.char_indices().enumerate() {
        let run = node.runs.iter().rev().position(|r| r.start <= offset + i && offset + i < r.end);
        if active != run {
            if start < byte {
                parts.push((&text[start..byte], active.and_then(|r| node.runs.iter().rev().nth(r))));
            }
            start = byte;
            active = run;
        }
    }
    parts.push((&text[start..], active.and_then(|r| node.runs.iter().rev().nth(r))));
    parts
}

pub(super) fn text_case(text: &str, case: &str) -> String {
    match case {
        "upper" => text.to_uppercase(),
        "lower" => text.to_lowercase(),
        "title" => {
            let mut start = true;
            let mut out = String::new();
            for c in text.chars() {
                if start { out.extend(c.to_uppercase()); } else { out.push(c); }
                start = c.is_whitespace();
            }
            out
        }
        _ => text.into(),
    }
}

pub(super) fn handles(p: &Paint) -> ([f64; 2], [f64; 2]) {
    let from = p.from.unwrap_or(if p.kind == "linear" { [0.0, 0.0] } else { [0.5, 0.5] });
    (from, p.to.unwrap_or(if p.kind == "linear" { [1.0, 1.0] } else { [1.0, 0.5] }))
}

impl Ctx<'_> {
    fn id(&mut self, base: &str) -> String {
        self.next += 1;
        format!("{base}{}", self.next)
    }

    fn paint(&mut self, id: &str, node: &Node, p: &Paint, attr: &str) -> String {
        let (value, opacity) = match p.kind.as_str() {
            "solid" => p.color.as_deref().and_then(|c| color(self.doc, id, c)).unwrap_or(("none".into(), 1.0)),
            "image" => {
                let key = self.id("imagePaint");
                let src = esc(&(self.asset)(p.src.as_deref().filter(|s| super::model::safe_src(s)).unwrap_or("")));
                let fit = p.fit.as_deref().unwrap_or("fill");
                let (w, h) = if fit == "tile" {
                    let scale = p.scale.unwrap_or(1.0).max(0.01);
                    (scale, scale)
                } else { (1.0, 1.0) };
                let ratio = if fit == "fit" { "xMidYMid meet" } else { "xMidYMid slice" };
                let [cx, cy, cw, ch] = if fit == "crop" { p.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]) } else { [0.0, 0.0, 1.0, 1.0] };
                let (iw, ih) = (node.w * w, node.h * h);
                let _ = writeln!(self.defs, r#"<pattern id="{key}" width="{w}" height="{h}" viewBox="{} {} {} {}" preserveAspectRatio="none"><image width="{}" height="{}" href="{src}" preserveAspectRatio="{ratio}"/></pattern>"#, n(cx * iw), n(cy * ih), n(cw * iw), n(ch * ih), n(iw), n(ih));
                (format!("url(#{key})"), 1.0)
            }
            kind => {
                let key = self.id("gradient");
                let ([x, y], [u, v]) = handles(p);
                let (tag, geometry) = if kind == "radial" {
                    ("radialGradient", format!(r#"cx="{x}" cy="{y}" r="{}""#, (u - x).hypot(v - y)))
                } else {
                    if kind == "angular" {
                        self.defs.push_str("<!-- Angular gradient approximated with a linear gradient. -->\n");
                    }
                    ("linearGradient", format!(r#"x1="{x}" y1="{y}" x2="{u}" y2="{v}""#))
                };
                let _ = writeln!(self.defs, r#"<{tag} id="{key}" gradientUnits="objectBoundingBox" {geometry}>"#);
                for stop in &p.stops {
                    if let Some((c, a)) = color(self.doc, id, &stop.color) {
                        let _ = writeln!(self.defs, r#"<stop offset="{}" stop-color="{c}" stop-opacity="{}"/>"#, stop.at, n(a));
                    }
                }
                let _ = writeln!(self.defs, "</{tag}>");
                (format!("url(#{key})"), 1.0)
            }
        };
        let mut out = format!(r#" {attr}="{value}""#);
        let alpha = opacity * p.opacity;
        if alpha < 1.0 {
            let _ = write!(out, r#" {attr}-opacity="{}""#, n(alpha));
        }
        if let Some(blend) = p.blend.as_deref().filter(|b| *b != "pass-through") {
            let _ = write!(out, r#" style="mix-blend-mode:{}""#, esc(blend));
        }
        out
    }

    fn effects(&mut self, id: &str, nd: &Node, out: &mut String) -> String {
        let mut primitives = String::new();
        let mut input = "SourceGraphic".to_string();
        for (i, e) in self.doc.effects_of(nd).iter().enumerate().filter(|(_, e)| e.visible) {
            let result = format!("effect{i}");
            let blur = n(e.blur / 2.0);
            match e.kind.as_str() {
                "background-blur" => out.push_str("<!-- Background blur is unsupported in SVG. -->\n"),
                "layer-blur" => {
                    let _ = writeln!(primitives, r#"<feGaussianBlur in="{input}" stdDeviation="{blur}" result="{result}"/>"#);
                    input = result;
                }
                _ => {
                    let Some((c, a)) = color(self.doc, id, e.color()) else { continue };
                    if e.kind == "drop-shadow" && e.spread == 0.0 {
                        let _ = writeln!(primitives, r#"<feDropShadow in="{input}" dx="{}" dy="{}" stdDeviation="{blur}" flood-color="{c}" flood-opacity="{}" result="{result}"/>"#, n(e.x), n(e.y), n(a));
                    } else {
                        let inner = e.kind == "inner-shadow";
                        let (operator, radius) = (if (e.spread > 0.0) != inner { "dilate" } else { "erode" }, n(e.spread.abs()));
                        let _ = writeln!(primitives, r#"<feColorMatrix in="{input}" type="matrix" values="0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 1 0" result="alpha"/>"#);
                        if e.spread != 0.0 {
                            let _ = writeln!(primitives, r#"<feMorphology in="alpha" operator="{operator}" radius="{radius}" result="spread"/>"#);
                        }
                        let source = if e.spread == 0.0 { "alpha" } else { "spread" };
                        let _ = writeln!(primitives, r#"<feGaussianBlur in="{source}" stdDeviation="{blur}"/><feOffset dx="{}" dy="{}" result="offset"/>"#, n(e.x), n(e.y));
                        if inner {
                            primitives.push_str("<feComposite in=\"alpha\" in2=\"offset\" operator=\"out\" result=\"offset\"/>\n");
                        }
                        let _ = writeln!(primitives, r#"<feFlood flood-color="{c}" flood-opacity="{}"/><feComposite in2="offset" operator="in" result="shadow"/>"#, n(a));
                        let (bottom, top) = if inner { (input.as_str(), "shadow") } else { ("shadow", input.as_str()) };
                        let _ = writeln!(primitives, r#"<feMerge result="{result}"><feMergeNode in="{bottom}"/><feMergeNode in="{top}"/></feMerge>"#);
                    }
                    input = result;
                }
            }
        }
        if primitives.is_empty() { return String::new(); }
        let fid = self.id("filter");
        let pad = self.doc.effects_of(nd).iter().filter(|e| e.visible)
            .map(|e| e.x.abs().max(e.y.abs()) + e.blur * 2.0 + e.spread.abs()).sum::<f64>().max(1.0);
        let x = pad / nd.w.max(1.0) * 100.0;
        let y = pad / nd.h.max(1.0) * 100.0;
        let _ = writeln!(self.defs, r#"<filter id="{fid}" x="-{x}%" y="-{y}%" width="{}%" height="{}%">{primitives}</filter>"#, 100.0 + 2.0 * x, 100.0 + 2.0 * y);
        format!(r#" filter="url(#{fid})""#)
    }

    fn node(&mut self, id: &str, ox: f64, oy: f64, out: &mut String) {
        let Some(nd) = self.doc.nodes.get(id) else { return };
        if !nd.visible || nd.kind == Kind::Slice { return; }
        let (x, y) = (ox + nd.x, oy + nd.y);
        let mut attrs = self.effects(id, nd, out);
        if nd.opacity < 1.0 { let _ = write!(attrs, r#" opacity="{}""#, n(nd.opacity)); }
        if let Some(blend) = nd.blend.as_deref().filter(|b| *b != "pass-through") { let _ = write!(attrs, r#" style="mix-blend-mode:{}""#, esc(blend)); }
        if nd.rotation != 0.0 { let _ = write!(attrs, r#" transform="rotate({} {} {})""#, n(nd.rotation), n(x + nd.w / 2.0), n(y + nd.h / 2.0)); }
        let _ = writeln!(out, r#"<g data-id="{}"{attrs}>"#, esc(id));
        if nd.smoothing.unwrap_or(0.0) > 0.0 {
            out.push_str("<!-- Corner smoothing approximated with rounded corners. -->\n");
        }
        let radius = nd.radius.as_ref().map(|r| r.corners()).unwrap_or([0.0; 4]);
        let geometry = match nd.kind {
            Kind::Vector | Kind::Boolean => {
                let paths = super::vector::translate(&super::vector::outline(self.doc, id), x, y);
                let rule = if nd.kind == Kind::Boolean || nd.winding.as_deref() == Some("evenodd") { "evenodd" } else { "nonzero" };
                format!(r#"<path d="{}" fill-rule="{rule}" clip-rule="{rule}""#, super::vector::svg_d(&paths))
            }
            Kind::Ellipse => format!(r#"<ellipse cx="{}" cy="{}" rx="{}" ry="{}""#, n(x + nd.w / 2.0), n(y + nd.h / 2.0), n(nd.w / 2.0), n(nd.h / 2.0)),
            Kind::Text if nd.strokes.iter().any(|s| s.paint.visible && s.width > 0.0) => {
                let text_id = self.id("textShape");
                let mut outline = String::new();
                self.text(id, nd, x, y, &mut outline, Some(&text_id));
                self.defs.push_str(&outline);
                format!(r##"<use href="#{text_id}""##)
            }
            Kind::Line => {
                let (y1, y2) = if nd.flip { (y + nd.h, y) } else { (y, y + nd.h) };
                format!(r#"<line x1="{}" y1="{}" x2="{}" y2="{}""#, n(x), n(y1), n(x + nd.w), n(y2))
            }
            _ if radius.iter().all(|r| *r == radius[0]) => {
                let r = radius[0].min(nd.w.min(nd.h) / 2.0).max(0.0);
                let rx = if r > 0.0 { format!(r#" rx="{}""#, n(r)) } else { String::new() };
                format!(r#"<rect x="{}" y="{}" width="{}" height="{}"{rx}"#, n(x), n(y), n(nd.w), n(nd.h))
            }
            _ => format!(r#"<path d="{}""#, rrect(x, y, nd.w, nd.h, radius)),
        };
        let shape = |extra: &str| format!("{geometry}{extra}/>");
        if nd.kind == Kind::Text {
            self.text(id, nd, x, y, out, None);
        } else if nd.kind != Kind::Line {
            if nd.kind == Kind::Image {
                if let Some(src) = nd.src.as_ref().filter(|s| super::model::safe_src(s)) {
                    let ratio = match nd.fit.as_deref() {
                        Some("contain") => "xMidYMid meet",
                        Some("stretch") => "none",
                        _ => "xMidYMid slice",
                    };
                    let cid = self.id("clip");
                    let _ = writeln!(self.defs, r#"<clipPath id="{cid}">{}</clipPath>"#, shape(""));
                    let _ = writeln!(out, r#"<image x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="{ratio}" href="{}" clip-path="url(#{cid})"/>"#, n(x), n(y), n(nd.w), n(nd.h), esc(&(self.asset)(src)));
                } else {
                    let _ = writeln!(out, "{}", shape(r##" fill="#E6E6E6""##));
                }
            }
            for p in nd.fills.iter().filter(|p| p.visible) {
                let _ = writeln!(out, "{}", shape(&self.paint(id, nd, p, "fill")));
            }
        }
        if !nd.children.is_empty() && nd.kind != Kind::Boolean {
            let clip = nd.clips() && nd.kind.framelike();
            if clip {
                let cid = self.id("clip");
                let _ = writeln!(self.defs, r#"<clipPath id="{cid}">{}</clipPath>"#, shape(""));
                let _ = writeln!(out, r#"<g clip-path="url(#{cid})">"#);
            }
            for c in &nd.children { self.node(c, x, y, out); }
            if clip { out.push_str("</g>\n"); }
        }
        let default = super::model::Stroke::default();
        let strokes = if nd.kind == Kind::Line && nd.strokes.is_empty() { std::slice::from_ref(&default) } else { &nd.strokes };
        for s in strokes.iter().filter(|s| s.paint.visible && s.width > 0.0) {
            let mut stroke = self.paint(id, nd, &s.paint, "stroke");
            let mut width = s.width;
            if nd.kind != Kind::Line && s.align != "center" {
                width *= 2.0;
                if s.align == "inside" {
                    let cid = self.id("inside");
                    let _ = writeln!(self.defs, r#"<clipPath id="{cid}">{}</clipPath>"#, shape(""));
                    let _ = write!(stroke, r#" clip-path="url(#{cid})""#);
                } else {
                    let mid = self.id("outside");
                    let pad = width * 4.0;
                    let _ = writeln!(self.defs, r#"<mask id="{mid}" maskUnits="userSpaceOnUse" x="{}" y="{}" width="{}" height="{}"><rect x="{}" y="{}" width="{}" height="{}" fill="white"/>{}</mask>"#, n(x-pad), n(y-pad), n(nd.w+2.0*pad), n(nd.h+2.0*pad), n(x-pad), n(y-pad), n(nd.w+2.0*pad), n(nd.h+2.0*pad), shape(r#" fill="black""#));
                    let _ = write!(stroke, r#" mask="url(#{mid})""#);
                }
            }
            let cap = esc(s.cap.as_deref().unwrap_or("butt"));
            let join = esc(s.join.as_deref().unwrap_or("miter"));
            let _ = write!(stroke, r#" fill="none" stroke-width="{}" stroke-linecap="{cap}" stroke-linejoin="{join}""#, n(width));
            if !s.dash.is_empty() {
                let _ = write!(stroke, r#" stroke-dasharray="{}""#, s.dash.iter().copied().map(n).collect::<Vec<_>>().join(" "));
            }
            let _ = writeln!(out, "{}", shape(&stroke));
        }
        out.push_str("</g>\n");
    }

    fn text(&mut self, id: &str, node: &Node, x: f64, y: f64, out: &mut String, silhouette: Option<&str>) {
        let f = self.doc.font(node);
        let (anchor, tx) = match f.align.as_str() {
            "center" => ("middle", x + node.w / 2.0),
            "right" => ("end", x + node.w),
            _ => ("start", x),
        };
        let fallback = Paint::solid("#111111");
        let paints = node.fills.iter().filter(|p| p.visible).collect::<Vec<_>>();
        let paints = if paints.is_empty() || silhouette.is_some() { vec![&fallback] } else { paints };
        let text = node.text.as_deref().unwrap_or("");
        let lines = wrap(self.doc, node);
        for p in paints {
            let paint = if let Some(key) = silhouette {
                format!(r#" id="{key}""#)
            } else { self.paint(id, node, p, "fill") };
            let _ = write!(out, r#"<text text-anchor="{anchor}" xml:space="preserve"{}{paint}>"#, font_attrs(&f));
            let mut remaining = text;
            let mut offset = 0;
            let mut para = 0;
            let mut first = true;
            let mut baseline = y + (f.line_height - f.size) / 2.0 + f.size * 0.8;
            for row in &lines {
                let skip = if first { 0 } else if remaining.starts_with('\n') {
                    para += 1;
                    baseline += f.paragraph_spacing;
                    1
                } else if remaining.starts_with(' ') { 1 } else { 0 };
                let para_start = first || remaining.starts_with('\n');
                remaining = &remaining[skip..];
                offset += skip;
                let _ = write!(out, r#"<tspan x="{}" y="{}">"#, n(tx), n(baseline));
                if para_start {
                    match node.list.as_deref() {
                        Some("bullet") => out.push_str("• "),
                        Some("number") => { let _ = write!(out, "{}. ", para + 1); }
                        _ => {}
                    }
                }
                let mut height = f.line_height;
                for (part, run) in runs(node, row, offset) {
                    if let Some(run) = run {
                        let mut styled = node.clone();
                        if let Some(font) = &run.font {
                            styled.font = Some(font.over(&node.font.clone().unwrap_or_default()));
                        }
                        let rf = self.doc.font(&styled);
                        height = height.max(rf.line_height);
                        let paint = run.fills.iter().flatten().rev().find(|p| p.visible && silhouette.is_none())
                            .map(|p| self.paint(id, node, p, "fill")).unwrap_or_default();
                        let _ = write!(out, "<tspan{}{paint}>{}</tspan>", font_attrs(&rf), esc(&text_case(part, &rf.case)));
                    } else {
                        out.push_str(&esc(&text_case(part, &f.case)));
                    }
                }
                out.push_str("</tspan>");
                remaining = remaining.strip_prefix(row).unwrap_or(remaining);
                offset += row.chars().count();
                baseline += height;
                first = false;
            }
            out.push_str("</text>\n");
        }
    }
}

pub(super) fn decoration(deco: &str) -> &str {
    if deco == "strikethrough" { "line-through" } else { deco }
}

fn font_attrs(f: &super::model::FontR) -> String {
    format!(r#" font-family="{}, system-ui, sans-serif" font-size="{}" font-weight="{}" font-style="{}" letter-spacing="{}" text-decoration="{}""#,
        esc(&f.family), n(f.size), n(f.weight), if f.italic { "italic" } else { "normal" },
        n(f.letter_spacing), esc(decoration(&f.decoration)))
}
