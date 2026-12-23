use skia_safe::{AlphaType, ColorSpace, ColorType, Data, Image, ImageInfo, image::CachingHint, images};

const MAX_PIXELS: i64 = 1 << 28;

pub(crate) fn decode_srgb(bytes: &[u8]) -> Result<Image, String> {
    let unreadable = || format!("{} bytes are not a decodable image", bytes.len());
    let image = Image::from_encoded(Data::new_copy(bytes)).ok_or_else(unreadable)?;
    let (width, height) = (image.width(), image.height());
    if i64::from(width) * i64::from(height) > MAX_PIXELS {
        return Err(format!("the image of {width}x{height} is over the limit of {MAX_PIXELS} pixels"));
    }
    // why: Skia also makes a colour space of a PNG's gAMA and cHRM chunks; only an ICC profile is honoured here.
    let profiled = image.color_space().is_some_and(|space| !space.is_srgb()) && embeds_icc_profile(bytes);
    if !profiled {
        return Ok(image);
    }
    let size = image.dimensions();
    let alpha = if image.is_opaque() { AlphaType::Opaque } else { AlphaType::Premul };
    let srgb = ImageInfo::new(size, ColorType::N32, alpha, ColorSpace::new_srgb());
    let row_bytes = srgb.min_row_bytes();
    let mut pixels = vec![0u8; srgb.compute_byte_size(row_bytes)];
    if !image.read_pixels(&srgb, &mut pixels, row_bytes, (0, 0), CachingHint::Disallow) {
        return Err(unreadable());
    }
    images::raster_from_data(&srgb.with_color_space(None), Data::new_copy(&pixels), row_bytes).ok_or_else(unreadable)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_with_too_many_pixels_is_refused_by_its_header() {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        for (kind, body) in [
            (b"IHDR", [60_000u32.to_be_bytes(), 60_000u32.to_be_bytes(), [8, 0, 0, 0]].concat().as_slice()),
            (b"IDAT", &[0x78, 0x9c, 0x63, 0x60]),
        ] {
            let body = if kind == b"IHDR" { [body, &[0]].concat() } else { body.to_vec() };
            let mut checked = flate2::Crc::new();
            checked.update(&[kind.as_slice(), &body].concat());
            png.extend((body.len() as u32).to_be_bytes());
            png.extend(kind);
            png.extend(&body);
            png.extend(checked.sum().to_be_bytes());
        }
        let error = decode_srgb(&png).expect_err("too large");
        assert!(error.contains("60000x60000") && error.contains("over the limit"), "{error}");
        assert!(decode_srgb(b"text").expect_err("no image").contains("not a decodable image"));
    }
}
