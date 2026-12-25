use glam::Vec3;

use crate::world::bounds_of;

const EDGE: f32 = 1e-6;
const LEAF: usize = 4;
const BINS: usize = 12;
const SAH_DEPTH: usize = 32;

#[derive(Clone, Copy, Debug)]
pub(super) struct Ray {
    pub(super) origin: Vec3,
    pub(super) direction: Vec3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Hit {
    pub(super) triangle: u32,
    pub(super) t: f32,
    pub(super) u: f32,
    pub(super) v: f32,
}

#[derive(Clone, Copy)]
struct Item {
    triangle: u32,
    low: Vec3,
    high: Vec3,
}

impl Item {
    fn center(&self) -> Vec3 {
        (self.low + self.high) * 0.5
    }
}

#[derive(Clone, Copy)]
struct Node {
    low: Vec3,
    high: Vec3,
    first: u32,
    count: u32,
}

impl Node {
    fn entry(&self, origin: Vec3, inverse: Vec3, near: f32, far: f32) -> Option<f32> {
        let (to_low, to_high) = ((self.low - origin) * inverse, (self.high - origin) * inverse);
        let enter = to_low.min(to_high).max_element().max(near);
        let leave = (to_low.max(to_high).min_element() * 1.000_001).min(far);
        (enter <= leave).then_some(enter)
    }
}

pub(super) struct Bvh {
    nodes: Vec<Node>,
    triangles: Vec<(u32, [Vec3; 3])>,
}

impl Bvh {
    pub(super) fn new(triangles: Vec<[Vec3; 3]>) -> Self {
        let mut items: Vec<Item> = triangles
            .iter()
            .enumerate()
            .map(|(triangle, corners)| {
                let [low, high] = bounds_of(corners);
                Item { triangle: triangle as u32, low, high }
            })
            .collect();
        let mut nodes = Vec::new();
        if !items.is_empty() {
            nodes.push(node_over(&items, 0));
            split(&mut nodes, 0, &mut items, 0, 0);
        }
        let triangles = items.iter().map(|item| (item.triangle, triangles[item.triangle as usize])).collect();
        Self { nodes, triangles }
    }

    pub(super) fn closest(&self, ray: &Ray, near: f32, far: f32) -> Option<Hit> {
        let inverse = Vec3::from_array(
            ray.direction.to_array().map(
                |axis| {
                    if axis.abs() < 1e-20 { 1e20_f32.copysign(axis) } else { axis.recip() }
                },
            ),
        );
        let mut best: Option<Hit> = None;
        let mut stack = [0u32; 2 * SAH_DEPTH + 1];
        let mut waiting = usize::from(!self.nodes.is_empty());
        while waiting > 0 {
            waiting -= 1;
            let node = &self.nodes[stack[waiting] as usize];
            let reach = best.map_or(far, |hit| hit.t);
            if node.entry(ray.origin, inverse, near, reach).is_none() {
                continue;
            }
            let first = node.first as usize;
            if node.count == 0 {
                let entry = |child: usize| self.nodes[child].entry(ray.origin, inverse, near, reach);
                let order = match (entry(first), entry(first + 1)) {
                    (Some(a), Some(b)) if a <= b => [first + 1, first],
                    _ => [first, first + 1],
                };
                for child in order {
                    stack[waiting] = child as u32;
                    waiting += 1;
                }
                continue;
            }
            for &(triangle, corners) in &self.triangles[first..first + node.count as usize] {
                let Some(hit) = intersect(ray, corners, triangle) else { continue };
                let closer = best.is_none_or(|old| hit.t < old.t || (hit.t == old.t && triangle < old.triangle));
                if hit.t > near && hit.t <= far && closer {
                    best = Some(hit);
                }
            }
        }
        best
    }
}

fn node_over(items: &[Item], first: usize) -> Node {
    let low = items.iter().fold(Vec3::splat(f32::MAX), |low, item| low.min(item.low));
    let high = items.iter().fold(Vec3::splat(f32::MIN), |high, item| high.max(item.high));
    let pad = Vec3::splat(low.abs().max(high.abs()).max_element() * 1e-6 + 1e-6);
    Node { low: low - pad, high: high + pad, first: first as u32, count: items.len() as u32 }
}

fn split(nodes: &mut Vec<Node>, node: usize, items: &mut [Item], first: usize, depth: usize) {
    if items.len() <= LEAF {
        return;
    }
    let centers = items.iter().fold([Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)], |[low, high], item| {
        [low.min(item.center()), high.max(item.center())]
    });
    let extent = centers[1] - centers[0];
    let axis = if extent.x >= extent.y && extent.x >= extent.z { 0 } else { 1 + usize::from(extent.z > extent.y) };
    let mut middle = 0;
    if depth < SAH_DEPTH && extent[axis] > 0.0 {
        let bin = |item: &Item| {
            (((item.center()[axis] - centers[0][axis]) / extent[axis] * BINS as f32) as usize).min(BINS - 1)
        };
        let boundary = cheapest_boundary(items, bin);
        for index in 0..items.len() {
            if bin(&items[index]) < boundary {
                items.swap(index, middle);
                middle += 1;
            }
        }
    }
    if middle == 0 || middle == items.len() {
        middle = items.len() / 2;
        items.select_nth_unstable_by(middle, |a, b| a.center()[axis].total_cmp(&b.center()[axis]));
    }
    let child = nodes.len();
    let (left, right) = items.split_at_mut(middle);
    nodes.push(node_over(left, first));
    nodes.push(node_over(right, first + middle));
    nodes[node].first = child as u32;
    nodes[node].count = 0;
    split(nodes, child, left, first, depth + 1);
    split(nodes, child + 1, right, first + middle, depth + 1);
}

fn cheapest_boundary(items: &[Item], bin: impl Fn(&Item) -> usize) -> usize {
    let empty = (0usize, Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    let mut bins = [empty; BINS];
    for item in items {
        let (count, low, high) = &mut bins[bin(item)];
        *count += 1;
        *low = low.min(item.low);
        *high = high.max(item.high);
    }
    let cost = |side: &[(usize, Vec3, Vec3)]| {
        let (count, low, high) =
            side.iter().fold(empty, |total, next| (total.0 + next.0, total.1.min(next.1), total.2.max(next.2)));
        if count == 0 {
            return f32::INFINITY;
        }
        let size = high - low;
        count as f32 * (size.x * size.y + size.y * size.z + size.z * size.x)
    };
    (1..BINS)
        .map(|boundary| (boundary, cost(&bins[..boundary]) + cost(&bins[boundary..])))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(0, |(boundary, _)| boundary)
}

fn intersect(ray: &Ray, [a, b, c]: [Vec3; 3], triangle: u32) -> Option<Hit> {
    let (ab, ac) = (b - a, c - a);
    let p = ray.direction.cross(ac);
    let determinant = ab.dot(p);
    if determinant.abs() < 1e-12 {
        return None;
    }
    let inverse = determinant.recip();
    let offset = ray.origin - a;
    let u = offset.dot(p) * inverse;
    let q = offset.cross(ab);
    let v = ray.direction.dot(q) * inverse;
    (u >= -EDGE && v >= -EDGE && u + v <= 1.0 + EDGE).then(|| Hit { triangle, t: ac.dot(q) * inverse, u, v })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::path::Random;

    fn point(random: &mut Random) -> Vec3 {
        Vec3::new(random.next(), random.next(), random.next()) * 2.0 - Vec3::ONE
    }

    #[test]
    fn the_tree_finds_the_same_hit_as_testing_every_triangle() {
        let mut random = Random::new(7, 0, 0);
        let mut triangles: Vec<[Vec3; 3]> = (0..2000)
            .map(|_| {
                let a = point(&mut random);
                [a, a + point(&mut random) * 0.2, a + point(&mut random) * 0.2]
            })
            .collect();
        triangles.extend((0..64).map(|_| [Vec3::ZERO, Vec3::X * 0.5, Vec3::Y * 0.5]));
        let bvh = Bvh::new(triangles.clone());
        let mut hits = 0;
        for index in 0..2000 {
            let origin = point(&mut random) * 2.0;
            let direction = match index % 8 {
                0 => Vec3::X,
                1 => Vec3::NEG_Z,
                _ => (point(&mut random) - origin).normalize_or(Vec3::X),
            };
            let ray = Ray { origin, direction };
            let nearest = triangles
                .iter()
                .enumerate()
                .filter_map(|(index, &corners)| intersect(&ray, corners, index as u32))
                .filter(|hit| hit.t > 0.0)
                .min_by(|a, b| a.t.total_cmp(&b.t).then(a.triangle.cmp(&b.triangle)));
            assert_eq!(bvh.closest(&ray, 0.0, f32::INFINITY), nearest, "ray {index}");
            hits += u32::from(nearest.is_some());
        }
        assert!(hits > 500, "the rays must hit something for the test to mean anything: {hits}");
    }
}
