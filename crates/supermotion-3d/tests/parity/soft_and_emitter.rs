use supermotion_3d::{Result, Scene, ToneMapping, parse_scene};

use crate::support::{NoAssets, assert_alike, both, cpu_one_and_four, gpu};

const SIZE: (u32, u32) = (320, 180);
const LEAST_DB: f64 = 48.0;
const LENS: &str = r#""fov":45"#;
const DUST: &str = r#""colors":[[0.8,0.75,0.7,0.6],[0.6,0.6,0.65,0.7],[0.75,0.7,0.6,0.5],[0.7,0.7,0.7,0.6]]"#;

fn at(x: f32, y: f32, z: f32) -> String {
    format!("[1,0,0,0,0,1,0,0,0,0,1,0,{x},{y},{z},1]")
}

fn on_the_floor(lens: &str, extra: &str, antialias: u32, objects: &str) -> Result<Scene> {
    let (floor, pillar) = (at(0.0, -0.1, 0.0), at(0.3, 0.5, -0.2));
    let rest = if objects.is_empty() { String::new() } else { format!(",{objects}") };
    let json = format!(
        r#"{{"camera":{{"position":[0,3,5],"target":[0,0.4,0],"up":[0,1,0],{lens},"near":0.1,"far":100}},"environment":"none","antialias":{antialias},"background":[0.1,0.1,0.12,1],{extra}
        "lights":[{{"type":"ambient","position":[0,0,0],"target":[0,0,0],"intensity":1}}],
        "objects":[{{"kind":"mesh","component":"Mesh","geometry":"box","args":[200,0.2,200],"matrix":{floor},"material":{{"color":[0.2,0.22,0.26,1]}}}},
        {{"kind":"mesh","component":"Mesh","geometry":"box","args":[0.7,1,0.7],"matrix":{pillar},"material":{{"color":[0.24,0.22,0.22,1]}}}}{rest}]}}"#
    );
    let mut scene = parse_scene(&json, &mut NoAssets)?;
    scene.tone_mapping = ToneMapping::Linear;
    Ok(scene)
}

fn puffs(soft: f32, look: &str) -> String {
    let matrix = at(0.0, 0.0, 0.0);
    format!(
        r#"{{"kind":"points","component":"Points3D","positions":[-0.9,0.3,0.5,0.1,0.35,0.4,0.9,0.3,-0.1,-0.3,0.4,-0.7],"size":1.5,"soft":{soft},"matrix":{matrix},{look}}}"#
    )
}

fn assert_soft_and_alike(what: &str, scene: impl Fn(f32) -> Result<Scene>) -> Result<()> {
    let images = both(&scene(0.4)?, SIZE)?;
    assert!(images[0].1 != cpu_one_and_four(&scene(0.0)?, SIZE)?, "{what}: soft changes the picture");
    assert_alike(&images, what, LEAST_DB);
    Ok(())
}

#[test]
fn both_renderers_fade_the_same_cards_in_every_blend_mode_and_antialias() -> Result<()> {
    for antialias in [1, 2, 4] {
        for blending in ["normal", "additive", "multiply"] {
            let look = format!(r#""blending":"{blending}",{DUST}"#);
            assert_soft_and_alike(&format!("soft {blending} at antialias {antialias}"), |soft| {
                on_the_floor(LENS, "", antialias, &puffs(soft, &look))
            })?;
        }
    }
    Ok(())
}

#[test]
fn both_renderers_fade_the_same_cards_through_an_orthographic_lens() -> Result<()> {
    assert_soft_and_alike("soft orthographic", |soft| on_the_floor(r#""orthoHeight":4"#, "", 2, &puffs(soft, DUST)))
}

#[test]
fn both_renderers_fade_a_sprite_and_a_mesh_the_same() -> Result<()> {
    let (place, shaft) = (at(0.0, 0.0, 0.0), at(-0.7, 0.4, 0.2));
    assert_soft_and_alike("soft sprite and mesh", |soft| {
        let objects = format!(
            r#"{{"kind":"sprite","component":"Sprite3D","position":[0.7,0.2,0.3],"size":1.2,"color":[0.5,0.5,0.55],"opacity":0.5,"soft":{soft},"matrix":{place}}},
            {{"kind":"mesh","component":"Mesh","geometry":"sphere","args":[0.7],"matrix":{shaft},"material":{{"color":[0.5,0.45,0.4,0.6],"soft":{soft}}}}}"#
        );
        on_the_floor(LENS, "", 2, &objects)
    })
}

#[test]
fn both_renderers_fade_the_same_instances() -> Result<()> {
    let (place, left, right) = (at(0.0, 0.0, 0.0), at(-0.8, 0.2, 0.3), at(0.9, 0.3, 0.1));
    for blending in ["additive", "multiply"] {
        assert_soft_and_alike(&format!("soft {blending} instances"), |soft| {
            let objects = format!(
                r#"{{"kind":"mesh","component":"Mesh","geometry":"sphere","args":[0.6],"matrix":{place},"instances":{{"matrices":[{left},{right}]}},"material":{{"color":[0.3,0.35,0.4,1],"blending":"{blending}","soft":{soft}}}}}"#
            );
            on_the_floor(LENS, "", 2, &objects)
        })?;
    }
    Ok(())
}

#[test]
fn both_renderers_fade_the_same_cards_beside_what_shares_their_pass() -> Result<()> {
    let (corner, veil) = (at(-2.4, 1.6, -1.0), at(0.5, 0.5, 0.9));
    let glass = format!(
        r#",{{"kind":"mesh","component":"Mesh","geometry":"box","args":[0.3,0.3,0.1],"matrix":{corner},"material":{{"color":[1,1,1,1],"transmission":1,"roughness":0.05}}}}"#
    );
    let see_through = format!(
        r#",{{"kind":"mesh","component":"Mesh","geometry":"box","args":[1.2,1,0.1],"matrix":{veil},"material":{{"color":[0.3,0.35,0.45,0.4],"depthWrite":true}}}}"#
    );
    let stencil = format!(
        r#",{{"kind":"mesh","component":"Mesh","geometry":"box","args":[0.4,0.4,0.4],"matrix":{corner},"material":{{"color":[0.3,0.3,0.3,1],"stencil":{{"func":"always","ref":1,"passOp":"replace"}}}}}}"#
    );
    let both_beside = format!("{stencil}{glass}");
    let blur = r#""dof":{"focusDistance":5,"aperture":0.05},"#;
    for (what, extra, beside) in [
        ("dof", blur, ""),
        ("glass", "", glass.as_str()),
        ("glass and dof", blur, glass.as_str()),
        ("a see-through mesh that writes depth", "", see_through.as_str()),
        ("a see-through mesh that writes depth, with dof", blur, see_through.as_str()),
        ("a stencil", "", stencil.as_str()),
        ("a stencil and glass", "", both_beside.as_str()),
    ] {
        assert_soft_and_alike(&format!("soft beside {what}"), |soft| {
            on_the_floor(LENS, extra, 2, &format!("{}{beside}", puffs(soft, DUST)))
        })?;
    }
    Ok(())
}

#[test]
fn soft_cards_leave_the_next_plain_scene_alone() -> Result<()> {
    let Some(gpu) = gpu() else { return Ok(()) };
    let plain = on_the_floor(LENS, "", 2, &puffs(0.0, DUST))?;
    let before = gpu.paint(&plain, SIZE)?;
    gpu.paint(&on_the_floor(LENS, "", 2, &puffs(0.4, DUST))?, SIZE)?;
    assert!(gpu.paint(&plain, SIZE)? == before, "a soft scene changed the scene after it");
    Ok(())
}

#[test]
fn both_renderers_draw_the_same_emitters() -> Result<()> {
    let source = at(0.0, 0.0, 0.0);
    let streaks = format!(
        r#"{{"kind":"emitter","component":"Emitter3D","burst":60,"rate":0,"life":2,"time":0.7,"origin":[0,0.8,0.6],"spread":150,"speed":[1,3],"gravity":[0,-9.81,0],"drag":0.5,"floor":{{"bounce":0.45,"friction":0.3}},"shape":"streak","size":[0.24,0.12],"colorOverLife":[[0.6,0.45,0.3],[0.4,0.2,0.1]],"blending":"additive","seed":5,"matrix":{source}}}"#
    );
    let smoke = format!(
        r#"{{"kind":"emitter","component":"Emitter3D","rate":30,"life":2,"time":2.5,"origin":[-0.4,0.1,0.5],"spread":70,"speed":[0.3,0.9],"turbulence":{{"scale":0.8,"strength":0.4}},"size":[0.4,1],"opacity":[0.5,0],"colors":[[0.6,0.6,0.65],[0.5,0.5,0.5]],"soft":0.3,"matrix":{source}}}"#
    );
    let empty = cpu_one_and_four(&on_the_floor(LENS, "", 2, "")?, SIZE)?;
    for (what, objects) in [("streaks", streaks), ("soft smoke", smoke)] {
        let images = both(&on_the_floor(LENS, "", 2, &objects)?, SIZE)?;
        assert!(images[0].1 != empty, "{what} show");
        assert_alike(&images, what, LEAST_DB);
    }
    Ok(())
}
