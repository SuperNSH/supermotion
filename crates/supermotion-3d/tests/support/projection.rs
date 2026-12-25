use std::sync::Arc;

use supermotion_3d::{Assets, Error, ModelPart, Result, Texture};

pub struct Stock;

impl Assets for Stock {
    fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
        Err(Error::new(format!("no model {src}")))
    }

    fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
        let (width, height, pixels): (u32, u32, &[[u8; 3]]) = match src {
            "quad" => (2, 2, &[[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]]),
            "stripes" => (4, 1, &[[255, 255, 255], [0, 0, 0], [255, 255, 255], [0, 0, 0]]),
            other => return Err(Error::new(format!("no texture {other}"))),
        };
        let rgba: Vec<u8> = pixels.iter().flat_map(|[r, g, b]| [*r, *g, *b, 255]).collect();
        Texture::from_srgb_rgba8(width, height, &rgba).map(Arc::new)
    }
}

pub fn triplanar_box(x: f32) -> String {
    format!(
        r##"{{"camera":{{"position":[{},4,4],"target":[{x},0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"environment":"none",
        "toneMapping":"linear","antialias":1,"objects":[{{"kind":"mesh","geometry":"box","args":[2,2,2],
        "matrix":[1,0,0,0,0,1,0,0,0,0,1,0,{x},0,0,1],"material":{{"unlit":true,"map":{{"src":"quad","filter":"nearest"}},
        "projection":"triplanar","projectionScale":2}}}}]}}"##,
        x + 4.0
    )
}

fn floor(light: &str) -> String {
    format!(
        r##"{{"camera":{{"position":[0,7,0.01],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"environment":"none",
        "toneMapping":"linear","antialias":1,
        "lights":[{{"type":"spot","position":[0,4,0],"target":[0,0,0],"cone":40,"penumbra":0,"intensity":3,{light}}}],
        "objects":[{{"kind":"mesh","geometry":"box","args":[8,0.1,8],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,-0.05,0,1]}}]}}"##
    )
}

pub fn striped_floor() -> String {
    floor(r#""map":{"src":"stripes","filter":"nearest"}"#)
}

pub fn caustics(time: f32) -> String {
    floor(&format!(r#""map":"caustics","mapTime":{time}"#))
}
