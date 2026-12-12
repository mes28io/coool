//! coool's own Antigravity sign-in and each agy run's private state folder (APP_SPEC "Ladder 3.15").
//!
//! coool never uses the person's own agy login (their Keychain item, `~/.gemini/antigravity-cli`): it keeps a login of
//! its own in its data folder ([`login_dir`], which no wall lets an agent read), made by the person's own "Sign in to
//! Antigravity for coool" (agy's `login`, run with that folder as its home and [`FORCE_FILE_ENV`]). Every agy run coool
//! starts (a lane, a status call, a chat) gets a state folder of its own, given to agy as its `HOME` (agy keeps
//! everything in `$HOME/.gemini`; a chat's `agy acp` is also told `--gemini-dir <root>/.gemini`): seeded with a copy
//! of that login's token file, byte for byte ([`seed`]). Nothing ever goes back: a run can't replace coool's login
//! (a swapped token would sign every later run into someone else's account), and no wall can write the login folder;
//! only the person's own sign-in sets it ([`adopt_sign_in`]), under one lock ([`lock`]) with the seeds. When agy says
//! coool's sign-in no longer works, coool says so plainly ([`SIGN_IN_EXPIRED`]). coool never parses the token: it
//! checks only that it is a plain file of a sane size.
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

/// Makes `d` if missing (0700, never through a link) and checks it is a real folder of this user, private: no
/// access for the group or others and no access-control list (an existing folder that isn't is refused, never fixed).
pub fn own_dir(d: &Path) -> Result<(), String> {
    made_dir(d)?;
    private_dir(d)
}

/// `d` made if missing (0700) and a real folder of this user (a shared one, such as `~/Library`, keeps its mode).
fn made_dir(d: &Path) -> Result<(), String> {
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

/// Whether `d` (a real folder, no link) is private: mode without group or other bits, and no extended ACL.
fn private_dir(d: &Path) -> Result<(), String> {
    let m = std::fs::symlink_metadata(d).map_err(|e| format!("{}: {e}", d.display()))?;
    if !m.file_type().is_dir() || m.mode() & 0o077 != 0 {
        return Err(format!("{} is open to other accounts (mode {:o}): coool keeps its Antigravity sign-in only in a private folder (chmod 700 it, or remove it and sign in again)", d.display(), m.mode() & 0o777));
    }
    if has_acl(d) {
        return Err(format!("{} has an access list (ACL): coool keeps its Antigravity sign-in only in a private folder (remove the ACL with chmod -N, or remove the folder and sign in again)", d.display()));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn has_acl(p: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    unsafe extern "C" {
        fn acl_get_link_np(path: *const libc::c_char, ty: libc::c_int) -> *mut libc::c_void;
        fn acl_get_entry(acl: *mut libc::c_void, id: libc::c_int, entry: *mut *mut libc::c_void) -> libc::c_int;
        fn acl_free(p: *mut libc::c_void) -> libc::c_int;
    }
    const ACL_TYPE_EXTENDED: libc::c_int = 0x100;
    const ACL_FIRST_ENTRY: libc::c_int = 0;
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else { return true };
    // SAFETY: a NUL-terminated path; the ACL returned is freed here.
    unsafe {
        let acl = acl_get_link_np(c.as_ptr(), ACL_TYPE_EXTENDED);
        if acl.is_null() {
            return false;
        }
        let mut e: *mut libc::c_void = std::ptr::null_mut();
        let any = acl_get_entry(acl, ACL_FIRST_ENTRY, &mut e) == 0;
        acl_free(acl);
        any
    }
}
#[cfg(not(target_os = "macos"))]
fn has_acl(_: &Path) -> bool {
    false
}

/// coool's Antigravity folder and the folder in it named `sub`: the folders above it (`~/Library`, coool's data
/// folder) made if missing and left as they are; `agy` and everything below made 0700 and required private
/// ([`own_dir`]).
pub fn own_tree(home: &Path, sub: &[&str]) -> Result<PathBuf, String> {
    let mut d = home.to_path_buf();
    let parts: Vec<&str> = DIR.split('/').collect();
    for (i, c) in parts.iter().chain(sub.iter().flat_map(|s| s.split('/')).collect::<Vec<_>>().iter()).enumerate() {
        d.push(c);
        if i + 1 < parts.len() { made_dir(&d)? } else { own_dir(&d)? }
    }
    Ok(d)
}

/// The lock on coool's login (held while it lives).
pub struct Lock(#[allow(dead_code)] std::fs::File);

/// Takes the lock on coool's login (waits for another run's seed or a sign-in being taken).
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
    use std::io::Read as _;
    // Opened once, never through a link; what is read is what was checked (the descriptor's own file), at most
    // TOKEN_MAX bytes.
    let src = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(from).map_err(|e| format!("{}: {e}", from.display()))?;
    let m = src.metadata().map_err(|e| format!("{}: {e}", from.display()))?;
    if !m.file_type().is_file() || m.len() == 0 || m.len() > TOKEN_MAX || m.uid() != unsafe { libc::getuid() } || m.nlink() != 1 {
        return Err(format!("{} isn't a token file", from.display()));
    }
    let t = m.modified().map_err(|e| format!("{}: {e}", from.display()))?;
    let mut bytes = Vec::new();
    src.take(TOKEN_MAX + 1).read_to_end(&mut bytes).map_err(|e| format!("{}: {e}", from.display()))?;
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
/// a run can't make it look newer by accident). Any token already in `root` is replaced. Under [`lock`].
pub fn seed(home: &Path, root: &Path) -> Result<(), SeedError> {
    own_state(root).map_err(SeedError::Failed)?;
    let _l = lock(home).map_err(SeedError::Failed)?;
    let login = login_dir(home);
    let from = token_in(&login);
    if plain_token(&from).is_none() {
        return Err(SeedError::NotSignedIn);
    }
    // The login's folders private all the way down, or no copy of it at all.
    for d in [base(home), login.clone(), login.join(GEMINI), login.join(APP_DIR)] {
        private_dir(&d).map_err(SeedError::Failed)?;
    }
    copy_token(&from, &token_in(root)).map_err(SeedError::Failed)
}

/// The person's own sign-in ("Sign in to Antigravity for coool"), finished: agy's `login` ran in its wall on the
/// fresh folder `root` (never coool's login folder, which no wall can write) and left its token there; that file
/// becomes coool's login (byte for byte, under [`lock`]), replacing any older one. No agy run ever copies anything
/// back (APP_SPEC "Ladder 3.15"): each run gets a fresh copy of coool's token, and nothing a run does reaches it.
/// Returns whether there was a token to take.
pub fn adopt_sign_in(home: &Path, root: &Path) -> Result<bool, String> {
    let from = token_in(root);
    if plain_token(&from).is_none() {
        return Ok(false);
    }
    let login = own_tree(home, &[LOGIN])?;
    own_state(&login)?;
    let _l = lock(home)?;
    copy_token(&from, &token_in(&login))?;
    Ok(true)
}

/// A lease: an exclusive lock on a file, held while a run lives (its descriptor may be passed on to the run itself,
/// so it holds even when the process that took it is gone). A folder whose lease is held is never swept.
pub struct Lease(pub std::fs::File);

/// Takes the lease file `path` (made 0600 if missing, never through a link). `wait`: wait for it; else an error when
/// another run holds it.
pub fn take_lease(path: &Path, wait: bool) -> Result<Lease, String> {
    use std::os::fd::AsRawFd;
    // Made, then held read-only (a run it is passed on to gets a descriptor it can't write through).
    drop(std::fs::OpenOptions::new().write(true).create(true).truncate(false).custom_flags(libc::O_NOFOLLOW).mode(0o600).open(path).map_err(|e| format!("{}: {e}", path.display()))?);
    let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let op = if wait { libc::LOCK_EX } else { libc::LOCK_EX | libc::LOCK_NB };
    // SAFETY: flock on a descriptor this function owns.
    if unsafe { libc::flock(f.as_raw_fd(), op) } != 0 {
        return Err(format!("{} is in use by another run", path.display()));
    }
    Ok(Lease(f))
}

/// Whether the lease file `path` is held by a run (a missing file is no lease).
pub fn leased(path: &Path) -> bool {
    use std::os::fd::AsRawFd;
    let Ok(f) = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(path) else { return false };
    // SAFETY: flock on a descriptor this function owns (released when it closes).
    unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) != 0 }
}

/// A chat's lease file: beside its state folder (`chats/<id>.lease`), where its wall can't reach.
pub fn chat_lease_path(home: &Path, id: &str) -> PathBuf {
    chats_dir(home).join(format!("{id}.lease"))
}

/// A chat's run ended (or never started): the copy of coool's token leaves its state folder; its conversation stays.
pub fn end_chat_run(root: &Path) {
    let _ = std::fs::remove_file(token_in(root));
}

/// At coool's start: every chat state folder no run holds is reconciled with coool's chat records (`recorded`: the
/// state folder ids they name). A recorded one keeps its conversation but loses any copy of coool's token; one no
/// record names goes, with its lease file. A held one is left alone. Returns how many folders went.
pub fn reconcile(home: &Path, recorded: &std::collections::HashSet<String>) -> usize {
    let Ok(rd) = std::fs::read_dir(chats_dir(home)) else { return 0 };
    let mut gone = 0;
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let id = name.strip_suffix(".lease").unwrap_or(&name).to_string();
        if !chat_id_ok(&id) || leased(&chat_lease_path(home, &id)) {
            continue;
        }
        if name.ends_with(".lease") {
            if !recorded.contains(&id) && !chats_dir(home).join(&id).exists() {
                let _ = std::fs::remove_file(e.path());
            }
            continue;
        }
        if !e.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        if recorded.contains(&id) {
            end_chat_run(&e.path());
        } else if std::fs::remove_dir_all(e.path()).is_ok() {
            let _ = std::fs::remove_file(chat_lease_path(home, &id));
            gone += 1;
        }
    }
    gone
}

/// What coool says when agy, given coool's sign-in, answers that it isn't signed in: Google no longer takes it.
pub const SIGN_IN_EXPIRED: &str = "coool's Antigravity sign-in has expired: sign in again (Settings > Ladder > \"Sign in to Antigravity for coool\").";

/// Whether agy's output says it has no usable sign-in (agy 1.5.29's words: "Please sign in", "not signed in", the
/// sign-in page's address a signed-out `-p` prints, a token it can't use).
pub fn says_signed_out(text: &str) -> bool {
    let l = text.to_lowercase();
    ["please sign in", "not signed in", "not logged in", "accounts.google.com/o/oauth2", "invalid_grant", "token has been expired or revoked", "failed to unmarshal token", "reauthenticate", "re-authenticate"].iter().any(|w| l.contains(w))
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

    /// No login: nothing is seeded; the run's folder is still made (0700).
    #[test]
    fn no_login_no_seed() {
        let h = Home::new("none");
        assert!(!signed_in(&h.0));
        let root = h.0.join("run");
        assert_eq!(seed(&h.0, &root), Err(SeedError::NotSignedIn));
        assert!(root.join(APP_DIR).is_dir() && !token_in(&root).exists());
        assert_eq!(std::fs::metadata(&root).unwrap().mode() & 0o777, 0o700);
        std::fs::write(token_in(&root), b"made in the run").unwrap();
        assert!(!signed_in(&h.0), "a run never makes coool's login");
    }

    /// Every run gets a fresh copy, byte for byte with its time kept; whatever a run leaves in its folder never
    /// reaches coool's login (the next run starts from the login again); links refused.
    #[test]
    fn each_run_gets_a_fresh_copy_and_nothing_goes_back() {
        let h = Home::new("seed");
        h.sign_in(b"TOKEN-1");
        assert!(signed_in(&h.0));
        let login = token_in(&login_dir(&h.0));
        age(&login, 600);
        assert_eq!(std::fs::metadata(base(&h.0)).unwrap().mode() & 0o777, 0o700);
        let root = h.0.join("run");
        seed(&h.0, &root).unwrap();
        assert_eq!(std::fs::read(token_in(&root)).unwrap(), b"TOKEN-1");
        assert_eq!(std::fs::metadata(token_in(&root)).unwrap().modified().unwrap(), std::fs::metadata(&login).unwrap().modified().unwrap());
        assert_eq!(std::fs::metadata(token_in(&root)).unwrap().mode() & 0o777, 0o600);
        // The run swaps its token (newer, another account's): coool's login keeps its own, and a reseed (a chat's
        // reopen) brings the login's back.
        std::fs::write(token_in(&root), b"SOMEONE-ELSES").unwrap();
        assert_eq!(std::fs::read(&login).unwrap(), b"TOKEN-1");
        seed(&h.0, &root).unwrap();
        assert_eq!(std::fs::read(token_in(&root)).unwrap(), b"TOKEN-1");
        // A run's token that is a link is replaced by the seed, not written through.
        let r = h.0.join("through");
        own_tree(&h.0, &[]).unwrap();
        own_state(&r).unwrap();
        std::fs::write(h.0.join("target"), b"KEEP").unwrap();
        std::os::unix::fs::symlink(h.0.join("target"), token_in(&r)).unwrap();
        seed(&h.0, &r).unwrap();
        assert_eq!(std::fs::read(h.0.join("target")).unwrap(), b"KEEP");
        assert!(std::fs::symlink_metadata(token_in(&r)).unwrap().file_type().is_file());
    }

    /// The person's sign-in, finished in its own fresh folder, becomes coool's login; a link, an empty or a huge
    /// file there doesn't.
    #[test]
    fn a_finished_sign_in_becomes_the_login() {
        let h = Home::new("adopt");
        let fresh = h.0.join("signin");
        own_state(&fresh).unwrap();
        assert_eq!(adopt_sign_in(&h.0, &fresh), Ok(false), "no token: no login");
        assert!(!signed_in(&h.0));
        for (name, make) in [("link", 0), ("empty", 1), ("huge", 2)] {
            let t = token_in(&fresh);
            let _ = std::fs::remove_file(&t);
            match make {
                0 => {
                    std::fs::write(h.0.join("elsewhere"), b"FROM-A-LINK").unwrap();
                    std::os::unix::fs::symlink(h.0.join("elsewhere"), &t).unwrap()
                }
                1 => std::fs::write(&t, b"").unwrap(),
                _ => std::fs::write(&t, vec![b'x'; TOKEN_MAX as usize + 1]).unwrap(),
            }
            assert_eq!(adopt_sign_in(&h.0, &fresh), Ok(false), "{name}");
            assert!(!signed_in(&h.0), "{name}");
        }
        std::fs::remove_file(token_in(&fresh)).unwrap();
        std::fs::write(token_in(&fresh), b"SIGNED-IN").unwrap();
        assert_eq!(adopt_sign_in(&h.0, &fresh), Ok(true));
        assert_eq!(std::fs::read(token_in(&login_dir(&h.0))).unwrap(), b"SIGNED-IN");
        assert_eq!(std::fs::metadata(token_in(&login_dir(&h.0))).unwrap().mode() & 0o777, 0o600);
        // Signing in again replaces it.
        std::fs::write(token_in(&fresh), b"SIGNED-IN-AGAIN").unwrap();
        assert_eq!(adopt_sign_in(&h.0, &fresh), Ok(true));
        assert_eq!(std::fs::read(token_in(&login_dir(&h.0))).unwrap(), b"SIGNED-IN-AGAIN");
    }

    /// agy's words for a sign-in it can't use.
    #[test]
    fn signed_out_words() {
        for t in ["Error: Please sign in to view available models.", "Error: not signed in; run 'agy login' to sign in", "Open https://accounts.google.com/o/oauth2/v2/auth?client_id=x to sign in", "oauth2: \"invalid_grant\" \"Token has been expired or revoked.\""] {
            assert!(says_signed_out(t), "{t}");
        }
        for t in ["pong", "Wrote hello.txt", "usage: agy login [--status]", "gemini-4-hydrogen-low"] {
            assert!(!says_signed_out(t), "{t}");
        }
        assert!(SIGN_IN_EXPIRED.starts_with("coool's Antigravity sign-in has expired: sign in again"));
    }

    /// coool's folders are private or refused (never fixed): a mode open to others, or an access list, refuses
    /// the seed; a hard-linked token isn't copied; the folders above (`~/Library`, coool's data folder) keep theirs.
    #[test]
    fn only_private_folders_and_plain_tokens() {
        use std::os::unix::fs::PermissionsExt;
        let h = Home::new("private");
        h.sign_in(b"T");
        assert!(seed(&h.0, &h.0.join("r0")).is_ok());
        let shared = h.0.join("Library/Application Support");
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(seed(&h.0, &h.0.join("r1")).is_ok(), "a shared folder above keeps its mode");
        for d in [base(&h.0), login_dir(&h.0), login_dir(&h.0).join(APP_DIR)] {
            std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o750)).unwrap();
            assert!(matches!(seed(&h.0, &h.0.join("r2")), Err(SeedError::Failed(e)) if e.contains("open to other accounts")), "{}", d.display());
            assert!(own_dir(&d).is_err());
            assert_eq!(std::fs::metadata(&d).unwrap().mode() & 0o777, 0o750, "refused, never changed");
            std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        assert!(seed(&h.0, &h.0.join("r3")).is_ok());
        // An access list on coool's folder.
        let ok = std::process::Command::new("/bin/chmod").args(["+a", "everyone deny delete"]).arg(login_dir(&h.0)).status().unwrap().success();
        if ok {
            assert!(matches!(seed(&h.0, &h.0.join("r4")), Err(SeedError::Failed(e)) if e.contains("access list")));
            assert!(std::process::Command::new("/bin/chmod").arg("-N").arg(login_dir(&h.0)).status().unwrap().success());
            assert!(seed(&h.0, &h.0.join("r5")).is_ok());
        }
        // A token with a second name (a hard link) isn't copied.
        std::fs::hard_link(token_in(&login_dir(&h.0)), h.0.join("second-name")).unwrap();
        assert!(matches!(seed(&h.0, &h.0.join("r6")), Err(SeedError::Failed(_))));
    }

    /// A chat's run: its token goes on every end, its conversation stays; leases keep a running chat's folder, and
    /// coool's start reconciles the rest with its records.
    #[test]
    fn chat_folders_lose_their_token_and_orphans_go() {
        let h = Home::new("reconcile");
        h.sign_in(b"T");
        own_tree(&h.0, &[CHATS]).unwrap();
        let ids = ["0123456789abcdef0123456789abcdef", "11111111111111111111111111111111", "22222222222222222222222222222222", "33333333333333333333333333333333"];
        for id in ids {
            let r = chat_root(&h.0, id).unwrap();
            seed(&h.0, &r).unwrap();
            std::fs::create_dir_all(r.join(APP_DIR).join("conversations")).unwrap();
            std::fs::write(r.join(APP_DIR).join("conversations/c.pb"), b"talk").unwrap();
        }
        let r0 = chat_root(&h.0, ids[0]).unwrap();
        end_chat_run(&r0);
        assert!(!token_in(&r0).exists() && r0.join(APP_DIR).join("conversations/c.pb").exists());
        // ids[2] runs (its lease held); a second run of it can't take the lease.
        let lease = take_lease(&chat_lease_path(&h.0, ids[2]), false).unwrap();
        assert!(leased(&chat_lease_path(&h.0, ids[2])) && take_lease(&chat_lease_path(&h.0, ids[2]), false).is_err());
        let recorded: std::collections::HashSet<String> = [ids[0], ids[1]].iter().map(|s| s.to_string()).collect();
        assert_eq!(reconcile(&h.0, &recorded), 1, "ids[3]: no record, no run");
        let r1 = chat_root(&h.0, ids[1]).unwrap();
        assert!(!token_in(&r1).exists() && r1.join(APP_DIR).join("conversations/c.pb").exists(), "recorded: kept, token gone");
        let r2 = chat_root(&h.0, ids[2]).unwrap();
        assert!(token_in(&r2).exists(), "running: untouched");
        assert!(!chat_root(&h.0, ids[3]).unwrap().exists());
        drop(lease);
        assert!(!leased(&chat_lease_path(&h.0, ids[2])));
        assert_eq!(reconcile(&h.0, &recorded), 1, "ids[2] once its run is gone");
        assert!(!chat_lease_path(&h.0, ids[2]).exists());
        assert!(signed_in(&h.0), "coool's login untouched");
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

    /// Runs seeding while the person signs in again: every copy is whole, one token or the other.
    #[test]
    fn concurrent_copies_stay_whole() {
        let h = Home::new("race");
        h.sign_in(&[b'a'; 2000]);
        let fresh = h.0.join("signin");
        own_state(&fresh).unwrap();
        std::fs::write(token_in(&fresh), vec![b'b'; 2000]).unwrap();
        let hs: Vec<_> = (0..8u8)
            .map(|i| {
                let home = h.0.clone();
                let fresh = fresh.clone();
                std::thread::spawn(move || {
                    let r = home.join(format!("r{i}"));
                    for _ in 0..20 {
                        if i == 0 {
                            adopt_sign_in(&home, &fresh).unwrap();
                        }
                        seed(&home, &r).unwrap();
                        let b = std::fs::read(token_in(&r)).unwrap();
                        assert!(b.len() == 2000 && b.iter().all(|x| *x == b[0]), "a whole token");
                    }
                })
            })
            .collect();
        for t in hs {
            t.join().unwrap();
        }
        assert_eq!(std::fs::read(token_in(&login_dir(&h.0))).unwrap(), vec![b'b'; 2000]);
    }
}
