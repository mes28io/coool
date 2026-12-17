//! A node as SVG (`design_export` format `svg`): the node's box at 0,0, its subtree drawn in order, frames clipped,
//! text wrapped as the panel wraps it (by the same estimate the layout uses when nothing better is known), images
//! referenced by their project path relative to the SVG's folder.

use super::model::{Doc, Kind, Node, rgba};
use std::fmt::Write;

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn n(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    if r.fract() == 0.0 { format!("{}", r as i64) } else { format!("{r}") }
}

/// (colour as `#RRGGBB`, opacity) for a paint.
fn color(doc: &Doc, p: &str) -> Option<(String, f64)> {
    let c = doc.paint(p)?;
    let (r, g, b, a) = rgba(&c)?;
    Some((format!("#{r:02X}{g:02X}{b:02X}"), a))
}

fn paint_attr(doc: &Doc, attr: &str, p: Option<&str>) -> String {
    match p.and_then(|p| color(doc, p)) {
        Some((c, a)) if a < 1.0 => format!(r#" {attr}="{c}" {attr}-opacity="{}""#, n(a)),
        Some((c, _)) => format!(r#" {attr}="{c}""#),
        None => format!(r#" {attr}="none""#),
    }
}

/// The SVG for node `id`. `asset`: how an image's project path is written (relative to where the SVG goes).
pub fn export(doc: &Doc, id: &str, asset: &dyn Fn(&str) -> String) -> Result<String, String> {
    let root = doc.nodes.get(id).ok_or_else(|| format!("no node [{id}]"))?;
    let mut defs = String::new();
    let mut body = String::new();
    let mut ctx = Ctx { doc, defs: &mut defs, next: 0, asset };
    ctx.node(id, -root.x, -root.y, &mut body, true);
    let mut out = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{}" height="{}" viewBox="0 0 {} {}">"#, n(root.w), n(root.h), n(root.w), n(root.h));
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
        "M{} {}H{}A{a} {a} 0 0 1 {} {}V{}A{b} {b} 0 0 1 {} {}H{}A{c} {c} 0 0 1 {} {}V{}A{d} {d} 0 0 1 {} {}Z",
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
    let cw = f.size * 0.55 + f.letter_spacing;
    let text = node.text.as_deref().unwrap_or("");
    let width = if node.text_size() == "auto-width" { None } else { Some(node.w) };
    let Some(w) = width.filter(|w| *w > cw) else {
        return text.split('\n').map(String::from).collect();
    };
    // The estimate (0.55em a character) can wrap more than the panel's real measure did: its height says how
    // many lines the text took there, so allow more characters a line until it fits in those.
    let fits = if f.line_height > 0.0 { (node.h / f.line_height).round().max(1.0) as usize } else { usize::MAX };
    let longest = text.chars().count().max(1);
    let mut per = (w / cw).floor().max(1.0) as usize;
    loop {
        let out = wrap_at(text, per);
        if out.len() <= fits || per >= longest {
            return out;
        }
        per += 1;
    }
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

impl Ctx<'_> {
    fn id(&mut self, base: &str) -> String {
        self.next += 1;
        format!("{base}{}", self.next)
    }

    fn node(&mut self, id: &str, ox: f64, oy: f64, out: &mut String, root: bool) {
        let Some(nd) = self.doc.nodes.get(id) else { return };
        if !nd.visible {
            return;
        }
        let (x, y) = (ox + nd.x, oy + nd.y);
        let mut g_attrs = format!(r#" data-id="{}""#, esc(id));
        if nd.opacity < 1.0 {
            let _ = write!(g_attrs, r#" opacity="{}""#, n(nd.opacity));
        }
        if let Some(s) = nd.effects.iter().find(|e| e.kind == "drop-shadow" && e.visible)
            && let Some((c, a)) = color(self.doc, s.color())
        {
            let fid = self.id("shadow");
            let _ = writeln!(self.defs, r#"<filter id="{fid}" x="-50%" y="-50%" width="200%" height="200%"><feDropShadow dx="{}" dy="{}" stdDeviation="{}" flood-color="{c}" flood-opacity="{}"/></filter>"#, n(s.x), n(s.y), n(s.blur / 2.0), n(a));
            let _ = write!(g_attrs, r#" filter="url(#{fid})""#);
        }
        let _ = writeln!(out, "<g{g_attrs}>");
        let radius = nd.radius.as_ref().map(|r| r.corners()).unwrap_or([0.0; 4]);
        let shape = |extra: &str| -> String {
            if radius.iter().all(|r| *r == radius[0]) {
                let r = radius[0].min(nd.w.min(nd.h) / 2.0).max(0.0);
                format!(r#"<rect x="{}" y="{}" width="{}" height="{}"{}{extra}/>"#, n(x), n(y), n(nd.w), n(nd.h), if r > 0.0 { format!(r#" rx="{}""#, n(r)) } else { String::new() })
            } else {
                format!(r#"<path d="{}"{extra}/>"#, rrect(x, y, nd.w, nd.h, radius))
            }
        };
        let stroke = nd.stroke().filter(|s| s.width > 0.0);
        match nd.kind {
            Kind::Vector | Kind::Boolean => {
                let d = super::vector::svg_d(&super::vector::translate(&super::vector::outline(self.doc, id), x, y));
                let _ = writeln!(out, r#"<path d="{d}"{}{}/>"#, paint_attr(self.doc, "fill", nd.fill_color().or(Some("none"))), if nd.winding.as_deref() == Some("evenodd") { r#" fill-rule="evenodd""# } else { "" });
            }
            Kind::Slice => {}
            Kind::Rect | Kind::Frame | Kind::Component | Kind::Instance | Kind::Variants => {
                if nd.fill_color().is_some() || root && nd.kind != Kind::Rect {
                    out.push_str(&shape(&paint_attr(self.doc, "fill", nd.fill_color())));
                    out.push('\n');
                }
            }
            Kind::Ellipse => {
                let _ = writeln!(out, r#"<ellipse cx="{}" cy="{}" rx="{}" ry="{}"{}/>"#, n(x + nd.w / 2.0), n(y + nd.h / 2.0), n(nd.w / 2.0), n(nd.h / 2.0), paint_attr(self.doc, "fill", nd.fill_color()));
            }
            Kind::Line => {
                let s = stroke.cloned().unwrap_or_default();
                let (y1, y2) = if nd.flip { (y + nd.h, y) } else { (y, y + nd.h) };
                let _ = writeln!(out, r#"<line x1="{}" y1="{}" x2="{}" y2="{}"{} stroke-width="{}" stroke-linecap="round"/>"#, n(x), n(y1), n(x + nd.w), n(y2), paint_attr(self.doc, "stroke", s.paint.color.as_deref()), n(s.width.max(1.0)));
            }
            Kind::Text => {
                let f = self.doc.font(nd);
                let lines = wrap(self.doc, nd);
                let (anchor, tx) = match f.align.as_str() {
                    "center" => ("middle", x + nd.w / 2.0),
                    "right" => ("end", x + nd.w),
                    _ => ("start", x),
                };
                let family = if f.family == "system-ui" { "system-ui, -apple-system, Helvetica, Arial, sans-serif".to_string() } else { format!("{}, system-ui, sans-serif", f.family) };
                let _ = write!(
                    out,
                    r#"<text font-family="{}" font-size="{}" font-weight="{}"{}{} text-anchor="{anchor}"{}>"#,
                    esc(&family),
                    n(f.size),
                    n(f.weight),
                    if f.italic { r#" font-style="italic""# } else { "" },
                    if f.letter_spacing != 0.0 { format!(r#" letter-spacing="{}""#, n(f.letter_spacing)) } else { String::new() },
                    paint_attr(self.doc, "fill", nd.fill_color().or(Some("#111111")))
                );
                // The first baseline sits where the canvas puts it: half the leading plus ~0.8 em.
                let base = y + (f.line_height - f.size) / 2.0 + f.size * 0.8;
                for (i, l) in lines.iter().enumerate() {
                    let _ = write!(out, r#"<tspan x="{}" y="{}">{}</tspan>"#, n(tx), n(base + i as f64 * f.line_height), esc(l));
                }
                out.push_str("</text>\n");
            }
            Kind::Image => {
                let ratio = match nd.fit.as_deref() {
                    Some("contain") => "xMidYMid meet",
                    Some("stretch") => "none",
                    _ => "xMidYMid slice",
                };
                match nd.src.as_deref() {
                    Some(src) => {
                        let cid = self.id("clip");
                        let _ = writeln!(self.defs, r#"<clipPath id="{cid}">{}</clipPath>"#, shape(""));
                        let _ = writeln!(out, r#"<image x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="{ratio}" href="{}" clip-path="url(#{cid})"/>"#, n(x), n(y), n(nd.w), n(nd.h), esc(&(self.asset)(src)));
                    }
                    None => {
                        out.push_str(&shape(r##" fill="#E6E6E6""##));
                        out.push('\n');
                    }
                }
            }
            Kind::Group => {}
        }
        if !nd.children.is_empty() {
            let clip = nd.clips() && nd.kind.framelike();
            if clip {
                let cid = self.id("clip");
                let _ = writeln!(self.defs, r#"<clipPath id="{cid}">{}</clipPath>"#, shape(""));
                let _ = writeln!(out, r#"<g clip-path="url(#{cid})">"#);
            }
            let kids = nd.children.clone();
            for c in kids {
                self.node(&c, x, y, out, false);
            }
            if clip {
                out.push_str("</g>\n");
            }
        }
        if let Some(s) = stroke
            && nd.kind != Kind::Line
        {
            // Inside the box, as the canvas draws it.
            let h = s.width / 2.0;
            let r = radius.map(|r| (r - h).max(0.0));
            let p = if nd.kind == Kind::Ellipse {
                format!(r#"<ellipse cx="{}" cy="{}" rx="{}" ry="{}" fill="none""#, n(x + nd.w / 2.0), n(y + nd.h / 2.0), n((nd.w / 2.0 - h).max(0.0)), n((nd.h / 2.0 - h).max(0.0)))
            } else {
                format!(r#"<path d="{}" fill="none""#, rrect(x + h, y + h, (nd.w - s.width).max(0.0), (nd.h - s.width).max(0.0), r))
            };
            let _ = writeln!(out, r#"{p}{} stroke-width="{}"/>"#, paint_attr(self.doc, "stroke", s.paint.color.as_deref()), n(s.width));
        }
        out.push_str("</g>\n");
    }
}
