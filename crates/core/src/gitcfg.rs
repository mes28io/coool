//! Settings every `git` coool starts carries: git's automatic maintenance stays off.
//!
//! After many commands (commit, fetch, merge, worktree add, ...) git runs `gc --auto` / `maintenance run --auto` and
//! detaches into a forked child. In a multi-threaded process like coool that child can die on fork ("crashed on child
//! side of fork pre-exec", macOS crash reports "git ... responsible: coool"). So no call of ours starts it.

use std::process::Command;

/// `git` options, in front of the subcommand: no automatic gc, no automatic maintenance, never detached.
pub const NO_AUTO_MAINTENANCE: [&str; 6] = ["-c", "gc.auto=0", "-c", "maintenance.auto=false", "-c", "gc.autoDetach=false"];

/// Adds [`NO_AUTO_MAINTENANCE`] to `c`'s arguments (call before the subcommand is added).
pub fn quiet(c: &mut Command) -> &mut Command {
    c.args(NO_AUTO_MAINTENANCE)
}

#[cfg(test)]
pub fn has_all(args: &[String]) -> bool {
    ["gc.auto=0", "maintenance.auto=false", "gc.autoDetach=false"].iter().all(|w| args.iter().any(|a| a == w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_adds_the_three_settings() {
        let mut c = Command::new("git");
        quiet(&mut c).arg("status");
        let a: Vec<_> = c.get_args().map(|s| s.to_string_lossy().into_owned()).collect();
        assert!(has_all(&a), "{a:?}");
        assert_eq!(a.last().unwrap(), "status");
    }
}
