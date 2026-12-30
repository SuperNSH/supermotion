use std::sync::Arc;

use glam::{Mat4, Vec2, Vec3, Vec4};

use crate::raster::{WVertex, wrap_linear};
use crate::render::{casts_shadow, reflector_plane, reflector_quad};
use crate::scene::{AlphaMode, Material, Mesh, Object, Scene, TextureWrap};
use crate::shadow::{self, CasterPart, Casters};
use crate::world::bounds_of;

const MAX_SIDE: usize = 512;
const MIN_SIDE: usize = 16;
const COARSEST_SIGMA: f32 = 5.0;
pub(crate) const SINK_HEIGHTS: f32 = 100.0;
const LEAST_RISE: f32 = 1e-3;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Contact {
    pub(crate) color: Vec3,
    pub(crate) opacity: f32,
    pub(crate) side: usize,
    pub(crate) view_projection: Mat4,
    size: Vec2,
    height: f32,
    sigma: f32,
    matrix: Mat4,
    to_plane: Mat4,
}

impl Contact {
    pub(crate) fn new(object: &Object) -> Option<Self> {
        let Object::ContactShadows { width, depth, matrix, height, blur, opacity, color } = *object else {
            return None;
        };
        if opacity <= 0.0 {
            return None;
        }
        let sigma = blur * 0.5;
        let mut side = MAX_SIDE;
        while side > MIN_SIDE && sigma * (side / 2) as f32 / width.max(depth) >= COARSEST_SIGMA {
            side /= 2;
        }
        let to_plane = matrix.inverse();
        let span = (SINK_HEIGHTS + 1.0) * height;
        let from_below = Mat4::from_cols(
            Vec4::new(2.0 / width, 0.0, 0.0, 0.0),
            Vec4::new(0.0, 0.0, 1.0 / span, 0.0),
            Vec4::new(0.0, -2.0 / depth, 0.0, 0.0),
            Vec4::new(0.0, 0.0, SINK_HEIGHTS / (SINK_HEIGHTS + 1.0), 1.0),
        );
        Some(Self {
            color,
            opacity,
            side,
            view_projection: from_below * to_plane,
            size: Vec2::new(width, depth),
            height,
            sigma,
            matrix,
            to_plane,
        })
    }

    pub(crate) fn sigma_texels(&self) -> Vec2 {
        Vec2::splat(self.sigma * self.side as f32) / self.size
    }

    pub(crate) fn quad(&self) -> [[WVertex; 3]; 2] {
        reflector_quad(self.size.x, self.size.y, &self.matrix, reflector_plane(&self.matrix).1)
    }

    pub(crate) fn catches(&self, [min, max]: [Vec3; 2], model: &Mat4) -> bool {
        let up = (self.to_plane * *model).row(1);
        let half = (max - min) * 0.5;
        up.dot(((min + max) * 0.5).extend(1.0)) + up.truncate().abs().dot(half) > LEAST_RISE * self.height
    }

    fn depth_below(&self, scene: &Scene, threads: usize) -> Vec<f32> {
        let mut positions = Vec::new();
        let mut corners = Vec::new();
        let mut parts = Vec::new();
        let mut add = |mesh: &Arc<Mesh>, model: &Mat4, material: &Material| {
            if local_bounds(mesh).is_some_and(|bounds| self.catches(bounds, model)) {
                let (first, start) = (positions.len(), corners.len());
                positions.extend(mesh.positions.iter().map(|&at| model.transform_point3(at)));
                corners
                    .extend(mesh.indices.as_chunks::<3>().0.iter().map(|face| face.map(|index| first as u32 + index)));
                let bounds = bounds_of(&positions[first..]);
                let clip_planes = material.every_clip_plane().collect();
                parts.push(CasterPart { corners: start..corners.len(), bounds, clip_planes });
            }
        };
        for object in &scene.objects {
            match object {
                Object::Mesh { mesh, matrix, material } if casts_shadow(material, mesh) => {
                    add(mesh, matrix, material);
                }
                Object::InstancedMesh { mesh, matrix, material, instances } if casts_shadow(material, mesh) => {
                    let auto = material.alpha_mode == AlphaMode::Auto;
                    for instance in instances.iter().filter(|instance| !auto || instance.color.w >= 1.0) {
                        add(mesh, &(*matrix * instance.matrix), material);
                    }
                }
                _ => {}
            }
        }
        let casters = Casters { positions: &positions, corners: &corners, parts };
        shadow::depth_map(&casters, self.view_projection, self.side, threads)
    }
}

pub(crate) fn local_bounds(mesh: &Mesh) -> Option<[Vec3; 2]> {
    if mesh.indices.is_empty() {
        return None;
    }
    let mut low = Vec3::splat(f32::MAX);
    let mut high = Vec3::splat(f32::MIN);
    for &index in &mesh.indices {
        let point = mesh.positions[index as usize];
        low = low.min(point);
        high = high.max(point);
    }
    Some([low, high])
}

pub(crate) struct ContactMap {
    pub(crate) contact: Contact,
    darkness: Vec<f32>,
}

impl ContactMap {
    pub(crate) fn paint(contact: Contact, scene: &Scene, threads: usize) -> Self {
        let side = contact.side;
        let depth = contact.depth_below(scene, threads);
        let raw: Vec<f32> =
            depth.iter().map(|z| 1.0 - (z * (SINK_HEIGHTS + 1.0) - SINK_HEIGHTS).clamp(0.0, 1.0)).collect();
        let sigma = contact.sigma_texels();
        let across = blur(&raw, side, sigma.x, 1, threads);
        Self { contact, darkness: blur(&across, side, sigma.y, side, threads) }
    }

    pub(crate) fn darkness(&self, uv: Vec2) -> f32 {
        let side = self.contact.side;
        let (x0, x1, fx) = wrap_linear(uv.x, side as u32, TextureWrap::ClampToEdge);
        let (y0, y1, fy) = wrap_linear(uv.y, side as u32, TextureWrap::ClampToEdge);
        let row = |y: usize| {
            let (left, right) = (self.darkness[y * side + x0], self.darkness[y * side + x1]);
            left + (right - left) * fx
        };
        row(y0) + (row(y1) - row(y0)) * fy
    }
}

pub(crate) fn blur_reach(sigma: f32, side: usize) -> usize {
    ((sigma * 3.0).ceil() as usize).min(side - 1)
}

fn blur(source: &[f32], side: usize, sigma: f32, step: usize, threads: usize) -> Vec<f32> {
    let reach = blur_reach(sigma, side);
    if reach == 0 {
        return source.to_vec();
    }
    let weights: Vec<f32> = (0..=reach).map(|tap| (-0.5 * (tap as f32 / sigma).powi(2)).exp()).collect();
    let total = weights[0] + 2.0 * weights[1..].iter().sum::<f32>();
    let mut out = vec![0.0; source.len()];
    let rows = side.div_ceil(threads.clamp(1, side));
    std::thread::scope(|scope| {
        for (band, chunk) in out.chunks_mut(rows * side).enumerate() {
            let weights = &weights;
            scope.spawn(move || {
                for (offset, cell) in chunk.iter_mut().enumerate() {
                    let at = band * rows * side + offset;
                    let along = if step == 1 { at % side } else { at / side };
                    let first = along.saturating_sub(reach);
                    let last = (along + reach).min(side - 1);
                    let start = at - along * step;
                    let sum: f32 =
                        (first..=last).map(|tap| source[start + tap * step] * weights[tap.abs_diff(along)]).sum();
                    *cell = sum / total;
                }
            });
        }
    });
    out
}
