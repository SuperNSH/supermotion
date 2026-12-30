use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError, Weak},
};

use serde_json::Value;
use skia_safe::{
    Data, Font, FontMgr, FontStyle, PaintJoin, Path, PathVerb, Picture, PictureRecorder, Point, Rect, Typeface,
    font_style::Slant,
};

use super::{
    eval::{Cx, unit},
    expression::Scope,
    geometry::{Contour, Geom, Pt, distance, path_geom},
    json::{Object, integer_of, is_set, name_of, number_of, numbers_of, rec_of},
    paint::override_color,
    three::{Mat4, flat, mul4},
    value::{Ease, PathProp, VecProp, expression_of, path_value_of, prop_of, prop_or},
};
use crate::{
    emoji,
    fonts::{FontRegistry, FontSet},
    text::{NATURAL_WIDTH, ParagraphSpec, RunStyle, TextRun, TextStroke, paragraph_from_spec},
};

thread_local! {
    static FONT_SET_CACHE: RefCell<Vec<(Weak<FontRegistry>, FontSet)>> = const { RefCell::new(Vec::new()) };
}

fn with_cached_font_set<R>(registry: &Arc<FontRegistry>, f: impl FnOnce(&FontSet) -> R) -> R {
    FONT_SET_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.retain(|(weak, _)| weak.strong_count() > 0);
        if let Some(pos) =
            cache.iter().position(|(weak, _)| weak.upgrade().is_some_and(|held| Arc::ptr_eq(&held, registry)))
        {
            let entry = cache.remove(pos);
            cache.push(entry);
        } else {
            if cache.len() >= 8 {
                cache.remove(0);
            }
            cache.push((Arc::downgrade(registry), FontSet::new(registry.system_fonts())));
        }
        let font_set = &mut cache.last_mut().expect("cached font set").1;
        font_set.sync(registry, registry.version());
        f(font_set)
    })
}

const CHAR_UNITS: f64 = 100.0;
const LINE_HEIGHT: f64 = 1.2;
const CAP_HEIGHT: f64 = 0.714;
const OUTLINE_SIZE: f32 = 1000.0;
const PATH_STEPS: usize = 64;
const MAX_LETTERS: usize = 100_000;

pub(super) type FontLoader<'a> = &'a dyn Fn(&str) -> Result<Vec<u8>, String>;

#[derive(Clone)]
struct FontFace {
    family: String,
    style_name: String,
    style: FontStyle,
    ascent: Option<f64>,
    embedded: Option<Typeface>,
}

pub(super) struct FontBook {
    faces: HashMap<String, FontFace>,
    glyphs: Mutex<HashMap<GlyphKey, Glyph>>,
    registry: Option<Arc<FontRegistry>>,
    shaper_registry: Option<Arc<FontRegistry>>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct GlyphKey {
    font_version: Option<u32>,
    cluster: String,
    family: String,
    style: String,
}

#[derive(Clone, Copy)]
struct Fonts<'a> {
    book: &'a FontBook,
    version: u32,
}

#[derive(Clone)]
struct Glyph {
    advance: f64,
    outline: Path,
}

fn style_of(name: &str, weight: Option<&Value>) -> FontStyle {
    let name = name.to_ascii_lowercase().replace([' ', '-', '_'], "");
    let named = [
        ("extralight", 200),
        ("ultralight", 200),
        ("semibold", 600),
        ("demibold", 600),
        ("extrabold", 800),
        ("ultrabold", 800),
        ("thin", 100),
        ("light", 300),
        ("medium", 500),
        ("black", 900),
        ("heavy", 900),
        ("bold", 700),
    ];
    let given = weight.and_then(|weight| weight.as_f64().or_else(|| weight.as_str()?.trim().parse().ok()));
    let weight = named.iter().find(|(word, _)| name.contains(word)).map(|(_, weight)| *weight);
    let weight = weight.or(given.map(|weight| weight as i32)).unwrap_or(400);
    let slant = if name.contains("italic") || name.contains("oblique") { Slant::Italic } else { Slant::Upright };
    FontStyle::new(weight.clamp(1, 1000).into(), skia_safe::font_style::Width::NORMAL, slant)
}

fn glyph_outline(raw: &Object, where_: &str) -> Result<Path, String> {
    let mut geom: Geom = Vec::new();
    let groups = raw.get("data").and_then(|data| data.get("shapes")).and_then(Value::as_array);
    for group in groups.into_iter().flatten() {
        for item in group.get("it").and_then(Value::as_array).into_iter().flatten() {
            if item.get("ty").and_then(Value::as_str) == Some("sh")
                && let Some(path) = item.get("ks").and_then(|ks| ks.get("k"))
            {
                geom.extend(path_geom(&path_value_of(path, where_)?, false));
            }
        }
    }
    Ok(super::geometry::to_path(&geom, false))
}

impl FontBook {
    pub(super) fn parse(
        root: &Object,
        registry: Option<Arc<FontRegistry>>,
        load: FontLoader<'_>,
    ) -> Result<Self, String> {
        let mut faces = HashMap::new();
        let Some(registry) = registry else {
            return Ok(Self { faces, glyphs: Mutex::default(), registry: None, shaper_registry: None });
        };
        let mut embedded_bytes: Vec<Vec<u8>> = Vec::new();
        let list = root.get("fonts").and_then(|fonts| fonts.get("list")).and_then(Value::as_array);
        for entry in list.into_iter().flatten() {
            let font = rec_of(entry, "font")?;
            let text = |key: &str| font.get(key).and_then(Value::as_str).unwrap_or("").to_owned();
            let (name, style_name, path) = (text("fName"), text("fStyle"), text("fPath"));
            let is_file = integer_of(font.get("origin"), "font origin", 0)? == 3 || path.starts_with("data:");
            let embedded = if (is_file || path.starts_with("http")) && !path.is_empty() {
                let bytes = load(&path).map_err(|error| format!("Lottie: font {name:?}: {error}"))?;
                let face = FontMgr::new().new_from_data(Data::new_copy(&bytes), None);
                let face = face.ok_or_else(|| format!("Lottie: font {name:?} is not a TrueType or OpenType file"))?;
                embedded_bytes.push(bytes);
                Some(face)
            } else {
                None
            };
            let family = text("fFamily");
            faces.insert(
                name.clone(),
                FontFace {
                    family: if family.is_empty() { name } else { family },
                    style: style_of(&style_name, font.get("fWeight")),
                    style_name,
                    ascent: font.get("ascent").and_then(Value::as_f64),
                    embedded,
                },
            );
        }
        let shaper_registry = if embedded_bytes.is_empty() {
            registry.clone()
        } else {
            let combined = FontRegistry::new(registry.system_fonts());
            for existing in registry.range(0, registry.version() as usize) {
                let _ = combined.register(existing.data.as_bytes());
            }
            for bytes in embedded_bytes {
                let _ = combined.register(&bytes);
            }
            Arc::new(combined)
        };
        let mut glyphs = HashMap::new();
        for entry in root.get("chars").and_then(Value::as_array).into_iter().flatten() {
            let raw = rec_of(entry, "character")?;
            let text = |key: &str| raw.get(key).and_then(Value::as_str).unwrap_or("").to_owned();
            let character = text("ch");
            let label = format!("character {character:?}");
            if integer_of(raw.get("t"), &label, 0)? == 1 {
                return Err(format!("Lottie: {label} is a composition, which is not supported"));
            }
            let key =
                GlyphKey { font_version: None, cluster: character, family: text("fFamily"), style: text("style") };
            glyphs.insert(
                key,
                Glyph {
                    advance: number_of(raw.get("w"), &format!("{label} width"), 0.0)?,
                    outline: glyph_outline(raw, &label)?,
                },
            );
        }
        Ok(Self { faces, glyphs: Mutex::new(glyphs), registry: Some(registry), shaper_registry: Some(shaper_registry) })
    }

    fn face(&self, name: &str) -> FontFace {
        self.faces.get(name).cloned().unwrap_or_else(|| FontFace {
            family: name.split('-').next().unwrap_or(name).to_owned(),
            style_name: name.split_once('-').map_or("Regular", |(_, style)| style).to_owned(),
            style: style_of(name.split_once('-').map_or("", |(_, style)| style), None),
            ascent: None,
            embedded: None,
        })
    }

    pub(super) fn version(&self) -> u32 {
        self.registry.as_ref().map_or(0, |registry| registry.version())
    }
}

impl Fonts<'_> {
    fn face_for(&self, face: &FontFace, character: char) -> Option<Typeface> {
        let own = face.embedded.as_ref().filter(|embedded| embedded.unichar_to_glyph(character as i32) != 0);
        let registry = self.book.registry.as_ref();
        own.cloned().or_else(|| registry?.face_for(self.version, &face.family, face.style, character))
    }

    fn glyph(&self, face: &FontFace, cluster: &str) -> Result<Glyph, String> {
        let drawn = GlyphKey {
            font_version: Some(self.version),
            cluster: cluster.to_owned(),
            family: face.family.clone(),
            style: face.style_name.clone(),
        };
        let given = GlyphKey { font_version: None, ..drawn.clone() };
        let held = |keys: [&GlyphKey; 2]| {
            let glyphs = self.book.glyphs.lock().unwrap_or_else(PoisonError::into_inner);
            keys.into_iter().find_map(|key| glyphs.get(key).cloned())
        };
        if let Some(glyph) = held([&given, &drawn]) {
            return Ok(glyph);
        }
        let mut outline = skia_safe::PathBuilder::new();
        let mut advance = 0.0;
        for character in cluster.chars() {
            if needs_shaping(character) {
                return Err(format!("the letter {character:?} needs a text shaper, which Lottie text does not have"));
            }
            if character.is_control() || matches!(character, '\u{200B}'..='\u{200F}' | '\u{FE00}'..='\u{FE0F}') {
                continue;
            }
            let typeface =
                self.face_for(face, character).ok_or_else(|| format!("no font has the letter {character:?}"))?;
            let mut font = Font::new(typeface, OUTLINE_SIZE);
            font.set_linear_metrics(true).set_subpixel(true).set_hinting(skia_safe::FontHinting::None);
            let id = font.unichar_to_glyph(character as i32);
            let mut widths = [0.0];
            font.get_widths(&[id], &mut widths);
            match font.get_path(id) {
                Some(path) => {
                    outline.add_path_with_offset(&path, (advance as f32, 0.0), None);
                }
                None if character.is_whitespace() => {}
                None => return Err(format!("the letter {character:?} has no outline in its font")),
            }
            advance += f64::from(widths[0]);
        }
        let scale = CHAR_UNITS / f64::from(OUTLINE_SIZE);
        let shrink = skia_safe::Matrix::scale((scale as f32, scale as f32));
        let glyph = Glyph { advance: advance * scale, outline: outline.detach().with_transform(&shrink) };
        self.book.glyphs.lock().unwrap_or_else(PoisonError::into_inner).insert(drawn, glyph.clone());
        Ok(glyph)
    }

    fn ascent(&self, face: &FontFace) -> f64 {
        face.ascent.unwrap_or_else(|| {
            self.face_for(face, 'A').map_or(75.0, |typeface| -f64::from(Font::new(typeface, 100.0).metrics().1.ascent))
        })
    }
}

fn needs_shaping(character: char) -> bool {
    matches!(character,
        '\u{0590}'..='\u{0DFF}' | '\u{0F00}'..='\u{109F}' | '\u{1780}'..='\u{18AF}'
        | '\u{200D}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFC}'
        | '\u{1F1E6}'..='\u{1F1FF}' | '\u{1F3FB}'..='\u{1F3FF}')
}

fn joins_previous(character: char) -> bool {
    matches!(character,
        '\u{0300}'..='\u{036F}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}'
        | '\u{20D0}'..='\u{20FF}' | '\u{FE00}'..='\u{FE0F}' | '\u{FE20}'..='\u{FE2F}'
        | '\u{0E31}' | '\u{0E34}'..='\u{0E3A}' | '\u{0E47}'..='\u{0E4E}' | '\u{200D}')
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct TextDoc {
    pub(super) text: String,
    pub(super) font: String,
    pub(super) size: f64,
    pub(super) fill: Option<Vec<f64>>,
    stroke: Option<Vec<f64>>,
    stroke_width: f64,
    stroke_over_fill: bool,
    justify: i64,
    tracking: f64,
    line_height: f64,
    baseline_shift: f64,
    box_size: Option<[f64; 2]>,
    box_position: Option<[f64; 2]>,
}

impl TextDoc {
    pub(super) fn parse(doc: &Object, where_: &str) -> Result<Self, String> {
        let number =
            |key: &str, what: &str, fallback: f64| number_of(doc.get(key), &format!("{where_} text {what}"), fallback);
        let list = |key: &str| -> Result<Option<Vec<f64>>, String> {
            let value = doc.get(key).filter(|value| !value.is_null());
            value.map(|value| numbers_of(value, &format!("{where_} text {key}"))).transpose()
        };
        let pair = |key: &str| -> Result<Option<[f64; 2]>, String> {
            Ok(list(key)?.map(|value| [value[0], value.get(1).copied().unwrap_or(0.0)]))
        };
        let size = number("s", "size", 12.0)?;
        let text =
            doc.get("t").and_then(Value::as_str).unwrap_or("").replace("\r\n", "\r").replace(['\n', '\u{3}'], "\r");
        Ok(Self {
            text: match integer_of(doc.get("ca"), &format!("{where_} text capitals"), 0)? {
                0 => text,
                1 => text.to_uppercase(),
                _ => return Err(format!("Lottie: {where_} text in small capitals is not supported")),
            },
            font: doc.get("f").and_then(Value::as_str).unwrap_or("sans-serif").to_owned(),
            size,
            fill: list("fc")?,
            stroke: list("sc")?,
            stroke_width: number("sw", "stroke width", 0.0)?,
            stroke_over_fill: doc.get("of").is_none_or(|value| is_set(Some(value))),
            justify: number("j", "justification", 0.0)? as i64,
            tracking: number("tr", "tracking", 0.0)? * size / 1000.0,
            line_height: Some(number("lh", "line height", 0.0)?)
                .filter(|height| *height != 0.0)
                .unwrap_or(size * LINE_HEIGHT),
            baseline_shift: number("ls", "baseline shift", 0.0)?,
            box_size: pair("sz")?,
            box_position: pair("ps")?,
        })
    }
}

#[derive(Clone)]
struct Selector {
    basis: i64,
    by_index: bool,
    shape: i64,
    random: Option<u64>,
    start: VecProp,
    end: Option<VecProp>,
    offset: VecProp,
    amount: VecProp,
    ease_high: VecProp,
    ease_low: VecProp,
    smoothness: VecProp,
    by_expression: bool,
}

#[derive(Clone)]
struct Animator {
    selector: Selector,
    values: Vec<(AnimatedValue, VecProp)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AnimatedValue {
    Position,
    Anchor,
    Scale,
    Skew,
    SkewAxis,
    Rotation,
    RotationX,
    RotationY,
    Opacity,
    FillOpacity,
    StrokeOpacity,
    StrokeWidth,
    StrokeColor,
    FillColor,
    Hue,
    Saturation,
    Brightness,
    Tracking,
}

#[derive(Clone)]
struct TextPath {
    mask: usize,
    first_margin: VecProp,
    last_margin: VecProp,
    force_alignment: VecProp,
    perpendicular: VecProp,
    reversed: VecProp,
}

#[derive(Clone)]
pub(super) struct TextDef {
    docs: Vec<(f64, TextDoc)>,
    expression: Option<u32>,
    animators: Vec<Animator>,
    path: Option<TextPath>,
    grouping: i64,
    alignment: VecProp,
    where_: String,
}

fn animator_of(raw: &Object, seed: u64, where_: &str) -> Result<Animator, String> {
    let label = format!("{where_} text animator {:?}", name_of(raw, "Animator"));
    let empty = Object::new();
    let selector = raw.get("s").and_then(Value::as_object).unwrap_or(&empty);
    let number = |key: &str, fallback: f64| prop_or(selector, key, &label, &[fallback]);
    let whole = |key: &str, fallback: i64| integer_of(selector.get(key), &format!("{label} selector {key}"), fallback);
    let mut values = Vec::new();
    for (key, value) in raw.get("a").and_then(Value::as_object).into_iter().flatten() {
        let kind = match key.as_str() {
            "p" => AnimatedValue::Position,
            "a" => AnimatedValue::Anchor,
            "s" => AnimatedValue::Scale,
            "sk" => AnimatedValue::Skew,
            "sa" => AnimatedValue::SkewAxis,
            "r" | "rz" => AnimatedValue::Rotation,
            "rx" => AnimatedValue::RotationX,
            "ry" => AnimatedValue::RotationY,
            "o" => AnimatedValue::Opacity,
            "fo" => AnimatedValue::FillOpacity,
            "so" => AnimatedValue::StrokeOpacity,
            "sw" => AnimatedValue::StrokeWidth,
            "sc" => AnimatedValue::StrokeColor,
            "fc" => AnimatedValue::FillColor,
            "fh" => AnimatedValue::Hue,
            "fs" => AnimatedValue::Saturation,
            "fb" => AnimatedValue::Brightness,
            "t" => AnimatedValue::Tracking,
            "nm" => continue,
            other => return Err(format!("Lottie: {label} animates {other:?}, which is not supported")),
        };
        values.push((kind, prop_of(value, &format!("{label} {key}"))?));
    }
    Ok(Animator {
        selector: Selector {
            basis: whole("b", 1)?,
            by_index: whole("r", 1)? == 2,
            shape: whole("sh", 1)?,
            random: (whole("rn", 0)? == 1).then_some(seed),
            start: number("s", 0.0)?,
            end: selector.get("e").map(|end| prop_of(end, &label)).transpose()?,
            offset: number("o", 0.0)?,
            amount: number("a", 100.0)?,
            ease_high: number("xe", 0.0)?,
            ease_low: number("ne", 0.0)?,
            smoothness: number("sm", 100.0)?,
            by_expression: whole("t", 0)? == 1,
        },
        values,
    })
}

impl TextDef {
    pub(super) fn parse(raw: Option<&Value>, where_: &str) -> Result<Self, String> {
        let text = rec_of(raw.unwrap_or(&Value::Null), &format!("{where_} text"))?;
        let source = rec_of(text.get("d").unwrap_or(&Value::Null), &format!("{where_} text document"))?;
        let k = source.get("k").ok_or_else(|| format!("Lottie: {where_} text document has no value"))?;
        let one = std::slice::from_ref(k);
        let mut docs = Vec::new();
        for entry in k.as_array().map_or(one, Vec::as_slice) {
            let holder = rec_of(entry, &format!("{where_} text keyframe"))?;
            docs.push(match holder.get("s") {
                Some(Value::Object(doc)) => {
                    (number_of(holder.get("t"), &format!("{where_} text time"), 0.0)?, TextDoc::parse(doc, where_)?)
                }
                _ => (0.0, TextDoc::parse(holder, where_)?),
            });
        }
        if docs.is_empty() {
            return Err(format!("Lottie: {where_} text document has no keyframes"));
        }
        docs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let animators = text.get("a").and_then(Value::as_array).into_iter().flatten().enumerate();
        let animators = animators
            .map(|(index, animator)| {
                let mut hash = crate::hash::Fnv::new();
                hash.str(where_);
                hash.u64(index as u64);
                let seed = hash.finish();
                animator_of(rec_of(animator, &format!("{where_} text animator"))?, seed, where_)
            })
            .collect::<Result<Vec<_>, String>>()?;
        let path = text.get("p").and_then(Value::as_object).filter(|path| path.contains_key("m"));
        let path = path
            .map(|path| {
                let label = format!("{where_} text path");
                let mask = integer_of(path.get("m"), &label, 0)?;
                Ok::<_, String>(TextPath {
                    mask: usize::try_from(mask).map_err(|_| format!("Lottie: {label} has no mask {mask}"))?,
                    first_margin: prop_or(path, "f", &label, &[0.0])?,
                    last_margin: prop_or(path, "l", &label, &[0.0])?,
                    force_alignment: prop_or(path, "a", &label, &[0.0])?,
                    perpendicular: prop_or(path, "p", &label, &[1.0])?,
                    reversed: prop_or(path, "r", &label, &[0.0])?,
                })
            })
            .transpose()?;
        let more = text.get("m").and_then(Value::as_object);
        Ok(Self {
            docs,
            expression: expression_of(source),
            animators,
            path,
            grouping: integer_of(more.and_then(|more| more.get("g")), &format!("{where_} anchor grouping"), 1)?,
            alignment: more
                .map_or_else(|| Ok(VecProp::fixed(vec![0.0, 0.0])), |more| prop_or(more, "a", where_, &[0.0, 0.0]))?,
            where_: where_.to_owned(),
        })
    }

    fn doc_at(&self, cx: &Cx<'_>, time: f64) -> TextDoc {
        let after = self.docs.partition_point(|(from, _)| *from <= time);
        let mut doc = self.docs[after.saturating_sub(1)].1.clone();
        if let (Some(id), Some(program)) = (self.expression, cx.program) {
            match program.text(id, time) {
                Ok(text) => doc.text = text.replace("\r\n", "\r").replace(['\n', '\u{3}'], "\r"),
                Err(error) => cx.fail(error),
            }
        }
        doc
    }

    pub(super) fn at(
        &self,
        cx: &Cx<'_>,
        time: f64,
        book: &FontBook,
        version: u32,
        masks: &[&PathProp],
    ) -> Vec<LetterDraw> {
        self.letters(cx, time, Fonts { book, version }, masks).unwrap_or_else(|error| {
            cx.fail(format!("Lottie: {} text: {error}", self.where_));
            Vec::new()
        })
    }

    fn letters(
        &self,
        cx: &Cx<'_>,
        time: f64,
        fonts: Fonts<'_>,
        masks: &[&PathProp],
    ) -> Result<Vec<LetterDraw>, String> {
        let doc = self.doc_at(cx, time);
        let face = fonts.book.face(&doc.font);
        if needs_paragraph_shaping(&doc.text) {
            return self.shaped_paragraph(cx, time, &doc, &face, fonts.book);
        }
        let mut letters = letters_of(&doc, |cluster| fonts.glyph(&face, cluster))?;
        let animators: Vec<Animated> = self
            .animators
            .iter()
            .map(|animator| Animated {
                weights: animator.selector.weights(cx, time, &letters),
                values: animator.values.iter().map(|(kind, prop)| (*kind, cx.vec(prop, time))).collect(),
            })
            .collect();
        place_letters(&mut letters, &doc, &animators, self.grouping);
        let guide = match &self.path {
            None => None,
            Some(path) => {
                let mask = masks
                    .get(path.mask)
                    .ok_or_else(|| format!("its path is mask {}, which is missing", path.mask + 1))?;
                let reversed = cx.num(&path.reversed, time) == 1.0;
                Some(Guide::new(&path_geom(&cx.path(mask, time), reversed), path, cx, time)?)
            }
        };
        let align = cx.pair(&self.alignment, time);
        let origin = doc.box_position.filter(|_| doc.box_size.is_some());
        let origin = origin.map_or([0.0, 0.0], |[x, y]| [x, y + fonts.ascent(&face) * doc.size / 100.0]);
        let widths = line_widths(&letters);
        let mut draws = Vec::with_capacity(letters.len());
        for (index, letter) in letters.iter().enumerate() {
            let Some(glyph) = &letter.glyph else {
                continue;
            };
            let look = Look::of(&doc, &animators, index);
            let anchor = [
                letter.group_start + letter.group_width * (0.5 + align[0] * 0.005),
                align[1] * doc.size * LINE_HEIGHT * CAP_HEIGHT * 0.01,
            ];
            let y = letter.line as f64 * doc.line_height - doc.baseline_shift + anchor[1];
            let place = match &guide {
                Some(guide) => {
                    let (at, angle) = guide.at(anchor[0] + look.slide, widths[letter.line], doc.justify, letter.share);
                    let turned = super::geometry::mat_rotation(angle);
                    super::geometry::mat_mul(
                        &[1.0, 0.0, 0.0, 1.0, at[0], at[1]],
                        &super::geometry::mat_mul(&turned, &[1.0, 0.0, 0.0, 1.0, 0.0, y]),
                    )
                }
                None => {
                    let shift = line_shift(&doc, widths[letter.line], letter.last_of_paragraph);
                    [1.0, 0.0, 0.0, 1.0, origin[0] + anchor[0] + shift, origin[1] + y]
                }
            };
            let scale = doc.size / CHAR_UNITS;
            let glyph_at = flat(&[scale, 0.0, 0.0, scale, letter.x - anchor[0], -anchor[1]]);
            draws.push(LetterDraw {
                matrix: mul4(&mul4(&flat(&place), &look.motion(guide.is_some())), &glyph_at),
                outline: glyph.clone(),
                picture: None,
                opacity: unit(look.opacity),
                fill: look.fill.map(|rgb| with_alpha(override_color(&rgb, cx.colors), look.fill_opacity)),
                stroke: look
                    .stroke
                    .filter(|_| look.stroke_width > 0.0)
                    .map(|rgb| with_alpha(override_color(&rgb, cx.colors), look.stroke_opacity)),
                stroke_width: look.stroke_width / scale,
                stroke_over_fill: doc.stroke_over_fill,
            });
        }
        Ok(draws)
    }

    fn shaped_paragraph(
        &self,
        cx: &Cx<'_>,
        time: f64,
        doc: &TextDoc,
        face: &FontFace,
        book: &FontBook,
    ) -> Result<Vec<LetterDraw>, String> {
        let registry =
            book.shaper_registry.as_ref().ok_or_else(|| "Lottie text shaping requires a font registry".to_owned())?;
        let text = doc.text.replace('\r', "\n");
        let rtl = text.chars().any(is_rtl_char);
        let align = match doc.justify {
            1 => nsh_core::TextAlign::Right,
            2 => nsh_core::TextAlign::Center,
            3..=6 => nsh_core::TextAlign::Justify,
            _ if rtl => nsh_core::TextAlign::Right,
            _ => nsh_core::TextAlign::Left,
        };
        let max_width = doc.box_size.map(|[w, _]| (w as f32).max(1.0));
        let font_size = doc.size.max(0.0) as f32;
        let font_weight = (*face.style.weight()).clamp(1, 1000) as u16;
        let italic = face.style.slant() != Slant::Upright;
        let letter_spacing = doc.tracking as f32;
        let line_height = doc.line_height.max(0.0) as f32;
        let family: Option<Arc<str>> = Some(Arc::from(face.family.as_str()));
        let animators: Vec<Animated> = self
            .animators
            .iter()
            .map(|animator| Animated {
                weights: animator.selector.weights(cx, time, &[Letter::default()]),
                values: animator.values.iter().map(|(kind, prop)| (*kind, cx.vec(prop, time))).collect(),
            })
            .collect();
        let look = if animators.is_empty() { Look::of(doc, &[], 0) } else { Look::of(doc, &animators, 0) };
        let fill = look.fill.as_ref().map(|rgb| with_alpha(override_color(rgb, cx.colors), look.fill_opacity));
        let stroke = look
            .stroke
            .as_ref()
            .filter(|_| look.stroke_width > 0.0)
            .map(|rgb| with_alpha(override_color(rgb, cx.colors), look.stroke_opacity));
        let utf16_total: u32 = text.encode_utf16().count() as u32;
        let to_u32_rgba = |[r, g, b, a]: [f32; 4]| -> u32 {
            u32::from_be_bytes([
                (r.clamp(0.0, 1.0) * 255.0).round() as u8,
                (g.clamp(0.0, 1.0) * 255.0).round() as u8,
                (b.clamp(0.0, 1.0) * 255.0).round() as u8,
                (a.clamp(0.0, 1.0) * 255.0).round() as u8,
            ])
        };
        let make_spec = |color: u32, stroke_spec: Option<TextStroke>, no_wrap: bool| ParagraphSpec {
            text: text.clone(),
            runs: vec![TextRun {
                start: 0,
                end: utf16_total,
                style: RunStyle {
                    color,
                    font_size,
                    font_weight,
                    family: family.clone(),
                    italic,
                    letter_spacing,
                    line_height,
                    line_height_multiple: 0.0,
                    underline: false,
                    line_through: false,
                    decoration_color: None,
                    decoration_style: nsh_core::DecorationStyle::Solid,
                    decoration_thickness: None,
                    features: Vec::new(),
                    axes: &[],
                    background: None,
                    baseline_shift: 0.0,
                    hidden: false,
                },
            }],
            align,
            max_lines: 0,
            ellipsize: nsh_core::EllipsizeMode::Clip,
            no_wrap,
            rtl,
            locale: None,
            shadow: None,
            strut: None,
            stroke: stroke_spec,
            placeholders: Vec::new(),
        };
        let picture = with_cached_font_set(registry, |font_set| {
            let measure_no_wrap = max_width.is_none();
            let measure_wrap = max_width.unwrap_or(NATURAL_WIDTH);
            let mut measured = paragraph_from_spec(font_set, &make_spec(0xFFFF_FFFF, None, measure_no_wrap));
            measured.layout(measure_wrap);
            let shaped_width = if measure_no_wrap {
                measured.max_intrinsic_width()
            } else {
                measured.max_intrinsic_width().min(measure_wrap)
            };
            let shaped_height = measured.height();
            let shaped_ascent = measured.alphabetic_baseline();
            let no_wrap = max_width.is_none() && matches!(align, nsh_core::TextAlign::Left);
            let paint_wrap = max_width.unwrap_or_else(|| if no_wrap { NATURAL_WIDTH } else { shaped_width.max(1.0) });
            let build_and_paint =
                |canvas: &skia_safe::Canvas, color: u32, stroke_spec: Option<TextStroke>, at: [f32; 2]| {
                    let mut paragraph = paragraph_from_spec(font_set, &make_spec(color, stroke_spec, no_wrap));
                    paragraph.layout(paint_wrap);
                    paragraph.paint(canvas, Point::new(at[0], at[1]));
                };
            let [ox, oy] = if let Some([bx, by]) = doc.box_position.filter(|_| doc.box_size.is_some()) {
                [bx as f32, by as f32]
            } else {
                let x = match doc.justify {
                    1 => -shaped_width,
                    2 => -shaped_width / 2.0,
                    _ => 0.0,
                };
                [x, -shaped_ascent - doc.baseline_shift as f32]
            };
            let pad = (look.stroke_width as f32).max(0.0) + font_size * 0.5 + 4.0;
            let width = max_width.unwrap_or(shaped_width).max(1.0);
            let height = shaped_height.max(font_size).max(1.0);
            let bounds = Rect::from_xywh(ox - pad, oy - pad, width + 2.0 * pad, height + 2.0 * pad);
            let mut recorder = PictureRecorder::new();
            let canvas = recorder.begin_recording(bounds, false);
            let paint_fill = || {
                if let Some(c) = fill {
                    build_and_paint(canvas, to_u32_rgba(c), None, [ox, oy]);
                }
            };
            let paint_stroke = || {
                if let Some(c) = stroke {
                    let s =
                        TextStroke { width: look.stroke_width as f32, color: to_u32_rgba(c), join: PaintJoin::Round };
                    build_and_paint(canvas, 0x0000_0000, Some(s), [ox, oy]);
                }
            };
            if doc.stroke_over_fill {
                paint_fill();
                paint_stroke();
            } else {
                paint_stroke();
                paint_fill();
            }
            recorder.finish_recording_as_picture(Some(&bounds))
        });
        let Some(picture) = picture else {
            return Ok(Vec::new());
        };
        Ok(vec![LetterDraw {
            matrix: look.motion(false),
            outline: Path::new(),
            picture: Some(picture),
            opacity: unit(look.opacity),
            fill: None,
            stroke: None,
            stroke_width: 0.0,
            stroke_over_fill: doc.stroke_over_fill,
        }])
    }
}

fn needs_paragraph_shaping(text: &str) -> bool {
    text.chars().any(needs_shaping) || emoji::runs(text).any(|(coloured, _)| coloured)
}

fn is_rtl_char(character: char) -> bool {
    matches!(character, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFC}')
}

fn with_alpha([r, g, b, a]: [f32; 4], alpha: f64) -> [f32; 4] {
    [r, g, b, a * unit(alpha) as f32]
}

pub(super) struct LetterDraw {
    pub(super) matrix: Mat4,
    pub(super) outline: Path,
    pub(super) picture: Option<Picture>,
    pub(super) opacity: f64,
    pub(super) fill: Option<[f32; 4]>,
    pub(super) stroke: Option<[f32; 4]>,
    pub(super) stroke_width: f64,
    pub(super) stroke_over_fill: bool,
}

#[derive(Clone, Default)]
struct Letter {
    cluster: String,
    glyph: Option<Path>,
    advance: f64,
    line: usize,
    last_of_paragraph: bool,
    x: f64,
    group_start: f64,
    group_width: f64,
    share: f64,
}

impl Letter {
    fn is_break(&self) -> bool {
        self.cluster.is_empty()
    }

    fn is_space(&self) -> bool {
        self.cluster == " "
    }
}

fn clusters(text: &str) -> Vec<String> {
    let mut clusters: Vec<String> = Vec::new();
    for character in text.chars() {
        match clusters.last_mut() {
            Some(last) if last != "\r" && joins_previous(character) => last.push(character),
            _ => clusters.push(character.to_string()),
        }
    }
    clusters
}

fn letters_of(doc: &TextDoc, glyph: impl Fn(&str) -> Result<Glyph, String>) -> Result<Vec<Letter>, String> {
    let clusters = clusters(&doc.text);
    if clusters.len() > MAX_LETTERS {
        return Err(format!("it has {} letters, over the limit of {MAX_LETTERS}", clusters.len()));
    }
    let mut letters: Vec<Letter> = Vec::with_capacity(clusters.len());
    let mut width = 0.0;
    let mut last_space = None;
    for cluster in clusters {
        if cluster == "\r" {
            letters.push(Letter { last_of_paragraph: true, ..Letter::default() });
            (width, last_space) = (0.0, None);
            continue;
        }
        let Glyph { advance, outline } = glyph(&cluster)?;
        let advance = advance * doc.size / CHAR_UNITS;
        let letter = Letter { glyph: Some(outline), advance, cluster, ..Letter::default() };
        if letter.is_space() {
            last_space = Some(letters.len());
        }
        width += advance + doc.tracking;
        let overflows = doc.box_size.is_some_and(|[limit, _]| width - doc.tracking > limit) && !letter.is_space();
        let starts_line = letters.last().is_none_or(Letter::is_break);
        letters.push(letter);
        if overflows && !starts_line {
            let start = match last_space {
                Some(space) => {
                    letters[space] = Letter::default();
                    space + 1
                }
                None => {
                    letters.insert(letters.len() - 1, Letter::default());
                    letters.len() - 1
                }
            };
            width = letters[start..].iter().map(|letter| letter.advance + doc.tracking).sum();
            last_space = None;
        }
    }
    let mut line = 0;
    for letter in &mut letters {
        letter.line = line;
        line += usize::from(letter.is_break());
    }
    let mut ends_paragraph = true;
    for letter in letters.iter_mut().rev() {
        if letter.is_break() {
            ends_paragraph = letter.last_of_paragraph;
        }
        letter.last_of_paragraph = ends_paragraph;
    }
    Ok(letters)
}

fn line_widths(letters: &[Letter]) -> Vec<f64> {
    let mut widths = vec![0.0f64; letters.last().map_or(0, |letter| letter.line) + 1];
    for letter in letters.iter().filter(|letter| !letter.is_break() && !letter.is_space()) {
        widths[letter.line] = widths[letter.line].max(letter.x + letter.advance);
    }
    widths
}

fn line_shift(doc: &TextDoc, width: f64, last_of_paragraph: bool) -> f64 {
    let room = doc.box_size.map_or(0.0, |[room, _]| room) - width;
    match doc.justify {
        1 => room,
        2 => room / 2.0,
        4 if last_of_paragraph => room,
        5 if last_of_paragraph => room / 2.0,
        _ => 0.0,
    }
}

fn place_letters(letters: &mut [Letter], doc: &TextDoc, animators: &[Animated], grouping: i64) {
    let mut start = 0;
    while start < letters.len() {
        let line = letters[start].line;
        let end = start + letters[start..].partition_point(|letter| letter.line == line);
        place_line(&mut letters[start..end], start, doc, animators);
        let drawn = letters[start..end].iter().filter(|letter| !letter.is_break()).count();
        for (index, letter) in letters[start..end].iter_mut().enumerate() {
            letter.share = if drawn > 1 { index as f64 / (drawn - 1) as f64 } else { 0.5 };
        }
        start = end;
    }
    let same_group = |a: &Letter, b: &Letter| match grouping {
        2 => a.line == b.line && !a.is_space(),
        3 => a.line == b.line,
        4 => true,
        _ => false,
    };
    let mut start = 0;
    while start < letters.len() {
        let mut end = start + 1;
        while end < letters.len() && same_group(&letters[end - 1], &letters[end]) {
            end += 1;
        }
        let group = &letters[start..end];
        let edge = |letter: &&Letter| !letter.is_break() && !letter.is_space();
        let left = group.iter().filter(edge).map(|letter| letter.x).fold(f64::INFINITY, f64::min);
        let right = group.iter().filter(edge).map(|letter| letter.x + letter.advance).fold(f64::NEG_INFINITY, f64::max);
        for letter in &mut letters[start..end] {
            let (from, to) = if left <= right { (left, right) } else { (letter.x, letter.x + letter.advance) };
            (letter.group_start, letter.group_width) = (from, to - from);
        }
        start = end;
    }
}

fn place_line(line: &mut [Letter], first: usize, doc: &TextDoc, animators: &[Animated]) {
    let mut x = 0.0;
    for (index, letter) in line.iter_mut().enumerate() {
        if index > 0 {
            x += doc.tracking
                + animators.iter().map(|animated| animated.sum(first + index, AnimatedValue::Tracking)).sum::<f64>();
        }
        letter.x = x;
        x += letter.advance;
    }
    let Some([room, _]) = doc.box_size else {
        return;
    };
    let spread =
        matches!(doc.justify, 3..=5) && line.iter().any(|letter| !letter.last_of_paragraph) || doc.justify == 6;
    if !spread {
        return;
    }
    let end = line.iter().rposition(|letter| !letter.is_break() && !letter.is_space()).map_or(0, |last| last + 1);
    let spaces = line[..end].iter().filter(|letter| letter.is_space()).count();
    if spaces == 0 {
        return;
    }
    let gap = (room - line[end - 1].x - line[end - 1].advance) / spaces as f64;
    let mut moved = 0.0;
    for letter in line {
        letter.x += moved;
        if letter.is_space() {
            moved += gap;
        }
    }
}

struct Animated {
    weights: Vec<[f64; 3]>,
    values: AnimatedValues,
}

impl Animated {
    fn value(&self, kind: AnimatedValue) -> Option<&[f64]> {
        self.values.iter().find(|(own, _)| *own == kind).map(|(_, value)| value.as_slice())
    }

    fn sum(&self, index: usize, kind: AnimatedValue) -> f64 {
        self.value(kind).and_then(|value| value.first()).map_or(0.0, |value| value * self.weights[index][0])
    }
}

impl Selector {
    fn weights(&self, cx: &Cx<'_>, time: f64, letters: &[Letter]) -> Vec<[f64; 3]> {
        let mut units = Vec::with_capacity(letters.len());
        let mut unit_index = 0usize;
        for (index, letter) in letters.iter().enumerate() {
            units.push(unit_index);
            let ends = letter.is_break() || index == letters.len() - 1;
            unit_index += usize::from(match self.basis {
                2 => !letter.is_break() && !letter.is_space(),
                3 => ends || letter.is_space(),
                4 => ends,
                _ => !letter.is_break(),
            });
        }
        let total = unit_index;
        if let Some(seed) = self.random {
            let order = shuffled(total, seed);
            units.iter_mut().for_each(|unit| *unit = order.get(*unit).copied().unwrap_or(*unit));
        }
        let scale = if self.by_index { 1.0 } else { total as f64 / 100.0 };
        let offset = cx.num(&self.offset, time) * scale;
        let from = cx.num(&self.start, time) * scale + offset;
        let to = self.end.as_ref().map_or(total as f64, |end| cx.num(end, time) * scale) + offset;
        let (from, to) = (from.min(to), from.max(to));
        let (high, low) = (cx.num(&self.ease_high, time) / 100.0, cx.num(&self.ease_low, time) / 100.0);
        let ease = selector_ease(high, low);
        let smoothness = cx.num(&self.smoothness, time) / 100.0;
        let mut memo: HashMap<usize, [f64; 3]> = HashMap::new();
        units
            .into_iter()
            .map(|unit| {
                *memo.entry(unit).or_insert_with(|| {
                    if self.by_expression {
                        return self.by_expression(cx, time, unit, total);
                    }
                    let smooth = smoothed(ease.at(coverage(self.shape, unit as f64, from, to)), smoothness);
                    [smooth * cx.num(&self.amount, time) / 100.0; 3]
                })
            })
            .collect()
    }

    fn by_expression(&self, cx: &Cx<'_>, time: f64, unit: usize, total: usize) -> [f64; 3] {
        let raw = self.amount.track.sample(time);
        let (Some(id), Some(program), false) = (self.amount.expression, cx.program, cx.has_failed()) else {
            return [raw.first().copied().unwrap_or(0.0) / 100.0; 3];
        };
        let scope = Scope { text_index: unit as f64 + 1.0, text_total: total as f64, selector_value: 100.0 };
        match program.selector(id, time, scope) {
            Ok(value) => std::array::from_fn(|axis| value.get(axis).unwrap_or(&value[0]) / 100.0),
            Err(error) => {
                cx.fail(error);
                [0.0; 3]
            }
        }
    }
}

fn selector_ease(high: f64, low: f64) -> Ease {
    Ease::new([low.max(0.0), (-low).max(0.0)], [1.0 - high.max(0.0), 1.0 + high.min(0.0)])
}

fn smoothed(eased: f64, smoothness: f64) -> f64 {
    let smoothness = smoothness.max(1.0e-8);
    let threshold = 0.5 - smoothness / 2.0;
    if smoothness == 1.0 { eased } else { ((eased - threshold) / smoothness).clamp(0.0, 1.0) }
}

fn shuffled(count: usize, seed: u64) -> Vec<usize> {
    let mut order: Vec<usize> = (0..count).collect();
    let mut state = seed | 1;
    for index in (1..count).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        order.swap(index, (state >> 33) as usize % (index + 1));
    }
    order
}

fn coverage(shape: i64, index: f64, from: f64, to: f64) -> f64 {
    let span = to - from;
    let ramp = if span > 0.0 { unit((0.5 + index - from) / span) } else { f64::from(u8::from(index >= to)) };
    let inside = (index + 0.5 - from).clamp(0.0, span);
    match shape {
        2 => ramp,
        3 => 1.0 - ramp,
        _ if shape != 1 && span <= 0.0 => 0.0,
        4 => 1.0 - (2.0 * ramp - 1.0).abs(),
        5 => (1.0 - (2.0 * inside / span - 1.0).powi(2)).max(0.0).sqrt(),
        6 => (1.0 - (std::f64::consts::TAU * inside / span).cos()) / 2.0,
        _ if index < from.floor() => 0.0,
        _ if index < from => unit(to.min(1.0) - (from - index)),
        _ => unit(to - index),
    }
}

type AnimatedValues = Vec<(AnimatedValue, Vec<f64>)>;

struct Look {
    parts: Vec<(AnimatedValues, [f64; 3])>,
    opacity: f64,
    fill_opacity: f64,
    stroke_opacity: f64,
    fill: Option<Vec<f64>>,
    stroke: Option<Vec<f64>>,
    stroke_width: f64,
    slide: f64,
}

impl Look {
    fn of(doc: &TextDoc, animators: &[Animated], index: usize) -> Self {
        let mut look = Self {
            parts: Vec::new(),
            opacity: 1.0,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            fill: doc.fill.clone(),
            stroke: doc.stroke.clone(),
            stroke_width: doc.stroke_width,
            slide: 0.0,
        };
        for animated in animators {
            let weights = animated.weights[index];
            let weight = weights[0];
            for (kind, value) in &animated.values {
                let first = value.first().copied().unwrap_or(0.0);
                let fade = |opacity: &mut f64| *opacity *= 1.0 + (first / 100.0 - 1.0) * weight;
                let toward = |color: &mut Option<Vec<f64>>| {
                    let from = color.clone().unwrap_or_else(|| vec![0.0; 3]);
                    *color = Some(from.iter().zip(value).map(|(from, to)| from + (to - from) * weight).collect());
                };
                match kind {
                    AnimatedValue::Opacity => fade(&mut look.opacity),
                    AnimatedValue::FillOpacity => fade(&mut look.fill_opacity),
                    AnimatedValue::StrokeOpacity => fade(&mut look.stroke_opacity),
                    AnimatedValue::StrokeWidth => look.stroke_width = (look.stroke_width + first * weight).max(0.0),
                    AnimatedValue::StrokeColor => toward(&mut look.stroke),
                    AnimatedValue::FillColor => toward(&mut look.fill),
                    AnimatedValue::Hue | AnimatedValue::Saturation | AnimatedValue::Brightness => {
                        let axis = match kind {
                            AnimatedValue::Hue => 0,
                            AnimatedValue::Saturation => 1,
                            _ => 2,
                        };
                        look.fill = look.fill.take().map(|rgb| shift_hsv(&rgb, axis, first * weight));
                    }
                    AnimatedValue::Position => look.slide += first * weight,
                    _ => {}
                }
            }
            look.parts.push((animated.values.clone(), weights));
        }
        look
    }

    fn motion(&self, on_path: bool) -> Mat4 {
        let get = |values: &[(AnimatedValue, Vec<f64>)], kind: AnimatedValue| {
            values.iter().find(|(own, _)| *own == kind).map(|(_, value)| value.clone())
        };
        let mut matrix = super::three::IDENTITY4;
        let mut apply = |step: Mat4| matrix = mul4(&step, &matrix);
        let axis =
            |value: &[f64], index: usize, weights: &[f64; 3]| value.get(index).copied().unwrap_or(0.0) * weights[index];
        for (values, weights) in &self.parts {
            if let Some(anchor) = get(values, AnimatedValue::Anchor) {
                apply(super::three::translation([
                    -axis(&anchor, 0, weights),
                    -axis(&anchor, 1, weights),
                    -axis(&anchor, 2, weights),
                ]));
            }
        }
        for (values, weights) in &self.parts {
            if let Some(scale) = get(values, AnimatedValue::Scale) {
                let factor =
                    |index: usize| 1.0 + (scale.get(index).copied().unwrap_or(scale[0]) / 100.0 - 1.0) * weights[index];
                apply(flat(&[factor(0), 0.0, 0.0, factor(1), 0.0, 0.0]));
            }
        }
        for (values, weights) in &self.parts {
            let number = |kind: AnimatedValue| get(values, kind).map_or(0.0, |value| value[0]);
            let skew = number(AnimatedValue::Skew) * weights[0];
            if skew != 0.0 {
                apply(flat(&super::geometry::mat_skew(skew, number(AnimatedValue::SkewAxis) * weights[1])));
            }
            for (axis, kind) in
                [(2, AnimatedValue::Rotation), (1, AnimatedValue::RotationY), (0, AnimatedValue::RotationX)]
            {
                let degrees = number(kind) * weights[axis];
                if degrees != 0.0 {
                    apply(super::three::turn(axis, degrees));
                }
            }
        }
        for (values, weights) in &self.parts {
            if let Some(position) = get(values, AnimatedValue::Position) {
                let along = if on_path { 0.0 } else { axis(&position, 0, weights) };
                apply(super::three::translation([along, axis(&position, 1, weights), axis(&position, 2, weights)]));
            }
        }
        matrix
    }
}

fn shift_hsv(rgb: &[f64], axis: usize, amount: f64) -> Vec<f64> {
    let [r, g, b] = [0, 1, 2].map(|index| unit(rgb.get(index).copied().unwrap_or(0.0)));
    let (high, low) = (r.max(g).max(b), r.min(g).min(b));
    let chroma = high - low;
    let sector = if chroma <= 0.0 {
        0.0
    } else if high == r {
        ((g - b) / chroma).rem_euclid(6.0)
    } else if high == g {
        (b - r) / chroma + 2.0
    } else {
        (r - g) / chroma + 4.0
    };
    let mut hsv = [sector / 6.0, if high > 0.0 { chroma / high } else { 0.0 }, high];
    hsv[axis] = if axis == 0 { (hsv[0] + amount / 360.0).rem_euclid(1.0) } else { unit(hsv[axis] + amount / 100.0) };
    let [hue, saturation, value] = hsv;
    [5.0, 3.0, 1.0]
        .map(|offset: f64| {
            let k = (offset + hue * 6.0).rem_euclid(6.0);
            value - value * saturation * k.min(4.0 - k).clamp(0.0, 1.0)
        })
        .to_vec()
}

struct Guide {
    points: Vec<Pt>,
    reached: Vec<f64>,
    closed: bool,
    first_margin: f64,
    last_margin: f64,
    force_alignment: bool,
    perpendicular: bool,
}

impl Guide {
    fn new(geom: &Geom, path: &TextPath, cx: &Cx<'_>, time: f64) -> Result<Self, String> {
        let contour: &Contour = geom.first().ok_or("its path is empty")?;
        let mut points: Vec<Pt> = Vec::new();
        for segment in super::geometry::to_path([contour], false).iter() {
            let at = segment.points();
            match segment.verb() {
                PathVerb::Move => points.push([f64::from(at[0].x), f64::from(at[0].y)]),
                PathVerb::Line => points.push([f64::from(at[1].x), f64::from(at[1].y)]),
                PathVerb::Cubic => {
                    let curve: [Pt; 4] = std::array::from_fn(|index| [f64::from(at[index].x), f64::from(at[index].y)]);
                    points.extend(
                        (1..=PATH_STEPS).map(|step| super::geometry::cubic_at(&curve, step as f64 / PATH_STEPS as f64)),
                    );
                }
                _ => {}
            }
        }
        points.dedup_by(|a, b| distance(*a, *b) < 1.0e-9);
        if points.len() < 2 {
            return Err("its path has no length".to_owned());
        }
        let mut reached = vec![0.0];
        for pair in points.windows(2) {
            reached.push(reached[reached.len() - 1] + distance(pair[0], pair[1]));
        }
        Ok(Self {
            points,
            reached,
            closed: contour.closed,
            first_margin: cx.num(&path.first_margin, time),
            last_margin: cx.num(&path.last_margin, time),
            force_alignment: cx.num(&path.force_alignment, time) == 1.0,
            perpendicular: cx.num(&path.perpendicular, time) == 1.0,
        })
    }

    fn at(&self, along_line: f64, line_width: f64, justify: i64, share: f64) -> (Pt, f64) {
        let total = self.reached[self.reached.len() - 1];
        let room = total + self.last_margin - self.first_margin;
        let mut along = self.first_margin + along_line;
        if self.force_alignment {
            along += (room - line_width) * share;
        } else if justify == 1 {
            along += room - line_width;
        } else if justify == 2 {
            along += (room - line_width) / 2.0;
        }
        if self.closed {
            along = along.rem_euclid(total);
        }
        let step = self.reached.partition_point(|reached| *reached < along).clamp(1, self.points.len() - 1);
        let (from, to) = (self.points[step - 1], self.points[step]);
        let share = (along - self.reached[step - 1]) / (self.reached[step] - self.reached[step - 1]);
        let at = [from[0] + (to[0] - from[0]) * share, from[1] + (to[1] - from[1]) * share];
        let angle = if self.perpendicular { (to[1] - from[1]).atan2(to[0] - from[0]) } else { 0.0 };
        (at, angle)
    }
}

#[cfg(test)]
mod tests {
    use super::{coverage, selector_ease, smoothed};

    #[test]
    fn selector_weights_match_the_table_the_tsx_selectors_are_tested_on() {
        let cases: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../../tests/fixtures/selector-weights.json"))
                .expect("the table is JSON");
        for case in &cases {
            let number = |key: &str, rest: f64| case[key].as_f64().unwrap_or(rest);
            let shape = ["square", "ramp-up", "ramp-down", "triangle", "round", "smooth"]
                .iter()
                .position(|name| case["shape"] == *name)
                .expect("a known shape") as i64
                + 1;
            let scale = number("total", 0.0) / 100.0;
            let (from, to) = (number("start", 0.0) * scale, number("end", 100.0) * scale);
            let ease = selector_ease(number("easeHigh", 0.0) / 100.0, number("easeLow", 0.0) / 100.0);
            for (index, want) in case["weights"].as_array().expect("weights").iter().enumerate() {
                let Some(want) = want.as_f64() else { continue };
                let raw = coverage(shape, index as f64, from.min(to), from.max(to));
                let got = smoothed(ease.at(raw), number("smoothness", 100.0) / 100.0);
                assert!((got - want).abs() < 1e-5, "{case} letter {index}: {got}");
            }
        }
    }
}
