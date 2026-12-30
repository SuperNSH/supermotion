use std::sync::{Arc, OnceLock};

use crate::{
    BufferPool,
    planes::{Converter, PlanePacking, Planes, stretch_rows},
    tone::ToneMapping,
};

#[derive(Clone, Debug)]
pub struct Picture {
    width: u32,
    height: u32,
    rgba: Arc<Vec<u8>>,
    pool: Option<BufferPool>,
}

impl Drop for Picture {
    fn drop(&mut self) {
        if let Some(pool) = self.pool.take()
            && let Some(buffer) = Arc::get_mut(&mut self.rgba)
            && buffer.capacity() > 0
        {
            pool.give(std::mem::take(buffer));
        }
    }
}

impl Picture {
    pub(crate) fn pooled(width: u32, height: u32, rgba: Vec<u8>, pool: &BufferPool) -> Self {
        Self { width, height, rgba: Arc::new(rgba), pool: Some(pool.clone()) }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn rgba(&self) -> &Arc<Vec<u8>> {
        &self.rgba
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct View {
    pub level: u32,
    pub tone: ToneMapping,
}

#[derive(Debug)]
struct ConverterSet {
    mapped: Converter,
    others: Option<[Converter; 3]>,
}

impl ConverterSet {
    fn new(planes: Planes) -> Self {
        Self {
            mapped: Converter::new(planes, ToneMapping::Auto),
            others: planes.is_tone_mapped().then(|| {
                [ToneMapping::None, ToneMapping::Aces, ToneMapping::Neutral].map(|tone| Converter::new(planes, tone))
            }),
        }
    }

    fn with_packing(&self, packing: PlanePacking) -> Self {
        Self {
            mapped: self.mapped.with_packing(packing),
            others: self.others.as_ref().map(|[plain, aces, neutral]| {
                [plain.with_packing(packing), aces.with_packing(packing), neutral.with_packing(packing)]
            }),
        }
    }

    fn select(&self, tone: ToneMapping) -> &Converter {
        match (tone, &self.others) {
            (ToneMapping::None, Some([plain, _, _])) => plain,
            (ToneMapping::Aces, Some([_, aces, _])) => aces,
            (ToneMapping::Neutral, Some([_, _, neutral])) => neutral,
            _ => &self.mapped,
        }
    }
}

#[derive(Debug)]
pub(crate) struct Developer {
    planes: Planes,
    stretched_width: Option<u32>,
    planar: ConverterSet,
    biplanar: OnceLock<ConverterSet>,
    p010: OnceLock<ConverterSet>,
}

impl Developer {
    pub(crate) fn new(planes: Planes, stretched_width: Option<u32>) -> Self {
        Self {
            planes,
            stretched_width,
            planar: ConverterSet::new(planes),
            biplanar: OnceLock::new(),
            p010: OnceLock::new(),
        }
    }

    pub(crate) fn max_level(&self) -> u32 {
        if self.stretched_width.is_some() { 0 } else { self.planes.max_level() }
    }

    pub(crate) fn nearest(&self, view: View) -> View {
        let tone = if self.planar.others.is_some() { view.tone } else { ToneMapping::Auto };
        View { level: view.level.min(self.max_level()), tone }
    }

    pub(crate) fn frame_len(&self) -> usize {
        self.planes.frame_len()
    }

    pub(crate) fn develop_packed(&self, raw: &[u8], view: View, packing: PlanePacking, pool: &BufferPool) -> Picture {
        let set = match packing {
            PlanePacking::Planar => &self.planar,
            PlanePacking::Biplanar => self.biplanar.get_or_init(|| self.planar.with_packing(PlanePacking::Biplanar)),
            PlanePacking::P010 => self.p010.get_or_init(|| self.planar.with_packing(PlanePacking::P010)),
        };
        let converter = set.select(view.tone);
        let (width, height) = (self.planes.width as u32 >> view.level, self.planes.height as u32 >> view.level);
        let mut rgba = pool.take(converter.output_len(view.level));
        converter.convert(raw, view.level, &mut rgba);
        let Some(stretched) = self.stretched_width else {
            return Picture::pooled(width, height, rgba, pool);
        };
        let mut wide = pool.take(stretched as usize * height as usize * 4);
        stretch_rows(&rgba, width as usize, stretched as usize, &mut wide);
        pool.give(rgba);
        Picture::pooled(stretched, height, wide, pool)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropping_a_pooled_picture_returns_its_buffer_to_the_pool() {
        let pool = BufferPool::default();
        let buffer = pool.take(1024);
        let ptr = buffer.as_ptr();
        let picture = Picture::pooled(16, 16, buffer, &pool);
        let clone = picture.clone();
        drop(picture);
        let reused_early = pool.take(1024);
        assert_ne!(reused_early.as_ptr(), ptr, "buffer stays live while a clone exists");
        drop(clone);
        let reused = pool.take(1024);
        assert_eq!(reused.as_ptr(), ptr, "dropping the last picture returns its buffer to the pool");
    }

    #[test]
    fn developer_caches_converters_per_packing_and_matches_planar_vs_biplanar() {
        use crate::{
            planes::{Chroma, Colour, PlaneFormat},
            tone::Transfer,
        };
        let planes = Planes {
            format: PlaneFormat { chroma: Chroma::Yuv420, depth: 8, alpha: false },
            colour: Colour { transfer: Transfer::Pq, wide_gamut: true, ..Colour::default() },
            premultiplied: false,
            width: 4,
            height: 4,
        };
        let dev = Developer::new(planes, None);
        let pool = BufferPool::default();
        let mut planar = vec![140u8; 16];
        planar.extend([90u8, 95, 100, 105]);
        planar.extend([150u8, 155, 160, 165]);
        let mut biplanar = vec![140u8; 16];
        for i in 0..4 {
            biplanar.push(90 + i * 5);
            biplanar.push(150 + i * 5);
        }
        assert!(dev.biplanar.get().is_none());
        let p_planar =
            dev.develop_packed(&planar, View { level: 0, tone: ToneMapping::Auto }, PlanePacking::Planar, &pool);
        let p_bi =
            dev.develop_packed(&biplanar, View { level: 0, tone: ToneMapping::Auto }, PlanePacking::Biplanar, &pool);
        assert!(dev.biplanar.get().is_some());
        assert_eq!(p_planar.rgba().as_slice(), p_bi.rgba().as_slice());
        let p_bi2 =
            dev.develop_packed(&biplanar, View { level: 0, tone: ToneMapping::Aces }, PlanePacking::Biplanar, &pool);
        let p_pl2 =
            dev.develop_packed(&planar, View { level: 0, tone: ToneMapping::Aces }, PlanePacking::Planar, &pool);
        assert_eq!(p_pl2.rgba().as_slice(), p_bi2.rgba().as_slice());
    }
}
