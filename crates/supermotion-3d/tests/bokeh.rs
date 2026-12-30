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

fn scene(shape: &str) -> Result<Scene> {
    let json = format!(
        r#"{{"camera":{{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"environment":"none","toneMapping":"linear","antialias":1,"dof":{{"focusDistance":1,"aperture":4,"maxBlur":0.1{shape}}},"objects":[{{"kind":"mesh","component":"Mesh","geometry":"sphere","args":[0.12],"material":{{"color":[1,1,1,1],"unlit":true}}}}]}}"#
    );
    parse_scene(&json, &mut NoAssets)
}

fn picture(shape: &str, threads: usize) -> Result<Image> {
    render(&scene(shape)?, 200, 200, threads)
}

fn reach(image: &Image) -> [i32; 4] {
    let lit = image.rgba.as_chunks::<4>().0.iter().enumerate().filter(|(_, pixel)| pixel[3] > 2);
    let mut out = [0; 4];
    for (index, _) in lit {
        let (x, y) = ((index % 200) as i32 - 100, (index / 200) as i32 - 100);
        out = [out[0].max(-x), out[1].max(x + 1), out[2].max(-y), out[3].max(y + 1)];
    }
    out
}

#[test]
fn a_round_aperture_is_the_blur_without_the_new_fields() -> Result<()> {
    let plain = picture("", 1)?;
    assert_eq!(picture(r#","blades":0,"bladeRotation":1,"squeeze":1"#, 1)?.rgba, plain.rgba);
    Ok(())
}

#[test]
fn three_blades_blur_a_point_into_a_triangle_with_a_corner_up() -> Result<()> {
    let [_, _, up, down] = reach(&picture(r#","blades":3"#, 1)?);
    assert!(up > down + 2, "up {up}, down {down}");
    let [_, _, turned_up, turned_down] = reach(&picture(r#","blades":3,"bladeRotation":3.14159265"#, 1)?);
    assert!(turned_down > turned_up + 2, "up {turned_up}, down {turned_down}");
    Ok(())
}

#[test]
fn six_blades_change_the_outline_the_same_at_any_worker_count() -> Result<()> {
    let hexagon = picture(r#","blades":6"#, 1)?;
    assert_ne!(hexagon.rgba, picture("", 1)?.rgba);
    assert_eq!(hexagon.rgba, picture(r#","blades":6"#, 4)?.rgba);
    Ok(())
}

#[test]
fn squeeze_makes_the_blur_tall_and_narrow() -> Result<()> {
    let [left, right, up, down] = reach(&picture(r#","squeeze":2"#, 1)?);
    assert!(f64::from(up + down) > f64::from(left + right) * 1.4, "{left} {right} {up} {down}");
    Ok(())
}

#[test]
fn a_bad_aperture_shape_is_refused() {
    let refused = |shape: &str| scene(shape).err().map(|error| error.message().to_owned()).unwrap_or_default();
    for shape in [r#","blades":2"#, r#","blades":17"#, r#","squeeze":0.5"#] {
        let message = refused(shape);
        assert!(message.contains("dof "), "{shape}: {message}");
    }
}

#[test]
fn thirty_two_samples_are_the_blur_without_the_field() -> Result<()> {
    let plain = picture("", 1)?;
    assert_eq!(picture(r#","samples":32"#, 1)?.rgba, plain.rgba);
    for samples in [8, 128] {
        let shape = format!(r#","samples":{samples}"#);
        let one = picture(&shape, 1)?;
        assert_ne!(one.rgba, plain.rgba, "{samples}");
        assert_eq!(one.rgba, picture(&shape, 4)?.rgba, "{samples}");
    }
    Ok(())
}

#[test]
fn a_bad_sample_count_is_refused() {
    for samples in ["7", "129", "32.5"] {
        let message = scene(&format!(r#","samples":{samples}"#)).err().map(|error| error.message().to_owned());
        let wanted = format!("dof samples must be a whole number from 8 to 128, not {samples}");
        assert!(message.as_ref().is_some_and(|message| message.contains(&wanted)), "{samples}: {message:?}");
    }
}
