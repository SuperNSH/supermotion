use std::sync::Arc;

use supermotion_3d::{Assets, Error, ModelPart, Result, Scene, Texture, parse_scene};

use crate::support::{assert_alike, both, cpu_one_and_four, gpu, pixel};

struct NoAssets;

impl Assets for NoAssets {
    fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
        Err(Error::new(format!("no model {src}")))
    }

    fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
        Err(Error::new(format!("no texture {src}")))
    }
}

fn smoky(antialias: u32) -> Result<Scene> {
    let json = format!(
        r#"{{"camera":{{"position":[0,1,8],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"environment":"studio","antialias":{antialias},"background":[0.02,0.03,0.05,1],
        "lights":[{{"type":"directional","position":[3,4,2],"target":[0,0,0],"intensity":3}}],
        "objects":[{{"kind":"mesh","component":"Mesh","geometry":"box","args":[1,4,0.2],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,-2.4,0,0.5,1]}},
        {{"kind":"volume","component":"Volume3D","type":"cloud","size":[3,2,2],"density":1.5,"seed":3,"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,-2,0.5,0,1]}},
        {{"kind":"volume","component":"Volume3D","type":"smoke","size":[2,3,2],"time":1.25,"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0.5,0,0,1]}},
        {{"kind":"volume","component":"Volume3D","type":"fire","size":[1.6,2.4,1.6],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,2.4,0,0,1]}}]}}"#
    );
    parse_scene(&json, &mut NoAssets)
}

#[test]
fn both_renderers_march_the_same_volumes() -> Result<()> {
    for antialias in [1, 2] {
        let images = both(&smoky(antialias)?, (200, 120))?;
        assert_alike(&images, &format!("volumes at antialias {antialias}"), 35.0);
    }
    Ok(())
}

fn burning(fire: &str, smoke: &str) -> Result<Scene> {
    let json = format!(
        r#"{{"camera":{{"position":[0,1,8],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"environment":"none","antialias":1,"background":[0.02,0.03,0.05,1],
        "lights":[{{"type":"directional","position":[3,4,2],"target":[0,0,0],"intensity":1}}],
        "objects":[{{"kind":"mesh","component":"Mesh","geometry":"box","args":[14,10,0.2],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,-2,1]}},
        {{"kind":"volume","component":"Volume3D","type":"fire","size":[2,3,2],"time":0.4,"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,1.5,0,0,1]{fire}}},
        {{"kind":"volume","component":"Volume3D","type":"smoke","size":[2,3,2],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,-1.5,0,0,1]{smoke}}}]}}"#
    );
    parse_scene(&json, &mut NoAssets)
}

#[test]
fn both_renderers_color_and_light_the_same_fire() -> Result<()> {
    let plain = cpu_one_and_four(&burning("", "")?, (200, 120))?;
    for (fire, smoke) in [
        (r#","light":true"#, ""),
        (r#","colors":[[0.1,0,0.4],[0.2,0.4,1],[0.9,1,1]],"glow":6"#, ""),
        ("", r#","color":[0.8,0.3,0.2]"#),
        (r#","light":{"intensity":2},"colors":[[0.2,0.9,0.3]]"#, r#","color":[0.3,0.3,0.9]"#),
    ] {
        let images = both(&burning(fire, smoke)?, (200, 120))?;
        assert!(images[0].1 != plain, "{fire}{smoke} changes the picture");
        assert_alike(&images, &format!("volumes with{fire}{smoke}"), 48.0);
    }
    Ok(())
}

#[test]
fn both_renderers_join_the_same_six_faces() -> Result<()> {
    let json = r#"{"camera":{"position":[0,0,0],"target":[0,0,-1],"up":[0,1,0],"fov":45,"near":0.1,"far":100,"projection":"equirect"},
        "environment":{"sky":{"sunElevation":20,"sunAzimuth":60}},"background":"environment","antialias":2,
        "objects":[{"kind":"mesh","component":"Mesh","geometry":"box","args":[1,1,1],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,2,-0.5,-3,1],"material":{"color":[0.9,0.2,0.1,1]}},
        {"kind":"mesh","component":"Mesh","geometry":"torus","args":[1,0.3],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0.5,4,1]}]}"#;
    let images = both(&parse_scene(json, &mut NoAssets)?, (256, 128))?;
    assert_alike(&images, "equirect", 35.0);
    Ok(())
}

fn beside_glass(extra: &str, objects: &str, antialias: u32, glass: bool) -> Result<Scene> {
    let glass = if glass {
        r#",{"kind":"mesh","component":"Mesh","geometry":"box","args":[0.3,0.3,0.1],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,-3.4,2.2,0,1],"material":{"color":[1,1,1,1],"transmission":1,"roughness":0.05}}"#
    } else {
        ""
    };
    let json = format!(
        r#"{{"camera":{{"position":[0,0.5,8],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"environment":"studio","antialias":{antialias},"background":[0.25,0.28,0.34,1],{extra}
        "lights":[{{"type":"directional","position":[4,5,2],"target":[0,0,0],"intensity":2.5}}],
        "objects":[{objects}{glass}]}}"#
    );
    parse_scene(&json, &mut NoAssets)
}

fn assert_same_away_from_glass(extra: &str, objects: &str, what: &str) -> Result<()> {
    let Some(gpu) = gpu() else { return Ok(()) };
    for antialias in [1, 2] {
        let plain = gpu.paint(&beside_glass(extra, objects, antialias, false)?, (200, 120))?;
        let glazed = gpu.paint(&beside_glass(extra, objects, antialias, true)?, (200, 120))?;
        let changed = (30..120)
            .flat_map(|y| (60..200).map(move |x| (x, y)))
            .filter(|&(x, y)| pixel(&plain, x, y).iter().zip(pixel(&glazed, x, y)).any(|(&a, b)| a.abs_diff(b) > 2))
            .count();
        assert_eq!(changed, 0, "{what} at antialias {antialias}: glass elsewhere changed {changed} pixels");
    }
    Ok(())
}

const FIRE: &str = r#"{"kind":"volume","component":"Volume3D","type":"fire","size":[3,3,3],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]}"#;

const CORNER: &str = r#"{"kind":"mesh","component":"Mesh","geometry":"box","args":[2,2,2],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]},
    {"kind":"mesh","component":"Mesh","geometry":"box","args":[8,0.2,8],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,-1.1,0,1]}"#;

#[test]
fn glass_in_the_scene_leaves_volumes_drawn() -> Result<()> {
    assert_same_away_from_glass("", FIRE, "volume")?;
    let images = both(&beside_glass("", FIRE, 2, true)?, (200, 120))?;
    assert_alike(&images, "volume beside glass", 35.0);
    Ok(())
}

#[test]
fn glass_in_the_scene_leaves_ambient_occlusion_alone() -> Result<()> {
    assert_same_away_from_glass(r#""ssao":{"radius":0.8,"intensity":2},"#, CORNER, "ssao")
}

#[test]
fn glass_in_the_scene_leaves_depth_of_field_alone() -> Result<()> {
    assert_same_away_from_glass(r#""dof":{"focusDistance":8,"aperture":0.2},"#, CORNER, "dof")
}
