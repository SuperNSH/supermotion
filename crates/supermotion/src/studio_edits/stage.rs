use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use nsh_media::DecoderKill;
use nsh_render::{FontRegistry, SkiaTextEngine};
use nsh_scene::DisplayList;
use serde_json::Value;

use super::{
    media::{ImageCache, check_images},
    model::*,
    paint::{Overlay, OverlayCache, View},
    project_root,
    sound::{media_tracks, sounds},
};
use crate::{
    CompositionMeta, Error,
    assets::AssetResolver,
    driver::{MixClip, TrackMeta},
    video::VideoFrames,
};

pub(crate) type ChosenDocument = (String, EditDocument);

pub(crate) struct Stage {
    document: Arc<EditDocument>,
    view: View,
    root: PathBuf,
    frames: u32,
    engine: SkiaTextEngine,
    images: ImageCache,
    videos: VideoFrames,
    cache: OverlayCache,
}

pub(crate) struct StageSetup<'a> {
    pub(crate) entry: &'a Path,
    pub(crate) meta: &'a CompositionMeta,
    pub(crate) scale: f32,
    pub(crate) fonts: Arc<FontRegistry>,
    pub(crate) assets: &'a AssetResolver,
    pub(crate) decoders: DecoderKill,
}

pub(crate) struct StageParts<'a> {
    pub(crate) root: PathBuf,
    pub(crate) view: View,
    pub(crate) frames: u32,
    pub(crate) fonts: Arc<FontRegistry>,
    pub(crate) assets: &'a AssetResolver,
    pub(crate) decoders: DecoderKill,
}

impl Stage {
    pub(crate) fn open(studio: Option<&ChosenDocument>, setup: StageSetup<'_>) -> Result<Option<Self>, Error> {
        let Some((id, document)) = studio else { return Ok(None) };
        let StageSetup { entry, meta, scale, fonts, assets, decoders } = setup;
        let root = checked_root(id, document, entry, meta)?;
        let images = document.layers.iter().filter(|layer| layer.kind == Kind::Image);
        for src in images.filter_map(|layer| layer.src.as_deref()) {
            assets.note(&root.join(src));
        }
        let view = View { width: meta.width as f32, height: meta.height as f32, scale, video_fps: Some(meta.fps) };
        let frames = meta.duration_in_frames;
        Ok(Some(Self::new(Arc::new(document.clone()), StageParts { root, view, frames, fonts, assets, decoders })))
    }

    pub(crate) fn new(document: Arc<EditDocument>, parts: StageParts<'_>) -> Self {
        let StageParts { root, view, frames, fonts, assets, decoders } = parts;
        let mut stage = Self {
            document: Arc::default(),
            view,
            frames,
            engine: SkiaTextEngine::with_fonts(fonts).warnings(false),
            images: ImageCache::new(&root),
            videos: VideoFrames::new(assets.rooted_at(&root), decoders),
            cache: OverlayCache::default(),
            root,
        };
        stage.revise(document);
        stage
    }

    pub(crate) fn revise(&mut self, document: Arc<EditDocument>) {
        let mut file_seconds = BTreeMap::new();
        for layer in &document.layers {
            let looped = layer.kind == Kind::Video && layer.media.as_ref().is_some_and(|media| media.looped);
            if let Some(src) = layer.src.as_deref().filter(|_| looped)
                && !file_seconds.contains_key(src)
                && let Ok(Some(seconds)) = self.videos.seconds(src)
            {
                file_seconds.insert(src.to_owned(), seconds);
            }
        }
        self.cache = OverlayCache::new(&document, file_seconds);
        self.document = document;
    }

    pub(crate) fn frame(&mut self, frame: u32) -> Result<DisplayList, Error> {
        self.frame_without(frame, &[])
    }

    pub(crate) fn frame_as_files_are_now(&mut self, frame: u32, hidden: &[String]) -> Result<DisplayList, Error> {
        self.cache.forget_pictures();
        self.frame_without(frame, hidden)
    }

    fn frame_without(&mut self, frame: u32, hidden: &[String]) -> Result<DisplayList, Error> {
        let mut list = self.overlay(hidden).frame(frame).map_err(Error::invalid)?;
        self.videos.resolve(&mut list)?;
        self.videos.end_pass();
        Ok(list)
    }

    pub(crate) fn each(&mut self, frame: u32) -> Result<Vec<(String, DisplayList)>, Error> {
        let mut parts = Vec::new();
        self.overlay(&[]).each(frame, |name, list| parts.push((name.to_owned(), list))).map_err(Error::invalid)?;
        for (_, list) in &mut parts {
            self.videos.resolve(list)?;
        }
        self.videos.end_pass();
        Ok(parts)
    }

    pub(crate) fn sounds(&self) -> Vec<MixClip> {
        self.view.video_fps.map_or_else(Vec::new, |fps| sounds(&self.document, &self.root, fps, self.frames))
    }

    fn overlay<'a>(&'a mut self, hidden: &'a [String]) -> Overlay<'a> {
        Overlay {
            document: &self.document,
            view: self.view,
            engine: &self.engine,
            images: &self.images,
            hidden,
            cache: &mut self.cache,
        }
    }
}

fn checked_root(id: &str, document: &EditDocument, entry: &Path, meta: &CompositionMeta) -> Result<PathBuf, Error> {
    if id != meta.id {
        return Err(Error::invalid(format!(
            "the studio document belongs to composition {id:?}, but {} is rendered",
            meta.id
        )));
    }
    let root = project_root(entry);
    check_images(document, &root)
        .map_err(|message| Error::invalid(format!("the studio document of {id}: {message}")))?;
    Ok(root)
}

pub(crate) fn studio_sounds(
    studio: Option<&ChosenDocument>,
    entry: &Path,
    meta: &CompositionMeta,
) -> Result<Vec<MixClip>, Error> {
    let Some((id, document)) = studio else { return Ok(Vec::new()) };
    let root = checked_root(id, document, entry, meta)?;
    Ok(sounds(document, &root, meta.fps, meta.duration_in_frames))
}

pub(crate) fn studio_tracks(studio: Option<&ChosenDocument>, meta: &CompositionMeta) -> Vec<TrackMeta> {
    studio.map_or_else(Vec::new, |(_, document)| media_tracks(document, meta.duration_in_frames))
}

pub(crate) fn props_over_studio(studio: Option<&ChosenDocument>, props: Option<Value>) -> Option<Value> {
    let stored = match studio {
        Some((_, document)) if !document.props.is_empty() => &document.props,
        _ => return props,
    };
    match props {
        None => Some(Value::Object(stored.clone())),
        Some(Value::Object(given)) => {
            let mut merged = stored.clone();
            merged.extend(given);
            Some(Value::Object(merged))
        }
        Some(other) => Some(other),
    }
}
