use skia_safe::{AlphaType, ColorSpace, ColorType, Data, Image, ImageInfo, image::CachingHint, images};

/// Decodes an encoded raster image to sRGB numbers without a colour space, as every surface here takes them.
pub(crate) fn decode_srgb(bytes: &[u8]) -> Option<Image> {
    let image = Image::from_encoded(Data::new_copy(bytes))?;
    // why: Skia also makes a colour space of a PNG's gAMA and cHRM chunks; only an ICC profile is honoured here.
    let profiled = image.color_space().is_some_and(|space| !space.is_srgb()) && embeds_icc_profile(bytes);
    if !profiled {
        return Some(image);
    }
    let size = image.dimensions();
    let alpha = if image.is_opaque() { AlphaType::Opaque } else { AlphaType::Premul };
    let srgb = ImageInfo::new(size, ColorType::N32, alpha, ColorSpace::new_srgb());
    let row_bytes = srgb.min_row_bytes();
    let mut pixels = vec![0u8; srgb.compute_byte_size(row_bytes)];
    if !image.read_pixels(&srgb, &mut pixels, row_bytes, (0, 0), CachingHint::Disallow) {
        return None;
    }
    images::raster_from_data(&srgb.with_color_space(None), Data::new_copy(&pixels), row_bytes)
}

fn embeds_icc_profile(bytes: &[u8]) -> bool {
    let holds = |bytes: &[u8], marker: &[u8]| bytes.windows(marker.len()).any(|window| window == marker);
    if bytes.starts_with(b"\x89PNG") {
        let pixels = bytes.windows(4).position(|window| window == b"IDAT").unwrap_or(bytes.len());
        return holds(&bytes[..pixels], b"iCCP");
    }
    if bytes.starts_with(b"RIFF") {
        // why: an extended WebP puts its profile right after the 30 bytes of its RIFF and VP8X headers.
        return bytes.get(30..34) == Some(b"ICCP");
    }
    holds(bytes, b"ICC_PROFILE\0")
}
