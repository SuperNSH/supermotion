use std::{
    path::{Path, PathBuf},
    process::Command,
};

use nsh_media::{Hardware, ffmpeg_binary};
use supermotion::{Error, RenderJob, Renderer, Segments, render};

pub(crate) struct Project {
    dir: tempfile::TempDir,
}

pub(crate) struct Rendered {
    pub(crate) painted: u32,
    written: u32,
    pub(crate) colour: [u8; 3],
    video: PathBuf,
}

impl Rendered {
    pub(crate) fn is_red(&self) -> bool {
        i32::from(self.colour[0]) > i32::from(self.colour[2]) + 20
    }

    pub(crate) fn is_blue(&self) -> bool {
        i32::from(self.colour[2]) > i32::from(self.colour[0]) + 20
    }
}

impl Project {
    pub(crate) fn new(scene: &str, frames: u32) -> Self {
        let dir = tempfile::Builder::new().prefix("supermotion-test-segments-").tempdir().expect("a temp dir");
        let source = format!(
            r##"import {{ mount }} from "nsh";
import {{ AbsoluteFill, Audio, Composition, Img, Light, Lottie, Mesh, Scene3D, Video, VolumeMeter }} from "supermotion";

const box = {{ width: 64, height: 64 }};

function Scene() {{
  return <AbsoluteFill style={{{{ backgroundColor: "#000000" }}}}>{scene}</AbsoluteFill>;
}}

mount(() => <Composition id="main" width={{64}} height={{64}} fps={{30}} durationInFrames={{{frames}}} component={{Scene}} />);
"##
        );
        std::fs::write(dir.path().join("video.tsx"), source).expect("writes the composition");
        Self { dir }
    }

    pub(crate) fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn job(&self, name: &str) -> RenderJob {
        let mut job = RenderJob::new(self.path("video.tsx"), self.path(name));
        job.hardware = Hardware::Software;
        job.segments = Segments::Count(2);
        job.cache = Some(self.path("segments"));
        job
    }

    pub(crate) fn render(&self) -> Rendered {
        self.render_with(|_| {})
    }

    fn render_with(&self, configure: impl FnOnce(&mut RenderJob)) -> Rendered {
        self.try_render(configure).expect("renders")
    }

    fn try_render(&self, configure: impl FnOnce(&mut RenderJob)) -> Result<Rendered, Error> {
        let mut job = self.job("out.mp4");
        configure(&mut job);
        let summary = render(&job, |_| {})?;
        Ok(Rendered {
            painted: summary.painted,
            written: summary.painted + summary.deduped,
            colour: average_colour(&job.output),
            video: job.output,
        })
    }

    fn segments(&self) -> Vec<String> {
        let entries = std::fs::read_dir(self.path("segments")).expect("the cache folder");
        entries.map(|entry| entry.expect("an entry").file_name().to_string_lossy().into_owned()).collect()
    }
}

pub(crate) fn have_ffmpeg() -> bool {
    Command::new(ffmpeg_binary()).arg("-version").output().is_ok_and(|output| output.status.success())
}

fn average_colour(video: &Path) -> [u8; 3] {
    let output = Command::new(ffmpeg_binary())
        .args(["-v", "error", "-i"])
        .arg(video)
        .args(["-vf", "scale=1:1:flags=area,format=rgb24", "-frames:v", "1", "-f", "rawvideo", "-"])
        .output()
        .expect("ffmpeg runs");
    output.stdout[..3].try_into().expect("one pixel")
}

pub(crate) fn make(path: &Path, source: &str, options: &[&str]) {
    let status = Command::new(ffmpeg_binary())
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", source])
        .args(options)
        .arg(path)
        .status()
        .expect("ffmpeg runs");
    assert!(status.success(), "{} is made", path.display());
}

pub(crate) fn solid_png(path: &Path, colour: &str) {
    make(path, &format!("color=c={colour}:s=64x64"), &["-frames:v", "1"]);
}

fn replacing_a_file_repaints(scene: &str, name: &str, write: impl Fn(&Path, &str)) {
    if !have_ffmpeg() {
        return;
    }
    let project = Project::new(scene, 12);
    let file = project.path(name);
    write(&file, "red");
    let first = project.render();
    assert!(first.is_red(), "{:?}", first.colour);
    assert_eq!(project.render().painted, 0, "an unchanged render comes from the cache");
    write(&file, "blue");
    let replaced = project.render();
    assert!(replaced.is_blue(), "{name} was replaced, but the video shows {:?}", replaced.colour);
    write(&file, "red");
    let restored = project.render();
    assert!(restored.is_red() && restored.painted == 0, "the first segments are found again: {}", restored.painted);
}

#[test]
fn a_replaced_image_is_drawn() {
    replacing_a_file_repaints(r#"<Img src="asset:/picture.png" style={box} />"#, "picture.png", solid_png);
}

#[test]
fn a_replaced_video_is_drawn() {
    replacing_a_file_repaints(r#"<Video src="clip.mp4" muted style={box} />"#, "clip.mp4", |path, colour| {
        make(path, &format!("color=c={colour}:s=64x64:r=30:d=1"), &["-pix_fmt", "yuv420p"]);
    });
}

#[test]
fn a_replaced_lottie_animation_is_drawn() {
    replacing_a_file_repaints(r#"<Lottie src="solid.json" style={box} />"#, "solid.json", |path, colour| {
        let hex = if colour == "red" { "#ff0000" } else { "#0000ff" };
        let layer = format!(
            r#"{{"ty":1,"ind":1,"sw":64,"sh":64,"sc":"{hex}","ip":0,"op":60,"st":0,"ks":{{"o":{{"a":0,"k":100}},"r":{{"a":0,"k":0}},"p":{{"a":0,"k":[32,32,0]}},"a":{{"a":0,"k":[32,32,0]}},"s":{{"a":0,"k":[100,100,100]}}}}}}"#
        );
        let json = format!(r#"{{"v":"5.7.0","fr":30,"ip":0,"op":60,"w":64,"h":64,"assets":[],"layers":[{layer}]}}"#);
        std::fs::write(path, json).expect("writes the animation");
    });
}

#[test]
fn a_replaced_gltf_model_is_drawn() {
    let scene = r##"<Scene3D width={64} height={64} camera={{ position: [0, 0, 2], target: [0, 0, 0], fov: 40 }} environment="none">
      <Light type="ambient" intensity={2} color="#ffffff" />
      <Mesh src="model.gltf" />
    </Scene3D>"##;
    replacing_a_file_repaints(scene, "model.gltf", |path, colour| {
        let mut model: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/three/slider.gltf")).expect("the fixture");
        let factor = if colour == "red" { [1.0, 0.0, 0.0, 1.0] } else { [0.0, 0.0, 1.0, 1.0] };
        model["materials"][0]["pbrMetallicRoughness"]["baseColorFactor"] = serde_json::json!(factor);
        std::fs::write(path, model.to_string()).expect("writes the model");
    });
}

#[test]
fn a_replaced_file_that_a_gltf_model_names_is_drawn() {
    let scene = r##"<Scene3D width={64} height={64} camera={{ position: [0, 0, 2], target: [0, 0, 0], fov: 40 }} environment="none">
      <Light type="ambient" intensity={2} color="#ffffff" />
      <Mesh src="model.gltf" />
    </Scene3D>"##;
    replacing_a_file_repaints(scene, "paint.png", |path, colour| {
        let mut model: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/three/slider.gltf")).expect("the fixture");
        model["images"] = serde_json::json!([{ "uri": "paint.png" }]);
        model["textures"] = serde_json::json!([{ "source": 0 }]);
        let accessors = model["accessors"].as_array_mut().expect("the accessors");
        let uvs = accessors.len();
        accessors.push(serde_json::json!({ "bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC2" }));
        model["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"] = serde_json::json!(uvs);
        model["materials"][0]["pbrMetallicRoughness"] =
            serde_json::json!({ "baseColorTexture": { "index": 0 }, "metallicFactor": 0 });
        std::fs::write(path.with_file_name("model.gltf"), model.to_string()).expect("writes the model");
        solid_png(path, colour);
    });
}

#[test]
fn a_replaced_sound_that_drives_a_picture_is_measured_again() {
    if !have_ffmpeg() {
        return;
    }
    let project = Project::new(r##"<VolumeMeter src="beat.wav" color="#ffffff" style={box} />"##, 12);
    make(&project.path("beat.wav"), "anullsrc=r=48000", &["-t", "1"]);
    let silent = project.render();
    make(&project.path("beat.wav"), "sine=frequency=440:duration=1,volume=8", &[]);
    let loud = project.render();
    assert!(loud.colour[0] > silent.colour[0] + 20, "{:?} then {:?}", silent.colour, loud.colour);
}

#[test]
fn replaced_music_reaches_the_video_without_repainting_it() {
    if !have_ffmpeg() {
        return;
    }
    let project = Project::new(r#"<Audio src="music.wav" />"#, 30);
    let is_silent = |video: &Path| {
        let output = Command::new(ffmpeg_binary())
            .args(["-hide_banner", "-i"])
            .arg(video)
            .args(["-af", "volumedetect", "-f", "null", "-"])
            .output()
            .expect("ffmpeg runs");
        String::from_utf8_lossy(&output.stderr).contains("max_volume: -91")
    };
    make(&project.path("music.wav"), "anullsrc=r=48000", &["-t", "1"]);
    assert!(is_silent(&project.render().video));
    make(&project.path("music.wav"), "sine=frequency=440:duration=1", &[]);
    let replaced = project.render();
    assert_eq!(replaced.painted, 0, "music shows in no frame");
    assert!(!is_silent(&replaced.video), "the new music is heard");
}

#[test]
fn another_renderer_paints_its_own_segments() {
    if !have_ffmpeg() {
        return;
    }
    let project = Project::new("", 12);
    let on = |renderer: Renderer| project.try_render(|job| job.renderer = renderer);
    assert!(on(Renderer::Cpu).expect("renders on the CPU").painted > 0);
    let gpu = match on(Renderer::Gpu) {
        Ok(gpu) => gpu,
        Err(error) if cfg!(target_os = "macos") => panic!("a Mac has a Metal device: {error}"),
        Err(_) => return,
    };
    assert!(gpu.painted > 0, "the GPU render took the CPU's segments");
    assert_eq!(on(Renderer::Gpu).expect("renders").painted, 0);
    assert_eq!(on(Renderer::Cpu).expect("renders").painted, 0);
}

#[test]
fn an_interrupted_render_keeps_its_finished_segments() {
    if !have_ffmpeg() {
        return;
    }
    let project = Project::new(r#"<Img src="asset:/picture.png" style={box} />"#, 600);
    solid_png(&project.path("picture.png"), "red");
    let folder = project.path("segments");
    let finished = move || {
        let entries = std::fs::read_dir(&folder).into_iter().flatten();
        let names = entries.map(|entry| entry.expect("an entry").file_name().to_string_lossy().into_owned());
        names.filter(|name| !name.starts_with('.') && name.ends_with(".mp4")).count()
    };
    let mut job = project.job("out.mp4");
    job.segments = Segments::Count(10);
    job.scale = 10.0;
    let cancel = job.cancel.clone();
    let watched = finished.clone();
    let error = render(&job, move |_| {
        if watched() > 0 {
            cancel.cancel();
        }
    })
    .expect_err("the render is interrupted");
    assert!(matches!(error, Error::Cancelled), "{error}");
    let after_interrupt = finished();
    assert!((1..10).contains(&after_interrupt), "{after_interrupt} of 10 segments are kept");
    assert!(project.segments().iter().all(|name| !name.starts_with('.')), "{:?}", project.segments());

    let rerun = project.render_with(|job| {
        job.segments = Segments::Count(10);
        job.scale = 10.0;
    });
    assert_eq!(rerun.written as usize, 600 - 60 * after_interrupt, "only the unfinished segments are rendered");
    assert!(rerun.is_red(), "{:?}", rerun.colour);
    assert_eq!(finished(), 10);
}
