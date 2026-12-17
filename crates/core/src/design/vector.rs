//! Vector geometry (APP_SPEC "Design mode"): a node's outline as bézier paths, boolean operations on outlines
//! (union, subtract, intersect, exclude), bounds and SVG path data. Pure; used by the `boolean` and `flatten` ops and
//! the SVG / code exporters.

use std::collections::{BTreeMap, HashMap};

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
pub fn outline(doc: &Doc, id: &str) -> Vec<SubPath> {
    outline_depth(doc, id, 0)
}

fn outline_depth(doc: &Doc, id: &str, depth: usize) -> Vec<SubPath> {
    let Some(n) = doc.nodes.get(id) else { return vec![] };
    if depth > 32 || !n.visible {
        return vec![];
    }
    let kids = |doc: &Doc| -> Vec<Vec<SubPath>> {
        n.children.iter().filter_map(|c| doc.nodes.get(c).map(|k| (c, k))).filter(|(_, k)| k.visible).map(|(c, k)| translate(&rotate(&outline_depth(doc, c, depth + 1), k.rotation, k.w / 2.0, k.h / 2.0), k.x, k.y)).collect()
    };
    match n.kind {
        Kind::Rect | Kind::Frame | Kind::Component | Kind::Instance | Kind::Image | Kind::Variants => vec![rect(n.w, n.h, radius(n))],
        Kind::Ellipse => vec![ellipse(n.w, n.h)],
        Kind::Line => {
            let (a, b) = if n.flip { ((0.0, n.h), (n.w, 0.0)) } else { ((0.0, 0.0), (n.w, n.h)) };
            vec![SubPath { points: vec![pt(a.0, a.1), pt(b.0, b.1)], closed: false }]
        }
        Kind::Vector => n.paths.clone(),
        Kind::Group => boolean("union", &kids(doc)),
        Kind::Boolean => boolean(n.bool_op.as_deref().unwrap_or("union"), &kids(doc)),
        Kind::Text | Kind::Slice => vec![],
    }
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
    let tolerance = 0.25_f64.min(chord * 0.01);
    if depth == 16 || deviation(b, 1.0 / 3.0).max(deviation(c, 2.0 / 3.0)) <= tolerance {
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
    let Some(first) = path.points.first() else {
        return Vec::new();
    };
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
            return Vec::new();
        }
        if a.hout.is_some() || b.hin.is_some() {
            flatten_cubic(cubic, 0, &mut points);
        } else {
            points.push(cubic[3]);
        }
    }
    if path.closed {
        points.pop();
    }
    points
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
    if a[1].min(b[1]) > c[1].max(d[1]) || c[1].min(d[1]) > a[1].max(b[1]) {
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
    let mut atoms = Arrangement::new();
    for (i, &(edge, direction)) in edges.iter().enumerate() {
        let (before, after) = splits.split_at_mut(i + 1);
        let points = &mut before[i];
        for (&(other, _), other_points) in edges[i + 1..].iter().zip(after) {
            if other.a[0] > edge.b[0] {
                break;
            }
            split_pair(edge, other, points, other_points);
        }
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
    let mut by_y: Vec<_> = atoms.iter().collect();
    by_y.sort_unstable_by_key(|&(&(a, b), _)| a[1].min(b[1]));
    for (&(a, b), changes) in atoms {
        winding.fill(0);
        let middle = [a[0] + b[0], a[1] + b[1]];
        let [dx, dy] = difference(b, a);
        let normal = [-dy, dx];
        // Evaluate the horizontal ray at midpoint + infinitesimal * normal.
        // Doubled midpoint coordinates avoid rounding at vertices and edges.
        for &(&(c, d), crossings) in &by_y {
            if 2 * c[1].min(d[1]) > middle[1] {
                break;
            }
            if 2 * c[1].max(d[1]) < middle[1] || c[1] == d[1] {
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
pub fn boolean(op: &str, shapes: &[Vec<SubPath>]) -> Vec<SubPath> {
    let polygons: Vec<_> = shapes
        .iter()
        .enumerate()
        .flat_map(|(shape, paths)| paths.iter().map(move |path| (shape, polygon(path))))
        .filter(|(_, points)| points.len() >= 2)
        .collect();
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
    rings(&boundary(op, shapes.len(), &arrangement(edges)), grid)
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
}
