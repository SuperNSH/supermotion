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
    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    let lons: Vec<(f32, f32)> = (0..width).map(|x| (TAU * ((x as f32 + 0.5) / width as f32 - 0.5)).sin_cos()).collect();
    let row_stride = width as usize * 4;
    for (y, row) in rgba.chunks_exact_mut(row_stride).enumerate() {
        let (lat_sin, lat_cos) = (PI * (0.5 - (y as f32 + 0.5) / height as f32)).sin_cos();
        for (dst, &(lon_sin, lon_cos)) in row.as_chunks_mut::<4>().0.iter_mut().zip(&lons) {
            let (dx, dy, dz) = (lat_cos * lon_sin, lat_sin, lat_cos * lon_cos);
            let (ax, ay, az) = (dx.abs(), dy.abs(), dz.abs());
            let (index, depth, pu, pv) = if az >= ax && az >= ay {
                if dz >= 0.0 {
                    (0usize, dz, dx, -dy)
                } else {
                    (1usize, -dz, -dx, -dy)
                }
            } else if ax >= ay {
                if dx >= 0.0 {
                    (2usize, dx, -dz, -dy)
                } else {
                    (3usize, -dx, dz, -dy)
                }
            } else if dy >= 0.0 {
                (4usize, dy, dx, dz)
            } else {
                (5usize, -dy, dx, -dz)
            };
            let inv_scale = 1.0 / (depth * reach);
            let face = &faces[index];
            let face_side = face.width as f32;
            let at = Vec2::new((pu * inv_scale * 0.5 + 0.5) * face_side - 0.5, (pv * inv_scale * 0.5 + 0.5) * face_side - 0.5);
            *dst = if nearest { texel(face, at.round()) } else { bilinear(face, at) };
        }
    }
    Image { width, height, rgba }
}

#[inline(always)]
fn texel(image: &Image, at: Vec2) -> [u8; 4] {
    let x = (at.x.max(0.0) as u32).min(image.width - 1) as usize;
    let y = (at.y.max(0.0) as u32).min(image.height - 1) as usize;
    let start = (y * image.width as usize + x) * 4;
    [image.rgba[start], image.rgba[start + 1], image.rgba[start + 2], image.rgba[start + 3]]
}

#[inline(always)]
fn bilinear(image: &Image, at: Vec2) -> [u8; 4] {
    let low_x = at.x.floor();
    let low_y = at.y.floor();
    let fx = at.x - low_x;
    let fy = at.y - low_y;
    let max_x = image.width as i32 - 1;
    let max_y = image.height as i32 - 1;
    let x0 = (low_x as i32).clamp(0, max_x) as usize;
    let x1 = (low_x as i32 + 1).clamp(0, max_x) as usize;
    let y0 = (low_y as i32).clamp(0, max_y) as usize;
    let y1 = (low_y as i32 + 1).clamp(0, max_y) as usize;
    let w = image.width as usize;
    let row0 = y0 * w;
    let row1 = y1 * w;
    let rgba = &image.rgba;
    let load = |idx: usize| {
        let base = idx * 4;
        (f32::from(rgba[base]), f32::from(rgba[base + 1]), f32::from(rgba[base + 2]), f32::from(rgba[base + 3]))
    };
    let (r00, g00, b00, a00) = load(row0 + x0);
    let (r10, g10, b10, a10) = load(row0 + x1);
    let (r01, g01, b01, a01) = load(row1 + x0);
    let (r11, g11, b11, a11) = load(row1 + x1);
    let w00 = (1.0 - fx) * (1.0 - fy);
    let w10 = fx * (1.0 - fy);
    let w01 = (1.0 - fx) * fy;
    let w11 = fx * fy;
    let wa00 = a00 * w00;
    let wa10 = a10 * w10;
    let wa01 = a01 * w01;
    let wa11 = a11 * w11;
    let alpha = wa00 + wa10 + wa01 + wa11;
    if alpha <= 0.0 {
        return [0; 4];
    }
    let inv_alpha = 1.0 / alpha;
    let r = (r00 * wa00 + r10 * wa10 + r01 * wa01 + r11 * wa11) * inv_alpha;
    let g = (g00 * wa00 + g10 * wa10 + g01 * wa01 + g11 * wa11) * inv_alpha;
    let b = (b00 * wa00 + b10 * wa10 + b01 * wa01 + b11 * wa11) * inv_alpha;
    [r.round() as u8, g.round() as u8, b.round() as u8, alpha.round() as u8]
}
