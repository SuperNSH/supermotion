use std::path::{Path, PathBuf};

use nsh_media::{Hardware, ffmpeg_binary};
use supermotion::{FrameRange, RenderJob, Renderer, StillJob, compile, render, render_still};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn showcase(name: &str) -> PathBuf {
    root().join("examples/showcase").join(name)
}

fn have_gpu() -> bool {
    // why: the GPU renderer needs Metal or Vulkan, and a Windows runner has only a Dx12 adapter.
    let ready = nsh_render::SharedGpuContext::get().and_then(|shared| shared.ganesh_available());
    let required =
        cfg!(target_os = "macos") || std::env::var_os("NSH_REQUIRE_GPU").is_some_and(|value| !value.is_empty());
    assert!(ready.is_ok() || !required, "expected a GPU for the GPU renderer: {ready:?}");
    ready.is_ok()
}

fn have_ffmpeg() -> bool {
    CommandExt::have_ffmpeg()
}

struct CommandExt;

impl CommandExt {
    fn have_ffmpeg() -> bool {
        std::process::Command::new(ffmpeg_binary())
            .arg("-version")
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    }
}

fn decode_png(path: &Path) -> (u32, u32, Vec<u8>) {
    let file = std::io::BufReader::new(std::fs::File::open(path).expect("opens PNG"));
    let mut reader = png::Decoder::new(file).read_info().expect("reads PNG header");
    let mut rgba = vec![0; reader.output_buffer_size().expect("PNG buffer size")];
    let info = reader.next_frame(&mut rgba).expect("decodes PNG frame");
    rgba.truncate(info.buffer_size());
    (info.width, info.height, rgba)
}

fn render_still_frame(entry: &Path, composition: Option<&str>, frame: u32, renderer: Renderer, scale: f32) -> Vec<u8> {
    let dir = tempfile::tempdir().expect("creates temp dir");
    let out = dir.path().join("frame.png");
    let mut job = StillJob::new(entry, &out);
    job.composition = composition.map(str::to_owned);
    job.frame = frame;
    job.renderer = renderer;
    job.scale = scale;
    render_still(&job).expect("renders still");
    decode_png(&out).2
}

fn render_range_hashes(
    entry: &Path,
    composition: Option<&str>,
    start: u32,
    end: u32,
    workers: usize,
    renderer: Renderer,
    scale: f32,
) -> Vec<String> {
    let dir = tempfile::tempdir().expect("creates temp dir");
    let out = dir.path().join("out.mp4");
    let hashes = dir.path().join("hashes.txt");
    let mut job = RenderJob::new(entry, &out);
    job.composition = composition.map(str::to_owned);
    job.frames = Some(FrameRange::new(start, end).expect("valid frame range").into());
    job.concurrency = Some(workers);
    job.renderer = renderer;
    job.scale = scale;
    job.hardware = Hardware::Software;
    job.frame_hashes = Some(hashes.clone());
    render(&job, |_| {}).expect("renders video");
    std::fs::read_to_string(&hashes).expect("reads hashes").lines().map(str::to_owned).collect()
}

fn psnr(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len(), "frame buffer sizes must match");
    let mut mse = 0.0;
    for (x, y) in a.iter().zip(b.iter()) {
        let d = f64::from(*x) - f64::from(*y);
        mse += d * d;
    }
    mse /= a.len() as f64;
    if mse == 0.0 { f64::INFINITY } else { 10.0 * (255.0_f64 * 255.0 / mse).log10() }
}

fn pixel_luma_variance(rgba: &[u8]) -> f64 {
    let mut sum = 0.0;
    let mut sum_sq = 0.0;
    let count = (rgba.len() / 4) as f64;
    for chunk in rgba.as_chunks::<4>().0 {
        let luma = 0.2126 * f64::from(chunk[0]) + 0.7152 * f64::from(chunk[1]) + 0.0722 * f64::from(chunk[2]);
        sum += luma;
        sum_sq += luma * luma;
    }
    let mean = sum / count;
    (sum_sq / count) - mean * mean
}

#[test]
fn all_showcase_scenes_compile_with_artistic_module() {
    for file in ["ripples.tsx", "sakura.tsx", "mecha.tsx", "oil-painting.tsx"] {
        let path = showcase(file);
        let bundle = compile(&path).unwrap_or_else(|error| panic!("{file} failed to bundle: {error}"));
        assert!(!bundle.code().is_empty(), "{file} compiled empty bytecode");
    }
}

#[test]
fn showcase_scenes_are_deterministic_and_visually_varied() {
    if !have_gpu() {
        return;
    }
    let cases = [
        ("ripples.tsx", "ripples"),
        ("sakura.tsx", "sakura"),
        ("mecha.tsx", "mecha"),
        ("oil-painting.tsx", "oil-painting"),
    ];
    for (file, composition) in cases {
        let path = showcase(file);
        let f0 = render_still_frame(&path, Some(composition), 0, Renderer::Gpu, 0.25);
        let f45 = render_still_frame(&path, Some(composition), 45, Renderer::Gpu, 0.25);
        let f89 = render_still_frame(&path, Some(composition), 89, Renderer::Gpu, 0.25);
        assert_ne!(f0, f45, "{file}: frame 0 and 45 must differ");
        assert_ne!(f45, f89, "{file}: frame 45 and 89 must differ");
        for (idx, pixels) in [(0, &f0), (45, &f45), (89, &f89)] {
            let var = pixel_luma_variance(pixels);
            assert!(var > 80.0, "{file} frame {idx} has too little luminance variance: {var:.2}");
        }
        if have_ffmpeg() {
            let one = render_range_hashes(&path, Some(composition), 0, 5, 1, Renderer::Gpu, 0.25);
            let four = render_range_hashes(&path, Some(composition), 0, 5, 4, Renderer::Gpu, 0.25);
            assert_eq!(one.len(), 6, "{file}: expected 6 frame hashes");
            assert_eq!(one, four, "{file}: concurrency 1 vs 4 must match");
        }
    }
}

#[test]
fn sakura_fall_cpu_matches_across_workers() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().expect("creates temp dir");
    let entry = dir.path().join("sakura_cpu.tsx");
    std::fs::write(
        &entry,
        r##"import { mount } from "nsh";
import { AbsoluteFill, Composition, SakuraFall } from "supermotion";

function Scene() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#140f26" }}>
      <SakuraFall count={60} seed={77} wind={0.12} bokeh={1.1} />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="sakura-cpu" width={320} height={180} fps={30} durationInFrames={6} component={Scene} />);
"##,
    )
    .expect("writes fixture");
    let one = render_range_hashes(&entry, Some("sakura-cpu"), 0, 5, 1, Renderer::Cpu, 0.5);
    let four = render_range_hashes(&entry, Some("sakura-cpu"), 0, 5, 4, Renderer::Cpu, 0.5);
    assert_eq!(one.len(), 6);
    assert_eq!(one, four);
    assert_ne!(one[0], one[5]);
}

#[test]
fn artistic_primitive_variants_bundle_and_render() {
    if !have_gpu() {
        return;
    }
    let dir = tempfile::tempdir().expect("creates temp dir");
    let entry = dir.path().join("variants.tsx");
    std::fs::write(
        &entry,
        r##"import { Canvas, mount } from "nsh";
import {
  AbsoluteFill,
  ArtisticFx,
  Composition,
  Effects,
  Light,
  MechaPart,
  Mesh,
  RippleSurface,
  SakuraPoints3D,
  Scene3D,
  rippleField,
  oilPaint,
  inkWash,
  mechaMaterials,
  rippleBakeSpec,
  risograph,
  useAnimatedFrame,
  useBaked,
  useCurrentFrame,
} from "supermotion";

function Swatch() {
  const frame = useCurrentFrame();
  return (
    <Canvas
      style={{ position: "absolute", left: 0, top: 0, width: 160, height: 90 }}
      draw={(cx) => {
        cx.fillStyle = "#f4efe4";
        cx.fillRect(0, 0, 160, 90);
        cx.fillStyle = "#1d4ed8";
        cx.beginPath();
        cx.arc(50 + frame() * 6, 45, 24, 0, Math.PI * 2);
        cx.fill();
        cx.fillStyle = "#e11d48";
        cx.fillRect(92, 22, 42, 46);
      }}
    />
  );
}

function GridRipple() {
  return (
    <AbsoluteFill>
      <RippleSurface mode="grid" bake="ripples" refraction={1.2} specular={0.9} caustics={0.6}>
        <Swatch />
      </RippleSurface>
    </AbsoluteFill>
  );
}

function InkWashScene() {
  return (
    <AbsoluteFill>
      <Effects chain={[inkWash({ edgeStrength: 1.1, bleed: 0.9 })]}>
        <Swatch />
      </Effects>
    </AbsoluteFill>
  );
}

function RisoScene() {
  return (
    <AbsoluteFill>
      <Effects chain={[risograph({ dotSize: 5, misregister: 2.5 })]}>
        <Swatch />
      </Effects>
    </AbsoluteFill>
  );
}

function ArtisticOilScene() {
  const lightAngle = useBaked((f) => 110 + f * 15, { from: 0, to: 3 });
  const time = useAnimatedFrame().mul(1 / 30);
  return (
    <AbsoluteFill>
      <Effects chain={[ArtisticFx.oilPaint({ radius: 2, impasto: 1.1, lightAngle, time })]}>
        <Swatch />
      </Effects>
    </AbsoluteFill>
  );
}

function SakuraAndMechaPart3D() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#090d1a" }}>
      <Scene3D width={160} height={90} camera={{ position: [0, 0.8, 4.2], target: [0, 0, 0], fov: 42 }}>
        <Light type="directional" position={[2, 4, 3]} intensity={2.2} />
        <MechaPart pivot={[0, 0.4, 0]} rotation={() => [0, frame() * 14, 0]}>
          <Mesh geometry="roundedBox" args={[0.8, 0.8, 0.8, 0.08]} material={mechaMaterials.titanium} />
        </MechaPart>
        <SakuraPoints3D count={40} seed={12} bounds={[4, 3, 3]} size={0.22} />
      </Scene3D>
    </AbsoluteFill>
  );
}

mount(() => [
  <Composition
    key="grid"
    id="grid-ripple"
    width={160}
    height={90}
    fps={30}
    durationInFrames={4}
    component={GridRipple}
    bakes={() => ({ ripples: rippleBakeSpec({ width: 64, height: 36, circles: [[32, 18, 6]] }) })}
  />,
  <Composition key="ink" id="ink-wash" width={160} height={90} fps={30} durationInFrames={4} component={InkWashScene} />,
  <Composition key="riso" id="risograph" width={160} height={90} fps={30} durationInFrames={4} component={RisoScene} />,
  <Composition key="oil" id="artistic-oil" width={160} height={90} fps={30} durationInFrames={4} component={ArtisticOilScene} />,
  <Composition key="sakura3d" id="sakura-mecha-3d" width={160} height={90} fps={30} durationInFrames={4} component={SakuraAndMechaPart3D} />,
]);
"##,
    )
    .expect("writes variants fixture");

    for comp in ["grid-ripple", "ink-wash", "risograph", "artistic-oil", "sakura-mecha-3d"] {
        let f0 = render_still_frame(&entry, Some(comp), 0, Renderer::Gpu, 1.0);
        let f3 = render_still_frame(&entry, Some(comp), 3, Renderer::Gpu, 1.0);
        assert_ne!(f0, f3, "{comp}: frame 0 and 3 must differ");
        assert!(pixel_luma_variance(&f3) > 40.0, "{comp}: frame 3 must not be flat");
    }
}

#[test]
fn reactive_shader_time_animates_ripple_surface_and_oil_paint_with_static_content() {
    if !have_gpu() {
        return;
    }
    let dir = tempfile::tempdir().expect("creates temp dir");
    let entry = dir.path().join("reactive_static.tsx");
    std::fs::write(
        &entry,
        r##"import { mount, View } from "nsh";
import {
  AbsoluteFill,
  Composition,
  Effects,
  Light,
  MechaRig,
  RippleSurface,
  Scene3D,
  inkWash,
  oilPaint,
  useBaked,
  useCurrentFrame,
} from "supermotion";

function StaticBed() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b2436" }}>
      <View style={{ position: "absolute", left: 18, top: 14, width: 54, height: 54, borderRadius: 27, backgroundColor: "#f97316" }} />
      <View style={{ position: "absolute", left: 88, top: 20, width: 48, height: 48, backgroundColor: "#38bdf8" }} />
    </AbsoluteFill>
  );
}

function StaticRipple() {
  const srcX = useBaked((f) => 0.35 + f * 0.01, { from: 0, to: 30 });
  return (
    <AbsoluteFill>
      <RippleSurface
        mode="shader"
        sources={[{ x: srcX, y: 0.5, phase: 0, frequency: 1.4 }]}
        rainRate={6}
        amplitude={1.6}
        speed={1.4}
        caustics={0.9}
      >
        <StaticBed />
      </RippleSurface>
    </AbsoluteFill>
  );
}

function StaticOilDefaultTime() {
  return (
    <AbsoluteFill>
      <Effects chain={[oilPaint({ radius: 3, brushScale: 2.5, impasto: 1.35, canvasGrain: 1.4 })]}>
        <StaticBed />
      </Effects>
    </AbsoluteFill>
  );
}

function StaticOilAnimatedAngle() {
  const lightAngle = useBaked((f) => 40 + f * 4.5, { from: 0, to: 30 });
  return (
    <AbsoluteFill>
      <Effects chain={[oilPaint({ radius: 3, brushScale: 2.5, impasto: 1.6, canvasGrain: 0.4, lightAngle })]}>
        <StaticBed />
      </Effects>
    </AbsoluteFill>
  );
}

function StaticInkDefaultTime() {
  return (
    <AbsoluteFill>
      <Effects chain={[inkWash({ edgeStrength: 1.1, bleed: 1.3, granulate: 1.0 })]}>
        <StaticBed />
      </Effects>
    </AbsoluteFill>
  );
}

function MechaJointScale() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#060a14" }}>
      <Scene3D width={160} height={90} camera={{ position: [0, 1.0, 4.6], target: [0, 0.7, 0], fov: 40 }}>
        <Light type="directional" position={[3, 5, 4]} intensity={2.4} />
        <MechaRig
          pose={() => ({
            head: { scale: 1 + frame() * 0.04 },
            torso: { scale: [1 + frame() * 0.015, 1, 1] },
          })}
        />
      </Scene3D>
    </AbsoluteFill>
  );
}

mount(() => [
  <Composition key="r" id="static-ripple" width={160} height={90} fps={30} durationInFrames={31} component={StaticRipple} />,
  <Composition key="o" id="static-oil" width={160} height={90} fps={30} durationInFrames={31} component={StaticOilDefaultTime} />,
  <Composition key="oa" id="static-oil-angle" width={160} height={90} fps={30} durationInFrames={31} component={StaticOilAnimatedAngle} />,
  <Composition key="i" id="static-ink" width={160} height={90} fps={30} durationInFrames={31} component={StaticInkDefaultTime} />,
  <Composition key="ms" id="mecha-joint-scale" width={160} height={90} fps={30} durationInFrames={31} component={MechaJointScale} />,
]);
"##,
    )
    .expect("writes reactive static fixture");

    for comp in ["static-ripple", "static-oil", "static-oil-angle", "static-ink", "mecha-joint-scale"] {
        let f0 = render_still_frame(&entry, Some(comp), 0, Renderer::Gpu, 1.0);
        let f30 = render_still_frame(&entry, Some(comp), 30, Renderer::Gpu, 1.0);
        assert_ne!(f0, f30, "{comp}: frame 0 and 30 must differ under reactive AnimatedNode uniforms");
        assert!(pixel_luma_variance(&f30) > 40.0, "{comp}: frame 30 must not be flat");
    }
}

#[test]
fn artistic_effects_cpu_determinism_and_gpu_parity() {
    if !have_gpu() {
        return;
    }
    let dir = tempfile::tempdir().expect("creates temp dir");
    let entry = dir.path().join("artistic_cpu_parity.tsx");
    std::fs::write(
        &entry,
        r##"import { Canvas, mount } from "nsh";
import {
  AbsoluteFill,
  Composition,
  Effects,
  inkWash,
  oilPaint,
  rippleField,
  risograph,
  useBaked,
} from "supermotion";

function PaletteBoard() {
  return (
    <Canvas
      style={{ position: "absolute", left: 0, top: 0, width: 160, height: 90 }}
      draw={(cx) => {
        const bg = cx.createLinearGradient(0, 0, 160, 90);
        bg.addColorStop(0, "#102a43");
        bg.addColorStop(1, "#334e68");
        cx.fillStyle = bg;
        cx.fillRect(0, 0, 160, 90);
        cx.fillStyle = "#f97316";
        cx.beginPath();
        cx.arc(54, 45, 24, 0, Math.PI * 2);
        cx.fill();
        cx.fillStyle = "#facc15";
        cx.fillRect(96, 18, 42, 54);
      }}
    />
  );
}

function OilCpu() {
  const lightAngle = useBaked((f) => 95 + f * 3, { from: 0, to: 15 });
  return (
    <AbsoluteFill>
      <Effects chain={[oilPaint({ radius: 3, brushScale: 2.8, impasto: 1.2, canvasGrain: 0.7, lightAngle })]}>
        <PaletteBoard />
      </Effects>
    </AbsoluteFill>
  );
}

function RippleCpu() {
  const srcX = useBaked((f) => 0.3 + f * 0.015, { from: 0, to: 15 });
  return (
    <AbsoluteFill>
      <Effects chain={[rippleField({ sources: [{ x: srcX, y: 0.5, frequency: 1.3 }], rainRate: 5, amplitude: 1.3 })]}>
        <PaletteBoard />
      </Effects>
    </AbsoluteFill>
  );
}

function InkCpu() {
  return (
    <AbsoluteFill>
      <Effects chain={[inkWash({ edgeStrength: 1.1, bleed: 1.1, granulate: 0.9 })]}>
        <PaletteBoard />
      </Effects>
    </AbsoluteFill>
  );
}

function RisoCpu() {
  return (
    <AbsoluteFill>
      <Effects chain={[risograph({ dotSize: 5, misregister: 2.5 })]}>
        <PaletteBoard />
      </Effects>
    </AbsoluteFill>
  );
}

mount(() => [
  <Composition key="oil" id="cpu-oil" width={160} height={90} fps={30} durationInFrames={16} component={OilCpu} />,
  <Composition key="ripple" id="cpu-ripple" width={160} height={90} fps={30} durationInFrames={16} component={RippleCpu} />,
  <Composition key="ink" id="cpu-ink" width={160} height={90} fps={30} durationInFrames={16} component={InkCpu} />,
  <Composition key="riso" id="cpu-riso" width={160} height={90} fps={30} durationInFrames={16} component={RisoCpu} />,
]);
"##,
    )
    .expect("writes cpu parity fixture");

    for comp in ["cpu-oil", "cpu-ripple", "cpu-ink", "cpu-riso"] {
        let cpu0 = render_still_frame(&entry, Some(comp), 0, Renderer::Cpu, 1.0);
        let cpu15 = render_still_frame(&entry, Some(comp), 15, Renderer::Cpu, 1.0);
        let gpu15 = render_still_frame(&entry, Some(comp), 15, Renderer::Gpu, 1.0);
        assert!(pixel_luma_variance(&cpu15) > 40.0, "{comp}: CPU frame 15 must not be flat");
        if comp != "cpu-riso" {
            assert_ne!(cpu0, cpu15, "{comp}: CPU frame 0 and 15 must differ");
        }
        let db = psnr(&cpu15, &gpu15);
        assert!(db >= 35.0, "{comp}: CPU vs GPU PSNR too low ({db:.2} dB)");
        if have_ffmpeg() {
            let one = render_range_hashes(&entry, Some(comp), 0, 3, 1, Renderer::Cpu, 1.0);
            let four = render_range_hashes(&entry, Some(comp), 0, 3, 4, Renderer::Cpu, 1.0);
            assert_eq!(one.len(), 4, "{comp}: expected 4 CPU hashes");
            assert_eq!(one, four, "{comp}: CPU concurrency 1 vs 4 must match");
        }
    }
}
