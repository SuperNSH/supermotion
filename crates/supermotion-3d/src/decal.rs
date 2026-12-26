use glam::{Mat3, Mat4, Vec2, Vec3};

use crate::error::{Error, Result};
use crate::scene::Mesh;

const FACING: f32 = 0.1;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Decal {
    pub matrix: Mat4,
    pub size: Vec3,
}

struct Stitch {
    corners: [usize; 3],
    weights: Vec3,
    uv: Vec2,
}

fn blend(corners: [Vec3; 3], weights: Vec3) -> Vec3 {
    corners[0] * weights.x + corners[1] * weights.y + corners[2] * weights.z
}

fn clip(polygon: &[Vec3], out: &mut [Vec3; 9], height: impl Fn(Vec3) -> f32) -> usize {
    let len = polygon.len();
    let mut kept = 0;
    for index in 0..len {
        let from = polygon[index];
        let to = polygon[(index + 1) % len];
        let (a, b) = (height(from), height(to));
        if a <= 0.0 {
            out[kept] = from;
            kept += 1;
        }
        if (a <= 0.0) != (b <= 0.0) {
            out[kept] = from.lerp(to, a / (a - b));
            kept += 1;
        }
    }
    kept
}

impl Decal {
    fn cut(&self, rest: &Mesh, part: Mat4) -> Vec<Stitch> {
        let to_box = self.matrix.inverse() * part;
        let towards = self.matrix.z_axis.truncate().normalize_or_zero();
        let mirrored = part.determinant() < 0.0;
        let half = self.size / 2.0;
        let neg_half = -half;
        let mut stitches = Vec::new();
        for triangle in rest.indices.as_chunks::<3>().0 {
            let mut corners = triangle.map(|index| index as usize);
            if mirrored {
                corners.swap(1, 2);
            }
            let local = corners.map(|index| part.transform_point3(rest.positions[index]));
            let face = (local[1] - local[0]).cross(local[2] - local[0]).normalize_or_zero();
            if face.dot(towards) <= FACING {
                continue;
            }
            let boxed = corners.map(|index| to_box.transform_point3(rest.positions[index]));
            let bmin = boxed[0].min(boxed[1]).min(boxed[2]);
            let bmax = boxed[0].max(boxed[1]).max(boxed[2]);
            if (bmin.cmpgt(half) | bmax.cmplt(neg_half)).any() {
                continue;
            }
            let mut buf_a = [Vec3::ZERO; 9];
            let mut buf_b = [Vec3::ZERO; 9];
            buf_a[0] = Vec3::X;
            buf_a[1] = Vec3::Y;
            buf_a[2] = Vec3::Z;
            let mut len = 3;
            let mut in_a = true;
            for axis in 0..3 {
                for side in [1.0, -1.0] {
                    if len == 0 {
                        break;
                    }
                    let limit = half[axis];
                    len = if in_a {
                        clip(&buf_a[..len], &mut buf_b, |weights| side * blend(boxed, weights)[axis] - limit)
                    } else {
                        clip(&buf_b[..len], &mut buf_a, |weights| side * blend(boxed, weights)[axis] - limit)
                    };
                    in_a = !in_a;
                }
            }
            if len < 3 {
                continue;
            }
            let polygon = if in_a { &buf_a[..len] } else { &buf_b[..len] };
            for index in 2..polygon.len() {
                for weights in [polygon[0], polygon[index - 1], polygon[index]] {
                    let at = blend(boxed, weights);
                    let uv = Vec2::new(at.x / self.size.x + 0.5, 0.5 - at.y / self.size.y);
                    stitches.push(Stitch { corners, weights, uv });
                }
            }
        }
        stitches
    }

    pub(crate) fn lay(&self, rest: (&Mesh, Mat4), posed: (&Mesh, Mat4), lift: f32, onto: &mut Mesh) -> Result<()> {
        let (mesh, part) = posed;
        let turn = Mat3::from_mat4(part).inverse().transpose();
        for (index, Stitch { corners, weights, uv }) in self.cut(rest.0, rest.1).into_iter().enumerate() {
            if corners.iter().any(|&index| index >= mesh.positions.len()) {
                return Err(Error::new("decals: the posed model does not have the shape of the model at rest"));
            }
            let normal = (turn * blend(corners.map(|index| mesh.normals[index]), weights)).normalize_or_zero();
            let position = part.transform_point3(blend(corners.map(|index| mesh.positions[index]), weights));
            onto.indices.push(onto.positions.len() as u32);
            onto.positions.push(position + normal * lift);
            onto.normals.push(normal);
            onto.uvs.push(uv);
            if index % 3 == 0 {
                let [a, b, c] = corners.map(|index| part.transform_point3(mesh.positions[index]));
                onto.laid_on.push((a + b + c) / 3.0);
            }
        }
        Ok(())
    }
}
