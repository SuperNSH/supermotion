use std::{
    io::BufReader,
    path::{Path, PathBuf},
    process::Command,
};

use supermotion::init::{Aspect, Style, Template, scaffold_styled, scaffold_with};
use supermotion::render::StillSummary;
use supermotion::review::{self, Source};
use supermotion::{StillJob, render_still};

const SHAPES: [(Aspect, &str); 3] = [(Aspect::Landscape, "16x9"), (Aspect::Portrait, "9x16"), (Aspect::Square, "1x1")];
const SCALE: f32 = 0.15;

fn decode_png(path: &Path) -> (u32, u32, Vec<u8>) {
    let file = BufReader::new(std::fs::File::open(path).expect("the PNG"));
    let mut reader = png::Decoder::new(file).read_info().expect("a PNG header");
    let mut buffer = vec![0; reader.output_buffer_size().expect("a buffer size")];
    let info = reader.next_frame(&mut buffer).expect("PNG pixels");
    assert_eq!(info.color_type, png::ColorType::Rgba);
    buffer.truncate(info.buffer_size());
    (info.width, info.height, buffer)
}

fn paints_something(pixels: &[u8]) -> bool {
    let corner = &pixels[..4];
    let differing = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| pixel.iter().zip(corner).any(|(value, base)| value.abs_diff(*base) > 8))
        .count();
    differing * 100 >= pixels.len() / 4
}

fn middle_frame(template: Template, shape: Aspect, dir: &Path) -> (PathBuf, StillSummary) {
    let info = template.info();
    let project = dir.join(format!("{}-{shape:?}", info.name));
    scaffold_with(&project, false, template, shape).unwrap_or_else(|error| panic!("{}: {error}", info.name));
    let still = project.join("middle.png");
    let mut job = StillJob::new(project.join("video.tsx"), &still);
    job.frame = info.frames / 2;
    job.scale = SCALE;
    let summary = render_still(&job).unwrap_or_else(|error| panic!("{} at {shape:?}: {error}", info.name));
    (still, summary)
}

#[test]
fn every_template_paints_its_middle_frame_in_every_shape() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for template in Template::ALL {
        for (shape, label) in SHAPES {
            let name = template.info().name;
            let (still, summary) = middle_frame(template, shape, dir.path());
            let oriented = match shape {
                Aspect::Landscape => summary.width > summary.height,
                Aspect::Portrait => summary.height > summary.width,
                Aspect::Square => summary.width == summary.height,
                _ => false,
            };
            assert!(oriented, "{name} at {label} is {}x{}", summary.width, summary.height);
            let (width, height, pixels) = decode_png(&still);
            assert_eq!((width, height), (summary.width, summary.height), "{name} at {label}");
            assert!(paints_something(&pixels), "{name} at {label}: the middle frame is blank");
        }
    }
}

const STYLED: [&str; 13] = [
    "quote",
    "news",
    "code",
    "pitch",
    "lyrics",
    "event",
    "social",
    "listicle",
    "explainer",
    "stats",
    "promo",
    "listing",
    "slideshow",
];

#[test]
fn the_styled_templates_draw_from_style_presets_and_bundled_fonts() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("templates");
    let mut defaults = Vec::new();
    for name in STYLED {
        let source = std::fs::read_to_string(root.join(format!("{name}.tsx"))).expect("the template");
        assert!(source.contains("stylePresets[STYLE]"), "{name} reads its style from stylePresets");
        assert!(source.contains("<ThemeProvider theme={STYLE}>"), "{name} gives its style to the blocks");
        for navy in ["#0b1220", "#0f172a", "#111827", "#111c31", "#05070d"] {
            assert!(!source.contains(navy), "{name} hardcodes {navy}");
        }
        let line = source.lines().find(|line| line.starts_with("const STYLE: StyleId = ")).expect("a style line");
        defaults.push(line.to_owned());
    }
    defaults.sort();
    defaults.dedup();
    assert!(defaults.len() >= 8, "the styled templates default to at least eight styles: {defaults:?}");
}

#[test]
fn init_style_scaffolds_a_template_in_that_art_style() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut stills = Vec::new();
    for style in ["editorial-folio", "kinetic-broadcast"] {
        let project = dir.path().join(style);
        let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
            .args(["init", "--template", "product", "--style", style])
            .arg(&project)
            .output()
            .expect("the CLI starts");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let source = std::fs::read_to_string(project.join("video.tsx")).expect("video.tsx");
        assert!(source.contains(&format!("const STYLE: StyleId = \"{style}\";")), "{source}");
        let still = project.join("middle.png");
        let mut job = StillJob::new(project.join("video.tsx"), &still);
        job.frame = Template::Product.info().frames / 2;
        job.scale = SCALE;
        render_still(&job).unwrap_or_else(|error| panic!("{style}: {error}"));
        stills.push(decode_png(&still).2);
    }
    assert!(stills[0] != stills[1], "two styles paint two different frames");
    let refused = Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .args(["init", "--style", "vaporwave"])
        .arg(dir.path().join("refused"))
        .output()
        .expect("the CLI starts");
    assert!(!refused.status.success(), "an unknown style is refused");
    assert!(String::from_utf8_lossy(&refused.stderr).contains("tactile-candy"), "the error lists the styles");
}

#[test]
fn init_list_prints_each_template_with_its_description_and_writes_nothing() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .current_dir(dir.path())
        .args(["init", "--list"])
        .output()
        .expect("the CLI starts");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), Template::ALL.len(), "{stdout}");
    for template in Template::ALL {
        let info = template.info();
        let line = lines
            .iter()
            .find(|line| line.split_whitespace().next() == Some(info.name))
            .unwrap_or_else(|| panic!("{} is listed in {stdout}", info.name));
        assert!(line.contains(info.description), "{line}");
    }
    assert!(!dir.path().join("video.tsx").exists());
}

#[test]
fn the_readme_table_lists_every_template_as_init_list_prints_it() {
    let readme = include_str!("../../../../README.md");
    for template in Template::ALL {
        let info = template.info();
        let length = if info.frames % 30 == 0 {
            format!("{} s", info.frames / 30)
        } else {
            format!("{:.1} s", f64::from(info.frames) / 30.0)
        };
        let row = format!("| `{}` | {length} | {} |", info.name, info.description);
        assert!(readme.lines().any(|line| line == row), "the README has no row `{row}`");
    }
}

#[test]
fn init_template_podcast_scaffolds_a_16_9_video_of_480_frames() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .current_dir(dir.path())
        .args(["init", "--template", "podcast"])
        .output()
        .expect("the CLI starts");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let video = std::fs::read_to_string(dir.path().join("video.tsx")).expect("the scaffolded video");
    assert!(video.contains("const WIDTH = 1920;\nconst HEIGHT = 1080;"), "{video}");
    assert!(video.contains("const DURATION = 480;"), "{video}");
}

#[test]
fn the_changelog_kind_labels_read_in_every_style() {
    let mut low = Vec::new();
    for style in Style::ALL {
        let dir = tempfile::tempdir().expect("a temp dir");
        scaffold_styled(dir.path(), false, Template::Changelog, Aspect::Landscape, Some(style)).expect("scaffolds");
        let report = review::check(&Source::new(dir.path().join("video.tsx"))).expect("checks");
        low.extend(
            report
                .findings
                .iter()
                .filter(|finding| finding.code == "MOTION_W006")
                .filter(|finding| finding.frames.is_none_or(|frames| frames.end - frames.start >= 2))
                .map(|finding| {
                    format!("{}: {:?} {:?} {}", style.name(), finding.frames, finding.node, finding.message)
                }),
        );
    }
    assert!(low.is_empty(), "{low:#?}");
}

#[test]
fn the_template_reference_lists_every_shipped_template() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let page = std::fs::read_to_string(root.join("../../skills/supermotion/reference/review.md")).expect("the page");
    for template in Template::ALL {
        let name = template.info().name;
        assert!(page.contains(&format!("`{name}`")), "review.md does not list template `{name}`");
    }
}

#[test]
fn the_ad_templates_render_one_video_per_data_row() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for (name, rows) in [
        (
            "promo",
            r#"{"id":"bag","headline":"Bag week","price":"$40"}
{"id":"lamp","headline":"Lamp week","price":"$25"}"#,
        ),
        (
            "listing",
            r#"{"id":"alder","title":"Flat on Alder Lane","price":"$410,000","beds":1}
{"id":"birch","title":"House on Birch Road","price":"$920,000","beds":4}"#,
        ),
        (
            "slideshow",
            r#"{"id":"coast","title":"A week on the coast"}
{"id":"hills","title":"A week in the hills"}"#,
        ),
    ] {
        let project = dir.path().join(name);
        let run = |args: &[&str]| {
            let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
                .current_dir(&project)
                .args(args)
                .output()
                .expect("the CLI starts");
            assert!(output.status.success(), "{name}: {}", String::from_utf8_lossy(&output.stderr));
        };
        std::fs::create_dir_all(&project).expect("a project dir");
        run(&["init", ".", "--template", name]);
        std::fs::write(project.join("rows.jsonl"), rows).expect("the rows");
        run(&["batch", "video.tsx", "--data", "rows.jsonl", "--out", "{id}.mp4", "--scale", "0.1"]);
        let videos: Vec<Vec<u8>> = rows
            .lines()
            .map(|row| {
                let id = row.split('"').nth(3).expect("an id");
                std::fs::read(project.join(format!("{id}.mp4"))).expect("a video")
            })
            .collect();
        assert_eq!(videos.len(), 2);
        assert!(videos[0] != videos[1], "{name}: the rows changed nothing");
    }
}

fn texts_of(template: &str, shape: &str, props: &str) -> Vec<serde_json::Value> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
            .current_dir(dir.path())
            .args(args)
            .output()
            .expect("the CLI starts");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        output.stdout
    };
    run(&["init", ".", "--template", template, "--format", shape]);
    let report = run(&["inspect", "video.tsx", "--frame", "180", "--props", props, "--json"]);
    let report: serde_json::Value = serde_json::from_slice(&report).expect("JSON");
    report["texts"].as_array().expect("the texts").clone()
}

fn words(texts: &[serde_json::Value]) -> Vec<&str> {
    texts.iter().map(|text| text["text"].as_str().expect("a string")).collect()
}

fn lines_of(texts: &[serde_json::Value], wanted: &str) -> u32 {
    let text = texts.iter().find(|text| text["text"] == wanted).unwrap_or_else(|| panic!("no {wanted}"));
    let number = |value: &serde_json::Value| value.as_f64().expect("a number");
    (number(&text["rect"]["height"]) / (number(&text["fontSize"]) * 1.25)).round().max(1.0) as u32
}

#[test]
fn a_listing_never_breaks_a_price_or_an_area() {
    let texts = texts_of("listing", "16:9", r#"{"price":"$12,500,000","area":"12,500 m²"}"#);
    assert_eq!(lines_of(&texts, "$12,500,000"), 1);
    assert_eq!(lines_of(&texts, "12,500 m²"), 1);
}

#[test]
fn a_listing_with_its_longest_values_stays_in_the_frame() {
    let props = r#"{"status":"WWWWWWWW MMMMMMMM WWWWWW","title":"MMMMMMMM WWWWWWWW MMMMMMMM WWWWWWWW MMMMMMMMMMMM","address":"WWWWWWWW MMMMMMMM WWWWWWWW MMMMMMMM WWWWWWWWWWWW","price":"$999,999,999,999","beds":99,"baths":99,"area":"100,000 m²"}"#;
    for (shape, height) in [("16:9", 1080.0), ("9:16", 1920.0), ("1:1", 1080.0)] {
        for text in texts_of("listing", shape, props) {
            let (top, bottom) = (text["bounds"]["top"].as_f64(), text["bounds"]["bottom"].as_f64());
            assert!(top >= Some(0.0) && bottom <= Some(height), "{shape}: {text}");
        }
    }
}

#[test]
fn a_listing_counts_one_bed_and_one_bath() {
    let one = texts_of("listing", "16:9", r#"{"beds":1,"baths":1}"#);
    assert!(words(&one).contains(&"bed") && words(&one).contains(&"bath"), "{:?}", words(&one));
    let none = texts_of("listing", "16:9", r#"{"beds":0,"baths":2}"#);
    assert!(words(&none).contains(&"beds") && words(&none).contains(&"baths"), "{:?}", words(&none));
}

#[test]
fn a_slideshow_puts_its_sample_captions_only_on_its_sample_pictures() {
    let sample = "Out on the water";
    let own =
        r#"{"photos":["data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='8' height='6'/>"]}"#;
    let shown = |props: &str| {
        let texts = texts_of("slideshow", "16:9", props);
        words(&texts).join(" | ")
    };
    assert!(shown("{}").contains(sample), "{}", shown("{}"));
    assert_eq!(shown(own), "");
    let captioned = own.replace("]}", r#"],"captions":["Mine"]}"#);
    assert_eq!(shown(&captioned), "Mine");
}

#[test]
fn the_templates_are_readable_and_do_not_flash() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for (template, shape) in [
        (Template::Event, Aspect::Landscape),
        (Template::Listicle, Aspect::Landscape),
        (Template::Listing, Aspect::Landscape),
        (Template::Quiz, Aspect::Landscape),
        (Template::Social, Aspect::Landscape),
        (Template::Stats, Aspect::Square),
        (Template::Lyrics, Aspect::Square),
    ] {
        let name = template.info().name;
        let project = dir.path().join(name);
        scaffold_with(&project, false, template, shape).unwrap_or_else(|error| panic!("{name}: {error}"));
        let report = review::check(&Source::new(project.join("video.tsx"))).expect("the template checks");
        let wrong: Vec<_> = report
            .findings
            .iter()
            .filter(|finding| ["MOTION_W006", "MOTION_W009", "MOTION_W018"].contains(&finding.code))
            .collect();
        assert!(wrong.is_empty(), "{name}: {wrong:?}");
    }
}
