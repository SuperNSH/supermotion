use moxcms::{ColorProfile, DataColorSpace, Layout, TransformOptions};

const SRGB_TOLERANCE: u8 = 1;

/// The pixels as sRGB, or nothing when the profile already is sRGB or cannot describe these pixels.
pub(crate) fn to_srgb(rgba: &[u8], icc: &[u8]) -> Option<Vec<u8>> {
    let profile = ColorProfile::new_from_slice(icc).ok()?;
    let probe = probe(profile.color_space == DataColorSpace::Gray);
    if convert(&probe, &profile)?.iter().zip(&probe).all(|(a, b)| a.abs_diff(*b) <= SRGB_TOLERANCE) {
        return None;
    }
    convert(rgba, &profile)
}

fn convert(rgba: &[u8], profile: &ColorProfile) -> Option<Vec<u8>> {
    let gray: Vec<u8>;
    let (source, layout) = match profile.color_space {
        DataColorSpace::Rgb => (rgba, Layout::Rgba),
        DataColorSpace::Gray if rgba.as_chunks::<4>().0.iter().all(|&[r, g, b, _]| r == g && g == b) => {
            gray = rgba.as_chunks::<4>().0.iter().flat_map(|pixel| [pixel[0], pixel[3]]).collect();
            (gray.as_slice(), Layout::GrayAlpha)
        }
        _ => return None,
    };
    let transform = profile
        .create_transform_8bit(layout, &ColorProfile::new_srgb(), Layout::Rgba, TransformOptions::default())
        .ok()?;
    let mut srgb = vec![0; rgba.len()];
    transform.transform(source, &mut srgb).ok()?;
    Some(srgb)
}

fn probe(gray: bool) -> Vec<u8> {
    const LEVELS: [u8; 6] = [0, 51, 102, 153, 204, 255];
    if gray {
        return LEVELS.iter().flat_map(|&level| [level, level, level, 255]).collect();
    }
    let mut probe = Vec::with_capacity(LEVELS.len().pow(3) * 4);
    for r in LEVELS {
        for g in LEVELS {
            for b in LEVELS {
                probe.extend_from_slice(&[r, g, b, 255]);
            }
        }
    }
    probe
}
