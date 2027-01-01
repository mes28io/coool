//! The 3D panel's page: the engine's viewport page (`<url>?embed=1&theme=dark|light&hide=render,blender`) in a native child webview of
//! the main window, laid over the panel's body exactly as the Browser panel lays its pages (browser.rs), without any
//! browser chrome. Labels `view3d-<n>`.
//!
//! The panel's content area has two possible implementations (APP_SPEC "3D panel (Davids View)"):
//! 1. **This webview** on the embed URL (built): the engine streams Blender's viewport into its own page.
//! 2. **A native surface** (planned on the Davids side: `davids view --native-parent <NSView handle>`, wgpu drawing
//!    straight into a view coool owns, no video encode / decode). coool's side would be the same as here: an NSView
//!    added to the main window's content view, positioned from the same `bounds` calls (CSS pixels of the main
//!    window, `visible` false under overlays), its handle passed to the engine at start. Nothing of it is built yet:
//!    the frontend's surface switch (`lib/view3d.ts` `Surface`) has only `"webview"`.
//!
//! Isolation: the label is in no capability (only the `main` webview is), the page is a remote origin (refused every
//! command), it may only navigate within the engine's own origin (`http://127.0.0.1:<port>`), new windows and
//! downloads are refused, and its data store is non-persistent.
//!
//! Messages: the page posts `{type: "ready" | "selection" | "pins" | "stats", …}` with `window.parent.postMessage`
//! (in a top-level page `parent` is the page's own window). coool listens in its own content world (the page can't
//! see or patch the listener) from the moment the page has loaded, and the panel reads the queue while it shows
//! ([`view3d_view_messages`]); nothing runs while it is hidden.

use serde_json::Value;
use std::sync::atomic::{AtomicU32, Ordering};
#[cfg(target_os = "macos")]
use std::time::Duration;
use tauri::webview::{PageLoadEvent, Url, WebviewBuilder};
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, Webview};

pub const PREFIX: &str = "view3d-";
/// Goes up with every [`close_all`]: a page still being made then belongs to an app page that is gone.
static ROUND: AtomicU32 = AtomicU32::new(0);
static NEXT: AtomicU32 = AtomicU32::new(0);
/// Messages kept between two reads (the panel reads several times a second while it shows).
const QUEUE_MAX: usize = 200;

#[derive(serde::Deserialize, Clone, Copy, Debug)]
pub struct Bounds {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    visible: bool,
}

/// The engine's page: http on the loopback interface only.
pub fn engine_url(url: &str) -> Option<Url> {
    let u = Url::parse(url.trim()).ok()?;
    let local = matches!(u.host_str(), Some("127.0.0.1") | Some("localhost") | Some("[::1]"));
    (u.scheme() == "http" && local && u.username().is_empty() && u.password().is_none()).then_some(u)
}

/// `url` with `embed=1`, the theme and `hide=render,blender` added (replacing any the engine put there). `hide`: in
/// coool's panel the page's toolbar has no Render and no Open in Blender (the chat's agent does both when asked).
pub fn embed_url(url: &Url, theme: &str) -> Url {
    let mut u = url.clone();
    let kept: Vec<(String, String)> = u.query_pairs().filter(|(k, _)| k != "embed" && k != "theme" && k != "hide").map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
    {
        let mut q = u.query_pairs_mut();
        q.clear();
        for (k, v) in &kept {
            q.append_pair(k, v);
        }
        q.append_pair("embed", "1");
        q.append_pair("theme", if theme == "light" { "light" } else { "dark" });
        q.append_pair("hide", "render,blender");
    }
    u
}

/// A navigation the page may make: within the engine's origin, or frames with no privilege.
fn navigable(u: &Url, origin: &str) -> bool {
    match u.scheme() {
        "about" | "blob" | "data" => true,
        _ => u.origin().ascii_serialization() == origin,
    }
}

fn view(app: &AppHandle, id: &str) -> Result<Webview, String> {
    if !id.starts_with(PREFIX) {
        return Err("not a 3D panel page".into());
    }
    app.get_webview(id).ok_or_else(|| "the 3D page closed".into())
}

/// Installs coool's message listener (once per page) and returns the messages queued since the last read, as JSON.
const DRAIN: &str = r##"(() => {
  const w = window;
  if (!w.__coool3d) {
    w.__coool3d = { q: [] };
    addEventListener("message", (e) => {
      if (e.origin !== location.origin) return;
      const d = e.data;
      if (!d || typeof d !== "object" || typeof d.type !== "string") return;
      let s;
      try { s = JSON.stringify(d); } catch { return; }
      if (s.length > 65536) return;
      const q = w.__coool3d.q;
      // Full: the newest message always stays. The oldest of its own type goes (a selection / pins / stats message
      // replaces the earlier one), else the oldest of all.
      if (q.length >= QUEUE_MAX) { const i = q.findIndex((x) => x[0] === d.type); q.splice(i < 0 ? 0 : i, 1); }
      q.push([d.type, s]);
    });
  }
  if (!w.__coool3d.blender) {
    // The page's "Open in Blender" asks the engine to run `open -a`, which the wall forbids (it would launch any app
    // outside the sandbox). The click still reaches the engine (it saves and pauses autosave); coool opens the file.
    w.__coool3d.blender = true;
    addEventListener("click", (e) => {
      const el = e.target && e.target.closest ? e.target.closest("#btnBlender, #mBlender") : null;
      if (el && e.isTrusted) w.__coool3d.q.push(["open-blender", '{"type":"open-blender"}']);
    }, true);
  }
  const q = w.__coool3d.q;
  w.__coool3d.q = [];
  return "[" + q.map((x) => x[1]).join(",") + "]";
})()"##;

fn drain_js() -> String {
    DRAIN.replace("QUEUE_MAX", &QUEUE_MAX.to_string())
}

#[cfg(target_os = "macos")]
fn listen(w: &Webview) {
    let js = drain_js();
    let _ = w.with_webview(move |pw| crate::browser::native::eval_isolated(pw.inner(), &js, |_| {}));
}

#[cfg(not(target_os = "macos"))]
fn listen(_w: &Webview) {}

/// Opens the engine's page at `bounds` (CSS pixels of the main window); returns its id.
#[tauri::command(async)]
pub fn view3d_view_open(app: AppHandle, url: String, theme: String, bounds: Bounds) -> Result<String, String> {
    let base = engine_url(&url).ok_or("the 3D engine's page must be http on 127.0.0.1")?;
    let origin = base.origin().ascii_serialization();
    let url = embed_url(&base, &theme);
    let round = ROUND.load(Ordering::SeqCst);
    let window = app.get_window("main").ok_or("no window")?;
    let id = format!("{PREFIX}{}", NEXT.fetch_add(1, Ordering::SeqCst) + 1);
    let builder = WebviewBuilder::new(&id, tauri::WebviewUrl::External(url))
        .accept_first_mouse(true)
        .focused(false)
        .incognito(true)
        .on_navigation(move |u| navigable(u, &origin))
        .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
        .on_download(|_, _| false)
        .on_page_load(|w, p| {
            if matches!(p.event(), PageLoadEvent::Finished) {
                listen(&w);
            }
        });
    let w = window.add_child(builder, LogicalPosition::new(bounds.x, bounds.y), LogicalSize::new(bounds.w.max(1.0), bounds.h.max(1.0))).map_err(|e| e.to_string())?;
    if ROUND.load(Ordering::SeqCst) != round {
        let _ = w.close();
        return Err("the window was loaded again".into());
    }
    if !bounds.visible {
        let _ = w.hide();
    }
    // The page never takes the keyboard from the composer (it may open by itself on an agent's call).
    crate::browser::focus_app(&app);
    Ok(id)
}

/// Moves / resizes / shows / hides the page to follow its panel.
#[tauri::command(async)]
pub fn view3d_view_bounds(app: AppHandle, id: String, bounds: Bounds) -> Result<(), String> {
    let w = view(&app, &id)?;
    if bounds.visible {
        w.set_bounds(crate::browser::rect(bounds.x, bounds.y, bounds.w, bounds.h)).map_err(|e| e.to_string())?;
        w.show().map_err(|e| e.to_string())
    } else {
        w.hide().map_err(|e| e.to_string())?;
        crate::browser::focus_app(&app);
        Ok(())
    }
}

/// Loads the page again (the engine restarted on another port, or the person asked).
#[tauri::command(async)]
pub fn view3d_view_navigate(app: AppHandle, id: String, url: String, theme: String) -> Result<(), String> {
    let w = view(&app, &id)?;
    let base = engine_url(&url).ok_or("the 3D engine's page must be http on 127.0.0.1")?;
    w.navigate(embed_url(&base, &theme)).map_err(|e| e.to_string())
}

/// Closes every 3D page (the app's own page is being loaded again and places new ones).
pub fn close_all(app: &AppHandle) {
    ROUND.fetch_add(1, Ordering::SeqCst);
    let pages: Vec<Webview> = app.webviews().into_iter().filter(|(id, _)| id.starts_with(PREFIX)).map(|(_, w)| w).collect();
    if !pages.is_empty() {
        std::thread::spawn(move || pages.iter().for_each(|w| drop(w.close())));
    }
}

#[tauri::command(async)]
pub fn view3d_view_close(app: AppHandle, id: String) -> Result<(), String> {
    let w = view(&app, &id)?;
    w.close().map_err(|e| e.to_string())?;
    crate::browser::focus_app(&app);
    Ok(())
}

/// The messages the page posted since the last read (`selection`, `pins`, `stats`, `ready`), oldest first.
#[tauri::command(async)]
pub fn view3d_view_messages(app: AppHandle, id: String) -> Result<Vec<Value>, String> {
    let w = view(&app, &id)?;
    read(&w)
}

#[cfg(target_os = "macos")]
fn read(w: &Webview) -> Result<Vec<Value>, String> {
    let js = drain_js();
    let (tx, rx) = std::sync::mpsc::channel();
    w.with_webview(move |pw| {
        crate::browser::native::eval_isolated(pw.inner(), &js, move |r| {
            let _ = tx.send(r);
        })
    })
    .map_err(|e| e.to_string())?;
    let s = rx.recv_timeout(Duration::from_secs(3)).map_err(|_| "the 3D page didn't answer within 3 s".to_string())??;
    parse_messages(&s)
}

#[cfg(not(target_os = "macos"))]
fn read(_w: &Webview) -> Result<Vec<Value>, String> {
    Ok(Vec::new())
}

/// The drained queue: only objects with a string `type`.
pub fn parse_messages(s: &str) -> Result<Vec<Value>, String> {
    let v: Value = serde_json::from_str(s).map_err(|_| format!("unexpected answer from the 3D page: {}", s.chars().take(120).collect::<String>()))?;
    Ok(v.as_array().map(|a| a.iter().filter(|m| m["type"].is_string()).cloned().collect()).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_engine_on_loopback() {
        assert!(engine_url("http://127.0.0.1:4321/").is_some());
        assert!(engine_url("http://localhost:4321/view").is_some());
        for bad in ["https://127.0.0.1:1/", "http://example.com/", "http://u:p@127.0.0.1:1/", "file:///etc/passwd", "http://127.0.0.2/", "javascript:1"] {
            assert!(engine_url(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn embed_and_theme_in_the_query() {
        let u = Url::parse("http://127.0.0.1:9/?session=a&theme=light").unwrap();
        assert_eq!(embed_url(&u, "dark").as_str(), "http://127.0.0.1:9/?session=a&embed=1&theme=dark&hide=render%2Cblender");
        assert_eq!(embed_url(&Url::parse("http://127.0.0.1:9/").unwrap(), "light").as_str(), "http://127.0.0.1:9/?embed=1&theme=light&hide=render%2Cblender");
    }

    #[test]
    fn navigation_stays_on_the_engine() {
        let o = "http://127.0.0.1:9";
        assert!(navigable(&Url::parse("http://127.0.0.1:9/x?y").unwrap(), o));
        assert!(navigable(&Url::parse("about:blank").unwrap(), o));
        assert!(!navigable(&Url::parse("http://127.0.0.1:10/").unwrap(), o));
        assert!(!navigable(&Url::parse("https://evil.example/").unwrap(), o));
        assert!(!navigable(&Url::parse("file:///tmp/x").unwrap(), o));
    }

    #[test]
    fn messages_need_a_type() {
        let m = parse_messages(r#"[{"type":"selection","objects":[]},{"x":1},{"type":3},{"type":"pins","pins":[]}]"#).unwrap();
        assert_eq!(m.len(), 2);
        assert!(parse_messages("nope").is_err());
        // Full queue: the oldest of the same type goes, never the new message.
        assert!(drain_js().contains(">= 200") && drain_js().contains("q.push([d.type, s])"));
    }
}
