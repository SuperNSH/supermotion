#[path = "support/projection.rs"]
mod support;

use std::sync::Arc;

use glam::{Vec3, Vec4};
use supermotion_3d::{Image, Object, Result, Scene, parse_scene, render};
use support::{Stock, caustics, striped_floor, triplanar_box};

const SIDE: u32 = 192;

fn paint(scene: &Scene) -> Result<Image> {
    let image = render(scene, SIDE, SIDE, 1)?;
    assert_eq!(image.rgba, render(scene, SIDE, SIDE, 4)?.rgba);
    Ok(image)
}

fn seen(image: &Image, eye: Vec3, target: Vec3, at: Vec3) -> [u8; 3] {
    let view = glam::camera::rh::view::look_at_mat4(eye, target, Vec3::Y);
    let clip = glam::camera::rh::proj::directx::perspective(45.0_f32.to_radians(), 1.0, 0.1, 100.0)
        * view
        * Vec4::from((at, 1.0));
    let ndc = clip.truncate() / clip.w;
    let x = ((ndc.x * 0.5 + 0.5) * SIDE as f32) as u32;
    let y = ((0.5 - ndc.y * 0.5) * SIDE as f32) as u32;
    let offset = ((y * image.width + x) * 4) as usize;
    [image.rgba[offset], image.rgba[offset + 1], image.rgba[offset + 2]]
}

fn without_uvs(mut scene: Scene) -> Scene {
    for object in &mut scene.objects {
        if let Object::Mesh { mesh, .. } = object {
            let mesh = Arc::make_mut(mesh);
            mesh.uvs.clear();
            mesh.uvs1.clear();
        }
    }
    scene
}

#[test]
fn a_triplanar_map_shows_upright_on_three_faces_of_a_mesh_without_uvs() -> Result<()> {
    let (red, green, blue, white) = ([255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]);
    let eye = Vec3::splat(4.0);
    let image = paint(&without_uvs(parse_scene(&triplanar_box(0.0), &mut Stock)?))?;
    let at = |x, y, z| seen(&image, eye, Vec3::ZERO, Vec3::new(x, y, z));
    let front = [at(-0.5, 0.5, 1.0), at(0.5, 0.5, 1.0), at(-0.5, -0.5, 1.0), at(0.5, -0.5, 1.0)];
    assert_eq!(front, [red, green, blue, white], "the +Z face");
    let right = [at(1.0, 0.5, 0.5), at(1.0, 0.5, -0.5), at(1.0, -0.5, 0.5), at(1.0, -0.5, -0.5)];
    assert_eq!(right, [red, green, blue, white], "the +X face");
    let top = [at(-0.5, 1.0, -0.5), at(0.5, 1.0, -0.5), at(-0.5, 1.0, 0.5), at(0.5, 1.0, 0.5)];
    assert_eq!(top, [red, green, blue, white], "the +Y face");
    Ok(())
}

#[test]
fn a_triplanar_map_sticks_to_a_moved_object() -> Result<()> {
    let here = paint(&parse_scene(&triplanar_box(0.0), &mut Stock)?)?;
    let there = paint(&parse_scene(&triplanar_box(3.0), &mut Stock)?)?;
    let differing = here.rgba.iter().zip(&there.rgba).filter(|(a, b)| a.abs_diff(**b) > 1).count();
    assert!(differing < 64, "{differing} bytes moved with the object");
    Ok(())
}

#[test]
fn a_bad_projection_is_refused_by_name() {
    let cases = [
        (r#"{"projection":"sphere"}"#, "Mesh: material projection must be \"triplanar\", not \"sphere\""),
        (r#"{"projection":"triplanar","projectionScale":0}"#, "Mesh: material projectionScale must be above 0, not 0"),
        (r#"{"projectionScale":2}"#, "Mesh: material projectionScale needs projection: \"triplanar\""),
    ];
    for (material, expected) in cases {
        let json = format!(
            r#"{{"camera":{{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"objects":[{{"kind":"mesh","geometry":"box","args":[1,1,1],"material":{material}}}]}}"#
        );
        let message = parse_scene(&json, &mut Stock).err().map(|error| error.message().to_owned());
        assert_eq!(message.as_deref(), Some(expected));
    }
}

#[test]
fn a_spot_light_map_throws_stripes_on_the_floor() -> Result<()> {
    let eye = Vec3::new(0.0, 7.0, 0.01);
    let image = paint(&parse_scene(&striped_floor(), &mut Stock)?)?;
    let at = |x| seen(&image, eye, Vec3::ZERO, Vec3::new(x, 0.0, 0.0))[0];
    assert!(at(-0.84) > 60, "the white stripe is lit: {}", at(-0.84));
    assert_eq!(at(0.84), 0, "the black stripe stays dark");
    assert!(at(2.5) > 20 && at(-2.5) < 3, "the image is not mirrored: {} {}", at(2.5), at(-2.5));
    Ok(())
}

#[test]
fn caustics_move_with_their_map_time() -> Result<()> {
    let still = paint(&parse_scene(&caustics(0.0), &mut Stock)?)?;
    let again = paint(&parse_scene(&caustics(0.0), &mut Stock)?)?;
    let later = paint(&parse_scene(&caustics(1.0), &mut Stock)?)?;
    assert_eq!(still.rgba, again.rgba);
    let changed = still.rgba.iter().zip(&later.rgba).filter(|(a, b)| a.abs_diff(**b) > 8).count();
    assert!(changed > 2000, "only {changed} bytes changed");
    let eye = Vec3::new(0.0, 7.0, 0.01);
    let row: Vec<u8> =
        (-40..40).map(|step| seen(&still, eye, Vec3::ZERO, Vec3::new(step as f32 * 0.04, 0.0, 0.0))[0]).collect();
    let (low, high) = (row.iter().min().copied().unwrap_or(0), row.iter().max().copied().unwrap_or(0));
    assert!(high > low + 40, "caustics have bright lines and dark water: {low}..{high}");
    Ok(())
}

#[test]
fn a_bad_light_map_is_refused_by_name() {
    let spot = r#"{"type":"spot","map":"stripes"}"#;
    let cases = [
        (r#"{"type":"point","map":"stripes"}"#.to_owned(), "Light: map works on spot lights only"),
        (r#"{"type":"spot","mapTime":1}"#.to_owned(), "Light: mapTime needs map=\"caustics\""),
        (r#"{"type":"spot","map":"stripes","mapTime":1}"#.to_owned(), "Light: mapTime needs map=\"caustics\""),
        ([spot; 5].join(","), "Light: at most 4 lights can have a map"),
    ];
    for (lights, expected) in cases {
        let json = format!(
            r#"{{"camera":{{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"lights":[{lights}]}}"#
        );
        let message = parse_scene(&json, &mut Stock).err().map(|error| error.message().to_owned());
        assert_eq!(message.as_deref(), Some(expected));
    }
}
