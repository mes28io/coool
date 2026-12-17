//! Vector geometry (APP_SPEC "Design mode"): a node's outline as bézier paths, boolean operations on outlines
//! (union, subtract, intersect, exclude), bounds and SVG path data. Pure; used by the `boolean` and `flatten` ops and
//! the SVG / code exporters.

use std::collections::{BTreeMap, HashMap};

use super::model::{Doc, Kind, Node, PathPt, SubPath};

/// Deepest group / boolean nesting `try_outline` follows.
const MAX_DEPTH: usize = 32;
/// Most flattened points or edges one boolean will work on; beyond it the operation fails.
pub const MAX_EDGES: usize = 20_000;
/// Most line segments one cubic is flattened to.
const MAX_CURVE_DEPTH: usize = 8;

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

/// Paths turned by `deg` (clockwise on screen) about (cx, cy), handles too.
pub fn rotate(paths: &[SubPath], deg: f64, cx: f64, cy: f64) -> Vec<SubPath> {
    if deg == 0.0 {
        return paths.to_vec();
    }
    let (sn, cs) = deg.to_radians().sin_cos();
    let turn = |[a, b]: [f64; 2]| [a * cs - b * sn, a * sn + b * cs];
    paths
        .iter()
        .map(|s| SubPath {
            points: s
                .points
                .iter()
                .map(|p| {
                    let [x, y] = turn([p.x - cx, p.y - cy]);
                    PathPt { x: x + cx, y: y + cy, hin: p.hin.map(turn), hout: p.hout.map(turn) }
                })
                .collect(),
            closed: s.closed,
        })
        .collect()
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
/// Empty when the outline cannot be built (see `try_outline`); for the renderer and exporters.
pub fn outline(doc: &Doc, id: &str) -> Vec<SubPath> {
    try_outline(doc, id).unwrap_or_default()
}

/// Like `outline`, but fails (nesting deeper than 32, or a boolean past the size caps) instead of dropping geometry.
pub fn try_outline(doc: &Doc, id: &str) -> Result<Vec<SubPath>, String> {
    outline_depth(doc, id, 0)
}

fn outline_depth(doc: &Doc, id: &str, depth: usize) -> Result<Vec<SubPath>, String> {
    let Some(n) = doc.nodes.get(id) else { return Ok(vec![]) };
    if depth > MAX_DEPTH {
        return Err(format!("nesting is deeper than {MAX_DEPTH} levels"));
    }
    if !n.visible {
        return Ok(vec![]);
    }
    let kids = |doc: &Doc| -> Result<Vec<Vec<SubPath>>, String> {
        let mut out = Vec::new();
        for (c, k) in n.children.iter().filter_map(|c| doc.nodes.get(c).map(|k| (c, k))).filter(|(_, k)| k.visible) {
            out.push(translate(&rotate(&outline_depth(doc, c, depth + 1)?, k.rotation, k.w / 2.0, k.h / 2.0), k.x, k.y));
        }
        Ok(out)
    };
    Ok(match n.kind {
        Kind::Rect | Kind::Frame | Kind::Component | Kind::Instance | Kind::Image | Kind::Variants => vec![rect(n.w, n.h, radius(n))],
        Kind::Ellipse => vec![ellipse(n.w, n.h)],
        Kind::Line => {
            let (a, b) = if n.flip { ((0.0, n.h), (n.w, 0.0)) } else { ((0.0, 0.0), (n.w, n.h)) };
            vec![SubPath { points: vec![pt(a.0, a.1), pt(b.0, b.1)], closed: false }]
        }
        Kind::Vector => n.paths.clone(),
        Kind::Group => try_boolean("union", &kids(doc)?)?,
        Kind::Boolean => try_boolean(n.bool_op.as_deref().unwrap_or("union"), &kids(doc)?)?,
        Kind::Text | Kind::Slice => vec![],
    })
}

fn radius(n: &Node) -> [f64; 4] {
    n.radius.as_ref().map(|r| r.corners()).unwrap_or([0.0; 4])
}

type Point = [f64; 2];
type Vertex = [i64; 2];

fn midpoint(a: Point, b: Point) -> Point {
    [a[0] * 0.5 + b[0] * 0.5, a[1] * 0.5 + b[1] * 0.5]
}

fn flatten_cubic([a, b, c, d]: [Point; 4], depth: usize, points: &mut Vec<Point>) {
    // Compare the cubic with the chord parameterized as a cubic. This also
    // detects overshoot, backtracking, and loops with coincident endpoints.
    let deviation = |p: Point, t: f64| {
        (p[0] - (a[0] * (1.0 - t) + d[0] * t)).hypot(p[1] - (a[1] * (1.0 - t) + d[1] * t))
    };
    let chord = (d[0] - a[0]).hypot(d[1] - a[1]);
    // The absolute tolerance caps geometric error. The relative cap keeps
    // small curved shapes accurate enough for area calculations.
    // A zero-length chord (a loop, or all points equal) falls back to the control polygon's size.
    let hull = (b[0] - a[0]).hypot(b[1] - a[1]) + (c[0] - b[0]).hypot(c[1] - b[1]) + (d[0] - c[0]).hypot(d[1] - c[1]);
    let tolerance = 0.25_f64.min(chord.max(hull * 0.25) * 0.01);
    if depth == MAX_CURVE_DEPTH || deviation(b, 1.0 / 3.0).max(deviation(c, 2.0 / 3.0)) <= tolerance {
        points.push(d);
        return;
    }
    let ab = midpoint(a, b);
    let bc = midpoint(b, c);
    let cd = midpoint(c, d);
    let abc = midpoint(ab, bc);
    let bcd = midpoint(bc, cd);
    let center = midpoint(abc, bcd);
    flatten_cubic([a, ab, abc, center], depth + 1, points);
    flatten_cubic([center, bcd, cd, d], depth + 1, points);
}

fn polygon(path: &SubPath) -> Vec<Point> {
    polygon_in(path, &mut usize::MAX).unwrap_or_default()
}

/// The flattened ring; `budget` is the number of points still allowed (errors when it runs out).
fn polygon_in(path: &SubPath, budget: &mut usize) -> Result<Vec<Point>, String> {
    let Some(first) = path.points.first() else {
        return Ok(Vec::new());
    };
    let too_big = || format!("the shapes are too complex to combine (over {MAX_EDGES} edges)");
    let mut points = vec![[first.x, first.y]];
    let segments = if path.closed {
        path.points.len()
    } else {
        path.points.len() - 1
    };
    for i in 0..segments {
        let a = &path.points[i];
        let b = &path.points[(i + 1) % path.points.len()];
        let [ox, oy] = a.hout.unwrap_or_default();
        let [ix, iy] = b.hin.unwrap_or_default();
        let cubic = [
            [a.x, a.y],
            [a.x + ox, a.y + oy],
            [b.x + ix, b.y + iy],
            [b.x, b.y],
        ];
        if !cubic.iter().flatten().all(|v| v.is_finite()) {
            return Ok(Vec::new());
        }
        let before = points.len();
        if a.hout.is_some() || b.hin.is_some() {
            flatten_cubic(cubic, 0, &mut points);
        } else {
            points.push(cubic[3]);
        }
        let added = points.len() - before;
        if added > *budget {
            return Err(too_big());
        }
        *budget -= added;
    }
    if path.closed {
        points.pop();
    }
    Ok(points)
}

fn ring_edges<T: Copy>(points: &[T]) -> impl Iterator<Item = (T, T)> + '_ {
    points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1))
}

fn difference(a: Vertex, b: Vertex) -> Vertex {
    [a[0] - b[0], a[1] - b[1]]
}

fn cross(a: Vertex, b: Vertex) -> i128 {
    i128::from(a[0]) * i128::from(b[1]) - i128::from(a[1]) * i128::from(b[0])
}

#[derive(Clone, Copy)]
struct Edge {
    a: Vertex,
    b: Vertex,
    shape: usize,
}

fn split_pair(first: Edge, second: Edge, a_splits: &mut Vec<Vertex>, b_splits: &mut Vec<Vertex>) {
    let Edge { a, b, .. } = first;
    let Edge { a: c, b: d, .. } = second;
    if a[1].min(b[1]) > c[1].max(d[1]) || c[1].min(d[1]) > a[1].max(b[1]) || a[0].min(b[0]) > c[0].max(d[0]) || c[0].min(d[0]) > a[0].max(b[0]) {
        return;
    }
    let ab = difference(b, a);
    let cd = difference(d, c);
    let ac = difference(c, a);
    let denominator = cross(ab, cd);
    if denominator == 0 {
        if cross(ac, ab) == 0 {
            a_splits.extend([c, d].into_iter().filter(|p| a <= *p && *p <= b));
            b_splits.extend([a, b].into_iter().filter(|p| c <= *p && *p <= d));
        }
        return;
    }
    let t = cross(ac, cd);
    let u = cross(ac, ab);
    let range = denominator.min(0)..=denominator.max(0);
    if range.contains(&t) && range.contains(&u) {
        let point = if t == 0 {
            a
        } else if t == denominator {
            b
        } else if u == 0 {
            c
        } else if u == denominator {
            d
        } else {
            std::array::from_fn(|i| {
                let numerator = i128::from(a[i]) * denominator + i128::from(ab[i]) * t;
                let quotient = numerator / denominator;
                let remainder = numerator % denominator;
                let round = if 2 * remainder.abs() >= denominator.abs() {
                    numerator.signum() * denominator.signum()
                } else {
                    0
                };
                (quotient + round) as i64
            })
        };
        a_splits.push(point);
        b_splits.push(point);
    }
}

type Arrangement = BTreeMap<(Vertex, Vertex), Vec<(usize, i32)>>;

fn arrangement(mut edges: Vec<(Edge, i32)>) -> Arrangement {
    // Sweep the x extents to generate candidate intersections, then partition
    // each edge at crossings and at both ends of any coincident interval.
    edges.sort_unstable_by_key(|(edge, _)| edge.a);
    let mut splits: Vec<_> = edges.iter().map(|(edge, _)| vec![edge.a, edge.b]).collect();
    // Candidate pairs come from a uniform grid over the edges' boxes; a pair is handled in the first cell
    // both boxes share, so each is tried once (and always in index order).
    if edges.len() > 1 {
        let n = edges.len();
        let g = ((n as f64).sqrt().ceil() as usize).clamp(1, 256);
        let (mut lo, mut hi) = ([i64::MAX; 2], [i64::MIN; 2]);
        for (e, _) in &edges {
            for v in [e.a, e.b] {
                for k in 0..2 {
                    lo[k] = lo[k].min(v[k]);
                    hi[k] = hi[k].max(v[k]);
                }
            }
        }
        let scale = |k: usize| g as f64 / ((hi[k] - lo[k]) as f64 + 1.0);
        let (sx, sy) = (scale(0), scale(1));
        let cell = |v: i64, k: usize, s: f64| (((v - lo[k]) as f64 * s) as usize).min(g - 1);
        let boxes: Vec<[usize; 4]> = edges
            .iter()
            .map(|(e, _)| [cell(e.a[0].min(e.b[0]), 0, sx), cell(e.a[1].min(e.b[1]), 1, sy), cell(e.a[0].max(e.b[0]), 0, sx), cell(e.a[1].max(e.b[1]), 1, sy)])
            .collect();
        let mut cells: Vec<Vec<u32>> = vec![Vec::new(); g * g];
        for (i, b) in boxes.iter().enumerate() {
            for y in b[1]..=b[3] {
                for x in b[0]..=b[2] {
                    cells[y * g + x].push(i as u32);
                }
            }
        }
        for (c, list) in cells.iter().enumerate() {
            let (cx, cy) = (c % g, c / g);
            for (k, &i) in list.iter().enumerate() {
                for &j in &list[k + 1..] {
                    let (i, j) = (i as usize, j as usize);
                    if cx != boxes[i][0].max(boxes[j][0]) || cy != boxes[i][1].max(boxes[j][1]) {
                        continue;
                    }
                    let (before, after) = splits.split_at_mut(j);
                    split_pair(edges[i].0, edges[j].0, &mut before[i], &mut after[0]);
                }
            }
        }
    }
    let mut atoms = Arrangement::new();
    for (i, &(edge, direction)) in edges.iter().enumerate() {
        let points = &mut splits[i];
        // Order by the dominant axis so nearly vertical segments remain
        // monotone even when intersection coordinates round to the same x.
        let [dx, dy] = difference(edge.b, edge.a);
        if dy.abs() > dx {
            points.sort_unstable_by_key(|&[x, y]| (y * dy.signum(), x));
        } else {
            points.sort_unstable();
        }
        points.dedup();
        for pair in points.windows(2) {
            let (mut a, mut b) = (pair[0], pair[1]);
            let mut delta = direction;
            if a > b {
                std::mem::swap(&mut a, &mut b);
                delta = -delta;
            }
            let changes = atoms.entry((a, b)).or_default();
            if let Some((_, winding)) = changes.iter_mut().find(|(shape, _)| *shape == edge.shape) {
                *winding += delta;
            } else {
                changes.push((edge.shape, delta));
            }
        }
    }
    atoms.retain(|_, changes| {
        changes.retain(|&(_, delta)| delta != 0);
        !changes.is_empty()
    });
    atoms
}

fn filled(op: &str, winding: &[i32]) -> bool {
    match op {
        "subtract" => winding[0] != 0 && winding[1..].iter().all(|&w| w == 0),
        "intersect" => winding.iter().all(|&w| w != 0),
        "exclude" => winding.iter().fold(false, |inside, &w| inside ^ (w != 0)),
        _ => winding.iter().any(|&w| w != 0),
    }
}

fn boundary(op: &str, shape_count: usize, atoms: &Arrangement) -> Vec<(Vertex, Vertex)> {
    let mut winding = vec![0; shape_count];
    let mut result = Vec::new();
    // Atoms bucketed into horizontal bands by their y extent, so each ray only meets the atoms in its own band.
    let (mut lo, mut hi) = (i64::MAX, i64::MIN);
    for &(a, b) in atoms.keys() {
        lo = lo.min(a[1].min(b[1]));
        hi = hi.max(a[1].max(b[1]));
    }
    let bands = (atoms.len() / 4).clamp(1, 1024);
    let scale = bands as f64 / ((hi.saturating_sub(lo)) as f64 + 1.0);
    let band = |y: i64| (((y - lo) as f64 * scale) as usize).min(bands - 1);
    let mut by_band: Vec<Vec<(&(Vertex, Vertex), &Vec<(usize, i32)>)>> = vec![Vec::new(); bands];
    for entry in atoms {
        let &(c, d) = entry.0;
        if c[1] != d[1] {
            for b in band(c[1].min(d[1]))..=band(c[1].max(d[1])) {
                by_band[b].push(entry);
            }
        }
    }
    for (&(a, b), changes) in atoms {
        winding.fill(0);
        let middle = [a[0] + b[0], a[1] + b[1]];
        let [dx, dy] = difference(b, a);
        let normal = [-dy, dx];
        // Evaluate the horizontal ray at midpoint + infinitesimal * normal.
        // Doubled midpoint coordinates avoid rounding at vertices and edges.
        for &(&(c, d), crossings) in &by_band[band(middle[1].div_euclid(2))] {
            if 2 * c[1].min(d[1]) > middle[1] || 2 * c[1].max(d[1]) < middle[1] {
                continue;
            }
            let above = |y| (middle[1] - 2 * y, normal[1]) >= (0, 0);
            let direction = i32::from(above(c[1])) - i32::from(above(d[1]));
            if direction == 0 || middle[0] > 2 * c[0].max(d[0]) {
                continue;
            }
            let segment = difference(d, c);
            let offset = difference(middle, [2 * c[0], 2 * c[1]]);
            let side = (cross(segment, offset), cross(segment, normal));
            if (direction > 0 && side > (0, 0)) || (direction < 0 && side < (0, 0)) {
                for &(shape, delta) in crossings {
                    winding[shape] += direction * delta;
                }
            }
        }
        let left = filled(op, &winding);
        for &(shape, delta) in changes {
            winding[shape] -= delta;
        }
        let right = filled(op, &winding);
        if left != right {
            result.push(if left { (a, b) } else { (b, a) });
        }
    }
    result
}

fn rings(edges: &[(Vertex, Vertex)], grid: f64) -> Vec<SubPath> {
    let mut outgoing: HashMap<Vertex, Vec<usize>> = HashMap::new();
    for (i, &(a, _)) in edges.iter().enumerate() {
        outgoing.entry(a).or_default().push(i);
    }
    let angle = |a, b| {
        let [x, y] = difference(b, a);
        (y as f64).atan2(x as f64)
    };
    // At a touching vertex, follow the first boundary clockwise from
    // the reverse incoming edge, keeping the same filled face on the left.
    let next: Vec<_> = edges
        .iter()
        .map(|&(a, b)| {
            outgoing.get(&b).and_then(|choices| {
                if choices.len() == 1 {
                    return choices.first().copied();
                }
                let reverse = angle(b, a);
                let turn =
                    |i: usize| (reverse - angle(b, edges[i].1)).rem_euclid(std::f64::consts::TAU);
                choices
                    .iter()
                    .copied()
                    .min_by(|&i, &j| turn(i).total_cmp(&turn(j)))
            })
        })
        .collect();
    let mut seen = vec![false; edges.len()];
    let mut paths = Vec::new();
    for start in 0..edges.len() {
        let mut points = Vec::new();
        let mut current = Some(start);
        while let Some(i) = current {
            if std::mem::replace(&mut seen[i], true) {
                break;
            }
            points.push(edges[i].0);
            current = next[i];
        }
        if current != Some(start) || points.len() < 3 {
            continue;
        }
        let count = points.len();
        let points: Vec<_> = (0..count)
            .filter_map(|i| {
                let a = difference(points[i], points[(i + count - 1) % count]);
                let b = difference(points[(i + 1) % count], points[i]);
                let dot = i128::from(a[0]) * i128::from(b[0]) + i128::from(a[1]) * i128::from(b[1]);
                let rounding = i128::from(a[0].abs() + a[1].abs() + b[0].abs() + b[1].abs());
                let [x, y] = points[i];
                (dot <= 0 || cross(a, b).abs() > rounding)
                    .then(|| pt(x as f64 * grid, y as f64 * grid))
            })
            .collect();
        if points.len() >= 3 {
            paths.push(SubPath {
                points,
                closed: true,
            });
        }
    }
    paths
}

/// Clips shapes under the nonzero rule, implicitly closing open subpaths.
/// Cubics are flattened to within 0.25 units and output edges remain straight.
/// In y-down coordinates outer rings run clockwise and holes counterclockwise.
/// Empty when the operation fails (see `try_boolean`).
pub fn boolean(op: &str, shapes: &[Vec<SubPath>]) -> Vec<SubPath> {
    try_boolean(op, shapes).unwrap_or_default()
}

/// Like `boolean`, but fails with a message when the shapes flatten to more than `MAX_EDGES` edges.
pub fn try_boolean(op: &str, shapes: &[Vec<SubPath>]) -> Result<Vec<SubPath>, String> {
    let mut budget = MAX_EDGES;
    let mut polygons = Vec::new();
    for (shape, paths) in shapes.iter().enumerate() {
        for path in paths {
            let points = polygon_in(path, &mut budget)?;
            // Every point costs an edge, plus the first point and closing edge.
            budget = budget.checked_sub(1).ok_or_else(|| format!("the shapes are too complex to combine (over {MAX_EDGES} edges)"))?;
            if points.len() >= 2 {
                polygons.push((shape, points));
            }
        }
    }
    let magnitude = polygons
        .iter()
        .flat_map(|(_, points)| points.iter().flatten())
        .fold(0.0_f64, |max, value| max.max(value.abs()));
    // A power-of-two grid preserves representable coordinates at this
    // precision and leaves room for exact integer orientation predicates.
    let grid = 2.0_f64.powi((magnitude.log2().ceil() as i32).saturating_sub(40).max(-30));
    let mut edges = Vec::new();
    for (shape, points) in polygons {
        let vertices: Vec<_> = points
            .into_iter()
            .map(|p| p.map(|value| (value / grid).round() as i64))
            .collect();
        for (a, b) in ring_edges(&vertices) {
            if a < b {
                edges.push((Edge { a, b, shape }, 1));
            } else if b < a {
                edges.push((Edge { a: b, b: a, shape }, -1));
            }
        }
    }
    Ok(rings(&boundary(op, shapes.len(), &arrangement(edges)), grid))
}

/// Absolute signed-sum area of the flattened rings, including implicit closure.
pub fn area(paths: &[SubPath]) -> f64 {
    let mut twice_area = 0.0;
    for path in paths {
        let points = polygon(path);
        if let Some(&[x, y]) = points.first() {
            for ([ax, ay], [bx, by]) in ring_edges(&points) {
                twice_area += (ax - x) * (by - y) - (ay - y) * (bx - x);
            }
        }
    }
    twice_area.abs() * 0.5
}

/// Tests a point against the flattened paths using the nonzero winding rule.
pub fn contains(paths: &[SubPath], x: f64, y: f64) -> bool {
    let mut winding = 0;
    for path in paths {
        for ([ax, ay], [bx, by]) in ring_edges(&polygon(path)) {
            let side = (bx - ax) * (y - ay) - (by - ay) * (x - ax);
            if ay <= y && y < by && side > 0.0 {
                winding += 1;
            } else if by <= y && y < ay && side < 0.0 {
                winding -= 1;
            }
        }
    }
    winding != 0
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
    (x0 <= x1).then_some((x0, y0, x1 - x0, y1 - y0))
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;
    use std::time::{Duration, Instant};

    fn square(x: f64, y: f64, size: f64) -> Vec<SubPath> {
        translate(&[rect(size, size, [0.0; 4])], x, y)
    }

    fn overlap() -> [Vec<SubPath>; 2] {
        [square(0.0, 0.0, 2.0), square(1.0, 1.0, 2.0)]
    }

    #[test]
    fn overlapping_union() {
        assert_eq!(area(&boolean("union", &overlap())), 7.0);
    }

    #[test]
    fn subtraction_with_hole() {
        let result = boolean("subtract", &[square(0.0, 0.0, 4.0), square(1.0, 1.0, 2.0)]);
        assert_eq!(result.len(), 2);
        assert_eq!(area(&result), 12.0);
        assert!(contains(&result, 0.5, 0.5));
        assert!(!contains(&result, 1.5, 1.5));
    }

    #[test]
    fn disjoint_intersection() {
        assert!(boolean("intersect", &[square(0.0, 0.0, 1.0), square(2.0, 0.0, 1.0)]).is_empty());
        assert!(boolean("intersect", &[square(0.0, 0.0, 1.0), Vec::new()]).is_empty());
    }

    #[test]
    fn overlapping_intersection() {
        assert_eq!(area(&boolean("intersect", &overlap())), 1.0);
    }

    #[test]
    fn exclude() {
        assert_eq!(area(&boolean("exclude", &overlap())), 6.0);
        let [a, b] = overlap();
        assert_eq!(area(&boolean("exclude", &[a.clone(), b, a])), 4.0);
    }

    #[test]
    fn identical_squares() {
        let a = square(0.0, 0.0, 2.0);
        let result = boolean("union", &[a.clone(), a.clone()]);
        assert_eq!(result.len(), 1);
        assert_eq!(area(&result), 4.0);
        assert!(boolean("exclude", &[a.clone(), a]).is_empty());
    }

    #[test]
    fn shared_edge() {
        let result = boolean("union", &[square(0.0, 0.0, 2.0), square(2.0, 0.0, 2.0)]);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].points.len(), 4);
        assert_eq!(area(&result), 8.0);
    }

    #[test]
    fn partial_shared_edge_and_vertex_touch() {
        let a = square(0.0, 0.0, 2.0);
        let result = boolean("union", &[a.clone(), square(2.0, 1.0, 2.0)]);
        assert_eq!(result.len(), 1);
        assert_eq!(area(&result), 8.0);
        let result = boolean("union", &[a, square(2.0, 2.0, 2.0)]);
        assert_eq!(result.len(), 2);
        assert_eq!(area(&result), 8.0);
    }

    #[test]
    fn circle_union() {
        let circle = vec![ellipse(100.0, 100.0)];
        let other = translate(&circle, 50.0, 0.0);
        let expected = 2500.0 * (4.0 * PI / 3.0 + 3.0_f64.sqrt() / 2.0);
        let actual = area(&boolean("union", &[circle, other]));
        assert!(
            (actual / expected - 1.0).abs() < 0.005,
            "{actual} vs {expected}"
        );
    }

    #[test]
    fn rounded_rectangle_area() {
        let rounded = rect(40.0, 30.0, [10.0; 4]);
        let expected = 1200.0 - (4.0 - PI) * 100.0;
        let actual = area(&[rounded]);
        assert!(
            (actual / expected - 1.0).abs() < 0.005,
            "{actual} vs {expected}"
        );
    }

    #[test]
    fn rounded_subtraction() {
        let rounded = translate(&[rect(20.0, 20.0, [5.0; 4])], 5.0, 5.0);
        let result = boolean("subtract", &[square(0.0, 0.0, 30.0), rounded]);
        let expected = 500.0 + (4.0 - PI) * 25.0;
        assert_eq!(result.len(), 2);
        assert!((area(&result) / expected - 1.0).abs() < 0.005);
    }

    #[test]
    fn random_rectangle_union() {
        let mut seed = 42_u32;
        let mut random = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f64::from(seed >> 16) / 65536.0
        };
        let shapes: Vec<_> = (0..200)
            .map(|_| {
                let path = rect(2.0 + 10.0 * random(), 2.0 + 10.0 * random(), [0.0; 4]);
                translate(&[path], random() * 80.0, random() * 80.0)
            })
            .collect();
        let start = Instant::now();
        let result = boolean("union", &shapes);
        let elapsed = start.elapsed();
        use std::io::Write;
        writeln!(std::io::stderr().lock(), "200-rectangle union: {elapsed:?}").unwrap();
        assert!(elapsed < Duration::from_millis(200), "{elapsed:?}");
        assert!(area(&result).is_finite() && area(&result) > 0.0);
        assert!(result.iter().all(|ring| ring.closed
            && ring.points.iter().all(|p| {
                p.x.is_finite() && p.y.is_finite() && p.hin.is_none() && p.hout.is_none()
            })));
    }

    #[test]
    fn result_bounds() {
        assert_eq!(
            bounds(&boolean("union", &overlap())),
            Some((0.0, 0.0, 3.0, 3.0))
        );
    }

    #[test]
    fn nonzero_contains_and_open_closure() {
        let mut open = square(0.0, 0.0, 4.0).pop().unwrap();
        open.closed = false;
        let mut inner = square(1.0, 1.0, 2.0).pop().unwrap();
        assert!(contains(&[open.clone(), inner.clone()], 2.0, 2.0));
        inner.points.reverse();
        let shape = vec![open, inner];
        assert!(!contains(&shape, 2.0, 2.0));
        assert!(contains(&shape, 0.5, 0.5));
        assert!(!contains(&shape, 5.0, 0.5));
        assert_eq!(area(&boolean("union", &[shape])), 12.0);
    }

    #[test]
    fn self_intersection() {
        let shape = SubPath {
            points: vec![pt(0.0, 0.0), pt(4.0, 4.0), pt(0.0, 4.0), pt(4.0, 0.0)],
            closed: true,
        };
        let result = boolean("union", &[vec![shape]]);
        assert_eq!(result.len(), 2);
        assert_eq!(area(&result), 8.0);
    }

    #[test]
    fn degenerate_cubics_flatten_to_few_points() {
        let start = Instant::now();
        let same = SubPath { points: vec![PathPt { x: 5.0, y: 5.0, hin: Some([0.0; 2]), hout: Some([0.0; 2]) }, pt(5.0, 5.0)], closed: true };
        assert!(polygon(&same).len() <= 3);
        // Zero chord with handles: a loop.
        let a = PathPt { x: 0.0, y: 0.0, hin: None, hout: Some([100.0, 100.0]) };
        let b = PathPt { x: 0.0, y: 0.0, hin: Some([-100.0, 100.0]), hout: None };
        let looped = SubPath { points: vec![a, b], closed: false };
        let n = polygon(&looped).len();
        assert!(n <= 257, "{n}");
        assert!(start.elapsed() < Duration::from_millis(100));
        assert!(try_boolean("union", &[vec![looped]]).is_ok());
    }

    #[test]
    fn over_the_cap_errors() {
        let big = SubPath { points: (0..MAX_EDGES + 5).map(|i| pt(i as f64, (i * i % 97) as f64)).collect(), closed: true };
        assert!(try_boolean("union", &[vec![big]]).is_err());
        let many: Vec<_> = (0..MAX_EDGES / 2).map(|i| square(i as f64 * 3.0, 0.0, 1.0)).collect();
        assert!(try_boolean("union", &many).is_err());
    }

    #[test]
    fn nested_depth_errors_in_try_outline() {
        let mut doc = Doc::default();
        let mut parent = String::new();
        for i in 0..40 {
            let id = format!("g{i}");
            let mut n = Node::new(Kind::Group, &parent);
            n.w = 10.0;
            n.h = 10.0;
            if !parent.is_empty() {
                doc.nodes.get_mut(&parent).unwrap().children.push(id.clone());
            }
            doc.nodes.insert(id.clone(), n);
            parent = id;
        }
        let mut leaf = Node::new(Kind::Rect, &parent);
        leaf.w = 4.0;
        leaf.h = 4.0;
        doc.nodes.insert("leaf".into(), leaf);
        doc.nodes.get_mut(&parent).unwrap().children.push("leaf".into());
        assert!(try_outline(&doc, "g0").is_err());
        assert!(outline(&doc, "g0").is_empty());
        assert!(try_outline(&doc, "g30").is_ok());
        assert_eq!(try_outline(&doc, "g30").unwrap().len(), 1);
    }

    #[test]
    fn few_hundred_edge_union_is_fast() {
        let circles: Vec<_> = (0..12).map(|i| translate(&[ellipse(60.0, 60.0)], i as f64 * 20.0, (i % 3) as f64 * 15.0)).collect();
        let start = Instant::now();
        let result = try_boolean("union", &circles).unwrap();
        let elapsed = start.elapsed();
        let edges: usize = circles.iter().map(|c| polygon(&c[0]).len()).sum();
        use std::io::Write;
        writeln!(std::io::stderr().lock(), "{edges}-edge circle union: {elapsed:?}").unwrap();
        assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");
        assert!(area(&result) > 0.0);
        let lattice: Vec<_> = (0..400).map(|i| square((i % 20) as f64 * 5.0, (i / 20) as f64 * 5.0, 7.0)).collect();
        let start = Instant::now();
        let r = try_boolean("union", &lattice).unwrap();
        writeln!(std::io::stderr().lock(), "1600-edge lattice union: {:?}", start.elapsed()).unwrap();
        assert!(start.elapsed() < Duration::from_secs(1));
        assert_eq!(area(&r), 102.0 * 102.0 - 0.0 - (area(&r) - 102.0 * 102.0));
    }
}
