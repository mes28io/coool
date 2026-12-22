//! Minor 3: when a paired phone gets a push notification (docs/REMOTE.md "Push notifications"). Pure logic, no I/O:
//! the engine tells it what happened and asks what is due. A notification says only that a chat needs the person or
//! finished; which one is an opaque id ([`crate::proto::push_ref`]).
//!
//! The rules: nothing while the phone is using the app; a request gets [`DELAY_MS`] to be answered first (longer
//! while the person is at the Mac); a finished turn that starts again, or that ends while the person is at the Mac,
//! says nothing; what falls due together goes out as one; at most one every [`GAP_MS`] and [`PER_HOUR`] an hour.

use std::collections::{HashMap, HashSet, VecDeque};

/// A request answered, or a chat working again, within this long sends nothing.
pub const DELAY_MS: u64 = 5_000;
/// The same for a request while the person is at the Mac: they see it there.
pub const AT_MAC_MS: u64 = 30_000;
pub const GAP_MS: u64 = 30_000;
pub const PER_HOUR: usize = 30;
/// A phone counts as using the app this long after it was last heard from (it says so every 30 s while open).
pub const USING_MS: u64 = 75_000;
/// A phone that leaves the app has seen everything but the last moments.
const LEAVING_MS: u64 = 5_000;
/// Older than this it is no longer news.
const STALE_MS: u64 = 30 * 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Need,
    Done,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Need => "need",
            Kind::Done => "done",
        }
    }
}

#[derive(Debug)]
struct Item {
    kind: Kind,
    /// A request's id; a finished chat's session.
    key: String,
    session: String,
    at: u64,
}

#[derive(Default)]
struct Dev {
    items: Vec<Item>,
    using_until: u64,
    sent: VecDeque<u64>,
}

#[derive(Default)]
pub struct Planner {
    devices: HashMap<String, Dev>,
}

impl Planner {
    pub fn forget(&mut self, device: &str) {
        self.devices.remove(device);
    }

    /// The phone was heard from: it is using the app, and has what the Mac sent it. `leaving`: it said it is closing.
    pub fn heard(&mut self, device: &str, leaving: bool, now: u64) {
        let d = self.devices.entry(device.into()).or_default();
        d.using_until = if leaving { 0 } else { now + USING_MS };
        d.items.retain(|i| leaving && now.saturating_sub(i.at) < LEAVING_MS);
    }

    pub fn using(&self, device: &str, now: u64) -> bool {
        self.devices.get(device).is_some_and(|d| d.using_until > now)
    }

    pub fn add(&mut self, device: &str, kind: Kind, key: &str, session: &str, now: u64) {
        let d = self.devices.entry(device.into()).or_default();
        d.items.retain(|i| i.kind != kind || i.key != key);
        d.items.push(Item { kind, key: key.into(), session: session.into(), at: now });
    }

    /// The one notification to send this phone now, if any: its kind and the chat's session. `pending`: the requests
    /// still waiting; `busy`: the chats working or waiting again; `at_mac`: the person is using coool on the Mac.
    pub fn due(&mut self, device: &str, pending: &HashSet<&str>, busy: &HashSet<&str>, at_mac: bool, now: u64) -> Option<(Kind, String)> {
        let d = self.devices.get_mut(device)?;
        d.items.retain(|i| {
            now.saturating_sub(i.at) < STALE_MS
                && match i.kind {
                    Kind::Need => pending.contains(i.key.as_str()),
                    // At the Mac at any moment since it ended: they saw it, wherever they are when it falls due.
                    Kind::Done => !busy.contains(i.session.as_str()) && !at_mac,
                }
        });
        while d.sent.front().is_some_and(|t| now.saturating_sub(*t) >= 3_600_000) {
            d.sent.pop_front();
        }
        if d.using_until > now || d.sent.len() >= PER_HOUR || d.sent.back().is_some_and(|t| now.saturating_sub(*t) < GAP_MS) {
            return None;
        }
        let ripe = |i: &Item| now.saturating_sub(i.at) >= if at_mac { AT_MAC_MS } else { DELAY_MS };
        let kind = [Kind::Need, Kind::Done].into_iter().find(|k| d.items.iter().any(|i| i.kind == *k && ripe(i)))?;
        let session = d.items.iter().rev().find(|i| i.kind == kind && ripe(i))?.session.clone();
        // One notification for all of a kind (the text is the same); a request also speaks for its chat's end.
        d.items.retain(|i| i.kind != kind && i.session != session);
        d.sent.push_back(now);
        Some((kind, session))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: u64 = 1_000_000_000;

    fn set<'a>(v: &[&'a str]) -> HashSet<&'a str> {
        v.iter().copied().collect()
    }

    #[test]
    fn a_request_nobody_answers_is_sent_once() {
        let mut p = Planner::default();
        p.add("d", Kind::Need, "n1", "s1", T);
        assert_eq!(p.due("d", &set(&["n1"]), &set(&["s1"]), false, T + 1_000), None, "time to answer it first");
        assert_eq!(p.due("d", &set(&["n1"]), &set(&["s1"]), false, T + 5_000), Some((Kind::Need, "s1".into())));
        assert_eq!(p.due("d", &set(&["n1"]), &set(&["s1"]), false, T + 500_000), None, "once");
        p.add("d", Kind::Need, "n2", "s1", T + 600_000);
        assert_eq!(p.due("d", &set(&[]), &set(&[]), false, T + 610_000), None, "answered meanwhile");
    }

    #[test]
    fn nothing_while_the_phone_uses_the_app() {
        let mut p = Planner::default();
        p.heard("d", false, T);
        p.add("d", Kind::Need, "n1", "s1", T + 1_000);
        assert_eq!(p.due("d", &set(&["n1"]), &set(&[]), false, T + 20_000), None);
        // Heard again afterwards: it has the request on screen, so leaving later sends nothing for it.
        p.heard("d", false, T + 30_000);
        p.heard("d", true, T + 40_000);
        assert_eq!(p.due("d", &set(&["n1"]), &set(&[]), false, T + 60_000), None);
        // It went quiet without a word (no network, killed): what came since is sent once the lease ends.
        p.heard("d", false, T + 100_000);
        p.add("d", Kind::Need, "n2", "s1", T + 110_000);
        assert_eq!(p.due("d", &set(&["n2"]), &set(&[]), false, T + 100_000 + USING_MS), Some((Kind::Need, "s1".into())));
        // A request that came as the app was closing still counts.
        p.heard("d", false, T + 300_000);
        p.add("d", Kind::Need, "n3", "s1", T + 301_000);
        p.heard("d", true, T + 302_000);
        assert_eq!(p.due("d", &set(&["n3"]), &set(&[]), false, T + 307_000), Some((Kind::Need, "s1".into())));
    }

    #[test]
    fn at_the_mac_a_request_waits_longer_and_an_end_says_nothing() {
        let mut p = Planner::default();
        p.add("d", Kind::Need, "n1", "s1", T);
        p.add("d", Kind::Done, "s2", "s2", T);
        assert_eq!(p.due("d", &set(&["n1"]), &set(&[]), true, T + 10_000), None);
        assert_eq!(p.due("d", &set(&["n1"]), &set(&[]), true, T + 30_000), Some((Kind::Need, "s1".into())));
        assert_eq!(p.due("d", &set(&[]), &set(&[]), false, T + 90_000), None, "the end was seen on the Mac");
    }

    #[test]
    fn an_end_seen_on_the_mac_says_nothing_later() {
        let mut p = Planner::default();
        // At the Mac when it ends, gone from it before it falls due.
        p.add("d", Kind::Done, "s1", "s1", T);
        assert_eq!(p.due("d", &set(&[]), &set(&[]), true, T), None);
        assert_eq!(p.due("d", &set(&[]), &set(&[]), false, T + 6_000), None);
        p.add("d", Kind::Done, "s1", "s1", T + 10_000);
        assert_eq!(p.due("d", &set(&[]), &set(&[]), false, T + 15_000), Some((Kind::Done, "s1".into())), "away: told");
    }

    #[test]
    fn many_at_once_are_few() {
        let mut p = Planner::default();
        for i in 0..20 {
            p.add("d", Kind::Need, &format!("n{i}"), &format!("s{i}"), T);
            p.add("d", Kind::Done, &format!("e{i}"), &format!("e{i}"), T);
        }
        let ids: Vec<String> = (0..20).map(|i| format!("n{i}")).collect();
        let pending: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let sent: Vec<Kind> = (0..120).filter_map(|s| p.due("d", &pending, &set(&[]), false, T + 5_000 + s * 1_000)).map(|x| x.0).collect();
        assert_eq!(sent, [Kind::Need, Kind::Done], "one of each, 30 s apart");
        // A new request every minute all day: at most PER_HOUR an hour.
        let mut n = 0;
        for m in 0..120u64 {
            for half in 0..2 {
                let t = T + 1_000_000 + m * 60_000 + half * 30_000;
                p.add("d", Kind::Need, "x", "s", t);
                n += p.due("d", &set(&["x"]), &set(&[]), false, t + 5_000).is_some() as usize;
            }
        }
        assert!(n <= 3 * PER_HOUR && n >= PER_HOUR, "{n}");
    }

    #[test]
    fn a_chat_that_goes_on_working_has_not_finished() {
        let mut p = Planner::default();
        p.add("d", Kind::Done, "s1", "s1", T);
        assert_eq!(p.due("d", &set(&[]), &set(&["s1"]), false, T + 6_000), None);
        p.add("d", Kind::Done, "s1", "s1", T + 10_000);
        assert_eq!(p.due("d", &set(&[]), &set(&[]), false, T + 15_000), Some((Kind::Done, "s1".into())));
    }
}
