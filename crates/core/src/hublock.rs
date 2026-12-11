//! The hub's mutex, timed: every hold that lasts longer than [`LONG_HOLD`] is reported (debug builds print where it
//! was taken; tests can assert on [`longest`]). Anything slow (a process walk, a chat-host round trip, git, a sleep)
//! belongs outside the hub lock: every window command waits behind whoever holds it.

use crate::hub::Hub;
use std::ops::{Deref, DerefMut};
use std::panic::Location;
use std::sync::{LockResult, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// A hold longer than this is reported.
pub const LONG_HOLD: Duration = Duration::from_millis(100);

/// The longest hold seen since the last [`reset_longest`], and where it was taken.
static LONGEST: Mutex<Option<(Duration, &'static Location<'static>)>> = Mutex::new(None);

pub struct HubMutex(Mutex<Hub>);

pub struct HubGuard<'a> {
    g: MutexGuard<'a, Hub>,
    at: Instant,
    site: &'static Location<'static>,
}

impl HubMutex {
    pub fn new(h: Hub) -> Self {
        Self(Mutex::new(h))
    }

    #[track_caller]
    pub fn lock(&self) -> LockResult<HubGuard<'_>> {
        let site = Location::caller();
        match self.0.lock() {
            Ok(g) => Ok(HubGuard { g, at: Instant::now(), site }),
            Err(e) => Err(PoisonError::new(HubGuard { g: e.into_inner(), at: Instant::now(), site })),
        }
    }

    /// The hub when it is free right now (Err: held, or poisoned).
    #[track_caller]
    pub fn try_lock(&self) -> Result<HubGuard<'_>, ()> {
        let site = Location::caller();
        self.0.try_lock().map(|g| HubGuard { g, at: Instant::now(), site }).map_err(|_| ())
    }
}

impl Deref for HubGuard<'_> {
    type Target = Hub;
    fn deref(&self) -> &Hub {
        &self.g
    }
}

impl DerefMut for HubGuard<'_> {
    fn deref_mut(&mut self) -> &mut Hub {
        &mut self.g
    }
}

impl Drop for HubGuard<'_> {
    fn drop(&mut self) {
        let held = self.at.elapsed();
        if held > LONG_HOLD {
            note(held, self.site);
        }
    }
}

fn note(held: Duration, site: &'static Location<'static>) {
    if cfg!(debug_assertions) {
        eprintln!("coool: the hub lock was held {} ms (taken at {site})", held.as_millis());
    }
    let mut l = LONGEST.lock().unwrap_or_else(|e| e.into_inner());
    if l.is_none_or(|(d, _)| held > d) {
        *l = Some((held, site));
    }
}

/// The longest hold over [`LONG_HOLD`] since the last [`reset_longest`] (None: none), with where it was taken.
pub fn longest() -> Option<(Duration, String)> {
    LONGEST.lock().unwrap_or_else(|e| e.into_inner()).map(|(d, s)| (d, s.to_string()))
}

pub fn reset_longest() {
    *LONGEST.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_hold_is_recorded_with_its_site() {
        let d = crate::loader::tests::tmpdir("hublock");
        let h = HubMutex::new(Hub::for_test(&d));
        {
            let _g = h.lock().unwrap();
            std::thread::sleep(LONG_HOLD + Duration::from_millis(20));
        }
        let (held, site) = longest().expect("recorded");
        assert!(held > LONG_HOLD && site.contains("hublock.rs"), "{held:?} {site}");
        assert!(h.try_lock().is_ok());
    }
}
