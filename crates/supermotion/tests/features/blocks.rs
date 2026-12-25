use std::collections::HashSet;
use std::path::{Path, PathBuf};

use supermotion::init::{Aspect, Template, scaffold, scaffold_with};
use supermotion::{Error, StillJob, render_still};

const TEMPLATES: [Template; 6] =
    [Template::Blank, Template::Captions, Template::Explainer, Template::Chart, Template::Social, Template::Product];

const ASPECTS: [(Aspect, u32, u32); 3] =
    [(Aspect::Landscape, 1920, 1080), (Aspect::Portrait, 1080, 1920), (Aspect::Square, 1080, 1080)];

#[derive(Debug)]
struct Image {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Image {
    fn at(&self, x: u32, y: u32) -> [u8; 3] {
        let index = ((y * self.width + x) * 4) as usize;
        [self.pixels[index], self.pixels[index + 1], self.pixels[index + 2]]
    }

    fn count(&self, matches: impl Fn([u8; 3]) -> bool) -> usize {
        (0..self.height)
            .flat_map(|y| (0..self.width).map(move |x| (x, y)))
            .filter(|&(x, y)| matches(self.at(x, y)))
            .count()
    }

    fn accent(&self) -> usize {
        self.count(is_accent)
    }

    fn rightmost(&self, matches: impl Fn([u8; 3]) -> bool) -> Option<u32> {
        (0..self.width).rev().find(|&x| (0..self.height).any(|y| matches(self.at(x, y))))
    }

    fn leftmost(&self, matches: impl Fn([u8; 3]) -> bool) -> Option<u32> {
        (0..self.width).find(|&x| (0..self.height).any(|y| matches(self.at(x, y))))
    }

    fn span_in(&self, rows: std::ops::Range<u32>, matches: impl Fn([u8; 3]) -> bool) -> Option<(u32, u32)> {
        let columns: Vec<u32> = (0..self.width).filter(|&x| rows.clone().any(|y| matches(self.at(x, y)))).collect();
        Some((*columns.first()?, *columns.last()?))
    }
}

fn is_accent(pixel: [u8; 3]) -> bool {
    pixel[1] > 200 && pixel[0] < 60 && pixel[2] < 60
}

fn is_white(pixel: [u8; 3]) -> bool {
    pixel.iter().all(|&channel| channel > 200)
}

fn is_dark(pixel: [u8; 3]) -> bool {
    pixel[0] < 128
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/blocks").join(name)
}

fn decode(path: &Path) -> Image {
    let file = std::io::BufReader::new(std::fs::File::open(path).expect("the still"));
    let mut reader = png::Decoder::new(file).read_info().expect("a PNG header");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a buffer size")];
    let info = reader.next_frame(&mut pixels).expect("PNG pixels");
    assert_eq!(info.color_type, png::ColorType::Rgba);
    Image { width: info.width, height: info.height, pixels }
}

fn still(composition: &str, frame: u32) -> Result<Image, Error> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let out = dir.path().join("still.png");
    let mut job = StillJob::new(fixture("blocks.tsx"), &out);
    job.composition = Some(composition.to_owned());
    job.frame = frame;
    render_still(&job)?;
    Ok(decode(&out))
}

#[test]
fn every_template_renders_in_every_aspect() {
    for template in TEMPLATES {
        for (aspect, width, height) in ASPECTS {
            let dir = tempfile::tempdir().expect("a temp dir");
            let project = dir.path().join("app");
            scaffold_with(&project, false, template, aspect).expect("scaffolds");
            let out = dir.path().join("frame.png");
            let mut job = StillJob::new(project.join("video.tsx"), &out);
            job.frame = 40;
            job.scale = 0.25;
            render_still(&job).unwrap_or_else(|error| panic!("{template:?} at {aspect:?}: {error}"));
            let image = decode(&out);
            assert_eq!((image.width, image.height), (width / 4, height / 4), "{template:?} at {aspect:?}");
            let colors: HashSet<[u8; 3]> = (0..image.height)
                .step_by(8)
                .flat_map(|y| (0..image.width).step_by(8).map(move |x| (x, y)))
                .map(|(x, y)| image.at(x, y))
                .collect();
            assert!(colors.len() > 4, "{template:?} at {aspect:?} paints {} colors", colors.len());
        }
    }
}

#[test]
fn the_default_scaffold_is_the_blank_template_in_16_9() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let default = scaffold(&dir.path().join("default"), false).expect("scaffolds");
    let explicit =
        scaffold_with(&dir.path().join("explicit"), false, Template::Blank, Aspect::Landscape).expect("scaffolds");
    let video = |files: &[PathBuf]| std::fs::read(&files[0]).expect("video.tsx");
    assert_eq!(video(&default.files), video(&explicit.files));
    let text = String::from_utf8(video(&default.files)).expect("UTF-8");
    assert!(text.contains("const WIDTH = 1920;\nconst HEIGHT = 1080;"), "{text}");
}

#[test]
fn a_badge_shows_its_accent_and_leaves_when_its_duration_ends() {
    assert_eq!(still("badge", 0).expect("renders").accent(), 0, "the badge fades in from nothing");
    assert!(still("badge", 20).expect("renders").accent() > 4000, "the pill is painted in the accent");
    assert!(still("badge-leaves", 10).expect("renders").accent() > 4000);
    assert_eq!(still("badge-leaves", 45).expect("renders").accent(), 0, "the badge is gone after its duration");
}

#[test]
fn a_lower_third_draws_its_accent_bar_on_the_left_with_text_in_the_foreground() {
    let image = still("lower-third", 40).expect("renders");
    let bar = image.count(is_accent);
    assert!(bar > 200, "the accent bar is painted: {bar}");
    assert!(image.rightmost(is_accent).expect("an accent pixel") < image.width / 2, "the bar sits on the left");
    assert!(
        image.count(|pixel| pixel[0] > 200 && pixel[2] > 200 && pixel[1] < 60) > 500,
        "the name uses the foreground"
    );
}

#[test]
fn a_progress_bar_fills_across_the_composition() {
    assert_eq!(still("progress", 0).expect("renders").accent(), 0, "nothing is filled at the first frame");
    let middle = still("progress", 60).expect("renders");
    let half = middle.rightmost(is_accent).expect("a filled edge") as f64 / f64::from(middle.width);
    assert!((0.45..0.55).contains(&half), "halfway through, the bar fills half the width: {half}");
    let last = still("progress", 119).expect("renders");
    assert!(last.rightmost(is_accent).expect("a filled edge") >= last.width - 4, "the last frame fills the width");
}

#[test]
fn a_cursor_moves_along_its_path() {
    let start = still("cursor", 0).expect("renders");
    let near = |image: &Image, x0: u32, y0: u32| {
        (x0..x0 + 32).flat_map(|x| (y0..y0 + 40).map(move |y| (x, y))).any(|(x, y)| is_white(image.at(x, y)))
    };
    assert!(near(&start, 100, 100), "the arrow starts at its first point");
    assert!(!near(&start, 400, 200), "the arrow is not yet at its last point");
    let end = still("cursor", 60).expect("renders");
    assert!(near(&end, 400, 200), "the arrow reaches its last point");
}

#[test]
fn a_connector_draws_its_line_over_time() {
    let early = still("connector", 5).expect("renders");
    let late = still("connector", 30).expect("renders");
    assert!(!is_accent(early.at(1000, 540)), "the line is still being drawn at frame 5");
    assert!(is_accent(late.at(1000, 540)), "the line is complete at frame 30");
    assert!(early.accent() < late.accent());
}

#[test]
fn an_icon_path_fills_its_box() {
    let image = still("icon", 20).expect("renders");
    assert!(is_accent(image.at(240, 240)), "the centre of the filled box is in the icon colour");
    assert!(!is_accent(image.at(600, 600)), "outside the box is untouched");
}

#[test]
fn a_comparison_splits_at_its_fraction() {
    let image = still("comparison", 20).expect("renders");
    assert_eq!(image.at(480, 540), [255, 0, 0], "the left half shows the before panel");
    assert_eq!(image.at(1440, 540), [0, 0, 255], "the right half shows the after panel");
}

#[test]
fn a_badge_centres_itself_in_a_centred_parent() {
    let image = still("badge-centred", 30).expect("renders");
    let left = image.leftmost(is_accent).expect("the badge is painted");
    let right = image.rightmost(is_accent).expect("the badge is painted");
    assert!(left > image.width / 3 && right < image.width * 2 / 3, "the badge spans {left}..{right}, not the width");
}

#[test]
fn a_spotlight_moves_its_hole_with_its_position() {
    let early = still("spotlight", 20).expect("renders");
    assert!(is_white(early.at(500, 200)), "the hole is at x = 500 at frame 20");
    assert!(is_dark(early.at(900, 200)), "the rest is dimmed");
    let late = still("spotlight", 60).expect("renders");
    assert!(is_white(late.at(900, 200)), "the hole has moved to x = 900 at frame 60");
    assert!(is_dark(late.at(500, 200)), "the old position is dimmed again");
}

#[test]
fn an_animated_block_changes_between_frames_and_repeats_its_frames() {
    let first = still("marquee", 0).expect("renders");
    let later = still("marquee", 30).expect("renders");
    assert_ne!(first.pixels, later.pixels, "the marquee moves");
    assert_eq!(later.pixels, still("marquee", 30).expect("renders").pixels, "the same frame paints the same pixels");
}

#[test]
fn a_qr_code_draws_the_verified_module_grid() {
    let image = still("qr", 20).expect("renders");
    let expected: Vec<Vec<bool>> = std::fs::read_to_string(fixture("qr-matrix.txt"))
        .expect("the matrix")
        .lines()
        .map(|row| row.chars().map(|cell| cell == '1').collect())
        .collect();
    let modules = expected.len() as u32;
    let mut left = u32::MAX;
    let mut right = 0;
    let mut top = u32::MAX;
    let mut bottom = 0;
    for y in 0..image.height {
        for x in 0..image.width {
            if is_dark(image.at(x, y)) {
                left = left.min(x);
                right = right.max(x);
                top = top.min(y);
                bottom = bottom.max(y);
            }
        }
    }
    let cell = f64::from(right - left + 1) / f64::from(modules);
    for (row, cells) in expected.iter().enumerate() {
        for (column, &dark) in cells.iter().enumerate() {
            let x = left + ((column as f64 + 0.5) * cell) as u32;
            let y = top + ((row as f64 + 0.5) * cell) as u32;
            assert_eq!(is_dark(image.at(x, y)), dark, "module ({column}, {row})");
        }
    }
    assert_eq!(bottom - top + 1, right - left + 1, "the symbol is square");
}

#[test]
fn the_captions_template_centres_its_caption_in_the_bottom_of_the_frame() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let project = dir.path().join("app");
    scaffold_with(&project, false, Template::Captions, Aspect::Landscape).expect("scaffolds");
    let out = dir.path().join("frame.png");
    let mut job = StillJob::new(project.join("video.tsx"), &out);
    job.frame = 160;
    render_still(&job).expect("renders");
    let image = decode(&out);
    let (left, right) = image
        .span_in(image.height * 3 / 5..image.height, is_white)
        .expect("the caption is painted in the bottom 40 per cent");
    let centre = f64::from(left + right) / 2.0 / f64::from(image.width);
    assert!((0.45..0.55).contains(&centre), "the caption centre is at {centre} of the width");
}

#[test]
fn init_takes_a_template_and_a_frame_shape() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let run = |name: &str, args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_supermotion"))
            .arg("init")
            .arg(dir.path().join(name))
            .args(args)
            .output()
            .expect("runs supermotion")
    };
    let stderr = |output: &std::process::Output| String::from_utf8_lossy(&output.stderr).into_owned();
    let template = run("template", &["--template", "bogus"]);
    assert!(!template.status.success(), "an unknown template is refused");
    assert!(stderr(&template).contains("bogus"), "{}", stderr(&template));
    let format = run("format", &["--format", "4:3"]);
    assert!(!format.status.success(), "an unknown frame shape is refused");
    assert!(stderr(&format).contains("4:3"), "{}", stderr(&format));
    let social = run("social", &["--template", "social", "--format", "9:16"]);
    assert!(social.status.success(), "{}", stderr(&social));
    let video = std::fs::read_to_string(dir.path().join("social/video.tsx")).expect("video.tsx");
    assert!(video.contains("const WIDTH = 1080;\nconst HEIGHT = 1920;"), "{video}");
}

#[test]
fn invalid_props_fail_naming_the_block_and_the_value() {
    let countdown = still("bad-countdown", 0).expect_err("a negative countdown is refused");
    assert!(countdown.to_string().contains("Countdown: seconds must be a finite number"), "{countdown}");
    assert!(countdown.to_string().contains("got -1"), "{countdown}");
    let icon = still("bad-icon", 0).expect_err("an icon with path and svg is refused");
    assert!(icon.to_string().contains("Icon: give exactly one of name"), "{icon}");
}

#[test]
fn compact_stat_card_fits_numeral_without_clipping() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let out = dir.path().join("stat.png");
    let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/blocks/compact-stat.tsx");
    let mut job = StillJob::new(entry, &out);
    job.frame = 9;
    render_still(&job).expect("renders compact stat");
    let image = decode(&out);
    let card_top = (0..image.height)
        .find(|&y| (800..1120).any(|x| image.at(x, y)[0] > 40 || image.at(x, y)[1] > 40 || image.at(x, y)[2] > 60))
        .expect("card renders");
    let card_bottom = (0..image.height)
        .rev()
        .find(|&y| (800..1120).any(|x| image.at(x, y)[0] > 40 || image.at(x, y)[1] > 40 || image.at(x, y)[2] > 60))
        .expect("card renders");
    let card_height = card_bottom - card_top + 1;
    assert!(card_height <= 192, "compact StatCard must respect height 186, got {card_height}");
    let white_rows: Vec<u32> =
        (card_top..=card_bottom).filter(|&y| (840..1080).any(|x| is_white(image.at(x, y)))).collect();
    assert!(!white_rows.is_empty(), "numeral renders");
    let numeral_height = white_rows.last().unwrap() - white_rows.first().unwrap() + 1;
    assert!(numeral_height < 90, "numeral should fit on one line, not wrap ({numeral_height}px tall)");
}

fn still_fixture(file: &str, composition: &str, frame: u32) -> Result<Image, Error> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let out = dir.path().join("still.png");
    let mut job = StillJob::new(fixture(file), &out);
    job.composition = Some(composition.to_owned());
    job.frame = frame;
    render_still(&job)?;
    Ok(decode(&out))
}

#[test]
fn browser_and_phone_frames_adapt_to_dark_theme_and_explicit_mode() {
    let dark = still_fixture("browser-theme.tsx", "browser-dark", 35).expect("dark browser renders");
    let titlebar = dark.at(950, 108);
    assert!(
        titlebar[0] < 35 && titlebar[1] < 45 && titlebar[2] < 65,
        "explicit theme=dark paints dark titlebar chrome, got {titlebar:?}"
    );
    let url_pill = dark.at(300, 110);
    assert!(
        url_pill[0] < 50 && url_pill[1] < 60 && url_pill[2] < 80 && url_pill != titlebar,
        "explicit theme=dark paints subtle dark URL pill distinct from titlebar: pill={url_pill:?} bar={titlebar:?}"
    );

    let auto_dark = still_fixture("browser-theme.tsx", "browser-auto-dark", 35).expect("auto dark browser renders");
    let auto_dark_bar = auto_dark.at(950, 108);
    assert!(
        auto_dark_bar[0] < 35 && auto_dark_bar[1] < 45 && auto_dark_bar[2] < 65,
        "BrowserFrame under kinetic-broadcast inherits dark chrome, got {auto_dark_bar:?}"
    );

    let auto_light = still_fixture("browser-theme.tsx", "browser-auto-light", 35).expect("auto light browser renders");
    let auto_light_bar = auto_light.at(950, 108);
    assert!(
        auto_light_bar[0] > 210 && auto_light_bar[1] > 215 && auto_light_bar[2] > 220,
        "BrowserFrame under editorial-folio inherits light chrome, got {auto_light_bar:?}"
    );

    let explicit_light =
        still_fixture("browser-theme.tsx", "browser-explicit-light", 35).expect("explicit light browser renders");
    let explicit_light_bar = explicit_light.at(950, 108);
    assert!(
        explicit_light_bar[0] > 210 && explicit_light_bar[1] > 215 && explicit_light_bar[2] > 220,
        "explicit theme=light overrides dark ThemeProvider, got {explicit_light_bar:?}"
    );

    let phone_dark = still_fixture("browser-theme.tsx", "phone-dark", 35).expect("dark phone renders");
    let phone_light = still_fixture("browser-theme.tsx", "phone-light", 35).expect("light phone renders");
    let dark_bezel = phone_dark.at(540, 70);
    let light_bezel = phone_light.at(540, 70);
    assert!(
        dark_bezel[0] < 40 && dark_bezel[1] < 45 && dark_bezel[2] < 55,
        "PhoneFrame theme=dark paints dark bezel, got {dark_bezel:?}"
    );
    assert!(
        light_bezel[0] > 190 && light_bezel[1] > 195 && light_bezel[2] > 205,
        "PhoneFrame theme=light paints light bezel, got {light_bezel:?}"
    );

    let bad = still_fixture("browser-theme.tsx", "browser-bad-theme", 0).expect_err("invalid theme string is refused");
    assert!(bad.to_string().contains("BrowserFrame") && bad.to_string().contains("theme"), "{bad}");
}

#[test]
fn stat_card_is_hairline_on_editorial_and_hard_shadow_on_neobrutal() {
    let editorial = still_fixture("stat-surface.tsx", "editorial", 35).expect("editorial stat card renders");
    let parchment = [243u8, 237, 226];
    for y in [420u32, 430, 445] {
        let pixel = editorial.at(500, y);
        assert!(
            pixel.iter().zip(parchment).all(|(a, b)| a.abs_diff(b) <= 4),
            "editorial StatCard must have no muddy drop shadow halo at y={y}, got {pixel:?}"
        );
    }

    let neobrutal = still_fixture("stat-surface.tsx", "neobrutal", 35).expect("neobrutal stat card renders");
    let below_shadow = neobrutal.at(500, 414);
    let right_shadow = neobrutal.at(704, 300);
    assert!(
        below_shadow[0] < 30 && below_shadow[1] < 30 && below_shadow[2] < 30,
        "neobrutal StatCard keeps hard bottom offset shadow, got {below_shadow:?}"
    );
    assert!(
        right_shadow[0] < 30 && right_shadow[1] < 30 && right_shadow[2] < 30,
        "neobrutal StatCard keeps hard right offset shadow, got {right_shadow:?}"
    );
    let outside = neobrutal.at(500, 432);
    assert!(
        outside[0] > 240 && outside[1] > 210 && outside[2] < 90,
        "outside neobrutal hard shadow stays clean ground, got {outside:?}"
    );
}

fn numerals(props: serde_json::Value) -> (usize, Vec<u8>) {
    let dir = tempfile::tempdir().expect("a temp dir");
    let out = dir.path().join("numerals.png");
    let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/blocks/numerals.tsx");
    let mut job = StillJob::new(entry, &out);
    job.frame = 60;
    job.props = Some(props);
    render_still(&job).expect("renders");
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&out).expect("the still")));
    let mut reader = decoder.read_info().expect("a PNG");
    let width = reader.info().width as usize;
    let mut pixels = vec![0; reader.output_buffer_size().expect("a size")];
    reader.next_frame(&mut pixels).expect("pixels");
    (width, pixels)
}

#[test]
fn counting_blocks_give_every_digit_one_width() {
    for which in ["stat", "likes"] {
        let end = |value: u32| {
            let (width, pixels) = numerals(serde_json::json!({ "which": which, "value": value, "name": "a" }));
            let red = |pixel: &[u8]| pixel[0] > 200 && pixel[1] < 40 && pixel[2] < 40;
            pixels.chunks(4).enumerate().filter(|(_, pixel)| red(pixel)).map(|(at, _)| at % width).max()
        };
        let (ones, zeros) = (end(1_111_111).expect("ink"), end(8_888_888).expect("ink"));
        assert!(ones.abs_diff(zeros) <= 8, "{which}: ones end at {ones}, eights at {zeros}");
    }
}

#[test]
fn an_avatar_initial_is_a_whole_emoji() {
    let coder = "\u{1F469}\u{200D}\u{1F4BB}";
    for which in ["testimonial", "post", "notification"] {
        let blue = |name: &str| {
            let (width, pixels) = numerals(serde_json::json!({ "which": which, "value": 1, "name": name }));
            let accent = |pixel: &[u8]| pixel[2] > 240 && pixel[0] < 16 && pixel[1] < 16;
            let places: Vec<usize> =
                pixels.chunks(4).enumerate().filter(|(_, pixel)| accent(pixel)).map(|(at, _)| at).collect();
            let rows = places.iter().map(|at| at / width);
            let columns = places.iter().map(|at| at % width);
            let (top, bottom) = (rows.clone().min().expect("an avatar"), rows.max().expect("an avatar"));
            let (left, right) = (columns.clone().min().expect("an avatar"), columns.max().expect("an avatar"));
            (top..=bottom).flat_map(|y| pixels[(y * width + left) * 4..=(y * width + right) * 4].to_vec()).collect()
        };
        let (alone, partial): (Vec<u8>, Vec<u8>) = (blue(coder), blue("\u{1F469}"));
        assert!(alone != partial, "{which}: the initial is the coder, not the woman its first code point draws");
    }
}

#[test]
fn use_unit_reads_points_at_a_1080_short_side() {
    let green = |composition: &str| still(composition, 0).expect("renders").count(is_accent);
    assert_eq!(green("unit-portrait"), 100 * 100);
    assert_eq!(green("unit-4k"), 200 * 200);
}

fn mean_difference(a: &Image, b: &Image) -> f64 {
    assert_eq!(a.pixels.len(), b.pixels.len());
    let total: u64 = a.pixels.iter().zip(&b.pixels).map(|(x, y)| u64::from(x.abs_diff(*y))).sum();
    total as f64 / a.pixels.len() as f64
}

#[test]
fn a_seamless_loop_joins_its_last_frame_to_its_first_without_a_jump() {
    let at = |frame: u32| still("seamless", frame).expect("renders");
    assert_eq!(at(60).pixels, at(0).pixels);
    assert_eq!(at(125).pixels, at(5).pixels);
    assert_eq!(at(30).at(10, 10), [130, 130, 130], "outside the blend the child plays as it is");
    let middle = at(49).at(10, 10)[0];
    assert!((118..=120).contains(&middle), "half way through the blend: {middle}");
    assert_eq!(at(59).at(10, 10), [99, 99, 99], "the last frame is the child one frame before zero");
}

#[test]
fn a_seamless_loop_moves_less_at_the_join_than_a_shader_that_restarts() {
    let at = |composition: &str, frame: u32| still(composition, frame).expect("renders");
    let join = mean_difference(&at("seamless-aurora", 59), &at("seamless-aurora", 60));
    let restart = mean_difference(&at("loop-aurora", 59), &at("loop-aurora", 60));
    assert!(join < restart / 4.0, "join {join}, plain restart {restart}");
}

#[test]
fn a_seamless_loop_refuses_a_blend_as_long_as_the_loop() {
    let error = still("seamless-bad", 0).expect_err("refused");
    assert!(error.to_string().contains("SeamlessLoop: blendFrames must be"), "{error}");
}

#[test]
fn cursor_zoom_grows_around_the_click_and_never_jumps() {
    let shot = |frame| {
        let dir = tempfile::tempdir().expect("a temp dir");
        let out = dir.path().join("zoom.png");
        let mut job = StillJob::new(fixture("cursor-zoom.tsx"), &out);
        job.frame = frame;
        render_still(&job).expect("renders");
        decode(&out)
    };
    let green = |pixel: [u8; 3]| pixel[1] > 200 && pixel[0] < 60 && pixel[2] < 60;
    let before = shot(0);
    assert_eq!(before.span_in(0..180, green), Some((90, 109)));
    let on_click = shot(30);
    assert_eq!(on_click.span_in(0..180, green), Some((80, 119)), "twice as wide around x = 100");

    let dir = tempfile::tempdir().expect("a temp dir");
    let job = StillJob::new(fixture("cursor-zoom-bad.tsx"), dir.path().join("bad.png"));
    let error = render_still(&job).expect_err("a scale below 1").to_string();
    assert!(error.contains("cursorZoom: scale must be a finite number of at least 1"), "{error}");
}

#[test]
fn phone_variants_differ_at_the_top_of_the_screen_and_the_default_is_the_island() {
    let phone = |id: &str| still_fixture("devices.tsx", id, 60).expect("the phone renders");
    let [default, notch, island, punch] = ["phone-default", "phone-notch", "phone-island", "phone-punch"].map(phone);
    assert_eq!(default.pixels, island.pixels);
    let dark = |image: &Image, x: u32, y: u32| is_dark(image.at(x, y)) && image.at(x, y)[1] < 80;
    assert!(dark(&notch, 540, 205), "the notch does not reach the top edge of the screen");
    assert!(!dark(&island, 540, 205) && !dark(&punch, 540, 205));
    assert!(dark(&island, 470, 260), "the island is missing");
    assert!(dark(&punch, 540, 260) && !dark(&punch, 470, 260), "the punch hole is not a small dot");
    let bad = still_fixture("devices.tsx", "phone-bad", 0).expect_err("an unknown variant is refused");
    assert!(bad.to_string().contains("PhoneFrame") && bad.to_string().contains("dimple"), "{bad}");
}

#[test]
fn a_tablet_frame_turns_with_the_composition() {
    let body = |pixel: [u8; 3]| pixel[1] > 150 && pixel[0] < 60;
    for (id, wide) in [("tablet-wide", true), ("tablet-tall", false)] {
        let image = still_fixture("devices.tsx", id, 60).expect("the tablet renders");
        let (left, right) = (image.leftmost(body).expect("a screen"), image.rightmost(body).expect("a screen"));
        let rows: Vec<u32> = (0..image.height).filter(|&y| body(image.at(image.width / 2, y))).collect();
        let (width, height) = (right - left, rows[rows.len() - 1] - rows[0]);
        assert_eq!(width > height, wide, "{id}: the screen is {width} by {height}");
    }
}

#[test]
fn a_tablet_frame_clips_content_taller_than_its_screen() {
    let image = still_fixture("devices.tsx", "tablet-overflow", 60).expect("the tablet renders");
    let below = image.at(image.width / 2, image.height - 20);
    assert!(below[1] < 150 || below[0] > 60, "the content spills below the tablet: {below:?}");
}

const ICON_BOX_LEFT: u32 = 60;
const ICON_UNIT: u32 = 40;

fn green_pixels(image: &Image) -> usize {
    (0..image.height)
        .flat_map(|y| (0..image.width).map(move |x| (x, y)))
        .filter(|&(x, y)| is_accent(image.at(x, y)))
        .count()
}

#[test]
fn an_icon_path_is_traced_over_all_its_draw_frames() {
    let drawn = |frame| {
        let image = still_fixture("icons.tsx", "drawn-path", frame).expect("renders");
        image.span_in(0..image.height, is_accent).map_or(0, |(_, right)| right - ICON_BOX_LEFT)
    };
    assert_eq!(drawn(0), 0);
    let (early, half, done) = (drawn(4), drawn(12), drawn(40));
    assert!((6 * ICON_UNIT..12 * ICON_UNIT).contains(&early), "a tenth of the frames draws {early} px");
    assert!(half > early + 4 * ICON_UNIT && half < done, "{early} {half} {done}");
    assert!((23 * ICON_UNIT..=24 * ICON_UNIT).contains(&done), "the whole line is drawn at the end: {done}");
}

#[test]
fn a_named_icon_is_drawn_and_traced() {
    let whole = green_pixels(&still_fixture("icons.tsx", "rocket", 0).expect("renders"));
    assert!(whole > 50_000, "the rocket covers {whole} pixels");
    let drawing = |frame| green_pixels(&still_fixture("icons.tsx", "rocket-drawing", frame).expect("renders"));
    assert_eq!(drawing(0), 0);
    let part = drawing(6);
    assert!(part > whole / 10 && part < whole * 9 / 10, "{part} of {whole}");
    assert_eq!(drawing(40), whole);
}

#[test]
fn an_older_icon_name_draws_the_renamed_icon() {
    let image = |name| still_fixture("icons.tsx", name, 0).expect("renders");
    let (house, home) = (image("house"), image("home"));
    assert!(green_pixels(&house) > 50_000);
    assert_eq!(house.pixels, home.pixels);
}

#[test]
fn a_solid_dot_has_no_hole_at_any_stroke_width() {
    for (composition, radius) in [("thin-dots", 0.625), ("dots", 1.5)] {
        let image = still_fixture("icons.tsx", composition, 0).expect("renders");
        let at = |units: f64| ICON_BOX_LEFT + (units * f64::from(ICON_UNIT)) as u32;
        for from_centre in [0.0, 0.25, 0.5, radius - 0.1] {
            assert!(is_accent(image.at(at(7.5 + from_centre), at(7.5))), "{composition}: a hole at {from_centre}");
        }
        assert!(!is_accent(image.at(at(7.5 + radius + 0.1), at(7.5))), "{composition}: the dot is too wide");
    }
}

#[test]
fn a_filled_icon_of_lines_only_still_shows() {
    assert!(green_pixels(&still_fixture("icons.tsx", "filled-minus", 0).expect("renders")) > 20_000);
}

#[test]
fn a_filled_icon_fades_in_as_one_shape() {
    let image = still_fixture("icons.tsx", "filled-fading", 6).expect("renders");
    let across = |units: f64| image.at(ICON_BOX_LEFT + (units * f64::from(ICON_UNIT)) as u32, image.height / 2);
    let (outer_edge, inner_edge, inside) = (across(2.5), across(3.5), across(12.0));
    assert!(inside[1] > 40 && inside[1] < 215, "{inside:?}");
    assert_eq!([outer_edge, inner_edge], [inside, inside]);
}

#[test]
fn an_icon_that_cannot_be_drawn_says_why() {
    for (composition, message) in [
        ("misspelled", r#"Icon: no icon "rocet"; did you mean "rocket""#),
        ("one-word", r#"Icon: no icon "arrow"; did you mean "arrow-"#),
        ("unlike", r#"Icon: no icon "qqqqqqqq"; the names are at https://lucide.dev/icons"#),
        ("empty", "Icon: name must be a non-empty string"),
        ("name-and-path", "Icon: give exactly one of name"),
        ("nothing", "Icon: give exactly one of name"),
    ] {
        let error = still_fixture("icons.tsx", composition, 0).expect_err(composition).to_string();
        assert!(error.contains(message), "{composition}: {error}");
    }
}
