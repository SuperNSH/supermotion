use std::{collections::BTreeMap, sync::Arc};

use nsh_core::canvas::{CanvasOp, Drawing, FillRule, LineCap, LineJoin, Num, Paint as Ink, PathOp};
use nsh_core::{BlendMode, Filter, Matrix as CoreMatrix, TransformKind};
use nsh_media::ToneMapping;
use nsh_render::SkiaTextEngine;
use nsh_scene::display::GradientStop as SceneStop;
use nsh_scene::display::{
    AxisOffset, AxisPosition, BorderStroke, CanvasItem, ClipSegment, ClipShape, DisplayItem, DisplayList, FillPathItem,
    FillRRectItem, ImageItem, LayerBlend, LayerFilter, LinearGradient, Matrix, Paint, Point as ScenePoint, Radii, Rect,
    Rgba, Shadow as ShadowItem, Size as DSize, StrokeRRectItem,
};

use super::{
    eval::{Clip, Placed, cue_at, empty_text, place_box, settled, source_seconds, spoken_words},
    media::{CachedImage, ImageCache},
    model::*,
    text::{TextCache, TextJob, drop_shadow, wrap_width},
    tree::Tree,
};
use crate::{
    render::{Stepped, parts_key},
    video::carrier_key,
};

const CIRCLE_K: f32 = 0.5522848;
const TAU: f32 = std::f32::consts::TAU;

pub fn composite(list: &DisplayList, overlay: &DisplayList) -> DisplayList {
    let mut merged = list.clone();
    append(&mut merged, overlay);
    merged
}

fn append(list: &mut DisplayList, part: &DisplayList) {
    for item in part.items() {
        list.push(item.clone());
    }
}

pub(crate) fn stepped_with(stepped: &Stepped, overlay: &DisplayList) -> Stepped {
    let parts: Vec<(DisplayList, u32)> =
        stepped.parts.iter().map(|(list, weight)| (composite(list, overlay), *weight)).collect();
    Stepped { key: parts_key(parts.iter().map(|(list, _)| list.hash()), stepped.total), parts, total: stepped.total }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct View {
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) scale: f32,
    pub(crate) video_fps: Option<f64>,
}

#[derive(Default)]
pub(crate) struct OverlayCache {
    tree: Tree,
    texts: TextCache,
    pictures: BTreeMap<String, Arc<CachedImage>>,
    file_seconds: BTreeMap<String, f64>,
}

impl OverlayCache {
    pub(crate) fn new(document: &EditDocument, file_seconds: BTreeMap<String, f64>) -> Self {
        Self { tree: Tree::of(document), file_seconds, ..Self::default() }
    }

    pub(super) fn forget_pictures(&mut self) {
        self.pictures.clear();
    }
}

pub(crate) struct Overlay<'a> {
    pub(crate) document: &'a EditDocument,
    pub(crate) view: View,
    pub(crate) engine: &'a SkiaTextEngine,
    pub(crate) images: &'a ImageCache,
    pub(crate) hidden: &'a [String],
    pub(crate) cache: &'a mut OverlayCache,
}

pub fn overlay(
    document: &EditDocument,
    frame: u32,
    width: f32,
    height: f32,
    scale: f32,
    engine: &SkiaTextEngine,
    images: &ImageCache,
    hidden: &[String],
) -> Result<DisplayList, String> {
    let view = View { width, height, scale, video_fps: None };
    let mut cache = OverlayCache::new(document, BTreeMap::new());
    Overlay { document, view, engine, images, hidden, cache: &mut cache }.frame(frame)
}

impl Overlay<'_> {
    pub(crate) fn frame(&mut self, frame: u32) -> Result<DisplayList, String> {
        let mut list = self.view.list();
        for root in 0..self.cache.tree.roots().len() {
            let index = self.cache.tree.roots()[root];
            self.paint(&mut list, index, frame)?;
        }
        Ok(list)
    }

    pub(crate) fn each(&mut self, frame: u32, mut visit: impl FnMut(&str, DisplayList)) -> Result<(), String> {
        for root in 0..self.cache.tree.roots().len() {
            let index = self.cache.tree.roots()[root];
            let mut list = self.view.list();
            self.paint(&mut list, index, frame)?;
            if !list.is_empty() {
                visit(&self.document.layers[index].name, list);
            }
        }
        Ok(())
    }

    fn shown_at(&self, index: usize, outer: u32) -> Option<u32> {
        let layer = &self.document.layers[index];
        let local = outer.checked_sub(layer.from).filter(|local| layer.visible && *local < layer.duration)?;
        let paints = match layer.kind {
            Kind::Audio => false,
            Kind::Group => self.cache.tree.children(index).iter().any(|child| self.shown_at(*child, local).is_some()),
            Kind::Caption => layer.captions.as_ref().is_some_and(|captions| cue_at(captions, local).is_some()),
            _ => !empty_text(layer),
        };
        (paints && !self.hidden.contains(&layer.id)).then_some(local)
    }

    fn paint(&mut self, list: &mut DisplayList, index: usize, outer: u32) -> Result<(), String> {
        let Some(local) = self.shown_at(index, outer) else { return Ok(()) };
        let resting = &self.document.layers[index];
        let layer = settled(resting, local);
        let size = if layer.kind == Kind::Badge {
            self.cache.texts.badge_size(index, &layer, self.engine)
        } else {
            (layer.width, layer.height)
        };
        let Some(placed) = place_box(&layer, local, (self.view.width, self.view.height), size) else {
            return Ok(());
        };
        if placed.scale * placed.scale_x == 0.0 || placed.scale * placed.scale_y == 0.0 {
            return Ok(());
        }
        let pr = self.view.scale;
        let rect = Rect::new(placed.left * pr, placed.top * pr, placed.width * pr, placed.height * pr);
        list.push(DisplayItem::Save);
        let matrix = transform(&placed, pr);
        if !matrix.is_identity() {
            list.push(DisplayItem::Concat(Box::new(matrix)));
        }
        for clip in placed.clips.into_iter().flatten() {
            match clip {
                Clip::Wipe(p) => {
                    list.push(DisplayItem::ClipRect(Rect::new(rect.x, rect.y, rect.width * p, rect.height)));
                }
                Clip::Iris(radius) => list.push(DisplayItem::ClipPath { shape: circle(rect, radius * pr) }),
            }
        }
        if layer.backdrop_blur > 0.0 {
            // why: nsh-render paints BackdropFilter as a save_layer, so the group needs both restores or its Save leaks.
            list.push(DisplayItem::Save);
            list.push(DisplayItem::ClipRRect { rect, radii: layer.radii((placed.width, placed.height), pr, 0.0) });
            list.push(DisplayItem::BackdropFilter {
                filters: vec![LayerFilter::Blur { sigma: layer.backdrop_blur * pr }],
                alpha: placed.opacity,
            });
            list.push(DisplayItem::Restore);
            list.push(DisplayItem::Restore);
        }
        let mut opened = 1usize;
        let isolated = layer.mask.is_some() || self.cache.tree.blends_inside(index);
        if layer.blend != BlendMode::Normal || (isolated && placed.opacity >= 1.0) {
            list.push(DisplayItem::SaveLayerBlend { alpha: placed.opacity, blend: LayerBlend::Css(layer.blend) });
            opened += 1;
        } else if placed.opacity < 1.0 {
            list.push(DisplayItem::SaveLayerAlpha { alpha: placed.opacity });
            opened += 1;
        }
        let filters = layer_filters(&layer, &placed, pr);
        let filtered = !filters.is_empty();
        if filtered {
            list.push(DisplayItem::SaveLayerFilter { filters });
        }
        self.paint_content(list, index, &layer, local, rect)?;
        if filtered {
            list.push(DisplayItem::Restore);
        }
        if let Some(mask) = layer.mask {
            let area = Rect::new(rect.x, rect.y, layer.width * pr, layer.height * pr);
            paint_mask(list, mask, area, pr);
        }
        for _ in 0..opened {
            list.push(DisplayItem::Restore);
        }
        Ok(())
    }

    fn paint_content(
        &mut self,
        list: &mut DisplayList,
        index: usize,
        layer: &Layer,
        local: u32,
        rect: Rect,
    ) -> Result<(), String> {
        let pr = self.view.scale;
        match layer.kind {
            Kind::Text | Kind::Caption | Kind::Badge => self.paint_words(list, index, layer, local, rect),
            Kind::Shape => paint_shape(list, layer, &rect, pr),
            Kind::Image => {
                let picture = self.picture(layer.src.as_deref().expect("an image source"))?;
                paint_picture(list, layer, &rect, pr, picture);
            }
            Kind::Video => {
                let src = layer.src.as_deref().expect("a video source");
                let media = layer.media.as_ref().expect("a video's media");
                let Some(fps) = self.view.video_fps else { return Ok(()) };
                let seconds =
                    source_seconds(media, (local, layer.duration), fps, self.cache.file_seconds.get(src).copied());
                let tone = if media.tone == Tone::None { ToneMapping::None } else { ToneMapping::Auto };
                let key = carrier_key((seconds * 1e6).round() as u64, tone, &format!("asset:/{src}"));
                paint_picture(list, layer, &rect, pr, Picture { key: key.into(), data: None, natural_size: None });
            }
            Kind::Group => {
                list.push(DisplayItem::Save);
                list.push(DisplayItem::Translate { x: rect.x, y: rect.y });
                for child in 0..self.cache.tree.children(index).len() {
                    let child = self.cache.tree.children(index)[child];
                    self.paint(list, child, local)?;
                }
                list.push(DisplayItem::Restore);
            }
            Kind::Audio => {}
        }
        Ok(())
    }

    fn paint_words(&mut self, list: &mut DisplayList, slot: usize, layer: &Layer, local: u32, rect: Rect) {
        let pr = self.view.scale;
        let style = layer.text.as_ref().expect("a text style");
        let rect = if layer.kind == Kind::Badge {
            paint_box(list, layer, rect, pr);
            rect.inset(layer.padding.unwrap_or(0.0) * pr + border_width(layer, pr))
        } else {
            rect
        };
        let resting = self.document.layers[slot].text.as_ref().expect("a text style");
        let job = TextJob {
            slot,
            layer,
            resting_color: resting.color,
            local,
            rect,
            wrap: wrap_width(&rect, style.max_width, pr),
            pr,
            shadow: layer.own_shadow(),
        };
        let Some(captions) = &layer.captions else {
            return self.cache.texts.paint_text(list, &job, self.engine);
        };
        if let Some(cue) = cue_at(captions, local) {
            let words = spoken_words(captions, cue, local);
            self.cache.texts.paint_caption(list, &job, (cue, &words), self.engine);
        }
    }

    fn picture(&mut self, src: &str) -> Result<Picture, String> {
        if !self.cache.pictures.contains_key(src) {
            let picture = self.images.load(src)?;
            self.cache.pictures.insert(src.to_owned(), picture);
        }
        let image = &self.cache.pictures[src];
        let pr = self.view.scale;
        Ok(Picture {
            key: format!("{src}@{}", image.stamp).into(),
            data: Some(image.bytes.clone()),
            natural_size: image.size.map(|(width, height)| DSize::new(width as f32 * pr, height as f32 * pr)),
        })
    }
}

struct Picture {
    key: Arc<str>,
    data: Option<Arc<[u8]>>,
    natural_size: Option<DSize>,
}

impl View {
    fn list(&self) -> DisplayList {
        DisplayList::new(DSize::new(self.width * self.scale, self.height * self.scale), self.scale, Rgba::TRANSPARENT)
    }
}

fn layer_filters(layer: &Layer, placed: &Placed, pr: f32) -> Vec<LayerFilter> {
    let mut filters = Vec::new();
    if layer.casts_as_a_whole() {
        filters.extend(layer.shadows.iter().map(|shadow| drop_shadow(*shadow, pr)));
    }
    if layer.filters != Filters::default() {
        let colors = css_filters(layer.filters, layer.filter_order);
        filters.extend(colors.iter().filter_map(Filter::color_matrix).map(LayerFilter::ColorMatrix));
    }
    if placed.blur > 0.0 {
        filters.push(LayerFilter::Blur { sigma: placed.blur * pr });
    }
    filters
}

fn css_filters(filters: Filters, order: FilterOrder) -> Vec<Filter> {
    let resting = Filters::default();
    let changed = order.0.into_iter().filter(|name| filters.of(*name) != resting.of(*name));
    changed
        .map(|name| {
            let amount = filters.of(name);
            match name {
                FilterName::Brightness => Filter::Brightness(amount),
                FilterName::Contrast => Filter::Contrast(amount),
                FilterName::Saturate => Filter::Saturate(amount),
                FilterName::Hue => Filter::HueRotate(nsh_core::geometry::deg(amount)),
                FilterName::Grayscale => Filter::Grayscale(amount),
                FilterName::Sepia => Filter::Sepia(amount),
                FilterName::Invert => Filter::Invert(amount),
            }
        })
        .collect()
}

fn paint_mask(list: &mut DisplayList, mask: Mask, rect: Rect, pr: f32) {
    let area = Rect::new(
        rect.x + mask.x * rect.width,
        rect.y + mask.y * rect.height,
        mask.width * rect.width,
        mask.height * rect.height,
    );
    let radius = (mask.radius * pr).min(area.width / 2.0).min(area.height / 2.0);
    let mut segments = match mask.shape {
        MaskShape::Rect => rounded(area, radius, radius),
        MaskShape::Ellipse => rounded(area, area.width / 2.0, area.height / 2.0),
    };
    if mask.invert {
        let around = rect.inset(-(INVERTED_MASK_REACH as f32) * pr);
        segments.extend(rounded(around, 0.0, 0.0));
    }
    list.push(DisplayItem::SaveLayerBlend { alpha: 1.0, blend: LayerBlend::DestinationIn });
    let soft = mask.feather > 0.0;
    if soft {
        list.push(DisplayItem::SaveLayerFilter { filters: vec![LayerFilter::Blur { sigma: mask.feather / 2.0 * pr }] });
    }
    list.push(DisplayItem::FillPath(Box::new(FillPathItem {
        shape: ClipShape { segments, even_odd: true, anti_alias: true },
        paint: Paint::solid(Rgba::WHITE),
    })));
    if soft {
        list.push(DisplayItem::Restore);
    }
    list.push(DisplayItem::Restore);
}

fn rounded(area: Rect, radius_x: f32, radius_y: f32) -> Vec<ClipSegment> {
    let (left, top, right, bottom) = (area.x, area.y, area.x + area.width, area.y + area.height);
    let point = ScenePoint::new;
    if radius_x <= 0.0 || radius_y <= 0.0 {
        return vec![
            ClipSegment::Move(point(left, top)),
            ClipSegment::Line(point(right, top)),
            ClipSegment::Line(point(right, bottom)),
            ClipSegment::Line(point(left, bottom)),
            ClipSegment::Close,
        ];
    }
    let (bend_x, bend_y) = (radius_x * (1.0 - CIRCLE_K), radius_y * (1.0 - CIRCLE_K));
    vec![
        ClipSegment::Move(point(left + radius_x, top)),
        ClipSegment::Line(point(right - radius_x, top)),
        ClipSegment::Cubic([point(right - bend_x, top), point(right, top + bend_y), point(right, top + radius_y)]),
        ClipSegment::Line(point(right, bottom - radius_y)),
        ClipSegment::Cubic([
            point(right, bottom - bend_y),
            point(right - bend_x, bottom),
            point(right - radius_x, bottom),
        ]),
        ClipSegment::Line(point(left + radius_x, bottom)),
        ClipSegment::Cubic([
            point(left + bend_x, bottom),
            point(left, bottom - bend_y),
            point(left, bottom - radius_y),
        ]),
        ClipSegment::Line(point(left, top + radius_y)),
        ClipSegment::Cubic([point(left, top + bend_y), point(left + bend_x, top), point(left + radius_x, top)]),
        ClipSegment::Close,
    ]
}

fn translation(x: f32, y: f32) -> CoreMatrix {
    let mut matrix = CoreMatrix::IDENTITY;
    matrix.0[12] = f64::from(x);
    matrix.0[13] = f64::from(y);
    matrix
}

pub(super) fn transform(placed: &Placed, pr: f32) -> Matrix {
    let cx = placed.left + placed.width * placed.anchor.x;
    let cy = placed.top + placed.height * placed.anchor.y;
    let mut matrix = translation(-cx, -cy);
    if placed.scale_x != 1.0 || placed.scale_y != 1.0 {
        let mut stretch = CoreMatrix::IDENTITY;
        stretch.0[0] = f64::from(placed.scale_x);
        stretch.0[5] = f64::from(placed.scale_y);
        matrix = matrix.mul(&stretch);
    }
    if placed.rotation != 0.0 {
        matrix = matrix.mul(&CoreMatrix::of(TransformKind::Rotate, f64::from(placed.rotation)));
    }
    if placed.scale != 1.0 {
        matrix = matrix.mul(&CoreMatrix::of(TransformKind::Scale, f64::from(placed.scale)));
    }
    matrix = matrix.mul(&translation(cx, cy));
    let mut out = Matrix::from_core(&matrix);
    out.0[12] *= pr;
    out.0[13] *= pr;
    out
}

fn circle(rect: Rect, radius: f32) -> ClipShape {
    let (cx, cy) = (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
    let k = CIRCLE_K * radius;
    let point = |x: f32, y: f32| ScenePoint::new(x, y);
    ClipShape {
        segments: vec![
            ClipSegment::Move(point(cx + radius, cy)),
            ClipSegment::Cubic([point(cx + radius, cy + k), point(cx + k, cy + radius), point(cx, cy + radius)]),
            ClipSegment::Cubic([point(cx - k, cy + radius), point(cx - radius, cy + k), point(cx - radius, cy)]),
            ClipSegment::Cubic([point(cx - radius, cy - k), point(cx - k, cy - radius), point(cx, cy - radius)]),
            ClipSegment::Cubic([point(cx + k, cy - radius), point(cx + radius, cy - k), point(cx + radius, cy)]),
            ClipSegment::Close,
        ],
        even_odd: false,
        anti_alias: true,
    }
}

fn linear_paint(gradient: &Gradient, rect: Rect) -> Paint {
    let angle = gradient.angle.to_radians();
    let (sin, cos) = angle.sin_cos();
    let length = (rect.width * sin.abs() + rect.height * cos.abs()).max(f32::EPSILON);
    let (cx, cy) = (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
    let (dx, dy) = (sin, -cos);
    Paint::Linear(Box::new(LinearGradient {
        start: ScenePoint::new(cx - dx * length / 2.0, cy - dy * length / 2.0),
        end: ScenePoint::new(cx + dx * length / 2.0, cy + dy * length / 2.0),
        stops: gradient.stops.iter().map(|stop| SceneStop::new(stop.at, stop.color.rgba())).collect(),
        repeat: None,
    }))
}

fn push_box_shadows(list: &mut DisplayList, layer: &Layer, inset: bool, rect: Rect, radii: Radii, pr: f32) {
    for shadow in layer.shadows.iter().rev().filter(|shadow| shadow.inset == inset) {
        list.push(DisplayItem::BoxShadow(Box::new(ShadowItem {
            rect,
            radii,
            offset_x: shadow.x * pr,
            offset_y: shadow.y * pr,
            blur: shadow.blur * pr,
            spread: 0.0,
            color: shadow.color.rgba(),
            inset,
        })));
    }
}

// why: nsh rounds a border down to whole device pixels, one at least, and the stage and exported TSX draw what nsh lays out.
fn border_width(layer: &Layer, pr: f32) -> f32 {
    layer.border().map_or(0.0, |(_, width)| (width * pr + 1e-3).floor().max(1.0))
}

fn border(layer: &Layer, rect: Rect, radii: Radii, pr: f32) -> Option<DisplayItem> {
    layer.border().map(|(color, _)| {
        DisplayItem::StrokeRRect(Box::new(StrokeRRectItem {
            rect,
            radii,
            stroke: BorderStroke::uniform(border_width(layer, pr), color.rgba()),
        }))
    })
}

fn paint_box(list: &mut DisplayList, layer: &Layer, rect: Rect, pr: f32) {
    let style = layer.box_style.as_ref().expect("a box");
    let radii = scaled_radii(layer, &rect, pr, 0.0);
    push_box_shadows(list, layer, false, rect, radii, pr);
    if let Some(fill) = &style.fill {
        let paint = match fill {
            Fill::Solid(color) => Paint::solid(color.rgba()),
            Fill::Gradient(gradient) => linear_paint(gradient, rect),
        };
        if radii.is_zero() {
            list.push(DisplayItem::FillRect { rect, paint });
        } else {
            list.push(DisplayItem::FillRRect(Box::new(FillRRectItem { rect, radii, paint })));
        }
    }
    push_box_shadows(list, layer, true, rect, radii, pr);
    if let Some(border) = border(layer, rect, radii, pr) {
        list.push(border);
    }
}

fn scaled_radii(layer: &Layer, rect: &Rect, pr: f32, inset: f32) -> Radii {
    layer.radii((rect.width / pr, rect.height / pr), pr, inset)
}

fn push_clip(list: &mut DisplayList, rect: Rect, radii: Radii) {
    if radii.is_zero() {
        list.push(DisplayItem::ClipRect(rect));
    } else {
        list.push(DisplayItem::ClipRRect { rect, radii });
    }
}

fn zoomed(zoom: f32, (x, y): (f32, f32)) -> Matrix {
    let mut matrix = Matrix::IDENTITY;
    matrix.0[0] = zoom;
    matrix.0[5] = zoom;
    matrix.0[12] = x * (1.0 - zoom);
    matrix.0[13] = y * (1.0 - zoom);
    matrix
}

fn paint_picture(list: &mut DisplayList, layer: &Layer, rect: &Rect, pr: f32, picture: Picture) {
    let radii = scaled_radii(layer, rect, pr, 0.0);
    push_box_shadows(list, layer, false, *rect, radii, pr);
    let border_inset = border_width(layer, pr);
    let inner = rect.inset(border_inset);
    let inner_radii = scaled_radii(layer, rect, pr, border_inset);
    let Framing { at, zoom } = layer.framing;
    if zoom != 1.0 {
        list.push(DisplayItem::Save);
        push_clip(list, inner, inner_radii);
        list.push(DisplayItem::Concat(Box::new(zoomed(
            zoom,
            (inner.x + inner.width * at.x, inner.y + inner.height * at.y),
        ))));
    }
    let across = |fraction: f32| AxisPosition { from_end: false, offset: AxisOffset::Fraction(fraction) };
    list.push(DisplayItem::Image(Box::new(ImageItem {
        rect: inner,
        radii: if zoom == 1.0 { inner_radii } else { Radii::default() },
        key: picture.key,
        data: picture.data,
        fit: layer.fit.scene(),
        natural_size: picture.natural_size,
        position_x: across(at.x),
        position_y: across(at.y),
        opacity: 1.0,
        tint: None,
        blur: 0.0,
        pixelated: false,
        pixels: None,
    })));
    if zoom != 1.0 {
        list.push(DisplayItem::Restore);
    }
    push_box_shadows(list, layer, true, inner, inner_radii, pr);
    if let Some(border) = border(layer, *rect, radii, pr) {
        list.push(border);
    }
}

fn paint_shape(list: &mut DisplayList, layer: &Layer, rect: &Rect, pr: f32) {
    let shape = layer.shape.unwrap_or(Shape::Rect);
    let style = layer.box_style.as_ref().expect("a shape box");
    if shape == Shape::Rect {
        paint_box(list, layer, *rect, pr);
        return;
    }
    let (width, height) = (rect.width / pr, rect.height / pr);
    let stroke = if shape.is_stroke() {
        let (color, width) = layer.line();
        Some((color.0, width))
    } else {
        layer.border().map(|(color, width)| (color.0, width))
    };
    let fill = (!shape.is_stroke()).then_some(style.fill.as_ref()).flatten().and_then(Fill::solid).map(|color| color.0);
    let (left, top, right, bottom) = shape_extents(shape, width, height, layer);
    let pad = stroke.map_or(0.0, |(_, width)| width);
    let (x0, x1) = (device_pixel(rect.x + (left - pad) * pr), device_pixel(rect.x + (right + pad) * pr));
    let (y0, y1) = (device_pixel(rect.y + (top - pad) * pr), device_pixel(rect.y + (bottom + pad) * pr));
    let canvas = DisplayItem::Canvas(Box::new(CanvasItem {
        size: DSize::new(x1 - x0, y1 - y0),
        pixel_ratio: pr,
        drawing: Arc::new(shape_drawing(shape, (pad - left, pad - top), width, height, fill, stroke, layer)),
        slots: Vec::new(),
        rtl: false,
    }));
    let shadow = layer.own_shadow().map(|shadow| drop_shadow(shadow, pr));
    list.push(DisplayItem::Save);
    if let Some(shadow) = shadow {
        list.push(DisplayItem::SaveLayerFilter { filters: vec![shadow] });
    }
    list.push(DisplayItem::Translate { x: x0, y: y0 });
    list.push(canvas);
    if shadow.is_some() {
        list.push(DisplayItem::Restore);
    }
    list.push(DisplayItem::Restore);
}

// why: nsh rounds every view frame to whole device pixels, so a canvas is placed where its rounded frame lands.
fn device_pixel(value: f32) -> f32 {
    ((f64::from(value) * 64.0).round() / 64.0 + 0.5).floor() as f32
}

fn shape_extents(shape: Shape, width: f32, height: f32, layer: &Layer) -> (f32, f32, f32, f32) {
    let (cx, cy) = (width / 2.0, height / 2.0);
    match shape {
        Shape::Rect | Shape::Ellipse | Shape::Triangle => (0.0, 0.0, width, height),
        Shape::Star => {
            let outer = width.min(height) / 2.0;
            let step = 180.0 / layer.star_points as f32;
            let mut bounds = (cx, cy, cx, cy);
            for index in 0..layer.star_points * 2 {
                let radius = if index % 2 == 0 { outer } else { outer * layer.star_inner };
                let angle = (-90.0 + step * index as f32).to_radians();
                bounds.0 = bounds.0.min(cx + radius * angle.cos());
                bounds.1 = bounds.1.min(cy + radius * angle.sin());
                bounds.2 = bounds.2.max(cx + radius * angle.cos());
                bounds.3 = bounds.3.max(cy + radius * angle.sin());
            }
            bounds
        }
        Shape::Line => (0.0, cy, width, cy),
        Shape::Arrow => {
            let angle = layer.head_angle.to_radians();
            let side = layer.head_length * angle.sin();
            ((width - layer.head_length * angle.cos()).min(0.0), (cy - side).min(cy), width, (cy + side).max(cy))
        }
    }
}

fn shape_drawing(
    shape: Shape,
    origin: (f32, f32),
    width: f32,
    height: f32,
    fill: Option<u32>,
    stroke: Option<(u32, f32)>,
    layer: &Layer,
) -> Drawing {
    let (ox, oy) = origin;
    let (cx, cy) = (ox + width / 2.0, oy + height / 2.0);
    let c = |value: f32| Num::Const(value);
    let point = |x: f32, y: f32| CanvasOp::Path(PathOp::MoveTo(c(x), c(y)));
    let line = |x: f32, y: f32| CanvasOp::Path(PathOp::LineTo(c(x), c(y)));
    let mut ops = vec![];
    match shape {
        Shape::Ellipse => ops.push(CanvasOp::Path(PathOp::Ellipse {
            geometry: [c(cx), c(cy), c(width / 2.0), c(height / 2.0), c(0.0)],
            start: c(0.0),
            end: c(TAU),
            ccw: false,
        })),
        Shape::Triangle => {
            ops.push(point(cx, oy));
            ops.push(line(ox + width, oy + height));
            ops.push(line(ox, oy + height));
            ops.push(CanvasOp::Path(PathOp::Close));
        }
        Shape::Star => {
            let outer = width.min(height) / 2.0;
            let step = 180.0 / layer.star_points as f32;
            for index in 0..layer.star_points * 2 {
                let radius = if index % 2 == 0 { outer } else { outer * layer.star_inner };
                let angle = (-90.0 + step * index as f32).to_radians();
                let (x, y) = (cx + radius * angle.cos(), cy + radius * angle.sin());
                ops.push(if index == 0 { point(x, y) } else { line(x, y) });
            }
            ops.push(CanvasOp::Path(PathOp::Close));
        }
        Shape::Line => {
            ops.push(point(ox, cy));
            ops.push(line(ox + width, cy));
        }
        Shape::Arrow => {
            let (tip_x, tip_y) = (ox + width, cy);
            let head_angle = layer.head_angle.to_radians();
            let wing = |sign: f32| {
                (
                    tip_x - layer.head_length * (head_angle * sign).cos(),
                    tip_y - layer.head_length * (head_angle * sign).sin(),
                )
            };
            let (lx, ly) = wing(1.0);
            let (rx, ry) = wing(-1.0);
            ops.push(point(ox, cy));
            ops.push(line(tip_x, tip_y));
            ops.push(point(lx, ly));
            ops.push(line(tip_x, tip_y));
            ops.push(line(rx, ry));
        }
        Shape::Rect => {}
    }
    if let Some(fill) = fill {
        ops.push(CanvasOp::FillStyle(Ink::Color(nsh_core::Color(fill))));
        ops.push(CanvasOp::Fill(None, FillRule::NonZero));
    }
    if let Some((color, width)) = stroke {
        ops.push(CanvasOp::StrokeStyle(Ink::Color(nsh_core::Color(color))));
        ops.push(CanvasOp::LineWidth(c(width)));
        ops.push(CanvasOp::LineCap(LineCap::Round));
        ops.push(CanvasOp::LineJoin(LineJoin::Round));
        ops.push(CanvasOp::Stroke(None));
    }
    Drawing { ops, ..Default::default() }
}
