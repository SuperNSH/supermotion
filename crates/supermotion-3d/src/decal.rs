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

fn clip(polygon: Vec<Vec3>, height: impl Fn(Vec3) -> f32) -> Vec<Vec3> {
    let mut kept = Vec::with_capacity(polygon.len() + 1);
    for (index, &from) in polygon.iter().enumerate() {
        let to = polygon[(index + 1) % polygon.len()];
        let (a, b) = (height(from), height(to));
        if a <= 0.0 {
            kept.push(from);
        }
        if (a <= 0.0) != (b <= 0.0) {
            kept.push(from.lerp(to, a / (a - b)));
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
            let mut polygon = vec![Vec3::X, Vec3::Y, Vec3::Z];
            for axis in 0..3 {
                for side in [1.0, -1.0] {
                    polygon = clip(polygon, |weights| side * blend(boxed, weights)[axis] - half[axis]);
                }
            }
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
