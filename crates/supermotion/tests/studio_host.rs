use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{Receiver, channel},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

const PATIENCE: Duration = Duration::from_secs(60);

const MOVING: &str = r##"import { mount, View } from "nsh";
import { AbsoluteFill, Composition, useCurrentFrame } from "supermotion";

function Scene({ color = "#204060" }: { color?: string }) {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: color }}>
      <View style={{ position: "absolute", left: frame() * 4, top: 40, width: 60, height: 60, backgroundColor: "#ffcc00" }} />
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="main" component={Scene} width={320} height={180} fps={30} durationInFrames={60} defaultProps={{ color: "#204060" }} />
));
"##;

struct Host {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<Value>,
    answers: BTreeMap<u64, Value>,
    events: Vec<Value>,
    progress: Vec<Value>,
    next: u64,
}

impl Host {
    fn start(root: &Path) -> Self {
        Self::start_with(root, &[], &[])
    }

    fn start_with(root: &Path, args: &[&str], env: &[(&str, &str)]) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_supermotion"));
        command.arg("studio-host").arg("--entry").arg(root.join("video.tsx")).args(args);
        command.envs(env.iter().copied()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
        let mut child = command.spawn().expect("the host starts");
        let stdout = child.stdout.take().expect("a pipe");
        let (sender, lines) = channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let value = serde_json::from_str(&line).unwrap_or_else(|error| panic!("{line}: {error}"));
                if sender.send(value).is_err() {
                    return;
                }
            }
        });
        let stdin = child.stdin.take();
        Self { child, stdin, lines, answers: BTreeMap::new(), events: vec![], progress: vec![], next: 0 }
    }

    fn write(&mut self, line: &str) {
        writeln!(self.stdin.as_mut().expect("an open stdin"), "{line}").expect("the host reads");
    }

    fn send(&mut self, method: &str, params: Value) -> u64 {
        self.next += 1;
        let id = self.next;
        self.write(&json!({ "id": id, "method": method, "params": params }).to_string());
        id
    }

    fn read_one(&mut self, until: Instant) -> bool {
        let left = until.saturating_duration_since(Instant::now());
        let Ok(value) = self.lines.recv_timeout(left) else { return false };
        if value.get("event").is_some() {
            self.events.push(value);
        } else if value.get("progress").is_some() {
            self.progress.push(value);
        } else {
            let id = value["id"].as_u64().unwrap_or(0);
            assert!(self.answers.insert(id, value).is_none(), "request {id} was answered twice");
        }
        true
    }

    fn answer(&mut self, id: u64) -> Value {
        let until = Instant::now() + PATIENCE;
        loop {
            if let Some(answer) = self.answers.remove(&id) {
                return answer;
            }
            assert!(self.read_one(until), "no answer to request {id}");
        }
    }

    fn event(&mut self, name: &str) -> Value {
        let until = Instant::now() + PATIENCE;
        loop {
            if let Some(at) = self.events.iter().position(|event| event["event"] == name) {
                return self.events.remove(at);
            }
            assert!(self.read_one(until), "no {name} event");
        }
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        let id = self.send(method, params);
        let mut answer = self.answer(id);
        assert!(answer.get("error").is_none(), "{method}: {answer}");
        answer["result"].take()
    }

    fn refusal(&mut self, method: &str, params: Value) -> Value {
        let id = self.send(method, params);
        let mut answer = self.answer(id);
        assert!(answer.get("result").is_none(), "{method}: {answer}");
        answer["error"].take()
    }

    fn exits_within(&mut self, limit: Duration) -> bool {
        let until = Instant::now() + limit;
        while Instant::now() < until {
            if self.child.try_wait().expect("the host is ours").is_some() {
                return true;
            }
            thread::sleep(Duration::from_millis(5));
        }
        false
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

type Env = &'static [(&'static str, &'static str)];

const WITH_AND_WITHOUT_FFMPEG: &[Env] =
    if cfg!(target_os = "macos") { &[&[], &[("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")]] } else { &[&[]] };

fn project(source: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("a temp dir");
    let root = dir.path().canonicalize().expect("a real path").join("app");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("video.tsx"), source).unwrap();
    (dir, root)
}

fn ffmpeg(args: &[&str], output: &Path) {
    let status = Command::new("ffmpeg").args(["-v", "error", "-y"]).args(args).arg(output).status();
    assert!(status.expect("ffmpeg runs").success());
}

fn colour_clip(output: &Path) {
    let clip = |colour: &str| format!("color=c={colour}:size=160x90:rate=30:duration=4");
    ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            &clip("red"),
            "-f",
            "lavfi",
            "-i",
            &clip("lime"),
            "-f",
            "lavfi",
            "-i",
            &clip("blue"),
            "-f",
            "lavfi",
            "-i",
            "aevalsrc=if(between(t\\,6\\,7)\\,0.5*sin(2*PI*440*t)\\,0):s=48000:d=12",
            "-filter_complex",
            "[0][1][2]concat=n=3[v]",
            "-map",
            "[v]",
            "-map",
            "3:a",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ],
        output,
    );
}

struct Picture {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl Picture {
    fn read(path: &Path) -> Self {
        let output = Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(path)
            .args(["-f", "rawvideo", "-pix_fmt", "rgba", "-"])
            .output()
            .expect("ffmpeg runs");
        let shape = nsh_media::probe_shape(path, &nsh_media::DecoderKill::default()).expect("a picture");
        let video = shape.video.expect("a picture");
        let (width, height) = (video.width as usize, video.height as usize);
        assert_eq!(output.stdout.len(), width * height * 4);
        Self { width, height, pixels: output.stdout }
    }

    fn at(&self, x: usize, y: usize) -> [u8; 4] {
        let at = (y * self.width + x) * 4;
        self.pixels[at..at + 4].try_into().unwrap()
    }

    fn colour(&self, x: usize, y: usize) -> &'static str {
        match self.at(x, y) {
            [r, g, b, _] if r > 180 && g < 80 && b < 80 => "red",
            [r, g, b, _] if r < 80 && g > 180 && b < 80 => "lime",
            [r, g, b, _] if r < 80 && g < 80 && b > 180 => "blue",
            _ => "other",
        }
    }
}

fn still(root: &Path, frame: u32, scale: &str, args: &[&str]) -> Vec<u8> {
    let output = root.parent().unwrap().join("still.png");
    let status = Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .arg("still")
        .arg(root.join("video.tsx"))
        .args(["--frame", &frame.to_string(), "--scale", scale, "-o"])
        .arg(&output)
        .args(args)
        .stdout(Stdio::null())
        .status();
    assert!(status.expect("still runs").success());
    Picture::read(&output).pixels
}

fn studio_text(text: &str) -> Value {
    json!({ "layers": [{
        "id": "title", "kind": "text", "name": "Title", "visible": true, "locked": false, "from": 0, "duration": 60,
        "x": 20, "y": 100, "width": 280, "height": 50, "rotation": 0, "opacity": 1, "scale": 1, "text": text,
        "fontFamily": "Space Grotesk", "fontSize": 32, "fontWeight": 700, "letterSpacing": 0, "lineHeight": 1.1,
        "align": "left", "color": "#ffffff", "shadow": null, "keyframes": {},
    }] })
}

fn frame(number: u32, document: Value) -> Value {
    json!({ "composition": "main", "frame": number, "scale": 0.5, "document": document, "props": {} })
}

#[test]
fn a_bad_request_gets_a_typed_error_and_the_host_goes_on() {
    let (_dir, root) = project(MOVING);
    let mut host = Host::start(&root);
    let hello = host.ask("hello", json!({}));
    assert_eq!(hello["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(hello["ffmpeg"], nsh_media::ffmpeg_installed());
    assert_eq!(hello["root"], root.to_str().unwrap());
    host.write("{ not json");
    assert_eq!(host.answer(0)["error"]["code"], "ERR_HOST_BAD_REQUEST");
    host.write(r#"{"method":"hello"}"#);
    assert_eq!(host.answer(0)["error"]["code"], "ERR_HOST_BAD_REQUEST", "a request needs an id");
    assert_eq!(host.refusal("nope", json!({}))["code"], "ERR_HOST_UNKNOWN_METHOD");
    assert_eq!(host.refusal("probe", json!([]))["code"], "ERR_HOST_BAD_REQUEST");
    assert_eq!(host.refusal("thumbnail", json!({ "path": "a.png", "size": 1.5 }))["code"], "ERR_HOST_BAD_REQUEST");
    host.ask("hello", json!({}));
}

#[test]
fn no_method_reads_outside_the_project() {
    let (_dir, root) = project(MOVING);
    std::fs::write(root.parent().unwrap().join("secret.srt"), "1\n00:00:00,000 --> 00:00:01,000\nsecret\n").unwrap();
    let mut host = Host::start(&root);
    for path in ["../secret.srt", root.parent().unwrap().join("secret.srt").to_str().unwrap()] {
        let requests = [
            ("probe", json!({ "path": path })),
            ("thumbnail", json!({ "path": path, "size": 100 })),
            ("filmstrip", json!({ "path": path, "from": 0, "to": 1, "count": 1, "height": 40 })),
            ("waveform", json!({ "path": path, "from": 0, "to": 1, "buckets": 10 })),
            ("captions", json!({ "path": path, "fps": 30 })),
        ];
        for (method, params) in requests {
            assert_eq!(host.refusal(method, params)["code"], "ERR_HOST_OUTSIDE_PROJECT", "{method} {path}");
        }
    }
}

#[cfg(unix)]
#[test]
fn a_link_that_leaves_the_project_is_not_followed() {
    let (_dir, root) = project(MOVING);
    let outside = root.parent().unwrap().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("secret.srt"), "1\n00:00:00,000 --> 00:00:01,000\nsecret\n").unwrap();
    std::os::unix::fs::symlink(outside.join("secret.srt"), root.join("linked.srt")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("assets")).unwrap();
    let mut host = Host::start(&root);
    for path in ["linked.srt", "assets/secret.srt"] {
        assert_eq!(host.refusal("captions", json!({ "path": path, "fps": 30 }))["code"], "ERR_HOST_OUTSIDE_PROJECT");
    }
    let source = outside.join("secret.srt");
    let import = host.refusal("importFile", json!({ "name": "copy.srt", "source": source }));
    assert_eq!(import["code"], "ERR_HOST_OUTSIDE_PROJECT");
    assert!(!outside.join("copy.srt").exists());
}

#[test]
fn media_is_listed_probed_and_shown() {
    for env in WITH_AND_WITHOUT_FFMPEG {
        let (_dir, root) = project(MOVING);
        std::fs::create_dir_all(root.join("assets")).unwrap();
        std::fs::create_dir_all(root.join("node_modules/x")).unwrap();
        colour_clip(&root.join("assets/clip.mp4"));
        ffmpeg(
            &["-f", "lavfi", "-i", "color=c=red@0.5:size=400x200,format=rgba", "-frames:v", "1"],
            &root.join("logo.png"),
        );
        std::fs::copy(root.join("logo.png"), root.join("node_modules/x/hidden.png")).unwrap();
        std::fs::write(root.join("words.srt"), "1\n00:00:01,000 --> 00:00:02,000\nHi\n").unwrap();
        let mut host = Host::start_with(&root, &[], env);

        let files = host.ask("listMedia", json!({}))["files"].take();
        let listed: Vec<(&str, &str)> = files
            .as_array()
            .unwrap()
            .iter()
            .map(|file| (file["path"].as_str().unwrap(), file["kind"].as_str().unwrap()))
            .collect();
        assert_eq!(listed, [("assets/clip.mp4", "video"), ("logo.png", "image"), ("words.srt", "captions")]);
        assert!(
            files[0]["bytes"].as_u64().unwrap() > 1000 && files[0]["modified"].as_u64().unwrap() > 1_600_000_000_000
        );

        let clip = host.ask("probe", json!({ "path": "assets/clip.mp4" }));
        assert_eq!((&clip["width"], &clip["height"], &clip["fps"]), (&json!(160), &json!(90), &json!(30.0)));
        assert_eq!((&clip["hasAudio"], &clip["hasAlpha"]), (&json!(true), &json!(false)));
        assert!((clip["seconds"].as_f64().unwrap() - 12.0).abs() < 0.1, "{clip}");
        let logo = host.ask("probe", json!({ "path": "logo.png" }));
        assert_eq!(logo, json!({ "kind": "image", "width": 400, "height": 200, "hasAlpha": true }));

        let thumbnail = host.ask("thumbnail", json!({ "path": "logo.png", "size": 100 }));
        let picture = Picture::read(&root.join(thumbnail["image"].as_str().unwrap()));
        assert_eq!((picture.width, picture.height), (100, 50));
        let [r, g, _, a] = picture.at(50, 25);
        assert!(r > 200 && g < 60 && (120..136).contains(&a), "{:?}", picture.at(50, 25));
        let poster = host.ask("thumbnail", json!({ "path": "assets/clip.mp4", "size": 80 }));
        let picture = Picture::read(&root.join(poster["image"].as_str().unwrap()));
        assert_eq!((picture.width, picture.height, picture.colour(40, 20)), (80, 45, "red"));

        let captions = host.ask("captions", json!({ "path": "words.srt", "fps": 30 }));
        assert_eq!(captions["cues"], json!([{ "from": 30, "to": 60, "text": "Hi" }]));
    }
}

#[test]
fn a_filmstrip_shows_each_moment_and_wraps_into_rows() {
    for env in WITH_AND_WITHOUT_FFMPEG {
        let (_dir, root) = project(MOVING);
        colour_clip(&root.join("clip.mp4"));
        let mut host = Host::start_with(&root, &[], env);
        assert_eq!(host.ask("hello", json!({}))["ffmpeg"], json!(env.is_empty()));
        let colours = |sheet: &Value, count: usize| -> Vec<&'static str> {
            let picture = Picture::read(&root.join(sheet["image"].as_str().unwrap()));
            let side = |name: &str| sheet[name].as_u64().unwrap() as usize;
            let (columns, width, height) = (side("columns"), side("width"), side("height"));
            assert_eq!(picture.width, columns * width);
            assert_eq!(picture.height, count.div_ceil(columns) * height);
            (0..count)
                .map(|tile| picture.colour(tile % columns * width + width / 2, tile / columns * height + height / 2))
                .collect()
        };
        let strip = |from: f64, to: f64, count: u32| json!({ "path": "clip.mp4", "from": from, "to": to, "count": count, "height": 45 });

        let sought = host.ask("filmstrip", strip(0.0, 12.0, 6));
        assert_eq!((&sought["width"], &sought["height"], &sought["columns"]), (&json!(80), &json!(45), &json!(6)));
        assert_eq!(colours(&sought, 6), ["red", "red", "lime", "lime", "blue", "blue"]);
        assert!(!host.progress.is_empty(), "a strip of several seeks reports how far it is");

        let near = host.ask("filmstrip", strip(3.6, 4.4, 8));
        assert_eq!(colours(&near, 8), ["red", "red", "red", "red", "lime", "lime", "lime", "lime"]);

        let long = host.ask("filmstrip", strip(0.0, 12.0, 120));
        assert_eq!(long["columns"], 102);
        let long = colours(&long, 120);
        assert_eq!((long[0], long[39], long[40], long[119]), ("red", "red", "lime", "blue"));

        let past = host.ask("filmstrip", strip(11.0, 15.0, 4));
        assert_eq!(colours(&past, 4), ["blue"; 4], "a tile past the end holds the last picture");
        assert_eq!(host.ask("filmstrip", strip(0.0, 12.0, 6)), sought);
    }
}

#[test]
fn a_waveform_is_loud_where_the_sound_is() {
    for env in WITH_AND_WITHOUT_FFMPEG {
        let (_dir, root) = project(MOVING);
        colour_clip(&root.join("clip.mp4"));
        ffmpeg(&["-i", root.join("clip.mp4").to_str().unwrap(), "-vn", "-c:a", "pcm_s24le"], &root.join("sound.wav"));
        ffmpeg(&["-i", root.join("clip.mp4").to_str().unwrap(), "-an", "-c:v", "copy"], &root.join("mute.mp4"));
        let mut host = Host::start_with(&root, &[], env);
        for path in ["clip.mp4", "sound.wav"] {
            let ask =
                |from: f64, to: f64, buckets: u32| json!({ "path": path, "from": from, "to": to, "buckets": buckets });
            let peaks: Vec<f64> =
                serde_json::from_value(host.ask("waveform", ask(0.0, 12.0, 12))["peaks"].take()).unwrap();
            for (second, peak) in peaks.iter().enumerate() {
                let expected = if second == 6 { 0.4..0.65 } else { 0.0..0.12 };
                assert!(expected.contains(peak), "{path}: second {second} is {peak}");
            }
            let zoomed: Vec<f64> =
                serde_json::from_value(host.ask("waveform", ask(5.5, 6.5, 10))["peaks"].take()).unwrap();
            assert!(
                zoomed[..4].iter().all(|peak| *peak < 0.1) && zoomed[6..].iter().all(|peak| *peak > 0.4),
                "{zoomed:?}"
            );
        }
        let mute = host.refusal("waveform", json!({ "path": "mute.mp4", "from": 0, "to": 1, "buckets": 4 }));
        assert_eq!(mute["code"], "ERR_HOST_NO_SOUND");
    }
}

#[test]
fn without_ffmpeg_images_wave_files_and_frames_still_work() {
    let (_dir, root) = project(MOVING);
    colour_clip(&root.join("clip.mp4"));
    ffmpeg(&["-f", "lavfi", "-i", "sine=duration=12"], &root.join("sound.wav"));
    ffmpeg(&["-f", "lavfi", "-i", "color=c=red:size=64x64", "-frames:v", "1"], &root.join("a.jpg"));
    let missing = root.join("no-such-tool");
    let missing = missing.to_str().unwrap();
    let mut host = Host::start_with(&root, &[], &[("FFMPEG", missing), ("FFPROBE", missing)]);
    assert_eq!(host.ask("hello", json!({}))["ffmpeg"], false);
    host.ask("thumbnail", json!({ "path": "a.jpg", "size": 32 }));
    host.ask("frame", frame(3, Value::Null));
    assert_eq!(host.ask("probe", json!({ "path": "sound.wav" }))["seconds"], 12.0);
    host.ask("waveform", json!({ "path": "sound.wav", "from": 0, "to": 12, "buckets": 12 }));
    for (method, params) in
        [("probe", json!({ "path": "clip.mp4" })), ("thumbnail", json!({ "path": "clip.mp4", "size": 32 }))]
    {
        let error = host.refusal(method, params);
        assert_eq!(error["code"], "ERR_HOST_NO_FFMPEG", "{method}");
        assert!(error["message"].as_str().unwrap().contains("ff"), "{error}");
    }
}

#[test]
fn sound_is_probed_and_drawn_without_ffmpeg() {
    let (_dir, root) = project(MOVING);
    colour_clip(&root.join("clip.mp4"));
    let clip = root.join("clip.mp4");
    // why: Homebrew's ffmpeg has no libvorbis; ffmpeg's own Vorbis encoder is experimental and takes only stereo.
    let vorbis: &[&str] = &["vorbis", "-strict", "experimental", "-af", "pan=stereo|c0=c0|c1=c0"];
    for (name, codec) in [("a.mp3", &["libmp3lame"][..]), ("a.m4a", &["aac"]), ("a.flac", &["flac"]), ("a.ogg", vorbis)]
    {
        ffmpeg(&[&["-i", clip.to_str().unwrap(), "-vn", "-c:a"], codec].concat(), &root.join(name));
    }
    let missing = root.join("no-such-tool");
    let missing = missing.to_str().unwrap();
    let mut host = Host::start_with(&root, &[], &[("FFMPEG", missing), ("FFPROBE", missing)]);
    for path in ["a.mp3", "a.m4a", "a.flac", "a.ogg"] {
        let shape = host.ask("probe", json!({ "path": path }));
        assert_eq!((&shape["kind"], &shape["hasAudio"]), (&json!("audio"), &json!(true)), "{path}");
        assert!((shape["seconds"].as_f64().unwrap() - 12.0).abs() < 0.1, "{path}: {shape}");
    }
    for path in ["a.mp3", "a.m4a", "a.flac", "a.ogg", "clip.mp4"] {
        let answer = host.ask("waveform", json!({ "path": path, "from": 0, "to": 12, "buckets": 12 }));
        let peaks: Vec<f64> = serde_json::from_value(answer["peaks"].clone()).unwrap();
        for (second, peak) in peaks.iter().enumerate() {
            let expected = if second == 6 { 0.4..0.65 } else { 0.0..0.12 };
            assert!(expected.contains(peak), "{path}: second {second} is {peak}");
        }
    }
}

#[test]
fn an_hdr_clip_looks_the_same_in_a_thumbnail_a_filmstrip_and_the_render() {
    let scene = r##"import { mount } from "nsh";
import { Composition, Video } from "supermotion";

const Scene = () => <Video muted src="./hdr.mp4" style={{ width: 320, height: 180 }} />;

mount(() => <Composition id="main" component={Scene} width={320} height={180} fps={30} durationInFrames={30} />);
"##;
    for env in WITH_AND_WITHOUT_FFMPEG {
        let (_dir, root) = project(scene);
        ffmpeg(
            &["-f", "lavfi", "-i", "color=c=0x9a7060:size=640x360:rate=30:duration=2", "-c:v", "libx265"]
                .into_iter()
                .chain(["-x265-params", "log-level=none", "-pix_fmt", "yuv420p10le", "-tag:v", "hvc1"])
                .chain(["-vf", "scale=out_color_matrix=bt2020:out_range=tv,setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc"])
                .collect::<Vec<_>>(),
            &root.join("hdr.mp4"),
        );
        let rendered: [u8; 4] = still(&root, 10, "1", &[])[(90 * 320 + 160) * 4..][..4].try_into().unwrap();
        let mut host = Host::start_with(&root, &[], env);
        let poster = host.ask("thumbnail", json!({ "path": "hdr.mp4", "size": 160 }));
        let strip = |to: f64| json!({ "path": "hdr.mp4", "from": 0, "to": to, "count": 2, "height": 90 });
        for image in [poster, host.ask("filmstrip", strip(0.4)), host.ask("filmstrip", strip(2.0))] {
            let shown = Picture::read(&root.join(image["image"].as_str().unwrap())).at(80, 45);
            assert!(
                shown.iter().zip(rendered).all(|(a, b)| a.abs_diff(b) <= 3),
                "{env:?}: {shown:?}, not {rendered:?}"
            );
        }
    }
}

#[test]
fn an_import_never_replaces_a_file() {
    let (_dir, root) = project(MOVING);
    let source = root.parent().unwrap().join("Photo 1.PNG");
    ffmpeg(&["-f", "lavfi", "-i", "color=c=red:size=8x8", "-frames:v", "1", "-f", "image2", "-c:v", "png"], &source);
    let mut host = Host::start(&root);
    let import = |name: &str| json!({ "name": name, "source": source.to_str().unwrap() });
    assert_eq!(host.ask("importFile", import("Photo 1.PNG"))["path"], "assets/Photo 1.png");
    assert_eq!(host.ask("importFile", import("../../Photo 1.PNG"))["path"], "assets/Photo 1-2.png");
    assert_eq!(std::fs::read(root.join("assets/Photo 1-2.png")).unwrap(), std::fs::read(&source).unwrap());
    let inside = root.join("assets/Photo 1.png");
    let again = host.ask("importFile", json!({ "name": "x.png", "source": inside.to_str().unwrap() }));
    assert_eq!(again["path"], "assets/Photo 1.png", "a file of the project is used where it is");
    let hosts = root.parent().unwrap().join("hosts");
    std::fs::write(&hosts, "127.0.0.1 localhost").unwrap();
    let entry = host.refusal("importFile", json!({ "name": "x", "source": hosts.to_str().unwrap() }));
    assert_eq!(entry["code"], "ERR_HOST_UNSUPPORTED");
    let names: Vec<_> = std::fs::read_dir(root.join("assets")).unwrap().map(|file| file.unwrap().file_name()).collect();
    assert_eq!(names.len(), 2, "no temporary file is left: {names:?}");
}

#[test]
fn an_import_in_parts_joins_them_in_order_and_removes_them() {
    let (_dir, root) = project(MOVING);
    let mut host = Host::start(&root);
    host.ask("listMedia", json!({}));
    let requests = root.join(".supermotion/studio/requests");
    let part = |name: &str, bytes: &[u8]| {
        std::fs::write(requests.join(name), bytes).unwrap();
        format!(".supermotion/studio/requests/{name}")
    };
    let parts = [part("a.part", b"RIFF"), part("b.part", b"wave")];
    let placed = host.ask("importParts", json!({ "name": "../Take 1.WAV", "parts": parts }));
    assert_eq!(placed["path"], "assets/Take 1.wav");
    assert_eq!(std::fs::read(root.join("assets/Take 1.wav")).unwrap(), b"RIFFwave");
    assert_eq!(std::fs::read_dir(&requests).unwrap().count(), 0, "the parts are removed");
    std::fs::write(root.join("notes.txt"), "no").unwrap();
    let outside = host.refusal("importParts", json!({ "name": "x.wav", "parts": ["notes.txt"] }));
    assert_eq!(outside["code"], "ERR_HOST_BAD_REQUEST");
    let program = host.refusal("importParts", json!({ "name": "x.sh", "parts": [part("c.part", b"#!")] }));
    assert_eq!(program["code"], "ERR_HOST_UNSUPPORTED");
    assert_eq!(std::fs::read_dir(&requests).unwrap().count(), 0, "a refused import removes its parts");
}

#[test]
fn a_frame_has_the_pixels_of_a_still_with_the_unsaved_document() {
    let (_dir, root) = project(MOVING);
    let mut host = Host::start(&root);
    let pixels = |host: &mut Host, params: Value| {
        let shown = host.ask("frame", params);
        assert_eq!((&shown["width"], &shown["height"]), (&json!(160), &json!(90)));
        Picture::read(&root.join(shown["image"].as_str().unwrap())).pixels
    };
    let plain = pixels(&mut host, frame(30, Value::Null));
    assert!(plain == still(&root, 30, "0.5", &[]), "the plain frame");
    let edited = pixels(&mut host, frame(30, studio_text("Unsaved")));
    assert!(edited != plain, "the layer shows");
    let backward = pixels(&mut host, frame(12, studio_text("Unsaved")));
    let mut document = studio_text("Unsaved");
    let mut recoloured = frame(30, document.clone());
    recoloured["props"] = json!({ "color": "#903010" });
    let recoloured = pixels(&mut host, recoloured);

    let sidecar = root.join("video.studio.json");
    std::fs::write(&sidecar, json!({ "format": 1, "compositions": { "main": document.take() } }).to_string()).unwrap();
    let studio = ["--studio", sidecar.to_str().unwrap()];
    assert!(edited == still(&root, 30, "0.5", &studio), "the edited frame");
    assert!(backward != edited, "the scene moves");
    assert!(backward == still(&root, 12, "0.5", &studio), "the frame before it");
    let colour = ["--props", r##"{"color":"#903010"}"##];
    assert!(recoloured == still(&root, 30, "0.5", &[studio, colour].concat()), "the frame with other props");

    let late = host.refusal("frame", frame(60, Value::Null));
    assert_eq!(late["code"], "ERR_HOST_FRAME_RANGE");
    let bad = host.refusal("frame", frame(0, json!({ "layers": [{ "id": "x" }] })));
    assert_eq!(bad["code"], "ERR_HOST_BAD_DOCUMENT");
}

#[test]
fn a_frame_shows_the_video_layers_of_the_unsaved_document_forwards_and_backwards() {
    let (_dir, root) = project(MOVING);
    std::fs::create_dir_all(root.join("media")).unwrap();
    ffmpeg(
        &["-f", "lavfi", "-i", "testsrc=size=160x90:rate=30:duration=1", "-pix_fmt", "yuv420p"],
        &root.join("media/clip.mp4"),
    );
    let document = |x: u32| {
        json!({ "layers": [
            { "id": "clip", "kind": "video", "src": "media/clip.mp4", "x": x, "y": 10, "width": 160, "height": 90, "trim": 0.5, "loop": true, "duration": 60, "parent": "box" },
            { "id": "box", "kind": "group", "x": 20, "y": 20, "duration": 60 },
        ] })
    };
    let (first, moved) = (document(5), document(40));
    let mut host = Host::start(&root);
    let mut shown = |number: u32, document: &Value| {
        let answer = host.ask("frame", frame(number, document.clone()));
        Picture::read(&root.join(answer["image"].as_str().unwrap())).pixels
    };
    let sidecar = root.join("video.studio.json");
    for (number, document) in [(20, &first), (50, &first), (3, &first), (50, &moved)] {
        let sidecar_text = json!({ "format": 2, "compositions": { "main": document } }).to_string();
        std::fs::write(&sidecar, sidecar_text).unwrap();
        let wanted = still(&root, number, "0.5", &["--studio", sidecar.to_str().unwrap()]);
        assert!(shown(number, document) == wanted, "frame {number}");
    }
    assert!(shown(20, &first) != shown(20, &Value::Null), "the clip shows");
}

#[test]
fn only_the_newest_waiting_frame_of_a_composition_is_rendered() {
    let (_dir, root) = project(MOVING);
    let mut host = Host::start(&root);
    let ids: Vec<u64> = (0..12).map(|number| host.send("frame", frame(number, Value::Null))).collect();
    let answers: Vec<Value> = ids.iter().map(|id| host.answer(*id)).collect();
    let last = answers.last().unwrap();
    assert!(last["result"]["image"].is_string(), "{last}");
    let superseded = answers.iter().filter(|answer| answer["error"]["code"] == "ERR_HOST_SUPERSEDED").count();
    let rendered = answers.iter().filter(|answer| answer.get("result").is_some()).count();
    assert_eq!(superseded + rendered, 12, "{answers:?}");
    assert!(superseded >= 8, "the build takes longer than sending twelve requests: {superseded}");
}

#[test]
fn a_broken_source_names_its_line_and_a_fix_is_picked_up() {
    let (_dir, root) = project(MOVING);
    let mut host = Host::start(&root);
    let before = host.ask("frame", frame(5, Value::Null));
    std::fs::write(
        root.join("video.tsx"),
        MOVING.replace("  const frame = useCurrentFrame();", "  const frame = = 3;"),
    )
    .unwrap();
    let event = host.event("sources");
    assert_eq!((&event["error"]["file"], &event["error"]["line"]), (&json!("video.tsx"), &json!(5)), "{event}");
    let error = host.refusal("frame", frame(5, Value::Null));
    assert_eq!(error["code"], "ERR_MOTION_BUNDLE");
    assert_eq!((&error["file"], &error["line"]), (&json!("video.tsx"), &json!(5)), "{error}");
    std::fs::write(root.join("video.tsx"), MOVING.replace("#ffcc00", "#00ccff")).unwrap();
    assert!(host.event("sources").get("error").is_none());
    let after = host.ask("frame", frame(5, Value::Null));
    assert_ne!(after["image"], before["image"]);
}

#[test]
fn the_hosts_own_files_are_not_a_source_change() {
    let (_dir, root) = project(MOVING);
    let mut host = Host::start(&root);
    host.ask("frame", frame(1, Value::Null));
    std::fs::write(root.join("video.studio.json"), "{}").unwrap();
    std::fs::write(root.join("out.partial-1.mp4"), "x").unwrap();
    thread::sleep(Duration::from_millis(900));
    host.ask("frame", frame(2, Value::Null));
    assert!(host.events.is_empty(), "{:?}", host.events);
}

#[test]
fn a_check_finds_problems_and_a_newer_one_takes_its_place() {
    let (_dir, root) = project(MOVING);
    let mut host = Host::start(&root);
    let mut faint = studio_text("Hard to read");
    faint["layers"][0]["color"] = json!("#4a6a8a");
    let check = |document: Value| json!({ "composition": "main", "document": document, "props": {} });
    let first = host.send("check", check(Value::Null));
    let second = host.send("check", check(faint));
    assert_eq!(host.answer(first)["error"]["code"], "ERR_HOST_SUPERSEDED");
    let findings = host.answer(second)["result"]["findings"].take();
    let finding = &findings.as_array().expect("findings")[0];
    assert_eq!((&finding["code"], &finding["node"]), (&json!("MOTION_W006"), &json!("Title")));
    for field in ["code", "severity", "message"] {
        assert!(finding[field].is_string(), "{finding}");
    }
    assert!(finding["frame"].is_u64() && finding["box"]["width"].as_u64() > Some(0), "{finding}");
}

#[test]
fn a_cancelled_request_is_answered_at_once() {
    let (_dir, root) = project(MOVING);
    colour_clip(&root.join("clip.mp4"));
    let mut host = Host::start(&root);
    let strip = json!({ "path": "clip.mp4", "from": 0, "to": 12, "count": 20, "height": 90 });
    let id = host.send("filmstrip", strip.clone());
    host.write(&json!({ "method": "cancel", "params": { "id": id } }).to_string());
    assert_eq!(host.answer(id)["error"]["code"], "ERR_HOST_CANCELLED");
    host.ask("filmstrip", strip);
}

#[test]
fn large_params_come_from_a_file_that_is_removed() {
    let (_dir, root) = project(MOVING);
    let mut host = Host::start(&root);
    host.ask("hello", json!({}));
    let requests = root.join(".supermotion/studio/requests");
    std::fs::write(requests.join("1.json"), frame(3, studio_text("From a file")).to_string()).unwrap();
    host.write(r#"{"id":900,"method":"frame","paramsFile":".supermotion/studio/requests/1.json"}"#);
    assert!(host.answer(900)["result"]["image"].is_string());
    assert!(!requests.join("1.json").exists());
    host.write(r#"{"id":901,"method":"frame","paramsFile":"video.tsx"}"#);
    assert_eq!(host.answer(901)["error"]["code"], "ERR_HOST_BAD_REQUEST");
    assert!(root.join("video.tsx").exists(), "a file elsewhere is neither read nor removed");
    assert_eq!(std::fs::read_to_string(root.join(".supermotion/.gitignore")).unwrap(), "*\n");
}

#[test]
fn the_cache_stays_under_its_limit_and_names_what_it_removed() {
    let (_dir, root) = project(MOVING);
    let mut host = Host::start_with(&root, &["--cache-bytes", "1"], &[]);
    let shown: Vec<Value> =
        [0, 20, 40, 55].iter().map(|number| host.ask("frame", frame(*number, Value::Null))["image"].take()).collect();
    let removed = host.event("evicted")["files"].take();
    assert_eq!(removed[0], shown[0]);
    assert!(!root.join(shown[0].as_str().unwrap()).exists());
    assert!(root.join(shown[3].as_str().unwrap()).exists());
}

#[test]
fn the_end_of_stdin_ends_the_host() {
    let (_dir, root) = project(MOVING);
    let mut host = Host::start(&root);
    host.ask("frame", frame(1, Value::Null));
    host.stdin = None;
    assert!(host.exits_within(Duration::from_secs(3)));
}

#[cfg(unix)]
mod processes {
    use super::*;

    fn is_running(id: &str) -> bool {
        Command::new("kill").args(["-0", id]).stderr(Stdio::null()).status().unwrap().success()
    }

    fn slow_tool(root: &Path) -> (PathBuf, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let (tool, note) = (root.join("slow-ffmpeg"), root.join("pid.txt"));
        std::fs::write(
            &tool,
            format!("#!/bin/sh\nif [ \"$1\" = \"-version\" ]; then echo \"ffmpeg version 9.1\"; exit 0; fi\necho $$ > '{}'\nexec sleep 600\n", note.display()),
        )
        .unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        (tool, note)
    }

    fn wait_for(what: &str, ready: impl Fn() -> bool) {
        let until = Instant::now() + PATIENCE;
        while !ready() {
            assert!(Instant::now() < until, "{what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_signal_ends_the_host_and_its_children_before_a_kill_would() {
        let (_dir, root) = project(MOVING);
        colour_clip(&root.join("clip.mp4"));
        let (tool, note) = slow_tool(&root);
        let mut host = Host::start_with(&root, &[], &[("FFMPEG", tool.to_str().unwrap())]);
        host.send("thumbnail", json!({ "path": "clip.mp4", "size": 100 }));
        wait_for("the tool starts", || std::fs::read_to_string(&note).is_ok_and(|id| id.ends_with('\n')));
        let tool_id = std::fs::read_to_string(&note).unwrap().trim().to_owned();
        assert!(is_running(&tool_id));
        Command::new("kill").args(["-TERM", &host.child.id().to_string()]).status().unwrap();
        assert!(host.exits_within(Duration::from_millis(1500)));
        wait_for("the tool ends with the host", || !is_running(&tool_id));
    }

    #[test]
    fn a_cancel_ends_the_tool_it_waited_for() {
        let (_dir, root) = project(MOVING);
        colour_clip(&root.join("clip.mp4"));
        let (tool, note) = slow_tool(&root);
        let mut host = Host::start_with(&root, &[], &[("FFMPEG", tool.to_str().unwrap())]);
        let id = host.send("thumbnail", json!({ "path": "clip.mp4", "size": 100 }));
        wait_for("the tool starts", || std::fs::read_to_string(&note).is_ok_and(|id| id.ends_with('\n')));
        let tool_id = std::fs::read_to_string(&note).unwrap().trim().to_owned();
        host.write(&json!({ "method": "cancel", "params": { "id": id } }).to_string());
        assert_eq!(host.answer(id)["error"]["code"], "ERR_HOST_CANCELLED");
        wait_for("the tool ends", || !is_running(&tool_id));
    }

    #[test]
    fn a_dead_parent_ends_the_host_while_its_stdin_stays_open() {
        let (_dir, root) = project(MOVING);
        let (fifo, out) = (root.join("requests"), root.join("answers"));
        assert!(Command::new("mkfifo").arg(&fifo).status().unwrap().success());
        let script = "\"$0\" studio-host --entry \"$1\" < \"$2\" > \"$3\" & echo $!; read -r line";
        let mut shell = Command::new("sh")
            .args(["-c", script, env!("CARGO_BIN_EXE_supermotion")])
            .args([root.join("video.tsx"), fifo.clone(), out.clone()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut requests = std::fs::OpenOptions::new().write(true).open(&fifo).unwrap();
        writeln!(requests, r#"{{"id":1,"method":"hello"}}"#).unwrap();
        wait_for("the host answers", || std::fs::read_to_string(&out).is_ok_and(|text| text.contains("version")));
        let mut id = String::new();
        BufReader::new(shell.stdout.take().unwrap()).read_line(&mut id).unwrap();
        assert!(is_running(id.trim()));
        drop(shell.stdin.take());
        shell.wait().unwrap();
        wait_for("the host notices", || !is_running(id.trim()));
    }

    #[test]
    fn a_cancelled_waveform_does_not_wedge_the_next_waveform_request() {
        let (_dir, root) = project(MOVING);
        ffmpeg(&["-f", "lavfi", "-i", "sine=frequency=440:duration=2", "-c:a", "ac3"], &root.join("sound.mkv"));
        let (tool, note) = slow_tool(&root);
        let mut host = Host::start_with(&root, &[], &[("FFMPEG", tool.to_str().unwrap())]);
        let first = host.send("waveform", json!({ "path": "sound.mkv", "from": 0.0, "to": 1.0, "buckets": 8 }));
        wait_for("the slow tool starts", || std::fs::read_to_string(&note).is_ok_and(|id| id.ends_with('\n')));
        host.write(&json!({ "method": "cancel", "params": { "id": first } }).to_string());
        assert_eq!(host.answer(first)["error"]["code"], "ERR_HOST_CANCELLED");
        let tool_id = std::fs::read_to_string(&note).unwrap().trim().to_owned();
        wait_for("the tool ends", || !is_running(&tool_id));

        let second = host.send("waveform", json!({ "path": "sound.mkv", "from": 0.0, "to": 1.0, "buckets": 8 }));
        wait_for("the second decode starts", || {
            std::fs::read_to_string(&note).is_ok_and(|id| id.trim() != tool_id && id.ends_with('\n'))
        });
        host.write(&json!({ "method": "cancel", "params": { "id": second } }).to_string());
        assert_eq!(host.answer(second)["error"]["code"], "ERR_HOST_CANCELLED");
    }
}

#[test]
fn malformed_requests_huge_lines_and_path_traversal_return_typed_errors_and_keep_the_host_alive() {
    let (_dir, root) = project(MOVING);
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(root.join(".git/secret.png"), "x").unwrap();
    let requests_dir = root.join(".supermotion/studio/requests");
    std::fs::create_dir_all(&requests_dir).unwrap();
    std::fs::write(requests_dir.join("part1.part"), b"hello").unwrap();
    let mut host = Host::start(&root);

    host.write(r#"{"id":41,"method":123}"#);
    assert_eq!(host.answer(41)["error"]["code"], "ERR_HOST_BAD_REQUEST");

    host.write(r#"{"id":42,"method":"hello","paramsFile":99}"#);
    assert_eq!(host.answer(42)["error"]["code"], "ERR_HOST_BAD_REQUEST");

    let huge = format!(r#"{{"id":43,"method":"hello","pad":"{}"}}"#, "x".repeat(4 * 1024 * 1024 + 64));
    host.write(&huge);
    assert_eq!(host.answer(0)["error"]["code"], "ERR_HOST_BAD_REQUEST");

    let git_import = host.refusal("importFile", json!({ "source": root.join(".git/secret.png") }));
    assert_eq!(git_import["code"], "ERR_HOST_OUTSIDE_PROJECT");

    let bad_parts = host.refusal(
        "importParts",
        json!({ "name": "clip.mp4", "parts": [".supermotion/studio/requests/part1.part", "../video.tsx"] }),
    );
    assert_eq!(bad_parts["code"], "ERR_HOST_OUTSIDE_PROJECT");
    assert!(!requests_dir.join("part1.part").exists(), "validated parts are cleaned up when a later part fails");

    assert!(host.ask("hello", json!({}))["version"].is_string());
}

#[test]
fn concurrent_out_of_order_requests_and_sustained_frames_stay_bounded() {
    let (_dir, root) = project(MOVING);
    let mut host = Host::start_with(&root, &["--cache-bytes", "65536"], &[]);
    let a = host.send("hello", json!({}));
    let b = host.send("listMedia", json!({}));
    let c = host.send("frame", frame(10, json!(null)));
    let d = host.send("hello", json!({}));
    assert!(host.answer(d)["result"]["version"].is_string());
    assert!(host.answer(b)["result"]["files"].is_array());
    assert!(host.answer(a)["result"]["version"].is_string());
    assert_eq!(host.answer(c)["result"]["width"], 160);

    for step in 0..120u32 {
        let f = step % 60;
        let result = host.ask("frame", frame(f, studio_text(&format!("v{step}"))));
        assert_eq!(result["width"], 160);
    }
    let frames_dir = root.join(".supermotion/studio/frames");
    let total_bytes: u64 = std::fs::read_dir(&frames_dir)
        .unwrap()
        .flatten()
        .filter_map(|entry| entry.metadata().ok().map(|meta| meta.len()))
        .sum();
    assert!(total_bytes <= 65536 + 16384, "disk frame cache grew to {total_bytes} bytes");
}
