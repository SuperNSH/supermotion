use std::ops::Range;

use glam::{Mat3, Mat4, Vec2, Vec3, Vec4};

use crate::error::Result;
use crate::parallel;
use crate::raster::{Overlay, WVertex};
use crate::render::face_normal;
use crate::scene::{Mesh, check_transform};

const UNIT_TRIANGLES: usize = 4096;
const UNIT_VERTICES: usize = 16384;
const IN_FRONT: f32 = 0.9999;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Attributes {
    pub(crate) normal: Vec3,
    pub(crate) uv: Vec2,
    pub(crate) uv1: Vec2,
    pub(crate) color: Vec4,
}

#[derive(Clone, Debug)]
pub(crate) struct Part {
    pub(crate) corners: Range<usize>,
    pub(crate) bounds: [Vec3; 2],
    pub(crate) material: u32,
    pub(crate) casts_shadow: bool,
    pub(crate) translucent: bool,
    pub(crate) sort_key: Option<f32>,
    pub(crate) laid_on: Range<usize>,
    pub(crate) overlay: Option<Overlay>,
    pub(crate) object_space: ObjectSpace,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ObjectSpace {
    pub(crate) point_from_world: Mat4,
    pub(crate) normal_from_world: Mat3,
}

impl ObjectSpace {
    const WORLD: Self = Self { point_from_world: Mat4::IDENTITY, normal_from_world: Mat3::IDENTITY };

    fn of(model: &Mat4) -> Self {
        Self { point_from_world: model.inverse(), normal_from_world: Mat3::from_mat4(*model).transpose() }
    }
}

#[derive(Default)]
pub(crate) struct World {
    pub(crate) positions: Vec<Vec3>,
    pub(crate) attributes: Vec<Attributes>,
    pub(crate) corners: Vec<[u32; 3]>,
    pub(crate) laid_on: Vec<Vec3>,
    pub(crate) parts: Vec<Part>,
}

impl World {
    pub(crate) fn add_mesh(
        &mut self,
        mesh: &Mesh,
        matrix: &Mat4,
        flat: bool,
        tint: Vec4,
        material: u32,
        casts_shadow: bool,
    ) -> Result<()> {
        check_transform(matrix)?;
        let mirrored = matrix.determinant() < 0.0;
        let first = self.positions.len();
        let start = self.corners.len();
        let faces = mesh.indices.as_chunks::<3>().0;
        let bounds = if flat {
            let transformed: Vec<Vec3> = mesh.positions.iter().map(|&p| matrix.transform_point3(p)).collect();
            let bounds = bounds_of(&transformed);
            let new_corners = faces.len() * 3;
            self.positions.reserve(new_corners);
            self.attributes.reserve(new_corners);
            self.corners.reserve(faces.len());
            for &[a, b, c] in faces {
                let local =
                    if mirrored { [a as usize, c as usize, b as usize] } else { [a as usize, b as usize, c as usize] };
                let [pa, pb, pc] = local.map(|index| transformed[index]);
                let normal = face_normal(pa, pb, pc);
                let next = self.positions.len() as u32;
                self.positions.extend([pa, pb, pc]);
                self.attributes.extend(local.map(|index| Attributes {
                    normal,
                    uv: mesh.uvs.get(index).copied().unwrap_or(Vec2::ZERO),
                    uv1: mesh.uvs1.get(index).copied().unwrap_or(Vec2::ZERO),
                    color: mesh.colors.get(index).copied().unwrap_or(Vec4::ONE) * tint,
                }));
                self.corners.push([next, next + 1, next + 2]);
            }
            bounds
        } else {
            let normal_matrix = Mat3::from_mat4(*matrix).inverse().transpose();
            self.positions.reserve(mesh.positions.len());
            self.attributes.reserve(mesh.positions.len());
            self.positions.extend(mesh.positions.iter().map(|&position| matrix.transform_point3(position)));
            self.attributes.extend((0..mesh.positions.len()).map(|index| Attributes {
                normal: (normal_matrix * mesh.normals[index]).normalize_or(Vec3::Y),
                uv: mesh.uvs.get(index).copied().unwrap_or(Vec2::ZERO),
                uv1: mesh.uvs1.get(index).copied().unwrap_or(Vec2::ZERO),
                color: mesh.colors.get(index).copied().unwrap_or(Vec4::ONE) * tint,
            }));
            let bounds = bounds_of(&self.positions[first..]);
            let base = first as u32;
            self.corners.reserve(faces.len());
            self.corners.extend(faces.iter().map(|&[a, b, c]| {
                if mirrored { [base + a, base + c, base + b] } else { [base + a, base + b, base + c] }
            }));
            bounds
        };
        let anchors = self.laid_on.len();
        self.laid_on.extend(mesh.laid_on.iter().map(|&point| matrix.transform_point3(point)));
        self.parts.push(Part {
            corners: start..self.corners.len(),
            bounds,
            material,
            casts_shadow,
            translucent: tint.w < 1.0 || mesh.colors.iter().any(|color| color.w < 1.0),
            sort_key: None,
            laid_on: anchors..self.laid_on.len(),
            overlay: None,
            object_space: ObjectSpace::of(matrix),
        });
        Ok(())
    }

    pub(crate) fn add_triangle(
        &mut self,
        vertices: [WVertex; 3],
        material: u32,
        sort_key: Option<f32>,
        overlay: Option<Overlay>,
    ) {
        let next = self.positions.len() as u32;
        self.positions.extend(vertices.map(|vertex| vertex.world));
        self.attributes.extend(vertices.map(|vertex| vertex.attributes()));
        let bounds = bounds_of(&vertices.map(|vertex| vertex.world));
        let translucent = vertices.iter().any(|vertex| vertex.color.w < 1.0);
        let start = self.corners.len();
        self.corners.push([next, next + 1, next + 2]);
        if let Some(last) = self.parts.last_mut()
            && (last.material, last.sort_key, last.overlay) == (material, sort_key, overlay)
        {
            last.corners.end = start + 1;
            last.bounds = [last.bounds[0].min(bounds[0]), last.bounds[1].max(bounds[1])];
            last.translucent |= translucent;
            return;
        }
        self.parts.push(Part {
            corners: start..start + 1,
            bounds,
            material,
            casts_shadow: false,
            translucent,
            sort_key,
            laid_on: 0..0,
            overlay,
            object_space: ObjectSpace::WORLD,
        });
    }

    pub(crate) fn sphere(&self, threads: usize, keep: impl Fn(&Part) -> bool) -> (Vec3, f32) {
        let kept = self.parts.iter().enumerate().filter(|(_, part)| keep(part));
        let units = units(kept.map(|(index, part)| (index, part.corners.clone())));
        let points = |unit: usize| {
            let faces = units[unit].iter().flat_map(|(_, corners)| &self.corners[corners.clone()]);
            faces.flatten().map(|&index| self.positions[index as usize])
        };
        let boxes = parallel::map(units.len(), threads, |unit| {
            points(unit)
                .fold([Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)], |[low, high], at| [low.min(at), high.max(at)])
        });
        let [low, high] = bounds_of(boxes.as_flattened());
        let center = (low + high) / 2.0;
        let reach = parallel::map(units.len(), threads, |unit| {
            points(unit).map(|point| point.distance(center)).fold(0.0f32, f32::max)
        });
        (center, reach.into_iter().fold(1e-3f32, f32::max))
    }

    pub(crate) fn distance_squared(&self, part: &Part, triangle: usize, eye: Vec3) -> f32 {
        if let Some(&under) = self.laid_on[part.laid_on.clone()].get(triangle - part.corners.start) {
            return distance_in_front(under, eye);
        }
        let centroid = self.corners[triangle].iter().map(|&index| self.positions[index as usize]).sum::<Vec3>() / 3.0;
        centroid.distance_squared(eye)
    }

    pub(crate) fn vertex(&self, index: u32) -> WVertex {
        let Attributes { normal, uv, uv1, color } = self.attributes[index as usize];
        WVertex { world: self.positions[index as usize], normal, uv, uv1, color }
    }
}

pub(crate) fn distance_in_front(under: Vec3, eye: Vec3) -> f32 {
    under.distance_squared(eye) * IN_FRONT
}

pub(crate) fn bounds_of(points: &[Vec3]) -> [Vec3; 2] {
    points.iter().fold([Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)], |[low, high], &at| [low.min(at), high.max(at)])
}

pub(crate) fn clip_code(clip: Vec4) -> u8 {
    u8::from(clip.x < -clip.w)
        | (u8::from(clip.x > clip.w) << 1)
        | (u8::from(clip.y < -clip.w) << 2)
        | (u8::from(clip.y > clip.w) << 3)
        | (u8::from(clip.z < 0.0) << 4)
        | (u8::from(clip.z > clip.w) << 5)
}

pub(crate) fn outside([low, high]: [Vec3; 2], view_projection: &Mat4) -> bool {
    let shared = (0..8).fold(0xff, |shared, corner: u32| {
        let pick = |bit: u32, low: f32, high: f32| if corner & bit == 0 { low } else { high };
        let at = Vec3::new(pick(1, low.x, high.x), pick(2, low.y, high.y), pick(4, low.z, high.z));
        shared & clip_code(*view_projection * at.extend(1.0))
    });
    shared != 0
}

pub(crate) fn clip_positions(positions: &[Vec3], view_projection: Mat4, threads: usize) -> Vec<Vec4> {
    let mut clips = vec![Vec4::ZERO; positions.len()];
    let chunks = clips.chunks_mut(UNIT_VERTICES).zip(positions.chunks(UNIT_VERTICES)).collect();
    parallel::for_each(chunks, threads, |(clips, positions): (&mut [Vec4], &[Vec3])| {
        for (clip, position) in clips.iter_mut().zip(positions) {
            *clip = view_projection * position.extend(1.0);
        }
    });
    clips
}

pub(crate) type Unit = Vec<(usize, Range<usize>)>;

pub(crate) fn units(parts: impl Iterator<Item = (usize, Range<usize>)>) -> Vec<Unit> {
    let mut units: Vec<Unit> = Vec::new();
    let mut room = 0;
    for (part, corners) in parts {
        let mut start = corners.start;
        while start < corners.end {
            if room == 0 {
                units.push(Vec::new());
                room = UNIT_TRIANGLES;
            }
            let end = corners.end.min(start + room);
            if let Some(unit) = units.last_mut() {
                unit.push((part, start..end));
            }
            room -= end - start;
            start = end;
        }
    }
    units
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_cover_every_triangle_once_in_order() {
        let units = units([(3, 0..5000), (5, 5000..5001), (6, 5001..5001), (9, 6000..11000)].into_iter());
        assert_eq!(
            units,
            [vec![(3, 0..4096)], vec![(3, 4096..5000), (5, 5000..5001), (9, 6000..9191)], vec![(9, 9191..11000)]]
        );
    }

    #[test]
    fn a_box_is_outside_only_when_one_side_of_the_view_holds_all_of_it() {
        let cube = |x: f32| [Vec3::new(x - 0.5, -0.5, 0.2), Vec3::new(x + 0.5, 0.5, 0.8)];
        assert!(outside(cube(1.6), &Mat4::IDENTITY));
        assert!(!outside(cube(1.4), &Mat4::IDENTITY));
        assert!(!outside([Vec3::splat(-9.0), Vec3::splat(9.0)], &Mat4::IDENTITY), "a box around the view is inside");
    }
}
