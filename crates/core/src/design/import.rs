//! A web page captured by the Browser panel (`design_import_html`) as editable nodes: the page script reports the
//! visible boxes in paint order (backgrounds, borders, radii, text runs with their font, images); this turns them into
//! one `create` op for a frame holding rects, texts and image placeholders. Best effort: positions are absolute, web
//! fonts fall back to the system font, pictures become placeholders named with their source (nothing is downloaded).

use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug, Deserialize, Default)]
pub struct Capture {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub width: f64,
    #[serde(default)]
    pub height: f64,
    #[serde(default)]
    pub boxes: Vec<CBox>,
}

#[derive(Debug, Deserialize, Default)]
pub struct CBox {
    /// box, text, image
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default)]
    pub w: f64,
    #[serde(default)]
    pub h: f64,
    #[serde(default)]
    pub bg: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub border: Option<CBorder>,
    #[serde(default)]
    pub radius: Option<f64>,
    #[serde(default)]
    pub opacity: Option<f64>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub font: Option<CFont>,
    #[serde(default)]
    pub src: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub shadow: Option<bool>,
}

#[derive(Debug, Deserialize, Default)]
pub struct CBorder {
    #[serde(default)]
    pub width: f64,
    #[serde(default)]
    pub color: String,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CFont {
    #[serde(default)]
    pub family: String,
    #[serde(default)]
    pub size: f64,
    #[serde(default)]
    pub weight: f64,
    #[serde(default)]
    pub line_height: f64,
    #[serde(default)]
    pub align: String,
    #[serde(default)]
    pub italic: bool,
}

/// Most boxes one import makes.
pub const MAX_BOXES: usize = 1500;

/// `rgb(…)` / `rgba(…)` / `#…` → `#RRGGBB[AA]`; transparent → None.
pub fn css_color(c: &str) -> Option<String> {
    let c = c.trim();
    if c.starts_with('#') {
        return super::model::valid_paint(c).then(|| c.to_uppercase());
    }
    let inner = c.strip_prefix("rgba(").or_else(|| c.strip_prefix("rgb("))?.strip_suffix(')')?;
    let parts: Vec<f64> = inner.split([',', ' ', '/']).filter(|s| !s.is_empty()).filter_map(|s| s.trim().trim_end_matches('%').parse().ok()).collect();
    if parts.len() < 3 {
        return None;
    }
    let a = parts.get(3).copied().unwrap_or(1.0);
    if a <= 0.01 {
        return None;
    }
    let b = |v: f64| v.round().clamp(0.0, 255.0) as u8;
    let mut hex = format!("#{:02X}{:02X}{:02X}", b(parts[0]), b(parts[1]), b(parts[2]));
    if a < 0.995 {
        hex.push_str(&format!("{:02X}", (a * 255.0).round() as u8));
    }
    Some(hex)
}

/// The first family of a CSS font stack that is likely on any Mac; web fonts become the system font.
fn family(f: &str) -> String {
    let first = f.split(',').next().unwrap_or("").trim().trim_matches(['"', '\'']).to_string();
    let common = ["Helvetica", "Helvetica Neue", "Arial", "Georgia", "Times New Roman", "Menlo", "Courier New", "SF Pro", "SF Mono", "Avenir", "Futura", "Verdana"];
    if common.iter().any(|c| c.eq_ignore_ascii_case(&first)) { first } else if first.to_lowercase().contains("mono") { "Menlo".into() } else { "system-ui".into() }
}

/// The `create` op for the captured page; `id`: the frame's id; `x`: where it goes on the page.
pub fn to_op(c: &Capture, id: &str, x: f64, y: f64) -> Value {
    let w = if c.width > 0.0 { c.width } else { 1280.0 };
    let h = if c.height > 0.0 { c.height.min(20_000.0) } else { 800.0 };
    let mut kids = Vec::new();
    for b in c.boxes.iter().take(MAX_BOXES) {
        if b.w < 1.0 || b.h < 1.0 || b.x >= w || b.y >= h || !(b.x.is_finite() && b.y.is_finite()) {
            continue;
        }
        let mut n = json!({ "x": b.x.round(), "y": b.y.round(), "w": b.w.round().max(1.0), "h": b.h.round().max(1.0) });
        if let Some(o) = b.opacity.filter(|o| *o < 1.0 && *o >= 0.0) {
            n["opacity"] = json!((o * 100.0).round() / 100.0);
        }
        match b.kind.as_str() {
            "text" => {
                let t = b.text.clone().unwrap_or_default();
                if t.trim().is_empty() {
                    continue;
                }
                n["type"] = json!("text");
                n["name"] = json!(t.chars().take(40).collect::<String>());
                n["text"] = json!(t);
                n["textSize"] = json!("fixed");
                if let Some(c) = b.color.as_deref().and_then(css_color) {
                    n["fill"] = json!(c);
                }
                if let Some(f) = &b.font {
                    let mut fo = json!({ "family": family(&f.family) });
                    if f.size > 0.0 {
                        fo["size"] = json!(f.size.round());
                    }
                    if f.weight > 0.0 {
                        fo["weight"] = json!(f.weight);
                    }
                    if f.line_height > 0.0 {
                        fo["lineHeight"] = json!(f.line_height.round());
                    }
                    if matches!(f.align.as_str(), "center" | "right") {
                        fo["align"] = json!(f.align);
                    }
                    if f.italic {
                        fo["italic"] = json!(true);
                    }
                    n["font"] = fo;
                }
            }
            "image" => {
                n["type"] = json!("rect");
                n["fill"] = json!("#E6E8EC");
                let src = b.src.clone().unwrap_or_default();
                let short: String = src.rsplit('/').next().unwrap_or(&src).chars().take(60).collect();
                n["name"] = json!(format!("Image · {}", if short.is_empty() { "picture" } else { &short }));
                if let Some(r) = b.radius.filter(|r| *r > 0.0) {
                    n["radius"] = json!(r.round());
                }
            }
            _ => {
                let fill = b.bg.as_deref().and_then(css_color);
                let border = b.border.as_ref().filter(|x| x.width > 0.0).and_then(|x| css_color(&x.color).map(|c| (c, x.width)));
                if fill.is_none() && border.is_none() && b.shadow != Some(true) {
                    continue;
                }
                n["type"] = json!("rect");
                n["name"] = json!(b.name.clone().unwrap_or_else(|| "Box".into()));
                if let Some(f) = fill {
                    n["fill"] = json!(f);
                } else {
                    n["fill"] = Value::Null;
                }
                if let Some((c, w)) = border {
                    n["stroke"] = json!({ "color": c, "width": w.round().max(1.0) });
                }
                if let Some(r) = b.radius.filter(|r| *r > 0.0) {
                    n["radius"] = json!(r.round());
                }
                if b.shadow == Some(true) {
                    n["shadow"] = json!({ "x": 0, "y": 2, "blur": 8, "color": "#0000001F" });
                }
            }
        }
        if n.get("fill").is_some_and(|f| f.is_null()) {
            n.as_object_mut().unwrap().remove("fill");
            // A border-only box: no fill (create would give a rect its grey default).
            n["fill"] = json!("#00000000");
        }
        kids.push(n);
    }
    let title = if c.title.trim().is_empty() { c.url.clone() } else { c.title.trim().to_string() };
    json!({
        "op": "create", "type": "frame", "id": id, "name": format!("Imported · {}", title.chars().take(60).collect::<String>()),
        "x": x, "y": y, "w": w, "h": h, "fill": "#FFFFFF", "children": kids
    })
}
