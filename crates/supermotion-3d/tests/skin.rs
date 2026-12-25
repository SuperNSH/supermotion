use std::sync::Arc;

use supermotion_3d::{Assets, Image, ModelPart, PathTrace, Result, Scene, Texture, parse_scene, render};

struct Maps;

impl Assets for Maps {
    fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
        Err(supermotion_3d::Error::new(format!("no model {src}")))
    }

    fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
        let pixels: [u8; 8] = match src {
            "halves.png" => [0, 0, 0, 255, 255, 255, 255, 255],
            "red.png" => [255, 0, 0, 255, 255, 0, 0, 255],
            other => return Err(supermotion_3d::Error::new(format!("no texture {other}"))),
        };
        Ok(Arc::new(Texture::from_linear_rgba8(2, 1, &pixels)?))
    }
}

fn scene(object: &str, light_z: f32) -> Result<Scene> {
    let json = format!(
        r#"{{"camera":{{"position":[0,0,3],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"environment":"none","toneMapping":"linear","antialias":1,"lights":[{{"type":"directional","color":[1,1,1],"intensity":2,"position":[0,0,{light_z}],"target":[0,0,0]}}],"objects":[{object}]}}"#
    );
    parse_scene(&json, &mut Maps)
}

fn sheet(material: &str) -> Result<Scene> {
    scene(
        &format!(r#"{{"kind":"mesh","component":"Mesh","geometry":"plane","args":[2,2],"material":{material}}}"#),
        -3.0,
    )
}

fn drawn(scene: &Scene) -> Result<Image> {
    let image = render(scene, 96, 96, 1)?;
    assert_eq!(image.rgba, render(scene, 96, 96, 4)?.rgba);
    Ok(image)
}

fn at(image: &Image, x: usize, y: usize) -> [u8; 3] {
    let offset = (y * 96 + x) * 4;
    [image.rgba[offset], image.rgba[offset + 1], image.rgba[offset + 2]]
}

fn refusal(object: &str) -> String {
    let drawn = scene(object, 3.0).and_then(|scene| render(&scene, 16, 16, 1));
    drawn.err().map(|error| error.message().to_owned()).unwrap_or_default()
}

#[test]
fn a_thin_sheet_glows_when_lit_from_behind() -> Result<()> {
    let opaque = drawn(&sheet(r#"{"color":[1,1,1,1]}"#)?)?;
    let thin = drawn(&sheet(r#"{"color":[1,1,1,1],"subsurface":1}"#)?)?;
    let thick = drawn(&sheet(r#"{"color":[1,1,1,1],"subsurface":1,"thickness":0.5}"#)?)?;
    assert!(at(&opaque, 48, 48)[0] < 3, "{:?}", at(&opaque, 48, 48));
    assert!(at(&thin, 48, 48)[0] > 120, "{:?}", at(&thin, 48, 48));
    assert!(at(&thick, 48, 48)[0] + 40 < at(&thin, 48, 48)[0], "{:?}", at(&thick, 48, 48));
    Ok(())
}

#[test]
fn a_thickness_map_and_a_colour_shape_what_shows_through() -> Result<()> {
    let ear = drawn(&sheet(r#"{"subsurface":1,"thickness":1,"thicknessMap":"halves.png"}"#)?)?;
    assert!(at(&ear, 34, 48)[0] > at(&ear, 62, 48)[0] + 40, "{:?} {:?}", at(&ear, 34, 48), at(&ear, 62, 48));
    let skin = drawn(&sheet(r#"{"subsurface":1,"subsurfaceColor":[1,0.1,0.05]}"#)?)?;
    let [r, g, b] = at(&skin, 48, 48);
    assert!(r > 100 && g < r / 2 && b < g, "{r} {g} {b}");
    Ok(())
}

#[test]
fn light_wraps_past_the_edge_of_a_waxy_ball() -> Result<()> {
    let ball = |material: &str| {
        let object = format!(
            r#"{{"kind":"mesh","component":"Mesh","geometry":"sphere","args":[1,64,32],"material":{material}}}"#
        );
        let json = scene(&object, 3.0).map(|mut scene| {
            scene.lights[0].position = glam::Vec3::new(3.0, 0.0, 0.0);
            scene
        })?;
        drawn(&json)
    };
    let plain = ball(r#"{"roughness":1}"#)?;
    let waxy = ball(r#"{"roughness":1,"subsurface":1,"thickness":5}"#)?;
    assert!(at(&plain, 45, 48)[0] < 3, "{:?}", at(&plain, 45, 48));
    assert!(at(&waxy, 45, 48)[0] > 20, "{:?}", at(&waxy, 45, 48));
    Ok(())
}

#[test]
fn subsurface_out_of_range_or_on_a_matcap_is_refused() {
    let object = |material: &str| {
        format!(r#"{{"kind":"mesh","component":"Mesh","geometry":"plane","args":[2,2],"material":{material}}}"#)
    };
    assert!(refusal(&object(r#"{"subsurface":2}"#)).contains("subsurface must be from 0 to 1"));
    assert!(refusal(&object(r#"{"subsurface":1,"thickness":-1}"#)).contains("thickness"));
    let message = refusal(&object(r#"{"subsurface":1,"matcap":"red.png"}"#));
    assert!(message.contains("matcap cannot be combined with subsurface"), "{message}");
}

fn ball(fur: &str, material: &str) -> String {
    format!(r#"{{"kind":"mesh","component":"Mesh","geometry":"sphere","args":[0.6,48,24],"material":{material}{fur}}}"#)
}

fn covered(image: &Image) -> usize {
    image.rgba.as_chunks::<4>().0.iter().filter(|pixel| pixel[..3].iter().any(|channel| *channel > 4)).count()
}

fn furry(fur: &str, material: &str) -> Result<Image> {
    drawn(&scene(&ball(fur, material), 3.0)?)
}

#[test]
fn fur_shells_grow_the_silhouette_with_gaps_between_hairs() -> Result<()> {
    let white = r#"{"color":[1,1,1,1],"roughness":1}"#;
    let bare = covered(&furry("", white)?);
    let one = covered(&furry(r#","fur":{"length":0.3,"shells":1}"#, white)?);
    let many = covered(&furry(r#","fur":{"length":0.3,"shells":24}"#, white)?);
    let solid = (bare as f32 * (0.9f32 / 0.6).powi(2)) as usize;
    assert!(many > bare + bare / 10, "{bare} {many}");
    assert!(many < solid - solid / 20, "gaps: {many} {solid}");
    assert_ne!(one, many);
    Ok(())
}

#[test]
fn fur_follows_its_seed_and_keeps_the_map_colours() -> Result<()> {
    let white = r#"{"roughness":1}"#;
    let first = furry(r#","fur":{"length":0.2,"seed":1}"#, white)?;
    assert_eq!(first.rgba, furry(r#","fur":{"length":0.2,"seed":1}"#, white)?.rgba);
    assert_ne!(first.rgba, furry(r#","fur":{"length":0.2,"seed":2}"#, white)?.rgba);
    let red = furry(r#","fur":{"length":0.2}"#, r#"{"roughness":1,"map":"red.png"}"#)?;
    let [r, g, b] = at(&red, 48, 48);
    assert!(r > 40 && g < 30 && b < 30, "{r} {g} {b}");
    Ok(())
}

#[test]
fn fur_needs_uvs_an_opaque_material_and_sane_numbers() {
    let white = r#"{"roughness":1}"#;
    let custom = r#"{"kind":"custom","component":"CustomMesh","positions":[0,0,0,1,0,0,0,1,0],"indices":[0,1,2],"fur":{"length":0.1}}"#;
    assert!(refusal(custom).contains("fur works on a Mesh only"), "{}", refusal(custom));
    let glass = refusal(&ball(r#","fur":{"length":0.1}"#, r#"{"opacity":0.5}"#));
    assert!(glass.contains("fur needs an opaque material"), "{glass}");
    let cut_out = refusal(&ball(r#","fur":{"length":0.1}"#, r#"{"map":"red.png","alphaMode":"mask"}"#));
    assert!(cut_out.contains("fur needs an opaque material"), "{cut_out}");
    for (fur, expected) in [
        (r#"{"length":0}"#, "fur length"),
        (r#"{"length":0.1,"shells":65}"#, "fur shells"),
        (r#"{"length":0.1,"density":0}"#, "fur density"),
        (r#"{"length":0.1,"thick":1}"#, "thick"),
    ] {
        let message = refusal(&ball(&format!(r#","fur":{fur}"#), white));
        assert!(message.contains(expected), "{fur}: {message}");
    }
}

#[test]
fn path_mode_refuses_fur() -> Result<()> {
    let mut furry = scene(&ball(r#","fur":{"length":0.1}"#, r#"{"roughness":1}"#), 3.0)?;
    let mut settings = PathTrace::default();
    settings.samples = 1;
    furry.path = Some(settings);
    let message = render(&furry, 16, 16, 1).err().map(|error| error.message().to_owned()).unwrap_or_default();
    assert!(message.contains("path mode does not draw fur"), "{message}");
    Ok(())
}
