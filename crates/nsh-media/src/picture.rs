use std::sync::Arc;

use crate::{
    BufferPool,
    planes::{Converter, Planes, stretch_rows},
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
pub(crate) struct Developer {
    planes: Planes,
    stretched_width: Option<u32>,
    mapped: Converter,
    others: Option<[Converter; 3]>,
}

impl Developer {
    pub(crate) fn new(planes: Planes, stretched_width: Option<u32>) -> Self {
        Self {
            planes,
            stretched_width,
            mapped: Converter::new(planes, ToneMapping::Auto),
            others: planes.is_tone_mapped().then(|| {
                [ToneMapping::None, ToneMapping::Aces, ToneMapping::Neutral].map(|tone| Converter::new(planes, tone))
            }),
        }
    }

    pub(crate) fn max_level(&self) -> u32 {
        if self.stretched_width.is_some() { 0 } else { self.planes.max_level() }
    }

    pub(crate) fn nearest(&self, view: View) -> View {
        let tone = if self.others.is_some() { view.tone } else { ToneMapping::Auto };
        View { level: view.level.min(self.max_level()), tone }
    }

    pub(crate) fn frame_len(&self) -> usize {
        self.planes.frame_len()
    }

    pub(crate) fn develop(&self, raw: &[u8], view: View, pool: &BufferPool) -> Picture {
        let converter = match (view.tone, &self.others) {
            (ToneMapping::None, Some([plain, _, _])) => plain,
            (ToneMapping::Aces, Some([_, aces, _])) => aces,
            (ToneMapping::Neutral, Some([_, _, neutral])) => neutral,
            _ => &self.mapped,
        };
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
}
