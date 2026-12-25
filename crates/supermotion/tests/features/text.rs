use std::path::PathBuf;

use nsh_media::Hardware;
use serde_json::{Value, json};
use supermotion::{FrameSpan, RenderJob, Renderer, StillJob, render, render_still};

const PRESETS: [&str; 10] = ["rise", "fade", "drop", "scale", "blur", "wave", "flip", "slide", "typewriter", "bounce"];

struct Picture {
    width: usize,
    pixels: Vec<u8>,
}

fn still(name: &str, props: Value, frame: u32) -> Picture {
    still_with(Renderer::Auto, name, props, frame)
}

fn still_with(renderer: Renderer, name: &str, props: Value, frame: u32) -> Picture {
    let dir = tempfile::tempdir().expect("a temp dir");
    let out = dir.path().join("text.png");
    let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/text").join(name);
    let mut job = StillJob::new(entry, &out);
    job.props = Some(props);
    job.frame = frame;
    job.renderer = renderer;
    render_still(&job).expect("the still renders");
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&out).expect("the still")));
    let mut reader = decoder.read_info().expect("a PNG");
    let width = reader.info().width as usize;
    let mut pixels = vec![0; reader.output_buffer_size().expect("a size")];
    reader.next_frame(&mut pixels).expect("pixels");
    Picture { width, pixels }
}

fn lit(pixel: &[u8]) -> bool {
    pixel[0].max(pixel[1]).max(pixel[2]) > 96
}

fn ink(picture: &Picture) -> usize {
    picture.pixels.chunks(4).filter(|pixel| lit(pixel)).count()
}

fn differing(left: &Picture, right: &Picture) -> usize {
    assert_eq!(left.pixels.len(), right.pixels.len(), "the stills differ in size");
    left.pixels
        .chunks(4)
        .zip(right.pixels.chunks(4))
        .filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 64))
        .count()
}

fn rightmost_ink(picture: &Picture) -> Option<usize> {
    picture.pixels.chunks(4).enumerate().filter(|(_, pixel)| lit(pixel)).map(|(index, _)| index % picture.width).max()
}

fn assert_matches(plain: &Picture, animated: &Picture, what: &str) {
    assert!(ink(plain) > 0, "{what}: the plain text paints nothing");
    let changed = differing(plain, animated);
    let allowed = plain.pixels.len() / 4 / 100;
    assert!(changed <= allowed, "{what}: {changed} pixels differ from the plain text (allowed {allowed})");
}

#[test]
fn settled_animated_text_matches_plain_text_for_every_preset() {
    for preset in PRESETS {
        let plain = still("presets.tsx", json!({ "mode": "plain", "preset": preset }), 120);
        let animated = still("presets.tsx", json!({ "mode": "animated", "preset": preset }), 120);
        assert_matches(&plain, &animated, preset);
    }
}

#[test]
fn a_centred_animated_text_settles_where_a_centred_plain_text_does() {
    let plain = still("centred.tsx", json!({ "mode": "plain" }), 120);
    let animated = still("centred.tsx", json!({ "mode": "animated" }), 120);
    assert_matches(&plain, &animated, "centred lines");
}

#[test]
fn an_animated_text_is_still_moving_before_it_settles() {
    let early = still("presets.tsx", json!({ "mode": "animated", "preset": "rise" }), 2);
    let settled = still("presets.tsx", json!({ "mode": "animated", "preset": "rise" }), 120);
    assert!(differing(&early, &settled) > 0, "the first frames show the words before they arrive");
    assert!(ink(&early) < ink(&settled), "fewer pixels are lit before the words arrive");
}

#[test]
fn fit_text_never_overflows_the_width_it_is_given() {
    let picture = still("fit.tsx", json!({}), 0);
    let right = rightmost_ink(&picture).expect("the headline paints");
    assert!(right <= 302, "the headline reaches column {right}, past its 300 point width");
    assert!(right > 150, "the headline is far smaller than its width: column {right}");
}

fn line_spans(picture: &Picture) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut open: Option<(usize, usize)> = None;
    for row in picture.pixels.chunks(picture.width * 4) {
        let columns: Vec<usize> = row.chunks(4).enumerate().filter(|(_, pixel)| lit(pixel)).map(|(x, _)| x).collect();
        match (columns.first(), columns.last()) {
            (Some(&left), Some(&right)) => {
                let (from, to) = open.unwrap_or((left, right));
                open = Some((from.min(left), to.max(right)));
            }
            _ => spans.extend(open.take()),
        }
    }
    spans.extend(open);
    spans
}

#[test]
fn balanced_lines_are_more_even_than_greedy_ones() {
    let greedy = still("balance.tsx", json!({ "mode": "greedy" }), 0);
    let balanced = still("balance.tsx", json!({ "mode": "balance" }), 0);
    let uneven = |picture: &Picture| {
        let spans = line_spans(picture);
        assert_eq!(spans.len(), 2, "two lines of ink, got {spans:?}");
        assert!(spans.iter().all(|&(left, right)| (left + right).abs_diff(640) < 24), "not centred: {spans:?}");
        (spans[0].1 - spans[0].0).abs_diff(spans[1].1 - spans[1].0)
    };
    let (before, after) = (uneven(&greedy), uneven(&balanced));
    assert!(after + 60 < before, "the lines differ by {after} balanced and {before} greedy");
    let broken = still("balance.tsx", json!({ "mode": "lines" }), 0);
    let (fitted, broken) = (line_spans(&balanced), line_spans(&broken));
    let close = |a: &(usize, usize), b: &(usize, usize)| a.0.abs_diff(b.0) <= 2 && a.1.abs_diff(b.1) <= 2;
    assert!(
        fitted.len() == broken.len() && fitted.iter().zip(&broken).all(|(a, b)| close(a, b)),
        "breakLines and FitText balance the same way: {fitted:?} and {broken:?}"
    );
}

#[test]
fn a_long_word_splits_at_a_dictionary_point() {
    let broken = still("hyphen.tsx", json!({ "mode": "hyphen" }), 0);
    let expected = still("hyphen.tsx", json!({ "mode": "expected" }), 0);
    assert_matches(&broken, &expected, "breakLines with hyphenate");
}

#[test]
fn hyphenating_in_another_language_fails_the_render() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/text/hyphen.tsx");
    let mut job = StillJob::new(entry, dir.path().join("text.png"));
    job.props = Some(json!({ "mode": "german" }));
    let error = render_still(&job).expect_err("only en-US patterns are built in");
    assert!(error.to_string().contains("useMeasureText: hyphenate must be \"en-US\", not \"de\""), "{error}");
}

#[test]
fn a_counter_settles_on_the_text_it_formats() {
    let plain = still("counter.tsx", json!({ "mode": "plain" }), 90);
    let counted = still("counter.tsx", json!({ "mode": "animated" }), 90);
    assert_matches(&plain, &counted, "Counter");
}

#[test]
fn a_counter_starts_below_its_target() {
    let start = still("counter.tsx", json!({ "mode": "animated" }), 0);
    let end = still("counter.tsx", json!({ "mode": "animated" }), 90);
    assert!(differing(&start, &end) > 0, "the count changes between its first and last frame");
}

#[test]
fn scramble_ends_on_the_plain_text() {
    let plain = still("scramble.tsx", json!({ "mode": "plain" }), 60);
    let scrambled = still("scramble.tsx", json!({ "mode": "animated" }), 60);
    assert_matches(&plain, &scrambled, "Scramble");
    let early = still("scramble.tsx", json!({ "mode": "animated" }), 3);
    assert!(differing(&early, &scrambled) > 0, "the characters change before they settle");
}

#[test]
fn a_typewriter_keeps_the_layout_of_the_full_text() {
    let plain = still("typewriter.tsx", json!({ "mode": "plain" }), 149);
    let typed = still("typewriter.tsx", json!({ "mode": "animated" }), 149);
    assert_matches(&plain, &typed, "Typewriter");
    let partial = still("typewriter.tsx", json!({ "mode": "animated" }), 20);
    assert!(ink(&partial) < ink(&typed), "fewer characters are lit while typing");
}

#[test]
fn every_effect_paints_ink() {
    for which in ["outline", "gradient", "highlight", "underline", "rolling", "path"] {
        let picture = still("effects.tsx", json!({ "which": which }), 45);
        assert!(ink(&picture) > 500, "{which} paints {} lit pixels", ink(&picture));
    }
}

#[test]
fn a_layered_text_goes_where_its_own_style_places_it() {
    let own = still("layered.tsx", json!({ "own": true }), 0);
    let wrapped = still("layered.tsx", json!({ "own": false }), 0);
    assert_matches(&wrapped, &own, "position: absolute");
}

#[test]
fn a_measured_width_is_the_width_the_text_paints() {
    let bar = still("measure.tsx", json!({ "mode": "bar" }), 0);
    let text = still("measure.tsx", json!({ "mode": "text" }), 0);
    let bar_right = rightmost_ink(&bar).expect("the bar paints");
    let text_right = rightmost_ink(&text).expect("the text paints");
    assert!(
        bar_right.abs_diff(text_right) <= 4,
        "the measured bar ends at column {bar_right}, the text at {text_right}"
    );
}

#[test]
fn number_wheel_rejects_pixel_like_digit_width() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let out = dir.path().join("wheel.png");
    let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/text/wheel-bad.tsx");
    let mut job = StillJob::new(entry, &out);
    job.props = Some(json!({ "digitWidth": 34 }));
    let error = render_still(&job).expect_err("digitWidth 34 is rejected");
    let message = error.to_string();
    assert!(message.contains("em-multiplier") && message.contains("0.62") && message.contains("34"), "{message}");
}

fn variants(which: &str, text: &str, to: f64, variant: Value) -> Picture {
    still("variants.tsx", json!({ "which": which, "text": text, "to": to, "variant": variant }), 120)
}

fn right_of(which: &str, text: &str, variant: Value) -> usize {
    rightmost_ink(&variants(which, text, 1111.0, variant)).unwrap_or_else(|| panic!("{which} paints {text}"))
}

#[test]
fn a_counter_does_not_move_what_follows_its_digits() {
    let end = |to: f64| rightmost_ink(&variants("counter", "", to, json!("normal"))).expect("the counter paints");
    assert_eq!(end(1111.0), end(8888.0), "tabular figures give every count of four digits one width");
}

#[test]
fn a_counter_takes_the_figures_it_is_asked_for() {
    let end = |to: f64| {
        rightmost_ink(&variants("counter-variant", "", to, json!(["proportional-nums"]))).expect("the counter paints")
    };
    assert!(end(1111.0) + 10 < end(8888.0), "proportional ones are narrower than proportional eights");
}

#[test]
fn every_text_component_measures_and_paints_the_font_variant_it_is_given() {
    let tabular = || json!(["tabular-nums"]);
    let plain = right_of("plain", "1111|", tabular());
    assert!(
        right_of("plain", "1111|", json!("normal")) + 10 < plain,
        "the variant widens the ones of the bundled Inter"
    );
    for which in [
        "animated",
        "typewriter",
        "scramble",
        "outline",
        "gradient",
        "highlight",
        "underline",
        "rolling",
        "blur",
        "morph",
    ] {
        let end = right_of(which, "1111|", tabular());
        assert!(end.abs_diff(plain) <= 1, "{which} ends at column {end}, the plain text at {plain}");
    }
    let measured = right_of("measured", "1111|", tabular());
    assert!(measured.abs_diff(plain) <= 6, "the measured width ends at column {measured}, the plain text at {plain}");
}

#[test]
fn fit_text_fits_the_variant_it_paints() {
    let right = rightmost_ink(&variants("fit", "11111111", 300.0, json!("tabular-nums"))).expect("the text paints");
    assert!((270..=301).contains(&right), "eight tabular ones fill 300 points without passing them: column {right}");
}

#[test]
fn an_unknown_font_variant_fails_the_render_by_name() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/text/variants.tsx");
    let mut job = StillJob::new(entry, dir.path().join("variant.png"));
    job.props = Some(json!({ "which": "counter-variant", "text": "", "to": 1, "variant": "tabular" }));
    let message = render_still(&job).expect_err("tabular is not a font variant").to_string();
    assert!(message.contains("Counter") && message.contains("tabular-nums"), "{message}");
}

#[test]
fn scramble_settles_whole_characters_never_a_part_of_an_emoji() {
    let clusters = [
        "\u{1F469}\u{200D}\u{1F4BB}",
        "\u{1F1FA}\u{1F1F8}",
        "\u{1F44D}\u{1F3FD}",
        "e\u{301}",
        "1\u{FE0F}\u{20E3}",
        "\u{E01}\u{E33}",
        "\u{1100}\u{1161}\u{11A8}",
        "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
        "\u{928}\u{93F}",
        "z",
    ];
    let text = clusters.concat();
    for settled in [1, 4, 8] {
        let plain = format!("{}{}", clusters[..settled].concat(), "x".repeat(clusters.len() - settled));
        let expected = still("clusters.tsx", json!({ "plain": plain }), settled as u32);
        let scrambled = still("clusters.tsx", json!({ "text": text, "charset": "x" }), settled as u32);
        assert_eq!(differing(&expected, &scrambled), 0, "after {settled} characters the text reads {plain:?}");
    }
}

#[test]
fn a_scramble_charset_of_emoji_draws_each_whole() {
    let coder = "\u{1F469}\u{200D}\u{1F4BB}";
    let expected = still("clusters.tsx", json!({ "plain": coder.repeat(3) }), 0);
    let scrambled = still("clusters.tsx", json!({ "text": "abc", "charset": coder }), 0);
    assert_eq!(differing(&expected, &scrambled), 0);
}

fn scrambling(options: Value, frame: u32) -> Picture {
    still("clusters.tsx", json!({ "text": "abcde fghij", "charset": "x", "options": options }), frame)
}

fn reads(text: &str) -> Picture {
    still("clusters.tsx", json!({ "plain": text }), 0)
}

#[test]
fn a_scramble_from_the_end_settles_the_last_letter_first() {
    let options = json!({ "from": "end", "durationInFrames": 11 });
    assert_eq!(differing(&reads("xxxxx xxhij"), &scrambling(options, 3)), 0);
}

#[test]
fn a_scramble_from_the_center_settles_outwards() {
    let options = json!({ "from": "center", "durationInFrames": 12 });
    assert_eq!(differing(&reads("xxxde fgxxx"), &scrambling(options, 6)), 0);
}

#[test]
fn a_scramble_by_word_settles_whole_words() {
    let options = json!({ "by": "word", "from": "end" });
    assert_eq!(differing(&reads("xxxxx fghij"), &scrambling(options, 5)), 0);
}

#[test]
fn a_random_scramble_order_follows_its_seed() {
    let at = |seed: u32| scrambling(json!({ "from": "random", "seed": seed }), 5);
    let first = at(1);
    assert_eq!(first.pixels, at(1).pixels);
    assert!(differing(&first, &at(2)) > 0, "another seed settles other letters");
    assert!(differing(&first, &scrambling(json!({}), 5)) > 0, "the order is not from the start");
    assert_eq!(differing(&reads("abcde fghij"), &scrambling(json!({ "from": "random", "seed": 1 }), 10)), 0);
}

#[test]
fn a_scramble_names_the_value_it_refuses() {
    for (name, options) in
        [("from", json!({ "from": "middle" })), ("by", json!({ "by": "line" })), ("seed", json!({ "seed": -1 }))]
    {
        let dir = tempfile::tempdir().expect("a temp dir");
        let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/text/clusters.tsx");
        let mut job = StillJob::new(entry, dir.path().join("bad.png"));
        job.props = Some(json!({ "text": "ab", "options": options }));
        let message = render_still(&job).expect_err("the value is refused").to_string();
        assert!(message.contains(&format!("Scramble: {name} must be")), "{message}");
    }
}

#[test]
fn text_on_a_path_follows_a_quarter_circle() {
    let arc = still("text-path.tsx", json!({}), 0);
    let lit_at: Vec<(f64, f64)> = arc
        .pixels
        .chunks(4)
        .enumerate()
        .filter(|(_, pixel)| lit(pixel))
        .map(|(index, _)| ((index % arc.width) as f64, (index / arc.width) as f64))
        .collect();
    assert!(lit_at.len() > 500, "the text paints");
    for &(x, y) in &lit_at {
        let radius = (x - 360.0).hypot(y - 360.0);
        assert!((290.0..=350.0).contains(&radius), "({x}, {y}) is {radius:.1} from the centre of the arc");
    }
    assert!(lit_at.iter().any(|&(x, y)| x < 90.0 && y > 240.0), "the first letters stand by the start of the arc");
    assert!(lit_at.iter().any(|&(x, y)| x > 220.0 && y < 90.0), "the last letters reach its top");
    assert_eq!(arc.pixels, still("text-path.tsx", json!({ "mode": "data" }), 0).pixels, "PathData draws as its string");
}

#[test]
fn text_on_a_path_takes_points_or_d() {
    for mode in ["both", "neither"] {
        let dir = tempfile::tempdir().expect("a temp dir");
        let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/text/text-path.tsx");
        let mut job = StillJob::new(entry, dir.path().join("bad.png"));
        job.props = Some(json!({ "mode": mode }));
        let message = render_still(&job).expect_err("one of points and d").to_string();
        assert!(message.contains("TextPath: give either points or d"), "{message}");
    }
}

#[test]
fn an_outlined_letter_is_two_contours_above_the_baseline_and_can_be_stroked() {
    let picture = still("outline.tsx", json!({}), 0);
    let at = |x: usize, y: usize| picture.pixels[(y * picture.width + x) * 4..][..3].to_vec();
    assert_eq!(at(10, 10), [0, 255, 0], "O has two contours, one glyph, and sits above the baseline");
    let white = picture
        .pixels
        .chunks(4)
        .enumerate()
        .filter(|(index, pixel)| pixel[..3].iter().all(|&channel| channel > 200) && index / picture.width < 130);
    assert!(white.count() > 200, "the stroked outline paints");
}

#[test]
fn an_outline_is_as_wide_as_the_measured_text() {
    let picture = still("shaped.tsx", json!({}), 0);
    assert_eq!(picture.pixels[(10 * picture.width + 10) * 4..][..3], [0, 255, 0]);
}

#[test]
fn outlining_with_an_unknown_font_fails_the_render() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/text/outline.tsx");
    let mut job = StillJob::new(entry, dir.path().join("text.png"));
    job.props = Some(json!({ "font": "Foo" }));
    let error = render_still(&job).expect_err("there is no font named Foo");
    assert!(error.to_string().contains("useTextOutline: no font named Foo: register it, or use Inter"), "{error}");
}

fn animator(mode: &str, text: &str, change: Value, frame: u32) -> Picture {
    still("animator.tsx", json!({ "mode": mode, "text": text, "change": change }), frame)
}

fn plain(text: &str) -> Picture {
    animator("plain", text, json!({}), 0)
}

fn bounds(picture: &Picture) -> [usize; 4] {
    let mut found = [usize::MAX, usize::MAX, 0, 0];
    for (index, _) in picture.pixels.chunks(4).enumerate().filter(|(_, pixel)| lit(pixel)) {
        let (x, y) = (index % picture.width, index / picture.width);
        found = [found[0].min(x), found[1].min(y), found[2].max(x), found[3].max(y)];
    }
    found
}

fn differing_columns(left: &Picture, right: &Picture, columns: std::ops::Range<usize>) -> usize {
    left.pixels
        .chunks(4)
        .zip(right.pixels.chunks(4))
        .enumerate()
        .filter(|(index, (a, b))| columns.contains(&(index % left.width)) && a != b)
        .count()
}

#[test]
fn range_selector_weights_match_the_lottie_table() {
    let cases: Value = serde_json::from_str(include_str!("../../../nsh-render/tests/fixtures/selector-weights.json"))
        .expect("the table is JSON");
    still("selectors.tsx", json!({ "cases": cases }), 0);
}

#[test]
fn a_text_animator_at_rest_looks_like_plain_text() {
    assert_matches(&plain("HHHH"), &animator("rest", "HHHH", json!({ "y": 40, "rotate": 30 }), 0), "TextAnimator");
}

#[test]
fn a_half_way_ramp_moves_the_first_letter_and_leaves_the_last_at_rest() {
    let still = animator("rest", "HHHH", json!({ "y": 40 }), 0);
    let moved = animator("ramp", "HHHH", json!({ "y": 40 }), 0);
    let [left, _, right, _] = bounds(&still);
    assert!(differing_columns(&still, &moved, left..left + 40) > 200, "the first letter moves");
    assert_eq!(differing_columns(&still, &moved, right - 40..right + 1), 0, "the last letter stays");
}

fn axes(props: Value) -> Picture {
    still("axes.tsx", props, 0)
}

#[test]
fn a_text_animator_adds_axis_values_to_the_rest_weight() {
    let plain = |weight: u16| axes(json!({ "weight": weight }));
    let animated = |change: Value| axes(json!({ "mode": "animator", "change": change }));
    assert!(ink(&plain(800)) > ink(&plain(400)), "the fixture font is variable");
    assert_eq!(ink(&animated(json!({}))), ink(&plain(400)));
    assert_eq!(ink(&animated(json!({ "axes": { "wght": 400 } }))), ink(&plain(800)));
    assert_eq!(ink(&animated(json!({ "axes": { "wght": -200 } }))), ink(&plain(200)));
    let rested = axes(json!({ "mode": "animator", "axes": { "wght": 200 } }));
    assert_matches(&plain(200), &rested, "the axes prop sets the rest pose and its layout");
}

#[test]
fn measuring_takes_font_variation_settings() {
    assert_eq!(ink(&axes(json!({ "mode": "measure" }))), 0, "the wght axis measures as that fontWeight does");
}

#[test]
fn a_text_animator_names_an_axis_it_cannot_start_from() {
    for (change, rest, wanted) in [
        (json!({ "axes": { "wdth": 10 } }), json!({}), "change.axes.wdth needs the axes prop"),
        (json!({ "axes": { "wt": 10 } }), json!({}), "a four-character axis tag"),
        (json!({ "axes": { "wght": "x" } }), json!({}), "change.axes.wght must be a finite number"),
    ] {
        let dir = tempfile::tempdir().expect("a temp dir");
        let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/text/axes.tsx");
        let mut job = StillJob::new(entry, dir.path().join("bad.png"));
        job.props = Some(json!({ "mode": "animator", "change": change, "axes": rest }));
        let message = render_still(&job).expect_err("the value is refused").to_string();
        assert!(message.contains("TextAnimator") && message.contains(wanted), "{message}");
    }
}

#[test]
fn several_selectors_multiply() {
    assert_matches(&plain("HHHH"), &animator("both", "HHHH", json!({ "y": 40 }), 0), "a zero selector");
}

#[test]
fn a_text_animator_changes_colour_and_opacity_by_weight() {
    let red = animator("all", "HHHH", json!({ "color": "#ff0000" }), 0);
    let painted = |test: fn(&[u8]) -> bool| red.pixels.chunks(4).filter(|pixel| test(pixel)).count();
    assert!(painted(|pixel| pixel[0] > 200 && pixel[1] < 40) > 500, "the letters are red");
    assert_eq!(painted(|pixel| pixel[1] > 96), 0, "no white is left");
    assert_eq!(ink(&animator("all", "HHHH", json!({ "opacity": -1 }), 0)), 0, "the letters are hidden");
}

#[test]
fn tracking_and_word_spacing_push_the_letters_that_follow() {
    let rest = bounds(&plain("HH HH"));
    let tracked = bounds(&animator("all", "HH HH", json!({ "tracking": 10 }), 0));
    let spaced = bounds(&animator("all", "HH HH", json!({ "wordSpacing": 30 }), 0));
    assert_eq!(tracked[0], rest[0]);
    assert!(tracked[2].abs_diff(rest[2] + 40) <= 2, "four gaps of 10: {} to {}", rest[2], tracked[2]);
    assert!(spaced[2].abs_diff(rest[2] + 30) <= 2, "one word gap of 30: {} to {}", rest[2], spaced[2]);
}

#[test]
fn a_letter_scales_about_its_own_centre() {
    let rest = bounds(&plain("H"));
    let grown = bounds(&animator("all", "H", json!({ "scale": 0.5 }), 0));
    assert!(grown[2] - grown[0] > rest[2] - rest[0] + 15, "the letter is wider");
    assert!((grown[0] + grown[2]).abs_diff(rest[0] + rest[2]) <= 3, "centre x: {rest:?} to {grown:?}");
    assert!((grown[1] + grown[3]).abs_diff(rest[1] + rest[3]) <= 8, "centre y: {rest:?} to {grown:?}");
}

#[test]
fn a_wiggly_selector_changes_with_the_frame_and_repeats_exactly() {
    let at = |frame| animator("wiggly", "HHHH", json!({ "y": 60 }), frame);
    let first = at(12);
    assert_eq!(first.pixels, at(12).pixels);
    assert!(differing(&first, &at(30)) > 0, "the letters move between frames");
}

#[test]
fn a_text_animator_names_the_value_it_refuses() {
    let refused = |mode: &str, change: Value| {
        let dir = tempfile::tempdir().expect("a temp dir");
        let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/text/animator.tsx");
        let mut job = StillJob::new(entry, dir.path().join("bad.png"));
        job.props = Some(json!({ "mode": mode, "text": "HH", "change": change }));
        render_still(&job).expect_err("the value is refused").to_string()
    };
    let message = refused("all", json!({ "wght": 400 }));
    assert!(message.contains("TextAnimator") && message.contains("wght"), "{message}");
    let message = refused("bad-shape", json!({}));
    assert!(message.contains("rangeSelector") && message.contains("saw"), "{message}");
    let message = refused("bad-weight", json!({}));
    assert!(message.contains("TextAnimator") && message.contains('2'), "{message}");
}

#[test]
fn a_text_animator_draws_the_same_frames_for_any_start_and_any_worker_count() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/text/animator.tsx");
    let hashes = |workers: usize, frames: Option<FrameSpan>, name: &str| -> Vec<String> {
        let hash_path = dir.path().join(format!("{name}.txt"));
        let mut job = RenderJob::new(&entry, dir.path().join(format!("{name}.mp4")));
        job.concurrency = Some(workers);
        job.frames = frames;
        job.props = Some(json!({ "mode": "wiggly", "text": "HHHH", "change": { "y": 60, "color": "#ff0000" } }));
        job.frame_hashes = Some(hash_path.clone());
        job.hardware = Hardware::Software;
        render(&job, |_| {}).expect("renders");
        let lines = std::fs::read_to_string(hash_path).expect("reads hashes");
        lines.lines().filter_map(|line| line.split_whitespace().last().map(str::to_owned)).collect()
    };
    let one = hashes(1, None, "one");
    assert_eq!(one.len(), 60);
    assert_eq!(one, hashes(4, None, "four"));
    assert_eq!(hashes(1, Some("40-40".parse().expect("a span")), "alone"), [one[40].clone()]);
}

fn clip(mode: &str) -> Picture {
    still("clip.tsx", json!({ "mode": mode }), 0)
}

fn clip_on(mode: &str, renderer: Renderer) -> Picture {
    let dir = tempfile::tempdir().expect("a temp dir");
    let out = dir.path().join("clip.png");
    let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/text/clip.tsx");
    let mut job = StillJob::new(entry, &out);
    job.props = Some(json!({ "mode": mode }));
    job.renderer = renderer;
    render_still(&job).expect("the still renders");
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&out).expect("the still")));
    let mut reader = decoder.read_info().expect("a PNG");
    let width = reader.info().width as usize;
    let mut pixels = vec![0; reader.output_buffer_size().expect("a size")];
    reader.next_frame(&mut pixels).expect("pixels");
    Picture { width, pixels }
}

fn gpu_or_skip() -> bool {
    let required = std::env::var_os("NSH_REQUIRE_GPU").is_some_and(|value| !value.is_empty());
    required || nsh_render::SharedGpuContext::get().is_ok_and(|shared| shared.ganesh_available().is_ok())
}

fn assert_gradient_only_inside_letters(renderer: Renderer) {
    let plain = clip_on("plain", renderer);
    let filled = clip_on("gradient", renderer);
    let mut reds = Vec::new();
    let mut blues = Vec::new();
    for (index, (letter, pixel)) in plain.pixels.chunks(4).zip(filled.pixels.chunks(4)).enumerate() {
        let strongest = pixel[0].max(pixel[1]).max(pixel[2]);
        assert!(strongest <= letter[0].saturating_add(8), "pixel {index} is painted outside the letters: {pixel:?}");
        if letter[0] > 250 {
            assert!(pixel[0].max(pixel[2]) > 96, "pixel {index} inside a letter is empty: {pixel:?}");
            if pixel[0] > pixel[2].saturating_add(64) {
                reds.push(index % plain.width);
            }
            if pixel[2] > pixel[0].saturating_add(64) {
                blues.push(index % plain.width);
            }
        }
    }
    let rightmost_red = reds.iter().max().copied().expect("red on the left");
    let leftmost_blue = blues.iter().min().copied().expect("blue on the right");
    assert!(rightmost_red < leftmost_blue, "the gradient runs left to right: {rightmost_red} {leftmost_blue}");
}

#[test]
fn a_background_clipped_to_text_shows_only_inside_the_letters() {
    assert_gradient_only_inside_letters(Renderer::Cpu);
}

#[test]
fn a_background_clipped_to_text_shows_only_inside_the_letters_on_the_gpu() {
    if gpu_or_skip() {
        assert_gradient_only_inside_letters(Renderer::Gpu);
    }
}

#[test]
fn an_opaque_text_colour_covers_its_clipped_background() {
    let plain = clip("plain");
    let covered = clip("covered");
    let inside = plain.pixels.chunks(4).zip(covered.pixels.chunks(4)).filter(|(letter, _)| letter[0] > 250);
    assert!(inside.into_iter().all(|(_, pixel)| pixel[0] > 250 && pixel[1] > 250 && pixel[2] > 250));
    assert!(differing(&plain, &covered) * 100 < ink(&plain) * 5, "nothing is painted around the letters");
}

#[test]
fn a_clipped_background_skips_hidden_runs_and_boxes_without_text_keep_theirs() {
    let shown = rightmost_ink(&clip("plain")).expect("ink");
    let hidden = rightmost_ink(&clip("hidden")).expect("ink");
    assert!(hidden * 10 < shown * 7, "the hidden half stays empty: {hidden} of {shown}");
    assert_eq!(ink(&clip("view")), 200 * 100);
}

#[test]
fn a_changing_clipped_background_is_the_same_for_any_start_and_any_worker_count() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/text/clip.tsx");
    let hashes = |workers: usize, frames: Option<FrameSpan>, name: &str| -> Vec<String> {
        let hash_path = dir.path().join(format!("{name}.txt"));
        let mut job = RenderJob::new(&entry, dir.path().join(format!("{name}.mp4")));
        job.concurrency = Some(workers);
        job.frames = frames;
        job.props = Some(json!({ "mode": "moving" }));
        job.frame_hashes = Some(hash_path.clone());
        job.hardware = Hardware::Software;
        render(&job, |_| {}).expect("renders");
        let lines = std::fs::read_to_string(hash_path).expect("reads hashes");
        lines.lines().filter_map(|line| line.split_whitespace().last().map(str::to_owned)).collect()
    };
    let one = hashes(1, None, "one");
    assert_ne!(one[2], one[3], "the fill colour changes at frame 3");
    assert_eq!(one, hashes(4, None, "four"));
    assert_eq!(hashes(1, Some("4-4".parse().expect("a span")), "alone"), [one[4].clone()]);
}

fn red(picture: &Picture, x: usize, y: usize) -> bool {
    let at = (y * picture.width + x) * 4;
    picture.pixels[at] > 200 && picture.pixels[at + 1] < 60 && picture.pixels[at + 2] < 60
}

#[test]
fn a_text_box_is_one_shape_that_hugs_each_line() {
    let picture = still("textbox.tsx", json!({ "align": "left" }), 0);
    let gap = (58..222).find(|&y| !red(&picture, 44, y));
    assert_eq!(gap, None, "the box breaks between lines");
    assert!(red(&picture, 300, 45) && red(&picture, 300, 234), "the long lines are not boxed");
    assert!(!red(&picture, 300, 140), "the short line's box is as wide as its neighbours'");
    assert!(!red(&picture, 44, 41), "the outer corner is not rounded");
}

#[test]
fn a_centred_text_box_is_notched_on_both_sides_of_a_short_line() {
    let picture = still("textbox.tsx", json!({ "align": "center" }), 0);
    let span = |y: usize| {
        let columns: Vec<usize> = (0..picture.width).filter(|&x| red(&picture, x, y)).collect();
        (columns[0], columns[columns.len() - 1])
    };
    let (long, short) = (span(45), span(160));
    assert!(short.0 > long.0 + 60 && short.1 + 60 < long.1, "rows span {long:?} and {short:?}");
    assert!((short.0 - long.0).abs_diff(long.1 - short.1) <= 2, "the notches differ: {long:?} {short:?}");
}

#[test]
fn a_registered_emoji_font_colours_the_emoji_everywhere_text_is_drawn() {
    const FACE: [bool; 3] = [true, false, false];
    const HEART: [bool; 3] = [false, false, true];
    const FLAG: [bool; 3] = [true, false, true];
    const THUMB: [bool; 3] = [false, true, true];
    let everywhere = [FACE, HEART, FLAG, THUMB];
    let renderers = if crate::glossy::have_gpu() { vec![Renderer::Cpu, Renderer::Gpu] } else { vec![Renderer::Cpu] };
    for renderer in renderers {
        for (place, emoji) in [
            ("Text", &everywhere[..]),
            ("MotionText", &everywhere[..]),
            ("Typewriter", &everywhere[..]),
            ("Captions", &everywhere[..]),
            ("Canvas", &everywhere[..]),
            ("Svg", &everywhere[..2]),
            ("Sprite3D", &everywhere[..2]),
        ] {
            let picture = still_with(renderer, "emoji.tsx", json!({ "place": place }), 60);
            for wanted in emoji {
                let is = |pixel: &&[u8]| (0..3).all(|at| if wanted[at] { pixel[at] > 190 } else { pixel[at] < 40 });
                let count = picture.pixels.chunks(4).filter(is).count();
                assert!(count > 100, "{place} on {renderer:?}: {count} pixels of {wanted:?}");
            }
        }
    }
}

#[test]
fn a_shifting_gradient_has_no_hard_edge_where_it_repeats() {
    let shot = |colors: &str, frame| still("gradient_loop.tsx", json!({ "colors": colors, "shift": 6 }), frame);
    let solid = shot("white", 0);
    let inside: Vec<(usize, usize)> = (0..solid.width)
        .filter_map(|x| {
            let column = (0..solid.pixels.len() / 4 / solid.width).map(|y| (y * solid.width + x) * 4);
            column.filter(|&at| solid.pixels[at] == 255).nth(20).map(|at| (x, at))
        })
        .collect();
    assert!(inside.len() > 200, "{} columns run through a letter", inside.len());
    for colors in ["many", "two", "closed"] {
        for frame in [0, 10, 25] {
            let picture = shot(colors, frame);
            for &(x, from) in &inside {
                let Some(&(_, to)) = inside.iter().find(|(other, _)| *other == x + 20) else { continue };
                let [before, after] = [from, to].map(|at| &picture.pixels[at..at + 3]);
                let step = after.iter().zip(before).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
                assert!(step < 25, "{colors}, frame {frame}: {step} in the 20 columns from {x}");
            }
        }
    }
}
