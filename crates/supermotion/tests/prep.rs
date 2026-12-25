use std::{
    path::Path,
    process::{Command, Output},
};

use serde_json::Value;

fn ffmpeg() -> String {
    std::env::var("FFMPEG").unwrap_or_else(|_| "ffmpeg".into())
}

fn ffprobe() -> String {
    std::env::var("FFPROBE").unwrap_or_else(|_| "ffprobe".into())
}

fn have_ffmpeg() -> bool {
    let available = Command::new(ffmpeg()).arg("-version").output().is_ok_and(|output| output.status.success());
    if !available {
        eprintln!("skipping: ffmpeg is not available");
    }
    available
}

fn prep(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_supermotion")).current_dir(dir).arg("prep").args(args).output().unwrap()
}

fn succeeds(dir: &Path, args: &[&str]) -> String {
    let output = prep(dir, args);
    let log = String::from_utf8_lossy(&output.stderr).into_owned() + &String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "prep {args:?} failed: {log}");
    log
}

fn fails(dir: &Path, args: &[&str]) -> String {
    let output = prep(dir, args);
    assert!(!output.status.success(), "prep {args:?} succeeded");
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn make(dir: &Path, args: &[&str]) {
    let status = Command::new(ffmpeg()).current_dir(dir).args(["-v", "error", "-y"]).args(args).status().unwrap();
    assert!(status.success(), "ffmpeg {args:?}");
}

fn clip(dir: &Path, name: &str) {
    let source = "testsrc2=size=64x48:rate=30:duration=1";
    make(dir, &["-f", "lavfi", "-i", source, "-pix_fmt", "yuv420p", name]);
}

fn two_colours(dir: &Path) {
    let red = "color=red:size=64x48:rate=30:duration=1";
    let blue = "color=blue:size=64x48:rate=30:duration=1";
    let args = ["-f", "lavfi", "-i", red, "-f", "lavfi", "-i", blue, "-filter_complex", "concat=n=2"];
    make(dir, &[&args[..], &["-pix_fmt", "yuv420p", "two.mp4"]].concat());
}

fn frame_times(dir: &Path, name: &str) -> Vec<f64> {
    let output = Command::new(ffprobe())
        .current_dir(dir)
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "frame=pts_time", "-of", "csv=p=0", name])
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.split(',').next()?.trim().parse().ok())
        .collect()
}

fn jittered(dir: &Path, name: &str) {
    let source = "testsrc2=size=64x48:rate=30:duration=1";
    let times = "settb=1/60000,setpts='N*2000+mod(N*N*977\\,1400)'";
    let args = ["-f", "lavfi", "-i", source, "-vf", times, "-fps_mode", "passthrough", "-enc_time_base", "1/60000"];
    make(dir, &[&args[..], &["-pix_fmt", "yuv420p", "base.mp4"]].concat());
    make(dir, &["-i", "base.mp4", "-c", "copy", "-video_track_timescale", "90000", name]);
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn json(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn slow_motion_by_two_doubles_the_frames_and_a_second_run_is_cached() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    clip(dir.path(), "a.mp4");
    for mode in ["motion", "blend"] {
        let out = format!("{mode}.mp4");
        let args = ["slowmo", "a.mp4", "--factor", "2", "--mode", mode, "-o", &out];
        assert!(!succeeds(dir.path(), &args).contains("from the cache"));
        assert_eq!(frame_times(dir.path(), &out).len(), 60, "{mode}");
        let first = std::fs::read(dir.path().join(&out)).unwrap();
        assert!(succeeds(dir.path(), &args).contains("from the cache"));
        assert_eq!(std::fs::read(dir.path().join(&out)).unwrap(), first);
        let facts = json(&dir.path().join(format!("{mode}.prep.json")));
        assert_eq!(facts["operation"], "slowmo");
        assert_eq!(facts["parameters"]["factor"], 2);
        assert_eq!(facts["input_blake3"].as_str().unwrap().len(), 64);
        assert!(facts["ffmpeg"].as_str().unwrap().starts_with("ffmpeg version"));
    }
    succeeds(dir.path(), &["slowmo", "a.mp4", "--factor", "8", "--from", "0.5s", "-o", "part.mp4"]);
    assert_eq!(frame_times(dir.path(), "part.mp4").len(), 120);
}

#[test]
fn cleaning_filters_keep_every_frame_at_its_time() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let source = "testsrc2=size=65x48:rate=30:duration=1";
    let uneven = "select='not(mod(n\\,3))+not(mod(n\\,5))'";
    make(dir.path(), &["-f", "lavfi", "-i", source, "-vf", uneven, "-fps_mode", "passthrough", "vfr.mkv"]);
    let times = frame_times(dir.path(), "vfr.mkv");
    assert!(times.len() > 10);
    for args in [&["stabilize"][..], &["denoise", "--strength", "strong"], &["deflicker"]] {
        let out = format!("{}.mp4", args[0]);
        succeeds(dir.path(), &[args, &["vfr.mkv", "-o", &out]].concat());
        let written = frame_times(dir.path(), &out);
        assert_eq!(written.len(), times.len(), "{args:?}");
        for (written, source) in written.iter().zip(&times) {
            assert!((written - source).abs() < 0.002, "{args:?}: {written} for {source}");
        }
    }
}

#[test]
fn cleaning_filters_keep_irregular_frame_times() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    jittered(dir.path(), "j.mp4");
    let times = frame_times(dir.path(), "j.mp4");
    assert_eq!(times.len(), 30);
    for out in ["d.mp4", "d.mov", "d.mkv"] {
        succeeds(dir.path(), &["deflicker", "j.mp4", "-o", out]);
        let written = frame_times(dir.path(), out);
        assert_eq!(written.len(), times.len(), "{out}");
        for (written, source) in written.iter().zip(&times) {
            assert!((written - source).abs() < 0.0006, "{out}: {written} for {source}");
        }
    }
}

#[test]
fn slow_motion_of_a_part_of_an_uneven_clip_keeps_all_of_it() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let source = "testsrc2=size=64x48:rate=30:duration=2";
    let uneven = "select='lt(n\\,30)+not(mod(n\\,6))'";
    let args = ["-f", "lavfi", "-i", source, "-vf", uneven, "-fps_mode", "passthrough", "-pix_fmt", "yuv420p"];
    make(dir.path(), &[&args[..], &["vfr.mp4"]].concat());
    let times = frame_times(dir.path(), "vfr.mp4");
    assert_eq!(times.len(), 35);
    for mode in ["motion", "blend"] {
        for (part, frames, rate) in [(["--from", "1s"], 10, 6.0), (["--to", "1s"], 60, 30.0)] {
            let args = ["slowmo", "vfr.mp4", "--factor", "2", "--mode", mode, part[0], part[1], "-o", "s.mp4"];
            succeeds(dir.path(), &args);
            let written = frame_times(dir.path(), "s.mp4");
            assert_eq!(written.len(), frames, "{mode} {part:?}: {written:?}");
            let step = (written[frames - 1] - written[0]) / (frames - 1) as f64;
            assert!((1.0 / step - rate).abs() < rate * 0.01, "{mode} {part:?}: {} frames a second", 1.0 / step);
        }
    }
}

#[cfg(unix)]
#[test]
fn prep_outputs_have_the_usual_file_mode_and_keep_an_existing_one() {
    if !have_ffmpeg() {
        return;
    }
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    clip(dir.path(), "a.mp4");
    std::fs::write(dir.path().join("usual"), "").unwrap();
    let usual = mode(&dir.path().join("usual"));
    for args in [["deflicker", "a.mp4", "-o", "o.mp4"], ["scenes", "a.mp4", "-o", "c.json"]] {
        succeeds(dir.path(), &args);
        assert_eq!(mode(&dir.path().join(args[3])), usual, "{args:?}");
    }
    for entry in std::fs::read_dir(dir.path().join(".supermotion/prep-cache")).unwrap() {
        assert_eq!(mode(&entry.unwrap().path()), usual);
    }
    let shared = dir.path().join("o.mp4");
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o664)).unwrap();
    succeeds(dir.path(), &["deflicker", "a.mp4", "-o", "o.mp4"]);
    assert_eq!(mode(&shared), 0o664);
}

#[test]
fn a_two_colour_clip_has_one_cut() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    two_colours(dir.path());
    succeeds(dir.path(), &["scenes", "two.mp4", "-o", "cuts.json"]);
    let cuts = json(&dir.path().join("cuts.json"));
    assert_eq!(cuts["kind"], "supermotion-scenes");
    assert_eq!(cuts["version"], 1);
    assert!((cuts["duration"].as_f64().unwrap() - 2.0).abs() < 0.001, "{cuts}");
    assert_eq!(cuts["cuts"].as_array().unwrap().len(), 1, "{cuts}");
    assert!((cuts["cuts"][0]["t"].as_f64().unwrap() - 1.0).abs() < 0.001, "{cuts}");
    assert!(cuts["cuts"][0]["score"].as_f64().unwrap() > 10.0, "{cuts}");

    succeeds(dir.path(), &["scenes", "two.mp4", "--from", "0.5s", "--to", "1.5s", "-o", "part.json"]);
    let part = json(&dir.path().join("part.json"));
    assert!((part["cuts"][0]["t"].as_f64().unwrap() - 1.0).abs() < 0.001, "{part}");
}

#[test]
fn what_prep_cannot_do_is_named() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    clip(dir.path(), "a.mp4");
    make(dir.path(), &["-f", "lavfi", "-i", "sine=duration=1", "tone.wav"]);
    assert!(fails(dir.path(), &["slowmo", "a.mp4", "--factor", "9", "-o", "o.mp4"]).contains("2..=8"));
    assert!(fails(dir.path(), &["stabilize", "tone.wav", "-o", "o.mp4"]).contains("ERR_MEDIA_NO_VIDEO_STREAM"));
    assert!(fails(dir.path(), &["stabilize", "a.mp4", "-o", "o.gif"]).contains(".mp4, .mov or .mkv"));
    assert!(fails(dir.path(), &["stabilize", "a.mp4", "-o", "a.mp4"]).contains("over its own input"));
    assert!(fails(dir.path(), &["scenes", "a.mp4", "--from", "5s", "-o", "c.json"]).contains("no frame"));
    assert!(!dir.path().join("o.mp4").exists());

    let long = "color=black:size=16x16:rate=1:duration=601";
    make(dir.path(), &["-f", "lavfi", "-i", long, "long.mp4"]);
    assert!(fails(dir.path(), &["scenes", "long.mp4", "-o", "c.json"]).contains("--from and --to"));
    succeeds(dir.path(), &["scenes", "long.mp4", "--to", "60s", "-o", "c.json"]);
}

#[cfg(unix)]
fn ffmpeg_hiding(dir: &Path, table: &str, name: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let fake = dir.join(format!("without-{name}"));
    let real = ffmpeg();
    let script = format!(
        "#!/bin/sh\nif [ \"$2\" = {table} ]; then {real} \"$@\" | grep -v ' {name} '; else exec {real} \"$@\"; fi\n"
    );
    std::fs::write(&fake, script).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    fake
}

#[cfg(unix)]
fn with_ffmpeg(dir: &Path, ffmpeg: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .current_dir(dir)
        .env("FFMPEG", ffmpeg)
        .arg("prep")
        .args(args)
        .output()
        .unwrap()
}

#[cfg(unix)]
#[test]
fn a_missing_filter_is_named_and_a_missing_x264_falls_back() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    clip(dir.path(), "a.mp4");
    let fake = ffmpeg_hiding(dir.path(), "-filters", "deshake");
    let output = with_ffmpeg(dir.path(), &fake, &["stabilize", "a.mp4", "-o", "o.mp4"]);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(error.contains("this ffmpeg has no \"deshake\" filter; see supermotion doctor"), "{error}");

    let fake = ffmpeg_hiding(dir.path(), "-encoders", "libx264");
    let output = with_ffmpeg(dir.path(), &fake, &["deflicker", "a.mp4", "-o", "m.mp4"]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let probed = Command::new(ffprobe())
        .current_dir(dir.path())
        .args(["-v", "error", "-show_entries", "stream=codec_name", "-of", "csv=p=0", "m.mp4"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&probed.stdout).trim(), "mpeg4");

    jittered(dir.path(), "j.mp4");
    let output = with_ffmpeg(dir.path(), &fake, &["deflicker", "j.mp4", "-o", "j2.mp4"]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    for (written, source) in frame_times(dir.path(), "j2.mp4").iter().zip(frame_times(dir.path(), "j.mp4")) {
        assert!((written - source).abs() < 0.0001, "{written} for {source}");
    }
}

const SIDE: u32 = 16;

fn moving_square(dir: &Path, name: &str, rate: u32, frames: u32) {
    let (width, height) = (80u32, 48u32);
    let mut raw = Vec::new();
    for frame in 0..frames {
        let left = 10 + 3 * frame;
        for y in 0..height {
            for x in 0..width {
                let inside = x >= left && x < left + SIDE && (16..16 + SIDE).contains(&y);
                let grey = match inside {
                    true if (x - left < SIDE / 2) == (y < 16 + SIDE / 2) => 230,
                    true => 20,
                    false => 110,
                };
                raw.extend_from_slice(&[grey, grey, grey, 255]);
            }
        }
    }
    std::fs::write(dir.join("square.rgba"), raw).unwrap();
    let rate = rate.to_string();
    let input = ["-f", "rawvideo", "-pix_fmt", "rgba", "-s", "80x48", "-r", &rate, "-i", "square.rgba"];
    make(dir, &[&input[..], &["-c:v", "qtrle", name]].concat());
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn track_follows_a_square_and_says_when_it_leaves_the_picture() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    moving_square(dir.path(), "square.mov", 30, 30);
    let log = succeeds(dir.path(), &["track", "square.mov", "--point", "18,24", "-o", "pin.json"]);
    let pin = read_json(&dir.path().join("pin.json"));
    assert_eq!(pin["kind"], "supermotion-track");
    assert_eq!(pin["version"], 1);
    assert_eq!((pin["width"].as_u64(), pin["height"].as_u64()), (Some(80), Some(48)));
    assert!((pin["duration"].as_f64().unwrap() - 1.0).abs() < 1e-3);
    let times = pin["times"].as_array().unwrap();
    let xy = pin["points"][0]["xy"].as_array().unwrap();
    assert_eq!((times.len(), xy.len()), (30, 30));
    let lost = pin["points"][0]["lostAt"].as_u64().expect("the square leaves") as usize;
    assert!((19..=21).contains(&lost), "lost at {lost}");
    for (frame, point) in xy.iter().enumerate().take(lost) {
        let (x, y) = (point[0].as_f64().unwrap(), point[1].as_f64().unwrap());
        let due = 18.0 + 3.0 * frame as f64;
        assert!((x - due).abs() <= 0.5 && (y - 24.0).abs() <= 0.5, "frame {frame}: {x},{y}");
    }
    assert!(xy[lost..].iter().all(|point| *point == xy[lost - 1]), "a lost point holds: {xy:?}");
    assert!(log.contains("point 1 was lost at 0."), "{log}");
}

#[test]
fn track_times_a_part_on_the_clips_clock_and_follows_two_points() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    moving_square(dir.path(), "square.mov", 24, 12);
    let args = ["track", "square.mov", "--point", "30,24", "--point", "5,5", "--from", "0.166666", "--to", "0.3333"];
    succeeds(dir.path(), &[&args[..], &["-o", "pin.json"]].concat());
    let pin = read_json(&dir.path().join("pin.json"));
    let times: Vec<f64> = pin["times"].as_array().unwrap().iter().map(|t| t.as_f64().unwrap()).collect();
    assert_eq!(times.len(), 4, "{times:?}");
    assert!((times[0] - 4.0 / 24.0).abs() < 1e-5, "{times:?}");
    let last = &pin["points"][0]["xy"][3];
    assert!((last[0].as_f64().unwrap() - 39.0).abs() <= 0.5, "{last}");
    assert_eq!(pin["points"][0]["lostAt"], Value::Null);
    assert_eq!(pin["points"][1]["lostAt"], 1, "a point on a flat area has nothing to follow");
}

#[test]
fn track_names_a_point_outside_the_picture() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    clip(dir.path(), "a.mp4");
    let error = fails(dir.path(), &["track", "a.mp4", "--point", "64,10", "-o", "pin.json"]);
    assert!(error.contains("point 64,10 is outside the 64x48 picture"), "{error}");
    assert!(!dir.path().join("pin.json").exists());
}
