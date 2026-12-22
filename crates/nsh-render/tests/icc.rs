use std::sync::Arc;

use nsh_render::{Painter, runtime_shader::decode_image_pixels};
use nsh_scene::{
    DisplayItem, DisplayList,
    display::{AxisPosition, ImageFit, ImageItem, Radii, Rect, Rgba, Size},
};
use skia_safe::{
    AlphaType, ColorSpace, ColorType, Data, EncodedImageFormat, ImageInfo, images, named_gamut, named_transfer_fn,
};

const SIDE: u32 = 16;
const SRGB_RED: [u8; 3] = [220, 40, 40];
const SRGB_RED_IN_P3: [u8; 3] = [202, 59, 51];

fn display_p3() -> ColorSpace {
    ColorSpace::new_rgb(&named_transfer_fn::SRGB, &named_gamut::DISPLAY_P3).expect("Display P3")
}

fn encoded([r, g, b]: [u8; 3], space: Option<ColorSpace>, format: EncodedImageFormat) -> Vec<u8> {
    let info = ImageInfo::new((SIDE as i32, SIDE as i32), ColorType::RGBA8888, AlphaType::Opaque, space);
    let pixels = [r, g, b, 255].repeat((SIDE * SIDE) as usize);
    images::raster_from_data(&info, Data::new_copy(&pixels), SIDE as usize * 4)
        .and_then(|image| image.encode(None, format, 100))
        .expect("an encoded image")
        .as_bytes()
        .to_vec()
}

fn painted(mut painter: Painter, image: &[u8]) -> [u8; 3] {
    let side = SIDE as f32;
    let mut list = DisplayList::new(Size::new(side, side), 1.0, Rgba::BLACK);
    list.push(DisplayItem::Image(Box::new(ImageItem {
        rect: Rect::new(0.0, 0.0, side, side),
        radii: Radii::default(),
        key: Arc::from("icc"),
        data: Some(Arc::from(image)),
        fit: ImageFit::Stretch,
        natural_size: None,
        position_x: AxisPosition::CENTER,
        position_y: AxisPosition::CENTER,
        opacity: 1.0,
        tint: None,
        blur: 0.0,
        pixelated: false,
        pixels: None,
    })));
    let mut frame = vec![0; (SIDE * SIDE * 4) as usize];
    painter.paint(&list, &mut frame).expect("a frame");
    center(&frame)
}

fn center(rgba: &[u8]) -> [u8; 3] {
    let at = ((SIDE / 2 * SIDE + SIDE / 2) * 4) as usize;
    [rgba[at], rgba[at + 1], rgba[at + 2]]
}

fn close(a: [u8; 3], b: [u8; 3], tolerance: u8) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= tolerance)
}

fn painters() -> Vec<(&'static str, Painter)> {
    let mut painters = vec![("cpu", Painter::new())];
    match Painter::with_gpu() {
        Ok(gpu) => painters.push(("gpu", gpu)),
        Err(error) if cfg!(target_os = "macos") => panic!("a Mac has a Metal device: {error}"),
        Err(_) => {}
    }
    painters
}

#[test]
fn a_display_p3_image_is_painted_as_its_srgb_colour_on_both_painters() {
    for (format, tolerance) in
        [(EncodedImageFormat::PNG, 1), (EncodedImageFormat::JPEG, 4), (EncodedImageFormat::WEBP, 2)]
    {
        let image = encoded(SRGB_RED_IN_P3, Some(display_p3()), format);
        for (name, painter) in painters() {
            let shown = painted(painter, &image);
            assert!(close(shown, SRGB_RED, tolerance), "{format:?} on the {name} painter: {shown:?}");
        }
    }
}

#[test]
fn a_shader_or_lottie_image_with_a_profile_decodes_to_srgb() {
    let image = encoded(SRGB_RED_IN_P3, Some(display_p3()), EncodedImageFormat::PNG);
    let pixels = decode_image_pixels(&image, None, None).expect("decodes");
    let shown = center(pixels.rgba.load().expect("bytes"));
    assert!(close(shown, SRGB_RED, 1), "{shown:?}");
}

#[test]
fn untagged_and_srgb_images_keep_their_stored_numbers() {
    for space in [None, Some(ColorSpace::new_srgb())] {
        let image = encoded([13, 137, 201], space, EncodedImageFormat::PNG);
        for (name, painter) in painters() {
            assert_eq!(painted(painter, &image), [13, 137, 201], "on the {name} painter");
        }
        let pixels = decode_image_pixels(&image, None, None).expect("decodes");
        assert_eq!(center(pixels.rgba.load().expect("bytes")), [13, 137, 201]);
    }
}

#[test]
fn a_png_with_only_a_gamma_chunk_keeps_its_stored_numbers() {
    let plain = encoded([13, 137, 201], None, EncodedImageFormat::PNG);
    let mut chunk = b"gAMA".to_vec();
    chunk.extend_from_slice(&100_000u32.to_be_bytes());
    let header_end = 8 + 25;
    let mut tagged = plain[..header_end].to_vec();
    tagged.extend_from_slice(&4u32.to_be_bytes());
    tagged.extend_from_slice(&chunk);
    tagged.extend_from_slice(&crc32(&chunk).to_be_bytes());
    tagged.extend_from_slice(&plain[header_end..]);
    for (name, painter) in painters() {
        assert_eq!(painted(painter, &tagged), [13, 137, 201], "on the {name} painter");
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |crc, _| if crc & 1 == 1 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 })
    })
}
