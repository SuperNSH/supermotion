use std::{
    borrow::Cow,
    f32::consts::{FRAC_PI_2, PI, TAU},
    io::Read,
    sync::Arc,
};

use nsh_core::{
    Color, EllipsizeMode, FontVariant, PaintStyle, TextAlign,
    canvas::{
        CanvasFont, CanvasGradient, CanvasImage, CanvasOp, CanvasTextAlign, CanvasTextBaseline, Composite, Drawing,
        FillRule, GradientShape, LineCap, LineJoin, Num, Paint as CanvasPaint, PathOp, arc_sweep, fit_radii,
    },
    geometry::{Bounds, Corners, Points, Radians, ScaledPixels, Size},
};
use nsh_scene::display::{CanvasItem, CanvasValue, GradientStop, Rgba};
use skia_safe::{
    BlendMode, BlurStyle, Canvas, ClipOp, Color as SkColor, Color4f, FilterMode, FontMgr, ImageFilter, MaskFilter,
    Matrix, MipmapMode, Paint, PaintCap, PaintJoin, PaintStyle as SkPaintStyle, Path, PathBuilder, PathEffect,
    PathFillType, Point as SkPoint, Rect as SkRect, SamplingOptions, TileMode,
    canvas::{SaveLayerRec, SrcRectConstraint},
    color_filters,
    gradient::{Colors as GradientColors, Gradient, Interpolation, shaders},
    image_filters, svg,
};

use crate::{
    emoji::name_font_in_svg,
    gpu_context::paint_text,
    images::Asset,
    painter::{Painter, conic_rotation, gradient_colors},
    svg_motion::is_animated,
    text::{ParagraphSpec, RunStyle, ShadowSpec, TextRun, TextStroke, utf16_len},
};

const NO_WRAP: f32 = 1.0e7;

const BLACK: u32 = 0x0000_00ff;

pub(crate) enum SvgContent {
    Drawing(Drawing),
    SkiaDom(Arc<[u8]>),
}

pub(crate) struct SvgImage {
    pub(crate) content: SvgContent,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) encoded: usize,
    pub(crate) animated: bool,
}

const MAX_SVGZ_BYTES: usize = 32 << 20;

pub(crate) fn decompress_svgz(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut decoder = flate2::read::GzDecoder::new(bytes).take(MAX_SVGZ_BYTES as u64 + 1);
    let mut out = Vec::new();
    decoder.read_to_end(&mut out).map_err(|error| format!("invalid gzip-compressed SVG (.svgz): {error}"))?;
    if out.len() > MAX_SVGZ_BYTES {
        return Err(format!("gzip-compressed SVG (.svgz) exceeds the {MAX_SVGZ_BYTES} byte limit"));
    }
    Ok(out)
}

pub(crate) fn svg_image(bytes: &[u8]) -> Result<SvgImage, String> {
    let bytes: Cow<'_, [u8]> =
        if bytes.starts_with(&[0x1f, 0x8b]) { Cow::Owned(decompress_svgz(bytes)?) } else { Cow::Borrowed(bytes) };
    let text = std::str::from_utf8(&bytes).map_err(|_| "an SVG is not UTF-8 text".to_string())?;
    crate::svg_cost::check(&bytes)?;
    let animated = is_animated(text);
    if !needs_skia_svg(text)
        && let Ok(drawing) = nsh_core::svg::drawing(text)
        && let Some(fit) = drawing.fit()
    {
        let natural = fit.size;
        let drawing = drawing.painted(&PaintStyle::default(), Color::BLACK, Color::TRANSPARENT, &[], natural);
        return Ok(SvgImage {
            content: SvgContent::Drawing(drawing),
            width: natural.width.0,
            height: natural.height.0,
            encoded: bytes.len(),
            animated,
        });
    }
    skia_svg_image(&bytes, animated)
}

fn needs_skia_svg(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if bytes.get(i..i + 4) == Some(b"<!--") {
                i += 4;
                while i + 2 < bytes.len() && &bytes[i..i + 3] != b"-->" {
                    i += 1;
                }
                i += 3;
                continue;
            }
            i += 1;
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-' || bytes[i] == b':' || bytes[i] == b'_')
            {
                i += 1;
            }
            let tag = &text[start..i];
            let local = tag.rsplit_once(':').map_or(tag, |(_, name)| name);
            if matches!(bytes.get(i), Some(b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/'))
                && (local.eq_ignore_ascii_case("filter")
                    || local.eq_ignore_ascii_case("mask")
                    || local.eq_ignore_ascii_case("pattern")
                    || local.eq_ignore_ascii_case("text")
                    || local.eq_ignore_ascii_case("image"))
            {
                return true;
            }
        } else {
            i += 1;
        }
    }
    false
}

fn skia_svg_image(bytes: &[u8], animated: bool) -> Result<SvgImage, String> {
    let dom = load_svg(bytes, FontMgr::empty()).ok_or("invalid SVG document")?;
    let root = dom.root();
    let intrinsic = root.intrinsic_size();
    let (width, height) = if intrinsic.width.is_finite()
        && intrinsic.height.is_finite()
        && intrinsic.width > 0.0
        && intrinsic.height > 0.0
    {
        (intrinsic.width, intrinsic.height)
    } else if let Some(vb) = root.view_box()
        && vb.width().is_finite()
        && vb.height().is_finite()
        && vb.width() > 0.0
        && vb.height() > 0.0
    {
        (vb.width(), vb.height())
    } else {
        return Err("an SVG without a size".to_string());
    };
    Ok(SvgImage { content: SvgContent::SkiaDom(Arc::from(bytes)), width, height, encoded: bytes.len(), animated })
}

pub(crate) fn draw_svg_content(
    painter: &mut Painter,
    canvas: &Canvas,
    svg: &SvgImage,
    root: Matrix,
    base: Matrix,
    pixel_ratio: f32,
) {
    match &svg.content {
        SvgContent::Drawing(drawing) => replay(painter, canvas, drawing, &[], root, base, pixel_ratio, false),
        SvgContent::SkiaDom(bytes) => {
            if let Some(dom) = painter.svg_dom(bytes, svg.width, svg.height) {
                canvas.save();
                canvas.reset_matrix();
                canvas.concat(&Matrix::concat(&root, &base));
                paint_text(canvas, SkRect::from_wh(svg.width, svg.height), |canvas| dom.render(canvas));
                canvas.restore();
            }
        }
    }
}

#[derive(Clone)]
pub struct SvgImageData(skia_safe::Data);

impl SvgImageData {
    pub fn from_vec(bytes: Vec<u8>) -> Self {
        Self(skia_safe::Data::new_with_owner(bytes))
    }
}

type SvgImageResolver = Box<dyn Fn(&str) -> Option<skia_safe::Data>>;

struct SvgResourceProvider {
    font_mgr: FontMgr,
    resolve_image: SvgImageResolver,
}

pub(crate) fn load_svg(bytes: &[u8], font_mgr: FontMgr) -> Option<svg::Dom> {
    svg::Dom::from_bytes(bytes, SvgResourceProvider { font_mgr, resolve_image: Box::new(|_| None) }).ok()
}

impl skia_safe::resources::ResourceProvider for SvgResourceProvider {
    fn load(&self, resource_path: &str, resource_name: &str) -> Option<skia_safe::Data> {
        let href = if resource_path.is_empty() {
            resource_name.to_owned()
        } else if resource_path.ends_with('/') {
            format!("{resource_path}{resource_name}")
        } else {
            format!("{resource_path}/{resource_name}")
        };
        if let Some(data) = (self.resolve_image)(&href) {
            return Some(data);
        }
        // why: skia-safe's data URI reader indexes past the end when there is no comma, and a panic cannot cross Skia.
        if !resource_name.contains(',') {
            return None;
        }
        match skia_safe::resources::helpers::identify_resource_kind(resource_path, resource_name) {
            skia_safe::resources::helpers::ResourceKind::Base64(data) if !data.is_empty() => Some(data),
            _ => None,
        }
    }

    fn load_typeface(&self, name: &str, url: &str) -> Option<skia_safe::Typeface> {
        skia_safe::resources::helpers::load_typeface(self, &self.font_mgr, name, url)
    }

    fn font_mgr(&self) -> FontMgr {
        self.font_mgr.clone()
    }
}

const MAX_SVG_RASTER_SIDE: u32 = 8192;

fn normalize_svg_image_hrefs(svg: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    let Ok(text) = std::str::from_utf8(svg) else {
        return std::borrow::Cow::Borrowed(svg);
    };
    if !text.contains("<image") && !text.contains("<IMAGE") {
        return std::borrow::Cow::Borrowed(svg);
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len() + 64);
    let mut i = 0;
    let mut changed = false;
    let mut root_svg_insert: Option<usize> = None;
    let mut root_has_xmlns_xlink = false;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"<!--") {
            let end = text[i + 4..].find("-->").map_or(bytes.len(), |pos| i + 4 + pos + 3);
            out.push_str(&text[i..end]);
            i = end;
            continue;
        }
        if bytes[i..].starts_with(b"<![CDATA[") {
            let end = text[i + 9..].find("]]>").map_or(bytes.len(), |pos| i + 9 + pos + 3);
            out.push_str(&text[i..end]);
            i = end;
            continue;
        }
        if bytes[i..].starts_with(b"<?") {
            let end = text[i + 2..].find("?>").map_or(bytes.len(), |pos| i + 2 + pos + 2);
            out.push_str(&text[i..end]);
            i = end;
            continue;
        }
        if bytes[i] == b'<'
            && root_svg_insert.is_none()
            && i + 4 < bytes.len()
            && bytes[i + 1..i + 4].eq_ignore_ascii_case(b"svg")
            && matches!(bytes[i + 4], b' ' | b'\t' | b'\n' | b'\r' | b'>')
        {
            let tag_end = find_tag_end(bytes, i + 4);
            let tag = &text[i..tag_end];
            root_svg_insert = Some(out.len() + 4);
            root_has_xmlns_xlink = tag_has_attr(tag, b"xmlns:xlink");
            out.push_str(tag);
            i = tag_end;
            continue;
        }
        if bytes[i] == b'<'
            && i + 6 < bytes.len()
            && bytes[i + 1..i + 6].eq_ignore_ascii_case(b"image")
            && matches!(bytes[i + 6], b' ' | b'\t' | b'\n' | b'\r' | b'/')
        {
            let tag_end = find_tag_end(bytes, i + 6);
            let tag = &text[i..tag_end];
            if tag_has_attr(tag, b"xlink:href") {
                out.push_str(tag);
            } else {
                let rewritten = rewrite_image_tag_href(tag);
                if rewritten != tag {
                    changed = true;
                }
                out.push_str(&rewritten);
            }
            i = tag_end;
            continue;
        }
        let next = bytes[i + 1..].iter().position(|&b| b == b'<').map_or(bytes.len(), |pos| i + 1 + pos);
        out.push_str(&text[i..next]);
        i = next;
    }
    if !changed {
        return std::borrow::Cow::Borrowed(svg);
    }
    if !root_has_xmlns_xlink && let Some(pos) = root_svg_insert {
        out.insert_str(pos, r#" xmlns:xlink="http://www.w3.org/1999/xlink""#);
    }
    std::borrow::Cow::Owned(out.into_bytes())
}

fn find_tag_end(bytes: &[u8], start: usize) -> usize {
    let mut j = start;
    let mut quote: Option<u8> = None;
    while j < bytes.len() {
        let b = bytes[j];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return j + 1;
        }
        j += 1;
    }
    bytes.len()
}

fn tag_has_attr(tag: &str, name: &[u8]) -> bool {
    let bytes = tag.as_bytes();
    let mut i = 0;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = Some(b);
            i += 1;
            continue;
        }
        if i > 0 && matches!(bytes[i - 1], b' ' | b'\t' | b'\n' | b'\r') && bytes[i..].starts_with(name) {
            let mut k = i + name.len();
            while k < bytes.len() && matches!(bytes[k], b' ' | b'\t' | b'\n' | b'\r') {
                k += 1;
            }
            if k < bytes.len() && bytes[k] == b'=' {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn rewrite_image_tag_href(tag: &str) -> String {
    let bytes = tag.as_bytes();
    let mut out = String::with_capacity(tag.len() + 6);
    let mut i = 0;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            let ch = tag[i..].chars().next().unwrap();
            out.push(ch);
            if b == q {
                quote = None;
            }
            i += ch.len_utf8();
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = Some(b);
            out.push(b as char);
            i += 1;
            continue;
        }
        if i > 0 && matches!(bytes[i - 1], b' ' | b'\t' | b'\n' | b'\r') && bytes[i..].starts_with(b"href") {
            let mut k = i + 4;
            while k < bytes.len() && matches!(bytes[k], b' ' | b'\t' | b'\n' | b'\r') {
                k += 1;
            }
            if k < bytes.len() && bytes[k] == b'=' {
                out.push_str("xlink:href");
                i += 4;
                continue;
            }
        }
        let ch = tag[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn row_needs_unpremul(row: &[u8]) -> bool {
    let (chunks, rest) = row.as_chunks::<16>();
    let mut all_opaque = 0xFFu8;
    for chunk in chunks {
        all_opaque &= chunk[3] & chunk[7] & chunk[11] & chunk[15];
    }
    for pixel in rest.as_chunks::<4>().0 {
        all_opaque &= pixel[3];
    }
    if all_opaque == 0xFF {
        return false;
    }
    row.as_chunks::<4>().0.iter().any(|&[r, g, b, a]| a != 255 && !(a == 0 && (r | g | b) == 0))
}

fn unpremul_rgba8_in_place(pixels: &mut [u8], width: u32) {
    let row_bytes = width as usize * 4;
    let premul_row = skia_safe::ImageInfo::new(
        (width as i32, 1),
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Premul,
        None,
    );
    let unpremul_row = skia_safe::ImageInfo::new(
        (width as i32, 1),
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Unpremul,
        None,
    );
    let mut scratch = Vec::new();
    for row in pixels.chunks_exact_mut(row_bytes) {
        if !row_needs_unpremul(row) {
            continue;
        }
        if scratch.is_empty() {
            scratch.resize(row_bytes, 0);
        }
        let pixmap = skia_safe::Pixmap::new(&premul_row, row, row_bytes).expect("valid premultiplied RGBA8888 row");
        let ok = pixmap.read_pixels(&unpremul_row, &mut scratch, row_bytes, (0, 0));
        debug_assert!(ok);
        drop(pixmap);
        row.copy_from_slice(&scratch);
    }
}

pub fn rasterize_svg_rgba8(
    svg: &[u8],
    width: u32,
    height: u32,
    fonts: &crate::fonts::FontRegistry,
    resolve_image: impl Fn(&str) -> Option<SvgImageData> + 'static,
) -> Result<Arc<[u8]>, String> {
    if width == 0 || height == 0 || width > MAX_SVG_RASTER_SIDE || height > MAX_SVG_RASTER_SIDE {
        return Err(format!("SVG texture dimensions must be from 1 to {MAX_SVG_RASTER_SIDE}, not {width}x{height}"));
    }
    crate::svg_cost::check(svg)?;
    // why: Skia's SkSVGDOM parses xlink:href on <image> and ignores SVG 2 bare href.
    let normalized = normalize_svg_image_hrefs(svg);
    let normalized = name_font_in_svg(&normalized, fonts.emoji_family().as_deref());
    let provider = SvgResourceProvider {
        font_mgr: fonts.svg_font_mgr_for(normalized.as_ref()),
        resolve_image: Box::new(move |href| resolve_image(href).map(|data| data.0)),
    };
    let mut dom = svg::Dom::from_bytes(normalized.as_ref(), provider)
        .map_err(|_| "SVG texture is not a valid SVG document".to_owned())?;
    let intrinsic = dom.root().intrinsic_size();
    let info = skia_safe::ImageInfo::new(
        (width as i32, height as i32),
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Premul,
        None,
    );
    let row_bytes = width as usize * 4;
    let byte_len = row_bytes * height as usize;
    // SAFETY: new_zeroed_slice initializes every byte to 0, which is valid u8 and transparent Premul RGBA8888.
    let mut rgba = unsafe { Arc::<[u8]>::new_zeroed_slice(byte_len).assume_init() };
    {
        let pixels = Arc::get_mut(&mut rgba).expect("fresh Arc is unique");
        let mut surface = skia_safe::surfaces::wrap_pixels(&info, pixels, Some(row_bytes), None)
            .ok_or_else(|| "could not allocate surface for SVG texture".to_owned())?;
        let canvas = surface.canvas();
        if intrinsic.width.is_finite()
            && intrinsic.height.is_finite()
            && intrinsic.width > 0.0
            && intrinsic.height > 0.0
        {
            canvas.scale((width as f32 / intrinsic.width, height as f32 / intrinsic.height));
        } else {
            dom.set_container_size((width as f32, height as f32));
        }
        dom.render(canvas);
    }
    let pixels = Arc::get_mut(&mut rgba).expect("fresh Arc is unique");
    unpremul_rgba8_in_place(pixels, width);
    Ok(rgba)
}

pub fn rasterize_svg(
    svg: &[u8],
    width: u32,
    height: u32,
    fonts: &crate::fonts::FontRegistry,
    resolve_image: impl Fn(&str) -> Option<Vec<u8>> + 'static,
) -> Result<Vec<u8>, String> {
    rasterize_svg_rgba8(svg, width, height, fonts, move |href| resolve_image(href).map(SvgImageData::from_vec))
        .map(|rgba| rgba.to_vec())
}

pub(crate) fn draw_canvas(painter: &mut Painter, canvas: &Canvas, item: &CanvasItem) {
    let root = canvas.local_to_device_as_3x3();
    let pixel_ratio = if item.pixel_ratio.is_finite() && item.pixel_ratio > 0.0 { item.pixel_ratio } else { 1.0 };
    canvas.save();
    canvas.clip_rect(SkRect::new(0.0, 0.0, item.size.width, item.size.height), ClipOp::Intersect, true);
    let base = affine(pixel_ratio, 0.0, 0.0, pixel_ratio, 0.0, 0.0);
    replay(painter, canvas, &item.drawing, &item.slots, root, base, pixel_ratio, item.rtl);
    canvas.restore();
}

const MAX_CANVAS_RENDER_SIDE: u32 = 16_384;

pub fn render_canvas_rgba(
    drawing: &Drawing,
    slots: &[CanvasValue],
    width: u32,
    height: u32,
    pixel_ratio: f32,
    rtl: bool,
    fonts: Arc<crate::fonts::FontRegistry>,
    resolve_image: impl FnMut(&str) -> Option<Vec<u8>>,
) -> Result<Vec<u8>, String> {
    let mut surface = render_canvas_surface(drawing, slots, width, height, pixel_ratio, rtl, fonts, resolve_image)?;
    let unpremul = skia_safe::ImageInfo::new(
        (width as i32, height as i32),
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Unpremul,
        None,
    );
    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    surface.read_pixels(&unpremul, &mut rgba, width as usize * 4, (0, 0));
    Ok(rgba)
}

pub fn render_canvas_png(
    drawing: &Drawing,
    slots: &[CanvasValue],
    width: u32,
    height: u32,
    pixel_ratio: f32,
    rtl: bool,
    fonts: Arc<crate::fonts::FontRegistry>,
    resolve_image: impl FnMut(&str) -> Option<Vec<u8>>,
) -> Result<Vec<u8>, String> {
    let mut surface = render_canvas_surface(drawing, slots, width, height, pixel_ratio, rtl, fonts, resolve_image)?;
    let image = surface.image_snapshot();
    skia_safe::png_encoder::encode_image(None, &image, &Default::default())
        .map(|data| data.as_bytes().to_vec())
        .ok_or_else(|| "could not encode canvas as PNG".to_owned())
}

fn render_canvas_surface(
    drawing: &Drawing,
    slots: &[CanvasValue],
    width: u32,
    height: u32,
    pixel_ratio: f32,
    rtl: bool,
    fonts: Arc<crate::fonts::FontRegistry>,
    mut resolve_image: impl FnMut(&str) -> Option<Vec<u8>>,
) -> Result<skia_safe::Surface, String> {
    if width == 0 || height == 0 || width > MAX_CANVAS_RENDER_SIDE || height > MAX_CANVAS_RENDER_SIDE {
        return Err(format!("canvas dimensions must be from 1 to {MAX_CANVAS_RENDER_SIDE}, not {width}x{height}"));
    }
    let scale = if pixel_ratio.is_finite() && pixel_ratio > 0.0 { pixel_ratio } else { 1.0 };
    let store = crate::images::ImageStore::new(512 << 20);
    for image in drawing.images() {
        let Some(bytes) = resolve_image(&image.uri) else {
            continue;
        };
        let uri: Arc<str> = image.uri.clone();
        let _ = store.get_or_make(crate::images::Key::Image(uri), || decode_canvas_image(&bytes));
    }
    let mut painter = Painter::new();
    painter.set_font_registry(fonts);
    painter.set_image_store(store);
    let info = skia_safe::ImageInfo::new(
        (width as i32, height as i32),
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Premul,
        None,
    );
    let mut surface = skia_safe::surfaces::raster(&info, None, None)
        .ok_or_else(|| "could not allocate surface for canvas render".to_owned())?;
    let canvas = surface.canvas();
    canvas.clear(Color4f::new(0.0, 0.0, 0.0, 0.0));
    let base = affine(scale, 0.0, 0.0, scale, 0.0, 0.0);
    replay(&mut painter, canvas, drawing, slots, Matrix::new_identity(), base, scale, rtl);
    Ok(surface)
}

fn decode_canvas_image(bytes: &[u8]) -> Result<Asset, String> {
    if bytes.starts_with(&[0x1f, 0x8b]) || nsh_core::svg::sniff(bytes) {
        return svg_image(bytes).map(|svg| Asset::Svg(Arc::new(svg)));
    }
    crate::decode::decode_srgb(bytes)?
        .make_raster_image(None::<&mut skia_safe::gpu::DirectContext>, skia_safe::image::CachingHint::Disallow)
        .map(Asset::Raster)
        .ok_or_else(|| format!("{} bytes are not a decodable image", bytes.len()))
}

pub(crate) fn replay(
    painter: &mut Painter,
    canvas: &Canvas,
    drawing: &Drawing,
    slots: &[CanvasValue],
    root: Matrix,
    base: Matrix,
    pixel_ratio: f32,
    rtl: bool,
) {
    // why: canvas composites such as source-in, and clearRect, act on the whole canvas and not only on the drawn pixels.
    let layer = drawing.ops.iter().any(|op| match op {
        CanvasOp::ClearRect(_) => true,
        CanvasOp::Composite(composite) => *composite != Composite::SourceOver,
        _ => false,
    });
    if layer {
        canvas.save_layer(&SaveLayerRec::default());
    }
    let mut replay = Replay::new(painter, canvas, root, base, pixel_ratio, rtl, slots);
    for op in &drawing.ops {
        replay.op(op);
    }
    replay.finish();
    if layer {
        canvas.restore();
    }
}

#[derive(Clone)]
enum Ink {
    Color(Color),
    Gradient(Arc<CanvasGradient>),
}

#[derive(Clone)]
struct State {
    fill: Ink,
    stroke: Ink,
    line_width: f32,
    cap: LineCap,
    join: LineJoin,
    miter_limit: f32,
    dash: Vec<f32>,
    dash_offset: f32,
    alpha: f32,
    composite: Composite,
    shadow_color: Color,
    shadow_blur: f32,
    shadow_offset: (f32, f32),
    font: CanvasFont,
    numeric: FontVariant,
    align: CanvasTextAlign,
    baseline: CanvasTextBaseline,
    transform: Matrix,
}

impl State {
    fn new(transform: Matrix) -> Self {
        Self {
            fill: Ink::Color(Color(BLACK)),
            stroke: Ink::Color(Color(BLACK)),
            line_width: 1.0,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter_limit: 10.0,
            dash: Vec::new(),
            dash_offset: 0.0,
            alpha: 1.0,
            composite: Composite::SourceOver,
            shadow_color: Color::TRANSPARENT,
            shadow_blur: 0.0,
            shadow_offset: (0.0, 0.0),
            font: CanvasFont::default(),
            numeric: FontVariant::default(),
            align: CanvasTextAlign::Start,
            baseline: CanvasTextBaseline::Alphabetic,
            transform,
        }
    }
}

enum Shape {
    Path(Path),
    WorldPath(Path),
    Rect(SkRect),
}

struct ShadowPlan {
    color: Color,
    offset: (f32, f32),
    sigma: f32,
}

struct Sub {
    builder: PathBuilder,
    last: Option<SkPoint>,
    start: SkPoint,
}

impl Sub {
    fn new() -> Self {
        Self { builder: PathBuilder::new(), last: None, start: SkPoint::new(0.0, 0.0) }
    }
}

struct Replay<'a> {
    painter: &'a mut Painter,
    canvas: &'a Canvas,
    root: Matrix,
    base: Matrix,
    pixel_ratio: f32,
    rtl: bool,
    slots: &'a [CanvasValue],
    state: State,
    saved: Vec<State>,
    path: Sub,
}

impl<'a> Replay<'a> {
    fn new(
        painter: &'a mut Painter,
        canvas: &'a Canvas,
        root: Matrix,
        base: Matrix,
        pixel_ratio: f32,
        rtl: bool,
        slots: &'a [CanvasValue],
    ) -> Self {
        Self {
            painter,
            canvas,
            root,
            base,
            pixel_ratio,
            rtl,
            slots,
            state: State::new(base),
            saved: Vec::new(),
            path: Sub::new(),
        }
    }

    fn finish(&mut self) {
        while self.saved.pop().is_some() {
            self.canvas.restore();
        }
    }

    fn device(&self) -> Matrix {
        Matrix::concat(&self.root, &self.state.transform)
    }

    fn enter(&self) {
        self.canvas.reset_matrix();
        self.canvas.concat(&self.device());
    }

    fn enter_root(&self) {
        self.canvas.reset_matrix();
        self.canvas.concat(&self.root);
    }

    fn enter_shape(&self, shape: &Shape) {
        match shape {
            Shape::WorldPath(_) => self.enter_root(),
            Shape::Path(_) | Shape::Rect(_) => self.enter(),
        }
    }

    fn n(&self, value: Num) -> f32 {
        number(self.slots, value)
    }

    fn op(&mut self, op: &CanvasOp) {
        match op {
            CanvasOp::Save => {
                self.saved.push(self.state.clone());
                self.canvas.save();
            }
            CanvasOp::Restore => {
                if let Some(state) = self.saved.pop() {
                    self.state = state;
                    self.canvas.restore();
                }
            }
            CanvasOp::Translate(x, y) => {
                let v = [self.n(*x), self.n(*y)];
                if all_finite(&v) {
                    self.transform_by(affine(1.0, 0.0, 0.0, 1.0, v[0], v[1]));
                }
            }
            CanvasOp::Scale(x, y) => {
                let v = [self.n(*x), self.n(*y)];
                if all_finite(&v) {
                    self.transform_by(affine(v[0], 0.0, 0.0, v[1], 0.0, 0.0));
                }
            }
            CanvasOp::Rotate(angle) => {
                let a = self.n(*angle);
                if a.is_finite() {
                    let (sin, cos) = a.sin_cos();
                    self.transform_by(affine(cos, sin, -sin, cos, 0.0, 0.0));
                }
            }
            CanvasOp::Transform(values) => {
                let v = self.nums(values);
                if all_finite(&v) {
                    self.transform_by(affine(v[0], v[1], v[2], v[3], v[4], v[5]));
                }
            }
            CanvasOp::SetTransform(values) => {
                let v = self.nums(values);
                if all_finite(&v) {
                    self.state.transform = Matrix::concat(&self.base, &affine(v[0], v[1], v[2], v[3], v[4], v[5]));
                }
            }
            CanvasOp::BeginPath => self.path = Sub::new(),
            CanvasOp::Path(op) => {
                let transform = self.state.transform;
                let slots = self.slots;
                path_op(&mut self.path, &transform, op, |v| number(slots, v));
            }
            CanvasOp::Fill(path, rule) => {
                let allow_world = matches!(self.state.fill, Ink::Color(_)) && self.shadow().is_none();
                let shape = self.shape(path.as_ref(), *rule, allow_world);
                self.draw(shape, false);
            }
            CanvasOp::Stroke(path) => {
                let shape = self.shape(path.as_ref(), FillRule::NonZero, false);
                self.draw(shape, true);
            }
            CanvasOp::Clip(path, rule) => match self.shape(path.as_ref(), *rule, true) {
                Shape::Path(path) => {
                    self.enter();
                    self.canvas.clip_path(&path, ClipOp::Intersect, true);
                }
                Shape::WorldPath(path) => {
                    self.enter_root();
                    self.canvas.clip_path(&path, ClipOp::Intersect, true);
                }
                Shape::Rect(rect) => {
                    self.enter();
                    self.canvas.clip_rect(rect, ClipOp::Intersect, true);
                }
            },
            CanvasOp::FillRect(rect) => {
                if let Some(rect) = self.rect(rect) {
                    self.draw(Shape::Rect(rect), false);
                }
            }
            CanvasOp::StrokeRect(rect) => {
                if let Some(rect) = self.rect(rect) {
                    self.draw(Shape::Rect(rect), true);
                }
            }
            CanvasOp::ClearRect(rect) => {
                if let Some(rect) = self.rect(rect) {
                    let mut paint = Paint::default();
                    paint.set_blend_mode(BlendMode::Clear);
                    self.enter();
                    self.canvas.draw_rect(rect, &paint);
                }
            }
            CanvasOp::FillStyle(paint) => self.state.fill = self.ink(paint),
            CanvasOp::StrokeStyle(paint) => self.state.stroke = self.ink(paint),
            CanvasOp::LineWidth(width) => {
                let width = self.n(*width);
                if width.is_finite() && width > 0.0 {
                    self.state.line_width = width;
                }
            }
            CanvasOp::LineCap(cap) => self.state.cap = *cap,
            CanvasOp::LineJoin(join) => self.state.join = *join,
            CanvasOp::MiterLimit(limit) => {
                if limit.is_finite() && *limit > 0.0 {
                    self.state.miter_limit = *limit;
                }
            }
            CanvasOp::LineDash(segments) => self.state.dash = segments.iter().map(|s| s.0).collect(),
            CanvasOp::LineDashOffset(offset) => {
                let offset = self.n(*offset);
                if offset.is_finite() {
                    self.state.dash_offset = offset;
                }
            }
            CanvasOp::GlobalAlpha(alpha) => {
                let alpha = self.n(*alpha);
                if alpha.is_finite() && (0.0..=1.0).contains(&alpha) {
                    self.state.alpha = alpha;
                }
            }
            CanvasOp::Composite(composite) => self.state.composite = *composite,
            CanvasOp::ShadowColor(color) => self.state.shadow_color = *color,
            CanvasOp::ShadowBlur(blur) => {
                if blur.0.is_finite() && blur.0 >= 0.0 {
                    self.state.shadow_blur = blur.0;
                }
            }
            CanvasOp::ShadowOffset(offset) => {
                if offset.x.0.is_finite() && offset.y.0.is_finite() {
                    self.state.shadow_offset = (offset.x.0, offset.y.0);
                }
            }
            CanvasOp::Font(font) => self.state.font = font.clone(),
            CanvasOp::FontVariantNumeric(numeric) => self.state.numeric = *numeric,
            CanvasOp::TextAlign(align) => self.state.align = *align,
            CanvasOp::TextBaseline(baseline) => self.state.baseline = *baseline,
            CanvasOp::FillText { text, x, y, max_width } => {
                self.text(text, [*x, *y], *max_width, false);
            }
            CanvasOp::StrokeText { text, x, y, max_width } => {
                self.text(text, [*x, *y], *max_width, true);
            }
            CanvasOp::DrawImage { image, source, dest } => {
                let source = source.as_ref().map(source_rect);
                self.image(image, source, self.nums(dest));
            }
        }
    }

    fn transform_by(&mut self, matrix: Matrix) {
        self.state.transform = Matrix::concat(&self.state.transform, &matrix);
    }

    fn nums<const N: usize>(&self, values: &[Num; N]) -> [f32; N] {
        values.map(|v| self.n(v))
    }

    fn rect(&self, values: &[Num; 4]) -> Option<SkRect> {
        let v = self.nums(values);
        all_finite(&v).then(|| normalized(v[0], v[1], v[2], v[3]))
    }

    fn ink(&self, paint: &CanvasPaint) -> Ink {
        match paint {
            CanvasPaint::Color(color) => Ink::Color(*color),
            CanvasPaint::Slot(slot) => match self.slots.get(usize::from(*slot)) {
                Some(CanvasValue::Color(color)) => Ink::Color(to_color(*color)),
                _ => Ink::Color(Color::TRANSPARENT),
            },
            CanvasPaint::Gradient(gradient) => Ink::Gradient(Arc::clone(gradient)),
        }
    }

    fn shape(&self, path: Option<&Arc<[PathOp]>>, rule: FillRule, allow_world: bool) -> Shape {
        if let Some([PathOp::Rect(values)]) = path.map(Arc::as_ref) {
            let v = read(&|num| number(self.slots, num), values);
            if all_finite(&v) && v[2] >= 0.0 && v[3] >= 0.0 {
                return Shape::Rect(SkRect::new(v[0], v[1], v[0] + v[2], v[1] + v[3]));
            }
        }
        let fill_type = match rule {
            FillRule::NonZero => PathFillType::Winding,
            FillRule::EvenOdd => PathFillType::EvenOdd,
        };
        let (mut shape, world) = match path {
            Some(ops) => {
                let mut sub = Sub::new();
                let identity = Matrix::new_identity();
                let slots = self.slots;
                for op in ops.iter() {
                    path_op(&mut sub, &identity, op, |v| number(slots, v));
                }
                (sub.builder.snapshot(), false)
            }
            None if self.path.last.is_none() => (Path::default(), false),
            None if self.state.transform.is_identity() => (self.path.builder.snapshot(), false),
            None if allow_world => {
                if is_affine_invertible(&self.state.transform) {
                    (self.path.builder.snapshot(), true)
                } else {
                    (Path::default(), false)
                }
            }
            None => match self.state.transform.invert() {
                Some(inverse) => (self.path.builder.snapshot().make_transform(&inverse), false),
                None => (Path::default(), false),
            },
        };
        shape.set_fill_type(fill_type);
        if world { Shape::WorldPath(shape) } else { Shape::Path(shape) }
    }

    fn draw(&mut self, shape: Shape, stroke: bool) {
        // why: a whole-canvas composite clears the clip even when the paint is transparent.
        let layer = self.whole_canvas_layer();
        self.in_layer(layer, |this| this.draw_shape(shape, stroke));
    }

    fn in_layer(&mut self, layer: Option<Paint>, body: impl FnOnce(&mut Self)) {
        if let Some(layer) = &layer {
            self.canvas.save_layer(&SaveLayerRec::default().paint(layer));
        }
        body(self);
        if layer.is_some() {
            self.canvas.restore();
        }
    }

    fn composite_layer(&self) -> Option<Paint> {
        let composite = self.state.composite;
        (composite != Composite::SourceOver).then(|| {
            let mut paint = Paint::default();
            paint.set_blend_mode(blend_mode(composite));
            paint
        })
    }

    fn draw_shape(&mut self, shape: Shape, stroke: bool) {
        let ink = if stroke { self.state.stroke.clone() } else { self.state.fill.clone() };
        let Some(paint) = self.paint(&ink, stroke) else {
            return;
        };
        if let Some(shadow) = self.shadow()
            && let Some(mut shadow_paint) = self.paint(&Ink::Color(shadow.color), stroke)
        {
            if shadow.sigma > 0.0 {
                shadow_paint.set_mask_filter(MaskFilter::blur(BlurStyle::Normal, shadow.sigma, None));
            }
            self.enter();
            self.canvas.translate(shadow.offset);
            emit(self.canvas, &shape, &shadow_paint);
        }
        self.enter_shape(&shape);
        emit(self.canvas, &shape, &paint);
    }

    fn whole_canvas_layer(&self) -> Option<Paint> {
        let composite = self.state.composite;
        whole_canvas(composite).then(|| {
            let mut paint = Paint::default();
            paint.set_blend_mode(blend_mode(composite));
            paint
        })
    }

    fn paint(&self, ink: &Ink, stroke: bool) -> Option<Paint> {
        let mut paint = Paint::default();
        paint.set_anti_alias(true);
        match ink {
            Ink::Color(color) => {
                let alpha = f32::from(color.0 as u8) * self.state.alpha;
                if alpha <= 0.0 {
                    return None;
                }
                let rgb = [(color.0 >> 24) as u8, (color.0 >> 16) as u8, (color.0 >> 8) as u8];
                paint.set_color(SkColor::from_argb(alpha.round() as u8, rgb[0], rgb[1], rgb[2]));
            }
            Ink::Gradient(gradient) => set_gradient(&mut paint, gradient, self.state.alpha)?,
        }
        paint.set_blend_mode(shape_blend(self.state.composite));
        if stroke {
            let state = &self.state;
            paint.set_style(SkPaintStyle::Stroke);
            paint.set_stroke_width(state.line_width);
            paint.set_stroke_cap(match state.cap {
                LineCap::Butt => PaintCap::Butt,
                LineCap::Round => PaintCap::Round,
                LineCap::Square => PaintCap::Square,
            });
            paint.set_stroke_join(paint_join(state.join));
            paint.set_stroke_miter(state.miter_limit);
            paint.set_path_effect(dash_effect(&state.dash, state.dash_offset));
        }
        Some(paint)
    }

    // why: HTML canvas shadow offset and blur are in device pixels, which the transform does not change.
    fn shadow(&self) -> Option<ShadowPlan> {
        let state = &self.state;
        if state.shadow_color.0 as u8 == 0 {
            return None;
        }
        let (dx, dy) = (state.shadow_offset.0 * self.pixel_ratio, state.shadow_offset.1 * self.pixel_ratio);
        let sigma = state.shadow_blur * self.pixel_ratio * 0.5;
        if dx == 0.0 && dy == 0.0 && sigma == 0.0 {
            return None;
        }
        let transform = self.state.transform;
        let (sx, sy, kx, ky) = (transform.scale_x(), transform.scale_y(), transform.skew_x(), transform.skew_y());
        let det = sx * sy - kx * ky;
        if !det.is_finite() || det.abs() < f32::EPSILON {
            return None;
        }
        let offset = ((sy * dx - kx * dy) / det, (-ky * dx + sx * dy) / det);
        let sigma = sigma / det.abs().sqrt();
        Some(ShadowPlan { color: state.shadow_color, offset, sigma })
    }

    fn text(&mut self, text: &str, at: [Num; 2], max_width: Option<Points>, stroke: bool) {
        let [x, y] = self.nums(&at);
        let max_width = max_width.map(|w| w.0);
        if !all_finite(&[x, y]) || text.is_empty() || max_width.is_some_and(|w| !w.is_finite() || w <= 0.0) {
            return;
        }
        let layer = self.composite_layer();
        self.in_layer(layer, |this| this.paint_text(text, [x, y], max_width, stroke));
    }

    fn paint_text(&mut self, text: &str, [x, y]: [f32; 2], max_width: Option<f32>, stroke: bool) {
        let ink = if stroke { self.state.stroke.clone() } else { self.state.fill.clone() };
        let (color, gradient) = match &ink {
            Ink::Color(color) => {
                let alpha = f32::from(color.0 as u8) * self.state.alpha;
                if alpha <= 0.0 {
                    return;
                }
                (with_alpha(*color, self.state.alpha), None)
            }
            Ink::Gradient(gradient) => (Color(BLACK), Some(Arc::clone(gradient))),
        };
        let mut spec = text_spec(text, &self.state.font.with_numeric(self.state.numeric), color.0);
        if stroke {
            spec.stroke =
                Some(TextStroke { width: self.state.line_width, color: color.0, join: paint_join(self.state.join) });
        }
        let shadow = self.shadow();
        let gradient_paint = match gradient {
            Some(gradient) => {
                let Some(mut paint) = self.paint(&Ink::Gradient(gradient), stroke) else {
                    return;
                };
                paint.set_blend_mode(BlendMode::SrcIn);
                Some(paint)
            }
            None => None,
        };
        let layout = TextPlace {
            align: self.state.align,
            baseline: self.state.baseline,
            device: self.device(),
            at: (x, y),
            max_width,
            rtl: self.rtl,
        };
        match gradient_paint {
            Some(gradient_paint) => {
                if let Some(plan) = &shadow {
                    let filter = shadow_filter(plan, self.state.alpha);
                    draw_text(self.painter, self.canvas, &spec, &layout, None, filter);
                }
                draw_text(self.painter, self.canvas, &spec, &layout, Some(gradient_paint), None);
            }
            None => {
                spec.shadow = shadow.map(|shadow| ShadowSpec {
                    color: with_alpha(shadow.color, self.state.alpha).0,
                    offset_x: shadow.offset.0,
                    offset_y: shadow.offset.1,
                    sigma: shadow.sigma,
                });
                draw_text(self.painter, self.canvas, &spec, &layout, None, None);
            }
        }
    }

    fn image(&mut self, image: &CanvasImage, source: Option<[f32; 4]>, dest: [f32; 4]) {
        let [dx, dy, dw, dh] = dest;
        let density = if image.density().is_finite() && image.density() > 0.0 { image.density() } else { 1.0 };
        if !all_finite(&[dx, dy]) || dw.is_infinite() || dh.is_infinite() {
            return;
        }
        let asset = match self.painter.image_asset(&image.uri, None) {
            Ok(asset) => asset,
            Err(_error) => {
                self.painter.skip();
                return;
            }
        };
        if let Asset::Svg(svg) = &asset {
            let src = source.unwrap_or([0.0, 0.0, svg.width, svg.height]);
            if !src.iter().all(|v| v.is_finite()) || src[2] == 0.0 || src[3] == 0.0 {
                return;
            }
            let r = normalized(src[0], src[1], src[2], src[3]);
            let (x0, y0) = (r.left.max(0.0), r.top.max(0.0));
            let (x1, y1) = (r.right.min(svg.width), r.bottom.min(svg.height));
            if x1 <= x0 || y1 <= y0 {
                return;
            }
            let clip = source.is_some().then(|| normalized(x0, y0, x1 - x0, y1 - y0));
            let dest = normalized(dx, dy, or_default(dw, r.width() / density), or_default(dh, r.height() / density));
            if dest.width() == 0.0 || dest.height() == 0.0 {
                return;
            }
            let (kx, ky) = (dest.width() / r.width(), dest.height() / r.height());
            let fit = affine(kx, 0.0, 0.0, ky, dest.left - kx * r.left, dest.top - ky * r.top);
            let base = Matrix::concat(&self.state.transform, &fit);
            let layered = self.state.alpha < 1.0 || self.state.composite != Composite::SourceOver;
            if layered {
                self.canvas.save_layer(&SaveLayerRec::default().paint(&self.layer_paint()));
            }
            if let Some(shadow) = self.shadow() {
                let offset = affine(1.0, 0.0, 0.0, 1.0, shadow.offset.0, shadow.offset.1);
                let shifted = Matrix::concat(&self.state.transform, &Matrix::concat(&offset, &fit));
                self.canvas.save();
                self.enter();
                let c = shadow.color.0;
                let color = SkColor::from_argb(c as u8, (c >> 24) as u8, (c >> 16) as u8, (c >> 8) as u8);
                let mut layer = Paint::default();
                if let Some(filter) = color_filters::blend(color, BlendMode::SrcIn) {
                    layer.set_color_filter(filter);
                }
                if shadow.sigma > 0.0 {
                    layer.set_image_filter(image_filters::blur((shadow.sigma, shadow.sigma), None, None, None));
                }
                self.canvas.save_layer(&SaveLayerRec::default().paint(&layer));
                self.svg_clip(clip, &shifted);
                draw_svg_content(self.painter, self.canvas, svg, self.root, shifted, self.pixel_ratio);
                self.canvas.restore();
                self.canvas.restore();
            }
            self.canvas.save();
            self.svg_clip(clip, &base);
            draw_svg_content(self.painter, self.canvas, svg, self.root, base, self.pixel_ratio);
            self.canvas.restore();
            if layered {
                self.canvas.restore();
            }
            return;
        }
        let Asset::Raster(raster) = asset else {
            self.painter.skip();
            return;
        };
        let src = source.unwrap_or([0.0, 0.0, raster.width() as f32, raster.height() as f32]);
        let w = or_default(dw, src[2] / density);
        let h = or_default(dh, src[3] / density);
        if w == 0.0 || h == 0.0 || w.is_nan() || h.is_nan() {
            return;
        }
        let layer = self.whole_canvas_layer();
        if let Some(layer) = &layer {
            self.canvas.save_layer(&SaveLayerRec::default().paint(layer));
        }
        let dest_rect = normalized(dx, dy, w, h);
        let src_rect = normalized(src[0], src[1], src[2], src[3]);
        let sampling = SamplingOptions::new(FilterMode::Linear, MipmapMode::None);
        let source = source.map(|_| src_rect);
        if let Some(shadow) = self.shadow() {
            let mut paint = self.image_paint(Some(shadow.color));
            if shadow.sigma > 0.0 {
                paint.set_image_filter(image_filters::blur((shadow.sigma, shadow.sigma), None, None, None));
            }
            self.enter();
            self.canvas.translate(shadow.offset);
            self.canvas.draw_image_rect_with_sampling_options(
                &raster,
                source.as_ref().map(|r| (r, SrcRectConstraint::Strict)),
                dest_rect,
                sampling,
                &paint,
            );
        }
        let paint = self.image_paint(None);
        self.enter();
        self.canvas.draw_image_rect_with_sampling_options(
            &raster,
            source.as_ref().map(|r| (r, SrcRectConstraint::Strict)),
            dest_rect,
            sampling,
            &paint,
        );
        if layer.is_some() {
            self.canvas.restore();
        }
    }

    fn svg_clip(&self, clip: Option<SkRect>, matrix: &Matrix) {
        if let Some(clip) = clip {
            self.canvas.reset_matrix();
            self.canvas.concat(&Matrix::concat(&self.root, matrix));
            self.canvas.clip_rect(clip, ClipOp::Intersect, true);
        }
    }

    fn image_paint(&self, shadow: Option<Color>) -> Paint {
        let mut paint = Paint::default();
        paint.set_anti_alias(true);
        paint.set_alpha_f(self.state.alpha);
        paint.set_blend_mode(shape_blend(self.state.composite));
        if let Some(color) = shadow
            && let Some(filter) = color_filters::blend(
                SkColor::from_argb(color.0 as u8, (color.0 >> 24) as u8, (color.0 >> 16) as u8, (color.0 >> 8) as u8),
                BlendMode::SrcIn,
            )
        {
            paint.set_color_filter(filter);
        }
        paint
    }

    fn layer_paint(&self) -> Paint {
        let mut paint = Paint::default();
        paint.set_alpha_f(self.state.alpha);
        paint.set_blend_mode(blend_mode(self.state.composite));
        paint
    }
}

struct TextPlace {
    align: CanvasTextAlign,
    baseline: CanvasTextBaseline,
    device: Matrix,
    at: (f32, f32),
    max_width: Option<f32>,
    rtl: bool,
}

fn draw_text(
    painter: &mut Painter,
    canvas: &Canvas,
    spec: &ParagraphSpec,
    layout: &TextPlace,
    gradient: Option<Paint>,
    shadow: Option<ImageFilter>,
) {
    let paragraph = painter.paragraph(spec, NO_WRAP, None);
    let ink = spec.ink(paragraph);
    let width = paragraph.max_intrinsic_width();
    let ascent = paragraph.alphabetic_baseline();
    let descent = paragraph.height() - ascent;
    let squeeze = match layout.max_width {
        Some(max) if width > max && width > 0.0 => max / width,
        _ => 1.0,
    };
    let x_offset = match (layout.align, layout.rtl) {
        (CanvasTextAlign::Left, _) | (CanvasTextAlign::Start, false) | (CanvasTextAlign::End, true) => 0.0,
        (CanvasTextAlign::Right, _) | (CanvasTextAlign::End, false) | (CanvasTextAlign::Start, true) => -width,
        (CanvasTextAlign::Center, _) => -width / 2.0,
    };
    let y_offset = match layout.baseline {
        CanvasTextBaseline::Alphabetic => -ascent,
        CanvasTextBaseline::Top => 0.0,
        CanvasTextBaseline::Hanging => -0.2 * (ascent + descent),
        CanvasTextBaseline::Middle => -(ascent + descent) / 2.0,
        CanvasTextBaseline::Ideographic | CanvasTextBaseline::Bottom => -(ascent + descent),
    };
    let (x, y) = layout.at;
    canvas.reset_matrix();
    canvas.concat(&layout.device);
    canvas.translate((x, y));
    canvas.scale((squeeze, 1.0));
    canvas.translate((x_offset, y_offset));
    if let Some(filter) = shadow {
        let mut paint = Paint::default();
        paint.set_image_filter(filter);
        canvas.save_layer(&SaveLayerRec::default().paint(&paint));
        paint_text(canvas, ink, |canvas| paragraph.paint(canvas, (0.0, 0.0)));
        canvas.restore();
    } else if let Some(paint) = gradient {
        canvas.save_layer(&SaveLayerRec::default());
        paint_text(canvas, ink, |canvas| paragraph.paint(canvas, (0.0, 0.0)));
        canvas.reset_matrix();
        canvas.concat(&layout.device);
        canvas.draw_paint(&paint);
        canvas.restore();
    } else {
        paint_text(canvas, ink, |canvas| paragraph.paint(canvas, (0.0, 0.0)));
    }
}

fn whole_canvas(composite: Composite) -> bool {
    matches!(
        composite,
        Composite::SourceIn
            | Composite::SourceOut
            | Composite::DestinationIn
            | Composite::DestinationAtop
            | Composite::Copy
    )
}

fn shape_blend(composite: Composite) -> BlendMode {
    if whole_canvas(composite) { BlendMode::SrcOver } else { blend_mode(composite) }
}

fn shadow_filter(shadow: &ShadowPlan, alpha: f32) -> Option<ImageFilter> {
    let c = with_alpha(shadow.color, alpha).0;
    let color = Color4f::from(SkColor::from_argb(c as u8, (c >> 24) as u8, (c >> 16) as u8, (c >> 8) as u8));
    let no_crop: Option<image_filters::CropRect> = None;
    image_filters::drop_shadow_only(shadow.offset, (shadow.sigma, shadow.sigma), color, None, None, no_crop)
}

fn with_alpha(color: Color, alpha: f32) -> Color {
    let a = (f32::from(color.0 as u8) * alpha).round().clamp(0.0, 255.0) as u32;
    Color((color.0 & 0xffff_ff00) | a)
}

fn to_color(color: Rgba) -> Color {
    Color((u32::from(color.r) << 24) | (u32::from(color.g) << 16) | (u32::from(color.b) << 8) | u32::from(color.a))
}

fn number(slots: &[CanvasValue], value: Num) -> f32 {
    value.get(|slot| match slots.get(usize::from(slot)) {
        Some(CanvasValue::Number(number)) => *number,
        _ => 0.0,
    })
}

fn all_finite(values: &[f32]) -> bool {
    values.iter().all(|v| v.is_finite())
}

fn read<const N: usize>(n: &impl Fn(Num) -> f32, values: &[Num; N]) -> [f32; N] {
    values.map(n)
}

fn affine(a: f32, b: f32, c: f32, d: f32, e: f32, f: f32) -> Matrix {
    Matrix::new_all(a, c, e, b, d, f, 0.0, 0.0, 1.0)
}

fn normalized(x: f32, y: f32, w: f32, h: f32) -> SkRect {
    SkRect::new(x.min(x + w), y.min(y + h), x.max(x + w), y.max(y + h))
}

fn source_rect(bounds: &Bounds<ScaledPixels>) -> [f32; 4] {
    [bounds.origin.x.0, bounds.origin.y.0, bounds.size.width.0, bounds.size.height.0]
}

// why: nsh records a missing drawImage size as NaN.
fn or_default(value: f32, default: f32) -> f32 {
    if value.is_nan() { default } else { value }
}

fn is_affine_invertible(matrix: &Matrix) -> bool {
    let det = f64::from(matrix.scale_x()) * f64::from(matrix.scale_y())
        - f64::from(matrix.skew_x()) * f64::from(matrix.skew_y());
    det.is_finite() && det.abs() > 1e-12
}

fn emit(canvas: &Canvas, shape: &Shape, paint: &Paint) {
    match shape {
        Shape::Path(path) | Shape::WorldPath(path) => {
            canvas.draw_path(path, paint);
        }
        Shape::Rect(rect) => {
            canvas.draw_rect(*rect, paint);
        }
    }
}

fn blend_mode(composite: Composite) -> BlendMode {
    match composite {
        Composite::SourceOver => BlendMode::SrcOver,
        Composite::SourceIn => BlendMode::SrcIn,
        Composite::SourceOut => BlendMode::SrcOut,
        Composite::SourceAtop => BlendMode::SrcATop,
        Composite::DestinationOver => BlendMode::DstOver,
        Composite::DestinationIn => BlendMode::DstIn,
        Composite::DestinationOut => BlendMode::DstOut,
        Composite::DestinationAtop => BlendMode::DstATop,
        Composite::Lighter => BlendMode::Plus,
        Composite::Copy => BlendMode::Src,
        Composite::Xor => BlendMode::Xor,
        Composite::Multiply => BlendMode::Multiply,
        Composite::Screen => BlendMode::Screen,
        Composite::Overlay => BlendMode::Overlay,
        Composite::Darken => BlendMode::Darken,
        Composite::Lighten => BlendMode::Lighten,
        Composite::ColorDodge => BlendMode::ColorDodge,
        Composite::ColorBurn => BlendMode::ColorBurn,
        Composite::HardLight => BlendMode::HardLight,
        Composite::SoftLight => BlendMode::SoftLight,
        Composite::Difference => BlendMode::Difference,
        Composite::Exclusion => BlendMode::Exclusion,
        Composite::Hue => BlendMode::Hue,
        Composite::Saturation => BlendMode::Saturation,
        Composite::Color => BlendMode::Color,
        Composite::Luminosity => BlendMode::Luminosity,
    }
}

fn paint_join(join: LineJoin) -> PaintJoin {
    match join {
        LineJoin::Miter => PaintJoin::Miter,
        LineJoin::Round => PaintJoin::Round,
        LineJoin::Bevel => PaintJoin::Bevel,
    }
}

// why: HTML canvas repeats an odd dash list and draws a solid line for zeros.
fn dash_effect(dash: &[f32], offset: f32) -> Option<PathEffect> {
    let valid = !dash.is_empty() && dash.iter().all(|v| v.is_finite() && *v >= 0.0) && dash.iter().any(|v| *v > 0.0);
    if !valid {
        return None;
    }
    let intervals: Vec<f32> =
        if dash.len() % 2 == 1 { dash.iter().chain(dash).copied().collect() } else { dash.to_vec() };
    PathEffect::dash(&intervals, offset)
}

fn set_gradient(paint: &mut Paint, gradient: &CanvasGradient, alpha: f32) -> Option<()> {
    let stops: Vec<GradientStop> =
        gradient.stops.iter().map(|(offset, color)| GradientStop::new(offset.0, Rgba::from_color(*color))).collect();
    match stops.as_slice() {
        [] => None,
        [only] => {
            let c = only.color;
            paint.set_color(SkColor::from_argb((f32::from(c.a) * alpha).round() as u8, c.r, c.g, c.b));
            Some(())
        }
        _ => {
            let (colors, positions) = gradient_colors(&stops, None);
            let spec = Gradient::new(
                GradientColors::new(&colors, Some(&positions), TileMode::Clamp, None),
                Interpolation::default(),
            );
            let shader = match gradient.shape {
                GradientShape::Linear { start, end } => {
                    if start.x.0 == end.x.0 && start.y.0 == end.y.0 {
                        return None;
                    }
                    shaders::linear_gradient(
                        (SkPoint::new(start.x.0, start.y.0), SkPoint::new(end.x.0, end.y.0)),
                        &spec,
                        None,
                    )
                }
                GradientShape::Radial { start, start_radius, end, end_radius } => {
                    if start_radius.0 < 0.0
                        || end_radius.0 < 0.0
                        || (start.x.0 == end.x.0 && start.y.0 == end.y.0 && start_radius.0 == end_radius.0)
                    {
                        return None;
                    }
                    shaders::two_point_conical_gradient(
                        (SkPoint::new(start.x.0, start.y.0), start_radius.0),
                        (SkPoint::new(end.x.0, end.y.0), end_radius.0),
                        &spec,
                        None,
                    )
                }
                GradientShape::Conic { start_angle, center } => {
                    let rotation = conic_rotation(center.x.0, center.y.0, start_angle.0.to_degrees());
                    shaders::sweep_gradient(SkPoint::new(center.x.0, center.y.0), (0.0, 360.0), &spec, Some(&rotation))
                }
            }?;
            paint.set_shader(shader);
            paint.set_alpha_f(alpha);
            Some(())
        }
    }
}

fn text_spec(text: &str, font: &CanvasFont, color: u32) -> ParagraphSpec {
    let mut style = RunStyle::from_resolved(&font.text_style());
    style.color = color;
    ParagraphSpec {
        placeholders: Vec::new(),
        text: text.to_owned(),
        runs: vec![TextRun { start: 0, end: utf16_len(text), style }],
        align: TextAlign::Left,
        max_lines: 1,
        ellipsize: EllipsizeMode::Clip,
        no_wrap: true,
        rtl: false,
        locale: None,
        shadow: None,
        strut: None,
        stroke: None,
    }
}

fn map(t: &Matrix, x: f32, y: f32) -> SkPoint {
    let p = t.map_point((x, y));
    SkPoint::new(p.x, p.y)
}

fn move_to(sub: &mut Sub, p: SkPoint) {
    sub.builder.move_to(p);
    sub.last = Some(p);
    sub.start = p;
}

// why: HTML canvas starts a subpath where lineTo has none.
fn line_to(sub: &mut Sub, p: SkPoint) {
    if sub.last.is_none() {
        move_to(sub, p);
    } else {
        sub.builder.line_to(p);
        sub.last = Some(p);
    }
}

fn ensure_subpath(sub: &mut Sub, p: SkPoint) {
    if sub.last.is_none() {
        move_to(sub, p);
    }
}

fn point_on(c: (f32, f32), r: (f32, f32), rotation: f32, angle: f32) -> (f32, f32) {
    let (sin, cos) = angle.sin_cos();
    let (x, y) = (r.0 * cos, r.1 * sin);
    let (rs, rc) = rotation.sin_cos();
    (c.0 + x * rc - y * rs, c.1 + x * rs + y * rc)
}

fn tangent_at(r: (f32, f32), rotation: f32, angle: f32) -> (f32, f32) {
    let (sin, cos) = angle.sin_cos();
    let (x, y) = (-r.0 * sin, r.1 * cos);
    let (rs, rc) = rotation.sin_cos();
    (x * rc - y * rs, x * rs + y * rc)
}

fn append_arc(sub: &mut Sub, t: &Matrix, c: (f32, f32), r: (f32, f32), rotation: f32, start: f32, sweep: f32) {
    if sweep == 0.0 {
        return;
    }
    let count = (sweep.abs() / FRAC_PI_2).ceil().max(1.0) as usize;
    let step = sweep / count as f32;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let mut a = start;
    for _ in 0..count {
        let b = a + step;
        let p0 = point_on(c, r, rotation, a);
        let d0 = tangent_at(r, rotation, a);
        let p3 = point_on(c, r, rotation, b);
        let d3 = tangent_at(r, rotation, b);
        let p1 = (p0.0 + k * d0.0, p0.1 + k * d0.1);
        let p2 = (p3.0 - k * d3.0, p3.1 - k * d3.1);
        let end = map(t, p3.0, p3.1);
        sub.builder.cubic_to(map(t, p1.0, p1.1), map(t, p2.0, p2.1), end);
        sub.last = Some(end);
        a = b;
    }
}

fn arc(sub: &mut Sub, t: &Matrix, c: (f32, f32), r: (f32, f32), rotation: f32, start: f32, sweep: f32) {
    let first = point_on(c, r, rotation, start);
    line_to(sub, map(t, first.0, first.1));
    append_arc(sub, t, c, r, rotation, start, sweep);
}

fn wrap(angle: f32) -> f32 {
    let mut a = angle % TAU;
    if a > PI {
        a -= TAU;
    } else if a <= -PI {
        a += TAU;
    }
    a
}

fn arc_to(sub: &mut Sub, t: &Matrix, v: [f32; 5]) {
    let (p1, p2, radius) = ((v[0], v[1]), (v[2], v[3]), v[4]);
    let Some(last) = sub.last else {
        move_to(sub, map(t, p1.0, p1.1));
        return;
    };
    let p0 = if t.is_identity() {
        (last.x, last.y)
    } else {
        let Some(inverse) = t.invert() else {
            return;
        };
        let q = inverse.map_point((last.x, last.y));
        (q.x, q.y)
    };
    let a = (p0.0 - p1.0, p0.1 - p1.1);
    let b = (p2.0 - p1.0, p2.1 - p1.1);
    let (la, lb) = (a.0.hypot(a.1), b.0.hypot(b.1));
    let cross = a.0 * b.1 - a.1 * b.0;
    if radius == 0.0 || la == 0.0 || lb == 0.0 || cross.abs() <= 1e-6 * la * lb {
        line_to(sub, map(t, p1.0, p1.1));
        return;
    }
    let ua = (a.0 / la, a.1 / la);
    let ub = (b.0 / lb, b.1 / lb);
    let theta = (ua.0 * ub.0 + ua.1 * ub.1).clamp(-1.0, 1.0).acos();
    let half = theta / 2.0;
    let distance = radius / half.tan();
    let t1 = (p1.0 + ua.0 * distance, p1.1 + ua.1 * distance);
    let t2 = (p1.0 + ub.0 * distance, p1.1 + ub.1 * distance);
    let bisector = (ua.0 + ub.0, ua.1 + ub.1);
    let bisector_len = bisector.0.hypot(bisector.1);
    let center_distance = radius / half.sin();
    let c = (p1.0 + bisector.0 / bisector_len * center_distance, p1.1 + bisector.1 / bisector_len * center_distance);
    let start = (t1.1 - c.1).atan2(t1.0 - c.0);
    let end = (t2.1 - c.1).atan2(t2.0 - c.0);
    line_to(sub, map(t, t1.0, t1.1));
    append_arc(sub, t, c, (radius, radius), 0.0, start, wrap(end - start));
}

fn rect(sub: &mut Sub, t: &Matrix, v: [f32; 4]) {
    let [x, y, w, h] = v;
    move_to(sub, map(t, x, y));
    line_to(sub, map(t, x + w, y));
    line_to(sub, map(t, x + w, y + h));
    line_to(sub, map(t, x, y + h));
    sub.builder.close();
    sub.last = Some(sub.start);
}

// why: CSS scales radii that overlap down together.
fn round_rect(sub: &mut Sub, t: &Matrix, v: [f32; 4], radii: [f32; 4]) {
    let [mut x, mut y, mut w, mut h] = v;
    let [mut tl, mut tr, mut br, mut bl] = radii;
    if w < 0.0 {
        x += w;
        w = -w;
        std::mem::swap(&mut tl, &mut tr);
        std::mem::swap(&mut bl, &mut br);
    }
    if h < 0.0 {
        y += h;
        h = -h;
        std::mem::swap(&mut tl, &mut bl);
        std::mem::swap(&mut tr, &mut br);
    }
    let fitted = fit_radii(
        Size::new(Points(w), Points(h)),
        Corners { top_left: Points(tl), top_right: Points(tr), bottom_right: Points(br), bottom_left: Points(bl) },
    );
    let (tl, tr, br, bl) = (fitted.top_left.0, fitted.top_right.0, fitted.bottom_right.0, fitted.bottom_left.0);
    move_to(sub, map(t, x + tl, y));
    line_to(sub, map(t, x + w - tr, y));
    if tr > 0.0 {
        append_arc(sub, t, (x + w - tr, y + tr), (tr, tr), 0.0, -FRAC_PI_2, FRAC_PI_2);
    }
    line_to(sub, map(t, x + w, y + h - br));
    if br > 0.0 {
        append_arc(sub, t, (x + w - br, y + h - br), (br, br), 0.0, 0.0, FRAC_PI_2);
    }
    line_to(sub, map(t, x + bl, y + h));
    if bl > 0.0 {
        append_arc(sub, t, (x + bl, y + h - bl), (bl, bl), 0.0, FRAC_PI_2, FRAC_PI_2);
    }
    line_to(sub, map(t, x, y + tl));
    if tl > 0.0 {
        append_arc(sub, t, (x + tl, y + tl), (tl, tl), 0.0, PI, FRAC_PI_2);
    }
    sub.builder.close();
    sub.last = Some(sub.start);
}

// why: HTML canvas ignores a path call with a non-finite number.
fn path_op(sub: &mut Sub, t: &Matrix, op: &PathOp, n: impl Fn(Num) -> f32) {
    match op {
        PathOp::MoveTo(x, y) => {
            let v = read(&n, &[*x, *y]);
            if all_finite(&v) {
                move_to(sub, map(t, v[0], v[1]));
            }
        }
        PathOp::LineTo(x, y) => {
            let v = read(&n, &[*x, *y]);
            if all_finite(&v) {
                line_to(sub, map(t, v[0], v[1]));
            }
        }
        PathOp::QuadTo(values) => {
            let v = read(&n, values);
            if all_finite(&v) {
                ensure_subpath(sub, map(t, v[0], v[1]));
                let end = map(t, v[2], v[3]);
                sub.builder.quad_to(map(t, v[0], v[1]), end);
                sub.last = Some(end);
            }
        }
        PathOp::CubicTo(values) => {
            let v = read(&n, values);
            if all_finite(&v) {
                ensure_subpath(sub, map(t, v[0], v[1]));
                let end = map(t, v[4], v[5]);
                sub.builder.cubic_to(map(t, v[0], v[1]), map(t, v[2], v[3]), end);
                sub.last = Some(end);
            }
        }
        PathOp::Arc { x, y, radius, start, end, ccw } => {
            let v = read(&n, &[*x, *y, *radius, *start, *end]);
            if all_finite(&v) && v[2] >= 0.0 {
                let sweep = arc_sweep(Radians(v[3]), Radians(v[4]), *ccw).0;
                arc(sub, t, (v[0], v[1]), (v[2], v[2]), 0.0, v[3], sweep);
            }
        }
        PathOp::ArcTo(values) => {
            let v = read(&n, values);
            if all_finite(&v) && v[4] >= 0.0 {
                arc_to(sub, t, v);
            }
        }
        PathOp::Ellipse { geometry, start, end, ccw } => {
            let g = read(&n, geometry);
            let s = read(&n, &[*start, *end]);
            if all_finite(&g) && all_finite(&s) && g[2] >= 0.0 && g[3] >= 0.0 {
                let sweep = arc_sweep(Radians(s[0]), Radians(s[1]), *ccw).0;
                arc(sub, t, (g[0], g[1]), (g[2], g[3]), g[4], s[0], sweep);
            }
        }
        PathOp::Rect(values) => {
            let v = read(&n, values);
            if all_finite(&v) {
                rect(sub, t, v);
            }
        }
        PathOp::RoundRect(corners, radii) => {
            let v = read(&n, corners);
            let r = read(&n, radii);
            if all_finite(&v) && all_finite(&r) {
                round_rect(sub, t, v, r);
            }
        }
        PathOp::Close => {
            if sub.last.is_some() {
                sub.builder.close();
                sub.last = Some(sub.start);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::FontRegistry;

    #[test]
    fn rasterize_svg_resolves_embedded_images_and_custom_fonts() {
        let info =
            skia_safe::ImageInfo::new((4, 4), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Unpremul, None);
        let mut raw = Vec::with_capacity(4 * 4 * 4);
        for _ in 0..16 {
            raw.extend_from_slice(&[20, 230, 40, 255]);
        }
        let img = skia_safe::images::raster_from_data(&info, skia_safe::Data::new_copy(&raw), 16).unwrap();
        let png = skia_safe::png_encoder::encode_image(None, &img, &Default::default()).unwrap().as_bytes().to_vec();

        let fonts = FontRegistry::new(false);
        fonts
            .register(include_bytes!("../../supermotion/tests/fixtures/fonts/Custom.ttf"))
            .expect("registers custom font");
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64"><rect width="64" height="64" fill="#000000"/><image href="embed:box" x="4" y="4" width="24" height="24"/><image href="box.png" x="36" y="4" width="24" height="24"/><text x="8" y="56" font-family="Custom" font-size="22" fill="#ffffff">HI</text></svg>"##;
        let png_clone = png.clone();
        let rgba = rasterize_svg(svg, 64, 64, &fonts, move |href| {
            (href == "embed:box" || href == "box.png").then(|| png_clone.clone())
        })
        .expect("rasterizes");
        let left = &rgba[(16 * 64 + 16) * 4..(16 * 64 + 16) * 4 + 4];
        let right = &rgba[(16 * 64 + 48) * 4..(16 * 64 + 48) * 4 + 4];
        let white_hits = rgba.as_chunks::<4>().0.iter().filter(|p| p[0] > 200 && p[1] > 200 && p[2] > 200).count();
        assert!(left[1] > 180, "embed:box painted green: {left:?}");
        assert!(right[1] > 180, "box.png painted green: {right:?}");
        assert!(white_hits > 10, "custom font text painted white: {white_hits}");
    }

    #[test]
    fn svg_text_draws_emoji_with_the_registered_colour_font() {
        let fonts = FontRegistry::new(false);
        fonts.register(include_bytes!("../../supermotion/tests/fixtures/fonts/TinyEmoji.ttf")).expect("a font");
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 200 50'><style>/* \u{1F600} */</style><text x='0' y='40' font-size='40' font-family='Inter' fill='#ffffff'>I<tspan>\u{1F600}</tspan>\u{2764}\u{FE0F}I</text></svg>";
        let rgba = rasterize_svg(svg.as_bytes(), 200, 50, &fonts, |_| None).expect("rasterizes");
        let pixels = rgba.as_chunks::<4>().0;
        let column =
            |wanted: [u8; 4]| pixels.iter().enumerate().filter(move |(_, p)| **p == wanted).map(|(at, _)| at % 200);
        let red = column([255, 0, 0, 255]).max().expect("the face is drawn in colour");
        let blue = column([0, 0, 255, 255]).max().expect("the heart is drawn in colour");
        let white = column([255, 255, 255, 255]).max().expect("the letters stay white");
        assert!(red < blue && blue < white, "red to {red}, blue to {blue}, white to {white}");
        assert!(white - blue < 20, "nothing is drawn for U+FE0F: {blue} to {white}");
    }

    #[test]
    fn normalize_svg_skips_comments_cdata_pis_and_duplicate_xlink_href() {
        let input = concat!(
            r#"<?xml version="1.0" encoding="UTF-8"?>"#,
            r#"<!-- <svg> <image href="ignored.png"/> -->"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16">"#,
            r#"<style><![CDATA[<image href="cdata.png"/>]]></style>"#,
            r#"<image href="dup.png" xlink:href="keep.png"/>"#,
            r#"<image href="real.png"/>"#,
            r#"</svg>"#,
        );
        let out = normalize_svg_image_hrefs(input.as_bytes());
        let text = std::str::from_utf8(out.as_ref()).expect("utf8");
        assert!(text.contains(r#"<!-- <svg> <image href="ignored.png"/> -->"#), "comment untouched: {text}");
        assert!(text.contains(r#"<![CDATA[<image href="cdata.png"/>]]>"#), "CDATA untouched: {text}");
        assert!(
            text.contains(r#"<image href="dup.png" xlink:href="keep.png"/>"#),
            "duplicate xlink:href skipped: {text}"
        );
        assert!(text.contains(r#"<image xlink:href="real.png"/>"#), "real image rewritten: {text}");
        assert!(
            text.contains(r#"<svg xmlns:xlink="http://www.w3.org/1999/xlink" xmlns="http://www.w3.org/2000/svg""#),
            "xmlns:xlink inserted on real <svg> root, not inside comment: {text}"
        );

        let fake_prefix = r#"<svg_meta><svg><image href="x.png"/></svg></svg_meta>"#;
        let out2 = normalize_svg_image_hrefs(fake_prefix.as_bytes());
        let text2 = std::str::from_utf8(out2.as_ref()).expect("utf8");
        assert!(text2.starts_with("<svg_meta>"), "did not corrupt <svg_meta>: {text2}");
        assert!(
            text2.contains(r#"<svg xmlns:xlink="http://www.w3.org/1999/xlink">"#),
            "inserted xmlns:xlink on <svg>: {text2}"
        );
    }

    #[test]
    fn a_picture_link_without_data_is_left_out_of_an_svg() {
        let link = |uri: &str| {
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="4" height="4"><rect width="4" height="4" fill="#f00"/><image width="4" height="4" xlink:href="{uri}"/></svg>"##
            )
        };
        for uri in ["data:image/png;base64", "data:;base64,", "data:image/png;base64,***", ";base64"] {
            let rgba = rasterize_svg(link(uri).as_bytes(), 4, 4, &FontRegistry::new(false), |_| None).expect("an SVG");
            assert_eq!(rgba[..4], [255, 0, 0, 255], "{uri}");
            assert!(svg_image(link(uri).as_bytes()).is_ok(), "{uri}");
        }
    }

    #[test]
    fn rasterize_svg_rejects_oversized_dimensions() {
        let fonts = FontRegistry::new(false);
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"/>"#;
        let wide = rasterize_svg(svg, 8193, 16, &fonts, |_| None).expect_err("width > 8192 rejected");
        let tall = rasterize_svg(svg, 16, 8193, &fonts, |_| None).expect_err("height > 8192 rejected");
        assert!(wide.contains("8192"), "wide error names limit: {wide}");
        assert!(tall.contains("8192"), "tall error names limit: {tall}");
    }

    #[test]
    fn rasterize_svg_rgba8_matches_surface_read_pixels_for_opaque_and_alpha_svgs() {
        fn reference(svg: &[u8], width: u32, height: u32, fonts: &FontRegistry, embed: Option<Vec<u8>>) -> Vec<u8> {
            let normalized = normalize_svg_image_hrefs(svg);
            let normalized = name_font_in_svg(&normalized, fonts.emoji_family().as_deref());
            let provider = SvgResourceProvider {
                font_mgr: fonts.svg_font_mgr_for(normalized.as_ref()),
                resolve_image: Box::new(move |href| {
                    if href == "embed:tile" { embed.as_deref().map(skia_safe::Data::new_copy) } else { None }
                }),
            };
            let mut dom = svg::Dom::from_bytes(normalized.as_ref(), provider).expect("valid SVG");
            let intrinsic = dom.root().intrinsic_size();
            let info = skia_safe::ImageInfo::new(
                (width as i32, height as i32),
                skia_safe::ColorType::RGBA8888,
                skia_safe::AlphaType::Premul,
                None,
            );
            let mut surface = skia_safe::surfaces::raster(&info, None, None).expect("surface");
            let canvas = surface.canvas();
            canvas.clear(Color4f::new(0.0, 0.0, 0.0, 0.0));
            if intrinsic.width.is_finite()
                && intrinsic.height.is_finite()
                && intrinsic.width > 0.0
                && intrinsic.height > 0.0
            {
                canvas.scale((width as f32 / intrinsic.width, height as f32 / intrinsic.height));
            } else {
                dom.set_container_size((width as f32, height as f32));
            }
            dom.render(canvas);
            let unpremul = skia_safe::ImageInfo::new(
                (width as i32, height as i32),
                skia_safe::ColorType::RGBA8888,
                skia_safe::AlphaType::Unpremul,
                None,
            );
            let mut rgba = vec![0u8; width as usize * height as usize * 4];
            surface.read_pixels(&unpremul, &mut rgba, width as usize * 4, (0, 0));
            rgba
        }

        let info =
            skia_safe::ImageInfo::new((16, 16), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Unpremul, None);
        let mut tile = Vec::with_capacity(16 * 16 * 4);
        for y in 0..16u8 {
            for x in 0..16u8 {
                let a = x.wrapping_mul(17);
                tile.extend_from_slice(&[x.wrapping_mul(15), y.wrapping_mul(16), 220, a]);
            }
        }
        let img = skia_safe::images::raster_from_data(&info, skia_safe::Data::new_copy(&tile), 16 * 4).unwrap();
        let png = skia_safe::png_encoder::encode_image(None, &img, &Default::default()).unwrap().as_bytes().to_vec();

        let fonts = FontRegistry::new(false);
        let cases: &[(&str, &[u8])] = &[
            (
                "opaque",
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="48" viewBox="0 0 64 48"><rect width="64" height="48" fill="#0d1117"/><rect x="4" y="4" width="56" height="40" rx="6" fill="#161b22"/><image href="embed:tile" x="8" y="8" width="16" height="16"/><text x="28" y="30" font-family="Inter" font-size="14" fill="#e6edf3">a→b</text></svg>"##.as_bytes(),
            ),
            (
                "binary_alpha",
                br##"<svg xmlns="http://www.w3.org/2000/svg" width="37" height="29" viewBox="0 0 37 29"><rect x="4" y="5" width="12" height="10" fill="#2f81f7"/></svg>"##,
            ),
            (
                "partial_alpha",
                br##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="48" viewBox="0 0 64 48"><circle cx="24" cy="24" r="18" fill="#ff7b72" opacity="0.43"/><image href="embed:tile" x="32" y="10" width="24" height="24"/></svg>"##,
            ),
        ];

        for &(label, svg) in cases {
            let (w, h) = if label == "binary_alpha" { (37, 29) } else { (64, 48) };
            let data = SvgImageData::from_vec(png.clone());
            let got = rasterize_svg_rgba8(svg, w, h, &fonts, move |href| (href == "embed:tile").then(|| data.clone()))
                .expect("rasterizes");
            let expected = reference(svg, w, h, &fonts, Some(png.clone()));
            assert_eq!(&*got, expected.as_slice(), "mismatch for {label}");
        }
    }

    #[test]
    fn normalize_svg_image_hrefs_preserves_multibyte_utf8() {
        let input = r#"<svg xmlns="http://www.w3.org/2000/svg"><text>svg→3D café</text><image href="embed:cube" x="0" y="0" width="8" height="8"/><text>3D→frame</text></svg>"#;
        let out = normalize_svg_image_hrefs(input.as_bytes());
        let text = std::str::from_utf8(out.as_ref()).expect("valid utf8");
        assert!(text.contains("<text>svg→3D café</text>"), "{text}");
        assert!(text.contains(r#"<image xlink:href="embed:cube""#), "{text}");
        assert!(text.contains("<text>3D→frame</text>"), "{text}");
    }
}
