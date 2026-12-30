use std::sync::OnceLock;

use glam::Vec3;

use crate::world::bounds_of;

const EDGE: f32 = 1e-6;
const LEAF: usize = 4;
const BINS: usize = 12;
const SAH_DEPTH: usize = 32;
const STACK_SIZE_4: usize = 256;
const BOX_SLACK: f32 = 1.000_001;
const DET_EPS: f32 = 1e-12;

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

#[derive(Clone, Copy)]
pub(crate) struct Tri {
    pub(crate) a: Vec3,
    pub(crate) ab: Vec3,
    pub(crate) ac: Vec3,
    pub(crate) id: u32,
}

#[derive(Clone, Copy)]
struct PreparedRay {
    ox: f32,
    oy: f32,
    oz: f32,
    dx: f32,
    dy: f32,
    dz: f32,
    inv_x: f32,
    inv_y: f32,
    inv_z: f32,
    sign_x: bool,
    sign_y: bool,
    sign_z: bool,
}

impl PreparedRay {
    #[inline(always)]
    fn new(ray: &Ray) -> Self {
        let inv = ray_inverse(ray.direction);
        Self {
            ox: ray.origin.x,
            oy: ray.origin.y,
            oz: ray.origin.z,
            dx: ray.direction.x,
            dy: ray.direction.y,
            dz: ray.direction.z,
            inv_x: inv.x,
            inv_y: inv.y,
            inv_z: inv.z,
            sign_x: inv.x.is_sign_negative(),
            sign_y: inv.y.is_sign_negative(),
            sign_z: inv.z.is_sign_negative(),
        }
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct Node4 {
    min_x: [f32; 4],
    min_y: [f32; 4],
    min_z: [f32; 4],
    max_x: [f32; 4],
    max_y: [f32; 4],
    max_z: [f32; 4],
    first: [u32; 4],
    count: [u32; 4],
    valid_mask: u8,
}

impl Default for Node4 {
    fn default() -> Self {
        Self {
            min_x: [0.0; 4],
            min_y: [0.0; 4],
            min_z: [0.0; 4],
            max_x: [0.0; 4],
            max_y: [0.0; 4],
            max_z: [0.0; 4],
            first: [0; 4],
            count: [0; 4],
            valid_mask: 0,
        }
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct Tri4 {
    ax: [f32; 4],
    ay: [f32; 4],
    az: [f32; 4],
    abx: [f32; 4],
    aby: [f32; 4],
    abz: [f32; 4],
    acx: [f32; 4],
    acy: [f32; 4],
    acz: [f32; 4],
    id: [u32; 4],
    active_mask: u8,
}

struct WideBvh {
    nodes: Vec<Node4>,
    tris: Vec<Tri4>,
}

impl WideBvh {
    fn from_binary(binary_nodes: &[Node], binary_tris: &[Tri]) -> Self {
        if binary_nodes.is_empty() {
            return Self { nodes: Vec::new(), tris: Vec::new() };
        }
        let mut nodes = Vec::with_capacity(binary_nodes.len().div_ceil(2).max(1));
        let mut tris = Vec::with_capacity(binary_tris.len().div_ceil(4).max(1));
        if binary_nodes[0].count > 0 {
            let root = binary_nodes[0];
            let (first, count) = pack_leaf(binary_tris, root.first as usize, root.count as usize, &mut tris);
            let mut node = Node4::default();
            node.min_x[0] = root.low.x;
            node.min_y[0] = root.low.y;
            node.min_z[0] = root.low.z;
            node.max_x[0] = root.high.x;
            node.max_y[0] = root.high.y;
            node.max_z[0] = root.high.z;
            node.first[0] = first;
            node.count[0] = count;
            node.valid_mask = 1;
            nodes.push(node);
        } else {
            collapse_node(binary_nodes, binary_tris, 0, &mut nodes, &mut tris);
        }
        Self { nodes, tris }
    }

    fn closest(&self, ray: &Ray, near: f32, far: f32) -> Option<Hit> {
        if self.nodes.is_empty() {
            return None;
        }
        let prepared = PreparedRay::new(ray);
        #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
        {
            // SAFETY: `cfg(target_feature = "neon")` guarantees NEON support on this target.
            unsafe { simd_neon::closest(self, &prepared, near, far) }
        }
        #[cfg(target_arch = "x86_64")]
        {
            if std::arch::is_x86_feature_detected!("avx2") {
                // SAFETY: `is_x86_feature_detected!("avx2")` guarantees AVX2 support on this CPU.
                unsafe { simd_avx2::closest(self, &prepared, near, far) }
            } else if std::arch::is_x86_feature_detected!("sse4.1") {
                // SAFETY: `is_x86_feature_detected!("sse4.1")` guarantees SSE4.1 support on this CPU.
                unsafe { simd_sse41::closest(self, &prepared, near, far) }
            } else {
                closest_scalar(self, &prepared, near, far)
            }
        }
        #[cfg(not(any(all(target_arch = "aarch64", target_feature = "neon"), target_arch = "x86_64")))]
        closest_scalar(self, &prepared, near, far)
    }

    fn any_hit_matching(&self, ray: &Ray, near: f32, far: f32, predicate: impl FnMut(u32) -> bool) -> bool {
        if self.nodes.is_empty() {
            return false;
        }
        let prepared = PreparedRay::new(ray);
        #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
        {
            // SAFETY: `cfg(target_feature = "neon")` guarantees NEON support on this target.
            unsafe { simd_neon::any_hit_matching(self, &prepared, near, far, predicate) }
        }
        #[cfg(target_arch = "x86_64")]
        {
            if std::arch::is_x86_feature_detected!("avx2") {
                // SAFETY: `is_x86_feature_detected!("avx2")` guarantees AVX2 support on this CPU.
                unsafe { simd_avx2::any_hit_matching(self, &prepared, near, far, predicate) }
            } else if std::arch::is_x86_feature_detected!("sse4.1") {
                // SAFETY: `is_x86_feature_detected!("sse4.1")` guarantees SSE4.1 support on this CPU.
                unsafe { simd_sse41::any_hit_matching(self, &prepared, near, far, predicate) }
            } else {
                any_hit_matching_scalar(self, &prepared, near, far, predicate)
            }
        }
        #[cfg(not(any(all(target_arch = "aarch64", target_feature = "neon"), target_arch = "x86_64")))]
        any_hit_matching_scalar(self, &prepared, near, far, predicate)
    }
}

fn node_area(node: &Node) -> f32 {
    let size = node.high - node.low;
    size.x * size.y + size.y * size.z + size.z * size.x
}

fn pack_leaf(binary_tris: &[Tri], start: usize, count: usize, out: &mut Vec<Tri4>) -> (u32, u32) {
    let first = out.len() as u32;
    let slice = &binary_tris[start..start + count];
    for chunk in slice.chunks(4) {
        let base = chunk[0];
        let mut packet = Tri4 {
            ax: [base.a.x; 4],
            ay: [base.a.y; 4],
            az: [base.a.z; 4],
            abx: [base.ab.x; 4],
            aby: [base.ab.y; 4],
            abz: [base.ab.z; 4],
            acx: [base.ac.x; 4],
            acy: [base.ac.y; 4],
            acz: [base.ac.z; 4],
            id: [base.id; 4],
            active_mask: (1u8 << chunk.len()) - 1,
        };
        for (lane, tri) in chunk.iter().enumerate() {
            packet.ax[lane] = tri.a.x;
            packet.ay[lane] = tri.a.y;
            packet.az[lane] = tri.a.z;
            packet.abx[lane] = tri.ab.x;
            packet.aby[lane] = tri.ab.y;
            packet.abz[lane] = tri.ab.z;
            packet.acx[lane] = tri.ac.x;
            packet.acy[lane] = tri.ac.y;
            packet.acz[lane] = tri.ac.z;
            packet.id[lane] = tri.id;
        }
        out.push(packet);
    }
    (first, out.len() as u32 - first)
}

fn collapse_node(
    binary_nodes: &[Node],
    binary_tris: &[Tri],
    index: usize,
    nodes: &mut Vec<Node4>,
    tris: &mut Vec<Tri4>,
) -> u32 {
    let root = binary_nodes[index];
    let mut children = [0usize; 4];
    children[0] = root.first as usize;
    children[1] = root.first as usize + 1;
    let mut len = 2usize;
    while len < 4 {
        let mut best_slot = None;
        let mut best_area = -1.0f32;
        for (slot, &child_idx) in children[..len].iter().enumerate() {
            let child = &binary_nodes[child_idx];
            if child.count == 0 {
                let area = node_area(child);
                if area > best_area {
                    best_area = area;
                    best_slot = Some(slot);
                }
            }
        }
        let Some(slot) = best_slot else { break };
        let expand = binary_nodes[children[slot]].first as usize;
        children[slot] = expand;
        children[len] = expand + 1;
        len += 1;
    }
    let my_index = nodes.len();
    nodes.push(Node4::default());
    let mut wide = Node4 { valid_mask: (1u8 << len) - 1, ..Node4::default() };
    for (slot, &child_idx) in children[..len].iter().enumerate() {
        let child = binary_nodes[child_idx];
        wide.min_x[slot] = child.low.x;
        wide.min_y[slot] = child.low.y;
        wide.min_z[slot] = child.low.z;
        wide.max_x[slot] = child.high.x;
        wide.max_y[slot] = child.high.y;
        wide.max_z[slot] = child.high.z;
        if child.count > 0 {
            let (first, count) = pack_leaf(binary_tris, child.first as usize, child.count as usize, tris);
            wide.first[slot] = first;
            wide.count[slot] = count;
        } else {
            wide.first[slot] = collapse_node(binary_nodes, binary_tris, child_idx, nodes, tris);
            wide.count[slot] = 0;
        }
    }
    nodes[my_index] = wide;
    my_index as u32
}

#[inline(always)]
fn push_ordered_children(
    node: &Node4,
    hit_mask: u8,
    tmins: [f32; 4],
    stack: &mut [(u32, u32, f32); STACK_SIZE_4],
    waiting: &mut usize,
) -> Option<(u32, u32)> {
    if hit_mask == 0 {
        return None;
    }
    let mut lanes = [0usize; 4];
    let mut n = 0usize;
    let mut m = hit_mask;
    while m != 0 {
        let lane = m.trailing_zeros() as usize;
        m &= m - 1;
        lanes[n] = lane;
        n += 1;
    }
    if n == 1 {
        let l = lanes[0];
        return Some((node.first[l], node.count[l]));
    }
    if n == 2 {
        let (a, b) = (lanes[0], lanes[1]);
        let (near_l, far_l) = if tmins[a] <= tmins[b] { (a, b) } else { (b, a) };
        stack[*waiting] = (node.first[far_l], node.count[far_l], tmins[far_l]);
        *waiting += 1;
        return Some((node.first[near_l], node.count[near_l]));
    }
    let mut items = [(0usize, 0.0f32); 4];
    for (slot, &lane) in items.iter_mut().zip(&lanes[..n]) {
        *slot = (lane, tmins[lane]);
    }
    for i in 1..n {
        let key = items[i];
        let mut j = i;
        while j > 0 && items[j - 1].1 < key.1 {
            items[j] = items[j - 1];
            j -= 1;
        }
        items[j] = key;
    }
    for &(lane, t) in &items[..n - 1] {
        stack[*waiting] = (node.first[lane], node.count[lane], t);
        *waiting += 1;
    }
    let near_l = items[n - 1].0;
    Some((node.first[near_l], node.count[near_l]))
}

#[inline(always)]
fn record_tri4_hits(
    tri: &Tri4,
    mut mask: u8,
    ts: [f32; 4],
    us: [f32; 4],
    vs: [f32; 4],
    best: &mut Option<Hit>,
    best_t: &mut f32,
) {
    while mask != 0 {
        let lane = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        let t = ts[lane];
        let id = tri.id[lane];
        let closer = best.is_none_or(|old| t < old.t || (t == old.t && id < old.triangle));
        if t <= *best_t && closer {
            *best = Some(Hit { triangle: id, t, u: us[lane], v: vs[lane] });
            *best_t = t;
        }
    }
}

#[cfg(any(test, not(all(target_arch = "aarch64", target_feature = "neon"))))]
#[inline(always)]
fn node4_entry_scalar(node: &Node4, ray: &PreparedRay, near: f32, far: f32) -> (u8, [f32; 4]) {
    let (x0, x1) = if ray.sign_x { (&node.max_x, &node.min_x) } else { (&node.min_x, &node.max_x) };
    let (y0, y1) = if ray.sign_y { (&node.max_y, &node.min_y) } else { (&node.min_y, &node.max_y) };
    let (z0, z1) = if ray.sign_z { (&node.max_z, &node.min_z) } else { (&node.min_z, &node.max_z) };
    let mut tmins = [0.0f32; 4];
    let mut hit_mask = 0u8;
    for lane in 0..4 {
        if (node.valid_mask & (1u8 << lane)) == 0 {
            continue;
        }
        let t0x = (x0[lane] - ray.ox) * ray.inv_x;
        let t1x = (x1[lane] - ray.ox) * ray.inv_x;
        let t0y = (y0[lane] - ray.oy) * ray.inv_y;
        let t1y = (y1[lane] - ray.oy) * ray.inv_y;
        let t0z = (z0[lane] - ray.oz) * ray.inv_z;
        let t1z = (z1[lane] - ray.oz) * ray.inv_z;
        let enter = t0x.max(t0y).max(t0z).max(near);
        let leave = (t1x.min(t1y).min(t1z) * BOX_SLACK).min(far);
        tmins[lane] = enter;
        if enter <= leave {
            hit_mask |= 1u8 << lane;
        }
    }
    (hit_mask, tmins)
}

#[cfg(any(test, not(all(target_arch = "aarch64", target_feature = "neon"))))]
#[inline(always)]
fn intersect_tri4_scalar(tri: &Tri4, ray: &PreparedRay, near: f32, best_t: f32) -> (u8, [f32; 4], [f32; 4], [f32; 4]) {
    let mut ts = [0.0f32; 4];
    let mut us = [0.0f32; 4];
    let mut vs = [0.0f32; 4];
    let mut mask = 0u8;
    for lane in 0..4 {
        if (tri.active_mask & (1u8 << lane)) == 0 {
            continue;
        }
        let px = ray.dy * tri.acz[lane] - ray.dz * tri.acy[lane];
        let py = ray.dz * tri.acx[lane] - ray.dx * tri.acz[lane];
        let pz = ray.dx * tri.acy[lane] - ray.dy * tri.acx[lane];
        let det = (tri.abx[lane] * px + tri.aby[lane] * py) + tri.abz[lane] * pz;
        let abs_det = det.abs();
        if abs_det < DET_EPS {
            continue;
        }
        let ox = ray.ox - tri.ax[lane];
        let oy = ray.oy - tri.ay[lane];
        let oz = ray.oz - tri.az[lane];
        let u_det = (ox * px + oy * py) + oz * pz;
        let margin = 3.0 * EDGE * abs_det;
        let signed_u = if det.is_sign_negative() { -u_det } else { u_det };
        if signed_u < -margin || signed_u > abs_det + margin {
            continue;
        }
        let inv = det.recip();
        let u = u_det * inv;
        if !(-EDGE..=1.0 + 2.0 * EDGE).contains(&u) {
            continue;
        }
        let qx = oy * tri.abz[lane] - oz * tri.aby[lane];
        let qy = oz * tri.abx[lane] - ox * tri.abz[lane];
        let qz = ox * tri.aby[lane] - oy * tri.abx[lane];
        let v = ((ray.dx * qx + ray.dy * qy) + ray.dz * qz) * inv;
        if v < -EDGE || u + v > 1.0 + EDGE {
            continue;
        }
        let t = ((tri.acx[lane] * qx + tri.acy[lane] * qy) + tri.acz[lane] * qz) * inv;
        if t > near && t <= best_t {
            ts[lane] = t;
            us[lane] = u;
            vs[lane] = v;
            mask |= 1u8 << lane;
        }
    }
    (mask, ts, us, vs)
}

#[cfg(any(test, not(all(target_arch = "aarch64", target_feature = "neon"))))]
fn closest_scalar(wide: &WideBvh, ray: &PreparedRay, near: f32, far: f32) -> Option<Hit> {
    let mut best: Option<Hit> = None;
    let mut best_t = far;
    let mut stack = [(0u32, 0u32, 0.0f32); STACK_SIZE_4];
    let mut waiting = 0usize;
    let mut cur = 0usize;
    loop {
        let node = &wide.nodes[cur];
        let (hit_mask, tmins) = node4_entry_scalar(node, ray, near, best_t);
        if let Some((first, count)) = push_ordered_children(node, hit_mask, tmins, &mut stack, &mut waiting) {
            if count == 0 {
                cur = first as usize;
                continue;
            }
            for tri in &wide.tris[first as usize..(first + count) as usize] {
                let (mask, ts, us, vs) = intersect_tri4_scalar(tri, ray, near, best_t);
                if mask != 0 {
                    record_tri4_hits(tri, mask, ts, us, vs, &mut best, &mut best_t);
                }
            }
        }
        loop {
            if waiting == 0 {
                return best;
            }
            waiting -= 1;
            let (first, count, t) = stack[waiting];
            if t > best_t {
                continue;
            }
            if count == 0 {
                cur = first as usize;
                break;
            }
            for tri in &wide.tris[first as usize..(first + count) as usize] {
                let (mask, ts, us, vs) = intersect_tri4_scalar(tri, ray, near, best_t);
                if mask != 0 {
                    record_tri4_hits(tri, mask, ts, us, vs, &mut best, &mut best_t);
                }
            }
        }
    }
}

#[cfg(any(test, not(all(target_arch = "aarch64", target_feature = "neon"))))]
fn any_hit_matching_scalar(
    wide: &WideBvh,
    ray: &PreparedRay,
    near: f32,
    far: f32,
    mut predicate: impl FnMut(u32) -> bool,
) -> bool {
    let mut stack = [0u32; STACK_SIZE_4];
    let mut waiting = 0usize;
    let mut cur = 0usize;
    loop {
        let node = &wide.nodes[cur];
        let (mut hit_mask, _) = node4_entry_scalar(node, ray, near, far);
        let mut next = None;
        while hit_mask != 0 {
            let lane = hit_mask.trailing_zeros() as usize;
            hit_mask &= hit_mask - 1;
            let first = node.first[lane];
            let count = node.count[lane];
            if count > 0 {
                for tri in &wide.tris[first as usize..(first + count) as usize] {
                    let (mut mask, _, _, _) = intersect_tri4_scalar(tri, ray, near, far);
                    while mask != 0 {
                        let tri_lane = mask.trailing_zeros() as usize;
                        mask &= mask - 1;
                        if predicate(tri.id[tri_lane]) {
                            return true;
                        }
                    }
                }
            } else if next.is_none() {
                next = Some(first as usize);
            } else {
                stack[waiting] = first;
                waiting += 1;
            }
        }
        if let Some(child) = next {
            cur = child;
            continue;
        }
        if waiting == 0 {
            return false;
        }
        waiting -= 1;
        cur = stack[waiting] as usize;
    }
}

#[cfg(target_arch = "x86_64")]
macro_rules! define_x86_wide_bvh {
    ($mod_name:ident, $feature:literal) => {
        mod $mod_name {
            use std::arch::x86_64::*;

            use super::{
                BOX_SLACK, DET_EPS, EDGE, Hit, Node4, PreparedRay, STACK_SIZE_4, Tri4, WideBvh, push_ordered_children,
                record_tri4_hits,
            };

            #[target_feature(enable = $feature)]
            #[inline]
            fn node4_entry(node: &Node4, ray: &PreparedRay, near: f32, far: f32) -> (u8, [f32; 4]) {
                let (x0_arr, x1_arr) = if ray.sign_x { (&node.max_x, &node.min_x) } else { (&node.min_x, &node.max_x) };
                let (y0_arr, y1_arr) = if ray.sign_y { (&node.max_y, &node.min_y) } else { (&node.min_y, &node.max_y) };
                let (z0_arr, z1_arr) = if ray.sign_z { (&node.max_z, &node.min_z) } else { (&node.min_z, &node.max_z) };
                // SAFETY: each field of `Node4` is a contiguous `[f32; 4]` array.
                let (x0, x1, y0, y1, z0, z1) = unsafe {
                    (
                        _mm_loadu_ps(x0_arr.as_ptr()),
                        _mm_loadu_ps(x1_arr.as_ptr()),
                        _mm_loadu_ps(y0_arr.as_ptr()),
                        _mm_loadu_ps(y1_arr.as_ptr()),
                        _mm_loadu_ps(z0_arr.as_ptr()),
                        _mm_loadu_ps(z1_arr.as_ptr()),
                    )
                };
                let ox = _mm_set1_ps(ray.ox);
                let oy = _mm_set1_ps(ray.oy);
                let oz = _mm_set1_ps(ray.oz);
                let inv_x = _mm_set1_ps(ray.inv_x);
                let inv_y = _mm_set1_ps(ray.inv_y);
                let inv_z = _mm_set1_ps(ray.inv_z);
                let t0x = _mm_mul_ps(_mm_sub_ps(x0, ox), inv_x);
                let t1x = _mm_mul_ps(_mm_sub_ps(x1, ox), inv_x);
                let t0y = _mm_mul_ps(_mm_sub_ps(y0, oy), inv_y);
                let t1y = _mm_mul_ps(_mm_sub_ps(y1, oy), inv_y);
                let t0z = _mm_mul_ps(_mm_sub_ps(z0, oz), inv_z);
                let t1z = _mm_mul_ps(_mm_sub_ps(z1, oz), inv_z);
                let tmin = _mm_max_ps(_mm_set1_ps(near), _mm_max_ps(_mm_max_ps(t0x, t0y), t0z));
                let tmax_raw = _mm_min_ps(_mm_min_ps(t1x, t1y), t1z);
                let tmax = _mm_min_ps(_mm_set1_ps(far), _mm_mul_ps(tmax_raw, _mm_set1_ps(BOX_SLACK)));
                let hit_mask = (_mm_movemask_ps(_mm_cmple_ps(tmin, tmax)) as u8) & node.valid_mask;
                let mut tmins = [0.0f32; 4];
                if hit_mask != 0 {
                    // SAFETY: `tmins` is a 4-element `f32` array.
                    unsafe { _mm_storeu_ps(tmins.as_mut_ptr(), tmin) };
                }
                (hit_mask, tmins)
            }

            #[target_feature(enable = $feature)]
            #[inline]
            fn intersect_tri4(
                tri: &Tri4,
                ray: &PreparedRay,
                near: f32,
                best_t: f32,
            ) -> (u8, [f32; 4], [f32; 4], [f32; 4]) {
                let dx = _mm_set1_ps(ray.dx);
                let dy = _mm_set1_ps(ray.dy);
                let dz = _mm_set1_ps(ray.dz);
                // SAFETY: each field of `Tri4` is a contiguous `[f32; 4]` array.
                let (acx, acy, acz, abx, aby, abz) = unsafe {
                    (
                        _mm_loadu_ps(tri.acx.as_ptr()),
                        _mm_loadu_ps(tri.acy.as_ptr()),
                        _mm_loadu_ps(tri.acz.as_ptr()),
                        _mm_loadu_ps(tri.abx.as_ptr()),
                        _mm_loadu_ps(tri.aby.as_ptr()),
                        _mm_loadu_ps(tri.abz.as_ptr()),
                    )
                };
                let px = _mm_sub_ps(_mm_mul_ps(dy, acz), _mm_mul_ps(dz, acy));
                let py = _mm_sub_ps(_mm_mul_ps(dz, acx), _mm_mul_ps(dx, acz));
                let pz = _mm_sub_ps(_mm_mul_ps(dx, acy), _mm_mul_ps(dy, acx));
                let det = _mm_add_ps(_mm_add_ps(_mm_mul_ps(abx, px), _mm_mul_ps(aby, py)), _mm_mul_ps(abz, pz));
                let sign_mask = _mm_set1_ps(-0.0);
                let sign_bits = _mm_and_ps(det, sign_mask);
                let abs_det = _mm_andnot_ps(sign_mask, det);
                let det_ok = _mm_cmpge_ps(abs_det, _mm_set1_ps(DET_EPS));
                // SAFETY: each field of `Tri4` is a contiguous `[f32; 4]` array.
                let (ax, ay, az) = unsafe {
                    (_mm_loadu_ps(tri.ax.as_ptr()), _mm_loadu_ps(tri.ay.as_ptr()), _mm_loadu_ps(tri.az.as_ptr()))
                };
                let ox = _mm_sub_ps(_mm_set1_ps(ray.ox), ax);
                let oy = _mm_sub_ps(_mm_set1_ps(ray.oy), ay);
                let oz = _mm_sub_ps(_mm_set1_ps(ray.oz), az);
                let u_det = _mm_add_ps(_mm_add_ps(_mm_mul_ps(ox, px), _mm_mul_ps(oy, py)), _mm_mul_ps(oz, pz));
                let signed_u = _mm_xor_ps(u_det, sign_bits);
                let margin = _mm_mul_ps(_mm_set1_ps(3.0 * EDGE), abs_det);
                let neg_margin = _mm_xor_ps(margin, sign_mask);
                let u_upper = _mm_add_ps(abs_det, margin);
                let u_ok = _mm_and_ps(_mm_cmpge_ps(signed_u, neg_margin), _mm_cmple_ps(signed_u, u_upper));
                let mut mask = (_mm_movemask_ps(_mm_and_ps(det_ok, u_ok)) as u8) & tri.active_mask;
                if mask == 0 {
                    return (0, [0.0; 4], [0.0; 4], [0.0; 4]);
                }
                let inv = _mm_div_ps(_mm_set1_ps(1.0), det);
                let u = _mm_mul_ps(u_det, inv);
                let u_bounds =
                    _mm_and_ps(_mm_cmpge_ps(u, _mm_set1_ps(-EDGE)), _mm_cmple_ps(u, _mm_set1_ps(1.0 + 2.0 * EDGE)));
                mask &= _mm_movemask_ps(u_bounds) as u8;
                if mask == 0 {
                    return (0, [0.0; 4], [0.0; 4], [0.0; 4]);
                }
                let qx = _mm_sub_ps(_mm_mul_ps(oy, abz), _mm_mul_ps(oz, aby));
                let qy = _mm_sub_ps(_mm_mul_ps(oz, abx), _mm_mul_ps(ox, abz));
                let qz = _mm_sub_ps(_mm_mul_ps(ox, aby), _mm_mul_ps(oy, abx));
                let v =
                    _mm_mul_ps(_mm_add_ps(_mm_add_ps(_mm_mul_ps(dx, qx), _mm_mul_ps(dy, qy)), _mm_mul_ps(dz, qz)), inv);
                let uv = _mm_add_ps(u, v);
                let v_bounds =
                    _mm_and_ps(_mm_cmpge_ps(v, _mm_set1_ps(-EDGE)), _mm_cmple_ps(uv, _mm_set1_ps(1.0 + EDGE)));
                mask &= _mm_movemask_ps(v_bounds) as u8;
                if mask == 0 {
                    return (0, [0.0; 4], [0.0; 4], [0.0; 4]);
                }
                let t = _mm_mul_ps(
                    _mm_add_ps(_mm_add_ps(_mm_mul_ps(acx, qx), _mm_mul_ps(acy, qy)), _mm_mul_ps(acz, qz)),
                    inv,
                );
                let t_bounds = _mm_and_ps(_mm_cmpgt_ps(t, _mm_set1_ps(near)), _mm_cmple_ps(t, _mm_set1_ps(best_t)));
                mask &= _mm_movemask_ps(t_bounds) as u8;
                if mask == 0 {
                    return (0, [0.0; 4], [0.0; 4], [0.0; 4]);
                }
                let mut ts = [0.0f32; 4];
                let mut us = [0.0f32; 4];
                let mut vs = [0.0f32; 4];
                // SAFETY: `ts`, `us`, `vs` are each 4-element `f32` arrays.
                unsafe {
                    _mm_storeu_ps(ts.as_mut_ptr(), t);
                    _mm_storeu_ps(us.as_mut_ptr(), u);
                    _mm_storeu_ps(vs.as_mut_ptr(), v);
                }
                (mask, ts, us, vs)
            }

            #[target_feature(enable = $feature)]
            pub(super) unsafe fn closest(wide: &WideBvh, ray: &PreparedRay, near: f32, far: f32) -> Option<Hit> {
                let mut best: Option<Hit> = None;
                let mut best_t = far;
                let mut stack = [(0u32, 0u32, 0.0f32); STACK_SIZE_4];
                let mut waiting = 0usize;
                let mut cur = 0usize;
                loop {
                    let node = &wide.nodes[cur];
                    let (hit_mask, tmins) = node4_entry(node, ray, near, best_t);
                    if let Some((first, count)) = push_ordered_children(node, hit_mask, tmins, &mut stack, &mut waiting)
                    {
                        if count == 0 {
                            cur = first as usize;
                            continue;
                        }
                        for tri in &wide.tris[first as usize..(first + count) as usize] {
                            let (mask, ts, us, vs) = intersect_tri4(tri, ray, near, best_t);
                            if mask != 0 {
                                record_tri4_hits(tri, mask, ts, us, vs, &mut best, &mut best_t);
                            }
                        }
                    }
                    loop {
                        if waiting == 0 {
                            return best;
                        }
                        waiting -= 1;
                        let (first, count, t) = stack[waiting];
                        if t > best_t {
                            continue;
                        }
                        if count == 0 {
                            cur = first as usize;
                            break;
                        }
                        for tri in &wide.tris[first as usize..(first + count) as usize] {
                            let (mask, ts, us, vs) = intersect_tri4(tri, ray, near, best_t);
                            if mask != 0 {
                                record_tri4_hits(tri, mask, ts, us, vs, &mut best, &mut best_t);
                            }
                        }
                    }
                }
            }

            #[target_feature(enable = $feature)]
            pub(super) unsafe fn any_hit_matching(
                wide: &WideBvh,
                ray: &PreparedRay,
                near: f32,
                far: f32,
                mut predicate: impl FnMut(u32) -> bool,
            ) -> bool {
                let mut stack = [0u32; STACK_SIZE_4];
                let mut waiting = 0usize;
                let mut cur = 0usize;
                loop {
                    let node = &wide.nodes[cur];
                    let (mut hit_mask, _) = node4_entry(node, ray, near, far);
                    let mut next = None;
                    while hit_mask != 0 {
                        let lane = hit_mask.trailing_zeros() as usize;
                        hit_mask &= hit_mask - 1;
                        let first = node.first[lane];
                        let count = node.count[lane];
                        if count > 0 {
                            for tri in &wide.tris[first as usize..(first + count) as usize] {
                                let (mut mask, _, _, _) = intersect_tri4(tri, ray, near, far);
                                while mask != 0 {
                                    let tri_lane = mask.trailing_zeros() as usize;
                                    mask &= mask - 1;
                                    if predicate(tri.id[tri_lane]) {
                                        return true;
                                    }
                                }
                            }
                        } else if next.is_none() {
                            next = Some(first as usize);
                        } else {
                            stack[waiting] = first;
                            waiting += 1;
                        }
                    }
                    if let Some(child) = next {
                        cur = child;
                        continue;
                    }
                    if waiting == 0 {
                        return false;
                    }
                    waiting -= 1;
                    cur = stack[waiting] as usize;
                }
            }
        }
    };
}

#[cfg(target_arch = "x86_64")]
define_x86_wide_bvh!(simd_avx2, "avx2");

#[cfg(target_arch = "x86_64")]
define_x86_wide_bvh!(simd_sse41, "sse4.1");

#[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
mod simd_neon {
    use std::arch::aarch64::*;

    use super::{
        BOX_SLACK, DET_EPS, EDGE, Hit, Node4, PreparedRay, STACK_SIZE_4, Tri4, WideBvh, push_ordered_children,
        record_tri4_hits,
    };

    #[target_feature(enable = "neon")]
    #[inline]
    fn movemask(mask: uint32x4_t) -> u8 {
        const BITS: [u32; 4] = [1, 2, 4, 8];
        // SAFETY: `BITS` holds 4 contiguous `u32` elements.
        let bits = unsafe { vld1q_u32(BITS.as_ptr()) };
        vaddvq_u32(vandq_u32(mask, bits)) as u8
    }

    #[target_feature(enable = "neon")]
    #[inline]
    fn node4_entry(node: &Node4, ray: &PreparedRay, near: f32, far: f32) -> (u8, [f32; 4]) {
        let (x0_arr, x1_arr) = if ray.sign_x { (&node.max_x, &node.min_x) } else { (&node.min_x, &node.max_x) };
        let (y0_arr, y1_arr) = if ray.sign_y { (&node.max_y, &node.min_y) } else { (&node.min_y, &node.max_y) };
        let (z0_arr, z1_arr) = if ray.sign_z { (&node.max_z, &node.min_z) } else { (&node.min_z, &node.max_z) };
        // SAFETY: each field of `Node4` is a contiguous `[f32; 4]` array.
        let (x0, x1, y0, y1, z0, z1) = unsafe {
            (
                vld1q_f32(x0_arr.as_ptr()),
                vld1q_f32(x1_arr.as_ptr()),
                vld1q_f32(y0_arr.as_ptr()),
                vld1q_f32(y1_arr.as_ptr()),
                vld1q_f32(z0_arr.as_ptr()),
                vld1q_f32(z1_arr.as_ptr()),
            )
        };
        let ox = vdupq_n_f32(ray.ox);
        let oy = vdupq_n_f32(ray.oy);
        let oz = vdupq_n_f32(ray.oz);
        let inv_x = vdupq_n_f32(ray.inv_x);
        let inv_y = vdupq_n_f32(ray.inv_y);
        let inv_z = vdupq_n_f32(ray.inv_z);
        let t0x = vmulq_f32(vsubq_f32(x0, ox), inv_x);
        let t1x = vmulq_f32(vsubq_f32(x1, ox), inv_x);
        let t0y = vmulq_f32(vsubq_f32(y0, oy), inv_y);
        let t1y = vmulq_f32(vsubq_f32(y1, oy), inv_y);
        let t0z = vmulq_f32(vsubq_f32(z0, oz), inv_z);
        let t1z = vmulq_f32(vsubq_f32(z1, oz), inv_z);
        let tmin = vmaxq_f32(vdupq_n_f32(near), vmaxq_f32(vmaxq_f32(t0x, t0y), t0z));
        let tmax_raw = vminq_f32(vminq_f32(t1x, t1y), t1z);
        let tmax = vminq_f32(vdupq_n_f32(far), vmulq_f32(tmax_raw, vdupq_n_f32(BOX_SLACK)));
        let hit_mask = movemask(vcleq_f32(tmin, tmax)) & node.valid_mask;
        let mut tmins = [0.0f32; 4];
        if hit_mask != 0 {
            // SAFETY: `tmins` is a 4-element `f32` array.
            unsafe { vst1q_f32(tmins.as_mut_ptr(), tmin) };
        }
        (hit_mask, tmins)
    }

    #[target_feature(enable = "neon")]
    #[inline]
    fn intersect_tri4(tri: &Tri4, ray: &PreparedRay, near: f32, best_t: f32) -> (u8, [f32; 4], [f32; 4], [f32; 4]) {
        let dx = vdupq_n_f32(ray.dx);
        let dy = vdupq_n_f32(ray.dy);
        let dz = vdupq_n_f32(ray.dz);
        // SAFETY: each field of `Tri4` is a contiguous `[f32; 4]` array.
        let (acx, acy, acz, abx, aby, abz) = unsafe {
            (
                vld1q_f32(tri.acx.as_ptr()),
                vld1q_f32(tri.acy.as_ptr()),
                vld1q_f32(tri.acz.as_ptr()),
                vld1q_f32(tri.abx.as_ptr()),
                vld1q_f32(tri.aby.as_ptr()),
                vld1q_f32(tri.abz.as_ptr()),
            )
        };
        let px = vsubq_f32(vmulq_f32(dy, acz), vmulq_f32(dz, acy));
        let py = vsubq_f32(vmulq_f32(dz, acx), vmulq_f32(dx, acz));
        let pz = vsubq_f32(vmulq_f32(dx, acy), vmulq_f32(dy, acx));
        let det = vaddq_f32(vaddq_f32(vmulq_f32(abx, px), vmulq_f32(aby, py)), vmulq_f32(abz, pz));
        let sign_bits = vandq_u32(vreinterpretq_u32_f32(det), vdupq_n_u32(0x8000_0000));
        let abs_det = vabsq_f32(det);
        let det_ok = vcgeq_f32(abs_det, vdupq_n_f32(DET_EPS));
        // SAFETY: each field of `Tri4` is a contiguous `[f32; 4]` array.
        let (ax, ay, az) =
            unsafe { (vld1q_f32(tri.ax.as_ptr()), vld1q_f32(tri.ay.as_ptr()), vld1q_f32(tri.az.as_ptr())) };
        let ox = vsubq_f32(vdupq_n_f32(ray.ox), ax);
        let oy = vsubq_f32(vdupq_n_f32(ray.oy), ay);
        let oz = vsubq_f32(vdupq_n_f32(ray.oz), az);
        let u_det = vaddq_f32(vaddq_f32(vmulq_f32(ox, px), vmulq_f32(oy, py)), vmulq_f32(oz, pz));
        let signed_u = vreinterpretq_f32_u32(veorq_u32(vreinterpretq_u32_f32(u_det), sign_bits));
        let margin = vmulq_f32(vdupq_n_f32(3.0 * EDGE), abs_det);
        let u_ok = vandq_u32(vcgeq_f32(signed_u, vnegq_f32(margin)), vcleq_f32(signed_u, vaddq_f32(abs_det, margin)));
        let mut mask = movemask(vandq_u32(det_ok, u_ok)) & tri.active_mask;
        if mask == 0 {
            return (0, [0.0; 4], [0.0; 4], [0.0; 4]);
        }
        let inv = vdivq_f32(vdupq_n_f32(1.0), det);
        let u = vmulq_f32(u_det, inv);
        mask &= movemask(vandq_u32(vcgeq_f32(u, vdupq_n_f32(-EDGE)), vcleq_f32(u, vdupq_n_f32(1.0 + 2.0 * EDGE))));
        if mask == 0 {
            return (0, [0.0; 4], [0.0; 4], [0.0; 4]);
        }
        let qx = vsubq_f32(vmulq_f32(oy, abz), vmulq_f32(oz, aby));
        let qy = vsubq_f32(vmulq_f32(oz, abx), vmulq_f32(ox, abz));
        let qz = vsubq_f32(vmulq_f32(ox, aby), vmulq_f32(oy, abx));
        let v = vmulq_f32(vaddq_f32(vaddq_f32(vmulq_f32(dx, qx), vmulq_f32(dy, qy)), vmulq_f32(dz, qz)), inv);
        let uv = vaddq_f32(u, v);
        mask &= movemask(vandq_u32(vcgeq_f32(v, vdupq_n_f32(-EDGE)), vcleq_f32(uv, vdupq_n_f32(1.0 + EDGE))));
        if mask == 0 {
            return (0, [0.0; 4], [0.0; 4], [0.0; 4]);
        }
        let t = vmulq_f32(vaddq_f32(vaddq_f32(vmulq_f32(acx, qx), vmulq_f32(acy, qy)), vmulq_f32(acz, qz)), inv);
        mask &= movemask(vandq_u32(vcgtq_f32(t, vdupq_n_f32(near)), vcleq_f32(t, vdupq_n_f32(best_t))));
        if mask == 0 {
            return (0, [0.0; 4], [0.0; 4], [0.0; 4]);
        }
        let mut ts = [0.0f32; 4];
        let mut us = [0.0f32; 4];
        let mut vs = [0.0f32; 4];
        // SAFETY: `ts`, `us`, `vs` are each 4-element `f32` arrays.
        unsafe {
            vst1q_f32(ts.as_mut_ptr(), t);
            vst1q_f32(us.as_mut_ptr(), u);
            vst1q_f32(vs.as_mut_ptr(), v);
        }
        (mask, ts, us, vs)
    }

    #[target_feature(enable = "neon")]
    pub(super) unsafe fn closest(wide: &WideBvh, ray: &PreparedRay, near: f32, far: f32) -> Option<Hit> {
        let mut best: Option<Hit> = None;
        let mut best_t = far;
        let mut stack = [(0u32, 0u32, 0.0f32); STACK_SIZE_4];
        let mut waiting = 0usize;
        let mut cur = 0usize;
        loop {
            let node = &wide.nodes[cur];
            let (hit_mask, tmins) = node4_entry(node, ray, near, best_t);
            if let Some((first, count)) = push_ordered_children(node, hit_mask, tmins, &mut stack, &mut waiting) {
                if count == 0 {
                    cur = first as usize;
                    continue;
                }
                for tri in &wide.tris[first as usize..(first + count) as usize] {
                    let (mask, ts, us, vs) = intersect_tri4(tri, ray, near, best_t);
                    if mask != 0 {
                        record_tri4_hits(tri, mask, ts, us, vs, &mut best, &mut best_t);
                    }
                }
            }
            loop {
                if waiting == 0 {
                    return best;
                }
                waiting -= 1;
                let (first, count, t) = stack[waiting];
                if t > best_t {
                    continue;
                }
                if count == 0 {
                    cur = first as usize;
                    break;
                }
                for tri in &wide.tris[first as usize..(first + count) as usize] {
                    let (mask, ts, us, vs) = intersect_tri4(tri, ray, near, best_t);
                    if mask != 0 {
                        record_tri4_hits(tri, mask, ts, us, vs, &mut best, &mut best_t);
                    }
                }
            }
        }
    }

    #[target_feature(enable = "neon")]
    pub(super) unsafe fn any_hit_matching(
        wide: &WideBvh,
        ray: &PreparedRay,
        near: f32,
        far: f32,
        mut predicate: impl FnMut(u32) -> bool,
    ) -> bool {
        let mut stack = [0u32; STACK_SIZE_4];
        let mut waiting = 0usize;
        let mut cur = 0usize;
        loop {
            let node = &wide.nodes[cur];
            let (mut hit_mask, _) = node4_entry(node, ray, near, far);
            let mut next = None;
            while hit_mask != 0 {
                let lane = hit_mask.trailing_zeros() as usize;
                hit_mask &= hit_mask - 1;
                let first = node.first[lane];
                let count = node.count[lane];
                if count > 0 {
                    for tri in &wide.tris[first as usize..(first + count) as usize] {
                        let (mut mask, _, _, _) = intersect_tri4(tri, ray, near, far);
                        while mask != 0 {
                            let tri_lane = mask.trailing_zeros() as usize;
                            mask &= mask - 1;
                            if predicate(tri.id[tri_lane]) {
                                return true;
                            }
                        }
                    }
                } else if next.is_none() {
                    next = Some(first as usize);
                } else {
                    stack[waiting] = first;
                    waiting += 1;
                }
            }
            if let Some(child) = next {
                cur = child;
                continue;
            }
            if waiting == 0 {
                return false;
            }
            waiting -= 1;
            cur = stack[waiting] as usize;
        }
    }
}

pub(crate) struct Bvh {
    nodes: Vec<Node>,
    triangles: Vec<Tri>,
    wide: OnceLock<WideBvh>,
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
        Self { nodes, triangles, wide: OnceLock::new() }
    }

    pub(super) fn warm(&self) {
        let _ = self.wide();
    }

    #[inline(always)]
    fn wide(&self) -> &WideBvh {
        self.wide.get_or_init(|| WideBvh::from_binary(&self.nodes, &self.triangles))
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
        self.wide().closest(ray, near, far)
    }

    pub(super) fn any_hit(&self, ray: &Ray, near: f32, far: f32) -> bool {
        self.any_hit_matching(ray, near, far, |_| true)
    }

    pub(super) fn any_hit_matching(&self, ray: &Ray, near: f32, far: f32, predicate: impl FnMut(u32) -> bool) -> bool {
        self.wide().any_hit_matching(ray, near, far, predicate)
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

#[cfg(test)]
fn intersect_tri(ray: &Ray, tri: &Tri) -> Option<Hit> {
    let p = ray.direction.cross(tri.ac);
    let determinant = tri.ab.dot(p);
    let abs_det = determinant.abs();
    if abs_det < DET_EPS {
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

    fn hit_bits(hit: Option<Hit>) -> Option<(u32, u32, u32, u32)> {
        hit.map(|h| (h.triangle, h.t.to_bits(), h.u.to_bits(), h.v.to_bits()))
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
                tri_index.is_multiple_of(2)
                    && intersect_tri(&ray, &Tri { a, ab: b - a, ac: c - a, id: tri_index as u32 })
                        .is_some_and(|hit| hit.t > 0.0 && hit.t <= 2.0)
            });
            assert_eq!(
                bvh.any_hit_matching(&ray, 0.0, 2.0, |tri| tri.is_multiple_of(2)),
                even_hit,
                "any_hit_matching ray {index}"
            );
            hits += u32::from(nearest.is_some());
        }
        assert!(hits > 500, "the rays must hit something for the test to mean anything: {hits}");
    }

    #[test]
    fn wide_bvh_simd_matches_scalar_bit_for_bit() {
        let mut random = Random::new(19, 3, 5);
        let empty = Bvh::new(Vec::new());
        assert_eq!(empty.closest(&Ray { origin: Vec3::ZERO, direction: Vec3::Z }, 0.0, 10.0), None);
        assert!(!empty.any_hit(&Ray { origin: Vec3::ZERO, direction: Vec3::Z }, 0.0, 10.0));

        let tiny = Bvh::new(vec![
            [Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, -1.0, 0.0), Vec3::new(0.0, 1.0, 0.0)],
            [Vec3::new(-0.5, -0.5, -0.2), Vec3::new(0.5, -0.5, -0.2), Vec3::new(0.0, 0.5, -0.2)],
        ]);
        let tiny_wide = tiny.wide();
        let tiny_ray = Ray { origin: Vec3::new(0.0, 0.0, 1.0), direction: Vec3::NEG_Z };
        let tiny_prep = PreparedRay::new(&tiny_ray);
        assert_eq!(
            hit_bits(tiny_wide.closest(&tiny_ray, 0.0, 10.0)),
            hit_bits(closest_scalar(tiny_wide, &tiny_prep, 0.0, 10.0))
        );

        let mut triangles: Vec<[Vec3; 3]> = (0..600)
            .map(|_| {
                let a = point(&mut random);
                [a, a + point(&mut random) * 0.25, a + point(&mut random) * 0.25]
            })
            .collect();
        triangles.extend((0..12).map(|_| [Vec3::ZERO, Vec3::X * 0.4, Vec3::Y * 0.4]));
        let bvh = Bvh::new(triangles);
        let wide = bvh.wide();
        for index in 0..512 {
            let origin = point(&mut random) * 1.8;
            let direction = match index % 6 {
                0 => Vec3::X,
                1 => Vec3::NEG_X,
                2 => Vec3::NEG_Y,
                3 => Vec3::Z,
                _ => (point(&mut random) - origin).normalize_or(Vec3::Y),
            };
            let ray = Ray { origin, direction };
            let prepared = PreparedRay::new(&ray);
            let simd_hit = wide.closest(&ray, 0.0, 5.0);
            let scalar_hit = closest_scalar(wide, &prepared, 0.0, 5.0);
            assert_eq!(hit_bits(simd_hit), hit_bits(scalar_hit), "closest ray {index}");
            let simd_any = wide.any_hit_matching(&ray, 0.0, 2.5, |id| id.is_multiple_of(3));
            let scalar_any = any_hit_matching_scalar(wide, &prepared, 0.0, 2.5, |id| id.is_multiple_of(3));
            assert_eq!(simd_any, scalar_any, "any_hit_matching ray {index}");
            #[cfg(target_arch = "x86_64")]
            if std::arch::is_x86_feature_detected!("sse4.1") {
                // SAFETY: `is_x86_feature_detected!("sse4.1")` guarantees SSE4.1 support on this CPU.
                let sse_hit = unsafe { simd_sse41::closest(wide, &prepared, 0.0, 5.0) };
                assert_eq!(hit_bits(sse_hit), hit_bits(scalar_hit), "sse4.1 closest ray {index}");
                // SAFETY: `is_x86_feature_detected!("sse4.1")` guarantees SSE4.1 support on this CPU.
                let sse_any =
                    unsafe { simd_sse41::any_hit_matching(wide, &prepared, 0.0, 2.5, |id| id.is_multiple_of(3)) };
                assert_eq!(sse_any, scalar_any, "sse4.1 any_hit_matching ray {index}");
            }
        }
    }
}
