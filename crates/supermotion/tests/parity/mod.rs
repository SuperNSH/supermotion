use std::path::{Path, PathBuf};

fn channel_at(size: (u32, u32), pixels: &[u8], x: i32, y: i32, channel: usize) -> u8 {
    let x = x.clamp(0, size.0 as i32 - 1) as u32;
    let y = y.clamp(0, size.1 as i32 - 1) as u32;
    pixels[((y * size.0 + x) * 4) as usize + channel]
}

fn edge_band(size: (u32, u32), a: &[u8], b: &[u8]) -> Vec<bool> {
    let mut band = vec![false; (size.0 * size.1) as usize];
    for y in 0..size.1 as i32 {
        for x in 0..size.0 as i32 {
            let mut edge = false;
            for pixels in [a, b] {
                for channel in 0..3 {
                    let mut high = 0u8;
                    let mut low = 255u8;
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            let value = channel_at(size, pixels, x + dx, y + dy, channel);
                            high = high.max(value);
                            low = low.min(value);
                        }
                    }
                    edge |= high - low > 24;
                }
            }
            if edge {
                for dy in -2..=2 {
                    for dx in -2..=2 {
                        let px = (x + dx).clamp(0, size.0 as i32 - 1) as u32;
                        let py = (y + dy).clamp(0, size.1 as i32 - 1) as u32;
                        band[(py * size.0 + px) as usize] = true;
                    }
                }
            }
        }
    }
    band
}

fn write_png(size: (u32, u32), path: &Path, pixels: &[u8]) {
    let mut file = std::fs::File::create(path).expect("a PNG file");
    let mut encoder = png::Encoder::new(&mut file, size.0, size.1);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().expect("a PNG header").write_image_data(pixels).expect("PNG pixels");
}

pub struct Limits {
    pub mean: f64,
    pub worst: u8,
}

pub fn parity_failure(name: &str, limits: &Limits, size: (u32, u32), overlay: &[u8], tsx: &[u8]) -> Option<String> {
    if let Some(dir) = std::env::var_os("PARITY_DUMP") {
        let dir = PathBuf::from(dir);
        std::fs::create_dir_all(&dir).expect("the dump directory");
        write_png(size, &dir.join(format!("{}-overlay.png", name.replace(' ', "_"))), overlay);
        write_png(size, &dir.join(format!("{}-tsx.png", name.replace(' ', "_"))), tsx);
    }
    assert_eq!(overlay.len(), tsx.len(), "{name}");
    let band = edge_band(size, overlay, tsx);
    let mut total = 0u64;
    let mut worst = 0u8;
    let mut worst_at = (0, 0);
    let mut offenders = Vec::new();
    for (index, (a, b)) in overlay.as_chunks::<4>().0.iter().zip(tsx.as_chunks::<4>().0.iter()).enumerate() {
        for c in 0..3 {
            let difference = u8::abs_diff(a[c], b[c]);
            total += u64::from(difference);
            if !band[index] && difference > worst {
                worst = difference;
                worst_at = ((index % size.0 as usize) as u32, (index / size.0 as usize) as u32);
            }
            if !band[index] && difference > limits.worst && offenders.len() < 8 {
                offenders.push((
                    (index % size.0 as usize) as u32,
                    (index / size.0 as usize) as u32,
                    a[..3].to_vec(),
                    b[..3].to_vec(),
                ));
            }
        }
    }
    let mean = total as f64 / (size.0 * size.1 * 3) as f64;
    if mean > limits.mean {
        return Some(format!("{name}: mean channel difference {mean:.3} over {}", limits.mean));
    }
    (worst > limits.worst)
        .then(|| format!("{name}: pixel {worst_at:?} differs by {worst} outside edges; offenders {offenders:?}"))
}
