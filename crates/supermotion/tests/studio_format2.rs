use std::{
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::Value;
use supermotion::{EditDocument, FrameRange, FramesJob, Renderer, render_frames, to_tsx};

const NAMES: [&str; 5] = ["details", "groups", "layers", "media", "text"];
const BACKGROUND: [u8; 3] = [24, 37, 64];
const FRAMES: u32 = 60;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/studio").join(name)
}

fn have_ffmpeg() -> bool {
    let available =
        Command::new(nsh_media::ffmpeg_binary()).arg("-version").output().is_ok_and(|output| output.status.success());
    if !available {
        eprintln!("skipping: ffmpeg is not available");
    }
    available
}

fn write_card(path: &Path) {
    let file = std::fs::File::create(path).expect("the picture");
    let mut encoder = png::Encoder::new(file, 64, 48);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let pixels: Vec<u8> =
        (0..48).flat_map(|y| (0..64).flat_map(move |x| [(x * 4) as u8, (y * 5) as u8, 200, 255])).collect();
    encoder.write_header().and_then(|mut writer| writer.write_image_data(&pixels)).expect("the pixels");
}

fn ffmpeg(args: &[&str], output: &Path) {
    let status = Command::new(nsh_media::ffmpeg_binary())
        .args(["-v", "error", "-y"])
        .args(args)
        .arg(output)
        .status()
        .expect("ffmpeg runs");
    assert!(status.success(), "ffmpeg {args:?}");
}

fn project(name: &str) -> tempfile::TempDir {
    let dir = tempfile::Builder::new().prefix(&format!("supermotion-format2-{name}-")).tempdir().expect("a temp dir");
    let media = dir.path().join("media");
    std::fs::create_dir_all(&media).expect("the media directory");
    write_card(&media.join("card.png"));
    if name == "media" || name == "details" {
        ffmpeg(
            &["-f", "lavfi", "-i", "testsrc=size=320x180:rate=30:duration=4", "-pix_fmt", "yuv420p"],
            &media.join("loop.mp4"),
        );
        ffmpeg(&["-f", "lavfi", "-i", "sine=frequency=440:duration=4"], &media.join("bed.wav"));
    }
    std::fs::copy(fixture(&format!("export-format2-{name}.tsx")), dir.path().join("studio-overlay.tsx"))
        .expect("the exported module");
    let [r, g, b] = BACKGROUND;
    std::fs::write(
        dir.path().join("video.tsx"),
        format!(
            r##"import {{ mount }} from "nsh";
import {{ AbsoluteFill, Composition }} from "supermotion";
import {{ StudioOverlay }} from "./studio-overlay";

function Scene() {{
  return (
    <AbsoluteFill style={{{{ backgroundColor: "#{r:02x}{g:02x}{b:02x}" }}}}>
      <StudioOverlay />
    </AbsoluteFill>
  );
}}

mount(() => <Composition id="main" width={{640}} height={{360}} fps={{30}} durationInFrames={{{FRAMES}}} component={{Scene}} />);
"##
        ),
    )
    .expect("the entry");
    dir
}

fn pictures(dir: &Path, out: &str, from: u32, to: u32, workers: usize) -> Vec<Vec<u8>> {
    let mut job = FramesJob::new(dir.join("video.tsx"), dir.join(out));
    job.frames = Some(FrameRange::new(from, to).expect("a range").into());
    job.scale = 1.0;
    job.renderer = Renderer::Cpu;
    job.concurrency = Some(workers);
    render_frames(&job, |_| {}).expect("renders the frames");
    (from..=to)
        .map(|frame| {
            let bytes = std::fs::read(dir.join(out).join(format!("frame-{frame:05}.png"))).expect("the PNG");
            let mut reader = png::Decoder::new(std::io::Cursor::new(&bytes)).read_info().expect("a PNG header");
            let mut pixels = vec![0; reader.output_buffer_size().expect("a buffer size")];
            let info = reader.next_frame(&mut pixels).expect("the pixels");
            pixels.truncate(info.buffer_size());
            pixels
        })
        .collect()
}

#[test]
fn the_headless_suites_golden_is_the_tsx_files() {
    let golden: Value =
        serde_json::from_str(include_str!("fixtures/studio/export-format2.golden.json")).expect("the golden");
    for name in NAMES {
        let tsx = std::fs::read_to_string(fixture(&format!("export-format2-{name}.tsx"))).expect("the module");
        assert_eq!(golden[name], tsx, "{name}");
    }
}

#[test]
fn a_popped_caption_word_is_painted_on_the_first_frame() {
    let dir = project("text");
    let first = &pictures(dir.path(), "first", 0, 0, 1)[0];
    let lit = first[640 * 270 * 4..].as_chunks::<4>().0.iter().filter(|pixel| pixel[..3] == [0xff, 0xd5, 0x4a]).count();
    assert!(lit > 200, "only {lit} pixels of the caption have the active word's colour");
}

#[test]
fn each_format_2_export_paints_a_frame_the_same_alone_as_in_a_run() {
    for name in NAMES {
        if name == "media" && !have_ffmpeg() {
            continue;
        }
        let dir = project(name);
        let run = pictures(dir.path(), "run", 0, 47, 4);
        for frame in [0, 9, 25, 47] {
            let alone = pictures(dir.path(), &format!("alone-{frame}"), frame, frame, 1);
            assert!(
                alone[0] == run[frame as usize],
                "{name}: frame {frame} painted alone differs from the same frame in a run"
            );
        }
        let painted = run[25].as_chunks::<4>().0.iter().filter(|pixel| pixel[..3] != BACKGROUND).count();
        assert!(painted > 2_000, "{name}: only {painted} pixels differ from the background at frame 25");
    }
}

#[test]
fn an_exported_badge_of_animated_width_keeps_its_text_in_place_from_any_start_frame() {
    let source = include_str!("fixtures/studio/format2-details.studio.json");
    let engine = nsh_render::SkiaTextEngine::with_fonts(std::sync::Arc::new(nsh_render::FontRegistry::new(false)));
    for align in ["center", "right"] {
        let mut document: Value = serde_json::from_str(source).expect("the document");
        let layers = document["compositions"]["main"]["layers"].as_array_mut().expect("the layers");
        layers.retain(|layer| layer["id"] == "pill");
        layers[0]["align"] = align.into();
        let main = EditDocument::read_sidecar(&document.to_string(), |_| 30.0).expect("reads").remove("main");
        let dir = project("groups");
        let tsx = to_tsx(&main.expect("the composition"), 640, 360, &engine);
        std::fs::write(dir.path().join("studio-overlay.tsx"), tsx).expect("the exported module");
        let run = pictures(dir.path(), "run", 0, 47, 4);
        for from in [16, 25] {
            let late = pictures(dir.path(), &format!("from-{from}"), from, 47, 1);
            let moved: Vec<u32> =
                (from..48).filter(|frame| run[*frame as usize] != late[(frame - from) as usize]).collect();
            assert!(moved.is_empty(), "{align}: started at frame {from}, frames {moved:?} differ from the run");
        }
    }
}
