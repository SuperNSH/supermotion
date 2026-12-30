use std::cmp::Ordering;
use std::f32::consts::FRAC_PI_2;

use glam::{Vec2, Vec3};
use i_triangle::float::triangulator::Triangulator;
use i_triangle::i_overlay::core::{fill_rule::FillRule, solver::Solver};
use i_triangle::int::validation::Validation;

use crate::error::{Error, Result};
use crate::scene::Mesh;

const SMOOTH_COS: f32 = 0.82;
const SNAP: f32 = 1e-5;

pub fn extrusion(contours: &[Vec<Vec2>], depth: f32) -> Result<Mesh> {
    extrusion_beveled(contours, depth, 0.0, 0)
}

pub fn extrusion_beveled(contours: &[Vec<Vec2>], depth: f32, bevel_size: f32, bevel_segments: u32) -> Result<Mesh> {
    if !(depth.is_finite() && depth > 0.0) {
        return Err(Error::new(format!("an extrusion needs a depth above 0, not {depth}")));
    }
    if !(bevel_size.is_finite() && bevel_size >= 0.0) {
        return Err(Error::new(format!("an extrusion bevelSize must be 0 or more, not {bevel_size}")));
    }
    if bevel_segments > 32 {
        return Err(Error::new(format!("an extrusion bevelSegments must be from 0 to 32, not {bevel_segments}")));
    }
    let mut loops: Vec<Vec<Vec2>> = Vec::new();
    for contour in contours {
        if contour.iter().any(|point| !point.is_finite()) {
            return Err(Error::new("an extrusion has a point that is not finite"));
        }
        let mut points: Vec<Vec2> = Vec::with_capacity(contour.len());
        for &point in contour {
            if points.last().is_none_or(|prev| prev.distance_squared(point) > 1e-10) {
                points.push(point);
            }
        }
        while points.len() > 1
            && points.first().zip(points.last()).is_some_and(|(a, b)| a.distance_squared(*b) <= 1e-10)
        {
            points.pop();
        }
        if points.len() >= 3 {
            loops.push(points);
        }
    }
    if loops.is_empty() {
        return Err(Error::new("an extrusion needs at least one contour of three or more points"));
    }
    let bounds: Vec<(Vec2, Vec2)> = loops
        .iter()
        .map(|polygon| polygon.iter().fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(lo, hi), &p| (lo.min(p), hi.max(p))))
        .collect();
    let in_bounds = |p: Vec2, (lo, hi): (Vec2, Vec2)| p.x >= lo.x && p.x <= hi.x && p.y >= lo.y && p.y <= hi.y;
    let depths: Vec<usize> = (0..loops.len())
        .map(|index| {
            let start = loops[index][0];
            loops
                .iter()
                .enumerate()
                .filter(|&(other, polygon)| {
                    other != index && in_bounds(start, bounds[other]) && contains(polygon, start)
                })
                .count()
        })
        .collect();
    for (polygon, &nested) in loops.iter_mut().zip(&depths) {
        let solid = nested % 2 == 0;
        if (signed_area(polygon) > 0.0) != solid {
            polygon.reverse();
        }
    }
    let total_edges: usize = loops.iter().map(Vec::len).sum();
    let beveled = bevel_size > 0.0 && bevel_segments > 0;
    let ring_quads = if beveled { (bevel_segments as usize + 1) * 2 - 1 } else { 1 };
    let cap_tris = cover_components(&loops, &bounds, &depths);
    let wall_quads = total_edges * ring_quads;
    let cap_verts = cap_tris.len() * 6;
    let total_verts = wall_quads * 4 + cap_verts;
    let total_indices = wall_quads * 6 + cap_verts;
    let mut mesh = Mesh {
        positions: Vec::with_capacity(total_verts),
        normals: Vec::with_capacity(total_verts),
        uvs: Vec::with_capacity(total_verts),
        uvs1: Vec::new(),
        colors: Vec::new(),
        indices: Vec::with_capacity(total_indices),
        laid_on: Vec::new(),
    };
    if !beveled {
        for polygon in &loops {
            let count = polygon.len();
            for index in 0..count {
                let a = polygon[index];
                let b = polygon[(index + 1) % count];
                let before = polygon[(index + count - 1) % count];
                let after = polygon[(index + 2) % count];
                let normal = edge_normal(a, b);
                let at_a = blend_normal(normal, edge_normal(before, a));
                let at_b = blend_normal(normal, edge_normal(b, after));
                let corners = [a.extend(depth), b.extend(depth), b.extend(0.0), a.extend(0.0)];
                let normals = [at_a.extend(0.0), at_b.extend(0.0), at_b.extend(0.0), at_a.extend(0.0)];
                let facing = normal.extend(0.0);
                quad(&mut mesh, corners, normals, facing);
            }
        }
        for [a, b, c] in cap_tris {
            triangle(&mut mesh, [a.extend(depth), b.extend(depth), c.extend(depth)], [Vec3::Z; 3], Vec3::Z);
            triangle(&mut mesh, [a.extend(0.0), b.extend(0.0), c.extend(0.0)], [Vec3::NEG_Z; 3], Vec3::NEG_Z);
        }
    } else {
        let mut rings: Vec<(f32, f32, f32, f32)> = Vec::with_capacity((bevel_segments as usize + 1) * 2);
        for s in 0..=bevel_segments {
            let angle = s as f32 / bevel_segments as f32 * FRAC_PI_2;
            let (sin, cos) = if s == bevel_segments { (1.0, 0.0) } else { angle.sin_cos() };
            rings.push((bevel_size * sin, depth + bevel_size * cos, sin, cos));
        }
        for s in 0..=bevel_segments {
            let angle = s as f32 / bevel_segments as f32 * FRAC_PI_2;
            let (sin, cos) = if s == bevel_segments { (1.0, 0.0) } else { angle.sin_cos() };
            rings.push((bevel_size * cos, -bevel_size * sin, cos, -sin));
        }
        for polygon in &loops {
            let count = polygon.len();
            let miters: Vec<Vec2> = (0..count)
                .map(|index| {
                    let prev = polygon[(index + count - 1) % count];
                    let curr = polygon[index];
                    let next = polygon[(index + 1) % count];
                    miter_offset(edge_normal(prev, curr), edge_normal(curr, next))
                })
                .collect();
            for index in 0..count {
                let next_idx = (index + 1) % count;
                let a = polygon[index];
                let b = polygon[next_idx];
                let before = polygon[(index + count - 1) % count];
                let after = polygon[(index + 2) % count];
                let normal = edge_normal(a, b);
                let at_a = blend_normal(normal, edge_normal(before, a));
                let at_b = blend_normal(normal, edge_normal(b, after));
                let ma = miters[index];
                let mb = miters[next_idx];
                for pair in rings.windows(2) {
                    let (off0, z0, nr0, nz0) = pair[0];
                    let (off1, z1, nr1, nz1) = pair[1];
                    let p00 = (a + ma * off0).extend(z0);
                    let p10 = (b + mb * off0).extend(z0);
                    let p11 = (b + mb * off1).extend(z1);
                    let p01 = (a + ma * off1).extend(z1);
                    let n00 = (at_a * nr0).extend(nz0).normalize_or(Vec3::Z);
                    let n10 = (at_b * nr0).extend(nz0).normalize_or(Vec3::Z);
                    let n11 = (at_b * nr1).extend(nz1).normalize_or(Vec3::Z);
                    let n01 = (at_a * nr1).extend(nz1).normalize_or(Vec3::Z);
                    let facing =
                        (normal * ((nr0 + nr1) * 0.5)).extend((nz0 + nz1) * 0.5).normalize_or(normal.extend(0.0));
                    quad(&mut mesh, [p00, p10, p11, p01], [n00, n10, n11, n01], facing);
                }
            }
        }
        let z_front = depth + bevel_size;
        let z_back = -bevel_size;
        for [a, b, c] in cap_tris {
            triangle(&mut mesh, [a.extend(z_front), b.extend(z_front), c.extend(z_front)], [Vec3::Z; 3], Vec3::Z);
            triangle(&mut mesh, [a.extend(z_back), b.extend(z_back), c.extend(z_back)], [Vec3::NEG_Z; 3], Vec3::NEG_Z);
        }
    }
    mesh.check()?;
    Ok(mesh)
}

fn miter_offset(n0: Vec2, n1: Vec2) -> Vec2 {
    let bisector = n0 + n1;
    if bisector.length_squared() > 1e-8 {
        let dir = bisector.normalize();
        dir / dir.dot(n0).max(0.5)
    } else {
        n0
    }
}

fn quad(mesh: &mut Mesh, corners: [Vec3; 4], normals: [Vec3; 4], facing: Vec3) {
    let base = mesh.positions.len() as u32;
    for index in 0..4 {
        mesh.positions.push(corners[index]);
        mesh.normals.push(normals[index]);
        mesh.uvs.push(Vec2::ZERO);
    }
    let t0 = (corners[1] - corners[0]).cross(corners[2] - corners[0]);
    if t0.dot(facing) < 0.0 {
        mesh.indices.extend([base, base + 2, base + 1]);
    } else {
        mesh.indices.extend([base, base + 1, base + 2]);
    }
    let t1 = (corners[2] - corners[0]).cross(corners[3] - corners[0]);
    if t1.dot(facing) < 0.0 {
        mesh.indices.extend([base, base + 3, base + 2]);
    } else {
        mesh.indices.extend([base, base + 2, base + 3]);
    }
}

fn triangle(mesh: &mut Mesh, corners: [Vec3; 3], normals: [Vec3; 3], facing: Vec3) {
    let turns = (corners[1] - corners[0]).cross(corners[2] - corners[0]);
    let order = if turns.dot(facing) < 0.0 { [0, 2, 1] } else { [0, 1, 2] };
    let base = mesh.positions.len() as u32;
    for index in order {
        mesh.positions.push(corners[index]);
        mesh.normals.push(normals[index]);
        mesh.uvs.push(Vec2::ZERO);
    }
    mesh.indices.extend([base, base + 1, base + 2]);
}

fn edge_normal(a: Vec2, b: Vec2) -> Vec2 {
    let direction = b - a;
    Vec2::new(direction.y, -direction.x).normalize_or_zero()
}

fn blend_normal(this: Vec2, other: Vec2) -> Vec2 {
    if this.dot(other) >= SMOOTH_COS { (this + other).normalize_or(this) } else { this }
}

fn cover_components(loops: &[Vec<Vec2>], bounds: &[(Vec2, Vec2)], depths: &[usize]) -> Vec<[Vec2; 3]> {
    let in_bounds = |p: Vec2, (lo, hi): (Vec2, Vec2)| p.x >= lo.x && p.x <= hi.x && p.y >= lo.y && p.y <= hi.y;
    let mut components: Vec<Vec<usize>> = Vec::new();
    let mut solid_indices: Vec<usize> = Vec::new();
    for (i, &depth) in depths.iter().enumerate() {
        if depth % 2 == 0 {
            solid_indices.push(i);
            components.push(vec![i]);
        }
    }
    for (hole_idx, &hole_depth) in depths.iter().enumerate() {
        if hole_depth % 2 == 1 {
            let probe = loops[hole_idx][0];
            let owner = solid_indices.iter().enumerate().find(|&(_, &solid_idx)| {
                depths[solid_idx] + 1 == hole_depth
                    && in_bounds(probe, bounds[solid_idx])
                    && contains(&loops[solid_idx], probe)
            });
            if let Some((comp_idx, _)) = owner {
                components[comp_idx].push(hole_idx);
            } else {
                components.push(vec![hole_idx]);
            }
        }
    }
    let mut triangulator =
        Triangulator::<u32>::new(256, Validation::with_fill_rule(FillRule::EvenOdd), Solver::default());
    let mut triangles = Vec::new();
    let mut group: Vec<&[Vec2]> = Vec::new();
    for indices in components {
        group.clear();
        group.extend(indices.into_iter().map(|i| loops[i].as_slice()));
        cover_group(&mut triangulator, &group, &mut triangles);
    }
    triangles
}

fn cover_group(triangulator: &mut Triangulator<u32>, loops: &[&[Vec2]], triangles: &mut Vec<[Vec2; 3]>) {
    let contours: Vec<Vec<[f32; 2]>> =
        loops.iter().map(|polygon| polygon.iter().map(Vec2::to_array).collect()).collect();
    let flat = triangulator.triangulate(&contours);
    let mut originals: Vec<Vec2> = loops.iter().flat_map(|polygon| polygon.iter().copied()).collect();
    originals.sort_by(|a, b| a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y)));
    originals.dedup();
    // why: i_triangle works on an integer grid, so its output points drift slightly off the input vertices.
    let points: Vec<Vec2> =
        flat.points.iter().map(|&point| snap_to_originals(Vec2::from_array(point), &originals)).collect();
    triangles.extend(
        flat.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|ids| ids.map(|id| points[id as usize]))
            .filter(|&[a, b, c]| a != b && b != c && c != a),
    );
}

fn snap_order(&(da, a): &(f32, Vec2), &(db, b): &(f32, Vec2)) -> Ordering {
    da.total_cmp(&db).then_with(|| a.x.total_cmp(&b.x)).then_with(|| a.y.total_cmp(&b.y))
}

fn snap_to_originals(at: Vec2, originals: &[Vec2]) -> Vec2 {
    let reach = 2.0 * SNAP * at.length().max(1.0);
    let lo = at.x - reach;
    let hi = at.x + reach;
    let first = originals.partition_point(|p| p.x < lo);
    originals[first..]
        .iter()
        .take_while(|p| p.x <= hi)
        .copied()
        .filter_map(|near| {
            let distance = near.distance(at);
            (distance <= SNAP * near.length().max(1.0)).then_some((distance, near))
        })
        .min_by(snap_order)
        .map_or(at, |(_, near)| near)
}

fn signed_area(polygon: &[Vec2]) -> f32 {
    polygon.iter().zip(polygon.iter().cycle().skip(1)).map(|(a, b)| a.x * b.y - b.x * a.y).sum::<f32>() / 2.0
}

fn contains(polygon: &[Vec2], point: Vec2) -> bool {
    let mut inside = false;
    let mut previous = polygon[polygon.len() - 1];
    for &current in polygon {
        if (current.y > point.y) != (previous.y > point.y)
            && point.x < (previous.x - current.x) * (point.y - current.y) / (previous.y - current.y) + current.x
        {
            inside = !inside;
        }
        previous = current;
    }
    inside
}

#[cfg(test)]
mod tests {
    use glam::{Vec2, Vec3};

    use super::{SNAP, extrusion, extrusion_beveled, snap_order, snap_to_originals};
    use crate::scene::Mesh;
    use crate::slice::{Fill, Tool, cut};

    fn square(low: f32, high: f32) -> Vec<Vec2> {
        vec![Vec2::new(low, low), Vec2::new(high, low), Vec2::new(high, high), Vec2::new(low, high)]
    }

    fn cap_area(mesh: &Mesh, z: f32) -> f32 {
        mesh.indices
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|tri| tri.iter().all(|&index| mesh.positions[index as usize].z == z))
            .map(|tri| {
                let [a, b, c] = [tri[0], tri[1], tri[2]].map(|index| mesh.positions[index as usize]);
                (b - a).cross(c - a).length() / 2.0
            })
            .sum()
    }

    #[test]
    fn a_square_is_two_caps_and_four_walls() {
        let mesh = extrusion(&[square(0.0, 1.0)], 0.5).expect("a square extrudes");
        assert_eq!(mesh.triangle_count(), 12);
        assert!((cap_area(&mesh, 0.5) - 1.0).abs() < 1e-5);
        assert!((cap_area(&mesh, 0.0) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn every_edge_of_a_solid_is_shared_by_two_faces() {
        let ell = [[0.0, 0.0], [2.0, 0.0], [2.0, 1.6], [1.0, 1.6], [1.0, 2.0], [0.0, 2.0]].map(Vec2::from).to_vec();
        let round = |radius: f32, turns: usize| -> Vec<Vec2> {
            (0..turns)
                .map(|at| Vec2::from_angle(at as f32 * std::f32::consts::TAU / turns as f32 + 0.1) * radius)
                .collect()
        };
        for contours in [vec![ell], vec![round(1.0, 24)], vec![round(2.0, 31), round(1.0, 17)]] {
            for bevel in [0.0, 0.1] {
                let mesh = extrusion_beveled(&contours, 0.5, bevel, 2).expect("extrudes");
                let key = |index: u32| mesh.positions[index as usize].to_array().map(|v| (v * 1e4).round() as i64);
                let mut open = std::collections::BTreeMap::new();
                for [a, b, c] in mesh.indices.as_chunks::<3>().0 {
                    for (from, to) in [(a, b), (b, c), (c, a)].map(|(from, to)| (key(*from), key(*to))) {
                        *open.entry((from.min(to), from.max(to))).or_insert(0) += if from < to { 1 } else { -1 };
                    }
                }
                assert!(
                    open.values().all(|&faces| faces == 0),
                    "bevel {bevel}: {} open edges",
                    open.values().filter(|n| **n != 0).count()
                );
            }
        }
    }

    #[test]
    fn a_hole_is_left_open() {
        let mesh = extrusion(&[square(0.0, 4.0), square(1.0, 3.0)], 0.5).expect("a ring extrudes");
        assert!((cap_area(&mesh, 0.5) - 12.0).abs() < 1e-4, "16 less the hole's 4");
    }

    #[test]
    fn a_hole_listed_in_either_order_is_the_same_solid() {
        let outer_first = extrusion(&[square(0.0, 4.0), square(1.0, 3.0)], 0.5).expect("a ring extrudes");
        let mut hole = square(1.0, 3.0);
        hole.reverse();
        let mut outer = square(0.0, 4.0);
        outer.reverse();
        let reversed = extrusion(&[hole, outer], 0.5).expect("a ring extrudes");
        assert!((cap_area(&reversed, 0.5) - cap_area(&outer_first, 0.5)).abs() < 1e-4);
    }

    #[test]
    fn a_concave_outline_fills_its_corner() {
        let l_shape = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(2.0, 0.0),
            Vec2::new(2.0, 1.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(1.0, 2.0),
            Vec2::new(0.0, 2.0),
        ];
        let mesh = extrusion(&[l_shape], 1.0).expect("an L extrudes");
        assert!((cap_area(&mesh, 1.0) - 3.0).abs() < 1e-5);
    }

    #[test]
    fn walls_face_out_of_the_solid_and_into_the_hole() {
        let mesh = extrusion(&[square(0.0, 4.0), square(1.0, 3.0)], 0.5).expect("a ring extrudes");
        let wall_normals = |x: f32| -> Vec<f32> {
            mesh.indices
                .as_chunks::<3>()
                .0
                .iter()
                .filter(|tri| tri.iter().all(|&index| mesh.positions[index as usize].x == x))
                .flat_map(|tri| tri.iter().map(|&index| mesh.normals[index as usize].x).collect::<Vec<_>>())
                .collect()
        };
        assert!(wall_normals(0.0).iter().all(|&x| x < -0.5), "the outer wall faces out");
        assert!(wall_normals(1.0).iter().all(|&x| x > 0.5), "the hole's wall faces into the hole");
    }

    #[test]
    fn bad_input_is_named() {
        assert!(extrusion(&[square(0.0, 1.0)], 0.0).is_err());
        assert!(extrusion(&[], 1.0).is_err());
        assert!(extrusion(&[vec![Vec2::new(f32::NAN, 0.0), Vec2::X, Vec2::Y]], 1.0).is_err());
    }

    #[test]
    fn beveled_extrusion_matches_plain_at_zero_and_adds_bevel_rings() {
        let plain = extrusion(&[square(0.0, 1.0)], 0.5).expect("plain");
        let zero_bevel = super::extrusion_beveled(&[square(0.0, 1.0)], 0.5, 0.0, 0).expect("zero bevel");
        assert_eq!(plain, zero_bevel);
        let beveled = super::extrusion_beveled(&[square(0.0, 1.0)], 0.5, 0.1, 3).expect("beveled");
        assert!(beveled.triangle_count() > plain.triangle_count());
        assert!((cap_area(&beveled, 0.6) - 1.0).abs() < 1e-4);
        assert!((cap_area(&beveled, -0.1) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn cutting_an_extruded_l_fills_the_section_without_close() {
        let l_shape = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(2.0, 0.0),
            Vec2::new(2.0, 1.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(1.0, 2.0),
            Vec2::new(0.0, 2.0),
        ];
        let tool = Tool { planes: vec![Vec3::Z.extend(-0.25)], keep: true };
        let fill = Fill { thickness: 0.0, close: false, repeats: Vec3::ONE };
        for bevel in [0.0, 0.1] {
            let mesh = extrusion_beveled(std::slice::from_ref(&l_shape), 0.5, bevel, 2).expect("an L extrudes");
            let result = cut(&[&mesh], std::slice::from_ref(&tool), Some(&fill));
            let caps = &result.caps;
            assert!(caps.triangle_count() > 0, "bevel {bevel}: cut should produce filled caps");
            let faces = caps.indices.as_chunks::<3>().0;
            let area: f32 = faces
                .iter()
                .map(|tri| {
                    let [a, b, c] = tri.map(|index| caps.positions[index as usize]);
                    (b - a).cross(c - a).length() / 2.0
                })
                .sum();
            if bevel == 0.0 {
                assert!((area - 3.0).abs() < 1e-4, "expected cap area 3.0, got {area}");
            } else {
                assert!(area > 3.0, "bevel {bevel}: expected expanded cap area > 3.0, got {area}");
            }
        }
    }

    #[test]
    fn snap_to_originals_matches_brute_force_and_breaks_ties_deterministically() {
        let step = 2.0_f32.powi(-18);
        let mut originals = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(1.0 + 2.0 * step, 0.0),
            Vec2::new(1_000_000.0, 0.0),
            Vec2::new(1_000_000.0 + 9.5, 0.0),
            Vec2::new(-5.0, 3.0),
            Vec2::new(5.0, 3.0),
        ];
        originals.sort_by(|a, b| a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y)));
        originals.dedup();
        let brute = |at: Vec2| -> Vec2 {
            originals
                .iter()
                .copied()
                .filter_map(|near| {
                    let distance = near.distance(at);
                    (distance <= SNAP * near.length().max(1.0)).then_some((distance, near))
                })
                .min_by(snap_order)
                .map_or(at, |(_, near)| near)
        };
        let probes = [
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0 + step, 0.0),
            Vec2::new(1_000_000.0 - 9.5, 0.0),
            Vec2::new(1_000_000.0 + 9.5 + 9.5, 0.0),
            Vec2::new(0.5, 0.5),
        ];
        for probe in probes {
            assert_eq!(snap_to_originals(probe, &originals), brute(probe));
        }
        assert_eq!(snap_to_originals(Vec2::new(1.0 + step, 0.0), &originals), Vec2::new(1.0, 0.0));
        assert_eq!(snap_to_originals(Vec2::new(1_000_000.0 - 9.5, 0.0), &originals), Vec2::new(1_000_000.0, 0.0));
        assert_eq!(snap_to_originals(Vec2::new(0.5, 0.5), &originals), Vec2::new(0.5, 0.5));
    }
}
