use std::sync::Arc;

use base64::Engine as _;
use glam::{Mat4, Quat, Vec2, Vec3, Vec4};
use serde_json::{Value, json};
use supermotion_3d::{
    Camera, ClipLayer, Environment, Image, Light, LightKind, ModelPart, Object, Posing, Result, Scene, Selector,
    ToneMapping, load_gltf, load_gltf_asset, load_model_asset_with, render,
};

const SIZE: u32 = 64;
const QUAD: [[f32; 3]; 4] = [[-0.5, 0.5, 0.0], [0.5, 0.5, 0.0], [0.5, -0.5, 0.0], [-0.5, -0.5, 0.0]];
const NORMALS: [[f32; 3]; 4] = [[0.0, 0.0, 1.0]; 4];
const UV0: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
const UV2: [[f32; 2]; 4] = [[0.25, 0.25], [0.75, 0.25], [0.75, 0.75], [0.25, 0.75]];
const UV3: [[f32; 2]; 4] = [[1.0, 1.0], [0.0, 1.0], [0.0, 0.0], [1.0, 0.0]];

#[derive(Default)]
struct Glb {
    bytes: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Glb {
    fn view(&mut self, raw: &[u8]) -> usize {
        self.bytes.resize(self.bytes.len().next_multiple_of(4), 0);
        self.views.push(json!({"buffer": 0, "byteOffset": self.bytes.len(), "byteLength": raw.len()}));
        self.bytes.extend_from_slice(raw);
        self.views.len() - 1
    }

    fn accessor(&mut self, component: u32, kind: &str, count: usize, raw: &[u8]) -> usize {
        let view = self.view(raw);
        self.accessors.push(json!({"bufferView": view, "componentType": component, "count": count, "type": kind}));
        self.accessors.len() - 1
    }

    fn floats<const N: usize>(&mut self, values: &[[f32; N]]) -> usize {
        let raw: Vec<u8> = values.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        let kind = ["SCALAR", "VEC2", "VEC3", "VEC4"][N - 1];
        let index = self.accessor(5126, kind, values.len(), &raw);
        if N == 3 {
            for (key, pick) in [("min", f32::min as fn(f32, f32) -> f32), ("max", f32::max)] {
                let bound = |axis: usize| values.iter().map(|v| v[axis]).reduce(pick).unwrap_or(0.0);
                self.accessors[index][key] = json!([bound(0), bound(1), bound(2)]);
            }
        }
        index
    }

    fn indices(&mut self) -> usize {
        self.accessor(5121, "SCALAR", 6, &[0, 2, 1, 0, 3, 2])
    }

    fn finish(&self, mut document: Value) -> Vec<u8> {
        document["asset"] = json!({"version": "2.0"});
        document["accessors"] = json!(self.accessors);
        document["bufferViews"] = json!(self.views);
        document["buffers"] = json!([{"byteLength": self.bytes.len()}]);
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
    encoder.write_header().expect("header").write_image_data(rgba).expect("png");
    out
}

fn data_uri(bytes: &[u8]) -> String {
    format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))
}

fn at(image: &Image, x: u32, y: u32) -> [u8; 4] {
    let start = ((y * image.width + x) * 4) as usize;
    image.rgba[start..start + 4].try_into().expect("pixel")
}

fn scene_of(parts: Vec<ModelPart>) -> Scene {
    let mut scene = Scene::default();
    let mut camera = Camera::default();
    camera.position = Vec3::new(0.0, 0.0, 4.0);
    scene.camera = camera;
    scene.environment = Environment::None;
    scene.tone_mapping = ToneMapping::Linear;
    scene.antialias = 1;
    let mut light = Light::default();
    light.kind = LightKind::Ambient;
    light.intensity = 1.0;
    scene.lights = vec![light];
    scene.objects = parts
        .into_iter()
        .map(|part| Object::Mesh { mesh: part.mesh, matrix: part.matrix, material: part.material })
        .collect();
    scene
}

#[test]
fn khr_animation_pointer_animates_material_light_camera_and_node_properties() -> Result<()> {
    let mut glb = Glb::default();
    let pos = glb.floats(&QUAD);
    let norm = glb.floats(&NORMALS);
    let uv = glb.floats(&UV0);
    let idx = glb.indices();

    let times = glb.floats(&[[0.0], [1.0]]);
    let colors = glb.floats(&[[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]]);
    let roughs = glb.floats(&[[0.2], [0.8]]);
    let emissives = glb.floats(&[[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
    let strengths = glb.floats(&[[1.0], [3.0]]);
    let uv_offsets = glb.floats(&[[0.0, 0.0], [0.5, 0.25]]);
    let light_ints = glb.floats(&[[2.0], [6.0]]);
    let light_colors = glb.floats(&[[1.0, 1.0, 1.0], [1.0, 0.5, 0.0]]);
    let spot_outer = glb.floats(&[[0.4], [0.8]]);
    let fovs = glb.floats(&[[0.5], [1.0]]);
    let node_spline = glb.floats(&[
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [2.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
    ]);

    let white = png(1, 1, &[255, 255, 255, 255]);
    let bytes = glb.finish(json!({
        "extensionsUsed": ["KHR_animation_pointer", "KHR_lights_punctual", "KHR_materials_emissive_strength", "KHR_texture_transform"],
        "extensionsRequired": ["KHR_animation_pointer", "KHR_lights_punctual"],
        "extensions": {
            "KHR_lights_punctual": {
                "lights": [{"name": "Spot", "type": "spot", "intensity": 1.0, "color": [1, 1, 1], "spot": {"innerConeAngle": 0.1, "outerConeAngle": 0.4}}]
            }
        },
        "cameras": [{"name": "MainCam", "type": "perspective", "perspective": {"yfov": 0.5, "znear": 0.1, "zfar": 100.0}}],
        "scenes": [{"nodes": [0, 1, 2]}],
        "nodes": [
            {"mesh": 0},
            {"extensions": {"KHR_lights_punctual": {"light": 0}}, "translation": [0.0, 1.0, 2.0]},
            {"camera": 0, "translation": [0.0, 0.0, 3.0]}
        ],
        "meshes": [{"primitives": [{"attributes": {"POSITION": pos, "NORMAL": norm, "TEXCOORD_0": uv}, "indices": idx, "material": 0}]}],
        "images": [{"uri": data_uri(&white)}],
        "textures": [{"source": 0}],
        "materials": [{
            "pbrMetallicRoughness": {
                "baseColorFactor": [1, 0, 0, 1],
                "baseColorTexture": {"index": 0, "extensions": {"KHR_texture_transform": {"offset": [0, 0]}}},
                "metallicFactor": 0.0,
                "roughnessFactor": 0.2
            },
            "emissiveFactor": [1, 0, 0],
            "extensions": {"KHR_materials_emissive_strength": {"emissiveStrength": 1.0}}
        }],
        "animations": [{
            "name": "PointerClip",
            "samplers": [
                {"input": times, "interpolation": "LINEAR", "output": colors},
                {"input": times, "interpolation": "LINEAR", "output": roughs},
                {"input": times, "interpolation": "LINEAR", "output": emissives},
                {"input": times, "interpolation": "LINEAR", "output": strengths},
                {"input": times, "interpolation": "LINEAR", "output": uv_offsets},
                {"input": times, "interpolation": "LINEAR", "output": light_ints},
                {"input": times, "interpolation": "LINEAR", "output": light_colors},
                {"input": times, "interpolation": "LINEAR", "output": spot_outer},
                {"input": times, "interpolation": "LINEAR", "output": fovs},
                {"input": times, "interpolation": "CUBICSPLINE", "output": node_spline}
            ],
            "channels": [
                {"sampler": 0, "target": {"path": "pointer", "extensions": {"KHR_animation_pointer": {"pointer": "/materials/0/pbrMetallicRoughness/baseColorFactor"}}}},
                {"sampler": 1, "target": {"path": "pointer", "extensions": {"KHR_animation_pointer": {"pointer": "/materials/0/pbrMetallicRoughness/roughnessFactor"}}}},
                {"sampler": 2, "target": {"path": "pointer", "extensions": {"KHR_animation_pointer": {"pointer": "/materials/0/emissiveFactor"}}}},
                {"sampler": 3, "target": {"path": "pointer", "extensions": {"KHR_animation_pointer": {"pointer": "/materials/0/extensions/KHR_materials_emissive_strength/emissiveStrength"}}}},
                {"sampler": 4, "target": {"path": "pointer", "extensions": {"KHR_animation_pointer": {"pointer": "/materials/0/pbrMetallicRoughness/baseColorTexture/extensions/KHR_texture_transform/offset"}}}},
                {"sampler": 5, "target": {"path": "pointer", "extensions": {"KHR_animation_pointer": {"pointer": "/extensions/KHR_lights_punctual/lights/0/intensity"}}}},
                {"sampler": 6, "target": {"path": "pointer", "extensions": {"KHR_animation_pointer": {"pointer": "/extensions/KHR_lights_punctual/lights/0/color"}}}},
                {"sampler": 7, "target": {"path": "pointer", "extensions": {"KHR_animation_pointer": {"pointer": "/extensions/KHR_lights_punctual/lights/0/spot/outerConeAngle"}}}},
                {"sampler": 8, "target": {"path": "pointer", "extensions": {"KHR_animation_pointer": {"pointer": "/cameras/0/perspective/yfov"}}}},
                {"sampler": 9, "target": {"path": "pointer", "extensions": {"KHR_animation_pointer": {"pointer": "/nodes/0/translation"}}}}
            ]
        }]
    }));

    let asset = load_gltf_asset(&bytes)?;
    let mid_parts = asset.evaluate(Some(Selector::Name("PointerClip")), 0.5, false)?;
    let mat = &mid_parts[0].material;
    assert!((mat.color - Vec4::new(0.5, 0.0, 0.5, 1.0)).length() < 1e-5, "{:?}", mat.color);
    assert!((mat.roughness - 0.5).abs() < 1e-5, "{}", mat.roughness);
    assert!((mat.emissive - Vec3::new(1.0, 1.0, 0.0)).length() < 1e-5, "{:?}", mat.emissive);
    assert!((mat.texture.as_ref().unwrap().offset - Vec2::new(0.25, 0.125)).length() < 1e-5);
    assert!((mid_parts[0].matrix.w_axis.x - 1.0).abs() < 1e-5, "{:?}", mid_parts[0].matrix);

    let layer = ClipLayer::new(Selector::Name("PointerClip"), 0.5, false);
    let posing = Posing { layers: std::slice::from_ref(&layer), ..Posing::default() };
    let lights = asset.posed_lights(&posing, Mat4::IDENTITY)?;
    assert!((lights[0].intensity - 4.0).abs() < 1e-5);
    assert!((lights[0].color - Vec3::new(1.0, 0.75, 0.5)).length() < 1e-5, "{:?}", lights[0].color);
    match lights[0].kind {
        LightKind::Spot { cone_degrees } => assert!((cone_degrees - 0.6f32.to_degrees()).abs() < 1e-3),
        other => panic!("expected spot light, got {other:?}"),
    }
    let camera = asset.posed_camera(Selector::Name("MainCam"), &posing, Mat4::IDENTITY)?;
    assert!((camera.fov_y_degrees - 0.75f32.to_degrees()).abs() < 1e-3);

    let start = render(&scene_of(asset.evaluate(Some(Selector::Index(0)), 0.0, false)?), SIZE, SIZE, 1)?;
    let end = render(&scene_of(asset.evaluate(Some(Selector::Index(0)), 1.0, false)?), SIZE, SIZE, 1)?;
    assert_ne!(start.rgba, end.rgba);
    Ok(())
}

#[test]
fn ext_mesh_gpu_instancing_expands_translation_rotation_scale_draws() -> Result<()> {
    let mut glb = Glb::default();
    let pos = glb.floats(&QUAD);
    let norm = glb.floats(&NORMALS);
    let idx = glb.indices();

    let inst_t = glb.floats(&[[-1.2, 0.0, 0.0], [0.0, 0.0, 0.0], [1.2, 0.0, 0.0]]);
    let rot_z = Quat::from_rotation_z(std::f32::consts::FRAC_PI_4).to_array();
    let inst_r = glb.floats(&[[0.0, 0.0, 0.0, 1.0], rot_z, [0.0, 0.0, 0.0, 1.0]]);
    let inst_s = glb.floats(&[[0.6, 0.6, 0.6], [0.8, 0.8, 0.8], [0.5, 1.0, 1.0]]);

    let bytes = glb.finish(json!({
        "extensionsUsed": ["EXT_mesh_gpu_instancing"],
        "extensionsRequired": ["EXT_mesh_gpu_instancing"],
        "scenes": [{"nodes": [0]}],
        "nodes": [{
            "mesh": 0,
            "extensions": {
                "EXT_mesh_gpu_instancing": {
                    "attributes": {"TRANSLATION": inst_t, "ROTATION": inst_r, "SCALE": inst_s}
                }
            }
        }],
        "meshes": [{"primitives": [{"attributes": {"POSITION": pos, "NORMAL": norm}, "indices": idx, "material": 0}]}],
        "materials": [{"pbrMetallicRoughness": {"baseColorFactor": [1.0, 0.2, 0.1, 1.0], "metallicFactor": 0.0}}]
    }));

    let parts = load_gltf(&bytes)?;
    assert_eq!(parts.len(), 3);
    assert!(Arc::ptr_eq(&parts[0].mesh, &parts[1].mesh));
    assert!(Arc::ptr_eq(&parts[1].mesh, &parts[2].mesh));
    assert!((parts[0].matrix.w_axis.x + 1.2).abs() < 1e-5);
    assert!((parts[2].matrix.w_axis.x - 1.2).abs() < 1e-5);

    let scene = scene_of(parts);
    let cpu_one = render(&scene, SIZE, SIZE, 1)?;
    let cpu_four = render(&scene, SIZE, SIZE, 4)?;
    assert_eq!(cpu_one.rgba, cpu_four.rgba);
    assert!(at(&cpu_one, 12, 32)[0] > 200, "left instance painted");
    assert!(at(&cpu_one, 32, 32)[0] > 200, "center instance painted");
    assert!(at(&cpu_one, 52, 32)[0] > 200, "right instance painted");
    assert_eq!(at(&cpu_one, 32, 4)[3], 0, "sky remains empty");

    let mut bad = Glb::default();
    let p = bad.floats(&QUAD);
    let i = bad.indices();
    let t = bad.floats(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]]);
    let s = bad.floats(&[[1.0, 1.0, 1.0]]);
    let bad_bytes = bad.finish(json!({
        "extensionsUsed": ["EXT_mesh_gpu_instancing"],
        "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0, "extensions": {"EXT_mesh_gpu_instancing": {"attributes": {"TRANSLATION": t, "SCALE": s}}}}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": p}, "indices": i}]}],
        "materials": [{}]
    }));
    let err = load_gltf(&bad_bytes).err().expect("mismatched counts fail").message().to_owned();
    assert!(err.contains("EXT_mesh_gpu_instancing") && err.contains("SCALE"), "{err}");
    Ok(())
}

#[test]
fn khr_animation_pointer_rejects_out_of_bounds_targets() -> Result<()> {
    for bad_pointer in [
        "/materials/999/pbrMetallicRoughness/roughnessFactor",
        "/extensions/KHR_lights_punctual/lights/999/intensity",
        "/cameras/999/perspective/yfov",
        "/nodes/999/translation",
    ] {
        let mut glb = Glb::default();
        let pos = glb.floats(&QUAD);
        let norm = glb.floats(&NORMALS);
        let idx = glb.indices();
        let times = glb.floats(&[[0.0], [1.0]]);
        let out_scalar = glb.floats(&[[1.0], [2.0]]);
        let out_vec3 = glb.floats(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]]);
        let output = if bad_pointer.ends_with("translation") { out_vec3 } else { out_scalar };
        let bytes = glb.finish(json!({
            "extensionsUsed": ["KHR_animation_pointer", "KHR_lights_punctual"],
            "extensions": {"KHR_lights_punctual": {"lights": [{"type": "point", "intensity": 1.0}]}},
            "cameras": [{"type": "perspective", "perspective": {"yfov": 0.5, "znear": 0.1, "zfar": 100.0}}],
            "scenes": [{"nodes": [0]}],
            "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": pos, "NORMAL": norm}, "indices": idx, "material": 0}]}],
            "materials": [{}],
            "animations": [{
                "name": "BadPointer",
                "samplers": [{"input": times, "interpolation": "LINEAR", "output": output}],
                "channels": [{
                    "sampler": 0,
                    "target": {"path": "pointer", "extensions": {"KHR_animation_pointer": {"pointer": bad_pointer}}}
                }]
            }]
        }));
        let asset = load_gltf_asset(&bytes)?;
        let err = asset
            .evaluate(Some(Selector::Name("BadPointer")), 0.5, false)
            .err()
            .expect("out-of-bounds pointer fails")
            .message()
            .to_owned();
        assert!(err.contains("out-of-bounds") && err.contains(bad_pointer), "{err}");
    }
    Ok(())
}

#[test]
fn texcoord_2_and_above_are_not_dropped() -> Result<()> {
    let checker = png(2, 2, &[255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255]);
    let mut four_glb = Glb::default();
    let pos = four_glb.floats(&QUAD);
    let norm = four_glb.floats(&NORMALS);
    let uv0 = four_glb.floats(&UV0);
    let uv1 = four_glb.floats(&UV0);
    let uv2 = four_glb.floats(&UV2);
    let uv3 = four_glb.floats(&UV3);
    let idx = four_glb.indices();
    let four_bytes = four_glb.finish(json!({
        "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0}],
        "meshes": [{
            "primitives": [{
                "attributes": {"POSITION": pos, "NORMAL": norm, "TEXCOORD_0": uv0, "TEXCOORD_1": uv1, "TEXCOORD_2": uv2, "TEXCOORD_3": uv3},
                "indices": idx,
                "material": 0
            }]
        }],
        "images": [{"uri": data_uri(&checker)}],
        "textures": [{"source": 0}],
        "materials": [{
            "name": "FourUvSets",
            "pbrMetallicRoughness": {"baseColorTexture": {"index": 0, "texCoord": 0}, "metallicRoughnessTexture": {"index": 0, "texCoord": 1}},
            "emissiveTexture": {"index": 0, "texCoord": 2},
            "occlusionTexture": {"index": 0, "texCoord": 3}
        }]
    }));
    let err =
        load_gltf_asset(&four_bytes).err().expect("more than 2 distinct UV sets fails explicitly").message().to_owned();
    assert!(err.contains("FourUvSets") && err.contains("4 distinct UV sets"), "{err}");

    let albedo_tex = png(2, 1, &[255, 0, 0, 255, 0, 0, 255, 255]);
    let emissive_tex = png(2, 1, &[0, 0, 0, 255, 0, 255, 0, 255]);
    let mut high_glb = Glb::default();
    let h_pos = high_glb.floats(&QUAD);
    let h_norm = high_glb.floats(&NORMALS);
    let h_uv2 = high_glb.floats(&UV0);
    let h_uv3 = high_glb.floats(&[[1.0, 0.0], [0.0, 0.0], [0.0, 1.0], [1.0, 1.0]]);
    let h_idx = high_glb.indices();
    let high_bytes = high_glb.finish(json!({
        "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0}],
        "meshes": [{
            "primitives": [{
                "attributes": {"POSITION": h_pos, "NORMAL": h_norm, "TEXCOORD_2": h_uv2, "TEXCOORD_3": h_uv3},
                "indices": h_idx,
                "material": 0
            }]
        }],
        "samplers": [{"magFilter": 9728, "wrapS": 33071, "wrapT": 33071}],
        "images": [{"uri": data_uri(&albedo_tex)}, {"uri": data_uri(&emissive_tex)}],
        "textures": [{"source": 0, "sampler": 0}, {"source": 1, "sampler": 0}],
        "materials": [{
            "name": "OnlyHighUvSets",
            "doubleSided": true,
            "pbrMetallicRoughness": {"baseColorTexture": {"index": 0, "texCoord": 2}, "metallicFactor": 0.0, "roughnessFactor": 1.0},
            "emissiveFactor": [1.0, 1.0, 1.0],
            "emissiveTexture": {"index": 1, "texCoord": 3}
        }]
    }));

    let asset = load_gltf_asset(&high_bytes)?;
    assert!(asset.warnings().is_empty(), "no texCoord >= 2 warnings: {:?}", asset.warnings());
    let parts = asset.evaluate(None, 0.0, false)?;
    assert_eq!(parts.len(), 1);
    let mat = &parts[0].material;
    assert_eq!(mat.texture.as_ref().expect("baseColor texCoord 2 kept").uv_set, 0);
    assert_eq!(mat.emissive_map.as_ref().expect("emissive texCoord 3 kept").uv_set, 1);
    assert_eq!(parts[0].mesh.uvs, UV0.map(Vec2::from_array));
    assert_eq!(
        parts[0].mesh.uvs1,
        [Vec2::new(1.0, 0.0), Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0)]
    );

    let mut scene = scene_of(parts);
    scene.camera.position = Vec3::new(0.0, 0.0, 2.5);
    let img = render(&scene, SIZE, SIZE, 1)?;
    let left = at(&img, 24, 32);
    let right = at(&img, 40, 32);
    assert!(
        left[0] > 200 && left[1] > 200 && left[2] < 20,
        "left samples red albedo(UV2) + green emissive(UV3): {left:?}"
    );
    assert!(
        right[2] > 200 && right[0] < 20 && right[1] < 20,
        "right samples blue albedo(UV2) + black emissive(UV3): {right:?}"
    );
    Ok(())
}

#[test]
fn morph_target_tangents_are_parsed_and_validated() -> Result<()> {
    let mut glb = Glb::default();
    let pos = glb.floats(&QUAD);
    let norm = glb.floats(&NORMALS);
    let idx = glb.indices();
    let d_pos = glb.floats(&[[0.0, 0.5, 0.0]; 4]);
    let d_norm = glb.floats(&[[0.0, 0.0, 0.0]; 4]);
    let d_tan = glb.floats(&[[0.0, 1.0, 0.0]; 4]);

    let bytes = glb.finish(json!({
        "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0, "weights": [1.0]}],
        "meshes": [{"primitives": [{
            "attributes": {"POSITION": pos, "NORMAL": norm},
            "indices": idx,
            "targets": [{"POSITION": d_pos, "NORMAL": d_norm, "TANGENT": d_tan}]
        }]}],
        "materials": [{}]
    }));

    let asset = load_gltf_asset(&bytes)?;
    let parts = asset.evaluate(None, 0.0, false)?;
    assert!((parts[0].mesh.positions[0].y - 1.0).abs() < 1e-5);

    let mut bad = Glb::default();
    let bp = bad.floats(&QUAD);
    let bn = bad.floats(&NORMALS);
    let bi = bad.indices();
    let dp = bad.floats(&[[0.0, 0.5, 0.0]; 4]);
    let dt_nan = bad.floats(&[[0.0, f32::NAN, 0.0]; 4]);
    let bad_bytes = bad.finish(json!({
        "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0}],
        "meshes": [{"primitives": [{
            "attributes": {"POSITION": bp, "NORMAL": bn},
            "indices": bi,
            "targets": [{"POSITION": dp, "TANGENT": dt_nan}]
        }]}],
        "materials": [{}]
    }));
    let err = load_gltf_asset(&bad_bytes).err().expect("NaN tangent fails").message().to_owned();
    assert!(err.contains("tangent delta"), "{err}");
    Ok(())
}

#[test]
fn external_asset_converter_requires_opt_in_and_names_missing_tool() {
    let err = load_model_asset_with(b"BLENDER-v304", &mut |_| unreachable!())
        .err()
        .expect("opt-in required")
        .message()
        .to_owned();
    assert!(err.contains("blender"), "{err}");
}
