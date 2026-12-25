use std::path::{Path, PathBuf};

use supermotion::{FramesJob, Renderer, render_frames};

fn frames(mesh: &str, workers: usize) -> Vec<Vec<u8>> {
    drawn(mesh, workers).expect("renders")
}

fn drawn(mesh: &str, workers: usize) -> Result<Vec<Vec<u8>>, String> {
    let source = format!(
        r##"import {{ mount }} from "nsh";
import {{ Composition, Light, Mesh, Scene3D, sceneDesc, sceneTexture, useCurrentFrame }} from "supermotion";

function Video() {{
  const frame = useCurrentFrame();
  return (
    <Scene3D width={{96}} height={{96}} environment="none" camera={{{{ position: [0, 0, 3], target: [0, 0, 0], fov: 45 }}}}>
      <Light type="directional" intensity={{2}} position={{[1, 1, -2]}} />
      <Light type="directional" intensity={{1}} position={{[2, 1, 2]}} />
      {mesh}
    </Scene3D>
  );
}}

mount(() => <Composition id="Video" component={{Video}} width={{96}} height={{96}} fps={{30}} durationInFrames={{3}} />);
"##
    );
    let dir = tempfile::tempdir().expect("a temp dir");
    let entry = dir.path().join("video.tsx");
    std::fs::write(&entry, source).expect("writes the composition");
    let out = tempfile::tempdir().expect("an output dir");
    let mut job = FramesJob::new(entry, out.path());
    job.composition = Some("Video".to_owned());
    job.renderer = Renderer::Cpu;
    job.concurrency = Some(workers);
    render_frames(&job, |_| {}).map_err(|error| format!("{error:?}"))?;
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

fn ball(extra: &str) -> String {
    format!(r##"<Mesh geometry="sphere" args={{[0.7, 48, 24]}} rotation={{[0, frame() * 20, 0]}} {extra} />"##)
}

#[test]
fn subsurface_reaches_the_picture_from_tsx() {
    let plain = frames(&ball(r##"material={{ color: "#ddccbb" }}"##), 1);
    let wax = frames(&ball(r##"material={{ color: "#ddccbb", subsurface: 1, subsurfaceColor: "#ff5533" }}"##), 1);
    assert_ne!(plain[0], wax[0]);
}

#[test]
fn fur_reaches_the_picture_from_tsx_at_any_worker_count() {
    let plain = frames(&ball(""), 1);
    let furry = frames(&ball("fur={{ length: 0.2, density: 32 }}"), 1);
    assert_ne!(plain[0], furry[0]);
    assert_ne!(furry[0], furry[2]);
    assert_eq!(furry, frames(&ball("fur={{ length: 0.2, density: 32 }}"), 4));
}

#[test]
fn a_fur_number_that_is_not_finite_is_an_error() {
    for (fur, wanted) in [
        ("length: NaN", "fur length"),
        ("length: 0.2, density: NaN", "fur density"),
        ("length: 0.2, shells: Infinity", "fur shells"),
        ("length: 0.2, seed: NaN", "fur seed"),
    ] {
        let mesh = ball(&format!("fur={{{{ {fur} }}}}"));
        let described = format!(
            r##"<Mesh geometry="plane" material={{{{ map: sceneTexture(sceneDesc({{ camera: {{ position: [0, 0, 3], target: [0, 0, 0] }}, objects: [{{ kind: "mesh", geometry: "sphere", fur: {{ {fur} }} }}] }}), 64, 64) }}}} />"##
        );
        for scene in [mesh, described] {
            let error = drawn(&scene, 1).err().unwrap_or_default();
            assert!(error.contains(&format!("{wanted} must be a finite number")), "{fur}: {error}");
        }
    }
}
