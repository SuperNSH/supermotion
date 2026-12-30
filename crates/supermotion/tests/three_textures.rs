use std::path::{Path, PathBuf};

use supermotion::{Error, FramesJob, Renderer, render_frames};

fn frames(source: &str, workers: usize, renderer: Renderer) -> Vec<Vec<u8>> {
    frames_at(source, workers, renderer, 1.0)
}

fn frames_at(source: &str, workers: usize, renderer: Renderer, scale: f32) -> Vec<Vec<u8>> {
    try_frames_at(source, workers, renderer, scale).expect("renders")
}

fn try_frames_at(source: &str, workers: usize, renderer: Renderer, scale: f32) -> Result<Vec<Vec<u8>>, Error> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let entry = dir.path().join("video.tsx");
    std::fs::write(&entry, source).expect("writes the composition");
    let out = tempfile::tempdir().expect("an output dir");
    let mut job = FramesJob::new(entry, out.path());
    job.composition = Some("Video".to_owned());
    job.renderer = renderer;
    job.concurrency = Some(workers);
    job.scale = scale;
    render_frames(&job, |_| {})?;
    let mut files: Vec<PathBuf> =
        std::fs::read_dir(out.path()).expect("the frames").map(|entry| entry.expect("a frame").path()).collect();
    files.sort();
    Ok(files.iter().map(|path| decode(path)).collect())
}

fn decode(path: &Path) -> Vec<u8> {
    let file = std::io::BufReader::new(std::fs::File::open(path).expect("a frame"));
    let mut reader = png::Decoder::new(file).read_info().expect("a PNG header");
    let mut rgba = vec![0; reader.output_buffer_size().expect("a buffer size")];
    let info = reader.next_frame(&mut rgba).expect("PNG pixels");
    rgba.truncate(info.buffer_size());
    rgba
}

fn video(scene: &str) -> String {
    format!(
        r##"import {{ mount }} from "nsh";
import {{ Composition, LensFlare3D, Mesh, proceduralTexture, Scene3D, useCurrentFrame }} from "supermotion";

function Video() {{
  const frame = useCurrentFrame();
  const camera = {{ position: [0, 0, 5], target: [0, 0, 0] }};
  return {scene};
}}

mount(() => <Composition id="Video" component={{Video}} width={{96}} height={{96}} fps={{30}} durationInFrames={{3}} />);
"##
    )
}

#[test]
fn a_procedural_texture_reaches_the_picture_from_tsx() {
    let picture = |seed: u32| {
        let source = video(&format!(
            r##"<Scene3D width={{96}} height={{96}} camera={{camera}}><Mesh geometry="plane" args={{[3, 3]}} material={{{{ unlit: true, map: proceduralTexture("brick", {{ seed: {seed}, size: 64, colors: ["#aa4433", "#cccccc"] }}) }}}} /></Scene3D>"##
        ));
        frames(&source, 1, Renderer::Cpu).remove(0)
    };
    assert_ne!(picture(1), picture(2));
}

const WALL: &str =
    r##"<Mesh geometry="plane" args={[20, 20]} position={[0, 0, 1]} material={{ unlit: true, color: "#000000" }} />"##;

fn flare(light: &str, wall: &str, workers: usize) -> Vec<Vec<u8>> {
    let source = video(&format!(
        r##"<Scene3D width={{96}} height={{96}} camera={{camera}} background="#000000" environment="none" toneMapping="linear">{wall}<LensFlare3D light={{{light}}} camera={{camera}} width={{96}} height={{96}} /></Scene3D>"##
    ));
    frames(&source, workers, Renderer::Cpu)
}

fn brightness(rgba: &[u8], x: usize, y: usize) -> u32 {
    rgba[(y * 96 + x) * 4..][..3].iter().map(|&channel| u32::from(channel)).sum()
}

#[test]
fn a_lens_flare_throws_ghosts_to_the_far_side_of_the_picture() {
    let right = flare("[1, 0.6, 0]", "", 1).remove(0);
    assert!(brightness(&right, 71, 34) > 300, "no glow at the light");
    assert!(brightness(&right, 25, 62) > brightness(&right, 25, 34) + 15, "no ghost opposite the light");
    let left = flare("[-1, 0.6, 0]", "", 1).remove(0);
    assert!(brightness(&left, 70, 62) > brightness(&left, 70, 34) + 15, "the ghost did not move with the light");
}

#[test]
fn a_lens_flare_shows_through_a_wall_and_not_from_behind_the_camera() {
    let walled = flare("[1, 0.6, 0]", WALL, 1).remove(0);
    assert!(brightness(&walled, 71, 34) > 300);
    let behind = flare("[0, 0, 10]", "", 1).remove(0);
    assert!(behind.as_chunks::<4>().0.iter().all(|pixel| pixel[..3] == [0, 0, 0]));
}

#[test]
fn a_lens_flare_behind_an_orthographic_camera_is_not_drawn() {
    let ortho = |light: &str| {
        let source = video(&format!(
            r##"<Scene3D width={{96}} height={{96}} camera={{{{ ...camera, orthoHeight: 4 }}}} background="#000000" environment="none" toneMapping="linear"><LensFlare3D light={{{light}}} camera={{{{ ...camera, orthoHeight: 4 }}}} width={{96}} height={{96}} /></Scene3D>"##
        ));
        frames(&source, 1, Renderer::Cpu).remove(0)
    };
    let black = |rgba: &[u8]| rgba.as_chunks::<4>().0.iter().all(|pixel| pixel[..3] == [0, 0, 0]);
    assert!(!black(&ortho("[1, 0.5, 0]")));
    assert!(black(&ortho("[1, 0.5, 50]")));
}

#[test]
fn a_lens_flare_covers_the_same_share_of_the_picture_at_any_scale() {
    let source = video(
        r##"<Scene3D width={96} height={96} camera={camera} background="#000000" environment="none" toneMapping="linear"><LensFlare3D light={[1, 0.6, 0]} camera={camera} width={96} height={96} /></Scene3D>"##,
    );
    let gpu = nsh_render::SharedGpuContext::get().and_then(|shared| shared.ganesh_available()).is_ok();
    let renderers = [Renderer::Cpu, Renderer::Gpu];
    for renderer in renderers.into_iter().filter(|renderer| gpu || *renderer == Renderer::Cpu) {
        let share = |scale: f32| {
            let picture = frames_at(&source, 1, renderer, scale).remove(0);
            let pixels = picture.as_chunks::<4>().0;
            pixels.iter().filter(|pixel| pixel[0] > 40).count() as f32 / pixels.len() as f32
        };
        let full = share(1.0);
        for scale in [0.5, 2.0] {
            let got = share(scale);
            assert!((got - full).abs() < 0.015, "{renderer:?} at scale {scale}: {got} of the picture, not {full}");
        }
    }
}

#[test]
fn a_moving_lens_flare_is_the_same_at_any_worker_count() {
    let light = "() => [1 - frame() * 0.5, 0.6, 0]";
    let one = flare(light, "", 1);
    assert_eq!(one, flare(light, "", 4));
    assert_ne!(one[0], one[2]);
}

#[test]
fn a_lens_on_scene3d_bends_the_picture_from_tsx() {
    let picture = |lens: &str, workers: usize, renderer: Renderer| {
        let source = video(&format!(
            r##"<Scene3D width={{96}} height={{96}} camera={{camera}} {lens}><Mesh geometry="sphere" args={{[0.3]}} position={{[1.4, 1.4, 0]}} material={{{{ unlit: true }}}} /></Scene3D>"##
        ));
        frames(&source, workers, renderer).remove(0)
    };
    let plain = picture("", 1, Renderer::Cpu);
    let bent = picture(r#"lens={{ type: "radial", k1: 0.3 }}"#, 1, Renderer::Cpu);
    assert_ne!(plain, bent);
    assert_eq!(bent, picture(r#"lens={{ type: "radial", k1: 0.3 }}"#, 4, Renderer::Cpu));
}

#[test]
fn textures_flare_and_lens_look_the_same_on_the_gpu() {
    let ready = nsh_render::SharedGpuContext::get().and_then(|shared| shared.ganesh_available());
    // why: the GPU renderer needs Metal or Vulkan, and a Windows runner has only a Dx12 adapter.
    assert!(ready.is_ok() || !cfg!(target_os = "macos"), "a Mac has a GPU renderer: {ready:?}");
    if ready.is_err() {
        return;
    }
    let source = video(
        r##"<Scene3D width={96} height={96} camera={camera} background="#202830" lens={{ type: "panini", amount: 0.7 }}><Mesh geometry="plane" args={[2, 2]} material={{ unlit: true, map: proceduralTexture("marble", { size: 64 }) }} /><LensFlare3D light={[1, 0.6, 0]} camera={camera} width={96} height={96} /></Scene3D>"##,
    );
    let (cpu, gpu) = (frames(&source, 1, Renderer::Cpu), frames(&source, 1, Renderer::Gpu));
    let difference: u64 = cpu[0].iter().zip(&gpu[0]).map(|(&a, &b)| u64::from(a.abs_diff(b))).sum();
    let mean = difference as f64 / cpu[0].len() as f64;
    assert!(mean < 2.0, "{mean}");
}

#[test]
fn a_360_scene_refuses_motion_blur_on_a_frame_where_nothing_moves() {
    let still = |blur: &str, renderer: Renderer| {
        let source = video(&format!(
            r##"<Scene3D width={{96}} height={{48}} camera={{{{ ...camera, projection: "equirect" }}}} motionBlur={{{blur}}}><Mesh geometry="box" /></Scene3D>"##
        ));
        try_frames_at(&source, 1, renderer, 1.0).map(|frames| frames.len())
    };
    let gpu = nsh_render::SharedGpuContext::get().and_then(|shared| shared.ganesh_available()).is_ok();
    let renderers = [Renderer::Cpu, Renderer::Gpu];
    for renderer in renderers.into_iter().filter(|renderer| gpu || *renderer == Renderer::Cpu) {
        let error = still("{ samples: 4 }", renderer).expect_err("a still 360 frame took motionBlur").to_string();
        assert!(error.contains("camera projection equirect does not take motionBlur"), "{renderer:?}: {error}");
        for off in ["null", "{ samples: 1 }", "{ shutterAngle: 0 }"] {
            assert!(still(off, renderer).is_ok(), "{renderer:?}: motionBlur {off} blurs nothing");
        }
    }
}

fn frames_range(source: &str, start: u32, end: u32, workers: usize, renderer: Renderer) -> Result<Vec<Vec<u8>>, Error> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let entry = dir.path().join("video.tsx");
    std::fs::write(&entry, source).expect("writes the composition");
    let out = tempfile::tempdir().expect("an output dir");
    let mut job = FramesJob::new(entry, out.path());
    job.composition = Some("Video".to_owned());
    job.renderer = renderer;
    job.concurrency = Some(workers);
    job.frames = Some(supermotion::FrameRange { start, end }.into());
    render_frames(&job, |_| {})?;
    let mut files: Vec<PathBuf> =
        std::fs::read_dir(out.path()).expect("the frames").map(|entry| entry.expect("a frame").path()).collect();
    files.sort();
    Ok(files.iter().map(|path| decode(path)).collect())
}

fn canvas_video(body: &str, duration: u32) -> String {
    format!(
        r##"import {{ mount }} from "nsh";
import {{ canvasTexture, Composition, Mesh, Scene3D, svgTexture, useCurrentFrame }} from "supermotion";

function Video() {{
  const frame = useCurrentFrame();
  const camera = {{ position: [0, 0, 5], target: [0, 0, 0] }};
  {body}
}}

mount(() => <Composition id="Video" component={{Video}} width={{96}} height={{96}} fps={{30}} durationInFrames={{{duration}}} />);
"##
    )
}

fn similarity(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let diff: u64 = a.iter().zip(b).map(|(&x, &y)| u64::from(x.abs_diff(y))).sum();
    1.0 - (diff as f64 / (a.len() as f64 * 255.0))
}

#[test]
fn a_canvas_texture_counter_shows_the_right_frame_from_zero_or_fifty() {
    let source = canvas_video(
        r##"
  const tex = canvasTexture("counter", 96, 96, (cx) => {
    const f = frame();
    cx.fillStyle = `rgb(${f * 4}, 20, ${220 - f * 2})`;
    cx.fillRect(0, 0, 96, 96);
    cx.fillStyle = "#ffffff";
    cx.font = "bold 28px sans-serif";
    cx.textAlign = "center";
    cx.textBaseline = "middle";
    cx.fillText(String(f), 48, 48);
  });
  return (
    <Scene3D width={96} height={96} camera={camera} background="#000000" environment="none" toneMapping="linear">
      <Mesh geometry="plane" args={[3, 3]} material={{ unlit: true, map: tex }} />
    </Scene3D>
  );
"##,
        60,
    );
    let from_zero = frames_range(&source, 0, 50, 1, Renderer::Cpu).expect("renders from 0");
    let from_fifty = frames_range(&source, 50, 50, 1, Renderer::Cpu).expect("renders from 50");
    assert_eq!(from_zero.len(), 51);
    assert_eq!(from_fifty.len(), 1);
    assert_ne!(from_zero[0], from_zero[1]);
    assert_ne!(from_zero[1], from_zero[50]);
    assert_eq!(from_zero[50], from_fifty[0]);
}

#[test]
fn a_canvas_texture_matches_an_svg_of_the_same_picture() {
    let canvas_source = canvas_video(
        r##"
  const tex = canvasTexture("card", 96, 96, (cx) => {
    cx.fillStyle = "#1d4ed8";
    cx.fillRect(0, 0, 96, 96);
    cx.fillStyle = "#facc15";
    cx.fillRect(20, 20, 56, 56);
    cx.fillStyle = "#e11d48";
    cx.fillRect(36, 36, 24, 24);
  });
  return (
    <Scene3D width={96} height={96} camera={camera} background="#000000" environment="none" toneMapping="linear">
      <Mesh geometry="plane" args={[3, 3]} material={{ unlit: true, map: tex }} />
    </Scene3D>
  );
"##,
        1,
    );
    let svg_source = canvas_video(
        r##"
  const svg = '<svg xmlns="http://www.w3.org/2000/svg" width="96" height="96"><rect width="96" height="96" fill="#1d4ed8"/><rect x="20" y="20" width="56" height="56" fill="#facc15"/><rect x="36" y="36" width="24" height="24" fill="#e11d48"/></svg>';
  return (
    <Scene3D width={96} height={96} camera={camera} background="#000000" environment="none" toneMapping="linear">
      <Mesh geometry="plane" args={[3, 3]} material={{ unlit: true, map: svgTexture(svg, 96, 96) }} />
    </Scene3D>
  );
"##,
        1,
    );
    let gpu = nsh_render::SharedGpuContext::get().and_then(|shared| shared.ganesh_available()).is_ok();
    for renderer in [Renderer::Cpu, Renderer::Gpu].into_iter().filter(|r| gpu || *r == Renderer::Cpu) {
        let canvas_frame = frames_range(&canvas_source, 0, 0, 1, renderer).expect("canvas renders").remove(0);
        let svg_frame = frames_range(&svg_source, 0, 0, 1, renderer).expect("svg renders").remove(0);
        let score = similarity(&canvas_frame, &svg_frame);
        assert!(score >= 0.98, "{renderer:?}: similarity {score} < 0.98");
    }
}

#[test]
fn a_canvas_texture_preserves_half_transparent_edge_alpha() {
    let source = canvas_video(
        r##"
  const tex = canvasTexture("alpha", 96, 96, (cx) => {
    cx.clearRect(0, 0, 96, 96);
    cx.fillStyle = "rgba(255, 0, 0, 0.5)";
    cx.fillRect(0, 0, 96, 96);
  });
  return (
    <Scene3D width={96} height={96} camera={camera} background="#000000" environment="none" toneMapping="linear">
      <Mesh geometry="plane" args={[3, 3]} material={{ unlit: true, transparent: true, map: tex }} />
    </Scene3D>
  );
"##,
        1,
    );
    let rgba = frames_range(&source, 0, 0, 1, Renderer::Cpu).expect("renders").remove(0);
    let center = &rgba[(48 * 96 + 48) * 4..][..4];
    assert!(
        (180..=196).contains(&center[0]) && center[1] < 8 && center[2] < 8 && center[3] == 255,
        "half-transparent red in linear light over black encodes to ~188 sRGB, not double-premultiplied (~137): {center:?}"
    );
}

#[test]
fn a_canvas_texture_is_identical_at_one_and_four_workers() {
    let source = canvas_video(
        r##"
  const tex = canvasTexture("motion", 96, 96, (cx) => {
    const f = frame();
    cx.fillStyle = "#111827";
    cx.fillRect(0, 0, 96, 96);
    cx.fillStyle = "#38bdf8";
    cx.fillRect(10 + f * 18, 24, 32, 48);
  });
  return (
    <Scene3D width={96} height={96} camera={camera} background="#000000" environment="none" toneMapping="linear">
      <Mesh geometry="plane" args={[3, 3]} material={{ unlit: true, map: tex }} />
    </Scene3D>
  );
"##,
        4,
    );
    let one = frames_range(&source, 0, 3, 1, Renderer::Cpu).expect("1 worker");
    let four = frames_range(&source, 0, 3, 4, Renderer::Cpu).expect("4 workers");
    assert_eq!(one, four);
    assert_ne!(one[0], one[2]);
}

#[test]
fn duplicate_canvas_name_with_different_drawing_fails_the_render() {
    let source = canvas_video(
        r##"
  const a = canvasTexture("dup", 32, 32, (cx) => {
    cx.fillStyle = "#ff0000";
    cx.fillRect(0, 0, 32, 32);
  });
  const b = canvasTexture("dup", 32, 32, (cx) => {
    cx.fillStyle = "#0000ff";
    cx.fillRect(0, 0, 32, 32);
  });
  return (
    <Scene3D width={96} height={96} camera={camera} background="#000000" environment="none">
      <Mesh geometry="plane" args={[1, 1]} position={[-1, 0, 0]} material={{ unlit: true, map: a }} />
      <Mesh geometry="plane" args={[1, 1]} position={[1, 0, 0]} material={{ unlit: true, map: b }} />
    </Scene3D>
  );
"##,
        1,
    );
    let error =
        frames_range(&source, 0, 0, 1, Renderer::Cpu).expect_err("duplicate canvas name should fail").to_string();
    assert!(error.contains("dup"), "error should name the canvas: {error}");
    assert!(error.to_ascii_lowercase().contains("duplicate"), "error should mention duplicate: {error}");
}
