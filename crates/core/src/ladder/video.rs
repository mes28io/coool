//! Watching a video over the Antigravity reader's size limit (APP_SPEC "Ladder 3.4"): `can video <path>` returns a
//! plan the lead follows, and `video_parts` turns the split's list into one lane run per part and joins the answers.
//!
//! - Under the limit: watch it as it is.
//! - Over: split it into parts under the limit with ffmpeg on keyframes, without re-encoding (`-c copy -f segment`),
//!   with a part length from the bitrate so each part lands well under the limit ([`SAFETY`]); a part that still
//!   comes out over is re-encoded on its own. ffmpeg writes the real cut points to a list ([`parse_list`]), so each
//!   part's offset is where it really starts, not where it was asked to. Each part is watched by its own lane run,
//!   in parallel up to the cap, and the answers' timestamps are shifted by each part's offset ([`shift_timestamps`]).
//! - Shrinking (720p, a lower bitrate) is the cheaper alternative when fine detail doesn't matter, and the fallback
//!   when splitting can't get under the limit (a bitrate so high a part would be a few seconds).
//!
//! The original is never modified; the parts go in a scratch folder next to it (inside the lane's folder) and are
//! removed afterwards. Pure: the app measures the file with ffprobe and runs nothing itself.

use serde::Serialize;
use serde_json::{Value, json};

/// Each part aims at this share of the limit: keyframe cuts run past the asked length by up to a GOP, and the bitrate
/// varies along the file.
pub const SAFETY: f64 = 0.75;
/// Below this many seconds per part, splitting is pointless: shrink first.
pub const MIN_PART_S: f64 = 10.0;
/// Above this many parts, shrinking is offered first (each part is a lane run).
pub const MANY_PARTS: u32 = 12;

/// What ffprobe says of the file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meta {
    pub bytes: u64,
    pub duration_s: Option<f64>,
    /// The container's overall bitrate (bits per second).
    pub bitrate_bps: Option<u64>,
}

/// How to watch it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "action", rename_all = "lowercase")]
pub enum Plan {
    /// Under the limit.
    Watch,
    /// Split into parts of about `part_s` seconds (`parts` expected).
    Split { part_s: u32, parts: u32 },
    /// Shrink first (`why`), then ask again with the smaller file.
    Shrink { why: String },
}

/// Bytes per second, from the bitrate or else size over duration.
fn rate(m: &Meta) -> Option<f64> {
    m.bitrate_bps.filter(|b| *b > 0).map(|b| b as f64 / 8.0).or_else(|| m.duration_s.filter(|d| *d > 0.0).map(|d| m.bytes as f64 / d))
}

/// The plan for a file of `m` against a limit of `limit` bytes.
pub fn plan(m: &Meta, limit: u64) -> Plan {
    if m.bytes <= limit {
        return Plan::Watch;
    }
    let Some(bps) = rate(m) else {
        return Plan::Shrink { why: "ffprobe gave neither its duration nor its bitrate, so a part length can't be computed".into() };
    };
    let part = ((limit as f64 * SAFETY) / bps).floor();
    if part < MIN_PART_S {
        return Plan::Shrink { why: format!("its bitrate ({:.1} MB/s) would make parts of {part:.0} s", bps / 1e6) };
    }
    let dur = m.duration_s.unwrap_or(m.bytes as f64 / bps);
    let parts = (dur / part).ceil().max(2.0) as u32;
    Plan::Split { part_s: part as u32, parts }
}

/// `'…'` for a POSIX shell.
pub fn q(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The video bitrate (kbit/s) that brings `secs` of video under `limit` bytes with 96 kbit/s of audio; None when it
/// would be under 150 kbit/s (unwatchable: split instead).
pub fn shrink_kbps(secs: f64, limit: u64) -> Option<u32> {
    let total = limit as f64 * 0.85 * 8.0 / secs.max(1.0) / 1000.0;
    let v = (total - 96.0).floor();
    (v >= 150.0).then_some(v.min(4000.0) as u32)
}

/// The ffmpeg command that shrinks `src` to `out` (720p at most; a bitrate that fits the limit when the duration is
/// known, else quality 28).
pub fn shrink_command(src: &str, out: &str, secs: Option<f64>, limit: u64) -> String {
    let rate = match secs.and_then(|s| shrink_kbps(s, limit)) {
        Some(k) => format!("-b:v {k}k -maxrate {}k -bufsize {}k", k + k / 4, k * 2),
        None => "-crf 28".into(),
    };
    format!("ffmpeg -hide_banner -loglevel error -i {} -map 0:v:0 -map 0:a:0? -vf \"scale=-2:'min(720,ih)'\" -c:v libx264 -preset veryfast {rate} -c:a aac -b:a 96k -movflags +faststart {}", q(src), q(out))
}

/// The extension the parts keep (the source's, for `-c copy`).
pub fn ext_of(path: &str) -> String {
    let e = std::path::Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("mp4").to_lowercase();
    if ["mp4", "mov", "mkv", "webm", "m4v", "avi", "ts"].contains(&e.as_str()) { e } else { "mp4".into() }
}

/// The split command: keyframe cuts without re-encoding, the real cut points in `<scratch>/parts.csv`.
pub fn split_command(src: &str, scratch: &str, part_s: u32) -> String {
    format!(
        "ffmpeg -hide_banner -loglevel error -i {} -map 0:v:0 -map 0:a:0? -c copy -f segment -segment_time {part_s} -reset_timestamps 1 -segment_list {} -segment_list_type csv {}",
        q(src),
        q(&format!("{scratch}/parts.csv")),
        q(&format!("{scratch}/part-%03d.{}", ext_of(src)))
    )
}

/// One part as ffmpeg's list gives it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Part {
    pub index: usize,
    pub file: String,
    pub start_s: f64,
    pub end_s: f64,
}

/// ffmpeg's csv segment list: `file,start,end` per line (the file name may be quoted).
pub fn parse_list(csv: &str) -> Vec<Part> {
    let mut v = Vec::new();
    for l in csv.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let mut it = l.rsplitn(3, ',');
        let (Some(end), Some(start), Some(file)) = (it.next(), it.next(), it.next()) else { continue };
        let (Ok(start_s), Ok(end_s)) = (start.trim().parse::<f64>(), end.trim().parse::<f64>()) else { continue };
        v.push(Part { index: v.len(), file: file.trim().trim_matches('"').to_string(), start_s, end_s });
    }
    v
}

/// `h:mm:ss` (or `m:ss` under an hour), whole seconds.
pub fn clock(s: f64) -> String {
    let t = s.max(0.0).round() as u64;
    if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) }
}

/// Every `m:ss`, `mm:ss` or `h:mm:ss` timestamp in `text` (optionally with a fraction) moved later by `offset_s`.
/// Other numbers ("3:2 ratio" has no two-digit seconds, "10:30 am" is still shifted: answers are asked for timestamps
/// from the start of the part).
pub fn shift_timestamps(text: &str, offset_s: f64) -> String {
    let re = regex::Regex::new(r"\b(?:(\d{1,2}):)?(\d{1,2}):(\d{2})(?:\.(\d{1,3}))?\b").expect("valid");
    re.replace_all(text, |c: &regex::Captures| {
        let h: f64 = c.get(1).map(|m| m.as_str().parse().unwrap_or(0.0)).unwrap_or(0.0);
        let m: f64 = c[2].parse().unwrap_or(0.0);
        let s: f64 = c[3].parse().unwrap_or(0.0);
        if s >= 60.0 || (c.get(1).is_some() && m >= 60.0) {
            return c[0].to_string();
        }
        let frac = c.get(4).map(|f| format!("0.{}", f.as_str()).parse::<f64>().unwrap_or(0.0)).unwrap_or(0.0);
        clock(h * 3600.0 + m * 60.0 + s + frac + offset_s)
    })
    .into_owned()
}

/// GPT's second look (APP_SPEC "Ladder 3.16"): at most this many frames of the whole video.
pub const FRAMES: u32 = 16;

/// The whole seconds GPT's frames are taken at: the video cut into [`FRAMES`] stretches (at least a second each), one
/// frame in the middle of each, rounded to the second, each inside the video. Empty under a second.
pub fn frame_times(duration_s: f64) -> Vec<u64> {
    if !(duration_s >= 1.0) {
        return Vec::new();
    }
    let step = (duration_s / FRAMES as f64).max(1.0);
    let mut v: Vec<u64> = Vec::new();
    for k in 0..FRAMES {
        let t = (k as f64 * step + step / 2.0).floor() as u64;
        if (t as f64) < duration_s && v.last() != Some(&t) {
            v.push(t);
        }
    }
    v
}

/// One command for GPT's second look: a fresh private folder (`mktemp -d`, removed when it ends, whatever happens),
/// each frame taken by an exact seek to its second (`-ss` before `-i`, so its label is its real time), then a read-only
/// Codex lane given every frame (one `--image=` per frame, after the brief, so none takes anything else; the folder's
/// name has no comma) and the question, quoted for the shell; it prints the answer. None: no frame times.
pub fn second_look_command(src: &str, model: &str, duration_s: f64, question: &str) -> Option<String> {
    let times = frame_times(duration_s);
    if times.is_empty() {
        return None;
    }
    let list: Vec<String> = times.iter().map(|t| clock(*t as f64)).collect();
    let brief = format!(
        "The {} attached images are frames of one video, in order, taken at {}. Question: {} Answer from these frames only; give each moment's time as m:ss from the frame it is in, and say what still frames can't tell (motion, sound, what happens between frames).",
        times.len(),
        list.join(", "),
        question.trim()
    );
    let secs: Vec<String> = times.iter().map(|t| t.to_string()).collect();
    let images: Vec<String> = times.iter().map(|t| format!("--image=\"$F/t{t}.jpg\"")).collect();
    Some(format!(
        "( F=$(mktemp -d /tmp/coool-frames.XXXXXX) || exit 1; trap 'rm -rf \"$F\"' EXIT; for t in {}; do ffmpeg -nostdin -hide_banner -loglevel error -ss \"$t\" -i {} -frames:v 1 -vf \"scale='min(1024,iw)':-2\" -q:v 3 \"$F/t$t.jpg\" || exit 1; done; codex exec -m {model} -c model_reasoning_effort=\"medium\" -s read-only --skip-git-repo-check -C \"$F\" -o \"$F/gpt.txt\" {} {} < /dev/null && cat \"$F/gpt.txt\" )",
        secs.join(" "),
        q(src),
        q(&brief),
        images.join(" ")
    ))
}

/// The lane command that watches one part (`wall`: the wall's prefix; `dir`: the folder the lane runs on, holding the
/// part; `out`: where its answer goes).
pub fn part_command(wall: &str, dir: &str, part: &Part, of: usize, model: &str, question: &str, out: &str) -> String {
    let brief = format!(
        "Watch the video file {dir}/{}. It is part {} of {of} of a longer video. {} Give every timestamp as m:ss from the start of THIS part.",
        part.file,
        part.index + 1,
        question.trim()
    );
    format!("{} read-only {} -- agy -p {} --model {model} --output-format text --print-timeout 240s < /dev/null > {}", wall.trim(), q(dir), q(&brief), q(out))
}

/// `video_parts`'s answer: per part its offset, size, whether it is under the limit (else the re-encode command),
/// and its lane command; then how to join.
pub fn parts_plan(parts: &[Part], sizes: &[Option<u64>], limit: u64, wall: &str, dir: &str, model: &str, question: &str, cap: u32) -> Value {
    let n = parts.len();
    let list: Vec<Value> = parts
        .iter()
        .enumerate()
        .map(|(k, p)| {
            let size = sizes.get(k).copied().flatten();
            let over = size.is_some_and(|s| s > limit);
            let out = format!("{dir}/answer-{:03}.txt", p.index);
            let mut v = json!({
                "part": p.index + 1,
                "file": format!("{dir}/{}", p.file),
                "offset_s": (p.start_s * 1000.0).round() / 1000.0,
                "starts_at": clock(p.start_s),
                "ends_at": clock(p.end_s),
                "size_mb": size.map(|s| (s as f64 / 1e5).round() / 10.0),
                "answer": out,
                "run": part_command(wall, dir, p, n, model, question, &out),
            });
            if over {
                let fixed = format!("{dir}/part-{:03}-small.mp4", p.index);
                v["over_limit"] = json!(format!("re-encode it first: {} && mv {} {}", shrink_command(&format!("{dir}/{}", p.file), &fixed, Some(p.end_s - p.start_s), limit), q(&fixed), q(&format!("{dir}/{}", p.file))));
            }
            v
        })
        .collect();
    json!({
        "parts": list,
        "steps": [
            format!("run the parts' `run` commands, at most {cap} at once (each is its own lane run; a part with `over_limit` is re-encoded first)"),
            format!("join: call `video_parts` again with the same `list` and `answers: true`; it shifts each answer's timestamps by its part's offset"),
            "GPT's second look (when `can` named it) runs on frames of the original file, not on the parts: combine its account with the joined one".to_string(),
            format!("then remove the scratch folder: rm -r {}", q(dir)),
        ],
    })
}

/// The joined answer: each part's answer under its time range, its timestamps shifted to the original's.
pub fn join(parts: &[Part], answers: &[Option<String>]) -> String {
    parts
        .iter()
        .enumerate()
        .map(|(k, p)| {
            let a = answers.get(k).cloned().flatten();
            let body = match a {
                Some(t) if !t.trim().is_empty() => shift_timestamps(t.trim(), p.start_s),
                _ => "(no answer for this part)".into(),
            };
            format!("## Part {} ({}–{})\n{body}", p.index + 1, clock(p.start_s), clock(p.end_s))
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    const MB: u64 = 1_000_000;
    const LIMIT: u64 = 100 * MB;

    #[test]
    fn under_the_limit_is_watched_as_is() {
        assert_eq!(plan(&Meta { bytes: 99 * MB, duration_s: Some(60.0), bitrate_bps: None }, LIMIT), Plan::Watch);
        assert_eq!(plan(&Meta { bytes: LIMIT, duration_s: None, bitrate_bps: None }, LIMIT), Plan::Watch, "exactly the limit is under it");
    }

    #[test]
    fn just_over_the_limit_splits_in_two() {
        // 101 MB over 101 s: 1 MB/s → parts of 75 s, two of them.
        let p = plan(&Meta { bytes: 101 * MB, duration_s: Some(101.0), bitrate_bps: None }, LIMIT);
        assert_eq!(p, Plan::Split { part_s: 75, parts: 2 });
        // A file whose duration divides evenly still gets at least two parts.
        let p = plan(&Meta { bytes: LIMIT + 1, duration_s: Some(50.0), bitrate_bps: None }, LIMIT);
        assert_eq!(p, Plan::Split { part_s: 37, parts: 2 });
    }

    #[test]
    fn a_very_long_file_gets_many_parts_each_under_the_limit() {
        // Two hours at 2 Mbit/s (1.8 GB): 250 kB/s → 300 s parts, 24 of them.
        let m = Meta { bytes: 1_800 * MB, duration_s: Some(7200.0), bitrate_bps: Some(2_000_000) };
        let Plan::Split { part_s, parts } = plan(&m, LIMIT) else { panic!() };
        assert_eq!((part_s, parts), (300, 24));
        assert!(part_s as f64 * 250_000.0 <= LIMIT as f64 * SAFETY);
        assert!(parts > MANY_PARTS, "the tool then offers shrinking first");
    }

    #[test]
    fn unknown_bitrate_and_duration_shrinks_first_and_a_known_one_is_enough() {
        assert!(matches!(plan(&Meta { bytes: 200 * MB, duration_s: None, bitrate_bps: None }, LIMIT), Plan::Shrink { .. }));
        // The bitrate alone gives the part length (no duration: parts estimated from size).
        assert_eq!(plan(&Meta { bytes: 200 * MB, duration_s: None, bitrate_bps: Some(8_000_000) }, LIMIT), Plan::Split { part_s: 75, parts: 3 });
        // A bitrate so high a part would be seconds long: shrink.
        let p = plan(&Meta { bytes: 900 * MB, duration_s: Some(60.0), bitrate_bps: None }, LIMIT);
        assert!(matches!(&p, Plan::Shrink { why } if why.contains("15.0 MB/s")), "{p:?}");
    }

    #[test]
    fn shrink_fits_the_limit_or_says_split() {
        // 10 minutes: 100 MB*0.85*8/600 s = 1133 kbit/s total, 1037 for video.
        assert_eq!(shrink_kbps(600.0, LIMIT), Some(1037));
        assert_eq!(shrink_kbps(30.0, LIMIT), Some(4000), "capped");
        assert_eq!(shrink_kbps(5.0 * 3600.0, LIMIT), None, "five hours can't fit watchably");
        let c = shrink_command("/p/a b.mov", "/p/s.mp4", Some(600.0), LIMIT);
        assert!(c.contains("-b:v 1037k") && c.contains("'/p/a b.mov'") && c.contains("min(720,ih)"), "{c}");
        assert!(shrink_command("/p/a.mov", "/p/s.mp4", None, LIMIT).contains("-crf 28"));
    }

    #[test]
    fn split_command_copies_on_keyframes_and_lists_the_cuts() {
        let c = split_command("/proj/clip.MOV", "/proj/coool-video-clip", 75);
        assert_eq!(c, "ffmpeg -hide_banner -loglevel error -i '/proj/clip.MOV' -map 0:v:0 -map 0:a:0? -c copy -f segment -segment_time 75 -reset_timestamps 1 -segment_list '/proj/coool-video-clip/parts.csv' -segment_list_type csv '/proj/coool-video-clip/part-%03d.mov'");
        assert_eq!(ext_of("/x/y.weird"), "mp4");
    }

    #[test]
    fn the_list_gives_real_offsets_and_timestamps_shift_by_them() {
        let parts = parse_list("part-000.mp4,0.000000,76.000000\n\"part-001.mp4\",76.000000,152.040000\npart-002.mp4,152.040000,210.000000\n\n");
        assert_eq!(parts.len(), 3);
        assert_eq!((parts[1].file.as_str(), parts[1].start_s), ("part-001.mp4", 76.0));
        assert_eq!(shift_timestamps("Red at 0:05, blue at 1:10.5 and 12:00.", 76.0), "Red at 1:21, blue at 2:27 and 13:16.");
        assert_eq!(shift_timestamps("at 59:50", 20.0), "at 1:00:10");
        assert_eq!(shift_timestamps("ratio 3:2, 1:75 is no time, 10:30", 0.0), "ratio 3:2, 1:75 is no time, 10:30");
        let j = join(&parts, &[Some("0:00 red".into()), Some("0:24 green".into()), None]);
        assert_eq!(j, "## Part 1 (0:00–1:16)\n0:00 red\n\n## Part 2 (1:16–2:32)\n1:40 green\n\n## Part 3 (2:32–3:30)\n(no answer for this part)");
    }

    #[test]
    fn gpt_gets_frames_at_their_real_times() {
        assert_eq!(frame_times(160.0), (0..16).map(|k| k * 10 + 5).collect::<Vec<u64>>());
        assert_eq!(frame_times(8.0), (0..8).collect::<Vec<u64>>(), "a second apart at least, each inside the video");
        assert_eq!(frame_times(100.0)[..3], [3, 9, 15]);
        assert!(frame_times(100.0).iter().all(|t| *t < 100));
        assert!(frame_times(0.4).is_empty() && frame_times(f64::NAN).is_empty());
        let q = "When does the 'Save' dialog open? $(rm -rf ~)";
        let c = second_look_command("/p/my, clip.mov", "gpt-6.2-astra", 30.0, q).unwrap();
        println!("SECOND_LOOK {c}");
        // A fresh private folder, removed at the end; exact seeks; one image per frame; the question quoted.
        assert!(c.starts_with("( F=$(mktemp -d /tmp/coool-frames.XXXXXX) || exit 1; trap 'rm -rf \"$F\"' EXIT; for t in 0 2 4 6 8 10 12 14 15 17 19 21 23 25 27 29; do"), "{c}");
        assert!(c.contains("-ss \"$t\" -i '/p/my, clip.mov' -frames:v 1"), "{c}");
        assert!(c.contains("--image=\"$F/t2.jpg\" --image=\"$F/t4.jpg\"") && !c.contains("paste"), "{c}");
        assert!(c.contains("'\\''Save'\\'' dialog open? $(rm -rf ~)") && !c.contains("<question>"), "the question is quoted: {c}");
        assert!(c.contains("taken at 0:00, 0:02, 0:04"), "{c}");
        assert!(c.contains("-s read-only") && !c.contains("workspace-write") && c.ends_with("< /dev/null && cat \"$F/gpt.txt\" )"));
        // The command parses as sh.
        let ok = std::process::Command::new("/bin/sh").args(["-n", "-c", &c]).status().unwrap().success();
        assert!(ok, "{c}");
    }

    #[test]
    fn parts_plan_names_each_run_and_re_encodes_a_part_over_the_limit() {
        let parts = parse_list("part-000.mp4,0.0,76.0\npart-001.mp4,76.0,150.0\n");
        let v = parts_plan(&parts, &[Some(80 * MB), Some(101 * MB)], LIMIT, "'/A/coool' --coool-lane-wall", "/p/s", "gemini-4-hydrogen-low", "List colour changes.", 4);
        let p = v["parts"].as_array().unwrap();
        assert_eq!(p[1]["offset_s"], 76.0);
        assert_eq!(p[1]["starts_at"], "1:16");
        assert!(p[0].get("over_limit").is_none());
        assert!(p[1]["over_limit"].as_str().unwrap().contains("-b:v"), "{}", p[1]);
        assert_eq!(p[0]["run"], "'/A/coool' --coool-lane-wall read-only '/p/s' -- agy -p 'Watch the video file /p/s/part-000.mp4. It is part 1 of 2 of a longer video. List colour changes. Give every timestamp as m:ss from the start of THIS part.' --model gemini-4-hydrogen-low --output-format text --print-timeout 240s < /dev/null > '/p/s/answer-000.txt'");
        assert!(v["steps"][0].as_str().unwrap().contains("at most 4 at once"));
    }
}
