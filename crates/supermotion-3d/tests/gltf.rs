#![cfg(feature = "gpu")]

use std::path::Path;
use std::sync::Arc;

use base64::Engine as _;
use glam::Vec3;
use serde_json::{Value, json};
use supermotion_3d::{
    Assets, Environment, Image, Light, LightKind, ModelAsset, ModelPart, Object, Result, Scene, Selector, Texture,
    ToneMapping, gltf_external_files, load_gltf, load_gltf_asset, load_gltf_asset_with, load_gltf_from_path,
    parse_scene, render, resolve_gltf_file,
};

#[path = "gltf/formats.rs"]
mod formats;
#[path = "gltf/materials.rs"]
mod materials;
#[path = "gltf/meshes.rs"]
mod meshes;

const SIZE: u32 = 64;
const QUAD: [[f32; 3]; 4] = [[-0.5, 0.5, 0.0], [0.5, 0.5, 0.0], [0.5, -0.5, 0.0], [-0.5, -0.5, 0.0]];
const UVS: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
const MIRRORED_UVS: [[f32; 2]; 4] = [[1.0, 0.0], [0.0, 0.0], [0.0, 1.0], [1.0, 1.0]];
const HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;

#[derive(Default)]
struct Glb {
    bytes: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Glb {
    fn view(&mut self, raw: &[u8], stride: Option<usize>) -> usize {
        self.bytes.resize(self.bytes.len().next_multiple_of(4), 0);
        let mut view = json!({"buffer": 0, "byteOffset": self.bytes.len(), "byteLength": raw.len()});
        if let Some(stride) = stride {
            view["byteStride"] = json!(stride);
        }
        self.views.push(view);
        self.bytes.extend_from_slice(raw);
        self.views.len() - 1
    }

    fn accessor(&mut self, component: u32, kind: &str, count: usize, raw: &[u8], stride: Option<usize>) -> usize {
        let view = self.view(raw, stride);
        self.accessors.push(json!({"bufferView": view, "componentType": component, "count": count, "type": kind}));
        self.accessors.len() - 1
    }

    fn floats<const N: usize>(&mut self, values: &[[f32; N]]) -> usize {
        let raw: Vec<u8> = values.iter().flatten().flat_map(|value| value.to_le_bytes()).collect();
        let kind = ["SCALAR", "VEC2", "VEC3", "VEC4"][N - 1];
        let index = self.accessor(5126, kind, values.len(), &raw, None);
        if N == 3 {
            for (key, pick) in [("min", f32::min as fn(f32, f32) -> f32), ("max", f32::max)] {
                let bound = |axis: usize| values.iter().map(|value| value[axis]).reduce(pick).expect("a value");
                self.accessors[index][key] = json!([bound(0), bound(1), bound(2)]);
            }
        }
        index
    }

    fn indices(&mut self) -> usize {
        self.accessor(5121, "SCALAR", 6, &[0, 2, 1, 0, 3, 2], None)
    }

    fn quad(&mut self, material: usize) -> Value {
        let attributes = json!({
            "POSITION": self.floats(&QUAD),
            "NORMAL": self.floats(&[[0.0, 0.0, 1.0]; 4]),
            "TEXCOORD_0": self.floats(&UVS),
            "TEXCOORD_1": self.floats(&MIRRORED_UVS),
        });
        json!({"attributes": attributes, "indices": self.indices(), "material": material})
    }

    fn finish(&self, mut document: Value) -> Vec<u8> {
        document["asset"] = json!({"version": "2.0"});
        document["accessors"] = json!(self.accessors);
        document["bufferViews"] = json!(self.views);
        let mut buffers = vec![json!({"byteLength": self.bytes.len()})];
        buffers.extend(document["buffers"].as_array().into_iter().flatten().cloned());
        document["buffers"] = json!(buffers);
        let mut text = document.to_string().into_bytes();
        text.resize(text.len().next_multiple_of(4), b' ');
        let mut bytes = self.bytes.clone();
        bytes.resize(bytes.len().next_multiple_of(4), 0);
        let mut out = b"glTF".to_vec();
        for word in [2, (28 + text.len() + bytes.len()) as u32, text.len() as u32, 0x4E4F_534A] {
            out.extend(word.to_le_bytes());
        }
        out.extend(&text);
        out.extend((bytes.len() as u32).to_le_bytes());
        out.extend(0x004E_4942u32.to_le_bytes());
        out.extend(&bytes);
        out
    }
}

fn png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().expect("a header").write_image_data(rgba).expect("pixels");
    out
}

fn data_uri(bytes: &[u8]) -> String {
    format!("data:application/octet-stream;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))
}

fn quad_model(material: Value, image: &[u8]) -> Vec<u8> {
    let mut glb = Glb::default();
    let quad = glb.quad(0);
    glb.finish(json!({
        "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0}],
        "meshes": [{"primitives": [quad]}],
        "materials": [material],
        "samplers": [{"magFilter": 9728, "wrapS": 33071, "wrapT": 33071}],
        "images": [{"uri": data_uri(image)}],
        "textures": [{"source": 0, "sampler": 0}]
    }))
}

fn light(kind: LightKind, position: Vec3, intensity: f32) -> Light {
    let mut light = Light::default();
    light.kind = kind;
    light.position = position;
    light.intensity = intensity;
    light
}

fn scene(parts: Vec<ModelPart>, lights: Vec<Light>) -> Scene {
    let mut scene = Scene::default();
    scene.camera.position = Vec3::new(0.0, 0.0, 2.0);
    scene.environment = Environment::None;
    scene.tone_mapping = ToneMapping::Linear;
    scene.antialias = 1;
    scene.lights = lights;
    scene.objects = parts
        .into_iter()
        .map(|part| Object::Mesh { mesh: part.mesh, matrix: part.matrix, material: part.material })
        .collect();
    scene
}

fn flat(parts: Vec<ModelPart>) -> Scene {
    scene(parts, vec![light(LightKind::Ambient, Vec3::ZERO, 1.0)])
}

// why: Dx12's software adapter hangs, and Mesa's crashes, when test threads open and drop devices concurrently.
fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
    static SHARED: std::sync::OnceLock<Option<(wgpu::Device, wgpu::Queue)>> = std::sync::OnceLock::new();
    SHARED.get_or_init(open_device).clone()
}

fn open_device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok();
    let Some(adapter) = adapter else {
        if cfg!(target_os = "macos") {
            panic!("a Mac has a Metal adapter");
        }
        eprintln!("skipped: no GPU adapter on this machine");
        return None;
    };
    let limits = wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits());
    let descriptor = wgpu::DeviceDescriptor { required_limits: limits, ..Default::default() };
    Some(pollster::block_on(adapter.request_device(&descriptor)).expect("the adapter opens a device"))
}

fn pictures(scene: &Scene) -> Result<Vec<(&'static str, Image)>> {
    let cpu = render(scene, SIZE, SIZE, 1)?;
    assert_eq!(cpu.rgba, render(scene, SIZE, SIZE, 4)?.rgba, "one and four threads paint the same bytes");
    let mut out = vec![("CPU", cpu)];
    if let Some((device, queue)) = device() {
        out.push(("GPU", supermotion_3d::gpu::render_gpu(&device, &queue, scene, SIZE, SIZE)?.read(&device, &queue)?));
    }
    Ok(out)
}

fn at(image: &Image, x: u32, y: u32) -> [u8; 4] {
    let start = ((y * image.width + x) * 4) as usize;
    image.rgba[start..start + 4].try_into().expect("a pixel")
}

fn painted(image: &Image) -> usize {
    image.rgba.as_chunks::<4>().0.iter().filter(|pixel| pixel[3] > 0).count()
}

fn error_of<T>(result: Result<T>) -> String {
    result.err().expect("an error").message().to_owned()
}

fn turning_model(interpolation: &str, output: &[[f32; 4]]) -> Result<ModelAsset> {
    let mut glb = Glb::default();
    let quad = glb.quad(0);
    let (times, output) = (glb.floats(&[[0.0], [1.0]]), glb.floats(output));
    load_gltf_asset(&glb.finish(json!({
        "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0, "scale": [1.0, 0.3, 1.0]}],
        "meshes": [{"primitives": [quad]}],
        "materials": [{"pbrMetallicRoughness": {"metallicFactor": 0}}],
        "animations": [{
            "samplers": [{"input": times, "interpolation": interpolation, "output": output}],
            "channels": [{"sampler": 0, "target": {"node": 0, "path": "rotation"}}]
        }]
    })))
}

#[test]
fn a_cubic_spline_rotation_reaches_its_keys_and_stays_a_unit_turn_between_them() -> Result<()> {
    let still = [0.0; 4];
    let (start, end) = ([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, HALF, HALF]);
    let linear = turning_model("LINEAR", &[start, end])?;
    let spline = turning_model("CUBICSPLINE", &[still, start, still, still, end, still])?;
    let pose = |asset: &ModelAsset, time| asset.evaluate(Some(Selector::Index(0)), time, false);
    for time in [0.0, 1.0] {
        assert_eq!(
            render(&flat(pose(&spline, time)?), SIZE, SIZE, 1)?.rgba,
            render(&flat(pose(&linear, time)?), SIZE, SIZE, 1)?.rgba,
            "the spline and the linear turn paint the same key at {time}"
        );
    }
    let upright = render(&flat(pose(&spline, 1.0)?), SIZE, SIZE, 1)?;
    assert!(at(&upright, 32, 18)[3] > 0 && at(&upright, 18, 32)[3] == 0, "the wide bar stands upright at its last key");
    let middle = pose(&spline, 0.5)?[0].matrix.transform_vector3(Vec3::X);
    assert!((middle - Vec3::new(HALF, HALF, 0.0)).length() < 1e-5, "half way is a unit 45 degree turn: {middle}");
    let negated = [0.0, 0.0, -HALF, -HALF];
    let through_w = turning_model("CUBICSPLINE", &[still, [0.0, 0.0, 0.0, -1.0], still, still, negated, still])?;
    let end = pose(&through_w, 1.0)?[0].matrix.transform_vector3(Vec3::X);
    assert!((end - Vec3::Y).length() < 1e-5, "the sign of w is kept: {end}");
    Ok(())
}

fn skinned_model(broken_clip: bool) -> Vec<u8> {
    let mut glb = Glb::default();
    let mut quad = glb.quad(0);
    quad["attributes"]["JOINTS_0"] = json!(glb.accessor(5121, "VEC4", 4, &[0; 16], None));
    quad["attributes"]["WEIGHTS_0"] = json!(glb.floats(&[[1.0, 0.0, 0.0, 0.0]; 4]));
    let mut document = json!({
        "scenes": [{"nodes": [0, 1]}],
        "nodes": [
            {"mesh": 0, "skin": 0, "translation": [50.0, 0.0, 0.0]},
            {"name": "Arm", "children": [2]},
            {"name": "Hand", "scale": [1.0, 0.3, 1.0]}
        ],
        "meshes": [{"primitives": [quad]}],
        "skins": [{"joints": [2]}],
        "materials": [{"pbrMetallicRoughness": {"metallicFactor": 0}}]
    });
    if broken_clip {
        let (times, output) = (glb.floats(&[[1.0], [0.0]]), glb.floats(&[[0.0; 3]; 2]));
        document["animations"] = json!([{
            "samplers": [{"input": times, "output": output}],
            "channels": [{"sampler": 0, "target": {"node": 1, "path": "translation"}}]
        }]);
    }
    glb.finish(document)
}

struct Models(Arc<ModelAsset>);

impl Models {
    fn new(bytes: &[u8]) -> Result<Self> {
        load_gltf_asset(bytes).map(|asset| Self(Arc::new(asset)))
    }

    fn scene(&mut self, kind: &str, fields: Value) -> Result<Scene> {
        let mut object = json!({"kind": kind, "component": "Mesh", "src": "model.glb"});
        object.as_object_mut().expect("an object").extend(fields.as_object().expect("fields").clone());
        let scene = json!({
            "camera": {"position": [0, 0, 2], "target": [0, 0, 0], "up": [0, 1, 0], "fov": 45, "near": 0.1, "far": 100},
            "environment": "none",
            "toneMapping": "linear",
            "lights": [{"type": "ambient", "intensity": 1}],
            "antialias": 1,
            "objects": [object]
        });
        parse_scene(&scene.to_string(), self)
    }
}

impl Assets for Models {
    fn model(&mut self, _src: &str) -> Result<Arc<Vec<ModelPart>>> {
        self.0.evaluate(None, 0.0, false).map(Arc::new)
    }

    fn model_asset(&mut self, _src: &str) -> Result<Option<Arc<ModelAsset>>> {
        Ok(Some(self.0.clone()))
    }

    fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
        Err(supermotion_3d::Error::new(format!("no texture {src}")))
    }
}

#[test]
fn a_still_skinned_model_and_its_edges_stand_where_the_skeleton_puts_them() -> Result<()> {
    let bytes = skinned_model(false);
    for (renderer, image) in pictures(&flat(load_gltf(&bytes)?))? {
        assert!(at(&image, 20, 32)[3] > 0, "{renderer}: the quad follows its joint, not its node 50 units away");
        assert_eq!(at(&image, 32, 20)[3], 0, "{renderer}: the joint's scale flattens it");
    }
    let mut models = Models::new(&bytes)?;
    let edges = models.scene("edges", json!({"width": 0.05}))?;
    for (renderer, image) in pictures(&edges)? {
        assert!(at(&image, 32, 26)[3] > 0, "{renderer}: the outline follows the joint too");
    }
    Ok(())
}

#[test]
fn a_broken_clip_fails_when_it_plays_and_leaves_the_still_model_usable() -> Result<()> {
    let asset = load_gltf_asset(&skinned_model(true))?;
    assert_eq!(asset.evaluate(None, 0.0, false)?.len(), 1);
    let message = error_of(asset.evaluate(Some(Selector::Index(0)), 0.0, false));
    assert!(message.contains("keyframe times out of order"), "{message}");
    Ok(())
}

#[test]
fn every_documented_extension_loads_when_a_file_requires_it_and_others_fail_by_name() -> Result<()> {
    let white = png(1, 1, &[255; 4]);
    let documented = include_str!("../../../skills/supermotion/reference/three.md");
    for (extension, on_texture, value) in [
        ("KHR_materials_anisotropy", false, json!({"anisotropyStrength": 0.5})),
        ("KHR_materials_clearcoat", false, json!({"clearcoatFactor": 1.0})),
        ("KHR_materials_emissive_strength", false, json!({"emissiveStrength": 2.0})),
        ("KHR_materials_ior", false, json!({"ior": 1.4})),
        ("KHR_materials_iridescence", false, json!({"iridescenceFactor": 1.0})),
        ("KHR_materials_sheen", false, json!({"sheenColorFactor": [1.0, 1.0, 1.0]})),
        ("KHR_materials_transmission", false, json!({"transmissionFactor": 0.5})),
        ("KHR_materials_unlit", false, json!({})),
        ("KHR_materials_volume", false, json!({"thicknessFactor": 0.5})),
        ("KHR_mesh_quantization", false, Value::Null),
        ("KHR_texture_transform", true, json!({"scale": [2.0, 2.0]})),
        ("EXT_texture_webp", true, Value::Null),
        ("EXT_meshopt_compression", false, Value::Null),
        ("KHR_draco_mesh_compression", false, Value::Null),
        ("KHR_lights_punctual", false, Value::Null),
        ("KHR_materials_dispersion", false, json!({"dispersion": 0.3})),
        ("KHR_materials_specular", false, json!({"specularFactor": 0.5})),
        ("KHR_materials_variants", false, Value::Null),
        ("KHR_meshopt_compression", false, Value::Null),
        ("KHR_texture_basisu", true, Value::Null),
    ] {
        assert!(documented.contains(extension), "three.md names {extension}");
        let mut material = json!({"pbrMetallicRoughness": {"baseColorTexture": {"index": 0}}});
        let holder = if on_texture { &mut material["pbrMetallicRoughness"]["baseColorTexture"] } else { &mut material };
        if !value.is_null() {
            holder["extensions"] = json!({extension: value});
        }
        let mut glb = Glb::default();
        let quad = glb.quad(0);
        let bytes = glb.finish(json!({
            "extensionsUsed": [extension],
            "extensionsRequired": [extension],
            "scenes": [{"nodes": [0]}],
            "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [quad]}],
            "materials": [material],
            "images": [{"uri": data_uri(&white)}],
            "textures": [{"source": 0}]
        }));
        let parts = load_gltf(&bytes).unwrap_or_else(|error| panic!("{extension}: {error}"));
        let image = render(&flat(parts), SIZE, SIZE, 1)?;
        assert!(painted(&image) > 500, "{extension}: the quad paints");
    }
    let mut glb = Glb::default();
    let quad = glb.quad(0);
    let message = error_of(load_gltf(&glb.finish(json!({
        "extensionsUsed": ["EXT_mesh_gpu_instancing", "KHR_materials_unlit", "MSFT_lod"],
        "extensionsRequired": ["EXT_mesh_gpu_instancing", "KHR_materials_unlit", "MSFT_lod"],
        "nodes": [{"mesh": 0}],
        "meshes": [{"primitives": [quad]}],
        "materials": [{}]
    }))));
    assert!(message.ends_with("not supported: EXT_mesh_gpu_instancing, MSFT_lod"), "{message}");
    Ok(())
}

#[test]
fn a_webp_only_texture_paints() -> Result<()> {
    let mut webp = Vec::new();
    image_webp::WebPEncoder::new(&mut webp)
        .encode(&[0, 0, 255, 255], 1, 1, image_webp::ColorType::Rgba8)
        .expect("a WebP");
    let mut glb = Glb::default();
    let quad = glb.quad(0);
    let bytes = glb.finish(json!({
        "extensionsUsed": ["EXT_texture_webp"],
        "extensionsRequired": ["EXT_texture_webp"],
        "nodes": [{"mesh": 0}],
        "meshes": [{"primitives": [quad]}],
        "materials": [{"pbrMetallicRoughness": {"metallicFactor": 0, "baseColorTexture": {"index": 0}}}],
        "images": [{"uri": data_uri(&webp)}],
        "textures": [{"extensions": {"EXT_texture_webp": {"source": 0}}}]
    }));
    let pixel = at(&render(&flat(load_gltf(&bytes)?), SIZE, SIZE, 1)?, 32, 32);
    assert!(pixel[2] > 200 && pixel[0] < 20, "the WebP is blue: {pixel:?}");
    Ok(())
}

#[test]
fn a_quantized_mesh_paints_the_same_bytes_as_its_float_original() -> Result<()> {
    let checker = png(2, 1, &[255, 0, 0, 255, 0, 0, 255, 255]);
    let document = |quad: Value, node: Value| {
        json!({
            "extensionsUsed": ["KHR_mesh_quantization"],
            "extensionsRequired": ["KHR_mesh_quantization"],
            "nodes": [node],
            "meshes": [{"primitives": [quad]}],
            "materials": [{"pbrMetallicRoughness": {"metallicFactor": 0, "baseColorTexture": {"index": 0}}}],
            "images": [{"uri": data_uri(&checker)}],
            "textures": [{"source": 0}]
        })
    };
    let mut float = Glb::default();
    let quad = float.quad(0);
    let float = float.finish(document(quad, json!({"mesh": 0})));

    let mut packed = Glb::default();
    let positions: Vec<u8> = [[0u16, 2], [2, 2], [2, 0], [0, 0]]
        .iter()
        .flat_map(|[x, y]| [*x, *y, 0, 0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let positions = packed.accessor(5123, "VEC3", 4, &positions, Some(8));
    packed.accessors[positions]["min"] = json!([0, 0, 0]);
    packed.accessors[positions]["max"] = json!([2, 2, 0]);
    let normals = packed.accessor(5120, "VEC3", 4, &[0, 0, 127, 0].repeat(4), Some(4));
    packed.accessors[normals]["normalized"] = json!(true);
    let uvs = packed.accessor(5121, "VEC2", 4, &[0, 0, 0, 0, 255, 0, 0, 0, 255, 255, 0, 0, 0, 255, 0, 0], Some(4));
    packed.accessors[uvs]["normalized"] = json!(true);
    let attributes = json!({"POSITION": positions, "NORMAL": normals, "TEXCOORD_0": uvs});
    let quad = json!({"attributes": attributes, "indices": packed.indices(), "material": 0});
    let node = json!({"mesh": 0, "scale": [0.5, 0.5, 0.5], "translation": [-0.5, -0.5, 0.0]});
    let packed = packed.finish(document(quad, node));

    let sun = || vec![light(LightKind::Directional, Vec3::new(0.0, 1.0, 1.0), 3.0)];
    let (float, packed) = (pictures(&scene(load_gltf(&float)?, sun()))?, pictures(&scene(load_gltf(&packed)?, sun()))?);
    for ((renderer, float), (_, packed)) in float.iter().zip(&packed) {
        assert!(painted(float) > 500, "{renderer}: the quad paints");
        assert_eq!(float.rgba, packed.rgba, "{renderer}: quantized and float quads paint the same bytes");
    }
    Ok(())
}

#[test]
fn integer_rotation_keys_are_read_as_a_turn() -> Result<()> {
    let mut glb = Glb::default();
    let quad = glb.quad(0);
    let times = glb.floats(&[[0.0], [1.0]]);
    let keys: Vec<u8> = [0i16, 0, 0, 32767, 0, 0, 32767, 0].iter().flat_map(|key| key.to_le_bytes()).collect();
    let output = glb.accessor(5122, "VEC4", 2, &keys, None);
    glb.accessors[output]["normalized"] = json!(true);
    let asset = load_gltf_asset(&glb.finish(json!({
        "nodes": [{"mesh": 0}],
        "meshes": [{"primitives": [quad]}],
        "materials": [{}],
        "animations": [{
            "samplers": [{"input": times, "output": output}],
            "channels": [{"sampler": 0, "target": {"node": 0, "path": "rotation"}}]
        }]
    })))?;
    let half = asset.evaluate(Some(Selector::Index(0)), 0.5, false)?[0].matrix.transform_vector3(Vec3::X);
    assert!((half - Vec3::Y).length() < 1e-5, "half of a 180 degree turn: {half}");
    Ok(())
}

fn split_model(buffer: &str, image: &str) -> (Vec<u8>, Vec<u8>) {
    let mut glb = Glb::default();
    let quad = glb.quad(0);
    let document = json!({
        "asset": {"version": "2.0"},
        "nodes": [{"mesh": 0}],
        "meshes": [{"primitives": [quad]}],
        "materials": [{"pbrMetallicRoughness": {"metallicFactor": 0, "baseColorTexture": {"index": 0}}}],
        "images": [{"uri": image}],
        "textures": [{"source": 0}],
        "accessors": glb.accessors,
        "bufferViews": glb.views,
        "buffers": [{"byteLength": glb.bytes.len(), "uri": buffer}]
    });
    (document.to_string().into_bytes(), glb.bytes)
}

#[test]
fn external_files_are_read_beside_the_model_and_never_outside_the_app() -> Result<()> {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join("external-files");
    let (app, chair) = (base.join("app"), base.join("app/chair"));
    std::fs::create_dir_all(app.join("shared")).expect("a folder");
    std::fs::create_dir_all(chair.join("my textures")).expect("a folder");
    let green = png(1, 1, &[0, 255, 0, 255]);
    let (gltf, bin) = split_model("mesh.bin", "my%20textures\\wood.png");
    for (path, bytes) in [
        (base.join("secret.png"), &green),
        (app.join("shared/wood.png"), &green),
        (chair.join("my textures/wood.png"), &green),
        (chair.join("mesh.bin"), &bin),
        (chair.join("scene.gltf"), &gltf),
    ] {
        std::fs::write(path, bytes).expect("a file");
    }
    assert_eq!(gltf_external_files(&gltf)?, ["mesh.bin", "my textures/wood.png"]);
    let pixel = at(&render(&flat(load_gltf_from_path(&chair.join("scene.gltf"))?), SIZE, SIZE, 1)?, 32, 32);
    assert!(pixel[1] > 200 && pixel[0] < 20, "the texture beside the model is green: {pixel:?}");
    assert!(error_of(load_gltf(&gltf)).contains("\"mesh.bin\""), "bytes alone name the missing file");

    let load = |image: &str| {
        let (gltf, _) = split_model("mesh.bin", image);
        load_gltf_asset_with(&gltf, &mut |name| {
            let path = resolve_gltf_file(&chair, &app, name)?;
            Ok(std::fs::read(path).expect("a resolved file"))
        })
    };
    load("../shared/wood.png")?;
    for image in
        ["../../secret.png", "%2e%2e/%2e%2e/secret.png", "..\\..\\secret.png", "/etc/hosts", "//server/share/a.png"]
    {
        let message = error_of(load(image));
        assert!(message.contains("outside its folder and the app"), "{image}: {message}");
    }
    for image in ["file:///etc/hosts", "C:\\secret.png", "https://example.com/wood.png"] {
        let message = error_of(load(image));
        assert!(message.contains("only paths relative to the model"), "{image}: {message}");
    }
    assert!(error_of(load("gone.png")).contains("gone.png"));
    Ok(())
}

#[test]
fn occlusion_reads_its_own_uv_set_and_strength() -> Result<()> {
    let left_dark = png(2, 1, &[0, 0, 0, 255, 255, 255, 255, 255]);
    let model = |occlusion: Value| {
        load_gltf(&quad_model(
            json!({"pbrMetallicRoughness": {"metallicFactor": 0}, "occlusionTexture": occlusion}),
            &left_dark,
        ))
    };
    let moved = json!({"index": 0, "extensions": {"KHR_texture_transform": {"texCoord": 1}}});
    for (occlusion, left, right) in [
        (json!({"index": 0}), 0, 255),
        (json!({"index": 0, "texCoord": 1}), 255, 0),
        (moved, 255, 0),
        (json!({"index": 0, "strength": 0.5}), 188, 255),
        (json!({"index": 0, "strength": 0.0}), 255, 255),
    ] {
        for (renderer, image) in pictures(&flat(model(occlusion.clone())?))? {
            for (x, expected) in [(24, left), (40, right)] {
                let found = at(&image, x, 32)[0];
                assert!(found.abs_diff(expected) <= 2, "{renderer} {occlusion} at {x}: {found}, not {expected}");
            }
        }
    }
    Ok(())
}

#[test]
fn a_normal_map_reads_its_scale_and_its_own_uv_set() -> Result<()> {
    let leaning = png(1, 1, &[192, 128, 238, 255]);
    let brightness = |normal: Value| -> Result<Vec<(&'static str, u8)>> {
        let material = json!({"pbrMetallicRoughness": {"metallicFactor": 0}, "normalTexture": normal});
        let sun = light(LightKind::Directional, Vec3::new(1.0, 0.0, 1.0), 1.5);
        let images = pictures(&scene(load_gltf(&quad_model(material, &leaning))?, vec![sun]))?;
        Ok(images.into_iter().map(|(renderer, image)| (renderer, at(&image, 32, 32)[0])).collect())
    };
    let [flat, half, full, mirrored] = [
        json!({"index": 0, "scale": 0.0}),
        json!({"index": 0, "scale": 0.5}),
        json!({"index": 0}),
        json!({"index": 0, "texCoord": 1}),
    ]
    .map(brightness);
    let (flat, half, full, mirrored) = (flat?, half?, full?, mirrored?);
    for index in 0..flat.len() {
        let renderer = flat[index].0;
        let [flat, half, full, mirrored] = [&flat, &half, &full, &mirrored].map(|list| list[index].1);
        assert!(flat + 5 < half && half + 5 < full, "{renderer}: a larger scale leans further: {flat} {half} {full}");
        assert!(mirrored + 10 < flat, "{renderer}: the mirrored UV set leans away from the light: {mirrored} {flat}");
    }
    for index in 0..flat.len() {
        let (cpu, gpu) = (full[0].1, full[index].1);
        assert!(cpu.abs_diff(gpu) <= 2, "both renderers agree: {cpu} {gpu}");
    }
    Ok(())
}

#[test]
fn fields_that_are_not_drawn_are_listed_once_per_material() -> Result<()> {
    let white = png(1, 1, &[255; 4]);
    let bytes = quad_model(
        json!({
            "name": "Coat",
            "normalTexture": {"index": 0, "texCoord": 1},
            "occlusionTexture": {"index": 0, "texCoord": 2},
            "extensions": {
                "KHR_materials_clearcoat": {"clearcoatFactor": 1.0, "clearcoatTexture": {"index": 0}},
                "KHR_materials_diffuse_transmission": {"diffuseTransmissionFactor": 0.5}
            }
        }),
        &white,
    );
    assert_eq!(
        load_gltf_asset(&bytes)?.warnings(),
        ["material \"Coat\" ignores KHR_materials_diffuse_transmission, \
          occlusionTexture (its texCoord 2 is a third UV set)"]
    );
    let plain = quad_model(json!({"extensions": {"KHR_materials_clearcoat": {"clearcoatFactor": 1.0}}}), &white);
    assert!(load_gltf_asset(&plain)?.warnings().is_empty());
    Ok(())
}

fn laptop() -> Vec<u8> {
    let mut glb = Glb::default();
    let (case, screen) = (glb.quad(0), glb.quad(1));
    let half_blue = png(2, 1, &[255, 255, 255, 255, 0, 0, 255, 255]);
    glb.finish(json!({
        "scenes": [{"nodes": [0]}],
        "nodes": [
            {"name": "Laptop", "children": [1], "translation": [-0.4, 0.0, 0.0], "scale": [0.5, 0.5, 1.0]},
            {"name": "Lid", "mesh": 0, "children": [2]},
            {"name": "Logo", "mesh": 1, "translation": [1.4, 0.0, 0.0]}
        ],
        "meshes": [{"name": "Panel", "primitives": [screen]}, {"name": "Badge", "primitives": [case]}],
        "materials": [
            {"name": "Case", "pbrMetallicRoughness": {"metallicFactor": 0, "baseColorFactor": [1, 0, 0, 0.2]}},
            {"name": "Screen", "doubleSided": true,
             "pbrMetallicRoughness": {"metallicFactor": 0, "baseColorTexture": {"index": 0}}}
        ],
        "samplers": [{"magFilter": 9728}],
        "images": [{"uri": data_uri(&half_blue)}],
        "textures": [{"source": 0, "sampler": 0}]
    }))
}

#[test]
fn a_material_override_matches_names_and_merges_over_the_imported_material() -> Result<()> {
    let mut models = Models::new(&laptop())?;
    let (screen_left, screen_right, logo) = ((14, 32), (24, 32), (42, 32));
    let mut check = |overrides: Value, left: [u8; 3], right: [u8; 3], badge: [u8; 3]| -> Result<()> {
        let scene = models.scene("model", json!({"materialOverrides": overrides}))?;
        for (renderer, image) in pictures(&scene)? {
            for ((x, y), expected) in [(screen_left, left), (screen_right, right), (logo, badge)] {
                let found = at(&image, x, y);
                assert!(
                    (0..3).all(|channel| found[channel].abs_diff(expected[channel]) <= 1) && found[3] == 255,
                    "{renderer} {overrides} at {x}: {found:?}, not {expected:?}"
                );
            }
        }
        Ok(())
    };
    let (white, blue, red, green, black) = ([255; 3], [0, 0, 255], [255, 0, 0], [0, 255, 0], [0; 3]);
    check(json!({}), white, blue, red)?;
    check(json!({"Screen": {"color": [0, 1, 0]}}), green, black, red)?;
    check(json!({"Panel": {"color": [0, 1, 0]}}), green, black, red)?;
    check(json!({"Lid": {"color": [0, 1, 0]}}), green, black, red)?;
    check(json!({"0": {"color": [0, 1, 0]}}), green, black, red)?;
    check(json!({"Case": {"color": [0, 1, 0]}}), white, blue, green)?;
    check(json!({"0": {"color": [0, 1, 0]}, "Screen": {"color": [1, 0, 0]}}), green, black, red)?;

    let scene = models
        .scene("model", json!({"materialOverrides": {"Screen": {"roughness": 0.9}, "Case": {"opacity": 0.5}}}))?;
    let Object::Mesh { material, .. } = &scene.objects[0] else { panic!("a mesh") };
    assert!(material.double_sided && material.texture.is_some() && material.roughness == 0.9, "unset fields are kept");
    let faded = at(&render(&scene, SIZE, SIZE, 1)?, logo.0, logo.1);
    assert!(faded[3].abs_diff(128) <= 1, "an opacity override fades an opaque material by itself: {faded:?}");
    Ok(())
}

#[test]
fn a_node_override_moves_the_node_its_children_and_a_skin() -> Result<()> {
    let mut models = Models::new(&laptop())?;
    let up = json!([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0.8, 0, 1]);
    let (lid, logo, lift) = ((14, 32), (42, 32), 15);
    for (key, moves_lid, moves_logo) in [
        ("Laptop", true, true),
        ("Lid", true, true),
        ("Panel", true, true),
        ("0", true, true),
        ("Logo", false, true),
        ("1", false, true),
    ] {
        let scene = models.scene("model", json!({"nodeOverrides": {key: up}}))?;
        for (renderer, image) in pictures(&scene)? {
            for ((x, y), moved) in [(lid, moves_lid), (logo, moves_logo)] {
                let (old, new) = (at(&image, x, y + 5)[3] > 0, at(&image, x, y - lift)[3] > 0);
                assert_eq!((old, new), (!moved, moved), "{renderer}: {key} at {x}");
            }
        }
    }
    let mut skinned = Models::new(&skinned_model(false))?;
    let scene = skinned.scene("model", json!({"nodeOverrides": {"Arm": {"position": [0, 0.5, 0]}}}))?;
    for (renderer, image) in pictures(&scene)? {
        assert!(at(&image, 32, 13)[3] > 0 && at(&image, 32, 32)[3] == 0, "{renderer}: the skin follows its joint");
    }
    Ok(())
}

#[test]
fn a_decal_stays_on_the_same_patch_of_a_posed_skin() -> Result<()> {
    let mut skinned = Models::new(&skinned_model(false))?;
    let decals = json!([{"map": data_uri(&png(1, 1, &[0, 255, 0, 255])),
        "matrix": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1], "size": [0.4, 0.2, 0.4]}]);
    let mut patch = |fields: Value| -> Result<Vec<Vec3>> {
        let scene = skinned.scene("model", fields)?;
        let Some(Object::Mesh { mesh, matrix, .. }) = scene.objects.last() else { panic!("a decal") };
        Ok(mesh.positions.iter().map(|&position| matrix.transform_point3(position)).collect())
    };
    let still = patch(json!({"decals": decals}))?;
    let raised = patch(json!({"decals": decals, "nodeOverrides": {"Arm": {"position": [0, 0.5, 0]}}}))?;
    assert_eq!(still.len(), raised.len());
    for (before, after) in still.iter().zip(&raised) {
        assert!((*after - *before - Vec3::new(0.0, 0.5, 0.0)).length() < 1e-5, "{before} to {after}");
    }
    assert!(still.iter().all(|point| point.x.abs() <= 0.20001 && point.y.abs() <= 0.10001), "{still:?}");
    Ok(())
}

#[test]
fn an_unknown_override_name_fails_listing_the_names_in_the_model() -> Result<()> {
    let mut models = Models::new(&laptop())?;
    let message = error_of(models.scene("model", json!({"materialOverrides": {"Scren": {"color": [0, 1, 0]}}})));
    assert!(
        message.ends_with(
            "materialOverrides: the model has no material \"Scren\"; it has materials \"Screen\", \"Case\"; \
             meshes \"Panel\", \"Badge\"; nodes \"Lid\", \"Logo\"; part indexes 0 to 1"
        ),
        "{message}"
    );
    let message = error_of(models.scene("model", json!({"nodeOverrides": {"2": {"position": [0, 1, 0]}}})));
    assert!(
        message.ends_with(
            "nodeOverrides: the model has no node \"2\"; it has nodes \"Laptop\", \"Lid\", \"Logo\"; \
             meshes \"Panel\", \"Badge\"; part indexes 0 to 1"
        ),
        "{message}"
    );
    Ok(())
}

#[test]
fn ior_sets_how_much_a_dielectric_reflects() -> Result<()> {
    let sphere = |material: Value| -> Result<Vec<(&'static str, Image)>> {
        let scene = json!({
            "camera": {"position": [0, 0, 2], "target": [0, 0, 0], "up": [0, 1, 0], "fov": 45, "near": 0.1, "far": 100},
            "environment": "studio",
            "lights": [{"type": "directional", "position": [0, 1, 3], "intensity": 2}],
            "objects": [{"kind": "mesh", "geometry": "sphere", "args": [0.6], "material": material}]
        });
        pictures(&parse_scene(&scene.to_string(), &mut Models::new(&laptop())?)?)
    };
    let mean = |image: &Image| image.rgba.iter().map(|&byte| u64::from(byte)).sum::<u64>() / u64::from(SIZE * SIZE);
    for (coated, plain) in [("clearcoat", json!({})), ("roughness", json!({"color": [0, 0, 0], "roughness": 0.2}))] {
        let with = |ior: f32| {
            let mut material = plain.clone();
            material["ior"] = json!(ior);
            sphere(material)
        };
        let (unset, default) = (sphere(plain.clone())?, with(1.5)?);
        let (low, high) = (with(1.0)?, with(2.4)?);
        for index in 0..unset.len() {
            let renderer = unset[index].0;
            assert_eq!(unset[index].1.rgba, default[index].1.rgba, "{renderer} {coated}: 1.5 is the default");
            if coated == "roughness" {
                let [low, default, high] = [&low, &default, &high].map(|list| mean(&list[index].1));
                assert!(low + 5 < default && default + 5 < high, "{renderer}: {low} {default} {high}");
            }
            let difference = high[0].1.rgba.iter().zip(&high[index].1.rgba).map(|(a, b)| u64::from(a.abs_diff(*b)));
            assert!(difference.sum::<u64>() / u64::from(SIZE * SIZE) <= 4, "{renderer} {coated}: matches the CPU");
        }
    }
    Ok(())
}
