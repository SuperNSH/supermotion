use std::f32::consts::{PI, TAU};

use glam::{Vec2, Vec3};

use crate::error::{Error, Result};
use crate::render::{Image, camera_basis};
use crate::scene::{Object, Output, Scene};

const FACES: [[Vec3; 3]; 6] = [
    [Vec3::X, Vec3::Y, Vec3::Z],
    [Vec3::NEG_X, Vec3::Y, Vec3::NEG_Z],
    [Vec3::NEG_Z, Vec3::Y, Vec3::X],
    [Vec3::Z, Vec3::Y, Vec3::NEG_X],
    [Vec3::X, Vec3::NEG_Z, Vec3::Y],
    [Vec3::X, Vec3::Z, Vec3::NEG_Y],
];

fn check(scene: &Scene, width: u32, height: u32) -> Result<()> {
    if u64::from(width).abs_diff(u64::from(height) * 2) > 1 {
        return Err(Error::new(format!(
            "Scene3D: camera projection equirect needs width = 2 x height, not {width}x{height}"
        )));
    }
    let post = scene.post.as_ref();
    for (name, present) in [
        ("bloom", scene.bloom.is_some()),
        ("dof", scene.dof.is_some_and(|dof| dof.is_active())),
        ("ssao", scene.ssao.is_some_and(|ssao| ssao.intensity > 0.0)),
        ("godRays", scene.god_rays.is_some()),
        ("motionBlur", scene.motion_blur.is_some()),
        ("lens", scene.lens.is_some()),
        ("post vignette", post.is_some_and(|post| post.vignette > 0.0)),
        ("post chromaticAberration", post.is_some_and(|post| post.chromatic_aberration > 0.0)),
        ("post halation", post.is_some_and(|post| post.halation > 0.0)),
        ("output normal", scene.output == Output::Normal),
        ("output depth", matches!(scene.output, Output::Depth { .. })),
    ] {
        if present {
            return Err(refused(name));
        }
    }
    let matcap = scene.objects.iter().any(|object| {
        matches!(object, Object::Mesh { material, .. } | Object::InstancedMesh { material, .. } if material.matcap.is_some())
    });
    if matcap {
        return Err(refused("material matcap"));
    }
    Ok(())
}

pub(crate) fn refused(name: &str) -> Error {
    Error::new(format!("Scene3D: camera projection equirect does not take {name}; its six faces would not join"))
}

pub(crate) fn render(
    scene: &Scene,
    width: u32,
    height: u32,
    mut paint: impl FnMut(&Scene, u32) -> Result<Image>,
) -> Result<Image> {
    check(scene, width, height)?;
    let side = (width as f32 / PI).ceil() as u32 + 2;
    // why: a one pixel margin on each face gives bilinear sampling real neighbours at the cube's edges.
    let reach = side as f32 / (side - 2) as f32;
    let (forward, right, up) = camera_basis(&scene.camera);
    let world = |local: Vec3| right * local.x + up * local.y + forward * local.z;
    let mut face = scene.clone();
    face.camera.equirect = false;
    face.camera.ortho_height = None;
    face.camera.ortho_width = None;
    face.camera.aspect_ratio = None;
    face.layout_height = scene.layout_height_drawn_at(side, height);
    face.camera.fov_y_degrees = (2.0 * reach.atan()).to_degrees();
    let faces = FACES
        .iter()
        .map(|[_, face_up, face_forward]| {
            face.camera.target = face.camera.position + world(*face_forward);
            face.camera.up = world(*face_up);
            paint(&face, side)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(join(&faces, (width, height), reach, scene.output == Output::ObjectId))
}

fn join(faces: &[Image], (width, height): (u32, u32), reach: f32, nearest: bool) -> Image {
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    let lons: Vec<(f32, f32)> = (0..width).map(|x| (TAU * ((x as f32 + 0.5) / width as f32 - 0.5)).sin_cos()).collect();
    for y in 0..height {
        let (lat_sin, lat_cos) = (PI * (0.5 - (y as f32 + 0.5) / height as f32)).sin_cos();
        for &(lon_sin, lon_cos) in &lons {
            let direction = Vec3::new(lat_cos * lon_sin, lat_sin, lat_cos * lon_cos);
            let mut index = 0;
            let mut best = direction.dot(FACES[0][2]);
            for (candidate, [_, _, forward]) in FACES.iter().enumerate().skip(1) {
                let d = direction.dot(*forward);
                if d > best {
                    best = d;
                    index = candidate;
                }
            }
            let [right, up, forward] = FACES[index];
            let depth = direction.dot(forward);
            let plane = Vec2::new(direction.dot(right), -direction.dot(up)) / (depth * reach);
            let at = (plane * 0.5 + 0.5) * faces[index].width as f32 - 0.5;
            rgba.extend(if nearest { texel(&faces[index], at.round()) } else { bilinear(&faces[index], at) });
        }
    }
    Image { width, height, rgba }
}

fn texel(image: &Image, at: Vec2) -> [u8; 4] {
    let x = (at.x.max(0.0) as u32).min(image.width - 1);
    let y = (at.y.max(0.0) as u32).min(image.height - 1);
    let start = (y * image.width + x) as usize * 4;
    std::array::from_fn(|channel| image.rgba[start + channel])
}

fn bilinear(image: &Image, at: Vec2) -> [u8; 4] {
    let low = at.floor();
    let part = at - low;
    let (mut color, mut alpha) = (Vec3::ZERO, 0.0f32);
    for (step, weight) in [
        (Vec2::ZERO, (1.0 - part.x) * (1.0 - part.y)),
        (Vec2::X, part.x * (1.0 - part.y)),
        (Vec2::Y, (1.0 - part.x) * part.y),
        (Vec2::ONE, part.x * part.y),
    ] {
        let [r, g, b, a] = texel(image, low + step).map(f32::from);
        color += Vec3::new(r, g, b) * (a * weight);
        alpha += a * weight;
    }
    if alpha <= 0.0 {
        return [0; 4];
    }
    let color = color / alpha;
    [color.x, color.y, color.z, alpha].map(|channel| channel.round() as u8)
}
