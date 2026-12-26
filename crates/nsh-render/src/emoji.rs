use std::{
    borrow::Cow,
    sync::atomic::{AtomicBool, Ordering},
};

use roxmltree::{Document, ParsingOptions};
use unicode_properties::{EmojiStatus, UnicodeEmoji};
use unicode_segmentation::UnicodeSegmentation;

use crate::svg_motion::escaped;

const EMOJI_STYLE: char = '\u{FE0F}';
const TEXT_STYLE: char = '\u{FE0E}';

static JOINED_WARNED: AtomicBool = AtomicBool::new(false);

pub fn emoji_font_advice(character: char) -> Option<&'static str> {
    (character.emoji_status() != EmojiStatus::NonEmoji).then_some(
        "To get the same emoji on every machine, run `supermotion fonts add \"Noto Color Emoji\"`, then add `import \"./fonts/NotoColorEmoji-400.ttf\";` to the composition.",
    )
}

pub(crate) fn runs(text: &str) -> impl Iterator<Item = (bool, &str)> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let mut iter = rest.grapheme_indices(true);
        let (_, first) = iter.next()?;
        let coloured = is_emoji(first);
        let end = iter.find(|(_, cluster)| is_emoji(cluster) != coloured).map_or(rest.len(), |(index, _)| index);
        let (run, after) = rest.split_at(end);
        rest = after;
        Some((coloured, run))
    })
}

// why: Unicode draws a character in colour when U+FE0F follows it or its Emoji_Presentation is Yes.
fn is_emoji(cluster: &str) -> bool {
    use EmojiStatus::*;
    !cluster.is_ascii()
        && !cluster.contains(TEXT_STYLE)
        && cluster.chars().any(|c| {
            c == EMOJI_STYLE
                || matches!(
                    c.emoji_status(),
                    EmojiPresentation
                        | EmojiPresentationAndModifierBase
                        | EmojiPresentationAndEmojiComponent
                        | EmojiPresentationAndModifierAndEmojiComponent
                )
        })
}

pub(crate) fn name_font_in_svg<'a>(svg: &'a [u8], family: Option<&str>) -> Cow<'a, [u8]> {
    let named = family.zip(std::str::from_utf8(svg).ok()).and_then(|(family, text)| named_font(text, family));
    named.map_or(Cow::Borrowed(svg), |text| Cow::Owned(text.into_bytes()))
}

fn named_font(svg: &str, family: &str) -> Option<String> {
    if svg.is_ascii() || !runs(svg).any(|(coloured, _)| coloured) {
        return None;
    }
    let options = ParsingOptions { allow_dtd: true, ..ParsingOptions::default() };
    let page = Document::parse_with_options(svg, options).ok()?;
    let family = escaped(family);
    let mut out = String::with_capacity(svg.len() + 64);
    let mut copied = 0;
    for node in page.descendants().filter(|node| node.is_text()) {
        let source = &svg[node.range()];
        if source.contains("<![CDATA[") || !node.ancestors().any(|node| node.has_tag_name("text")) {
            continue;
        }
        out.push_str(&svg[copied..node.range().start]);
        copied = node.range().end;
        for (coloured, run) in runs(source) {
            if coloured {
                warn_of_joined(run);
                out.push_str("<tspan font-family=\"");
                out.push_str(&family);
                out.push_str("\">");
                for c in run.chars() {
                    if c != EMOJI_STYLE && c != '\u{200D}' {
                        out.push(c);
                    }
                }
                out.push_str("</tspan>");
            } else {
                out.push_str(run);
            }
        }
    }
    out.push_str(&svg[copied..]);
    Some(out)
}

// why: Skia's SVG text places one glyph per character, so an emoji made of several shows its parts.
fn warn_of_joined(run: &str) {
    let parts = |cluster: &&str| cluster.chars().filter(|&c| c != EMOJI_STYLE).count() > 1;
    if let Some(joined) = run.graphemes(true).find(parts)
        && !JOINED_WARNED.swap(true, Ordering::Relaxed)
    {
        eprintln!(
            "warning: SVG text draws \"{joined}\" as separate pictures. Flags, skin tones and joined emoji need a <Text>, or an image of the emoji in the SVG."
        );
    }
}
