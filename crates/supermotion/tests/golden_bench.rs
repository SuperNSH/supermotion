use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::Command,
};

use nsh_media::{ffmpeg_binary, ffprobe_binary};
use serde_json::Value;
use supermotion::{FrameRange, FramesJob, RenderJob, Renderer, render, render_frames};

const PARITY_PSNR_DB: f64 = 40.0;
const PARITY_SSIM: f64 = 0.995;

const FALLBACK_MARKERS: [&str; 8] = [
    "falling back",
    "fallback",
    "skipped cpu software gpu",
    "repeating whole frame",
    "direct nvenc skipped",
    "direct nvenc probe failed",
    "direct nvenc init failed",
    "gpu path tracing fallback",
];

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_supermotion")
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().expect("repo root")
}

fn bench_scene(name: &str) -> PathBuf {
    let path = repo_root().join("bench/scenes").join(name);
    assert!(path.is_file(), "expected benchmark scene at {}", path.display());
    path
}

fn showcase_scene(name: &str) -> PathBuf {
    let path = repo_root().join("examples/showcase").join(name);
    assert!(path.is_file(), "expected showcase scene at {}", path.display());
    path
}

fn scratch(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("supermotion-golden-{name}-")).tempdir().expect("temp dir")
}

fn env_flag(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|value| !value.is_empty() && value != "0")
}

fn have_ffmpeg(test_name: &str) -> bool {
    let ffmpeg_ok =
        Command::new(ffmpeg_binary()).arg("-version").output().map(|out| out.status.success()).unwrap_or(false);
    let ffprobe_ok =
        Command::new(ffprobe_binary()).arg("-version").output().map(|out| out.status.success()).unwrap_or(false);
    if ffmpeg_ok && ffprobe_ok {
        return true;
    }
    let missing = match (ffmpeg_ok, ffprobe_ok) {
        (false, false) => "ffmpeg and ffprobe",
        (false, true) => "ffmpeg",
        (true, false) => "ffprobe",
        (true, true) => unreachable!(),
    };
    let required = env_flag("NSH_REQUIRE_FFMPEG");
    assert!(!required, "{test_name}: NSH_REQUIRE_FFMPEG is set, but {missing} is unavailable");
    eprintln!("SKIP {test_name}: {missing} unavailable (set NSH_REQUIRE_FFMPEG=1 to fail instead of skipping)");
    false
}

fn have_gpu(test_name: &str) -> bool {
    let ready = nsh_render::SharedGpuContext::get().and_then(|shared| shared.ganesh_available());
    let required = cfg!(target_os = "macos") || env_flag("NSH_REQUIRE_GPU");
    if let Err(err) = &ready {
        assert!(
            !required,
            "{test_name}: GPU required on this host (macOS or NSH_REQUIRE_GPU=1), but GPU init failed: {err:?}"
        );
        eprintln!("SKIP {test_name}: GPU unavailable ({err:?}); set NSH_REQUIRE_GPU=1 to fail instead of skipping");
        return false;
    }
    true
}

fn parse_ffprobe_rate(value: Option<&Value>) -> Option<f64> {
    let text = value?.as_str()?.trim();
    if text.is_empty() {
        return None;
    }
    let rate = if let Some((num_s, den_s)) = text.split_once('/') {
        let num: f64 = num_s.parse().ok()?;
        let den: f64 = den_s.parse().ok()?;
        if den <= 0.0 {
            return None;
        }
        num / den
    } else {
        text.parse().ok()?
    };
    if rate.is_finite() && rate > 0.0 { Some(rate) } else { None }
}

fn parse_ndjson_result(stdout: &[u8]) -> Value {
    let text = String::from_utf8_lossy(stdout);
    text.lines()
        .map(str::trim)
        .filter(|line| line.starts_with('{'))
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .rfind(|obj| obj.get("type").and_then(Value::as_str) == Some("result"))
        .expect("result JSON line on stdout")
}

fn assert_ffprobe_mp4(
    mp4: &Path,
    expected_w: u64,
    expected_h: u64,
    expected_frames: u64,
    expected_fps: f64,
    expect_audio: bool,
) {
    let output = Command::new(ffprobe_binary())
        .args(["-v", "error", "-show_streams", "-show_format", "-of", "json"])
        .arg(mp4)
        .output()
        .expect("ffprobe executes");
    assert!(
        output.status.success(),
        "ffprobe failed on {}: {}",
        mp4.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    let probe: Value = serde_json::from_slice(&output.stdout).expect("valid ffprobe JSON");
    let streams = probe.get("streams").and_then(Value::as_array).expect("streams array");
    let video =
        streams.iter().find(|s| s.get("codec_type").and_then(Value::as_str) == Some("video")).expect("video stream");

    assert_eq!(video.get("width").and_then(Value::as_u64), Some(expected_w));
    assert_eq!(video.get("height").and_then(Value::as_u64), Some(expected_h));
    assert!(video.get("codec_name").and_then(Value::as_str).is_some_and(|c| !c.is_empty()));
    assert!(video.get("pix_fmt").and_then(Value::as_str).is_some_and(|p| !p.is_empty()));

    let nb = video
        .get("nb_frames")
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<u64>().ok())
        .expect("video stream nb_frames");
    assert_eq!(nb, expected_frames);

    let fps = parse_ffprobe_rate(video.get("avg_frame_rate"))
        .or_else(|| parse_ffprobe_rate(video.get("r_frame_rate")))
        .expect("video stream frame rate");
    assert!((fps - expected_fps).abs() <= (expected_fps * 0.01).max(0.25), "expected fps ~{expected_fps}, got {fps}");

    let format = probe.get("format").expect("format object");
    let duration = video
        .get("duration")
        .or_else(|| format.get("duration"))
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0);
    assert!(duration > 0.0, "expected positive duration, got {duration}");

    let bitrate = video
        .get("bit_rate")
        .or_else(|| format.get("bit_rate"))
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    assert!(bitrate > 0, "expected positive bitrate, got {bitrate}");

    let size = format.get("size").and_then(Value::as_str).and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    assert!(size > 0, "expected positive format size");

    if expect_audio {
        let audio = streams
            .iter()
            .find(|s| s.get("codec_type").and_then(Value::as_str) == Some("audio"))
            .expect("audio stream");
        assert!(audio.get("codec_name").and_then(Value::as_str).is_some_and(|c| !c.is_empty()));
        let channels = audio.get("channels").and_then(Value::as_u64).unwrap_or(0);
        assert!(channels > 0, "expected audio channels > 0");
    }
}

fn assert_timings_schema(timings: &Value, expected_frames: u64, expected_renderer: Option<&str>) {
    for key in ["bundle_ms", "audio_ms", "audio_prepass_ms", "step_ms", "paint_ms", "encode_ms", "total_ms", "fps"] {
        let val = timings.get(key).and_then(Value::as_f64).unwrap_or_else(|| panic!("missing numeric {key}"));
        assert!(val.is_finite() && val >= 0.0, "invalid {key}: {val}");
    }
    assert!(timings["fps"].as_f64().unwrap() > 0.0);
    assert!(timings["total_ms"].as_f64().unwrap() > 0.0);
    assert_eq!(timings.get("frames").and_then(Value::as_u64), Some(expected_frames));
    assert!(timings.get("zero_copy_frames").and_then(Value::as_u64).is_some());
    assert!(timings.get("vram_bytes").and_then(Value::as_u64).is_some());
    assert!(timings.get("size_bytes").and_then(Value::as_u64).is_some_and(|s| s > 0));
    let renderer_used = timings.get("renderer_used").and_then(Value::as_str).expect("renderer_used string");
    assert!(matches!(renderer_used, "cpu" | "gpu"), "unexpected renderer_used: {renderer_used}");
    if let Some(expected) = expected_renderer {
        assert_eq!(renderer_used, expected);
    }
    assert!(timings.get("gpu_adapter").is_some());
    assert!(timings.get("encoder_used").and_then(Value::as_str).is_some_and(|e| !e.is_empty()));
    let warnings = timings.get("warnings").and_then(Value::as_array).expect("warnings array");
    for warning in warnings {
        let text = warning.as_str().unwrap_or_default().to_ascii_lowercase();
        for marker in FALLBACK_MARKERS {
            assert!(!text.contains(marker), "unexpected fallback warning: {warning}");
        }
    }
}

fn frame_hashes(
    entry: &Path,
    composition: &str,
    renderer: Renderer,
    workers: usize,
    end_frame: u32,
    dir: &Path,
) -> Vec<String> {
    let hashes = dir.join(format!("{composition}-{renderer:?}-{workers}.txt"));
    let out = dir.join(format!("{composition}-{renderer:?}-{workers}.mp4"));
    let mut job = RenderJob::new(entry, &out);
    job.composition = Some(composition.to_owned());
    job.frames = Some(FrameRange::new(0, end_frame).expect("frame range").into());
    job.renderer = renderer;
    job.concurrency = Some(workers);
    job.frame_hashes = Some(hashes.clone());
    job.null_encoder = true;
    render(&job, |_| {}).expect("render succeeds");
    std::fs::read_to_string(&hashes).expect("frame hashes file").lines().map(str::to_owned).collect()
}

fn png_frames(
    entry: &Path,
    composition: &str,
    renderer: Renderer,
    end_frame: u32,
    dir: &Path,
) -> Vec<(u32, u32, Vec<u8>)> {
    let out = dir.join(format!("{composition}-{renderer:?}-frames"));
    let mut job = FramesJob::new(entry, &out);
    job.composition = Some(composition.to_owned());
    job.frames = Some(FrameRange::new(0, end_frame).expect("frame range").into());
    job.renderer = renderer;
    render_frames(&job, |_| {}).expect("render_frames succeeds");
    let mut files: Vec<PathBuf> =
        std::fs::read_dir(&out).expect("frames dir").map(|e| e.expect("dir entry").path()).collect();
    files.sort();
    files
        .iter()
        .map(|path| {
            let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).expect("png file")));
            let mut reader = decoder.read_info().expect("png info");
            let mut rgba = vec![0; reader.output_buffer_size().expect("buffer size")];
            let info = reader.next_frame(&mut rgba).expect("png frame");
            rgba.truncate(info.buffer_size());
            (info.width, info.height, rgba)
        })
        .collect()
}

fn psnr(a: &[u8], b: &[u8]) -> f64 {
    let squared: f64 = a.iter().zip(b).map(|(&x, &y)| (f64::from(x) - f64::from(y)).powi(2)).sum();
    let mse = squared / a.len() as f64;
    if mse == 0.0 { f64::INFINITY } else { 10.0 * (255.0 * 255.0 / mse).log10() }
}

fn ssim(a: &[u8], b: &[u8], width: usize, height: usize, channels: usize) -> f64 {
    let luma = |p: &[u8]| 0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]);
    let (c1, c2) = ((0.01f64 * 255.0).powi(2), (0.03f64 * 255.0).powi(2));
    let (mut total, mut windows) = (0.0, 0.0);
    for wy in (0..height.saturating_sub(7)).step_by(8) {
        for wx in (0..width.saturating_sub(7)).step_by(8) {
            let at = |i: usize| ((wy + i / 8) * width + wx + i % 8) * channels;
            let xs: Vec<f64> = (0..64).map(|i| luma(&a[at(i)..at(i) + 3])).collect();
            let ys: Vec<f64> = (0..64).map(|i| luma(&b[at(i)..at(i) + 3])).collect();
            let (mx, my) = (xs.iter().sum::<f64>() / 64.0, ys.iter().sum::<f64>() / 64.0);
            let vx = xs.iter().map(|x| (x - mx).powi(2)).sum::<f64>() / 63.0;
            let vy = ys.iter().map(|y| (y - my).powi(2)).sum::<f64>() / 63.0;
            let cov = xs.iter().zip(&ys).map(|(x, y)| (x - mx) * (y - my)).sum::<f64>() / 63.0;
            total += ((2.0 * mx * my + c1) * (2.0 * cov + c2)) / ((mx * mx + my * my + c1) * (vx + vy + c2));
            windows += 1.0;
        }
    }
    total / windows
}

#[test]
fn timings_and_json_schema_and_ffprobe_on_stress_scene() {
    let test_name = "timings_and_json_schema_and_ffprobe_on_stress_scene";
    if !have_ffmpeg(test_name) {
        return;
    }
    let dir = scratch("timings-stress");
    let mp4 = dir.path().join("stress.mp4");
    let timings_path = dir.path().join("timings.json");
    let renderer = if have_gpu(test_name) { "gpu" } else { "cpu" };
    let output = Command::new(binary())
        .args(["render"])
        .arg(bench_scene("stress.tsx"))
        .args(["--composition", "stress", "--frames", "0-5", "--renderer", renderer, "-o"])
        .arg(&mp4)
        .arg("--timings")
        .arg(&timings_path)
        .arg("--json")
        .output()
        .expect("supermotion runs");
    assert!(
        output.status.success(),
        "supermotion failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let timings: Value =
        serde_json::from_slice(&std::fs::read(&timings_path).expect("timings json")).expect("valid timings json");
    assert_timings_schema(&timings, 6, Some(renderer));
    assert!(timings["audio_ms"].as_f64().unwrap() > 0.0, "expected audio_ms > 0 on stress.tsx");
    if renderer == "gpu" {
        assert!(timings["vram_bytes"].as_u64().unwrap() > 0, "expected vram_bytes > 0 on GPU");
        assert!(timings["gpu_adapter"].as_str().is_some_and(|s| !s.is_empty()));
    }

    let result = parse_ndjson_result(&output.stdout);
    assert_eq!(result.get("command").and_then(Value::as_str), Some("render"));
    assert_eq!(result.get("frames").and_then(Value::as_u64), Some(6));
    assert_eq!(result.get("renderer_used").and_then(Value::as_str), Some(renderer));
    assert!(result.get("encoder_used").and_then(Value::as_str).is_some_and(|e| !e.is_empty()));
    assert!(result.get("size_bytes").and_then(Value::as_u64).is_some_and(|s| s > 0));
    assert!(result.get("vram_bytes").and_then(Value::as_u64).is_some());
    assert!(result.get("warnings").and_then(Value::as_array).is_some());

    assert_ffprobe_mp4(&mp4, 1920, 1080, 6, 30.0, true);
}

#[test]
fn cpu_determinism_1t_vs_4t_on_simple_and_stress() {
    let dir = scratch("cpu-determinism");
    let simple = bench_scene("simple.tsx");
    let s1 = frame_hashes(&simple, "simple", Renderer::Cpu, 1, 9, dir.path());
    let s4 = frame_hashes(&simple, "simple", Renderer::Cpu, 4, 9, dir.path());
    assert_eq!(s1.len(), 10);
    assert_eq!(s1, s4);
    let simple_unique: BTreeSet<&str> = s1.iter().map(|line| &line[6..]).collect();
    assert_eq!(simple_unique.len(), 10);

    let stress = bench_scene("stress.tsx");
    let t1 = frame_hashes(&stress, "stress", Renderer::Cpu, 1, 3, dir.path());
    let t4 = frame_hashes(&stress, "stress", Renderer::Cpu, 4, 3, dir.path());
    assert_eq!(t1.len(), 4);
    assert_eq!(t1, t4);
    let stress_unique: BTreeSet<&str> = t1.iter().map(|line| &line[6..]).collect();
    assert_eq!(stress_unique.len(), 4);
}

#[test]
fn gpu_vs_cpu_golden_parity_on_simple_and_stress() {
    if !have_gpu("gpu_vs_cpu_golden_parity_on_simple_and_stress") {
        return;
    }
    let dir = scratch("gpu-parity");
    for (file, comp, end_frame) in [("simple.tsx", "simple", 5), ("stress.tsx", "stress", 3)] {
        let entry = bench_scene(file);
        let cpu = png_frames(&entry, comp, Renderer::Cpu, end_frame, dir.path());
        let gpu = png_frames(&entry, comp, Renderer::Gpu, end_frame, dir.path());
        assert_eq!(cpu.len(), (end_frame + 1) as usize);
        assert_eq!(cpu.len(), gpu.len());
        for (idx, ((w, h, a), (_, _, b))) in cpu.iter().zip(&gpu).enumerate() {
            let channels = a.len() / (*w as usize * *h as usize);
            let db = psnr(a, b);
            let sim = ssim(a, b, *w as usize, *h as usize, channels);
            assert!(
                db >= PARITY_PSNR_DB && sim >= PARITY_SSIM,
                "{comp} frame {idx}: PSNR {db:.2} dB (< {PARITY_PSNR_DB}), SSIM {sim:.5} (< {PARITY_SSIM})"
            );
        }
    }
}

#[test]
fn gpu_determinism_1t_vs_4t_on_stress() {
    if !have_gpu("gpu_determinism_1t_vs_4t_on_stress") {
        return;
    }
    let dir = scratch("gpu-determinism");
    let stress = bench_scene("stress.tsx");
    let g1 = frame_hashes(&stress, "stress", Renderer::Gpu, 1, 5, dir.path());
    let g4 = frame_hashes(&stress, "stress", Renderer::Gpu, 4, 5, dir.path());
    assert_eq!(g1.len(), 6);
    assert_eq!(g1, g4);
}

#[test]
fn fourk_scene_determinism_and_ffprobe() {
    let test_name = "fourk_scene_determinism_and_ffprobe";
    if !have_ffmpeg(test_name) {
        return;
    }
    let dir = scratch("fourk");
    let entry = bench_scene("4k.tsx");

    let c1 = frame_hashes(&entry, "fourk", Renderer::Cpu, 1, 2, dir.path());
    let c4 = frame_hashes(&entry, "fourk", Renderer::Cpu, 4, 2, dir.path());
    assert_eq!(c1.len(), 3);
    assert_eq!(c1, c4);

    let renderer = if have_gpu(test_name) {
        let g1 = frame_hashes(&entry, "fourk", Renderer::Gpu, 1, 2, dir.path());
        let g4 = frame_hashes(&entry, "fourk", Renderer::Gpu, 4, 2, dir.path());
        assert_eq!(g1.len(), 3);
        assert_eq!(g1, g4);
        "gpu"
    } else {
        "cpu"
    };

    let mp4 = dir.path().join("4k.mp4");
    let timings_path = dir.path().join("4k-timings.json");
    let output = Command::new(binary())
        .args(["render"])
        .arg(&entry)
        .args(["--composition", "fourk", "--frames", "0-2", "--renderer", renderer, "-o"])
        .arg(&mp4)
        .arg("--timings")
        .arg(&timings_path)
        .arg("--json")
        .output()
        .expect("supermotion runs");
    assert!(
        output.status.success(),
        "4k render failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let timings: Value =
        serde_json::from_slice(&std::fs::read(&timings_path).expect("timings json")).expect("valid timings json");
    assert_timings_schema(&timings, 3, Some(renderer));
    assert_ffprobe_mp4(&mp4, 3840, 2160, 3, 30.0, false);
}

#[test]
fn oil_painting_cpu_determinism_1t_vs_4t() {
    let dir = scratch("oil-painting-cpu-determinism");
    let entry = showcase_scene("oil-painting.tsx");
    let c1 = frame_hashes(&entry, "oil-painting", Renderer::Cpu, 1, 3, dir.path());
    let c4 = frame_hashes(&entry, "oil-painting", Renderer::Cpu, 4, 3, dir.path());
    assert_eq!(c1.len(), 4);
    assert_eq!(c1, c4, "oil-painting CPU 1T vs 4T frame hashes diverged");
}

#[test]
#[ignore = "oil-painting GPU 1T vs 4T diverges on frame 0 (pending GPU artistic shader/surface determinism fix)"]
fn oil_painting_gpu_determinism_1t_vs_4t() {
    if !have_gpu("oil_painting_gpu_determinism_1t_vs_4t") {
        return;
    }
    let dir = scratch("oil-painting-gpu-determinism");
    let entry = showcase_scene("oil-painting.tsx");
    let g1 = frame_hashes(&entry, "oil-painting", Renderer::Gpu, 1, 3, dir.path());
    let g4 = frame_hashes(&entry, "oil-painting", Renderer::Gpu, 4, 3, dir.path());
    assert_eq!(g1.len(), 4);
    assert_eq!(g1, g4, "oil-painting GPU 1T vs 4T frame hashes diverged");
}

#[test]
fn showcase_scenes_validate() {
    let test_name = "showcase_scenes_validate";
    if !have_ffmpeg(test_name) || !have_gpu(test_name) {
        return;
    }
    for (filename, comp) in [
        ("ripples.tsx", "ripples"),
        ("sakura.tsx", "sakura"),
        ("mecha.tsx", "mecha"),
        ("oil-painting.tsx", "oil-painting"),
    ] {
        let entry = showcase_scene(filename);
        let dir = scratch(&format!("showcase-{comp}"));
        let mp4 = dir.path().join(format!("{comp}.mp4"));
        let timings_path = dir.path().join(format!("{comp}-timings.json"));
        let output = Command::new(binary())
            .args(["render"])
            .arg(&entry)
            .args(["--composition", comp, "--frames", "0-2", "--renderer", "gpu", "-o"])
            .arg(&mp4)
            .arg("--timings")
            .arg(&timings_path)
            .arg("--json")
            .output()
            .expect("supermotion runs");
        assert!(
            output.status.success(),
            "showcase {comp} failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let timings: Value =
            serde_json::from_slice(&std::fs::read(&timings_path).expect("timings json")).expect("valid timings json");
        assert_timings_schema(&timings, 3, Some("gpu"));
        assert_ffprobe_mp4(&mp4, 1920, 1080, 3, 30.0, false);
    }
}
