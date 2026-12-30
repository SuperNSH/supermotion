use std::{
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

use serde_json::{Value, json};
use supermotion::{
    Renderer, StillJob,
    remote::{RemoteAccess, install},
    render_still,
};

static REMOTE_GUARD: Mutex<()> = Mutex::new(());

fn with_isolated_cache(cache: &Path) -> MutexGuard<'static, ()> {
    let guard = REMOTE_GUARD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    install(RemoteAccess::new(false, false).with_cache(cache));
    guard
}

fn read_png_rgba(path: &Path) -> (u32, u32, Vec<u8>) {
    let file = std::fs::File::open(path).expect("open rendered png");
    let decoder = png::Decoder::new(std::io::BufReader::new(file));
    let mut reader = decoder.read_info().expect("read png info");
    let info = reader.info();
    let (width, height) = (info.width, info.height);
    let mut buf = vec![0; reader.output_buffer_size().expect("png output buffer size")];
    reader.next_frame(&mut buf).expect("decode png frame");
    (width, height, buf)
}

fn encode_solid_png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("write png header");
        let pixels: Vec<u8> = std::iter::repeat_n(rgba, (width * height) as usize).flatten().collect();
        writer.write_image_data(&pixels).expect("write png pixels");
    }
    out
}

fn single_smbake_bytes(cache_dir: &Path) -> Vec<u8> {
    let bakes_dir = cache_dir.join("bakes");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&bakes_dir)
        .expect("read bakes directory")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("smbake"))
        .collect();
    files.sort();
    assert_eq!(files.len(), 1, "expected 1 .smbake file in {}", bakes_dir.display());
    std::fs::read(&files[0]).expect("read .smbake file")
}

fn render_physics_tsx(physics_spec: &Value, frame: u32) -> (Vec<u8>, Vec<u8>) {
    let project = tempfile::tempdir().expect("temp project dir");
    let cache = tempfile::tempdir().expect("temp cache dir");
    let _guard = with_isolated_cache(cache.path());
    std::fs::write(project.path().join("nsh.json"), "{}").expect("write nsh.json");
    let entry = project.path().join("scene.tsx");
    let spec_json = serde_json::to_string(physics_spec).expect("serialize physics spec");
    let source = format!(
        r##"import {{ mount }} from "nsh";
import {{ AbsoluteFill, Composition, Light, Mesh, Scene3D, physics, useBake, useCurrentFrame }} from "supermotion";

function Scene() {{
  const sim = useBake("sim");
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{{{ backgroundColor: "#0c1018" }}}}>
      <Scene3D width={{128}} height={{128}} camera={{{{ position: [0, 3, 7], target: [0, 1.5, 0] }}}} environment="none">
        <Light type="directional" position={{[2, 5, 4]}} intensity={{1.5}} />
        <Mesh geometry="box" instances={{sim.instances("arm", frame())}} />
      </Scene3D>
    </AbsoluteFill>
  );
}}

mount(() => (
  <Composition
    id="physics-parity"
    width={{128}}
    height={{128}}
    fps={{30}}
    durationInFrames={{45}}
    component={{Scene}}
    bakes={{() => ({{ sim: physics({spec_json}) }})}}
  />
));
"##
    );
    std::fs::write(&entry, source).expect("write tsx");
    let out = project.path().join("out.png");
    let mut job = StillJob::new(&entry, &out);
    job.frame = frame;
    job.renderer = Renderer::Cpu;
    render_still(&job).expect("render physics still");
    let (_, _, rgba) = read_png_rgba(&out);
    let bake_bytes = single_smbake_bytes(cache.path());
    (bake_bytes, rgba)
}

#[test]
fn rapier3d_rigid_body_and_joints_golden_checksum() {
    let spec = json!({
        "ground": true,
        "bodies": {
            "anchor": { "shape": "box", "size": [0.4, 0.4, 0.4], "type": "fixed", "positions": [0, 3, 0] },
            "arm": { "shape": "box", "size": [0.8, 0.2, 0.2], "positions": [0.4, 3, 0] },
            "pendulum": { "shape": "sphere", "radius": 0.2, "positions": [0.8, 2.5, 0] },
            "slider_base": { "shape": "box", "size": [0.4, 0.4, 0.4], "type": "fixed", "positions": [-2, 1.5, 0] },
            "slider_head": { "shape": "box", "size": [0.3, 0.3, 0.3], "positions": [-2, 1.5, 0.6] },
            "weight": { "shape": "sphere", "radius": 0.2, "positions": [-2, 0.8, 0.6] }
        },
        "joints": [
            { "type": "hinge", "a": "anchor", "b": "arm", "anchorA": [0.2, 0, 0], "anchorB": [-0.4, 0, 0], "axis": [0, 0, 1], "motor": { "speed": 2.0, "maxForce": 5.0 }, "multibody": true },
            { "type": "ball", "a": "arm", "b": "pendulum", "anchorA": [0.4, 0, 0], "anchorB": [0, 0.5, 0], "multibody": true },
            { "type": "slider", "a": "slider_base", "b": "slider_head", "axis": [0, 0, 1], "limits": [-0.2, 1.2] },
            { "type": "spring", "a": "slider_head", "b": "weight", "length": 0.5, "stiffness": 20.0, "damping": 1.0 }
        ]
    });
    let (bake_a, rgba_a) = render_physics_tsx(&spec, 44);
    let (bake_b, rgba_b) = render_physics_tsx(&spec, 44);
    assert_eq!(bake_a, bake_b, "rigid+joints bake bytes match across runs");
    assert_eq!(rgba_a, rgba_b, "rigid+joints rendered pixels match across runs");
    assert_eq!(
        blake3::hash(&bake_a).to_hex().as_str(),
        "3ab49b6fe8598eb81f297af71d9a357dc53e79e27cafa895f963dc36f6c4e174"
    );
}

#[test]
fn rapier3d_cloth_soft_body_and_vehicle_golden_checksum() {
    let spec = json!({
        "ground": true,
        "cloth": { "curtain": { "size": [1.2, 1.2], "position": [0, 3.2, 0], "segments": [6, 6], "pins": ["top"] } },
        "jelly": { "cube": { "size": [0.5, 0.5, 0.5], "position": [1.5, 1.0, 0.0], "segments": [3, 3, 3] } },
        "softRope": { "cord": { "from": [2, 3, 0], "to": [3, 3, 0], "segments": 8, "pins": ["start"] } },
        "balloon": { "b": { "radius": 0.35, "position": [0, 1.2, 1.5], "pressure": 1.1, "segments": 2 } },
        "bodies": {
            "arm": { "shape": "box", "size": [2, 0.4, 1], "positions": [-3, 0.8, 0], "density": 100 },
            "roof_box": { "shape": "box", "size": [0.3, 0.3, 0.3], "positions": [-3, 1.2, 0] }
        },
        "joints": [
            { "type": "fixed", "a": "arm", "b": "roof_box", "anchorA": [0, 0.25, 0], "anchorB": [0, -0.15, 0], "multibody": true }
        ],
        "vehicle": {
            "chassis": "arm",
            "wheels": [
                { "position": [0.8, -0.1, 0.55], "radius": 0.3 },
                { "position": [0.8, -0.1, -0.55], "radius": 0.3 },
                { "position": [-0.8, -0.1, 0.55], "radius": 0.3 },
                { "position": [-0.8, -0.1, -0.55], "radius": 0.3 }
            ],
            "throttle": [{ "frame": 0, "value": 2.5 }, { "frame": 44, "value": 2.5 }]
        }
    });
    let (bake_a, rgba_a) = render_physics_tsx(&spec, 44);
    let (bake_b, rgba_b) = render_physics_tsx(&spec, 44);
    assert_eq!(bake_a, bake_b, "soft+vehicle bake bytes match across runs");
    assert_eq!(rgba_a, rgba_b, "soft+vehicle rendered pixels match across runs");
    let decoded = supermotion_3d::bake::Bake::decode(bake_a.clone()).expect("decodes soft+vehicle bake");
    for track_name in ["curtain", "cube", "cord", "b", "arm", "arm.wheels", "roof_box"] {
        assert!(decoded.track(track_name).is_some(), "missing track {track_name}");
    }
    let arm_track = decoded.track("arm").expect("arm track");
    let start_pos = decoded.pose(arm_track, 0, 0.0).expect("arm pose at 0").position;
    let end_pos = decoded.pose(arm_track, 0, 44.0).expect("arm pose at 44").position;
    assert!(end_pos[0] > start_pos[0] + 0.5, "vehicle drove forward: start={start_pos:?} end={end_pos:?}");
    // why: rapier3d 0.36.1 SoftBody dihedrals call std::f32::acos instead of libm, which differs by 1 ULP between Apple libSystem and glibc libm.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    assert_eq!(
        blake3::hash(&bake_a).to_hex().as_str(),
        "072af48a38ddeb060ced964f482c8df32b1cabe61000e0c9e4f58084598281af"
    );
}

fn render_lottie_tsx(data: &Value, width: u32, height: u32, system_fonts: bool) -> Result<Vec<u8>, supermotion::Error> {
    let dir = tempfile::tempdir().expect("temp lottie dir");
    std::fs::write(dir.path().join("nsh.json"), "{}").expect("write nsh.json");
    let entry = dir.path().join("lottie.tsx");
    let payload = serde_json::to_string(data).expect("serialize lottie json");
    let source = format!(
        r##"import {{ mount }} from "nsh";
import {{ AbsoluteFill, Composition, Lottie }} from "supermotion";
const payload = {payload};
function Scene() {{
  return (
    <AbsoluteFill style={{{{ backgroundColor: "#000000" }}}}>
      <Lottie data={{payload}} />
    </AbsoluteFill>
  );
}}
mount(() => <Composition id="lottie-gap" width={{{width}}} height={{{height}}} fps={{30}} durationInFrames={{30}} component={{Scene}} />);
"##
    );
    std::fs::write(&entry, source).expect("write lottie tsx");
    let out = dir.path().join("lottie.png");
    let mut job = StillJob::new(&entry, &out);
    job.frame = 0;
    job.renderer = Renderer::Cpu;
    job.system_fonts = system_fonts;
    render_still(&job)?;
    let (_, _, rgba) = read_png_rgba(&out);
    Ok(rgba)
}

#[test]
fn lottie_arabic_rtl_shaping_and_color_emoji_render() {
    let arabic = json!({
        "v": "5.7.4", "fr": 30, "ip": 0, "op": 30, "w": 64, "h": 64, "ddd": 0, "assets": [],
        "fonts": {"list": [{"fName": "Sans", "fFamily": "sans-serif", "fStyle": "Regular"}]},
        "layers": [{
            "ddd": 0, "ind": 1, "ty": 5, "nm": "Arabic", "ip": 0, "op": 30,
            "ks": {"p": {"k": [56, 40]}, "o": {"k": 100}},
            "t": {"d": {"k": [{"s": {"f": "Sans", "t": "\u{0645}\u{0631}\u{062D}\u{0628}\u{0627}", "s": 24, "fc": [1, 1, 1], "j": 1}, "t": 0}]}}
        }]
    });
    let arabic_rgba = render_lottie_tsx(&arabic, 64, 64, true).expect("arabic lottie renders");
    assert!(
        arabic_rgba.as_chunks::<4>().0.iter().any(|p| p[0] > 40 || p[1] > 40 || p[2] > 40),
        "Arabic RTL text produces visible shaped glyphs"
    );

    let emoji = json!({
        "v": "5.7.4", "fr": 30, "ip": 0, "op": 30, "w": 64, "h": 64, "ddd": 0, "assets": [],
        "fonts": {"list": [{"fName": "Sans", "fFamily": "sans-serif", "fStyle": "Regular"}]},
        "layers": [{
            "ddd": 0, "ind": 1, "ty": 5, "nm": "Emoji", "ip": 0, "op": 30,
            "ks": {"p": {"k": [16, 44]}, "o": {"k": 100}},
            "t": {"d": {"k": [{"s": {"f": "Sans", "t": "\u{1F600}", "s": 28, "fc": [1, 1, 1]}, "t": 0}]}}
        }]
    });
    let emoji_rgba = render_lottie_tsx(&emoji, 64, 64, true).expect("emoji lottie renders");
    assert!(
        emoji_rgba.as_chunks::<4>().0.iter().any(|p| p[0] > 40 || p[1] > 40 || p[2] > 40),
        "Color emoji renders visible pixels"
    );
}

#[test]
fn lottie_ddd_3d_layer_matrix_and_expression_render() {
    let scene = json!({
        "v": "5.7.4", "fr": 30, "ip": 0, "op": 30, "w": 64, "h": 64, "ddd": 1, "assets": [],
        "layers": [
            {
                "ddd": 1, "ind": 1, "ty": 3, "nm": "Parent3D", "ip": 0, "op": 30,
                "ks": {"p": {"k": [32, 32, 0]}, "ry": {"k": 90}}
            },
            {
                "ddd": 1, "ind": 2, "ty": 1, "nm": "Child3D", "parent": 1, "sc": "#ff0000", "sw": 16, "sh": 16, "ip": 0, "op": 30,
                "ks": {
                    "a": {"k": [8, 8, 0]},
                    "p": {"k": [0, 0, 0], "x": "var w = thisComp.layer('Parent3D').toWorld([0, 0, 0]); var b = fromWorld(w); [b[0], b[1], b[2]]"},
                    "ry": {"k": -90}
                }
            }
        ]
    });
    let rgba = render_lottie_tsx(&scene, 64, 64, false).expect("3d lottie renders");
    let center = &rgba[((32 * 64 + 32) * 4)..((32 * 64 + 32) * 4 + 4)];
    assert!(
        center[0] > 200 && center[1] < 40 && center[2] < 40,
        "3d expression + parent matrix placed red solid at center: {center:?}"
    );
}

#[test]
fn lottie_adjustment_layer_and_remote_image_policy() {
    let adj_scene = json!({
        "v": "5.7.4", "fr": 30, "ip": 0, "op": 30, "w": 32, "h": 32, "ddd": 0, "assets": [],
        "layers": [
            {
                "ty": 1, "adjustmentLayer": 1, "sw": 32, "sh": 32, "nm": "Adj", "ip": 0, "op": 30,
                "ks": {"o": {"k": 100}},
                "masksProperties": [{
                    "mode": "a", "inv": false,
                    "pt": {"k": {"c": true, "v": [[0, 0], [16, 0], [16, 32], [0, 32]], "i": [[0, 0], [0, 0], [0, 0], [0, 0]], "o": [[0, 0], [0, 0], [0, 0], [0, 0]]}}
                }],
                "ef": [{
                    "ty": 20, "nm": "Tint",
                    "ef": [
                        {"ty": 0, "v": {"k": [0, 0, 0, 1]}},
                        {"ty": 0, "v": {"k": [0, 0, 1, 1]}},
                        {"ty": 0, "v": {"k": 100}}
                    ]
                }]
            },
            {
                "ty": 1, "nm": "Backdrop", "sc": "#ffffff", "sw": 32, "sh": 32, "ip": 0, "op": 30,
                "ks": {"o": {"k": 100}}
            }
        ]
    });
    let adj_rgba = render_lottie_tsx(&adj_scene, 32, 32, false).expect("adjustment layer renders");
    let left_px: [u8; 4] = adj_rgba[((8 * 32 + 8) * 4)..((8 * 32 + 8) * 4 + 4)].try_into().unwrap();
    let right_px: [u8; 4] = adj_rgba[((8 * 32 + 24) * 4)..((8 * 32 + 24) * 4 + 4)].try_into().unwrap();
    assert_eq!(left_px, [0, 0, 255, 255]);
    assert_eq!(right_px, [255, 255, 255, 255]);

    let cache = tempfile::tempdir().expect("temp remote cache dir");
    let _guard = with_isolated_cache(cache.path());
    let remote_url = "https://example.com/track3d-lottie-test.png";
    let remote_scene = json!({
        "v": "5.7.4", "fr": 30, "ip": 0, "op": 30, "w": 32, "h": 32, "ddd": 0,
        "assets": [{"id": "img_0", "w": 4, "h": 4, "u": "", "p": remote_url, "e": 0}],
        "layers": [{
            "ddd": 0, "ind": 1, "ty": 2, "nm": "Remote", "refId": "img_0", "ip": 0, "op": 30,
            "ks": {"o": {"k": 100}, "s": {"k": [800, 800]}}
        }]
    });
    let err = render_lottie_tsx(&remote_scene, 32, 32, false)
        .expect_err("uncached remote URL must be rejected without opt-in");
    assert!(err.to_string().contains("--allow-network"), "{err}");

    let media_dir = cache.path().join("media");
    std::fs::create_dir_all(&media_dir).expect("create media cache dir");
    let key = blake3::hash(remote_url.as_bytes()).to_hex().to_string();
    std::fs::write(media_dir.join(format!("{key}.png")), encode_solid_png(4, 4, [0, 255, 0, 255]))
        .expect("seed cached remote image");
    let cached_rgba = render_lottie_tsx(&remote_scene, 32, 32, false).expect("cached remote image resolves offline");
    let center: [u8; 4] = cached_rgba[((16 * 32 + 16) * 4)..((16 * 32 + 16) * 4 + 4)].try_into().unwrap();
    assert_eq!(center, [0, 255, 0, 255]);
}
