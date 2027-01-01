use std::{
    cell::{OnceCell, RefCell},
    collections::{BTreeSet, HashMap},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
};

use nsh_core::{FamilyName, for_each_font_family};
use skia_safe::{
    Data, Font, FontArguments, FontMgr, FontStyle, FourByteTag, Paint, Path, PathVerb, Point, Typeface, Unichar,
    font_arguments::{VariationPosition, variation_position},
    font_style::{Slant, Weight},
    surfaces::raster_n32_premul,
    textlayout::{FontCollection, Paragraph, ParagraphBuilder, ParagraphStyle, TextStyle, TypefaceFontProvider},
};

use crate::text::NATURAL_WIDTH;

static UNDRAWN_WARNED: AtomicBool = AtomicBool::new(false);
static NEXT_FONT_REGISTRY_ID: AtomicU64 = AtomicU64::new(1);
const MAX_CACHED_SVG_FONT_MGRS: usize = 16;

type SvgFontMgrKey = (u64, u32, Vec<String>);

thread_local! {
    // why: Skia's FontMgr is neither Send nor Sync, so SVG font managers cache per thread.
    static SVG_FONT_MGR_CACHE: RefCell<Vec<(SvgFontMgrKey, FontMgr)>> = const { RefCell::new(Vec::new()) };
}

pub const DEFAULT_FONT_FAMILY: &str = "Inter";
pub const MONOSPACE_FONT_FAMILY: &str = "JetBrains Mono";
pub const SERIF_FONT_FAMILY: &str = "Newsreader";

const BUNDLED: [(&str, &[u8]); 11] = [
    (DEFAULT_FONT_FAMILY, include_bytes!("../fonts/Inter-Regular.ttf")),
    (DEFAULT_FONT_FAMILY, include_bytes!("../fonts/Inter-SemiBold.ttf")),
    (DEFAULT_FONT_FAMILY, include_bytes!("../fonts/Inter-Bold.ttf")),
    (MONOSPACE_FONT_FAMILY, include_bytes!("../fonts/JetBrainsMono-400.ttf")),
    (MONOSPACE_FONT_FAMILY, include_bytes!("../fonts/JetBrainsMono-700.ttf")),
    (SERIF_FONT_FAMILY, include_bytes!("../fonts/Newsreader-400.ttf")),
    (SERIF_FONT_FAMILY, include_bytes!("../fonts/Newsreader-400-Italic.ttf")),
    (SERIF_FONT_FAMILY, include_bytes!("../fonts/Newsreader-600.ttf")),
    ("Oswald", include_bytes!("../fonts/Oswald-700.ttf")),
    ("Space Grotesk", include_bytes!("../fonts/SpaceGrotesk-500.ttf")),
    ("Space Grotesk", include_bytes!("../fonts/SpaceGrotesk-700.ttf")),
];

const BUNDLED_FILES: [&str; 11] = [
    "Inter-Regular.ttf",
    "Inter-SemiBold.ttf",
    "Inter-Bold.ttf",
    "JetBrainsMono-400.ttf",
    "JetBrainsMono-700.ttf",
    "Newsreader-400.ttf",
    "Newsreader-400-Italic.ttf",
    "Newsreader-600.ttf",
    "Oswald-700.ttf",
    "SpaceGrotesk-500.ttf",
    "SpaceGrotesk-700.ttf",
];

pub fn bundled_font_files() -> impl Iterator<Item = (&'static str, &'static [u8])> {
    BUNDLED_FILES.iter().zip(BUNDLED.iter()).map(|(name, (_, bytes))| (*name, *bytes))
}

#[derive(Clone)]
pub(crate) struct RegisteredFont {
    pub(crate) family: Arc<str>,
    hash: [u8; 32],
    pub(crate) typeface: Typeface,
    drawable: bool,
    has_colour: bool,
}

pub struct FontRegistry {
    id: u64,
    system_fonts: bool,
    fonts: Mutex<Vec<RegisteredFont>>,
    version: AtomicU32,
}

impl FontRegistry {
    pub fn new(system_fonts: bool) -> Self {
        Self {
            id: NEXT_FONT_REGISTRY_ID.fetch_add(1, Ordering::Relaxed),
            system_fonts,
            fonts: Mutex::new(Vec::new()),
            version: AtomicU32::new(0),
        }
    }

    pub fn system_fonts(&self) -> bool {
        self.system_fonts
    }

    pub fn draws(&self, c: char) -> bool {
        is_ignorable(c)
            || self.system_fonts
            || self.lock().iter().any(|font| font.drawable && font.typeface.unichar_to_glyph(c as Unichar) != 0)
            || bundled_faces().iter().any(|(_, face)| face.unichar_to_glyph(c as Unichar) != 0)
    }

    pub fn version(&self) -> u32 {
        self.version.load(Ordering::Acquire)
    }

    pub fn register(&self, data: &[u8]) -> Result<(), String> {
        let hash: [u8; 32] = blake3::hash(data).into();
        if self.lock().iter().any(|font| font.hash == hash) {
            return Ok(());
        }
        let shared = Data::new_copy(data);
        let Some(typeface) = FontMgr::new().new_from_data(shared, None) else {
            return Err("not a TrueType or OpenType font".to_owned());
        };
        let family = nsh_core::font_family(data)?;
        let has_colour = has_colour_glyphs(&typeface);
        let drawable = draws_its_colours(&typeface, has_colour);
        if !drawable && !UNDRAWN_WARNED.swap(true, Ordering::Relaxed) {
            eprintln!(
                "warning: this system cannot draw the colour glyphs of {family}, so other fonts draw its characters. macOS 27 can draw them."
            );
        }
        let mut fonts = self.lock();
        if fonts.iter().any(|font| font.hash == hash) {
            return Ok(());
        }
        fonts.push(RegisteredFont { family: family.into(), hash, typeface, drawable, has_colour });
        self.version.store(fonts.len() as u32, Ordering::Release);
        Ok(())
    }

    pub fn svg_font_mgr_for(&self, svg_bytes: &[u8]) -> FontMgr {
        let bundled = bundled_faces();
        let families = if self.system_fonts {
            std::str::from_utf8(svg_bytes).ok().map(svg_font_families).unwrap_or_default()
        } else {
            Vec::new()
        };
        let (version, missing) = if families.is_empty() {
            (self.version(), Vec::new())
        } else {
            let fonts = self.lock();
            let version = fonts.len() as u32;
            let mut missing: Vec<String> = families
                .iter()
                .filter(|family| {
                    !fonts.iter().any(|font| font.drawable && font.family.eq_ignore_ascii_case(family))
                        && !bundled.iter().any(|(name, _)| name.eq_ignore_ascii_case(family))
                })
                .cloned()
                .collect();
            missing.sort();
            (version, missing)
        };
        if let Some(cached) = SVG_FONT_MGR_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            let pos =
                cache.iter().position(|((id, ver, fam), _)| *id == self.id && *ver == version && *fam == missing)?;
            let entry = cache.remove(pos);
            let mgr = entry.1.clone();
            cache.push(entry);
            Some(mgr)
        }) {
            return cached;
        }
        let (version, registered, missing) = {
            let fonts = self.lock();
            let version = fonts.len() as u32;
            let registered: Vec<(Arc<str>, Typeface)> = fonts
                .iter()
                .filter(|font| font.drawable)
                .map(|font| (font.family.clone(), font.typeface.clone()))
                .collect();
            let mut missing: Vec<String> = families
                .into_iter()
                .filter(|family| {
                    !registered.iter().any(|(name, _)| name.eq_ignore_ascii_case(family))
                        && !bundled.iter().any(|(name, _)| name.eq_ignore_ascii_case(family))
                })
                .collect();
            missing.sort();
            (version, registered, missing)
        };
        let mut prov = svg_provider_for(&registered, bundled);
        if !missing.is_empty() {
            let installed = system_font_mgr();
            for family in &missing {
                let mut set = installed.match_family(family);
                for index in 0..set.count() {
                    if let Some(face) = set.new_typeface(index) {
                        prov.register_typeface(face, Some(family.as_str()));
                    }
                }
            }
        }
        let mgr = FontMgr::from(prov);
        SVG_FONT_MGR_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            if cache.len() >= MAX_CACHED_SVG_FONT_MGRS {
                cache.remove(0);
            }
            cache.push(((self.id, version, missing), mgr.clone()));
        });
        mgr
    }

    pub(crate) fn snapshot(&self) -> Self {
        let fonts = self.lock().clone();
        Self {
            id: NEXT_FONT_REGISTRY_ID.fetch_add(1, Ordering::Relaxed),
            system_fonts: self.system_fonts,
            version: AtomicU32::new(fonts.len() as u32),
            fonts: Mutex::new(fonts),
        }
    }

    pub(crate) fn emoji_family(&self) -> Option<Arc<str>> {
        self.lock().iter().find(|font| font.drawable && font.has_colour).map(|font| font.family.clone())
    }

    pub(crate) fn range(&self, from: usize, to: usize) -> Vec<RegisteredFont> {
        self.lock()[from..to].to_vec()
    }

    pub(crate) fn push_registered(&self, font: RegisteredFont) {
        let mut fonts = self.lock();
        if fonts.iter().any(|existing| existing.hash == font.hash) {
            return;
        }
        fonts.push(font);
        self.version.store(fonts.len() as u32, Ordering::Release);
    }

    pub(crate) fn svg_font_mgr(&self, svg_bytes: &[u8]) -> FontMgr {
        let mut set = FontSet::new(self.system_fonts);
        set.sync(self, self.version());
        set.svg_font_mgr_for(svg_bytes)
    }

    fn lock(&self) -> MutexGuard<'_, Vec<RegisteredFont>> {
        self.fonts.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TextOutline {
    pub contours: Vec<Vec<[f32; 2]>>,
    pub glyph_ends: Vec<usize>,
    pub glyph_starts: Vec<usize>,
    pub glyph_origins: Vec<[f32; 2]>,
    pub advance: f32,
}

impl TextOutline {
    pub fn glyph(&self, index: usize) -> &[Vec<[f32; 2]>] {
        let from = index.checked_sub(1).map_or(0, |before| self.glyph_ends[before]);
        &self.contours[from..self.glyph_ends[index]]
    }
}

const CURVE_STEPS: u32 = 8;
const OUTLINE_EM: f32 = 1000.0;
const OUTLINE_FAMILY: &str = "outlined";

impl FontRegistry {
    pub(crate) fn face_for(&self, version: u32, family: &str, style: FontStyle, character: char) -> Option<Typeface> {
        let (weight, slant) = (*style.weight() as f32, style.slant());
        let registered = self.range(0, version as usize);
        let bundled = bundled_faces();
        let draws = |face: &Typeface| face.unichar_to_glyph(character as Unichar) != 0;
        let named = |family: &str| -> Vec<Typeface> {
            registered
                .iter()
                .map(|font| (&font.family, &font.typeface))
                .chain(bundled.iter().map(|(name, face)| (name, face)))
                .filter(|(name, _)| name.eq_ignore_ascii_case(family))
                .map(|(_, face)| face.clone())
                .collect()
        };
        let own = named(family);
        let installed = self.system_fonts.then(system_font_mgr);
        let system = installed.as_ref().filter(|_| own.is_empty());
        let system = system.and_then(|manager| manager.match_family_style(family, style));
        // why: Skia's system manager answers an unknown name with a substitute family.
        let system = system.filter(|face| face.family_name().eq_ignore_ascii_case(family));
        if own.is_empty() && system.is_none() && !is_generic(family) {
            warn_of_missing_family(family);
        }
        let drawn = |faces: Vec<Typeface>| closest_face(faces.into_iter().filter(draws).collect(), weight, slant);
        drawn(own)
            .or_else(|| system.filter(draws))
            .or_else(|| drawn(named(DEFAULT_FONT_FAMILY)))
            .or_else(|| {
                registered
                    .iter()
                    .map(|font| &font.typeface)
                    .chain(bundled.iter().map(|(_, face)| face))
                    .find(|face| draws(face))
                    .cloned()
            })
            .or_else(|| installed?.match_family_style_character(family, style, &[], character as Unichar))
    }

    pub fn text_outline(&self, text: &str, family: &str, weight: u16, size: f32) -> Result<TextOutline, String> {
        let face = self.outline_face(family, weight)?;
        let missing = |c: &char| !is_invisible(*c) && face.unichar_to_glyph(*c as Unichar) == 0;
        if let Some(character) = text.chars().find(missing) {
            return Err(format!("no glyph for {character:?} in {family}: the font must have every character"));
        }
        let mut paragraph = outline_paragraph(&face, text);
        paragraph.layout(NATURAL_WIDTH);
        let baseline = paragraph.alphabetic_baseline();
        let font = Font::from_typeface(face, OUTLINE_EM);
        let scale = size / OUTLINE_EM;
        let mut outline = TextOutline {
            contours: Vec::new(),
            glyph_ends: Vec::new(),
            glyph_starts: Vec::new(),
            glyph_origins: Vec::new(),
            advance: 0.0,
        };
        let drawn = |start: usize| text[start..].chars().next().filter(|c| !c.is_whitespace() && !is_invisible(*c));
        let holds_pictures = has_colour_glyphs(&font.typeface());
        let mut picture = None;
        paragraph.visit(|_, run| {
            let Some(run) = run else {
                return;
            };
            let origin = run.origin();
            for ((&glyph, &position), &start) in run.glyphs().iter().zip(run.positions()).zip(run.utf8_starts()) {
                let path = font.get_path(glyph).filter(|path| !path.is_empty());
                match &path {
                    Some(path) => flatten(path, scale, &mut outline.contours),
                    None if holds_pictures && picture.is_none() => picture = drawn(start as usize),
                    None => {}
                }
                let pen = Point::new(origin.x + position.x, origin.y + position.y - baseline);
                outline.glyph_origins.push(place(pen, scale));
                outline.glyph_ends.push(outline.contours.len());
                outline.glyph_starts.push(start as usize);
            }
        });
        if let Some(character) = picture {
            return Err(format!(
                "{character:?} has no outline: {family} holds colour pictures. Draw it with <Text>, or put it on a <Sprite3D> with svgTexture"
            ));
        }
        outline.advance = paragraph.max_intrinsic_width() * scale;
        Ok(outline)
    }

    fn outline_face(&self, family: &str, weight: u16) -> Result<Typeface, String> {
        let mut faces: Vec<Typeface> = self
            .lock()
            .iter()
            .filter(|font| font.family.eq_ignore_ascii_case(family))
            .map(|font| font.typeface.clone())
            .collect();
        if !faces.is_empty() {
            let bundled = bundled_faces().iter().filter(|(name, _)| name.eq_ignore_ascii_case(family));
            faces.extend(bundled.map(|(_, face)| face.clone()));
            return closest_face(faces, f32::from(weight), Slant::Upright)
                .ok_or_else(|| format!("{family} has no usable face"));
        }
        bundled_upright_face(family, weight)
            .ok_or_else(|| format!("no font named {family}: register it, or use {DEFAULT_FONT_FAMILY}"))
    }
}

fn outline_paragraph(face: &Typeface, text: &str) -> Paragraph {
    let mut provider = TypefaceFontProvider::new();
    provider.register_typeface(face.clone(), Some(OUTLINE_FAMILY));
    let mut fonts = FontCollection::new();
    fonts.set_asset_font_manager(Some(provider.into()));
    fonts.disable_font_fallback();
    let mut style = ParagraphStyle::new();
    style.set_fake_missing_font_styles(false);
    let mut letters = TextStyle::new();
    letters.set_font_size(OUTLINE_EM);
    letters.set_font_families(&[OUTLINE_FAMILY]);
    letters.set_font_style(face.font_style());
    let mut builder = ParagraphBuilder::new(&style, fonts);
    builder.push_style(&letters);
    builder.add_text(text);
    builder.build()
}

fn is_generic(family: &str) -> bool {
    matches!(family.to_ascii_lowercase().as_str(), "" | "sans-serif" | "serif" | "monospace")
}

fn warn_of_missing_family(family: &str) {
    static WARNED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    let mut warned = WARNED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if warned.insert(family.to_ascii_lowercase()) {
        eprintln!("warning: font family \"{family}\" is not registered; using {DEFAULT_FONT_FAMILY}");
    }
}

fn closest_face(faces: Vec<Typeface>, weight: f32, slant: Slant) -> Option<Typeface> {
    let ranked = faces.into_iter().map(|face| {
        let axis = weight_axis(&face);
        let nearest = match axis {
            Some((lightest, heaviest)) => weight.clamp(lightest, heaviest),
            None => *face.font_style().weight() as f32,
        };
        (face, axis.is_some(), nearest)
    });
    let (face, variable, nearest) = ranked.min_by(|(a, _, at), (b, _, bt)| {
        let is_upright = |face: &Typeface| face.font_style().slant() == Slant::Upright;
        let leans_wrong = |face: &Typeface| is_upright(face) != (slant == Slant::Upright);
        leans_wrong(a).cmp(&leans_wrong(b)).then_with(|| {
            let (a, b) = (css_weight_distance(weight, *at), css_weight_distance(weight, *bt));
            a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
        })
    })?;
    if !variable {
        return Some(face);
    }
    let coordinates = [variation_position::Coordinate { axis: WGHT, value: nearest }];
    let arguments = FontArguments::new().set_variation_design_position(VariationPosition { coordinates: &coordinates });
    face.clone_with_arguments(&arguments)
}

fn weight_axis(face: &Typeface) -> Option<(f32, f32)> {
    let axes = face.variation_design_parameters()?;
    axes.iter().find(|axis| axis.tag == WGHT).map(|axis| (axis.min, axis.max))
}

// why: CSS font matching looks from 400-500 up to 500 first, below 400 for lighter faces first, above 500 for heavier.
fn css_weight_distance(wanted: f32, weight: f32) -> (u8, f32) {
    let distance = (wanted - weight).abs();
    let preferred = match wanted {
        w if w < 400.0 => weight <= wanted,
        w if w > 500.0 => weight >= wanted,
        _ => (wanted..=500.0).contains(&weight),
    };
    match (preferred, wanted) {
        (true, _) => (0, distance),
        (false, w) if (400.0..=500.0).contains(&w) && weight > 500.0 => (2, distance),
        _ => (1, distance),
    }
}

fn flatten(path: &Path, scale: f32, contours: &mut Vec<Vec<[f32; 2]>>) {
    let mut current: Vec<[f32; 2]> = Vec::new();
    let mut start = [0.0f32; 2];
    let mut last = [0.0f32; 2];
    for record in path.iter() {
        let points = record.points();
        match record.verb() {
            PathVerb::Move => {
                finish_contour(&mut current, contours);
                start = place(points[0], scale);
                last = start;
                current.push(start);
            }
            PathVerb::Line => {
                last = place(points[1], scale);
                current.push(last);
            }
            PathVerb::Quad => {
                let (control, end) = (place(points[1], scale), place(points[2], scale));
                for step in 1..=CURVE_STEPS {
                    let t = step as f32 / CURVE_STEPS as f32;
                    let u = 1.0 - t;
                    current.push(blend(&[(u * u, last), (2.0 * u * t, control), (t * t, end)]));
                }
                last = end;
            }
            PathVerb::Conic => {
                let (control, end) = (place(points[1], scale), place(points[2], scale));
                let weight = record.conic_weight();
                for step in 1..=CURVE_STEPS {
                    let t = step as f32 / CURVE_STEPS as f32;
                    let u = 1.0 - t;
                    let w0 = u * u;
                    let w1 = 2.0 * weight * u * t;
                    let w2 = t * t;
                    let denom = w0 + w1 + w2;
                    let inv = if denom > 0.0 { 1.0 / denom } else { 1.0 };
                    current.push(blend(&[(w0 * inv, last), (w1 * inv, control), (w2 * inv, end)]));
                }
                last = end;
            }
            PathVerb::Cubic => {
                let (first, second, end) = (place(points[1], scale), place(points[2], scale), place(points[3], scale));
                for step in 1..=CURVE_STEPS {
                    let t = step as f32 / CURVE_STEPS as f32;
                    let u = 1.0 - t;
                    current.push(blend(&[
                        (u * u * u, last),
                        (3.0 * u * u * t, first),
                        (3.0 * u * t * t, second),
                        (t * t * t, end),
                    ]));
                }
                last = end;
            }
            PathVerb::Close => {
                finish_contour(&mut current, contours);
                last = start;
            }
        }
    }
    finish_contour(&mut current, contours);
}

fn finish_contour(current: &mut Vec<[f32; 2]>, contours: &mut Vec<Vec<[f32; 2]>>) {
    if current.len() >= 2 {
        contours.push(std::mem::take(current));
    } else {
        current.clear();
    }
}

fn place(point: Point, scale: f32) -> [f32; 2] {
    [point.x * scale, -point.y * scale]
}

fn blend(terms: &[(f32, [f32; 2])]) -> [f32; 2] {
    terms.iter().fold([0.0f32; 2], |sum, (weight, point)| [sum[0] + weight * point[0], sum[1] + weight * point[1]])
}

pub(crate) struct Resolved {
    pub(crate) families: Vec<Arc<str>>,
    pub(crate) emoji: Option<Vec<Arc<str>>>,
    pub(crate) unknown: Vec<Arc<str>>,
}

enum Entry {
    Found(Arc<str>),
    Missing(Arc<str>),
}

pub(crate) struct FontSet {
    collection: OnceCell<FontCollection>,
    version: u32,
    registered: Vec<Arc<str>>,
    faces: Vec<(Arc<str>, Typeface)>,
    bundled: &'static [(Arc<str>, Typeface)],
    weight_axis: Vec<(Arc<str>, Weight)>,
    colour: Vec<Arc<str>>,
    system: bool,
    inter: Arc<str>,
    mono: Arc<str>,
    serif: Arc<str>,
    resolved: RefCell<HashMap<String, Arc<Resolved>>>,
    // why: Skia's FontMgr is neither Send nor Sync, so each FontSet makes its own system manager.
    system_fallback: OnceCell<FontMgr>,
    fallback: OnceCell<FontCollection>,
    svg_mgr: OnceCell<FontMgr>,
    covered: RefCell<HashMap<char, bool>>,
}

impl FontSet {
    pub(crate) fn new(system: bool) -> Self {
        Self {
            collection: OnceCell::new(),
            version: 0,
            registered: Vec::new(),
            faces: Vec::new(),
            bundled: bundled_faces(),
            weight_axis: Vec::new(),
            colour: Vec::new(),
            system,
            inter: Arc::from(DEFAULT_FONT_FAMILY),
            mono: Arc::from(MONOSPACE_FONT_FAMILY),
            serif: Arc::from(SERIF_FONT_FAMILY),
            resolved: RefCell::new(HashMap::new()),
            system_fallback: OnceCell::new(),
            fallback: OnceCell::new(),
            svg_mgr: OnceCell::new(),
            covered: RefCell::new(HashMap::new()),
        }
    }

    pub(crate) fn collection(&self) -> &FontCollection {
        self.collection.get_or_init(|| {
            let installed = self.system.then(|| self.system_fallback.get_or_init(system_font_mgr));
            collection(&provider(&self.faces, self.bundled), installed)
        })
    }

    pub(crate) fn svg_font_mgr_for(&self, svg_bytes: &[u8]) -> FontMgr {
        if !self.system {
            return self.svg_mgr.get_or_init(|| FontMgr::from(self.svg_provider())).clone();
        }
        let mut prov = self.svg_provider();
        if let Ok(text) = std::str::from_utf8(svg_bytes) {
            let families = svg_font_families(text);
            let missing: Vec<&str> = families
                .iter()
                .map(String::as_str)
                .filter(|family| {
                    !self.faces.iter().any(|(name, _)| name.eq_ignore_ascii_case(family))
                        && !self.bundled.iter().any(|(name, _)| name.eq_ignore_ascii_case(family))
                })
                .collect();
            if !missing.is_empty() {
                let installed = self.system_fallback.get_or_init(system_font_mgr);
                for family in missing {
                    let mut set = installed.match_family(family);
                    for index in 0..set.count() {
                        if let Some(face) = set.new_typeface(index) {
                            prov.register_typeface(face, Some(family));
                        }
                    }
                }
            }
        }
        FontMgr::from(prov)
    }

    pub(crate) fn emoji_family(&self) -> Option<&str> {
        self.colour.first().map(|family| &**family)
    }

    fn svg_provider(&self) -> TypefaceFontProvider {
        svg_provider_for(&self.faces, self.bundled)
    }

    pub(crate) fn fallback_collection(&self) -> &FontCollection {
        self.fallback.get_or_init(|| {
            let system = self.system_fallback.get_or_init(system_font_mgr);
            collection(&provider(&self.faces, self.bundled), Some(system))
        })
    }

    pub(crate) fn uncovered_char(&self, text: &str) -> Option<char> {
        if self.system || text.is_ascii() {
            return None;
        }
        text.chars().find(|&c| !is_ignorable(c) && !self.covers(c))
    }

    pub(crate) fn system_draws(&self, c: char) -> bool {
        let system = self.system_fallback.get_or_init(system_font_mgr);
        system.match_family_style_character(DEFAULT_FONT_FAMILY, FontStyle::normal(), &[], c as Unichar).is_some()
    }

    fn covers(&self, c: char) -> bool {
        let cached = self.covered.borrow().get(&c).copied();
        if let Some(covers) = cached {
            return covers;
        }
        let covers = self.faces.iter().chain(self.bundled).any(|(_, face)| face.unichar_to_glyph(c as Unichar) != 0);
        self.covered.borrow_mut().insert(c, covers);
        covers
    }

    pub(crate) fn sync(&mut self, registry: &FontRegistry, version: u32) -> bool {
        if version == self.version {
            return false;
        }
        if version < self.version {
            *self = Self::new(self.system);
        }
        for font in registry.range(self.version as usize, version as usize).into_iter().filter(|font| font.drawable) {
            let typeface = font.typeface;
            let name = match self.registered.iter().find(|name| name.eq_ignore_ascii_case(&font.family)) {
                Some(name) => name.clone(),
                None => {
                    self.registered.push(font.family.clone());
                    font.family.clone()
                }
            };
            if weight_axis(&typeface).is_some() {
                self.weight_axis.push((name.clone(), typeface.font_style().weight()));
            }
            if font.has_colour {
                push_unique(&mut self.colour, &name);
            }
            self.faces.push((name, typeface));
        }
        self.version = version;
        self.resolved.get_mut().clear();
        self.collection.take();
        self.fallback.take();
        self.svg_mgr.take();
        self.covered.get_mut().clear();
        true
    }

    pub(crate) fn variable_face_weight(&self, families: &[Arc<str>]) -> Option<Weight> {
        let first = families.first()?;
        self.weight_axis.iter().find(|(name, _)| name == first).map(|(_, weight)| *weight)
    }

    pub(crate) fn resolved(&self, requested: Option<&str>) -> Arc<Resolved> {
        let key = requested.unwrap_or("");
        let hit = self.resolved.borrow().get(key).cloned();
        if let Some(hit) = hit {
            return hit;
        }
        let resolved = Arc::new(self.resolve_list(key));
        self.resolved.borrow_mut().insert(key.to_owned(), resolved.clone());
        resolved
    }

    fn resolve_list(&self, text: &str) -> Resolved {
        let mut entries = Vec::new();
        for_each_font_family(text, |family| {
            entries.push(match family {
                FamilyName::Named(name) => match self.resolve(name) {
                    Some(found) => Entry::Found(found),
                    None => Entry::Missing(Arc::from(name)),
                },
                FamilyName::Monospace => Entry::Found(self.mono.clone()),
                FamilyName::Serif => Entry::Found(self.serif.clone()),
                _ => Entry::Found(self.inter.clone()),
            });
        });
        let resolves = |entry: &Entry| matches!(entry, Entry::Found(_));
        let mut families = Vec::new();
        let mut unknown = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            match entry {
                Entry::Found(family) => push_unique(&mut families, family),
                Entry::Missing(name) => {
                    if !entries[..index].iter().any(resolves) && !entries[index + 1..].iter().any(resolves) {
                        unknown.push(name.clone());
                    }
                }
            }
        }
        if families.is_empty() {
            push_unique(&mut families, &self.inter);
        }
        let is_colour = |family: &Arc<str>| self.colour.contains(family);
        let plain = self.registered.iter().filter(|family| !is_colour(family));
        let bundled = self.bundled.iter().map(|(family, _)| family);
        for family in plain.chain([&self.inter]).chain(bundled).chain(&self.colour) {
            push_unique(&mut families, family);
        }
        let emoji = (!self.colour.is_empty()).then(|| {
            let mut ordered = Vec::with_capacity(families.len());
            ordered.extend(families.iter().filter(|family| is_colour(family)).cloned());
            ordered.extend(families.iter().filter(|family| !is_colour(family)).cloned());
            ordered
        });
        Resolved { families, emoji, unknown }
    }

    fn resolve(&self, name: &str) -> Option<Arc<str>> {
        if let Some(family) = self.registered.iter().find(|family| family.eq_ignore_ascii_case(name)) {
            return Some(family.clone());
        }
        if let Some((family, _)) = self.bundled.iter().find(|(family, _)| family.eq_ignore_ascii_case(name)) {
            return Some(family.clone());
        }
        if name.eq_ignore_ascii_case(MONOSPACE_FONT_FAMILY) {
            return Some(self.mono.clone());
        }
        if !self.system {
            return None;
        }
        let face = self.system_fallback.get_or_init(system_font_mgr).match_family_style(name, FontStyle::normal())?;
        let family = face.family_name();
        // why: Skia's system manager answers an unknown name with a substitute family.
        if family.eq_ignore_ascii_case(name) { Some(Arc::from(family)) } else { None }
    }
}

pub(crate) const WGHT: FourByteTag = FourByteTag::new(u32::from_be_bytes(*b"wght"));

fn has_colour_glyphs(face: &Typeface) -> bool {
    let colour = [*b"COLR", *b"CBDT", *b"sbix", *b"SVG "].map(u32::from_be_bytes);
    face.read_table_tags().is_some_and(|tags| tags.iter().any(|tag| colour.contains(tag)))
}

fn draws_its_colours(face: &Typeface, has_colour: bool) -> bool {
    const COMMON_EMOJI: [char; 4] = ['\u{1F600}', '\u{2764}', '\u{1F44D}', '\u{2B50}'];
    const SIDE: i32 = 32;
    let Some(glyph) = COMMON_EMOJI
        .iter()
        .filter(|_| has_colour)
        .map(|&c| face.unichar_to_glyph(c as Unichar))
        .find(|&glyph| glyph != 0)
    else {
        return true;
    };
    let Some(mut surface) = raster_n32_premul((2 * SIDE, 2 * SIDE)) else {
        return true;
    };
    let origin = Point::new(SIDE as f32 / 2.0, 1.5 * SIDE as f32);
    let font = Font::from_typeface(face.clone(), SIDE as f32);
    surface.canvas().draw_glyphs_at(&[glyph], [Point::default()].as_slice(), origin, &font, &Paint::default());
    surface
        .peek_pixels()
        .and_then(|pixels| pixels.bytes().map(|bytes| bytes.iter().any(|&byte| byte != 0)))
        .unwrap_or(true)
}

fn is_ignorable(c: char) -> bool {
    c.is_control() || is_invisible(c) || c == OBJECT_REPLACEMENT
}

const OBJECT_REPLACEMENT: char = '\u{FFFC}';

// why: Unicode's Default_Ignorable_Code_Point characters and line separators draw nothing, so fonts rarely have them.
fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{AD}' | '\u{34F}' | '\u{61C}' | '\u{180B}'..='\u{180F}' | '\u{200B}'..='\u{200F}'
        | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}'
        | '\u{E0000}'..='\u{E0FFF}')
}

fn svg_font_families(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(pos) = rest.find("font-family") {
        rest = &rest[pos + "font-family".len()..];
        let trimmed = rest.trim_start();
        let value = if let Some(after_eq) = trimmed.strip_prefix('=') {
            let after_eq = after_eq.trim_start();
            let Some(quote) = after_eq.chars().next().filter(|c| *c == '"' || *c == '\'') else {
                continue;
            };
            let after_quote = &after_eq[1..];
            let Some(end) = after_quote.find(quote) else {
                continue;
            };
            rest = &after_quote[end + 1..];
            &after_quote[..end]
        } else if let Some(after_colon) = trimmed.strip_prefix(':') {
            let end = after_colon.find([';', '"', '\'', '}', '<']).unwrap_or(after_colon.len());
            rest = &after_colon[end..];
            &after_colon[..end]
        } else {
            continue;
        };
        for_each_font_family(value, |family| {
            if let FamilyName::Named(name) = family
                && !out.iter().any(|known: &String| known.eq_ignore_ascii_case(name))
            {
                out.push(name.to_owned());
            }
        });
    }
    out
}

fn push_unique(families: &mut Vec<Arc<str>>, family: &Arc<str>) {
    if !families.contains(family) {
        families.push(family.clone());
    }
}

#[cfg(not(target_os = "android"))]
fn system_font_mgr() -> FontMgr {
    FontMgr::new()
}

#[cfg(target_os = "android")]
fn system_font_mgr() -> FontMgr {
    let mgr = FontMgr::new();
    if mgr.match_family_style_character("", FontStyle::normal(), &[], 'A' as Unichar).is_some() {
        return mgr;
    }
    let mut provider = TypefaceFontProvider::new();
    for (family, path) in android_system_fonts() {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        if let Some(face) = mgr.new_from_data(Data::new_copy(&bytes), None) {
            provider.register_typeface(face, family.as_deref());
        }
    }
    FontMgr::from(provider)
}

#[cfg(any(target_os = "android", test))]
fn android_font_dirs(prefix: Option<&std::ffi::OsStr>, home: Option<&std::ffi::OsStr>) -> Vec<std::path::PathBuf> {
    let mut dirs = vec![
        std::path::PathBuf::from("/system/fonts"),
        std::path::PathBuf::from("/product/fonts"),
        std::path::PathBuf::from("/system_ext/fonts"),
        std::path::PathBuf::from("/data/fonts/files"),
    ];
    if let Some(prefix) = prefix.filter(|p| !p.is_empty()) {
        dirs.push(std::path::PathBuf::from(prefix).join("share/fonts"));
    }
    if let Some(home) = home.filter(|h| !h.is_empty()) {
        dirs.push(std::path::PathBuf::from(home).join(".local/share/fonts"));
    }
    dirs
}

#[cfg(any(target_os = "android", test))]
fn parse_android_fonts_xml(xml: &str, dirs: &[std::path::PathBuf]) -> Vec<(Option<String>, std::path::PathBuf)> {
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return Vec::new();
    };
    let resolve = |file: &str| -> Option<std::path::PathBuf> {
        let name = file.trim();
        if name.is_empty() {
            return None;
        }
        let candidate = std::path::Path::new(name);
        if candidate.is_absolute() {
            return candidate.is_file().then(|| candidate.to_path_buf());
        }
        dirs.iter().map(|dir| dir.join(name)).find(|path| path.is_file())
    };
    let mut family_paths: HashMap<String, Vec<std::path::PathBuf>> = HashMap::new();
    let mut entries = Vec::new();
    for node in doc.descendants().filter(|node| node.has_tag_name("family")) {
        let name = node.attribute("name").map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        for child in node.children().filter(|child| child.has_tag_name("font")) {
            let Some(file) = child.text() else {
                continue;
            };
            let Some(path) = resolve(file) else {
                continue;
            };
            if let Some(family) = &name {
                family_paths.entry(family.clone()).or_default().push(path.clone());
            }
            entries.push((name.clone(), path));
        }
    }
    for alias in doc.descendants().filter(|node| node.has_tag_name("alias")) {
        let Some(name) = alias.attribute("name").map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(target) = alias.attribute("to").map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        if let Some(paths) = family_paths.get(target) {
            for path in paths {
                entries.push((Some(name.to_owned()), path.clone()));
            }
        }
    }
    entries
}

#[cfg(target_os = "android")]
fn android_system_fonts() -> &'static [(Option<String>, std::path::PathBuf)] {
    static FONTS: std::sync::OnceLock<Vec<(Option<String>, std::path::PathBuf)>> = std::sync::OnceLock::new();
    FONTS.get_or_init(|| {
        let dirs = android_font_dirs(std::env::var_os("PREFIX").as_deref(), std::env::var_os("HOME").as_deref());
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for xml_path in ["/system/etc/fonts.xml", "/system/etc/font_fallback.xml"] {
            if let Ok(xml) = std::fs::read_to_string(xml_path) {
                for (family, path) in parse_android_fonts_xml(&xml, &dirs) {
                    if seen.insert((family.clone(), path.clone())) {
                        out.push((family, path));
                    }
                }
            }
        }
        for dir in &dirs {
            let Ok(read_dir) = std::fs::read_dir(dir) else {
                continue;
            };
            for path in read_dir.filter_map(Result::ok).map(|entry| entry.path()) {
                let is_font = path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("ttf")
                        || ext.eq_ignore_ascii_case("otf")
                        || ext.eq_ignore_ascii_case("ttc")
                });
                if is_font && seen.insert((None, path.clone())) {
                    out.push((None, path));
                }
            }
        }
        out
    })
}

fn bundled_faces() -> &'static [(Arc<str>, Typeface)] {
    static FACES: std::sync::OnceLock<Vec<(Arc<str>, Typeface)>> = std::sync::OnceLock::new();
    FACES.get_or_init(|| {
        let manager = FontMgr::new();
        BUNDLED
            .into_iter()
            .map(|(family, bytes)| {
                let face = manager.new_from_bytes(bytes, None).expect("bundled face is a valid font");
                (Arc::from(family), face)
            })
            .collect()
    })
}

fn bundled_upright_face(family: &str, weight: u16) -> Option<Typeface> {
    let mut upright: Vec<(i32, Typeface)> = bundled_faces()
        .iter()
        .filter(|(name, face)| name.eq_ignore_ascii_case(family) && face.font_style().slant() == Slant::Upright)
        .map(|(_, face)| (*face.font_style().weight(), face.clone()))
        .collect();
    upright.sort_by_key(|(face_weight, _)| *face_weight);
    let lightest = upright.first()?.1.clone();
    Some(
        upright
            .into_iter()
            .rev()
            .find(|(face_weight, _)| *face_weight <= i32::from(weight))
            .map_or(lightest, |(_, face)| face),
    )
}

fn svg_provider_for(faces: &[(Arc<str>, Typeface)], bundled: &[(Arc<str>, Typeface)]) -> TypefaceFontProvider {
    let mut prov = provider(faces, bundled);
    for (alias, target) in [
        ("", DEFAULT_FONT_FAMILY),
        ("sans-serif", DEFAULT_FONT_FAMILY),
        ("monospace", MONOSPACE_FONT_FAMILY),
        ("serif", SERIF_FONT_FAMILY),
    ] {
        for (family, typeface) in bundled {
            if family.eq_ignore_ascii_case(target) {
                prov.register_typeface(typeface.clone(), Some(alias));
            }
        }
    }
    prov
}

fn provider(faces: &[(Arc<str>, Typeface)], bundled: &[(Arc<str>, Typeface)]) -> TypefaceFontProvider {
    let mut provider = TypefaceFontProvider::new();
    // why: Skia keeps the first face among equal matches, so registered faces must precede the bundled ones they replace.
    for (family, typeface) in faces.iter().chain(bundled) {
        provider.register_typeface(typeface.clone(), Some(&**family));
    }
    provider
}

fn collection(provider: &TypefaceFontProvider, installed: Option<&FontMgr>) -> FontCollection {
    let mut fonts = FontCollection::new();
    if let Some(installed) = installed {
        fonts.set_asset_font_manager(FontMgr::from(provider.clone()));
        fonts.set_default_font_manager(installed.clone(), Some(DEFAULT_FONT_FAMILY));
    } else {
        fonts.set_default_font_manager(FontMgr::from(provider.clone()), Some(DEFAULT_FONT_FAMILY));
    }
    // why: Skia's paragraph cache keys on the whole paragraph, and animated frames rarely repeat one.
    fonts.paragraph_cache_mut().turn_on(false);
    fonts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_faces_are_parsed_once_and_shared() {
        let ids = |faces: &[(Arc<str>, Typeface)]| faces.iter().map(|(_, face)| face.unique_id()).collect::<Vec<_>>();
        assert_eq!(ids(bundled_faces()), ids(bundled_faces()));
    }

    #[test]
    fn font_sets_synced_to_one_registry_share_its_registered_typeface() {
        let registry = FontRegistry::new(false);
        registry
            .register(include_bytes!("../../supermotion/tests/fixtures/fonts/Custom.ttf"))
            .expect("Custom is a font");
        let mut first = FontSet::new(false);
        let mut second = FontSet::new(false);
        first.sync(&registry, 1);
        second.sync(&registry, 1);
        assert_eq!(first.faces[0].1.unique_id(), second.faces[0].1.unique_id());
    }

    #[test]
    fn a_letter_gets_the_named_family_then_the_default_one() {
        let registry = FontRegistry::new(false);
        let family = |version, name, letter| {
            registry.face_for(version, name, FontStyle::bold(), letter).map(|face| face.family_name())
        };
        assert_eq!(family(0, "space grotesk", 'a').as_deref(), Some("Space Grotesk"));
        assert_eq!(family(0, "Custom", 'a').as_deref(), Some(DEFAULT_FONT_FAMILY));
        let bytes = include_bytes!("../../supermotion/tests/fixtures/fonts/Custom.ttf");
        registry.register(bytes).expect("Custom is a font");
        assert_ne!(family(1, "Custom", 'a').as_deref(), Some(DEFAULT_FONT_FAMILY));
        assert_eq!(family(1, "Inter", '\u{10FFFE}'), None);
    }

    #[test]
    fn a_font_set_taken_back_to_an_earlier_version_keeps_its_system_fonts() {
        let registry = FontRegistry::new(true);
        registry
            .register(include_bytes!("../../supermotion/tests/fixtures/fonts/Custom.ttf"))
            .expect("Custom is a font");
        let mut set = FontSet::new(true);
        set.sync(&registry, 1);
        set.sync(&registry, 0);
        assert!(set.faces.is_empty());
        assert!(set.registered.is_empty());
        assert!(set.system);
        set.sync(&registry, 1);
        assert_eq!(set.faces.len(), 1);
        assert!(set.system);
    }

    #[test]
    fn font_set_defers_system_font_manager_until_lookup() {
        let set = FontSet::new(true);
        assert!(set.system_fallback.get().is_none());
        assert!(set.collection.get().is_none());
        assert_eq!(&*set.resolved(Some("Inter")).families[0], DEFAULT_FONT_FAMILY);
        assert!(set.system_fallback.get().is_none());
        let _ = set.collection();
        assert!(set.system_fallback.get().is_some());
    }

    #[test]
    fn flatten_evaluates_conic_curves_with_their_weight() {
        let mut builder = skia_safe::PathBuilder::new();
        builder.move_to((1.0, 0.0));
        builder.conic_to((1.0, 1.0), (0.0, 1.0), std::f32::consts::FRAC_1_SQRT_2);
        let path = builder.detach();
        let mut contours = Vec::new();
        flatten(&path, 1.0, &mut contours);
        assert_eq!(contours.len(), 1);
        let mid = contours[0][CURVE_STEPS as usize / 2];
        let radius_sq = mid[0] * mid[0] + mid[1] * mid[1];
        assert!((radius_sq - 1.0).abs() < 1e-4, "midpoint {mid:?} should lie on unit circle, r^2={radius_sq}");
    }

    #[test]
    fn latin_text_builds_no_fallback_collection() {
        use crate::text::{ParagraphSpec, paragraph_from_spec};
        use nsh_core::{AttributedText, ResolvedTextStyle};
        let registry = FontRegistry::new(false);
        let mut set = FontSet::new(false);
        set.sync(&registry, 0);
        let mut text = AttributedText::default();
        text.push("Café – naïve", ResolvedTextStyle::default());
        assert_eq!(set.uncovered_char("Café – naïve"), None);
        let _paragraph = paragraph_from_spec(&set, &ParagraphSpec::from_attributed(&text));
        assert!(set.fallback.get().is_none());
        assert!(set.system_fallback.get().is_none());
    }

    #[test]
    fn the_first_character_no_face_draws_is_named_and_joiners_are_not() {
        let registry = FontRegistry::new(false);
        let mut set = FontSet::new(false);
        set.sync(&registry, 0);
        assert_eq!(set.uncovered_char("ok 漢 😀"), Some('漢'));
        assert_eq!(set.uncovered_char("a\u{200D}\u{FE0F}\u{FFFC}é"), None);
        assert_eq!(set.uncovered_char("co\u{AD}operate\u{200E}\u{2028}\u{2060}"), None);
    }

    #[test]
    fn the_bundled_art_families_resolve_by_name_and_serif_takes_newsreader() {
        let set = FontSet::new(false);
        for (requested, family) in [
            ("Newsreader", "Newsreader"),
            ("serif", "Newsreader"),
            ("Oswald", "Oswald"),
            ("'Space Grotesk'", "Space Grotesk"),
            ("monospace", "JetBrains Mono"),
            ("sans-serif", "Inter"),
        ] {
            let resolved = set.resolved(Some(requested));
            assert_eq!(&*resolved.families[0], family, "{requested}");
            assert!(resolved.unknown.is_empty(), "{requested}");
        }
    }

    #[test]
    fn the_registry_draws_with_every_bundled_family() {
        let faces = bundled_faces();
        let families: Vec<&str> = faces.iter().map(|(family, _)| &**family).collect();
        for family in ["Inter", "Newsreader", "Oswald", "Space Grotesk"] {
            assert!(families.contains(&family), "{family}");
        }
        let registry = FontRegistry::new(false);
        assert!(registry.draws('⟨'), "Newsreader draws it and Inter does not");
        assert!(registry.draws('Ҟ'), "Oswald draws it and Inter does not");
        assert_eq!(FontSet::new(false).uncovered_char("⟨ Ҟ"), None);
    }

    #[test]
    fn system_fonts_never_need_the_fallback() {
        assert_eq!(FontSet::new(true).uncovered_char("漢"), None);
    }

    #[test]
    fn a_registered_font_that_draws_a_character_stops_its_fallback() {
        use crate::text::{ParagraphSpec, paragraph_from_spec};
        use nsh_core::{AttributedText, ResolvedTextStyle};
        let registry = FontRegistry::new(false);
        let mut set = FontSet::new(false);
        set.sync(&registry, 0);
        let mut text = AttributedText::default();
        text.push("漢", ResolvedTextStyle::default());
        let spec = ParagraphSpec::from_attributed(&text);
        let _paragraph = paragraph_from_spec(&set, &spec);
        assert!(set.fallback.get().is_some(), "Inter draws none of it, so the fallback is built");
        registry
            .register(include_bytes!("../../supermotion/tests/fixtures/fonts/Custom.ttf"))
            .expect("Custom is a font");
        set.sync(&registry, 1);
        assert_eq!(set.uncovered_char("漢"), None);
        let _paragraph = paragraph_from_spec(&set, &spec);
        assert!(set.fallback.get().is_none(), "Custom draws it, so no fallback is built");
    }
    fn width_of(set: &FontSet, family: &str, text: &str) -> f32 {
        use crate::text::{ParagraphSpec, paragraph_from_spec};
        use nsh_core::{AttributedText, FontFamily, ResolvedTextStyle};
        let mut attributed = AttributedText::default();
        attributed.push(text, ResolvedTextStyle { font_family: Some(FontFamily::new(family)), ..Default::default() });
        let mut paragraph = paragraph_from_spec(set, &ParagraphSpec::from_attributed(&attributed));
        paragraph.layout(10_000.0);
        paragraph.max_intrinsic_width()
    }

    #[test]
    fn monospace_resolves_to_the_bundled_jetbrains_mono_and_sans_serif_to_inter() {
        let set = FontSet::new(false);
        for generic in ["monospace", "ui-monospace", "'JetBrains Mono'"] {
            assert_eq!(&*set.resolved(Some(generic)).families[0], MONOSPACE_FONT_FAMILY, "{generic}");
        }
        assert_eq!(&*set.resolved(Some("sans-serif")).families[0], DEFAULT_FONT_FAMILY);
        assert_eq!(&*set.resolved(None).families[0], DEFAULT_FONT_FAMILY);
    }

    #[test]
    fn monospace_text_lays_out_with_equal_advances() {
        let set = FontSet::new(false);
        let (narrow, wide) = (width_of(&set, "monospace", "iiii"), width_of(&set, "monospace", "WWWW"));
        assert!(narrow > 0.0);
        assert_eq!(narrow, wide);
        assert!(width_of(&set, "Inter", "iiii") < width_of(&set, "Inter", "WWWW"));
    }

    #[test]
    fn jetbrains_mono_outlines_at_both_bundled_weights() {
        let registry = FontRegistry::new(false);
        let regular = registry.text_outline("m", MONOSPACE_FONT_FAMILY, 400, 10.0).expect("regular");
        let bold = registry.text_outline("m", MONOSPACE_FONT_FAMILY, 700, 10.0).expect("bold");
        assert_eq!(regular.advance, bold.advance);
        assert_ne!(regular.contours, bold.contours);
    }

    #[test]
    fn android_fonts_xml_resolves_families_aliases_and_fallback_files() {
        let dir = std::env::temp_dir().join(format!("nsh-android-fonts-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("creates test dir");
        let roboto = dir.join("Roboto-Regular.ttf");
        let noto_emoji = dir.join("NotoColorEmoji.ttf");
        std::fs::write(&roboto, b"ttf").expect("writes roboto");
        std::fs::write(&noto_emoji, b"ttf").expect("writes emoji");

        let xml = r#"<familyset version="23">
            <family name="sans-serif">
                <font weight="400" style="normal">Roboto-Regular.ttf</font>
                <font weight="700" style="normal">Missing-Bold.ttf</font>
            </family>
            <alias name="arial" to="sans-serif" />
            <family>
                <font weight="400" style="normal">NotoColorEmoji.ttf</font>
            </family>
        </familyset>"#;

        let parsed = parse_android_fonts_xml(xml, std::slice::from_ref(&dir));
        assert_eq!(
            parsed,
            vec![
                (Some("sans-serif".to_owned()), roboto.clone()),
                (None, noto_emoji),
                (Some("arial".to_owned()), roboto),
            ]
        );
        let dirs = android_font_dirs(Some(std::ffi::OsStr::new("/data/data/com.termux/files/usr")), None);
        assert!(dirs.contains(&std::path::PathBuf::from("/system/fonts")));
        assert!(dirs.contains(&std::path::PathBuf::from("/data/data/com.termux/files/usr/share/fonts")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn svg_font_mgr_cache_reuses_same_key_and_invalidates_on_register() {
        let registry = FontRegistry::new(false);
        let svg_a = br#"<svg xmlns="http://www.w3.org/2000/svg"><text font-family="Inter">A</text></svg>"#;
        let svg_b = br#"<svg xmlns="http://www.w3.org/2000/svg"><text font-family="Inter">B</text></svg>"#;
        let first = registry.svg_font_mgr_for(svg_a);
        let second = registry.svg_font_mgr_for(svg_b);
        assert_eq!(first.count_families(), second.count_families());
        assert!(
            SVG_FONT_MGR_CACHE.with(|c| c.borrow().iter().any(|((id, ver, _), _)| *id == registry.id && *ver == 0)),
            "SVG font manager should be cached per thread"
        );
        registry.register(include_bytes!("../fonts/Inter-Regular.ttf")).expect("registers font");
        let after = registry.svg_font_mgr_for(svg_a);
        assert!(after.count_families() >= first.count_families());
        assert!(
            SVG_FONT_MGR_CACHE.with(|c| c.borrow().iter().any(|((id, ver, _), _)| *id == registry.id && *ver == 1)),
            "registering a font must advance cache version"
        );
    }
}
