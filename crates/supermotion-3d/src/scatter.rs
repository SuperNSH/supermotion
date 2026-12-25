use glam::{Mat4, Quat, Vec3};
use rustc_hash::FxHashMap;

use crate::{
    error::{Error, Result},
    noise::{Seed, hash_seed, mulberry32, noise3d},
    scene::Mesh,
};

const TRIES_PER_PLACE: usize = 30;

#[derive(Clone, Copy, Debug)]
pub struct Clumps {
    pub scale: f32,
    pub seed: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct ScatterOptions {
    pub count: usize,
    pub seed: u32,
    pub distance: Option<f32>,
    pub clumps: Option<Clumps>,
    pub upright: bool,
    pub scale: [f32; 2],
}

pub fn triangles(mesh: &Mesh, matrix: Mat4) -> impl Iterator<Item = [Vec3; 3]> {
    let mirrored = matrix.determinant() < 0.0;
    mesh.indices.as_chunks::<3>().0.iter().map(move |&[a, b, c]| {
        let at = |index: u32| matrix.transform_point3(mesh.positions[index as usize]);
        if mirrored { [at(a), at(c), at(b)] } else { [at(a), at(b), at(c)] }
    })
}

pub fn scatter(triangles: &[[Vec3; 3]], options: &ScatterOptions) -> Result<Vec<Mat4>> {
    let mut reached = Vec::with_capacity(triangles.len());
    let mut total = 0.0f64;
    for [a, b, c] in triangles {
        total += f64::from((b - a).cross(c - a).length());
        reached.push(total);
    }
    if !(total > 0.0 && total.is_finite()) {
        return Err(Error::new("the source has no surface to scatter on"));
    }

    let stream = hash_seed(&Seed::Number(options.seed));
    let tries = if options.distance.is_none() && options.clumps.is_none() {
        options.count
    } else {
        options.count * TRIES_PER_PLACE
    };
    let mut apart = options.distance.map(Apart::new);
    let mut places = Vec::with_capacity(options.count);
    for index in 0..tries {
        if places.len() == options.count {
            break;
        }
        let mut next = mulberry32(hash_seed(&Seed::Number(stream.wrapping_add(index as u32))));
        let target = next() * total;
        let [a, b, c] = triangles[reached.partition_point(|&area| area <= target).min(triangles.len() - 1)];
        let (split, along) = ((next() as f32).sqrt(), next() as f32);
        let at = a * (1.0 - split) + b * (split * (1.0 - along)) + c * (split * along);
        let (yaw, size, chance) = (next() as f32, next() as f32, next());
        if options.clumps.is_some_and(|clumps| chance >= clumps.density(at))
            || apart.as_mut().is_some_and(|apart| !apart.take(at))
        {
            continue;
        }
        let up = if options.upright { Vec3::Y } else { (b - a).cross(c - a).normalize_or(Vec3::Y) };
        let rotation = Quat::from_rotation_arc(Vec3::Y, up) * Quat::from_rotation_y(yaw * std::f32::consts::TAU);
        let [small, large] = options.scale;
        let scale = Vec3::splat(small + (large - small) * size);
        places.push(Mat4::from_scale_rotation_translation(scale, rotation, at));
    }
    Ok(places)
}

impl Clumps {
    fn density(self, at: Vec3) -> f64 {
        let at = at / self.scale;
        0.5 + 4.0 * noise3d(f64::from(at.x), f64::from(at.y), f64::from(at.z), self.seed)
    }
}

struct Apart {
    distance: f32,
    cells: FxHashMap<[i32; 3], Vec<Vec3>>,
}

impl Apart {
    fn new(distance: f32) -> Self {
        Self { distance, cells: FxHashMap::default() }
    }

    fn take(&mut self, at: Vec3) -> bool {
        let cell = (at / self.distance).floor().as_ivec3();
        let near = (0..27).any(|neighbour| {
            let step = glam::IVec3::new(neighbour % 3, neighbour / 3 % 3, neighbour / 9) - 1;
            self.cells
                .get(&cell.saturating_add(step).to_array())
                .is_some_and(|held| held.iter().any(|other| other.distance(at) < self.distance))
        });
        if !near {
            self.cells.entry(cell.to_array()).or_default().push(at);
        }
        !near
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::primitive;

    fn cube() -> Vec<[Vec3; 3]> {
        triangles(&primitive("box", &[2.0, 2.0, 2.0]).expect("a box"), Mat4::IDENTITY).collect()
    }

    fn options(count: usize) -> ScatterOptions {
        ScatterOptions { count, seed: 7, distance: None, clumps: None, upright: false, scale: [1.0, 1.0] }
    }

    fn place(matrix: &Mat4) -> Vec3 {
        matrix.w_axis.truncate()
    }

    fn run(options: ScatterOptions) -> Vec<Mat4> {
        scatter(&cube(), &options).expect("scatters")
    }

    #[test]
    fn a_seed_fixes_the_places_and_a_larger_count_keeps_them() {
        let (few, many) = (run(options(100)), run(options(200)));
        assert_eq!((few.len(), many.len()), (100, 200));
        assert_eq!(few, many[..100]);
        assert_eq!(few, run(options(100)));
        assert_ne!(few, run(ScatterOptions { seed: 8, ..options(100) }));
    }

    #[test]
    fn places_cover_every_face_of_the_surface_by_area() {
        let mut faces = [0; 6];
        for matrix in run(options(600)) {
            let at = place(&matrix);
            assert!((at.abs().max_element() - 1.0).abs() < 1e-5, "off the box: {at}");
            let axis = at.abs().max_position();
            faces[axis * 2 + usize::from(at[axis] > 0.0)] += 1;
            let up = matrix.y_axis.truncate();
            assert!(up[axis] * at[axis].signum() > 0.999, "up {up} is not the normal at {at}");
        }
        assert!(faces.iter().all(|&count| count > 60), "uneven faces {faces:?}");
    }

    #[test]
    fn upright_keeps_y_up_and_scale_stays_in_range() {
        let made = run(ScatterOptions { upright: true, scale: [0.5, 2.0], ..options(100) });
        let sizes: Vec<f32> = made.iter().map(|matrix| matrix.y_axis.truncate().length()).collect();
        assert!(made.iter().zip(&sizes).all(|(matrix, size)| (matrix.y_axis.y - size).abs() < 1e-5));
        assert!(sizes.iter().all(|size| (0.5..=2.0).contains(size)));
        assert!(sizes.iter().any(|size| *size < 0.8) && sizes.iter().any(|size| *size > 1.7), "{sizes:?}");
    }

    #[test]
    fn distance_keeps_places_apart_and_stops_when_the_surface_is_full() {
        let apart = run(ScatterOptions { distance: Some(0.5), ..options(10_000) });
        assert!((30..400).contains(&apart.len()), "{}", apart.len());
        for (index, a) in apart.iter().enumerate() {
            assert!(apart[index + 1..].iter().all(|b| place(a).distance(place(b)) >= 0.5));
        }
        assert_eq!(run(ScatterOptions { distance: Some(0.5), ..options(20) }), apart[..20]);
    }

    #[test]
    fn clumps_leave_parts_of_the_surface_bare() {
        let cells = |made: Vec<Mat4>| {
            let cells: std::collections::BTreeSet<[i32; 3]> =
                made.iter().map(|matrix| (place(matrix) * 4.0).floor().as_ivec3().to_array()).collect();
            cells.len()
        };
        let clumps = Clumps { scale: 0.7, seed: 3 };
        let made = run(ScatterOptions { clumps: Some(clumps), ..options(2000) });
        assert_eq!(made.len(), 2000);
        let (clumped, even) = (cells(made), cells(run(options(2000))));
        assert!(clumped * 10 < even * 8, "{clumped} cells against {even}");
    }

    #[test]
    fn a_surface_without_area_is_an_error() {
        let flat = [[Vec3::ZERO, Vec3::X, Vec3::X * 2.0]];
        let error = scatter(&flat, &options(1)).expect_err("no area");
        assert_eq!(error.message(), "the source has no surface to scatter on");
    }
}
