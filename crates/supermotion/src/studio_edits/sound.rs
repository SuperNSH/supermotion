use std::path::Path;

use super::{eval::gain, model::*, tree::Tree};
use crate::driver::{AudioClip, ClipMix, MixClip, TrackMeta};

const ENVELOPE_POINTS: usize = 1024;
const ENVELOPE_TOLERANCE: f64 = 0.002;

pub(crate) fn sounds(document: &EditDocument, root: &Path, fps: f64, frames: u32) -> Vec<MixClip> {
    let tree = Tree::of(document);
    let mut clips = Vec::new();
    for index in tree.roots() {
        collect(document, &tree, *index, (0, frames), &mut |layer, start, end| {
            clips.extend(clip(layer, root, fps, start, end));
        });
    }
    clips
}

pub(crate) fn media_tracks(document: &EditDocument, frames: u32) -> Vec<TrackMeta> {
    let tree = Tree::of(document);
    let mut tracks = Vec::new();
    for index in tree.roots() {
        collect(document, &tree, *index, (0, frames), &mut |layer, start, end| {
            let Some(media) = &layer.media else { return };
            tracks.push(TrackMeta {
                kind: layer.kind.name().to_owned(),
                name: Some(layer.name.clone()),
                from: f64::from(start),
                end: Some(f64::from(end)),
                depth: 1,
                sound: !media.is_silent(),
            });
        });
    }
    tracks
}

fn collect(
    document: &EditDocument,
    tree: &Tree,
    index: usize,
    (parent_start, parent_end): (u32, u32),
    found: &mut impl FnMut(&Layer, u32, u32),
) {
    let layer = &document.layers[index];
    let start = parent_start.saturating_add(layer.from);
    let end = start.saturating_add(layer.duration).min(parent_end);
    if !layer.visible || start >= end {
        return;
    }
    found(layer, start, end);
    for child in tree.children(index) {
        collect(document, tree, *child, (start, end), found);
    }
}

fn clip(layer: &Layer, root: &Path, fps: f64, start: u32, end: u32) -> Option<MixClip> {
    let media = layer.media.as_ref().filter(|media| !media.is_silent())?;
    let src = layer.src.as_deref()?;
    let gains: Vec<f64> = (0..end - start).map(|local| f64::from(gain(layer, local))).collect();
    if gains.iter().all(|gain| *gain == 0.0) {
        return None;
    }
    let steady = gains.iter().all(|gain| *gain == gains[0]);
    let clip = AudioClip {
        src: root.join(src).to_string_lossy().into_owned(),
        start_s: f64::from(start) / fps,
        end_s: Some(f64::from(end) / fps),
        trim_start_s: media.trim,
        trim_end_s: None,
        volume: if steady { gains[0] } else { 1.0 },
        envelope: if steady { Vec::new() } else { envelope(&gains, fps) },
        looped: media.looped,
        from_video: layer.kind == Kind::Video,
        pan: f64::from(media.pan),
        playback_rate: media.rate,
        pitch_semitones: 0.0,
        lowpass_hz: media.lowpass.map(f64::from),
        highpass_hz: media.highpass.map(f64::from),
        effects: None,
    };
    Some(MixClip { clip, mix: ClipMix::default() })
}

struct Span {
    from: usize,
    to: usize,
    worst: usize,
    deviation: f64,
}

impl Span {
    fn of(gains: &[f64], from: usize, to: usize) -> Option<Self> {
        let mut span = Self { from, to, worst: from, deviation: 0.0 };
        for index in from + 1..to {
            let line = gains[from] + (gains[to] - gains[from]) * (index - from) as f64 / (to - from) as f64;
            let deviation = (gains[index] - line).abs();
            if deviation > span.deviation {
                span.worst = index;
                span.deviation = deviation;
            }
        }
        (span.worst != from).then_some(span)
    }
}

fn envelope(gains: &[f64], fps: f64) -> Vec<(f64, f64)> {
    let last = gains.len() - 1;
    let mut points = vec![0, last];
    let mut spans: Vec<Span> = Span::of(gains, 0, last).into_iter().collect();
    while points.len() < ENVELOPE_POINTS {
        let widest = (0..spans.len()).reduce(
            |best, index| {
                if spans[index].deviation > spans[best].deviation { index } else { best }
            },
        );
        let Some(widest) = widest.filter(|index| spans[*index].deviation > ENVELOPE_TOLERANCE) else { break };
        let span = spans.remove(widest);
        points.push(span.worst);
        spans.extend(Span::of(gains, span.from, span.worst));
        spans.extend(Span::of(gains, span.worst, span.to));
    }
    points.sort_unstable();
    points.into_iter().map(|index| (index as f64 / fps, gains[index])).collect()
}
