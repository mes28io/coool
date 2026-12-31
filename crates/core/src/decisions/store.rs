//! The decision files on disk. The project may come from anyone (a pulled commit, an agent), so every step is taken
//! from an open folder without following links, and every write is a new file renamed over the old one.

use std::ffi::CString;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

/// Bytes one decision file may hold.
pub const MAX_FILE: usize = 16 * 1024;
const TMP: &str = ".tmp-decisions-";

fn c(name: &str) -> CString {
    // Only this module's fixed names and its own temporary names reach here.
    CString::new(name).expect("a fixed name")
}

fn open_at(dir: &OwnedFd, name: &str, flags: i32) -> std::io::Result<OwnedFd> {
    // SAFETY: a live folder descriptor and a NUL-terminated name.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), c(name).as_ptr(), flags | libc::O_NOFOLLOW | libc::O_CLOEXEC, 0o644 as libc::c_uint) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: openat just returned this descriptor and nothing else holds it.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// The project's `.coool/decisions` folder, held open.
pub struct Dir(OwnedFd);

impl Dir {
    /// None when the folder isn't there and `make` is false.
    pub fn open(project: &Path, make: bool) -> Result<Option<Dir>, String> {
        let root = project.canonicalize().map_err(|e| format!("the project folder can't be read: {e}"))?;
        let root_c = CString::new(root.as_os_str().as_bytes()).map_err(|_| "the project path holds a NUL".to_string())?;
        // SAFETY: a NUL-terminated path.
        let fd = unsafe { libc::open(root_c.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC) };
        if fd < 0 {
            return Err(format!("the project folder can't be opened: {}", std::io::Error::last_os_error()));
        }
        // SAFETY: open just returned this descriptor.
        let mut dir = unsafe { OwnedFd::from_raw_fd(fd) };
        for name in [".coool", "decisions"] {
            if make {
                // SAFETY: a live folder descriptor and a fixed name. An existing entry is judged by the open below.
                unsafe { libc::mkdirat(dir.as_raw_fd(), c(name).as_ptr(), 0o755) };
            }
            dir = match open_at(&dir, name, libc::O_RDONLY | libc::O_DIRECTORY) {
                Ok(d) => d,
                Err(e) if !make && e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(format!("{name} in the project isn't a plain folder (a link is refused): {e}")),
            };
        }
        Ok(Some(Dir(dir)))
    }

    /// Waits for every other writer, this process's threads included. Held until the `Dir` is dropped. The lock is
    /// on the folder itself, so no lock file ends up in the project's commits.
    pub fn lock(&self) -> Result<(), String> {
        let started = std::time::Instant::now();
        // SAFETY: flock on a descriptor this value owns.
        while unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() != std::io::ErrorKind::WouldBlock || started.elapsed().as_secs() >= 5 {
                return Err(format!("the decisions folder can't be locked: {e}"));
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        Ok(())
    }

    /// The file's text; None when there is no file. Refuses links, special files, hard links, big and non-UTF-8 files.
    pub fn read(&self, name: &str) -> Result<Option<String>, String> {
        let fd = match open_at(&self.0, name, libc::O_RDONLY | libc::O_NONBLOCK) {
            Ok(fd) => fd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("{name} can't be opened (a link is refused): {e}")),
        };
        let f = std::fs::File::from(fd);
        let m = f.metadata().map_err(|e| format!("{name}: {e}"))?;
        if !m.is_file() || m.nlink() > 1 {
            return Err(format!("{name} isn't a plain file of this project"));
        }
        let mut bytes = Vec::new();
        f.take(MAX_FILE as u64 + 1).read_to_end(&mut bytes).map_err(|e| format!("{name}: {e}"))?;
        if bytes.len() > MAX_FILE {
            return Err(too_big(name));
        }
        String::from_utf8(bytes).map(Some).map_err(|_| format!("{name} isn't UTF-8 text"))
    }

    /// Puts `text` at `name`, only if the file still holds `was`: an editor that saved meanwhile wins and the caller
    /// reads again (false).
    pub fn replace(&self, name: &str, was: Option<&str>, text: &str) -> Result<bool, String> {
        static N: AtomicU64 = AtomicU64::new(0);
        if text.len() > MAX_FILE {
            return Err(too_big(name));
        }
        let tmp = format!("{TMP}{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
        let res = (|| -> Result<bool, String> {
            let err = |e: std::io::Error| format!("{name} couldn't be written: {e}");
            let mut f = std::fs::File::from(open_at(&self.0, &tmp, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL).map_err(err)?);
            f.write_all(text.as_bytes()).map_err(err)?;
            // The person's permissions stay.
            if let Ok(old) = open_at(&self.0, name, libc::O_RDONLY | libc::O_NONBLOCK)
                && let Ok(m) = std::fs::File::from(old).metadata()
            {
                f.set_permissions(m.permissions()).map_err(err)?;
            }
            f.sync_all().map_err(err)?;
            if self.read(name)?.as_deref() != was {
                return Ok(false);
            }
            // SAFETY: the same live folder twice and two NUL-terminated names.
            if unsafe { libc::renameat(self.0.as_raw_fd(), c(&tmp).as_ptr(), self.0.as_raw_fd(), c(name).as_ptr()) } != 0 {
                return Err(err(std::io::Error::last_os_error()));
            }
            // SAFETY: fsync on the folder this value owns, so the rename survives a crash.
            unsafe { libc::fsync(self.0.as_raw_fd()) };
            Ok(true)
        })();
        // Gone already after a rename.
        // SAFETY: a live folder and a NUL-terminated name.
        unsafe { libc::unlinkat(self.0.as_raw_fd(), c(&tmp).as_ptr(), 0) };
        res
    }

    /// Removes temporary files a writer that died left behind. Only while locked: no other writer is mid-write.
    pub fn sweep(&self, project: &Path) {
        let Ok(list) = std::fs::read_dir(project.join(".coool/decisions")) else { return };
        for e in list.take(200).flatten() {
            let name = e.file_name();
            let Some(name) = name.to_str().filter(|n| ours(n)) else { continue };
            // SAFETY: unlinked from the held folder, so a swapped path can't point the removal elsewhere.
            unsafe { libc::unlinkat(self.0.as_raw_fd(), c(name).as_ptr(), 0) };
        }
    }
}

/// A temporary name this file makes (`<TMP><pid>-<n>`), never one of the person's that only begins like it.
fn ours(name: &str) -> bool {
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    name.strip_prefix(TMP).and_then(|r| r.split_once('-')).is_some_and(|(a, b)| number(a) && number(b))
}

fn too_big(name: &str) -> String {
    format!("{name} would be over {} KB: decisions are meant to be short. Delete old entries (the Retired section first) or shorten some.", MAX_FILE / 1024)
}
