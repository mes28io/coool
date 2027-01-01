//! The in-app browser: web pages (claude.ai artifact links, links in chat) shown in the right panel, in a native
//! child webview of the main window laid exactly over the panel's content area (APP_SPEC "Browser panel").
//!
//! A child webview rather than an iframe: claude.ai (like most sites) refuses to be framed, and its pages need the
//! person's own claude.ai login, which they type into this webview once. Its cookies live in a data store of its
//! own (macOS 14+: a WebKit data store with a fixed identifier; elsewhere a `browser` folder in coool's data dir),
//! never the app's, and coool never reads them.
//!
//! Isolation (it shows remote content):
//! - Its label (`browser-<n>`) is in no capability (capabilities/default.json names the `main` webview, not the
//!   window, so child webviews of `main` inherit nothing), and its pages are remote origins, which Tauri refuses
//!   every command and plugin call unless a capability lists that origin under `remote`. None does.
//! - It only ever shows http(s) pages: the commands take nothing else, and navigations the page starts to any other
//!   scheme (`file:`, `javascript:`, `tauri:`, `ipc:`, `coool-artifact:`, app links …) or to the app's own origin
//!   (the dev server in `tauri dev`) are cancelled. `about:`, `blob:` and `data:` frames are allowed (they inherit
//!   or get an opaque origin, nothing local). Downloads are refused.
//! - New windows a page asks for ([`new_window_kind`]): a link with `target=_blank` or a `window.open` without a size
//!   or position opens as a new tab of the panel (`browser-new-tab` to the app; the page gets no window back).
//!   `window.open` with a size or position (sign-in pop-ups, such as Google's) opens a small window of its own
//!   ([`open_popup`], labels `popup-<n>`), as in Safari: built from the configuration WebKit hands the UI delegate,
//!   so the pop-up shares the panel's data store and its page keeps `window.opener` (it posts its result back to the
//!   opener and closes itself). Same rules as the panel: no capability names them, http(s) only, downloads refused,
//!   desktop Safari user agent. They close with their opener webview (and with the main window).
//! - "Open in default browser" opens what the webview shows, re-validated, from Rust ([`browser_open_external`]);
//!   the opener plugin's JS scope stays `https://claude.ai/*`.
//! - The chat's agent drives these pages through the `browser_*` tools (device/web.rs): coool's own page script in a
//!   content world of its own ([`native::eval_isolated`]) and snapshots ([`native::snapshot_jpeg`]); nothing a page
//!   can call, and the agent can't run scripts of its own.

use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::webview::{NewWindowFeatures, NewWindowResponse, PageLoadEvent, Url, WebviewBuilder};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Rect, Webview, WebviewWindow, WebviewWindowBuilder, WindowEvent};

/// Child webview labels start with this.
pub const PREFIX: &str = "browser-";
/// Pop-up windows opened by a browser page (window and webview share the label).
pub const POPUP_PREFIX: &str = "popup-";
/// A pop-up's size when the page asks for none (window.open's `width` / `height` features win).
const POPUP_SIZE: (f64, f64) = (500.0, 650.0);
/// The WebKit data store of the in-app browser (macOS 14+): 16 bytes read as a UUID, fixed so logins persist.
const DATA_STORE: [u8; 16] = *b"coool-browser-v1";
/// At most this many pages stay alive (hidden) across panels; the least recently shown one is closed beyond it.
const MAX_ALIVE: usize = 4;
/// A desktop Safari user agent: WebKit's default one lacks the `Version/… Safari/…` part, and some sign-in pages
/// refuse what looks like an embedded view.
#[cfg(target_os = "macos")]
const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";

#[derive(Default)]
struct Live {
    /// When the person last saw it or an agent last used it ([`Browsers::clock`]).
    used: u32,
    visible: bool,
    /// An agent's last action on it.
    acted: Option<Instant>,
    /// An agent's last click, key or navigation on it: what can open a window (looking at the page can't).
    poked: Option<Instant>,
    /// Not on screen but awake (see [`park`]).
    parked: bool,
    /// A thread watches the parked page ([`park`]).
    watched: bool,
    // Each Page holds a clone until its action and settle finish.
    pin: Arc<()>,
    /// Held the same way, only while an agent's tool uses the page (the phone's mirror and placing it pin it too).
    acting: Arc<()>,
}

/// A page held against eviction, and marked as in an agent's hands when an agent holds it.
#[derive(Clone)]
pub(crate) struct Hold {
    _pin: Arc<()>,
    _acting: Option<Arc<()>>,
}

fn victim(alive: &HashMap<String, Live>) -> Option<String> {
    alive.iter().filter(|(_, v)| !v.visible && Arc::strong_count(&v.pin) == 1).min_by_key(|(_, v)| v.used).map(|(k, _)| k.clone())
}

/// How long a page an agent used stays awake off screen after its last action.
const AWAKE: Duration = Duration::from_secs(30);

impl Live {
    fn awake(&self) -> bool {
        Arc::strong_count(&self.acting) > 1 || self.acted.is_some_and(|t| t.elapsed() < AWAKE)
    }
    /// Whether a window the page opens now is the agent's doing: it just clicked, typed or navigated there, or
    /// nobody sees the page. Whose tab it is says nothing: the person signs in and follows links in the agent's too.
    fn agent_acting(&self) -> bool {
        !self.visible || self.poked.is_some_and(|t| t.elapsed() < Duration::from_secs(3))
    }
}

#[derive(Default)]
pub struct Browsers {
    next: AtomicU32,
    /// Goes up with every [`close_all`]: a page still being made then belongs to an app page that is gone.
    round: AtomicU32,
    /// Taken around showing, hiding and parking a page, so an agent's park never moves a page the person just opened.
    /// Never taken on the main thread (the calls inside wait for it).
    placing: Mutex<()>,
    /// The live pages, for [`MAX_ALIVE`].
    alive: Mutex<HashMap<String, Live>>,
    clock: AtomicU32,
    /// The app's own http origin in `tauri dev` (the dev server); never loaded in a browser webview.
    app_origin: Mutex<Option<String>>,
    /// Self-test only: what each webview was last told (visible, bounds), for checking it tracks the panel.
    pub(crate) placed: Mutex<HashMap<String, (bool, [f64; 4])>>,
    /// Open pop-up windows: label -> the label of the webview that opened it (a browser webview or a pop-up).
    pub(crate) popups: Mutex<HashMap<String, String>>,
    next_popup: AtomicU32,
}

impl Browsers {
    /// Holds the page against eviction while the clone lives.
    pub(crate) fn pin(&self, id: &str) -> Option<Hold> {
        self.alive.lock().unwrap().get(id).map(|v| Hold { _pin: v.pin.clone(), _acting: None })
    }

    pub fn set_app_origin(&self, url: Option<&Url>) {
        *self.app_origin.lock().unwrap() = url.filter(|u| matches!(u.scheme(), "http" | "https")).map(|u| u.origin().ascii_serialization());
    }

    pub(crate) fn app_origin(&self) -> Option<String> {
        self.app_origin.lock().unwrap().clone()
    }
}

/// A URL the browser may be asked to load: http(s) with a host, no credentials, not the app's own origin, not a
/// Tauri custom-protocol host (`*.localhost` subdomains, how custom schemes are served on Windows/Android).
pub fn loadable(url: &str, app_origin: Option<&str>) -> Option<Url> {
    if url.len() > 16384 {
        return None;
    }
    let u = Url::parse(url.trim()).ok()?;
    if !matches!(u.scheme(), "http" | "https") || !u.username().is_empty() || u.password().is_some() {
        return None;
    }
    let host = u.host_str()?.to_ascii_lowercase();
    if host.ends_with(".localhost") {
        return None;
    }
    if app_origin.is_some_and(|o| u.origin().ascii_serialization() == o) {
        return None;
    }
    Some(u)
}

/// A navigation a page may start: anything [`loadable`], plus frames that carry no local privilege.
fn navigable(url: &Url, app_origin: Option<&str>) -> bool {
    match url.scheme() {
        "about" | "blob" | "data" => true,
        "http" | "https" => loadable(url.as_str(), app_origin).is_some(),
        _ => false,
    }
}

#[derive(Serialize, Clone, Default)]
pub struct BrowserState {
    id: String,
    pub(crate) url: String,
    pub(crate) title: String,
    pub(crate) loading: bool,
    can_back: bool,
    can_forward: bool,
}

/// Sends the page's state to the app's own webview only.
fn report(w: &Webview, fallback_url: Option<&Url>, loading: Option<bool>) {
    let id = w.label().to_string();
    let app = w.app_handle().clone();
    #[cfg(target_os = "macos")]
    {
        let _ = w.with_webview(move |pw| {
            let s = native::state(pw.inner(), id);
            let _ = app.emit_to("main", "browser-state", BrowserState { loading: loading.unwrap_or(s.loading), ..s });
        });
    }
    #[cfg(not(target_os = "macos"))]
    {
        let s = BrowserState { id, url: fallback_url.map(|u| u.to_string()).unwrap_or_default(), loading: loading.unwrap_or(false), can_back: true, can_forward: true, ..Default::default() };
        let _ = app.emit_to("main", "browser-state", s);
    }
    #[cfg(target_os = "macos")]
    let _ = fallback_url;
}

pub(crate) fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect { position: LogicalPosition::new(x, y).into(), size: LogicalSize::new(w.max(1.0), h.max(1.0)).into() }
}

fn browser(app: &AppHandle, id: &str) -> Result<Webview, String> {
    if !id.starts_with(PREFIX) {
        return Err("not a browser webview".into());
    }
    app.get_webview(id).ok_or_else(|| "no such browser".into())
}

/// Gives the keyboard back to the app (a hidden webview can keep first responder). Only while coool's window is the
/// focused one: an agent's tab switch must not pull the person away from another app.
pub(crate) fn focus_app(app: &AppHandle) {
    if !app.get_window("main").is_some_and(|w| w.is_focused().unwrap_or(false)) {
        return;
    }
    if let Some(m) = app.get_webview("main") {
        let _ = m.set_focus();
    }
}

#[derive(serde::Deserialize, Clone, Copy)]
pub struct Bounds {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    visible: bool,
    #[serde(default)]
    agent: bool,
}

/// Opens `url` in a new browser webview at `bounds` (CSS pixels of the main window); returns its id.
#[tauri::command(async)]
pub fn browser_open(app: AppHandle, url: String, bounds: Bounds) -> Result<String, String> {
    let st = app.state::<std::sync::Arc<crate::Core>>();
    let b = &st.browsers;
    let round = b.round.load(Ordering::SeqCst);
    let origin = b.app_origin();
    let url = loadable(&url, origin.as_deref()).ok_or("only http and https pages open here")?;
    let window = app.get_window("main").ok_or("no window")?;
    let id = format!("{PREFIX}{}", b.next.fetch_add(1, Ordering::SeqCst) + 1);
    let nav_origin = origin.clone();
    let mut builder = WebviewBuilder::new(&id, tauri::WebviewUrl::External(url))
        .accept_first_mouse(true)
        .focused(false)
        .background_throttling(tauri::utils::config::BackgroundThrottlingPolicy::Disabled)
        .on_navigation(move |u| navigable(u, nav_origin.as_deref()))
        .on_new_window(popup_handler(&app, &id, origin))
        .on_download(|_, _| false)
        .on_page_load(|w, p| {
            report(&w, Some(p.url()), Some(matches!(p.event(), PageLoadEvent::Started)));
            // Listen before the first tool call, including on pages the person opened.
            #[cfg(target_os = "macos")]
            let _ = w.with_webview(|pw| native::eval_isolated(pw.inner(), &format!(r#"{}({{"op":"busy"}})"#, crate::device::web::LIB), |_| {}));
        })
        .on_document_title_changed(|w, _| report(&w, None, None));
    if st.selftest.is_some() {
        // Self-test pages never touch the person's browser profile.
        builder = builder.incognito(true);
    } else {
        builder = builder.data_store_identifier(DATA_STORE);
        #[cfg(not(target_os = "macos"))]
        if let Ok(d) = app.path().app_local_data_dir() {
            builder = builder.data_directory(d.join("browser"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        builder = builder.user_agent(USER_AGENT);
    }
    // Reserve before creating. Never hold the map lock across a main-thread call.
    let old = {
        let mut alive = b.alive.lock().unwrap();
        let old = if alive.len() >= MAX_ALIVE {
            let old = victim(&alive).ok_or("all four browser views are visible or busy, try again shortly")?;
            alive.remove(&old);
            Some(old)
        } else {
            None
        };
        alive.insert(id.clone(), Live { visible: true, used: b.clock.fetch_add(1, Ordering::SeqCst), acted: bounds.agent.then(Instant::now), ..Default::default() });
        old
    };
    if let Some(old) = old {
        b.placed.lock().unwrap().remove(&old);
        close_popups(&app, &old);
        if let Some(w) = app.get_webview(&old) {
            let _ = w.close();
        }
        let _ = app.emit_to("main", "browser-closed", &old);
    }
    // add_child initially shows even a background page. Keep it outside hit testing until hidden.
    let x = if bounds.visible { bounds.x } else { -bounds.w.max(1.0) - 100.0 };
    let w = window.add_child(builder, LogicalPosition::new(x, bounds.y), LogicalSize::new(bounds.w.max(1.0), bounds.h.max(1.0))).map_err(|e| {
        b.alive.lock().unwrap().remove(&id);
        e.to_string()
    })?;
    if b.round.load(Ordering::SeqCst) != round {
        b.alive.lock().unwrap().remove(&id);
        let _ = w.close();
        return Err("the window was loaded again".into());
    }
    // Before any pop-up exists (see native::install_close_hook).
    #[cfg(target_os = "macos")]
    {
        let a = app.clone();
        let _ = w.with_webview(move |pw| native::install_close_hook(&a, pw.inner()));
    }
    let _placing = b.placing.lock().unwrap();
    if !bounds.visible {
        let off = if bounds.agent { park(&app, &w, &id) } else { w.hide().map_err(|e| e.to_string()) };
        if let Err(e) = off {
            b.alive.lock().unwrap().remove(&id);
            let _ = w.close();
            return Err(e);
        }
    }
    note(&app, &id, bounds);
    Ok(id)
}

fn note(app: &AppHandle, id: &str, bounds: Bounds) {
    let st = app.state::<std::sync::Arc<crate::Core>>();
    let b = &st.browsers;
    let mut alive = b.alive.lock().unwrap();
    let Some(v) = alive.get_mut(id) else { return };
    v.visible = bounds.visible;
    if bounds.visible {
        v.used = b.clock.fetch_add(1, Ordering::SeqCst);
        v.parked = false;
    }
    b.placed.lock().unwrap().insert(id.to_string(), (bounds.visible, [bounds.x, bounds.y, bounds.w, bounds.h]));
}

/// Keeps a page nobody looks at awake for an agent: just outside the window instead of hidden. WebKit stops animation
/// frames (and says `document.hidden`) in a hidden view, so a page that fades its content in would stay half drawn for
/// the agent. It is hidden like any other once the agent has left it alone for [`AWAKE`]. The caller holds `placing`.
fn park(app: &AppHandle, w: &Webview, id: &str) -> Result<(), String> {
    release_keyboard(w);
    w.set_position(LogicalPosition::new(-20_000.0, 0.0)).map_err(|e| e.to_string())?;
    w.show().map_err(|e| e.to_string())?;
    let core = app.state::<Arc<crate::Core>>().inner().clone();
    let first = core.browsers.alive.lock().unwrap().get_mut(id).is_some_and(|v| {
        v.parked = true;
        !std::mem::replace(&mut v.watched, true)
    });
    if first {
        let (app, id) = (app.clone(), id.to_string());
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(5));
                let b = &core.browsers;
                let _placing = b.placing.lock().unwrap();
                {
                    let mut alive = b.alive.lock().unwrap();
                    let Some(v) = alive.get_mut(&id) else { return };
                    if !v.parked {
                        v.watched = false;
                        return;
                    }
                    if v.awake() {
                        continue;
                    }
                    v.parked = false;
                    v.watched = false;
                }
                if let Some(w) = app.get_webview(&id) {
                    let _ = w.hide();
                }
                return;
            }
        });
    }
    Ok(())
}

/// An agent is about to click, type or navigate on this page.
pub(crate) fn poke(app: &AppHandle, id: &str) {
    if let Some(v) = app.state::<Arc<crate::Core>>().browsers.alive.lock().unwrap().get_mut(id) {
        v.poked = Some(Instant::now());
    }
}

/// An agent is about to use this page: keeps it (against eviction while the clone lives, and as recently used after),
/// and wakes it when it is hidden.
pub(crate) fn act_on(app: &AppHandle, id: &str) -> Option<Hold> {
    let st = app.state::<Arc<crate::Core>>();
    let b = &st.browsers;
    let (pin, asleep) = {
        let mut alive = b.alive.lock().unwrap();
        let v = alive.get_mut(id)?;
        v.used = b.clock.fetch_add(1, Ordering::SeqCst);
        v.acted = Some(Instant::now());
        (Hold { _pin: v.pin.clone(), _acting: Some(v.acting.clone()) }, !v.visible && !v.parked)
    };
    if asleep {
        let _placing = b.placing.lock().unwrap();
        // The person may have opened it while this waited.
        let still = b.alive.lock().unwrap().get(id).is_some_and(|v| !v.visible && !v.parked);
        if still && let Some(w) = app.get_webview(id) {
            let _ = park(app, &w, id);
        }
    }
    Some(pin)
}

// Closing a background view must leave the responder in the other view alone.
fn release_keyboard(w: &Webview) {
    #[cfg(target_os = "macos")]
    {
        let app = w.app_handle().clone();
        let _ = w.with_webview(move |pw| {
            use objc2::{msg_send, runtime::AnyObject};
            // SAFETY: main thread getters on the live view and its window.
            unsafe {
                let view = pw.inner() as *mut AnyObject;
                let win: *mut AnyObject = msg_send![&*view, window];
                if !win.is_null() {
                    let first: *mut AnyObject = msg_send![&*win, firstResponder];
                    if first == view {
                        focus_app(&app);
                    }
                }
            }
        });
    }
}

/// Moves / resizes / shows / hides a browser webview to follow its panel.
#[tauri::command(async)]
pub fn browser_bounds(app: AppHandle, id: String, bounds: Bounds) -> Result<(), String> {
    let w = browser(&app, &id)?;
    let st = app.state::<Arc<crate::Core>>();
    let _placing = st.browsers.placing.lock().unwrap();
    // Read and held in one go: an opening page can't take this one's place in between.
    let (awake, _pin) = st.browsers.alive.lock().unwrap().get(&id).map(|v| (v.awake(), v.pin.clone())).ok_or("browser closed")?;
    if bounds.visible {
        w.set_bounds(rect(bounds.x, bounds.y, bounds.w, bounds.h)).map_err(|e| e.to_string())?;
        w.show().map_err(|e| e.to_string())?;
    } else if awake {
        park(&app, &w, &id)?;
    } else {
        release_keyboard(&w);
        w.hide().map_err(|e| e.to_string())?;
    }
    note(&app, &id, bounds);
    Ok(())
}

#[tauri::command(async)]
pub fn browser_navigate(app: AppHandle, id: String, url: String) -> Result<(), String> {
    let w = browser(&app, &id)?;
    let origin = app.state::<std::sync::Arc<crate::Core>>().browsers.app_origin();
    let url = loadable(&url, origin.as_deref()).ok_or("only http and https pages open here")?;
    w.navigate(url).map_err(|e| e.to_string())
}

/// `back`, `forward`, `reload` or `stop`.
#[tauri::command(async)]
pub fn browser_go(app: AppHandle, id: String, action: String) -> Result<(), String> {
    let w = browser(&app, &id)?;
    if action == "reload" {
        return w.reload().map_err(|e| e.to_string());
    }
    #[cfg(target_os = "macos")]
    {
        let wv = w.clone();
        w.with_webview(move |pw| {
            native::go(pw.inner(), &action);
            report(&wv, None, None);
        })
        .map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let js = match action.as_str() {
            "back" => "history.back()",
            "forward" => "history.forward()",
            "stop" => "window.stop()",
            _ => return Err("unknown action".into()),
        };
        w.eval(js).map_err(|e| e.to_string())
    }
}

/// The page's current state (also pushed as `browser-state` on loads and title changes; polled for in-page
/// navigations, which announce nothing).
#[tauri::command(async)]
pub fn browser_poll(app: AppHandle, id: String) -> Result<(), String> {
    let w = browser(&app, &id)?;
    report(&w, w.url().ok().as_ref(), None);
    Ok(())
}

#[tauri::command(async)]
pub fn browser_close(app: AppHandle, id: String) -> Result<(), String> {
    let w = browser(&app, &id)?;
    let st = app.state::<std::sync::Arc<crate::Core>>();
    st.browsers.alive.lock().unwrap().remove(&id);
    st.browsers.placed.lock().unwrap().remove(&id);
    close_popups(&app, &id);
    release_keyboard(&w);
    w.close().map_err(|e| e.to_string())?;
    Ok(())
}

/// Closes every browser page (the app's own page is being loaded again and places new ones). Which ones is settled now;
/// closing them doesn't hold the caller, which is on the main thread.
pub fn close_all(app: &AppHandle) {
    let st = app.state::<std::sync::Arc<crate::Core>>();
    st.browsers.round.fetch_add(1, Ordering::SeqCst);
    let ids: Vec<String> = st.browsers.alive.lock().unwrap_or_else(|e| e.into_inner()).drain().map(|(id, _)| id).collect();
    st.browsers.placed.lock().unwrap_or_else(|e| e.into_inner()).clear();
    if ids.is_empty() {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        for id in ids {
            close_popups(&app, &id);
            if let Some(w) = app.get_webview(&id) {
                let _ = w.close();
            }
        }
    });
}

// ---------- pop-ups ----------

/// What a page's request for a new window becomes.
#[derive(Debug, PartialEq, Eq)]
enum NewWindow {
    /// A new tab in the panel: `target=_blank` links and a bare `window.open(url)` (WebKit passes no size and no
    /// position). The page gets no window back (`window.open` returns null).
    Tab,
    /// A pop-up window that keeps `window.opener`: `window.open` with `width`+`height` or `left`+`top` (sign-in
    /// pop-ups), or of a page that is not http(s) yet (`window.open()` / `about:blank`, which the opener then
    /// scripts or navigates).
    Popup,
    Deny,
}

/// The rule (APP_SPEC "Pop-ups and new tabs"). `sized`: WebKit's window features carry a size or a position.
fn new_window_kind(url: &Url, app_origin: Option<&str>, sized: bool) -> NewWindow {
    if !navigable(url, app_origin) {
        NewWindow::Deny
    } else if !sized && loadable(url.as_str(), app_origin).is_some() {
        NewWindow::Tab
    } else {
        NewWindow::Popup
    }
}

#[derive(Serialize, Clone)]
struct NewTab {
    /// The panel webview the tab opens next to.
    id: String,
    url: String,
    agent: bool,
}

/// The panel webview a webview or pop-up belongs to (a pop-up's opener, up the chain).
fn root_browser(app: &AppHandle, label: &str) -> Option<String> {
    let popups = app.state::<std::sync::Arc<crate::Core>>().browsers.popups.lock().unwrap().clone();
    let mut l = label.to_string();
    for _ in 0..32 {
        if l.starts_with(PREFIX) {
            return Some(l);
        }
        l = popups.get(&l)?.clone();
    }
    None
}

/// The new-window handler of a browser webview or pop-up labelled `opener` (see [`NewWindow`]).
fn popup_handler(app: &AppHandle, opener: &str, origin: Option<String>) -> impl Fn(Url, NewWindowFeatures) -> NewWindowResponse<tauri::Wry> + Send + 'static {
    let app = app.clone();
    let opener = opener.to_string();
    move |u, features| {
        let Some(id) = root_browser(&app, &opener) else { return NewWindowResponse::Deny };
        let background = {
            let st = app.state::<Arc<crate::Core>>();
            let alive = st.browsers.alive.lock().unwrap();
            alive.get(&id).is_none_or(Live::agent_acting)
        };
        match new_window_kind(&u, origin.as_deref(), features.size().is_some() || features.position().is_some()) {
            NewWindow::Deny => NewWindowResponse::Deny,
            NewWindow::Popup if background && loadable(u.as_str(), origin.as_deref()).is_none() => NewWindowResponse::Deny,
            NewWindow::Tab | NewWindow::Popup if background => {
                let _ = app.emit_to("main", "browser-new-tab", NewTab { id, url: u.to_string(), agent: true });
                NewWindowResponse::Deny
            }
            NewWindow::Tab => {
                let _ = app.emit_to("main", "browser-new-tab", NewTab { id, url: u.to_string(), agent: false });
                NewWindowResponse::Deny
            }
            NewWindow::Popup => match open_popup(&app, &opener, origin.clone(), &u, features) {
                Ok(window) => NewWindowResponse::Create { window },
                Err(e) => {
                    eprintln!("coool: pop-up refused: {e}");
                    NewWindowResponse::Deny
                }
            },
        }
    }
}

/// Builds the pop-up window for a `window.open` from `opener` (runs on the main thread, inside WebKit's
/// `createWebViewWithConfiguration`). Its WKWebView is created from the configuration WebKit passed in
/// (`window_features` sets it): that is what gives the page its `window.opener` and the opener's data store.
fn open_popup(app: &AppHandle, opener: &str, origin: Option<String>, url: &Url, features: NewWindowFeatures) -> Result<WebviewWindow, String> {
    let b = &app.state::<std::sync::Arc<crate::Core>>().browsers;
    if b.popups.lock().unwrap().len() >= 8 {
        return Err("too many browser pop-ups".into());
    }
    let label = format!("{POPUP_PREFIX}{}", b.next_popup.fetch_add(1, Ordering::SeqCst) + 1);
    let (w, h) = features.size().map(|s| (s.width.clamp(200.0, 1600.0), s.height.clamp(200.0, 1200.0))).unwrap_or(POPUP_SIZE);
    // Centred on the main window (Safari places pop-ups over their opener's window too).
    let pos = app.get_window("main").and_then(|m| {
        let scale = m.scale_factor().ok()?;
        let p = m.outer_position().ok()?.to_logical::<f64>(scale);
        let s = m.outer_size().ok()?.to_logical::<f64>(scale);
        Some((p.x + (s.width - w) / 2.0, p.y + ((s.height - h) / 2.0).max(0.0)))
    });
    let nav_origin = origin.clone();
    let blank: Url = "about:blank".parse().map_err(|_| "about:blank")?;
    let mut builder = WebviewWindowBuilder::new(app, &label, tauri::WebviewUrl::External(blank))
        .window_features(features)
        .inner_size(w, h)
        .resizable(true)
        .focused(crate::selftest::windows_may_focus())
        .title(url.host_str().unwrap_or("Sign in"))
        .on_navigation(move |u| navigable(u, nav_origin.as_deref()))
        .on_new_window(popup_handler(app, &label, origin))
        .on_download(|_, _| false)
        .on_document_title_changed(|w, t| {
            if !t.trim().is_empty() {
                let _ = w.set_title(&t);
            }
        });
    builder = match pos {
        Some((x, y)) => builder.position(x, y),
        None => builder.center(),
    };
    #[cfg(target_os = "macos")]
    {
        builder = builder.user_agent(USER_AGENT);
    }
    let win = builder.build().map_err(|e| e.to_string())?;
    b.popups.lock().unwrap().insert(label.clone(), opener.to_string());
    let gone_app = app.clone();
    let gone = label.clone();
    win.on_window_event(move |e| {
        if matches!(e, WindowEvent::Destroyed) {
            gone_app.state::<std::sync::Arc<crate::Core>>().browsers.popups.lock().unwrap().remove(&gone);
            close_popups(&gone_app, &gone);
            #[cfg(target_os = "macos")]
            native::forget_popup(&gone);
        }
    });
    #[cfg(target_os = "macos")]
    {
        let l = label.clone();
        // On the main thread this runs right away.
        let _ = win.with_webview(move |pw| native::track_popup(pw.inner(), l));
    }
    Ok(win)
}

/// Closes every pop-up `opener` opened (theirs close in turn, from their `Destroyed`).
pub fn close_popups(app: &AppHandle, opener: &str) {
    let mine: Vec<String> = app.state::<std::sync::Arc<crate::Core>>().browsers.popups.lock().unwrap().iter().filter(|(_, o)| *o == opener).map(|(l, _)| l.clone()).collect();
    for l in mine {
        if let Some(w) = app.get_webview_window(&l) {
            let _ = w.destroy();
        }
    }
}

/// Closes every pop-up (the main window is going away).
pub fn close_all_popups(app: &AppHandle) {
    let all: Vec<String> = app.state::<std::sync::Arc<crate::Core>>().browsers.popups.lock().unwrap().keys().cloned().collect();
    for l in all {
        if let Some(w) = app.get_webview_window(&l) {
            let _ = w.destroy();
        }
    }
}

/// The panel's "Open in default browser": the page the webview shows, if it is still an http(s) page.
#[tauri::command(async)]
pub fn browser_open_external(app: AppHandle, id: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let w = browser(&app, &id)?;
    let url = w.url().map_err(|e| e.to_string())?;
    let url = loadable(url.as_str(), None).ok_or("not an http(s) page")?;
    app.opener().open_url(url.as_str(), None::<&str>).map_err(|e| e.to_string())
}

#[cfg(target_os = "macos")]
pub(crate) mod native {
    //! WKWebView's own history and state (the cross-platform API has no back / forward).
    use super::BrowserState;
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    use std::collections::HashMap;
    use std::ffi::{CStr, c_char, c_void};
    use std::sync::{Mutex, Once, OnceLock};
    use tauri::{AppHandle, Manager};

    /// Pop-up WKWebViews (by address) -> their window label, for `webViewDidClose:`.
    static POPUP_VIEWS: Mutex<Option<HashMap<usize, String>>> = Mutex::new(None);
    static APP: OnceLock<AppHandle> = OnceLock::new();
    static CLOSE_HOOK: Once = Once::new();

    /// Remembers a pop-up's WKWebView so a `window.close()` from its page closes its window.
    pub fn track_popup(wk: *mut c_void, label: String) {
        POPUP_VIEWS.lock().unwrap().get_or_insert_with(HashMap::new).insert(wk as usize, label);
    }

    pub fn forget_popup(label: &str) {
        if let Some(m) = POPUP_VIEWS.lock().unwrap().as_mut() {
            m.retain(|_, l| l != label);
        }
    }

    /// WebKit calls `webViewDidClose:` on the UI delegate when a script-opened page runs `window.close()`. wry's
    /// delegate class has no such method, so it is added to that class here. It only ever closes a tracked pop-up's
    /// window; for any other webview (the app's own, a panel page) it does nothing.
    ///
    /// `wk` is any live wry WKWebView (its delegate's class is wry's). It must run before the first pop-up is built:
    /// WebKit checks which methods a UI delegate has when the delegate is set, so a method added later is never called
    /// for a webview that already has its delegate.
    pub fn install_close_hook(app: &AppHandle, wk: *mut c_void) {
        let _ = APP.set(app.clone());
        let wk = wk as *mut AnyObject;
        if wk.is_null() {
            return;
        }
        CLOSE_HOOK.call_once(|| {
            use objc2::runtime::{AnyClass, Imp, Sel};
            extern "C-unwind" fn did_close(_this: *mut AnyObject, _cmd: Sel, webview: *mut AnyObject) {
                let label = POPUP_VIEWS.lock().unwrap().as_ref().and_then(|m| m.get(&(webview as usize)).cloned());
                if let (Some(label), Some(app)) = (label, APP.get()) {
                    // Not inside WebKit's callback for the very webview being destroyed: from another thread the
                    // close is queued on the event loop.
                    let app = app.clone();
                    std::thread::spawn(move || {
                        if let Some(w) = app.get_webview_window(&label) {
                            let _ = w.destroy();
                        }
                    });
                }
            }
            // SAFETY: `wk` is a live WKWebView on the main thread; `UIDelegate` is a plain getter.
            let delegate: *mut AnyObject = unsafe { msg_send![&*wk, UIDelegate] };
            if delegate.is_null() {
                eprintln!("coool: the browser webview has no UI delegate; pop-ups can't close themselves");
                return;
            }
            // SAFETY: `delegate` is non-null and alive (the webview holds it).
            let cls: &AnyClass = unsafe { (*delegate).class() };
            // SAFETY: adds a method of type `v@:@` (void; self, _cmd, WKWebView*), matching `did_close`'s signature,
            // to an existing class. If wry ever defines it itself, class_addMethod keeps wry's and returns NO.
            unsafe {
                let imp = std::mem::transmute::<extern "C-unwind" fn(*mut AnyObject, objc2::runtime::Sel, *mut AnyObject), Imp>(did_close);
                let _ = objc2::ffi::class_addMethod(cls as *const AnyClass as *mut AnyClass, objc2::sel!(webViewDidClose:), imp, c"v@:@".as_ptr());
            }
        });
    }

    fn string(o: *mut AnyObject) -> String {
        if o.is_null() {
            return String::new();
        }
        // SAFETY: `o` is an NSString (or nil, handled above); UTF8String returns a NUL-terminated buffer owned by it.
        unsafe {
            let p: *const c_char = msg_send![&*o, UTF8String];
            if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
        }
    }

    /// Runs on the main thread, with `wk` the live WKWebView wry gave us.
    pub fn state(wk: *mut c_void, id: String) -> BrowserState {
        let wk = wk as *mut AnyObject;
        if wk.is_null() {
            return BrowserState { id, ..Default::default() };
        }
        // SAFETY: plain WKWebView property getters on the main thread.
        unsafe {
            let w = &*wk;
            let u: *mut AnyObject = msg_send![w, URL];
            let url = if u.is_null() { String::new() } else { string(msg_send![&*u, absoluteString]) };
            BrowserState {
                id,
                url,
                title: string(msg_send![w, title]),
                loading: msg_send![w, isLoading],
                can_back: msg_send![w, canGoBack],
                can_forward: msg_send![w, canGoForward],
            }
        }
    }

    /// The NSString `description` of any object (or "").
    fn describe(o: *mut AnyObject) -> String {
        if o.is_null() {
            return String::new();
        }
        // SAFETY: `o` is a live object; every NSObject answers `description` with an NSString.
        string(unsafe { msg_send![&*o, description] })
    }

    fn error_text(e: *mut AnyObject) -> String {
        if e.is_null() {
            return "unknown error".into();
        }
        // SAFETY: `e` is an NSError.
        let s = string(unsafe { msg_send![&*e, localizedDescription] });
        if s.is_empty() { "unknown error".into() } else { s }
    }

    /// Runs `js` in the page's main frame, in coool's own content world ("coool-agent": the page's scripts can't see
    /// its globals or patch what it uses), and calls `done` with the completion value's text. Main thread only.
    /// The agent tools' page script (device/web_agent.js) is the only caller; nothing here is reachable from a page.
    pub fn eval_isolated(wk: *mut c_void, js: &str, done: impl Fn(Result<String, String>) + 'static) {
        use objc2::runtime::AnyClass;
        use objc2_foundation::NSString;
        let wk = wk as *mut AnyObject;
        let Some(world_cls) = AnyClass::get(c"WKContentWorld") else {
            return done(Err("WKContentWorld needs macOS 11".into()));
        };
        if wk.is_null() {
            return done(Err("no webview".into()));
        }
        // The world is kept alive for the whole run: WebKit tears a named world down (with every global the page
        // script keeps in it: its element ids, document token, mutation clock) once nothing holds it, so an
        // autoreleased one per call meant each call started from scratch: every id was refused as "the page
        // changed", and settling never saw a quiet DOM (each wait ran to its limit).
        thread_local! {
            static WORLD: std::cell::OnceCell<Option<objc2::rc::Retained<AnyObject>>> = const { std::cell::OnceCell::new() };
        }
        let world = WORLD.with(|w| {
            w.get_or_init(|| {
                let name = NSString::from_str("coool-agent");
                // SAFETY: main thread; `worldWithName:` returns an autoreleased WKContentWorld, retained here.
                unsafe {
                    let p: *mut AnyObject = msg_send![world_cls, worldWithName: &*name];
                    objc2::rc::Retained::retain(p)
                }
            })
            .as_ref()
            .map(|r| objc2::rc::Retained::as_ptr(r) as *mut AnyObject)
        });
        let Some(world) = world else {
            return done(Err("no content world".into()));
        };
        let script = NSString::from_str(js);
        let block = block2::RcBlock::new(move |result: *mut AnyObject, error: *mut AnyObject| {
            done(if error.is_null() { Ok(describe(result)) } else { Err(error_text(error)) });
        });
        // SAFETY: main thread; `world` is the live, retained WKContentWorld; the frame is nil (main frame);
        // WebKit copies the block and calls it once on the main thread.
        unsafe {
            let frame: *mut AnyObject = std::ptr::null_mut();
            let _: () = msg_send![&*wk, evaluateJavaScript: &*script, inFrame: frame, inContentWorld: world, completionHandler: &*block];
        }
    }

    /// A JPEG of what the webview shows, `max_px` pixels wide at most. Main thread only.
    pub fn snapshot_jpeg(wk: *mut c_void, max_px: f64, quality: f64, done: impl Fn(Result<Vec<u8>, String>) + 'static) {
        use objc2::runtime::AnyClass;
        use objc2_foundation::NSString;
        let wk = wk as *mut AnyObject;
        let (Some(cfg_cls), Some(num_cls), Some(rep_cls), Some(dict_cls)) =
            (AnyClass::get(c"WKSnapshotConfiguration"), AnyClass::get(c"NSNumber"), AnyClass::get(c"NSBitmapImageRep"), AnyClass::get(c"NSDictionary"))
        else {
            return done(Err("snapshots need macOS 10.13".into()));
        };
        if wk.is_null() {
            return done(Err("no webview".into()));
        }
        // SAFETY: main thread; plain getters and setters of WKWebView / NSWindow / WKSnapshotConfiguration.
        let cfg: *mut AnyObject = unsafe {
            let win: *mut AnyObject = msg_send![&*wk, window];
            let scale: f64 = if win.is_null() { 2.0 } else { msg_send![&*win, backingScaleFactor] };
            let frame: objc2_foundation::NSRect = msg_send![&*wk, bounds];
            let width_pt = (max_px / scale.max(1.0)).min(frame.size.width.max(1.0));
            let cfg: *mut AnyObject = msg_send![cfg_cls, new];
            let n: *mut AnyObject = msg_send![num_cls, numberWithDouble: width_pt];
            let _: () = msg_send![&*cfg, setSnapshotWidth: n];
            cfg
        };
        let block = block2::RcBlock::new(move |image: *mut AnyObject, error: *mut AnyObject| {
            if image.is_null() {
                return done(Err(error_text(error)));
            }
            // SAFETY: `image` is an NSImage; TIFF -> bitmap rep -> JPEG data, all autoreleased (main thread, in the run loop).
            let jpeg = unsafe {
                let tiff: *mut AnyObject = msg_send![&*image, TIFFRepresentation];
                if tiff.is_null() {
                    return done(Err("no image data".into()));
                }
                let rep: *mut AnyObject = msg_send![rep_cls, imageRepWithData: tiff];
                if rep.is_null() {
                    return done(Err("no bitmap".into()));
                }
                let q: *mut AnyObject = msg_send![num_cls, numberWithDouble: quality];
                let key = NSString::from_str("NSImageCompressionFactor");
                let props: *mut AnyObject = msg_send![dict_cls, dictionaryWithObject: q, forKey: &*key];
                // NSBitmapImageFileTypeJPEG = 3.
                let data: *mut AnyObject = msg_send![&*rep, representationUsingType: 3usize, properties: props];
                if data.is_null() {
                    return done(Err("JPEG encoding failed".into()));
                }
                let len: usize = msg_send![&*data, length];
                let bytes: *const u8 = msg_send![&*data, bytes];
                if bytes.is_null() { Vec::new() } else { std::slice::from_raw_parts(bytes, len).to_vec() }
            };
            done(Ok(jpeg));
        });
        // SAFETY: main thread; WebKit copies the block and calls it once; `cfg` was +1 from `new` and is released after.
        unsafe {
            let _: () = msg_send![&*wk, takeSnapshotWithConfiguration: cfg, completionHandler: &*block];
            let _: () = msg_send![&*cfg, release];
        }
    }

    pub fn go(wk: *mut c_void, action: &str) {
        let wk = wk as *mut AnyObject;
        if wk.is_null() {
            return;
        }
        // SAFETY: WKWebView navigation methods on the main thread; the returned WKNavigation is autoreleased.
        unsafe {
            let w = &*wk;
            match action {
                "back" => {
                    let _: *mut AnyObject = msg_send![w, goBack];
                }
                "forward" => {
                    let _: *mut AnyObject = msg_send![w, goForward];
                }
                "stop" => {
                    let _: () = msg_send![w, stopLoading];
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eviction_skips_visible_and_in_flight_even_under_pressure() {
        let mut pages = HashMap::new();
        for i in 0..4 {
            pages.insert(i.to_string(), Live { used: i, visible: i == 0, ..Default::default() });
        }
        let pin = pages["1"].pin.clone();
        assert_eq!(victim(&pages).as_deref(), Some("2"));
        pages.get_mut("2").unwrap().visible = true;
        pages.get_mut("3").unwrap().visible = true;
        assert_eq!(victim(&pages), None);
        drop(pin);
        assert_eq!(victim(&pages).as_deref(), Some("1"));
        // A page an agent just used outlives one the person hid later than it was first shown.
        pages.get_mut("2").unwrap().visible = false;
        pages.get_mut("1").unwrap().used = 9;
        assert_eq!(victim(&pages).as_deref(), Some("2"));
    }

    #[test]
    fn windows_go_to_whoever_is_acting_and_used_pages_stay_awake() {
        let seen = Live { visible: true, ..Default::default() };
        assert!(!seen.agent_acting(), "the person's click opens a real window, whoever's tab it is");
        let shown = seen.pin.clone();
        assert!(!seen.agent_acting() && !seen.awake(), "placing the page or the phone's mirror isn't an agent at work");
        drop(shown);
        let held = seen.acting.clone();
        assert!(!seen.agent_acting() && seen.awake(), "an agent reading the page opens nothing");
        drop(held);
        assert!(!seen.awake());
        assert!(Live::default().agent_acting(), "nobody sees it");
        let just = Live { visible: true, acted: Some(Instant::now()), poked: Some(Instant::now()), ..Default::default() };
        assert!(just.agent_acting() && just.awake());
        if let Some(t) = Instant::now().checked_sub(Duration::from_secs(4)) {
            let v = Live { visible: true, acted: Some(t), poked: Some(t), ..Default::default() };
            assert!(!v.agent_acting() && v.awake());
        }
        if let Some(t) = Instant::now().checked_sub(AWAKE) {
            assert!(!Live { acted: Some(t), ..Default::default() }.awake());
        }
    }

    #[test]
    fn only_http_pages_load() {
        for ok in ["https://example.com", "http://localhost:3000/x", "https://claude.ai/artifact/abc?x=1#y", " https://a.b/ "] {
            assert!(loadable(ok, None).is_some(), "{ok}");
        }
        for bad in [
            "file:///etc/hosts",
            "javascript:alert(1)",
            "tauri://localhost/",
            "ipc://localhost/list_sessions",
            "coool-artifact://localhost/tok/page.html",
            "http://coool-artifact.localhost/tok/page.html",
            "http://ipc.localhost/x",
            "data:text/html,hi",
            "about:blank",
            "https://user:pw@example.com/",
            "mailto:a@b.c",
            "notaurl",
            "",
        ] {
            assert!(loadable(bad, None).is_none(), "{bad}");
        }
        // The dev server the app itself is served from.
        assert!(loadable("http://localhost:1420/", Some("http://localhost:1420")).is_none());
        assert!(loadable("http://localhost:1420/src/main.tsx", Some("http://localhost:1420")).is_none());
        assert!(loadable("http://localhost:3000/", Some("http://localhost:1420")).is_some());
    }

    #[test]
    fn new_windows_become_tabs_unless_sized() {
        let k = |s: &str, sized: bool| new_window_kind(&Url::parse(s).unwrap(), Some("http://localhost:1420"), sized);
        // target=_blank, window.open(url): a tab.
        assert_eq!(k("https://example.com/next", false), NewWindow::Tab);
        // window.open(url, name, "width=480,height=600"): a pop-up that keeps window.opener.
        assert_eq!(k("https://accounts.google.com/o/oauth2", true), NewWindow::Popup);
        // window.open() then scripted: a pop-up.
        assert_eq!(k("about:blank", false), NewWindow::Popup);
        for bad in ["file:///etc/hosts", "http://localhost:1420/", "coool-artifact://localhost/x/y.html", "javascript:alert(1)"] {
            assert_eq!(k(bad, false), NewWindow::Deny, "{bad}");
            assert_eq!(k(bad, true), NewWindow::Deny, "{bad}");
        }
    }

    #[test]
    fn pages_navigate_only_to_safe_schemes() {
        let n = |s: &str| navigable(&Url::parse(s).unwrap(), Some("http://localhost:1420"));
        assert!(n("https://example.com/next"));
        assert!(n("about:blank"));
        assert!(n("blob:https://example.com/0b1c"));
        for bad in ["file:///etc/hosts", "javascript:alert(1)", "tauri://localhost/", "coool-artifact://localhost/x", "http://localhost:1420/", "zoommtg://x", "ipc://localhost/x"] {
            assert!(!n(bad), "{bad}");
        }
    }
}
