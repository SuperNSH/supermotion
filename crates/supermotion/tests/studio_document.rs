use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

use nsh_render::{FontRegistry, SkiaTextEngine};
use serde_json::{Value, json};
use supermotion::{
    EditDocument, FrameRange, FramesJob, RenderJob, Renderer, Segments, render, render_audio, render_frames, to_tsx,
};

const FPS: f64 = 30.0;
const NAMES: [&str; 5] = ["layers", "text", "groups", "media", "details"];

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/studio").join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn scratch(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("supermotion-studio2-{name}-")).tempdir().expect("a temp dir")
}

fn ffmpeg(args: &[&str], output: &Path) {
    let done = Command::new(nsh_media::ffmpeg_binary())
        .args(["-y", "-v", "error"])
        .args(args)
        .arg(output)
        .output()
        .expect("ffmpeg runs");
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}

fn have_ffmpeg() -> bool {
    let available =
        Command::new(nsh_media::ffmpeg_binary()).arg("-version").output().is_ok_and(|output| output.status.success());
    if !available {
        eprintln!("skipping: ffmpeg is not available");
    }
    available
}

fn engine() -> SkiaTextEngine {
    SkiaTextEngine::with_fonts(Arc::new(FontRegistry::new(false))).warnings(false)
}

fn document(sidecar: &str) -> EditDocument {
    EditDocument::read_sidecar(sidecar, |_| FPS).expect("the sidecar").remove("main").expect("the main composition")
}

fn layers(layers: Value) -> EditDocument {
    document(&json!({ "format": 2, "compositions": { "main": { "layers": layers } } }).to_string())
}

fn decode_png(path: &Path) -> (u32, u32, Vec<u8>) {
    let bytes = std::fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut reader = png::Decoder::new(std::io::Cursor::new(&bytes)).read_info().expect("a PNG header");
    let mut buffer = vec![0; reader.output_buffer_size().expect("a buffer size")];
    let info = reader.next_frame(&mut buffer).expect("PNG pixels");
    buffer.truncate(info.buffer_size());
    (info.width, info.height, buffer)
}

fn write_card(path: &Path, blue: u8) {
    let mut pixels = Vec::new();
    for y in 0..90u32 {
        for x in 0..120u32 {
            pixels.extend_from_slice(&[(x * 2) as u8, (y * 2) as u8, blue, 255]);
        }
    }
    let mut encoder = png::Encoder::new(std::fs::File::create(path).expect("the picture"), 120, 90);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().expect("a PNG header").write_image_data(&pixels).expect("PNG pixels");
}

fn write_media(dir: &Path) {
    let media = dir.join("media");
    std::fs::create_dir_all(&media).expect("the media directory");
    write_card(&media.join("card.png"), 160);
    if have_ffmpeg() {
        ffmpeg(
            &[
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=320x180:rate=30:duration=2.5",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2.5:sample_rate=48000",
                "-c:v",
                "libx264",
                "-crf",
                "8",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-shortest",
            ],
            &media.join("loop.mp4"),
        );
        ffmpeg(&["-f", "lavfi", "-i", "sine=frequency=880:duration=3:sample_rate=48000"], &media.join("bed.wav"));
    }
}

fn write_entry(dir: &Path, name: &str, overlay: bool, frames: u32) -> PathBuf {
    let (import, element) =
        if overlay { ("import { StudioOverlay } from \"./studio-overlay\";", "<StudioOverlay />") } else { ("", "") };
    let path = dir.join(name);
    std::fs::write(
        &path,
        format!(
            r##"import {{ mount }} from "nsh";
import {{ AbsoluteFill, Composition }} from "supermotion";
{import}

function Scene() {{
  return <AbsoluteFill style={{{{ backgroundColor: "#2e3a48" }}}}>{element}</AbsoluteFill>;
}}

mount(() => <Composition id="main" width={{640}} height={{360}} fps={{30}} durationInFrames={{{frames}}} component={{Scene}} />);
"##
        ),
    )
    .expect("writes the entry");
    path
}

fn frames_of(entry: &Path, output: &Path, studio: Option<EditDocument>, frames: (u32, u32)) -> Vec<Vec<u8>> {
    let mut job = FramesJob::new(entry, output);
    job.frames = Some(FrameRange::new(frames.0, frames.1).unwrap().into());
    job.renderer = Renderer::Cpu;
    job.studio = studio.map(|document| ("main".to_owned(), document));
    render_frames(&job, |_| {}).expect("renders the frames");
    (frames.0..=frames.1).map(|frame| decode_png(&output.join(format!("frame-{frame:05}.png"))).2).collect()
}

fn psnr(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let squares: f64 = a.iter().zip(b).map(|(a, b)| f64::from(a.abs_diff(*b)).powi(2)).sum();
    if squares == 0.0 { f64::INFINITY } else { 10.0 * (255.0f64.powi(2) * a.len() as f64 / squares).log10() }
}

#[test]
fn a_format_2_document_exports_to_the_tsx_the_editor_copies_byte_for_byte() {
    let mirror: Value = serde_json::from_str(&fixture("export-format2.golden.json")).expect("the headless copy");
    for name in NAMES {
        let tsx = to_tsx(&document(&fixture(&format!("format2-{name}.studio.json"))), 640, 360, &engine());
        let golden = fixture(&format!("export-format2-{name}.tsx"));
        for (line, (ours, theirs)) in tsx.lines().zip(golden.lines()).enumerate() {
            assert_eq!(ours, theirs, "{name} line {}", line + 1);
        }
        assert_eq!(tsx, golden, "{name}");
        assert_eq!(mirror[name], golden, "{name} in export-format2.golden.json");
    }
}

#[test]
fn the_painter_and_the_exported_tsx_draw_the_same_picture() {
    if !have_ffmpeg() {
        return;
    }
    let mut failures = Vec::new();
    for (name, least) in [("layers", 38.0), ("groups", 38.0), ("media", 45.0), ("text", 31.0), ("details", 45.0)] {
        let dir = scratch(name);
        write_media(dir.path());
        std::fs::write(dir.path().join("studio-overlay.tsx"), fixture(&format!("export-format2-{name}.tsx"))).unwrap();
        let plain = write_entry(dir.path(), "plain.tsx", false, 60);
        let exported = write_entry(dir.path(), "exported.tsx", true, 60);
        let studio = document(&fixture(&format!("format2-{name}.studio.json")));
        let painted = frames_of(&plain, &dir.path().join("painted"), Some(studio), (0, 59));
        let drawn = frames_of(&exported, &dir.path().join("drawn"), None, (0, 59));
        let scores: Vec<f64> = painted.iter().zip(&drawn).map(|(a, b)| psnr(a, b)).collect();
        let (worst, score) = scores.iter().copied().enumerate().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        println!("{name}: least PSNR {score:.1} dB at frame {worst}");
        if let Some(dump) = std::env::var_os("PARITY_DUMP") {
            let dump = PathBuf::from(dump);
            for side in ["painted", "drawn"] {
                let from = dir.path().join(side).join(format!("frame-{worst:05}.png"));
                std::fs::copy(from, dump.join(format!("{name}-{worst}-{side}.png"))).expect("dumps the frame");
            }
        }
        if score < least {
            failures.push(format!("{name}: {score:.1} dB at frame {worst}, under {least}: {scores:.1?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn studio(document: &EditDocument) -> Option<(String, EditDocument)> {
    Some(("main".to_owned(), document.clone()))
}

fn counting_video(path: &Path) {
    ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=black:size=64x64:rate=30:duration=2,format=yuv420p,geq=lum='20+N*3':cb=128:cr=128",
            "-f",
            "lavfi",
            "-i",
            "sine=duration=2:sample_rate=48000",
            "-c:a",
            "aac",
            "-c:v",
            "libx264",
            "-qp",
            "0",
            "-g",
            "12",
        ],
        path,
    );
}

fn counted(pixels: &[u8], at: (usize, usize)) -> i32 {
    let red = f64::from(pixels[(at.1 * 640 + at.0) * 4]);
    ((red * 219.0 / 255.0 + 16.0 - 20.0) / 3.0).round() as i32
}

#[test]
fn a_video_layer_shows_the_source_frame_its_trim_rate_and_loop_name() {
    if !have_ffmpeg() {
        return;
    }
    let dir = scratch("video");
    std::fs::create_dir_all(dir.path().join("media")).unwrap();
    counting_video(&dir.path().join("media/count.mp4"));
    let entry = write_entry(dir.path(), "video.tsx", false, 70);
    let video = |id: &str, x: u32, extra: Value| {
        let mut layer = json!({
            "id": id, "kind": "video", "src": "media/count.mp4", "x": x, "y": 20, "width": 64, "height": 64,
            "duration": 60, "from": 5,
        });
        layer.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        layer
    };
    let document = layers(json!([
        video("plain", 0, json!({})),
        video("trimmed", 100, json!({ "trim": 0.5 })),
        video("fast", 200, json!({ "trim": 0.5, "rate": 2 })),
        video("slow", 300, json!({ "rate": 0.5 })),
        video("looped", 400, json!({ "trim": 1.5, "loop": true })),
        video("late", 500, json!({ "from": 40, "duration": 20 })),
        video("reversed", 0, json!({ "y": 100, "duration": 30, "trim": 0.5, "reverse": true })),
        video("reversed-fast", 100, json!({ "y": 100, "duration": 20, "trim": 0.5, "rate": 2, "reverse": true })),
        video("reversed-past", 200, json!({ "y": 100, "trim": 0.5, "reverse": true })),
        video("reversed-loop", 300, json!({ "y": 100, "trim": 1.5, "loop": true, "reverse": true })),
    ]));
    let frames = frames_of(&entry, &dir.path().join("all"), Some(document.clone()), (0, 69));
    type SourceFrame = fn(i32) -> i32;
    let expected: [(usize, SourceFrame); 5] = [
        (30, |local| local),
        (130, |local| (15 + local).min(59)),
        (230, |local| (15 + 2 * local).min(59)),
        (330, |local| local / 2),
        (430, |local| 45 + local % 15),
    ];
    for (frame, pixels) in frames.iter().enumerate() {
        let local = frame as i32 - 5;
        for (x, source) in expected {
            let shown = counted(pixels, (x, 50));
            let wanted = if (0..60).contains(&local) { source(local) } else { counted(&frames[69], (x, 50)) };
            assert_eq!(shown, wanted, "the layer at x {x}, frame {frame}");
        }
    }
    let backwards: [(usize, i32, SourceFrame); 4] = [
        (30, 30, |local| 44 - local),
        (130, 20, |local| 54 - 2 * local),
        (230, 60, |local| (74 - local).min(59)),
        (330, 60, |local| 59 - local % 15),
    ];
    for (local, pixels) in frames[5..].iter().enumerate() {
        for (x, _, source) in backwards.into_iter().filter(|(_, duration, _)| (local as i32) < *duration) {
            assert_eq!(counted(pixels, (x, 130)), source(local as i32), "the reversed layer at x {x}, frame {local}");
        }
    }
    assert_eq!(counted(&frames[45], (530, 50)), 5, "a later layer starts its file at its own first frame");
    let middle = frames_of(&entry, &dir.path().join("middle"), Some(document.clone()), (33, 38));
    assert_eq!(middle, frames[33..=38], "a render that starts in the middle shows the same frames");

    std::fs::write(dir.path().join("studio-overlay.tsx"), to_tsx(&document, 640, 360, &engine())).unwrap();
    let exported = write_entry(dir.path(), "exported.tsx", true, 70);
    let copied = frames_of(&exported, &dir.path().join("copied"), None, (0, 69));
    for (frame, (ours, theirs)) in frames.iter().zip(&copied).enumerate() {
        for x in [30, 130, 230, 330, 430, 530] {
            assert_eq!(counted(ours, (x, 50)), counted(theirs, (x, 50)), "the copied TSX at x {x}, frame {frame}");
        }
        for x in [30, 130, 230, 330] {
            assert_eq!(
                counted(ours, (x, 130)),
                counted(theirs, (x, 130)),
                "copied and reversed at x {x}, frame {frame}"
            );
        }
    }
}

#[test]
fn two_layers_of_one_hdr_clip_each_keep_their_own_tone_mapping() {
    if !have_ffmpeg() {
        return;
    }
    let dir = scratch("tone");
    std::fs::create_dir_all(dir.path().join("media")).unwrap();
    ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=0x4080c0:size=64x64:rate=30:duration=0.2,format=yuv420p10le",
            "-c:v",
            "libx265",
            "-x265-params",
            "log-level=error:lossless=1:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc",
            "-color_primaries",
            "bt2020",
            "-color_trc",
            "smpte2084",
            "-colorspace",
            "bt2020nc",
        ],
        &dir.path().join("media/hdr.mp4"),
    );
    let video = |id: &str, x: u32, tone: &str| json!({ "id": id, "kind": "video", "src": "media/hdr.mp4", "x": x, "y": 0, "width": 64, "height": 64, "duration": 2, "toneMapping": tone });
    let document = layers(json!([video("mapped", 0, "auto"), video("plain", 100, "none")]));
    let entry = write_entry(dir.path(), "video.tsx", false, 2);
    std::fs::write(dir.path().join("studio-overlay.tsx"), to_tsx(&document, 640, 360, &engine())).unwrap();
    let exported = write_entry(dir.path(), "exported.tsx", true, 2);
    let painted = frames_of(&entry, &dir.path().join("painted"), Some(document), (0, 1));
    let copied = frames_of(&exported, &dir.path().join("copied"), None, (0, 1));
    let at = |pixels: &[u8], x: usize| <[u8; 3]>::try_from(&pixels[(32 * 640 + x) * 4..][..3]).unwrap();
    let [mapped, plain] = [32, 132].map(|x| at(&painted[0], x));
    let apart = mapped.iter().zip(plain).map(|(a, b)| a.abs_diff(b)).max();
    assert!(apart > Some(20), "tone mapped {mapped:?} and as recorded {plain:?} are too close");
    assert_eq!([mapped, plain], [32, 132].map(|x| at(&copied[0], x)), "the copied TSX");
}

fn hashes(entry: &Path, dir: &Path, document: &EditDocument, workers: usize) -> String {
    let mut job = RenderJob::new(entry, dir.join(format!("hashed-{workers}.mp4")));
    job.studio = studio(document);
    job.renderer = Renderer::Cpu;
    job.hardware = nsh_media::Hardware::Software;
    job.concurrency = Some(workers);
    job.frame_hashes = Some(dir.join(format!("hashed-{workers}.txt")));
    render(&job, |_| {}).expect("renders the video");
    std::fs::read_to_string(dir.join(format!("hashed-{workers}.txt"))).expect("the frame hashes")
}

#[test]
fn every_fixture_paints_the_same_frames_for_any_worker_count_and_start_frame() {
    if !have_ffmpeg() {
        return;
    }
    for name in NAMES {
        let dir = scratch("workers");
        write_media(dir.path());
        let entry = write_entry(dir.path(), "video.tsx", false, 60);
        let document = document(&fixture(&format!("format2-{name}.studio.json")));
        let one = hashes(&entry, dir.path(), &document, 1);
        assert_eq!(one.lines().count(), 60, "{name}");
        for workers in [2, 7] {
            assert_eq!(one, hashes(&entry, dir.path(), &document, workers), "{name} with {workers} workers");
        }
        let all = frames_of(&entry, &dir.path().join("all"), Some(document.clone()), (0, 59));
        for (from, to) in [(17, 19), (44, 45)] {
            let part = frames_of(&entry, &dir.path().join(format!("from-{from}")), Some(document.clone()), (from, to));
            assert_eq!(part, all[from as usize..=to as usize], "{name} from frame {from}");
        }
    }
}

fn stereo(path: &Path) -> Vec<[f32; 2]> {
    let output = Command::new(nsh_media::ffmpeg_binary())
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-map", "0:a:0", "-ac", "2", "-ar", "48000", "-f", "f32le", "pipe:1"])
        .output()
        .expect("ffmpeg runs");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let samples: Vec<f32> = output.stdout.as_chunks::<4>().0.iter().map(|bytes| f32::from_le_bytes(*bytes)).collect();
    samples.as_chunks::<2>().0.to_vec()
}

fn level(sound: &[[f32; 2]], channel: usize, frame: u32) -> f64 {
    let Some(part) = sound.get(frame as usize * 1600..(frame as usize + 1) * 1600) else { return 0.0 };
    (part.iter().map(|pair| f64::from(pair[channel]).powi(2)).sum::<f64>() / part.len() as f64).sqrt()
}

fn crossings(sound: &[[f32; 2]], frames: std::ops::Range<usize>) -> usize {
    let part = &sound[frames.start * 1600..frames.end * 1600];
    part.windows(2).filter(|pair| pair[0][0] <= 0.0 && pair[1][0] > 0.0).count()
}

struct SoundStage {
    dir: tempfile::TempDir,
    entry: PathBuf,
}

impl SoundStage {
    fn new() -> Self {
        let dir = scratch("sound");
        write_media(dir.path());
        let entry = write_entry(dir.path(), "video.tsx", false, 120);
        Self { dir, entry }
    }

    fn mix(&self, layer_list: Value) -> Vec<[f32; 2]> {
        let mut job = RenderJob::new(&self.entry, self.dir.path().join("mix.wav"));
        job.studio = studio(&layers(layer_list));
        render_audio(&job).expect("renders the sound");
        stereo(&self.dir.path().join("mix.wav"))
    }
}

fn close(measured: f64, wanted: f64, what: &str) {
    assert!((measured - wanted).abs() < 0.03, "{what}: {measured:.3}, wanted {wanted:.3}");
}

#[test]
fn a_sound_layer_follows_its_window_gain_fades_pan_rate_and_loop() {
    if !have_ffmpeg() {
        return;
    }
    let stage = SoundStage::new();
    let bed = |extra: Value| {
        let mut layer = json!({ "id": "bed", "kind": "audio", "src": "media/bed.wav", "from": 0, "duration": 120 });
        layer.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        layer
    };
    let full = level(&stage.mix(json!([bed(json!({}))])), 0, 30);
    assert!(full > 0.05, "the bed is heard: {full}");

    let placed = stage.mix(json!([bed(json!({ "from": 20, "duration": 40, "volume": 0.5 }))]));
    for (frame, gain) in [(18, 0.0), (21, 0.5), (58, 0.5), (61, 0.0)] {
        close(level(&placed, 0, frame) / full, gain, &format!("a window and a volume at frame {frame}"));
    }

    let keyed = stage.mix(json!([bed(json!({
        "duration": 60,
        "keyframes": { "volume": [{ "frame": 0, "value": 0 }, { "frame": 40, "value": 1 }] },
    }))]));
    for (frame, gain) in [(10, 0.2625), (20, 0.5125), (30, 0.7625), (50, 1.0)] {
        close(level(&keyed, 0, frame) / full, gain, &format!("volume keyframes at frame {frame}"));
    }

    let faded = stage.mix(json!([bed(json!({ "duration": 80, "fadeIn": 20, "fadeOut": 20 }))]));
    let raised = |x: f64| (1.0 - (std::f64::consts::PI * x).cos()) / 2.0;
    for (frame, x) in [(5, 5.5 / 20.0), (10, 10.5 / 20.0), (40, 1.0), (69, 9.5 / 20.0), (74, 4.5 / 20.0)] {
        close(level(&faded, 0, frame) / full, raised(x), &format!("raised-cosine fades at frame {frame}"));
    }

    let left = stage.mix(json!([bed(json!({ "pan": -1 }))]));
    assert!(level(&left, 0, 30) > 0.05 && level(&left, 1, 30) < 0.001, "a full left pan leaves the right silent");

    assert_eq!(crossings(&stage.mix(json!([bed(json!({}))])), 10..40), 880, "the source is 880 Hz");
    let slow = stage.mix(json!([bed(json!({ "rate": 0.5 }))]));
    assert!(level(&slow, 0, 110) / full > 0.8, "half speed lasts twice as long");

    let dulled = stage.mix(json!([bed(json!({ "lowpass": 110 }))]));
    let thinned = stage.mix(json!([bed(json!({ "highpass": 7040 }))]));
    let open = stage.mix(json!([bed(json!({ "lowpass": 7040, "highpass": 110 }))]));
    assert!(level(&dulled, 0, 30) / full < 0.1, "880 Hz is three octaves above the low-pass");
    assert!(level(&thinned, 0, 30) / full < 0.1, "880 Hz is three octaves below the high-pass");
    assert!(level(&open, 0, 30) / full > 0.9, "880 Hz is between the two");

    let once = stage.mix(json!([bed(json!({ "trim": 2 }))]));
    let looped = stage.mix(json!([bed(json!({ "trim": 2, "loop": true }))]));
    assert!(level(&once, 0, 60) < 0.001, "a sound past its end is silent");
    assert!(level(&looped, 0, 60) / full > 0.9 && level(&looped, 0, 110) / full > 0.9, "a loop goes on");
}

#[test]
fn a_muted_or_hidden_sound_is_silent_and_a_group_cuts_the_sound_of_its_children() {
    if !have_ffmpeg() {
        return;
    }
    let stage = SoundStage::new();
    let clip = json!({ "id": "clip", "kind": "video", "src": "media/loop.mp4", "duration": 60 });
    let with = |extra: Value| {
        let mut layer = clip.clone();
        layer.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        layer
    };
    let heard = level(&stage.mix(json!([clip])), 0, 30);
    assert!(heard > 0.05, "a video layer brings its sound: {heard}");
    for silent in
        [json!({ "muted": true }), json!({ "visible": false }), json!({ "volume": 0 }), json!({ "reverse": true })]
    {
        let job = |output: &str| {
            let mut job = RenderJob::new(&stage.entry, stage.dir.path().join(output));
            job.studio = studio(&layers(json!([with(silent.clone())])));
            job
        };
        let refused = render_audio(&job("silent.wav")).expect_err("nothing to hear").to_string();
        assert!(refused.contains("no "), "{silent}: {refused}");
    }
    let grouped = stage.mix(json!([
        with(json!({ "parent": "g", "from": 10 })),
        { "id": "g", "kind": "group", "from": 20, "duration": 25 },
    ]));
    for (frame, on) in [(19, false), (28, false), (31, true), (43, true), (46, false)] {
        assert_eq!(level(&grouped, 0, frame) > 0.04, on, "frame {frame} of a clip inside a group");
    }
}

fn video_job(entry: &Path, output: PathBuf, document: &EditDocument) -> RenderJob {
    let mut job = RenderJob::new(entry, output);
    job.studio = studio(document);
    job.renderer = Renderer::Cpu;
    job.hardware = nsh_media::Hardware::Software;
    job
}

#[test]
fn a_silent_composition_gets_the_sound_its_document_adds_with_and_without_segments() {
    if !have_ffmpeg() {
        return;
    }
    let dir = scratch("silent");
    write_media(dir.path());
    let entry = write_entry(dir.path(), "video.tsx", false, 60);
    let media = document(&fixture("format2-media.studio.json"));
    let quiet = layers(json!([{ "id": "box", "kind": "shape", "width": 80, "height": 40 }]));
    let sound = |name: &str, document: &EditDocument, change: &dyn Fn(&mut RenderJob)| {
        let mut job = video_job(&entry, dir.path().join(name), document);
        change(&mut job);
        render(&job, |_| {}).expect("renders the video");
        let info = nsh_media::probe(&job.output).expect("the video");
        assert_eq!(info.frames, 60, "{name}");
        info.has_audio.then(|| stereo(&job.output))
    };
    assert!(sound("quiet.mp4", &quiet, &|_| {}).is_none(), "a document of pictures adds no track");
    assert!(sound("muted.mp4", &media, &|job| job.encoding.muted = true).is_none(), "--muted leaves it out");
    let whole = sound("whole.mp4", &media, &|_| {}).expect("a sound track");
    if cfg!(target_os = "macos") {
        let native = sound("native.mp4", &media, &|job| {
            job.backend = nsh_media::Backend::Native;
            job.hardware = nsh_media::Hardware::Auto;
        })
        .expect("a sound track from the platform's encoder");
        for frame in [3, 12, 19, 21, 39, 41, 55] {
            for channel in [0, 1] {
                let (a, b) = (level(&whole, channel, frame), level(&native, channel, frame));
                assert!(
                    (a - b).abs() < 0.01,
                    "frame {frame} channel {channel}: {a}, and {b} from the platform's encoder"
                );
            }
        }
    }
    let split = sound("split.mp4", &media, &|job| job.segments = Segments::Count(3)).expect("a sound track");
    assert!(level(&whole, 0, 20) > 0.02 && level(&whole, 1, 50) > 0.005, "the clip and the bed are heard");
    for frame in [3, 12, 19, 21, 39, 41, 55] {
        for channel in [0, 1] {
            let (a, b) = (level(&whole, channel, frame), level(&split, channel, frame));
            assert!((a - b).abs() < 0.002, "frame {frame} channel {channel}: {a} and {b} in segments");
        }
    }
}

#[test]
fn a_cached_segment_is_reused_until_a_media_file_or_the_document_changes() {
    if !have_ffmpeg() {
        return;
    }
    let dir = scratch("cache");
    write_media(dir.path());
    let entry = write_entry(dir.path(), "video.tsx", false, 60);
    let mut first = document(&fixture("format2-media.studio.json"));
    let picture = json!([{ "id": "card", "kind": "image", "src": "media/card.png", "y": 240, "duration": 60 }]);
    first.layers.extend(layers(picture).layers);
    let painted = |name: &str, document: &EditDocument| {
        let mut job = video_job(&entry, dir.path().join(name), document);
        job.segments = Segments::Count(2);
        job.cache = Some(dir.path().join("cache"));
        render(&job, |_| {}).expect("renders the video").painted
    };
    assert!(painted("a.mp4", &first) > 0);
    assert_eq!(painted("b.mp4", &first), 0, "nothing changed");
    let before = stereo(&dir.path().join("b.mp4"));
    ffmpeg(&["-f", "lavfi", "-i", "anullsrc=sample_rate=48000:duration=3"], &dir.path().join("media/bed.wav"));
    assert_eq!(painted("quiet.mp4", &first), 0, "a sound file changes no picture");
    let after = stereo(&dir.path().join("quiet.mp4"));
    assert!(level(&before, 1, 55) > 0.005 && level(&after, 1, 55) < 0.001, "the sound is mixed anew each time");
    let mut moved = first.clone();
    moved.layers[0].x += 4.0;
    assert!(painted("c.mp4", &moved) > 0, "the document changed");
    assert_eq!(painted("d.mp4", &first), 0, "the first document is still cached");
    ffmpeg(
        &["-f", "lavfi", "-i", "testsrc2=size=320x180:rate=30:duration=2.5", "-c:v", "libx264", "-pix_fmt", "yuv420p"],
        &dir.path().join("media/loop.mp4"),
    );
    assert!(painted("e.mp4", &first) > 0, "the video file changed");
    write_card(&dir.path().join("media/card.png"), 20);
    assert!(painted("f.mp4", &first) > 0, "the picture changed");
}

struct Edited {
    dir: tempfile::TempDir,
}

impl Edited {
    fn new() -> Self {
        let dir = scratch("cli");
        write_media(dir.path());
        std::fs::write(
            dir.path().join("video.tsx"),
            r##"import { mount, Text } from "nsh";
import { AbsoluteFill, Composition, Sequence } from "supermotion";

function Scene(props: { title: string; to: number }) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#101820" }}>
      <Sequence name="Opening" durationInFrames={props.to}>
        <Text style={{ position: "absolute", left: 20, top: 20, fontSize: 40, color: "#ffffff" }}>{props.title}</Text>
      </Sequence>
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="main" width={640} height={360} fps={30} durationInFrames={60} component={Scene} defaultProps={{ title: "Default", to: 10 }} />
));
"##,
        )
        .expect("writes the entry");
        let sidecar = json!({ "format": 2, "compositions": { "main": {
            "props": { "title": "Stored", "to": 40 },
            "layers": [
                {
                    "id": "rise", "kind": "text", "name": "Rising", "text": "Rising words", "x": 40, "y": 120, "width": 400,
                    "height": 80, "fontSize": 48, "color": "#ffd166", "textStroke": "#000000", "textStrokeWidth": 3,
                    "duration": 60,
                    "textAnimation": { "in": { "kind": "rise", "unit": "character", "duration": 10, "stagger": 1 } },
                },
                {
                    "id": "dim", "kind": "text", "name": "Too dim", "text": "Hard to read", "x": 40, "y": 260, "width": 400,
                    "height": 60, "fontSize": 24, "color": "#18222c", "duration": 60,
                },
                { "id": "clip", "kind": "video", "name": "Clip", "src": "media/loop.mp4", "x": 460, "y": 20, "width": 160, "height": 90, "from": 10, "duration": 30 },
                { "id": "bed", "kind": "audio", "name": "Bed", "src": "media/bed.wav", "from": 5, "duration": 50, "volume": 0.5 },
            ],
        } } });
        std::fs::write(dir.path().join("video.studio.json"), sidecar.to_string()).expect("writes the sidecar");
        Self { dir }
    }

    fn run(&self, args: &[&str]) -> (bool, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
            .current_dir(self.dir.path())
            .args(args)
            .output()
            .expect("the CLI runs");
        let text = String::from_utf8_lossy(if output.stdout.is_empty() { &output.stderr } else { &output.stdout });
        (output.status.success(), text.into_owned())
    }

    fn json(&self, args: &[&str]) -> Value {
        let (_, text) = self.run(&[args, &["--studio", "video.studio.json", "--json"]].concat());
        serde_json::from_str(text.lines().last().unwrap_or_default()).unwrap_or_else(|error| panic!("{error}: {text}"))
    }
}

fn values<'a>(list: &'a Value, key: &str) -> Vec<&'a str> {
    list.as_array().expect("a list").iter().filter_map(|item| item[key].as_str()).collect()
}

#[test]
fn inspect_and_timeline_show_the_edited_video_with_the_props_of_the_document_under_the_given_ones() {
    if !have_ffmpeg() {
        return;
    }
    let project = Edited::new();
    let (_, plain) = project.run(&["inspect", "video.tsx", "--frame", "8", "--json"]);
    assert_eq!(values(&serde_json::from_str::<Value>(&plain).unwrap()["texts"], "text"), ["Default"]);
    let report = project.json(&["inspect", "video.tsx", "--frame", "8", "--elements"]);
    assert_eq!(values(&report["texts"], "text"), ["Stored", "Rising words", "Hard to read"], "letters are one text");
    assert_eq!(values(&report["elements"], "label"), ["Stored", "Rising words", "Hard to read"]);
    assert_eq!(report["texts"][1]["color"], "#ffd166", "the color of the letters shown, not of the hidden rest");
    assert_eq!(values(&report["tracks"], "name"), ["Opening", "Clip", "Bed"]);
    let given = project.json(&["inspect", "video.tsx", "--frame", "8", "--props", r#"{"title":"Given"}"#]);
    assert_eq!(values(&given["texts"], "text")[0], "Given", "--props wins");
    let later = project.json(&["inspect", "video.tsx", "--frame", "Opening@end"]);
    assert_eq!(later["frame"], 39, "scenes are read with the props of the document");

    let timeline = project.json(&["timeline", "video.tsx"]);
    assert_eq!(timeline["scenes"][0]["end"], 39);
    assert_eq!(timeline["video"], json!([{ "name": "Clip", "start": 10, "end": 39, "sound": true }]));
    let sounds = timeline["audio"].as_array().expect("sounds");
    assert_eq!(sounds.len(), 2, "{sounds:?}");
    assert_eq!((&sounds[1]["gain"], &sounds[1]["fromVideo"]), (&json!(0.5), &json!(false)));
}

#[test]
fn check_and_strip_look_at_the_edited_video() {
    if !have_ffmpeg() {
        return;
    }
    let project = Edited::new();
    let (_, plain) = project.run(&["check", "video.tsx", "--every", "15", "--json"]);
    assert!(!plain.contains("Too dim"), "{plain}");
    let report = project.json(&["check", "video.tsx", "--every", "15"]).to_string();
    assert!(report.contains("Too dim"), "a layer with too little contrast is named: {report}");
    let sheet = |name: &str, extra: &[&str]| {
        let args = [&["strip", "video.tsx", "-o", name, "--at", "20", "--scale", "1", "--cols", "1"], extra].concat();
        let (passed, text) = project.run(&args);
        assert!(passed, "{text}");
        decode_png(&project.dir.path().join(name))
    };
    let (edited, plain) = (sheet("edited.png", &["--studio", "video.studio.json"]), sheet("plain.png", &[]));
    assert_eq!((edited.0, edited.1), (plain.0, plain.1));
    assert!(psnr(&edited.2, &plain.2) < 25.0, "the sheet shows the layers");
}

#[test]
fn the_audio_commands_and_a_batch_take_the_document() {
    if !have_ffmpeg() {
        return;
    }
    let project = Edited::new();
    let (passed, silent) = project.run(&["audio", "analyze", "video.tsx"]);
    assert!(!passed && silent.contains("no sound"), "the composition alone is silent: {silent}");
    let loud = project.json(&["audio", "analyze", "video.tsx"]);
    assert!(loud["integratedLufs"].as_f64().is_some_and(|lufs| lufs > -40.0), "{loud}");
    let at = project.json(&["audio", "at", "video.tsx", "7,20,45"]);
    let playing: Vec<usize> =
        at["times"].as_array().unwrap().iter().map(|time| time["clips"].as_array().unwrap().len()).collect();
    assert_eq!(playing, [1, 2, 1], "{at}");
    let (passed, refused) =
        project.run(&["audio", "analyze", "media/bed.wav", "--studio", "video.studio.json", "--json"]);
    assert!(!passed && refused.contains("--studio applies only to a TSX entry"), "{refused}");

    std::fs::write(project.dir.path().join("rows.json"), r#"[{ "id": "one", "title": "Row" }]"#).unwrap();
    project.json(&["batch", "video.tsx", "--data", "rows.json", "--out", "{id}.mp4"]);
    let info = nsh_media::probe(project.dir.path().join("one.mp4")).expect("the row's video");
    assert!(info.has_audio, "the document's sound is in the row's video");
}
