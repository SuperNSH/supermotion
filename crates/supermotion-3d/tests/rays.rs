use std::sync::Arc;

use supermotion_3d::{Assets, Image, ModelPart, Result, Scene, Texture, parse_scene, render};

struct NoAssets;

impl Assets for NoAssets {
    fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
        Err(supermotion_3d::Error::new(format!("no model {src}")))
    }

    fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
        Err(supermotion_3d::Error::new(format!("no texture {src}")))
    }
}

fn scene(fields: &str) -> Result<Scene> {
    let json = format!(
        r#"{{"camera":{{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"environment":"none","toneMapping":"linear","antialias":1,{fields}"objects":[{{"kind":"mesh","component":"Mesh","geometry":"box","args":[0.6,1.4,0.1],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0.6,0,0,1],"material":{{"color":[0,0,0,1],"unlit":true}}}}]}}"#
    );
    parse_scene(&json, &mut NoAssets)
}

fn picture(fields: &str, threads: usize) -> Result<Image> {
    render(&scene(fields)?, 160, 120, threads)
}

fn red(image: &Image, x: usize, y: usize) -> u8 {
    image.rgba[(y * image.width as usize + x) * 4]
}

const SKY: &str = r#""background":[0.2,0.2,0.2,1],"#;

fn rays(position: &str) -> String {
    format!(r#"{SKY}"godRays":{{"position":{position},"intensity":8}},"#)
}

#[test]
fn an_object_in_front_of_the_light_casts_a_dark_beam() -> Result<()> {
    let plain = picture(SKY, 1)?;
    let lit = picture(&rays("[0,0,-20]"), 1)?;
    let (behind, open) = (red(&lit, 130, 60), red(&lit, 29, 60));
    assert!(open > red(&plain, 29, 60) + 20, "the sky left of the light brightens: {open}");
    assert!(open > behind + 10, "the box shades the sky past it: {behind} against {open}");
    assert_eq!(lit.rgba, picture(&rays("[0,0,-20]"), 4)?.rgba);
    Ok(())
}

#[test]
fn a_light_behind_the_camera_or_far_off_screen_adds_nothing() -> Result<()> {
    let plain = picture(SKY, 1)?;
    assert_eq!(picture(&rays("[0,0,20]"), 1)?.rgba, plain.rgba);
    assert_eq!(picture(&rays("[200,0,-20]"), 1)?.rgba, plain.rgba);
    Ok(())
}

#[test]
fn rays_without_a_backdrop_or_with_a_bad_value_are_refused() {
    let refused = |fields: &str| picture(fields, 1).err().map(|error| error.message().to_owned()).unwrap_or_default();
    let bare = refused(r#""godRays":{"position":[0,0,-20]},"#);
    assert!(bare.contains("godRays needs a background colour or background=\"environment\""), "{bare}");
    let coarse = refused(r#""background":[0,0,0,1],"godRays":{"position":[0,0,-20],"samples":0},"#);
    assert!(coarse.contains("godRays samples"), "{coarse}");
    let placeless = refused(r#""background":[0,0,0,1],"godRays":{},"#);
    assert!(placeless.contains("godRays position"), "{placeless}");
}
