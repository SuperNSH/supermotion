use image::{DynamicImage, RgbaImage};

use crate::{
    Error, Result,
    icc::to_srgb,
    scene::{Decoded, decode_encoded},
};

pub struct ImageGrid {
    pub values: Vec<f64>,
    pub colors: Vec<[u8; 4]>,
}

pub fn image_grid(bytes: &[u8], columns: u32, rows: u32) -> Result<ImageGrid> {
    let Decoded { width, height, rgba, icc, orientation, .. } = decode_encoded(bytes, "an image")?;
    let rgba = icc.and_then(|icc| to_srgb(&rgba, &icc)).unwrap_or(rgba);
    let stored = RgbaImage::from_raw(width, height, rgba).ok_or_else(|| Error::new("an image has too few pixels"))?;
    let mut upright = DynamicImage::ImageRgba8(stored);
    // why: Skia, which paints <Img>, ignores the eXIf chunk of a PNG.
    if !bytes.starts_with(b"\x89PNG") {
        upright.apply_orientation(orientation);
    }
    let (width, height, rgba) = (upright.width(), upright.height(), upright.into_rgba8().into_raw());
    let span = |index: u32, cells: u32, pixels: u32| {
        let start = u64::from(index) * u64::from(pixels) / u64::from(cells);
        let end = u64::from(index + 1) * u64::from(pixels) / u64::from(cells);
        start..end.max(start + 1)
    };
    let mut grid = ImageGrid { values: Vec::new(), colors: Vec::new() };
    for row in 0..rows {
        for column in 0..columns {
            let (mut colour, mut alpha, mut count) = ([0u64; 3], 0u64, 0u64);
            for y in span(row, rows, height) {
                for x in span(column, columns, width) {
                    let pixel = &rgba[(y * u64::from(width) + x) as usize * 4..][..4];
                    let weight = u64::from(pixel[3]);
                    for (sum, &channel) in colour.iter_mut().zip(pixel) {
                        *sum += u64::from(channel) * weight;
                    }
                    alpha += weight;
                    count += 1;
                }
            }
            let [r, g, b] = colour.map(|sum| (sum + alpha / 2).checked_div(alpha).unwrap_or(0));
            let opacity = (alpha + count / 2) / count;
            grid.colors.push([r as u8, g as u8, b as u8, opacity as u8]);
            grid.values.push(((2126 * r + 7152 * g + 722 * b) * opacity) as f64 / f64::from(10_000 * 255 * 255));
        }
    }
    Ok(grid)
}
