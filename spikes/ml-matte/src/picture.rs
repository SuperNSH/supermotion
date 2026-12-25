use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::Path;

use crate::Fallible;
use crate::figure;

pub struct Picture {
    pub name: String,
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
    pub truth: Option<Vec<u8>>,
}

impl Picture {
    pub fn named(name: &str, frame: usize) -> Fallible<Self> {
        match name {
            "portrait" => Ok(figure::draw(name, 512, 512, Some(frame))),
            "wide" => Ok(figure::draw(name, 896, 512, Some(frame))),
            "room" => Ok(figure::draw(name, 512, 512, None)),
            file if file.ends_with(".png") => Self::read(Path::new(file)),
            other => Err(format!("no picture {other:?}: use portrait, wide, room or a .png file").into()),
        }
    }

    fn read(path: &Path) -> Fallible<Self> {
        let mut reader = png::Decoder::new(BufReader::new(File::open(path)?)).read_info()?;
        let mut rgb = vec![0; reader.output_buffer_size().ok_or("the PNG is too large")?];
        let info = reader.next_frame(&mut rgb)?;
        let (width, height) = (info.width as usize, info.height as usize);
        if (info.color_type, info.bit_depth) != (png::ColorType::Rgb, png::BitDepth::Eight) {
            return Err(format!("{} is not an 8-bit RGB PNG", path.display()).into());
        }
        if !width.is_multiple_of(32) || !height.is_multiple_of(32) {
            return Err(format!("{width}x{height}: both sides must be multiples of 32").into());
        }
        Ok(Self { name: path.display().to_string(), width, height, rgb, truth: None })
    }

    #[cfg(any(feature = "rten", feature = "tract"))]
    pub fn planes(&self) -> Vec<f32> {
        (0..3)
            .flat_map(|channel| self.rgb.iter().skip(channel).step_by(3))
            .map(|&level| f32::from(level) / 127.5 - 1.0)
            .collect()
    }
}

pub fn levels(matte: &[f32]) -> Vec<u8> {
    matte.iter().map(|alpha| (alpha.clamp(0.0, 1.0) * 255.0).round() as u8).collect()
}

pub fn write_sheet(path: &Path, picture: &Picture, matte: &[u8]) -> Fallible<()> {
    const BACKDROP: [u8; 3] = [255, 0, 170];
    let mut panels = vec![picture.rgb.clone(), grey(matte), over(&picture.rgb, matte, BACKDROP)];
    if let Some(truth) = &picture.truth {
        panels.insert(1, grey(truth));
    }
    let row = picture.width * 3;
    let sheet: Vec<u8> = (0..picture.height)
        .flat_map(|y| panels.iter().flat_map(move |panel| &panel[y * row..(y + 1) * row]))
        .copied()
        .collect();
    let file = BufWriter::new(File::create(path)?);
    let width = (picture.width * panels.len()) as u32;
    let mut encoder = png::Encoder::new(file, width, picture.height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.write_header()?.write_image_data(&sheet)?;
    Ok(())
}

fn grey(levels: &[u8]) -> Vec<u8> {
    levels.iter().flat_map(|&level| [level; 3]).collect()
}

fn over(rgb: &[u8], matte: &[u8], backdrop: [u8; 3]) -> Vec<u8> {
    rgb.as_chunks::<3>()
        .0
        .iter()
        .zip(matte)
        .flat_map(|(pixel, &alpha)| {
            let alpha = u32::from(alpha);
            std::array::from_fn::<u8, 3, _>(|channel| {
                let front = u32::from(pixel[channel]) * alpha;
                let back = u32::from(backdrop[channel]) * (255 - alpha);
                ((front + back + 127) / 255) as u8
            })
        })
        .collect()
}
