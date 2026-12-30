use std::{
    cell::{Cell, RefCell, RefMut},
    collections::VecDeque,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use nsh_scene::display::ParagraphLayout;
use rustc_hash::FxHashMap;

use nsh_core::{
    AttachmentAlignments, AttributedText, DecorationStyle, EllipsizeMode, FontExtent, FontFeatureSettings, FontVariant,
    FontVariationSettings, Points, ResolvedTextStyle, Size, TextAlign, TextAttachment, TextEngine, TextLayout,
    TextLine, TextOptions, geometry::px, platform::Locale,
};
use skia_safe::{
    Color, Font, FontArguments, FontStyle, FourByteTag, Paint as SkPaint, PaintJoin, PaintStyle, Point, Rect,
    font_arguments::{VariationPosition, variation_position},
    font_style::{Slant, Weight, Width},
    textlayout::{
        Paragraph, ParagraphBuilder, ParagraphStyle, PlaceholderAlignment, PlaceholderStyle, RectHeightStyle,
        RectWidthStyle, StrutStyle, TextAlign as SkTextAlign, TextBaseline, TextDecoration as SkTextDecoration,
        TextDecorationStyle, TextDirection, TextShadow as SkTextShadow, TextStyle,
    },
};

use crate::{
    bounds::{GLYPH_REACH, SIGMA_REACH},
    emoji,
    fonts::{FontRegistry, FontSet, WGHT},
    hash::Fnv,
};

// why: Skia needs a finite layout width.
pub(crate) const NATURAL_WIDTH: f32 = 1.0e7;
const MAX_SHAPED: usize = 1024;
// why: a sharp corner reaches half the stroke width times Skia's default miter limit of 4.
const MITER_REACH: f32 = 2.0;

static FALLBACK_WARNED: AtomicBool = AtomicBool::new(false);

pub struct SkiaPrepared(Rc<ShapedParagraph>);

struct ShapedParagraph {
    spec: ParagraphSpec,
    paragraph: RefCell<Paragraph>,
    wrapped_at: Cell<Option<f32>>,
    natural_size: Cell<Option<Size<Points>>>,
    laid_out: RefCell<Option<(Size<Points>, TextLayout)>>,
}

impl ShapedParagraph {
    fn wrap_width(&self, width: Points) -> f32 {
        if self.spec.no_wrap { NATURAL_WIDTH } else { width.0.max(1.0) }
    }

    fn wrapped(&self, width: f32) -> RefMut<'_, Paragraph> {
        let mut paragraph = self.paragraph.borrow_mut();
        if self.wrapped_at.replace(Some(width)) != Some(width) {
            paragraph.layout(width);
        }
        paragraph
    }

    fn measure(&self, wrap: f32) -> Size<Points> {
        let paragraph = self.wrapped(wrap);
        let natural = paragraph.max_intrinsic_width();
        let width = if self.spec.no_wrap { natural } else { natural.min(wrap) };
        Size::new(Points(width), Points(paragraph.height()))
    }
}

impl std::fmt::Debug for SkiaPrepared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SkiaPrepared").field("text", &self.0.spec.text).field("runs", &self.0.spec.runs.len()).finish()
    }
}

struct ShapedCache {
    entries: FxHashMap<u64, (u64, Rc<ShapedParagraph>)>,
    order: VecDeque<(u64, u64)>,
    clock: u64,
    limit: usize,
}

impl ShapedCache {
    fn new(limit: usize) -> Self {
        Self { entries: FxHashMap::default(), order: VecDeque::new(), clock: 0, limit: limit.max(1) }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.clock = 0;
    }

    fn get(&mut self, key: u64) -> Option<Rc<ShapedParagraph>> {
        let (stamp, value) = self.entries.get_mut(&key)?;
        self.clock = self.clock.wrapping_add(1);
        *stamp = self.clock;
        let out = Rc::clone(value);
        self.order.push_back((self.clock, key));
        self.maybe_compact();
        Some(out)
    }

    fn insert(&mut self, key: u64, value: Rc<ShapedParagraph>) {
        self.clock = self.clock.wrapping_add(1);
        let stamp = self.clock;
        if let Some(entry) = self.entries.get_mut(&key) {
            *entry = (stamp, value);
            self.order.push_back((stamp, key));
            self.maybe_compact();
            return;
        }
        while self.entries.len() >= self.limit {
            if !self.evict_one() {
                break;
            }
        }
        self.entries.insert(key, (stamp, value));
        self.order.push_back((stamp, key));
        self.maybe_compact();
    }

    fn evict_one(&mut self) -> bool {
        while let Some((stamp, old_key)) = self.order.pop_front() {
            if self.entries.get(&old_key).is_some_and(|(current, _)| *current == stamp) {
                self.entries.remove(&old_key);
                return true;
            }
        }
        if let Some(arbitrary) = self.entries.keys().next().copied() {
            self.entries.remove(&arbitrary);
            return true;
        }
        false
    }

    fn maybe_compact(&mut self) {
        if self.order.len() > self.limit.saturating_mul(2) {
            let entries = &self.entries;
            self.order.retain(|(stamp, key)| entries.get(key).is_some_and(|(current, _)| *current == *stamp));
        }
    }
}

pub struct SkiaTextEngine {
    registry: Arc<FontRegistry>,
    fonts: RefCell<FontSet>,
    shaped: RefCell<ShapedCache>,
    warn: bool,
    warned: RefCell<Vec<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextArea {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl Default for SkiaTextEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl SkiaTextEngine {
    pub fn new() -> Self {
        Self::with_fonts(Arc::new(FontRegistry::new(false)))
    }

    pub fn with_fonts(registry: Arc<FontRegistry>) -> Self {
        let fonts = FontSet::new(registry.system_fonts());
        Self {
            registry,
            fonts: RefCell::new(fonts),
            shaped: RefCell::new(ShapedCache::new(MAX_SHAPED)),
            warn: true,
            warned: RefCell::new(Vec::new()),
        }
    }

    pub fn warnings(mut self, enabled: bool) -> Self {
        self.warn = enabled;
        self
    }

    pub fn range_boxes(&self, prepared: &SkiaPrepared, width: Points, ranges: &[(u32, u32)]) -> Vec<Option<TextArea>> {
        let paragraph = prepared.0.wrapped(prepared.0.wrap_width(width));
        ranges
            .iter()
            .map(|(start, end)| {
                let range = *start as usize..*end as usize;
                let boxes = paragraph.get_rects_for_range(range, RectHeightStyle::Max, RectWidthStyle::Tight);
                boxes.iter().map(|cell| cell.rect).reduce(skia_safe::Rect::join2).map(|area| TextArea {
                    left: area.left,
                    top: area.top,
                    width: area.width(),
                    height: area.height(),
                })
            })
            .collect()
    }

    fn sync_fonts(&self) {
        if self.fonts.borrow_mut().sync(&self.registry, self.registry.version()) {
            self.shaped.borrow_mut().clear();
        }
    }

    fn warn_unknown(&self, spec: &ParagraphSpec, fonts: &FontSet) {
        if !self.warn {
            return;
        }
        for run in &spec.runs {
            for name in &fonts.resolved(run.style.family.as_deref()).unknown {
                let mut warned = self.warned.borrow_mut();
                if warned.iter().any(|seen| seen.eq_ignore_ascii_case(name)) {
                    continue;
                }
                eprintln!("warning: font family \"{name}\" is not registered; using Inter");
                warned.push(name.to_string());
            }
        }
    }

    fn warn_fallback(&self, spec: &ParagraphSpec, fonts: &FontSet) {
        if !self.warn || FALLBACK_WARNED.load(Ordering::Relaxed) {
            return;
        }
        let Some(first) = fonts.uncovered_char(&spec.text) else {
            return;
        };
        if let Some(line) = fallback_warning(self.warn, &FALLBACK_WARNED, first, || fonts.system_draws(first)) {
            eprintln!("{line}");
        }
    }
}

impl TextEngine for SkiaTextEngine {
    type Prepared = SkiaPrepared;

    fn prepare(&self, text: &AttributedText) -> SkiaPrepared {
        self.prepare_with(text, &AttachmentAlignments::default(), &TextOptions::default())
    }

    fn prepare_with(
        &self,
        text: &AttributedText,
        alignments: &AttachmentAlignments,
        _options: &TextOptions,
    ) -> SkiaPrepared {
        self.sync_fonts();
        let fonts = self.fonts.borrow();
        let ascents = attachment_ascents(&fonts, text, alignments);
        let key = hash_attributed(text, &ascents);
        if let Some(paragraph) = self.shaped.borrow_mut().get(key) {
            return SkiaPrepared(paragraph);
        }
        let spec = ParagraphSpec::from_attributed(text).with_ascents(&ascents);
        self.warn_unknown(&spec, &fonts);
        self.warn_fallback(&spec, &fonts);
        let paragraph = Rc::new(ShapedParagraph {
            paragraph: RefCell::new(build_paragraph(&fonts, &spec)),
            spec,
            wrapped_at: Cell::new(None),
            natural_size: Cell::new(None),
            laid_out: RefCell::new(None),
        });
        self.shaped.borrow_mut().insert(key, Rc::clone(&paragraph));
        SkiaPrepared(paragraph)
    }

    fn measure(&self, SkiaPrepared(prepared): &SkiaPrepared, max_width: Option<Points>) -> Size<Points> {
        if let Some(width) = max_width {
            return prepared.measure(prepared.wrap_width(width));
        }
        let size = prepared.natural_size.get().unwrap_or_else(|| prepared.measure(NATURAL_WIDTH));
        prepared.natural_size.set(Some(size));
        size
    }

    fn first_baseline(&self, SkiaPrepared(prepared): &SkiaPrepared, width: Points) -> Option<Points> {
        Some(Points(prepared.wrapped(prepared.wrap_width(width)).alphabetic_baseline()))
    }

    // why: SkParagraph breaks lines greedily, so widths between the measured one and its maximum wrap alike.
    fn breaks_lines_greedily(&self) -> bool {
        true
    }

    fn draws_colors_from_text(&self) -> bool {
        false
    }

    fn layout(&self, SkiaPrepared(prepared): &SkiaPrepared, size: Size<Points>) -> TextLayout {
        if let Some((held, layout)) = &*prepared.laid_out.borrow()
            && *held == size
        {
            return layout.clone();
        }
        let spec = &prepared.spec;
        let wrap = prepared.wrap_width(size.width);
        let paragraph = prepared.wrapped(wrap);
        let lines = collect_lines(&spec.text, &paragraph);
        let shift = if spec.no_wrap {
            let text_width = paragraph.max_intrinsic_width();
            (size.width.0 - text_width).max(0.0) * align_fraction(spec.align, spec.rtl)
        } else {
            0.0
        };
        let text_width =
            if spec.no_wrap { paragraph.max_intrinsic_width() } else { paragraph.max_intrinsic_width().min(wrap) };
        let layout = ParagraphLayout {
            wrap_width: wrap,
            text_width,
            text_height: paragraph.height(),
            baseline: paragraph.alphabetic_baseline(),
            lines,
            attachments: placeholder_points(&paragraph, &spec.placeholders, shift),
            raised_attachments: spec.raised_attachments(),
        };
        let layout = TextLayout(Arc::new(layout));
        *prepared.laid_out.borrow_mut() = Some((size, layout.clone()));
        layout
    }

    fn lines(&self, layout: &TextLayout) -> Vec<TextLine> {
        layout.downcast::<ParagraphLayout>().map(|layout| layout.lines.clone()).unwrap_or_default()
    }

    fn attachments(&self, layout: &TextLayout) -> Vec<Option<nsh_core::geometry::Point<Points>>> {
        layout.downcast::<ParagraphLayout>().map(|layout| layout.attachments.clone()).unwrap_or_default()
    }

    fn register_font(&self, data: &[u8]) -> Result<(), String> {
        self.registry.register(data)?;
        self.sync_fonts();
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placeholder {
    pub(crate) index: u32,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) ascent: f32,
}

// why: Skia's Paragraph is not Send, so the painter rebuilds it from this.
#[derive(Clone, Debug)]
pub(crate) struct ParagraphSpec {
    pub(crate) text: String,
    pub(crate) runs: Vec<TextRun>,
    pub(crate) align: TextAlign,
    pub(crate) max_lines: u32,
    pub(crate) ellipsize: EllipsizeMode,
    pub(crate) no_wrap: bool,
    pub(crate) rtl: bool,
    pub(crate) locale: Option<Locale>,
    pub(crate) shadow: Option<ShadowSpec>,
    pub(crate) strut: Option<RunStyle>,
    pub(crate) stroke: Option<TextStroke>,
    pub(crate) placeholders: Vec<Placeholder>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TextStroke {
    pub(crate) width: f32,
    pub(crate) color: u32,
    pub(crate) join: PaintJoin,
}

#[derive(Clone, Debug)]
pub(crate) struct TextRun {
    pub(crate) start: u32,
    pub(crate) end: u32,
    pub(crate) style: RunStyle,
}

#[derive(Clone, Debug)]
pub(crate) struct RunStyle {
    pub(crate) color: u32,
    pub(crate) font_size: f32,
    pub(crate) font_weight: u16,
    pub(crate) family: Option<Arc<str>>,
    pub(crate) italic: bool,
    pub(crate) letter_spacing: f32,
    pub(crate) line_height: f32,
    pub(crate) line_height_multiple: f32,
    pub(crate) underline: bool,
    pub(crate) line_through: bool,
    pub(crate) decoration_color: Option<u32>,
    pub(crate) decoration_style: DecorationStyle,
    pub(crate) decoration_thickness: Option<f32>,
    pub(crate) features: Vec<([u8; 4], u32)>,
    pub(crate) axes: &'static [([u8; 4], f32)],
    pub(crate) background: Option<BackgroundSpec>,
    pub(crate) baseline_shift: f32,
    pub(crate) hidden: bool,
}

// why: SkParagraph paints no span backgrounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BackgroundSpec {
    pub(crate) color: u32,
    pub(crate) radius: f32,
    pub(crate) top: f32,
    pub(crate) bottom: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ShadowSpec {
    pub(crate) color: u32,
    pub(crate) offset_x: f32,
    pub(crate) offset_y: f32,
    pub(crate) sigma: f32,
}

impl ParagraphSpec {
    pub(crate) fn ink(&self, paragraph: &Paragraph) -> Rect {
        let lines = paragraph.get_line_metrics();
        let left = lines.iter().map(|line| line.left as f32).fold(0.0, f32::min);
        let right = lines.iter().map(|line| (line.left + line.width) as f32).fold(0.0, f32::max);
        let font = self.runs.iter().map(|run| run.style.font_size).fold(0.0, f32::max);
        let shadow = self.shadow.as_ref().map_or(0.0, |shadow| {
            shadow.offset_x.abs().max(shadow.offset_y.abs()) + shadow.sigma.max(0.0) * SIGMA_REACH
        });
        let stroke = self.stroke.map_or(0.0, |stroke| stroke.width * MITER_REACH);
        let reach = font * GLYPH_REACH + shadow + stroke;
        Rect::new(left, 0.0, right, paragraph.height()).with_outset((reach, reach))
    }

    pub(crate) fn from_attributed(text: &AttributedText) -> Self {
        let total = utf16_len(&text.text);
        let mut runs = Vec::with_capacity(text.spans.len());
        let mut at = 0;
        for span in &text.spans {
            let end = span.end.min(total);
            let start = span.start.min(end).max(at);
            if start > at {
                push_default_run(&mut runs, at, start);
            }
            if end > start {
                runs.push(TextRun { start, end, style: RunStyle::from_resolved(&span.style) });
            }
            at = end.max(at);
        }
        if at < total {
            push_default_run(&mut runs, at, total);
        }
        Self {
            placeholders: placeholders_of(text),
            text: text.text.clone(),
            runs,
            align: text.align,
            max_lines: text.max_lines,
            ellipsize: text.ellipsize,
            no_wrap: text.no_wrap,
            rtl: text.rtl || text.writing_direction == Some(true),
            locale: text.locale,
            shadow: text.shadow.map(|shadow| ShadowSpec {
                color: shadow.color.0,
                offset_x: shadow.offset_x.0,
                offset_y: shadow.offset_y.0,
                // why: a CSS blur radius is two standard deviations and Skia takes sigma.
                sigma: shadow.radius.0 * 0.5,
            }),
            strut: text.paragraph_strut.as_ref().map(RunStyle::from_resolved),
            stroke: None,
        }
    }

    pub(crate) fn glyph_mask(&self) -> Self {
        let mut mask = self.clone();
        mask.shadow = None;
        for run in &mut mask.runs {
            run.style.color = if run.style.hidden { 0 } else { u32::MAX };
            run.style.decoration_color = None;
        }
        mask
    }

    pub(crate) fn with_ascents(mut self, ascents: &[f32]) -> Self {
        for (placeholder, ascent) in self.placeholders.iter_mut().zip(ascents) {
            placeholder.ascent = *ascent;
        }
        self
    }

    fn raised_attachments(&self) -> Vec<f32> {
        if self.placeholders.iter().all(Placeholder::stands_on_baseline) {
            return Vec::new();
        }
        self.placeholders.iter().map(|placeholder| placeholder.ascent).collect()
    }

    pub(crate) fn hash_into(&self, hash: &mut Fnv) {
        hash.str(&self.text);
        hash.u32(self.runs.len() as u32);
        for run in &self.runs {
            hash.u32(run.start);
            hash.u32(run.end);
            run.style.hash_into(hash);
        }
        hash.u8(self.align as u8);
        hash.u32(self.max_lines);
        hash.u8(self.ellipsize as u8);
        hash.u8(u8::from(self.no_wrap));
        hash.u8(u8::from(self.rtl));
        hash.u32(self.placeholders.len() as u32);
        for placeholder in &self.placeholders {
            hash.u32(placeholder.index);
            hash.f32(placeholder.width);
            hash.f32(placeholder.height);
            hash.f32(placeholder.ascent);
        }
        match self.locale {
            Some(locale) => hash.str(locale.as_str()),
            None => hash.str(""),
        }
        match &self.shadow {
            Some(shadow) => {
                hash.u8(1);
                hash.u32(shadow.color);
                hash.f32(shadow.offset_x);
                hash.f32(shadow.offset_y);
                hash.f32(shadow.sigma);
            }
            None => hash.u8(0),
        }
        match &self.strut {
            Some(strut) => {
                hash.u8(1);
                strut.hash_into(hash);
            }
            None => hash.u8(0),
        }
        match self.stroke {
            Some(stroke) => {
                hash.u8(1);
                hash.f32(stroke.width);
                hash.u32(stroke.color);
                hash.u8(stroke.join as u8);
            }
            None => hash.u8(0),
        }
    }
}

impl RunStyle {
    pub(crate) fn from_resolved(style: &ResolvedTextStyle) -> Self {
        let features = style.font_feature_settings.effective(style.font_variant).collect();
        Self {
            color: style.color.0,
            font_size: style.font_size.0,
            font_weight: style.font_weight,
            family: style.font_family.map(|family| family.name()),
            italic: style.italic,
            letter_spacing: style.letter_spacing.0,
            line_height: style.line_height.0,
            line_height_multiple: style.line_height_multiple,
            underline: style.decoration.underline,
            line_through: style.decoration.line_through,
            decoration_color: style.decoration_color.map(|color| color.0),
            decoration_style: style.decoration_style,
            decoration_thickness: style.decoration_thickness.map(|points| points.0),
            features,
            axes: style.font_variation_settings.axes(),
            background: style.background.map(|background| BackgroundSpec {
                color: background.color.0,
                radius: background.radius.0,
                top: background.top.0,
                bottom: background.bottom.0,
            }),
            baseline_shift: style.baseline_shift.0,
            hidden: style.hidden,
        }
    }

    fn hash_into(&self, hash: &mut Fnv) {
        hash.u8(u8::from(self.hidden));
        hash.u32(self.color);
        hash.f32(self.font_size);
        hash.u16(self.font_weight);
        match &self.family {
            Some(family) => hash.str(family),
            None => hash.str(""),
        }
        hash.u8(u8::from(self.italic));
        hash.f32(self.letter_spacing);
        hash.f32(self.line_height);
        hash.f32(self.line_height_multiple);
        hash.u8(u8::from(self.underline));
        hash.u8(u8::from(self.line_through));
        match self.decoration_color {
            Some(color) => {
                hash.u8(1);
                hash.u32(color);
            }
            None => hash.u8(0),
        }
        hash.u8(self.decoration_style as u8);
        match self.decoration_thickness {
            Some(thickness) => {
                hash.u8(1);
                hash.f32(thickness);
            }
            None => hash.u8(0),
        }
        for (tag, value) in &self.features {
            hash.bytes(tag);
            hash.u32(*value);
        }
        hash.f32(self.baseline_shift);
        for (tag, value) in self.axes {
            hash.bytes(tag);
            hash.f32(*value);
        }
    }
}

fn hash_attributed(text: &AttributedText, ascents: &[f32]) -> u64 {
    let mut hash = Fnv::new();
    hash.str(&text.text);
    let total = utf16_len(&text.text);
    let mut run_count = 0u32;
    let mut at = 0u32;
    for span in &text.spans {
        let end = span.end.min(total);
        let start = span.start.min(end).max(at);
        if start > at {
            run_count += 1;
        }
        if end > start {
            run_count += 1;
        }
        at = end.max(at);
    }
    if at < total {
        run_count += 1;
    }
    hash.u32(run_count);
    let default_style = ResolvedTextStyle::default();
    let mut at = 0u32;
    for span in &text.spans {
        let end = span.end.min(total);
        let start = span.start.min(end).max(at);
        if start > at {
            hash.u32(at);
            hash.u32(start);
            hash_resolved_style(&default_style, &mut hash);
        }
        if end > start {
            hash.u32(start);
            hash.u32(end);
            hash_resolved_style(&span.style, &mut hash);
        }
        at = end.max(at);
    }
    if at < total {
        hash.u32(at);
        hash.u32(total);
        hash_resolved_style(&default_style, &mut hash);
    }
    hash.u8(text.align as u8);
    hash.u32(text.max_lines);
    hash.u8(text.ellipsize as u8);
    hash.u8(u8::from(text.no_wrap));
    hash.u8(u8::from(text.rtl || text.writing_direction == Some(true)));
    hash.u32(text.attachments.len() as u32);
    for (index, attachment) in text.attachments.iter().enumerate() {
        let ascent = ascents.get(index).copied().unwrap_or(attachment.height.0);
        hash.u32(attachment.index);
        hash.f32(attachment.width.0);
        hash.f32(attachment.height.0);
        hash.f32(ascent);
    }
    match text.locale {
        Some(locale) => hash.str(locale.as_str()),
        None => hash.str(""),
    }
    match &text.shadow {
        Some(shadow) => {
            hash.u8(1);
            hash.u32(shadow.color.0);
            hash.f32(shadow.offset_x.0);
            hash.f32(shadow.offset_y.0);
            hash.f32(shadow.radius.0 * 0.5);
        }
        None => hash.u8(0),
    }
    match &text.paragraph_strut {
        Some(strut) => {
            hash.u8(1);
            hash_resolved_style(strut, &mut hash);
        }
        None => hash.u8(0),
    }
    hash.u8(0);
    hash.finish()
}

fn hash_resolved_style(style: &ResolvedTextStyle, hash: &mut Fnv) {
    hash.u8(u8::from(style.hidden));
    hash.u32(style.color.0);
    hash.f32(style.font_size.0);
    hash.u16(style.font_weight);
    match style.font_family {
        Some(family) => hash.str(&family.name()),
        None => hash.str(""),
    }
    hash.u8(u8::from(style.italic));
    hash.f32(style.letter_spacing.0);
    hash.f32(style.line_height.0);
    hash.f32(style.line_height_multiple);
    hash.u8(u8::from(style.decoration.underline));
    hash.u8(u8::from(style.decoration.line_through));
    match style.decoration_color {
        Some(color) => {
            hash.u8(1);
            hash.u32(color.0);
        }
        None => hash.u8(0),
    }
    hash.u8(style.decoration_style as u8);
    match style.decoration_thickness {
        Some(thickness) => {
            hash.u8(1);
            hash.f32(thickness.0);
        }
        None => hash.u8(0),
    }
    for (tag, value) in style.font_feature_settings.effective(style.font_variant) {
        hash.bytes(&tag);
        hash.u32(value);
    }
    hash.f32(style.baseline_shift.0);
    for (tag, value) in style.font_variation_settings.axes() {
        hash.bytes(tag);
        hash.f32(*value);
    }
}

pub(crate) fn paragraph_from_spec(fonts: &FontSet, spec: &ParagraphSpec) -> Paragraph {
    build_paragraph(fonts, spec)
}

fn fallback_warning(
    enabled: bool,
    once: &AtomicBool,
    first: char,
    system_draws: impl FnOnce() -> bool,
) -> Option<String> {
    if !enabled || once.swap(true, Ordering::Relaxed) {
        return None;
    }
    let advice = emoji::emoji_font_advice(first);
    let line = if system_draws() {
        let advice = advice.unwrap_or("Register a font to get the same result on every machine.");
        format!(
            "warning: some text uses characters no registered font has (first: \"{first}\"); drawing them with this machine's fonts. {advice}"
        )
    } else {
        let advice = advice.unwrap_or("Register a font that has it.");
        format!(
            "warning: no font on this machine has the character \"{first}\" (U+{:04X}); it is drawn as a box. {advice}",
            u32::from(first)
        )
    };
    Some(line)
}

fn build_paragraph(fonts: &FontSet, spec: &ParagraphSpec) -> Paragraph {
    let mut style = ParagraphStyle::new();
    // why: Skia otherwise lays out at the width rounded down, and text as wide as its box wraps.
    style.set_apply_rounding_hack(false);
    style.set_text_align(if spec.no_wrap { SkTextAlign::Left } else { skia_align(spec.align) });
    style.set_text_direction(if spec.rtl { TextDirection::RTL } else { TextDirection::LTR });
    // why: the bundled Inter has no italic face, so Skia slants it.
    style.set_fake_missing_font_styles(true);
    // why: nsh letter spacing is CSS's, with no trailing space after the last glyph.
    style.set_letter_spacing_by_css_spec(true);
    if spec.max_lines > 0 {
        style.set_max_lines(spec.max_lines as usize);
        // why: SkParagraph truncates only at the tail.
        if !matches!(spec.ellipsize, EllipsizeMode::Clip) {
            style.set_ellipsis("\u{2026}");
        }
    }
    if let Some(strut) = &spec.strut {
        let resolved = fonts.resolved(strut.family.as_deref());
        style.set_strut_style(strut_style(strut, &resolved.families));
    }
    let collection =
        if fonts.uncovered_char(&spec.text).is_some() { fonts.fallback_collection() } else { fonts.collection() };
    let mut builder = ParagraphBuilder::new(&style, collection.clone());
    let mut placeholders = spec.placeholders.iter().peekable();
    for run in &spec.runs {
        let resolved = fonts.resolved(run.style.family.as_deref());
        let mut text_style = run_text_style(&run.style, spec, &resolved.families);
        let variable = fonts.variable_face_weight(&resolved.families);
        let coordinates = variation_coordinates(&run.style, variable.is_some());
        if !coordinates.is_empty() {
            let arguments =
                FontArguments::new().set_variation_design_position(VariationPosition { coordinates: &coordinates });
            text_style.set_font_arguments(&arguments);
        }
        if let Some(face) = variable {
            let slant = if run.style.italic { Slant::Italic } else { Slant::Upright };
            text_style.set_font_style(FontStyle::new(face, Width::NORMAL, slant));
        }
        builder.push_style(&text_style);
        let emoji_families = resolved.emoji.as_deref();
        let mut emoji_style = None;
        let mut add = |builder: &mut ParagraphBuilder, text: &str| {
            if text.is_ascii() {
                builder.add_text(text);
                return;
            }
            let Some(families) = emoji_families else {
                builder.add_text(text);
                return;
            };
            for (coloured, chunk) in emoji::runs(text) {
                if coloured {
                    let style = emoji_style.get_or_insert_with(|| run_text_style(&run.style, spec, families));
                    builder.push_style(style);
                    builder.add_text(chunk);
                    builder.pop();
                } else {
                    builder.add_text(chunk);
                }
            }
        };
        // why: nsh marks an inline attachment with a U+FFFC character, which Skia must not draw.
        let mut at = run.start;
        while let Some(placeholder) = placeholders.next_if(|p| p.index < run.end) {
            add(&mut builder, utf16_slice(&spec.text, at, placeholder.index));
            builder.add_placeholder(&placeholder_style(placeholder));
            at = placeholder.index + 1;
        }
        add(&mut builder, utf16_slice(&spec.text, at, run.end));
    }
    builder.build()
}

fn variation_coordinates(run: &RunStyle, variable_weight: bool) -> Vec<variation_position::Coordinate> {
    // why: Skia emboldens a face matched 200 below a wanted weight of 600 or more, so the wght axis carries the weight.
    let weight =
        variable_weight.then(|| variation_position::Coordinate { axis: WGHT, value: f32::from(run.font_weight) });
    let mut coordinates: Vec<_> = weight.into_iter().collect();
    for &(tag, value) in run.axes {
        let axis = FourByteTag::new(u32::from_be_bytes(tag));
        coordinates.retain(|coordinate| coordinate.axis != axis);
        coordinates.push(variation_position::Coordinate { axis, value });
    }
    coordinates
}

fn placeholders_of(text: &AttributedText) -> Vec<Placeholder> {
    text.attachments
        .iter()
        .map(|a| Placeholder { index: a.index, width: a.width.0, height: a.height.0, ascent: a.height.0 })
        .collect()
}

impl Placeholder {
    fn stands_on_baseline(&self) -> bool {
        self.ascent == self.height
    }
}

fn attachment_ascents(fonts: &FontSet, text: &AttributedText, alignments: &AttachmentAlignments) -> Vec<f32> {
    if alignments.is_empty() {
        return Vec::new();
    }
    let ascent = |attachment: &TextAttachment| {
        let style = text.span_at(attachment.index).map_or_else(ResolvedTextStyle::default, |span| span.style);
        alignments.ascent(attachment, font_extent(fonts, &RunStyle::from_resolved(&style))).0
    };
    text.attachments.iter().map(ascent).collect()
}

fn font_extent(fonts: &FontSet, run: &RunStyle) -> FontExtent {
    let families = &fonts.resolved(run.family.as_deref()).families;
    let mut collection = fonts.collection().clone();
    let faces = collection.find_typefaces(&family_names(families), font_style(run.font_weight, run.italic));
    let Some(face) = faces.into_iter().next() else {
        return FontExtent::default();
    };
    let (_, metrics) = Font::new(face, run.font_size.max(0.0)).metrics();
    FontExtent::new(Points(-metrics.ascent), Points(metrics.descent), Points(metrics.x_height))
}

fn placeholder_style(placeholder: &Placeholder) -> PlaceholderStyle {
    let alignment = if placeholder.stands_on_baseline() {
        PlaceholderAlignment::AboveBaseline
    } else {
        PlaceholderAlignment::Baseline
    };
    PlaceholderStyle::new(
        placeholder.width,
        placeholder.height,
        alignment,
        TextBaseline::Alphabetic,
        placeholder.ascent,
    )
}

// why: Skia lists boxes only for the placeholders it shows.
fn placeholder_points(
    paragraph: &Paragraph,
    placeholders: &[Placeholder],
    shift: f32,
) -> Vec<Option<nsh_core::geometry::Point<Points>>> {
    let to_point = |b: &skia_safe::textlayout::TextBox| {
        Some(nsh_core::geometry::Point::new(Points(b.rect.left + shift), Points(b.rect.top)))
    };
    let boxes = paragraph.get_rects_for_placeholders();
    if boxes.len() == placeholders.len() {
        return boxes.iter().map(to_point).collect();
    }
    let visible_end = paragraph.get_line_metrics().last().map_or(0, |line| line.end_index);
    let mut boxes = boxes.iter();
    placeholders
        .iter()
        .map(
            |placeholder| {
                if (placeholder.index as usize) < visible_end { boxes.next().and_then(to_point) } else { None }
            },
        )
        .collect()
}

pub(crate) fn align_fraction(align: TextAlign, rtl: bool) -> f32 {
    match align {
        TextAlign::Left => 0.0,
        TextAlign::Center => 0.5,
        TextAlign::Right => 1.0,
        TextAlign::Auto | TextAlign::Justify => {
            if rtl {
                1.0
            } else {
                0.0
            }
        }
    }
}

fn run_text_style(run: &RunStyle, spec: &ParagraphSpec, families: &[Arc<str>]) -> TextStyle {
    let mut style = TextStyle::new();
    style.set_color(if run.hidden { Color::TRANSPARENT } else { argb(run.color) });
    if let Some(stroke) = spec.stroke.filter(|_| !run.hidden) {
        let mut paint = SkPaint::default();
        paint.set_anti_alias(true);
        paint.set_style(PaintStyle::Stroke);
        paint.set_stroke_width(stroke.width);
        paint.set_stroke_join(stroke.join);
        paint.set_color(argb(stroke.color));
        style.set_foreground_paint(&paint);
    }
    style.set_font_size(run.font_size.max(0.0));
    style.set_font_style(font_style(run.font_weight, run.italic));
    style.set_font_families(&family_names(families));
    if run.letter_spacing != 0.0 {
        style.set_letter_spacing(run.letter_spacing);
    }
    if run.baseline_shift != 0.0 {
        style.set_baseline_shift(-run.baseline_shift);
    }
    if let Some(height) = line_height(run) {
        style.set_height(height);
        style.set_height_override(true);
    }
    let decoration = decoration_type(run);
    if !decoration.is_empty() {
        style.set_decoration_type(decoration);
        style.set_decoration_style(skia_decoration_style(run.decoration_style));
        style.set_decoration_color(argb(run.decoration_color.unwrap_or(run.color)));
        if let Some(thickness) = run.decoration_thickness
            && run.font_size > 0.0
        {
            style.set_decoration_thickness_multiplier(thickness / run.font_size);
        }
    }
    for (tag, value) in &run.features {
        if let Ok(tag) = std::str::from_utf8(tag) {
            style.add_font_feature(tag, i32::try_from(*value).unwrap_or(i32::MAX));
        }
    }
    if let Some(locale) = spec.locale {
        style.set_locale(locale.as_str());
    }
    if let Some(shadow) = spec.shadow.filter(|_| !run.hidden) {
        style.add_shadow(SkTextShadow::new(
            argb(shadow.color),
            Point::new(shadow.offset_x, shadow.offset_y),
            f64::from(shadow.sigma),
        ));
    }
    style
}

fn family_names(families: &[Arc<str>]) -> Vec<&str> {
    families.iter().map(|name| &**name).collect()
}

fn strut_style(run: &RunStyle, families: &[Arc<str>]) -> StrutStyle {
    let mut style = StrutStyle::new();
    style.set_strut_enabled(true);
    style.set_font_style(font_style(run.font_weight, run.italic));
    style.set_font_size(run.font_size.max(0.0));
    style.set_font_families(&family_names(families));
    if let Some(height) = line_height(run) {
        style.set_height(height);
        // why: Skia reads a strut height only under fHeightOverride.
        style.set_height_override(true);
    }
    style
}

fn line_height(run: &RunStyle) -> Option<f32> {
    if run.line_height > 0.0 && run.font_size > 0.0 {
        Some(run.line_height / run.font_size)
    } else if run.line_height_multiple > 0.0 {
        Some(run.line_height_multiple)
    } else {
        None
    }
}

fn font_style(weight: u16, italic: bool) -> FontStyle {
    let weight = Weight::from(i32::from(weight.clamp(1, 1000)));
    let slant = if italic { Slant::Italic } else { Slant::Upright };
    FontStyle::new(weight, Width::NORMAL, slant)
}

fn argb(color: u32) -> Color {
    Color::from_argb(
        (color & 0xff) as u8,
        ((color >> 24) & 0xff) as u8,
        ((color >> 16) & 0xff) as u8,
        ((color >> 8) & 0xff) as u8,
    )
}

fn skia_align(align: TextAlign) -> SkTextAlign {
    match align {
        TextAlign::Auto => SkTextAlign::Start,
        TextAlign::Left => SkTextAlign::Left,
        TextAlign::Center => SkTextAlign::Center,
        TextAlign::Right => SkTextAlign::Right,
        TextAlign::Justify => SkTextAlign::Justify,
    }
}

fn decoration_type(run: &RunStyle) -> SkTextDecoration {
    let mut decoration = SkTextDecoration::NO_DECORATION;
    if run.underline {
        decoration |= SkTextDecoration::UNDERLINE;
    }
    if run.line_through {
        decoration |= SkTextDecoration::LINE_THROUGH;
    }
    decoration
}

fn skia_decoration_style(style: DecorationStyle) -> TextDecorationStyle {
    match style {
        DecorationStyle::Solid => TextDecorationStyle::Solid,
        DecorationStyle::Double => TextDecorationStyle::Double,
        DecorationStyle::Dotted => TextDecorationStyle::Dotted,
        DecorationStyle::Dashed => TextDecorationStyle::Dashed,
        DecorationStyle::Wavy => TextDecorationStyle::Wavy,
    }
}

fn collect_lines(text: &str, paragraph: &Paragraph) -> Vec<TextLine> {
    paragraph
        .get_line_metrics()
        .into_iter()
        .map(|line| {
            let start = u32::try_from(line.start_index).unwrap_or(u32::MAX);
            let end = u32::try_from(line.end_index).unwrap_or(u32::MAX);
            let ascent = line.ascent as f32;
            let descent = line.descent as f32;
            TextLine {
                text: utf16_slice(text, start, end).to_owned(),
                start,
                end,
                x: px(line.left as f32),
                y: px(line.baseline as f32 - ascent),
                width: px(line.width as f32),
                height: px(ascent + descent),
                ascender: px(ascent),
                descender: px(descent),
                cap_height: Points::ZERO,
                x_height: Points::ZERO,
            }
        })
        .collect()
}

fn push_default_run(runs: &mut Vec<TextRun>, start: u32, end: u32) {
    runs.push(TextRun { start, end, style: RunStyle::from_resolved(&ResolvedTextStyle::default()) });
}

pub(crate) fn utf16_len(text: &str) -> u32 {
    if text.is_ascii() {
        return text.len() as u32;
    }
    text.chars().map(|c| c.len_utf16() as u32).sum()
}

pub(crate) fn utf16_slice(text: &str, start: u32, end: u32) -> &str {
    if end <= start {
        return "";
    }
    if text.is_ascii() {
        let len = text.len();
        let start = (start as usize).min(len);
        let end = (end as usize).min(len).max(start);
        return &text[start..end];
    }
    let mut start_byte = None;
    let mut end_byte = None;
    let mut utf16 = 0;
    for (byte, character) in text.char_indices() {
        if start_byte.is_none() && utf16 >= start {
            start_byte = Some(byte);
        }
        if end_byte.is_none() && utf16 >= end {
            end_byte = Some(byte);
            if start_byte.is_some() {
                break;
            }
        }
        utf16 += character.len_utf16() as u32;
    }
    let start_byte = start_byte.unwrap_or(text.len());
    let end_byte = end_byte.unwrap_or(text.len()).max(start_byte);
    &text[start_byte..end_byte]
}

#[derive(Clone, Debug)]
pub struct TextShape {
    pub text: String,
    pub family: Option<String>,
    pub font_size: f32,
    pub font_weight: u16,
    pub italic: bool,
    pub variant: FontVariant,
    pub variations: FontVariationSettings,
    pub letter_spacing: f32,
    pub line_height: f32,
    pub align: TextAlign,
    pub max_width: Option<f32>,
    pub max_lines: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShapedLine {
    pub text: String,
    pub start: u32,
    pub end: u32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShapedBox {
    pub range: usize,
    pub text: String,
    pub line: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShapedText {
    pub width: f32,
    pub height: f32,
    pub ascent: f32,
    pub descent: f32,
    pub min_width: f32,
    pub lines: Vec<ShapedLine>,
    pub boxes: Vec<ShapedBox>,
}

pub struct TextShaper<'a> {
    registry: &'a FontRegistry,
    fonts: FontSet,
}

impl<'a> TextShaper<'a> {
    pub fn new(registry: &'a FontRegistry) -> Self {
        Self { registry, fonts: FontSet::new(registry.system_fonts()) }
    }
}

impl TextShaper<'_> {
    pub fn shape(&mut self, shape: &TextShape, ranges: &[(u32, u32)]) -> ShapedText {
        self.fonts.sync(self.registry, self.registry.version());
        let spec = shape.spec();
        let wrap = shape.max_width.map_or(NATURAL_WIDTH, |width| width.max(1.0));
        let mut paragraph = build_paragraph(&self.fonts, &spec);
        paragraph.layout(wrap);
        let width =
            if spec.no_wrap { paragraph.max_intrinsic_width() } else { paragraph.max_intrinsic_width().min(wrap) };
        let align_shift = if !spec.no_wrap && wrap > width {
            match spec.align {
                TextAlign::Center => (wrap - width) / 2.0,
                TextAlign::Right => wrap - width,
                TextAlign::Left | TextAlign::Justify | TextAlign::Auto => 0.0,
            }
        } else {
            if spec.no_wrap && !matches!(spec.align, TextAlign::Left) {
                let aligned = ParagraphSpec { no_wrap: false, ..spec.clone() };
                paragraph = build_paragraph(&self.fonts, &aligned);
                paragraph.layout(width.max(1.0));
            }
            0.0
        };
        let height = paragraph.height();
        let ascent = paragraph.alphabetic_baseline();
        let lines: Vec<ShapedLine> = collect_lines(&spec.text, &paragraph)
            .into_iter()
            .map(|line| ShapedLine {
                text: line.text,
                start: line.start,
                end: line.end,
                x: line.x.0 - align_shift,
                y: line.y.0,
                width: line.width.0,
                height: line.height.0,
            })
            .collect();
        let mut boxes = Vec::new();
        for (range, &(start, end)) in ranges.iter().enumerate() {
            for (line_index, line) in lines.iter().enumerate() {
                let from = start.max(line.start);
                let to = end.min(line.end);
                if from >= to {
                    continue;
                }
                let text = utf16_slice(&spec.text, from, to).to_owned();
                let rects = paragraph.get_rects_for_range(
                    from as usize..to as usize,
                    RectHeightStyle::Max,
                    RectWidthStyle::Tight,
                );
                for text_box in rects {
                    boxes.push(ShapedBox {
                        range,
                        text: text.clone(),
                        line: line_index,
                        x: text_box.rect.left - align_shift,
                        y: text_box.rect.top,
                        width: text_box.rect.width(),
                        height: text_box.rect.height(),
                    });
                }
            }
        }
        let min_width = paragraph.min_intrinsic_width();
        ShapedText { width, height, ascent, descent: height - ascent, min_width, lines, boxes }
    }

    pub fn glyph_bounds(&mut self, shape: &TextShape) -> [f32; 5] {
        if shape.text.is_empty() {
            return [0.0; 5];
        }
        self.fonts.sync(self.registry, self.registry.version());
        let spec = shape.spec();
        let mut paragraph = build_paragraph(&self.fonts, &spec);
        paragraph.layout(NATURAL_WIDTH);
        let width = paragraph.max_intrinsic_width();
        let Some(run) = spec.runs.first() else {
            return [width, 0.0, width, 0.0, 0.0];
        };
        let families = &self.fonts.resolved(run.style.family.as_deref()).families;
        let mut collection = self.fonts.collection().clone();
        let faces =
            collection.find_typefaces(&family_names(families), font_style(run.style.font_weight, run.style.italic));
        let Some(face) = faces.into_iter().next() else {
            let ascent = paragraph.alphabetic_baseline();
            let descent = (paragraph.height() - ascent).max(0.0);
            return [width, 0.0, width, ascent, descent];
        };
        let font = Font::new(face, run.style.font_size.max(0.0));
        let (_, bounds) = font.measure_str(&shape.text, None::<&SkPaint>);
        let spacing_extra = if run.style.letter_spacing != 0.0 {
            run.style.letter_spacing * shape.text.chars().count().saturating_sub(1) as f32
        } else {
            0.0
        };
        [width, -bounds.left, bounds.right + spacing_extra, -bounds.top, bounds.bottom]
    }
}

impl TextShape {
    fn spec(&self) -> ParagraphSpec {
        let style = RunStyle {
            color: 0xffff_ffff,
            font_size: self.font_size,
            font_weight: self.font_weight,
            family: self.family.as_deref().map(Arc::<str>::from),
            italic: self.italic,
            letter_spacing: self.letter_spacing,
            line_height: self.line_height,
            line_height_multiple: 0.0,
            underline: false,
            line_through: false,
            decoration_color: None,
            decoration_style: DecorationStyle::Solid,
            decoration_thickness: None,
            features: FontFeatureSettings::default().effective(self.variant).collect(),
            axes: self.variations.axes(),
            background: None,
            baseline_shift: 0.0,
            hidden: false,
        };
        ParagraphSpec {
            text: self.text.clone(),
            runs: vec![TextRun { start: 0, end: utf16_len(&self.text), style }],
            align: self.align,
            max_lines: self.max_lines,
            ellipsize: EllipsizeMode::Clip,
            no_wrap: self.max_width.is_none(),
            rtl: false,
            locale: None,
            shadow: None,
            strut: None,
            stroke: None,
            placeholders: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_family_is_warned_about_once() {
        use nsh_core::{FontFamily, TextSpan};
        let style = ResolvedTextStyle { font_family: Some(FontFamily::new("Nope")), ..Default::default() };
        let text = AttributedText {
            text: "a".to_owned(),
            spans: vec![TextSpan { start: 0, end: 1, style }],
            ..Default::default()
        };
        let engine = SkiaTextEngine::new();
        engine.prepare(&text);
        engine.prepare(&text);
        assert_eq!(engine.warned.borrow().len(), 1);
    }

    fn warnings_for(family: &str) -> usize {
        use nsh_core::{FontFamily, TextSpan};
        let registry = Arc::new(FontRegistry::new(false));
        registry
            .register(include_bytes!("../../supermotion/tests/fixtures/fonts/Custom.ttf"))
            .expect("Custom is a font");
        let engine = SkiaTextEngine::with_fonts(registry);
        let style = ResolvedTextStyle { font_family: Some(FontFamily::new(family)), ..Default::default() };
        let text = AttributedText {
            text: "M".to_owned(),
            spans: vec![TextSpan { start: 0, end: 1, style }],
            ..Default::default()
        };
        engine.prepare(&text);
        engine.warned.borrow().len()
    }

    #[test]
    fn a_font_list_with_an_entry_that_resolves_warns_about_nothing() {
        assert_eq!(warnings_for("Nope, Custom"), 0);
        assert_eq!(warnings_for("'Nope, Inc', Custom"), 0);
        assert_eq!(warnings_for("sans-serif, Nope"), 0);
    }

    #[test]
    fn a_font_list_where_nothing_resolves_warns_about_each_name() {
        assert_eq!(warnings_for("Nope, Nada"), 2);
    }

    #[test]
    fn a_text_seen_before_is_not_shaped_again_and_lays_out_as_a_new_one_does() {
        let text = AttributedText { text: "One two three four five six".to_owned(), ..Default::default() };
        let engine = SkiaTextEngine::new();
        let first = engine.prepare(&text);
        for width in [60.0, 400.0, 90.5, 60.0] {
            let again = engine.prepare(&text);
            assert!(Rc::ptr_eq(&first.0, &again.0));
            let size = engine.measure(&again, Some(Points(width)));
            let new = SkiaTextEngine::new();
            let fresh = new.prepare(&text);
            assert_eq!(size, new.measure(&fresh, Some(Points(width))), "at {width}");
            assert_eq!(engine.first_baseline(&again, size.width), new.first_baseline(&fresh, size.width));
            let (held, laid) = (engine.layout(&again, size), new.layout(&fresh, size));
            assert_eq!(format!("{held:?}"), format!("{laid:?}"), "at {width}");
            assert_eq!(engine.measure(&again, None), new.measure(&fresh, None));
        }
    }

    #[test]
    fn a_font_that_arrives_later_is_used_by_a_text_seen_before() {
        use nsh_core::{FontFamily, TextSpan};
        let registry = Arc::new(FontRegistry::new(false));
        let engine = SkiaTextEngine::with_fonts(registry.clone());
        let style = ResolvedTextStyle { font_family: Some(FontFamily::new("Custom")), ..Default::default() };
        let text = AttributedText {
            text: "MMMM".to_owned(),
            spans: vec![TextSpan { start: 0, end: 4, style }],
            ..Default::default()
        };
        let before = engine.measure(&engine.prepare(&text), None);
        registry
            .register(include_bytes!("../../supermotion/tests/fixtures/fonts/Custom.ttf"))
            .expect("Custom is a font");
        let after = engine.measure(&engine.prepare(&text), None);
        let new = SkiaTextEngine::with_fonts(registry);
        assert_ne!(before, after);
        assert_eq!(after, new.measure(&new.prepare(&text), None));
    }

    #[test]
    fn utf16_slicing_handles_surrogate_pairs() {
        let text = "a\u{1F600}b";
        assert_eq!(utf16_slice(text, 0, 1), "a");
        assert_eq!(utf16_slice(text, 1, 3), "\u{1F600}");
        assert_eq!(utf16_slice(text, 2, 3), "");
        assert_eq!(utf16_slice(text, 3, 4), "b");
        assert_eq!(utf16_slice(text, 3, 99), "b");
        assert_eq!(utf16_slice(text, 4, 1), "");
        let ascii = "hello world";
        assert_eq!(utf16_slice(ascii, 0, 5), "hello");
        assert_eq!(utf16_slice(ascii, 6, 99), "world");
        assert_eq!(utf16_slice(ascii, 5, 2), "");
        assert_eq!(utf16_slice("", 0, 5), "");
    }

    #[test]
    fn hash_attributed_matches_paragraph_spec_hash() {
        use nsh_core::{Color, FontFamily, TextShadow, TextSpan};
        let style_a = ResolvedTextStyle {
            color: Color::rgba(10, 20, 30, 255),
            font_size: px(18.0),
            font_weight: 600,
            font_family: Some(FontFamily::new("Inter")),
            italic: true,
            ..Default::default()
        };
        let style_b = ResolvedTextStyle { font_size: px(24.0), hidden: true, ..Default::default() };
        let text = AttributedText {
            text: "ab\u{FFFC}cd\u{1F600}ef".to_owned(),
            spans: vec![TextSpan { start: 1, end: 4, style: style_a }, TextSpan { start: 6, end: 8, style: style_b }],
            attachments: vec![TextAttachment { index: 2, width: px(12.0), height: px(10.0) }],
            align: TextAlign::Center,
            max_lines: 2,
            ellipsize: EllipsizeMode::Tail,
            no_wrap: true,
            rtl: true,
            shadow: Some(TextShadow {
                color: Color::rgba(0, 0, 0, 128),
                offset_x: px(1.0),
                offset_y: px(2.0),
                radius: px(4.0),
            }),
            paragraph_strut: Some(style_a),
            ..Default::default()
        };
        let ascents = [8.5f32];
        let spec = ParagraphSpec::from_attributed(&text).with_ascents(&ascents);
        let mut expected = Fnv::new();
        spec.hash_into(&mut expected);
        assert_eq!(hash_attributed(&text, &ascents), expected.finish());
    }

    #[test]
    fn shaped_cache_lru_evicts_cold_entries_and_preserves_hot_entries() {
        let engine = SkiaTextEngine::new();
        let make = |label: &str| {
            let text = plain_text(label);
            let spec = ParagraphSpec::from_attributed(&text);
            let fonts = engine.fonts.borrow();
            Rc::new(ShapedParagraph {
                paragraph: RefCell::new(build_paragraph(&fonts, &spec)),
                spec,
                wrapped_at: Cell::new(None),
                natural_size: Cell::new(None),
                laid_out: RefCell::new(None),
            })
        };
        let mut cache = ShapedCache::new(3);
        let a = make("a");
        let b = make("b");
        let c = make("c");
        let d = make("d");
        cache.insert(1, Rc::clone(&a));
        cache.insert(2, Rc::clone(&b));
        cache.insert(3, Rc::clone(&c));
        assert!(cache.get(1).is_some_and(|hit| Rc::ptr_eq(&hit, &a)));
        cache.insert(4, Rc::clone(&d));
        assert!(cache.get(1).is_some_and(|hit| Rc::ptr_eq(&hit, &a)));
        assert!(cache.get(2).is_none());
        assert!(cache.get(3).is_some_and(|hit| Rc::ptr_eq(&hit, &c)));
        assert!(cache.get(4).is_some_and(|hit| Rc::ptr_eq(&hit, &d)));
    }

    fn shape(text: &str, size: f32, max_width: Option<f32>) -> TextShape {
        TextShape {
            text: text.to_owned(),
            family: None,
            font_size: size,
            font_weight: 400,
            italic: false,
            variant: FontVariant::default(),
            variations: FontVariationSettings::default(),
            letter_spacing: 0.0,
            line_height: 0.0,
            align: TextAlign::Left,
            max_width,
            max_lines: 0,
        }
    }

    #[test]
    fn shaped_width_is_the_width_the_engine_that_paints_measures() {
        let registry = FontRegistry::new(false);
        let text = "中文 text";
        let shaped = TextShaper::new(&registry).shape(&shape(text, 20.0, None), &[]);
        let engine = SkiaTextEngine::new();
        let measured = engine.measure(&engine.prepare(&plain_text(text)), None).width.0;
        assert!((shaped.width - measured).abs() < 0.01, "shaped {} measured {measured}", shaped.width);
    }

    #[test]
    fn a_centred_paragraph_lays_each_line_out_inside_its_measured_width() {
        let registry = FontRegistry::new(false);
        let text = "ab\nabcd";
        let centred = TextShape { align: TextAlign::Center, ..shape(text, 20.0, None) };
        let shaped = TextShaper::new(&registry).shape(&centred, &[(0, utf16_len(text))]);
        assert_eq!(shaped.lines.len(), 2, "{:?}", shaped.lines);
        assert!(shaped.lines[0].x > 0.0, "the short line is centred: {:?}", shaped.lines[0]);
        assert!(shaped.lines[1].x.abs() < 0.5, "the widest line starts at the edge: {:?}", shaped.lines[1]);
        assert!(shaped.boxes[0].x > 0.0, "its unit sits where its line does: {:?}", shaped.boxes[0]);
    }

    #[test]
    fn a_centred_line_is_centred_on_the_measured_width_not_the_wrap_width() {
        let registry = FontRegistry::new(false);
        let text = "Hi";
        let centred = TextShape { align: TextAlign::Center, ..shape(text, 20.0, Some(1200.0)) };
        let shaped = TextShaper::new(&registry).shape(&centred, &[(0, utf16_len(text))]);
        assert!(shaped.width < 1200.0, "the text is measured at its own width: {}", shaped.width);
        let only = &shaped.boxes[0];
        assert!(only.x.abs() < 0.5, "the box starts at the measured edge: {only:?}");
        assert!((only.x + only.width - shaped.width).abs() < 0.5, "{only:?} in {}", shaped.width);
    }

    #[test]
    fn a_range_gets_one_box_per_line_it_crosses() {
        let registry = FontRegistry::new(false);
        let text = "alpha beta gamma delta";
        let range = (0, utf16_len(text));
        let shaped = TextShaper::new(&registry).shape(&shape(text, 20.0, Some(80.0)), &[range]);
        assert!(shaped.lines.len() >= 2, "{:?}", shaped.lines);
        assert_eq!(shaped.boxes.len(), shaped.lines.len(), "{:?}", shaped.boxes);
        for (index, line) in shaped.lines.iter().enumerate() {
            assert_eq!(shaped.boxes[index].line, index);
            assert!((shaped.boxes[index].y - line.y).abs() < 0.5, "box {:?} line {:?}", shaped.boxes[index], line);
        }
    }

    fn plain_text(content: &str) -> AttributedText {
        use nsh_core::TextSpan;
        let style = ResolvedTextStyle { font_size: px(20.0), ..Default::default() };
        AttributedText {
            text: content.to_owned(),
            spans: vec![TextSpan { start: 0, end: utf16_len(content), style }],
            ..Default::default()
        }
    }

    #[test]
    fn the_fallback_warning_is_printed_once_and_never_by_a_silenced_engine() {
        let once = AtomicBool::new(false);
        assert!(fallback_warning(false, &once, '漢', || true).is_none());
        assert!(!once.load(Ordering::Relaxed), "a silenced engine leaves the line to the next engine");
        let line = fallback_warning(true, &once, '漢', || true).expect("the first line is printed");
        assert!(line.contains("drawing them with this machine's fonts"), "{line}");
        assert!(fallback_warning(true, &once, '\u{1F600}', || true).is_none(), "one line per process");
    }

    #[test]
    fn the_fallback_warning_for_an_emoji_names_the_command_that_adds_an_emoji_font() {
        const COMMAND: &str = "supermotion fonts add \"Noto Color Emoji\"";
        for emoji in ['\u{1F600}', '\u{263A}', '\u{1F1EF}', '\u{20E3}'] {
            for installed in [true, false] {
                let line = fallback_warning(true, &AtomicBool::new(false), emoji, || installed).expect("a line");
                assert!(line.contains(COMMAND), "{line}");
                assert!(line.contains("import \"./fonts/NotoColorEmoji-400.ttf\""), "{line}");
            }
        }
        let line = fallback_warning(true, &AtomicBool::new(false), '漢', || true).expect("a line");
        assert!(!line.contains("Emoji"), "{line}");
    }

    #[test]
    fn the_fallback_warning_says_when_no_font_on_this_machine_has_the_character() {
        let line = fallback_warning(true, &AtomicBool::new(false), '\u{10FFFE}', || false).expect("a line");
        assert!(line.starts_with("warning: no font on this machine has the character"), "{line}");
        assert!(line.contains("U+10FFFE"), "{line}");
    }

    #[test]
    fn a_fallback_paragraph_measures_at_the_width_a_painter_draws_it() {
        let engine = SkiaTextEngine::new();
        let text = plain_text("中文 text");
        let measured = engine.measure(&engine.prepare(&text), None).width.0;
        let mut paragraph = paragraph_from_spec(&FontSet::new(false), &ParagraphSpec::from_attributed(&text));
        paragraph.layout(NATURAL_WIDTH);
        assert_eq!(paragraph.max_intrinsic_width(), measured);
    }
}
