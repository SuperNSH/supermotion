use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde_json::{Value, json};
use supermotion::{
    StillJob, render_still,
    review::{self, CheckReport, Finding, Source, WatchedFrame},
};

struct Stage {
    dir: tempfile::TempDir,
}

impl Stage {
    fn new(frames: u32, setup: &str, scene: &str) -> Self {
        let dir = tempfile::Builder::new().prefix("supermotion-watch-").tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("nsh.json"), "{}").expect("nsh.json");
        let video = format!(
            r##"import {{ mount }} from "nsh";
import {{ AbsoluteFill, Composition, Group3D, Light, Mesh, Scene3D, useCurrentFrame }} from "supermotion";

function Scene(props: {{ on: boolean }}) {{
  const frame = useCurrentFrame();
{setup}
  return (
    <AbsoluteFill style={{{{ backgroundColor: "#000000" }}}}>
{scene}
    </AbsoluteFill>
  );
}}

mount(() => (
  <Composition
    id="main"
    width={{320}}
    height={{180}}
    fps={{30}}
    durationInFrames={{{frames}}}
    defaultProps={{{{ on: true }}}}
    component={{Scene}}
  />
));
"##
        );
        std::fs::write(dir.path().join("video.tsx"), video).expect("the entry");
        Self { dir }
    }

    fn still_scene(objects: &str) -> Self {
        Self::new(1, "", &seen_from("{ position: [0, 0, 10], target: [0, 0, 0], fov: 30 }", objects))
    }

    fn entry(&self) -> PathBuf {
        self.dir.path().join("video.tsx")
    }

    fn check(&self, on: bool) -> Result<CheckReport, supermotion::Error> {
        let mut source = Source::new(self.entry());
        source.scale = 1.0;
        source.props = Some(json!({ "on": on }));
        review::check(&source)
    }

    fn run(&self, arguments: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_supermotion"))
            .current_dir(self.dir.path())
            .args(["frame", "video.tsx", "--at", "0"])
            .args(arguments)
            .output()
            .expect("the CLI starts")
    }

    fn cameras(&self, arguments: &[&str]) -> Value {
        let output = self.run(&[arguments, &["--json"]].concat());
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        serde_json::from_slice(&output.stdout).expect("one JSON object")
    }
}

fn seen_from(camera: &str, objects: &str) -> String {
    format!(
        r##"      <Scene3D width={{320}} height={{180}} camera={{() => ({camera})}} environment="none" antialias={{1}}>
        <Light type="ambient" intensity={{() => (props.on ? 2 : 0)}} color="#ffffff" />
{objects}
      </Scene3D>"##
    )
}

fn found<'a>(report: &'a CheckReport, code: &str) -> Vec<&'a Finding> {
    report.findings.iter().filter(|finding| finding.code == code).collect()
}

fn only<'a>(report: &'a CheckReport, code: &str) -> &'a Finding {
    let found = found(report, code);
    assert_eq!(found.len(), 1, "expected one {code} in {:?}", report.findings);
    found[0]
}

fn first_frame<'a>(report: &'a CheckReport, name: &str) -> &'a WatchedFrame {
    let thing = report.watched.iter().find(|thing| thing.name == name);
    &thing.unwrap_or_else(|| panic!("{name} is not in {:?}", report.watched)).frames[0]
}

#[test]
fn watch_hidden_half() {
    let stage = Stage::still_scene(
        r##"        <Mesh geometry="box" args={[2, 2, 0.02]} watch={{ name: "hero", visible: 0.8 }} />
        <Mesh geometry="box" args={[3, 3, 0.02]} position={[-1.5, 0, 1]} watch={{ name: "wall", inside: 0 }} />"##,
    );
    let report = stage.check(true).expect("the scene checks");
    let visible = first_frame(&report, "hero").visible.expect("the hero has a share");
    assert!((visible - 0.5).abs() <= 0.03, "{visible}");
    assert!(first_frame(&report, "wall").visible.is_some_and(|share| share > 0.97), "{:?}", report.watched);
    let finding = only(&report, "MOTION_W020");
    assert_eq!(finding.node.as_deref(), Some("hero"));
    assert!(finding.message.starts_with("`hero` is "), "{}", finding.message);
    assert!(finding.message.ends_with("% hidden at frame 0, by `wall`"), "{}", finding.message);
}

#[test]
fn watch_edge() {
    let stage = Stage::still_scene(
        r##"        <Mesh geometry="box" args={[2, 2, 0.02]} position={[-4.2634, 0, 0]} watch="hero" />"##,
    );
    let report = stage.check(true).expect("the scene checks");
    let inside = first_frame(&report, "hero").inside;
    assert!((inside - 0.75).abs() <= 0.03, "{inside}");
    let finding = only(&report, "MOTION_W021");
    assert!(finding.message.starts_with("`hero` is cut by the left edge at frame 0, "), "{}", finding.message);
    assert_eq!(finding.region.map(|region| region.x), Some(0));
    assert!(found(&report, "MOTION_W020").is_empty(), "{:?}", report.findings);
}

#[test]
fn watch_small() {
    let stage = Stage::still_scene(
        r##"        <Mesh geometry="box" args={[0.4, 0.4, 0.02]} watch={{ name: "hero", size: 0.02 }} />"##,
    );
    let report = stage.check(true).expect("the scene checks");
    let message = &only(&report, "MOTION_W022").message;
    assert!(message.ends_with("of the picture at frame 0, the least asked for is 2%"), "{message}");
}

#[test]
fn watch_dark() {
    let stage = Stage::new(
        40,
        "",
        &seen_from(
            "{ position: [0, 0, 10], target: [0, 0, 0], fov: 30 }",
            r##"        <Mesh geometry="box" args={[2, 2, 0.02]} material={{ color: "#ffffff" }} watch={{ name: "hero", light: 0.12 }} />"##,
        ),
    );
    let dark = stage.check(false).expect("the scene checks");
    let finding = only(&dark, "MOTION_W023");
    assert!(finding.message.starts_with("`hero` is at 0% brightness at frames 0 to 39"), "{}", finding.message);
    let finding = only(&dark, "MOTION_W024");
    assert_eq!(finding.message, "nothing in this scene is brighter than 12% for 40 frames");

    let lit = stage.check(true).expect("the scene checks");
    assert!(found(&lit, "MOTION_W023").is_empty(), "{:?}", lit.findings);
    assert!(found(&lit, "MOTION_W024").is_empty(), "{:?}", lit.findings);
}

#[test]
fn watch_jump_across_a_cut() {
    let stage = Stage::new(
        30,
        "  const side = () => (frame() < 15 ? 3.5 : -3.5);",
        &seen_from(
            "{ position: [side(), 0, 10], target: [side(), 0, 0], fov: 30 }",
            r##"        <Mesh geometry="box" args={[2, 2, 0.02]} watch="hero" />"##,
        ),
    );
    let report = stage.check(true).expect("the scene checks");
    let finding = only(&report, "MOTION_W025");
    assert_eq!(finding.frames.map(|frames| (frames.start, frames.end)), Some((15, 15)));
    assert!(finding.message.starts_with("across the cut at frame 15 the subject jumps "), "{}", finding.message);
    let measured: Vec<u32> = report.watched[0].frames.iter().map(|seen| seen.frame).collect();
    assert_eq!(measured, [0, 10, 14, 15, 25, 29]);
}

#[test]
fn watch_frames_limit_what_is_judged() {
    let stage = Stage::new(
        30,
        "",
        &seen_from(
            "{ position: [0, 0, 10], target: [0, 0, 0], fov: 30 }",
            r##"        <Mesh geometry="box" args={[0.4, 0.4, 0.02]} watch={{ name: "hero", size: 0.02, frames: [10, 19] }} />"##,
        ),
    );
    let report = stage.check(true).expect("the scene checks");
    let measured: Vec<u32> = report.watched[0].frames.iter().map(|seen| seen.frame).collect();
    assert_eq!(measured, [10]);
    assert_eq!(only(&report, "MOTION_W022").frames.map(|frames| frames.start), Some(10));
}

#[test]
fn watch_is_free() {
    let stage = Stage::still_scene(
        r##"        <Group3D rotation={[0.3, 0.5, 0]} watch={() => (props.on ? "pair" : undefined)}>
          <Mesh geometry="sphere" position={[1, 0, 0]} watch={() => (props.on ? { name: "ball", size: 0.5 } : undefined)} />
          <Mesh geometry="box" position={[-1, 0, 0]} />
        </Group3D>
        <Light type="directional" position={[4, 7, 4]} intensity={2} />"##,
    );
    let still = |on: bool| {
        let output = stage.dir.path().join(format!("{on}.png"));
        let mut job = StillJob::new(stage.entry(), &output);
        job.props = Some(json!({ "on": on }));
        render_still(&job).expect("the still renders");
        std::fs::read(output).expect("the still")
    };
    let entry = std::fs::read_to_string(stage.entry()).expect("the entry");
    std::fs::write(stage.entry(), entry.replace("props.on ? 2 : 0", "2")).expect("the entry");
    assert!(still(true) == still(false), "watch changed the picture");
    let report = stage.check(true).expect("the scene checks");
    let names: Vec<&str> = report.watched.iter().map(|thing| thing.name.as_str()).collect();
    assert_eq!(names, ["pair", "ball"]);
    assert!(stage.check(false).expect("the scene checks").watched.is_empty());
}

#[test]
fn watch_says_what_is_wrong_with_it() {
    let message = |watch: &str| {
        let mesh = format!(r##"        <Mesh geometry="box" watch={{{watch}}} />"##);
        Stage::still_scene(&mesh).check(true).expect_err("a wrong watch").to_string()
    };
    assert!(message(r#"{ name: "" }"#).contains("Mesh: watch needs a name"));
    assert!(message(r#"{ name: "hero", visible: 2 }"#).contains("watch visible must be from 0 to 1"));
    assert!(message(r#"{ name: "hero", frames: [9, 2] }"#).contains("watch frames must be [first, last]"));
    assert!(message(r#"{ name: "hero", node: "Head" }"#).contains("node \"Head\" needs a <Mesh src>"));
}

const PAIR: &str = r##"        <Mesh geometry="box" args={[1, 2, 0.6]} position={[-1.2, 1, 0]} watch="hero" />
        <Mesh geometry="box" args={[1, 1.6, 0.6]} position={[1.2, 0.8, 0]} watch="mayor" />
        <Mesh geometry="plane" args={[20, 20]} rotation={[-Math.PI / 2, 0, 0]} />"##;

const STALL: &str = r##"        <Mesh geometry="box" args={[1, 2, 0.6]} position={[0, 1, 0]} watch="hero" />
        <Mesh geometry="box" args={[3, 2.4, 0.2]} position={[0, 1.2, 1.5]} />"##;

const CROWD: &str = r##"        <Mesh geometry="box" args={[0.8, 2, 0.6]} position={[-1.6, 1, 0]} watch="hero" />
        <Mesh geometry="box" args={[0.8, 1.7, 0.6]} position={[0, 0.85, -0.8]} watch="mayor" />
        <Mesh geometry="sphere" args={[0.6]} position={[1.6, 0.6, 0.4]} watch="octopus" />
        <Mesh geometry="box" args={[8, 4, 0.2]} position={[0, 2, -2.5]} />"##;

#[test]
fn frame_same_twice() {
    let stage = Stage::still_scene(PAIR);
    let list = |workers: &str| {
        stage.cameras(&["--subjects", "hero:0.8,mayor", "--try", "40", "--concurrency", workers])["cameras"].clone()
    };
    let one = list("1");
    assert_eq!(one.as_array().map(Vec::len), Some(6));
    assert_eq!(one, list("8"));
}

#[test]
fn frame_beats_random() {
    for (scene, subjects) in
        [(PAIR, "hero:0.8,mayor:0.8"), (STALL, "hero:1"), (CROWD, "hero:0.6,mayor:0.5,octopus:0.3")]
    {
        let found = Stage::still_scene(scene).cameras(&["--subjects", subjects, "--top", "24"]);
        let cameras = found["cameras"].as_array().expect("cameras");
        let score = |camera: &Value| camera["score"].as_f64().expect("a score");
        assert!(score(&cameras[0]) > score(&cameras[cameras.len() - 1]), "{subjects}: {cameras:?}");
        let framed = cameras[0]["shots"][0]["subjects"].as_array().expect("subjects");
        assert_eq!(framed.len(), subjects.split(',').count());
        for subject in framed {
            for key in ["visible", "inside"] {
                assert!(subject[key].as_f64().is_some_and(|share| share >= 0.8), "{subjects}: {subject}");
            }
        }
    }
}

fn side_of_the_line(shot: &Value) -> bool {
    shot["camera"]["position"][2].as_f64().expect("a position") > 0.0
}

#[test]
fn frame_pairs_stay_on_one_side_of_the_line() {
    let stage = Stage::new(2, "", &seen_from("{ position: [0, 0, 10], target: [0, 0, 0], fov: 30 }", PAIR));
    let found = stage.cameras(&["--until", "1", "--subjects", "hero,mayor", "--try", "60"]);
    assert!(found["refused"].is_u64(), "{found}");
    let cameras = found["cameras"].as_array().expect("cameras");
    assert!(!cameras.is_empty());
    for camera in cameras {
        let shots = camera["shots"].as_array().expect("shots");
        assert_eq!(shots.iter().map(|shot| shot["frame"].as_u64()).collect::<Vec<_>>(), [Some(0), Some(1)]);
        assert_eq!(side_of_the_line(&shots[0]), side_of_the_line(&shots[1]), "{camera}");
    }
}

fn png_size(path: &Path) -> (u32, u32) {
    let file = std::fs::File::open(path).expect("the sheet");
    let reader = png::Decoder::new(std::io::BufReader::new(file)).read_info().expect("a PNG");
    (reader.info().width, reader.info().height)
}

#[test]
fn frame_writes_a_sheet_and_props_to_paste() {
    let stage = Stage::still_scene(PAIR);
    let output = stage.run(&["--subjects", "hero", "--try", "20", "--top", "3", "-o", "cameras.png"]);
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(text.matches("camera={{ position: [").count(), 3, "{text}");
    let (width, height) = png_size(&stage.dir.path().join("cameras.png"));
    assert!(width > 3 * 480 && height > 270, "{width}x{height}");
}

#[test]
fn frame_names_what_a_scene_has() {
    let output = Stage::still_scene(PAIR).run(&["--subjects", "hero,kai"]);
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(message.contains("shows every subject: it has only `hero`, `mayor`"), "{message}");
}
