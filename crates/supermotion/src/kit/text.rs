use std::ops::Range;
use std::sync::{Arc, LazyLock};

use hyphenation::{Hyphenator, Language, Load, Standard};
use nsh_core::{FontVariant, FontVariationSettings, TextAlign};
use nsh_render::{DEFAULT_FONT_FAMILY, FontRegistry, ShapedBox, ShapedLine, TextShape, TextShaper};
use serde_json::{Value, json};
use unicode_segmentation::UnicodeSegmentation;

use super::Kit;

const FIT_STEPS: u32 = 20;
const MAX_OUTLINE_CHARS: usize = 2000;

static ENGLISH: LazyLock<Result<Standard, String>> =
    LazyLock::new(|| Standard::from_embedded(Language::EnglishUS).map_err(|error| error.to_string()));

pub(super) fn run(name: &str, args: &Value, kit: &Kit) -> Option<Result<Value, String>> {
    match name {
        "measure-text" => Some(measure(args, kit)),
        "text-bounds" => Some(bounds(args, kit)),
        "text-units" => Some(units(args, kit)),
        "fit-text" => Some(fit(args, kit)),
        "text-fit" => Some(text_fit(args, kit)),
        "text-outline" => Some(outline(args, kit)),
        _ => None,
    }
}

fn registry<'a>(kit: &'a Kit, call: &str) -> Result<&'a FontRegistry, String> {
    kit.fonts().map(Arc::as_ref).ok_or_else(|| format!("{call} needs the renderer's fonts, and this run has none"))
}

fn number(args: &Value, call: &str, key: &str) -> Result<Option<f64>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_f64()
            .filter(|number| number.is_finite())
            .map(Some)
            .ok_or_else(|| format!("{call}: {key} must be a finite number, not {value}")),
    }
}

fn positive(args: &Value, call: &str, key: &str) -> Result<f64, String> {
    let value = number(args, call, key)?.ok_or_else(|| format!("{call}: {key} is required"))?;
    if value > 0.0 { Ok(value) } else { Err(format!("{call}: {key} must be above 0, not {value}")) }
}

fn font_size(args: &Value, call: &str) -> Result<f32, String> {
    positive(args, call, "fontSize").map(|size| size as f32)
}

fn shape_of(args: &Value, call: &str, font_size: f32) -> Result<TextShape, String> {
    let text = args["text"].as_str().ok_or_else(|| format!("{call}: text must be a string"))?;
    let weight = number(args, call, "fontWeight")?.unwrap_or(400.0);
    if !(1.0..=1000.0).contains(&weight) {
        return Err(format!("{call}: fontWeight must be from 1 to 1000, not {weight}"));
    }
    let italic = match args["fontStyle"].as_str() {
        None | Some("normal") => false,
        Some("italic") => true,
        Some(other) => return Err(format!("{call}: fontStyle must be \"normal\" or \"italic\", not \"{other}\"")),
    };
    let variant = match &args["fontVariant"] {
        Value::Null => FontVariant::default(),
        value => value
            .as_str()
            .and_then(FontVariant::parse)
            .ok_or_else(|| format!("{call}: fontVariant must be font variant names, not {value}"))?,
    };
    let variations = match &args["fontVariationSettings"] {
        Value::Null => FontVariationSettings::default(),
        value => value
            .as_str()
            .and_then(FontVariationSettings::parse)
            .ok_or_else(|| format!("{call}: fontVariationSettings must be CSS axis settings, not {value}"))?,
    };
    let line_height = number(args, call, "lineHeight")?.unwrap_or(0.0);
    if line_height < 0.0 {
        return Err(format!("{call}: lineHeight must not be below 0, not {line_height}"));
    }
    let max_width = match number(args, call, "maxWidth")? {
        None => None,
        Some(width) if width > 0.0 => Some(width as f32),
        Some(width) => return Err(format!("{call}: maxWidth must be above 0, not {width}")),
    };
    let align = match args["align"].as_str() {
        None | Some("left") | Some("start") => TextAlign::Left,
        Some("center") => TextAlign::Center,
        Some("right") | Some("end") => TextAlign::Right,
        Some("justify") => TextAlign::Justify,
        Some(other) => return Err(format!("{call}: align must be left, center, right or justify, not \"{other}\"")),
    };
    Ok(TextShape {
        text: text.to_owned(),
        family: args["fontFamily"].as_str().map(str::to_owned),
        font_size,
        font_weight: weight as u16,
        italic,
        variant,
        variations,
        letter_spacing: number(args, call, "letterSpacing")?.unwrap_or(0.0) as f32,
        line_height: line_height as f32,
        align,
        max_width,
        max_lines: lines_of(args, call, "maxLines")?,
    })
}

fn lines_of(args: &Value, call: &str, key: &str) -> Result<u32, String> {
    match number(args, call, key)? {
        None => Ok(0),
        Some(count) if count >= 0.0 && count.fract() == 0.0 && count <= f64::from(u32::MAX) => Ok(count as u32),
        Some(count) => Err(format!("{call}: {key} must be a whole number from 0, not {count}")),
    }
}

fn measure(args: &Value, kit: &Kit) -> Result<Value, String> {
    const CALL: &str = "measure-text";
    let fonts = registry(kit, CALL)?;
    let mut shape = shape_of(args, CALL, font_size(args, CALL)?)?;
    let mut shaper = TextShaper::new(fonts);
    let balance = args["balance"] == true;
    if args["hyphenate"] == "en-US" && shape.max_width.is_some() {
        let dictionary = ENGLISH.as_ref().map_err(|error| format!("{CALL}: {error}"))?;
        shape = hyphenated(&mut shaper, shape, dictionary, balance);
    } else if balance {
        shape.max_width = balanced_width(&mut shaper, &shape);
    }
    let shaped = shaper.shape(&shape, &[]);
    let lines: Vec<Value> = shaped.lines.iter().map(|line| json!({ "text": line.text, "width": line.width })).collect();
    Ok(json!({
        "width": shaped.width,
        "height": shaped.height,
        "ascent": shaped.ascent,
        "descent": shaped.descent,
        "lines": lines,
    }))
}

fn bounds(args: &Value, kit: &Kit) -> Result<Value, String> {
    const CALL: &str = "text-bounds";
    let fonts = registry(kit, CALL)?;
    let shape = shape_of(args, CALL, font_size(args, CALL)?)?;
    let [width, left, right, ascent, descent] = TextShaper::new(fonts).glyph_bounds(&shape);
    Ok(json!({
        "width": width,
        "actualBoundingBoxLeft": left,
        "actualBoundingBoxRight": right,
        "actualBoundingBoxAscent": ascent,
        "actualBoundingBoxDescent": descent,
    }))
}

fn outline(args: &Value, kit: &Kit) -> Result<Value, String> {
    const CALL: &str = "useTextOutline";
    let fonts = registry(kit, CALL)?;
    let size = font_size(args, CALL)?;
    let shape = shape_of(args, CALL, size)?;
    if shape.text.contains(['\n', '\r']) {
        return Err(format!("{CALL}: text must be one line"));
    }
    let length = shape.text.chars().count();
    if length > MAX_OUTLINE_CHARS {
        return Err(format!("{CALL}: text must be at most {MAX_OUTLINE_CHARS} characters, not {length}"));
    }
    let family = shape.family.as_deref().unwrap_or(DEFAULT_FONT_FAMILY);
    let found =
        fonts.text_outline(&shape.text, family, shape.font_weight, size).map_err(|error| format!("{CALL}: {error}"))?;
    let contours: Vec<Vec<f32>> = found
        .glyph_origins
        .iter()
        .enumerate()
        .flat_map(|(glyph, &[left, up])| {
            let flipped =
                move |contour: &Vec<[f32; 2]>| contour.iter().flat_map(|&[x, y]| [x + left, -y - up]).collect();
            found.glyph(glyph).iter().map(flipped)
        })
        .collect();
    Ok(json!({ "contours": contours, "glyphEnds": found.glyph_ends, "advance": found.advance }))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Granularity {
    Char,
    Word,
    Line,
}

fn granularity(args: &Value, text: &str) -> Result<Granularity, String> {
    match args["by"].as_str().unwrap_or("char") {
        "char" if joins_across_letters(text) => Ok(Granularity::Word),
        "char" => Ok(Granularity::Char),
        "word" => Ok(Granularity::Word),
        "line" => Ok(Granularity::Line),
        other => Err(format!("text-units: by must be char, word or line, not \"{other}\"")),
    }
}

#[derive(Clone, Debug, Default)]
struct Unit {
    text: String,
    line: usize,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

fn placed(boxes: &[ShapedBox], ranges: usize) -> Vec<Unit> {
    let mut units = Vec::with_capacity(ranges);
    let mut cells = boxes.iter().peekable();
    for range in 0..ranges {
        let before = units.len();
        while let Some(cell) = cells.next_if(|cell| cell.range == range) {
            units.push(Unit {
                text: cell.text.clone(),
                line: cell.line,
                x: cell.x,
                y: cell.y,
                width: cell.width,
                height: cell.height,
            });
        }
        if units.len() == before {
            let anchor = units.last().cloned().unwrap_or_default();
            units.push(Unit {
                text: String::new(),
                line: anchor.line,
                x: anchor.x + anchor.width,
                y: anchor.y,
                width: 0.0,
                height: anchor.height,
            });
        }
    }
    units
}

fn units(args: &Value, kit: &Kit) -> Result<Value, String> {
    const CALL: &str = "text-units";
    let fonts = registry(kit, CALL)?;
    let shape = shape_of(args, CALL, font_size(args, CALL)?)?;
    let by = granularity(args, &shape.text)?;
    let spans = match by {
        Granularity::Char => grapheme_ranges(&shape.text),
        Granularity::Word => word_ranges(&shape.text),
        Granularity::Line => Vec::new(),
    };
    let ranges = to_utf16(&shape.text, &spans);
    let shaped = TextShaper::new(fonts).shape(&shape, &ranges);
    let units: Vec<Value> = match by {
        Granularity::Line => shaped
            .lines
            .iter()
            .enumerate()
            .map(|(index, line)| {
                json!({ "text": line.text, "line": index, "x": line.x, "y": line.y, "width": line.width, "height": line.height })
            })
            .collect(),
        Granularity::Char | Granularity::Word => placed(&shaped.boxes, ranges.len())
            .iter()
            .map(|unit| {
                json!({ "text": unit.text, "line": unit.line, "x": unit.x, "y": unit.y, "width": unit.width, "height": unit.height })
            })
            .collect(),
    };
    let by = match by {
        Granularity::Char => "char",
        Granularity::Word => "word",
        Granularity::Line => "line",
    };
    Ok(json!({
        "by": by,
        "width": shaped.width,
        "height": shaped.height,
        "ascent": shaped.ascent,
        "descent": shaped.descent,
        "units": units,
    }))
}

fn fit(args: &Value, kit: &Kit) -> Result<Value, String> {
    const CALL: &str = "fit-text";
    let fonts = registry(kit, CALL)?;
    let width = positive(args, CALL, "width")? as f32;
    let lines = lines_of(args, CALL, "lines")?;
    let smallest = positive(args, CALL, "minSize")? as f32;
    let largest = positive(args, CALL, "maxSize")? as f32;
    if largest < smallest {
        return Err(format!("{CALL}: maxSize {largest} is below minSize {smallest}"));
    }
    let shape = shape_of(args, CALL, smallest)?;
    let mut shaper = TextShaper::new(fonts);
    let size = largest_size(&mut shaper, &shape, width, lines, smallest, largest);
    if args["balance"] != true || lines < 2 {
        return Ok(json!({ "fontSize": size }));
    }
    let sized = TextShape { font_size: size, max_width: Some(width), ..shape };
    Ok(json!({ "fontSize": size, "width": balanced_width(&mut shaper, &sized) }))
}

fn largest_size(
    shaper: &mut TextShaper<'_>,
    shape: &TextShape,
    width: f32,
    lines: u32,
    smallest: f32,
    largest: f32,
) -> f32 {
    let mut fits = |size: f32| fits_at(shaper, shape, size, width, lines);
    if !fits(smallest) {
        return smallest;
    }
    if fits(largest) {
        return largest;
    }
    let (mut low, mut high) = (smallest, largest);
    for _ in 0..FIT_STEPS {
        let middle = (low + high) / 2.0;
        if fits(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    (low * 100.0).floor() / 100.0
}

fn balanced_width(shaper: &mut TextShaper<'_>, shape: &TextShape) -> Option<f32> {
    let limit = shape.max_width?;
    let mut trial = TextShape { max_lines: 0, ..shape.clone() };
    let greedy = shaper.shape(&trial, &[]);
    let count = greedy.lines.len();
    let truncated = shape.max_lines > 0 && count > shape.max_lines as usize;
    if count < 2 || truncated || greedy.min_width >= limit {
        return shape.max_width;
    }
    let (mut low, mut high) = (greedy.min_width.ceil(), limit);
    for _ in 0..FIT_STEPS {
        let middle = (low + high) / 2.0;
        trial.max_width = Some(middle);
        if shaper.shape(&trial, &[]).lines.len() <= count {
            high = middle;
        } else {
            low = middle;
        }
    }
    Some(high.ceil().min(limit))
}

fn hyphenated(shaper: &mut TextShaper<'_>, shape: TextShape, dictionary: &Standard, balance: bool) -> TextShape {
    let Some(limit) = shape.max_width else { return shape };
    let (mut lines, _) = hyphen_lines(shaper, &shape, limit, dictionary, None, false);
    let count = lines.len();
    let kept = shape.max_lines as usize;
    if balance && count > 1 && (kept == 0 || count <= kept) {
        let (mut low, mut high) = (1.0, limit);
        for _ in 0..FIT_STEPS {
            let middle = (low + high) / 2.0;
            let (trial, whole) = hyphen_lines(shaper, &shape, middle, dictionary, Some(count), true);
            if whole && trial.len() <= count {
                (high, lines) = (middle, trial);
            } else {
                low = middle;
            }
        }
    }
    if kept > 0 {
        lines.truncate(kept);
    }
    TextShape { text: lines.join("\n"), max_width: None, max_lines: 0, ..shape }
}

fn hyphen_lines(
    shaper: &mut TextShaper<'_>,
    shape: &TextShape,
    width: f32,
    dictionary: &Standard,
    max_lines: Option<usize>,
    abort_on_broken: bool,
) -> (Vec<String>, bool) {
    let mut lines = Vec::new();
    let mut whole = true;
    let mut trial = TextShape { max_width: Some(width), max_lines: 0, ..shape.clone() };
    for paragraph in shape.text.split('\n') {
        let mut rest = paragraph;
        loop {
            if max_lines.is_some_and(|max| lines.len() >= max) {
                return (lines, false);
            }
            trial.max_width = Some(width);
            let wrapped = first_lines(shaper, &mut trial, rest);
            let [first, second, ..] = wrapped.as_slice() else {
                lines.push(rest.to_owned());
                break;
            };
            let next = byte_at(rest, second.start);
            let letter = |c: char| c.is_alphabetic() && !breaks_anywhere(c);
            let inside = rest[..next].ends_with(letter) && rest[next..].starts_with(letter);
            let start = if inside {
                rest[..next].trim_end_matches(char::is_alphabetic).len()
            } else {
                next + rest[next..].find(|c: char| c.is_alphabetic() || c.is_whitespace()).unwrap_or(0)
            };
            let word = &rest[start..];
            let word = &word[..word.find(|c: char| !c.is_alphabetic()).unwrap_or(word.len())];
            trial.max_width = None;
            let cut = dictionary.hyphenate(word).breaks.into_iter().rev().map(|at| start + at).find(|&at| {
                trial.text = format!("{}-", &rest[..at]);
                shaper.shape(&trial, &[]).width <= width
            });
            match cut {
                Some(at) => {
                    lines.push(format!("{}-", &rest[..at]));
                    rest = &rest[at..];
                }
                None => {
                    let word_start = rest[..start]
                        .char_indices()
                        .rfind(|&(_, c)| breaks_after(c))
                        .map(|(at, c)| at + c.len_utf8())
                        .filter(|&at| inside && !rest[..at].trim().is_empty());
                    let (line, next) = match word_start {
                        Some(at) => (&rest[..at], at),
                        None => {
                            whole &= !inside;
                            if abort_on_broken && !whole {
                                return (lines, false);
                            }
                            (first.text.as_str(), next)
                        }
                    };
                    lines.push(line.trim_end().to_owned());
                    rest = &rest[next..];
                }
            }
        }
    }
    (lines, whole)
}

fn first_lines(shaper: &mut TextShaper<'_>, trial: &mut TextShape, rest: &str) -> Vec<ShapedLine> {
    let mut take = trial.max_width.map_or(0.0, |width| 6.0 * width / trial.font_size).max(32.0) as usize;
    loop {
        let from = (take.min(rest.len())..rest.len()).find(|&at| rest.is_char_boundary(at)).unwrap_or(rest.len());
        let end = rest[from..]
            .char_indices()
            .find(|&(_, c)| breaks_after(c) || breaks_anywhere(c))
            .map_or(rest.len(), |(at, c)| from + at + c.len_utf8());
        trial.text = rest[..end].to_owned();
        let lines = shaper.shape(trial, &[]).lines;
        if lines.len() > 2 || end == rest.len() {
            return lines;
        }
        take = take.saturating_mul(2);
    }
}

fn breaks_after(character: char) -> bool {
    matches!(character, '-' | '\u{2014}') || character.is_whitespace() && !matches!(character, '\u{A0}' | '\u{202F}')
}

fn breaks_anywhere(character: char) -> bool {
    matches!(
        character as u32,
        0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1780..=0x17FF | 0x2E80..=0xA4CF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF
        | 0x20000..=0x3FFFF
    )
}

fn byte_at(text: &str, utf16: u32) -> usize {
    if text.is_ascii() {
        return (utf16 as usize).min(text.len());
    }
    let mut seen = 0;
    for (byte, character) in text.char_indices() {
        if seen >= utf16 {
            return byte;
        }
        seen += character.len_utf16() as u32;
    }
    text.len()
}

fn fits_at(shaper: &mut TextShaper<'_>, shape: &TextShape, size: f32, width: f32, lines: u32) -> bool {
    let trial = TextShape { font_size: size, max_width: (lines > 1).then_some(width), max_lines: 0, ..shape.clone() };
    let shaped = shaper.shape(&trial, &[]);
    shaped.lines.len() <= lines.max(1) as usize && shaped.lines.iter().all(|line| line.width <= width)
}

fn text_fit(args: &Value, kit: &Kit) -> Result<Value, String> {
    const CALL: &str = "text-fit";
    let fonts = registry(kit, CALL)?;
    let width = positive(args, CALL, "width")? as f32;
    let suffix = args["suffix"].as_str().ok_or_else(|| format!("{CALL}: suffix must be a string"))?;
    let shape = shape_of(args, CALL, font_size(args, CALL)?)?;
    let (text, fitted, truncated) = fit_line(&mut TextShaper::new(fonts), &shape, width, suffix);
    Ok(json!({ "text": text, "width": fitted, "truncated": truncated }))
}

fn line_width(shaper: &mut TextShaper<'_>, shape: &TextShape, text: &str) -> f32 {
    let trial = TextShape { text: text.to_owned(), max_width: None, max_lines: 0, ..shape.clone() };
    shaper.shape(&trial, &[]).lines.iter().map(|line| line.width).fold(0.0, f32::max)
}

fn fit_line(shaper: &mut TextShaper<'_>, shape: &TextShape, width: f32, suffix: &str) -> (String, f32, bool) {
    let full = line_width(shaper, shape, &shape.text);
    if full <= width {
        return (shape.text.clone(), full, false);
    }
    let clusters = grapheme_ranges(&shape.text);
    let cut = |count: usize| {
        let end = if count == 0 { 0 } else { clusters[count - 1].end };
        format!("{}{suffix}", shape.text[..end].trim_end())
    };
    let (mut low, mut high) = (0, clusters.len());
    while high - low > 1 {
        let middle = (low + high) / 2;
        if line_width(shaper, shape, &cut(middle)) <= width {
            low = middle;
        } else {
            high = middle;
        }
    }
    let text = cut(low);
    let fitted = line_width(shaper, shape, &text);
    if fitted <= width { (text, fitted, true) } else { (String::new(), 0.0, true) }
}

pub(crate) fn to_utf16(text: &str, ranges: &[Range<usize>]) -> Vec<(u32, u32)> {
    let mut units = 0u32;
    let mut at = 0usize;
    ranges
        .iter()
        .map(|range| {
            units += text[at..range.start].encode_utf16().count() as u32;
            let start = units;
            units += text[range.start..range.end].encode_utf16().count() as u32;
            at = range.end;
            (start, units)
        })
        .collect()
}

pub(crate) fn word_ranges(text: &str) -> Vec<Range<usize>> {
    let mut words: Vec<Range<usize>> = Vec::new();
    let mut open = false;
    for (index, character) in text.char_indices() {
        if character.is_whitespace() {
            open = false;
        } else if open {
            if let Some(word) = words.last_mut() {
                word.end = index + character.len_utf8();
            }
        } else {
            words.push(index..index + character.len_utf8());
            open = true;
        }
    }
    words
}

pub(crate) fn grapheme_ranges(text: &str) -> Vec<Range<usize>> {
    text.grapheme_indices(true).map(|(start, cluster)| start..start + cluster.len()).collect()
}

pub(crate) fn joins_across_letters(text: &str) -> bool {
    text.chars().any(|character| {
        matches!(
            character as u32,
            0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0x0900..=0x0DFF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF
            | 0x0F00..=0x0FFF
            | 0x1000..=0x109F
            | 0x1780..=0x17FF
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clusters(text: &str) -> Vec<&str> {
        grapheme_ranges(text).into_iter().map(|range| &text[range]).collect()
    }

    #[test]
    fn combining_marks_emoji_sequences_and_flags_stay_whole() {
        assert_eq!(clusters("e\u{301}x"), vec!["e\u{301}", "x"]);
        assert_eq!(clusters("\u{1F44D}\u{1F3FD}!"), vec!["\u{1F44D}\u{1F3FD}", "!"]);
        assert_eq!(clusters("\u{1F469}\u{200D}\u{1F4BB}."), vec!["\u{1F469}\u{200D}\u{1F4BB}", "."]);
        assert_eq!(clusters("\u{1F1FA}\u{1F1F8}\u{1F1EB}\u{1F1F7}"), vec!["\u{1F1FA}\u{1F1F8}", "\u{1F1EB}\u{1F1F7}"]);
        assert_eq!(clusters("a\r\nb"), vec!["a", "\r\n", "b"]);
        assert_eq!(clusters("\u{5E9}\u{5C1}\u{5D0}"), vec!["\u{5E9}\u{5C1}", "\u{5D0}"]);
    }

    #[test]
    fn words_split_on_white_space_only() {
        let text = "ab  cd\te";
        let words: Vec<&str> = word_ranges(text).into_iter().map(|range| &text[range]).collect();
        assert_eq!(words, vec!["ab", "cd", "e"]);
    }

    #[test]
    fn utf16_ranges_count_surrogate_pairs_as_two_units() {
        let text = "a\u{1F600}b";
        assert_eq!(to_utf16(text, &grapheme_ranges(text)), vec![(0, 1), (1, 3), (3, 4)]);
    }

    #[test]
    fn arabic_and_indic_text_is_split_by_word_not_by_character() {
        assert!(joins_across_letters("مرحبا"));
        assert!(joins_across_letters("नमस्ते"));
        assert!(!joins_across_letters("hello 世界"));
    }

    #[test]
    fn balancing_keeps_the_line_count_and_whole_words() {
        let registry = FontRegistry::new(false);
        let mut shaper = TextShaper::new(&registry);
        let args = json!({ "text": "An extraordinarily long word", "fontSize": 40, "maxWidth": 400 });
        let shape = shape_of(&args, "measure-text", 40.0).expect("a shape");
        let greedy = shaper.shape(&shape, &[]);
        let width = balanced_width(&mut shaper, &shape);
        let even = shaper.shape(&TextShape { max_width: width, ..shape.clone() }, &[]);
        assert_eq!(even.lines.len(), greedy.lines.len());
        assert!(even.lines.iter().any(|line| line.text.contains("extraordinarily")), "{:?}", even.lines);
        let cut = TextShape { max_lines: 1, ..shape.clone() };
        assert_eq!(balanced_width(&mut shaper, &cut), cut.max_width, "truncated text is left alone");
    }

    #[test]
    fn hyphenated_lines_fit_and_lose_no_letter() {
        let registry = FontRegistry::new(false);
        let mut shaper = TextShaper::new(&registry);
        let dictionary = ENGLISH.as_ref().expect("the embedded dictionary");
        let text = "Representative internationalisation, unquestionably!\n\nxyzzyqwrtplkjhgfdsmnbvcz end";
        let shape = TextShape { max_width: Some(150.0), ..plain(text) };
        for balance in [false, true] {
            let broken = hyphenated(&mut shaper, shape.clone(), dictionary, balance);
            let letters = |text: &str| text.chars().filter(|c| !c.is_whitespace() && *c != '-').collect::<String>();
            assert_eq!(letters(&broken.text), letters(text));
            assert!(broken.text.contains("-\n"), "{}", broken.text);
            for line in shaper.shape(&broken, &[]).lines {
                assert!(line.width <= 150.0, "{:?} in {}", line, broken.text);
            }
        }
        let cut = TextShape { max_lines: 2, ..shape };
        assert_eq!(hyphenated(&mut shaper, cut, dictionary, true).text.lines().count(), 2);
    }

    fn cuts_inside_words(original: &str, broken: &str) -> Vec<String> {
        let mut rest = original;
        let mut cuts = Vec::new();
        for line in broken.lines() {
            let hyphen = line.ends_with('-') && !rest.trim_start().starts_with(line);
            let shown = if hyphen { &line[..line.len() - 1] } else { line };
            rest = rest.trim_start().strip_prefix(shown).expect("lines follow the text");
            let before = shown.chars().next_back().is_some_and(char::is_alphabetic);
            if !hyphen && before && rest.starts_with(char::is_alphabetic) {
                cuts.push(line.to_owned());
            }
        }
        cuts
    }

    #[test]
    fn a_long_word_after_other_words_moves_down_before_it_is_split() {
        let registry = FontRegistry::new(false);
        let mut shaper = TextShaper::new(&registry);
        let dictionary = ENGLISH.as_ref().expect("the embedded dictionary");
        let texts = ["We expect a representative understanding", "\"internationalisation,\" (representative)"];
        for text in texts {
            for width in [170.0_f32, 180.0, 190.0, 200.0] {
                for balance in [false, true] {
                    let shape = TextShape { max_width: Some(width), font_size: 40.0, ..plain(text) };
                    let broken = hyphenated(&mut shaper, shape, dictionary, balance).text;
                    assert_eq!(cuts_inside_words(text, &broken), Vec::<String>::new(), "{width} {balance}: {broken:?}");
                    assert!(!broken.lines().any(|line| line.ends_with('(')), "{width} {balance}: {broken:?}");
                }
            }
        }
    }

    #[test]
    fn hyphen_lines_aborts_when_exceeding_max_lines_or_breaking_a_word() {
        let registry = FontRegistry::new(false);
        let mut shaper = TextShaper::new(&registry);
        let dictionary = ENGLISH.as_ref().expect("the embedded dictionary");
        let text = "Representative internationalisation\nunquestionably here";
        let shape = plain(text);
        let (full, full_whole) = hyphen_lines(&mut shaper, &shape, 150.0, dictionary, None, false);
        assert!(full.len() > 2);
        let (aborted, aborted_whole) = hyphen_lines(&mut shaper, &shape, 150.0, dictionary, Some(2), true);
        assert!(!aborted_whole);
        assert_eq!(aborted.len(), 2);
        let (exact, exact_whole) = hyphen_lines(&mut shaper, &shape, 150.0, dictionary, Some(full.len()), true);
        assert_eq!(exact_whole, full_whole);
        assert_eq!(exact, full);
        let unbreakable = plain("xyzzyqwrtplkjhgfdsmnbvcz");
        let (_, broken_whole) = hyphen_lines(&mut shaper, &unbreakable, 20.0, dictionary, None, false);
        assert!(!broken_whole);
        let (broken_early, broken_early_whole) = hyphen_lines(&mut shaper, &unbreakable, 20.0, dictionary, None, true);
        assert!(!broken_early_whole);
        assert!(broken_early.is_empty());
        assert_eq!(byte_at("hello", 3), 3);
        assert_eq!(byte_at("hello", 9), 5);
        assert_eq!(byte_at("a\u{1F600}b", 3), 5);
    }

    #[test]
    fn hyphenating_takes_time_in_proportion_to_the_text() {
        let registry = FontRegistry::new(false);
        let mut shaper = TextShaper::new(&registry);
        let dictionary = ENGLISH.as_ref().expect("the embedded dictionary");
        let mut seconds = |words: usize| {
            let shape = TextShape { max_width: Some(200.0), ..plain(&"representative ".repeat(words)) };
            (0..3)
                .map(|_| {
                    let start = std::time::Instant::now();
                    hyphenated(&mut shaper, shape.clone(), dictionary, false);
                    start.elapsed().as_secs_f64()
                })
                .fold(f64::MAX, f64::min)
        };
        let (short, long) = (seconds(100), seconds(800));
        assert!(long < short * 20.0, "8 times the text took {:.0} times as long", long / short);
    }

    #[test]
    fn a_fit_answer_never_overflows_the_width_it_fits() {
        let registry = FontRegistry::new(false);
        let shape = TextShape {
            text: "Fitting text".to_owned(),
            family: None,
            font_size: 8.0,
            font_weight: 400,
            italic: false,
            variant: FontVariant::default(),
            variations: FontVariationSettings::default(),
            letter_spacing: 0.0,
            line_height: 0.0,
            align: TextAlign::Left,
            max_width: None,
            max_lines: 0,
        };
        let mut shaper = TextShaper::new(&registry);
        assert!(fits_at(&mut shaper, &shape, 8.0, 300.0, 1));
        assert!(!fits_at(&mut shaper, &shape, 400.0, 300.0, 1));
    }

    fn plain(text: &str) -> TextShape {
        TextShape {
            text: text.to_owned(),
            family: None,
            font_size: 20.0,
            font_weight: 400,
            italic: false,
            variant: FontVariant::default(),
            variations: FontVariationSettings::default(),
            letter_spacing: 0.0,
            line_height: 0.0,
            align: TextAlign::Left,
            max_width: None,
            max_lines: 0,
        }
    }

    #[test]
    fn a_line_too_wide_is_cut_at_a_cluster_and_ends_with_its_suffix() {
        let registry = FontRegistry::new(false);
        let mut shaper = TextShaper::new(&registry);
        let shape = plain("Hello wonderful world");
        let (text, width, truncated) = fit_line(&mut shaper, &shape, 120.0, "…");
        assert!(truncated && text.ends_with('…') && width <= 120.0 && width > 60.0, "{text:?} {width}");
        assert!("Hello wonderful world".starts_with(text.trim_end_matches('…')), "{text:?}");
        let (clipped, clipped_width, _) = fit_line(&mut shaper, &shape, 120.0, "");
        assert!(clipped.len() > text.len() - '…'.len_utf8() && clipped_width <= 120.0, "{clipped:?}");
        let (custom, _, _) = fit_line(&mut shaper, &shape, 120.0, "~");
        assert!(custom.ends_with('~'), "{custom:?}");
        assert_eq!(fit_line(&mut shaper, &plain("Hi"), 120.0, "…").0, "Hi");
        assert!(!fit_line(&mut shaper, &plain("Hi"), 120.0, "…").2);
    }

    #[test]
    fn a_newline_adds_no_repeated_unit() {
        let registry = FontRegistry::new(false);
        let text = "a\nb";
        let ranges = to_utf16(text, &grapheme_ranges(text));
        let shaped = TextShaper::new(&registry).shape(&plain(text), &ranges);
        let units = placed(&shaped.boxes, ranges.len());
        assert_eq!(units.len(), 3, "one unit per character");
        let visible: Vec<String> =
            units.iter().map(|unit| unit.text.trim().to_owned()).filter(|t| !t.is_empty()).collect();
        assert_eq!(visible, ["a", "b"]);
    }

    #[test]
    fn a_range_without_a_box_adds_an_empty_unit_after_the_one_before_it() {
        let cell = |range: usize, x: f32| ShapedBox {
            range,
            text: "a".to_owned(),
            line: 0,
            x,
            y: 0.0,
            width: 10.0,
            height: 20.0,
        };
        let units = placed(&[cell(0, 0.0), cell(2, 20.0)], 3);
        let texts: Vec<&str> = units.iter().map(|unit| unit.text.as_str()).collect();
        assert_eq!(texts, ["a", "", "a"]);
        assert_eq!(units[1].x, 10.0);
        assert_eq!(units[1].width, 0.0);
    }

    #[test]
    fn thai_vowels_and_joiners_keep_their_clusters() {
        assert_eq!(clusters("\u{e01}\u{e33}x"), vec!["\u{e01}\u{e33}", "x"]);
        assert_eq!(clusters("a\u{200d}b"), vec!["a\u{200d}", "b"]);
        assert_eq!(clusters("\u{1100}\u{1161}\u{11a8}"), vec!["\u{1100}\u{1161}\u{11a8}"]);
    }
}
