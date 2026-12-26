use std::{collections::BTreeMap, ops::Range, sync::Arc};

use nsh_core::{
    AttributedText, FontFamily, ResolvedTextStyle, Size, TextEngine, TextLayout, TextShadow, TextSpan, TextTransform,
    geometry::px,
};
use nsh_render::{SkiaPrepared, SkiaTextEngine, TextArea};
use nsh_scene::display::{
    DisplayItem, DisplayList, LayerFilter, Matrix, Point, Rect, Size as DSize, TextItem, TextOutline,
};

use super::{
    eval::{Edge, SpokenWord, UnitPose, unit_pose},
    model::*,
};
use crate::kit::text::{grapheme_ranges, joins_across_letters, to_utf16, word_ranges};

type Utf16Range = (u32, u32);

pub(super) fn attributed(style: &TextStyle, text: &str, shadow: Option<Shadow>) -> AttributedText {
    let text = style.transform.apply(text);
    AttributedText {
        spans: vec![TextSpan { start: 0, end: utf16_length(&text), style: resolved(style) }],
        text: text.into_owned(),
        align: style.align.text_align(),
        shadow: shadow.map(core_shadow),
        ..Default::default()
    }
}

fn resolved(style: &TextStyle) -> ResolvedTextStyle {
    ResolvedTextStyle {
        color: style.color.core(),
        font_size: px(style.font_size),
        font_weight: style.font_weight,
        font_family: Some(FontFamily::new(&style.font_family)),
        letter_spacing: px(style.letter_spacing),
        line_height_multiple: style.line_height,
        italic: style.style == FontStyle::Italic,
        decoration: style.decoration.core(),
        ..Default::default()
    }
}

fn core_shadow(shadow: Shadow) -> TextShadow {
    TextShadow { color: shadow.color.core(), offset_x: px(shadow.x), offset_y: px(shadow.y), radius: px(shadow.blur) }
}

fn utf16_length(text: &str) -> u32 {
    text.chars().map(|character| character.len_utf16() as u32).sum()
}

pub(super) fn wrap_width(rect: &Rect, max_width: Option<f32>, pr: f32) -> f32 {
    max_width.map_or(rect.width, |max| rect.width.min(max * pr)) / pr
}

#[derive(Clone, Copy, PartialEq)]
struct ShapeKey {
    cue: Option<usize>,
    font_size: f32,
    letter_spacing: f32,
    wrap: f32,
    casts_as_picture: bool,
}

struct Unit {
    range: Utf16Range,
    center: (f32, f32),
}

struct Shaped {
    key: ShapeKey,
    text: Arc<AttributedText>,
    prepared: SkiaPrepared,
    layout: TextLayout,
    height: f32,
    units: BTreeMap<TextUnit, Vec<Unit>>,
}

struct BadgeBox {
    font_size: f32,
    letter_spacing: f32,
    border: f32,
    minimum: (f32, f32),
    size: (f32, f32),
}

#[derive(Default)]
pub(super) struct TextCache {
    shaped: BTreeMap<usize, Shaped>,
    badges: BTreeMap<usize, BadgeBox>,
}

pub(super) struct TextJob<'a> {
    pub(super) slot: usize,
    pub(super) layer: &'a Layer,
    pub(super) resting_color: Color,
    pub(super) local: u32,
    pub(super) rect: Rect,
    pub(super) wrap: f32,
    pub(super) pr: f32,
    pub(super) shadow: Option<Shadow>,
}

impl TextJob<'_> {
    fn casts_as_picture(&self, style: &TextStyle) -> bool {
        self.layer.kind == Kind::Caption || style.outline().is_some() || style.animation != TextAnimation::default()
    }
}

impl TextCache {
    pub(super) fn badge_size(&mut self, slot: usize, layer: &Layer, engine: &SkiaTextEngine) -> (f32, f32) {
        let Some(text) = &layer.text else { return (layer.width, layer.height) };
        let minimum = (layer.width, layer.height);
        let border = layer.border().map_or(0.0, |(_, width)| width);
        if let Some(badge) = self.badges.get(&slot)
            && badge.font_size == text.font_size
            && badge.letter_spacing == text.letter_spacing
            && badge.border == border
            && badge.minimum == minimum
        {
            return badge.size;
        }
        let size = super::eval::badge_size(layer, engine);
        let badge = BadgeBox { font_size: text.font_size, letter_spacing: text.letter_spacing, border, minimum, size };
        self.badges.insert(slot, badge);
        size
    }

    fn shape(
        &mut self,
        job: &TextJob<'_>,
        style: &TextStyle,
        cue: Option<usize>,
        text: &str,
        engine: &SkiaTextEngine,
    ) -> &mut Shaped {
        let key = ShapeKey {
            cue,
            font_size: style.font_size,
            letter_spacing: style.letter_spacing,
            wrap: job.wrap,
            casts_as_picture: job.casts_as_picture(style),
        };
        if self.shaped.get(&job.slot).is_none_or(|shaped| shaped.key != key) {
            let resting = TextStyle { color: job.resting_color, transform: TextTransform::None, ..style.clone() };
            let shadow = job.shadow.filter(|_| !key.casts_as_picture);
            let text = attributed(&resting, text, shadow);
            let prepared = engine.prepare(&text);
            let layout = engine.layout(&prepared, Size::new(px(job.wrap), px(job.rect.height / job.pr)));
            let height = engine.measure(&prepared, Some(px(job.wrap))).height.0;
            let shaped = Shaped { key, text: Arc::new(text), prepared, layout, height, units: BTreeMap::new() };
            self.shaped.insert(job.slot, shaped);
        }
        self.shaped.get_mut(&job.slot).expect("shaped above")
    }

    pub(super) fn paint_text(&mut self, list: &mut DisplayList, job: &TextJob<'_>, engine: &SkiaTextEngine) {
        let style = job.layer.text.as_ref().expect("a text style");
        let shaped = self.shape(job, style, None, &style.transform.apply(&style.text), engine);
        let pieces = shaped.animated(style, job, engine).unwrap_or_else(|| vec![Piece::whole()]);
        shaped.paint(list, job, style, &pieces);
    }

    pub(super) fn paint_caption(
        &mut self,
        list: &mut DisplayList,
        job: &TextJob<'_>,
        (cue, words): (usize, &[SpokenWord]),
        engine: &SkiaTextEngine,
    ) {
        let style = job.layer.text.as_ref().expect("a text style");
        let captions = job.layer.captions.as_ref().expect("captions");
        let spoken: Vec<Range<usize>> = words.iter().map(|word| word.bytes.clone()).collect();
        let (text, ranges) = transformed_ranges(&captions.cues[cue].text, &spoken, style.transform);
        let shaped = self.shape(job, style, Some(cue), &text, engine);
        let pieces = shaped.spoken(words, &ranges, captions.active_color, style.color, job.wrap, engine);
        shaped.paint(list, job, style, &pieces);
    }
}

pub(super) fn transformed_ranges(
    text: &str,
    words: &[Range<usize>],
    transform: TextTransform,
) -> (String, Vec<Utf16Range>) {
    let mut out = String::with_capacity(text.len());
    let mut ranges = Vec::with_capacity(words.len());
    let mut at = 0;
    let mut length = 0;
    let mut append = |bytes: Range<usize>| {
        let part = transform.apply(&text[bytes]);
        let start = length;
        length += utf16_length(&part);
        out.push_str(&part);
        (start, length)
    };
    for word in words {
        append(at..word.start);
        ranges.push(append(word.clone()));
        at = word.end;
    }
    append(at..text.len());
    (out, ranges)
}

#[derive(Clone, Copy, PartialEq)]
struct PieceLook {
    opacity: f32,
    blur: f32,
    scale: f32,
    shift: (f32, f32),
}

impl PieceLook {
    const RESTING: Self = Self { opacity: 1.0, blur: 0.0, scale: 1.0, shift: (0.0, 0.0) };

    fn posed(self, pose: UnitPose, center: (f32, f32)) -> Self {
        Self {
            opacity: self.opacity * pose.opacity,
            blur: self.blur + pose.blur,
            scale: self.scale * pose.scale,
            shift: (
                self.shift.0 * pose.scale + center.0 * (1.0 - pose.scale),
                self.shift.1 * pose.scale + center.1 * (1.0 - pose.scale) + pose.dy,
            ),
        }
    }
}

enum Shown {
    All,
    Ranges(Vec<(Utf16Range, Color)>),
}

struct Piece {
    look: PieceLook,
    shown: Shown,
}

impl Piece {
    fn whole() -> Self {
        Self { look: PieceLook::RESTING, shown: Shown::All }
    }

    fn add(pieces: &mut Vec<Self>, look: PieceLook, range: Utf16Range, color: Color) {
        let same = pieces.iter_mut().find(|piece| piece.look == look);
        match same {
            Some(Self { shown: Shown::Ranges(ranges), .. }) => match ranges.last_mut() {
                Some((last, last_color)) if last.1 == range.0 && *last_color == color => last.1 = range.1,
                _ => ranges.push((range, color)),
            },
            _ => pieces.push(Self { look, shown: Shown::Ranges(vec![(range, color)]) }),
        }
    }
}

fn center(area: Option<TextArea>) -> (f32, f32) {
    area.map_or((0.0, 0.0), |area| (area.left + area.width / 2.0, area.top + area.height / 2.0))
}

fn unit_ranges(text: &str, unit: TextUnit, layout: &TextLayout, engine: &SkiaTextEngine) -> Vec<Utf16Range> {
    match unit {
        TextUnit::Line => {
            engine.lines(layout).iter().map(|line| (line.start, line.end)).filter(|(start, end)| end > start).collect()
        }
        TextUnit::Character if !joins_across_letters(text) => {
            let mut ranges = grapheme_ranges(text);
            ranges.retain(|range| !text[range.clone()].trim().is_empty());
            to_utf16(text, &ranges)
        }
        TextUnit::Character | TextUnit::Word => to_utf16(text, &word_ranges(text)),
    }
}

impl Shaped {
    fn length(&self) -> u32 {
        self.text.spans.last().map_or(0, |span| span.end)
    }

    fn units(&mut self, unit: TextUnit, wrap: f32, engine: &SkiaTextEngine) -> &[Unit] {
        if !self.units.contains_key(&unit) {
            let ranges = unit_ranges(&self.text.text, unit, &self.layout, engine);
            let areas = engine.range_boxes(&self.prepared, px(wrap), &ranges);
            let units =
                ranges.into_iter().zip(areas).map(|(range, area)| Unit { range, center: center(area) }).collect();
            self.units.insert(unit, units);
        }
        &self.units[&unit]
    }

    fn animated(&mut self, style: &TextStyle, job: &TextJob<'_>, engine: &SkiaTextEngine) -> Option<Vec<Piece>> {
        type Posed = Vec<(u32, UnitPose, (f32, f32))>;
        let length = self.length();
        let mut edges: Vec<Posed> = Vec::new();
        for (animation, edge) in [(style.animation.enter, Edge::In), (style.animation.exit, Edge::Out)] {
            let Some(animation) = animation else { continue };
            let units = self.units(animation.unit, job.wrap, engine);
            let count = units.len();
            let posed: Posed = units
                .iter()
                .enumerate()
                .map(|(index, unit)| {
                    let pose =
                        unit_pose(&animation, edge, job.local, job.layer.duration, (index, count), style.font_size);
                    (if index == 0 { 0 } else { unit.range.0 }, pose, unit.center)
                })
                .collect();
            if posed.iter().any(|(_, pose, _)| *pose != UnitPose::RESTING) {
                edges.push(posed);
            }
        }
        if edges.is_empty() {
            return None;
        }
        let mut starts: Vec<u32> = edges.iter().flatten().map(|(start, ..)| *start).collect();
        starts.sort_unstable();
        starts.dedup();
        let ends = starts.iter().skip(1).copied().chain([length]).collect::<Vec<_>>();
        let mut pieces = Vec::new();
        for (start, end) in starts.into_iter().zip(ends) {
            let look = edges.iter().fold(PieceLook::RESTING, |look, posed| {
                let index = posed.partition_point(|(unit, ..)| *unit <= start).saturating_sub(1);
                let (_, pose, center) = posed[index];
                look.posed(pose, center)
            });
            if look.opacity > 0.0 && look.scale != 0.0 {
                Piece::add(&mut pieces, look, (start, end), style.color);
            }
        }
        Some(pieces)
    }

    fn spoken(
        &self,
        words: &[SpokenWord],
        ranges: &[Utf16Range],
        active: Color,
        resting: Color,
        wrap: f32,
        engine: &SkiaTextEngine,
    ) -> Vec<Piece> {
        if words.iter().all(|word| !word.active && word.scale == 1.0) {
            return vec![Piece::whole()];
        }
        let mut pieces = Vec::new();
        let mut at = 0;
        for (word, range) in words.iter().zip(ranges) {
            if range.0 > at {
                Piece::add(&mut pieces, PieceLook::RESTING, (at, range.0), resting);
            }
            let look = if word.scale == 1.0 {
                PieceLook::RESTING
            } else {
                let area = engine.range_boxes(&self.prepared, px(wrap), &[*range]).into_iter().next().flatten();
                PieceLook::RESTING.posed(UnitPose { scale: word.scale, ..UnitPose::RESTING }, center(area))
            };
            Piece::add(&mut pieces, look, *range, if word.active { active } else { resting });
            at = range.1;
        }
        if at < self.length() {
            Piece::add(&mut pieces, PieceLook::RESTING, (at, self.length()), resting);
        }
        pieces
    }

    fn text_of(&self, shown: &[(Utf16Range, Color)]) -> Arc<AttributedText> {
        let style = &self.text.spans[0].style;
        let hidden = ResolvedTextStyle { color: nsh_core::Color(0), hidden: true, ..*style };
        let mut spans = Vec::with_capacity(shown.len() * 2 + 1);
        let mut at = 0;
        for ((start, end), color) in shown {
            if *start > at {
                spans.push(TextSpan { start: at, end: *start, style: hidden });
            }
            spans.push(TextSpan {
                start: *start,
                end: *end,
                style: ResolvedTextStyle { color: color.core(), ..*style },
            });
            at = *end;
        }
        if at < self.length() {
            spans.push(TextSpan { start: at, end: self.length(), style: hidden });
        }
        Arc::new(AttributedText { spans, ..(*self.text).clone() })
    }

    fn paint(&self, list: &mut DisplayList, job: &TextJob<'_>, style: &TextStyle, pieces: &[Piece]) {
        let TextJob { rect, pr, .. } = *job;
        let block = self.height * pr;
        let top = match style.vertical_align {
            VerticalAlign::Top => rect.y,
            VerticalAlign::Middle => rect.y + (rect.height - block) / 2.0,
            VerticalAlign::Bottom => rect.y + rect.height - block,
        };
        let outline =
            style.outline().map(|(color, width)| TextOutline { line_width: width * 2.0, color: color.rgba() });
        let cast = job.shadow.filter(|_| self.key.casts_as_picture);
        if let Some(shadow) = cast {
            list.push(DisplayItem::SaveLayerFilter { filters: vec![drop_shadow(shadow, pr)] });
        }
        let texts: Vec<Arc<AttributedText>> = pieces
            .iter()
            .map(|piece| match &piece.shown {
                Shown::All => self.text.clone(),
                Shown::Ranges(ranges) => self.text_of(ranges),
            })
            .collect();
        for pass in outline.map(Some).into_iter().chain([None]) {
            for (piece, text) in pieces.iter().zip(&texts) {
                let item = DisplayItem::Text(Box::new(TextItem {
                    origin: Point::new(rect.x, top),
                    size: DSize::new(rect.width, rect.height),
                    scale: pr,
                    layout: self.layout.clone(),
                    text: text.clone(),
                    color: matches!(piece.shown, Shown::All).then(|| style.color.rgba()),
                    opacity: piece.look.opacity,
                    center_y: false,
                    outline: pass,
                    fill: None,
                }));
                push_piece(list, piece.look, Point::new(rect.x, top), pr, item);
            }
        }
        if cast.is_some() {
            list.push(DisplayItem::Restore);
        }
    }
}

fn push_piece(list: &mut DisplayList, look: PieceLook, origin: Point, pr: f32, item: DisplayItem) {
    let moves = look.scale != 1.0 || look.shift != (0.0, 0.0);
    if moves {
        let mut matrix = Matrix::IDENTITY;
        matrix.0[0] = look.scale;
        matrix.0[5] = look.scale;
        matrix.0[12] = origin.x * (1.0 - look.scale) + look.shift.0 * pr;
        matrix.0[13] = origin.y * (1.0 - look.scale) + look.shift.1 * pr;
        list.push(DisplayItem::Save);
        list.push(DisplayItem::Concat(Box::new(matrix)));
    }
    if look.blur > 0.0 {
        list.push(DisplayItem::SaveLayerFilter { filters: vec![LayerFilter::Blur { sigma: look.blur * pr }] });
    }
    list.push(item);
    for _ in 0..usize::from(look.blur > 0.0) + usize::from(moves) {
        list.push(DisplayItem::Restore);
    }
}

pub(super) fn drop_shadow(shadow: Shadow, pr: f32) -> LayerFilter {
    LayerFilter::DropShadow {
        offset_x: shadow.x * pr,
        offset_y: shadow.y * pr,
        sigma: shadow.blur * pr * 0.5,
        color: shadow.color.rgba(),
    }
}
