//! When coool closes unexpectedly (APP_SPEC "When coool closes unexpectedly"): the app's side of the lifecycle
//! record (`coool_core::lifecycle`). At launch it reads how the last run ended, decides a safe start and writes its
//! own "running" marker; it records panics (a panic hook on every thread) and hangs (a watchdog thread that pings
//! the main thread and hears the page's heartbeat), reloads a page that died or stopped answering, asks the chat
//! host to watch it (the host relaunches an unclean end, `chat::host::Watch`), and removes the marker on a clean quit.
//!
//! Cheap by design: the watchdog only reads clocks every two seconds; files are written at launch, when the window's
//! focus changes (the marker's `front`), per lifecycle breadcrumb, and when something actually goes wrong.

use crate::{Core, selftest::SelfTest};
use coool_core::chat::host::{Client, Watch};
use coool_core::lifecycle::{self as lc, Dir, Marker, Reason, SafeWhy, UncleanEnd};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

/// The main thread or the page silent this long: a hang record is written.
const HANG_AFTER: Duration = Duration::from_secs(10);
/// The page silent this long (with its window in front, the main thread fine): it is reloaded.
const PAGE_RELOAD_AFTER: Duration = Duration::from_secs(25);
/// A reload not answered this long: the page's web process is ended.
const RELOAD_ANSWER: Duration = Duration::from_secs(20);
/// The main thread stuck this long: the watchdog ends the app so the chat host reopens it, when that is safe.
const END_AFTER: Duration = Duration::from_secs(90);
/// A quit whose main thread is stuck this long ends the process (what the person would force-quit anyway).
const QUIT_END_AFTER: Duration = Duration::from_secs(30);
const TICK: Duration = Duration::from_secs(2);
/// On an overloaded Mac everything answers late: reloading or ending then only adds work, so both wait this much longer.
const PATIENCE: u64 = 3;

static LIFE: OnceLock<Arc<Life>> = OnceLock::new();

pub struct Life {
    dir: Dir,
    pid: u32,
    started_ms: u64,
    version: String,
    home: Option<String>,
    marker: Mutex<Marker>,
    last: Option<UncleanEnd>,
    relaunched: bool,
    /// Relaunched while another app was in front: coool opens without taking the focus.
    background: bool,
    safe: Mutex<Option<SafeWhy>>,
    notice: Mutex<Option<Notice>>,
    deferred: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
    relaunch_allowed: bool,
    host: Mutex<Option<Weak<Client>>>,
    boot: Instant,
    main_beat: AtomicU64,
    page_beat: AtomicU64,
    page_seen: AtomicBool,
    focused: AtomicBool,
    focused_at: AtomicU64,
    quitting: AtomicU64,
    busy: Mutex<Vec<&'static str>>,
    panics: AtomicUsize,
    shown: AtomicBool,
    main_thread: usize,
    selftest: bool,
}

/// What the page shows once, as a calm notice.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Notice {
    /// `relaunched` (the chat host reopened it), `reopened` (the person opened it after an unclean end), `page`
    /// (the page was reloaded after it stopped answering or its process ended).
    pub kind: &'static str,
    /// The end was a hang (the window stopped responding).
    pub hang: bool,
    pub when_ms: u64,
}

#[derive(Serialize)]
pub struct Status {
    pub notice: Option<Notice>,
    pub safe: Option<SafeWhy>,
    pub last: Option<LastClose>,
    /// This run of the app; the same after a page reload (the page's chat and terminal numbers still hold).
    pub run: String,
    /// A self-test's run: it starts with nothing open.
    pub test: bool,
}

/// Settings > About's "Last unexpected close".
#[derive(Serialize, Clone)]
pub struct LastClose {
    pub when_ms: u64,
    /// One line, when known.
    pub reason: Option<String>,
    pub version: String,
}

fn home() -> Option<String> {
    dirs::home_dir().map(|h| h.to_string_lossy().into_owned())
}

fn dir_for(selftest: Option<&SelfTest>) -> PathBuf {
    if let Some(t) = selftest {
        return t.dir().join(".coool-lifecycle");
    }
    let base = dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("sh.coool.app");
    base.join(if cfg!(debug_assertions) { "lifecycle-dev" } else { "lifecycle" })
}

/// Shift held at launch (a safe start by hand). Never in a self-test.
fn shift_held() -> bool {
    #[cfg(target_os = "macos")]
    {
        #[link(name = "CoreGraphics", kind = "framework")]
        unsafe extern "C" {
            fn CGEventSourceFlagsState(state: i32) -> u64;
        }
        const COMBINED_SESSION: i32 = 0;
        const SHIFT: u64 = 0x0002_0000;
        // SAFETY: a plain query of the keyboard's modifier state.
        unsafe { CGEventSourceFlagsState(COMBINED_SESSION) & SHIFT != 0 }
    }
    #[cfg(not(target_os = "macos"))]
    false
}

/// At launch, on the main thread, before anything else starts: reads the last run's end, decides a safe start,
/// writes this run's marker and installs the panic hook.
pub fn begin(selftest: Option<&SelfTest>) -> Arc<Life> {
    let dir = Dir::new(dir_for(selftest));
    let _ = dir.ensure();
    dir.trim_crumbs();
    let pid = std::process::id();
    let now = lc::now_ms();
    let args: Vec<String> = std::env::args().collect();
    let relaunched = args.iter().any(|a| a == lc::RELAUNCHED_ARG);
    let asked = args.iter().any(|a| a == lc::SAFE_START_ARG) || (selftest.is_none() && shift_held());
    let prev = dir.read_marker();
    let alive = prev.as_ref().is_some_and(|m| m.pid != pid && coool_core::util::pid_alive(m.pid));
    let last = lc::unclean_end(prev.as_ref(), alive, &dir.read_crumbs(), &dir.records_list(), None);
    let mut runs = lc::settle(dir.read_history(), last.as_ref());
    let safe = lc::safe_start(now, &runs, asked);
    runs.push(lc::Run { started_ms: now, pid, clean: None, ended_ms: None });
    dir.write_history(&runs);
    let version = env!("CARGO_PKG_VERSION").to_string();
    let background = relaunched && prev.as_ref().is_some_and(|m| !m.front);
    let marker = Marker { pid, started_ms: now, version: version.clone(), front: !background, safe: safe.is_some() };
    let _ = dir.write_marker(&marker);
    let mut what = format!("coool {version}");
    if relaunched {
        what += ", relaunched by the chat host";
    }
    if let Some(s) = safe {
        what += &format!(", safe start ({s:?})");
    }
    if let Some(e) = &last {
        what += &format!(", the last run ({}) ended uncleanly", e.pid);
    }
    dir.crumb(pid, "launch", &what);
    let notice = last.as_ref().map(|e| Notice { kind: if relaunched { "relaunched" } else { "reopened" }, hang: matches!(e.reason, Reason::Hang { .. }), when_ms: e.ended_ms });
    let relaunch_allowed = if cfg!(debug_assertions) { std::env::var("COOOL_TEST_RELAUNCH").is_ok_and(|v| v == "1") } else { selftest.is_none() };
    // SAFETY: pthread_self has no preconditions; this runs on the main thread (run() is called from main).
    let main_thread = unsafe { libc::pthread_self() } as usize;
    let life = Arc::new(Life {
        dir,
        pid,
        started_ms: now,
        version,
        home: home(),
        marker: Mutex::new(marker),
        last,
        relaunched,
        background,
        safe: Mutex::new(safe),
        notice: Mutex::new(notice),
        deferred: Mutex::new(Vec::new()),
        relaunch_allowed,
        host: Mutex::new(None),
        boot: Instant::now(),
        main_beat: AtomicU64::new(0),
        page_beat: AtomicU64::new(0),
        page_seen: AtomicBool::new(false),
        focused: AtomicBool::new(false),
        focused_at: AtomicU64::new(0),
        quitting: AtomicU64::new(0),
        busy: Mutex::new(Vec::new()),
        panics: AtomicUsize::new(0),
        shown: AtomicBool::new(false),
        main_thread,
        selftest: selftest.is_some(),
    });
    let _ = LIFE.set(life.clone());
    install_panic_hook();
    install_backtrace_signal();
    install_quit_signals(life.clone());
    life
}

pub fn get() -> Option<&'static Arc<Life>> {
    LIFE.get()
}

/// A lifecycle breadcrumb (launch, window shown, update installed, quit requested, …).
pub fn crumb(kind: &str, detail: &str) {
    if let Some(l) = LIFE.get() {
        l.dir.crumb(l.pid, kind, detail);
    }
}

/// A known long operation: while one runs, a stuck main thread is never ended by the watchdog.
pub struct Busy(&'static str);
pub fn busy(what: &'static str) -> Busy {
    if let Some(l) = LIFE.get() {
        l.busy.lock().unwrap_or_else(|e| e.into_inner()).push(what);
        l.dir.crumb(l.pid, "busy", what);
    }
    Busy(what)
}
impl Drop for Busy {
    fn drop(&mut self) {
        if let Some(l) = LIFE.get() {
            let mut b = l.busy.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(i) = b.iter().position(|w| *w == self.0) {
                b.remove(i);
            }
            drop(b);
            l.dir.crumb(l.pid, "busy-done", self.0);
        }
    }
}

impl Life {
    fn ms(&self) -> u64 {
        self.boot.elapsed().as_millis() as u64
    }

    /// Opens without taking the focus (relaunched while the person was in another app).
    pub fn background(&self) -> bool {
        self.background
    }

    pub fn is_safe(&self) -> bool {
        self.safe.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    /// In a safe start: `f` runs when the person picks "Start normally" (right away otherwise).
    pub fn later(&self, f: impl FnOnce() + Send + 'static) {
        if self.is_safe() {
            self.deferred.lock().unwrap_or_else(|e| e.into_inner()).push(Box::new(f));
        } else {
            f();
        }
    }

    /// The main window's focus changed: the marker's `front` follows (one small write, only on a change).
    pub fn set_focus(&self, f: bool) {
        self.focused.store(f, Ordering::Relaxed);
        if f {
            self.focused_at.store(self.ms(), Ordering::Relaxed);
        }
        let mut m = self.marker.lock().unwrap_or_else(|e| e.into_inner());
        if m.front != f && self.quitting.load(Ordering::Relaxed) == 0 {
            m.front = f;
            let _ = self.dir.write_marker(&m);
        }
    }

    /// The quit was asked for and will go on (⌘Q, the menu bar's Quit, an update's restart, the system's logout).
    pub fn quit_requested(&self) {
        if self.quitting.load(Ordering::Relaxed) == 0 {
            self.quitting.store(self.ms().max(1), Ordering::Relaxed);
            self.dir.crumb(self.pid, "quit-requested", "");
        }
    }

    /// The clean end: the marker goes first (so the chat host never relaunches a quit).
    pub fn quit(&self) {
        self.quit_requested();
        self.dir.remove_marker(self.pid);
        self.dir.crumb(self.pid, "quit", "");
    }

    /// The chat host new chats go to: asked to watch this app.
    pub fn watch_with(&self, c: &Arc<Client>) {
        let w = Watch { pid: self.pid, dir: self.dir.path().to_path_buf(), allowed: self.relaunch_allowed };
        match c.watch(&w) {
            Ok(()) => *self.host.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::downgrade(c)),
            Err(e) => eprintln!("coool: the chat host can't watch the app: {e:#}"),
        }
    }

    fn watched(&self) -> bool {
        self.host.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(Weak::upgrade).is_some_and(|c| c.is_alive())
    }

    pub fn status(&self) -> Status {
        if !self.shown.swap(true, Ordering::SeqCst) {
            self.dir.crumb(self.pid, "window-shown", "");
        }
        Status { notice: self.notice.lock().unwrap_or_else(|e| e.into_inner()).clone(), safe: *self.safe.lock().unwrap_or_else(|e| e.into_inner()), last: self.last_close(), run: format!("{}-{}", self.pid, self.started_ms), test: self.selftest }
    }

    /// The newest unclean end on record: this launch's predecessor, else the newest from history.
    fn last_close(&self) -> Option<LastClose> {
        if let Some(e) = &self.last {
            let reason = match &e.reason {
                Reason::Panic { summary } | Reason::Hang { summary } => Some(summary.clone()),
                Reason::Unknown => None,
            };
            return Some(LastClose { when_ms: e.ended_ms, reason, version: e.version.clone() });
        }
        let r = self.dir.read_history().into_iter().rev().find(|r| r.clean == Some(false))?;
        let rec = self.dir.records_list().into_iter().find(|x| x.pid == r.pid && matches!(x.kind, lc::RecordKind::Panic | lc::RecordKind::Hang));
        Some(LastClose { when_ms: r.ended_ms.unwrap_or(r.started_ms), reason: rec.map(|x| x.summary), version: String::new() })
    }

    /// "Copy details": the record that explains the last unclean end, or what is known without one.
    pub fn details(&self) -> String {
        let rec = self.last.as_ref().and_then(|e| e.record.clone()).or_else(|| {
            let r = self.dir.read_history().into_iter().rev().find(|r| r.clean == Some(false))?;
            self.dir.records_list().into_iter().find(|x| x.pid == r.pid && matches!(x.kind, lc::RecordKind::Panic | lc::RecordKind::Hang)).map(|x| x.path)
        });
        if let Some(text) = rec.and_then(|p| std::fs::read_to_string(p).ok()) {
            return text;
        }
        let crumbs = self.dir.read_crumbs();
        let mut out = String::new();
        match &self.last {
            Some(e) => {
                out += &format!("coool {} closed unexpectedly at {} (no crash or hang record: it was ended from outside, force-quit, lost power, or crashed below Rust)\n\n", e.version, lc::fmt_ms(e.ended_ms));
                out += &format!("Started: {}\nLast sign of life: {}\n\n", lc::fmt_ms(e.started_ms), lc::fmt_ms(e.ended_ms));
            }
            None => out += "No unexpected close on record for the last launch.\n\n",
        }
        out += &lc::crumbs_text(&crumbs);
        lc::redact(&out, self.home.as_deref())
    }

    pub fn dismiss(&self) {
        *self.notice.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// "Start normally": what the safe start held back starts now.
    pub fn start_normally(&self) {
        if self.safe.lock().unwrap_or_else(|e| e.into_inner()).take().is_none() {
            return;
        }
        {
            let mut m = self.marker.lock().unwrap_or_else(|e| e.into_inner());
            m.safe = false;
            let _ = self.dir.write_marker(&m);
        }
        self.dir.crumb(self.pid, "start-normally", "");
        let fs: Vec<_> = std::mem::take(&mut *self.deferred.lock().unwrap_or_else(|e| e.into_inner()));
        for f in fs {
            f();
        }
    }

    /// The page's heartbeat (a plain command: it runs on the main thread, so it proves both alive).
    pub fn beat(&self) {
        let now = self.ms();
        self.page_beat.store(now, Ordering::Relaxed);
        self.main_beat.store(now, Ordering::Relaxed);
        self.page_seen.store(true, Ordering::Relaxed);
    }

    fn record_panic(&self, info: &std::panic::PanicHookInfo<'_>) {
        if self.panics.fetch_add(1, Ordering::SeqCst) >= 5 {
            return;
        }
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("unnamed").to_string();
        let msg = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_else(|| "(no message)".into());
        let loc = info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())).unwrap_or_default();
        let mut bt = std::backtrace::Backtrace::force_capture().to_string();
        if bt.len() > 150 * 1024 {
            let mut end = 150 * 1024;
            while !bt.is_char_boundary(end) {
                end -= 1;
            }
            bt.truncate(end);
        }
        let crumbs = self.dir.read_crumbs();
        let text = lc::panic_record(&self.version, &name, &msg, &loc, &bt, &crumbs, self.home.as_deref());
        let _ = self.dir.write_record(lc::RecordKind::Panic, lc::now_ms(), self.pid, &text);
        self.dir.crumb(self.pid, "panic", &format!("thread {name}"));
    }
}

fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(l) = LIFE.get() {
            l.record_panic(info);
        }
        prev(info);
    }));
}

// ---------------------------------------------------------------- SIGTERM, SIGINT, SIGHUP: a clean quit

/// Whether a signal that ends the app is a plain quit (`kill <pid>`, Ctrl-C, the terminal closing): it is, so the
/// running marker goes and no relaunch or notice follows. SIGKILL can't be caught, and a crash (SEGV, ABRT, …) stays
/// unclean.
pub fn signal_is_clean_quit(sig: i32) -> bool {
    matches!(sig, libc::SIGTERM | libc::SIGINT | libc::SIGHUP)
}

static QUIT_PIPE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
static APP: OnceLock<AppHandle> = OnceLock::new();

/// Only a `write` of one byte to the self-pipe: async-signal-safe. A thread does the real work.
extern "C" fn on_quit_signal(sig: libc::c_int) {
    let fd = QUIT_PIPE.load(Ordering::Relaxed);
    if fd >= 0 {
        let b = sig as u8;
        // SAFETY: write(2) is async-signal-safe; `b` lives through the call.
        unsafe { libc::write(fd, &b as *const u8 as *const libc::c_void, 1) };
    }
}

fn install_quit_signals(life: Arc<Life>) {
    let mut fds = [0; 2];
    // SAFETY: a plain pipe for the handler to write to and the thread to read from.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return;
    }
    QUIT_PIPE.store(fds[1], Ordering::Relaxed);
    let rd = fds[0];
    let spawned = std::thread::Builder::new().name("coool-quit-signal".into()).spawn(move || {
        let mut b = 0u8;
        loop {
            // SAFETY: reads one byte into `b`.
            let n = unsafe { libc::read(rd, &mut b as *mut u8 as *mut libc::c_void, 1) };
            if n == 1 {
                break;
            }
            if n < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                return;
            }
        }
        // The same clean-exit step as RunEvent::Exit (the marker goes first), then the app ends the usual way; a
        // main thread that is stuck can't, so the process ends after a moment anyway.
        life.dir.crumb(life.pid, "signal-quit", &format!("signal {b}"));
        life.quit();
        if let Some(app) = APP.get() {
            app.exit(0);
            std::thread::sleep(Duration::from_secs(5));
        }
        // SAFETY: ends this process; the marker is already gone, so this is a clean end.
        unsafe { libc::_exit(0) };
    });
    if spawned.is_err() {
        return;
    }
    for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP].into_iter().filter(|s| signal_is_clean_quit(*s)) {
        // SAFETY: installs a handler that only writes to the pipe.
        unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = on_quit_signal as *const () as usize;
            sa.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut sa.sa_mask);
            libc::sigaction(sig, &sa, std::ptr::null_mut());
        }
    }
}

// ---------------------------------------------------------------- the main thread's stack, from the watchdog

static FRAMES: Mutex<()> = Mutex::new(());
static mut STACK: [*mut libc::c_void; 128] = [std::ptr::null_mut(); 128];
static STACK_LEN: AtomicUsize = AtomicUsize::new(0);
static STACK_DONE: AtomicBool = AtomicBool::new(false);

/// Async-signal-safe: `backtrace` into the preallocated buffer, two atomic stores. No allocation, no locks, no
/// formatting (the watchdog thread symbolises and formats). errno is kept, so an interrupted call sees its own.
extern "C" fn on_backtrace_signal(_: libc::c_int) {
    // SAFETY: only the main thread runs this (the watchdog signals it alone, under FRAMES), into a buffer nothing
    // else touches until STACK_DONE is set. `backtrace` was run once at install, so its lazy setup is done.
    unsafe {
        let saved = *libc::__error();
        let n = libc::backtrace(std::ptr::addr_of_mut!(STACK) as *mut *mut libc::c_void, 128);
        STACK_LEN.store(n.max(0) as usize, Ordering::SeqCst);
        *libc::__error() = saved;
    }
    STACK_DONE.store(true, Ordering::SeqCst);
}

fn install_backtrace_signal() {
    // SAFETY: installs a handler for SIGUSR2, which nothing else in coool uses.
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = on_backtrace_signal as *const () as usize;
        // SA_RESTART: interrupted system calls resume (read, write, wait, …) instead of failing with EINTR.
        sa.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut sa.sa_mask);
        libc::sigaction(libc::SIGUSR2, &sa, std::ptr::null_mut());
        // Warm up `backtrace` here, so its first-call setup (which may allocate) never runs inside the handler.
        let mut warm = [std::ptr::null_mut::<libc::c_void>(); 4];
        libc::backtrace(warm.as_mut_ptr(), 4);
    }
}

/// The stuck main thread's stack, taken by signalling it (works in a hardened release build, where `sample` may not).
fn main_stack(main: usize) -> Option<String> {
    let _one = FRAMES.lock().ok()?;
    STACK_DONE.store(false, Ordering::SeqCst);
    // SAFETY: `main` is the main thread's pthread_t, alive for the whole process.
    if unsafe { libc::pthread_kill(main as libc::pthread_t, libc::SIGUSR2) } != 0 {
        return None;
    }
    let t = Instant::now();
    while !STACK_DONE.load(Ordering::SeqCst) {
        if t.elapsed() > Duration::from_secs(1) {
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let n = STACK_LEN.load(Ordering::SeqCst);
    let mut out = String::new();
    for i in 0..n {
        // SAFETY: the handler finished writing STACK (STACK_DONE), and FRAMES keeps another run out.
        let addr = unsafe { (*std::ptr::addr_of!(STACK))[i] };
        let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
        // SAFETY: dladdr only reads the loaded images' tables.
        let found = unsafe { libc::dladdr(addr as *const libc::c_void, &mut info) } != 0;
        let (image, sym, off) = if found {
            let image = if info.dli_fname.is_null() { "?".into() } else { unsafe { std::ffi::CStr::from_ptr(info.dli_fname) }.to_string_lossy().rsplit('/').next().unwrap_or("?").to_string() };
            let sym = if info.dli_sname.is_null() { "?".into() } else { unsafe { std::ffi::CStr::from_ptr(info.dli_sname) }.to_string_lossy().into_owned() };
            (image, sym, (addr as usize).wrapping_sub(info.dli_saddr as usize))
        } else {
            ("?".into(), "?".into(), 0)
        };
        out += &format!("  {i:>3} {image:<28} {sym} + {off}\n");
    }
    Some(out)
}

/// `/usr/bin/sample` on this process for 2 s (bounded), its main thread only; None where it isn't allowed.
fn sample_main(pid: u32, dir: &Dir) -> Option<String> {
    let out = dir.path().join(format!("sample-{pid}.tmp"));
    let mut child = std::process::Command::new("/usr/bin/sample").arg(pid.to_string()).arg("2").arg("-mayDie").arg("-file").arg(&out).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().ok()?;
    let t = Instant::now();
    loop {
        if let Ok(Some(_)) = child.try_wait() {
            break;
        }
        if t.elapsed() > Duration::from_secs(20) {
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let text = std::fs::read_to_string(&out).ok();
    let _ = std::fs::remove_file(&out);
    let main = lc::sample_main_thread(&text?);
    (!main.is_empty()).then_some(main)
}

// ---------------------------------------------------------------- the watchdog

/// Starts the watchdog thread (in setup, once the app exists).
pub fn spawn_watchdog(app: AppHandle, core: Arc<Core>) {
    let Some(life) = LIFE.get().cloned() else { return };
    let _ = APP.set(app.clone());
    life.main_beat.store(life.ms(), Ordering::Relaxed);
    let _ = std::thread::Builder::new().name("coool-watchdog".into()).spawn(move || watchdog(app, core, life));
}

fn watchdog(app: AppHandle, core: Arc<Core>, life: Arc<Life>) {
    let mut hang: Option<PathBuf> = None;
    // The last good ping before the main thread stalled (the beat doesn't move while it is stuck).
    let mut hang_from: u64 = 0;
    let mut page_hang = false;
    let mut reloaded_at: Option<u64> = None;
    let mut killed_page = false;
    loop {
        let t = Instant::now();
        std::thread::sleep(TICK);
        let now = life.ms();
        if t.elapsed() > TICK + Duration::from_secs(5) {
            // The Mac slept, or this thread was held: nobody could answer meanwhile.
            life.main_beat.store(now, Ordering::Relaxed);
            life.page_beat.store(now, Ordering::Relaxed);
            continue;
        }
        let l = life.clone();
        let _ = app.run_on_main_thread(move || l.main_beat.store(l.ms(), Ordering::Relaxed));
        let main_age = now.saturating_sub(life.main_beat.load(Ordering::Relaxed));
        let quitting = life.quitting.load(Ordering::Relaxed);
        if quitting > 0 && main_age >= QUIT_END_AFTER.as_millis() as u64 && now.saturating_sub(quitting) >= QUIT_END_AFTER.as_millis() as u64 {
            // The person asked to quit and the quit is stuck: end it (chats in the chat host keep running).
            life.dir.crumb(life.pid, "quit-stuck", &format!("main thread stuck {} s while quitting; ending", main_age / 1000));
            life.dir.remove_marker(life.pid);
            // SAFETY: ends this process.
            unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
        }
        if main_age >= HANG_AFTER.as_millis() as u64 {
            if hang.is_none() {
                hang_from = life.main_beat.load(Ordering::Relaxed);
                hang = record_main_hang(&life, main_age / 1000);
            }
            if main_age >= patient(END_AFTER, crate::motion::strain()) && may_end(&life, &core) {
                if let Some(p) = &hang {
                    life.dir.append_record(p, &format!("\nEnded by coool's watchdog after {} s so the chat host could reopen it.\n", main_age / 1000));
                }
                life.dir.crumb(life.pid, "watchdog-end", &format!("main thread stuck {} s", main_age / 1000));
                // SAFETY: ends this process; the marker stays, so the chat host sees an unclean end and reopens it.
                unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
            }
            continue;
        }
        if let Some(p) = hang.take() {
            // From the last good ping to the first good one after it.
            let secs = hang_secs(hang_from, life.main_beat.load(Ordering::Relaxed));
            life.dir.mark_recovered(&p, secs);
            life.dir.crumb(life.pid, "hang-recovered", "main thread");
        }
        // The page: only judged while its window is in front (a hidden page's timers are slowed down) and after
        // it has beaten once since it loaded.
        // A reload that is still waited for counts: its page may never beat at all.
        if !life.focused.load(Ordering::Relaxed) || (!life.page_seen.load(Ordering::Relaxed) && reloaded_at.is_none()) {
            page_hang = false;
            continue;
        }
        let since = life.page_beat.load(Ordering::Relaxed).max(life.focused_at.load(Ordering::Relaxed));
        let page_age = now.saturating_sub(since);
        if page_age < HANG_AFTER.as_millis() as u64 {
            // Coming back to the window starts the count again; only a beat of the reloaded page ends the wait for it.
            if !life.page_seen.load(Ordering::Relaxed) {
                continue;
            }
            if page_hang {
                life.dir.crumb(life.pid, "page-recovered", "");
            }
            page_hang = false;
            reloaded_at = None;
            killed_page = false;
            continue;
        }
        if !page_hang {
            page_hang = true;
            let text = lc::hang_record(&life.version, "the page (the main thread answers)", page_age / 1000, &life.dir.read_crumbs(), life.home.as_deref());
            let _ = life.dir.write_record(lc::RecordKind::Page, lc::now_ms(), life.pid, &text);
            life.dir.crumb(life.pid, "page-hang", &format!("{} s", page_age / 1000));
        }
        let strain = crate::motion::strain();
        if page_age >= patient(PAGE_RELOAD_AFTER, strain) && reloaded_at.is_none() {
            reloaded_at = Some(now);
            reload_page(&app, &life, "page-reload", "the page stopped answering");
        } else if let Some(r) = reloaded_at
            && now.saturating_sub(r) >= patient(RELOAD_ANSWER, strain)
            && !killed_page
        {
            // A reload a stuck page never answered: end its web process (the termination handler reloads it).
            killed_page = true;
            life.dir.crumb(life.pid, "page-kill", "the reload didn't answer");
            kill_web_process(&app);
        }
    }
}

/// A limit in milliseconds, longer while the Mac is overloaded.
fn patient(limit: Duration, s: crate::motion::Strain) -> u64 {
    let ms = limit.as_millis() as u64;
    if s.per_core >= crate::motion::OVERLOAD || s.memory_critical || crate::motion::overloaded() { ms * PATIENCE } else { ms }
}

/// How long the main thread was silent: the last good ping before, the first good ping after (seconds, rounded).
fn hang_secs(last_good_ms: u64, first_good_after_ms: u64) -> u64 {
    (first_good_after_ms.saturating_sub(last_good_ms) + 500) / 1000
}

fn record_main_hang(life: &Arc<Life>, secs: u64) -> Option<PathBuf> {
    let mut text = lc::hang_record(&life.version, "the app's main thread", secs, &life.dir.read_crumbs(), life.home.as_deref());
    if let Some(s) = main_stack(life.main_thread) {
        text += "\nMain thread (from the watchdog):\n";
        text += &lc::redact(&s, life.home.as_deref());
    }
    let p = life.dir.write_record(lc::RecordKind::Hang, lc::now_ms(), life.pid, &text).ok()?;
    life.dir.crumb(life.pid, "hang", &format!("main thread, {secs} s"));
    // `sample`'s fuller view, appended when it can attach (on its own thread: the watchdog keeps watching).
    let (l, path) = (life.clone(), p.clone());
    std::thread::spawn(move || {
        if let Some(s) = sample_main(l.pid, &l.dir) {
            l.dir.append_record(&path, &format!("\nMain thread (sample):\n{}", lc::redact(&s, l.home.as_deref())));
        }
    });
    Some(p)
}

/// The watchdog may end a stuck app only when the chat host watches it and will reopen it (the loop guard
/// allowing), nothing runs inside the app that would be lost (terminals, chats started outside the host), and no
/// known long operation runs.
fn may_end(life: &Life, core: &Core) -> bool {
    if !life.relaunch_allowed || !life.watched() || !life.busy.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
        return false;
    }
    if lc::relaunch_decision(lc::now_ms(), &life.dir.read_relaunches(), true) != lc::Relaunch::Go {
        return false;
    }
    matches!(crate::chathost::try_counts(core), Some((0, _)))
}

fn reload_page(app: &AppHandle, life: &Arc<Life>, crumb: &str, why: &str) {
    life.dir.crumb(life.pid, crumb, why);
    life.page_seen.store(false, Ordering::Relaxed);
    *life.notice.lock().unwrap_or_else(|e| e.into_inner()) = Some(Notice { kind: "page", hang: true, when_ms: lc::now_ms() });
    let a = app.clone();
    let _ = app.run_on_main_thread(move || {
        drop_pages(&a);
        if let Some(w) = a.get_webview("main") {
            let _ = w.reload();
        }
    });
}

/// The browser's and the 3D panel's pages lie over the main one, which places them: with that gone nobody would move or
/// close them. The new page opens the ones it shows again.
fn drop_pages(app: &AppHandle) {
    crate::browser::close_all(app);
    crate::view3d::webview::close_all(app);
}

#[cfg(target_os = "macos")]
fn kill_web_process(app: &AppHandle) {
    let Some(w) = app.get_webview("main") else { return };
    let _ = w.with_webview(|pw| {
        use objc2::runtime::{AnyObject, Sel};
        let wk = pw.inner() as *mut AnyObject;
        if wk.is_null() {
            return;
        }
        // SAFETY: `wk` is the main WKWebView, on the main thread; the private selector is only sent when it answers it.
        unsafe {
            let sel = Sel::register(c"_killWebContentProcess");
            let responds: bool = objc2::msg_send![&*wk, respondsToSelector: sel];
            if responds {
                let _: () = objc2::msg_send![&*wk, _killWebContentProcess];
            }
        }
    });
}

#[cfg(not(target_os = "macos"))]
fn kill_web_process(_: &AppHandle) {}

/// A webview's web content process ended (WebKit's `webViewWebContentProcessDidTerminate`): recorded for the main
/// page, and every page is reloaded (what Tauri does when nobody handles it).
pub fn web_process_ended<R: tauri::Runtime>(w: &tauri::Webview<R>) {
    if w.label() == "main"
        && let Some(l) = LIFE.get()
    {
        let text = lc::hang_record(&l.version, "the page's web process ended", 0, &l.dir.read_crumbs(), l.home.as_deref());
        let _ = l.dir.write_record(lc::RecordKind::Page, lc::now_ms(), l.pid, &text);
        l.dir.crumb(l.pid, "page-ended", "web content process terminated; reloading");
        l.page_seen.store(false, Ordering::Relaxed);
        *l.notice.lock().unwrap_or_else(|e| e.into_inner()) = Some(Notice { kind: "page", hang: false, when_ms: lc::now_ms() });
        drop_pages(w.app_handle());
    }
    let _ = w.reload();
}

// ---------------------------------------------------------------- commands

#[tauri::command(async)]
pub fn life_status() -> Option<Status> {
    LIFE.get().map(|l| l.status())
}

#[tauri::command(async)]
pub fn life_details() -> String {
    LIFE.get().map(|l| l.details()).unwrap_or_default()
}

#[tauri::command(async)]
pub fn life_dismiss() {
    if let Some(l) = LIFE.get() {
        l.dismiss();
    }
}

/// On the main thread: what was held back includes the voice key watcher (an NSEvent monitor).
#[tauri::command(async)]
pub fn life_start_normally(app: AppHandle) {
    let _ = app.run_on_main_thread(|| {
        if let Some(l) = LIFE.get() {
            l.start_normally();
        }
    });
}

/// The page's heartbeat: deliberately a plain (main-thread) command.
#[tauri::command]
pub fn life_beat() {
    if let Some(l) = LIFE.get() {
        l.beat();
    }
}

/// Self-test only (`relaunch` scenario): what the record says, for the scenario's checks.
#[tauri::command(async)]
pub fn life_selftest_info() -> serde_json::Value {
    let Some(l) = LIFE.get().filter(|l| l.selftest) else { return serde_json::Value::Null };
    serde_json::json!({
        "pid": l.pid,
        "started_ms": l.started_ms,
        "relaunched": l.relaunched,
        "safe": *l.safe.lock().unwrap_or_else(|e| e.into_inner()),
        "last": l.last,
        "watched": l.watched(),
        "relaunches": l.dir.read_relaunches(),
        "deferred": l.deferred.lock().unwrap_or_else(|e| e.into_inner()).len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_termination_signals_are_a_clean_quit() {
        for s in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            assert!(signal_is_clean_quit(s));
        }
        for s in [libc::SIGKILL, libc::SIGSEGV, libc::SIGABRT, libc::SIGBUS, libc::SIGUSR2] {
            assert!(!signal_is_clean_quit(s));
        }
    }

    #[test]
    fn an_overloaded_mac_gets_more_time() {
        let s = |per_core, memory_critical| crate::motion::Strain { per_core, memory_critical };
        assert_eq!(patient(PAGE_RELOAD_AFTER, s(1.5, false)), 25_000);
        assert_eq!(patient(PAGE_RELOAD_AFTER, s(12.0, false)), 75_000);
        assert_eq!(patient(END_AFTER, s(0.5, true)), 270_000);
    }

    #[test]
    fn a_hang_lasts_from_the_last_good_ping_to_the_first_one_after() {
        assert_eq!(hang_secs(1_000, 31_200), 30);
        assert_eq!(hang_secs(5_000, 4_000), 0);
    }
}
