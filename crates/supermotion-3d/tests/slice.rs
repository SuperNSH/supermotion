#[path = "support/graphics_card.rs"]
mod graphics_card;

use std::collections::HashSet;
use std::sync::Arc;

use glam::{Mat4, Vec3, Vec4};
use supermotion_3d::gpu::render_gpu;
use supermotion_3d::{
    Assets, Error, Mesh, MeshKey, ModelPart, Object, Result, Scene, Texture, parse_scene, primitive, render,
};

const HEAD: &str = r#""camera":{"position":[3,3,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"studio","antialias":1,"lights":[{"type":"directional","position":[2,4,3],"intensity":2}]"#;
const TOP_HALF: &str = r#"{"kind":"planes","planes":[[0,1,0,0]]}"#;

#[derive(Default)]
struct Files {
    built: Vec<MeshKey>,
}

impl Assets for Files {
    fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
        if src != "split" {
            return Err(Error::new(format!("no model {src}")));
        }
        let cube = primitive("box", &[2.0; 3])?;
        let mut parts = Vec::new();
        for (index, color) in [Vec4::X, Vec4::Y].into_iter().enumerate() {
            let mut mesh = cube.clone();
            let offset = Vec3::X * (index as f32 * 3.0);
            mesh.positions.iter_mut().for_each(|p| *p -= offset);
            mesh.indices = cube.indices.as_chunks::<3>().0.iter().skip(index).step_by(2).flatten().copied().collect();
            let mut part =
                ModelPart { mesh: Arc::new(mesh), matrix: Mat4::from_translation(offset), ..ModelPart::default() };
            part.material.color = color + Vec4::W;
            parts.push(part);
        }
        Ok(Arc::new(parts))
    }

    fn texture(&mut self, _src: &str) -> Result<Arc<Texture>> {
        Ok(Arc::new(Texture::from_srgb_rgba8(2, 2, &[255, 0, 0, 255].repeat(4))?))
    }

    fn mesh(&mut self, key: MeshKey, build: &mut dyn FnMut() -> Result<Mesh>) -> Result<Arc<Mesh>> {
        self.built.push(key);
        build().map(Arc::new)
    }
}

fn scene(object: &str) -> Result<Scene> {
    parse_scene(&format!(r#"{{{HEAD},"objects":[{{{object}}}]}}"#), &mut Files::default())
}

fn cube(at: Vec3, rest: &str) -> String {
    let Vec3 { x, y, z } = at;
    format!(r#""kind":"mesh","geometry":"box","args":[2,2,2],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,{x},{y},{z},1],{rest}"#)
}

fn error_of(object: &str) -> String {
    scene(object).map(|_| ()).expect_err("an error").to_string()
}

fn volume(scene: &Scene) -> f64 {
    let mut edges = HashSet::new();
    let mut total = 0.0;
    for object in &scene.objects {
        let Object::Mesh { mesh, .. } = object else { continue };
        for face in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = face.map(|index| mesh.positions[index as usize].as_dvec3());
            for (from, to) in [(a, b), (b, c), (c, a)] {
                let [from, to] = [from, to].map(|v| (v.as_vec3() + 0.0).to_array().map(f32::to_bits));
                assert_ne!(from, to);
                assert!(edges.insert((from, to)), "duplicate directed edge in {face:?}");
            }
            total += a.dot(b.cross(c)) / 6.0;
        }
    }
    for &(a, b) in &edges {
        assert!(edges.contains(&(b, a)), "unpaired {:?} -> {:?}", a.map(f32::from_bits), b.map(f32::from_bits));
    }
    total
}

#[test]
fn material_seams_share_one_closed_section() -> Result<()> {
    for operation in [format!(r#""keep":{TOP_HALF}"#), format!(r#""away":[{TOP_HALF}]"#)] {
        let cut = scene(&format!(
            r#""kind":"model","src":"split","objectId":5,"cut":{{{operation},"inside":{{"color":[0,0,1,1]}}}}"#
        ))?;
        assert_eq!(cut.object_ids, [5, 5, 5]);
        assert!((volume(&cut) - 4.0).abs() < 1e-5);
        for (index, object) in cut.objects.iter().enumerate() {
            let Object::Mesh { mesh, matrix, material } = object else { panic!("mesh expected") };
            mesh.check()?;
            assert_eq!(*matrix, Mat4::IDENTITY);
            assert_eq!(material.color, [Vec4::X, Vec4::Y, Vec4::Z][index] + Vec4::W);
            assert_eq!(mesh.positions.len(), mesh.uvs.len());
            if index == 2 {
                assert!(mesh.positions.iter().all(|p| p.y == 0.0));
            }
        }
    }
    Ok(())
}

#[test]
fn a_cut_gives_the_skin_and_its_faces_in_two_materials() -> Result<()> {
    let own = r#""material":{"color":[1,1,1,1],"map":"red.png","roughness":0.3},"castShadow":false,"objectId":7"#;
    let cut = scene(&cube(Vec3::ZERO, &format!(r#"{own},"cut":{{"away":[{TOP_HALF}]}}"#)))?;
    assert_eq!(cut.object_ids, [7, 7]);
    assert!((volume(&cut) - 4.0).abs() < 1e-5, "{}", volume(&cut));
    let [Object::Mesh { material: skin, .. }, Object::Mesh { material: inside, mesh, .. }] = cut.objects.as_slice()
    else {
        panic!("two meshes, not {}", cut.objects.len());
    };
    assert!(skin.texture.is_some() && inside.texture.is_none());
    assert_eq!((inside.roughness, inside.color), (skin.roughness, skin.color));
    assert!(!skin.cast_shadow && !inside.cast_shadow);
    assert!(mesh.normals.iter().all(|normal| normal.distance(Vec3::Y) < 1e-6));

    let paint = r#""inside":{"color":[1,0,0,1],"roughness":0.9}"#;
    let painted = scene(&cube(Vec3::ZERO, &format!(r#"{own},"cut":{{"away":[{TOP_HALF}],{paint}}}"#)))?;
    let Object::Mesh { material, .. } = &painted.objects[1] else { panic!("a mesh") };
    assert!((material.roughness - 0.9).abs() < 1e-6 && material.color.y < 1e-6);
    Ok(())
}

#[test]
fn the_picture_on_a_cut_face_repeats_by_inside_scale() -> Result<()> {
    let widest = |scale: f32| -> Result<f32> {
        let cut = scene(&cube(Vec3::ZERO, &format!(r#""cut":{{"away":[{TOP_HALF}],"insideScale":{scale}}}"#)))?;
        let Object::Mesh { mesh, .. } = &cut.objects[1] else { panic!("a mesh") };
        let across = mesh.uvs.iter().map(|uv| uv.x);
        Ok(across.clone().fold(f32::MIN, f32::max) - across.fold(f32::MAX, f32::min))
    };
    assert!((widest(1.0)? - 2.0).abs() < 1e-4);
    assert!((widest(0.5)? - 4.0).abs() < 1e-4);
    Ok(())
}

#[test]
fn a_cut_piece_that_flies_is_built_once() -> Result<()> {
    let cut = r#""cut":{"keep":{"kind":"ball","center":[0.5,0.5,0.5],"radius":0.9},"thickness":0.1}"#;
    let keys = |at: Vec3| -> Result<Vec<MeshKey>> {
        let mut files = Files::default();
        parse_scene(&format!(r#"{{{HEAD},"objects":[{{{}}}]}}"#, cube(at, cut)), &mut files)?;
        Ok(files.built)
    };
    let here = keys(Vec3::ZERO)?;
    assert_eq!(here.len(), 3);
    assert_eq!(here, keys(Vec3::new(3.7, -1.3, 0.21))?);
    Ok(())
}

#[test]
fn a_tool_in_the_world_stays_while_the_model_moves_through_it() -> Result<()> {
    for (space, left) in [("object", 4.0), ("world", 2.0)] {
        let cut = format!(r#""cut":{{"away":[{TOP_HALF}],"space":"{space}"}}"#);
        let found = volume(&scene(&cube(Vec3::Y * 0.5, &cut))?);
        assert!((found - left).abs() < 1e-5, "{space}: {found}");
    }
    Ok(())
}

#[test]
fn every_kind_of_tool_removes_its_own_volume() -> Result<()> {
    let block = r#"{"kind":"block","size":[1,1,1],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]}"#;
    let cylinder = r#"{"kind":"cylinder","from":[0,-2,0],"to":[0,2,0],"radius":0.5}"#;
    let ball = r#"{"kind":"ball","center":[0,0,0],"radius":0.8}"#;
    let wedge = r#"{"kind":"wedge","from":0,"to":90,"axis":"y","at":[0,0,0]}"#;
    let round = std::f64::consts::PI;
    let cases = [
        (block, 1.0, 1e-4),
        (cylinder, round * 0.5, 0.02),
        (ball, round * 0.8f64.powi(3) * 4.0 / 3.0, 0.12),
        (wedge, 2.0, 1e-4),
    ];
    for (tool, removed, slack) in cases {
        let found = 8.0 - volume(&scene(&cube(Vec3::ZERO, &format!(r#""cut":{{"away":[{tool}]}}"#)))?);
        assert!((found - removed).abs() < slack, "{tool} removes {found}, not {removed}");
    }
    Ok(())
}

#[test]
fn a_cut_scene_paints_the_same_bytes_on_any_number_of_threads() -> Result<()> {
    let tools =
        r#"{"kind":"ball","center":[1,1,1],"radius":0.8},{"kind":"wedge","from":200,"to":260,"axis":"y","at":[0,0,0]}"#;
    let object = cube(Vec3::ZERO, &format!(r#""cut":{{"away":[{tools}]}}"#));
    let one = render(&scene(&object)?, 160, 120, 1)?;
    assert_ne!(one.rgba, render(&scene(&cube(Vec3::ZERO, r#""cut":null"#))?, 160, 120, 1)?.rgba);
    assert_eq!(one.rgba, render(&scene(&object)?, 160, 120, 8)?.rgba);
    Ok(())
}

#[test]
fn cut_shadow() -> Result<()> {
    let scene = |cut: &str| {
        parse_scene(
            &format!(
                r#"{{"camera":{{"position":[-1,6,0],"target":[-1,0,0],"up":[0,0,-1],"fov":45,"near":0.1,"far":100}},
                "environment":"none","antialias":1,"shadows":true,
                "lights":[{{"type":"directional","position":[3,3,0],"target":[0,0,0],"intensity":2}}],
                "objects":[
                    {{"kind":"mesh","geometry":"box","args":[8,0.1,8],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,-0.05,0,1]}},
                    {{"kind":"mesh","geometry":"box","args":[1,1,1],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,1,0,1],"cut":{cut}}}
                ]}}"#
            ),
            &mut Files::default(),
        )
    };
    let hole = r#"{"away":[{"kind":"cylinder","from":[-2,-2,0],"to":[2,2,0],"radius":0.35}]}"#;
    let (solid, holed) = (scene("null")?, scene(hole)?);
    let middle = |rgba: &[u8]| i32::from(rgba[(32 * 64 + 32) * 4]);
    let on_cpu = |scene: &Scene| render(scene, 64, 64, 2).map(|image| middle(&image.rgba));
    let (dark, lit) = (on_cpu(&solid)?, on_cpu(&holed)?);
    assert!(lit > dark + 60, "CPU: {dark} in the shadow, {lit} through the hole");
    let Some((device, queue)) = graphics_card::device() else { return Ok(()) };
    let on_gpu = |scene: &Scene| -> Result<i32> {
        Ok(middle(&render_gpu(&device, &queue, scene, 64, 64)?.read(&device, &queue)?.rgba))
    };
    let (dark, lit) = (on_gpu(&solid)?, on_gpu(&holed)?);
    assert!(lit > dark + 60, "GPU: {dark} in the shadow, {lit} through the hole");
    Ok(())
}

#[test]
fn a_cut_that_cannot_work_says_why() {
    let cut = |inner: &str| error_of(&cube(Vec3::ZERO, &format!(r#""cut":{{{inner}}}"#)));
    let empty = r#"{"kind":"planes","planes":[[1,0,0,-1],[-1,0,0,-1]]}"#;
    assert!(cut(&format!(r#""away":[{empty}]"#)).contains("no volume"));
    let many = [TOP_HALF; 33].join(",");
    assert!(cut(&format!(r#""away":[{many}]"#)).contains("at most 32 tools, not 33"));
    assert!(cut(r#""keep":{"kind":"wedge","from":0,"to":200,"axis":"y","at":[0,0,0]}"#).contains("180 degrees"));
    assert!(cut(r#""space":"room""#).contains("cut space"));
    let away = format!(r#""cut":{{"away":[{TOP_HALF}]}}"#);
    let copies = r#""instances":{"matrices":[[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]]}"#;
    assert!(error_of(&cube(Vec3::ZERO, &format!("{copies},{away}"))).contains("cut does not work with instances"));
    let line = r#""kind":"line","points":[0,0,0,1,1,1],"width":0.1,"color":[1,1,1,1]"#;
    assert!(error_of(&format!("{line},{away}")).contains("cut works on meshes only"));
}
