use nsh_media::{Frame, FrameSize, MediaError};

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Scope {
    Waveform,
    Parade,
    Vectorscope,
    Histogram,
}

impl Scope {
    pub(crate) fn size(self) -> (u32, u32) {
        match self {
            Self::Waveform => (512, 256),
            Self::Parade => (768, 256),
            Self::Vectorscope | Self::Histogram => (256, 256),
        }
    }

    pub(crate) fn draw(self, frame: &Frame) -> Result<Frame, MediaError> {
        let (width, height) = self.size();
        let mut plot = Plot { width, counts: vec![0; (width * height) as usize] };
        match self {
            Self::Waveform => columns(frame, width, |x, pixel| plot.add(x, level_row(luma(pixel)))),
            Self::Parade => columns(frame, PANEL, |x, pixel| {
                for (panel, &value) in pixel[..3].iter().enumerate() {
                    plot.add(panel as u32 * PANEL + x, level_row(value));
                }
            }),
            Self::Vectorscope => {
                for pixel in frame.data().as_chunks::<4>().0 {
                    let (x, y) = chroma(pixel);
                    plot.add(x, y);
                }
            }
            Self::Histogram => plot.bars(frame),
        }
        Frame::new(FrameSize::new(width, height), self.paint(&plot))
    }

    fn paint(self, plot: &Plot) -> Vec<u8> {
        let peak = u64::from(plot.counts.iter().copied().max().unwrap_or(0).max(1));
        let mut data = Vec::with_capacity(plot.counts.len() * 4);
        for (index, &count) in plot.counts.iter().enumerate() {
            let (x, y) = (index as u32 % plot.width, index as u32 / plot.width);
            let colour = if count == 0 {
                [if self.on_graticule(x, y) { GRATICULE } else { 0 }; 3]
            } else {
                let spread = u64::from(255 - DIMMEST);
                let light = DIMMEST + (u64::from(count) * spread * spread / peak).isqrt() as u8;
                match self {
                    Self::Parade => std::array::from_fn(|channel| if channel as u32 == x / PANEL { light } else { 0 }),
                    _ => [light; 3],
                }
            };
            data.extend_from_slice(&colour);
            data.push(255);
        }
        data
    }

    fn on_graticule(self, x: u32, y: u32) -> bool {
        let quarter_level = |row: u32| matches!(255 - row, 64 | 128 | 192);
        match self {
            Self::Waveform | Self::Parade => quarter_level(y),
            Self::Histogram => matches!(x, 64 | 128 | 192),
            Self::Vectorscope => x == 128 || y == 128,
        }
    }
}

const PANEL: u32 = 256;
const GRATICULE: u8 = 40;
const DIMMEST: u8 = 96;

struct Plot {
    width: u32,
    counts: Vec<u32>,
}

impl Plot {
    fn add(&mut self, x: u32, y: u32) {
        self.counts[(y * self.width + x) as usize] += 1;
    }

    fn bars(&mut self, frame: &Frame) {
        let mut levels = [0u64; PANEL as usize];
        for pixel in frame.data().as_chunks::<4>().0 {
            levels[usize::from(luma(pixel))] += 1;
        }
        let peak = levels.iter().copied().max().unwrap_or(0).max(1);
        for (x, &count) in levels.iter().enumerate() {
            let tall = (count * u64::from(PANEL)).div_ceil(peak) as u32;
            for y in PANEL - tall..PANEL {
                self.add(x as u32, y);
            }
        }
    }
}

fn columns(frame: &Frame, bins: u32, mut visit: impl FnMut(u32, &[u8; 4])) {
    let width = u64::from(frame.size().width);
    let pixels = frame.data().as_chunks::<4>().0;
    for bin in 0..bins {
        let start = u64::from(bin) * width / u64::from(bins);
        let end = (u64::from(bin + 1) * width / u64::from(bins)).max(start + 1);
        for row in pixels.chunks_exact(width as usize) {
            for pixel in &row[start as usize..end as usize] {
                visit(bin, pixel);
            }
        }
    }
}

fn level_row(level: u8) -> u32 {
    u32::from(255 - level)
}

fn luma(&[r, g, b, _]: &[u8; 4]) -> u8 {
    ((2126 * u32::from(r) + 7152 * u32::from(g) + 722 * u32::from(b) + 5000) / 10000) as u8
}

fn chroma(&[r, g, b, _]: &[u8; 4]) -> (u32, u32) {
    let [r, g, b] = [r, g, b].map(i32::from);
    let cb = (-1146 * r - 3854 * g + 5000 * b + 5000).div_euclid(10000);
    let cr = (5000 * r - 4542 * g - 458 * b + 5000).div_euclid(10000);
    ((128 + cb).clamp(0, 255) as u32, (128 - cr).clamp(0, 255) as u32)
}

#[cfg(test)]
mod tests {
    use nsh_media::FrameSize;

    use super::*;

    fn pixel(frame: &Frame, x: u32, y: u32) -> [u8; 4] {
        let at = (y * frame.size().width + x) as usize * 4;
        frame.data()[at..at + 4].try_into().unwrap()
    }

    #[test]
    fn a_red_frame_sits_high_in_red_and_low_in_green_and_blue_on_the_parade() {
        let parade = Scope::Parade.draw(&Frame::filled(FrameSize::new(3, 2), [255, 0, 0, 255])).unwrap();
        assert_eq!(pixel(&parade, 0, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(&parade, 256, 255), [0, 255, 0, 255]);
        assert_eq!(pixel(&parade, 767, 255), [0, 0, 255, 255]);
        assert_eq!(pixel(&parade, 256, 0), [0, 0, 0, 255]);
    }

    #[test]
    fn grey_is_the_centre_of_the_vectorscope_and_red_points_up_and_left() {
        let grey = Scope::Vectorscope.draw(&Frame::filled(FrameSize::new(2, 2), [200, 200, 200, 255])).unwrap();
        assert_eq!(pixel(&grey, 128, 128), [255, 255, 255, 255]);
        let red = Scope::Vectorscope.draw(&Frame::filled(FrameSize::new(2, 2), [255, 0, 0, 255])).unwrap();
        assert_eq!(pixel(&red, 99, 0), [255, 255, 255, 255]);
    }
}
