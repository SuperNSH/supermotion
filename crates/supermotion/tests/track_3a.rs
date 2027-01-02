use std::{collections::BTreeMap, fs, path::Path, process::Command};

use nsh_core::{Points, Size};
use nsh_render::{FontRegistry, Painter, SkiaTextEngine};
use nsh_scene::Scene;
use supermotion::{Cancel, Driver, Extensions, RenderJob, Renderer, render};

fn write_minimal_app(dir: &Path, filename: &str, source: &str) -> std::path::PathBuf {
    fs::write(dir.join("nsh.json"), "{}").unwrap();
    let entry = dir.join(filename);
    fs::write(&entry, source).unwrap();
    entry
}

fn read_hashes(path: &Path) -> BTreeMap<u32, String> {
    let text = fs::read_to_string(path).unwrap();
    let mut map = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let frame: u32 = parts.next().unwrap().parse().unwrap();
        let hash = parts.next().unwrap().to_owned();
        map.insert(frame, hash);
    }
    map
}

fn blob_ring(cx: f64, cy: f64, base: f64, wave: f64, lobes: f64, vertices: usize) -> String {
    let mut d = String::new();
    for i in 0..vertices {
        let angle = (i as f64) * std::f64::consts::TAU / (vertices as f64);
        let radius = base + wave * (lobes * angle).sin();
        let x = cx + radius * angle.cos();
        let y = cy + radius * angle.sin();
        if i == 0 {
            d.push_str(&format!("M {x:.3} {y:.3}"));
        } else {
            d.push_str(&format!(" L {x:.3} {y:.3}"));
        }
    }
    d.push_str(" Z");
    d
}

fn paint_scene_rgba(entry: &Path, width: u32, height: u32, use_gpu: bool) -> Result<Vec<u8>, String> {
    let bundle = supermotion::compile(entry).map_err(|e| e.to_string())?;
    let fonts = std::sync::Arc::new(FontRegistry::new(false));
    let mut driver = Driver::start(
        &bundle,
        Size::new(Points(width as f32), Points(height as f32)),
        1.0,
        SkiaTextEngine::with_fonts(fonts.clone()),
    )
    .map_err(|e| e.to_string())?;
    let _ = driver.select(None).map_err(|e| e.to_string())?;
    let mut scene = Scene::new(Size::new(Points(width as f32), Points(height as f32)), 1.0);
    for batch in driver.take_pending() {
        scene.apply(&batch);
    }
    let out = driver.step(0).map_err(|e| e.to_string())?;
    for batch in &out.batches {
        scene.apply(batch);
    }
    let _ = scene.tick(out.time);
    for (id, rev) in scene.take_new_shaders() {
        driver.report_shader_ready(id, rev);
    }
    for batch in driver.settle_batches().map_err(|e| e.to_string())? {
        scene.apply(&batch);
    }
    let mut list = scene.display_list();
    list.set_fonts(fonts.version());

    let mut painter = if use_gpu {
        let gpu = nsh_render::Gpu::lazy();
        if !gpu.available() {
            return Err("no GPU adapter".to_owned());
        }
        Painter::with_gpu().map_err(|e| e.to_string())?
    } else {
        Painter::new()
    };
    painter.set_font_registry(fonts);
    let mut buf = vec![0u8; (width * height * 4) as usize];
    painter.paint(&list, &mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

#[test]
fn parallel_cpu_stepping_with_sequence_is_bit_identical_to_single_driver() {
    let dir = tempfile::tempdir().unwrap();
    let entry = write_minimal_app(
        dir.path(),
        "seq.tsx",
        r##"
import { mount, View } from "nsh";
import { AbsoluteFill, Composition, interpolate, interpolateColors, Sequence, useCurrentFrame } from "supermotion";

function Beat(props: { fromColor: string; toColor: string }) {
  const frame = useCurrentFrame();
  const x = interpolate(frame(), [0, 30], [0, 80], { extrapolateRight: "clamp" });
  const bg = interpolateColors(frame(), [0, 30], [props.fromColor, props.toColor], { space: "oklab" });
  return (
    <AbsoluteFill style={{ backgroundColor: "#111827" }}>
      <View
        style={{
          width: 48,
          height: 48,
          backgroundColor: bg,
          opacity: interpolate(frame(), [0, 15], [0.2, 1], { extrapolateRight: "clamp" }),
          transform: [{ translateX: x }],
        }}
      />
    </AbsoluteFill>
  );
}

function Scene() {
  return (
    <AbsoluteFill>
      <Sequence from={0} durationInFrames={30}>
        <Beat fromColor="#ef4444" toColor="#3b82f6" />
      </Sequence>
      <Sequence from={30} durationInFrames={30}>
        <Beat fromColor="#10b981" toColor="#f59e0b" />
      </Sequence>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="seq" width={128} height={128} fps={30} durationInFrames={60} component={Scene} />);
"##,
    );

    let hashes_1 = dir.path().join("hashes_1.txt");
    let hashes_4 = dir.path().join("hashes_4.txt");

    let run_null = |concurrency: usize, hashes: &Path| {
        let mut job = RenderJob::new(&entry, dir.path().join(format!("out_{concurrency}.mp4")));
        job.null_encoder = true;
        job.renderer = Renderer::Cpu;
        job.concurrency = Some(concurrency);
        job.frame_hashes = Some(hashes.to_path_buf());
        render(&job, |_| {}).unwrap();
    };

    run_null(1, &hashes_1);
    run_null(4, &hashes_4);

    let h1 = read_hashes(&hashes_1);
    let h4 = read_hashes(&hashes_4);
    assert_eq!(h1.len(), 60);
    assert_eq!(h1, h4, "4-worker parallel CPU stepping must match 1-worker bit-for-bit across <Sequence> boundaries");
}

#[test]
fn timeline_fast_path_matches_quickjs_bit_for_bit() {
    let dir = tempfile::tempdir().unwrap();
    let entry = write_minimal_app(
        dir.path(),
        "fast.tsx",
        r##"
import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Easing, interpolate, interpolateColors, spring, useCurrentFrame, useVideoConfig } from "supermotion";

function Scene() {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  const fade = () => interpolate(frame(), [0, 12, 23], [0.1, 1, 0.3], {
    easing: [Easing.bezier(0.25, 0.1, 0.25, 1), Easing.inOut(Easing.quad)],
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });
  const scale = () => spring({ frame: frame(), fps, from: 0.7, to: 1.2, config: { mass: 1, stiffness: 200, damping: 16 } });
  const bg = () => interpolateColors(frame(), [0, 23], ["#22d3ee", "#ec4899"], { space: "oklch" });
  return (
    <AbsoluteFill>
      <View
        style={{
          width: 96,
          height: 96,
          opacity: fade(),
          borderRadius: 6 + frame() * 0.4,
          backgroundColor: bg(),
          transform: [{ translateX: frame() * 2.5 }, { scale: scale() }, { rotate: `${frame() * 3}deg` }],
        }}
      />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="fast" width={160} height={160} fps={30} durationInFrames={24} component={Scene} />);
"##,
    );

    let bundle = supermotion::compile(&entry).unwrap();
    let size = Size::new(Points(160.0), Points(160.0));
    let mut fast = Driver::start(&bundle, size, 1.0, nsh_core::ApproxTextEngine).unwrap();
    let mut slow = Driver::start(&bundle, size, 1.0, nsh_core::ApproxTextEngine).unwrap();
    slow.set_timeline_fast_path(false);

    let mut fast_scene = Scene::new(size, 1.0);
    let mut slow_scene = Scene::new(size, 1.0);
    for b in fast.take_pending() {
        fast_scene.apply(&b);
    }
    for b in slow.take_pending() {
        slow_scene.apply(&b);
    }

    for frame in 0..24 {
        let f_out = fast.step(frame).unwrap();
        let s_out = slow.step(frame).unwrap();
        assert_eq!(format!("{:?}", f_out.batches), format!("{:?}", s_out.batches), "frame {frame} batches differ");
        for b in &f_out.batches {
            fast_scene.apply(b);
        }
        for b in &s_out.batches {
            slow_scene.apply(b);
        }
        let _ = fast_scene.tick(f_out.time);
        let _ = slow_scene.tick(s_out.time);
        assert_eq!(fast_scene.display_list().hash(), slow_scene.display_list().hash(), "frame {frame} hash differs");
    }
    assert!(fast.timeline_fast_path_steps() >= 18, "fast path did not activate: {}", fast.timeline_fast_path_steps());
    assert_eq!(slow.timeline_fast_path_steps(), 0);
}

#[test]
fn clip_to_supports_4096_plus_vertices_on_cpu_and_gpu_for_single_and_multi_ring() {
    let dir = tempfile::tempdir().unwrap();
    let single_d = blob_ring(120.0, 120.0, 95.0, 12.0, 5.0, 4200);
    let outer_d = blob_ring(120.0, 120.0, 100.0, 10.0, 4.0, 2100);
    let inner_d = blob_ring(120.0, 120.0, 45.0, 5.0, 4.0, 2100);

    let single_entry = write_minimal_app(
        dir.path(),
        "clip-single.tsx",
        &format!(
            r##"
import {{ mount, View }} from "nsh";
import {{ AbsoluteFill, ClipTo, Composition }} from "supermotion";

const D = {single_d:?};

function Scene() {{
  return (
    <AbsoluteFill style={{{{ backgroundColor: "#000000" }}}}>
      <ClipTo path={{D}} box={{[240, 240]}}>
        <View style={{{{ width: 240, height: 240, backgroundColor: "#22c55e" }}}} />
      </ClipTo>
    </AbsoluteFill>
  );
}}

mount(() => <Composition id="clip-single" width={{240}} height={{240}} fps={{30}} durationInFrames={{2}} component={{Scene}} />);
"##
        ),
    );

    let multi_entry = write_minimal_app(
        dir.path(),
        "clip-multi.tsx",
        &format!(
            r##"
import {{ mount, View }} from "nsh";
import {{ AbsoluteFill, ClipTo, Composition }} from "supermotion";

const D = "{outer_d} {inner_d}";

function Scene() {{
  return (
    <AbsoluteFill style={{{{ backgroundColor: "#000000" }}}}>
      <ClipTo path={{D}} box={{[240, 240]}}>
        <View style={{{{ width: 240, height: 240, backgroundColor: "#38bdf8" }}}} />
      </ClipTo>
    </AbsoluteFill>
  );
}}

mount(() => <Composition id="clip-multi" width={{240}} height={{240}} fps={{30}} durationInFrames={{2}} component={{Scene}} />);
"##
        ),
    );

    for (label, entry, expected_center_green, expect_hole_at_center) in
        [("single-4200", &single_entry, true, false), ("multi-4200", &multi_entry, false, true)]
    {
        let cpu = paint_scene_rgba(entry, 240, 240, false).expect(label);
        let cpu_again = paint_scene_rgba(entry, 240, 240, false).expect(label);
        assert_eq!(cpu, cpu_again, "{label} CPU paint must be deterministic");

        let corner = &cpu[0..4];
        assert_eq!(corner[1], 0, "{label} top-left corner must be clipped out");

        let center_offset = ((120 * 240 + 120) * 4) as usize;
        let center = &cpu[center_offset..center_offset + 4];
        if expect_hole_at_center {
            assert_eq!(center[2], 0, "{label} evenodd inner hole center must be black/clipped");
            let ring_offset = ((120 * 240 + 190) * 4) as usize;
            let ring = &cpu[ring_offset..ring_offset + 4];
            assert!(ring[2] > 200, "{label} ring body must preserve clipped content, got {:?}", ring);
        } else if expected_center_green {
            assert!(center[1] > 180, "{label} center must preserve green clipped fill, got {:?}", center);
        }

        if let Ok(gpu) = paint_scene_rgba(entry, 240, 240, true) {
            let mut max_diff = 0u8;
            let mut sum_diff = 0u64;
            for (&a, &b) in cpu.iter().zip(gpu.iter()) {
                let d = a.abs_diff(b);
                max_diff = max_diff.max(d);
                sum_diff += u64::from(d);
            }
            let mean_diff = sum_diff as f64 / cpu.len() as f64;
            assert!(
                mean_diff < 2.0,
                "{label} CPU vs GPU mean pixel diff too large: mean={mean_diff:.3}, max={max_diff}"
            );
        }
    }
}

#[test]
fn batch_and_spherical_cli_flags_work_and_audio_rejects_spherical() {
    let bin = env!("CARGO_BIN_EXE_supermotion");

    let batch_help = Command::new(bin).args(["batch", "--help"]).output().unwrap();
    assert!(batch_help.status.success());
    let batch_stdout = String::from_utf8_lossy(&batch_help.stdout);
    for flag in ["--quality", "--codec", "--encoder", "--renderer", "--hardware", "--concurrency", "--spherical"] {
        assert!(batch_stdout.contains(flag), "batch --help missing {flag}:\n{batch_stdout}");
    }

    let render_help = Command::new(bin).args(["render", "--help"]).output().unwrap();
    assert!(render_help.status.success());
    assert!(String::from_utf8_lossy(&render_help.stdout).contains("--spherical"));

    let dir = tempfile::tempdir().unwrap();
    let entry = write_minimal_app(
        dir.path(),
        "batch_scene.tsx",
        r##"
import { mount, View } from "nsh";
import { AbsoluteFill, Composition } from "supermotion";

function Scene(props: { color?: string }) {
  return (
    <AbsoluteFill style={{ backgroundColor: props.color ?? "#111111" }}>
      <View style={{ width: 32, height: 32 }} />
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition
    id="batch-scene"
    width={64}
    height={64}
    fps={30}
    durationInFrames={3}
    defaultProps={{ color: "#111111" }}
    component={Scene}
  />
));
"##,
    );

    let audio_err = Command::new(bin)
        .args([
            "render",
            entry.to_str().unwrap(),
            "-o",
            dir.path().join("only.wav").to_str().unwrap(),
            "--spherical",
            "mono",
        ])
        .output()
        .unwrap();
    assert!(!audio_err.status.success());
    assert!(
        String::from_utf8_lossy(&audio_err.stderr).contains("--spherical"),
        "expected --spherical audio error, got: {}",
        String::from_utf8_lossy(&audio_err.stderr)
    );

    let data = dir.path().join("rows.jsonl");
    fs::write(&data, "{\"id\":\"a\",\"color\":\"#ff0000\"}\n{\"id\":\"b\",\"color\":\"#00ff00\"}\n").unwrap();
    let out_pattern = dir.path().join("out/{id}.mp4");
    let batch_out = Command::new(bin)
        .args([
            "batch",
            entry.to_str().unwrap(),
            "--data",
            data.to_str().unwrap(),
            "-o",
            out_pattern.to_str().unwrap(),
            "--quality",
            "28",
            "--codec",
            "h264",
            "--encoder",
            "auto",
            "--renderer",
            "cpu",
            "--hardware",
            "software",
            "--concurrency",
            "2",
            "--spherical",
            "equirectangular",
        ])
        .output()
        .unwrap();
    assert!(
        batch_out.status.success(),
        "batch CLI failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&batch_out.stdout),
        String::from_utf8_lossy(&batch_out.stderr)
    );

    for id in ["a", "b"] {
        let mp4 = dir.path().join(format!("out/{id}.mp4"));
        assert!(mp4.is_file(), "missing batch output {}", mp4.display());
        let bytes = fs::read(&mp4).unwrap();
        assert!(bytes.windows(4).any(|w| w == b"sv3d"), "{} missing sv3d spherical projection box", mp4.display());
    }
}

#[test]
fn timeline_fast_path_does_not_bypass_non_style_scalar_fn_or_clamped_candidates() {
    let dir = tempfile::tempdir().unwrap();

    let text_entry = write_minimal_app(
        dir.path(),
        "text_fade.tsx",
        r##"
import { mount, Text, View } from "nsh";
import { AbsoluteFill, Composition, interpolate, useCurrentFrame } from "supermotion";

function Scene() {
  const frame = useCurrentFrame();
  const fade = () => interpolate(frame(), [0, 23], [0, 100], { extrapolateRight: "clamp" });
  return (
    <AbsoluteFill>
      <View style={{ width: 96, height: 96, opacity: interpolate(frame(), [0, 23], [0.1, 1]) }} />
      <Text style={{ color: "#ffffff", fontSize: 24 }}>{`${Math.floor(fade())}-${fade().toFixed(0)}`}</Text>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="text-fade" width={160} height={160} fps={30} durationInFrames={24} component={Scene} />);
"##,
    );

    let clamped_entry = write_minimal_app(
        dir.path(),
        "clamped.tsx",
        r##"
import { mount, View } from "nsh";
import { AbsoluteFill, Composition, interpolate, useCurrentFrame } from "supermotion";

function Scene() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill>
      <View
        style={{
          width: 48,
          height: 48,
          backgroundColor: "#22d3ee",
          opacity: interpolate(frame(), [0, 23], [0.1, 1], { extrapolateLeft: "clamp", extrapolateRight: "clamp" }),
        }}
      />
      <View
        style={{
          width: 48,
          height: 48,
          backgroundColor: "#ec4899",
          opacity: interpolate(frame(), [5, 20], [0, 1], { extrapolateLeft: "clamp", extrapolateRight: "clamp" }),
        }}
      />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="clamped" width={160} height={160} fps={30} durationInFrames={24} component={Scene} />);
"##,
    );

    for (label, entry) in [("non-style-scalar-fn", &text_entry), ("clamped-0-to-2", &clamped_entry)] {
        let bundle = supermotion::compile(entry).unwrap();
        let size = Size::new(Points(160.0), Points(160.0));
        let mut fast = Driver::start(&bundle, size, 1.0, nsh_core::ApproxTextEngine).unwrap();
        let mut slow = Driver::start(&bundle, size, 1.0, nsh_core::ApproxTextEngine).unwrap();
        slow.set_timeline_fast_path(false);

        let mut fast_scene = Scene::new(size, 1.0);
        let mut slow_scene = Scene::new(size, 1.0);
        for b in fast.take_pending() {
            fast_scene.apply(&b);
        }
        for b in slow.take_pending() {
            slow_scene.apply(&b);
        }

        for frame in 0..24 {
            let f_out = fast.step(frame).unwrap();
            let s_out = slow.step(frame).unwrap();
            assert_eq!(
                format!("{:?}", f_out.batches),
                format!("{:?}", s_out.batches),
                "{label} frame {frame} batches differ"
            );
            for b in &f_out.batches {
                fast_scene.apply(b);
            }
            for b in &s_out.batches {
                slow_scene.apply(b);
            }
            let _ = fast_scene.tick(f_out.time);
            let _ = slow_scene.tick(s_out.time);
            assert_eq!(
                fast_scene.display_list().hash(),
                slow_scene.display_list().hash(),
                "{label} frame {frame} hash differs"
            );
        }
        assert_eq!(fast.timeline_fast_path_steps(), 0, "{label} must not bypass QuickJS");
    }
}

#[test]
fn strict_gpu_rejects_path_caustics_fallback_and_gpu_warns_without_strict() {
    // why: the GPU renderer needs Metal or Vulkan, and a Windows runner has only a Dx12 adapter.
    let ready = nsh_render::SharedGpuContext::get().and_then(|shared| shared.ganesh_available());
    let required =
        cfg!(target_os = "macos") || std::env::var_os("NSH_REQUIRE_GPU").is_some_and(|value| !value.is_empty());
    assert!(ready.is_ok() || !required, "expected a GPU for the GPU renderer: {ready:?}");
    if ready.is_err() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let caustics_entry = write_minimal_app(
        dir.path(),
        "path_caustics.tsx",
        r##"
import { mount } from "nsh";
import { AbsoluteFill, Composition, Light, Mesh, Scene3D } from "supermotion";

function Scene() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Scene3D
        width={64}
        height={64}
        camera={{ position: [0, 0, 4], target: [0, 0, 0] }}
        environment="none"
        quality={{ mode: "path", samples: 1, bounces: 1, caustics: true }}
      >
        <Light type="directional" position={[2, 4, 3]} intensity={1.5} />
        <Mesh geometry="sphere" args={[0.8]} material={{ color: "#ffffff", roughness: 0.1 }} />
      </Scene3D>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="caustics" width={64} height={64} fps={30} durationInFrames={1} component={Scene} />);
"##,
    );

    let bin = env!("CARGO_BIN_EXE_supermotion");
    let strict_out = dir.path().join("strict.png");
    let strict = Command::new(bin)
        .env("SUPERMOTION_STRICT_GPU", "1")
        .args([
            "still",
            caustics_entry.to_str().unwrap(),
            "-o",
            strict_out.to_str().unwrap(),
            "--frame",
            "0",
            "--renderer",
            "gpu",
        ])
        .output()
        .unwrap();
    assert!(
        !strict.status.success(),
        "SUPERMOTION_STRICT_GPU=1 --renderer gpu must fail on path caustics fallback; stdout={}, stderr={}",
        String::from_utf8_lossy(&strict.stdout),
        String::from_utf8_lossy(&strict.stderr)
    );
    let strict_err = String::from_utf8_lossy(&strict.stderr);
    assert!(
        strict_err.contains("GPU path tracing unavailable") && strict_err.contains("caustics"),
        "unexpected error for strict GPU path caustics: {strict_err}"
    );

    let warn_out = dir.path().join("warn.png");
    let non_strict = Command::new(bin)
        .env_remove("SUPERMOTION_STRICT_GPU")
        .args([
            "still",
            caustics_entry.to_str().unwrap(),
            "-o",
            warn_out.to_str().unwrap(),
            "--frame",
            "0",
            "--renderer",
            "gpu",
        ])
        .output()
        .unwrap();
    assert!(
        non_strict.status.success(),
        "non-strict --renderer gpu fallback failed: {}",
        String::from_utf8_lossy(&non_strict.stderr)
    );
    let warn_stderr = String::from_utf8_lossy(&non_strict.stderr);
    assert!(
        warn_stderr.contains("Scene3D GPU path tracing fallback") && warn_stderr.contains("caustics"),
        "expected explicit GPU path fallback warning, got: {warn_stderr}"
    );
}

#[test]
fn render_job_and_extensions_compile_types() {
    let _ = Cancel::new();
    let _ = nsh_media::Codec::H264;
    let _ = nsh_media::Hardware::Auto;
    let _ = Extensions::default();
}
