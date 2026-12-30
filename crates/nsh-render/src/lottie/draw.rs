use std::cell::Cell;

use skia_safe::{
    AlphaType, BlendMode, Canvas, ClipOp, Color, ColorType, Data, FilterMode, Image, ImageInfo, M44, MipmapMode,
    Paint as SkPaint, PaintCap, PaintJoin, PaintStyle, Path, Rect, SamplingOptions,
    canvas::{SaveLayerRec, SrcRectConstraint},
    images, surfaces,
};

use super::{
    effects::{MatteChannel, Step, StrokePlan},
    eval::Cx,
    geometry::{Contour, Geom, path_geom, to_path, to_skia_matrix, transform_geom, trim_geoms},
    paint::{Blend, FillStyle, NORMAL, apply_style, dash_effect, luma_filter, override_color},
    parse::{Comp, Content, Layer, LottieImage, MaskDef, MaskMode, MatteKind},
    shapes::{Node, PaintNode, Picture},
    text::{FontBook, LetterDraw},
    three::{Mat4, View, flat, inverse4, is_finite4, mul4, on_plane, place, to_m44},
};

const MAX_LAYER_DEPTH: usize = 128;
const FEATHER_SIGMA: f64 = 0.38;
const EDGE_PIXELS: f32 = 2.0;
const MIN_REACH: f64 = std::f64::consts::SQRT_2;

pub(super) struct Painter<'a> {
    pub(super) canvas: &'a Canvas,
    pub(super) cx: &'a Cx<'a>,
    pub(super) fonts: &'a FontBook,
    pub(super) font_version: u32,
    pub(super) fps: f64,
    pub(super) depth: Cell<usize>,
}

#[derive(Clone, Copy)]
struct Stage<'a> {
    comp: &'a Comp,
    time: f64,
    view: Option<View>,
    size: [f64; 2],
}

struct Drawn<'a> {
    stage: Stage<'a>,
    layer: &'a Layer,
    place: Mat4,
    picture: Option<Picture>,
    letters: Vec<LetterDraw>,
    backdrop: Option<(Image, M44)>,
    alpha: f64,
    extent: Option<Rect>,
    bounds: Rect,
    steps: Vec<(Step, Option<Rect>)>,
}

struct ImageBytes(std::sync::Arc<Vec<u8>>);

impl AsRef<[u8]> for ImageBytes {
    fn as_ref(&self) -> &[u8] {
        self.0.as_slice()
    }
}

fn skia_image(image: &LottieImage) -> Option<Image> {
    let alpha = if image.premultiplied { AlphaType::Premul } else { AlphaType::Unpremul };
    let info = ImageInfo::new((image.width as i32, image.height as i32), ColorType::RGBA8888, alpha, None);
    images::raster_from_data(&info, Data::new_with_owner(ImageBytes(image.rgba.clone())), image.width as usize * 4)
}

fn smooth_paint() -> SkPaint {
    let mut paint = SkPaint::default();
    paint.set_anti_alias(true);
    paint
}

fn blending(mode: BlendMode) -> SkPaint {
    let mut paint = SkPaint::default();
    paint.set_blend_mode(mode);
    paint
}

fn layer_paint(alpha: f64, blend: Blend) -> SkPaint {
    let mut paint = SkPaint::default();
    paint.set_alpha_f(alpha as f32);
    blend.apply(&mut paint);
    paint
}

fn matte_paint(luma: bool, inverted: bool) -> SkPaint {
    let mut paint = blending(if inverted { BlendMode::DstOut } else { BlendMode::DstIn });
    if luma {
        paint.set_color_filter(luma_filter());
    }
    paint
}

fn bounds_of([width, height]: [f64; 2]) -> Rect {
    Rect::from_wh(width as f32, height as f32)
}

fn is_plain(mask: &MaskDef) -> bool {
    let still = |prop: &super::value::VecProp, wanted: f64| {
        prop.expression.is_none() && prop.values().flatten().all(|value| *value == wanted)
    };
    mask.mode == MaskMode::Add
        && still(&mask.opacity, 100.0)
        && still(&mask.expansion, 0.0)
        && still(&mask.feather, 0.0)
}

impl Content {
    fn size(&self) -> Option<[f64; 2]> {
        match self {
            Self::Solid { size, .. } | Self::Image { size, .. } | Self::Precomp { size, .. } => Some(*size),
            Self::Adjustment { size } => *size,
            _ => None,
        }
    }
}

impl<'a> Painter<'a> {
    fn within(&self, paint: &SkPaint, draw: impl FnOnce()) {
        self.within_extent(paint, None, draw);
    }

    fn within_extent(&self, paint: &SkPaint, extent: Option<Rect>, draw: impl FnOnce()) {
        let layer = SaveLayerRec::default().paint(paint);
        match &extent {
            Some(extent) => self.canvas.save_layer(&layer.bounds(extent)),
            None => self.canvas.save_layer(&layer),
        };
        draw();
        self.canvas.restore();
    }

    fn pixel(&self) -> f32 {
        let matrix = self.canvas.local_to_device_as_3x3();
        let area = (matrix.scale_x() * matrix.scale_y() - matrix.skew_x() * matrix.skew_y()).abs();
        if area > 0.0 { area.sqrt().recip() } else { 1.0 }
    }

    fn measure(&self, drawn: &mut Drawn<'_>) {
        let room = self.pixel() * EDGE_PIXELS;
        let extent = match (&drawn.layer.content, &drawn.picture) {
            (Content::Shapes(_), Some(picture)) => extent_of_nodes(picture, &picture.nodes),
            (Content::Text(_), _) => drawn.letters.iter().map(extent_of_letter).reduce(join),
            (Content::Adjustment { size }, _) => Some(bounds_of(size.unwrap_or(drawn.stage.size))),
            (content, _) => content.size().map(bounds_of),
        };
        drawn.bounds = extent.unwrap_or_default();
        drawn.extent = Some(drawn.bounds.with_outset((room, room)));
        let bounds = match &drawn.layer.content {
            Content::Adjustment { size } => Some(bounds_of(size.unwrap_or(drawn.stage.size))),
            content => content.size().map(bounds_of),
        };
        let mut extent = drawn.extent;
        for effect in &drawn.layer.effects {
            let step = effect.at(self.cx, drawn.stage.time, bounds);
            let input = extent;
            extent = match &step {
                Step::Filter(filter) => input.map(|input| filter.compute_fast_bounds(input)),
                Step::Place(matrix, _) => input.map(|input| to_skia_matrix(matrix).map_rect(input).0),
                Step::Stroke(plan) if plan.reveal => input,
                Step::Stroke(_) => None,
                Step::Matte { .. } | Step::Nothing => input,
            };
            drawn.steps.push((step, input));
        }
        if !drawn.steps.is_empty() {
            drawn.extent = extent;
        }
    }

    fn placed(&self, matrix: &Mat4, draw: impl FnOnce()) {
        self.canvas.save();
        self.canvas.concat_44(&to_m44(matrix));
        draw();
        self.canvas.restore();
    }

    pub(super) fn comp(&self, comp: &Comp, time: f64, size: [f64; 2]) {
        if self.cx.has_failed() {
            return;
        }
        if self.depth.get() >= MAX_LAYER_DEPTH {
            self.cx.fail("Lottie: layers are nested too deeply, or their mattes form a loop".to_owned());
            return;
        }
        self.depth.set(self.depth.get() + 1);
        let stage = Stage { comp, time, view: self.view(comp, time, size), size };
        let shown: Vec<usize> = (0..comp.layers.len())
            .rev()
            .filter(|index| {
                let layer = &comp.layers[*index];
                !layer.hidden && !layer.is_matte_source && is_visible(layer, time)
            })
            .collect();
        let has_adjustment =
            shown.iter().any(|&index| matches!(comp.layers[index].content, Content::Adjustment { .. }));
        if has_adjustment {
            let info = self.canvas.image_info();
            let scratch = self
                .canvas
                .new_surface(&info, None)
                .or_else(|| surfaces::raster_n32_premul((info.width().max(1), info.height().max(1))));
            if let Some(mut scratch) = scratch {
                scratch.canvas().clear(Color::TRANSPARENT);
                scratch.canvas().set_matrix(&self.canvas.local_to_device());
                for run in shown.chunk_by(|a, b| comp.layers[*a].in_space && comp.layers[*b].in_space) {
                    let mut run = run.to_vec();
                    if let Some(view) = stage.view.filter(|_| run.len() > 1) {
                        let mut depths: Vec<(f64, usize)> =
                            run.iter().map(|index| (self.depth_of(&stage, &view, *index), *index)).collect();
                        depths.sort_by(|a, b| b.0.total_cmp(&a.0));
                        run = depths.into_iter().map(|(_, index)| index).collect();
                    }
                    for index in run {
                        if matches!(comp.layers[index].content, Content::Adjustment { .. }) {
                            let backdrop = scratch.image_snapshot();
                            let layer = &comp.layers[index];
                            let opacity = layer.transform.opacity(self.cx, time);
                            if opacity <= 0.0 {
                                continue;
                            }
                            let replaces = layer.masks.is_empty()
                                && opacity >= 1.0
                                && layer.blend == NORMAL
                                && layer.matte.is_none();
                            if replaces {
                                if let Content::Adjustment { size: Some(adj_size) } = layer.content {
                                    let world = self.world(stage.comp, index, time);
                                    let place = match stage.view.filter(|_| layer.in_space) {
                                        Some(view) => view.onto_screen(&world),
                                        None => flat(&on_plane(&world)),
                                    };
                                    if is_finite4(&place) {
                                        let mut clear = SkPaint::default();
                                        clear.set_blend_mode(BlendMode::Clear);
                                        let canvas = scratch.canvas();
                                        canvas.save();
                                        canvas.concat_44(&to_m44(&place));
                                        canvas.draw_rect(bounds_of(adj_size), &clear);
                                        canvas.restore();
                                    }
                                } else {
                                    scratch.canvas().clear(Color::TRANSPARENT);
                                }
                            }
                            let sub = Painter {
                                canvas: scratch.canvas(),
                                cx: self.cx,
                                fonts: self.fonts,
                                font_version: self.font_version,
                                fps: self.fps,
                                depth: Cell::new(self.depth.get()),
                            };
                            sub.adjustment_layer(&stage, index, backdrop);
                        } else {
                            let sub = Painter {
                                canvas: scratch.canvas(),
                                cx: self.cx,
                                fonts: self.fonts,
                                font_version: self.font_version,
                                fps: self.fps,
                                depth: Cell::new(self.depth.get()),
                            };
                            sub.layer(&stage, index);
                        }
                    }
                }
                let result = scratch.image_snapshot();
                self.canvas.save();
                self.canvas.reset_matrix();
                self.canvas.draw_image(&result, (0, 0), None);
                self.canvas.restore();
                self.depth.set(self.depth.get() - 1);
                return;
            }
        }
        for run in shown.chunk_by(|a, b| comp.layers[*a].in_space && comp.layers[*b].in_space) {
            let mut run = run.to_vec();
            if let Some(view) = stage.view.filter(|_| run.len() > 1) {
                let mut depths: Vec<(f64, usize)> =
                    run.iter().map(|index| (self.depth_of(&stage, &view, *index), *index)).collect();
                depths.sort_by(|a, b| b.0.total_cmp(&a.0));
                run = depths.into_iter().map(|(_, index)| index).collect();
            }
            for index in run {
                self.layer(&stage, index);
            }
        }
        self.depth.set(self.depth.get() - 1);
    }

    fn view(&self, comp: &Comp, time: f64, size: [f64; 2]) -> Option<View> {
        if !comp.layers.iter().any(|layer| layer.in_space) {
            return None;
        }
        for (index, layer) in comp.layers.iter().enumerate() {
            let Content::Camera { zoom } = &layer.content else {
                continue;
            };
            if layer.hidden || !is_visible(layer, time) {
                continue;
            }
            let own = layer.transform.camera(self.cx, time);
            let above = layer.parent.map(|parent| self.world(comp, parent, time));
            let camera = above.map_or(own, |above| mul4(&above, &own));
            let view = View::new(&camera, self.cx.num(zoom, time), size);
            if view.is_none() {
                self.cx.fail(format!("Lottie: camera {:?} has no zoom or no size", comp.layers[index].name));
            }
            return view;
        }
        View::without_camera(size)
    }

    fn depth_of(&self, stage: &Stage<'_>, view: &View, index: usize) -> f64 {
        let layer = &stage.comp.layers[index];
        let center = match layer.content.size() {
            Some([width, height]) => [width / 2.0, height / 2.0],
            None => layer.transform.anchor(self.cx, stage.time),
        };
        view.depth(&self.world(stage.comp, index, stage.time), center)
    }

    fn world(&self, comp: &Comp, index: usize, time: f64) -> Mat4 {
        let layer = &comp.layers[index];
        let own = layer.transform.at(self.cx, time, layer.in_space, layer.follows_path);
        match layer.parent {
            Some(parent) => mul4(&self.world(comp, parent, time), &own),
            None => own,
        }
    }

    fn adjustment_layer(&self, stage: &Stage<'_>, index: usize, backdrop: Image) {
        let (cx, time) = (self.cx, stage.time);
        if cx.has_failed() {
            return;
        }
        if let Err(error) = cx.count_layer() {
            return cx.fail(error);
        }
        let layer = &stage.comp.layers[index];
        let opacity = layer.transform.opacity(cx, time);
        if opacity <= 0.0 {
            return;
        }
        let world = self.world(stage.comp, index, time);
        let place = match stage.view.filter(|_| layer.in_space) {
            Some(view) => view.onto_screen(&world),
            None => flat(&on_plane(&world)),
        };
        if !is_finite4(&place) {
            return cx.fail(format!("Lottie: layer {:?} has a transform that is not finite", layer.name));
        }
        let mut combined = self.canvas.local_to_device();
        combined.pre_concat(&to_m44(&place));
        let Some(inv) = combined.invert() else {
            return;
        };
        let is_bare = layer.effects.is_empty() && layer.styles.is_empty() && layer.masks.is_empty();
        let mut alpha = opacity;
        let drawn_alpha = if is_bare { std::mem::replace(&mut alpha, 1.0) } else { 1.0 };
        let mut drawn = Drawn {
            stage: *stage,
            layer,
            place,
            picture: None,
            letters: Vec::new(),
            backdrop: Some((backdrop, inv)),
            alpha: drawn_alpha,
            extent: None,
            bounds: Rect::default(),
            steps: Vec::new(),
        };
        let mut paint = |matte: Option<(MatteKind, usize)>| {
            self.placed(&place, || self.styled(&mut drawn));
            if let Some((kind, source)) = matte {
                self.within(&matte_paint(kind.luma, kind.inverted), || self.source(stage, source));
            }
        };
        if alpha < 1.0 || layer.blend != NORMAL || layer.matte.is_some() {
            self.within(&layer_paint(alpha, layer.blend), || paint(layer.matte));
        } else {
            paint(None);
        }
    }

    fn layer(&self, stage: &Stage<'_>, index: usize) {
        let (cx, time) = (self.cx, stage.time);
        if cx.has_failed() {
            return;
        }
        if let Err(error) = cx.count_layer() {
            return cx.fail(error);
        }
        let layer = &stage.comp.layers[index];
        let opacity = layer.transform.opacity(cx, time);
        if opacity <= 0.0 {
            return;
        }
        let world = self.world(stage.comp, index, time);
        let place = match stage.view.filter(|_| layer.in_space) {
            Some(view) => view.onto_screen(&world),
            None => flat(&on_plane(&world)),
        };
        if !is_finite4(&place) {
            return cx.fail(format!("Lottie: layer {:?} has a transform that is not finite", layer.name));
        }
        let mut drawn = Drawn {
            stage: *stage,
            layer,
            place,
            picture: None,
            letters: Vec::new(),
            backdrop: None,
            alpha: 1.0,
            extent: None,
            bounds: Rect::default(),
            steps: Vec::new(),
        };
        match &layer.content {
            Content::Nothing | Content::Camera { .. } | Content::Adjustment { .. } => return,
            Content::Shapes(shapes) => match shapes.at(cx, time) {
                Ok(picture) => drawn.picture = Some(picture),
                Err(error) => return cx.fail(error),
            },
            Content::Text(text) => {
                let paths: Vec<_> = layer.masks.iter().map(|mask| &mask.path).collect();
                drawn.letters = text.at(cx, time, self.fonts, self.font_version, &paths);
            }
            _ => {}
        }
        let is_single = match &layer.content {
            Content::Solid { .. } | Content::Image { .. } => true,
            Content::Shapes(_) => drawn.picture.as_ref().is_some_and(|picture| {
                picture.nodes.iter().map(Node::count).sum::<usize>() <= 1 && !picture.nodes.iter().any(Node::blends)
            }),
            _ => false,
        };
        let is_bare = layer.effects.is_empty() && layer.styles.is_empty() && layer.masks.is_empty();
        let mut alpha = opacity;
        if is_single && is_bare {
            drawn.alpha = std::mem::replace(&mut alpha, 1.0);
        }
        let blends = drawn.picture.as_ref().is_some_and(|picture| picture.nodes.iter().any(Node::blends));
        let mut paint = |matte: Option<(MatteKind, usize)>| {
            self.placed(&place, || self.styled(&mut drawn));
            if let Some((kind, source)) = matte {
                self.within(&matte_paint(kind.luma, kind.inverted), || self.source(stage, source));
            }
        };
        if alpha < 1.0 || layer.blend != NORMAL || layer.matte.is_some() || blends {
            self.within(&layer_paint(alpha, layer.blend), || paint(layer.matte));
        } else {
            paint(None);
        }
    }

    fn source(&self, stage: &Stage<'_>, index: usize) {
        if self.depth.get() >= MAX_LAYER_DEPTH {
            let name = &stage.comp.layers[index].name;
            self.cx.fail(format!("Lottie: the mattes around layer {name:?} form a loop"));
            return;
        }
        if is_visible(&stage.comp.layers[index], stage.time) {
            self.depth.set(self.depth.get() + 1);
            self.layer(stage, index);
            self.depth.set(self.depth.get() - 1);
        }
    }

    fn styled(&self, drawn: &mut Drawn<'_>) {
        let layer = drawn.layer;
        if layer.effects.is_empty() && layer.styles.is_empty() && layer.masks.is_empty() {
            return self.content(drawn);
        }
        self.measure(drawn);
        let drawn = &*drawn;
        let pass = |below: bool| {
            for style in layer.styles.iter().filter(|style| style.is_below() == below) {
                if let Some(filter) = style.at(self.cx, drawn.stage.time, self.pixel(), drawn.bounds) {
                    let mut paint = layer_paint(1.0, style.blend());
                    paint.set_image_filter(filter);
                    self.within_extent(&paint, drawn.extent, || self.with_effects(drawn, drawn.steps.len()));
                }
            }
        };
        pass(true);
        self.with_effects(drawn, drawn.steps.len());
        pass(false);
    }

    fn with_effects(&self, drawn: &Drawn<'_>, count: usize) {
        let Some(last) = count.checked_sub(1) else {
            return self.masked(drawn);
        };
        let (step, extent) = &drawn.steps[last];
        match step {
            Step::Nothing => self.with_effects(drawn, last),
            Step::Filter(filter) => {
                let mut paint = SkPaint::default();
                paint.set_image_filter(filter.clone());
                self.within_extent(&paint, *extent, || self.with_effects(drawn, last));
            }
            Step::Place(matrix, alpha) => self.placed(&flat(matrix), || {
                self.within_extent(&layer_paint(*alpha, NORMAL), *extent, || self.with_effects(drawn, last));
            }),
            Step::Matte { layer, channel, invert } => {
                let name = &drawn.layer.name;
                let Some(source) = drawn.stage.comp.index_of(*layer) else {
                    return self.cx.fail(format!(
                        "Lottie: layer {name:?} has a Set Matte effect on layer {layer}, which does not exist"
                    ));
                };
                let Some(back) = inverse4(&drawn.place) else {
                    return;
                };
                self.within_extent(&SkPaint::default(), *extent, || {
                    self.with_effects(drawn, last);
                    self.within(&matte_paint(*channel == MatteChannel::Luma, *invert), || {
                        self.placed(&back, || self.source(&drawn.stage, source));
                    });
                });
            }
            Step::Stroke(plan) => self.stroked(drawn, last, plan),
        }
    }

    fn stroked(&self, drawn: &Drawn<'_>, count: usize, plan: &StrokePlan) {
        if plan.reveal {
            return self.within(&SkPaint::default(), || {
                self.with_effects(drawn, count);
                self.within(&blending(BlendMode::DstIn), || self.brush(drawn, plan));
            });
        }
        if plan.keep_original {
            self.with_effects(drawn, count);
        }
        self.brush(drawn, plan);
    }

    fn brush(&self, drawn: &Drawn<'_>, plan: &StrokePlan) {
        let masks = drawn.layer.masks.iter().enumerate();
        let picked = masks.filter(|(index, _)| plan.mask.is_none_or(|mask| mask == *index));
        let mut geoms: Vec<Geom> =
            picked.map(|(_, mask)| path_geom(&self.cx.path(&mask.path, drawn.stage.time), false)).collect();
        for geom in &mut geoms {
            trim_geoms(&mut [geom], plan.start * 100.0, plan.end * 100.0, 0.0, true);
        }
        let mut paint = smooth_paint();
        apply_style(&mut paint, &FillStyle::Solid(plan.color), plan.opacity);
        paint.set_style(PaintStyle::Stroke);
        paint.set_stroke_width(plan.width.max(0.0) as f32);
        paint.set_stroke_cap(PaintCap::Round);
        paint.set_stroke_join(PaintJoin::Round);
        paint.set_path_effect(dash_effect(&[1.0, plan.width * plan.spacing], 0.0));
        self.canvas.draw_path(&to_path(geoms.iter().flatten(), false), &paint);
    }

    fn masked(&self, drawn: &Drawn<'_>) {
        let masks: Vec<&MaskDef> = drawn.layer.masks.iter().filter(|mask| mask.mode != MaskMode::Off).collect();
        match masks.as_slice() {
            [] => self.content(drawn),
            [mask] if is_plain(mask) => {
                self.canvas.save();
                let op = if mask.inverted { ClipOp::Difference } else { ClipOp::Intersect };
                self.canvas.clip_path(&self.mask_path(mask, drawn.stage.time), op, true);
                self.content(drawn);
                self.canvas.restore();
            }
            masks => self.within(&SkPaint::default(), || {
                self.content(drawn);
                self.within(&blending(BlendMode::DstIn), || self.coverage(masks, drawn.stage.time));
            }),
        }
    }

    fn mask_path(&self, mask: &MaskDef, time: f64) -> Path {
        to_path(&path_geom(&self.cx.path(&mask.path, time), false), false)
    }

    fn coverage(&self, masks: &[&MaskDef], time: f64) {
        if matches!(masks[0].mode, MaskMode::Subtract | MaskMode::Intersect | MaskMode::Darken) {
            self.canvas.draw_paint(&SkPaint::default());
        }
        for mask in masks {
            let blend = match mask.mode {
                MaskMode::Off => continue,
                MaskMode::Add => NORMAL,
                MaskMode::Subtract => Blend::Mode(BlendMode::DstOut),
                MaskMode::Intersect => Blend::Mode(BlendMode::DstIn),
                MaskMode::Lighten => Blend::LargerCoverage,
                MaskMode::Darken => Blend::SmallerCoverage,
                MaskMode::Difference => Blend::CoverageDifference,
            };
            let paint = layer_paint(self.cx.ratio(&mask.opacity, time), blend);
            self.within(&paint, || self.mask(mask, time));
        }
    }

    fn mask(&self, mask: &MaskDef, time: f64) {
        if mask.inverted {
            self.canvas.draw_paint(&SkPaint::default());
        }
        let mut paint = blending(if mask.inverted { BlendMode::DstOut } else { BlendMode::SrcOver });
        let [x, y] = self.cx.pair(&mask.feather, time).map(|feather| (feather * FEATHER_SIGMA).max(0.0) as f32);
        if x > 0.0 || y > 0.0 {
            paint.set_image_filter(skia_safe::image_filters::blur((x, y), skia_safe::TileMode::Decal, None, None));
        }
        let path = self.mask_path(mask, time);
        let expansion = self.cx.num(&mask.expansion, time);
        self.within(&paint, || {
            self.canvas.draw_path(&path, &smooth_paint());
            if expansion != 0.0 {
                let mut edge = smooth_paint();
                edge.set_style(PaintStyle::Stroke);
                edge.set_stroke_width((expansion.abs() * 2.0) as f32);
                edge.set_stroke_join(PaintJoin::Miter);
                edge.set_blend_mode(if expansion > 0.0 { BlendMode::SrcOver } else { BlendMode::DstOut });
                self.canvas.draw_path(&path, &edge);
            }
        });
    }

    fn content(&self, drawn: &Drawn<'_>) {
        let layer = drawn.layer;
        match &layer.content {
            Content::Nothing | Content::Camera { .. } => {}
            Content::Adjustment { size } => {
                if let Some((backdrop, inv)) = &drawn.backdrop {
                    self.canvas.save();
                    if let Some(adj_size) = *size {
                        self.canvas.clip_rect(bounds_of(adj_size), None, true);
                    }
                    self.canvas.concat_44(inv);
                    let mut paint = smooth_paint();
                    paint.set_alpha_f(drawn.alpha as f32);
                    self.canvas.draw_image(backdrop, (0, 0), Some(&paint));
                    self.canvas.restore();
                }
            }
            Content::Shapes(_) => {
                if let Some(picture) = &drawn.picture {
                    self.nodes(picture, &picture.nodes, drawn.alpha);
                }
            }
            Content::Text(_) => drawn.letters.iter().for_each(|letter| self.letter(letter)),
            Content::Solid { rgb, size } => {
                let mut paint = smooth_paint();
                apply_style(&mut paint, &FillStyle::Solid(override_color(rgb, self.cx.colors)), drawn.alpha);
                self.canvas.draw_rect(bounds_of(*size), &paint);
            }
            Content::Image { image, size } => self.image(image, *size, drawn.alpha),
            Content::Precomp { comp, size } => {
                self.canvas.save();
                self.canvas.clip_rect(bounds_of(*size), ClipOp::Intersect, true);
                self.comp(comp, self.time_inside(layer, drawn.stage.time), *size);
                self.canvas.restore();
            }
        }
    }

    fn time_inside(&self, layer: &Layer, time: f64) -> f64 {
        let Some(remap) = &layer.time_remap else {
            return (time - layer.start) / layer.stretch;
        };
        let inside = self.cx.num(remap, time) * self.fps;
        if inside == layer.out_point { layer.out_point - 1.0 } else { inside }
    }

    fn image(&self, image: &LottieImage, [width, height]: [f64; 2], alpha: f64) {
        let Some(picture) = skia_image(image) else {
            return self.cx.fail("Lottie: an image cannot be read".to_owned());
        };
        let (own_width, own_height) = (f64::from(image.width), f64::from(image.height));
        let cover = (width / own_width).max(height / own_height);
        let (cut_width, cut_height) = (width / cover, height / cover);
        let cut = Rect::from_xywh(
            ((own_width - cut_width) / 2.0) as f32,
            ((own_height - cut_height) / 2.0) as f32,
            cut_width as f32,
            cut_height as f32,
        );
        let mut paint = smooth_paint();
        paint.set_alpha_f(alpha as f32);
        let sampling = SamplingOptions::new(FilterMode::Linear, MipmapMode::Linear);
        let source = Some((&cut, SrcRectConstraint::Strict));
        self.canvas.draw_image_rect_with_sampling_options(
            &picture,
            source,
            bounds_of([width, height]),
            sampling,
            &paint,
        );
    }

    fn letter(&self, letter: &LetterDraw) {
        if !is_finite4(&letter.matrix) {
            return self.cx.fail("Lottie: a letter has a transform that is not finite".to_owned());
        }
        if let Some(picture) = &letter.picture {
            self.placed(&letter.matrix, || {
                if letter.opacity < 1.0 {
                    let mut paint = smooth_paint();
                    paint.set_alpha_f(letter.opacity as f32);
                    self.canvas.draw_picture(picture, None, Some(&paint));
                } else {
                    self.canvas.draw_picture(picture, None, None);
                }
            });
            return;
        }
        let draw = |alpha: f64| {
            let fill = |color: [f32; 4]| {
                let mut paint = smooth_paint();
                apply_style(&mut paint, &FillStyle::Solid(color), alpha);
                self.canvas.draw_path(&letter.outline, &paint);
            };
            let stroke = |color: [f32; 4]| {
                let mut paint = smooth_paint();
                apply_style(&mut paint, &FillStyle::Solid(color), alpha);
                paint.set_style(PaintStyle::Stroke);
                paint.set_stroke_width(letter.stroke_width as f32);
                paint.set_stroke_join(PaintJoin::Round);
                self.canvas.draw_path(&letter.outline, &paint);
            };
            if letter.stroke_over_fill {
                letter.fill.map(fill);
                letter.stroke.map(stroke);
            } else {
                letter.stroke.map(stroke);
                letter.fill.map(fill);
            }
        };
        self.placed(&letter.matrix, || {
            if letter.opacity < 1.0 && letter.fill.is_some() && letter.stroke.is_some() {
                self.within(&layer_paint(letter.opacity, NORMAL), || draw(1.0));
            } else {
                draw(letter.opacity);
            }
        });
    }

    fn nodes(&self, picture: &Picture, nodes: &[Node], alpha: f64) {
        for node in nodes.iter().rev() {
            match node {
                Node::Paint(paint) => self.shape(picture, paint, alpha),
                Node::Group { matrix, alpha: own, blend, nodes } => {
                    let faded = alpha * own;
                    let is_single =
                        nodes.iter().map(Node::count).sum::<usize>() <= 1 && !nodes.iter().any(Node::blends);
                    self.placed(&flat(matrix), || {
                        if *blend != NORMAL || (faded < 1.0 && !is_single) {
                            self.within(&layer_paint(faded, *blend), || self.nodes(picture, nodes, 1.0));
                        } else {
                            self.nodes(picture, nodes, faded);
                        }
                    });
                }
            }
        }
    }

    fn shape(&self, picture: &Picture, node: &PaintNode, alpha: f64) {
        let contours: Vec<Contour> =
            node.leaves.iter().flat_map(|(leaf, matrix)| transform_geom(&picture.leaves[*leaf], matrix)).collect();
        let path = to_path(&contours, node.even_odd && node.stroke.is_none());
        let mut paint = smooth_paint();
        apply_style(&mut paint, &node.style, node.alpha * alpha);
        node.blend.apply(&mut paint);
        if let Some(stroke) = &node.stroke {
            if stroke.width <= 0.0 {
                return;
            }
            paint.set_style(PaintStyle::Stroke);
            paint.set_stroke_width(stroke.width as f32);
            paint.set_stroke_cap(stroke.cap);
            paint.set_stroke_join(stroke.join);
            paint.set_stroke_miter(stroke.miter as f32);
            paint.set_path_effect(dash_effect(&stroke.dash, stroke.dash_offset));
        }
        self.canvas.draw_path(&path, &paint);
    }

    pub(super) fn fit(&self, matrix: &super::geometry::Mat) {
        self.canvas.concat(&to_skia_matrix(matrix));
    }
}

fn join(mut a: Rect, b: Rect) -> Rect {
    a.join(b);
    a
}

fn extent_of_nodes(picture: &Picture, nodes: &[Node]) -> Option<Rect> {
    let extents = nodes.iter().filter_map(|node| match node {
        Node::Group { matrix, nodes, .. } => {
            extent_of_nodes(picture, nodes).map(|extent| to_skia_matrix(matrix).map_rect(extent).0)
        }
        Node::Paint(paint) => {
            let contours: Vec<Contour> =
                paint.leaves.iter().flat_map(|(leaf, matrix)| transform_geom(&picture.leaves[*leaf], matrix)).collect();
            let reach = paint.stroke.as_ref().map_or(0.0, |stroke| stroke.width / 2.0 * stroke.miter.max(MIN_REACH));
            let path = to_path(&contours, false);
            (!path.is_empty()).then(|| path.bounds().with_outset((reach as f32, reach as f32)))
        }
    });
    extents.reduce(join)
}

fn extent_of_letter(letter: &LetterDraw) -> Rect {
    let bounds = match &letter.picture {
        Some(picture) => picture.cull_rect(),
        None => {
            let reach = (letter.stroke_width / 2.0 * MIN_REACH) as f32;
            letter.outline.bounds().with_outset((reach, reach))
        }
    };
    let corners = bounds.to_quad(None).map(|corner| {
        let [x, y, _] = place(&letter.matrix, [f64::from(corner.x), f64::from(corner.y), 0.0]);
        skia_safe::Point::new(x as f32, y as f32)
    });
    Rect::from_bounds(&corners).unwrap_or_default()
}

fn is_visible(layer: &Layer, time: f64) -> bool {
    time >= layer.in_point && time < layer.out_point
}
