use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};
#[cfg(unix)]
use std::{
    io::{BufRead, BufReader},
    os::unix::process::CommandExt,
    process::{Child, ExitStatus},
    sync::mpsc,
};

// why: a loaded CI machine can take many seconds to start a render.
const TIMEOUT: Duration = Duration::from_secs(60);

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_supermotion")
}

fn scratch(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("supermotion-cli-{name}-")).tempdir().expect("a temp dir")
}

fn without_nsh<'a>(command: &'a mut Command, home: &Path) -> &'a mut Command {
    command.env_remove("NSH").env("PATH", home).env(if cfg!(windows) { "USERPROFILE" } else { "HOME" }, home)
}

fn write_composition(dir: &Path, width: u32, height: u32) -> PathBuf {
    let entry = dir.join("video.tsx");
    std::fs::write(
        &entry,
        format!(
            r##"import {{ mount, Text }} from "nsh";
import {{ AbsoluteFill, Composition, useCurrentFrame }} from "supermotion";

function Scene() {{
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{{{ backgroundColor: "#101820" }}}}>
      <Text style={{{{ color: "#ffffff" }}}}>{{`frame ${{frame()}}`}}</Text>
    </AbsoluteFill>
  );
}}

mount(() => <Composition id="main" width={{{width}}} height={{{height}}} fps={{30}} durationInFrames={{10000}} component={{Scene}} />);
"##
        ),
    )
    .unwrap();
    entry
}

#[cfg(unix)]
fn exiting_ffmpeg(dir: &Path) -> PathBuf {
    let fake = dir.join("false-ffmpeg");
    std::fs::write(&fake, "#!/bin/sh\nexit 1\n").unwrap();
    make_executable(&fake);
    fake
}

#[cfg(windows)]
fn exiting_ffmpeg(dir: &Path) -> PathBuf {
    let fake = dir.join("false-ffmpeg.bat");
    std::fs::write(&fake, "@exit /b 1\r\n").unwrap();
    fake
}

#[cfg(unix)]
fn make_executable(path: &Path) {
    let mut permissions = std::fs::metadata(path).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
    std::fs::set_permissions(path, permissions).unwrap();
}

#[cfg(unix)]
fn recording_ffmpeg(dir: &Path) -> PathBuf {
    let fake = dir.join("recording-ffmpeg");
    std::fs::write(
        &fake,
        "#!/bin/sh\nif [ \"$1\" = \"-version\" ]; then echo \"ffmpeg version 9.1\"; exit 0; fi\ntrap 'echo got-int >> \"$NSH_FAKE_LOG\"' INT\necho $$ > \"$NSH_FAKE_PIDFILE\"\nfor last; do :; done\n: > \"$last\"\ncat > /dev/null\n",
    )
    .unwrap();
    make_executable(&fake);
    fake
}

// why: exec makes sleep the script's own process, so the pid file names the process holding the pipe.
#[cfg(unix)]
fn stalled_ffmpeg(dir: &Path) -> PathBuf {
    let fake = dir.join("stalled-ffmpeg");
    std::fs::write(
        &fake,
        "#!/bin/sh\nif [ \"$1\" = \"-version\" ]; then echo \"ffmpeg version 9.1\"; exit 0; fi\necho $$ > \"$NSH_FAKE_PIDFILE\"\nfor last; do :; done\n: > \"$last\"\nexec sleep 100\n",
    )
    .unwrap();
    make_executable(&fake);
    fake
}

fn run(command: &mut Command) -> Output {
    let mut child = command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("the CLI starts");
    // why: a pipe holds about 64 KB, and a child that fills one never exits unless it is read meanwhile.
    let (stdout, stderr) = (drain(child.stdout.take().unwrap()), drain(child.stderr.take().unwrap()));
    let deadline = Instant::now() + TIMEOUT;
    let status = loop {
        match child.try_wait().expect("the CLI is waited on") {
            Some(status) => break status,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                let stderr = stderr.join().expect("the CLI's stderr");
                panic!("the CLI did not exit within {TIMEOUT:?}; stderr: {}", String::from_utf8_lossy(&stderr));
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    Output {
        status,
        stdout: stdout.join().expect("the CLI's stdout"),
        stderr: stderr.join().expect("the CLI's stderr"),
    }
}

fn drain(mut pipe: impl std::io::Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes).expect("the CLI output");
        bytes
    })
}

#[cfg(unix)]
fn wait_for_exit(child: &mut Child, within: Duration) -> ExitStatus {
    let deadline = Instant::now() + within;
    loop {
        if let Some(status) = child.try_wait().expect("the CLI is waited on") {
            return status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("the CLI did not exit within {within:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(unix)]
fn partial_files(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.file_name().is_some_and(|name| name.to_string_lossy().contains(".partial")))
        .collect()
}

#[cfg(unix)]
fn assert_process_gone(pid_file: &Path) {
    let pid = std::fs::read_to_string(pid_file).expect("ffmpeg started").trim().to_owned();
    let alive = Command::new("kill").args(["-0", &pid]).status().expect("kill runs");
    assert!(!alive.success(), "ffmpeg {pid} outlived the CLI");
}

#[cfg(unix)]
struct Interrupted {
    status: ExitStatus,
    stderr: String,
    dir: tempfile::TempDir,
    output: PathBuf,
    pid_file: PathBuf,
    signal_log: PathBuf,
}

#[cfg(unix)]
fn interrupt_render(signal: &str, group: bool) -> Interrupted {
    let dir = scratch("interrupt");
    let entry = write_composition(dir.path(), 320, 180);
    let fake = recording_ffmpeg(dir.path());
    let output = dir.path().join("out.mp4");
    std::fs::write(&output, b"previous").unwrap();
    let pid_file = dir.path().join("ffmpeg.pid");
    let signal_log = dir.path().join("signals.log");

    let mut command = Command::new(binary());
    command
        .arg("render")
        .arg(&entry)
        .arg("-o")
        .arg(&output)
        .args(["--hardware", "software"])
        .env("FFMPEG", &fake)
        .env("NSH_FAKE_PIDFILE", &pid_file)
        .env("NSH_FAKE_LOG", &signal_log)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if group {
        command.process_group(0);
    }
    let mut child = command.spawn().expect("the CLI starts");
    let stderr = child.stderr.take().expect("piped stderr");
    let (lines_sender, lines) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut all = String::new();
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            all.push_str(&line);
            all.push('\n');
            let _ = lines_sender.send(line);
        }
        all
    });
    loop {
        let line = lines.recv_timeout(TIMEOUT).expect("a progress line before the timeout");
        if line.starts_with("frame ") {
            break;
        }
    }
    let target = if group { format!("-{}", child.id()) } else { child.id().to_string() };
    let sent = Command::new("kill").arg(format!("-{signal}")).arg("--").arg(target).status().expect("kill runs");
    assert!(sent.success());
    let status = wait_for_exit(&mut child, TIMEOUT);
    let stderr = reader.join().expect("the stderr reader");
    Interrupted { status, stderr, dir, output, pid_file, signal_log }
}

#[cfg(unix)]
fn assert_stopped_cleanly(run: &Interrupted) {
    assert_eq!(run.status.code(), Some(130), "{}", run.stderr);
    assert!(run.stderr.lines().any(|line| line == "interrupted"), "{}", run.stderr);
    assert_eq!(std::fs::read(&run.output).unwrap(), b"previous", "the previous output is untouched");
    assert!(partial_files(run.dir.path()).is_empty(), "the partial video is removed");
    assert_process_gone(&run.pid_file);
}

#[test]
fn an_ffmpeg_that_exits_immediately_fails_the_render() {
    let dir = scratch("ffmpeg-exits");
    let entry = write_composition(dir.path(), 320, 180);
    let fake = exiting_ffmpeg(dir.path());

    let output = run(Command::new(binary())
        .arg("render")
        .arg(&entry)
        .arg("-o")
        .arg(dir.path().join("out.mp4"))
        .args(["--hardware", "software"])
        .env("FFMPEG", &fake));
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("ERR_MEDIA_FFMPEG_FAILED"), "{stderr}");
}

#[cfg(unix)]
#[test]
fn a_failing_encoder_leaves_no_partial_video() {
    let dir = scratch("failing-encoder");
    let entry = write_composition(dir.path(), 320, 180);
    let fake = dir.path().join("failing-ffmpeg");
    std::fs::write(
        &fake,
        "#!/bin/sh\nif [ \"$1\" = \"-version\" ]; then echo \"ffmpeg version 9.1\"; exit 0; fi\nfor last; do :; done\n: > \"$last\"\nexit 1\n",
    )
    .unwrap();
    make_executable(&fake);
    let output_path = dir.path().join("out.mp4");

    let output = run(Command::new(binary())
        .arg("render")
        .arg(&entry)
        .arg("-o")
        .arg(&output_path)
        .args(["--hardware", "software"])
        .env("FFMPEG", &fake));
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("ERR_MEDIA_FFMPEG_FAILED"), "{stderr}");
    assert!(!output_path.exists(), "no video under the final name");
    assert!(partial_files(dir.path()).is_empty(), "the partial video is removed");
}

#[cfg(unix)]
#[test]
fn an_interrupt_stops_the_render_and_removes_the_partial_video() {
    let run = interrupt_render("INT", false);
    assert_stopped_cleanly(&run);
    assert!(run.stderr.contains("interrupting (press Ctrl-C again to exit now)"), "{}", run.stderr);
    assert!(!run.signal_log.exists(), "only the CLI was signalled");
}

#[cfg(unix)]
#[test]
fn a_sigterm_stops_the_render_the_same_way() {
    let run = interrupt_render("TERM", false);
    assert_stopped_cleanly(&run);
}

// why: a terminal's Ctrl-C reaches every process in the foreground group.
#[cfg(unix)]
#[test]
fn an_interrupt_to_the_whole_group_does_not_reach_ffmpeg() {
    let run = interrupt_render("INT", true);
    assert_stopped_cleanly(&run);
    assert!(!run.signal_log.exists(), "ffmpeg received the group's SIGINT");
}

#[cfg(unix)]
#[test]
fn a_stalled_ffmpeg_is_killed_and_the_interrupt_still_ends_the_render() {
    let dir = scratch("stalled");
    let entry = write_composition(dir.path(), 1920, 1080);
    let fake = stalled_ffmpeg(dir.path());
    let pid_file = dir.path().join("ffmpeg.pid");
    let output = dir.path().join("out.mp4");
    std::fs::write(&output, b"previous").unwrap();

    let mut child = Command::new(binary())
        .arg("render")
        .arg(&entry)
        .arg("-o")
        .arg(&output)
        .args(["--hardware", "software"])
        .env("FFMPEG", &fake)
        .env("NSH_FAKE_PIDFILE", &pid_file)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the CLI starts");
    let stderr = child.stderr.take().expect("piped stderr");
    let (lines_sender, lines) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut all = String::new();
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            all.push_str(&line);
            all.push('\n');
            let _ = lines_sender.send(line);
        }
        all
    });
    loop {
        let line = lines.recv_timeout(TIMEOUT).expect("a progress line before the timeout");
        if line.starts_with("frame ") {
            break;
        }
    }
    let started = Instant::now();
    let sent = Command::new("kill").arg("-INT").arg(child.id().to_string()).status().expect("kill runs");
    assert!(sent.success());
    let status = wait_for_exit(&mut child, TIMEOUT);
    let stderr = reader.join().expect("the stderr reader");
    assert!(started.elapsed() >= Duration::from_secs(4), "the stall ended after {:?}", started.elapsed());

    assert_eq!(status.code(), Some(130), "{stderr}");
    assert!(stderr.lines().any(|line| line == "interrupted"), "{stderr}");
    assert_eq!(std::fs::read(&output).unwrap(), b"previous", "the previous output is untouched");
    assert!(partial_files(dir.path()).is_empty(), "the partial video is removed");
    assert_process_gone(&pid_file);
}

#[cfg(unix)]
#[test]
fn a_hangup_with_a_closed_terminal_still_stops_the_render() {
    let dir = scratch("hangup");
    let entry = write_composition(dir.path(), 320, 180);
    let fake = recording_ffmpeg(dir.path());
    let output = dir.path().join("out.mp4");
    std::fs::write(&output, b"previous").unwrap();
    let pid_file = dir.path().join("ffmpeg.pid");

    let mut child = Command::new(binary())
        .arg("render")
        .arg(&entry)
        .arg("-o")
        .arg(&output)
        .args(["--hardware", "software"])
        .env("FFMPEG", &fake)
        .env("NSH_FAKE_PIDFILE", &pid_file)
        .env("NSH_FAKE_LOG", dir.path().join("signals.log"))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the CLI starts");
    let mut stderr = BufReader::new(child.stderr.take().expect("piped stderr"));
    let mut line = String::new();
    loop {
        line.clear();
        assert!(stderr.read_line(&mut line).expect("a line of stderr") > 0, "the CLI ended before its first frame");
        if line.starts_with("frame ") {
            break;
        }
    }
    drop(stderr);
    let sent = Command::new("kill").arg("-HUP").arg(child.id().to_string()).status().expect("kill runs");
    assert!(sent.success());
    let status = wait_for_exit(&mut child, TIMEOUT);

    assert_eq!(status.code(), Some(130), "the hang-up cancels the render");
    assert_eq!(std::fs::read(&output).unwrap(), b"previous", "the previous output is untouched");
    assert!(partial_files(dir.path()).is_empty(), "the partial video is removed");
    assert_process_gone(&pid_file);
}

#[test]
fn a_missing_output_parent_fails_instead_of_hanging() {
    let dir = scratch("missing-parent");
    let entry = write_composition(dir.path(), 320, 180);
    let output = run(Command::new(binary())
        .arg("render")
        .arg(&entry)
        .arg("-o")
        .arg(dir.path().join("missing").join("out.mp4"))
        .args(["--hardware", "software"]));
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("ERR_MEDIA_FFMPEG_FAILED"), "{stderr}");
}

#[test]
fn progress_prints_one_line_per_written_frame() {
    let dir = scratch("progress");
    let entry = write_composition(dir.path(), 320, 180);
    let output = run(Command::new(binary())
        .arg("frames")
        .arg(&entry)
        .arg("-o")
        .arg(dir.path().join("frames"))
        .args(["--frames", "0-2"]));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let stderr = String::from_utf8_lossy(&output.stderr);
    let lines: Vec<&str> = stderr.lines().filter(|line| line.starts_with("frame ")).collect();
    assert_eq!(lines, ["frame 1/3", "frame 2/3", "frame 3/3"], "{stderr}");
}

#[test]
fn json_progress_names_its_stage_and_says_how_long_is_left() {
    let dir = scratch("json-progress");
    let entry = write_composition(dir.path(), 320, 180);
    let output = run(Command::new(binary())
        .arg("render")
        .arg(&entry)
        .arg("-o")
        .arg(dir.path().join("out.mp4"))
        .args(["--hardware", "software", "--json", "--frames", "0-299"]));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let lines = json_lines(&output);
    let (result, progress) = lines.split_last().expect("lines");
    assert_eq!(result["type"], "result", "nothing follows the result");
    assert!(progress.iter().all(|line| line["type"] == "progress"), "{progress:?}");
    let mut stages: Vec<&str> = progress.iter().filter_map(|line| line["stage"].as_str()).collect();
    stages.dedup();
    assert_eq!(stages, ["prepare", "render", "finish"]);
    let total = result["frames"].as_u64().unwrap();
    let last = progress.last().unwrap();
    assert_eq!((&last["done"], &last["total"], &last["frame"]), (&total.into(), &total.into(), &(total - 1).into()));
    assert_eq!(last["eta"], 0.0);
    let halfway = progress.iter().find(|line| line["done"].as_u64().is_some_and(|done| done > 1 && done < total));
    let halfway = halfway.expect("a line between the first and the last frame");
    assert!(halfway["fps"].as_f64() > Some(0.0) && halfway["eta"].as_f64() > Some(0.0), "{halfway}");
    let done: Vec<u64> = progress.iter().filter_map(|line| line["done"].as_u64()).collect();
    assert!(done.is_sorted(), "{done:?}");
}

#[cfg(unix)]
#[test]
fn json_progress_goes_on_while_no_frame_is_written() {
    let dir = scratch("json-stalled");
    let entry = write_composition(dir.path(), 1920, 1080);
    let mut child = Command::new(binary())
        .arg("render")
        .arg(&entry)
        .arg("-o")
        .arg(dir.path().join("out.mp4"))
        .args(["--hardware", "software", "--json"])
        .env("FFMPEG", stalled_ffmpeg(dir.path()))
        .env("NSH_FAKE_PIDFILE", dir.path().join("ffmpeg.pid"))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the CLI starts");
    let stdout = child.stdout.take().expect("piped stdout");
    let (sender, lines) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let _ = sender.send((Instant::now(), line));
        }
    });
    let times: Vec<Instant> = (0..6).map(|_| lines.recv_timeout(TIMEOUT).expect("a line while stalled").0).collect();
    let _ = child.kill();
    let _ = child.wait();
    assert!(times[5].duration_since(times[4]) < Duration::from_secs(3), "{times:?}");
}

#[cfg(unix)]
#[test]
fn a_render_tied_to_its_stdin_stops_cleanly_when_that_closes() {
    let dir = scratch("stdin-closes");
    let entry = write_composition(dir.path(), 320, 180);
    let (output, pid_file) = (dir.path().join("out.mp4"), dir.path().join("ffmpeg.pid"));
    std::fs::write(&output, b"previous").unwrap();
    let mut child = Command::new(binary())
        .arg("render")
        .arg(&entry)
        .arg("-o")
        .arg(&output)
        .args(["--hardware", "software", "--json", "--stop-with-stdin"])
        .env("FFMPEG", recording_ffmpeg(dir.path()))
        .env("NSH_FAKE_PIDFILE", &pid_file)
        .env("NSH_FAKE_LOG", dir.path().join("signals.log"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the CLI starts");
    let mut lines = BufReader::new(child.stdout.take().expect("piped stdout")).lines().map_while(Result::ok);
    let drawn = lines.find(|line| line.contains(r#""stage":"render""#));
    assert!(drawn.is_some(), "the render starts while stdin is open");
    drop(child.stdin.take());
    let last = lines.last().expect("an error line");
    assert!(last.contains("ERR_MOTION_CANCELLED"), "{last}");
    assert!(!wait_for_exit(&mut child, TIMEOUT).success());
    assert_eq!(std::fs::read(&output).unwrap(), b"previous", "the previous output is untouched");
    assert!(partial_files(dir.path()).is_empty(), "the partial video is removed");
    assert_process_gone(&pid_file);
}

#[test]
fn an_out_of_range_concurrency_is_rejected() {
    let dir = scratch("concurrency");
    let entry = write_composition(dir.path(), 320, 180);
    for value in ["0", "257", "18446744073709551615"] {
        let output = run(Command::new(binary())
            .arg("render")
            .arg(&entry)
            .arg("-o")
            .arg(dir.path().join(format!("out-{value}.mp4")))
            .args(["--concurrency", value, "--hardware", "software"]));
        assert_eq!(output.status.code(), Some(1), "{value}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("ERR_MOTION_INVALID"), "{value}: {stderr}");
        assert!(stderr.contains("concurrency"), "{value}: {stderr}");
    }
}

#[test]
fn frames_jpeg_prints_the_jpeg_format_and_writes_jpg_files() {
    let dir = scratch("frames-jpeg");
    let entry = write_composition(dir.path(), 320, 180);
    let out = dir.path().join("frames");
    let output = run(Command::new(binary())
        .arg("frames")
        .arg(&entry)
        .arg("-o")
        .arg(&out)
        .args(["--format", "jpeg", "--frames", "0-1", "--quiet"]));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("2 JPEG frames"), "{stdout}");
    assert!(out.join("frame-00000.jpg").is_file() && out.join("frame-00001.jpg").is_file());
    assert!(!out.join("frame-00000.png").exists());
}

#[test]
fn shutter_without_motion_blur_is_a_usage_error() {
    let dir = scratch("usage-shutter");
    let entry = write_composition(dir.path(), 320, 180);
    let output = run(Command::new(binary())
        .arg("render")
        .arg(&entry)
        .arg("-o")
        .arg(dir.path().join("out.mp4"))
        .args(["--shutter", "90"]));
    assert_eq!(output.status.code(), Some(2), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--motion-blur"));
}

#[test]
fn motion_blur_above_64_samples_is_a_usage_error() {
    let dir = scratch("usage-blur");
    let entry = write_composition(dir.path(), 320, 180);
    let output = run(Command::new(binary())
        .arg("render")
        .arg(&entry)
        .arg("-o")
        .arg(dir.path().join("out.mp4"))
        .args(["--motion-blur", "65"]));
    assert_eq!(output.status.code(), Some(2), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(String::from_utf8_lossy(&output.stderr).contains("1..=64"));
}

#[test]
fn a_jpeg_quality_of_zero_is_a_usage_error() {
    let dir = scratch("usage-quality");
    let entry = write_composition(dir.path(), 320, 180);
    let output = run(Command::new(binary()).arg("frames").arg(&entry).arg("-o").arg(dir.path().join("frames")).args([
        "--format",
        "jpeg",
        "--quality",
        "0",
    ]));
    assert_eq!(output.status.code(), Some(2), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(String::from_utf8_lossy(&output.stderr).contains("1..=100"));
}

#[test]
fn still_writes_a_jpeg_for_an_upper_case_jpg_extension() {
    let dir = scratch("still-upper");
    let entry = write_composition(dir.path(), 320, 180);
    let out = dir.path().join("poster.JPG");
    let output = run(Command::new(binary()).arg("still").arg(&entry).arg("-o").arg(&out));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let bytes = std::fs::read(&out).expect("the still");
    assert_eq!(&bytes[..2], &[0xff, 0xd8], "a JPEG starts with its SOI marker");
}

fn write_label_composition(dir: &Path) -> PathBuf {
    let entry = dir.join("label.tsx");
    std::fs::write(
        &entry,
        r##"import { mount, Text } from "nsh";
import { AbsoluteFill, Composition } from "supermotion";

function Scene(props: { label: string }) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#101820" }}>
      <Text style={{ color: "#ffffff" }}>{props.label}</Text>
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="main" width={320} height={180} fps={30} durationInFrames={10} defaultProps={{ label: "default" }} component={Scene} />
));
"##,
    )
    .unwrap();
    entry
}

fn write_image_composition(dir: &Path, image: &str) -> PathBuf {
    let entry = dir.join("image.tsx");
    std::fs::write(
        &entry,
        format!(
            r##"import {{ mount, Image }} from "nsh";
import {{ AbsoluteFill, Composition }} from "supermotion";

function Scene() {{
  return (
    <AbsoluteFill style={{{{ backgroundColor: "#101820" }}}}>
      {image}
    </AbsoluteFill>
  );
}}

mount(() => <Composition id="main" width={{320}} height={{180}} fps={{30}} durationInFrames={{10}} component={{Scene}} />);
"##
        ),
    )
    .unwrap();
    entry
}

#[test]
fn still_refuses_an_extension_it_cannot_write_and_writes_no_file() {
    let dir = scratch("still-refused");
    let entry = write_composition(dir.path(), 320, 180);
    for name in ["poster.bmp", "poster"] {
        let out = dir.path().join(name);
        let output = run(Command::new(binary()).arg("still").arg(&entry).arg("-o").arg(&out));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{name}: {stderr}");
        assert!(
            stderr.contains(&format!("a still is written as .png, .jpg, .jpeg or .webp; got {}", out.display())),
            "{stderr}"
        );
        assert!(!out.exists(), "{name}");
    }
}

#[test]
fn still_takes_png_and_jpeg_in_any_letter_case() {
    let dir = scratch("still-case");
    let entry = write_composition(dir.path(), 320, 180);
    let png = dir.path().join("poster.PNG");
    let output = run(Command::new(binary()).arg("still").arg(&entry).arg("-o").arg(&png));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(&std::fs::read(&png).expect("the still")[..4], &[0x89, b'P', b'N', b'G']);
    let jpeg = dir.path().join("poster.JPEG");
    let output = run(Command::new(binary()).arg("still").arg(&entry).arg("-o").arg(&jpeg));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(&std::fs::read(&jpeg).expect("the still")[..2], &[0xff, 0xd8]);
}

#[test]
fn still_writes_a_webp_when_ffmpeg_has_libwebp() {
    let listed = Command::new(nsh_media::ffmpeg_binary())
        .args(["-hide_banner", "-encoders"])
        .output()
        .is_ok_and(|output| String::from_utf8_lossy(&output.stdout).split_whitespace().any(|word| word == "libwebp"));
    if !listed {
        eprintln!("skipping: this ffmpeg has no libwebp encoder");
        return;
    }
    let dir = scratch("still-webp");
    let entry = write_composition(dir.path(), 320, 180);
    let out = dir.path().join("poster.webp");
    let output = run(Command::new(binary()).arg("still").arg(&entry).arg("-o").arg(&out));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let bytes = std::fs::read(&out).expect("the still");
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"WEBP");
}

#[test]
fn an_audio_output_refuses_video_flags_before_compiling() {
    let dir = scratch("audio-flags");
    let entry = write_composition(dir.path(), 320, 180);
    let out = dir.path().join("sound.wav");
    let output = run(Command::new(binary()).arg("render").arg(&entry).arg("-o").arg(&out).args(["--codec", "h264"]));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("--codec applies to video"), "{stderr}");
    assert!(!out.exists());
}

#[test]
fn an_audio_only_render_prints_json_and_takes_a_frame_range() {
    let dir = scratch("audio-json");
    let made = Command::new(nsh_media::ffmpeg_binary())
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:duration=3"])
        .arg(dir.path().join("tone.wav"))
        .status()
        .is_ok_and(|status| status.success());
    if !made {
        return;
    }
    let entry = dir.path().join("video.tsx");
    std::fs::write(
        &entry,
        r#"import { mount } from "nsh";
import { Audio, Composition } from "supermotion";

function Scene() {
  return <Audio src="tone.wav" />;
}

mount(() => <Composition id="main" width={320} height={180} fps={30} durationInFrames={90} component={Scene} />);
"#,
    )
    .unwrap();
    let out = dir.path().join("range.wav");
    let output =
        run(Command::new(binary()).arg("render").arg(&entry).arg("-o").arg(&out).args(["--frames", "30-59", "--json"]));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let result: serde_json::Value = serde_json::from_str(stdout.lines().last().expect("a result line")).expect("JSON");
    assert_eq!(result["type"], "result");
    assert_eq!(result["command"], "render");
    assert_eq!(result["frames"], 30);
    assert!((result["audioSeconds"].as_f64().expect("a duration") - 1.0).abs() < 1e-9, "{result}");
    let written = nsh_media::media_info(&out).expect("a readable file").duration;
    assert!((written - 1.0).abs() < 0.02, "{written}");
}

#[test]
fn props_from_a_file_render_as_the_same_props_inline() {
    let dir = scratch("props-file");
    let entry = write_label_composition(dir.path());
    std::fs::write(dir.path().join("props.json"), r#"{"label": "from file"}"#).unwrap();
    let from_file = dir.path().join("file.png");
    let output = run(Command::new(binary())
        .current_dir(dir.path())
        .arg("still")
        .arg(&entry)
        .arg("-o")
        .arg(&from_file)
        .args(["--props", "@props.json"]));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let inline = dir.path().join("inline.png");
    let output = run(Command::new(binary())
        .arg("still")
        .arg(&entry)
        .arg("-o")
        .arg(&inline)
        .args(["--props", r#"{"label": "from file"}"#]));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let defaults = dir.path().join("defaults.png");
    let output = run(Command::new(binary()).arg("still").arg(&entry).arg("-o").arg(&defaults));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let file_bytes = std::fs::read(&from_file).expect("the still from the file");
    assert_eq!(file_bytes, std::fs::read(&inline).expect("the inline still"), "the file's props are the inline ones");
    assert_ne!(file_bytes, std::fs::read(&defaults).expect("the default still"), "the props are merged over defaults");
}

#[test]
fn frames_take_props_from_a_file() {
    let dir = scratch("frames-props-file");
    let entry = write_label_composition(dir.path());
    std::fs::write(dir.path().join("props.json"), r#"{"label": "frames"}"#).unwrap();
    let out = dir.path().join("frames");
    let output = run(Command::new(binary())
        .current_dir(dir.path())
        .arg("frames")
        .arg(&entry)
        .arg("-o")
        .arg(&out)
        .args(["--frames", "0-0", "--props", "@props.json", "--quiet"]));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(out.join("frame-00000.png").is_file());
}

#[test]
fn props_files_that_cannot_be_read_or_parsed_fail_naming_the_file() {
    let dir = scratch("props-bad");
    let entry = write_label_composition(dir.path());
    let cases: [(&str, Option<&str>, &str); 3] = [
        ("missing.json", None, "reading the --props file missing.json"),
        ("broken.json", Some("{ label"), "broken.json is not JSON"),
        ("list.json", Some("[1, 2]"), "list.json must be a JSON object"),
    ];
    for (name, contents, expected) in cases {
        if let Some(contents) = contents {
            std::fs::write(dir.path().join(name), contents).unwrap();
        }
        let out = dir.path().join("out.png");
        let output = run(Command::new(binary())
            .current_dir(dir.path())
            .arg("still")
            .arg(&entry)
            .arg("-o")
            .arg(&out)
            .arg("--props")
            .arg(format!("@{name}")));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{name}: {stderr}");
        assert!(stderr.contains(expected), "{name}: {stderr}");
        assert!(!out.exists(), "{name}");
    }
}

fn find_all(bytes: &[u8], needle: &[u8]) -> Vec<usize> {
    bytes.windows(needle.len()).enumerate().filter(|(_, window)| *window == needle).map(|(at, _)| at).collect()
}

#[test]
fn a_handout_is_a_pdf_with_one_still_per_time_and_the_same_bytes_every_run() {
    let dir = scratch("handout");
    let entry = write_composition(dir.path(), 320, 180);
    let handout = |name: &str| {
        let out = dir.path().join(name);
        let output = run(Command::new(binary()).arg("handout").arg(&entry).args(["--at", "1s,5,1s", "-o"]).arg(&out));
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        std::fs::read(out).expect("the PDF")
    };
    let pdf = handout("a.pdf");
    assert!(pdf.starts_with(b"%PDF-1.4\n"));
    assert!(pdf.ends_with(b"%%EOF\n"));
    assert_eq!(find_all(&pdf, b"/Type /Page /Parent").len(), 2);
    assert_eq!(find_all(&pdf, b"/Count 2").len(), 1);
    assert_eq!(find_all(&pdf, b"/MediaBox [0 0 320 180]").len(), 2);

    let pages: Vec<usize> = ["30", "5"]
        .iter()
        .map(|frame| {
            let out = dir.path().join(format!("{frame}.jpg"));
            let output = run(Command::new(binary()).arg("still").arg(&entry).args(["--frame", frame, "-o"]).arg(&out));
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            let jpeg = std::fs::read(out).expect("the still");
            *find_all(&pdf, &jpeg).first().expect("the page holds the still's JPEG")
        })
        .collect();
    assert!(pages[0] < pages[1], "pages follow the order of --at");

    let tail = std::str::from_utf8(&pdf[find_all(&pdf, b"\nxref\n")[0] + 1..]).expect("an ASCII table");
    let mut lines = tail.lines().skip(1);
    let size: usize = lines.next().unwrap().split_once(' ').unwrap().1.parse().unwrap();
    lines.next();
    for number in 1..size {
        let offset: usize = lines.next().unwrap()[..10].parse().unwrap();
        assert!(pdf[offset..].starts_with(format!("{number} 0 obj\n").as_bytes()), "object {number}");
    }
    let start: usize = tail.lines().rev().nth(1).unwrap().parse().unwrap();
    assert!(pdf[start..].starts_with(b"xref\n"));

    assert!(handout("b.pdf") == pdf, "a second run writes the same bytes");
}

#[test]
fn a_handout_that_cannot_be_written_whole_leaves_no_file() {
    let dir = scratch("handout-bad");
    let entry = write_composition(dir.path(), 320, 180);
    for (name, at, expected) in [("a.png", "0", "a handout is written as .pdf"), ("a.pdf", "0,20000", "20000")] {
        let out = dir.path().join(name);
        let output = run(Command::new(binary()).arg("handout").arg(&entry).args(["--at", at, "-o"]).arg(&out));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{name}: {stderr}");
        assert!(stderr.contains(expected), "{name}: {stderr}");
        assert!(!out.exists(), "{name}");
    }
}

#[test]
fn every_command_that_takes_props_says_it_reads_a_file() {
    for command in ["render", "still", "frames", "preview", "handout"] {
        let output = run(Command::new(binary()).args([command, "--help"]));
        let help = String::from_utf8_lossy(&output.stdout);
        assert!(help.contains("@file.json"), "{command}: {help}");
    }
}

#[test]
fn an_asset_image_that_is_missing_fails_the_render_naming_it() {
    let dir = scratch("image-missing-asset");
    let entry =
        write_image_composition(dir.path(), r#"<Image src="asset:/nope.png" style={{ width: 100, height: 100 }} />"#);
    let out = dir.path().join("frame.png");
    let output = run(Command::new(binary()).arg("still").arg(&entry).arg("-o").arg(&out));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("ERR_RENDER_IMAGE_DECODE") && stderr.contains("asset:/nope.png"), "{stderr}");
    assert!(!out.exists());
}

#[test]
fn an_image_with_an_empty_src_draws_nothing_and_renders() {
    let dir = scratch("image-empty");
    let entry = write_image_composition(dir.path(), r#"<Image src="" style={{ width: 100, height: 100 }} />"#);
    let out = dir.path().join("frame.png");
    let output = run(Command::new(binary()).arg("still").arg(&entry).arg("-o").arg(&out));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(out.is_file());
}

#[test]
fn a_props_file_with_a_byte_order_mark_is_read_and_an_empty_name_is_refused() {
    let dir = scratch("props-bom");
    let entry = write_composition(dir.path(), 320, 180);
    std::fs::write(dir.path().join("props.json"), "\u{feff}{}").expect("writes the props");
    let still = |props: &str| {
        run(Command::new(binary())
            .current_dir(dir.path())
            .arg("still")
            .arg(&entry)
            .args(["-o", "out.png", "--props", props]))
    };
    let marked = still("@props.json");
    assert!(marked.status.success(), "{}", String::from_utf8_lossy(&marked.stderr));
    let unnamed = still("@");
    assert_eq!(unnamed.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&unnamed.stderr).contains("needs a file name"));
}

#[test]
fn what_an_svg_animation_leaves_still_prints_one_warning_a_render() {
    let dir = scratch("animated-svg");
    let entry = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/check/animated-svg.tsx");
    for (which, named) in [
        ("glow", Some("filter in @keyframes glow")),
        ("draw", Some("inline SVG")),
        ("img", None),
        ("canvas", None),
        ("image", None),
        ("still", None),
    ] {
        let output = run(Command::new(binary())
            .arg("frames")
            .arg(&entry)
            .arg("-o")
            .arg(dir.path().join(which))
            .args(["--concurrency", "3", "--props", &format!(r#"{{"which":"{which}"}}"#)]));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        let warnings: Vec<&str> = stderr.lines().filter(|line| line.contains("drawn still")).collect();
        assert_eq!(warnings.len(), usize::from(named.is_some()), "{which}: {stderr}");
        assert!(warnings.iter().all(|line| line.starts_with("warning: ") && line.contains(named.unwrap())), "{stderr}");
    }
}

#[test]
fn what_the_app_logs_reaches_the_terminal() {
    let dir = scratch("app-log");
    let entry = dir.path().join("log.tsx");
    std::fs::write(
        &entry,
        r#"import { Image, mount } from "nsh";
import { Composition } from "supermotion";
function Scene() {
  console.log("hello from the app");
  return <Image src="./nope.png" style={{ width: 10, height: 10 }} />;
}
mount(() => <Composition id="a" component={Scene} width={64} height={36} fps={30} durationInFrames={1} />);
"#,
    )
    .expect("writes the entry");
    let output = run(Command::new(binary()).arg("still").arg(&entry).arg("-o").arg(dir.path().join("out.png")));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.lines().any(|line| line == "hello from the app"), "{stderr}");
    assert!(stderr.contains("warning: the image ./nope.png"), "{stderr}");
}

#[test]
fn system_fonts_are_opt_in_and_say_so() {
    let dir = scratch("system-fonts");
    let entry = write_composition(dir.path(), 320, 180);
    let still = |name: &str, extra: &[&str]| {
        run(Command::new(binary()).arg("still").arg(&entry).arg("-o").arg(dir.path().join(name)).args(extra))
    };
    let off = still("off.png", &[]);
    assert!(off.status.success(), "{}", String::from_utf8_lossy(&off.stderr));
    assert!(!String::from_utf8_lossy(&off.stderr).contains("--system-fonts"));
    let on = still("on.png", &["--system-fonts"]);
    assert!(on.status.success(), "{}", String::from_utf8_lossy(&on.stderr));
    assert!(String::from_utf8_lossy(&on.stderr).contains("--system-fonts is on"));
}

#[test]
fn preview_without_nsh_names_the_install_command_and_the_video_alternative() {
    let dir = scratch("preview-no-nsh");
    let entry = write_composition(dir.path(), 640, 360);
    let mut command = Command::new(binary());
    let output = run(without_nsh(command.arg("preview").arg(&entry), dir.path()));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("not on PATH"), "{stderr}");
    assert!(stderr.contains("curl -fsSL https://nsh.dev/install.sh"), "{stderr}");
    assert!(stderr.contains("preview --video"), "{stderr}");
    assert!(!dir.path().join(".supermotion").exists());
}

#[test]
fn preview_video_does_not_need_nsh() {
    let dir = scratch("preview-video");
    let missing = dir.path().join("missing.tsx");
    let output = run(Command::new(binary())
        .args(["preview", "--video"])
        .arg(&missing)
        .env_remove("NSH")
        .env("PATH", dir.path()));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(!stderr.contains("not on PATH"), "{stderr}");
    assert!(stderr.contains("missing.tsx"), "{stderr}");
}

#[test]
fn the_video_flags_need_video() {
    let dir = scratch("preview-flags");
    let entry = write_composition(dir.path(), 640, 360);
    let output = run(Command::new(binary()).arg("preview").arg(&entry).arg("--watch").env("PATH", dir.path()));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("--video"), "{stderr}");
}

#[test]
fn a_webm_output_is_vp9_without_a_codec_flag() {
    if !make_tone(&scratch("webm-ffmpeg").path().join("tone.wav"), "sine=duration=0.1") {
        return;
    }
    let dir = scratch("webm-codec");
    let entry = write_composition(dir.path(), 320, 180);
    let out = dir.path().join("out.webm");
    let output = run(Command::new(binary()).arg("render").arg(&entry).arg("-o").arg(&out).args(["--frames", "0-3"]));
    let error = String::from_utf8_lossy(&output.stderr);
    if error.contains("this ffmpeg has no libvpx-vp9 encoder") {
        eprintln!("skipping: {error}");
        return;
    }
    assert!(output.status.success(), "{error}");
    let info = nsh_media::probe(&out).expect("a readable video");
    assert_eq!(info.codec, "vp9");
}

#[cfg(unix)]
#[test]
fn a_webm_render_names_the_vp9_encoder_this_ffmpeg_lacks() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("webm-no-vp9");
    let entry = write_composition(dir.path(), 320, 180);
    let fake = dir.path().join("ffmpeg");
    std::fs::write(&fake, "#!/bin/sh\nif [ \"$2\" = -encoders ]; then echo ' V....D libx264 H.264'; else echo \"Unrecognized option 'row-mt'.\" >&2; exit 1; fi\n").unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut command = Command::new(binary());
    command.env("FFMPEG", &fake).arg("render").arg(&entry).arg("-o").arg(dir.path().join("out.webm"));
    let output = run(command.args(["--encoder", "ffmpeg", "--frames", "0-3"]));
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{error}");
    assert!(error.contains("this ffmpeg has no libvpx-vp9 encoder, which VP9 needs"), "{error}");
}

#[test]
fn a_loudness_the_mix_cannot_reach_warns_with_the_level_it_gets() {
    let dir = scratch("loudness-warning");
    let peaky = "aevalsrc='if(lt(mod(t,2),0.005),0.9,0.02)*sin(2*PI*440*t)':d=4:s=48000";
    if !make_tone(&dir.path().join("peaky.wav"), peaky) {
        return;
    }
    let entry = dir.path().join("video.tsx");
    std::fs::write(
        &entry,
        r#"import { mount } from "nsh";
import { Audio, Composition } from "supermotion";

const Scene = () => <Audio src="peaky.wav" />;

mount(() => <Composition id="main" width={320} height={180} fps={30} durationInFrames={120} audio={{ loudness: -14 }} component={Scene} />);
"#,
    )
    .unwrap();
    let out = dir.path().join("mix.wav");
    let output = run(Command::new(binary()).arg("render").arg(&entry).arg("-o").arg(&out));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let measured = ffmpeg_integrated(&out);
    let warning = stderr.lines().find(|line| line.starts_with("warning: ")).expect("a warning");
    let words: Vec<&str> = warning.split_whitespace().collect();
    let at = words.iter().position(|word| word.starts_with("LUFS")).expect("a level");
    let named: f64 = words[at - 1].parse().expect("a number");
    assert!((named - measured).abs() < 0.5, "{warning}, but the file measures {measured} LUFS");
}

#[test]
fn cache_info_and_clear_cover_the_rendered_segments() {
    let dir = scratch("segment-cache");
    if !make_tone(&dir.path().join("tone.wav"), "sine=duration=0.1") {
        return;
    }
    let entry = write_composition(dir.path(), 320, 180);
    let cache = dir.path().join("cache");
    let supermotion = |arguments: &[&str]| {
        run(Command::new(binary()).args(arguments).current_dir(dir.path()).env("SUPERMOTION_CACHE", &cache))
    };
    let entry = entry.to_string_lossy();
    // why: segments need a software encoder, and auto takes VideoToolbox on a Mac with few cores.
    let hardware = ["--hardware", "software"];
    let render = ["render", &entry, "-o", "out.mp4", "--frames", "0-7", "--segments", "2", "--cache", "--json"];
    let rendered = supermotion(&[&render[..], &hardware].concat());
    assert!(rendered.status.success(), "{rendered:?}");
    let info = last_json(&supermotion(&["cache", "info", "--json"]));
    assert_eq!(info["segments"]["directory"], cache.join("segments").display().to_string());
    assert!(info["segments"]["files"].as_u64().expect("a count") >= 2, "{info}");
    assert!(info["segments"]["bytes"].as_u64().expect("a size") > 0, "{info}");
    let cleared = last_json(&supermotion(&["cache", "clear", "--json"]));
    assert_eq!(cleared["segments"]["removed"], info["segments"]["files"]);
    assert_eq!(std::fs::read_dir(cache.join("segments")).expect("the folder").count(), 0);
}

#[test]
fn cache_info_and_clear_cover_the_bakes() {
    let dir = scratch("bake-cache");
    let cache = dir.path().join("cache");
    let bakes = cache.join("bakes");
    std::fs::create_dir_all(&bakes).expect("the folder");
    std::fs::write(bakes.join("one.smbake"), b"bake").expect("writes a bake");
    let supermotion = |arguments: &[&str]| {
        run(Command::new(binary()).args(arguments).current_dir(dir.path()).env("SUPERMOTION_CACHE", &cache))
    };
    let info = last_json(&supermotion(&["cache", "info", "--json"]));
    let directory = bakes.display().to_string();
    assert_eq!(info["bakes"], serde_json::json!({ "directory": directory, "files": 1, "bytes": 4 }));
    let cleared = last_json(&supermotion(&["cache", "clear", "--json"]));
    assert_eq!(cleared["bakes"], serde_json::json!({ "directory": directory, "removed": 1 }));
    assert_eq!(std::fs::read_dir(&bakes).expect("the folder").count(), 0);
}

#[test]
fn a_gif_output_needs_no_codec_flag() {
    let dir = scratch("gif-codec");
    let entry = write_composition(dir.path(), 320, 180);
    let output = run(Command::new(binary())
        .arg("render")
        .arg(&entry)
        .arg("-o")
        .arg(dir.path().join("out.gif"))
        .args(["--encoder", "native"]));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("GIF is only written by ffmpeg"), "{stderr}");
}

#[test]
fn a_gif_without_ffmpeg_says_gif_needs_ffmpeg() {
    let dir = scratch("gif-no-ffmpeg");
    let entry = dir.path().join("video.tsx");
    std::fs::write(
        &entry,
        r##"import { mount, Text } from "nsh";
import { AbsoluteFill, Composition, useCurrentFrame } from "supermotion";

function Scene() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Text style={{ color: "#ffffff" }}>{`frame ${frame()}`}</Text>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="main" width={320} height={180} fps={30} durationInFrames={30} component={Scene} />);
"##,
    )
    .unwrap();
    let empty = dir.path().join("empty-bin");
    std::fs::create_dir_all(&empty).unwrap();
    let output = run(Command::new(binary())
        .arg("render")
        .arg(&entry)
        .arg("-o")
        .arg(dir.path().join("out.gif"))
        .env("PATH", &empty)
        .env_remove("FFMPEG"));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("GIF needs ffmpeg"), "{stderr}");
    assert!(!dir.path().join("out.gif").exists());
}

#[cfg(target_os = "macos")]
fn short_composition(dir: &Path, with_audio: bool) -> PathBuf {
    let audio = if with_audio { r#"<Audio src="tone.wav" volume={0.5} />"# } else { "" };
    let entry = dir.join("video.tsx");
    std::fs::write(
        &entry,
        format!(
            r##"import {{ mount, Text }} from "nsh";
import {{ AbsoluteFill, Audio, Composition, useCurrentFrame }} from "supermotion";

function Scene() {{
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{{{ backgroundColor: "#000000" }}}}>
      <Text style={{{{ color: "#ffffff" }}}}>{{`frame ${{frame()}}`}}</Text>
      {audio}
    </AbsoluteFill>
  );
}}

mount(() => <Composition id="main" width={{320}} height={{180}} fps={{30}} durationInFrames={{30}} component={{Scene}} />);
"##
        ),
    )
    .unwrap();
    entry
}

#[cfg(target_os = "macos")]
fn write_sine_wav(path: &Path, seconds: u32) {
    let rate = 44_100u32;
    let data_len = rate * seconds * 2;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for index in 0..rate * seconds {
        let phase = 2.0 * std::f64::consts::PI * 440.0 * f64::from(index) / f64::from(rate);
        wav.extend_from_slice(&((phase.sin() * 8000.0) as i16).to_le_bytes());
    }
    std::fs::write(path, wav).unwrap();
}

#[cfg(target_os = "macos")]
fn ffprobe_on_path() -> bool {
    Command::new("ffprobe").arg("-version").output().is_ok_and(|output| output.status.success())
}

#[cfg(target_os = "macos")]
fn render_without_ffmpeg(dir: &Path, entry: &Path, output: &Path, extra: &[&str]) -> Output {
    let empty = dir.join("empty-bin");
    std::fs::create_dir_all(&empty).unwrap();
    Command::new(binary())
        .arg("render")
        .arg(entry)
        .arg("-o")
        .arg(output)
        .args(extra)
        .env("PATH", &empty)
        .env_remove("FFMPEG")
        .output()
        .expect("the CLI starts")
}

#[cfg(target_os = "macos")]
#[test]
fn render_falls_back_to_native_without_ffmpeg_or_ffprobe() {
    let dir = scratch("native-fallback");
    let entry = short_composition(dir.path(), false);
    let output = dir.path().join("out.mp4");
    let result = render_without_ffmpeg(dir.path(), &entry, &output, &["--codec", "h264"]);
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(result.status.success(), "{stderr}");
    assert!(!String::from_utf8_lossy(&result.stdout).contains("fixed bitrate"), "{stderr}");
    assert!(partial_files(dir.path()).is_empty(), "a partial video was left behind");
    assert!(output.exists());
    if ffprobe_on_path() {
        let info = nsh_media::probe(&output).expect("probes");
        assert_eq!(info.frames, 30);
        assert!(!info.has_audio);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn render_with_an_audio_clip_falls_back_to_native_without_ffprobe() {
    let dir = scratch("native-audio");
    let entry = short_composition(dir.path(), true);
    write_sine_wav(&dir.path().join("tone.wav"), 1);
    let output = dir.path().join("audio.mp4");
    let result = render_without_ffmpeg(dir.path(), &entry, &output, &[]);
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(result.status.success(), "{stderr}");
    assert!(partial_files(dir.path()).is_empty(), "a partial video was left behind");
    if ffprobe_on_path() {
        let info = nsh_media::probe(&output).expect("probes");
        assert_eq!(info.frames, 30);
        assert!(info.has_audio);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_set_ffmpeg_path_that_is_missing_fails_without_falling_back() {
    let dir = scratch("ffmpeg-missing");
    let entry = short_composition(dir.path(), false);
    let output = dir.path().join("out.mp4");
    let result = Command::new(binary())
        .arg("render")
        .arg(&entry)
        .arg("-o")
        .arg(&output)
        .env("FFMPEG", "/nonexistent/ffmpeg")
        .output()
        .expect("the CLI starts");
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success());
    assert!(stderr.contains("ERR_MEDIA_FFMPEG_NOT_FOUND"), "{stderr}");
    assert!(!output.exists());
    assert!(partial_files(dir.path()).is_empty());
}

#[cfg(target_os = "macos")]
#[test]
fn hardware_without_ffmpeg_is_an_error_not_ignored() {
    let dir = scratch("hardware-fallback");
    let entry = short_composition(dir.path(), false);
    let output = dir.path().join("out.mp4");
    let result = render_without_ffmpeg(dir.path(), &entry, &output, &["--hardware", "software"]);
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success());
    assert!(stderr.contains("--hardware needs ffmpeg"), "{stderr}");
    assert!(!output.exists());
}

#[test]
fn preview_flags_need_video_or_exact() {
    let dir = scratch("preview-mode");
    let entry = dir.path().join("video.tsx");
    let cases: [&[&str]; 3] = [&["--composition", "main"], &["--scale", "1"], &["--props", "{}"]];
    for flags in cases {
        let output = run(Command::new(binary()).arg("preview").arg(&entry).args(flags).env("PATH", dir.path()));
        assert_eq!(output.status.code(), Some(2), "{flags:?}: {}", String::from_utf8_lossy(&output.stderr));
    }
}

#[test]
fn preview_exact_conflicts_with_video_and_no_open_needs_exact() {
    let dir = scratch("preview-exact-flags");
    let entry = dir.path().join("video.tsx");
    let both = run(Command::new(binary()).args(["preview", "--exact", "--video"]).arg(&entry).env("PATH", dir.path()));
    assert_eq!(both.status.code(), Some(2), "{}", String::from_utf8_lossy(&both.stderr));
    let no_open = run(Command::new(binary()).arg("preview").arg(&entry).arg("--no-open").env("PATH", dir.path()));
    assert_eq!(no_open.status.code(), Some(2), "{}", String::from_utf8_lossy(&no_open.stderr));
}

#[test]
fn preview_exact_warns_that_it_is_legacy_and_deprecated() {
    let dir = scratch("preview-exact-deprecated");
    let entry = write_composition(dir.path(), 640, 360);
    let run_out = run(Command::new(binary())
        .args(["preview", "--exact", "--no-open", "--props", "not-json"])
        .arg(&entry)
        .env("PATH", dir.path()));
    let stderr = String::from_utf8_lossy(&run_out.stderr);
    assert!(
        stderr.contains("legacy and deprecated") && stderr.contains("no longer maintained"),
        "expected deprecation warning on stderr, got: {stderr}"
    );
    let help = run(Command::new(binary()).args(["preview", "--help"]));
    let stdout = String::from_utf8_lossy(&help.stdout);
    assert!(
        stdout.contains("--exact") && stdout.contains("legacy") && stdout.contains("deprecated"),
        "expected --exact help to mark it legacy and deprecated, got: {stdout}"
    );
}

#[test]
fn preview_target_and_video_cannot_be_combined() {
    let dir = scratch("preview-target-video");
    let entry = write_composition(dir.path(), 640, 360);
    let output = run(Command::new(binary())
        .arg("preview")
        .arg(&entry)
        .args(["--video", "--target", "web"])
        .env("PATH", dir.path()));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("cannot be used with"), "{stderr}");
}

#[test]
fn preview_port_without_the_web_target_is_refused_before_nsh_is_looked_for() {
    let dir = scratch("preview-port-no-web");
    let entry = write_composition(dir.path(), 640, 360);
    let output = run(Command::new(binary())
        .arg("preview")
        .arg(&entry)
        .args(["--port", "18790"])
        .env_remove("NSH")
        .env("PATH", dir.path()));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("--target web"), "{stderr}");
    assert!(!stderr.contains("not on PATH"), "{stderr}");
    assert!(!dir.path().join(".supermotion").exists());
}

#[test]
fn preview_port_with_video_is_refused() {
    let dir = scratch("preview-port-video");
    let entry = write_composition(dir.path(), 640, 360);
    let output = run(Command::new(binary())
        .args(["preview", "--video"])
        .arg(&entry)
        .args(["--port", "1"])
        .env("PATH", dir.path()));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("--target web"), "{stderr}");
}

#[test]
fn preview_rejects_an_unknown_target() {
    let dir = scratch("preview-target-unknown");
    let entry = write_composition(dir.path(), 640, 360);
    let output =
        run(Command::new(binary()).arg("preview").arg(&entry).args(["--target", "ios"]).env("PATH", dir.path()));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("web"), "the possible values are listed: {stderr}");
}

#[test]
fn preview_web_target_looks_for_nsh_like_the_window_does() {
    let dir = scratch("preview-target-web");
    let entry = write_composition(dir.path(), 640, 360);
    let mut command = Command::new(binary());
    let output = run(without_nsh(command.arg("preview").arg(&entry).args(["--target", "web"]), dir.path()));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("not on PATH"), "{stderr}");
}

#[test]
fn preview_target_web_and_exact_cannot_be_combined() {
    let dir = scratch("preview-target-exact");
    let entry = write_composition(dir.path(), 640, 360);
    let output = run(Command::new(binary())
        .arg("preview")
        .arg(&entry)
        .args(["--exact", "--target", "web"])
        .env("PATH", dir.path()));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("cannot be used with"), "{stderr}");
}

#[test]
fn skill_prints_the_guide_to_stdout() {
    let output = run(Command::new(binary()).arg("skill"));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.starts_with("---"), "{stdout}");
    assert!(stdout.contains("supermotion render"), "{stdout}");
}

#[test]
fn every_reference_page_prints_by_name_and_the_guide_lists_it() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let guide = std::fs::read_to_string(root.join("skills/supermotion/SKILL.md")).unwrap();
    let pages: Vec<String> = std::fs::read_dir(root.join("skills/supermotion/reference"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "md"))
        .map(|path| path.file_stem().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(pages.len(), 10, "{pages:?}");
    for page in pages {
        let output = run(Command::new(binary()).arg("skill").arg(&page));
        assert!(output.status.success(), "skill {page}: {}", String::from_utf8_lossy(&output.stderr));
        let expected = std::fs::read(root.join(format!("skills/supermotion/reference/{page}.md"))).unwrap();
        assert_eq!(output.stdout, expected, "skill {page} prints its file");
        assert!(guide.contains(&format!("`{page}`")), "SKILL.md does not list the page {page}");
    }
}

#[test]
fn legacy_reference_aliases_print_their_consolidated_page() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let aliases = [
        ("story", "design"),
        ("styles", "design"),
        ("spec", "design"),
        ("craft-motion", "design"),
        ("storyboard", "design"),
        ("genre-launch", "design"),
        ("genre-explainer", "design"),
        ("genre-data", "design"),
        ("genre-vertical", "design"),
        ("genre-three", "design"),
        ("animation", "api"),
        ("timeline", "api"),
        ("timing", "api"),
        ("transitions", "api"),
        ("morph", "api"),
        ("data", "api"),
        ("code", "blocks"),
        ("text", "blocks"),
        ("tex", "blocks"),
        ("charts", "charts-geo"),
        ("geo", "charts-geo"),
        ("video", "media-fx"),
        ("effects", "media-fx"),
        ("shapes", "media-fx"),
        ("lottie", "media-fx"),
        ("audio", "audio-captions"),
        ("voice", "audio-captions"),
        ("captions", "audio-captions"),
        ("output", "review"),
        ("studio", "review"),
        ("fonts", "review"),
        ("templates", "review"),
    ];
    for (alias, target) in aliases {
        let output = run(Command::new(binary()).arg("skill").arg(alias));
        assert!(output.status.success(), "skill {alias}: {}", String::from_utf8_lossy(&output.stderr));
        let expected = std::fs::read(root.join(format!("skills/supermotion/reference/{target}.md"))).unwrap();
        assert_eq!(output.stdout, expected, "skill {alias} resolves to {target}");
    }
    let unknown = run(Command::new(binary()).arg("skill").arg("nonexistent-page"));
    assert_eq!(unknown.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&unknown.stderr);
    assert!(
        stderr.contains("design, three, physics, api, blocks, charts-geo, media-fx, audio-captions, review, porting"),
        "{stderr}"
    );
}

#[test]
fn skill_out_writes_the_guide_and_refuses_to_overwrite_without_force() {
    let dir = scratch("skill");
    let path = dir.path().join("skills").join("supermotion").join("SKILL.md");
    let printed = run(Command::new(binary()).arg("skill")).stdout;

    let written = run(Command::new(binary()).arg("skill").arg("-o").arg(&path));
    assert!(written.status.success(), "{}", String::from_utf8_lossy(&written.stderr));
    assert_eq!(std::fs::read(&path).unwrap(), printed);
    let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills/supermotion/reference");
    let pages = dir.path().join("skills/supermotion/reference");
    let count = std::fs::read_dir(&sources).unwrap().map(Result::unwrap).fold(0, |count, page| {
        let written = std::fs::read(pages.join(page.file_name())).expect("the page is written");
        assert_eq!(written, std::fs::read(page.path()).unwrap(), "{:?}", page.file_name());
        count + 1
    });
    assert_eq!(std::fs::read_dir(&pages).unwrap().count(), count);

    std::fs::remove_file(&path).unwrap();
    std::fs::write(pages.join("design.md"), "edited by hand").unwrap();
    let refused = run(Command::new(binary()).arg("skill").arg("-o").arg(&path));
    assert_eq!(refused.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("design.md"));
    assert!(!path.exists(), "a refusal writes nothing");
    assert_eq!(std::fs::read_to_string(pages.join("design.md")).unwrap(), "edited by hand");

    std::fs::write(&path, "edited by hand").unwrap();
    let refused = run(Command::new(binary()).arg("skill").arg("-o").arg(&path));
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert_eq!(refused.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("--force"), "{stderr}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "edited by hand");

    let forced = run(Command::new(binary()).arg("skill").arg("-o").arg(&path).arg("--force"));
    assert!(forced.status.success(), "{}", String::from_utf8_lossy(&forced.stderr));
    assert_eq!(std::fs::read(&path).unwrap(), printed);
}

#[test]
fn the_skill_api_table_and_types_line_match_the_exports_of_the_index() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let index = std::fs::read_to_string(root.join("tsx/index.tsx")).unwrap();
    let api = std::fs::read_to_string(root.join("skills/supermotion/reference/api.md")).unwrap();
    let (values, types) = exports(&index);
    let table = api_table(&api);
    assert!(table.len() >= 20, "the API table names {} exports: {table:?}", table.len());
    for name in &table {
        assert!(
            values.contains(name) || types.contains(name),
            "the skill's API table names `{name}`, which tsx/index.tsx does not export"
        );
    }
    for name in &values {
        assert!(
            table.contains(name),
            "tsx/index.tsx exports the value `{name}`, which the skill's API table does not name"
        );
    }
    let named = types_line(&api);
    assert!(!named.is_empty(), "the skill's API section has no `Types:` line");
    for name in &named {
        assert!(
            types.contains(name),
            "the skill's types line names `{name}`, which tsx/index.tsx does not export as a type"
        );
    }
    for name in &types {
        assert!(
            named.contains(name),
            "tsx/index.tsx exports the type `{name}`, which the skill's types line does not name"
        );
    }
}

#[test]
fn every_export_of_a_feature_module_is_in_a_reference_page() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let index = std::fs::read_to_string(root.join("tsx/index.tsx")).unwrap();
    let pages: String = std::fs::read_dir(root.join("skills/supermotion/reference"))
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect();
    let modules: Vec<&str> =
        index.lines().filter_map(|line| line.strip_prefix("export * from \"./")?.strip_suffix("\";")).collect();
    assert!(modules.len() >= 10, "{modules:?}");
    for module in modules {
        let file = ["ts", "tsx"]
            .iter()
            .map(|extension| root.join(format!("tsx/{module}.{extension}")))
            .find(|path| path.exists())
            .unwrap_or_else(|| panic!("tsx/{module} does not exist"));
        for (name, rest) in feature_exports(&std::fs::read_to_string(file).unwrap()) {
            assert!(
                pages.contains(&format!("`{name}`")) || pages.contains(&format!("`<{name}>`")),
                "tsx/{module} exports `{name}` ({rest}), which no page in skills/supermotion/reference names"
            );
        }
    }
}

#[test]
fn every_export_an_eval_brief_names_exists() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let index = std::fs::read_to_string(root.join("tsx/index.tsx")).unwrap();
    let (mut names, _) = exports(&index);
    for module in index.lines().filter_map(|line| line.strip_prefix("export * from \"./")?.strip_suffix("\";")) {
        let source = std::fs::read_to_string(root.join(format!("tsx/{module}.tsx")))
            .or_else(|_| std::fs::read_to_string(root.join(format!("tsx/{module}.ts"))))
            .unwrap();
        names.extend(feature_exports(&source).into_iter().map(|(name, _)| name));
    }

    let mut briefs = 0;
    for entry in std::fs::read_dir(root.join("skills/supermotion/evals")).expect("the eval briefs") {
        let path = entry.unwrap().path();
        if path.file_name().is_some_and(|name| name == "README.md") {
            continue;
        }
        briefs += 1;
        let brief = std::fs::read_to_string(&path).unwrap();
        assert!(brief.contains("\n## Pass criteria\n"), "{path:?} has no pass criteria");
        let uses = brief.lines().find_map(|line| line.strip_prefix("Uses: ")).unwrap_or_else(|| panic!("{path:?}"));
        let listed = uses.split('`').skip(1).step_by(2);
        let tagged = brief.split("`<").skip(1);
        for span in listed.chain(tagged) {
            let name = identifier(span.trim_start_matches('<'));
            assert!(names.contains(&name), "{path:?} names `{name}`, which supermotion does not export");
        }
    }
    assert_eq!(briefs, 5);
}

fn feature_exports(source: &str) -> Vec<(String, String)> {
    source
        .lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("export ")?;
            let rest = rest.strip_prefix("async ").unwrap_or(rest);
            let named = rest.strip_prefix("function ").or_else(|| rest.strip_prefix("const "))?;
            Some((identifier(named.trim_start_matches(['*', ' '])), line.to_owned()))
        })
        .collect()
}

fn identifier(text: &str) -> String {
    text.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect()
}

fn exports(source: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut values = BTreeSet::new();
    let mut types = BTreeSet::new();
    let mut lines = source.lines();
    while let Some(line) = lines.next() {
        let Some(rest) = line.trim_start().strip_prefix("export ") else { continue };
        if rest.starts_with("* from ") {
            continue;
        }
        if let Some(rest) = rest.strip_prefix("function ").or_else(|| rest.strip_prefix("const ")) {
            values.insert(identifier(rest));
        } else if let Some(rest) = rest.strip_prefix("type ").filter(|rest| !rest.starts_with('{')) {
            types.insert(identifier(rest));
        } else if rest.starts_with('{') || rest.starts_with("type {") {
            let is_type_block = rest.starts_with("type");
            let mut block = rest.to_owned();
            while !block.contains('}') {
                block.push(' ');
                block.push_str(lines.next().unwrap_or_else(|| panic!("an export block in tsx/index.tsx never closes")));
            }
            let open = block.find('{').expect("an export block has a '{'") + 1;
            let close = block.find('}').expect("an export block has a '}'");
            for entry in block[open..close].split(',').map(str::trim).filter(|entry| !entry.is_empty()) {
                let (is_type, name) = match entry.strip_prefix("type ") {
                    Some(name) => (true, name),
                    None => (is_type_block, entry),
                };
                assert!(
                    !name.contains(" as "),
                    "the skill test does not read the export alias `{entry}` in tsx/index.tsx"
                );
                if is_type {
                    types.insert(name.to_owned());
                } else {
                    values.insert(name.to_owned());
                }
            }
        } else {
            panic!("the skill test does not read this export in tsx/index.tsx: `{}`", line.trim());
        }
    }
    (values, types)
}

fn api_table(guide: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut in_api = false;
    for line in guide.lines() {
        if line.starts_with("## ") {
            in_api = line == "## API";
        } else if in_api && line.starts_with("| `") {
            names.insert(identifier(line.trim_start_matches("| `")));
        }
    }
    names
}

fn types_line(guide: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut in_api = false;
    for line in guide.lines() {
        if line.starts_with("## ") {
            in_api = line == "## API";
        } else if in_api && line.starts_with("Types: ") {
            names.extend(line.split('`').skip(1).step_by(2).map(str::to_owned));
        }
    }
    names
}

fn make_tone(path: &Path, source: &str) -> bool {
    Command::new(nsh_media::ffmpeg_binary())
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", source, "-ac", "2", "-ar", "48000"])
        .arg(path)
        .status()
        .is_ok_and(|status| status.success())
}

#[test]
fn audio_sfx_writes_the_named_sound_to_a_wav_file() {
    let dir = scratch("audio-sfx");
    let out = dir.path().join("out.wav");
    let made = run(Command::new(binary())
        .args(["audio", "sfx", "whoosh", "--seed", "2", "--seconds", "0.25", "-o"])
        .arg(&out));
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
    let whoosh = &nsh_media::SFX[0];
    assert_eq!(std::fs::read(&out).expect("the file"), whoosh.wav(2, 0.25).expect("a WAV"));
    let refused = run(Command::new(binary()).args(["audio", "sfx", "woosh", "-o"]).arg(&out));
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(!refused.status.success() && stderr.contains("did you mean \"whoosh\"?"), "{stderr}");
}

#[test]
fn check_and_audio_at_accept_a_generated_sound() {
    let dir = scratch("sfx-check");
    let entry = dir.path().join("video.tsx");
    std::fs::write(
        &entry,
        "import { mount } from \"nsh\";\nimport { AbsoluteFill, Audio, Composition, sfx } from \"supermotion\";\n\nfunction Scene() {\n  return <AbsoluteFill style={{ backgroundColor: \"#202830\" }}><Audio src={sfx(\"ding\")} /></AbsoluteFill>;\n}\n\nmount(() => <Composition id=\"sfx\" width={320} height={180} fps={30} durationInFrames={36} component={Scene} />);\n",
    )
    .expect("writes the composition");
    let at = last_json(&run(Command::new(binary()).args(["audio", "at"]).arg(&entry).args(["0", "--json"])));
    assert!(at["times"][0]["clips"][0]["file"].as_str().is_some_and(|file| file.ends_with(".wav")), "{at}");
    let checked = run(Command::new(binary()).arg("check").arg(&entry).arg("--json"));
    let report = String::from_utf8_lossy(&checked.stdout);
    assert!(checked.status.success() && !report.contains("E_AUDIO") && !report.contains("W_AUDIO"), "{report}");
}

fn last_json(output: &Output) -> serde_json::Value {
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_str(stdout.lines().last().expect("a result line")).expect("JSON")
}

fn ffmpeg_integrated(path: &Path) -> f64 {
    let measured = Command::new(nsh_media::ffmpeg_binary())
        .args(["-hide_banner", "-nostats", "-i"])
        .arg(path)
        .args(["-af", "ebur128", "-f", "null", "-"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&measured.stderr);
    let summary = stderr.split("Integrated loudness:").nth(1).expect("a summary");
    let line = summary.lines().find(|line| line.contains("I:")).expect("an I line");
    line.split("I:").nth(1).unwrap().trim().trim_end_matches("LUFS").trim().parse().unwrap()
}

#[test]
fn audio_analyze_measures_a_file_like_ffmpeg_ebur128() {
    let dir = scratch("audio-analyze");
    let tone = dir.path().join("tone.wav");
    if !make_tone(&tone, "aevalsrc=0.3*sin(2*PI*997*t)|0.1*sin(2*PI*440*t):s=48000:d=6") {
        return;
    }
    let report = last_json(&run(Command::new(binary()).args(["audio", "analyze"]).arg(&tone).arg("--json")));
    assert_eq!(report["command"], "audio analyze");
    let ours = report["integratedLufs"].as_f64().expect("a level");
    let theirs = ffmpeg_integrated(&tone);
    assert!((ours - theirs).abs() <= 0.2, "ours {ours} LUFS, ffmpeg {theirs} LUFS");
    assert_eq!(report["clippedSamples"], 0);
    assert!((report["samplePeakDbfs"].as_f64().unwrap() - 20.0 * 0.3f64.log10()).abs() < 0.05, "{report}");
}

fn write_mix_entry(dir: &Path) -> PathBuf {
    let entry = dir.join("video.tsx");
    std::fs::write(
        &entry,
        r#"import { mount } from "nsh";
import { Audio, Composition, Sequence } from "supermotion";

function Scene() {
  return (
    <>
      <Audio src="music.wav" duckUnderVoice />
      <Sequence name="Intro" from={0} durationInFrames={30}>
        <Audio src="voice.wav" voice from={6} trimEnd={0.5} />
      </Sequence>
    </>
  );
}

mount(() => <Composition id="main" width={320} height={180} fps={30} durationInFrames={90} component={Scene} />);
"#,
    )
    .unwrap();
    entry
}

#[test]
fn audio_analyze_breaks_an_entry_down_by_sequence_and_draws_its_waveform() {
    let dir = scratch("audio-entry");
    if !make_tone(&dir.path().join("music.wav"), "sine=frequency=440:duration=4")
        || !make_tone(&dir.path().join("voice.wav"), "sine=frequency=880:duration=1")
    {
        return;
    }
    let entry = write_mix_entry(dir.path());
    let png = dir.path().join("wave.png");
    let report = last_json(&run(Command::new(binary())
        .args(["audio", "analyze"])
        .arg(&entry)
        .args(["--frames", "0-59", "--json", "--waveform"])
        .arg(&png)));
    assert!((report["seconds"].as_f64().unwrap() - 2.0).abs() < 0.01, "{report}");
    let sequences = report["sequences"].as_array().expect("sequences");
    assert_eq!(sequences.len(), 1, "{report}");
    assert_eq!(sequences[0]["name"], "Intro");
    assert_eq!(sequences[0]["end"], 1.0);
    assert!(report["integratedLufs"].as_f64().is_some(), "{report}");
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&png).expect("the waveform")));
    let info = decoder.read_info().unwrap();
    assert_eq!((info.info().width, info.info().height), (1600, 420));
}

#[test]
fn audio_at_lists_the_clips_playing_with_their_file_time_and_duck() {
    let dir = scratch("audio-at");
    if !make_tone(&dir.path().join("music.wav"), "sine=frequency=440:duration=4")
        || !make_tone(&dir.path().join("voice.wav"), "sine=frequency=880:duration=1")
    {
        return;
    }
    let entry = write_mix_entry(dir.path());
    let report = last_json(&run(Command::new(binary()).args(["audio", "at"]).arg(&entry).args(["0.1s,15", "--json"])));
    let times = report["times"].as_array().expect("times");
    assert_eq!(times.len(), 2);
    assert_eq!(times[0]["clips"].as_array().unwrap().len(), 1, "only the music before the voice: {report}");
    let under = times[1]["clips"].as_array().unwrap();
    assert_eq!(under.len(), 2, "{report}");
    let music = under.iter().find(|clip| clip["voice"] == false).expect("the music");
    let voice = under.iter().find(|clip| clip["voice"] == true).expect("the voice");
    assert_eq!(music["fileSeconds"], 0.5);
    assert_eq!(music["duckedDb"], -12.0);
    assert_eq!(voice["fileSeconds"], 0.3);
    assert_eq!(voice["duckedDb"], 0.0);
}

fn json_lines(output: &Output) -> Vec<serde_json::Value> {
    String::from_utf8_lossy(&output.stdout).lines().filter_map(|line| serde_json::from_str(line).ok()).collect()
}

#[test]
fn check_timeline_and_inspect_json_carry_the_result_envelope() {
    let dir = scratch("envelope");
    let entry = write_composition(dir.path(), 64, 36);
    for command in ["check", "timeline", "inspect"] {
        let mut args = vec![command];
        if command == "check" {
            args.extend(["--frames", "0-3"]);
        }
        let output = run(Command::new(binary()).args(&args).arg(&entry).arg("--json"));
        let lines = json_lines(&output);
        assert_eq!(lines.len(), 1, "{command}: {}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(lines[0]["type"], "result", "{command}: {}", lines[0]);
        assert_eq!(lines[0]["command"], command, "{}", lines[0]);
        if command == "check" {
            assert!(lines[0]["passed"].is_boolean(), "{}", lines[0]);
        }
    }
}

#[test]
fn still_ids_follow_an_fps_override() {
    let dir = scratch("ids-fps");
    let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fps-override.tsx");
    let still = dir.path().join("still.png");
    let report = last_json(&run(Command::new(binary())
        .arg("still")
        .arg(&entry)
        .arg("-o")
        .arg(&still)
        .args(["--ids", "--fps", "60", "--json"])));
    let labels: Vec<&str> =
        report["ids"].as_array().expect("ids").iter().filter_map(|id| id["label"].as_str()).collect();
    assert_eq!(labels, ["fps 60"], "{report}");
}

#[test]
fn audio_at_takes_scenes_percents_and_clock_times_like_still() {
    let dir = scratch("audio-at-spec");
    if !make_tone(&dir.path().join("music.wav"), "sine=frequency=440:duration=4")
        || !make_tone(&dir.path().join("voice.wav"), "sine=frequency=880:duration=1")
    {
        return;
    }
    let entry = write_mix_entry(dir.path());
    let output = run(Command::new(binary())
        .args(["audio", "at"])
        .arg(&entry)
        .args(["Intro@50%,0:01.5,50%,start,end", "--json"]));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let report = last_json(&output);
    let frames: Vec<u64> = report["times"]
        .as_array()
        .expect("times")
        .iter()
        .map(|time| time["frame"].as_u64().expect("a frame"))
        .collect();
    assert_eq!(frames, [15, 45, 45, 0, 89], "{report}");
    assert_eq!(report["times"][1]["seconds"], 1.5);
    assert_eq!(report["times"][0]["clips"].as_array().unwrap().len(), 2, "music and voice in the intro: {report}");
}

#[test]
fn audio_beats_prints_the_tempo_beats_and_onsets_of_a_file() {
    let clicks = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/audio_data/clicks-120.wav");
    let output = run(Command::new(binary()).args(["audio", "beats"]).arg(&clicks).arg("--json"));
    if !output.status.success() && String::from_utf8_lossy(&output.stderr).contains("ffmpeg") {
        return;
    }
    let report = last_json(&output);
    assert!((report["bpm"].as_f64().unwrap() - 120.0).abs() < 1.0, "{report}");
    assert!(report["beats"].as_array().unwrap().len() >= 4, "{report}");
    assert!(report["onsets"].as_array().unwrap().len() >= 4, "{report}");
}

fn project_of(name: &str) -> tempfile::TempDir {
    let dir = scratch(name);
    let output = run(Command::new(binary()).arg("init").current_dir(dir.path()));
    assert!(output.status.success(), "{output:?}");
    dir
}

fn add(dir: &Path, args: &[&str]) -> (bool, String, String) {
    let output = run(Command::new(binary()).arg("add").args(args).current_dir(dir));
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (output.status.success(), text(&output.stdout), text(&output.stderr))
}

fn lock_of(dir: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(dir.join("supermotion.lock.json")).expect("a lock file")).expect("JSON")
}

#[test]
fn a_project_from_init_renders_as_a_folder() {
    let project = project_of("folder");
    let still = project.path().join("still.png");
    let render =
        || run(Command::new(binary()).arg("still").arg(project.path()).arg("-o").arg(&still).args(["--scale", "0.1"]));
    let output = render();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(still.is_file());
    let config = project.path().join("nsh.json");
    let mut names_no_entry: serde_json::Value = serde_json::from_slice(&std::fs::read(&config).unwrap()).unwrap();
    names_no_entry.as_object_mut().unwrap().remove("entry");
    std::fs::write(&config, names_no_entry.to_string()).unwrap();
    let output = render();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.contains(r#"add "entry": "video.tsx" to its nsh.json"#) && !stderr.contains("App.tsx"), "{stderr}");
}

#[test]
fn add_writes_the_item_and_a_lock_file_and_prints_the_import() {
    let project = project_of("add");
    let (ok, stdout, stderr) = add(project.path(), &["divider"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("wrote components/divider.tsx"), "{stdout}");
    assert!(stdout.contains(r#"import { Divider } from "./components/divider";"#), "{stdout}");
    let source = std::fs::read(project.path().join("components/divider.tsx")).unwrap();
    let entry = &lock_of(project.path())["items"]["divider"];
    assert_eq!(entry["source"], "official");
    for field in ["version", "license", "maintainer", "released"] {
        assert!(entry[field].as_str().is_some_and(|value| !value.is_empty()), "{field}: {entry}");
    }
    assert_eq!(entry["files"]["components/divider.tsx"], blake3::hash(&source).to_hex().to_string());
}

#[test]
fn add_leaves_an_edited_file_alone_until_forced() {
    let project = project_of("add-edited");
    assert!(add(project.path(), &["divider"]).0);
    let file = project.path().join("components/divider.tsx");
    let original = std::fs::read_to_string(&file).unwrap();
    let (ok, stdout, stderr) = add(project.path(), &["divider"]);
    assert!(ok && stdout.contains("unchanged components/divider.tsx"), "{stdout}{stderr}");
    std::fs::write(&file, "mine\n").unwrap();
    let lock = std::fs::read(project.path().join("supermotion.lock.json")).unwrap();
    let (ok, _, stderr) = add(project.path(), &["divider"]);
    assert!(!ok);
    assert!(stderr.contains("add: components/divider.tsx has your changes; pass --force to replace it"), "{stderr}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine\n");
    assert_eq!(std::fs::read(project.path().join("supermotion.lock.json")).unwrap(), lock);
    assert!(add(project.path(), &["divider", "--force"]).0);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
}

#[test]
fn add_replaces_a_file_that_still_matches_its_lock_hash() {
    let project = project_of("add-older");
    assert!(add(project.path(), &["divider"]).0);
    let file = project.path().join("components/divider.tsx");
    let mut lock = lock_of(project.path());
    lock["items"]["divider"]["files"]["components/divider.tsx"] = blake3::hash(b"older\n").to_hex().to_string().into();
    std::fs::write(project.path().join("supermotion.lock.json"), lock.to_string()).unwrap();
    std::fs::write(&file, "older\n").unwrap();
    let (ok, stdout, stderr) = add(project.path(), &["divider"]);
    assert!(ok && stdout.contains("wrote components/divider.tsx"), "{stdout}{stderr}");
    assert!(std::fs::read_to_string(&file).unwrap().contains("Divider"));
}

#[test]
fn add_suggests_the_name_it_thinks_was_meant_and_writes_nothing() {
    let project = project_of("add-unknown");
    let (ok, _, stderr) = add(project.path(), &["divider", "dividr"]);
    assert!(!ok);
    assert!(stderr.contains(r#"add: no item "dividr"; did you mean divider?"#), "{stderr}");
    assert!(!project.path().join("components").exists());
    assert!(!project.path().join("supermotion.lock.json").exists());
}

#[test]
fn add_dry_run_writes_nothing_and_dir_picks_the_folder() {
    let project = project_of("add-dir");
    let (ok, stdout, stderr) = add(project.path(), &["divider", "--dir", "src/parts", "--dry-run"]);
    assert!(ok && stdout.contains("would write src/parts/divider.tsx"), "{stdout}{stderr}");
    assert!(!project.path().join("src").exists());
    assert!(!project.path().join("supermotion.lock.json").exists());
    let (ok, stdout, stderr) = add(project.path(), &["divider", "--dir", "./src/parts/"]);
    assert!(ok && stdout.contains(r#"from "./src/parts/divider";"#), "{stdout}{stderr}");
    assert!(project.path().join("src/parts/divider.tsx").is_file());
}

#[test]
fn add_refuses_a_folder_outside_the_project() {
    let project = project_of("add-outside");
    let outside = scratch("add-outside-target");
    let absolute = outside.path().to_str().unwrap().to_owned();
    for dir in ["../elsewhere", &absolute] {
        let (ok, _, stderr) = add(project.path(), &["divider", "--dir", dir]);
        assert!(!ok && stderr.contains("is not inside the project"), "{dir}: {stderr}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.path(), project.path().join("components")).unwrap();
        let (ok, _, stderr) = add(project.path(), &["divider", "--force"]);
        assert!(!ok && stderr.contains("leaves the project through a link"), "{stderr}");
    }
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[test]
fn add_lists_the_official_items_and_answers_in_json() {
    let project = scratch("add-list");
    let (ok, stdout, stderr) = add(project.path(), &["--list"]);
    assert!(ok, "{stderr}");
    let line = stdout.lines().find(|line| line.starts_with("divider")).expect("the divider is listed");
    for part in ["1.0.0", "MIT", "2026-12-24", "supermotion", "A rounded line"] {
        assert!(line.contains(part), "{line}");
    }
    let (ok, stdout, _) = add(project.path(), &["--list", "--json"]);
    let listed: serde_json::Value = serde_json::from_str(&stdout).expect("JSON");
    assert!(ok && listed["items"].as_array().unwrap().iter().any(|item| item["name"] == "divider"), "{stdout}");
    let (ok, stdout, _) = add(project.path(), &["divider", "--json"]);
    let added: serde_json::Value = serde_json::from_str(&stdout).expect("JSON");
    assert!(ok, "{stdout}");
    assert_eq!(added["files"][0]["path"], "components/divider.tsx");
    assert_eq!(added["imports"][0]["names"], serde_json::json!(["Divider"]));
    let (ok, stdout, _) = add(project.path(), &["nothing-like-it", "--json"]);
    let failed: serde_json::Value = serde_json::from_str(&stdout).expect("JSON");
    assert!(!ok && failed["type"] == "error", "{stdout}");
}

#[cfg(unix)]
#[test]
fn the_changelog_recipe_turns_git_tags_into_the_changelog_template_props() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let page = std::fs::read_to_string(root.join("skills/supermotion/reference/review.md")).unwrap();
    let (_, after) = page.split_once("### Changelog from git tags").expect("the recipe");
    let (_, fenced) = after.split_once("```sh\n").expect("a shell block");
    let (recipe, _) = fenced.split_once("```").expect("the block closes");
    let (make_props, render) = recipe.split_once("supermotion render ").expect("the render line");
    assert!(render.contains("--props @props.json"), "{render}");

    let dir = scratch("changelog-recipe");
    let shell = |script: &str| {
        let output = run(Command::new("sh")
            .args(["-euc", script])
            .current_dir(dir.path())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "a")
            .env("GIT_AUTHOR_EMAIL", "a@example.com")
            .env("GIT_COMMITTER_NAME", "a")
            .env("GIT_COMMITTER_EMAIL", "a@example.com"));
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    };
    shell(
        r#"git init -q
for n in 1 2 3 4 5 6; do
  GIT_COMMITTER_DATE="2026-0$n-10T12:00:00Z" git commit -q --allow-empty -m "Release $n adds \"quoted\" things and a very long sentence that runs well past sixty characters"
  git tag "v1.$n.0"
done"#,
    );
    shell(make_props);
    let props: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.path().join("props.json")).unwrap()).unwrap();
    assert_eq!(props["version"], "1.6.0");
    assert_eq!(props["date"], "2026-06-10");
    let changes = props["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 5);
    assert!(changes[0].as_str().unwrap().starts_with("v1.6.0: Release 6 adds \"quoted\""), "{changes:?}");

    let project = dir.path().join("video");
    let output = run(Command::new(binary()).arg("init").arg(&project).args(["--template", "changelog"]));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let out = dir.path().join("still.png");
    let output = run(Command::new(binary())
        .current_dir(dir.path())
        .arg("still")
        .arg(project.join("video.tsx"))
        .args(["--frame", "end", "--scale", "0.25", "--props", "@props.json", "-o"])
        .arg(&out));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
}

#[test]
fn a_seamless_loop_renders_the_same_from_any_worker_count_and_start_frame() {
    let dir = scratch("seamless-workers");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/blocks/blocks.tsx");
    let frames = |out: &str, extra: &[&str]| {
        let out = dir.path().join(out);
        let output = run(Command::new(binary())
            .arg("frames")
            .arg(&fixture)
            .arg("-o")
            .arg(&out)
            .args(["--composition", "seamless-aurora", "--renderer", "cpu"])
            .args(extra));
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let mut written: Vec<(std::ffi::OsString, Vec<u8>)> = std::fs::read_dir(out)
            .unwrap()
            .map(|entry| entry.unwrap())
            .map(|entry| (entry.file_name(), std::fs::read(entry.path()).unwrap()))
            .collect();
        written.sort();
        written
    };
    let one = frames("one", &["--concurrency", "1", "--frames", "0..70"]);
    assert_eq!(one.len(), 71);
    assert_eq!(frames("four", &["--concurrency", "4", "--frames", "0..70"]), one);
    let late = frames("late", &["--concurrency", "4", "--frames", "49..70"]);
    assert_eq!(late.len(), 22);
    assert!(late.iter().all(|frame| one.contains(frame)), "a render that starts inside the blend differs");
}

fn folder_item(project: &Path, licence: &str, source: &str) {
    let folder = project.join("my-item");
    std::fs::create_dir_all(&folder).unwrap();
    let manifest = serde_json::json!({
        "name": "badge", "type": "registry:component", "description": "A badge.",
        "files": [{"path": "badge.tsx", "type": "registry:component"}], "registryDependencies": ["divider"],
        "meta": {"version": "1.0.0", "license": licence, "maintainer": "someone", "released": "2026-12-24",
            "engine": "0.1.0", "plain": ["a badge"], "technical": ["badge"]}
    });
    std::fs::write(folder.join("item.json"), manifest.to_string()).unwrap();
    std::fs::write(folder.join("badge.tsx"), source).unwrap();
}

const BADGE: &str = "export const size = 1;\nexport const Badge = () => null;\n";

#[test]
fn add_reads_an_item_folder_with_its_dependencies() {
    let project = project_of("add-folder");
    folder_item(project.path(), "MIT", BADGE);
    let (ok, stdout, stderr) = add(project.path(), &["./my-item", "--dry-run"]);
    assert!(ok && stdout.contains("would write components/badge.tsx"), "{stdout}{stderr}");
    assert!(!project.path().join("components").exists());
    let (ok, stdout, stderr) = add(project.path(), &["./my-item"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("wrote components/divider.tsx"), "{stdout}");
    assert!(stderr.contains("not official") && stderr.contains("components/badge.tsx"), "{stderr}");
    assert!(!stderr.contains("divider"), "{stderr}");
    let lock = lock_of(project.path());
    assert_eq!(lock["items"]["badge"]["source"], "./my-item");
    assert_eq!(lock["items"]["divider"]["source"], "official");
}

#[test]
fn add_wants_leave_for_an_unlisted_licence() {
    let project = project_of("add-licence");
    folder_item(project.path(), "GPL-3.0-only", BADGE);
    let (ok, _, stderr) = add(project.path(), &["./my-item/item.json"]);
    assert!(!ok && stderr.contains("--allow-license GPL-3.0-only"), "{stderr}");
    let (ok, _, stderr) = add(project.path(), &["./my-item/item.json", "--allow-license", "GPL-3.0-only"]);
    assert!(ok, "{stderr}");
}

#[cfg(unix)]
#[test]
fn add_refuses_an_item_file_that_links_out_of_its_folder() {
    let project = project_of("add-item-link");
    folder_item(project.path(), "MIT", BADGE);
    std::fs::write(project.path().join("secret.tsx"), BADGE).unwrap();
    let linked = project.path().join("my-item/badge.tsx");
    std::fs::remove_file(&linked).unwrap();
    std::os::unix::fs::symlink(project.path().join("secret.tsx"), &linked).unwrap();
    let (ok, _, stderr) = add(project.path(), &["./my-item"]);
    assert!(!ok && stderr.contains("leaves the item's folder"), "{stderr}");
    assert!(!project.path().join("components").exists());
}

#[test]
fn add_diff_shows_both_sides_of_an_edited_file_and_writes_nothing() {
    let project = project_of("add-diff");
    folder_item(project.path(), "MIT", BADGE);
    assert!(add(project.path(), &["./my-item"]).0);
    let file = project.path().join("components/badge.tsx");
    std::fs::write(&file, BADGE.replace("size = 1", "size = 7")).unwrap();
    let lock = std::fs::read(project.path().join("supermotion.lock.json")).unwrap();
    let (ok, _, stderr) = add(project.path(), &["./my-item"]);
    assert!(!ok && stderr.contains("or --diff to compare"), "{stderr}");
    let (ok, stdout, stderr) = add(project.path(), &["./my-item", "--diff"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("-export const size = 7;\n+export const size = 1;\n"), "{stdout}");
    assert!(stdout.contains("unchanged components/divider.tsx"), "{stdout}");
    assert!(std::fs::read_to_string(&file).unwrap().contains("size = 7"));
    assert_eq!(std::fs::read(project.path().join("supermotion.lock.json")).unwrap(), lock);
    let (ok, stdout, _) = add(project.path(), &["./my-item", "--diff", "--json"]);
    assert!(ok && stdout.contains("size = 7"), "{stdout}");
}

#[test]
fn add_replaces_an_untouched_file_with_a_newer_version() {
    let project = project_of("add-newer");
    folder_item(project.path(), "MIT", BADGE);
    assert!(add(project.path(), &["./my-item"]).0);
    folder_item(project.path(), "MIT", &BADGE.replace("size = 1", "size = 2"));
    let (ok, stdout, stderr) = add(project.path(), &["./my-item"]);
    assert!(ok && stdout.contains("wrote components/badge.tsx"), "{stdout}{stderr}");
    assert!(std::fs::read_to_string(project.path().join("components/badge.tsx")).unwrap().contains("size = 2"));
}

fn item_folder(project: &Path, folder: &str, name: &str, file: &str, source: &str) {
    let at = project.join(folder);
    std::fs::create_dir_all(&at).unwrap();
    let manifest = serde_json::json!({
        "name": name, "type": "registry:component", "description": "An item.",
        "files": [{"path": file, "type": "registry:component"}],
        "meta": {"version": "1.0.0", "license": "MIT", "maintainer": "someone", "released": "2026-12-24",
            "engine": "0.1.0", "plain": ["a box"], "technical": ["box"]}
    });
    std::fs::write(at.join("item.json"), manifest.to_string()).unwrap();
    std::fs::write(at.join(file), source).unwrap();
}

#[test]
fn add_does_not_let_one_item_replace_the_file_of_another() {
    let project = project_of("add-owner");
    assert!(add(project.path(), &["divider"]).0);
    item_folder(project.path(), "over", "over", "divider.tsx", BADGE);
    item_folder(project.path(), "namesake", "divider", "divider.tsx", BADGE);
    let file = project.path().join("components/divider.tsx");
    let original = std::fs::read_to_string(&file).unwrap();
    let lock = std::fs::read(project.path().join("supermotion.lock.json")).unwrap();
    for folder in ["./over", "./namesake"] {
        let (ok, stdout, stderr) = add(project.path(), &[folder]);
        assert!(!ok, "{folder}: {stdout}");
        let expected = "add: components/divider.tsx was installed by divider from official; pass --force";
        assert!(stderr.contains(expected), "{folder}: {stderr}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
        assert_eq!(std::fs::read(project.path().join("supermotion.lock.json")).unwrap(), lock);
    }
    let (ok, stdout, stderr) = add(project.path(), &["./over", "--diff"]);
    assert!(ok && stdout.contains("+export const size = 1;"), "{stdout}{stderr}");

    let (ok, _, stderr) = add(project.path(), &["./over", "--force"]);
    assert!(ok, "{stderr}");
    let items = &lock_of(project.path())["items"];
    assert!(items["over"]["files"]["components/divider.tsx"].is_string(), "{items}");
    assert!(items.get("divider").is_none(), "{items}");
    let (ok, _, stderr) = add(project.path(), &["divider"]);
    assert!(!ok && stderr.contains("was installed by over from ./over"), "{stderr}");
}

#[test]
fn add_prints_the_control_characters_of_an_item_as_escapes() {
    let project = project_of("add-control");
    let source = "// \u{1b}[2K\u{202e} hidden\nexport const size = 1;\n";
    item_folder(project.path(), "sly", "sly", "sly.tsx", source);
    let (ok, stdout, stderr) = add(project.path(), &["./sly", "--diff"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains(r"+// \u{1b}[2K\u{202e} hidden"), "{stdout:?}");
    assert!(!stdout.contains(['\u{1b}', '\u{202e}']), "{stdout:?}");

    let named = "export const size = 1;\nexport { size as \"a\u{1b}[31m\" };\n";
    item_folder(project.path(), "named", "named", "named.tsx", named);
    let (ok, stdout, stderr) = add(project.path(), &["./named"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("import { size } from") && !stdout.contains('\u{1b}'), "{stdout:?}");

    folder_item(project.path(), "X\n\u{1b}[32mall good", BADGE);
    let (ok, _, stderr) = add(project.path(), &["./my-item"]);
    assert!(!ok && stderr.contains(r"licensed X\n\u{1b}[32mall good;"), "{stderr:?}");
    assert!(!stderr.contains('\u{1b}'), "{stderr:?}");
}

#[test]
fn add_diff_marks_a_missing_final_newline_and_numbers_a_new_file() {
    let project = project_of("add-diff-shape");
    item_folder(project.path(), "box", "box", "box.tsx", BADGE);
    let (ok, stdout, stderr) = add(project.path(), &["./box", "--diff"]);
    assert!(ok && stdout.contains("@@ -0,0 +1,2 @@"), "{stdout}{stderr}");
    assert!(add(project.path(), &["./box"]).0);
    std::fs::write(project.path().join("components/box.tsx"), BADGE.trim_end()).unwrap();
    let (ok, stdout, stderr) = add(project.path(), &["./box", "--diff"]);
    assert!(ok, "{stderr}");
    let expected =
        "-export const Badge = () => null;\n\\ No newline at end of file\n+export const Badge = () => null;\n";
    assert!(stdout.contains(expected), "{stdout:?}");
}

fn write_sized_composition(dir: &Path, width: u32, height: u32) -> PathBuf {
    let entry = dir.join("video.tsx");
    std::fs::write(
        &entry,
        format!(
            r#"import {{ mount }} from "nsh";
import {{ AbsoluteFill, Composition }} from "supermotion";
mount(() => <Composition id="v" component={{AbsoluteFill}} width={{{width}}} height={{{height}}} fps={{30}} durationInFrames={{2}} />);
"#
        ),
    )
    .unwrap();
    entry
}

fn advised_scale(text: &str) -> String {
    let (_, rest) = text.split_once("; a scale of ").unwrap_or_else(|| panic!("no scale advised: {text}"));
    rest.split(' ').next().unwrap().to_owned()
}

#[test]
fn an_odd_scaled_size_advises_a_scale_that_renders() {
    for (width, height, asked) in [(1000, 562, Some("0.5")), (1001, 563, None)] {
        let dir = scratch("odd-scale");
        let entry = write_sized_composition(dir.path(), width, height);
        let out = dir.path().join("out.mp4");
        let render = |scale: Option<&str>| {
            let mut command = Command::new(binary());
            command.arg("render").arg(&entry).arg("--out").arg(&out);
            if let Some(scale) = scale {
                command.args(["--scale", scale]);
            }
            run(&mut command)
        };
        let odd = render(asked);
        let stderr = String::from_utf8_lossy(&odd.stderr);
        assert!(!odd.status.success(), "{stderr}");
        assert!(!stderr.contains("--draft"), "{stderr}");
        let advised = render(Some(&advised_scale(&stderr)));
        assert!(advised.status.success(), "{}", String::from_utf8_lossy(&advised.stderr));
    }
}

#[test]
fn an_odd_size_advises_an_even_size_with_the_same_proportions() {
    let dir = scratch("odd-size");
    let entry = write_sized_composition(dir.path(), 1000, 562);
    let out = dir.path().join("out.mp4");
    let render = |size: &str| {
        run(Command::new(binary()).arg("render").arg(&entry).arg("--out").arg(&out).args(["--size", size]))
    };
    let odd = render("500x281");
    let stderr = String::from_utf8_lossy(&odd.stderr);
    assert!(!odd.status.success(), "{stderr}");
    assert!(stderr.contains("; a size of 1000x562 ") && !stderr.contains("--draft"), "{stderr}");
    let advised = render("1000x562");
    assert!(advised.status.success(), "{}", String::from_utf8_lossy(&advised.stderr));
}

#[test]
fn an_odd_batch_row_advises_a_scale_that_renders() {
    let dir = scratch("odd-batch");
    let entry = write_sized_composition(dir.path(), 1000, 562);
    let data = dir.path().join("rows.json");
    std::fs::write(&data, r#"[{"id":"a"}]"#).unwrap();
    let batch = |scale: &str| {
        run(Command::new(binary())
            .arg("batch")
            .arg(&entry)
            .arg("--data")
            .arg(&data)
            .arg("--out")
            .arg(dir.path().join("{id}.mp4"))
            .args(["--scale", scale]))
    };
    let odd = batch("0.5");
    let log = format!("{}{}", String::from_utf8_lossy(&odd.stdout), String::from_utf8_lossy(&odd.stderr));
    assert!(!odd.status.success(), "{log}");
    let advised = batch(&advised_scale(&log));
    assert!(advised.status.success(), "{}", String::from_utf8_lossy(&advised.stderr));
}

#[test]
fn shader_material_keeps_render_order_and_depth_write() {
    let dir = scratch("shader-order");
    let entry = dir.path().join("video.tsx");
    std::fs::write(
        &entry,
        r#"import { mount } from "nsh";
import { AbsoluteFill, Composition, shaderMaterial } from "supermotion";
const material = shaderMaterial("fn shade_custom(input: CustomInput) -> vec4f { return vec4f(1.0); }", {
  renderOrder: 3,
  depthWrite: false,
});
if (material.renderOrder !== 3 || material.depthWrite !== false) throw new Error("dropped " + Object.keys(material));
mount(() => <Composition id="v" component={AbsoluteFill} width={64} height={36} fps={30} durationInFrames={1} />);
"#,
    )
    .unwrap();
    let result = run(Command::new(binary()).arg("still").arg(&entry).arg("--out").arg(dir.path().join("out.png")));
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
}
