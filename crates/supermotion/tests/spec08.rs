use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use supermotion::{FrameRange, FramesJob, Renderer, StillJob, catalogue, render_frames, render_still};
use tempfile::TempDir;

type Image = (usize, Vec<u8>);

fn write_entry(source: &str) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("a temp dir");
    let entry = dir.path().join("entry.tsx");
    std::fs::write(&entry, source).expect("writes the entry");
    (dir, entry)
}

fn decode(path: &Path) -> Image {
    let file = std::io::BufReader::new(std::fs::File::open(path).expect("a frame"));
    let mut reader = png::Decoder::new(file).read_info().expect("a PNG header");
    let mut rgba = vec![0; reader.output_buffer_size().expect("a buffer size")];
    let info = reader.next_frame(&mut rgba).expect("PNG pixels");
    assert_eq!(info.color_type, png::ColorType::Rgba);
    rgba.truncate(info.buffer_size());
    (info.width as usize, rgba)
}

fn pixel((width, rgba): &Image, x: usize, y: usize) -> [u8; 3] {
    let at = (y * width + x) * 4;
    [rgba[at], rgba[at + 1], rgba[at + 2]]
}

fn render_one(entry: &Path, composition: &str, props: Option<Value>, frame: u32) -> Result<Image, String> {
    let out = tempfile::tempdir().expect("an output dir");
    let path = out.path().join("frame.png");
    let mut job = StillJob::new(entry, &path);
    job.composition = Some(composition.to_owned());
    job.renderer = Renderer::Cpu;
    job.props = props;
    job.frame = frame;
    render_still(&job).map_err(|error| error.to_string())?;
    Ok(decode(&path))
}

fn render_all(entry: &Path, composition: &str, start: u32, end: u32) -> Vec<Image> {
    let out = tempfile::tempdir().expect("an output dir");
    let mut job = FramesJob::new(entry, out.path());
    job.composition = Some(composition.to_owned());
    job.renderer = Renderer::Cpu;
    job.frames = Some(FrameRange::new(start, end).expect("a range").into());
    job.concurrency = Some(1);
    render_frames(&job, |_| {}).expect("renders");
    let mut files: Vec<_> =
        std::fs::read_dir(out.path()).expect("the frames").map(|entry| entry.expect("a frame").path()).collect();
    files.sort();
    files.iter().map(|path| decode(path)).collect()
}

#[test]
fn every_catalogue_post_example_renders_and_changes_the_picture() {
    let examples: Vec<_> = catalogue::load()
        .expect("loads the catalogue")
        .into_iter()
        .filter(|entry| {
            entry.name.starts_with("post.")
                && entry.example.starts_with("post={{")
                && !entry.example.contains("assets/")
        })
        .collect();
    for name in [
        "post.outline",
        "post.halftone",
        "post.glitch",
        "post.tiltShift",
        "post.anamorphicFlare",
        "post.ssr",
        "post.gtao",
        "post.aa",
    ] {
        assert!(examples.iter().any(|entry| entry.name == name), "missing catalogue example {name}");
    }
    let components: String = examples
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let example = &entry.example;
            format!(
                "function P{index}() {{ const frame = useCurrentFrame(); return <Scene3D width={{96}} height={{96}} antialias={{1}} background=\"#1a2436\" environment=\"studio\" shadows camera={{{{ position: [2.2, 1.8, 3.8], target: [0, 0.5, 0], fov: 45 }}}} {example}><Stage /></Scene3D>; }}\n"
            )
        })
        .collect();
    let sequences: String = (0..examples.len())
        .map(|index| {
            let frame = index + 1;
            format!(
                "<Sequence from={{{frame}}} durationInFrames={{1}}><AbsoluteFill><P{index} /></AbsoluteFill></Sequence>\n"
            )
        })
        .collect();
    let source = format!(
        r##"import {{ mount }} from "nsh";
import {{ AbsoluteFill, Composition, Light, Mesh, Scene3D, Sequence, useCurrentFrame }} from "supermotion";

function Stage() {{
  return (
    <>
      <Light type="directional" position={{[4, 6, 5]}} intensity={{3}} castShadow shadowBounds={{6}} shadowMapSize={{256}} />
      <Light type="point" position={{[-2.5, 2.5, 2]}} intensity={{8}} color="#ffaa66" />
      <Mesh geometry="plane" args={{[12, 12]}} rotation={{[-90, 0, 0]}} position={{[0, 0, 0]}} material={{{{ color: "#334466", roughness: 0.1, metalness: 0.5 }}}} />
      <Mesh geometry="box" args={{[1.1, 1.2, 1.1]}} position={{[-0.6, 0.6, 0]}} rotation={{[0, 28, 0]}} material={{{{ color: "#e84a2a", roughness: 0.15, metalness: 0.25 }}}} />
      <Mesh geometry="box" args={{[0.45, 2.8, 0.45]}} position={{[-1.3, 1.4, -0.7]}} rotation={{[0, 18, 0]}} material={{{{ color: "#22d3ee", roughness: 0.2 }}}} />
      <Mesh geometry="box" args={{[0.5, 0.35, 0.5]}} position={{[0.4, 0.175, 2.0]}} rotation={{[0, 35, 0]}} material={{{{ color: "#facc15", roughness: 0.2 }}}} />
      <Mesh geometry="sphere" args={{[0.6, 20, 14]}} position={{[0.85, 0.9, -0.3]}} material={{{{ color: "#ffffff", emissive: "#fff8e6", emissiveIntensity: 20 }}}} />
    </>
  );
}}

function Baseline() {{
  return (
    <Scene3D width={{96}} height={{96}} antialias={{1}} background="#1a2436" environment="studio" shadows camera={{{{ position: [2.2, 1.8, 3.8], target: [0, 0.5, 0], fov: 45 }}}}>
      <Stage />
    </Scene3D>
  );
}}

{components}
function PostExamples() {{
  return (
    <>
      <Sequence from={{0}} durationInFrames={{1}}><AbsoluteFill><Baseline /></AbsoluteFill></Sequence>
      {sequences}
    </>
  );
}}

mount(() => <Composition id="post-fx" width={{96}} height={{96}} fps={{30}} durationInFrames={{{}}} component={{PostExamples}} />);
"##,
        examples.len() + 1
    );
    let (_dir, entry) = write_entry(&source);
    let frames = render_all(&entry, "post-fx", 0, examples.len() as u32);
    assert_eq!(frames.len(), examples.len() + 1);
    let baseline = &frames[0];
    let unchanged: Vec<&str> = examples
        .iter()
        .enumerate()
        .filter(|(index, _)| frames[index + 1] == *baseline)
        .map(|(_, entry)| entry.name.as_str())
        .collect();
    assert!(unchanged.is_empty(), "post examples did not change the picture: {unchanged:?}");
}

#[test]
fn non_object_post_settings_fail_with_clear_error() {
    let (_dir, entry) = write_entry(
        r##"import { mount } from "nsh";
import { Composition, Mesh, Scene3D } from "supermotion";

function BadPost({ name = "outline", value = 0.8 }: { name?: string; value?: unknown }) {
  return (
    <Scene3D
      width={96}
      height={96}
      antialias={1}
      background="#000000"
      camera={{ position: [0, 0, 4], target: [0, 0, 0], fov: 45 }}
      post={{ [name]: value } as any}
    >
      <Mesh geometry="box" />
    </Scene3D>
  );
}

mount(() => (
  <Composition
    id="bad-post"
    width={96}
    height={96}
    fps={30}
    durationInFrames={1}
    component={BadPost}
    defaultProps={{ name: "outline", value: 0.8 }}
  />
));
"##,
    );
    for (name, value) in [
        ("outline", json!(0.8)),
        ("ssr", json!(0.6)),
        ("halftone", json!(true)),
        ("glitch", json!(0.5)),
        ("tiltShift", json!(0.4)),
        ("anamorphicFlare", json!([])),
    ] {
        let error = render_one(&entry, "bad-post", Some(json!({ "name": name, "value": value })), 0).expect_err(name);
        let expected = format!("post {name} must be an object of settings");
        assert!(error.contains(&expected), "{name}: {error}");
    }
}

#[test]
fn alpha_test_alone_matches_explicit_mask_alpha_mode() {
    let (_dir, entry) = write_entry(
        r##"import { mount } from "nsh";
import { Composition, Light, Mesh, Scene3D, svgTexture } from "supermotion";

const map = svgTexture(
  '<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect x="0" y="0" width="16" height="32" fill="#ff0000"/></svg>',
  32,
  32,
);

function Quad({ explicit = false }: { explicit?: boolean }) {
  return (
    <Scene3D
      width={96}
      height={96}
      antialias={1}
      background="#0044ff"
      environment="none"
      toneMapping="linear"
      camera={{ position: [0, 0, 3.2], target: [0, 0, 0], fov: 45 }}
    >
      <Light type="directional" position={[0, 0, 5]} intensity={2.5} />
      <Mesh
        geometry="plane"
        args={[2, 2]}
        material={
          explicit ? { map, alphaMode: "mask", alphaTest: 0.5, unlit: true } : { map, alphaTest: 0.5, unlit: true }
        }
      />
    </Scene3D>
  );
}

mount(() => (
  <>
    <Composition id="implicit" width={96} height={96} fps={30} durationInFrames={1} component={Quad} defaultProps={{ explicit: false }} />
    <Composition id="explicit" width={96} height={96} fps={30} durationInFrames={1} component={Quad} defaultProps={{ explicit: true }} />
  </>
));
"##,
    );
    let implicit = render_one(&entry, "implicit", None, 0).expect("implicit alphaTest renders");
    let explicit = render_one(&entry, "explicit", None, 0).expect("explicit mask renders");
    assert!(implicit == explicit, "alphaTest alone differs from alphaMode mask");
    let left = pixel(&implicit, 30, 48);
    let right = pixel(&implicit, 66, 48);
    assert!(left[0] > 128 && left[2] < 64, "opaque left half should be red: {left:?}");
    assert!(right[2] > 128 && right[0] < 64, "masked right half should show blue background: {right:?}");
}

#[test]
fn line_colors_render_per_vertex_and_shadow_cascades_refuses_non_one() {
    let (_dir, entry) = write_entry(
        r##"import { mount } from "nsh";
import { Composition, Light, Line3D, LineSegments3D, Mesh, Scene3D } from "supermotion";

const camera = { position: [0, 0, 5] as [number, number, number], target: [0, 0, 0] as [number, number, number], fov: 45 };

function LineShot() {
  return (
    <Scene3D width={96} height={96} antialias={1} background="#000000" environment="none" toneMapping="linear" camera={camera}>
      <Line3D points={[[-1.5, 0, 0], [1.5, 0, 0]]} width={0.4} colors={["#ff0000", "#0000ff"]} />
    </Scene3D>
  );
}

function SegmentsShot() {
  return (
    <Scene3D width={96} height={96} antialias={1} background="#000000" environment="none" toneMapping="linear" camera={camera}>
      <LineSegments3D
        segments={[[[-1.5, 0.5, 0], [1.5, 0.5, 0]], [[-1.5, -0.5, 0], [1.5, -0.5, 0]]]}
        width={0.35}
        colors={["#ff0000", "#0000ff", "#ff0000", "#0000ff"]}
      />
    </Scene3D>
  );
}

function BadLine() {
  return (
    <Scene3D width={96} height={96} antialias={1} camera={camera}>
      <Line3D points={[[-1, 0, 0], [1, 0, 0]]} colors={["#ff0000"]} />
    </Scene3D>
  );
}

function BadSegments() {
  return (
    <Scene3D width={96} height={96} antialias={1} camera={camera}>
      <LineSegments3D segments={[[[-1, 0, 0], [1, 0, 0]]]} colors={["#ff0000"]} />
    </Scene3D>
  );
}

function Cascades({ count = 4 }: { count?: number }) {
  return (
    <Scene3D width={96} height={96} antialias={1} shadows camera={camera}>
      <Light type="directional" position={[4, 6, 4]} castShadow {...({ shadowCascades: count } as any)} />
      <Mesh geometry="box" />
    </Scene3D>
  );
}

mount(() => (
  <>
    <Composition id="line" width={96} height={96} fps={30} durationInFrames={1} component={LineShot} />
    <Composition id="segments" width={96} height={96} fps={30} durationInFrames={1} component={SegmentsShot} />
    <Composition id="bad-line" width={96} height={96} fps={30} durationInFrames={1} component={BadLine} />
    <Composition id="bad-segments" width={96} height={96} fps={30} durationInFrames={1} component={BadSegments} />
    <Composition id="cascades" width={96} height={96} fps={30} durationInFrames={1} component={Cascades} defaultProps={{ count: 4 }} />
  </>
));
"##,
    );
    let line = render_one(&entry, "line", None, 0).expect("Line3D renders");
    let left = pixel(&line, 16, 48);
    let right = pixel(&line, 80, 48);
    assert!(left[0] > 180 && left[1] < 40 && left[2] < 100, "Line3D left end should be red: {left:?}");
    assert!(right[2] > 180 && right[1] < 40 && right[0] < 100, "Line3D right end should be blue: {right:?}");

    let segments = render_one(&entry, "segments", None, 0).expect("LineSegments3D renders");
    for (label, y) in [("top", 36), ("bottom", 60)] {
        let seg_left = pixel(&segments, 16, y);
        let seg_right = pixel(&segments, 80, y);
        assert!(
            seg_left[0] > 180 && seg_left[1] < 40 && seg_left[2] < 100,
            "LineSegments3D {label} left end should be red: {seg_left:?}"
        );
        assert!(
            seg_right[2] > 180 && seg_right[1] < 40 && seg_right[0] < 100,
            "LineSegments3D {label} right end should be blue: {seg_right:?}"
        );
    }

    let bad_line = render_one(&entry, "bad-line", None, 0).expect_err("mismatched Line3D colors");
    assert!(bad_line.contains("Line3D: colors must have 2 entries to match points, got 1"), "{bad_line}");
    let bad_segments = render_one(&entry, "bad-segments", None, 0).expect_err("mismatched LineSegments3D colors");
    assert!(
        bad_segments.contains("LineSegments3D: colors must have 2 entries to match points, got 1"),
        "{bad_segments}"
    );

    let bad_cascades =
        render_one(&entry, "cascades", Some(json!({ "count": 4 })), 0).expect_err("shadowCascades=4 refused");
    assert!(
        bad_cascades.contains("shadowCascades is not drawn yet; use shadowBounds and shadowMapSize"),
        "{bad_cascades}"
    );
    render_one(&entry, "cascades", Some(json!({ "count": 1 })), 0).expect("shadowCascades=1 renders");
}

#[test]
fn missing_geometry_lists_and_surface_fn_fail_with_clear_errors() {
    let (_dir, entry) = write_entry(
        r#"import { mount } from "nsh";
import { Composition, Extrude3D, Lathe3D, Polygon3D, Scene3D, Surface3D, Tube3D } from "supermotion";

function Missing({ kind = "extrude" }: { kind?: string }) {
  return (
    <Scene3D width={96} height={96} antialias={1} camera={{ position: [0, 0, 4], target: [0, 0, 0], fov: 45 }}>
      {kind === "extrude" ? <Extrude3D depth={0.3} {...({} as any)} /> : null}
      {kind === "extrude-ring" ? <Extrude3D depth={0.3} contours={[null as any]} /> : null}
      {kind === "lathe" ? <Lathe3D {...({} as any)} /> : null}
      {kind === "polygon" ? <Polygon3D {...({} as any)} /> : null}
      {kind === "tube" ? <Tube3D radius={0.1} {...({} as any)} /> : null}
      {kind === "surface" ? <Surface3D {...({} as any)} /> : null}
    </Scene3D>
  );
}

mount(() => (
  <Composition
    id="missing"
    width={96}
    height={96}
    fps={30}
    durationInFrames={1}
    component={Missing}
    defaultProps={{ kind: "extrude" }}
  />
));
"#,
    );
    for (kind, expected) in [
        ("extrude", "Extrude3D: contours must be an array of point rings"),
        ("extrude-ring", "Extrude3D: contours must be an array of point rings"),
        ("lathe", "Lathe3D: points must be an array of [radius, y] pairs"),
        ("polygon", "Polygon3D: points must be an array of [x, y] pairs"),
        ("tube", "Tube3D: path must be an array of [x, y, z] points"),
        ("surface", "Surface3D: fn must be a function (u, v) => [x, y, z]"),
    ] {
        let error = render_one(&entry, "missing", Some(json!({ "kind": kind })), 0).expect_err(kind);
        let lower = error.to_ascii_lowercase();
        assert!(error.contains(expected), "{kind}: {error}");
        assert!(!lower.contains("cannot read"), "{kind}: {error}");
        assert!(!lower.contains("not a function"), "{kind}: {error}");
    }
}

#[test]
fn fluid3d_defaults_to_local_frame_inside_freeze_and_sequence() {
    let (_dir, entry) = write_entry(
        r##"import { mount } from "nsh";
import { AbsoluteFill, Composition, Fluid3D, Freeze, Light, physics, Scene3D, Sequence } from "supermotion";

const tank = () => ({
  tank: physics({
    ground: true,
    walls: { x: [-1.5, 1.5], z: [-1.5, 1.5] },
    water: {
      pool: {
        fill: { box: [1.4, 1.0, 1.4], position: [0, 1.6, 0] },
        drop: 0.2,
        settle: 0,
      },
    },
  } as any),
});

function Tank() {
  return (
    <Scene3D
      width={96}
      height={96}
      antialias={1}
      background="#223344"
      environment="studio"
      camera={{ position: [0, 1.4, 5.2], target: [0, 1.3, 0], fov: 40 }}
    >
      <Light type="directional" position={[3, 6, 5]} intensity={2} />
      <Fluid3D baked="tank" of="pool" material={{ color: "#54bbd6", roughness: 0.1 }} />
    </Scene3D>
  );
}

mount(() => (
  <>
    <Composition
      id="plain"
      width={96}
      height={96}
      fps={30}
      durationInFrames={11}
      bakes={tank}
      component={() => <AbsoluteFill><Tank /></AbsoluteFill>}
    />
    <Composition
      id="freeze"
      width={96}
      height={96}
      fps={30}
      durationInFrames={11}
      bakes={tank}
      component={() => <AbsoluteFill><Freeze frame={5}><Tank /></Freeze></AbsoluteFill>}
    />
    <Composition
      id="seq"
      width={96}
      height={96}
      fps={30}
      durationInFrames={11}
      bakes={tank}
      component={() => <AbsoluteFill><Sequence from={5}><Tank /></Sequence></AbsoluteFill>}
    />
  </>
));
"##,
    );
    let plain = render_all(&entry, "plain", 0, 10);
    assert!(plain[0] != plain[5] && plain[5] != plain[10], "water must move between frames 0, 5, and 10");
    let freeze = render_all(&entry, "freeze", 0, 10);
    assert!(freeze[0] == plain[5], "Freeze frame 0 should match plain frame 5");
    assert!(freeze[10] == plain[5], "Freeze frame 10 should match plain frame 5");
    let seq = render_all(&entry, "seq", 5, 10);
    assert!(seq[0] == plain[0], "Sequence from=5 at frame 5 should match plain frame 0");
    assert!(seq[5] == plain[5], "Sequence from=5 at frame 10 should match plain frame 5");
}
