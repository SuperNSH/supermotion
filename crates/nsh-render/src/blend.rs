// why: the platform pow differs in the last bit between machines, so the curve is a fixed table.
pub const SRGB_TO_LINEAR: [u16; 256] = [
    0, 20, 40, 60, 80, 99, 119, 139, 159, 179, 199, 219, 241, 264, 288, 313, 340, 367, 396, 427, 458, 491, 526, 562,
    599, 637, 677, 718, 761, 805, 851, 898, 947, 997, 1048, 1101, 1156, 1212, 1270, 1330, 1391, 1453, 1517, 1583, 1651,
    1720, 1790, 1863, 1937, 2013, 2090, 2170, 2250, 2333, 2418, 2504, 2592, 2681, 2773, 2866, 2961, 3058, 3157, 3258,
    3360, 3464, 3570, 3678, 3788, 3900, 4014, 4129, 4247, 4366, 4488, 4611, 4736, 4864, 4993, 5124, 5257, 5392, 5530,
    5669, 5810, 5953, 6099, 6246, 6395, 6547, 6700, 6856, 7014, 7174, 7335, 7500, 7666, 7834, 8004, 8177, 8352, 8528,
    8708, 8889, 9072, 9258, 9445, 9635, 9828, 10022, 10219, 10417, 10619, 10822, 11028, 11235, 11446, 11658, 11873,
    12090, 12309, 12530, 12754, 12980, 13209, 13440, 13673, 13909, 14146, 14387, 14629, 14874, 15122, 15371, 15623,
    15878, 16135, 16394, 16656, 16920, 17187, 17456, 17727, 18001, 18277, 18556, 18837, 19121, 19407, 19696, 19987,
    20281, 20577, 20876, 21177, 21481, 21787, 22096, 22407, 22721, 23038, 23357, 23678, 24002, 24329, 24658, 24990,
    25325, 25662, 26001, 26344, 26688, 27036, 27386, 27739, 28094, 28452, 28813, 29176, 29542, 29911, 30282, 30656,
    31033, 31412, 31794, 32179, 32567, 32957, 33350, 33745, 34143, 34544, 34948, 35355, 35764, 36176, 36591, 37008,
    37429, 37852, 38278, 38706, 39138, 39572, 40009, 40449, 40891, 41337, 41785, 42236, 42690, 43147, 43606, 44069,
    44534, 45002, 45473, 45947, 46423, 46903, 47385, 47871, 48359, 48850, 49344, 49841, 50341, 50844, 51349, 51858,
    52369, 52884, 53401, 53921, 54445, 54971, 55500, 56032, 56567, 57105, 57646, 58190, 58737, 59287, 59840, 60396,
    60955, 61517, 62082, 62650, 63221, 63795, 64372, 64952, 65535,
];

pub static LINEAR_TO_SRGB: [u8; 65536] = linear_to_srgb();

const fn linear_to_srgb() -> [u8; 65536] {
    let mut table = [0u8; 65536];
    let mut level = 0usize;
    let mut value = 0usize;
    while value < table.len() {
        while level < 255 && value >= (SRGB_TO_LINEAR[level] as usize + SRGB_TO_LINEAR[level + 1] as usize).div_ceil(2)
        {
            level += 1;
        }
        table[value] = level as u8;
        value += 1;
    }
    table
}

pub fn accumulate(pixels: &[u8], weight: u32, sums: &mut [u32], opaque: bool) {
    let pixels = pixels.as_chunks::<4>().0;
    let sums = sums.as_chunks_mut::<4>().0;
    if opaque {
        accumulate_opaque(pixels, weight, sums);
    } else {
        accumulate_general(pixels, weight, sums);
    }
}

#[cfg(any(test, not(target_arch = "aarch64")))]
fn accumulate_opaque_scalar(pixels: &[[u8; 4]], weight: u32, sums: &mut [[u32; 4]]) {
    for (pixel, sum) in pixels.iter().zip(sums.iter_mut()) {
        for channel in 0..3 {
            sum[channel] += weight * u32::from(SRGB_TO_LINEAR[usize::from(pixel[channel])]);
        }
        sum[3] += weight * u32::from(u8::MAX);
    }
}

#[cfg(any(test, not(target_arch = "aarch64")))]
fn accumulate_general_scalar(pixels: &[[u8; 4]], weight: u32, sums: &mut [[u32; 4]]) {
    for (pixel, sum) in pixels.iter().zip(sums.iter_mut()) {
        let alpha = u32::from(pixel[3]);
        for channel in 0..3 {
            let linear = u32::from(SRGB_TO_LINEAR[usize::from(pixel[channel])]);
            sum[channel] += weight * ((linear * alpha + 127) / 255);
        }
        sum[3] += weight * alpha;
    }
}

fn accumulate_opaque(pixels: &[[u8; 4]], weight: u32, sums: &mut [[u32; 4]]) {
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: NEON is mandatory on all aarch64 targets.
        unsafe { accumulate_opaque_neon(pixels, weight, sums) };
    }
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") {
        // SAFETY: guarded by runtime AVX2 feature detection.
        unsafe { accumulate_opaque_avx2(pixels, weight, sums) };
        return;
    }
    #[cfg(not(target_arch = "aarch64"))]
    accumulate_opaque_scalar(pixels, weight, sums);
}

fn accumulate_general(pixels: &[[u8; 4]], weight: u32, sums: &mut [[u32; 4]]) {
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: NEON is mandatory on all aarch64 targets.
        unsafe { accumulate_general_neon(pixels, weight, sums) };
    }
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") {
        // SAFETY: guarded by runtime AVX2 feature detection.
        unsafe { accumulate_general_avx2(pixels, weight, sums) };
        return;
    }
    #[cfg(not(target_arch = "aarch64"))]
    accumulate_general_scalar(pixels, weight, sums);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn accumulate_opaque_neon(pixels: &[[u8; 4]], weight: u32, sums: &mut [[u32; 4]]) {
    use std::arch::aarch64::{vdupq_n_u32, vld1q_u32, vmlaq_u32, vst1q_u32};
    let w_vec = vdupq_n_u32(weight);
    for (pixel, sum) in pixels.iter().zip(sums.iter_mut()) {
        let lin = [
            u32::from(SRGB_TO_LINEAR[usize::from(pixel[0])]),
            u32::from(SRGB_TO_LINEAR[usize::from(pixel[1])]),
            u32::from(SRGB_TO_LINEAR[usize::from(pixel[2])]),
            u32::from(u8::MAX),
        ];
        // SAFETY: lin and sum each contain 4 contiguous u32 elements.
        unsafe {
            let cur = vld1q_u32(sum.as_ptr());
            let val = vld1q_u32(lin.as_ptr());
            vst1q_u32(sum.as_mut_ptr(), vmlaq_u32(cur, val, w_vec));
        }
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn accumulate_general_neon(pixels: &[[u8; 4]], weight: u32, sums: &mut [[u32; 4]]) {
    use std::arch::aarch64::{
        vaddq_u32, vdupq_n_u32, vld1q_u32, vmlaq_u32, vmulq_n_u32, vqdmulhq_n_s32, vreinterpretq_s32_u32,
        vreinterpretq_u32_s32, vsetq_lane_u32, vst1q_u32,
    };
    const DIV255_HALF_MAGIC: i32 = 0x0080_8081;
    let w_vec = vdupq_n_u32(weight);
    let round = vdupq_n_u32(127);
    for (pixel, sum) in pixels.iter().zip(sums.iter_mut()) {
        let alpha = u32::from(pixel[3]);
        if alpha == 0 {
            continue;
        }
        let lin = [
            u32::from(SRGB_TO_LINEAR[usize::from(pixel[0])]),
            u32::from(SRGB_TO_LINEAR[usize::from(pixel[1])]),
            u32::from(SRGB_TO_LINEAR[usize::from(pixel[2])]),
            u32::from(u8::MAX),
        ];
        // SAFETY: lin and sum each contain 4 contiguous u32 elements; prod <= 16_711_552 so signed qdmulh matches unsigned (x * 0x0101_0102) >> 32.
        unsafe {
            let cur = vld1q_u32(sum.as_ptr());
            let val = if alpha == 255 {
                vld1q_u32(lin.as_ptr())
            } else {
                let prod = vaddq_u32(vmulq_n_u32(vld1q_u32(lin.as_ptr()), alpha), round);
                let premul = vreinterpretq_u32_s32(vqdmulhq_n_s32(vreinterpretq_s32_u32(prod), DIV255_HALF_MAGIC));
                vsetq_lane_u32::<3>(alpha, premul)
            };
            vst1q_u32(sum.as_mut_ptr(), vmlaq_u32(cur, val, w_vec));
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn accumulate_opaque_avx2(pixels: &[[u8; 4]], weight: u32, sums: &mut [[u32; 4]]) {
    use std::arch::x86_64::{
        _mm256_add_epi32, _mm256_loadu_si256, _mm256_mullo_epi32, _mm256_set1_epi32, _mm256_storeu_si256,
    };
    let w_vec = _mm256_set1_epi32(weight as i32);
    let len = pixels.len().min(sums.len());
    let pairs = len / 2;
    for i in 0..pairs {
        let p0 = pixels[i * 2];
        let p1 = pixels[i * 2 + 1];
        let vals = [
            u32::from(SRGB_TO_LINEAR[usize::from(p0[0])]),
            u32::from(SRGB_TO_LINEAR[usize::from(p0[1])]),
            u32::from(SRGB_TO_LINEAR[usize::from(p0[2])]),
            u32::from(u8::MAX),
            u32::from(SRGB_TO_LINEAR[usize::from(p1[0])]),
            u32::from(SRGB_TO_LINEAR[usize::from(p1[1])]),
            u32::from(SRGB_TO_LINEAR[usize::from(p1[2])]),
            u32::from(u8::MAX),
        ];
        let sum_ptr = sums[i * 2].as_mut_ptr() as *mut std::arch::x86_64::__m256i;
        // SAFETY: pairs * 2 <= len so 2 contiguous [u32; 4] elements are valid.
        unsafe {
            let cur = _mm256_loadu_si256(sum_ptr);
            let lin = _mm256_loadu_si256(vals.as_ptr() as *const std::arch::x86_64::__m256i);
            let acc = _mm256_add_epi32(cur, _mm256_mullo_epi32(lin, w_vec));
            _mm256_storeu_si256(sum_ptr, acc);
        }
    }
    if !len.is_multiple_of(2) {
        accumulate_opaque_scalar(&pixels[pairs * 2..len], weight, &mut sums[pairs * 2..len]);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn accumulate_general_avx2(pixels: &[[u8; 4]], weight: u32, sums: &mut [[u32; 4]]) {
    use std::arch::x86_64::{
        _mm256_add_epi32, _mm256_blend_epi32, _mm256_loadu_si256, _mm256_mul_epu32, _mm256_mullo_epi32,
        _mm256_set_epi32, _mm256_set1_epi32, _mm256_srli_epi64, _mm256_storeu_si256,
    };
    const DIV255_MAGIC: i32 = 0x0101_0102;
    let w_vec = _mm256_set1_epi32(weight as i32);
    let m_vec = _mm256_set1_epi32(DIV255_MAGIC);
    let round = _mm256_set1_epi32(127);
    let len = pixels.len().min(sums.len());
    let pairs = len / 2;
    for i in 0..pairs {
        let p0 = pixels[i * 2];
        let p1 = pixels[i * 2 + 1];
        let a0 = u32::from(p0[3]);
        let a1 = u32::from(p1[3]);
        if a0 == 0 && a1 == 0 {
            continue;
        }
        let vals = [
            u32::from(SRGB_TO_LINEAR[usize::from(p0[0])]),
            u32::from(SRGB_TO_LINEAR[usize::from(p0[1])]),
            u32::from(SRGB_TO_LINEAR[usize::from(p0[2])]),
            0,
            u32::from(SRGB_TO_LINEAR[usize::from(p1[0])]),
            u32::from(SRGB_TO_LINEAR[usize::from(p1[1])]),
            u32::from(SRGB_TO_LINEAR[usize::from(p1[2])]),
            0,
        ];
        let alphas =
            _mm256_set_epi32(a1 as i32, a1 as i32, a1 as i32, a1 as i32, a0 as i32, a0 as i32, a0 as i32, a0 as i32);
        let sum_ptr = sums[i * 2].as_mut_ptr() as *mut std::arch::x86_64::__m256i;
        // SAFETY: pairs * 2 <= len so 2 contiguous [u32; 4] elements are valid.
        unsafe {
            let lin = _mm256_loadu_si256(vals.as_ptr() as *const std::arch::x86_64::__m256i);
            let prod = _mm256_add_epi32(_mm256_mullo_epi32(lin, alphas), round);
            let even = _mm256_srli_epi64::<32>(_mm256_mul_epu32(prod, m_vec));
            let odd = _mm256_mul_epu32(_mm256_srli_epi64::<32>(prod), m_vec);
            let div = _mm256_blend_epi32::<0xAA>(even, odd);
            let premul = _mm256_blend_epi32::<0x88>(div, alphas);
            let cur = _mm256_loadu_si256(sum_ptr);
            _mm256_storeu_si256(sum_ptr, _mm256_add_epi32(cur, _mm256_mullo_epi32(premul, w_vec)));
        }
    }
    if !len.is_multiple_of(2) {
        accumulate_general_scalar(&pixels[pairs * 2..len], weight, &mut sums[pairs * 2..len]);
    }
}

pub const STRIP_PIXELS: usize = 1024;
const STRIP_SAMPLES: usize = STRIP_PIXELS * 4;

pub fn blend_frames(frames: &[(&[u8], u32, bool)], total: u32, out: &mut [u8]) {
    if total == 0 {
        out.fill(0);
        return;
    }
    let len = out.len() & !3;
    let mut sums = [0u32; STRIP_SAMPLES];
    let mut offset = 0;
    while offset < len {
        let chunk_len = (len - offset).min(STRIP_SAMPLES);
        let strip_sums = &mut sums[..chunk_len];
        strip_sums.fill(0);
        for &(pixels, weight, opaque) in frames {
            if weight == 0 || offset >= pixels.len() {
                continue;
            }
            let end = (offset + chunk_len).min(pixels.len() & !3);
            let count = end - offset;
            accumulate(&pixels[offset..end], weight, &mut strip_sums[..count], opaque);
        }
        resolve(strip_sums, total, &mut out[offset..offset + chunk_len]);
        offset += chunk_len;
    }
}

pub fn resolve(sums: &[u32], total: u32, out: &mut [u8]) {
    if total == 0 {
        out.fill(0);
        return;
    }
    let half = total / 2;
    if total.is_power_of_two() {
        let shift = total.trailing_zeros();
        for (sum, pixel) in sums.as_chunks::<4>().0.iter().zip(out.as_chunks_mut::<4>().0.iter_mut()) {
            let alpha = (sum[3] + half) >> shift;
            if alpha == 0 {
                *pixel = [0, 0, 0, 0];
                continue;
            }
            if alpha == 255 {
                let r = ((sum[0] + half) >> shift).min(65535) as usize;
                let g = ((sum[1] + half) >> shift).min(65535) as usize;
                let b = ((sum[2] + half) >> shift).min(65535) as usize;
                *pixel = [LINEAR_TO_SRGB[r], LINEAR_TO_SRGB[g], LINEAR_TO_SRGB[b], 255];
                continue;
            }
            let alpha_half = alpha / 2;
            let mut straight = [0u8; 4];
            for channel in 0..3 {
                let premultiplied = (sum[channel] + half) >> shift;
                let linear = ((premultiplied * 255 + alpha_half) / alpha).min(65535);
                straight[channel] = LINEAR_TO_SRGB[linear as usize];
            }
            straight[3] = alpha as u8;
            *pixel = straight;
        }
        return;
    }
    for (sum, pixel) in sums.as_chunks::<4>().0.iter().zip(out.as_chunks_mut::<4>().0.iter_mut()) {
        let alpha = (sum[3] + half) / total;
        if alpha == 0 {
            *pixel = [0, 0, 0, 0];
            continue;
        }
        if alpha == 255 {
            let r = ((sum[0] + half) / total).min(65535) as usize;
            let g = ((sum[1] + half) / total).min(65535) as usize;
            let b = ((sum[2] + half) / total).min(65535) as usize;
            *pixel = [LINEAR_TO_SRGB[r], LINEAR_TO_SRGB[g], LINEAR_TO_SRGB[b], 255];
            continue;
        }
        let alpha_half = alpha / 2;
        let mut straight = [0u8; 4];
        for channel in 0..3 {
            let premultiplied = (sum[channel] + half) / total;
            let linear = ((premultiplied * 255 + alpha_half) / alpha).min(65535);
            straight[channel] = LINEAR_TO_SRGB[linear as usize];
        }
        straight[3] = alpha as u8;
        *pixel = straight;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blend_with_no_total_weight_is_transparent() {
        let mut out = [7u8; 8];
        resolve(&[3, 3, 3, 3, 0, 0, 0, 0], 0, &mut out);
        assert_eq!(out, [0; 8]);
    }

    #[test]
    fn a_blend_of_one_level_returns_that_level() {
        for level in 0..=255u8 {
            let mut sums = vec![0u32; 4];
            accumulate(&[level, level, level, 255], 3, &mut sums, true);
            let mut out = [0u8; 4];
            resolve(&sums, 3, &mut out);
            assert_eq!(out, [level, level, level, 255], "level {level}");
        }
    }

    #[test]
    fn a_blend_of_black_and_white_averages_in_linear_light() {
        // why: half of linear light is about 188 in sRGB; averaging the 8-bit levels would give 128.
        let mut sums = vec![0u32; 4];
        accumulate(&[0, 0, 0, 255], 1, &mut sums, true);
        accumulate(&[255, 255, 255, 255], 1, &mut sums, true);
        let mut out = [0u8; 4];
        resolve(&sums, 2, &mut out);
        assert!((187..=188).contains(&out[0]), "{out:?}");
        assert_eq!(out[3], 255);
    }

    #[test]
    fn a_clear_sub_frame_only_lowers_the_alpha() {
        let mut sums = vec![0u32; 4];
        accumulate(&[255, 0, 0, 255], 1, &mut sums, true);
        accumulate(&[0, 0, 0, 0], 1, &mut sums, false);
        let mut out = [0u8; 4];
        resolve(&sums, 2, &mut out);
        assert!(out[0] >= 253 && out[1] == 0 && out[2] == 0, "{out:?}");
        assert_eq!(out[3], 128);
    }

    #[test]
    fn the_srgb_tables_invert_each_other_on_every_level() {
        for level in 0..=255usize {
            assert_eq!(usize::from(LINEAR_TO_SRGB[usize::from(SRGB_TO_LINEAR[level])]), level);
        }
    }

    fn noise(seed: u32) -> impl FnMut() -> u8 {
        let mut state = seed;
        move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        }
    }

    #[test]
    fn accumulate_gives_the_general_sums_for_mixed_and_for_opaque_pixels() {
        let mut next = noise(99);
        let mut mixed = Vec::new();
        for index in 0..256 {
            let alpha = if index % 3 == 0 { 255 } else { next() };
            mixed.extend_from_slice(&[next(), next(), next(), alpha]);
        }
        let mut opaque = Vec::new();
        for _ in 0..256 {
            opaque.extend_from_slice(&[next(), next(), next(), 255]);
        }
        for (pixels, is_opaque) in [(&mixed, false), (&opaque, true)] {
            let mut fast = vec![0u32; pixels.len()];
            let mut general = vec![0u32; pixels.len()];
            accumulate(pixels, 3, &mut fast, is_opaque);
            let (pixel_chunks, sum_chunks) = (pixels.as_chunks::<4>().0, general.as_chunks_mut::<4>().0);
            accumulate_general_scalar(pixel_chunks, 3, sum_chunks);
            assert_eq!(fast, general);
        }
    }

    #[test]
    fn simd_accumulate_matches_scalar_across_edge_alphas_and_levels() {
        let mut pixels = Vec::new();
        for alpha in 0..=255u8 {
            let level = alpha.wrapping_mul(37);
            pixels.extend_from_slice(&[level, 255 - level, alpha, alpha]);
        }
        for level in [0u8, 1, 127, 128, 188, 254, 255] {
            for alpha in [0u8, 1, 65, 127, 128, 129, 130, 192, 254, 255] {
                pixels.extend_from_slice(&[level, 255 - level, 128, alpha]);
            }
        }
        pixels.extend_from_slice(&[255, 128, 64, 173]);
        for weight in [1u32, 3, 16] {
            let mut simd = vec![0u32; pixels.len()];
            let mut scalar = vec![0u32; pixels.len()];
            accumulate(&pixels, weight, &mut simd, false);
            accumulate_general_scalar(pixels.as_chunks::<4>().0, weight, scalar.as_chunks_mut::<4>().0);
            assert_eq!(simd, scalar, "general weight {weight}");

            simd.fill(0);
            scalar.fill(0);
            accumulate(&pixels, weight, &mut simd, true);
            accumulate_opaque_scalar(pixels.as_chunks::<4>().0, weight, scalar.as_chunks_mut::<4>().0);
            assert_eq!(simd, scalar, "opaque weight {weight}");
        }
    }

    #[test]
    fn resolve_power_of_two_matches_reference_division() {
        let mut next = noise(42);
        let mut sums = vec![0u32; 512 * 4];
        for _ in 0..16 {
            let mut frame = vec![0u8; 512 * 4];
            for px in frame.as_chunks_mut::<4>().0 {
                *px = [next(), next(), next(), next()];
            }
            accumulate(&frame, 1, &mut sums, false);
        }
        for total in [1u32, 2, 4, 8, 16, 3, 15] {
            let mut got = vec![0u8; sums.len()];
            resolve(&sums, total, &mut got);
            let half = total / 2;
            let mut expected = vec![0u8; sums.len()];
            for (sum, pixel) in sums.as_chunks::<4>().0.iter().zip(expected.as_chunks_mut::<4>().0.iter_mut()) {
                let alpha = (sum[3] + half) / total;
                if alpha == 0 {
                    *pixel = [0, 0, 0, 0];
                    continue;
                }
                for channel in 0..3 {
                    let premultiplied = (sum[channel] + half) / total;
                    let linear = ((premultiplied * 255 + alpha / 2) / alpha).min(65535);
                    pixel[channel] = LINEAR_TO_SRGB[linear as usize];
                }
                pixel[3] = alpha as u8;
            }
            assert_eq!(got, expected, "total {total}");
        }
    }

    #[test]
    fn blend_frames_matches_full_frame_accumulate_and_resolve() {
        let mut next = noise(1337);
        let pixel_count = STRIP_PIXELS * 2 + 37;
        let len = pixel_count * 4;
        let make_frame = |next: &mut dyn FnMut() -> u8, opaque: bool| {
            let mut frame = vec![0u8; len];
            for px in frame.as_chunks_mut::<4>().0 {
                *px = [next(), next(), next(), if opaque { 255 } else { next() }];
            }
            frame
        };
        let f0 = make_frame(&mut next, false);
        let f1 = make_frame(&mut next, true);
        let f2 = make_frame(&mut next, false);
        let f3 = make_frame(&mut next, true);
        let frames: Vec<(&[u8], u32, bool)> = vec![(&f0, 1, false), (&f1, 0, true), (&f2, 3, false), (&f3, 4, true)];
        let total = 8;

        let mut sums = vec![0u32; len];
        for &(pixels, weight, opaque) in &frames {
            accumulate(pixels, weight, &mut sums, opaque);
        }
        let mut expected = vec![0u8; len];
        resolve(&sums, total, &mut expected);

        let mut fused = vec![0xAAu8; len];
        blend_frames(&frames, total, &mut fused);
        assert_eq!(fused, expected);

        let mut empty_out = vec![0x55u8; len];
        blend_frames(&[], total, &mut empty_out);
        assert!(empty_out.iter().all(|&b| b == 0));

        let mut zero_total_out = vec![0x77u8; len];
        blend_frames(&frames, 0, &mut zero_total_out);
        assert!(zero_total_out.iter().all(|&b| b == 0));
    }
}
