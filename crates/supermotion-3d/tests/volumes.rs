use std::sync::Arc;

use supermotion_3d::{Assets, Error, Image, ModelPart, Result, Scene, Texture, parse_scene, render};

struct NoAssets;

impl Assets for NoAssets {
    fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
        Err(Error::new(format!("no model {src}")))
    }

    fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
        Err(Error::new(format!("no texture {src}")))
    }
}

const SIZE: (u32, u32) = (96, 96);
const PLACE: &str = "[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]";

fn scene(fields: &str, objects: &[String]) -> Result<Scene> {
    let json = format!(
        r#"{{"camera":{{"position":[0,0,6],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"environment":"none","antialias":1,{fields}"objects":[{}]}}"#,
        objects.join(",")
    );
    parse_scene(&json, &mut NoAssets)
}

fn volume(fields: &str) -> String {
    format!(r#"{{"kind":"volume","component":"Volume3D","matrix":{PLACE},{fields}}}"#)
}

fn wall(x: f32, z: f32) -> String {
    format!(
        r#"{{"kind":"mesh","component":"Mesh","geometry":"box","args":[3,6,0.1],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,{x},0,{z},1],"material":{{"color":[0,1,0,1],"unlit":true}}}}"#
    )
}

fn sun(x: f32) -> String {
    format!(r#""lights":[{{"type":"directional","position":[{x},0,0],"target":[0,0,0],"intensity":3}}],"#)
}

fn picture(fields: &str, objects: &[String]) -> Result<Image> {
    let scene = scene(fields, objects)?;
    let one = render(&scene, SIZE.0, SIZE.1, 1)?;
    assert!(render(&scene, SIZE.0, SIZE.1, 4)?.rgba == one.rgba, "four workers paint the bytes one does");
    Ok(one)
}

fn pixel(image: &Image, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * image.width + x) * 4) as usize;
    [image.rgba[at], image.rgba[at + 1], image.rgba[at + 2], image.rgba[at + 3]]
}

fn lightness(image: &Image, columns: std::ops::Range<u32>) -> u64 {
    columns
        .flat_map(|x| (0..image.height).map(move |y| (x, y)))
        .map(|(x, y)| {
            let [r, g, b, a] = pixel(image, x, y);
            (u64::from(r) + u64::from(g) + u64::from(b)) * u64::from(a) / 255
        })
        .sum()
}

#[test]
fn a_wall_in_front_hides_the_cloud_and_a_wall_behind_does_not() -> Result<()> {
    let cloud = volume(r#""type":"cloud","size":[3,3,3],"density":2"#);
    let lit = sun(2.0);
    let front = picture(&lit, &[wall(-1.5, 2.0), cloud.clone()])?;
    let bare = picture(&lit, &[wall(-1.5, 2.0)])?;
    assert_eq!(pixel(&front, 30, 48), pixel(&bare, 30, 48), "the wall covers the cloud");
    assert!(pixel(&front, 60, 48)[3] > 100, "the cloud shows beside the wall: {:?}", pixel(&front, 60, 48));
    let behind = picture(&lit, &[wall(-1.5, -2.0), cloud])?;
    assert_ne!(pixel(&behind, 38, 48), pixel(&bare, 38, 48), "the cloud is in front of the far wall");
    Ok(())
}

#[test]
fn the_first_directional_light_picks_the_bright_side() -> Result<()> {
    let cloud = [volume(r#""type":"cloud","size":[3,3,3],"density":2"#)];
    let right = picture(&sun(5.0), &cloud)?;
    let left = picture(&sun(-5.0), &cloud)?;
    assert!(lightness(&right, 48..96) > lightness(&left, 48..96) * 11 / 10);
    assert!(lightness(&left, 0..48) > lightness(&right, 0..48) * 11 / 10);
    Ok(())
}

#[test]
fn seed_time_and_kind_change_the_picture() -> Result<()> {
    let lit = sun(2.0);
    let of = |fields: &str| picture(&lit, &[volume(fields)]);
    let base = of(r#""type":"smoke","size":[3,3,3]"#)?;
    for other in [r#""seed":1"#, r#""time":0.5"#, r#""density":3"#] {
        assert!(of(&format!(r#""type":"smoke","size":[3,3,3],{other}"#))?.rgba != base.rgba, "{other}");
    }
    assert!(of(r#""type":"cloud","size":[3,3,3]"#)?.rgba != base.rgba);
    let none = of(r#""type":"smoke","size":[3,3,3],"density":0"#)?;
    assert!(none.rgba.iter().all(|&byte| byte == 0), "no density draws nothing");
    Ok(())
}

#[test]
fn fire_glows_orange_without_any_light() -> Result<()> {
    let image = picture("", &[volume(r#""type":"fire","size":[2,3,2]"#)])?;
    let hot: Vec<[u8; 4]> =
        (0..96).map(|y| pixel(&image, 48, y)).filter(|&[r, _, b, a]| a > 100 && r > 150 && b < r / 2).collect();
    assert!(hot.len() > 10, "{}", hot.len());
    Ok(())
}

#[test]
fn a_volume_is_not_part_of_a_side_output() -> Result<()> {
    let fields = r#""output":"objectId","#;
    let near = wall(0.0, -2.0).replacen('{', r#"{"objectId":7,"#, 1);
    let with = picture(fields, &[near.clone(), volume(r#""type":"cloud","size":[3,3,3]"#)])?;
    assert!(with.rgba == picture(fields, &[near])?.rgba);
    Ok(())
}

#[test]
fn bad_values_and_path_mode_are_refused() {
    let refused = |fields: &str, object: &str| {
        scene(fields, &[volume(object)])
            .and_then(|scene| render(&scene, 16, 16, 1))
            .err()
            .map(|error| error.message().to_owned())
            .unwrap_or_default()
    };
    for (object, wanted) in [
        (r#""type":"steam""#, "type must be cloud, smoke or fire"),
        (r#""type":"cloud","steps":0"#, "steps must be a whole number from 1 to 256"),
        (r#""type":"cloud","density":-1"#, "density"),
        (r#""type":"cloud","size":[1,0,1]"#, "size"),
        (r#""type":"cloud","seed":1.5"#, "seed"),
    ] {
        let message = refused("", object);
        assert!(message.contains("Volume3D") && message.contains(wanted), "{object}: {message}");
    }
    let message = refused(r#""quality":{"mode":"path","samples":1},"#, r#""type":"cloud""#);
    assert!(message.contains("path mode does not draw Volume3D"), "{message}");
}
