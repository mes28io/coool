//! What a `design_apply` batch would draw while the agent still writes it (APP_SPEC "Design mode"): the canvas shows
//! these boxes until the real step lands. Only computed: the document it starts from stays as it is.

use super::model::{Doc, Kind, Node, valid_id};
use super::ops;
use serde::Serialize;
use serde_json::{Value, json};

/// The most boxes one preview has (the first in paint order).
pub const MAX_BOXES: usize = 400;
/// The most ops of a batch looked at (as many as [`ops::apply`] takes).
const MAX_OPS: usize = 5000;

/// A node the batch makes or changes, where it is on its page.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PreviewBox {
    pub id: String,
    pub parent: String,
    #[serde(rename = "type")]
    pub kind: Kind,
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// The roundest corner's: a sketch has one.
    pub radius: f64,
    pub text: Option<String>,
    /// Not in the document yet.
    pub new: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Preview {
    /// The page the boxes are on.
    pub page: String,
    /// In paint order, a parent before its children.
    pub boxes: Vec<PreviewBox>,
    /// How many of the ops it has.
    pub applied: usize,
}

/// The boxes `ops`, a batch perhaps still being written, would make or change in `doc`. `page`: where top-level
/// creations go when an op names no parent. Ops from the first that doesn't apply on are left out; none is fine.
pub fn preview(doc: &Doc, ops: &[Value], page: Option<&str>) -> Preview {
    let mut ops = ops[..ops.len().min(MAX_OPS)].to_vec();
    for (i, op) in ops.iter_mut().enumerate() {
        if matches!(op["op"].as_str(), Some("create" | "instance" | "group" | "boolean" | "variants")) {
            name(op, &format!("unnamed--{i}"));
        }
    }
    let (after, applied) = ops::draft(doc, &ops, page);
    // The page in view first: a batch rarely draws on two, and the canvas shows one.
    let mut pages: Vec<&str> = after.pages.iter().map(|p| p.id.as_str()).collect();
    pages.sort_by_key(|p| Some(*p) != page);
    let found = pages.iter().map(|p| (*p, boxes(doc, &after, p))).find(|(_, b)| !b.is_empty());
    let (page, boxes) = found.unwrap_or((pages[0], Vec::new()));
    Preview { page: page.to_string(), boxes, applied }
}

/// Gives a new node without an id (and its children) one from its place in the batch, so it has the same one each time
/// the growing batch is previewed, whatever else changes in the document.
fn name(spec: &mut Value, id: &str) {
    let Some(o) = spec.as_object_mut() else { return };
    // (Nested deeper than an id can say: the op makes one.)
    if o.get("id").is_none_or(|v| !v.is_string()) && valid_id(id) {
        o.insert("id".into(), json!(id));
    }
    for (i, k) in o.get_mut("children").and_then(|c| c.as_array_mut()).into_iter().flatten().enumerate() {
        name(k, &format!("{id}-{i}"));
    }
}

/// The nodes on `page` of `after` that `before` hasn't or has otherwise, without hidden ones.
fn boxes(before: &Doc, after: &Doc, page: &str) -> Vec<PreviewBox> {
    let mut out = Vec::new();
    // (node, its parent's place on the page), the next to paint last.
    let mut stack: Vec<(&String, f64, f64)> = after.children_of(page).iter().rev().map(|c| (c, 0.0, 0.0)).collect();
    while let Some((id, px, py)) = stack.pop() {
        let Some(n) = after.nodes.get(id).filter(|n| n.visible) else { continue };
        let (x, y) = (px + n.x, py + n.y);
        stack.extend(n.children.iter().rev().map(|c| (c, x, y)));
        let old = before.nodes.get(id);
        // (A parent that only got or lost a child looks the same itself.)
        if old.is_some_and(|o| o == n || Node { children: n.children.clone(), ..o.clone() } == *n) {
            continue;
        }
        out.push(PreviewBox { id: id.clone(), parent: n.parent.clone(), kind: n.kind, name: n.name.clone(), x, y, w: n.w, h: n.h, radius: n.radius.as_ref().map_or(0.0, |r| r.corners().into_iter().fold(0.0, f64::max)), text: n.text.clone(), new: old.is_none() });
        if out.len() == MAX_BOXES {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::apply;

    fn doc() -> Doc {
        apply(&Doc::default(), &[json!({"op": "create", "type": "frame", "id": "home", "name": "Home", "x": 100, "y": 50, "w": 400, "h": 800, "layout": {"dir": "column", "gap": 10, "padding": 20}, "children": [
            {"type": "rect", "id": "bar", "w": 300, "h": 40},
            {"type": "frame", "id": "btn", "w": 120, "h": 44, "radius": 12, "children": [{"type": "text", "id": "lbl", "text": "Go", "x": 10, "y": 10}]}
        ]}), json!({"op": "component", "id": "btn"})], None).unwrap().doc
    }
    fn ids(p: &Preview) -> Vec<&str> {
        p.boxes.iter().map(|b| b.id.as_str()).collect()
    }

    #[test]
    fn a_batch_shows_as_absolute_boxes_in_paint_order() {
        let d = doc();
        let p = preview(&d, &[
            json!({"op": "create", "type": "frame", "id": "card", "parent": "home", "name": "Card", "w": 200, "h": 100, "radius": [8, 8, 0, 0], "children": [{"type": "text", "id": "t", "text": "Hello", "x": 5, "y": 6}]}),
            json!({"op": "update", "id": "bar", "fill": "#FF0000"}),
            json!({"op": "instance", "component": "btn", "id": "b1", "parent": "home"}),
        ], None);
        assert_eq!((p.applied, p.page.as_str()), (3, "page-1"));
        assert_eq!(ids(&p), ["bar", "card", "t", "b1", "b1.lbl"], "only what the ops made or changed: {p:?}");
        let b = |id: &str| p.boxes.iter().find(|b| b.id == id).unwrap();
        // The auto-layout puts the card under the bar and the button: 50 + 20 + 40 + 10 + 44 + 10.
        assert_eq!((b("card").x, b("card").y, b("card").w, b("card").new), (120.0, 174.0, 200.0, true));
        assert_eq!((b("t").x, b("t").y, b("t").text.as_deref(), b("t").parent.as_str()), (125.0, 180.0, Some("Hello"), "card"));
        assert!(!b("bar").new);
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(v["boxes"][1]["type"], "frame");
        assert_eq!((&v["boxes"][1]["radius"], &v["boxes"][0]["radius"], &v["boxes"][0]["text"]), (&json!(8.0), &json!(0.0), &Value::Null));
        assert_eq!(d, doc(), "the document is only read");
    }

    #[test]
    fn a_batch_cut_short_keeps_what_is_whole() {
        let d = doc();
        let full = [
            json!({"op": "create", "type": "frame", "id": "a", "children": [{"type": "rect", "id": "a1"}, {"type": "group", "id": "a2", "children": [{"type": "rect", "id": "a3"}]}]}),
            json!({"op": "create", "type": "text", "id": "b", "text": "Hi", "fill": "#112233"}),
        ];
        assert_eq!(ids(&preview(&d, &full, None)), ["a", "a1", "a2", "a3", "b"]);
        // The last op's name or type cut short; an op that isn't one.
        for bad in [json!({"op": "cre"}), json!({"op": "create"}), json!({"op": "create", "type": "fra"}), json!({}), json!("x"), Value::Null, json!({"op": "update", "id": "nop"})] {
            let p = preview(&d, &[full[0].clone(), full[1].clone(), bad.clone()], None);
            assert_eq!((p.applied, p.boxes.len()), (2, 5), "{bad}");
        }
        // Deep inside the last op: its whole layers stay, the unfinished one goes (and a group left empty by it).
        let p = preview(&d, &[json!({"op": "create", "type": "frame", "id": "a", "children": [{"type": "rect", "id": "a1"}, {"type": "group", "id": "a2", "children": [{"type": "re"}]}]})], None);
        assert_eq!((p.applied, ids(&p)), (1, vec!["a", "a1"]));
        // A field cut short: the layer stays, without it.
        for f in [json!({"fill": "#11"}), json!({"font": {"weight": "bo"}}), json!({"preset": "ipho"}), json!({"w": "4"}), json!({"nam": null})] {
            let mut t = json!({"op": "create", "type": "text", "id": "b", "text": "Hi"});
            let mut u = json!({"op": "update", "id": "bar", "x": 5, "h": 77});
            for (k, v) in f.as_object().unwrap() {
                t[k] = v.clone();
                u[k] = v.clone();
            }
            let p = preview(&d, &[t, u], None);
            assert_eq!(p.applied, 2, "{f}");
            assert!(p.boxes.iter().any(|b| b.id == "b" && b.text.as_deref() == Some("Hi")) && p.boxes.iter().any(|b| b.id == "bar" && b.h == 77.0), "{f}: {p:?}");
        }
        // An op in the middle that doesn't apply ends it there; a link to a frame still to come doesn't.
        let p = preview(&d, &[full[1].clone(), json!({"op": "delete", "id": "ghost"}), full[0].clone()], None);
        assert_eq!((p.applied, ids(&p)), (1, vec!["b"]));
        assert_eq!(preview(&d, &[json!({"op": "update", "id": "home", "links": [{"trigger": "click", "to": "later"}]})], None).applied, 1);
        // Nothing yet, or nothing that applies: empty, not an error.
        for none in [vec![], vec![json!({"op": "create"})]] {
            assert_eq!(preview(&d, &none, None), Preview { page: "page-1".into(), boxes: vec![], applied: 0 });
        }
        // The real apply stays strict.
        assert!(apply(&d, &[json!({"op": "create", "type": "text", "fill": "#11"})], None).is_err());
        assert!(apply(&d, &[json!({"op": "create", "type": "frame", "children": [{"type": "re"}]})], None).is_err());
    }

    #[test]
    fn a_broken_result_is_searched_for_the_longest_batch_that_works() {
        // Every op applies, but the document with r13 doesn't pass its checks.
        let mut ops: Vec<Value> = (0..20).map(|i| json!({"op": "create", "type": "rect", "id": format!("r{i}")})).collect();
        ops[13] = json!({"op": "create", "type": "rect", "id": "r13", "fills": [{"type": "linear", "stops": [{"at": 0, "color": "#000000"}, {"at": 1e300, "color": "#FFFFFF"}]}]});
        let p = preview(&Doc::default(), &ops, None);
        assert_eq!((p.applied, p.boxes.len()), (13, 13));
    }

    #[test]
    fn a_node_without_an_id_keeps_its_name_as_the_batch_grows() {
        let d = doc();
        let whole = json!([
            {"op": "create", "type": "frame", "name": "Hero", "children": [{"type": "text", "text": "One"}, {"type": "frame", "name": "Row", "children": [{"type": "rect", "name": "L"}, {"type": "rect", "name": "R", "id": "right"}, {"type": "rect", "name": "Z"}]}]},
            {"op": "instance", "component": "btn", "name": "Button"},
            {"op": "group", "ids": ["bar"], "name": "G"},
            {"op": "create", "type": "rect", "name": "Last"}
        ]);
        let whole = whole.as_array().unwrap().clone();
        let mut seen: std::collections::BTreeMap<String, String> = Default::default();
        let mut other = d.clone();
        let mut last = Preview { page: String::new(), boxes: vec![], applied: 0 };
        for n in 1..=whole.len() {
            // Someone else draws in the same file meanwhile.
            other = apply(&other, &[json!({"op": "create", "type": "rect", "name": "theirs"})], None).unwrap().doc;
            for kids in 0..=2 {
                let mut ops = whole[..n].to_vec();
                if n == 1 {
                    ops[0]["children"].as_array_mut().unwrap().truncate(kids);
                }
                last = preview(&other, &ops, None);
                for b in last.boxes.iter().filter(|b| b.new) {
                    assert_eq!(seen.entry(b.id.clone()).or_insert_with(|| b.name.clone()), &b.name, "one id, one node");
                }
            }
        }
        assert_eq!(last.applied, 4);
        assert_eq!(seen.len(), last.boxes.iter().filter(|b| b.new).count(), "no node changed its id: {seen:?}");
        assert!(seen.contains_key("right") && seen.contains_key("unnamed--0-1-2") && seen.contains_key("unnamed--1.lbl"), "{seen:?}");
    }

    #[test]
    fn at_most_400_boxes_and_the_page_they_are_on() {
        let many = json!({"op": "create", "type": "frame", "id": "f", "children": (0..600).map(|_| json!({"type": "rect"})).collect::<Vec<_>>()});
        let p = preview(&Doc::default(), &[many], None);
        assert_eq!((p.boxes.len(), p.boxes[0].id.as_str(), p.applied), (MAX_BOXES, "f", 1));
        let d = apply(&Doc::default(), &[json!({"op": "page", "id": "p2", "name": "Two"})], None).unwrap().doc;
        let rect = json!({"op": "create", "type": "rect", "id": "r"});
        assert_eq!(preview(&d, &[rect.clone()], Some("p2")).page, "p2");
        assert_eq!(preview(&d, &[rect.clone()], Some("gone")).page, "page-1");
        // On another page than the one in view: that page is named, so the canvas knows not to draw it here.
        let mut there = rect.clone();
        there["parent"] = json!("p2");
        assert_eq!((preview(&d, &[there.clone()], None).page, preview(&d, &[rect, there], Some("p2")).page), ("p2".into(), "p2".into()));
        // A hidden layer isn't drawn.
        assert!(preview(&d, &[json!({"op": "create", "type": "frame", "visible": false, "children": [{"type": "rect"}]})], None).boxes.is_empty());
    }

    /// The canvas asks up to 5 times a second: a long batch on a big document stays far below that.
    #[test]
    fn a_big_document_previews_quickly() {
        let screens: Vec<Value> = (0..60).map(|i| json!({"op": "create", "type": "frame", "id": format!("s{i}"), "x": i * 500, "layout": {"dir": "column", "gap": 8}, "children": (0..40).map(|k| json!({"type": "text", "text": format!("Row {k}")})).collect::<Vec<_>>()})).collect();
        let d = apply(&Doc::default(), &screens, None).unwrap().doc;
        let mut ops: Vec<Value> = (0..40).map(|i| json!({"op": "create", "type": "rect", "parent": format!("s{i}")})).collect();
        ops.push(json!({"op": "crea"}));
        let t = std::time::Instant::now();
        assert_eq!(preview(&d, &ops, None).applied, 40);
        assert!(t.elapsed() < std::time::Duration::from_millis(150), "{:?}", t.elapsed());
    }
}
