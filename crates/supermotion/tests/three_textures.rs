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
            assert!((got - full).abs() < 0.01, "{renderer:?} at scale {scale}: {got} of the picture, not {full}");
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
