use super::*;
use supermotion_3d::{Camera, ClipLayer, Material, Mesh, Posing, SurfaceMap, Texture};

fn staged(mut parts: Vec<ModelPart>, tilt: f32) -> Scene {
    parts[0].matrix = glam::Mat4::from_rotation_x(tilt);
    let mut staged = scene(
        parts,
        vec![
            light(LightKind::Directional, Vec3::new(0.0, 0.1, 1.0), 2.0),
            light(LightKind::Point, Vec3::new(-0.6, -0.4, 1.0), 1.0),
        ],
    );
    staged.environment = Environment::Studio;
    let mut backdrop = Material::default();
    backdrop.unlit = true;
    backdrop.color = glam::Vec4::new(0.2, 0.7, 0.9, 1.0);
    let mut mesh = Mesh::default();
    mesh.positions = vec![Vec3::new(-2.0, 0.1, -0.5), Vec3::new(2.0, 0.1, -0.5), Vec3::new(0.0, 3.0, -0.5)];
    mesh.normals = vec![Vec3::Z; 3];
    mesh.indices = vec![0, 1, 2];
    staged.objects.push(Object::Mesh { mesh: Arc::new(mesh), matrix: glam::Mat4::IDENTITY, material: backdrop });
    staged
}

fn extended(extensions: Value, image: &[u8]) -> Result<Vec<ModelPart>> {
    let material = json!({
        "pbrMetallicRoughness": {"metallicFactor": 0, "roughnessFactor": 0.4, "baseColorFactor": [0.5, 0.3, 0.2, 1]},
        "extensions": extensions,
    });
    load_gltf(&quad_model(material, image))
}

fn largest_difference(a: &Image, b: &Image, columns: std::ops::Range<u32>) -> u8 {
    let pixels = columns.flat_map(|x| (27..37).map(move |y| (x, y)));
    pixels
        .flat_map(|(x, y)| {
            let (a, b) = (at(a, x, y), at(b, x, y));
            [0, 1, 2, 3].map(|channel| a[channel].abs_diff(b[channel]))
        })
        .max()
        .unwrap_or(0)
}

#[test]
fn extension_textures_scale_their_factor_through_their_own_channel_on_both_renderers() -> Result<()> {
    let red = ([255, 0, 0, 0], [0, 255, 255, 255]);
    let green = ([0, 255, 0, 0], [255, 0, 255, 255]);
    let alpha = ([0, 0, 0, 255], [255, 255, 255, 0]);
    let color = ([255, 255, 255, 0], [0, 0, 0, 255]);
    let along_u = ([255, 128, 255, 0], [255, 128, 0, 255]);
    let coat = |factor: f32, roughness: f32| json!({"KHR_materials_clearcoat": {"clearcoatFactor": factor, "clearcoatRoughnessFactor": roughness}});
    let sheen = |color: f32, roughness: f32| json!({"KHR_materials_sheen": {"sheenColorFactor": [color, color, color], "sheenRoughnessFactor": roughness}});
    let film = |factor: f32, thickest: f32| {
        json!({"KHR_materials_iridescence": {
            "iridescenceFactor": factor, "iridescenceThicknessMinimum": 200, "iridescenceThicknessMaximum": thickest
        }})
    };
    let glass = |factor: f32, thickness: f32| {
        json!({
            "KHR_materials_transmission": {"transmissionFactor": factor},
            "KHR_materials_volume": {
                "thicknessFactor": thickness, "attenuationDistance": 0.3, "attenuationColor": [0.9, 0.4, 0.2]
            }
        })
    };
    let specular = |factor: f32, color: f32| json!({"KHR_materials_specular": {"specularFactor": factor, "specularColorFactor": [color, color, color]}});
    let brushed = |strength: f32| json!({"KHR_materials_anisotropy": {"anisotropyStrength": strength}});
    for (extension, slot, texels, full, none) in [
        ("KHR_materials_clearcoat", "clearcoatTexture", red, coat(1.0, 0.1), coat(0.0, 0.1)),
        ("KHR_materials_clearcoat", "clearcoatRoughnessTexture", green, coat(1.0, 0.8), coat(1.0, 0.0)),
        ("KHR_materials_sheen", "sheenColorTexture", color, sheen(1.0, 0.5), sheen(0.0, 0.5)),
        ("KHR_materials_sheen", "sheenRoughnessTexture", alpha, sheen(1.0, 0.9), sheen(1.0, 0.0)),
        ("KHR_materials_iridescence", "iridescenceTexture", red, film(1.0, 500.0), film(0.0, 500.0)),
        ("KHR_materials_iridescence", "iridescenceThicknessTexture", green, film(1.0, 500.0), film(1.0, 200.0)),
        ("KHR_materials_transmission", "transmissionTexture", red, glass(1.0, 0.4), glass(0.0, 0.4)),
        ("KHR_materials_volume", "thicknessTexture", green, glass(1.0, 0.4), glass(1.0, 0.0)),
        ("KHR_materials_specular", "specularTexture", alpha, specular(1.0, 1.0), specular(0.0, 1.0)),
        ("KHR_materials_specular", "specularColorTexture", color, specular(1.0, 1.0), specular(1.0, 0.0)),
        ("KHR_materials_anisotropy", "anisotropyTexture", along_u, brushed(1.0), brushed(0.0)),
    ] {
        let image = png(2, 1, &[texels.0, texels.1].concat());
        let mut mapped = full.clone();
        mapped[extension][slot] = json!({"index": 0});
        let tilt = if extension == "KHR_materials_sheen" { -1.1 } else { 0.0 };
        let mapped = pictures(&staged(extended(mapped, &image)?, tilt))?;
        let full = pictures(&staged(extended(full, &image)?, tilt))?;
        let none = pictures(&staged(extended(none, &image)?, tilt))?;
        for (index, (renderer, picture)) in mapped.iter().enumerate() {
            let (full, none) = (&full[index].1, &none[index].1);
            let (left, right) = (largest_difference(picture, full, 19..31), largest_difference(picture, none, 33..45));
            assert!(left <= 3 && right <= 3, "{renderer} {slot}: {left} from the full factor, {right} from none");
            let shown = largest_difference(full, none, 19..45);
            assert!(shown >= 8, "{renderer} {slot}: the factor shows by {shown}");
            let apart = largest_difference(picture, &mapped[0].1, 19..31).max(largest_difference(
                picture,
                &mapped[0].1,
                33..45,
            ));
            assert!(apart <= 3, "{renderer} {slot}: {apart} from the CPU");
        }
    }
    Ok(())
}

fn brightness(extensions: Value, normal: Value, image: &[u8], sun: Vec3) -> Result<Vec<u8>> {
    let mut material = json!({"pbrMetallicRoughness": {"metallicFactor": 0, "roughnessFactor": 0.5}});
    material["extensions"] = extensions;
    if !normal.is_null() {
        material["normalTexture"] = normal;
    }
    let sun = light(LightKind::Directional, sun, 1.2);
    let images = pictures(&scene(load_gltf(&quad_model(material, image))?, vec![sun]))?;
    Ok(images.iter().map(|(_, image)| at(image, 32, 32)[0]).collect())
}

#[test]
fn the_green_of_a_normal_map_leans_the_surface_up_the_image() -> Result<()> {
    let up = png(1, 1, &[128, 192, 238, 255]);
    let normal = json!({"index": 0});
    let from_above = brightness(json!({}), normal.clone(), &up, Vec3::new(0.0, 1.0, 1.0))?;
    let from_below = brightness(json!({}), normal, &up, Vec3::new(0.0, -1.0, 1.0))?;
    for (above, below) in from_above.iter().zip(&from_below) {
        assert!(*above > *below + 20, "a surface that leans up is lit from above: {above} {below}");
    }
    assert!(from_above.iter().all(|value| value.abs_diff(from_above[0]) <= 2), "{from_above:?}");
    Ok(())
}

#[test]
fn a_clear_coat_keeps_its_own_normal() -> Result<()> {
    let tilted = png(1, 1, &[218, 128, 218, 255]);
    let sun = Vec3::new(0.0, 0.0, 1.0);
    let map = json!({"index": 0});
    let coat = |normal: Value| {
        let mut coat = json!({"clearcoatFactor": 1.0, "clearcoatRoughnessFactor": 0.2});
        if !normal.is_null() {
            coat["clearcoatNormalTexture"] = normal;
        }
        json!({"KHR_materials_clearcoat": coat})
    };
    let bare = brightness(json!({}), map.clone(), &tilted, sun)?;
    let smooth_coat = brightness(coat(Value::Null), map.clone(), &tilted, sun)?;
    let tilted_coat = brightness(coat(map.clone()), map.clone(), &tilted, sun)?;
    let weak_tilt = brightness(coat(json!({"index": 0, "scale": 0.0})), map, &tilted, sun)?;
    for index in 0..bare.len() {
        let [bare, smooth, tilted, weak] = [&bare, &smooth_coat, &tilted_coat, &weak_tilt].map(|list| list[index]);
        assert!(smooth > bare + 20, "the coat over a tilted base still faces the light: {bare} {smooth}");
        assert!(tilted + 20 < smooth, "its own normal map turns the highlight away: {tilted} {smooth}");
        assert!(weak.abs_diff(smooth) <= 1, "a scale of 0 leaves the coat smooth: {weak} {smooth}");
    }
    for list in [&smooth_coat, &tilted_coat] {
        assert!(list.iter().all(|value| value.abs_diff(list[0]) <= 2), "both renderers agree: {list:?}");
    }
    Ok(())
}

#[test]
fn dispersion_splits_the_colours_of_a_refracted_edge() -> Result<()> {
    let white = png(1, 1, &[255; 4]);
    let spread = |dispersion: f32| -> Result<Vec<u8>> {
        let extensions = json!({
            "KHR_materials_transmission": {"transmissionFactor": 1.0},
            "KHR_materials_volume": {"thicknessFactor": 0.8},
            "KHR_materials_ior": {"ior": 1.6},
            "KHR_materials_dispersion": {"dispersion": dispersion}
        });
        let material = json!({
            "pbrMetallicRoughness": {"metallicFactor": 0, "roughnessFactor": 0},
            "extensions": extensions,
        });
        let mut dispersed = staged(load_gltf(&quad_model(material, &white))?, 0.9);
        dispersed.lights.clear();
        dispersed.environment = Environment::None;
        if let Some(Object::Mesh { material, .. }) = dispersed.objects.last_mut() {
            material.color = glam::Vec4::ONE;
        }
        let pictures = pictures(&dispersed)?;
        let fringe = |image: &Image| {
            let pixels = image.rgba.as_chunks::<4>().0.iter().map(|pixel| pixel[0].abs_diff(pixel[2]));
            pixels.max().unwrap_or(0)
        };
        Ok(pictures.iter().map(|(_, image)| fringe(image)).collect())
    };
    let (plain, split) = (spread(0.0)?, spread(8.0)?);
    for (plain, split) in plain.iter().zip(&split) {
        assert!(*plain <= 3 && *split > 60, "red and blue part only with dispersion: {plain} {split}");
    }
    Ok(())
}

#[test]
fn material_props_take_the_extension_fields_and_maps() -> Result<()> {
    struct Checkers;
    impl Assets for Checkers {
        fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
            Err(supermotion_3d::Error::new(format!("no model {src}")))
        }

        fn texture(&mut self, _src: &str) -> Result<Arc<Texture>> {
            Texture::from_encoded(&png(2, 1, &[255, 255, 255, 255, 0, 0, 0, 0])).map(Arc::new)
        }
    }
    let parsed = |material: Value| -> Result<Material> {
        let scene = json!({
            "camera": {"position": [0, 0, 2], "target": [0, 0, 0], "up": [0, 1, 0], "fov": 45, "near": 0.1, "far": 100},
            "objects": [{"kind": "mesh", "geometry": "box", "args": [1, 1, 1], "material": material}]
        });
        match parse_scene(&scene.to_string(), &mut Checkers)?.objects.remove(0) {
            Object::Mesh { material, .. } => Ok(material),
            _ => panic!("a mesh"),
        }
    };
    let material = parsed(json!({
        "specular": 0.4, "specularColor": [1, 0.5, 0.25], "dispersion": 2, "iridescenceThicknessMin": 150
    }))?;
    assert_eq!((material.specular, material.dispersion, material.iridescence_thickness_min), (0.4, 2.0, 150.0));
    assert!(material.surface_maps.is_none());
    for map in SurfaceMap::ALL {
        let material = parsed(json!({map.prop(): {"src": "map.png", "wrap": "mirror"}}))?;
        let texture = material.surface_map(map).unwrap_or_else(|| panic!("{} is read", map.prop()));
        assert_eq!(texture.linear, map.is_linear(), "{}", map.prop());
        assert_eq!(texture.wrap_u, supermotion_3d::TextureWrap::MirroredRepeat);
    }
    assert!(error_of(parsed(json!({"specular": 2}))).contains("specular"));
    assert!(error_of(parsed(json!({"dispersion": -1}))).contains("dispersion"));
    Ok(())
}

fn painted_shop() -> Vec<u8> {
    let mut glb = Glb::default();
    let mut quad = glb.quad(0);
    quad["extensions"] = json!({"KHR_materials_variants": {"mappings": [
        {"material": 1, "variants": [0]},
        {"material": 2, "variants": [1, 2]}
    ]}});
    let blue_red = png(2, 1, &[0, 0, 255, 255, 255, 0, 0, 255]);
    let plain = |name: &str, color: Value| json!({"name": name, "pbrMetallicRoughness": {"metallicFactor": 0, "baseColorFactor": color}});
    glb.finish(json!({
        "extensionsRequired": ["KHR_materials_variants"],
        "extensions": {
            "KHR_materials_variants": {"variants": [{"name": "Lime"}, {"name": "Split"}, {"name": "Also split"}]},
            "KHR_lights_punctual": {"lights": [
                {"name": "Lamp", "type": "spot", "color": [1, 0.5, 0], "intensity": 3, "range": 9,
                 "spot": {"innerConeAngle": 0.25, "outerConeAngle": 0.5}},
                {"type": "directional"}
            ]}
        },
        "nodes": [
            {"mesh": 0, "children": [1, 3]},
            {"name": "Rig", "translation": [0, 0, 1], "children": [2]},
            {"name": "Lamp node", "rotation": [0, HALF, 0, HALF], "extensions": {"KHR_lights_punctual": {"light": 0}}},
            {"name": "Shot", "camera": 0, "translation": [0, 0, 4], "extensions": {"KHR_lights_punctual": {"light": 1}}}
        ],
        "cameras": [{"type": "perspective", "perspective": {"yfov": 0.5, "znear": 0.2}}],
        "meshes": [{"primitives": [quad]}],
        "materials": [
            plain("Grey", json!([0.5, 0.5, 0.5, 1])),
            plain("Green", json!([0, 1, 0, 1])),
            {"name": "Halves", "pbrMetallicRoughness": {
                "metallicFactor": 0, "baseColorTexture": {"index": 0, "texCoord": 1}
            }}
        ],
        "samplers": [{"magFilter": 9728, "wrapS": 33071, "wrapT": 33071}],
        "images": [{"uri": data_uri(&blue_red)}],
        "textures": [{"source": 0, "sampler": 0}]
    }))
}

#[test]
fn a_variant_swaps_materials_by_name_or_index_with_their_own_uv_set() -> Result<()> {
    let mut models = Models::new(&painted_shop())?;
    let mut pixels = |fields: Value| -> Result<[[u8; 4]; 2]> {
        let image = render(&models.scene("model", fields)?, SIZE, SIZE, 1)?;
        Ok([at(&image, 24, 32), at(&image, 40, 32)])
    };
    let [left, right] = pixels(json!({}))?;
    assert!(left == right && left[0] == left[1], "the default material is grey: {left:?} {right:?}");
    assert_eq!(pixels(json!({"variant": "Lime"}))?, [[0, 255, 0, 255]; 2]);
    let split = [[255, 0, 0, 255], [0, 0, 255, 255]];
    assert_eq!(pixels(json!({"variant": "Split"}))?, split, "the map reads the mirrored second UV set");
    assert_eq!(pixels(json!({"variant": 2}))?, split);
    let repainted = pixels(json!({"variant": 0, "materialOverrides": {"Green": {"color": [1, 1, 1]}}}))?;
    assert_eq!(repainted, [[255; 4]; 2], "overrides see the material of the variant");
    let message = error_of(pixels(json!({"variant": "Mint"})));
    assert!(message.contains("no variant named \"Mint\"") && message.contains("Lime, Split, Also split"), "{message}");
    Ok(())
}

#[test]
fn punctual_lights_follow_their_nodes_when_a_mesh_asks_for_them() -> Result<()> {
    let mut models = Models::new(&painted_shop())?;
    assert_eq!(models.scene("model", json!({}))?.lights.len(), 1, "a model's lights are off by default");
    let moved = json!([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 5, 0, 0, 1]);
    let lights = models.scene("model", json!({"lights": 2, "matrix": moved}))?.lights;
    assert_eq!(lights.len(), 3);
    let lamp = &lights[1];
    assert!((lamp.position - Vec3::new(5.0, 0.0, 1.0)).length() < 1e-5, "{:?}", lamp.position);
    assert!((lamp.target - lamp.position - Vec3::NEG_X).length() < 1e-5, "it shines along its -Z: {:?}", lamp.target);
    assert_eq!((lamp.intensity, lamp.distance, lamp.color), (6.0, Some(9.0), Vec3::new(1.0, 0.5, 0.0)));
    assert!((lamp.penumbra.expect("a penumbra") - 0.5).abs() < 1e-6);
    let LightKind::Spot { cone_degrees } = lamp.kind else { panic!("a spot light") };
    assert!((cone_degrees - 0.5f32.to_degrees()).abs() < 1e-4);
    assert_eq!((lights[2].kind, lights[2].intensity), (LightKind::Directional, 2.0));
    let turned = json!({"lights": true, "nodeOverrides": {"Rig": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 3, 0, 1]}});
    let lamp = models.scene("model", turned)?.lights.remove(1);
    assert!((lamp.position - Vec3::new(0.0, 3.0, 1.0)).length() < 1e-5, "node overrides carry the light");
    Ok(())
}

#[test]
fn a_scene_looks_through_a_model_camera() -> Result<()> {
    let mut models = Models::new(&painted_shop())?;
    let mut camera = |camera: Value| -> Result<Camera> {
        let scene = json!({"camera": camera, "objects": []});
        Ok(parse_scene(&scene.to_string(), &mut models)?.camera)
    };
    let shot = camera(json!({"src": "shop.glb", "camera": "Shot", "far": 50}))?;
    assert!((shot.position - Vec3::new(0.0, 0.0, 4.0)).length() < 1e-5);
    assert!((shot.target - Vec3::new(0.0, 0.0, 3.0)).length() < 1e-5 && (shot.up - Vec3::Y).length() < 1e-5);
    assert!((shot.fov_y_degrees - 0.5f32.to_degrees()).abs() < 1e-4);
    assert_eq!((shot.near, shot.far), (0.2, 50.0));
    assert_eq!(camera(json!({"src": "shop.glb"}))?.far, 1000.0, "the first camera, with an endless far plane");
    let message = error_of(camera(json!({"src": "shop.glb", "camera": "Drone"})));
    assert!(message.contains("no camera named \"Drone\"") && message.contains("Shot"), "{message}");
    Ok(())
}

#[test]
fn model_info_lists_what_a_composition_can_name() -> Result<()> {
    let info = load_gltf_asset(&painted_shop())?.info()?;
    assert_eq!(info.variants, ["Lime", "Split", "Also split"]);
    assert_eq!(info.materials, ["Grey"]);
    assert_eq!(info.nodes, ["Rig", "Lamp node", "Shot"]);
    assert_eq!(info.lights, [Some("Lamp".to_owned()), Some("Shot".to_owned())]);
    assert_eq!(info.cameras[0].0.as_deref(), Some("Shot"));
    assert_eq!((info.parts, info.vertices, info.triangles), (1, 4, 2));
    assert_eq!(info.bounds, [Vec3::new(-0.5, -0.5, 0.0), Vec3::new(0.5, 0.5, 0.0)]);
    let turning = turning_model("LINEAR", &[[0.0, 0.0, 0.0, 1.0], [0.0, HALF, 0.0, HALF]])?;
    let clip = &turning.info()?.clips[0];
    assert!(clip.seconds > 0.0);
    Ok(())
}

#[test]
fn rotations_crossfade_and_add_the_short_way() -> Result<()> {
    let turning = turning_model("LINEAR", &[[0.0, 0.0, 0.0, 1.0], [0.0, HALF, 0.0, HALF]])?;
    let end = turning.info()?.clips[0].seconds;
    let angle = |layers: &[ClipLayer<'_>]| -> Result<f32> {
        let parts = turning.pose(&Posing { layers, ..Posing::default() })?;
        let x = parts[0].matrix.transform_vector3(Vec3::X);
        Ok((-x.z).atan2(x.x).to_degrees())
    };
    let layer = |seconds: f32, weight: f32, additive: bool| ClipLayer {
        weight,
        additive,
        ..ClipLayer::new(Selector::Index(0), seconds, false)
    };
    let near = |found: f32, expected: f32| assert!((found - expected).abs() < 0.01, "{found}, not {expected}");
    near(angle(&[layer(end, 1.0, false)])?, 90.0);
    near(angle(&[layer(0.0, 1.0, false), layer(end, 1.0, false)])?, 45.0);
    near(angle(&[layer(end, 0.5, false)])?, 45.0);
    near(angle(&[layer(end, 1.0, false), layer(end, 0.5, true)])?, 135.0);
    near(angle(&[layer(end, 0.0, false)])?, 0.0);
    Ok(())
}
