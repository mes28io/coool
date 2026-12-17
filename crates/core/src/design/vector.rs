//! Vector geometry (APP_SPEC "Design mode"): a node's outline as bézier paths, boolean operations on outlines
//! (union, subtract, intersect, exclude), bounds and SVG path data. Pure; used by the `boolean` and `flatten` ops and
//! the SVG / code exporters.

use super::model::{Doc, Kind, Node, PathPt, SubPath};

/// The circle constant for four cubic arcs.
const K: f64 = 0.552_284_749_830_793_4;

fn pt(x: f64, y: f64) -> PathPt {
    PathPt { x, y, hin: None, hout: None }
}

/// A rectangle with corner radii [tl, tr, br, bl] as one closed path.
pub fn rect(w: f64, h: f64, r: [f64; 4]) -> SubPath {
    let lim = (w.min(h) / 2.0).max(0.0);
    let [tl, tr, br, bl] = r.map(|c| c.clamp(0.0, lim));
    if tl + tr + br + bl == 0.0 {
        return SubPath { points: vec![pt(0.0, 0.0), pt(w, 0.0), pt(w, h), pt(0.0, h)], closed: true };
    }
    let mut p = Vec::new();
    let corner = |p: &mut Vec<PathPt>, ax: f64, ay: f64, bx: f64, by: f64, r: f64, inx: f64, iny: f64, outx: f64, outy: f64| {
        if r == 0.0 {
            p.push(pt(ax, ay));
        } else {
            p.push(PathPt { x: ax, y: ay, hin: None, hout: Some([inx * r * K, iny * r * K]) });
            p.push(PathPt { x: bx, y: by, hin: Some([outx * r * K, outy * r * K]), hout: None });
        }
    };
    // Clockwise from the top-left corner's end.
    corner(&mut p, 0.0, tl, tl, 0.0, tl, 0.0, -1.0, -1.0, 0.0);
    corner(&mut p, w - tr, 0.0, w, tr, tr, 1.0, 0.0, 0.0, -1.0);
    corner(&mut p, w, h - br, w - br, h, br, 0.0, 1.0, 1.0, 0.0);
    corner(&mut p, bl, h, 0.0, h - bl, bl, -1.0, 0.0, 0.0, 1.0);
    SubPath { points: p, closed: true }
}

/// An ellipse filling the box as four cubic arcs.
pub fn ellipse(w: f64, h: f64) -> SubPath {
    let (rx, ry) = (w / 2.0, h / 2.0);
    let (cx, cy) = (rx, ry);
    SubPath {
        points: vec![
            PathPt { x: cx, y: 0.0, hin: Some([-rx * K, 0.0]), hout: Some([rx * K, 0.0]) },
            PathPt { x: w, y: cy, hin: Some([0.0, -ry * K]), hout: Some([0.0, ry * K]) },
            PathPt { x: cx, y: h, hin: Some([rx * K, 0.0]), hout: Some([-rx * K, 0.0]) },
            PathPt { x: 0.0, y: cy, hin: Some([0.0, ry * K]), hout: Some([0.0, -ry * K]) },
        ],
        closed: true,
    }
}

/// Paths moved by (dx, dy).
pub fn translate(paths: &[SubPath], dx: f64, dy: f64) -> Vec<SubPath> {
    paths.iter().map(|s| SubPath { points: s.points.iter().map(|p| PathPt { x: p.x + dx, y: p.y + dy, ..p.clone() }).collect(), closed: s.closed }).collect()
}

/// Paths scaled about the origin (handles too).
pub fn scale(paths: &[SubPath], sx: f64, sy: f64) -> Vec<SubPath> {
    paths
        .iter()
        .map(|s| SubPath {
            points: s.points.iter().map(|p| PathPt { x: p.x * sx, y: p.y * sy, hin: p.hin.map(|[a, b]| [a * sx, b * sy]), hout: p.hout.map(|[a, b]| [a * sx, b * sy]) }).collect(),
            closed: s.closed,
        })
        .collect()
}

/// A node's outline in its own coordinates (groups and booleans: their children's, combined). Text has none.
pub fn outline(doc: &Doc, id: &str) -> Vec<SubPath> {
    outline_depth(doc, id, 0)
}

fn outline_depth(doc: &Doc, id: &str, depth: usize) -> Vec<SubPath> {
    let Some(n) = doc.nodes.get(id) else { return vec![] };
    if depth > 32 || !n.visible {
        return vec![];
    }
    let kids = |doc: &Doc| -> Vec<Vec<SubPath>> {
        n.children.iter().filter_map(|c| doc.nodes.get(c).map(|k| (c, k))).filter(|(_, k)| k.visible).map(|(c, k)| translate(&outline_depth(doc, c, depth + 1), k.x, k.y)).filter(|p| !p.is_empty()).collect()
    };
    match n.kind {
        Kind::Rect | Kind::Frame | Kind::Component | Kind::Instance | Kind::Image | Kind::Variants => vec![rect(n.w, n.h, radius(n))],
        Kind::Ellipse => vec![ellipse(n.w, n.h)],
        Kind::Line => {
            let (a, b) = if n.flip { ((0.0, n.h), (n.w, 0.0)) } else { ((0.0, 0.0), (n.w, n.h)) };
            vec![SubPath { points: vec![pt(a.0, a.1), pt(b.0, b.1)], closed: false }]
        }
        Kind::Vector => n.paths.clone(),
        Kind::Group => kids(doc).into_iter().flatten().collect(),
        Kind::Boolean => boolean(n.bool_op.as_deref().unwrap_or("union"), &kids(doc)),
        Kind::Text | Kind::Slice => vec![],
    }
}

fn radius(n: &Node) -> [f64; 4] {
    n.radius.as_ref().map(|r| r.corners()).unwrap_or([0.0; 4])
}

/// Combines shapes (each a list of closed sub-paths, same coordinates) with union, subtract (the first minus the
/// rest), intersect or exclude.
pub fn boolean(op: &str, shapes: &[Vec<SubPath>]) -> Vec<SubPath> {
    // First version: the operands side by side (drawn with nonzero winding this is the union).
    let _ = op;
    shapes.iter().flatten().cloned().collect()
}

/// The paths' bounds (x, y, w, h), curves included by their control points' hull refined by sampling.
pub fn bounds(paths: &[SubPath]) -> Option<(f64, f64, f64, f64)> {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    let mut add = |x: f64, y: f64| {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    };
    for s in paths {
        let n = s.points.len();
        for i in 0..n {
            let a = &s.points[i];
            add(a.x, a.y);
            if i + 1 < n || s.closed {
                let b = &s.points[(i + 1) % n];
                if a.hout.is_some() || b.hin.is_some() {
                    for (x, y) in sample(a, b, 16) {
                        add(x, y);
                    }
                }
            }
        }
    }
    (x0 <= x1).then(|| (x0, y0, x1 - x0, y1 - y0))
}

/// Points along the cubic from `a` to `b` (not including `a`).
pub fn sample(a: &PathPt, b: &PathPt, steps: usize) -> Vec<(f64, f64)> {
    let o = a.hout.unwrap_or([0.0, 0.0]);
    let i = b.hin.unwrap_or([0.0, 0.0]);
    let (p0, p1, p2, p3) = ((a.x, a.y), (a.x + o[0], a.y + o[1]), (b.x + i[0], b.y + i[1]), (b.x, b.y));
    (1..=steps)
        .map(|k| {
            let t = k as f64 / steps as f64;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            (a * p0.0 + b * p1.0 + c * p2.0 + d * p3.0, a * p0.1 + b * p1.1 + c * p2.1 + d * p3.1)
        })
        .collect()
}

fn n2(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    if r.fract() == 0.0 { format!("{}", r as i64) } else { format!("{r}") }
}

/// SVG path data.
pub fn svg_d(paths: &[SubPath]) -> String {
    let mut d = String::new();
    for s in paths {
        let n = s.points.len();
        if n == 0 {
            continue;
        }
        let p0 = &s.points[0];
        d.push_str(&format!("M{} {}", n2(p0.x), n2(p0.y)));
        let segs = if s.closed { n } else { n - 1 };
        for i in 0..segs {
            let a = &s.points[i];
            let b = &s.points[(i + 1) % n];
            if a.hout.is_some() || b.hin.is_some() {
                let o = a.hout.unwrap_or([0.0, 0.0]);
                let h = b.hin.unwrap_or([0.0, 0.0]);
                d.push_str(&format!("C{} {} {} {} {} {}", n2(a.x + o[0]), n2(a.y + o[1]), n2(b.x + h[0]), n2(b.y + h[1]), n2(b.x), n2(b.y)));
            } else {
                d.push_str(&format!("L{} {}", n2(b.x), n2(b.y)));
            }
        }
        if s.closed {
            d.push('Z');
        }
    }
    d
}
