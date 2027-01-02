use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::BufReader,
    path::{Path, PathBuf},
    process::Command,
};

use nsh_media::ffmpeg_binary;
use serde_json::json;

const ENTRY_TSX: &str = r####"import { AbsoluteFill, Composition, Img, gridSim, useBake, useCurrentFrame, useVideoConfig, type BakeSpec } from "supermotion";
import { mount } from "nsh";

type Props = { rule: "life" | "ripple" | "reaction-diffusion" | "smoke" };

function specFor(props: Props): BakeSpec {
  if (props.rule === "life") {
    return gridSim({
      rule: "life",
      width: 384,
      height: 384,
      seed: "track-3c-life",
      colors: ["#000000", "#ffffff"],
      start: { density: 0.35 },
      obstacles: [{ radius: 18, path: [{ frame: 0, position: [64, 64] }, { frame: 9, position: [320, 320] }] }],
    });
  }
  if (props.rule === "ripple") {
    return gridSim({
      rule: "ripple",
      width: 128,
      height: 128,
      seed: "track-3c-ripple",
      colors: ["#081420", "#eef7ff"],
      start: { circles: [[64, 64, 10]] },
      drops: { rate: 12, strength: 0.8 },
      obstacles: [{ radius: 8, path: [{ frame: 0, position: [24, 64] }, { frame: 11, position: [104, 64] }] }],
    });
  }
  if (props.rule === "reaction-diffusion") {
    return gridSim({
      rule: "reaction-diffusion",
      width: 128,
      height: 128,
      colors: ["#101018", "#f4d068"],
      start: { circles: [[64, 64, 12]] },
      obstacles: [{ radius: 6, path: [{ frame: 0, position: [30, 36] }, { frame: 11, position: [96, 92] }] }],
    });
  }
  return gridSim({
    rule: "smoke",
    width: 128,
    height: 128,
    stepsPerFrame: 2,
    iterations: 16,
    colors: ["#050608", "#ffffff"],
    obstacles: [
      { radius: 8, emit: 1, path: [{ frame: 0, position: [64, 104] }] },
      { radius: 12, path: [{ frame: 0, position: [64, 62] }] },
    ],
  });
}

function GridScene(_: Props) {
  const bake = useBake("grid");
  const frame = useCurrentFrame();
  const { width, height } = useVideoConfig();
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Img src={bake.image("grid", frame())} style={{ width, height }} />
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition
    id="grid"
    width={128}
    height={128}
    fps={30}
    durationInFrames={12}
    component={GridScene}
    bakes={(props: Props) => ({ grid: specFor(props) })}
  />
));
"####;

fn write_entry(dir: &Path) -> PathBuf {
    let entry = dir.join("track_3c_grid.tsx");
    fs::write(&entry, ENTRY_TSX).expect("write test entry");
    entry
}

fn read_png_rgba(path: &Path) -> Vec<u8> {
    let mut reader =
        png::Decoder::new(BufReader::new(File::open(path).expect("open still"))).read_info().expect("png header");
    let mut pixels = vec![0u8; reader.output_buffer_size().expect("png buffer size")];
    let info = reader.next_frame(&mut pixels).expect("png frame");
    pixels.truncate(info.buffer_size());
    pixels
}

fn psnr(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let mse = a
        .iter()
        .zip(b)
        .map(|(&x, &y)| {
            let d = f64::from(x) - f64::from(y);
            d * d
        })
        .sum::<f64>()
        / a.len() as f64;
    if mse == 0.0 { f64::INFINITY } else { 10.0 * (255.0 * 255.0 / mse).log10() }
}

fn ssim(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let n = a.len() as f64;
    let mean_a = a.iter().map(|&v| f64::from(v)).sum::<f64>() / n;
    let mean_b = b.iter().map(|&v| f64::from(v)).sum::<f64>() / n;
    let mut var_a = 0.0;
    let mut var_b = 0.0;
    let mut cov = 0.0;
    for (&x, &y) in a.iter().zip(b) {
        let da = f64::from(x) - mean_a;
        let db = f64::from(y) - mean_b;
        var_a += da * da;
        var_b += db * db;
        cov += da * db;
    }
    var_a /= n;
    var_b /= n;
    cov /= n;
    let c1 = (0.01 * 255.0f64).powi(2);
    let c2 = (0.03 * 255.0f64).powi(2);
    ((2.0 * mean_a * mean_b + c1) * (2.0 * cov + c2))
        / ((mean_a * mean_a + mean_b * mean_b + c1) * (var_a + var_b + c2))
}

fn bake_files(cache: &Path) -> BTreeSet<String> {
    let dir = cache.join("bakes");
    let Ok(entries) = fs::read_dir(&dir) else {
        return BTreeSet::new();
    };
    entries
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            if path.extension().and_then(|e| e.to_str()) == Some("smbake") {
                path.file_name().and_then(|n| n.to_str()).map(str::to_owned)
            } else {
                None
            }
        })
        .collect()
}

fn read_single_bake_bytes(cache: &Path) -> Vec<u8> {
    let names = bake_files(cache);
    assert_eq!(names.len(), 1, "expected exactly 1 .smbake in {}", cache.display());
    let name = names.into_iter().next().expect("bake name");
    fs::read(cache.join("bakes").join(name)).expect("read .smbake")
}

fn has_hardware_gpu() -> bool {
    // why: the GPU renderer needs Metal or Vulkan, and a Windows runner has only a Dx12 adapter.
    let ready = nsh_render::SharedGpuContext::get().and_then(|shared| shared.ganesh_available());
    let required =
        cfg!(target_os = "macos") || std::env::var_os("NSH_REQUIRE_GPU").is_some_and(|value| !value.is_empty());
    assert!(ready.is_ok() || !required, "expected a GPU for the GPU renderer: {ready:?}");
    ready.is_ok()
}

fn run_still(entry: &Path, cache: &Path, out: &Path, rule: &str, renderer: &str) {
    let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .env("SUPERMOTION_CACHE", cache)
        .args([
            "still",
            entry.to_str().expect("entry utf8"),
            "-o",
            out.to_str().expect("out utf8"),
            "--frame",
            "11",
            "--props",
            &json!({ "rule": rule }).to_string(),
            "--renderer",
            renderer,
        ])
        .output()
        .expect("run supermotion still");
    assert!(
        output.status.success(),
        "supermotion still ({rule}, {renderer}) failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn cpu_grid_sim_is_bit_identical_across_worker_counts() {
    if Command::new(ffmpeg_binary()).arg("-version").output().is_err() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let entry = write_entry(dir.path());
    for rule in ["life", "ripple", "reaction-diffusion", "smoke"] {
        let render_hashes = |tag: &str, workers: &str| -> Vec<String> {
            let cache = dir.path().join(format!("cache-{rule}-{tag}"));
            let video = dir.path().join(format!("{rule}-{tag}.mp4"));
            let hashes = dir.path().join(format!("{rule}-{tag}.txt"));
            let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
                .env("SUPERMOTION_CACHE", &cache)
                .args([
                    "render",
                    entry.to_str().expect("entry utf8"),
                    "-o",
                    video.to_str().expect("video utf8"),
                    "--frames",
                    "0-9",
                    "--props",
                    &json!({ "rule": rule }).to_string(),
                    "--renderer",
                    "cpu",
                    "--hardware",
                    "software",
                    "--concurrency",
                    workers,
                    "--frame-hashes",
                    hashes.to_str().expect("hashes utf8"),
                ])
                .output()
                .expect("run supermotion render");
            assert!(
                output.status.success(),
                "supermotion render ({rule}, {workers}) failed:\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            fs::read_to_string(&hashes).expect("read hashes").lines().map(str::to_owned).collect()
        };
        let one = render_hashes("c1", "1");
        let four = render_hashes("c4", "4");
        assert_eq!(one.len(), 10, "{rule}: expected 10 frame hashes");
        assert_eq!(one, four, "{rule}: CPU gridSim must be bit-identical across worker counts");
    }
}

#[test]
fn gpu_grid_sim_uses_backend_cache_key_and_matches_cpu_parity() {
    if !has_hardware_gpu() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let entry = write_entry(dir.path());

    let shared_life_cache = dir.path().join("cache-shared-life");
    let fresh_gpu_life_cache = dir.path().join("cache-fresh-gpu-life");
    let cpu_life_out = dir.path().join("life-cpu.png");
    let gpu_life_out = dir.path().join("life-gpu.png");
    let gpu_life_fresh_out = dir.path().join("life-gpu-fresh.png");
    run_still(&entry, &shared_life_cache, &cpu_life_out, "life", "cpu");
    let life_cpu_bakes = bake_files(&shared_life_cache);
    assert_eq!(life_cpu_bakes.len(), 1);
    run_still(&entry, &shared_life_cache, &gpu_life_out, "life", "gpu");
    let life_gpu_bakes = bake_files(&shared_life_cache);
    assert_eq!(life_cpu_bakes, life_gpu_bakes, "life rule must share its CPU bake key under GPU rendering");
    run_still(&entry, &fresh_gpu_life_cache, &gpu_life_fresh_out, "life", "gpu");
    assert_eq!(
        read_single_bake_bytes(&shared_life_cache),
        read_single_bake_bytes(&fresh_gpu_life_cache),
        "life rule must produce bit-identical .smbake bytes under --renderer gpu"
    );

    for rule in ["ripple", "reaction-diffusion", "smoke"] {
        let shared_cache = dir.path().join(format!("cache-shared-{rule}"));
        let cpu_out = dir.path().join(format!("{rule}-cpu.png"));
        let gpu_a_out = dir.path().join(format!("{rule}-gpu-a.png"));
        run_still(&entry, &shared_cache, &cpu_out, rule, "cpu");
        let bakes_after_cpu = bake_files(&shared_cache);
        assert_eq!(bakes_after_cpu.len(), 1, "{rule}: expected 1 CPU .smbake");

        run_still(&entry, &shared_cache, &gpu_a_out, rule, "gpu");
        let bakes_after_gpu = bake_files(&shared_cache);
        assert_eq!(
            bakes_after_gpu.len(),
            2,
            "{rule}: expected distinct backend-keyed .smbake after --renderer gpu (had {bakes_after_cpu:?}, now {bakes_after_gpu:?})"
        );

        let fresh_gpu_cache = dir.path().join(format!("cache-fresh-gpu-{rule}"));
        let gpu_b_out = dir.path().join(format!("{rule}-gpu-b.png"));
        run_still(&entry, &fresh_gpu_cache, &gpu_b_out, rule, "gpu");

        let cpu_rgba = read_png_rgba(&cpu_out);
        let gpu_a_rgba = read_png_rgba(&gpu_a_out);
        let gpu_b_rgba = read_png_rgba(&gpu_b_out);
        assert_eq!(gpu_a_rgba, gpu_b_rgba, "{rule}: GPU compute bake must be deterministic");

        let db = psnr(&cpu_rgba, &gpu_a_rgba);
        let sim = ssim(&cpu_rgba, &gpu_a_rgba);
        assert!(db >= 35.0, "{rule}: GPU compute vs CPU PSNR too low ({db:.2} dB)");
        assert!(sim >= 0.99, "{rule}: GPU compute vs CPU SSIM too low ({sim:.5})");
    }
}

#[test]
fn env_grid_gpu_does_not_override_cpu_renderer() {
    let dir = tempfile::tempdir().expect("tempdir");
    let entry = write_entry(dir.path());
    let plain_cpu_cache = dir.path().join("plain-cpu");
    let env_cpu_cache = dir.path().join("env-cpu");
    let plain_out = dir.path().join("plain.png");
    let env_out = dir.path().join("env.png");

    run_still(&entry, &plain_cpu_cache, &plain_out, "ripple", "cpu");

    let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .env("SUPERMOTION_CACHE", &env_cpu_cache)
        .env("SUPERMOTION_GRID_GPU", "1")
        .args([
            "still",
            entry.to_str().expect("entry utf8"),
            "-o",
            env_out.to_str().expect("out utf8"),
            "--frame",
            "11",
            "--props",
            &json!({ "rule": "ripple" }).to_string(),
            "--renderer",
            "cpu",
        ])
        .output()
        .expect("run supermotion still");
    assert!(
        output.status.success(),
        "supermotion still (ripple, cpu with SUPERMOTION_GRID_GPU=1) failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(bake_files(&plain_cpu_cache), bake_files(&env_cpu_cache));
    assert_eq!(read_single_bake_bytes(&plain_cpu_cache), read_single_bake_bytes(&env_cpu_cache));
    assert_eq!(read_png_rgba(&plain_out), read_png_rgba(&env_out));
}
