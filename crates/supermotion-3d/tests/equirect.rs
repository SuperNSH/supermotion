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

const PLACE: &str = "1,0,0,0,0,1,0,0,0,0,1,0";

fn scene(camera: &str, fields: &str, objects: &[String]) -> Result<Scene> {
    let json = format!(
        r#"{{"camera":{{"position":[0,0,0],"target":[0,0,-1],"up":[0,1,0],"fov":45,"near":0.1,"far":100,"projection":"equirect"{camera}}},"antialias":1,{fields}"objects":[{}]}}"#,
        objects.join(",")
    );
    parse_scene(&json, &mut NoAssets)
}

fn marker(position: [f32; 3], color: [u8; 3], id: u8) -> String {
    let [x, y, z] = position;
    let [r, g, b] = color.map(|channel| f32::from(channel) / 255.0);
    format!(
        r#"{{"kind":"mesh","component":"Mesh","geometry":"sphere","args":[1.2],"objectId":{id},"matrix":[{PLACE},{x},{y},{z},1],"material":{{"color":[{r},{g},{b},1],"unlit":true}}}}"#
    )
}

fn markers() -> Vec<String> {
    vec![
        marker([0.0, 0.0, -4.0], [255, 0, 0], 1),
        marker([4.0, 0.0, 0.0], [0, 255, 0], 2),
        marker([0.0, 0.0, 4.0], [0, 0, 255], 3),
        marker([0.0, 4.0, 0.0], [255, 255, 255], 4),
        marker([-4.0, 0.0, 0.0], [255, 255, 0], 5),
        marker([0.0, -4.0, 0.0], [255, 0, 255], 6),
    ]
}

fn pixel(image: &Image, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * image.width + x) * 4) as usize;
    [image.rgba[at], image.rgba[at + 1], image.rgba[at + 2], image.rgba[at + 3]]
}

const FLAT: &str = r#""environment":"none","toneMapping":"linear","#;

#[test]
fn every_direction_lands_at_its_longitude_and_latitude() -> Result<()> {
    let scene = scene("", FLAT, &markers())?;
    let image = render(&scene, 256, 128, 1)?;
    assert!(render(&scene, 256, 128, 4)?.rgba == image.rgba, "four workers paint the bytes one does");
    for (x, y, wanted) in [
        (128, 64, [255, 0, 0]),
        (192, 64, [0, 255, 0]),
        (0, 64, [0, 0, 255]),
        (255, 64, [0, 0, 255]),
        (64, 64, [255, 255, 0]),
        (128, 2, [255, 255, 255]),
        (30, 125, [255, 0, 255]),
    ] {
        assert_eq!(pixel(&image, x, y), [wanted[0], wanted[1], wanted[2], 255], "at {x},{y}");
    }
    assert_eq!(pixel(&image, 160, 64)[3], 0, "between the markers is empty");
    Ok(())
}

#[test]
fn a_sky_runs_on_across_face_edges_and_the_left_and_right_edges() -> Result<()> {
    let sky = r#""environment":{"sky":{"sunElevation":20,"sunAzimuth":60}},"background":"environment","#;
    let image = render(&scene("", sky, &[])?, 512, 256, 0)?;
    for y in [40, 128, 200] {
        for x in 0..512 {
            let (a, b) = (pixel(&image, x, y), pixel(&image, (x + 1) % 512, y));
            let step = a.iter().zip(b).map(|(&a, b)| a.abs_diff(b)).max().unwrap_or(0);
            assert!(step <= 8, "a jump of {step} between columns {x} and the next on row {y}");
        }
    }
    Ok(())
}

#[test]
fn a_matte_and_object_ids_keep_exact_values() -> Result<()> {
    let ids = render(&scene("", r#""environment":"none","output":"objectId","#, &markers())?, 256, 128, 0)?;
    let mut seen: Vec<u8> = ids.rgba.iter().step_by(4).copied().collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen, [0, 1, 2, 3, 4, 5, 6]);
    Ok(())
}

#[test]
fn a_two_to_one_size_rounded_to_whole_pixels_still_renders() -> Result<()> {
    let scene = scene("", FLAT, &markers())?;
    for (width, height) in [(375, 188), (133, 67), (43, 21)] {
        let image = render(&scene, width, height, 0)?;
        assert_eq!(pixel(&image, width / 2, height / 2), [255, 0, 0, 255], "{width}x{height}");
    }
    Ok(())
}

struct Ball;

impl Assets for Ball {
    fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
        Err(Error::new(format!("no model {src}")))
    }

    fn texture(&mut self, _: &str) -> Result<Arc<Texture>> {
        Texture::from_srgb_rgba8(2, 1, &[255, 0, 0, 255, 0, 255, 0, 255]).map(Arc::new)
    }
}

#[test]
fn a_matcap_material_is_refused_because_each_face_looks_it_up_its_own_way() -> Result<()> {
    for kind in [
        r#""kind":"mesh","component":"Mesh""#,
        r#""kind":"mesh","component":"InstancedMesh","instances":{"matrices":[[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]]}"#,
    ] {
        let json = format!(
            r#"{{"camera":{{"position":[0,0,0],"target":[0,0,-1],"up":[0,1,0],"fov":45,"near":0.1,"far":100,"projection":"equirect"}},"objects":[{{{kind},"geometry":"box","args":[4,4,4],"matrix":[{PLACE},0,0,0,1],"material":{{"matcap":"ball","side":"double"}}}}]}}"#
        );
        let message = render(&parse_scene(&json, &mut Ball)?, 64, 32, 1).err().map(|error| error.message().to_owned());
        assert!(
            message.as_deref().is_some_and(|m| m.contains("equirect does not take material matcap")),
            "{message:?}"
        );
    }
    Ok(())
}

#[test]
fn what_would_seam_is_refused() {
    let refused = |camera: &str, fields: &str, size: (u32, u32)| {
        scene(camera, fields, &[])
            .and_then(|scene| render(&scene, size.0, size.1, 1))
            .err()
            .map(|error| error.message().to_owned())
            .unwrap_or_default()
    };
    for size in [(100, 100), (130, 64), (126, 64)] {
        let message = refused("", "", size);
        assert!(message.contains("width = 2 x height"), "{size:?}: {message}");
    }
    let message = refused(r#","orthoHeight":2"#, "", (64, 32));
    assert!(message.contains("orthoHeight"), "{message}");
    for (fields, name) in [
        (r#""bloom":{},"#, "bloom"),
        (r#""dof":{"aperture":0.1},"#, "dof"),
        (r#""ssao":true,"#, "ssao"),
        (r#""godRays":{"position":[0,1,-5]},"background":[0,0,0,1],"#, "godRays"),
        (r#""motionBlur":{"samples":4},"#, "motionBlur"),
        (r#""lens":{"type":"radial","k1":0.1},"#, "lens"),
        (r#""post":{"vignette":0.5},"#, "post vignette"),
        (r#""post":{"chromaticAberration":0.01},"#, "post chromaticAberration"),
        (r#""post":{"halation":0.5},"#, "post halation"),
        (r#""output":"normal","#, "output normal"),
        (r#""output":{"kind":"depth","near":1,"far":2},"#, "output depth"),
    ] {
        let message = refused("", fields, (64, 32));
        assert!(message.contains(&format!("equirect does not take {name}")), "{name}: {message}");
    }
}
