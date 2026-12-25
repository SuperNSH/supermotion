use std::sync::Arc;

use supermotion_3d::{Assets, Error, ModelPart, Result, Scene, Texture, parse_scene};

use crate::support::{assert_alike, both};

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
