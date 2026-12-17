use super::model::*;
use super::ops::*;
use super::*;
use serde_json::json;
use std::collections::BTreeMap;

fn run(doc: &Doc, ops: serde_json::Value) -> Applied {
    apply(doc, ops.as_array().unwrap(), None).unwrap_or_else(|e| panic!("{e}"))
}

/// A phone frame with a column auto-layout, a title and a button component with two instances.
fn sample() -> Doc {
    let d = Doc::default();
    run(
        &d,
        json!([
            { "op": "style", "kind": "color", "id": "primary", "name": "Primary", "value": "#2F6BFF" },
            { "op": "style", "kind": "text", "id": "title", "name": "Title", "font": { "size": 28, "weight": 700 } },
            { "op": "create", "type": "frame", "id": "home", "name": "Home", "preset": "iphone", "layout": { "dir": "column", "gap": 16, "padding": 24 }, "children": [
                { "type": "text", "id": "hello", "text": "Hello", "textStyle": "title" },
                { "type": "frame", "id": "btn", "name": "Button", "w": 120, "h": 44, "fill": "@primary", "radius": 12,
                  "layout": { "dir": "row", "padding": [12, 16], "align": "center", "justify": "center" }, "sizing": { "w": "hug", "h": "hug" },
                  "children": [{ "type": "text", "id": "label", "name": "Label", "text": "Sign in", "fill": "#FFFFFF" }] }
            ] },
            { "op": "component", "id": "btn" },
            { "op": "instance", "component": "btn", "id": "b1", "parent": "home" },
            { "op": "instance", "component": "btn", "id": "b2", "parent": "home", "overrides": { "label": { "text": "Create account" } } }
        ]),
    )
    .doc
}

#[test]
fn the_file_reads_back_the_same_and_diffs_stay_small() {
    let d = sample();
    let text = d.to_text();
    let back = Doc::parse(&text).unwrap();
    assert_eq!(back, d);
    assert_eq!(back.to_text(), text, "stable output");
    // Whole numbers have no ".0"; a node opens up one field per line; small objects stay on one line.
    assert!(!text.contains(".0,") && !text.contains(".0\n"), "{text}");
    assert!(text.contains("\"padding\": [24, 24, 24, 24]"), "{text}");
    assert!(text.contains("\"w\": 402,\n"), "{text}");
    // A move changes exactly two lines of the file.
    let moved = run(&d, json!([{ "op": "move", "id": "home", "dx": 10, "dy": 5 }])).doc.to_text();
    let changed = text.lines().zip(moved.lines()).filter(|(a, b)| a != b).count();
    assert_eq!((changed, text.lines().count()), (2, moved.lines().count()), "{moved}");
}

#[test]
fn broken_files_are_refused_with_a_reason() {
    assert!(Doc::parse("{}").unwrap_err().contains("not a design file"));
    assert!(Doc::parse(r#"{"format":"other","version":1,"pages":[{"id":"p","name":"P"}]}"#).unwrap_err().contains("format"));
    assert!(Doc::parse(r#"{"format":"coool-design","version":9,"pages":[{"id":"p","name":"P"}]}"#).unwrap_err().contains("newer"));
    let orphan = r#"{"format":"coool-design","version":1,"pages":[{"id":"p","name":"P"}],"nodes":{"a":{"type":"rect","parent":"nope"}}}"#;
    assert!(Doc::parse(orphan).unwrap_err().contains("missing parent"));
}

#[test]
fn auto_layout_places_and_hugs() {
    let d = sample();
    let n = |id: &str| d.nodes[id].clone();
    // Column: padding 24, gap 16, children stacked.
    assert_eq!((n("hello").x, n("hello").y), (24.0, 24.0));
    assert_eq!(n("btn").y, 24.0 + n("hello").h + 16.0);
    assert_eq!(n("b1").y, n("btn").y + n("btn").h + 16.0);
    // The button hugs its label: padding 12/16 around it, label centred.
    let l = n("label");
    assert_eq!(n("btn").w, l.w + 32.0);
    assert_eq!(n("btn").h, l.h + 24.0);
    assert_eq!((l.x, l.y), (16.0, 12.0));
    // The text style's size reached the title.
    assert_eq!(d.font(&n("hello")).size, 28.0);
    // Stretch makes children fill the cross axis; fill sizing takes the rest of the main axis.
    let d2 = run(&d, json!([{ "op": "update", "id": "home", "layout": { "align": "stretch" } }, { "op": "update", "id": "b1", "sizing": { "h": "fill" } }])).doc;
    assert_eq!(d2.nodes["btn"].w, 402.0 - 48.0);
    let used: f64 = ["hello", "btn", "b2"].iter().map(|k| d2.nodes[*k].h).sum::<f64>() + 3.0 * 16.0 + 48.0;
    assert!((d2.nodes["b1"].h - (874.0 - used)).abs() < 0.01, "{}", d2.nodes["b1"].h);
    // justify between and center.
    let d3 = run(&d, json!([{ "op": "update", "id": "home", "layout": { "justify": "end" } }])).doc;
    let last = &d3.nodes["b2"];
    assert!((last.y + last.h - (874.0 - 24.0)).abs() < 0.01);
}

#[test]
fn instances_follow_their_component_and_keep_overrides() {
    let d = sample();
    assert_eq!(d.nodes["b1.label"].text.as_deref(), Some("Sign in"));
    assert_eq!(d.nodes["b2.label"].text.as_deref(), Some("Create account"));
    assert_eq!(d.nodes["b2.label"].overrides, ["text"]);
    assert_eq!(d.nodes["b1.label"].master.as_deref(), Some("label"));
    // The wider label made b2 wider (it hugs).
    assert!(d.nodes["b2"].w > d.nodes["b1"].w);
    // A change to the component reaches both; the override stays.
    let d2 = run(&d, json!([{ "op": "update", "id": "label", "fill": "#FFEE00", "text": "Log in" }, { "op": "update", "id": "btn", "radius": 22 }])).doc;
    assert_eq!(d2.nodes["b1.label"].text.as_deref(), Some("Log in"));
    assert_eq!(d2.nodes["b2.label"].text.as_deref(), Some("Create account"));
    assert_eq!(d2.nodes["b2.label"].fill.as_deref(), Some("#FFEE00"));
    assert!(matches!(d2.nodes["b1"].radius, Some(Radius::All(r)) if r == 22.0));
    // A child added to the component appears in instances; removed, it goes.
    let d3 = run(&d2, json!([{ "op": "create", "type": "ellipse", "id": "dot", "parent": "btn", "w": 8, "h": 8 }])).doc;
    assert!(d3.nodes.contains_key("b1.dot") && d3.nodes.contains_key("b2.dot"));
    let d4 = run(&d3, json!([{ "op": "delete", "id": "dot" }])).doc;
    assert!(!d4.nodes.contains_key("b1.dot"));
    // Reset drops overrides; detach makes a plain frame that no longer follows.
    let d5 = run(&d4, json!([{ "op": "reset", "id": "b2" }])).doc;
    assert_eq!(d5.nodes["b2.label"].text.as_deref(), Some("Log in"));
    let d6 = run(&d5, json!([{ "op": "detach", "id": "b1" }, { "op": "update", "id": "label", "text": "Go" }])).doc;
    assert_eq!(d6.nodes["b1"].kind, Kind::Frame);
    assert_eq!(d6.nodes["b1.label"].text.as_deref(), Some("Log in"));
    assert_eq!(d6.nodes["b1.label"].master, None);
    assert_eq!(d6.nodes["b2.label"].text.as_deref(), Some("Go"));
    // Instance children can't be deleted or given children; an instance can't go into its own component.
    assert!(apply(&d, &[json!({ "op": "delete", "id": "b1.label" })], None).unwrap_err().contains("visible: false"));
    assert!(apply(&d, &[json!({ "op": "create", "type": "rect", "parent": "b1" })], None).unwrap_err().contains("instance"));
    assert!(apply(&d, &[json!({ "op": "instance", "component": "btn", "parent": "btn" })], None).unwrap_err().contains("itself"));
    // Deleting the component turns its instances into frames.
    let d7 = run(&d, json!([{ "op": "delete", "id": "btn" }])).doc;
    assert_eq!(d7.nodes["b1"].kind, Kind::Frame);
    d7.check().unwrap();
}

#[test]
fn nested_instances_sync_through_levels() {
    let d = sample();
    let d = run(
        &d,
        json!([
            { "op": "create", "type": "frame", "id": "card", "w": 300, "h": 200, "layout": { "dir": "column", "gap": 8, "padding": 12 }, "children": [{ "type": "text", "id": "ct", "text": "Card" }] },
            { "op": "instance", "component": "btn", "id": "cb", "parent": "card" },
            { "op": "component", "id": "card" },
            { "op": "instance", "component": "card", "id": "c1", "x": 600 }
        ]),
    )
    .doc;
    assert_eq!(d.nodes["c1.cb"].kind, Kind::Instance);
    assert_eq!(d.nodes["c1.cb.label"].text.as_deref(), Some("Sign in"));
    let d2 = run(&d, json!([{ "op": "update", "id": "label", "text": "Buy" }])).doc;
    assert_eq!(d2.nodes["c1.cb.label"].text.as_deref(), Some("Buy"), "the change went through two levels");
    // Detaching the outer one keeps the inner as a live instance of the button.
    let d3 = run(&d2, json!([{ "op": "detach", "id": "c1" }, { "op": "update", "id": "label", "text": "Pay" }])).doc;
    assert_eq!(d3.nodes["c1.cb"].kind, Kind::Instance);
    assert_eq!(d3.nodes["c1.cb"].master, None);
    assert_eq!(d3.nodes["c1.cb.label"].text.as_deref(), Some("Pay"));
    d3.check().unwrap();
}

#[test]
fn a_batch_is_atomic_and_one_undo_step() {
    let d = sample();
    let err = apply(&d, &[json!({ "op": "create", "type": "rect", "id": "r1" }), json!({ "op": "update", "id": "nope", "fill": "#000" })], None).unwrap_err();
    assert!(err.starts_with("op 2 (update) failed: no node [nope]") && err.ends_with("Nothing was changed."), "{err}");
    let a = run(&d, json!([{ "op": "create", "type": "rect", "id": "r1", "x": 500 }, { "op": "update", "id": "hello", "text": "Hi there" }, { "op": "delete", "id": "b1" }]));
    assert_eq!(a.created, ["r1"]);
    assert!(a.deleted.contains(&"b1".to_string()) && a.deleted.contains(&"b1.label".to_string()));
    assert!(a.updated().contains(&"hello".to_string()));
    assert!(a.writes.contains(&("hello".into(), "text".into())));
    // Undo restores exactly, redo comes back exactly.
    let mut u = a.doc.clone();
    a.before.apply(&mut u);
    assert_eq!(u, d);
    a.after.apply(&mut u);
    assert_eq!(u, a.doc);
}

#[test]
fn every_op_kind() {
    let d = sample();
    // move / reparent keep the place on the canvas
    let a = run(&d, json!([{ "op": "create", "type": "rect", "id": "r", "x": 500, "y": 40 }, { "op": "create", "type": "frame", "id": "f", "x": 450, "y": 0, "w": 300, "h": 300 }, { "op": "reparent", "id": "r", "parent": "f" }]));
    assert_eq!((a.doc.nodes["r"].x, a.doc.nodes["r"].y), (50.0, 40.0));
    assert_eq!(a.doc.abs("r"), (500.0, 40.0));
    assert!(apply(&a.doc, &[json!({ "op": "reparent", "id": "f", "parent": "r" })], None).unwrap_err().contains("can't hold children"));
    assert!(apply(&a.doc, &[json!({ "op": "reparent", "id": "f", "parent": "f" })], None).is_err());
    // group / ungroup
    let g = run(&a.doc, json!([{ "op": "create", "type": "ellipse", "id": "e", "parent": "f", "x": 200, "y": 200, "w": 20, "h": 20 }, { "op": "group", "ids": ["r", "e"], "id": "g" }]));
    let gn = &g.doc.nodes["g"];
    assert_eq!((gn.x, gn.y, gn.w, gn.h), (50.0, 40.0, 170.0, 180.0));
    assert_eq!(g.doc.abs("e"), (650.0, 200.0));
    let u = run(&g.doc, json!([{ "op": "ungroup", "id": "g" }]));
    assert_eq!(u.doc.abs("e"), (650.0, 200.0));
    assert!(!u.doc.nodes.contains_key("g"));
    // moving a group's last child out removes the group
    let m = run(&g.doc, json!([{ "op": "reparent", "ids": ["r", "e"], "parent": "page-1" }]));
    assert!(!m.doc.nodes.contains_key("g"));
    // constraints: a right-pinned child follows a resized frame; stretch grows
    let c = run(&a.doc, json!([{ "op": "create", "type": "rect", "id": "pin", "parent": "f", "x": 260, "y": 10, "w": 30, "h": 30, "constraints": { "h": "right", "v": "top" } },
        { "op": "create", "type": "rect", "id": "bar", "parent": "f", "x": 10, "y": 250, "w": 280, "h": 40, "constraints": { "h": "stretch", "v": "bottom" } },
        { "op": "update", "id": "f", "w": 400, "h": 350 }]));
    assert_eq!(c.doc.nodes["pin"].x, 360.0);
    assert_eq!((c.doc.nodes["bar"].w, c.doc.nodes["bar"].y), (380.0, 300.0));
    // styles: change reaches users, delete bakes the value in
    let s = run(&d, json!([{ "op": "style", "id": "primary", "value": "#FF0000" }]));
    assert_eq!(s.doc.paint("@primary").as_deref(), Some("#FF0000"));
    let s2 = run(&s.doc, json!([{ "op": "style", "kind": "color", "id": "primary", "delete": true }, { "op": "style", "kind": "text", "id": "title", "delete": true }]));
    assert_eq!(s2.doc.nodes["btn"].fill.as_deref(), Some("#FF0000"));
    assert_eq!(s2.doc.nodes["hello"].font.as_ref().unwrap().size, Some(28.0));
    // pages
    let p = run(&d, json!([{ "op": "page", "id": "p2", "name": "Settings" }, { "op": "create", "type": "rect", "parent": "p2" }]));
    assert_eq!(p.doc.pages[1].children.len(), 1);
    let p2 = run(&p.doc, json!([{ "op": "page", "id": "p2", "delete": true }]));
    assert_eq!(p2.doc.pages.len(), 1);
    assert!(apply(&p2.doc, &[json!({ "op": "page", "id": "page-1", "delete": true })], None).is_err());
    // generated ids are readable
    let r = run(&d, json!([{ "op": "create", "type": "rect" }]));
    assert!(r.created[0].starts_with("rect-"), "{:?}", r.created);
    // bad values say what is allowed
    for (op, want) in [
        (json!({ "op": "update", "id": "hello", "fill": "red" }), "#RRGGBB"),
        (json!({ "op": "update", "id": "home", "layout": { "align": "middle" } }), "layout.align is one of"),
        (json!({ "op": "update", "id": "hello", "parent": "x" }), "reparent"),
        (json!({ "op": "update", "id": "hello", "colour": "#fff" }), "unknown field"),
        (json!({ "op": "create", "type": "star" }), "unknown type"),
        (json!({ "op": "create", "type": "rect", "id": "home" }), "taken"),
        (json!({ "op": "update", "id": "hello", "src": "../../etc/passwd" }), "inside the project"),
        (json!({ "op": "create", "type": "frame", "preset": "fridge" }), "unknown preset"),
    ] {
        let e = apply(&d, &[op.clone()], None).unwrap_err();
        assert!(e.contains(want), "{op}: {e}");
    }
}

#[test]
fn text_boxes_are_estimated_then_measured() {
    let d = sample();
    let h = &d.nodes["hello"];
    assert!(h.w > 50.0 && h.w < 120.0 && h.h == 35.0, "{} {}", h.w, h.h);
    // The panel's measurement wins; it is no undo step and only text changes.
    let mut sizes = BTreeMap::new();
    sizes.insert("hello".to_string(), (71.5, 34.0));
    sizes.insert("home".to_string(), (1.0, 1.0));
    let m = measure(&d, &sizes).unwrap();
    assert_eq!((m.doc.nodes["hello"].w, m.doc.nodes["hello"].h), (71.5, 34.0));
    assert_eq!(m.doc.nodes["home"].w, 402.0);
    assert!(measure(&m.doc, &sizes).is_none(), "nothing new: nothing to do");
    // A text given a width wraps.
    let w = run(&d, json!([{ "op": "create", "type": "text", "id": "long", "text": "one two three four five six seven eight nine ten", "w": 100, "x": 600 }]));
    assert_eq!(w.doc.nodes["long"].text_size(), "auto-height");
    assert!(w.doc.nodes["long"].h > 60.0);
}

#[test]
fn the_compact_read_names_ids_and_what_matters() {
    let d = sample();
    let t = read::document(&d, "design/app.coool-design.json", 7, None, None);
    assert!(t.starts_with("design/app.coool-design.json · v7 · 1 page · "), "{t}");
    assert!(t.contains("colour styles: @primary \"Primary\" #2F6BFF"), "{t}");
    assert!(t.contains("components: [btn] \"Button\" (2 instances)"), "{t}");
    assert!(t.contains("[home] frame \"Home\" 0,0 402x874 preset=iphone fill=#FFFFFF layout=column gap=16 pad=24"), "{t}");
    assert!(t.contains("  [hello] text \"Hello\" 24,24 "), "{t}");
    assert!(t.contains("[b1] instance of [btn] \"Button\""), "{t}");
    assert!(t.contains("(copy of [btn], 1 nodes, nothing overridden)"), "{t}");
    assert!(t.contains("[b2.label] text \"Label\"") && t.contains("overrides=text"), "{t}");
    let shallow = read::tree(&d, "home", Some(0));
    assert!(shallow.contains("… 4 children"), "{shallow}");
}

#[test]
fn svg_export_draws_the_subtree() {
    let d = sample();
    let s = svg::export(&d, "home", &|p| format!("../{p}")).unwrap();
    assert!(s.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\"") && s.contains("width=\"402\" height=\"874\""));
    assert!(s.contains(">Hello</tspan>") && s.contains(">Create account</tspan>"));
    assert!(s.contains("fill=\"#2F6BFF\""), "the style resolved");
    assert!(s.contains("clip-path=\"url(#clip"), "the frame clips");
    assert!(s.contains("rx=\"12\""));
    let d2 = run(&d, json!([{ "op": "create", "type": "image", "parent": "page-1", "id": "img", "src": "design/assets/a b.png", "x": 900 }, { "op": "create", "type": "text", "id": "amp", "text": "A & <B>", "x": 900, "y": 200 }]));
    let s2 = svg::export(&d2.doc, "img", &|p| format!("../{p}")).unwrap();
    assert!(s2.contains("href=\"../design/assets/a b.png\""), "{s2}");
    assert!(svg::export(&d2.doc, "amp", &|p| p.into()).unwrap().contains("A &amp; &lt;B&gt;"));
}

#[test]
fn a_captured_page_becomes_a_frame() {
    let cap: import::Capture = serde_json::from_value(json!({
        "title": "Pricing", "url": "http://127.0.0.1/p", "width": 1280, "height": 900,
        "boxes": [
            { "kind": "box", "x": 0, "y": 0, "w": 1280, "h": 64, "bg": "rgb(17, 24, 39)", "name": "header" },
            { "kind": "box", "x": 10, "y": 10, "w": 10, "h": 10, "bg": "rgba(0, 0, 0, 0)" },
            { "kind": "text", "x": 24, "y": 20, "w": 120, "h": 24, "text": "Acme", "color": "rgb(255, 255, 255)", "font": { "family": "\"Inter\", sans-serif", "size": 20, "weight": 700, "lineHeight": 24 } },
            { "kind": "image", "x": 24, "y": 100, "w": 300, "h": 200, "src": "https://cdn.example.com/hero.jpg", "radius": 8 },
            { "kind": "box", "x": 400, "y": 100, "w": 200, "h": 100, "border": { "width": 1, "color": "rgb(229, 231, 235)" }, "radius": 12 }
        ]
    }))
    .unwrap();
    let op = import::to_op(&cap, "imp", 2000.0, 0.0);
    let a = run(&Doc::default(), json!([op]));
    let kids = &a.doc.nodes["imp"].children;
    assert_eq!(kids.len(), 4, "the transparent box is skipped");
    assert_eq!(a.doc.nodes["imp"].name, "Imported · Pricing");
    let k = |i: usize| &a.doc.nodes[&kids[i]];
    assert_eq!(k(0).fill.as_deref(), Some("#111827"));
    assert_eq!((k(1).text.as_deref(), k(1).fill.as_deref()), (Some("Acme"), Some("#FFFFFF")));
    assert_eq!(k(1).font.as_ref().unwrap().family.as_deref(), Some("system-ui"), "a web font falls back");
    assert_eq!(k(2).name, "Image · hero.jpg");
    assert_eq!(k(3).stroke.as_ref().unwrap().color, "#E5E7EB");
    assert_eq!(import::css_color("rgba(255, 0, 0, 0.5)").as_deref(), Some("#FF000080"));
}

#[test]
fn two_thousand_nodes_stay_quick() {
    let mut kids = Vec::new();
    for i in 0..400 {
        kids.push(json!({ "type": "frame", "x": (i % 20) * 120, "y": (i / 20) * 120, "w": 100, "h": 100, "layout": { "dir": "column", "gap": 4, "padding": 8 }, "children": [
            { "type": "rect", "w": 80, "h": 20 }, { "type": "text", "text": format!("Item {i}") }, { "type": "ellipse", "w": 10, "h": 10 }, { "type": "rect", "w": 40, "h": 8 }
        ] }));
    }
    let t = std::time::Instant::now();
    let a = run(&Doc::default(), json!([{ "op": "create", "type": "frame", "id": "board", "w": 2400, "h": 2400, "children": kids }]));
    let made = t.elapsed();
    assert!(a.doc.nodes.len() >= 2000);
    let t = std::time::Instant::now();
    let b = run(&a.doc, json!([{ "op": "update", "id": "board", "fill": "#F5F5F5" }]));
    let step = t.elapsed();
    let t = std::time::Instant::now();
    let text = b.doc.to_text();
    let back = Doc::parse(&text).unwrap();
    let io = t.elapsed();
    assert_eq!(back.nodes.len(), b.doc.nodes.len());
    assert_eq!(b.after.nodes.len(), 1, "one changed node in the step");
    // Debug-build budgets (release is several times faster).
    assert!(made.as_millis() < 3000 && step.as_millis() < 1500 && io.as_millis() < 1500, "create {made:?} step {step:?} io {io:?}");
}

#[test]
fn huge_spacing_is_refused_and_every_file_reads_back() {
    let d = sample();
    for ops in [
        json!([{ "op": "update", "id": "home", "layout": { "gap": 1e308 } }]),
        json!([{ "op": "update", "id": "home", "layout": { "padding": [1e300, 0, 0, 0] } }]),
        json!([{ "op": "update", "id": "home", "radius": 1e300 }]),
        json!([{ "op": "update", "id": "home", "stroke": { "color": "#000000", "width": 1e300 } }]),
    ] {
        let e = apply(&d, ops.as_array().unwrap(), None).err().unwrap_or_else(|| panic!("{ops} was accepted"));
        assert!(e.contains("Nothing was changed"), "{e}");
    }
    // Large but allowed spacing lays out to finite numbers that read back.
    let big = run(&d, json!([{ "op": "update", "id": "home", "layout": { "gap": 99999, "padding": 99999 } }])).doc;
    Doc::parse(&big.to_text()).unwrap();
    // A file with out-of-range numbers is refused with a reason, not opened half-broken.
    let text = d.to_text().replacen("\"gap\": 16", "\"gap\": 1e300", 1);
    assert!(text.contains("1e300"));
    assert!(Doc::parse(&text).unwrap_err().contains("layout.gap"));
}
