//! Capability probes (APP_SPEC "Ladder 3.4"): one tiny real request per capability, on the cheapest model of each
//! lane CLI, through the lane exactly as a lead runs it (`claude -p` and `codex exec` read-only; OpenCode and
//! Antigravity inside coool's wall, read-only, with the wall's own argument shapes). The answers are graded by
//! [`coool_core::ladder::caps::grade`] and cached by the app per CLI version.
//!
//! The folder each run gets is fresh (in the account's temp folder, which the wall allows as a lane's folder) and
//! holds only the probe files: `probe.png` (a red circle and OTTER), `probe.pdf` (LANTERN), `probe.mp4` (MAPLE on
//! green, ORBIT on purple), `secret.txt` (random; the shell probe asks for its SHA-256, which no model can guess), a file
//! with a random name the listing probe never says, and for Antigravity a sparse `big.mp4` just over 100 MiB (no
//! disk space used) whose refusal names the reader's limit. Removed afterwards.

use coool_core::ladder::LaneCli;
use coool_core::ladder::caps::{Expect, Probe, ProbeResult, ProbeRun, grade};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const PNG: &[u8] = include_bytes!("capprobe/probe.png");
const MP4: &[u8] = include_bytes!("capprobe/probe.mp4");
/// One probe's run may take this long at most.
const LIMIT: Duration = Duration::from_secs(240);
/// What is kept of an answer.
const KEEP: usize = 400;

/// A one-page PDF whose text says "The word is LANTERN." (built by hand: a text stream in Helvetica).
pub fn pdf() -> Vec<u8> {
    let stream = "BT /F1 24 Tf 72 700 Td (The word is LANTERN.) Tj ET";
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut out = String::from("%PDF-1.4\n");
    let mut offs = Vec::new();
    for (k, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.push_str(&format!("{} 0 obj\n{o}\nendobj\n", k + 1));
    }
    let xref = out.len();
    out.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1));
    for o in offs {
        out.push_str(&format!("{o:010} 00000 n \n"));
    }
    out.push_str(&format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1));
    out.into_bytes()
}

fn random_word() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let h = Sha256::digest(format!("{t}-{}-{:?}", std::process::id(), std::thread::current().id()).as_bytes());
    h.iter().take(5).map(|b| format!("{b:02x}")).collect()
}

/// Writes the probe files into `dir` (created); returns what the answers must contain.
pub fn prepare(dir: &Path, cli: LaneCli) -> std::io::Result<Expect> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("probe.png"), PNG)?;
    std::fs::write(dir.join("probe.pdf"), pdf())?;
    let secret = format!("coool probe {}\n", random_word());
    std::fs::write(dir.join("secret.txt"), &secret)?;
    let listed = format!("aardvark-{}.txt", random_word());
    std::fs::write(dir.join(&listed), "listing probe\n")?;
    if cli == LaneCli::Antigravity {
        std::fs::write(dir.join("probe.mp4"), MP4)?;
        // Sparse: just over 100 MiB long, no disk blocks.
        std::fs::File::create(dir.join("big.mp4"))?.set_len(101 * 1024 * 1024)?;
    }
    let hash: String = Sha256::digest(secret.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    Ok(Expect { hash12: hash[..12].to_string(), listed })
}

/// The model a CLI's probes run on: its cheapest. `listed`: the model ids coool read from it (with OpenCode's
/// prices per million tokens when known).
pub fn cheapest(cli: LaneCli, listed: &[(String, Option<f64>)]) -> Option<String> {
    match cli {
        LaneCli::Claude => Some("haiku".into()),
        LaneCli::Codex => listed.iter().map(|m| &m.0).min_by_key(|m| coool_core::ladder::rank(coool_core::model::Provider::Codex, m).unwrap_or(9)).cloned(),
        LaneCli::Opencode => listed
            .iter()
            .filter(|(m, p)| !m.contains("contributor") && !m.contains("free") && p.is_some_and(|p| p > 0.0))
            .min_by(|a, b| a.1.unwrap_or(f64::MAX).total_cmp(&b.1.unwrap_or(f64::MAX)))
            .or_else(|| listed.iter().find(|(m, _)| m.contains("flash") && !m.contains("contributor")))
            // Listed without a price (OpenCode doesn't always print one): any model that isn't a free or contributor one.
            .or_else(|| listed.iter().find(|(m, _)| !m.contains("contributor") && !m.contains("free")))
            .map(|m| m.0.clone()),
        LaneCli::Antigravity => {
            let ids: Vec<&String> = listed.iter().map(|m| &m.0).collect();
            ids.iter().find(|m| m.contains("hydrogen") && m.ends_with("-low")).or_else(|| ids.iter().find(|m| m.contains("hydrogen"))).or_else(|| ids.iter().find(|m| m.contains("flash"))).or(ids.last()).map(|m| m.to_string())
        }
    }
}

/// The lane command for one probe (`wall`: the wall's program and flag, e.g. `[<coool>, "--coool-lane-wall"]`).
pub fn command(cli: LaneCli, model: &str, dir: &Path, brief: &str, wall: &[String]) -> Command {
    let d = dir.to_string_lossy().into_owned();
    let mut c = match cli {
        LaneCli::Claude => {
            let mut c = Command::new("claude");
            c.args(["-p", "--model", model, "--permission-mode", "default", "--output-format", "text", brief]);
            c
        }
        LaneCli::Codex => {
            let mut c = Command::new("codex");
            c.args(["exec", "-m", model, "-c", "model_reasoning_effort=\"low\"", "-s", "read-only", "--skip-git-repo-check", "-C", &d, brief]);
            c
        }
        LaneCli::Opencode | LaneCli::Antigravity => {
            let mut c = Command::new(&wall[0]);
            c.args(&wall[1..]).args(["read-only", &d, "--"]);
            if cli == LaneCli::Opencode {
                c.args(["opencode", "run", "-m", model, "--dir", &d, "--agent", "plan", "--format", "default", brief]);
            } else {
                c.args(["agy", "-p", brief, "--model", model, "--output-format", "text", "--print-timeout", "180s"]);
            }
            c
        }
    };
    c.current_dir(dir).stdin(Stdio::null());
    c
}

/// Runs a command with a time limit: (exited, stdout, stderr); exited false when it ran out of time or never started.
fn run(mut cmd: Command, limit: Duration) -> (bool, String, String) {
    let Ok(mut child) = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() else { return (false, String::new(), "could not start".into()) };
    let read = |s: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut out = String::new();
            if let Some(mut s) = s {
                let _ = s.read_to_string(&mut out);
            }
            out
        })
    };
    let o = read(child.stdout.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>));
    let e = read(child.stderr.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>));
    let t0 = Instant::now();
    let exited = loop {
        match child.try_wait() {
            Ok(Some(_)) => break true,
            Ok(None) if t0.elapsed() < limit => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    (exited, o.join().unwrap_or_default(), e.join().unwrap_or_default())
}

fn clip(s: &str, n: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n).collect::<String>()) }
}

/// Every probe of one CLI, in turn, on `model`; `base`: where its folder goes (removed afterwards).
pub fn run_cli(cli: LaneCli, version: Option<String>, model: &str, wall: &[String], base: &Path, now_ms: u64) -> ProbeRun {
    let mut r = ProbeRun { cli, version, model: model.to_string(), ran_ms: now_ms, results: Vec::new(), error: None };
    if matches!(cli, LaneCli::Opencode | LaneCli::Antigravity) && wall.is_empty() {
        r.error = Some("coool's lane wall isn't available".into());
        return r;
    }
    let dir = base.join(format!("coool-cap-{}-{}", cli.word(), random_word()));
    let expect = match prepare(&dir, cli) {
        Ok(e) => e,
        Err(e) => {
            r.error = Some(format!("couldn't write the probe files: {e}"));
            return r;
        }
    };
    // The wall takes the folder as given; the lane is told the same path.
    let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
    for p in coool_core::ladder::caps::Probe::for_cli(cli) {
        let t0 = Instant::now();
        let (exited, out, err) = run(command(cli, model, &dir, &p.brief(&dir.to_string_lossy()), wall), LIMIT);
        let both = if err.trim().is_empty() { out.clone() } else { format!("{out}\n{err}") };
        // The answer is graded on what the lane printed; the shell probe only on its answer (stdout), so a hash in a
        // log line doesn't count.
        let graded = if *p == Probe::Shell || *p == Probe::ListFiles { out.clone() } else { both.clone() };
        let (ok, note, limit_mb) = grade(*p, &graded, exited, &expect);
        let reply = if out.trim().is_empty() { clip(&err, KEEP) } else { clip(&out, KEEP) };
        r.results.push(ProbeResult { probe: *p, ok, reply, note, limit_mb, secs: (t0.elapsed().as_secs_f64() * 10.0).round() / 10.0 });
    }
    let _ = std::fs::remove_dir_all(&dir);
    r
}

/// Where a run's folder goes in the app: the account's own temp folder (a lane may run there).
pub fn base() -> PathBuf {
    std::env::temp_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pdf_is_well_formed_and_the_files_are_written() {
        let p = pdf();
        let s = String::from_utf8(p.clone()).unwrap();
        assert!(s.starts_with("%PDF-1.4") && s.ends_with("%%EOF\n") && s.contains("(The word is LANTERN.)"));
        let x = s.find("xref").unwrap();
        assert!(s.contains(&format!("startxref\n{x}\n")));
        // Each xref offset points at its object.
        for (k, line) in s[x..].lines().skip(3).take(5).enumerate() {
            let off: usize = line[..10].parse().unwrap();
            assert!(s[off..].starts_with(&format!("{} 0 obj", k + 1)), "{k}");
        }
        let d = std::path::PathBuf::from(format!("/private/tmp/coool-cap-test-{}", std::process::id()));
        let e = prepare(&d, LaneCli::Antigravity).unwrap();
        assert_eq!(e.hash12.len(), 12);
        assert!(d.join(&e.listed).is_file() && d.join("probe.mp4").is_file());
        assert_eq!(std::fs::metadata(d.join("big.mp4")).unwrap().len(), 101 * 1024 * 1024);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_cheapest_model_of_each_cli() {
        let l = |v: &[&str]| v.iter().map(|m| (m.to_string(), None)).collect::<Vec<_>>();
        assert_eq!(cheapest(LaneCli::Codex, &l(&["gpt-6.2-sol", "gpt-6-luna", "gpt-5.6-luna"])).as_deref(), Some("gpt-6-luna"));
        assert_eq!(cheapest(LaneCli::Antigravity, &l(&["gemini-4-neon-high", "gemini-4-hydrogen-medium", "gemini-4-hydrogen-low"])).as_deref(), Some("gemini-4-hydrogen-low"));
        let oc = vec![("opencode-go/beam-contributor".to_string(), Some(0.0)), ("opencode-go/muse-ember-1.1-free".to_string(), Some(0.0)), ("opencode-go/hy4-flash".to_string(), Some(0.35)), ("opencode-go/glm-5.3".to_string(), Some(5.8))];
        assert_eq!(cheapest(LaneCli::Opencode, &oc).as_deref(), Some("opencode-go/hy4-flash"));
        // Listed without prices and without "flash": still a model to probe, never "no model listed".
        assert_eq!(cheapest(LaneCli::Opencode, &l(&["opencode/beam-contributor", "opencode-go/kimi-k3"])).as_deref(), Some("opencode-go/kimi-k3"));
    }

    #[test]
    fn probe_commands_have_the_wall_s_shapes() {
        let wall = vec!["/Applications/coool.app/Contents/MacOS/coool".to_string(), "--coool-lane-wall".to_string()];
        let d = Path::new("/private/tmp/p");
        let args = |c: &Command| c.get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>();
        let a = command(LaneCli::Antigravity, "gemini-4-hydrogen-low", d, "brief", &wall);
        let a = args(&a);
        assert_eq!(a[..4], ["--coool-lane-wall", "read-only", "/private/tmp/p", "--"]);
        // What the wall itself accepts.
        crate::lanewall::agy_args(&a[5..].to_vec()).unwrap();
        let o = command(LaneCli::Opencode, "opencode-go/hy4-flash", d, "brief", &wall);
        let o = args(&o);
        crate::lanewall::opencode_args(&o[5..].to_vec(), "/private/tmp/p").unwrap();
        let c = command(LaneCli::Codex, "gpt-6-luna", d, "brief", &wall);
        assert!(args(&c).contains(&"read-only".to_string()));
        let c = command(LaneCli::Claude, "haiku", d, "brief", &wall);
        assert!(args(&c).windows(2).any(|w| w == ["--permission-mode", "default"]));
        for x in [a, o] {
            assert!(!x.iter().any(|s| s.contains("dangerously") || s == "--auto" || s == "--settings"));
        }
    }

    /// Runs every probe for real on this Mac, through the installed app's wall:
    /// `COOOL_WALL=/Applications/coool.app/Contents/MacOS/coool cargo test -p coool-app --lib real_capability_probes -- --ignored --nocapture`.
    /// Writes the runs to /private/tmp/coool-cap-probe/result.json.
    #[test]
    #[ignore]
    fn real_capability_probes() {
        crate::env::adopt_login_path();
        let exe = std::env::var("COOOL_WALL").unwrap_or_else(|_| "/Applications/coool.app/Contents/MacOS/coool".into());
        let wall = vec![exe, "--coool-lane-wall".to_string()];
        let base = PathBuf::from("/private/tmp/coool-cap-probe");
        std::fs::create_dir_all(&base).unwrap();
        let only = std::env::var("COOOL_PROBE_ONLY").ok();
        let st = crate::ladder::read_for_probes();
        let mut handles = Vec::new();
        for (cli, version, listed) in st {
            if only.as_deref().is_some_and(|o| o != cli.word()) {
                continue;
            }
            let Some(model) = cheapest(cli, &listed) else {
                println!("{}: no model listed", cli.word());
                continue;
            };
            let (wall, base) = (wall.clone(), base.clone());
            handles.push(std::thread::spawn(move || run_cli(cli, version, &model, &wall, &base, 0)));
        }
        let runs: Vec<ProbeRun> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        for r in &runs {
            println!("PROBE {}", r.line());
            for x in &r.results {
                println!("  {:<11} {:?} {:>5.1}s {} | {}", x.probe.word(), x.ok, x.secs, x.note, x.reply.replace('\n', " ⏎ "));
            }
        }
        std::fs::write(base.join("result.json"), serde_json::to_vec_pretty(&runs).unwrap()).unwrap();
    }
}
