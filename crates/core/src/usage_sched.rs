//! When OpenCode's and Antigravity's usage is read again by itself (Claude's and Codex's are the
//! [`crate::usage::UsageMonitor`]'s). Pure: the caller keeps a [`Track`] per provider and asks [`due`].
//!
//! Rules, shared with Claude's and Codex's: a reading older than [`STALE_MS`] is stale; the app being in use
//! (focused, or recently so) is what makes a background read worthwhile. Not more often than every [`BASE_MS`]
//! per provider; a failed read doubles the wait (up to [`MAX_MS`]) and a good one resets it; the old reading is
//! kept meanwhile.

/// The shortest wait between two reads of one provider.
pub const BASE_MS: u64 = 5 * 60_000;
/// The longest wait after repeated failures.
pub const MAX_MS: u64 = 60 * 60_000;
/// A reading older than this is stale (the same threshold as Claude's and Codex's).
pub const STALE_MS: u64 = 15 * 60_000;
/// After app start nothing is read before this (launch is never blocked).
pub const START_DELAY_MS: u64 = 20_000;

/// What one provider's reads have done so far.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Track {
    /// When the last good reading was taken (0: none).
    pub last_ok_ms: u64,
    /// When a read was last started (0: never).
    pub last_try_ms: u64,
    /// Failed reads in a row.
    pub fails: u32,
    /// A read is running now.
    pub in_flight: bool,
}

impl Track {
    /// A read started at `now`.
    pub fn started(&mut self, now: u64) {
        self.last_try_ms = now;
        self.in_flight = true;
    }

    /// The read ended: `ok` is a good reading (resets the backoff), else one more failure.
    pub fn ended(&mut self, now: u64, ok: bool) {
        self.in_flight = false;
        if ok {
            self.last_ok_ms = now;
            self.fails = 0;
        } else {
            self.fails = self.fails.saturating_add(1);
        }
    }
}

/// The wait after `fails` failures in a row: [`BASE_MS`], doubled each time, at most [`MAX_MS`].
pub fn interval_ms(fails: u32) -> u64 {
    BASE_MS.saturating_mul(1u64 << fails.min(10)).min(MAX_MS)
}

/// What asks for a read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// The background tick (app start and the interval).
    Tick,
    /// The usage page or popover opened.
    Opened,
    /// A lane or helper on this provider finished.
    LaneDone,
}

/// Everything [`due`] looks at.
#[derive(Clone, Copy, Debug)]
pub struct Ask {
    pub now: u64,
    /// When the app started.
    pub started_ms: u64,
    pub track: Track,
    /// Installed and signed in (or not known to be signed out).
    pub ready: bool,
    /// Not a self-test.
    pub allowed: bool,
    /// The app is in use (focused, or recently).
    pub active: bool,
    pub event: Event,
}

/// Whether to read this provider now.
pub fn due(a: &Ask) -> bool {
    if !a.allowed || !a.ready || a.track.in_flight || a.now.saturating_sub(a.started_ms) < START_DELAY_MS {
        return false;
    }
    let t = &a.track;
    let waited = t.last_try_ms == 0 || a.now.saturating_sub(t.last_try_ms) >= interval_ms(t.fails);
    if !waited {
        return false;
    }
    let stale = t.last_ok_ms == 0 || a.now.saturating_sub(t.last_ok_ms) > STALE_MS;
    match a.event {
        Event::Tick => a.active,
        Event::Opened => stale,
        Event::LaneDone => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_000_000;
    fn ask(event: Event) -> Ask {
        Ask { now: T0 + 3_600_000, started_ms: T0, track: Track::default(), ready: true, allowed: true, active: true, event }
    }

    #[test]
    fn backoff_doubles_to_an_hour_and_resets() {
        let m = 60_000;
        assert_eq!([0, 1, 2, 3, 4, 5, 9, 40].map(interval_ms), [5 * m, 10 * m, 20 * m, 40 * m, 60 * m, 60 * m, 60 * m, 60 * m]);
        let mut t = Track::default();
        t.started(10);
        t.ended(20, false);
        t.started(30);
        t.ended(40, false);
        assert_eq!((t.fails, t.last_ok_ms, t.in_flight), (2, 0, false));
        t.started(50);
        t.ended(60, true);
        assert_eq!((t.fails, t.last_ok_ms), (0, 60));
    }

    #[test]
    fn never_tried_is_read_after_the_start_delay_only() {
        let mut a = ask(Event::Tick);
        assert!(due(&a));
        a.now = T0 + START_DELAY_MS - 1;
        assert!(!due(&a));
        a.now = T0 + START_DELAY_MS;
        assert!(due(&a));
    }

    #[test]
    fn not_more_often_than_five_minutes() {
        let mut a = ask(Event::Tick);
        a.track = Track { last_ok_ms: a.now - 1000, last_try_ms: a.now - BASE_MS + 1, ..Default::default() };
        assert!(!due(&a));
        a.track.last_try_ms = a.now - BASE_MS;
        assert!(due(&a));
        a.event = Event::LaneDone;
        a.track.last_try_ms = a.now - BASE_MS + 1;
        assert!(!due(&a));
    }

    #[test]
    fn failures_wait_longer_and_keep_waiting() {
        let mut a = ask(Event::Tick);
        a.track = Track { last_ok_ms: 5, last_try_ms: a.now - 30 * 60_000, fails: 3, in_flight: false };
        assert!(!due(&a)); // 40 min wanted
        a.track.last_try_ms = a.now - 40 * 60_000;
        assert!(due(&a));
        a.track.fails = 20;
        a.track.last_try_ms = a.now - 59 * 60_000;
        assert!(!due(&a));
    }

    #[test]
    fn opening_reads_only_a_stale_reading() {
        let mut a = ask(Event::Opened);
        a.track = Track { last_ok_ms: a.now - STALE_MS, last_try_ms: a.now - STALE_MS, ..Default::default() };
        assert!(!due(&a));
        a.track.last_ok_ms = a.now - STALE_MS - 1;
        assert!(due(&a));
        // Opening works even when the window isn't focused; the tick does not.
        a.active = false;
        assert!(due(&a));
        a.event = Event::Tick;
        assert!(!due(&a));
    }

    #[test]
    fn a_lane_finishing_reads_a_fresh_enough_reading_too() {
        let mut a = ask(Event::LaneDone);
        a.track = Track { last_ok_ms: a.now - 6 * 60_000, last_try_ms: a.now - 6 * 60_000, ..Default::default() };
        assert!(due(&a));
    }

    #[test]
    fn never_when_not_ready_forbidden_or_already_reading() {
        for e in [Event::Tick, Event::Opened, Event::LaneDone] {
            let mut a = ask(e);
            assert!(due(&a));
            a.ready = false;
            assert!(!due(&a));
            a = ask(e);
            a.allowed = false;
            assert!(!due(&a));
            a = ask(e);
            a.track.in_flight = true;
            assert!(!due(&a));
        }
    }
}
