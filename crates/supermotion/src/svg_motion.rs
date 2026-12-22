use std::{io::Read, path::PathBuf, sync::Arc};

use nsh_render::{ImageStore, MOVED_SVG, MovingSvg};
use nsh_scene::{DisplayItem, DisplayList, display::ImageItem};
use rustc_hash::FxHashMap;

const HEAD_BYTES: u64 = 4096;
const MAX_KNOWN: usize = 1024;

pub(crate) struct SvgMotions {
    images: ImageStore,
    known: FxHashMap<Arc<str>, Option<MovingSvg>>,
}

impl SvgMotions {
    pub(crate) fn new(images: ImageStore) -> Self {
        Self { images, known: FxHashMap::default() }
    }

    pub(crate) fn resolve(
        &mut self,
        list: &mut DisplayList,
        seconds: f64,
        mut path_of: impl FnMut(&str) -> Option<PathBuf>,
    ) {
        list.visit_mut(&mut |item| {
            if let DisplayItem::Image(image) = item
                && image.pixels.is_none()
                && !image.key.starts_with(MOVED_SVG)
            {
                self.move_image(image, seconds, &mut path_of);
            }
        });
    }

    fn move_image(&mut self, image: &mut ImageItem, seconds: f64, path_of: &mut impl FnMut(&str) -> Option<PathBuf>) {
        if !self.known.contains_key(&image.key) {
            let moving = match &image.data {
                Some(data) => MovingSvg::read(data),
                None => path_of(&image.key).and_then(svg_file).and_then(|bytes| MovingSvg::read(&bytes)),
            };
            for part in moving.iter().flat_map(MovingSvg::still_parts) {
                self.images.note_still_svg(&image.key, part);
            }
            if self.known.len() >= MAX_KNOWN {
                self.known.clear();
            }
            self.known.insert(Arc::clone(&image.key), moving);
        }
        let Some(Some(moving)) = self.known.get(&image.key) else {
            return;
        };
        let still = moving.at(seconds);
        let mut hasher = blake3::Hasher::new();
        hasher.update(image.key.as_bytes()).update(still.as_bytes());
        image.key = format!("{MOVED_SVG}{}", hasher.finalize().to_hex()).into();
        image.data = Some(Arc::from(still.into_bytes()));
    }
}

fn svg_file(path: PathBuf) -> Option<Vec<u8>> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.by_ref().take(HEAD_BYTES).read_to_end(&mut bytes).ok()?;
    if !bytes.starts_with(&[0x1f, 0x8b]) && !nsh_core::svg::sniff(&bytes) {
        return None;
    }
    file.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}
