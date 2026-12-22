use std::{collections::BTreeMap, path::Path};

fn read(relative: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("reading {}: {error}", path.display()))
}

fn between<'a>(text: &'a str, open: &str, close: &str) -> &'a str {
    let start = text.find(open).unwrap_or_else(|| panic!("{open:?} is not in the text"));
    let body = start + open.len();
    let end = body + text[body..].find(close).unwrap_or_else(|| panic!("{close:?} does not close {open:?}"));
    &text[body..end]
}

fn unquote(text: &str) -> Option<&str> {
    text.trim().strip_prefix('"')?.strip_suffix('"')
}

fn object_literal(body: &str) -> BTreeMap<String, String> {
    body.split(',')
        .filter_map(|entry| {
            let (key, value) = entry.split_once(':')?;
            Some((unquote(key).unwrap_or_else(|| key.trim()).to_owned(), unquote(value)?.to_owned()))
        })
        .collect()
}

fn select_options(page: &str, id: &str) -> BTreeMap<String, String> {
    between(page, &format!("<select id=\"{id}\">"), "</select>")
        .split("<option ")
        .skip(1)
        .filter_map(|option| {
            let (value, rest) = option.strip_prefix("value=\"")?.split_once("\">")?;
            let (text, _) = rest.split_once("</option>")?;
            (!value.is_empty()).then(|| (value.to_owned(), text.to_owned()))
        })
        .collect()
}

fn field_label(fields: &str, id: &str) -> String {
    for (edge, title) in [("in", "In"), ("out", "Out")] {
        if id == format!("{edge}-duration") {
            assert_eq!(between(fields, "const EDGE_TITLES = ", " as const"), "{ in: \"In\", out: \"Out\" }");
            return between(fields, "(`${edge}-duration`, `", "`").replace("${title}", title);
        }
    }
    if let Some(part) = id.strip_prefix("shadow-") {
        let title = between(fields, "index === 0 ? [\"shadow\", \"", "\"]");
        let label = match part {
            "x" | "y" => between(fields, &format!("offset(\"{part}\", \""), "\""),
            _ => between(fields, &format!("(`${{id}}-{part}`, `${{title}} "), "`"),
        };
        return format!("{title} {label}");
    }
    between(fields, &format!("(\"{id}\", \""), "\"").to_owned()
}

fn page_label<'a>(page: &'a str, control: &str) -> &'a str {
    let input = page.find(&format!("<input id=\"{control}\"")).unwrap_or_else(|| panic!("the page has no #{control}"));
    let label = page[..input].rfind("<label").unwrap_or_else(|| panic!("#{control} is not inside a <label>"));
    let open = label + page[label..input].find('>').unwrap();
    page[open + 1..input].split('<').next().unwrap().trim()
}

#[test]
fn the_windows_captions_and_image_tint_are_the_browser_pages() {
    let page = read("src/exact.html");
    let labels = read("src/studio/10-core.js");
    let timeline = read("src/studio/30-timeline.js");
    let captions = read("../../tsx/native-studio-inspector-words.ts");
    let ui = read("../../tsx/native-studio-ui.tsx");

    let transitions = select_options(&page, "tp-kind");
    assert!(!transitions.is_empty());
    for twin in ["f-transitionIn", "f-transitionOut"] {
        assert_eq!(select_options(&page, twin), transitions, "#{twin} is #tp-kind");
    }
    assert_eq!(object_literal(between(&labels, "const TRANSITION_LABELS = {", "};")), transitions, "TRANSITION_LABELS");
    let easings = select_options(&page, "kp-easing");
    for twin in ["f-transitionInEasing", "f-transitionOutEasing"] {
        assert_eq!(select_options(&page, twin), easings, "#{twin} is #kp-easing");
    }
    for (name, id) in [
        ("TRANSITION_CAPTIONS", "tp-kind"),
        ("EASING_CAPTIONS", "kp-easing"),
        ("FIT_CAPTIONS", "f-fit"),
        ("BLEND_CAPTIONS", "f-blend"),
        ("STYLE_CAPTIONS", "f-fontStyle"),
        ("TRANSFORM_CAPTIONS", "f-textTransform"),
        ("DECORATION_CAPTIONS", "f-textDecoration"),
    ] {
        let declaration = between(&captions, &format!("const {name}: Record<"), "};");
        let (_, body) = declaration.split_once("= {").unwrap();
        let captions = object_literal(body);
        assert!(!captions.is_empty(), "{name} is not an object literal of captions");
        assert_eq!(captions, select_options(&page, id), "{name} is the page's #{id}");
    }

    let tint = between(&timeline, "if (kind === \"image\") return \"", "\";");
    assert_eq!(between(&ui, "image: \"", "\""), tint, "INK.image is the page's image tint");
}

// why: the shadow fields are the one place the window qualifies a page word, with the fieldset's own legend, since its Transform already answers to label:X and label:Y.
#[test]
fn the_windows_field_labels_are_the_browser_pages() {
    let page = read("src/exact.html");
    let fields =
        ["fields.ts", "transform.tsx"].map(|part| read(&format!("../../tsx/native-studio-inspector-{part}"))).concat();
    let legend = |section: &str| {
        between(
            between(&page, &format!("<fieldset class=\"edit-section\" data-section=\"{section}\">"), "</fieldset>"),
            "<legend>",
            "</legend>",
        )
    };
    let table = [
        ("backdrop-blur", "f-backdropBlur", ""),
        ("blur", "f-blur", ""),
        ("duration", "f-duration", ""),
        ("font-size", "f-fontSize", ""),
        ("h", "f-height", ""),
        ("in-duration", "f-transitionInDuration", ""),
        ("letter-spacing", "f-letterSpacing", ""),
        ("line-height", "f-lineHeight", ""),
        ("opacity", "f-opacity", ""),
        ("out-duration", "f-transitionOutDuration", ""),
        ("padding", "f-padding", ""),
        ("radius", "f-radius", ""),
        ("rotation", "f-rotation", ""),
        ("scale", "f-scale", ""),
        ("shadow-blur", "f-shadowBlur", "shadow"),
        ("shadow-x", "f-shadowX", "shadow"),
        ("shadow-y", "f-shadowY", "shadow"),
        ("start", "f-from", ""),
        ("stroke", "f-strokeWidth", ""),
        ("w", "f-width", ""),
        ("x", "f-x", ""),
        ("y", "f-y", ""),
    ];
    for (id, control, section) in table {
        let word = page_label(&page, control);
        let expected = if section.is_empty() { word.to_owned() } else { format!("{} {word}", legend(section)) };
        assert_eq!(field_label(&fields, id), expected, "the window's {id} is the page's #{control}");
    }
}
