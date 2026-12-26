use std::sync::Arc;

use supermotion_3d::{Assets, Material, ModelPart, Object, Result, Scene, Texture, parse_scene, render};

struct Heights;

impl Assets for Heights {
    fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
        Err(supermotion_3d::Error::new(format!("no model {src}")))
    }

    fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
        let columns: [u8; 4] = match src {
            "across.png" => [0, 40, 80, 120],
            "flat.png" => [90; 4],
            other => return Err(supermotion_3d::Error::new(format!("no texture {other}"))),
        };
        let rows: Vec<u8> = (0..4).flat_map(|_| columns).flat_map(|grey| [grey, grey, grey, 255]).collect();
        Ok(Arc::new(Texture::from_linear_rgba8(4, 4, &rows)?))
    }
}

fn scene(material: &str) -> Result<Scene> {
    let json = format!(
        r#"{{"camera":{{"position":[0,0,3],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"environment":"none","toneMapping":"linear","antialias":1,"lights":[{{"type":"directional","color":[1,1,1],"intensity":2,"position":[3,0,1],"target":[0,0,0]}}],"objects":[{{"kind":"mesh","component":"Mesh","geometry":"plane","args":[2,2],"material":{material}}}]}}"#
    );
    parse_scene(&json, &mut Heights)
}

fn material(fields: &str) -> Result<Material> {
    match scene(fields)?.objects.pop() {
        Some(Object::Mesh { material, .. }) => Ok(material),
        _ => Err(supermotion_3d::Error::new("not a mesh")),
    }
}

fn encoded(slope: [f32; 2]) -> [u8; 3] {
    let length = (slope[0] * slope[0] + slope[1] * slope[1] + 1.0).sqrt();
    [slope[0], slope[1], 1.0].map(|axis| ((axis / length * 0.5 + 0.5) * 255.0).round() as u8)
}

fn stored(material: &Material, column: usize) -> [u8; 3] {
    let texel = material.normal_map.as_ref().expect("a normal map").texels()[4 + column];
    [texel.x, texel.y, texel.z].map(|value| (value * 255.0).round() as u8)
}

#[test]
fn a_bump_map_becomes_a_normal_map_that_leans_against_the_rise() -> Result<()> {
    let bumped = material(r#"{"bumpMap":{"src":"across.png","wrap":"clamp"},"bumpScale":4}"#)?;
    assert_eq!(stored(&bumped, 1), encoded([-4.0 * 40.0 / 255.0, 0.0]));
    assert_eq!(stored(&bumped, 0), encoded([-4.0 * 20.0 / 255.0, 0.0]), "a clamped edge repeats its last texel");
    let wrapped = material(r#"{"bumpMap":"across.png"}"#)?;
    assert_eq!(stored(&wrapped, 0), encoded([40.0 / 255.0, 0.0]), "a repeating map wraps round");
    Ok(())
}

#[test]
fn bump_shades_a_flat_plane_the_same_at_any_worker_count() -> Result<()> {
    let plain = render(&scene(r#"{"roughness":1}"#)?, 64, 64, 1)?;
    let level = render(&scene(r#"{"roughness":1,"bumpMap":"flat.png","bumpScale":8}"#)?, 64, 64, 1)?;
    let bumped_scene = scene(r#"{"roughness":1,"bumpMap":{"src":"across.png","wrap":"clamp"},"bumpScale":8}"#)?;
    let bumped = render(&bumped_scene, 64, 64, 1)?;
    assert_eq!(bumped.rgba, render(&bumped_scene, 64, 64, 4)?.rgba);
    let centre = (32 * 64 + 32) * 4;
    assert!(level.rgba[centre].abs_diff(plain.rgba[centre]) <= 2, "level heights stay level");
    assert!(plain.rgba[centre] > bumped.rgba[centre] + 20, "the rise turns away from the light");
    Ok(())
}

#[test]
fn bump_and_normal_maps_together_are_refused() {
    let message =
        scene(r#"{"bumpMap":"across.png","normalMap":"flat.png"}"#).err().map(|error| error.message().to_owned());
    let message = message.unwrap_or_default();
    assert!(message.contains("give normalMap or bumpMap, not both"), "{message}");
}
