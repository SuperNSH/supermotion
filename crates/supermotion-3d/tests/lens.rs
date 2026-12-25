use std::sync::Arc;

use supermotion_3d::{Assets, Image, ModelPart, Result, Scene, Texture, parse_scene, render, render_scenes};

struct NoAssets;

impl Assets for NoAssets {
    fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
        Err(supermotion_3d::Error::new(format!("no model {src}")))
    }

    fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
        Err(supermotion_3d::Error::new(format!("no texture {src}")))
    }
}

fn scene(extra: &str) -> Result<Scene> {
    let json = format!(
        r#"{{"camera":{{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"environment":"none","toneMapping":"linear"{extra},"objects":[{{"kind":"mesh","component":"Mesh","geometry":"sphere","args":[0.2],"position":[2.5,1.2,0],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,2.5,1.2,0,1],"objectId":7,"material":{{"color":[1,1,1,1],"unlit":true}}}}]}}"#
    );
    parse_scene(&json, &mut NoAssets)
}

fn picture(extra: &str, threads: usize) -> Result<Image> {
    render(&scene(extra)?, 192, 108, threads)
}

fn centre(image: &Image) -> (f32, f32) {
    let (mut x, mut y, mut total) = (0.0, 0.0, 0.0);
    for (index, pixel) in image.rgba.as_chunks::<4>().0.iter().enumerate() {
        let weight = f32::from(pixel[3]);
        x += (index as u32 % image.width) as f32 * weight;
        y += (index as u32 / image.width) as f32 * weight;
        total += weight;
    }
    assert!(total > 0.0, "nothing was drawn");
    (x / total - (image.width - 1) as f32 / 2.0, y / total - (image.height - 1) as f32 / 2.0)
}

#[test]
fn a_lens_that_bends_nothing_leaves_every_byte() -> Result<()> {
    let plain = picture("", 1)?;
    for lens in [r#","lens":{"type":"radial","k1":0}"#, r#","lens":{"type":"panini","amount":0}"#] {
        assert_eq!(picture(lens, 1)?.rgba, plain.rgba, "{lens}");
    }
    Ok(())
}

#[test]
fn a_barrel_pulls_the_edges_in_and_a_pincushion_pushes_them_out() -> Result<()> {
    let plain = centre(&picture("", 1)?);
    let barrel = centre(&picture(r#","lens":{"type":"radial","k1":0.3}"#, 1)?);
    let pincushion = centre(&picture(r#","lens":{"type":"radial","k1":-0.15}"#, 1)?);
    let far = |(x, y): (f32, f32)| x.hypot(y);
    assert!(far(barrel) < far(plain) - 3.0, "{barrel:?} against {plain:?}");
    assert!(far(pincushion) > far(plain) + 2.0, "{pincushion:?} against {plain:?}");
    Ok(())
}

#[test]
fn a_barrel_shows_what_was_outside_the_frame() -> Result<()> {
    let json = |lens: &str| {
        scene(lens).map(|mut scene| {
            scene.camera.fov_y_degrees = 24.0;
            scene
        })
    };
    let drawn = |scene: &Scene| -> Result<bool> { Ok(render(scene, 192, 108, 1)?.rgba.iter().any(|&byte| byte > 0)) };
    assert!(!drawn(&json("")?)?);
    assert!(drawn(&json(r#","lens":{"type":"radial","k1":0.8}"#)?)?);
    Ok(())
}

#[test]
fn panini_moves_the_sides_and_leaves_the_middle() -> Result<()> {
    let wide = |extra: &str| -> Result<(f32, f32)> {
        let mut scene = scene(extra)?;
        scene.camera.fov_y_degrees = 70.0;
        Ok(centre(&render(&scene, 192, 108, 1)?))
    };
    let (plain, panini) = (wide("")?, wide(r#","lens":{"type":"panini","amount":1}"#)?);
    assert!((plain.0 - panini.0).abs() > 0.7, "{plain:?} {panini:?}");
    Ok(())
}

#[test]
fn a_bent_picture_is_the_same_at_any_worker_count_and_through_motion_blur() -> Result<()> {
    let lens = r#","lens":{"type":"radial","k1":0.25,"k2":0.05},"post":{"vignette":0.6},"background":[0.5,0.5,0.5,1]"#;
    let one = picture(lens, 1)?;
    assert_eq!(one.rgba, picture(lens, 4)?.rgba);
    let still = scene(lens)?;
    assert_eq!(render_scenes(&[&still, &still], 192, 108, 3)?.rgba, one.rgba);
    Ok(())
}

#[test]
fn object_ids_are_never_blended_by_the_lens() -> Result<()> {
    let image = picture(r#","lens":{"type":"radial","k1":0.3},"output":"objectId""#, 1)?;
    let mut levels: Vec<u8> = image.rgba.as_chunks::<4>().0.iter().map(|pixel| pixel[0]).collect();
    levels.sort_unstable();
    levels.dedup();
    assert_eq!(levels, [0, 7]);
    Ok(())
}

#[test]
fn a_bad_lens_is_refused_by_name() {
    let refused = |lens: &str| {
        scene(&format!(r#","lens":{lens}"#))
            .and_then(|scene| render(&scene, 192, 108, 1))
            .err()
            .map(|error| error.message().to_owned())
            .unwrap_or_default()
    };
    for (lens, part) in [
        (r#"{"type":"fish"}"#, "radial or panini"),
        (r#"{"type":"panini","amount":2}"#, "amount"),
        (r#"{"type":"radial","k1":-0.5}"#, "fold the picture"),
        (r#"{"type":"radial","k1":9}"#, "too far"),
    ] {
        let message = refused(lens);
        assert!(message.contains("lens") && message.contains(part), "{lens}: {message}");
    }
}
