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
        let mut any_dark = false;
        let raw: Vec<f32> = depth
            .iter()
            .map(|z| {
                let dark = 1.0 - (z * (SINK_HEIGHTS + 1.0) - SINK_HEIGHTS).clamp(0.0, 1.0);
                any_dark |= dark > 0.0;
                dark
            })
            .collect();
        if !any_dark {
            return Self { contact, darkness: raw };
        }
        let sigma = contact.sigma_texels();
        let across = blur_horizontal(&raw, side, sigma.x, threads);
        Self { contact, darkness: blur_vertical(&across, side, sigma.y, threads) }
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

fn normalized_weights(reach: usize, sigma: f32) -> Vec<f32> {
    let inv_sigma = 1.0 / sigma;
    let mut weights: Vec<f32> = (0..=reach)
        .map(|tap| {
            let x = tap as f32 * inv_sigma;
            (-0.5 * x * x).exp()
        })
        .collect();
    let inv_total = 1.0 / (weights[0] + 2.0 * weights[1..].iter().sum::<f32>());
    for w in &mut weights {
        *w *= inv_total;
    }
    weights
}

fn blur_horizontal(source: &[f32], side: usize, sigma: f32, threads: usize) -> Vec<f32> {
    let reach = blur_reach(sigma, side);
    if reach == 0 {
        return source.to_vec();
    }
    let half_weights = normalized_weights(reach, sigma);
    let mut full_weights = Vec::with_capacity(reach * 2 + 1);
    for tap in (1..=reach).rev() {
        full_weights.push(half_weights[tap]);
    }
    full_weights.extend_from_slice(&half_weights);
    let mut out = vec![0.0; source.len()];
    let left_end = reach.min(side);
    let right_start = side.saturating_sub(reach).max(left_end);
    let blur_band = |start_row: usize, chunk: &mut [f32]| {
        for (local_y, dst_row) in chunk.chunks_exact_mut(side).enumerate() {
            let y = start_row + local_y;
            let src_row = &source[y * side..(y + 1) * side];
            for (x, cell) in dst_row[..left_end].iter_mut().enumerate() {
                let first = x.saturating_sub(reach);
                let last = (x + reach).min(side - 1);
                let mut sum = 0.0;
                for tap in first..=last {
                    sum += src_row[tap] * half_weights[tap.abs_diff(x)];
                }
                *cell = sum;
            }
            for x in left_end..right_start {
                dst_row[x] = dot_slice(&src_row[x - reach..x + reach + 1], &full_weights);
            }
            for x in right_start..side {
                let first = x.saturating_sub(reach);
                let last = (x + reach).min(side - 1);
                let mut sum = 0.0;
                for tap in first..=last {
                    sum += src_row[tap] * half_weights[tap.abs_diff(x)];
                }
                dst_row[x] = sum;
            }
        }
    };
    let workers = threads.clamp(1, side);
    if workers == 1 {
        blur_band(0, &mut out);
        return out;
    }
    let rows = side.div_ceil(workers);
    std::thread::scope(|scope| {
        for (band, chunk) in out.chunks_mut(rows * side).enumerate() {
            let start_row = band * rows;
            let blur_band = &blur_band;
            scope.spawn(move || blur_band(start_row, chunk));
        }
    });
    out
}

fn blur_vertical(source: &[f32], side: usize, sigma: f32, threads: usize) -> Vec<f32> {
    let reach = blur_reach(sigma, side);
    if reach == 0 {
        return source.to_vec();
    }
    let half_weights = normalized_weights(reach, sigma);
    let mut out = vec![0.0; source.len()];
    let blur_band = |start_row: usize, chunk: &mut [f32]| {
        for (local_y, dst_row) in chunk.chunks_exact_mut(side).enumerate() {
            let y = start_row + local_y;
            let first = y.saturating_sub(reach);
            let last = (y + reach).min(side - 1);
            for tap in first..=last {
                let weight = half_weights[tap.abs_diff(y)];
                let src_row = &source[tap * side..(tap + 1) * side];
                add_scaled_row(dst_row, src_row, weight);
            }
        }
    };
    let workers = threads.clamp(1, side);
    if workers == 1 {
        blur_band(0, &mut out);
        return out;
    }
    let rows = side.div_ceil(workers);
    std::thread::scope(|scope| {
        for (band, chunk) in out.chunks_mut(rows * side).enumerate() {
            let start_row = band * rows;
            let blur_band = &blur_band;
            scope.spawn(move || blur_band(start_row, chunk));
        }
    });
    out
}

#[inline(always)]
fn dot_slice(a: &[f32], b: &[f32]) -> f32 {
    #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
    {
        // SAFETY: `cfg(target_feature = "neon")` guarantees NEON support on this target.
        unsafe { simd_neon::dot_slice(a, b) }
    }
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: `is_x86_feature_detected!("avx2")` guarantees AVX2 support on this CPU.
            unsafe { simd_avx2::dot_slice(a, b) }
        } else if std::arch::is_x86_feature_detected!("sse4.1") {
            // SAFETY: `is_x86_feature_detected!("sse4.1")` guarantees SSE4.1 support on this CPU.
            unsafe { simd_sse41::dot_slice(a, b) }
        } else {
            dot_slice_scalar(a, b)
        }
    }
    #[cfg(not(any(all(target_arch = "aarch64", target_feature = "neon"), target_arch = "x86_64")))]
    dot_slice_scalar(a, b)
}

#[inline(always)]
fn add_scaled_row(dst: &mut [f32], src: &[f32], weight: f32) {
    #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
    {
        // SAFETY: `cfg(target_feature = "neon")` guarantees NEON support on this target.
        unsafe { simd_neon::add_scaled_row(dst, src, weight) };
    }
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: `is_x86_feature_detected!("avx2")` guarantees AVX2 support on this CPU.
            unsafe { simd_avx2::add_scaled_row(dst, src, weight) };
        } else if std::arch::is_x86_feature_detected!("sse4.1") {
            // SAFETY: `is_x86_feature_detected!("sse4.1")` guarantees SSE4.1 support on this CPU.
            unsafe { simd_sse41::add_scaled_row(dst, src, weight) };
        } else {
            add_scaled_row_scalar(dst, src, weight);
        }
    }
    #[cfg(not(any(all(target_arch = "aarch64", target_feature = "neon"), target_arch = "x86_64")))]
    add_scaled_row_scalar(dst, src, weight);
}

#[cfg(any(test, not(all(target_arch = "aarch64", target_feature = "neon"))))]
#[inline(always)]
fn dot_slice_scalar(a: &[f32], b: &[f32]) -> f32 {
    let mut sum = 0.0;
    for (&x, &y) in a.iter().zip(b) {
        sum += x * y;
    }
    sum
}

#[cfg(any(test, not(all(target_arch = "aarch64", target_feature = "neon"))))]
#[inline(always)]
fn add_scaled_row_scalar(dst: &mut [f32], src: &[f32], weight: f32) {
    for (d, &s) in dst.iter_mut().zip(src) {
        *d += s * weight;
    }
}

#[cfg(target_arch = "x86_64")]
mod simd_sse41 {
    use std::arch::x86_64::*;

    #[target_feature(enable = "sse4.1")]
    pub(super) unsafe fn dot_slice(a: &[f32], b: &[f32]) -> f32 {
        let len = a.len().min(b.len());
        let mut acc = _mm_setzero_ps();
        let mut i = 0usize;
        while i + 4 <= len {
            // SAFETY: `i + 4 <= len` keeps both 4-float loads in bounds.
            let (va, vb) = unsafe { (_mm_loadu_ps(a.as_ptr().add(i)), _mm_loadu_ps(b.as_ptr().add(i))) };
            acc = _mm_add_ps(acc, _mm_mul_ps(va, vb));
            i += 4;
        }
        let mut lanes = [0.0f32; 4];
        // SAFETY: `lanes` holds 4 contiguous `f32` elements.
        unsafe { _mm_storeu_ps(lanes.as_mut_ptr(), acc) };
        let mut sum = (lanes[0] + lanes[1]) + (lanes[2] + lanes[3]);
        while i < len {
            sum += a[i] * b[i];
            i += 1;
        }
        sum
    }

    #[target_feature(enable = "sse4.1")]
    pub(super) unsafe fn add_scaled_row(dst: &mut [f32], src: &[f32], weight: f32) {
        let len = dst.len().min(src.len());
        let w = _mm_set1_ps(weight);
        let mut i = 0usize;
        while i + 4 <= len {
            // SAFETY: `i + 4 <= len` keeps all 4-float loads and stores in bounds.
            unsafe {
                let d = _mm_loadu_ps(dst.as_ptr().add(i));
                let s = _mm_loadu_ps(src.as_ptr().add(i));
                _mm_storeu_ps(dst.as_mut_ptr().add(i), _mm_add_ps(d, _mm_mul_ps(s, w)));
            }
            i += 4;
        }
        while i < len {
            dst[i] += src[i] * weight;
            i += 1;
        }
    }
}

#[cfg(target_arch = "x86_64")]
mod simd_avx2 {
    use std::arch::x86_64::*;

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn dot_slice(a: &[f32], b: &[f32]) -> f32 {
        let len = a.len().min(b.len());
        let mut acc = _mm256_setzero_ps();
        let mut i = 0usize;
        while i + 8 <= len {
            // SAFETY: `i + 8 <= len` keeps both 8-float loads in bounds.
            let (va, vb) = unsafe { (_mm256_loadu_ps(a.as_ptr().add(i)), _mm256_loadu_ps(b.as_ptr().add(i))) };
            acc = _mm256_add_ps(acc, _mm256_mul_ps(va, vb));
            i += 8;
        }
        let mut lanes = [0.0f32; 8];
        // SAFETY: `lanes` holds 8 contiguous `f32` elements.
        unsafe { _mm256_storeu_ps(lanes.as_mut_ptr(), acc) };
        let mut sum =
            ((lanes[0] + lanes[4]) + (lanes[1] + lanes[5])) + ((lanes[2] + lanes[6]) + (lanes[3] + lanes[7]));
        while i < len {
            sum += a[i] * b[i];
            i += 1;
        }
        sum
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn add_scaled_row(dst: &mut [f32], src: &[f32], weight: f32) {
        let len = dst.len().min(src.len());
        let w = _mm256_set1_ps(weight);
        let mut i = 0usize;
        while i + 8 <= len {
            // SAFETY: `i + 8 <= len` keeps all 8-float loads and stores in bounds.
            unsafe {
                let d = _mm256_loadu_ps(dst.as_ptr().add(i));
                let s = _mm256_loadu_ps(src.as_ptr().add(i));
                _mm256_storeu_ps(dst.as_mut_ptr().add(i), _mm256_add_ps(d, _mm256_mul_ps(s, w)));
            }
            i += 8;
        }
        while i < len {
            dst[i] += src[i] * weight;
            i += 1;
        }
    }
}

#[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
mod simd_neon {
    use std::arch::aarch64::*;

    #[target_feature(enable = "neon")]
    pub(super) unsafe fn dot_slice(a: &[f32], b: &[f32]) -> f32 {
        let len = a.len().min(b.len());
        let mut acc = vdupq_n_f32(0.0);
        let mut i = 0usize;
        while i + 4 <= len {
            // SAFETY: `i + 4 <= len` keeps both 4-float loads in bounds.
            let (va, vb) = unsafe { (vld1q_f32(a.as_ptr().add(i)), vld1q_f32(b.as_ptr().add(i))) };
            acc = vaddq_f32(acc, vmulq_f32(va, vb));
            i += 4;
        }
        let mut sum = vaddvq_f32(acc);
        while i < len {
            sum += a[i] * b[i];
            i += 1;
        }
        sum
    }

    #[target_feature(enable = "neon")]
    pub(super) unsafe fn add_scaled_row(dst: &mut [f32], src: &[f32], weight: f32) {
        let len = dst.len().min(src.len());
        let w = vdupq_n_f32(weight);
        let mut i = 0usize;
        while i + 4 <= len {
            // SAFETY: `i + 4 <= len` keeps all 4-float loads and stores in bounds.
            unsafe {
                let d = vld1q_f32(dst.as_ptr().add(i));
                let s = vld1q_f32(src.as_ptr().add(i));
                vst1q_f32(dst.as_mut_ptr().add(i), vaddq_f32(d, vmulq_f32(s, w)));
            }
            i += 4;
        }
        while i < len {
            dst[i] += src[i] * weight;
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blur_reference(source: &[f32], side: usize, sigma: f32, step: usize) -> Vec<f32> {
        let reach = blur_reach(sigma, side);
        if reach == 0 {
            return source.to_vec();
        }
        let weights: Vec<f32> = (0..=reach).map(|tap| (-0.5 * (tap as f32 / sigma).powi(2)).exp()).collect();
        let total = weights[0] + 2.0 * weights[1..].iter().sum::<f32>();
        let mut out = vec![0.0; source.len()];
        for (at, cell) in out.iter_mut().enumerate() {
            let along = if step == 1 { at % side } else { at / side };
            let first = along.saturating_sub(reach);
            let last = (along + reach).min(side - 1);
            let start = at - along * step;
            let sum: f32 = (first..=last).map(|tap| source[start + tap * step] * weights[tap.abs_diff(along)]).sum();
            *cell = sum / total;
        }
        out
    }

    #[test]
    fn simd_separable_blur_matches_reference_and_is_thread_deterministic() {
        for (side, sigma) in [(16usize, 2.2f32), (37, 3.5), (16, 8.0)] {
            let source: Vec<f32> = (0..side * side)
                .map(|i| {
                    let x = (i % side) as f32;
                    let y = (i / side) as f32;
                    ((x * 0.37).sin() * (y * 0.23).cos() * 0.5 + 0.5).clamp(0.0, 1.0)
                })
                .collect();
            let h1 = blur_horizontal(&source, side, sigma, 1);
            let h4 = blur_horizontal(&source, side, sigma, 4);
            let href = blur_reference(&source, side, sigma, 1);
            assert_eq!(
                h1.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                h4.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                "horizontal 1T == 4T side={side} sigma={sigma}"
            );
            for (i, (&a, &b)) in h1.iter().zip(&href).enumerate() {
                assert!((a - b).abs() < 1e-5, "horizontal mismatch at {i}: {a} vs {b}");
            }
            let v1 = blur_vertical(&h1, side, sigma, 1);
            let v4 = blur_vertical(&h1, side, sigma, 4);
            let vref = blur_reference(&href, side, sigma, side);
            assert_eq!(
                v1.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                v4.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                "vertical 1T == 4T side={side} sigma={sigma}"
            );
            for (i, (&a, &b)) in v1.iter().zip(&vref).enumerate() {
                assert!((a - b).abs() < 1e-5, "vertical mismatch at {i}: {a} vs {b}");
            }
        }
    }

    #[test]
    fn simd_kernels_match_scalar() {
        let a: Vec<f32> = (0..35).map(|i| (i as f32 * 0.13).sin()).collect();
        let b: Vec<f32> = (0..35).map(|i| (i as f32 * 0.29).cos()).collect();
        let d_simd = dot_slice(&a, &b);
        let d_scalar = dot_slice_scalar(&a, &b);
        assert!((d_simd - d_scalar).abs() < 1e-5, "dot: {d_simd} vs {d_scalar}");

        let mut dst_simd = a.clone();
        let mut dst_scalar = a.clone();
        add_scaled_row(&mut dst_simd, &b, 0.375);
        add_scaled_row_scalar(&mut dst_scalar, &b, 0.375);
        for (i, (&x, &y)) in dst_simd.iter().zip(&dst_scalar).enumerate() {
            assert!((x - y).abs() < 1e-6, "axpy[{i}]: {x} vs {y}");
        }
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("sse4.1") {
            // SAFETY: `is_x86_feature_detected!("sse4.1")` guarantees SSE4.1 support on this CPU.
            let d_sse = unsafe { simd_sse41::dot_slice(&a, &b) };
            assert!((d_sse - d_scalar).abs() < 1e-5, "sse4.1 dot: {d_sse} vs {d_scalar}");
            let mut dst_sse = a.clone();
            // SAFETY: `is_x86_feature_detected!("sse4.1")` guarantees SSE4.1 support on this CPU.
            unsafe { simd_sse41::add_scaled_row(&mut dst_sse, &b, 0.375) };
            for (i, (&x, &y)) in dst_sse.iter().zip(&dst_scalar).enumerate() {
                assert!((x - y).abs() < 1e-6, "sse4.1 axpy[{i}]: {x} vs {y}");
            }
        }
    }
}
