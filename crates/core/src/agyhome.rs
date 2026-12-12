//! coool's own Antigravity sign-in and each agy run's private state folder (APP_SPEC "Ladder 3.15").
//!
//! coool never uses the person's own agy login (their Keychain item, `~/.gemini/antigravity-cli`): it keeps a login of
//! its own in its data folder ([`login_dir`], which no wall lets an agent read), made by the person's own "Sign in to
//! Antigravity for coool" (agy's `login`, run with that folder as its home and [`FORCE_FILE_ENV`]). Every agy run coool
//! starts (a lane, a status call, a chat) gets a state folder of its own, given to agy as its `HOME` (agy keeps
//! everything in `$HOME/.gemini`; a chat's `agy acp` is also told `--gemini-dir <root>/.gemini`): seeded with a copy
//! of that login's token file, byte for byte ([`seed`]), and afterwards, when the run ended normally and agy refreshed
//! it, the copy goes back ([`copy_back`]); both under one lock ([`lock`]), so two runs never clobber it. coool never
//! parses the token: it checks only that it is a plain file of a sane size.
//!
//! Checked with agy 1.5.29 inside coool's wall: on a fresh state folder as `HOME`, `agy models` says "Please sign in"
//! and makes its folders there (`.gemini/antigravity-cli`, `.gemini/config`), `agy login --status` says "not signed
//! in", and with a stand-in token file there it fails reading that file: it looks nowhere else. agy's top level takes
//! no `--gemini-dir` (only `agy acp` does), hence `HOME`.

use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// coool's Antigravity folder, under the home folder (inside coool's data folder, closed to every wall).
pub const DIR: &str = "Library/Application Support/coool/agy";
/// In it: coool's own login (an agy state folder holding only what `agy login` wrote).
pub const LOGIN: &str = "login";
/// In it: each Antigravity chat's own state folder, named by its id ([`chat_id_ok`]).
pub const CHATS: &str = "chats";
/// In it: the lock every seed and copy-back takes.
pub const LOCK: &str = "login.lock";
/// In it: the script the person's sign-in opens in Terminal.
pub const SIGN_IN_SCRIPT: &str = "sign-in.command";
/// agy's own folder inside a state folder (its `$HOME/.gemini`, what `agy acp --gemini-dir` names).
pub const GEMINI: &str = ".gemini";
/// agy's application folder inside a state folder (its `--app-data-dir` default, in its gemini folder).
pub const APP_DIR: &str = ".gemini/antigravity-cli";
/// agy's file-based token, in [`APP_DIR`].
pub const TOKEN: &str = "antigravity-oauth-token";
/// Makes agy keep its token in that file, never in the Keychain.
pub const FORCE_FILE_ENV: &str = "AGY_CLI_FORCE_FILE_TOKEN_STORAGE";
/// The flag that points `agy acp` at its gemini folder (`<state folder>/.gemini`; agy's top level takes none, and
/// refuses a rooted `--app-data-dir`).
pub const STATE_FLAG: &str = "--gemini-dir";
/// The largest token file coool copies (agy's are well under 4 KiB; an enterprise sign-in may be larger).
pub const TOKEN_MAX: u64 = 256 * 1024;

/// What the person is told wherever an Antigravity run needs coool's sign-in and has none.
pub const SIGN_IN_NEEDED: &str = "Antigravity isn't signed in for coool. Open coool's Settings > Ladder (or Usage) and click \"Sign in to Antigravity for coool\": coool uses a sign-in of its own, never your agy login.";

pub fn base(home: &Path) -> PathBuf {
    home.join(DIR)
}

pub fn login_dir(home: &Path) -> PathBuf {
    base(home).join(LOGIN)
}

pub fn chats_dir(home: &Path) -> PathBuf {
    base(home).join(CHATS)
}

/// The token file of the state folder `root`.
pub fn token_in(root: &Path) -> PathBuf {
    root.join(APP_DIR).join(TOKEN)
}

/// A chat's state folder id: 32 lowercase hex digits (coool makes them, [`new_chat_id`]).
pub fn chat_id_ok(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A new chat id from the system's random source.
pub fn new_chat_id() -> std::io::Result<String> {
    crate::chat::acp::walls::secret().map(|s| s[..32].to_string())
}

/// The state folder of the chat `id` (None: not one of coool's ids).
pub fn chat_root(home: &Path, id: &str) -> Option<PathBuf> {
    chat_id_ok(id).then(|| chats_dir(home).join(id))
}

/// The chat id a chat's gemini folder `path` names: exactly `<home>/<DIR>/chats/<id>/.gemini` (as given: no `..`, no
/// trailing slash), else None.
pub fn chat_id_of(home: &Path, path: &str) -> Option<String> {
    let rest = path.strip_prefix(&format!("{}/", chats_dir(home).to_string_lossy()))?.strip_suffix(&format!("/{GEMINI}"))?;
    chat_id_ok(rest).then(|| rest.to_string())
}

/// A state folder's gemini folder (what `agy acp --gemini-dir` is given).
pub fn gemini_dir(root: &Path) -> PathBuf {
    root.join(GEMINI)
}

/// Makes a state folder and its agy folders (`.gemini`, `.gemini/antigravity-cli`), each 0700 if new.
pub fn own_state(root: &Path) -> Result<(), String> {
    own_dir(root)?;
    own_dir(&root.join(GEMINI))?;
    own_dir(&root.join(APP_DIR))
}

/// The account's home folder (from the password database, never `$HOME`).
pub fn account_home() -> Option<PathBuf> {
    crate::safefs::account_home()
}

/// A token file as coool accepts it: a plain file (no link), not empty, at most [`TOKEN_MAX`] bytes. Its time.
fn plain_token(p: &Path) -> Option<SystemTime> {
    let m = std::fs::symlink_metadata(p).ok()?;
    (m.file_type().is_file() && m.len() > 0 && m.len() <= TOKEN_MAX).then(|| m.modified().ok()).flatten()
}

/// Whether coool's own Antigravity login is there (its token file present; never read for this).
pub fn signed_in(home: &Path) -> bool {
    plain_token(&token_in(&login_dir(home))).is_some()
}

/// Makes `d` if missing (0700, never through a link) and checks it is a real folder of this user.
pub fn own_dir(d: &Path) -> Result<(), String> {
    match std::fs::DirBuilder::new().mode(0o700).create(d) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("{}: {e}", d.display())),
    }
    let me = unsafe { libc::getuid() };
    match std::fs::symlink_metadata(d) {
        Ok(m) if m.file_type().is_dir() && m.uid() == me => Ok(()),
        _ => Err(format!("{} isn't a folder of coool's", d.display())),
    }
}

/// [`own_dir`] for coool's Antigravity folder and the folder in it named `sub` (each component under the home folder
/// that is missing made 0700).
pub fn own_tree(home: &Path, sub: &[&str]) -> Result<PathBuf, String> {
    let mut d = home.to_path_buf();
    for c in DIR.split('/').chain(sub.iter().flat_map(|s| s.split('/'))) {
        d.push(c);
        own_dir(&d)?;
    }
    Ok(d)
}

/// The lock on coool's login (held while it lives).
pub struct Lock(#[allow(dead_code)] std::fs::File);

/// Takes the lock on coool's login (waits for another run's seed or copy-back).
pub fn lock(home: &Path) -> Result<Lock, String> {
    let b = own_tree(home, &[])?;
    let p = b.join(LOCK);
    let f = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).custom_flags(libc::O_NOFOLLOW).mode(0o600).open(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    use std::os::fd::AsRawFd;
    // SAFETY: flock on a descriptor this function owns.
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(format!("{}: {}", p.display(), std::io::Error::last_os_error()));
    }
    Ok(Lock(f))
}

/// Copies the token file `from` to `to` (a new file beside it, then renamed over it: never through a link), byte for
/// byte, keeping its time. `to`'s folder must exist.
fn copy_token(from: &Path, to: &Path) -> Result<(), String> {
    let t = plain_token(from).ok_or_else(|| format!("{} isn't a token file", from.display()))?;
    let bytes = std::fs::read(from).map_err(|e| format!("{}: {e}", from.display()))?;
    if bytes.is_empty() || bytes.len() as u64 > TOKEN_MAX {
        return Err(format!("{} changed while it was read", from.display()));
    }
    let dir = to.parent().ok_or("no folder")?;
    let tmp = dir.join(format!(".{TOKEN}.{}", new_chat_id().map_err(|e| e.to_string())?));
    let res = (|| -> std::io::Result<()> {
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).custom_flags(libc::O_NOFOLLOW).mode(0o600).open(&tmp)?;
        f.write_all(&bytes)?;
        f.set_modified(t)?;
        f.sync_all()?;
        std::fs::rename(&tmp, to)
    })();
    if let Err(e) = res {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{}: {e}", to.display()));
    }
    Ok(())
}

/// Why a run couldn't be seeded.
#[derive(Debug, PartialEq, Eq)]
pub enum SeedError {
    /// coool's login isn't there ([`SIGN_IN_NEEDED`]).
    NotSignedIn,
    Failed(String),
}

/// Seeds the state folder `root` (coool's to make: a lane's or status call's fresh one, a chat's own) with coool's
/// login: `<root>/.gemini/antigravity-cli` made (0700) and the token copied into it byte for byte, its time kept (so
/// [`copy_back`] can tell whether agy refreshed it). Any token already in `root` is replaced. Under [`lock`].
pub fn seed(home: &Path, root: &Path) -> Result<(), SeedError> {
    own_state(root).map_err(SeedError::Failed)?;
    let _l = lock(home).map_err(SeedError::Failed)?;
    let from = token_in(&login_dir(home));
    if plain_token(&from).is_none() {
        return Err(SeedError::NotSignedIn);
    }
    copy_token(&from, &token_in(root)).map_err(SeedError::Failed)
}

/// After a run on the state folder `root`: when it ended normally (`normal`) and agy left a newer token there than
/// coool's login has, that file goes back to the login (byte for byte, under [`lock`]). Nothing when coool's login
/// is gone meanwhile (the person signed coool out). Returns whether it copied.
pub fn copy_back(home: &Path, root: &Path, normal: bool) -> Result<bool, String> {
    if !normal {
        return Ok(false);
    }
    let from = token_in(root);
    let Some(ran) = plain_token(&from) else { return Ok(false) };
    let _l = lock(home)?;
    let to = token_in(&login_dir(home));
    let Some(have) = plain_token(&to) else { return Ok(false) };
    if ran <= have {
        return Ok(false);
    }
    copy_token(&from, &to)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Home(PathBuf);
    impl Home {
        fn new(tag: &str) -> Home {
            let p = std::env::temp_dir().join(format!("coool-agyhome-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(p.join("Library/Application Support")).unwrap();
            Home(std::fs::canonicalize(&p).unwrap())
        }
        fn sign_in(&self, body: &[u8]) {
            let d = own_tree(&self.0, &[LOGIN, APP_DIR]).unwrap();
            std::fs::write(d.join(TOKEN), body).unwrap();
        }
    }
    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn age(p: &Path, secs: u64) {
        let f = std::fs::File::options().write(true).open(p).unwrap();
        f.set_modified(SystemTime::now() - std::time::Duration::from_secs(secs)).unwrap();
    }

    #[test]
    fn chat_ids_and_roots() {
        let id = new_chat_id().unwrap();
        assert!(chat_id_ok(&id) && id != new_chat_id().unwrap());
        for bad in ["", "..", "../x", "ABCDEF0123456789abcdef0123456789", "0123456789abcdef0123456789abcde", "0123456789abcdef0123456789abcdef0", "0123456789abcdef/123456789abcdef"] {
            assert!(!chat_id_ok(bad), "{bad}");
            assert!(chat_root(Path::new("/Users/dev"), bad).is_none());
        }
        let h = Path::new("/Users/dev");
        let r = chat_root(h, &id).unwrap();
        assert_eq!(r, PathBuf::from(format!("/Users/dev/Library/Application Support/coool/agy/chats/{id}")));
        let g = gemini_dir(&r);
        assert_eq!(chat_id_of(h, &g.to_string_lossy()), Some(id.clone()));
        for odd in [r.display().to_string(), format!("{}/", g.display()), format!("{}/x", g.display()), format!("{}/.gemini/.gemini", r.display()), format!("/Users/dev/Library/Application Support/coool/agy/chats/../login/{id}/.gemini"), format!("/Users/other/Library/Application Support/coool/agy/chats/{id}/.gemini"), format!("/Users/dev/.gemini/{id}/.gemini"), "/Users/dev/Library/Application Support/coool/agy/login/.gemini".to_string()] {
            assert_eq!(chat_id_of(h, &odd), None, "{odd}");
        }
    }

    /// The build-chat program check counts every chat's state folder as writable (and only coool's chats folder).
    #[test]
    fn the_exe_check_knows_the_chats_folder() {
        assert_eq!(crate::chat::acp::walls::AGY_STATE, [format!("{DIR}/{CHATS}").as_str()]);
        assert_eq!(login_dir(Path::new("/Users/dev")), PathBuf::from("/Users/dev/Library/Application Support/coool/agy/login"));
        assert_eq!(token_in(Path::new("/r")), PathBuf::from("/r/.gemini/antigravity-cli/antigravity-oauth-token"));
    }

    /// No login: nothing is seeded and nothing comes back; the run's folder is still made (0700).
    #[test]
    fn no_login_no_seed() {
        let h = Home::new("none");
        assert!(!signed_in(&h.0));
        let root = h.0.join("run");
        assert_eq!(seed(&h.0, &root), Err(SeedError::NotSignedIn));
        assert!(root.join(APP_DIR).is_dir() && !token_in(&root).exists());
        assert_eq!(std::fs::metadata(&root).unwrap().mode() & 0o777, 0o700);
        std::fs::write(token_in(&root), b"made in the run").unwrap();
        assert_eq!(copy_back(&h.0, &root, true), Ok(false), "a run never creates coool's login");
        assert!(!signed_in(&h.0));
    }

    /// Seeded byte for byte with its time kept; copied back only when the run ended normally and agy left a newer
    /// one; never when the login is older than nothing, links refused.
    #[test]
    fn seed_and_copy_back() {
        let h = Home::new("seed");
        h.sign_in(b"TOKEN-1");
        assert!(signed_in(&h.0));
        let login = token_in(&login_dir(&h.0));
        age(&login, 600);
        let base_mode = std::fs::metadata(base(&h.0)).unwrap().mode() & 0o777;
        assert_eq!(base_mode, 0o700);
        let root = h.0.join("run");
        seed(&h.0, &root).unwrap();
        assert_eq!(std::fs::read(token_in(&root)).unwrap(), b"TOKEN-1");
        assert_eq!(std::fs::metadata(token_in(&root)).unwrap().modified().unwrap(), std::fs::metadata(&login).unwrap().modified().unwrap());
        assert_eq!(std::fs::metadata(token_in(&root)).unwrap().mode() & 0o777, 0o600);
        // Untouched by the run: nothing goes back.
        assert_eq!(copy_back(&h.0, &root, true), Ok(false));
        // Refreshed, but the run didn't end normally: nothing goes back.
        std::fs::write(token_in(&root), b"TOKEN-2").unwrap();
        assert_eq!(copy_back(&h.0, &root, false), Ok(false));
        assert_eq!(std::fs::read(&login).unwrap(), b"TOKEN-1");
        // Ended normally: back, byte for byte.
        assert_eq!(copy_back(&h.0, &root, true), Ok(true));
        assert_eq!(std::fs::read(&login).unwrap(), b"TOKEN-2");
        // An older run's token never replaces a newer login.
        let old = h.0.join("old");
        seed(&h.0, &old).unwrap();
        std::fs::write(token_in(&old), b"TOKEN-OLD").unwrap();
        age(&token_in(&old), 3600);
        assert_eq!(copy_back(&h.0, &old, true), Ok(false));
        assert_eq!(std::fs::read(&login).unwrap(), b"TOKEN-2");
        // A link (to anything) or an empty or huge file in the run is never copied back.
        for (name, make) in [("link", 0), ("empty", 1), ("huge", 2)] {
            let r = h.0.join(name);
            seed(&h.0, &r).unwrap();
            let t = token_in(&r);
            std::fs::remove_file(&t).unwrap();
            match make {
                0 => std::os::unix::fs::symlink(h.0.join("elsewhere"), &t).unwrap(),
                1 => std::fs::write(&t, b"").unwrap(),
                _ => std::fs::write(&t, vec![b'x'; TOKEN_MAX as usize + 1]).unwrap(),
            }
            if make == 0 {
                std::fs::write(h.0.join("elsewhere"), b"FROM-A-LINK").unwrap();
            }
            assert_eq!(copy_back(&h.0, &r, true), Ok(false), "{name}");
            assert_eq!(std::fs::read(&login).unwrap(), b"TOKEN-2", "{name}");
        }
        // A run's token that is a link is replaced by the seed, not written through.
        let r = h.0.join("through");
        own_tree(&h.0, &[]).unwrap();
        std::fs::create_dir_all(r.join(APP_DIR)).unwrap();
        std::fs::write(h.0.join("target"), b"KEEP").unwrap();
        std::os::unix::fs::symlink(h.0.join("target"), token_in(&r)).unwrap();
        seed(&h.0, &r).unwrap();
        assert_eq!(std::fs::read(h.0.join("target")).unwrap(), b"KEEP");
        assert!(std::fs::symlink_metadata(token_in(&r)).unwrap().file_type().is_file());
        // Signed out meanwhile: nothing comes back.
        std::fs::remove_file(&login).unwrap();
        std::fs::write(token_in(&root), b"TOKEN-3").unwrap();
        assert_eq!(copy_back(&h.0, &root, true), Ok(false));
        assert!(!signed_in(&h.0));
    }

    /// A login that is a link isn't a login.
    #[test]
    fn a_linked_login_is_no_login() {
        let h = Home::new("link");
        let d = own_tree(&h.0, &[LOGIN, APP_DIR]).unwrap();
        std::fs::write(h.0.join("theirs"), b"T").unwrap();
        std::os::unix::fs::symlink(h.0.join("theirs"), d.join(TOKEN)).unwrap();
        assert!(!signed_in(&h.0));
        assert_eq!(seed(&h.0, &h.0.join("r")), Err(SeedError::NotSignedIn));
    }

    /// Two runs at once: the lock keeps each copy whole.
    #[test]
    fn concurrent_copies_stay_whole() {
        let h = Home::new("race");
        h.sign_in(&[b'a'; 2000]);
        age(&token_in(&login_dir(&h.0)), 600);
        let hs: Vec<_> = (0..8u8)
            .map(|i| {
                let home = h.0.clone();
                std::thread::spawn(move || {
                    let r = home.join(format!("r{i}"));
                    for _ in 0..20 {
                        seed(&home, &r).unwrap();
                        std::fs::write(token_in(&r), vec![b'b' + i; 2000]).unwrap();
                        copy_back(&home, &r, true).unwrap();
                    }
                })
            })
            .collect();
        for t in hs {
            t.join().unwrap();
        }
        let b = std::fs::read(token_in(&login_dir(&h.0))).unwrap();
        assert_eq!(b.len(), 2000);
        assert!(b.iter().all(|x| *x == b[0]), "one run's token, whole");
    }
}
