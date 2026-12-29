use std::{
    io::{Cursor, Write},
    path::Path,
    process::Command,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

use super::Kit;

const MAX_SIDE: u32 = 8192;
const MAX_PIXELS: u64 = 64 * 1024 * 1024;
const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

pub(super) fn run(name: &str, args: &Value, kit: &Kit) -> Option<Result<Value, String>> {
    match name {
        "decode-pixels" => Some(decode_pixels(args, kit)),
        "encode-pixel-image" => Some(encode_pixel_image(args)),
        _ => None,
    }
}

fn validate_dimensions(call: &str, width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err(format!("{call}: dimensions must be positive, got {width}x{height}"));
    }
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(format!("{call}: dimensions {width}x{height} exceed max side {MAX_SIDE}"));
    }
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_PIXELS {
        return Err(format!("{call}: {width}x{height} ({pixels} pixels) exceeds max {MAX_PIXELS} pixels"));
    }
    Ok(())
}

fn parse_dimension(value: &Value, call: &str, key: &str) -> Result<u32, String> {
    let number = value
        .as_f64()
        .filter(|n| n.is_finite() && n.fract() == 0.0 && *n >= 1.0 && *n <= f64::from(MAX_SIDE))
        .ok_or_else(|| format!("{call}: {key} must be an integer from 1 to {MAX_SIDE}, not {value}"))?;
    Ok(number as u32)
}

fn optional_dimension(args: &Value, call: &str, key: &str) -> Result<Option<u32>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => parse_dimension(value, call, key).map(Some),
    }
}

fn required_dimension(args: &Value, call: &str, key: &str) -> Result<u32, String> {
    let value = args.get(key).ok_or_else(|| format!("{call}: {key} is required"))?;
    parse_dimension(value, call, key)
}

fn decode_pixels(args: &Value, kit: &Kit) -> Result<Value, String> {
    const CALL: &str = "decode-pixels";
    let src = args["src"]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{CALL}: needs a non-empty `src`"))?;
    let req_width = optional_dimension(args, CALL, "width")?;
    let req_height = optional_dimension(args, CALL, "height")?;

    let (bytes, source_path) = if src.starts_with("data:") {
        let decoded = nsh_render::decode_data_uri(src).map_err(|error| format!("{CALL}: {error}"))?;
        (decoded, None)
    } else {
        let path = kit.assets.source_path(src).ok_or_else(|| format!("{CALL}: cannot resolve {src:?}"))?;
        kit.assets.note(&path);
        let data = std::fs::read(&path).map_err(|error| format!("{CALL} {src:?}: {error}"))?;
        (data, Some(path))
    };

    let (src_width, src_height, src_rgba) = if bytes.starts_with(PNG_MAGIC) {
        decode_png_rgba(CALL, &bytes)?
    } else {
        decode_with_ffmpeg(CALL, &bytes, source_path.as_deref())?
    };

    let (target_width, target_height) = match (req_width, req_height) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => {
            let h = ((f64::from(w) * f64::from(src_height) / f64::from(src_width)).round() as u32).max(1);
            (w, h)
        }
        (None, Some(h)) => {
            let w = ((f64::from(h) * f64::from(src_width) / f64::from(src_height)).round() as u32).max(1);
            (w, h)
        }
        (None, None) => (src_width, src_height),
    };
    validate_dimensions(CALL, target_width, target_height)?;

    let rgba = if target_width == src_width && target_height == src_height {
        src_rgba
    } else {
        resize_bilinear(&src_rgba, src_width, src_height, target_width, target_height)
    };

    Ok(json!({
        "width": target_width,
        "height": target_height,
        "data": STANDARD.encode(&rgba),
    }))
}

fn decode_png_rgba(call: &str, bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|error| format!("{call}: invalid PNG: {error}"))?;
    let (width, height) = (reader.info().width, reader.info().height);
    validate_dimensions(call, width, height)?;
    let size = reader.output_buffer_size().ok_or_else(|| format!("{call}: PNG buffer size overflow"))?;
    let mut raw = vec![0u8; size];
    let info = reader.next_frame(&mut raw).map_err(|error| format!("{call}: PNG decode failed: {error}"))?;
    let pixel_count =
        (width as usize).checked_mul(height as usize).ok_or_else(|| format!("{call}: pixel count overflow"))?;
    let mut rgba = Vec::with_capacity(pixel_count * 4);
    let row_bytes = width as usize;
    let stride = info.line_size;
    match info.color_type {
        png::ColorType::Rgba => {
            for y in 0..height as usize {
                let start = y * stride;
                rgba.extend_from_slice(&raw[start..start + row_bytes * 4]);
            }
        }
        png::ColorType::Rgb => {
            for y in 0..height as usize {
                let row = &raw[y * stride..y * stride + row_bytes * 3];
                for &[r, g, b] in row.as_chunks::<3>().0 {
                    rgba.extend_from_slice(&[r, g, b, 255]);
                }
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for y in 0..height as usize {
                let row = &raw[y * stride..y * stride + row_bytes * 2];
                for &[g, a] in row.as_chunks::<2>().0 {
                    rgba.extend_from_slice(&[g, g, g, a]);
                }
            }
        }
        png::ColorType::Grayscale => {
            for y in 0..height as usize {
                let row = &raw[y * stride..y * stride + row_bytes];
                for &g in row {
                    rgba.extend_from_slice(&[g, g, g, 255]);
                }
            }
        }
        png::ColorType::Indexed => {
            return Err(format!("{call}: indexed PNG was not expanded"));
        }
    }
    Ok((width, height, rgba))
}

fn decode_with_ffmpeg(call: &str, bytes: &[u8], source_path: Option<&Path>) -> Result<(u32, u32, Vec<u8>), String> {
    let temp = if source_path.is_none() {
        let mut file = tempfile::NamedTempFile::new().map_err(|error| format!("{call}: temp file: {error}"))?;
        file.write_all(bytes).map_err(|error| format!("{call}: temp write: {error}"))?;
        file.flush().map_err(|error| format!("{call}: temp flush: {error}"))?;
        Some(file)
    } else {
        None
    };
    let path = source_path.or_else(|| temp.as_ref().map(tempfile::NamedTempFile::path)).unwrap();
    let probe = Command::new(nsh_media::ffprobe_binary())
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height", "-of", "csv=p=0:s=x"])
        .arg(path)
        .output()
        .map_err(|error| format!("{call}: ffprobe: {error}"))?;
    if !probe.status.success() {
        let stderr = String::from_utf8_lossy(&probe.stderr);
        return Err(format!("{call}: ffprobe failed: {}", stderr.trim()));
    }
    let dims = String::from_utf8_lossy(&probe.stdout);
    let first_line = dims.lines().next().unwrap_or_default().trim();
    let (w_str, h_str) = first_line
        .split_once('x')
        .ok_or_else(|| format!("{call}: ffprobe returned unexpected dimensions {first_line:?}"))?;
    let width = w_str.parse::<u32>().map_err(|_| format!("{call}: invalid width {w_str:?}"))?;
    let height = h_str.parse::<u32>().map_err(|_| format!("{call}: invalid height {h_str:?}"))?;
    validate_dimensions(call, width, height)?;
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| format!("{call}: pixel buffer overflow"))?;
    let output = Command::new(nsh_media::ffmpeg_binary())
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
        .output()
        .map_err(|error| format!("{call}: ffmpeg: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("{call}: ffmpeg failed: {}", stderr.trim()));
    }
    if output.stdout.len() != expected {
        return Err(format!("{call}: decoded {} bytes, expected {expected} for {width}x{height}", output.stdout.len()));
    }
    Ok((width, height, output.stdout))
}

fn resize_bilinear(src: &[u8], src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Vec<u8> {
    let mut dst = vec![0u8; dst_w as usize * dst_h as usize * 4];
    let scale_x = f64::from(src_w) / f64::from(dst_w);
    let scale_y = f64::from(src_h) / f64::from(dst_h);
    let max_x = src_w - 1;
    let max_y = src_h - 1;
    for y in 0..dst_h {
        let sy = ((f64::from(y) + 0.5) * scale_y - 0.5).clamp(0.0, f64::from(max_y));
        let y0 = sy.floor() as u32;
        let y1 = (y0 + 1).min(max_y);
        let fy = sy - f64::from(y0);
        for x in 0..dst_w {
            let sx = ((f64::from(x) + 0.5) * scale_x - 0.5).clamp(0.0, f64::from(max_x));
            let x0 = sx.floor() as u32;
            let x1 = (x0 + 1).min(max_x);
            let fx = sx - f64::from(x0);
            let i00 = (y0 * src_w + x0) as usize * 4;
            let i10 = (y0 * src_w + x1) as usize * 4;
            let i01 = (y1 * src_w + x0) as usize * 4;
            let i11 = (y1 * src_w + x1) as usize * 4;
            let out = (y * dst_w + x) as usize * 4;
            for c in 0..4 {
                let top = f64::from(src[i00 + c]) * (1.0 - fx) + f64::from(src[i10 + c]) * fx;
                let bot = f64::from(src[i01 + c]) * (1.0 - fx) + f64::from(src[i11 + c]) * fx;
                let value = top * (1.0 - fy) + bot * fy;
                dst[out + c] = (value + 0.5).floor().clamp(0.0, 255.0) as u8;
            }
        }
    }
    dst
}

fn encode_pixel_image(args: &Value) -> Result<Value, String> {
    const CALL: &str = "encode-pixel-image";
    let width = required_dimension(args, CALL, "width")?;
    let height = required_dimension(args, CALL, "height")?;
    validate_dimensions(CALL, width, height)?;
    let encoded = args["data"].as_str().ok_or_else(|| format!("{CALL}: data must be a base64 string"))?;
    let rgba = STANDARD.decode(encoded.as_bytes()).map_err(|error| format!("{CALL}: invalid base64 data: {error}"))?;
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| format!("{CALL}: dimensions overflow"))?;
    if rgba.len() != expected {
        return Err(format!("{CALL}: expected {expected} bytes for {width}x{height} RGBA, got {}", rgba.len()));
    }
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|error| format!("{CALL}: PNG header: {error}"))?;
        writer.write_image_data(&rgba).map_err(|error| format!("{CALL}: PNG write: {error}"))?;
        writer.finish().map_err(|error| format!("{CALL}: PNG finish: {error}"))?;
    }
    Ok(json!({ "uri": format!("data:image/png;base64,{}", STANDARD.encode(&png_bytes)) }))
}
