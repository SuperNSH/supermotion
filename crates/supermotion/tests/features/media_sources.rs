use std::{
    path::{Path, PathBuf},
    process::Command,
};

use base64::Engine as _;
use nsh_media::{Hardware, ffmpeg_binary, ffmpeg_installed};
use supermotion::{FramesJob, RenderJob, render, render_frames};

fn scratch(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("supermotion-media-{name}-")).tempdir().expect("a temp dir")
}

fn ffmpeg(dir: &Path, args: &[&str]) {
    let output =
        Command::new(ffmpeg_binary()).current_dir(dir).args(["-v", "error", "-y"]).args(args).output().unwrap();
    assert!(output.status.success(), "ffmpeg {args:?}: {}", String::from_utf8_lossy(&output.stderr));
}

fn write_entry(dir: &Path, imports: &str, scene: &str) -> PathBuf {
    let entry = dir.join("video.tsx");
    let source = format!(
        r#"import {{ mount }} from "nsh";
import {{ AnimatedImage, Audio, Composition, Img, Sequence, Video }} from "supermotion";
{imports}
const box = {{ width: 160, height: 120 }};
function Scene() {{
  return <>{scene}</>;
}}
mount(() => <Composition id="main" component={{Scene}} width={{160}} height={{120}} fps={{30}} durationInFrames={{12}} />);
"#
    );
    std::fs::write(&entry, source).unwrap();
    entry
}

fn frames(entry: &Path, output: &Path, concurrency: usize) -> Vec<Vec<u8>> {
    let mut job = FramesJob::new(entry, output);
    job.concurrency = Some(concurrency);
    render_frames(&job, |_| {}).expect("renders");
    (0..12).map(|index| rgba(&output.join(format!("frame-{index:05}.png")))).collect()
}

fn rgba(path: &Path) -> Vec<u8> {
    let file = std::io::BufReader::new(std::fs::File::open(path).expect("the PNG"));
    let mut reader = png::Decoder::new(file).read_info().expect("a PNG header");
    let mut buffer = vec![0; reader.output_buffer_size().expect("a buffer size")];
    reader.next_frame(&mut buffer).expect("PNG pixels");
    buffer
}

fn centre(pixels: &[u8]) -> [u8; 3] {
    let at = (60 * 160 + 80) * 4;
    [pixels[at], pixels[at + 1], pixels[at + 2]]
}

fn is_near(pixel: [u8; 3], want: [u8; 3]) -> bool {
    pixel.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 12)
}

#[test]
fn an_hdr_clip_is_tone_mapped_the_same_for_any_worker_count_and_can_be_left_alone() {
    if !ffmpeg_installed() {
        return;
    }
    let dir = scratch("hdr");
    let filter = "color=black:s=640x480:r=30:d=0.4,format=yuv420p10le,geq=lum='if(between(X,280,360),573,64+mod(X+N*8,800))':cb=512:cr=512";
    ffmpeg(
        dir.path(),
        &[
            "-f",
            "lavfi",
            "-i",
            filter,
            "-c:v",
            "libx265",
            "-x265-params",
            "log-level=error:lossless=1:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc",
            "-tag:v",
            "hvc1",
            "pq.mp4",
        ],
    );
    let imports = r#"import clip from "./pq.mp4";"#;
    let mapped = write_entry(dir.path(), imports, "<Video muted src={clip} style={box} />");
    let one = frames(&mapped, &dir.path().join("one"), 1);
    let six = frames(&mapped, &dir.path().join("six"), 6);
    assert!(one == six, "the worker count changes the picture");
    let white = centre(&one[5]);
    assert!(white[0] > 205 && white[0] < 245, "203 nits shows as {white:?}");
    // Scene3D's operators at 1.0, sRGB encoded: ACES gives 0.6191 and Khronos Neutral 0.8691.
    for (operator, level) in [("aces", 206), ("neutral", 240)] {
        let scene = format!(r#"<Video muted toneMapping="{operator}" src={{clip}} style={{box}} />"#);
        let entry = write_entry(dir.path(), imports, &scene);
        let shown = centre(&frames(&entry, &dir.path().join(operator), 4)[5]);
        assert!(shown.iter().all(|value| value.abs_diff(level) <= 2), "{operator} shows 203 nits as {shown:?}");
    }
    let plain = write_entry(dir.path(), imports, r#"<Video muted toneMapping="none" src={clip} style={box} />"#);
    let stored = centre(&frames(&plain, &dir.path().join("plain"), 4)[5]);
    assert!(is_near(stored, [148; 3]), "the stored number shows as {stored:?}");
    let wrong = write_entry(dir.path(), imports, r#"<Video muted toneMapping={"off" as never} src={clip} />"#);
    let error = render_frames(&FramesJob::new(&wrong, dir.path().join("wrong")), |_| {}).unwrap_err().to_string();
    assert!(error.contains("toneMapping"), "{error}");
}

#[test]
fn a_url_import_takes_the_formats_a_plain_import_refuses() {
    if !ffmpeg_installed() {
        return;
    }
    let dir = scratch("url-imports");
    ffmpeg(dir.path(), &["-f", "lavfi", "-i", "color=red:s=160x120:r=10:d=1", "-f", "apng", "anim.apng"]);
    let sine = ["-f", "lavfi", "-i", "sine=f=440:d=0.4:r=48000"];
    for name in ["tone.flac", "tone.ogg", "tone.opus", "tone.aiff"] {
        let codec: &[&str] = if name == "tone.ogg" { &["-c:a", "vorbis", "-strict", "-2", "-ac", "2"] } else { &[] };
        ffmpeg(dir.path(), &[&sine[..], codec, &[name]].concat());
        let imports = format!("import anim from \"./anim.apng?url\";\nimport tone from \"./{name}?url\";");
        let scene = "<><AnimatedImage src={anim} style={box} /><Audio src={tone} /></>";
        let output = dir.path().join("out.mp4");
        let mut job = RenderJob::new(write_entry(dir.path(), &imports, scene), &output);
        job.hardware = Hardware::Software;
        render(&job, |_| {}).unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(nsh_media::probe(&output).unwrap().has_audio, "{name}");
        ffmpeg(
            dir.path(),
            &["-ss", "0.1", "-i", "out.mp4", "-frames:v", "1", "-update", "1", "-pix_fmt", "rgba", "shown.png"],
        );
        let shown = centre(&rgba(&dir.path().join("shown.png")));
        assert!(is_near(shown, [254, 0, 0]), "{name}: {shown:?}");
    }
}

#[test]
fn a_plain_import_of_a_file_the_bundler_cannot_read_names_the_url_import() {
    let dir = scratch("plain-import");
    std::fs::write(dir.path().join("anim.apng"), b"\x89PNG\r\n\x1a\n").unwrap();
    let entry = write_entry(dir.path(), r#"import anim from "./anim.apng";"#, "<AnimatedImage src={anim} />");
    let error = render_frames(&FramesJob::new(&entry, dir.path().join("out")), |_| {}).unwrap_err().to_string();
    assert!(error.contains("?url"), "{error}");
}

#[test]
fn video_containers_the_bundler_does_not_list_play_through_a_url_import() {
    if !ffmpeg_installed() {
        return;
    }
    let dir = scratch("video-containers");
    let red = ["-f", "lavfi", "-i", "color=red:s=160x120:r=30:d=1", "-c:v", "mpeg4", "-q:v", "2"];
    for (name, format) in [("clip.mkv", "matroska"), ("clip.avi", "avi"), ("clip.mts", "mpegts"), ("clip.ts", "mpegts")]
    {
        ffmpeg(dir.path(), &[&red[..], &["-f", format, name]].concat());
        let scene = "<Video muted src={clip} style={box} />";
        let plain = write_entry(dir.path(), &format!("import clip from \"./{name}\";"), scene);
        let error = render_frames(&FramesJob::new(&plain, dir.path().join("plain")), |_| {}).unwrap_err().to_string();
        assert!(error.contains(&format!("\"./{name}?url\"")), "{name}: {error}");
        let url = write_entry(dir.path(), &format!("import clip from \"./{name}?url\";"), scene);
        let shown = centre(&frames(&url, &dir.path().join("url"), 2)[5]);
        assert!(shown[0] > 240 && shown[1] < 12 && shown[2] < 12, "{name}: {shown:?}");
    }
}

#[test]
fn data_uris_play_as_sound_and_avif_and_heic_pictures_are_drawn() {
    if !ffmpeg_installed() {
        return;
    }
    let dir = scratch("data-uris");
    ffmpeg(dir.path(), &["-f", "lavfi", "-i", "sine=f=440:d=0.4:r=48000", "tone.wav"]);
    let uri = |name: &str, kind: &str| {
        let bytes = std::fs::read(dir.path().join(name)).unwrap();
        format!("data:{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))
    };
    ffmpeg(dir.path(), &["-f", "lavfi", "-i", "color=0x20C040:s=160x120", "-frames:v", "1", "green.png"]);
    let made = Command::new(ffmpeg_binary())
        .current_dir(dir.path())
        .args(["-v", "error", "-y", "-i", "green.png", "-c:v", "libsvtav1", "green.avif"])
        .output()
        .unwrap();
    let mut pictures = Vec::new();
    if made.status.success() {
        pictures.push(("./green.avif", String::new()));
        pictures.push(("", uri("green.avif", "image/avif")));
    }
    #[cfg(target_os = "macos")]
    {
        let sips = Command::new("/usr/bin/sips")
            .current_dir(dir.path())
            .args(["-s", "format", "heic", "green.png", "--out", "green.heic"])
            .output()
            .unwrap();
        assert!(sips.status.success());
        pictures.push(("./green.heic", String::new()));
    }
    let sound = uri("tone.wav", "audio/wav");
    for (file, inline) in pictures {
        let imports = if inline.is_empty() {
            format!("import picture from \"{file}?url\";")
        } else {
            format!("const picture = \"{inline}\";")
        };
        let scene = format!("<><Img src={{picture}} style={{box}} /><Audio src=\"{sound}\" /></>");
        let entry = write_entry(dir.path(), &imports, &scene);
        let shown = centre(&frames(&entry, &dir.path().join("frames"), 2)[3]);
        assert!(is_near(shown, [32, 192, 64]), "{file}: {shown:?}");
        let output = dir.path().join("out.mp4");
        render(&RenderJob::new(&entry, &output), |_| {}).expect("renders");
        assert!(nsh_media::probe(&output).unwrap().has_audio, "the data URI is heard");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_clip_with_sound_renders_without_ffmpeg_and_shows_the_same_picture() {
    if !ffmpeg_installed() {
        return;
    }
    let dir = scratch("no-ffmpeg");
    ffmpeg(
        dir.path(),
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=320x240:r=30:d=1",
            "-f",
            "lavfi",
            "-i",
            "sine=f=440:d=1:r=48000",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
            "clip.mp4",
        ],
    );
    let entry = write_entry(dir.path(), r#"import clip from "./clip.mp4";"#, "<Video loop src={clip} style={box} />");
    let entry = entry.with_file_name("video.tsx");
    let source = std::fs::read_to_string(&entry).unwrap().replace("<>", "<Sequence durationInFrames={12}>");
    let source = source.replace("</>", "</Sequence>");
    std::fs::write(&entry, source).unwrap();
    let run = |path: Option<&str>, args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_supermotion"));
        command.current_dir(dir.path()).args(args);
        if let Some(path) = path {
            command.env("PATH", path).env_remove("FFMPEG").env_remove("FFPROBE");
        }
        let output = command.output().unwrap();
        assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
    };
    let bare = Some("/usr/bin:/bin");
    run(None, &["still", "video.tsx", "--frame", "7", "-o", "ffmpeg.png"]);
    run(bare, &["still", "video.tsx", "--frame", "7", "-o", "native.png"]);
    assert!(rgba(&dir.path().join("ffmpeg.png")) == rgba(&dir.path().join("native.png")), "frame 7 differs");
    run(bare, &["render", "video.tsx", "-o", "out.mp4"]);
    let info = nsh_media::probe(dir.path().join("out.mp4")).unwrap();
    assert_eq!((info.frames, info.has_audio), (12, true));
}
