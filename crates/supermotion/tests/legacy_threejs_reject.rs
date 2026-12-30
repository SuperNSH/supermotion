use std::path::PathBuf;

use supermotion::{FramesJob, Renderer, compile, render_frames};

fn assert_rejected(files: &[(&str, &str)], nsh_json: Option<&str>) {
    let dir = tempfile::tempdir().expect("temp dir");
    if let Some(json) = nsh_json {
        std::fs::write(dir.path().join("nsh.json"), json).expect("writes nsh.json");
    }
    for (rel, content) in files {
        let path = dir.path().join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("creates parent dir");
        }
        std::fs::write(&path, content).expect("writes source");
    }
    let entry = dir.path().join(files[0].0);
    let err = compile(&entry).expect_err("expected legacy Three.js rejection").to_string();
    assert!(err.contains("ERR_LEGACY_THREEJS_UNSUPPORTED"), "missing error code: {err}");
    assert!(err.contains("<Scene3D>"), "missing <Scene3D> guidance: {err}");
    assert!(err.contains("supermotion-3d"), "missing supermotion-3d guidance: {err}");
    assert!(err.contains("skills/supermotion/reference/porting.md"), "missing porting guide reference: {err}");
}

#[test]
fn rejects_legacy_threejs_imports_and_imperative_runtime_patterns() {
    let cases = [
        r#"import * as THREE from "three"; const r = new THREE.WebGLRenderer();"#,
        r#"import "three";"#,
        r#"import { EffectComposer } from "three/examples/jsm/postprocessing/EffectComposer.js";"#,
        r#"export { Scene } from "three";"#,
        r#"export * from "three/addons/controls/OrbitControls.js";"#,
        r#"const THREE = require("three"); export default THREE;"#,
        r#"export async function load() { return import("three/webgpu"); }"#,
        r#"const renderer = new THREE.WebGLRenderer({ antialias: true }); const scene = new THREE.Scene();"#,
        r#"const renderer = new WebGLRenderer();"#,
        r#"const composer = new EffectComposer(null);"#,
        r#"const controls = new OrbitControls(null, null);"#,
        r#"const cam = new THREE.PerspectiveCamera(45, 16 / 9, 0.1, 100); const m = new THREE.Mesh();"#,
    ];

    for source in cases {
        assert_rejected(&[("video.tsx", source)], None);
    }
}

#[test]
fn rejects_dynamic_threejs_import_via_variable_or_node_modules() {
    let three_pkg_json = r#"{"name":"three","version":"0.170.0","main":"index.js","module":"index.js"}"#;
    let three_index_js =
        "export class Scene {} export class WebGLRenderer {} export default { Scene, WebGLRenderer };\n";

    assert_rejected(
        &[
            ("video.tsx", r#"const pkg = "three"; export async function load() { return import(pkg); }"#),
            ("node_modules/three/package.json", three_pkg_json),
            ("node_modules/three/index.js", three_index_js),
        ],
        None,
    );

    assert_rejected(
        &[
            ("video.tsx", r#"const pkg = "three"; const mod = require(pkg); export default mod;"#),
            ("node_modules/three/package.json", three_pkg_json),
            ("node_modules/three/index.js", three_index_js),
        ],
        None,
    );

    assert_rejected(&[("video.tsx", r#"export async function load() { return import("th" + "ree"); }"#)], None);

    assert_rejected(
        &[
            (
                "video.tsx",
                r#"import { mount } from "nsh";
import { Composition } from "supermotion";
import { pkg } from "./pkg";
export async function load() { return import(pkg); }
mount(() => <Composition id="v" width={64} height={64} fps={30} durationInFrames={1} component={() => null} />);
"#,
            ),
            ("pkg.ts", r#"export const pkg = "three";"#),
            ("node_modules/three/package.json", three_pkg_json),
            ("node_modules/three/index.js", three_index_js),
        ],
        None,
    );

    assert_rejected(
        &[
            (
                "video.tsx",
                r#"import { mount } from "nsh";
import { Composition } from "supermotion";
export async function load(flag: boolean) { const pkg = flag ? "three" : "./ok"; return import(pkg); }
mount(() => <Composition id="v" width={64} height={64} fps={30} durationInFrames={1} component={() => null} />);
"#,
            ),
            ("ok.ts", "export const ok = 1;\n"),
            ("node_modules/three/package.json", three_pkg_json),
            ("node_modules/three/index.js", three_index_js),
        ],
        None,
    );
}

#[test]
fn rejects_legacy_threejs_in_reachable_local_and_aliased_files() {
    assert_rejected(
        &[
            (
                "video.tsx",
                r#"import { mount } from "nsh";
import { Composition } from "supermotion";
import { makeLegacyScene } from "./legacy_scene";
mount(() => <Composition id="v" width={64} height={64} fps={30} durationInFrames={1} component={() => { makeLegacyScene(); return null; }} />);
"#,
            ),
            (
                "legacy_scene.ts",
                r#"import * as THREE from "three";
export function makeLegacyScene() {
  return new THREE.Scene();
}
"#,
            ),
        ],
        None,
    );

    assert_rejected(
        &[
            (
                "video.tsx",
                r#"import { mount } from "nsh";
import { Composition } from "supermotion";
import { start } from "./legacy_jsx.js";
mount(() => <Composition id="v" width={64} height={64} fps={30} durationInFrames={1} component={start} />);
"#,
            ),
            (
                "legacy_jsx.js",
                r#"export function start() {
  const renderer = new WebGLRenderer();
  return <View>{String(Boolean(renderer))}</View>;
}
"#,
            ),
        ],
        None,
    );

    assert_rejected(
        &[
            (
                "video.tsx",
                r#"import { mount } from "nsh";
import { Composition } from "supermotion";
import { setup } from "@legacy/scene";
mount(() => <Composition id="v" width={64} height={64} fps={30} durationInFrames={1} component={() => { setup(); return null; }} />);
"#,
            ),
            (
                "src/scene.ts",
                r#"export function setup() {
  return new THREE.PerspectiveCamera(45, 1, 0.1, 100);
}
"#,
            ),
        ],
        Some(r#"{ "resolve": { "alias": { "@legacy": "./src" } } }"#),
    );
}

#[test]
fn render_frames_fails_early_with_legacy_threejs_error() {
    let dir = tempfile::tempdir().expect("temp dir");
    let entry = dir.path().join("legacy.tsx");
    std::fs::write(
        &entry,
        r#"import * as THREE from "three";
const renderer = new THREE.WebGLRenderer();
export default renderer;
"#,
    )
    .expect("writes entry");
    let out = tempfile::tempdir().expect("out dir");
    let mut job = FramesJob::new(entry, out.path());
    job.renderer = Renderer::Cpu;
    let err = render_frames(&job, |_| {}).expect_err("render_frames rejects legacy script").to_string();
    assert!(err.contains("ERR_LEGACY_THREEJS_UNSUPPORTED"), "{err}");
    assert!(err.contains("skills/supermotion/reference/porting.md"), "{err}");
}

#[test]
fn accepts_declarative_scene3d_and_porting_primitives() {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(
        dir.path().join("three.tsx"),
        r#"export const SCENE_CAMERA = { position: [0, 0, 5] as [number, number, number], target: [0, 0, 0] as [number, number, number], fov: 45 };"#,
    )
    .expect("writes local helper");

    let shader_bundle_entry = dir.path().join("shaders.tsx");
    std::fs::write(
        &shader_bundle_entry,
        r##"import { mount } from "nsh";
import {
  Composition,
  Mesh,
  Points3D,
  Scene3D,
  canvasCompat,
  canvasTexture,
  shaderMaterial,
  surfaceMaterial,
  useCurrentFrame,
  usePixelImage,
  usePixels,
} from "supermotion";
import { SCENE_CAMERA } from "./three";

const HOLO = `fn shade_custom(input: CustomInput) -> vec4f { return vec4f(input.uv.x, 0.4, 0.9, 1.0); }`;
const SURF = `fn surface(input: CustomInput, s: Surface) -> Surface { return s; }`;

function Scene() {
  const frame = useCurrentFrame();
  const tex = canvasTexture("dial", 64, 64, (raw) => {
    const cx = canvasCompat(raw);
    cx.fillStyle = "#38bdf8";
    cx.fillRect(0, 0, 64, 64);
  });
  const px = usePixelImage({
    width: 4,
    height: 4,
    key: "k",
    fill: (rgba) => {
      rgba.fill(255);
    },
  });
  const _read = usePixels;
  void px;
  void _read;
  return (
    <Scene3D width={96} height={96} camera={SCENE_CAMERA}>
      <Mesh geometry="box" args={[1, 1, 1]} material={shaderMaterial(HOLO, { time: frame() / 30 })} />
      <Mesh geometry="sphere" position={[1.2, 0, 0]} material={surfaceMaterial(SURF)} />
      <Mesh geometry="plane" position={[-1.2, 0, 0]} material={{ unlit: true, map: tex }} />
      <Points3D positions={[[0, 0.8, 0], [0.4, 0.8, 0]]} colors={["#f97316", "#a3e635"]} size={0.25} />
    </Scene3D>
  );
}

mount(() => <Composition id="Shaders" width={96} height={96} fps={30} durationInFrames={2} component={Scene} />);
"##,
    )
    .expect("writes declarative shaders scene");
    compile(&shader_bundle_entry)
        .expect("declarative <Scene3D> with shaderMaterial/surfaceMaterial/canvasTexture compiles");

    let render_entry = dir.path().join("renderable.tsx");
    std::fs::write(
        &render_entry,
        r##"import { mount } from "nsh";
import {
  Composition,
  Mesh,
  Points3D,
  Scene3D,
  canvasCompat,
  canvasTexture,
  useCurrentFrame,
} from "supermotion";
import { SCENE_CAMERA } from "./three";

function Scene() {
  const frame = useCurrentFrame();
  const tex = canvasTexture("panel", 64, 64, (raw) => {
    const cx = canvasCompat(raw);
    cx.fillStyle = `rgb(${40 + frame() * 30}, 120, 220)`;
    cx.fillRect(0, 0, 64, 64);
  });
  return (
    <Scene3D width={96} height={96} camera={SCENE_CAMERA} background="#090d16" environment="none" toneMapping="linear">
      <Mesh geometry="plane" args={[2.5, 2.5]} material={{ unlit: true, map: tex }} />
      <Points3D positions={[[0, 0, 1]]} colors={["#f97316"]} size={0.3} />
    </Scene3D>
  );
}

mount(() => <Composition id="Video" width={96} height={96} fps={30} durationInFrames={2} component={Scene} />);
"##,
    )
    .expect("writes renderable scene");
    let out = tempfile::tempdir().expect("out dir");
    let mut job = FramesJob::new(render_entry, out.path());
    job.composition = Some("Video".to_owned());
    job.renderer = Renderer::Cpu;
    job.concurrency = Some(1);
    render_frames(&job, |_| {}).expect("declarative <Scene3D> + canvasTexture + canvasCompat + Points3D renders");
    let mut files: Vec<PathBuf> =
        std::fs::read_dir(out.path()).expect("reads output dir").map(|item| item.expect("dir entry").path()).collect();
    files.sort();
    assert_eq!(files.len(), 2);
}
