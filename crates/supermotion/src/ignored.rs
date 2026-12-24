use std::{collections::BTreeSet, path::Path};

use crate::{
    app_log::IgnoredImage,
    review::{Finding, Severity},
    tsx_scan::{SourceFile, style_sites},
};

const E_IMAGE: &str = "MOTION_E007";
const W_STYLE: &str = "MOTION_W016";

const STYLE_KEYS: &[&str] = &[
    "display",
    "boxSizing",
    "position",
    "flexDirection",
    "flexWrap",
    "flex",
    "flexGrow",
    "flexShrink",
    "flexBasis",
    "justifyContent",
    "alignItems",
    "alignSelf",
    "alignContent",
    "width",
    "height",
    "minWidth",
    "minHeight",
    "maxWidth",
    "maxHeight",
    "aspectRatio",
    "top",
    "right",
    "bottom",
    "left",
    "margin",
    "marginHorizontal",
    "marginVertical",
    "marginTop",
    "marginRight",
    "marginBottom",
    "marginLeft",
    "padding",
    "paddingHorizontal",
    "paddingVertical",
    "paddingTop",
    "paddingRight",
    "paddingBottom",
    "paddingLeft",
    "gap",
    "rowGap",
    "columnGap",
    "borderWidth",
    "borderTopWidth",
    "borderRightWidth",
    "borderBottomWidth",
    "borderLeftWidth",
    "zIndex",
    "boxShadow",
    "backgroundImage",
    "filter",
    "backdropFilter",
    "maskImage",
    "clipPath",
    "glassEffect",
    "glassTintColor",
    "mixBlendMode",
    "outlineWidth",
    "outlineColor",
    "outlineStyle",
    "outlineOffset",
    "visibility",
    "cursor",
    "transitionProperty",
    "transitionDuration",
    "transitionDelay",
    "transitionTimingFunction",
    "animationName",
    "animationDuration",
    "animationDelay",
    "animationTimingFunction",
    "animationIterationCount",
    "animationFrameRate",
    "textDecorationStyle",
    "textDecorationThickness",
    "textUnderlineOffset",
    "fontSmoothing",
    "gridTemplateColumns",
    "gridTemplateRows",
    "gridAutoColumns",
    "gridAutoRows",
    "gridAutoFlow",
    "gridColumn",
    "gridColumnStart",
    "gridColumnEnd",
    "gridRow",
    "gridRowStart",
    "gridRowEnd",
    "justifyItems",
    "justifySelf",
    "direction",
    "marginStart",
    "marginEnd",
    "paddingStart",
    "paddingEnd",
    "start",
    "end",
    "borderStartWidth",
    "borderEndWidth",
    "borderStartColor",
    "borderEndColor",
    "borderTopStartRadius",
    "borderTopEndRadius",
    "borderBottomEndRadius",
    "borderBottomStartRadius",
    "backgroundColor",
    "borderRadius",
    "borderTopLeftRadius",
    "borderTopRightRadius",
    "borderBottomRightRadius",
    "borderBottomLeftRadius",
    "borderColor",
    "borderTopColor",
    "borderRightColor",
    "borderBottomColor",
    "borderLeftColor",
    "borderStyle",
    "borderCurve",
    "tintColor",
    "accentColor",
    "objectFit",
    "objectPosition",
    "imageRendering",
    "backfaceVisibility",
    "translate",
    "rotate",
    "scale",
    "transform",
    "transformOrigin",
    "opacity",
    "overflow",
    "color",
    "fontSize",
    "fontWeight",
    "lineHeight",
    "fontFamily",
    "fontStyle",
    "letterSpacing",
    "textDecorationLine",
    "textDecorationColor",
    "writingDirection",
    "textAlignVertical",
    "fontFeatureSettings",
    "fontVariant",
    "textShadow",
    "textTransform",
    "textAlign",
    "textIndent",
    "placeholderColor",
    "selectionColor",
    "caretColor",
    "fill",
    "stroke",
    "strokeWidth",
    "strokeDasharray",
    "numberOfLines",
    "textOverflow",
    "userSelect",
    "pointerEvents",
    "verticalAlign",
];

pub(crate) fn findings(warnings: &[String], files: &[SourceFile], entry: &Path) -> Vec<Finding> {
    let unique: BTreeSet<&str> = warnings.iter().map(String::as_str).collect();
    unique
        .into_iter()
        .flat_map(|warning| match IgnoredImage::parse(warning) {
            Some(image) => vec![image_finding(&image, entry)],
            None => IgnoredStyle::parse(warning).map(|style| style.findings(files)).unwrap_or_default(),
        })
        .collect()
}

fn image_finding(image: &IgnoredImage<'_>, entry: &Path) -> Finding {
    let message = format!("the image is not drawn: {}", image.reason);
    let finding = Finding::new(E_IMAGE, Severity::Error, None, message).with_node(image.src);
    let Some(fix) = image.fix() else {
        return finding;
    };
    let beside = entry.parent().is_some_and(|dir| dir.join(image.src).is_file());
    finding.with_fix(if beside { fix } else { format!("{fix}; no such file is beside the entry yet") })
}

struct IgnoredStyle<'a> {
    key: &'a str,
    value: Option<&'a str>,
}

impl<'a> IgnoredStyle<'a> {
    fn parse(warning: &'a str) -> Option<Self> {
        if let Some(rest) = warning.strip_prefix("unsupported style property `") {
            return Some(Self { key: rest.strip_suffix('`')?, value: None });
        }
        let (key, value) = warning.strip_prefix("invalid value for style `")?.split_once("`: ")?;
        let text = value.strip_prefix("Str(\"").and_then(|text| text.strip_suffix("\")"));
        let number = || value.strip_prefix("Number(")?.strip_suffix(')').map(|text| text.trim_end_matches(".0"));
        Some(Self { key, value: Some(text.or_else(number)?) })
    }

    fn findings(&self, files: &[SourceFile]) -> Vec<Finding> {
        let sites = style_sites(files, self.key, self.value);
        if sites.is_empty() {
            return vec![self.finding(self.value)];
        }
        sites.into_iter().map(|site| self.finding(Some(&site.value)).with_location(site.location)).collect()
    }

    fn finding(&self, value: Option<&str>) -> Finding {
        let key = self.key;
        let shown = value.map_or_else(|| key.to_owned(), |value| format!("{key}: {}", shortened(value)));
        let (message, fix) = match self.value {
            None => (
                format!("`{shown}` is ignored: NSH has no style `{key}`"),
                nearest_key(key).map(|nearest| format!("write `{nearest}`, the nearest style key")),
            ),
            Some(rejected) => (
                format!("`{shown}` is ignored: `{key}` does not take {rejected:?}"),
                rejected
                    .strip_suffix("px")
                    .filter(|number| number.parse::<f64>().is_ok())
                    .map(|number| format!("write `{key}: {number}`; lengths are numbers in points")),
            ),
        };
        let finding = Finding::new(W_STYLE, Severity::Warning, None, message).with_node(key);
        match fix {
            Some(fix) => finding.with_fix(fix),
            None => finding,
        }
    }
}

fn shortened(value: &str) -> String {
    const LONGEST: usize = 60;
    let line = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= LONGEST {
        line
    } else {
        format!("{}…", line.chars().take(LONGEST).collect::<String>())
    }
}

fn nearest_key(key: &str) -> Option<&'static str> {
    let allowed = (key.chars().count() / 4).max(1);
    let typo = STYLE_KEYS
        .iter()
        .map(|known| (edit_distance(key, known), *known))
        .filter(|(distance, _)| *distance <= allowed)
        .min_by_key(|(distance, _)| *distance);
    typo.map(|(_, known)| known).or_else(|| {
        let longer = STYLE_KEYS.iter().copied().filter(|known| known.starts_with(key));
        longer.min_by_key(|known| (!known.ends_with("Color"), known.len()))
    })
}

pub(crate) fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.to_lowercase().chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, from) in a.to_lowercase().chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, to) in b.iter().enumerate() {
            let kept = diagonal + usize::from(from != *to);
            diagonal = row[j + 1];
            row[j + 1] = kept.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nsh_knows_every_suggested_style_key() {
        for key in STYLE_KEYS {
            assert!(nsh_core::StyleKey::parse(key).is_some(), "{key}");
        }
    }

    #[test]
    fn a_typo_or_a_shorthand_finds_the_nearest_key() {
        assert_eq!(nearest_key("colr"), Some("color"));
        assert_eq!(nearest_key("fontSiz"), Some("fontSize"));
        assert_eq!(nearest_key("backgroundcolor"), Some("backgroundColor"));
        assert_eq!(nearest_key("background"), Some("backgroundColor"));
        assert_eq!(nearest_key("zzz"), None);
    }

    #[test]
    fn only_style_and_image_warnings_become_findings() {
        let warnings = ["the shader of node 3: slow", "unsupported prop `foo`"].map(str::to_owned);
        assert!(findings(&warnings, &[], Path::new("video.tsx")).is_empty());
    }
}
