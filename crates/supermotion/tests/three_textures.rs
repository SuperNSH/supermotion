use std::path::{Path, PathBuf};

use supermotion::{FramesJob, Renderer, render_frames};

fn frames(source: &str, workers: usize, renderer: Renderer) -> Vec<Vec<u8>> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let entry = dir.path().join("video.tsx");
    std::fs::write(&entry, source).expect("writes the composition");
    let out = tempfile::tempdir().expect("an output dir");
    let mut job = FramesJob::new(entry, out.path());
    job.composition = Some("Video".to_owned());
    job.renderer = renderer;
    job.concurrency = Some(workers);
    render_frames(&job, |_| {}).expect("renders");
    let mut files: Vec<PathBuf> =
        std::fs::read_dir(out.path()).expect("the frames").map(|entry| entry.expect("a frame").path()).collect();
    files.sort();
    files.iter().map(|path| decode(path)).collect()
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
import {{ Composition, Mesh, proceduralTexture, Scene3D, useCurrentFrame }} from "supermotion";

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
