use super::*;
use crate::device::gate::{Act, Dev, Mode, Verdict, decide};
use std::sync::Arc;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("coool-design-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::canonicalize(&d).unwrap()
}

fn agent() -> Author {
    Author { kind: "agent".into(), name: "Claude".into(), chat: Some(3), provider: Some("claude".into()), call: None }
}

#[test]
fn names_and_paths_stay_in_the_projects_design_folder() {
    assert_eq!(rel_of("Home Screen").unwrap(), "design/home-screen.coool-design.json");
    assert_eq!(rel_of("design/app.coool-design.json").unwrap(), "design/app.coool-design.json");
    for bad in ["../x", "/etc/passwd", "design/../../x.coool-design.json", "src/app.coool-design.json", "design/a/b.coool-design.json", "~/x", "design/x.json"] {
        assert!(rel_of(bad).is_err(), "{bad}");
    }
    let root = tmp("paths");
    let outside = tmp("paths-outside");
    std::os::unix::fs::symlink(&outside, root.join("design")).unwrap();
    assert!(inside(&root, "design/a.coool-design.json").unwrap_err().contains("symlink"));
    let d = Designs::default();
    assert!(d.open(None, root.to_str().unwrap(), Some("a"), true).unwrap_err().contains("symlink"));
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0, "nothing written through the link");
    // Exports refuse folders out of the project.
    let r2 = tmp("paths2");
    let doc = coool_core::design::apply(&Doc::default(), &[json!({ "op": "create", "type": "rect", "id": "r" })], None).unwrap().doc;
    for out in ["../x", "/tmp", ".git/hooks", "a/../../b"] {
        assert!(export(&r2, "design/a.coool-design.json", &doc, "r", "svg", Some(out), None).is_err(), "{out}");
    }
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&outside);
    let _ = std::fs::remove_dir_all(&r2);
}

#[test]
fn steps_write_the_file_and_undo_redo_whoever_made_them() {
    let root = tmp("steps");
    let cwd = root.to_str().unwrap();
    let d = Designs::default();
    assert!(d.open(None, cwd, None, false).unwrap_err().contains("no design file"));
    let s = d.apply(None, cwd, "design/main.coool-design.json", &[json!({ "op": "create", "type": "frame", "id": "home", "preset": "iphone" })], "Add frame", &agent(), None, true).unwrap();
    assert_eq!(s.applied.created, ["home"]);
    let path = root.join("design/main.coool-design.json");
    let on_disk = Doc::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(on_disk.nodes["home"].w, 402.0);
    d.apply(None, cwd, "design/main.coool-design.json", &[json!({ "op": "update", "id": "home", "fill": "#000000" })], "Fill", &Author::person(), None, false).unwrap();
    assert_eq!(list(&root).len(), 1);
    // The person's ⌘Z undoes the last step, then the agent's.
    let (_, l) = d.undo(None, cwd, "design/main.coool-design.json", false).unwrap().unwrap();
    assert_eq!(l, "Fill");
    assert_eq!(d.read(None, cwd, "design/main.coool-design.json").unwrap().0.nodes["home"].fill_color(), Some("#FFFFFF"));
    d.undo(None, cwd, "design/main.coool-design.json", false).unwrap();
    assert!(d.read(None, cwd, "design/main.coool-design.json").unwrap().0.nodes.is_empty());
    assert!(Doc::parse(&std::fs::read_to_string(&path).unwrap()).unwrap().nodes.is_empty(), "the file follows");
    assert!(d.undo(None, cwd, "design/main.coool-design.json", false).unwrap().is_none());
    d.undo(None, cwd, "design/main.coool-design.json", true).unwrap();
    d.undo(None, cwd, "design/main.coool-design.json", true).unwrap();
    assert_eq!(d.read(None, cwd, "design/main.coool-design.json").unwrap().0.nodes["home"].fill_color(), Some("#000000"));
    // A failing batch changes nothing, also on disk.
    let before = std::fs::read_to_string(&path).unwrap();
    assert!(d.apply(None, cwd, "design/main.coool-design.json", &[json!({ "op": "create", "type": "rect" }), json!({ "op": "delete", "id": "nope" })], "x", &agent(), None, false).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_outside_edit_is_read_again_and_clears_the_history() {
    let root = tmp("outside");
    let cwd = root.to_str().unwrap();
    let d = Designs::default();
    let rel = "design/main.coool-design.json";
    d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "rect", "id": "r" })], "Add", &agent(), None, true).unwrap();
    // An agent's file tools (or git) rewrite the file.
    std::thread::sleep(std::time::Duration::from_millis(20));
    let mut doc = d.read(None, cwd, rel).unwrap().0;
    doc.nodes.get_mut("r").unwrap().w = 333.0;
    std::fs::write(root.join(rel), doc.to_text() + "\n").unwrap();
    let (now, _) = d.read(None, cwd, rel).unwrap();
    assert_eq!(now.nodes["r"].w, 333.0);
    assert!(d.undo(None, cwd, rel, false).unwrap().is_none(), "history cleared");
    // A file that doesn't parse is reported, not overwritten.
    std::fs::write(root.join(rel), "{ nope").unwrap();
    let e = d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "rect" })], "x", &agent(), None, false).err().unwrap();
    assert!(e.contains("not a design file"), "{e}");
    assert_eq!(std::fs::read_to_string(root.join(rel)).unwrap(), "{ nope");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_last_write_wins_and_both_sides_hear_it() {
    let root = tmp("conflict");
    let cwd = root.to_str().unwrap();
    let d = Designs::default();
    let rel = "design/main.coool-design.json";
    d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "rect", "id": "card", "name": "Card" })], "Add", &agent(), None, true).unwrap();
    d.apply(None, cwd, rel, &[json!({ "op": "update", "id": "card", "fill": "#FF0000" })], "Fill", &Author::person(), None, false).unwrap();
    let s = d.apply(None, cwd, rel, &[json!({ "op": "update", "id": "card", "fill": "#00FF00" })], "Fill", &agent(), None, false).unwrap();
    assert_eq!(s.notes.len(), 1, "{:?}", s.notes);
    assert!(s.notes[0].starts_with("You changed fills on “Card”") && s.notes[0].contains("your value replaced theirs"), "{}", s.notes[0]);
    assert_eq!(d.read(None, cwd, rel).unwrap().0.nodes["card"].fill_color(), Some("#00FF00"));
    // The same author again: no note.
    let s = d.apply(None, cwd, rel, &[json!({ "op": "update", "id": "card", "fill": "#0000FF" })], "Fill", &agent(), None, false).unwrap();
    assert!(s.notes.is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn two_agents_writes_name_each_other() {
    let root = tmp("conflict-agents");
    let cwd = root.to_str().unwrap();
    let d = Designs::default();
    let rel = "design/main.coool-design.json";
    let by = |name: &str, chat: usize| Author { name: name.into(), chat: Some(chat), provider: Some(name.to_lowercase()), call: Some(format!("call-{chat}")), ..agent() };
    let fill = |who: &Author, c: &str| d.apply(None, cwd, rel, &[json!({ "op": "update", "id": "card", "fill": c })], "Fill", who, None, false).unwrap().notes;
    d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "rect", "id": "card", "name": "Card" })], "Add", &by("Codex", 9), None, true).unwrap();
    assert!(fill(&by("Claude", 3), "#FF0000").is_empty(), "nobody set its fill before");
    // Two chats of one provider are two authors; the same chat's next call isn't another one.
    assert!(!by("Claude", 3).same(&by("Claude", 4)));
    assert!(by("Claude", 3).same(&Author { call: None, ..by("Claude", 3) }));
    assert_eq!(fill(&by("Claude", 4), "#00FF00"), ["You changed fills on “Card” 1 s after another Claude (chat 3) did; your value replaced theirs (last change wins)."]);
    assert_eq!(fill(&by("Codex", 5), "#0000FF"), ["You changed fills on “Card” 1 s after Claude (chat 4) did; your value replaced theirs (last change wins)."]);
    assert!(fill(&Author { call: Some("next".into()), ..by("Codex", 5) }, "#0000EE").is_empty());
    let person = fill(&Author::person(), "#111111");
    assert_eq!(person, ["You changed fills on “Card” 1 s after Codex; yours is kept (last change wins)."]);
    assert_eq!(fill(&by("Claude", 3), "#222222"), ["You changed fills on “Card” 1 s after the person did; your value replaced theirs (last change wins)."]);
    // What the person reads of two agents.
    assert_eq!(conflict(&by("Claude", 3), &by("Claude", 4), "x", 2).0, "Claude changed x 2 s after another Claude; the last change is kept.");
    assert_eq!(conflict(&by("Codex", 3), &by("Claude", 4), "x", 2).0, "Codex changed x 2 s after Claude; the last change is kept.");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_preview_changes_nothing() {
    let root = tmp("preview");
    let cwd = root.to_str().unwrap();
    let d = Designs::default();
    let rel = "design/main.coool-design.json";
    let ops = [
        json!({ "op": "create", "type": "frame", "id": "home", "name": "Home", "x": 40, "w": 300, "h": 200, "children": [{ "type": "text", "text": "Hi", "x": 10, "y": 20 }] }),
        json!({ "op": "upd" }),
    ];
    let ids = |p: &design::preview::Preview| p.boxes.iter().map(|b| b.id.clone()).collect::<Vec<_>>();
    // No file yet: laid out on an empty document; no file, no folder, nothing open afterwards.
    let p = d.preview(cwd, rel, &ops, None).unwrap();
    assert_eq!((p.applied, ids(&p)), (1, vec!["home".to_string(), "unnamed--0-0".into()]));
    assert_eq!((p.boxes[1].x, p.boxes[1].y), (50.0, 20.0));
    assert!(!root.join("design").exists() && d.docs.lock().unwrap().is_empty());
    let v = serde_json::to_value(&p).unwrap();
    assert_eq!(v["page"], "page-1");
    let mut keys: Vec<&str> = v["boxes"][0].as_object().unwrap().keys().map(|k| k.as_str()).collect();
    keys.sort();
    assert_eq!(keys, ["h", "id", "name", "new", "parent", "radius", "text", "type", "w", "x", "y"]);
    // An open one: its version, history, authors and file stay.
    d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "rect", "id": "r" })], "Add", &agent(), None, true).unwrap();
    d.undo(None, cwd, rel, false).unwrap();
    d.undo(None, cwd, rel, true).unwrap();
    let state = || {
        let s = d.docs.lock().unwrap().values().next().unwrap().clone();
        let st = s.lock().unwrap();
        (st.version, st.undo.len(), st.redo.len(), st.writers.len(), st.doc.clone(), std::fs::read(root.join(rel)).unwrap())
    };
    let before = state();
    let p = d.preview(cwd, rel, &[ops[0].clone(), json!({ "op": "update", "id": "r", "w": 77 }), json!({ "op": "delete", "id": "home" })], None).unwrap();
    assert_eq!((p.applied, ids(&p)), (3, vec!["r".to_string()]));
    assert!(!p.boxes[0].new && p.boxes[0].w == 77.0);
    assert!(before == state());
    // A file nobody opened is read, and stays unopened; an empty batch is fine.
    let other = Designs::default();
    assert_eq!(ids(&other.preview(cwd, rel, &[json!({ "op": "update", "id": "r", "w": 5 })], None).unwrap()), ["r"]);
    assert_eq!(other.preview(cwd, rel, &[], Some("no-such-page")).unwrap().applied, 0);
    assert!(other.docs.lock().unwrap().is_empty());
    // The paths a step refuses.
    std::os::unix::fs::symlink(root.join(rel), root.join("design/link.coool-design.json")).unwrap();
    assert!(d.preview(cwd, "design/link.coool-design.json", &ops, None).unwrap_err().contains("symlink"));
    assert!(d.preview("", rel, &ops, None).is_err() && d.preview("/no/such/folder", rel, &ops, None).is_err());
    let _ = std::fs::remove_dir_all(&root);
}

/// Claude Code names the tool call with each `tools/call`; what the call does carries it.
#[test]
fn a_steps_author_says_which_call_made_it() {
    let root = tmp("call");
    let devices = Arc::new(Devices::default());
    devices.mcp.set_cwd(5, root.to_str().unwrap());
    crate::device::mcp::call_tool(&devices, 5, "design_apply", &json!({ "ops": [{ "op": "create", "type": "rect", "id": "r" }] })).unwrap();
    let mut n = 0;
    let mut call_of = |meta: Value| {
        n += 1;
        let m = json!({ "jsonrpc": "2.0", "id": n, "method": "tools/call", "params": { "name": "design_apply", "arguments": { "ops": [{ "op": "update", "id": "r", "x": n }] }, "_meta": meta } });
        let r = crate::device::mcp::message(&devices, 5, &m).unwrap();
        assert!(r["result"]["isError"].is_null(), "{r}");
        let s = devices.design.docs.lock().unwrap().values().next().unwrap().clone();
        let st = s.lock().unwrap();
        assert_eq!(st.doc.nodes["r"].x, n as f64);
        st.writers[&("r".to_string(), "x".to_string())].0.call.clone()
    };
    assert_eq!(call_of(json!({ "claudecode/toolUseId": "toolu_01" })).as_deref(), Some("toolu_01"));
    let long = "x".repeat(200);
    assert_eq!(call_of(json!({ "claudecode/toolUseId": long })).as_deref(), Some(long.as_str()));
    for bad in [json!(null), json!({}), json!({ "claudecode/toolUseId": 7 }), json!({ "claudecode/toolUseId": "" }), json!({ "claudecode/toolUseId": "x".repeat(201) })] {
        assert_eq!(call_of(bad.clone()), None, "{bad}");
    }
    // In the events: only when there is one. An author without it still reads.
    assert_eq!(serde_json::to_value(Author { call: Some("toolu_01".into()), ..agent() }).unwrap()["call"], "toolu_01");
    let v = serde_json::to_value(agent()).unwrap();
    assert!(v.get("call").is_none());
    assert_eq!(serde_json::from_value::<Author>(v).unwrap(), agent());
    let _ = std::fs::remove_dir_all(&root);
}

/// Ladder helpers in the project's folder draw on what their lead's person looks at.
#[test]
fn a_helper_works_on_the_file_its_lead_shows() {
    use coool_core::model::Provider::{Claude, Codex};
    let (root, tree) = (tmp("lead"), tmp("lead-tree"));
    let (cwd, wt) = (root.to_str().unwrap(), tree.to_str().unwrap());
    let devices = Arc::new(Devices::default());
    let m = &devices.mcp;
    m.set_chat(1, cwd, Claude, None);
    m.set_chat(2, cwd, Codex, Some(1));
    m.set_chat(3, cwd, Claude, Some(2));
    m.set_chat(4, wt, Claude, Some(1));
    let call = |chat: usize, name: &str, a: Value| crate::device::mcp::call_tool(&devices, chat, name, &a).map(|c| c[0]["text"].as_str().unwrap_or("").to_string());
    let rect = |id: &str| json!({ "ops": [{ "op": "create", "type": "rect", "id": id }] });
    let view = |chat: usize, rel: &str, page: &str| View { chat, cwd: cwd.into(), rel: rel.into(), page: page.into(), selection: vec!["a".into()], ..Default::default() };
    let (app, newer) = ("design/app.coool-design.json", "design/newer.coool-design.json");
    call(1, "design_apply", json!({ "file": "app", "ops": [{ "op": "page", "id": "two", "name": "Two" }, { "op": "create", "type": "rect", "id": "a" }] })).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    call(1, "design_apply", json!({ "file": "newer", "ops": [{ "op": "create", "type": "rect", "id": "n" }] })).unwrap();
    // Nobody shows anything: the newest. Who is asked to open it is the topmost lead, never the helper.
    assert!(call(3, "design_read", json!({})).unwrap().contains(newer));
    assert_eq!(devices.design.asked.lock().unwrap().keys().copied().collect::<Vec<_>>(), [1]);
    // The lead shows `app` on its second page: that file and that page, for a helper and a helper's helper.
    devices.design.sync(view(1, app, "two"));
    for (chat, id) in [(2, "b"), (3, "c")] {
        assert!(call(chat, "design_apply", rect(id)).unwrap().contains(&format!("to {app}")));
        assert_eq!(devices.design.read(None, cwd, app).unwrap().0.nodes[id].parent, "two");
    }
    // The person's selection there is the lead's "this", not the helper's.
    assert!(call(2, "design_context", json!({})).unwrap().contains("isn't showing"));
    assert!(call(2, "design_read", json!({ "selection": true })).unwrap().contains("Nothing is selected"));
    // The nearest view wins, the chat's own first; a file named wins over both.
    devices.design.sync(view(2, newer, "page-1"));
    assert!(call(3, "design_read", json!({})).unwrap().contains(newer));
    devices.design.sync(view(3, app, "page-1"));
    assert!(call(3, "design_read", json!({})).unwrap().contains(app));
    assert!(call(3, "design_read", json!({ "file": "newer" })).unwrap().contains(newer));
    // A helper in its own worktree works on its copy, and opens it in its own chat.
    assert!(call(4, "design_read", json!({})).unwrap_err().contains("no design file yet"));
    assert!(call(4, "design_apply", rect("w")).unwrap().contains("design/main.coool-design.json"));
    assert!(tree.join("design/main.coool-design.json").exists() && devices.design.asked.lock().unwrap().contains_key(&4));
    // Each signs with its own CLI's name.
    let names: Vec<String> = [1, 2, 3].iter().map(|c| tools::author(&devices, *c, None).name).collect();
    assert_eq!(names, ["Claude", "Codex", "Claude"]);
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&tree);
}

/// The person allowed the Design panel in the lead's chat: its helpers' edits go ahead, their exports ask.
#[test]
fn a_leads_permission_covers_its_helpers_edits_not_their_exports() {
    use crate::device::gate::Asker;
    use coool_core::chat::{ExternalAnswer, RememberOption};
    use coool_core::model::Provider::Claude;
    /// Chat 1 answers "this chat"; every other one denies. All note who was asked.
    struct Ask(Arc<Mutex<Vec<usize>>>);
    impl Asker for Ask {
        fn mode(&self, chat: usize) -> Option<String> {
            Some(if chat == 5 { "plan" } else { "default" }.into())
        }
        fn ask(&self, chat: usize, _: &str, _: &str, _: Value, _: Vec<RememberOption>) -> Option<(String, mpsc::Receiver<ExternalAnswer>)> {
            self.0.lock().unwrap().push(chat);
            let (tx, rx) = mpsc::channel();
            let _ = tx.send(if chat == 1 { ExternalAnswer::Remember("chat".into()) } else { ExternalAnswer::Deny });
            Some(("coool-1".into(), rx))
        }
        fn withdraw(&self, _: usize, _: &str, _: &str) {}
    }
    let (root, tree) = (tmp("led"), tmp("led-tree"));
    let (cwd, wt) = (root.to_str().unwrap(), tree.to_str().unwrap());
    let devices = Arc::new(Devices::default());
    let asked = Arc::new(Mutex::new(Vec::new()));
    devices.gate.set_asker(Box::new(Ask(asked.clone())));
    for (chat, dir, parent) in [(1, cwd, None), (2, cwd, Some(1)), (3, cwd, Some(2)), (4, wt, Some(1)), (5, cwd, Some(1)), (6, cwd, None)] {
        devices.mcp.set_chat(chat, dir, Claude, parent);
    }
    let apply = |chat: usize| crate::device::mcp::call_tool(&devices, chat, "design_apply", &json!({ "file": "main", "ops": [{ "op": "create", "type": "frame", "id": format!("f{chat}") }] }));
    assert!(apply(2).is_err(), "nothing allowed yet: the helper asks for itself");
    apply(1).unwrap();
    apply(2).unwrap();
    apply(3).unwrap();
    assert_eq!(*asked.lock().unwrap(), [2, 1]);
    // Another folder, a helper in plan mode, a chat that is nobody's helper: their own ask. So is an export.
    for chat in [4, 5, 6] {
        assert!(apply(chat).unwrap_err().contains("Denied by the person"), "{chat}");
    }
    assert!(crate::device::mcp::call_tool(&devices, 2, "design_export", &json!({ "file": "main", "node": "f1", "format": "svg" })).unwrap_err().contains("Denied by the person"));
    assert_eq!(*asked.lock().unwrap(), [2, 1, 4, 5, 6, 2]);
    assert!(!root.join("design/exports").exists());
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&tree);
}

/// The person turns to another file and page while they are asked: the step lands where it was meant to.
#[test]
fn a_step_lands_where_the_person_was_when_the_agent_made_it() {
    use crate::device::gate::Asker;
    use coool_core::chat::{ExternalAnswer, RememberOption};
    struct Turns(Arc<Devices>, String);
    impl Asker for Turns {
        fn mode(&self, _: usize) -> Option<String> {
            Some("default".into())
        }
        fn ask(&self, _: usize, _: &str, _: &str, _: Value, _: Vec<RememberOption>) -> Option<(String, mpsc::Receiver<ExternalAnswer>)> {
            self.0.design.sync(View { chat: 1, cwd: self.1.clone(), rel: "design/b.coool-design.json".into(), page: "page-1".into(), ..Default::default() });
            let (tx, rx) = mpsc::channel();
            let _ = tx.send(ExternalAnswer::Allow);
            Some(("coool-1".into(), rx))
        }
        fn withdraw(&self, _: usize, _: &str, _: &str) {}
    }
    let root = tmp("place");
    let cwd = root.to_str().unwrap();
    let devices = Arc::new(Devices::default());
    devices.mcp.set_chat(1, cwd, coool_core::model::Provider::Claude, None);
    let (a, b) = ("design/a.coool-design.json", "design/b.coool-design.json");
    devices.design.apply(None, cwd, a, &[json!({ "op": "page", "id": "two", "name": "Two" })], "Pages", &agent(), None, true).unwrap();
    devices.design.apply(None, cwd, b, &[json!({ "op": "create", "type": "rect", "id": "r" })], "Add", &agent(), None, true).unwrap();
    devices.design.sync(View { chat: 1, cwd: cwd.into(), rel: a.into(), page: "two".into(), ..Default::default() });
    devices.gate.set_asker(Box::new(Turns(devices.clone(), cwd.into())));
    let said = crate::device::mcp::call_tool(&devices, 1, "design_apply", &json!({ "ops": [{ "op": "create", "type": "rect", "id": "new" }] })).unwrap();
    assert!(said[0]["text"].as_str().unwrap().contains(&format!("to {a}")), "{said:?}");
    assert_eq!(devices.design.read(None, cwd, a).unwrap().0.nodes["new"].parent, "two");
    assert_eq!(devices.design.view(1).unwrap().rel, b, "the person did turn away meanwhile");
    let _ = std::fs::remove_dir_all(&root);
}

/// What agents read about working on a canvas the person watches, short enough to arrive whole.
#[test]
fn the_texts_ask_for_small_visible_steps_and_one_frame_per_helper() {
    let apply = tools::tools().into_iter().find(|t| t["name"] == "design_apply").unwrap()["description"].as_str().unwrap().to_string();
    for (what, t) in [("instructions", tools::INSTRUCTIONS), ("design_apply", &apply)] {
        for has in ["small", "one section or component per call", "`label` first, then `file`, then `ops`", "design_point", "independent screens or sections", "empty named frame per part", "coool-ladder `spawn` without worktree", "your own sub-agents", "frame id", "the rest alone"] {
            assert!(t.contains(has), "{what}: {has}");
        }
    }
    assert!(tools::INSTRUCTIONS.contains("its own cursor"));
    assert!(apply.chars().count() <= 4_096, "{}", apply.chars().count());
}

#[test]
fn exports_and_assets() {
    let root = tmp("export");
    let cwd = root.to_str().unwrap();
    let d = Designs::default();
    let rel = "design/main.coool-design.json";
    d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "frame", "id": "home", "name": "Sign up", "preset": "iphone", "children": [{ "type": "text", "text": "Hi" }] })], "Add", &agent(), None, true).unwrap();
    let (doc, _) = d.read(None, cwd, rel).unwrap();
    let f = export(&root, rel, &doc, "home", "svg", None, None).unwrap();
    assert_eq!(f, ["design/exports/SignUp.svg"]);
    assert!(std::fs::read_to_string(root.join(&f[0])).unwrap().contains(">Hi</tspan>"));
    let png = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, b"\x89PNG\r\n\x1a\nrest");
    assert_eq!(export(&root, rel, &doc, "home", "png", Some("out/shots"), Some(&png)).unwrap(), ["out/shots/SignUp.png"]);
    assert!(export(&root, rel, &doc, "home", "png", None, Some("aGVsbG8=")).is_err(), "not a PNG");
    assert!(export(&root, rel, &doc, "nope", "svg", None, None).is_err());
    // A picture copied in, its size read; a data URL back for the canvas; nothing outside the project served.
    let pic = root.join("pic.png");
    let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    b.extend(200u32.to_be_bytes());
    b.extend(100u32.to_be_bytes());
    b.extend([0u8; 20]);
    std::fs::write(&pic, &b).unwrap();
    let (r, w, h) = import_image(&root, &pic).unwrap();
    assert_eq!((r.as_str(), w, h), ("design/assets/pic.png", 200, 100));
    assert_eq!(import_image(&root, &pic).unwrap().0, "design/assets/pic.png", "the same picture is reused");
    assert!(asset(&root, &r).unwrap().starts_with("data:image/png;base64,"));
    assert!(asset(&root, "../x.png").is_err() && asset(&root, "design/main.coool-design.json").is_err());
    assert!(import_image(&root, &root.join(rel)).is_err());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_tools_through_coool_device() {
    let root = tmp("tools");
    let devices = Arc::new(Devices::default());
    devices.mcp.set_cwd(5, root.to_str().unwrap());
    let call = |name: &str, a: Value| crate::device::mcp::call_tool(&devices, 5, name, &a).map(|c| c[0]["text"].as_str().unwrap_or("").to_string());
    assert!(call("design_read", json!({})).unwrap_err().contains("no design file yet"));
    let t = call(
        "design_apply",
        json!({ "label": "Sign-in screen", "ops": [
            { "op": "create", "type": "frame", "id": "home", "name": "Home", "preset": "iphone", "layout": { "dir": "column", "gap": 12, "padding": 24 }, "children": [
                { "type": "frame", "id": "btn", "name": "Button", "fill": "#2F6BFF", "radius": 10, "layout": { "dir": "row", "padding": [10, 16] }, "sizing": { "w": "hug", "h": "hug" },
                  "children": [{ "type": "text", "id": "label", "text": "Sign in", "fill": "#FFFFFF" }] } ] },
            { "op": "component", "id": "btn" },
            { "op": "instance", "component": "btn", "id": "b1", "parent": "home" },
            { "op": "instance", "component": "btn", "id": "b2", "parent": "home", "overrides": { "label": { "text": "Create account" } } }
        ] }),
    )
    .unwrap();
    assert!(t.starts_with("Applied 4 ops to design/main.coool-design.json as one step “Sign-in screen”"), "{t}");
    assert!(t.contains("created: [home] [btn] [label] [b1] [b2]") || t.contains("created: [home]"), "{t}");
    assert!(t.contains("[home] frame \"Home\" 0,0 402x874"), "{t}");
    let r = call("design_read", json!({ "node": "b2" })).unwrap();
    assert!(r.contains("[b2.label] text") && r.contains("\"Create account\"") && r.contains("overrides=text"), "{r}");
    // No panel: nothing selected; the person's view arrives with design_sync.
    assert!(call("design_context", json!({})).unwrap().contains("isn't showing"));
    devices.design.sync(View {
        chat: 5,
        cwd: root.to_str().unwrap().into(),
        rel: "design/main.coool-design.json".into(),
        page: "page-1".into(),
        selection: vec!["b2".into()],
        pins: vec![Pin { n: 1, node: Some("b1".into()), x: 40.0, y: 100.0, note: Some("make this bigger".into()) }],
        viewport: Viewport { x: -20.0, y: -20.0, w: 800.0, h: 900.0, zoom: 0.75 },
    });
    let c = call("design_context", json!({})).unwrap();
    assert!(c.contains("Selection (1):\n  [b2] instance of [btn]"), "{c}");
    assert!(c.contains("#1 at 40,100 on the page on [b1]") && c.contains("\"make this bigger\""), "{c}");
    assert!(c.contains("at 75%"), "{c}");
    let sel = call("design_read", json!({ "selection": true })).unwrap();
    assert!(sel.contains("selection (1):"), "{sel}");
    // Exports in Rust need no window; a render does.
    let e = call("design_export", json!({ "node": "home", "format": "svg" })).unwrap();
    assert!(e.starts_with("Wrote design/exports/Home.svg"), "{e}");
    assert!(call("design_render", json!({})).unwrap_err().contains("window"));
    assert!(call("design_apply", json!({ "file": "../../etc/x", "ops": [{ "op": "create", "type": "rect" }] })).is_err());
    assert!(call("design_apply", json!({ "ops": [{ "op": "update", "id": "nope", "fill": "#000" }] })).unwrap_err().contains("Nothing was changed"));
    // Comments: the agent's reply is signed with its name; design_comments reads the thread.
    call("design_apply", json!({ "ops": [{ "op": "comment", "node": "b1", "x": 4, "y": 4, "text": "Bigger?" }] })).unwrap();
    call("design_apply", json!({ "ops": [{ "op": "comment", "reply": "c1", "text": "Made it 52 tall" }] })).unwrap();
    let cm = call("design_comments", json!({})).unwrap();
    assert!(cm.contains("1 comment thread") && cm.contains("#c1 on [b1]") && cm.contains("Claude (just now): Made it 52 tall"), "{cm}");
    call("design_apply", json!({ "ops": [{ "op": "comment", "id": "c1", "resolve": true }] })).unwrap();
    assert!(call("design_comments", json!({})).unwrap().contains("0 comment threads (1 resolved hidden"));
    // Pointing changes nothing and checks the node.
    let p = call("design_point", json!({ "node": "b1", "say": "this one" })).unwrap();
    assert!(p.contains("points at [b1]") && p.contains("\"this one\""), "{p}");
    assert!(call("design_point", json!({ "node": "ghost" })).is_err());
    assert!(call("design_point", json!({})).is_err());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_first_design_change_in_a_chat_asks_once() {
    let Verdict::Ask(c) = decide(Mode::Ask, &Default::default(), &Default::default(), None, &Act::new(Dev::Design, "Add frame in design/main.coool-design.json")) else { panic!("asks") };
    assert_eq!(c.dev, Dev::Design);
    assert!(c.lead.contains("the Design panel"), "{}", c.lead);
    assert!(matches!(decide(Mode::Free, &Default::default(), &Default::default(), None, &Act::new(Dev::Design, "x")), Verdict::Allow));
}

#[test]
fn writes_never_follow_links_and_refuse_outside_changes() {
    let root = tmp("fsx");
    let outside = tmp("fsx-outside");
    let rel = "design/main.coool-design.json";
    // A file that is a symlink is replaced by the write, never written through.
    std::fs::create_dir_all(root.join("design")).unwrap();
    std::fs::write(outside.join("target"), "keep").unwrap();
    std::os::unix::fs::symlink(outside.join("target"), root.join("design/x.svg")).unwrap();
    write_in(&root, "design/x.svg", b"<svg/>", Expect::Any).unwrap();
    assert_eq!(std::fs::read_to_string(outside.join("target")).unwrap(), "keep");
    assert!(!std::fs::symlink_metadata(root.join("design/x.svg")).unwrap().file_type().is_symlink());
    // A folder swapped for a link is refused, whatever was checked before.
    std::fs::rename(root.join("design"), root.join("old")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("design")).unwrap();
    assert!(write_in(&root, rel, b"{}", Expect::Any).unwrap_err().contains("symlink"));
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 1, "nothing landed outside");
    std::fs::remove_file(root.join("design")).unwrap();
    std::fs::rename(root.join("old"), root.join("design")).unwrap();
    // Temporary names are fresh each time, and none are left behind.
    let a = write_in(&root, rel, b"one", Expect::Is(None)).unwrap();
    assert!(write_in(&root, rel, b"two", Expect::Is(None)).unwrap_err().contains(CHANGED_OUTSIDE));
    std::fs::write(root.join(rel), "oNe").unwrap(); // same length, an outside rewrite
    assert!(write_in(&root, rel, b"two", Expect::Is(Some(a))).unwrap_err().contains(CHANGED_OUTSIDE));
    assert_eq!(std::fs::read_to_string(root.join(rel)).unwrap(), "oNe", "the outside change is kept");
    assert!(std::fs::read_dir(root.join("design")).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().contains(".tmp-")));
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&outside);
}

#[test]
fn same_length_outside_edits_reload_and_a_racing_save_is_refused() {
    let root = tmp("outside2");
    let cwd = root.to_str().unwrap();
    let rel = "design/main.coool-design.json";
    let d = Designs::default();
    d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "rect", "id": "r", "fill": "#111111" })], "Add", &agent(), None, true).unwrap();
    let text = std::fs::read_to_string(root.join(rel)).unwrap();
    std::fs::write(root.join(rel), text.replace("#111111", "#222222")).unwrap();
    assert_eq!(d.read(None, cwd, rel).unwrap().0.nodes["r"].fill_color(), Some("#222222"), "a same-length rewrite is seen");
    // Touching the file without changing it keeps the history.
    d.apply(None, cwd, rel, &[json!({ "op": "update", "id": "r", "x": 5 })], "Move", &agent(), None, false).unwrap();
    let same = std::fs::read(root.join(rel)).unwrap();
    std::fs::write(root.join(rel), &same).unwrap();
    assert!(d.undo(None, cwd, rel, false).unwrap().is_some(), "the same bytes: history kept");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn first_edits_racing_share_one_document() {
    let root = tmp("race");
    let cwd = root.to_str().unwrap().to_string();
    let d = Arc::new(Designs::default());
    let hs: Vec<_> = (0..8)
        .map(|i| {
            let (d, cwd) = (d.clone(), cwd.clone());
            std::thread::spawn(move || d.apply(None, &cwd, "design/main.coool-design.json", &[json!({ "op": "create", "type": "rect", "id": format!("r{i}") })], "Add", &agent(), None, true).unwrap())
        })
        .collect();
    for h in hs {
        h.join().unwrap();
    }
    let on_disk = Doc::parse(&std::fs::read_to_string(root.join("design/main.coool-design.json")).unwrap()).unwrap();
    assert_eq!(on_disk.nodes.len(), 8, "every first edit landed");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_failed_undo_write_keeps_the_step() {
    use std::os::unix::fs::PermissionsExt;
    let root = tmp("undofail");
    let cwd = root.to_str().unwrap();
    let rel = "design/main.coool-design.json";
    let d = Designs::default();
    d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "rect", "id": "r" })], "Add", &agent(), None, true).unwrap();
    let dir = root.join("design");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let failed = d.undo(None, cwd, rel, false);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(failed.is_err(), "the write failed");
    assert_eq!(d.undo(None, cwd, rel, false).unwrap().unwrap().1, "Add", "the step is still there");
    assert!(d.read(None, cwd, rel).unwrap().0.nodes.is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn measuring_and_reading_never_write() {
    let root = tmp("measure");
    let cwd = root.to_str().unwrap();
    let rel = "design/main.coool-design.json";
    let d = Designs::default();
    d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "text", "id": "t", "text": "Hello" })], "Add", &agent(), None, true).unwrap();
    let before = std::fs::read(root.join(rel)).unwrap();
    d.measure(None, cwd, rel, &BTreeMap::from([("t".to_string(), (61.0, 20.0))])).unwrap();
    d.read(None, cwd, rel).unwrap();
    assert_eq!(std::fs::read(root.join(rel)).unwrap(), before, "the file is untouched");
    assert_eq!(d.read(None, cwd, rel).unwrap().0.nodes["t"].w, 61.0, "the panel's size is used");
    // The next real step writes it.
    d.apply(None, cwd, rel, &[json!({ "op": "update", "id": "t", "x": 4 })], "Move", &agent(), None, false).unwrap();
    assert_eq!(Doc::parse(&std::fs::read_to_string(root.join(rel)).unwrap()).unwrap().nodes["t"].w, 61.0);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn exports_write_both_files_or_neither_and_skip_repository_folders() {
    let root = tmp("export2");
    let doc = coool_core::design::apply(&Doc::default(), &[json!({ "op": "create", "type": "frame", "id": "f", "name": "Card", "w": 100, "h": 50 })], None).unwrap().doc;
    for out in [".GIT/refs/heads", "src/.Git", ".hg", "x/.SVN/y", "node_modules/a", ".jj"] {
        assert!(export(&root, "design/a.coool-design.json", &doc, "f", "svg", Some(out), None).is_err(), "{out}");
    }
    // The CSS name is taken by a folder: the TSX isn't written either.
    std::fs::create_dir_all(root.join("ui/Card.css")).unwrap();
    assert!(export(&root, "design/a.coool-design.json", &doc, "f", "react", Some("ui"), None).is_err());
    assert!(!root.join("ui/Card.tsx").exists(), "neither file");
    std::fs::remove_dir(root.join("ui/Card.css")).unwrap();
    assert_eq!(export(&root, "design/a.coool-design.json", &doc, "f", "react", Some("ui"), None).unwrap(), ["ui/Card.tsx", "ui/Card.css"]);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn helpers_acting_for_a_lead_get_no_design_tools() {
    let root = tmp("helper");
    let devices = Arc::new(Devices::default());
    devices.mcp.set_cwd(5, root.to_str().unwrap());
    let _g = crate::device::gate::acting_as(Some(9));
    let e = crate::device::mcp::call_tool(&devices, 5, "design_read", &json!({})).unwrap_err();
    assert!(e.contains("helper"), "{e}");
    drop(_g);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn jpg_and_pdf_exports_are_real_files() {
    let root = tmp("export-jpg-pdf");
    let cwd = root.to_str().unwrap();
    let d = Designs::default();
    let rel = "design/main.coool-design.json";
    d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "frame", "id": "home", "name": "Card", "w": 300, "h": 200 })], "Add", &agent(), None, true).unwrap();
    let (doc, _) = d.read(None, cwd, rel).unwrap();
    // A minimal JPEG head: SOI, an APP0 segment, then SOF0 with 600 × 400.
    let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC0, 0x00, 0x11, 0x08];
    jpg.extend(400u16.to_be_bytes());
    jpg.extend(600u16.to_be_bytes());
    jpg.extend([3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1, 0xFF, 0xD9]);
    assert_eq!(jpeg_size(&jpg), Some((600, 400)));
    assert_eq!(jpeg_size(b"\x89PNG"), None);
    let b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &jpg);
    assert_eq!(export(&root, rel, &doc, "home", "jpg", None, Some(&b64)).unwrap(), ["design/exports/Card.jpg"]);
    assert_eq!(std::fs::read(root.join("design/exports/Card.jpg")).unwrap(), jpg);
    assert_eq!(export(&root, rel, &doc, "home", "pdf", None, Some(&b64)).unwrap(), ["design/exports/Card.pdf"]);
    let pdf = std::fs::read(root.join("design/exports/Card.pdf")).unwrap();
    let text = String::from_utf8_lossy(&pdf);
    assert!(pdf.starts_with(b"%PDF-1.4") && text.trim_end().ends_with("%%EOF"));
    assert!(text.contains("/MediaBox [0 0 300 200]") && text.contains("/Width 600 /Height 400") && text.contains("/DCTDecode"), "{text}");
    // The xref offsets (in bytes) point at their objects.
    let find = |pat: &[u8]| pdf.windows(pat.len()).position(|w| w == pat).unwrap();
    let xref = find(b"\nxref\n") + 1;
    let tail = String::from_utf8(pdf[xref..].to_vec()).unwrap();
    let start: usize = tail[tail.find("startxref\n").unwrap() + 10..].lines().next().unwrap().parse().unwrap();
    assert_eq!(start, xref);
    for (k, line) in tail.lines().skip(3).take(5).enumerate() {
        let off: usize = line[..10].parse().unwrap();
        assert!(pdf[off..].starts_with(format!("{} 0 obj", k + 1).as_bytes()), "object {}", k + 1);
    }
    let png = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, b"\x89PNG\r\n\x1a\nrest");
    assert!(export(&root, rel, &doc, "home", "pdf", None, Some(&png)).is_err(), "a PDF needs a JPEG");
}

#[test]
fn exports_never_replace_the_persons_own_files_unasked() {
    let root = tmp("export-own");
    let rel = "design/a.coool-design.json";
    let doc = coool_core::design::apply(&Doc::default(), &[json!({ "op": "create", "type": "frame", "id": "f", "name": "App", "w": 100, "h": 50 })], None).unwrap().doc;
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/App.tsx"), "real app").unwrap();
    assert_eq!(export_names(&doc, "f", "react", Some("src")).unwrap(), ["src/App.tsx", "src/App.css"]);
    assert_eq!(export_conflicts(&root, &export_names(&doc, "f", "react", Some("src")).unwrap()), ["src/App.tsx"]);
    let e = export_to(&root, rel, &doc, "f", "react", Some("src"), None, false).unwrap_err();
    assert!(e.contains("src/App.tsx already exists") && e.contains("overwrite"), "{e}");
    assert_eq!(std::fs::read_to_string(root.join("src/App.tsx")).unwrap(), "real app");
    assert!(!root.join("src/App.css").exists(), "nothing written");
    // With overwrite it goes, and from then on the files are design's own: a second export needs no flag.
    assert_eq!(export_to(&root, rel, &doc, "f", "react", Some("src"), None, true).unwrap(), ["src/App.tsx", "src/App.css"]);
    assert!(std::fs::read_to_string(root.join("design/.exports.json")).unwrap().contains("src/App.tsx"));
    assert!(export_to(&root, rel, &doc, "f", "react", Some("src"), None, false).is_ok());
    // design/exports is design's own folder: re-exporting there is always fine.
    std::fs::create_dir_all(root.join("design/exports")).unwrap();
    std::fs::write(root.join("design/exports/App.svg"), "old").unwrap();
    assert!(export_to(&root, rel, &doc, "f", "svg", None, None, false).is_ok());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_watch_reloads_outside_edits_ignores_our_own_writes_and_reports_a_gone_file() {
    let root = tmp("watch");
    let cwd = root.to_str().unwrap();
    let d = Designs::default();
    let rel = "design/main.coool-design.json";
    d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "rect", "id": "r" })], "Add", &agent(), None, true).unwrap();
    let v = d.read(None, cwd, rel).unwrap().1;
    // Our own write: nothing to reload, the history stays.
    assert!(d.check(None, cwd, rel).unwrap());
    assert_eq!(d.read(None, cwd, rel).unwrap().1, v);
    d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "rect", "id": "q" })], "Add", &agent(), None, false).unwrap();
    let v = d.read(None, cwd, rel).unwrap().1;
    // Same bytes written from outside (a touch, a checkout of the same content): no reload.
    std::thread::sleep(std::time::Duration::from_millis(20));
    let same = std::fs::read(root.join(rel)).unwrap();
    std::fs::write(root.join(rel), &same).unwrap();
    assert!(d.check(None, cwd, rel).unwrap());
    assert_eq!(d.read(None, cwd, rel).unwrap().1, v, "same content, same version");
    // A different content: reloaded by the watch alone (no other call), history cut.
    let mut doc = d.read(None, cwd, rel).unwrap().0;
    doc.nodes.get_mut("r").unwrap().w = 411.0;
    std::fs::write(root.join(rel), doc.to_text() + "\n").unwrap();
    assert!(d.check(None, cwd, rel).unwrap());
    let (now, v2) = d.read(None, cwd, rel).unwrap();
    assert_eq!(now.nodes["r"].w, 411.0);
    assert!(v2 > v);
    assert!(d.undo(None, cwd, rel, false).unwrap().is_none());
    // A file that doesn't parse: an error, the open document kept.
    std::fs::write(root.join(rel), "{ nope").unwrap();
    assert!(d.check(None, cwd, rel).is_err());
    // Deleted: reported as gone, no crash; back again: read again.
    std::fs::remove_file(root.join(rel)).unwrap();
    assert!(!d.check(None, cwd, rel).unwrap());
    assert!(!d.check(None, cwd, rel).unwrap());
    doc.nodes.get_mut("r").unwrap().w = 55.0;
    std::fs::write(root.join(rel), doc.to_text() + "\n").unwrap();
    assert!(d.check(None, cwd, rel).unwrap());
    assert_eq!(d.read(None, cwd, rel).unwrap().0.nodes["r"].w, 55.0);
    let _ = std::fs::remove_dir_all(&root);
}
