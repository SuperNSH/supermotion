use glam::Vec3;

use crate::world::bounds_of;

const EDGE: f32 = 1e-6;
const LEAF: usize = 4;
const BINS: usize = 12;
const SAH_DEPTH: usize = 32;
const STACK_SIZE: usize = 128;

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
    center: Vec3,
}

#[derive(Clone, Copy)]
pub(crate) struct Node {
    pub(crate) low: Vec3,
    pub(crate) high: Vec3,
    pub(crate) first: u32,
    pub(crate) count: u32,
}

impl Node {
    fn entry(&self, origin: Vec3, inverse: Vec3, near: f32, far: f32) -> Option<f32> {
        let (to_low, to_high) = ((self.low - origin) * inverse, (self.high - origin) * inverse);
        let enter = to_low.min(to_high).max_element().max(near);
        let leave = (to_low.max(to_high).min_element() * 1.000_001).min(far);
        (enter <= leave).then_some(enter)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Tri {
    pub(crate) a: Vec3,
    pub(crate) ab: Vec3,
    pub(crate) ac: Vec3,
    pub(crate) id: u32,
}

pub(crate) struct Bvh {
    nodes: Vec<Node>,
    triangles: Vec<Tri>,
}

fn ray_inverse(direction: Vec3) -> Vec3 {
    Vec3::from_array(
        direction.to_array().map(|axis| if axis.abs() < 1e-20 { 1e20_f32.copysign(axis) } else { axis.recip() }),
    )
}

impl Bvh {
    pub(crate) fn new(triangles: Vec<[Vec3; 3]>) -> Self {
        let mut items: Vec<Item> = triangles
            .iter()
            .enumerate()
            .map(|(triangle, corners)| {
                let [low, high] = bounds_of(corners);
                Item { triangle: triangle as u32, low, high, center: (low + high) * 0.5 }
            })
            .collect();
        let mut nodes = Vec::new();
        if !items.is_empty() {
            nodes.push(node_over(&items, 0));
            nodes.push(Node { low: Vec3::ZERO, high: Vec3::ZERO, first: 0, count: 0 });
            split(&mut nodes, 0, &mut items, 0, 0);
        }
        let triangles = items
            .iter()
            .map(|item| {
                let [a, b, c] = triangles[item.triangle as usize];
                Tri { a, ab: b - a, ac: c - a, id: item.triangle }
            })
            .collect();
        Self { nodes, triangles }
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn triangles(&self) -> &[Tri] {
        &self.triangles
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn max_depth(&self) -> usize {
        if self.nodes.is_empty() {
            return 0;
        }
        let mut stack = vec![(0usize, 1usize)];
        let mut deepest = 0usize;
        while let Some((index, depth)) = stack.pop() {
            deepest = deepest.max(depth);
            let node = &self.nodes[index];
            if node.count == 0 {
                let first = node.first as usize;
                stack.push((first, depth + 1));
                stack.push((first + 1, depth + 1));
            }
        }
        deepest
    }

    pub(super) fn closest(&self, ray: &Ray, near: f32, far: f32) -> Option<Hit> {
        if self.nodes.is_empty() {
            return None;
        }
        let inverse = ray_inverse(ray.direction);
        let mut best: Option<Hit> = None;
        let mut best_t = far;
        self.nodes[0].entry(ray.origin, inverse, near, best_t)?;
        let mut stack = [(0u32, 0.0f32); STACK_SIZE];
        let mut waiting = 0usize;
        let mut cur = 0usize;
        loop {
            let node = &self.nodes[cur];
            let first = node.first as usize;
            if node.count == 0 {
                let left = self.nodes[first].entry(ray.origin, inverse, near, best_t);
                let right = self.nodes[first + 1].entry(ray.origin, inverse, near, best_t);
                match (left, right) {
                    (Some(a), Some(b)) if a <= b => {
                        stack[waiting] = ((first + 1) as u32, b);
                        waiting += 1;
                        cur = first;
                        continue;
                    }
                    (Some(a), Some(_)) => {
                        stack[waiting] = (first as u32, a);
                        waiting += 1;
                        cur = first + 1;
                        continue;
                    }
                    (Some(_), None) => {
                        cur = first;
                        continue;
                    }
                    (None, Some(_)) => {
                        cur = first + 1;
                        continue;
                    }
                    (None, None) => {}
                }
            } else {
                for tri in &self.triangles[first..first + node.count as usize] {
                    let Some(hit) = intersect_tri(ray, tri) else { continue };
                    let closer =
                        best.is_none_or(|old| hit.t < old.t || (hit.t == old.t && hit.triangle < old.triangle));
                    if hit.t > near && hit.t <= best_t && closer {
                        best = Some(hit);
                        best_t = hit.t;
                    }
                }
            }
            loop {
                if waiting == 0 {
                    return best;
                }
                waiting -= 1;
                let (idx, t) = stack[waiting];
                if t <= best_t {
                    cur = idx as usize;
                    break;
                }
            }
        }
    }

    pub(super) fn any_hit(&self, ray: &Ray, near: f32, far: f32) -> bool {
        self.any_hit_matching(ray, near, far, |_| true)
    }

    pub(super) fn any_hit_matching(
        &self,
        ray: &Ray,
        near: f32,
        far: f32,
        mut predicate: impl FnMut(u32) -> bool,
    ) -> bool {
        if self.nodes.is_empty() {
            return false;
        }
        let inverse = ray_inverse(ray.direction);
        if self.nodes[0].entry(ray.origin, inverse, near, far).is_none() {
            return false;
        }
        let mut stack = [0u32; STACK_SIZE];
        let mut waiting = 0usize;
        let mut cur = 0usize;
        loop {
            let node = &self.nodes[cur];
            let first = node.first as usize;
            if node.count == 0 {
                let left = self.nodes[first].entry(ray.origin, inverse, near, far).is_some();
                let right = self.nodes[first + 1].entry(ray.origin, inverse, near, far).is_some();
                match (left, right) {
                    (true, true) => {
                        stack[waiting] = (first + 1) as u32;
                        waiting += 1;
                        cur = first;
                        continue;
                    }
                    (true, false) => {
                        cur = first;
                        continue;
                    }
                    (false, true) => {
                        cur = first + 1;
                        continue;
                    }
                    (false, false) => {}
                }
            } else {
                for tri in &self.triangles[first..first + node.count as usize] {
                    if let Some(hit) = intersect_tri(ray, tri)
                        && hit.t > near
                        && hit.t <= far
                        && predicate(hit.triangle)
                    {
                        return true;
                    }
                }
            }
            if waiting == 0 {
                return false;
            }
            waiting -= 1;
            cur = stack[waiting] as usize;
        }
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
        [low.min(item.center), high.max(item.center)]
    });
    let extent = centers[1] - centers[0];
    let mut middle = 0;
    if depth < SAH_DEPTH
        && let Some((axis, boundary)) = cheapest_split(items, centers)
    {
        let origin = centers[0][axis];
        let span = extent[axis];
        for index in 0..items.len() {
            let bin = (((items[index].center[axis] - origin) / span * BINS as f32) as usize).min(BINS - 1);
            if bin < boundary {
                items.swap(index, middle);
                middle += 1;
            }
        }
    }
    if middle == 0 || middle == items.len() {
        let axis = if extent.x >= extent.y && extent.x >= extent.z { 0 } else { 1 + usize::from(extent.z > extent.y) };
        middle = items.len() / 2;
        items.select_nth_unstable_by(middle, |a, b| a.center[axis].total_cmp(&b.center[axis]));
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

fn cheapest_split(items: &[Item], centers: [Vec3; 2]) -> Option<(usize, usize)> {
    let extent = centers[1] - centers[0];
    let empty = (0usize, Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    let mut best_cost = f32::INFINITY;
    let mut best = None;
    for axis in 0..3 {
        let span = extent[axis];
        if span <= 0.0 {
            continue;
        }
        let origin = centers[0][axis];
        let mut bins = [empty; BINS];
        for item in items {
            let index = (((item.center[axis] - origin) / span * BINS as f32) as usize).min(BINS - 1);
            let (count, low, high) = &mut bins[index];
            *count += 1;
            *low = low.min(item.low);
            *high = high.max(item.high);
        }
        let mut left_area = [0.0f32; BINS - 1];
        let mut left_count = [0usize; BINS - 1];
        let (mut count, mut low, mut high) = empty;
        for index in 0..BINS - 1 {
            let (c, l, h) = bins[index];
            count += c;
            low = low.min(l);
            high = high.max(h);
            left_count[index] = count;
            left_area[index] = if count == 0 {
                f32::INFINITY
            } else {
                let size = high - low;
                count as f32 * (size.x * size.y + size.y * size.z + size.z * size.x)
            };
        }
        let (mut count, mut low, mut high) = empty;
        for index in (1..BINS).rev() {
            let (c, l, h) = bins[index];
            count += c;
            low = low.min(l);
            high = high.max(h);
            if count == 0 || left_count[index - 1] == 0 {
                continue;
            }
            let size = high - low;
            let right_area = count as f32 * (size.x * size.y + size.y * size.z + size.z * size.x);
            let total = left_area[index - 1] + right_area;
            if total < best_cost {
                best_cost = total;
                best = Some((axis, index));
            }
        }
    }
    best
}

fn intersect_tri(ray: &Ray, tri: &Tri) -> Option<Hit> {
    let p = ray.direction.cross(tri.ac);
    let determinant = tri.ab.dot(p);
    let abs_det = determinant.abs();
    if abs_det < 1e-12 {
        return None;
    }
    let offset = ray.origin - tri.a;
    let u_det = offset.dot(p);
    let margin = 3.0 * EDGE * abs_det;
    if determinant > 0.0 {
        if u_det < -margin || u_det > abs_det + margin {
            return None;
        }
    } else if u_det > margin || u_det < -abs_det - margin {
        return None;
    }
    let inverse = determinant.recip();
    let u = u_det * inverse;
    if !(-EDGE..=1.0 + 2.0 * EDGE).contains(&u) {
        return None;
    }
    let q = offset.cross(tri.ab);
    let v = ray.direction.dot(q) * inverse;
    (v >= -EDGE && u + v <= 1.0 + EDGE).then(|| Hit { triangle: tri.id, t: tri.ac.dot(q) * inverse, u, v })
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
                .filter_map(|(index, &[a, b, c])| {
                    intersect_tri(&ray, &Tri { a, ab: b - a, ac: c - a, id: index as u32 })
                })
                .filter(|hit| hit.t > 0.0)
                .min_by(|a, b| a.t.total_cmp(&b.t).then(a.triangle.cmp(&b.triangle)));
            assert_eq!(bvh.closest(&ray, 0.0, f32::INFINITY), nearest, "ray {index}");
            assert_eq!(bvh.any_hit(&ray, 0.0, f32::INFINITY), nearest.is_some(), "any_hit ray {index}");
            let even_hit = triangles.iter().enumerate().any(|(tri_index, &[a, b, c])| {
                tri_index % 2 == 0
                    && intersect_tri(&ray, &Tri { a, ab: b - a, ac: c - a, id: tri_index as u32 })
                        .is_some_and(|hit| hit.t > 0.0 && hit.t <= 2.0)
            });
            assert_eq!(
                bvh.any_hit_matching(&ray, 0.0, 2.0, |tri| tri % 2 == 0),
                even_hit,
                "any_hit_matching ray {index}"
            );
            hits += u32::from(nearest.is_some());
        }
        assert!(hits > 500, "the rays must hit something for the test to mean anything: {hits}");
    }
}
