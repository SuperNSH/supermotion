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

fn scene(map: &str) -> Result<Scene> {
    let json = format!(
        r#"{{"camera":{{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"environment":"none","toneMapping":"linear","antialias":1,"objects":[{{"kind":"mesh","component":"Mesh","geometry":"plane","args":[3,3],"material":{{"color":[1,1,1,1],"unlit":true,"map":{map}}}}}]}}"#
    );
    parse_scene(&json, &mut NoAssets)
}

fn picture(map: &str, threads: usize) -> Result<Image> {
    render(&scene(map)?, 128, 128, threads)
}

const KINDS: [&str; 4] = ["wood", "marble", "brick", "concrete"];

#[test]
fn the_seed_changes_the_pattern_and_nothing_else_does() -> Result<()> {
    let mut seen = Vec::new();
    for kind in KINDS {
        let map = |seed: u32| format!(r#"{{"procedural":"{kind}","seed":{seed},"size":128}}"#);
        let first = picture(&map(1), 1)?;
        assert_eq!(first.rgba, picture(&map(1), 4)?.rgba, "{kind}");
        assert_ne!(first.rgba, picture(&map(2), 1)?.rgba, "{kind}");
        assert!(!seen.contains(&first.rgba), "{kind} draws the same picture as another kind");
        seen.push(first.rgba);
    }
    Ok(())
}

#[test]
fn colors_are_used_as_given() -> Result<()> {
    for kind in KINDS {
        let map = format!(r#"{{"procedural":"{kind}","size":64,"colors":[[0,0,1,1],[0,0,1,1]]}}"#);
        let image = picture(&map, 1)?;
        let [red, green, blue, _] = image.rgba.as_chunks::<4>().0[64 * 128 + 64];
        assert!(red == 0 && green == 0 && blue > 150, "{kind}: {red} {green} {blue}");
    }
    Ok(())
}

#[test]
fn a_bad_procedural_texture_is_refused_by_name() {
    let refused = |map: &str| scene(map).err().map(|error| error.message().to_owned()).unwrap_or_default();
    for (map, part) in [
        (r#"{"procedural":"gold"}"#, "wood, marble, brick or concrete"),
        (r#"{"procedural":"wood","size":8}"#, "size"),
        (r#"{"procedural":"wood","size":4096}"#, "size"),
        (r#"{"procedural":"wood","colors":[[1,0,0,1]]}"#, "two colors"),
    ] {
        let message = refused(map);
        assert!(message.contains(part), "{map}: {message}");
    }
}
