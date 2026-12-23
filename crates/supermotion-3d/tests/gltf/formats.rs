use draco_core::{
    DataType, EncoderBuffer, EncoderOptions, FaceIndex, GeometryAttributeType, MeshEncoder, PointAttribute, PointIndex,
};
use meshoptimizer::EncodeExpMode;

use super::*;

const ETC1S_RED_BLUE: &str = "q0tUWCAyMLsNChoKAAAAAAEAAAAIAAAABAAAAAAAAAAAAAAAAQAAAAEAAAABAAAAaAAAACwAAACUAAAAHAAAALAAAAAAAAAAggAAAAAAAAAyAQAAAAAAAAEAAAAAAAAAAAAAAAAAAAAsAAAAAAAAAAIAKACjAQIAAwMAAAgAAAAAAAAAAAA/AAAAAAAAAAAA/////xYAAABLVFh3cml0ZXIAaW1naW8gMC4yLjAAAAACAAEAKgAAAAUAAAArAAAAAAAAAAAAAAAAAAAAAQAAAAAAAAAAAAAAIMBEAAAAAAAA4kQEMBEAAAAAAIAkIABMAAgAAAAAIAYAEwAAAAAAAAgmrKqqqgIAwUQAAAAAAADyX00AmAAQAAAAAEAUACYABAAAAAAQA4AJAAAAAAAABBAAAA==";
const UASTC_ZSTD_RED_FADED_BLUE: &str = "q0tUWCAyMLsNChoKAAAAAAEAAAAIAAAABAAAAAAAAAAAAAAAAQAAAAEAAAACAAAAaAAAACwAAACUAAAAHAAAAAAAAAAAAAAAAAAAAAAAAACwAAAAAAAAACYAAAAAAAAAIAAAAAAAAAAsAAAAAAAAAAIAKACmAQIAAwMAABAAAAAAAAAAAAB/AwAAAAAAAAAA/////xYAAABLVFh3cml0ZXIAaW1naW8gMC4yLjAAAAAotS/9ICDtAAC49x8A4B96ABcA4B8QAuABAAAAAAAAAAABAAUwAg==";
const NORMALS: [[f32; 3]; 4] = [[0.0, 0.0, 1.0]; 4];
const CORNERS: [u32; 6] = [0, 2, 1, 0, 3, 2];

fn decoded(text: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD.decode(text).expect("base64")
}

fn le_bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_le_bytes()).collect()
}

fn textured(extension: &str, image: &[u8], blend: bool) -> Vec<u8> {
    let mut glb = Glb::default();
    let quad = glb.quad(0);
    glb.finish(json!({
        "extensionsRequired": [extension],
        "nodes": [{"mesh": 0}],
        "meshes": [{"primitives": [quad]}],
        "materials": [{
            "alphaMode": if blend { "BLEND" } else { "OPAQUE" },
            "pbrMetallicRoughness": {"metallicFactor": 0, "baseColorTexture": {"index": 0}}
        }],
        "images": [{"mimeType": "image/ktx2", "uri": data_uri(image)}],
        "textures": [{"extensions": {extension: {"source": 0}}}]
    }))
}

#[test]
fn etc1s_and_supercompressed_uastc_textures_paint_their_colours_and_alpha() -> Result<()> {
    for (name, image, alpha) in [("ETC1S", ETC1S_RED_BLUE, 255u8), ("UASTC", UASTC_ZSTD_RED_FADED_BLUE, 128)] {
        let model = load_gltf(&textured("KHR_texture_basisu", &decoded(image), alpha < 255))?;
        for (renderer, image) in pictures(&flat(model))? {
            let (red, blue) = (at(&image, 24, 32), at(&image, 40, 32));
            assert!(red[0] > 240 && red[2] < 12 && red[3] > 250, "{renderer} {name}: {red:?}");
            assert!(blue[2] > 100 && blue[0] < 12 && blue[3].abs_diff(alpha) <= 4, "{renderer} {name}: {blue:?}");
        }
    }
    Ok(())
}

#[test]
fn a_hostile_ktx2_is_an_error_and_never_a_panic() {
    for text in [ETC1S_RED_BLUE, UASTC_ZSTD_RED_FADED_BLUE] {
        let image = decoded(text);
        let mut huge = image.clone();
        huge[20..24].copy_from_slice(&60_000u32.to_le_bytes());
        assert!(load_gltf(&textured("KHR_texture_basisu", &huge, false)).is_err(), "60000 pixels wide");
        for length in 0..image.len() {
            let _ = load_gltf(&textured("KHR_texture_basisu", &image[..length], false));
        }
        for index in 12..image.len() {
            for value in [0, 1, 0x7F, 0xFF] {
                let mut broken = image.clone();
                broken[index] = value;
                let _ = load_gltf(&textured("KHR_texture_basisu", &broken, false));
            }
        }
    }
}

struct Packed {
    glb: Glb,
    extension: &'static str,
}

impl Packed {
    fn view(&mut self, bytes: &[u8], count: usize, stride: usize, mode: &str, filter: &str) -> usize {
        let packed = self.glb.view(bytes, None);
        let source = self.glb.views[packed].clone();
        self.glb.views[packed] = json!({
            "buffer": 1,
            "byteLength": count * stride,
            "extensions": {self.extension: {
                "buffer": 0,
                "byteOffset": source["byteOffset"],
                "byteLength": source["byteLength"],
                "byteStride": stride,
                "count": count,
                "mode": mode,
                "filter": filter
            }}
        });
        if mode == "ATTRIBUTES" {
            self.glb.views[packed]["byteStride"] = json!(stride);
        }
        packed
    }

    fn attributes(&mut self, raw: &[u8], stride: usize, filter: &str) -> usize {
        let count = raw.len() / stride;
        let bound = meshoptimizer::encode_vertex_buffer_bound(count, stride).expect("a bound");
        let mut out = vec![0; bound];
        let length = meshoptimizer::encode_vertex_buffer(&mut out, bound, raw, count, stride).expect("encodes");
        self.view(&out[..length], count, stride, "ATTRIBUTES", filter)
    }

    fn accessor(&mut self, view: usize, component: u32, kind: &str, count: usize, normalized: bool) -> usize {
        self.glb.accessors.push(json!({
            "bufferView": view, "componentType": component, "type": kind, "count": count, "normalized": normalized
        }));
        self.glb.accessors.len() - 1
    }

    fn finish(self, mut document: Value) -> Vec<u8> {
        document["extensionsRequired"] = json!([self.extension]);
        document["buffers"] = json!([{"byteLength": 1024, "extensions": {self.extension: {"fallback": true}}}]);
        self.glb.finish(document)
    }
}

fn meshopt_quad(extension: &'static str, sequence: bool) -> Vec<u8> {
    let mut packed = Packed { glb: Glb::default(), extension };
    let mut positions = vec![0; 48];
    let flat: Vec<f32> = QUAD.iter().flatten().copied().collect();
    meshoptimizer::encode_filter_exp(&mut positions, 4, 12, 15, &flat, EncodeExpMode::Separate).expect("filters");
    let view = packed.attributes(&positions, 12, "EXPONENTIAL");
    let position = packed.accessor(view, 5126, "VEC3", 4, false);
    packed.glb.accessors[position]["min"] = json!([-0.5, -0.5, 0.0]);
    packed.glb.accessors[position]["max"] = json!([0.5, 0.5, 0.0]);
    let mut normals = vec![0; 16];
    let flat: Vec<f32> = NORMALS.iter().flat_map(|[x, y, z]| [*x, *y, *z, 0.0]).collect();
    meshoptimizer::encode_filter_oct(&mut normals, 4, 4, 8, &flat).expect("filters");
    let view = packed.attributes(&normals, 4, "OCTAHEDRAL");
    let normal = packed.accessor(view, 5120, "VEC3", 4, true);
    let uvs: Vec<f32> = UVS.iter().flatten().copied().collect();
    let view = packed.attributes(&le_bytes(&uvs), 8, "NONE");
    let uv = packed.accessor(view, 5126, "VEC2", 4, false);
    let mut out = vec![0; 256];
    let (length, mode, stride, component) = if sequence {
        let length = meshoptimizer::encode_index_sequence(&mut out, 256, &CORNERS, 6);
        (length, "INDICES", 4, 5125)
    } else {
        (meshoptimizer::encode_index_buffer(&mut out, 256, &CORNERS, 6), "TRIANGLES", 2, 5123)
    };
    let view = packed.view(&out[..length.expect("encodes")], 6, stride, mode, "NONE");
    let indices = packed.accessor(view, component, "SCALAR", 6, false);
    packed.finish(checkered(json!({
        "attributes": {"POSITION": position, "NORMAL": normal, "TEXCOORD_0": uv}, "indices": indices, "material": 0
    })))
}

fn checkered(primitive: Value) -> Value {
    let checker = png(2, 1, &[255, 0, 0, 255, 0, 0, 255, 255]);
    json!({
        "nodes": [{"mesh": 0}],
        "meshes": [{"primitives": [primitive]}],
        "materials": [{"pbrMetallicRoughness": {"metallicFactor": 0, "baseColorTexture": {"index": 0}}}],
        "images": [{"uri": data_uri(&checker)}],
        "textures": [{"source": 0}]
    })
}

fn plain_quad() -> Vec<u8> {
    let mut glb = Glb::default();
    let quad = glb.quad(0);
    glb.finish(checkered(quad))
}

fn lit(model: &[u8]) -> Result<Vec<(&'static str, Image)>> {
    pictures(&scene(load_gltf(model)?, vec![light(LightKind::Directional, Vec3::new(0.0, 1.0, 1.0), 3.0)]))
}

#[test]
fn a_meshopt_compressed_model_paints_the_same_bytes_as_its_plain_original() -> Result<()> {
    let plain = lit(&plain_quad())?;
    for extension in ["EXT_meshopt_compression", "KHR_meshopt_compression"] {
        for sequence in [false, true] {
            let model = meshopt_quad(extension, sequence);
            assert!(gltf_external_files(&model)?.is_empty(), "the fallback buffer names no file");
            for ((renderer, plain), (_, packed)) in plain.iter().zip(&lit(&model)?) {
                assert!(painted(plain) > 500, "{renderer}: the quad paints");
                assert_eq!(plain.rgba, packed.rgba, "{renderer} {extension}, an index sequence: {sequence}");
            }
        }
    }
    Ok(())
}

#[test]
fn meshopt_quaternion_and_color_filters_are_undone() -> Result<()> {
    let mut packed = Packed { glb: Glb::default(), extension: "KHR_meshopt_compression" };
    let mut quad = packed.glb.quad(0);
    let mut turns = vec![0; 16];
    let keys = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, HALF, HALF];
    meshoptimizer::encode_filter_quat(&mut turns, 2, 8, 16, &keys).expect("filters");
    let view = packed.attributes(&turns, 8, "QUATERNION");
    let output = packed.accessor(view, 5122, "VEC4", 2, true);
    let mut colors = vec![0; 16];
    let red = [1.0, 0.0, 0.0, 1.0].repeat(4);
    meshoptimizer::encode_filter_color(&mut colors, 4, 4, 8, &red).expect("filters");
    let view = packed.attributes(&colors, 4, "COLOR");
    quad["attributes"]["COLOR_0"] = json!(packed.accessor(view, 5121, "VEC4", 4, true));
    let input = packed.glb.floats(&[[0.0], [1.0]]);
    let asset = load_gltf_asset(&packed.finish(json!({
        "nodes": [{"mesh": 0}],
        "meshes": [{"primitives": [quad]}],
        "materials": [{}],
        "animations": [{
            "samplers": [{"input": input, "output": output}],
            "channels": [{"sampler": 0, "target": {"node": 0, "path": "rotation"}}]
        }]
    })))?;
    let parts = asset.evaluate(Some(Selector::Index(0)), 1.0, false)?;
    let turned = parts[0].matrix.transform_vector3(Vec3::X);
    assert!((turned - Vec3::Y).length() < 1e-3, "a quarter turn: {turned}");
    let color = parts[0].mesh.colors[0];
    assert!((color - glam::Vec4::new(1.0, 0.0, 0.0, 1.0)).length() < 0.02, "red: {color}");
    Ok(())
}

fn edited(model: &[u8], edit: impl Fn(&mut Value)) -> Vec<u8> {
    let word = |at: usize| u32::from_le_bytes(model[at..at + 4].try_into().expect("a word")) as usize;
    let text = word(12);
    let mut document: Value = serde_json::from_slice(&model[20..20 + text]).expect("JSON");
    edit(&mut document);
    let mut json = document.to_string().into_bytes();
    json.resize(json.len().next_multiple_of(4), b' ');
    let rest = &model[20 + text..];
    let mut out = b"glTF".to_vec();
    for word in [2, (20 + json.len() + rest.len()) as u32, json.len() as u32, 0x4E4F_534A] {
        out.extend(word.to_le_bytes());
    }
    out.extend(json);
    out.extend(rest);
    out
}

#[test]
fn a_hostile_meshopt_view_is_an_error_naming_the_view() {
    let model = meshopt_quad("EXT_meshopt_compression", false);
    let with = |field: &str, value: Value| {
        error_of(load_gltf(&edited(&model, |document| {
            document["bufferViews"][0]["extensions"]["EXT_meshopt_compression"][field] = value.clone();
        })))
    };
    for (field, value, expected) in [
        ("count", json!(4_000_000_000u64), "out of range"),
        ("count", json!(60_000_000), "more than 1024 MiB"),
        ("count", json!(-1), "count must be a whole number"),
        ("byteStride", json!(0), "out of range"),
        ("byteLength", json!(u64::MAX), "run past the end"),
        ("byteLength", json!(3), "could not be decoded"),
        ("buffer", json!(9), "the buffer 9 is missing"),
        ("mode", json!("STRIPS"), "mode STRIPS"),
        ("filter", json!("WAVELET"), "the filter WAVELET is unknown"),
    ] {
        let value_text = value.to_string();
        let mut stride_checked = with(field, value);
        if value_text == "60000000" {
            stride_checked = error_of(load_gltf(&edited(&model, |document| {
                let view = &mut document["bufferViews"][0]["extensions"]["EXT_meshopt_compression"];
                view["count"] = json!(60_000_000);
                view["byteStride"] = json!(256);
            })));
        }
        assert!(stride_checked.contains("buffer view 0 (EXT_meshopt_compression)"), "{field}: {stride_checked}");
        assert!(stride_checked.contains(expected), "{field} {value_text}: {stride_checked}");
    }
}

fn draco_attribute<const N: usize>(kind: GeometryAttributeType, values: &[[f32; N]]) -> PointAttribute {
    let mut attribute = PointAttribute::new();
    attribute.init(kind, N as u8, DataType::Float32, false, values.len());
    attribute.buffer_mut().write(0, &le_bytes(values.as_flattened()));
    attribute
}

fn draco_quad(speed: i32) -> Vec<u8> {
    let mut mesh = draco_core::Mesh::new();
    mesh.set_num_points(4);
    mesh.set_num_faces(2);
    for (face, corners) in CORNERS.as_chunks::<3>().0.iter().enumerate() {
        mesh.set_face(FaceIndex(face as u32), corners.map(PointIndex));
    }
    let position = mesh.add_attribute(draco_attribute(GeometryAttributeType::Position, &QUAD));
    let normal = mesh.add_attribute(draco_attribute(GeometryAttributeType::Normal, &NORMALS));
    let uv = mesh.add_attribute(draco_attribute(GeometryAttributeType::TexCoord, &UVS));
    let ids = [position, normal, uv].map(|id| mesh.attribute(id).unique_id());
    let mut options = EncoderOptions::new();
    options.set_global_int("encoding_speed", speed);
    options.set_global_int("decoding_speed", speed);
    for (id, bits) in [(position, 14), (normal, 10), (uv, 12)] {
        options.set_attribute_quantization(id, bits);
    }
    let mut encoder = MeshEncoder::new();
    encoder.set_mesh(mesh);
    let mut out = EncoderBuffer::new();
    encoder.encode(&options, &mut out).expect("encodes");
    let mut glb = Glb::default();
    let view = glb.view(out.data(), None);
    let mut accessor = |kind: &str, component: u32, count: usize| {
        glb.accessors.push(json!({"componentType": component, "type": kind, "count": count}));
        glb.accessors.len() - 1
    };
    let (position, normal, uv) = (accessor("VEC3", 5126, 4), accessor("VEC3", 5126, 4), accessor("VEC2", 5126, 4));
    let indices = accessor("SCALAR", 5123, 6);
    glb.accessors[position]["min"] = json!([-0.5, -0.5, 0.0]);
    glb.accessors[position]["max"] = json!([0.5, 0.5, 0.0]);
    let mut document = checkered(json!({
        "attributes": {"POSITION": position, "NORMAL": normal, "TEXCOORD_0": uv},
        "indices": indices,
        "material": 0,
        "extensions": {"KHR_draco_mesh_compression": {
            "bufferView": view, "attributes": {"POSITION": ids[0], "NORMAL": ids[1], "TEXCOORD_0": ids[2]}
        }}
    }));
    document["extensionsRequired"] = json!(["KHR_draco_mesh_compression"]);
    glb.finish(document)
}

#[test]
fn a_draco_compressed_model_paints_like_its_plain_original_at_every_encoder_speed() -> Result<()> {
    let plain = lit(&plain_quad())?;
    for speed in [0, 4, 7, 10] {
        for ((renderer, plain), (_, packed)) in plain.iter().zip(&lit(&draco_quad(speed))?) {
            let differing = plain.rgba.iter().zip(&packed.rgba).filter(|(a, b)| a.abs_diff(**b) > 3).count();
            assert!(painted(packed) > 500 && differing < 16, "{renderer} speed {speed}: {differing} bytes differ");
        }
    }
    Ok(())
}

#[test]
fn a_broken_draco_primitive_is_an_error_and_never_a_panic() {
    let model = draco_quad(4);
    let with = |edit: &dyn Fn(&mut Value)| {
        error_of(load_gltf(&edited(&model, |document| {
            edit(&mut document["meshes"][0]["primitives"][0]["extensions"]["KHR_draco_mesh_compression"]);
        })))
    };
    let missing = with(&|packed| packed["attributes"]["NORMAL"] = json!(77));
    assert!(missing.ends_with("(KHR_draco_mesh_compression): the attribute NORMAL is missing"), "{missing}");
    let view = with(&|packed| packed["bufferView"] = json!(77));
    assert!(view.ends_with("its bufferView is missing"), "{view}");
    let start = model.windows(5).position(|bytes| bytes == b"DRACO").expect("the stream");
    for index in start..model.len() {
        for value in [0, 0x7F, 0xFF] {
            let mut broken = model.clone();
            broken[index] = value;
            let _ = load_gltf(&broken);
        }
    }
}

fn sparse_quad(with_base: bool, indices: [u8; 2]) -> Vec<u8> {
    let mut glb = Glb::default();
    let mut quad = glb.quad(0);
    let moved = [[-0.5, 0.25, 0.0], [0.5, 0.25, 0.0]];
    let (indices, values) = (glb.view(&indices, None), glb.view(&le_bytes(moved.as_flattened()), None));
    let position = quad["attributes"]["POSITION"].as_u64().expect("an index") as usize;
    if !with_base {
        glb.accessors[position].as_object_mut().expect("an accessor").remove("bufferView");
    }
    glb.accessors[position]["sparse"] = json!({
        "count": 2,
        "indices": {"bufferView": indices, "componentType": 5121},
        "values": {"bufferView": values}
    });
    quad["material"] = json!(0);
    glb.finish(checkered(quad))
}

#[test]
fn sparse_positions_replace_some_of_the_base_or_of_zeros() -> Result<()> {
    let positions = |model: &[u8]| Ok::<_, supermotion_3d::Error>(load_gltf(model)?[0].mesh.positions.clone());
    let base: Vec<Vec3> = QUAD.iter().copied().map(Vec3::from_array).collect();
    let (left, right) = (Vec3::new(-0.5, 0.25, 0.0), Vec3::new(0.5, 0.25, 0.0));
    assert_eq!(positions(&sparse_quad(true, [0, 1]))?, [left, right, base[2], base[3]]);
    assert_eq!(positions(&sparse_quad(false, [1, 3]))?, [Vec3::ZERO, left, Vec3::ZERO, right]);
    let zeros = edited(&plain_quad(), |document| {
        document["accessors"][0].as_object_mut().expect("an accessor").remove("bufferView");
    });
    assert_eq!(positions(&zeros)?, [Vec3::ZERO; 4], "an accessor without a bufferView is all zeros");
    for (indices, index) in [([1, 0], 0), ([1, 1], 1), ([0, 4], 4)] {
        let message = error_of(load_gltf(&sparse_quad(true, indices)));
        assert!(message.contains(&format!("the sparse index {index} is out of order or past")), "{message}");
    }
    Ok(())
}

#[test]
fn every_index_type_and_triangle_layout_gives_the_same_picture() -> Result<()> {
    let plain = lit(&plain_quad())?;
    let list: &[u32] = &CORNERS;
    for (mode, corners) in [(4, list), (5, &[3, 2, 0, 1][..]), (6, &[0, 3, 2, 1][..])] {
        for component in [5121, 5123, 5125] {
            let mut glb = Glb::default();
            let mut quad = glb.quad(0);
            let raw: Vec<u8> = corners
                .iter()
                .flat_map(|corner| match component {
                    5121 => vec![*corner as u8],
                    5123 => (*corner as u16).to_le_bytes().to_vec(),
                    _ => corner.to_le_bytes().to_vec(),
                })
                .collect();
            quad["indices"] = json!(glb.accessor(component, "SCALAR", corners.len(), &raw, None));
            quad["mode"] = json!(mode);
            for ((renderer, plain), (_, found)) in plain.iter().zip(&lit(&glb.finish(checkered(quad)))?) {
                assert_eq!(plain.rgba, found.rgba, "{renderer}: mode {mode} with component type {component}");
            }
        }
    }
    Ok(())
}

#[test]
fn vertex_colors_are_read_from_every_component_type_with_and_without_alpha() -> Result<()> {
    for (component, wide) in [(5121, false), (5121, true), (5123, false), (5123, true), (5126, false), (5126, true)] {
        let channels: &[f32] = if wide { &[1.0, 0.0, 1.0, 1.0] } else { &[1.0, 0.0, 1.0] };
        let raw: Vec<u8> = channels
            .iter()
            .flat_map(|&value| match component {
                5121 => vec![(value * 255.0) as u8],
                5123 => ((value * 65535.0) as u16).to_le_bytes().to_vec(),
                _ => value.to_le_bytes().to_vec(),
            })
            .collect();
        let mut glb = Glb::default();
        let mut quad = glb.quad(0);
        let kind = if wide { "VEC4" } else { "VEC3" };
        quad["attributes"]["COLOR_0"] = json!(glb.accessor(component, kind, 4, &raw.repeat(4), None));
        let parts = load_gltf(&glb.finish(checkered(quad)))?;
        assert_eq!(parts[0].mesh.colors, [glam::Vec4::new(1.0, 0.0, 1.0, 1.0); 4], "{component} {kind}");
    }
    Ok(())
}

#[test]
fn points_and_lines_are_skipped_with_a_warning_and_triangles_stay() -> Result<()> {
    let mut glb = Glb::default();
    let (quad, mut lines) = (glb.quad(0), glb.quad(0));
    lines["mode"] = json!(1);
    let mut document = checkered(quad.clone());
    document["meshes"] = json!([{"name": "Frame", "primitives": [quad, lines]}]);
    let asset = load_gltf_asset(&glb.finish(document))?;
    assert_eq!(asset.warnings(), ["mesh \"Frame\" has points or lines, which are not drawn"]);
    assert_eq!(asset.evaluate(None, 0.0, false)?.len(), 1);
    Ok(())
}

#[test]
fn an_accessor_that_leaves_its_buffer_is_an_error_before_anything_is_read() {
    let model = plain_quad();
    for (accessor, field, value, expected) in [
        (0, "count", json!(5), "a model accessor 0: 5 elements run past the end of its buffer view"),
        (0, "count", json!(u32::MAX), "elements are more than"),
        (0, "byteOffset", json!(u64::MAX), "run past the end"),
        (0, "bufferView", json!(99), "its bufferView is missing"),
        (0, "componentType", json!(5130), "the componentType 5130 is unknown"),
        (4, "componentType", json!(5120), "indices that are not whole numbers"),
    ] {
        let message = error_of(load_gltf(&edited(&model, |document| {
            document["accessors"][accessor][field] = value.clone();
        })));
        assert!(message.contains(expected), "{field}: {message}");
    }
    let outside = error_of(load_gltf(&edited(&model, |document| {
        document["bufferViews"][0]["byteOffset"] = json!(1_000_000);
    })));
    assert!(outside.contains("run past the end of the buffer 0"), "{outside}");
    let mut glb = Glb::default();
    let mut quad = glb.quad(0);
    quad["attributes"].as_object_mut().expect("attributes").remove("NORMAL");
    quad["indices"] = json!(glb.accessor(5121, "SCALAR", 3, &[0, 1, 200], None));
    let index = error_of(load_gltf(&glb.finish(checkered(quad))));
    assert!(index.contains("an index 200 past its 4 vertices"), "{index}");
}

#[test]
fn links_to_missing_parts_and_unknown_words_are_errors_and_never_a_panic() {
    let model = skinned_model(false);
    let animated = |target: Value| {
        edited(&model, |document| {
            document["animations"] =
                json!([{"samplers": [{"input": 0, "output": 0}], "channels": [{"sampler": 0, "target": target}]}]);
        })
    };
    let primitive = |field: &'static str, value: Value| {
        edited(&model, |document| document["meshes"][0]["primitives"][0]["attributes"][field] = value.clone())
    };
    for (model, expected) in [
        (primitive("POSITION", json!(99)), "the POSITION accessor 99, which is missing"),
        (primitive("POSITION", json!(65536)), "the POSITION accessor 65536, which is missing"),
        (animated(json!({"node": 9, "path": "scale"})), "the node 9, which is missing"),
        (animated(json!({"node": 1, "path": "colour"})), "the unknown path Some(\"colour\")"),
        (edited(&model, |document| document["images"] = json!([{"name": "none"}])), "neither a uri nor a bufferView"),
        (
            edited(&model, |document| document["images"] = json!([{"bufferView": null}])),
            "neither a uri nor a bufferView",
        ),
        (
            edited(&model, |document| {
                let empty = json!({"bufferView": 0, "componentType": 5126, "type": "MAT4", "count": 0});
                let accessors = document["accessors"].as_array_mut().expect("accessors");
                accessors.push(empty);
                document["skins"][0]["inverseBindMatrices"] = json!(accessors.len() - 1);
            }),
            "1 joints and 0 inverse bind matrices",
        ),
    ] {
        let message = error_of(load_gltf(&model));
        assert!(message.contains(expected), "{message}");
    }
    let mut cut = model.clone();
    cut[8..12].copy_from_slice(&4u32.to_le_bytes());
    assert!(error_of(load_gltf(&cut)).contains("header is cut short"));
    let empty = edited(&model, |document| document["accessors"][4]["count"] = json!(0));
    assert_eq!(load_gltf(&empty).expect("an empty mesh").len(), 1);
}

#[test]
fn nodes_shared_by_many_parents_are_drawn_once_and_a_deep_chain_loads() -> Result<()> {
    let chain = |copies: usize, length: usize| {
        let mut glb = Glb::default();
        let quad = glb.quad(0);
        let mut nodes: Vec<Value> = (0..length).map(|node| json!({"children": vec![node + 1; copies]})).collect();
        nodes.push(json!({"mesh": 0}));
        load_gltf(&glb.finish(json!({
            "scenes": [{"nodes": [0]}],
            "nodes": nodes,
            "meshes": [{"primitives": [quad]}],
            "materials": [{}]
        })))
    };
    assert_eq!(chain(2, 24)?.len(), 1);
    assert_eq!(chain(1, 50_000)?.len(), 1);
    Ok(())
}
