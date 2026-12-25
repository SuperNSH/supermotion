use std::{
    path::{Path, PathBuf},
    process::Command,
};

use nsh_media::ffmpeg_binary;
use nsh_render::Gpu;
use supermotion::{RenderJob, Renderer, StillJob, render_audio, render_still};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/glossy").join(name)
}

fn scratch(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("supermotion-glossy-{name}-")).tempdir().expect("a temp dir")
}

fn require_gpu() -> bool {
    std::env::var_os("NSH_REQUIRE_GPU").is_some_and(|value| !value.is_empty())
}

pub(crate) fn have_gpu() -> bool {
    if !Gpu::lazy().available() {
        assert!(!require_gpu(), "NSH_REQUIRE_GPU is set, and this machine has no GPU adapter");
        eprintln!("skipping: no GPU adapter on this machine");
        return false;
    }
    match nsh_render::SharedGpuContext::get().and_then(|shared| shared.ganesh_available()) {
        Ok(()) => true,
        Err(message) => {
            if cfg!(target_os = "macos") {
                panic!("a Mac has a Metal device: {message}");
            }
            eprintln!("skipping: {message}");
            false
        }
    }
}

fn have_ffmpeg() -> bool {
    if Command::new(ffmpeg_binary()).arg("-version").output().map(|output| output.status.success()).unwrap_or(false) {
        true
    } else {
        eprintln!("skipping: ffmpeg is not available");
        false
    }
}

struct Still {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Still {
    fn at(&self, x: u32, y: u32) -> [u8; 4] {
        let offset = ((y * self.width + x) * 4) as usize;
        self.pixels[offset..offset + 4].try_into().expect("four bytes")
    }

    fn luma(&self, x: u32, y: u32) -> f64 {
        let [r, g, b, _] = self.at(x, y);
        0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b)
    }

    fn region_max(&self, x0: u32, y0: u32, x1: u32, y1: u32) -> f64 {
        let mut best = 0.0f64;
        for y in y0..y1 {
            for x in x0..x1 {
                best = best.max(self.luma(x, y));
            }
        }
        best
    }

    fn lit(&self, x0: u32, y0: u32, x1: u32, y1: u32, threshold: f64) -> usize {
        let mut count = 0;
        for y in y0..y1 {
            for x in x0..x1 {
                if self.luma(x, y) >= threshold {
                    count += 1;
                }
            }
        }
        count
    }

    fn edge_energy(&self, x0: u32, y0: u32, x1: u32, y1: u32) -> f64 {
        let mut sum = 0.0;
        for y in y0..y1 {
            for x in x0..x1.saturating_sub(1) {
                sum += (self.luma(x + 1, y) - self.luma(x, y)).abs();
            }
        }
        sum
    }
}

fn look(entry: &Path, frame: u32, composition: Option<&str>, renderer: Renderer) -> Result<Still, supermotion::Error> {
    let dir = scratch("still");
    let output = dir.path().join("frame.png");
    let mut job = StillJob::new(entry, &output);
    job.frame = frame;
    job.renderer = renderer;
    job.composition = composition.map(str::to_owned);
    render_still(&job)?;
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&output).expect("the still")));
    let mut reader = decoder.read_info().expect("a PNG");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a buffer size")];
    let info = reader.next_frame(&mut pixels).expect("PNG pixels");
    assert_eq!(info.color_type, png::ColorType::Rgba);
    pixels.truncate(info.buffer_size());
    Ok(Still { width: info.width, height: info.height, pixels })
}

fn still(name: &str, frame: u32) -> Result<Still, supermotion::Error> {
    look(&fixture(name), frame, None, Renderer::Cpu)
}

fn hashes(entry: &Path, workers: usize, renderer: Renderer) -> Result<Vec<String>, supermotion::Error> {
    let dir = scratch("hashes");
    let path = dir.path().join("hashes.txt");
    let mut job = RenderJob::new(entry, dir.path().join("out.mp4"));
    job.renderer = renderer;
    job.concurrency = Some(workers);
    job.frame_hashes = Some(path.clone());
    job.null_encoder = true;
    supermotion::render(&job, |_| {})?;
    Ok(std::fs::read_to_string(&path).expect("the hash file").lines().map(str::to_owned).collect())
}

#[test]
fn glossy_jelly_paints_a_shaded_three_d_body_with_clean_edges() {
    let frame = still("jelly.tsx", 0).expect("renders");
    let body = frame.at(120, 150);
    assert!(body[3] == 255, "the jelly body is opaque: {body:?}");
    assert!(body[2] > body[0] + 40, "the body keeps its blue palette: {body:?}");

    let centre = frame.luma(120, 150);
    let mut specular = (0.0f64, 0u32, 0u32);
    for y in 30..140u32 {
        for x in 30..140u32 {
            let value = frame.luma(x, y);
            if value > specular.0 {
                specular = (value, x, y);
            }
        }
    }
    assert!(
        specular.0 > centre + 40.0,
        "a studio key highlight outshines the body: highlight {} at ({}, {}), body {centre}",
        specular.0,
        specular.1,
        specular.2
    );
    assert!(
        specular.1 < 120 && specular.2 < 120,
        "the key light comes from the upper left: {:?}",
        (specular.1, specular.2)
    );

    let upper = frame.luma(84, 96);
    let lower = frame.luma(156, 186);
    assert!(upper > lower + 18.0, "the dome shades from the lit rim to the shadowed underside: {upper} vs {lower}");

    let mut edge = 120u32;
    for x in 120..240u32 {
        if frame.luma(x, 120) > 90.0 {
            edge = x;
        }
    }
    assert!((i64::from(edge) - 214).abs() <= 5, "the silhouette lands on the 0.78 radius, not {edge}");
    assert!(frame.luma(edge - 4, 120) > 110.0, "the interior stays bright one step inside the edge");
    assert!(
        frame.luma(edge + 5, 120) < 0.45 * frame.luma(edge - 4, 120),
        "the edge falls off within a few pixels: {} vs {}",
        frame.luma(edge + 5, 120),
        frame.luma(edge - 4, 120)
    );
}

#[test]
fn glossy_jelly_blends_primitives_with_a_smooth_minimum() {
    let smooth = look(&fixture("jelly_blob.tsx"), 0, Some("smooth"), Renderer::Cpu).expect("renders");
    let hard = look(&fixture("jelly_blob.tsx"), 0, Some("hard"), Renderer::Cpu).expect("renders");
    for frame in [&smooth, &hard] {
        assert!(frame.luma(84, 80) > 40.0, "the left primitive is a lit body: {}", frame.luma(84, 80));
        assert!(frame.luma(156, 80) > 40.0, "the right primitive is a lit body: {}", frame.luma(156, 80));
    }
    assert!(smooth.luma(120, 80) > 50.0, "the smooth minimum bridges the two circles: {}", smooth.luma(120, 80));
    assert!(hard.luma(120, 80) < 30.0, "without smoothness the gap stays empty: {}", hard.luma(120, 80));
}

#[test]
fn gooey_morph_frames_differ_and_keep_a_liquid_bridge() {
    let start = still("morph.tsx", 0).expect("renders");
    let middle = still("morph.tsx", 15).expect("renders");
    let end = still("morph.tsx", 30).expect("renders");
    assert_ne!(start.pixels, middle.pixels, "the mid frame is its own shape");
    assert_ne!(middle.pixels, end.pixels, "the mid frame is not the destination");
    assert_ne!(start.pixels, end.pixels, "the morph ends somewhere new");
    let covered = |frame: &Still| frame.lit(0, 0, frame.width, frame.height, 60.0);
    let (a, b, c) = (covered(&start), covered(&middle), covered(&end));
    assert!(a > 4000 && c > 4000, "both ends are solid shapes: {a} and {c}");
    assert!(b > (a.min(c) * 3) / 4, "the liquid bridge does not collapse: {b} against {} and {a}", c);
}

#[test]
fn glass_pill_paints_frosted_glass_a_coloured_rim_bleed_and_its_children() {
    let frame = still("pill.tsx", 0).expect("renders");
    let rim = frame.at(160, 48);
    assert!(rim[1] > rim[0] + 20, "the top rim carries the green light from above: {rim:?}");
    let body = frame.at(160, 106);
    assert!(body[0] > body[2] + 12, "the frosted body keeps the warm ground behind it: {body:?}");
    assert!(frame.luma(160, 106) < 150.0, "the pill stays darker than the yellow ground");
    assert!(frame.lit(60, 60, 260, 100, 200.0) > 40, "the child text paints inside the pill");
}

#[test]
fn glass_pill_keeps_its_children_audible_during_the_audio_pass() {
    if !have_ffmpeg() {
        return;
    }
    let dir = scratch("pill-audio");
    let tone = dir.path().join("tone.wav");
    let status = Command::new(ffmpeg_binary())
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:duration=1"])
        .args(["-ac", "2", "-ar", "48000", "-c:a", "pcm_s16le"])
        .arg(&tone)
        .status()
        .expect("ffmpeg runs");
    assert!(status.success(), "the tone is made");
    std::fs::write(
        dir.path().join("video.tsx"),
        r##"import { mount } from "nsh";
import { Audio, Composition, GlassPill } from "supermotion";

mount(() => (
  <Composition
    id="pill"
    width={320}
    height={160}
    fps={30}
    durationInFrames={30}
    component={() => (
      <GlassPill theme="dark" width={260} height={76} rimColor="#22c55e">
        <Audio src="tone.wav" />
      </GlassPill>
    )}
  />
));
"##,
    )
    .expect("writes the composition");
    let output = dir.path().join("out.wav");
    render_audio(&RenderJob::new(dir.path().join("video.tsx"), &output)).expect("renders the sound");
    let bytes = std::fs::read(&output).expect("the wav");
    assert!(bytes.len() > 44 + 4800 * 4, "the pill's child audio reaches the mix: {} bytes", bytes.len());
    let loud = bytes[44..].iter().filter(|byte| **byte != 0).count();
    assert!(loud > bytes[44..].len() / 8, "the mix carries the tone, not silence: {loud} non-zero bytes");
}

#[test]
fn blur_reveal_text_locks_earlier_words_first() {
    let start = still("blur.tsx", 0).expect("renders");
    let middle = still("blur.tsx", 15).expect("renders");
    let end = still("blur.tsx", 30).expect("renders");

    assert!(start.region_max(0, 0, 640, 60) < 30.0, "nothing shows before the reveal starts");
    assert!(end.region_max(0, 0, 640, 60) > 200.0, "the last frame is a crisp headline");

    let left_middle = middle.edge_energy(10, 5, 210, 52);
    let right_middle = middle.edge_energy(220, 5, 430, 52);
    assert!(
        left_middle > right_middle * 1.6,
        "the leading words lock crisp before the trailing ones: left {left_middle}, right {right_middle}"
    );

    let left_end = end.edge_energy(10, 5, 210, 52);
    let right_end = end.edge_energy(220, 5, 430, 52);
    assert!(left_end > 100.0 && right_end > 100.0, "both halves end crisp: {left_end} and {right_end}");
    assert!(
        right_end > right_middle * 1.6,
        "the trailing words sharpen as progress reaches 1: {right_middle} to {right_end}"
    );
}

#[test]
fn blur_reveal_char_mode_preserves_word_spacing_at_full_reveal() {
    let frame = still("blur_chars.tsx", 0).expect("renders");
    let mut cols_with_ink = Vec::new();
    for x in 0..frame.width {
        let mut lit = false;
        for y in 0..frame.height {
            if frame.luma(x, y) > 120.0 {
                lit = true;
                break;
            }
        }
        cols_with_ink.push(lit);
    }
    let first = cols_with_ink.iter().position(|&v| v).expect("leading ink");
    let last = cols_with_ink.iter().rposition(|&v| v).expect("trailing ink");
    let mut widest_gap = 0usize;
    let mut run = 0usize;
    for &lit in &cols_with_ink[first..=last] {
        if lit {
            widest_gap = widest_gap.max(run);
            run = 0;
        } else {
            run += 1;
        }
    }
    assert!(
        widest_gap >= 10,
        "char reveal must preserve the space between words, got widest gap {widest_gap}px (span {first}..{last})"
    );
    assert!(
        last - first >= 165,
        "char reveal must not collapse glyph advances, got span {}px ({first}..{last})",
        last - first
    );
}

#[test]
fn glossy_jelly_luminous_brand_icons_render_distinct_multi_zone_colors() {
    let frame = look(&fixture("luminous.tsx"), 0, Some("luminous-icons"), Renderer::Cpu).expect("renders");
    for tile in 0..8u32 {
        let tx = (tile % 4) * 120;
        let ty = (tile / 4) * 120;
        let lit = frame.lit(tx + 12, ty + 12, tx + 108, ty + 108, 70.0);
        assert!(lit > 900, "icon tile {tile} renders a substantial solid silhouette: {lit} lit pixels");
    }
    let gmail_left = frame.at(28, 76);
    let gmail_right_bot = frame.at(92, 86);
    assert!(gmail_left[0] > gmail_left[2] + 80, "gmail left pillar is vivid red: {gmail_left:?}");
    assert!(gmail_right_bot[2] > gmail_right_bot[0] + 50, "gmail bottom-right leg is blue: {gmail_right_bot:?}");

    let drive_top = frame.at(180, 46);
    let drive_right = frame.at(206, 86);
    assert!(drive_top[1] > drive_top[0] + 40, "drive top ribbon is green: {drive_top:?}");
    assert!(drive_right[0] > 180 && drive_right[1] > 150, "drive right ribbon is yellow: {drive_right:?}");
}

#[test]
fn gooey_morph_marble_style_forms_a_glossy_orb_and_is_deterministic() {
    let entry = fixture("luminous.tsx");
    let start = look(&entry, 0, Some("marble-morph"), Renderer::Cpu).expect("start");
    let mid = look(&entry, 5, Some("marble-morph"), Renderer::Cpu).expect("mid");
    let end = look(&entry, 10, Some("marble-morph"), Renderer::Cpu).expect("end");
    assert_ne!(start.pixels, mid.pixels);
    assert_ne!(mid.pixels, end.pixels);
    assert_ne!(start.pixels, end.pixels);
    let orb_centre = mid.luma(120, 120);
    assert!(orb_centre > 90.0, "marble morph fills the center with a lit spherical orb: {orb_centre}");

    let pill = look(&entry, 0, Some("chromatic-pill"), Renderer::Cpu).expect("pill");
    let top_center = pill.luma(180, 37);
    let top_edge = pill.luma(68, 37);
    assert!(
        top_center > top_edge + 25.0,
        "chromatic pill rim concentrates specular reflection near center: {top_center} vs {top_edge}"
    );

    let dir_a = scratch("marble-1t");
    let dir_b = scratch("marble-4t");
    let mut job_1 = RenderJob::new(&entry, dir_a.path().join("out.mp4"));
    job_1.composition = Some("marble-morph".to_owned());
    job_1.renderer = Renderer::Cpu;
    job_1.concurrency = Some(1);
    job_1.frame_hashes = Some(dir_a.path().join("h.txt"));
    job_1.null_encoder = true;
    supermotion::render(&job_1, |_| {}).expect("1T marble");

    let mut job_4 = RenderJob::new(&entry, dir_b.path().join("out.mp4"));
    job_4.composition = Some("marble-morph".to_owned());
    job_4.renderer = Renderer::Cpu;
    job_4.concurrency = Some(4);
    job_4.frame_hashes = Some(dir_b.path().join("h.txt"));
    job_4.null_encoder = true;
    supermotion::render(&job_4, |_| {}).expect("4T marble");

    assert_eq!(
        std::fs::read_to_string(dir_a.path().join("h.txt")).expect("h1"),
        std::fs::read_to_string(dir_b.path().join("h.txt")).expect("h4"),
        "marble morph must be bit-identical across worker counts"
    );
}

#[test]
fn the_glossy_scene_is_bit_identical_for_any_worker_count() {
    let entry = fixture("scene.tsx");
    let cpu_1 = hashes(&entry, 1, Renderer::Cpu).expect("cpu 1T");
    let cpu_4 = hashes(&entry, 4, Renderer::Cpu).expect("cpu 4T");
    assert_eq!(cpu_1.len(), 9);
    assert_eq!(cpu_1, cpu_4, "CPU 1T and 4T must be bit-identical");
    assert_ne!(cpu_1[0], cpu_1[8], "the scene animates across its frames");

    if have_gpu() {
        let gpu_1 = hashes(&entry, 1, Renderer::Gpu).expect("gpu 1T");
        let gpu_4 = hashes(&entry, 4, Renderer::Gpu).expect("gpu 4T");
        assert_eq!(gpu_1, gpu_4, "GPU 1T and 4T must be bit-identical");
        assert_eq!(gpu_1.len(), 9);
    }
}
