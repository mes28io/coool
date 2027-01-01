//! Starts a chat host as the app does and shows that it isn't in the starter's macOS process group ("coalition"), got
//! the environment. No UI, no chats; a throwaway folder.
//! `cargo run -p coool-core --example host_job`
use coool_core::chat::host::{self, Client};
use std::path::Path;

fn coalition(pid: u32) -> u64 {
    let mut c = [0u64; 5];
    // SAFETY: PROC_PIDCOALITIONINFO (20) fills at most the 40 bytes given.
    let n = unsafe { libc::proc_pidinfo(pid as i32, 20, 0, c.as_mut_ptr().cast(), 40) };
    assert_eq!(n, 40, "no coalition for {pid}");
    c[0]
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.get(1).is_some_and(|f| f == host::FLAG) {
        // SAFETY: the only thread.
        unsafe { host::job::take_env(Path::new(&a[4])).unwrap() };
        eprintln!("PROBE={:?} PATH set: {}", std::env::var("HOST_JOB_PROBE").ok(), std::env::var_os("PATH").is_some());
        std::process::exit(host::run(Path::new(&a[2]), &a[3]));
    }
    // SAFETY: the only thread.
    unsafe { std::env::set_var("HOST_JOB_PROBE", "a b=c") };
    let dir = std::path::PathBuf::from(format!("/private/tmp/coool-host-job-{}", std::process::id()));
    let t = std::time::Instant::now();
    let h = host::spawn_host(&std::env::current_exe().unwrap(), &dir, "9.9.9").unwrap();
    println!("serving after {} ms, pid {}", t.elapsed().as_millis(), h.pid);
    let c = Client::open(&dir, &h, "probe").unwrap();
    println!("starter coalition {}, host coalition {}", coalition(std::process::id()), coalition(h.pid));
    assert_ne!(coalition(std::process::id()), coalition(h.pid));
    // No chats: told to drain, it ends by itself.
    c.drain().unwrap();
    while unsafe { libc::kill(h.pid as i32, 0) } == 0 {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    std::thread::sleep(std::time::Duration::from_millis(500));
    print!("{}", std::fs::read_to_string(dir.join("host.log")).unwrap());
    let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect();
    println!("left in the folder: {left:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
