use std::{
    collections::BTreeMap,
    path::Path,
    process::{Command, Output},
};

use supermotion::registry::{self, Item};

fn supermotion(project: &Path, args: &[&str]) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_supermotion")).args(args).current_dir(project).output();
    let output = output.expect("the CLI starts");
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    assert!(output.status.success(), "{args:?}\n{}{}", text(&output.stdout), text(&output.stderr));
    output
}

fn write_entry(project: &Path, file: &str, imports: &str, body: &str) {
    let source = format!(
        r##"import {{ mount }} from "nsh";
import {{ AbsoluteFill, Composition }} from "supermotion";
{imports}
function Scene() {{
  return (
    <AbsoluteFill style={{{{ backgroundColor: "#101820", alignItems: "center", justifyContent: "center" }}}}>
      {body}
    </AbsoluteFill>
  );
}}

mount(() => <Composition id="main" width={{640}} height={{360}} fps={{30}} durationInFrames={{60}} component={{Scene}} />);
"##
    );
    std::fs::write(project.join(file), source).unwrap();
}

fn add_to(project: &Path, item: &Item) {
    let added = supermotion(project, &["add", &item.name, "--json"]);
    let added: serde_json::Value = serde_json::from_slice(&added.stdout).expect("JSON");
    let example = item.example.as_deref().unwrap_or_else(|| panic!("{} has no meta.example", item.name));
    let mut imports = String::new();
    let mut names = Vec::new();
    for line in added["imports"].as_array().expect("the import lines") {
        let exported: Vec<&str> = line["names"].as_array().unwrap().iter().map(|name| name.as_str().unwrap()).collect();
        imports += &format!("import {{ {} }} from {};\n", exported.join(", "), line["from"]);
        names.extend(exported);
    }
    write_entry(project, "video.tsx", &imports, example);
    let collisions = format!(
        r##"import * as motion from "supermotion";
for (const name of {}) {{
  if (name in motion) throw new Error(`${{name}} is also an export of "supermotion"`);
}}
"##,
        serde_json::json!(names),
    );
    write_entry(project, "exports.tsx", &collisions, "");
}

fn frames(project: &Path, out: &str, extra: &[&str]) -> BTreeMap<String, Vec<u8>> {
    let args = [&["frames", "video.tsx", "-o", out, "--renderer", "cpu"], extra].concat();
    supermotion(project, &args);
    let written = std::fs::read_dir(project.join(out)).expect("the frames");
    written
        .map(|entry| entry.expect("a frame").path())
        .map(|path| (path.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read(path).unwrap()))
        .collect()
}

#[test]
fn every_official_item_renders_the_same_from_any_worker_count_and_start_frame() {
    for item in registry::official().expect("the embedded items") {
        let dir = tempfile::Builder::new().prefix("supermotion-registry-").tempdir().expect("a temp dir");
        let project = dir.path();
        add_to(project, &item);
        supermotion(project, &["compositions", "exports.tsx"]);
        supermotion(project, &["check", "video.tsx"]);
        supermotion(project, &["still", "video.tsx", "-o", "still.png", "--frame", "30", "--renderer", "cpu"]);
        let one = frames(project, "one", &["--concurrency", "1"]);
        assert_eq!(one.len(), 60, "{}", item.name);
        let four = frames(project, "four", &["--concurrency", "4"]);
        let late = frames(project, "late", &["--concurrency", "4", "--frames", "31..59"]);
        assert_eq!(late.len(), 29, "{}", item.name);
        for (file, pixels) in &one {
            assert!(four.get(file) == Some(pixels), "{}: {file} differs at 4 workers", item.name);
        }
        for (file, pixels) in &late {
            assert!(one.get(file) == Some(pixels), "{}: {file} differs when the render starts at frame 31", item.name);
        }
    }
}

type Look = (&'static str, &'static str, &'static str, &'static [&'static str]);

const WORDS: &str = r##"words={[{ text: "Every", startMs: 200, endMs: 700 }, { text: "word", startMs: 700, endMs: 1200 }, { text: "lands", startMs: 1200, endMs: 1800 }]} theme={{ accent: "#ff00ff" }}"##;
const NAMED: &str = r##"name="Ada Okafor" role="Designer" theme={{ accent: "#ff00ff" }} durationInFrames={60}"##;

const WORD_AND_TITLE_ITEMS: &[Look] = &[
    ("caption-box", "CaptionBox", WORDS, &["box", "marker", "underline"]),
    ("caption-bounce", "CaptionBounce", WORDS, &["pop", "drop", "rise", "stamp"]),
    ("caption-one-word", "CaptionOneWord", WORDS, &[]),
    (
        "caption-speaker",
        "CaptionSpeaker",
        r##"words={[{ text: "Ready", startMs: 200, endMs: 1600, speaker: "Ana" }, { text: "go", startMs: 1600, endMs: 1800, speaker: "Ben" }]} theme={{ accent: "#ff00ff" }}"##,
        &[],
    ),
    (
        "caption-subtitle",
        "CaptionSubtitle",
        r##"words={[{ text: "Spring", startMs: 200, endMs: 1800 }]} theme={{ background: "#ff00ff" }}"##,
        &[],
    ),
    ("lower-third-bar", "LowerThirdBar", NAMED, &["bar", "underline", "side-rule"]),
    ("lower-third-block", "LowerThirdBlock", NAMED, &["block", "stacked", "kicker"]),
    ("lower-third-pill", "LowerThirdPill", NAMED, &["soft", "glass", "outline"]),
    ("lower-third-reveal", "LowerThirdReveal", NAMED, &[]),
    (
        "headline-slam",
        "HeadlineSlam",
        r##"headline="Ship it" theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    (
        "title-lockup",
        "TitleLockup",
        r##"label="New" headline="Faster" subline="Same pixels" theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    (
        "chapter-card",
        "ChapterCard",
        r##"number={2} title="Setup" theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
];

const CALLOUT_ITEMS: &[Look] = &[
    (
        "callout-circle",
        "CalloutCircle",
        r##"target={{ x: 0.3, y: 0.4, width: 0.3, height: 0.2 }} label="Here" theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &["ring", "box", "underline", "arrow"],
    ),
    (
        "step-badge",
        "StepBadge",
        r##"steps={[{ x: 0.3, y: 0.4, label: "Open" }, { x: 0.6, y: 0.6 }]} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    (
        "click-ripple",
        "ClickRipple",
        r##"clicks={[{ x: 0.5, y: 0.5, frame: 24 }]} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &["click", "tap"],
    ),
    (
        "zoom-callout",
        "ZoomCallout",
        r##"region={{ x: 0.1, y: 0.1, width: 0.2, height: 0.2 }} theme={{ accent: "#ff00ff" }} durationInFrames={60}><AbsoluteFill /></ZoomCallout"##,
        &[],
    ),
    ("keystroke", "Keystroke", r##"keys={["Ctrl", "K"]} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##, &[]),
    (
        "cta-lockup",
        "CtaLockup",
        r##"label="Get it" url="example.com" theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    (
        "progress-chapters",
        "ProgressChapters",
        r##"chapters={[{ label: "Intro", from: 0 }, { label: "Setup", from: 20 }]} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
];

fn magenta_pixels(path: &Path) -> usize {
    let file = std::io::BufReader::new(std::fs::File::open(path).expect("the still"));
    let mut reader = png::Decoder::new(file).read_info().expect("a PNG header");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a PNG size")];
    let info = reader.next_frame(&mut pixels).expect("PNG pixels");
    assert_eq!(info.color_type, png::ColorType::Rgba);
    pixels.as_chunks::<4>().0.iter().filter(|p| p[0] > 230 && p[1] < 25 && p[2] > 230).count()
}

fn still(project: &Path, frame: &str) -> std::path::PathBuf {
    let out = format!("{frame}.png");
    supermotion(project, &["still", "video.tsx", "-o", &out, "--frame", frame, "--renderer", "cpu"]);
    project.join(out)
}

fn element(component: &str, variant: &str, props: &str) -> String {
    let close = if props.ends_with(&format!("</{component}")) { ">" } else { " />" };
    format!("<{component} {variant} {props}{close}")
}

#[test]
fn items_show_their_accent_while_on_screen_and_every_variant_differs() {
    for (name, component, props, variants) in WORD_AND_TITLE_ITEMS.iter().chain(CALLOUT_ITEMS) {
        let dir = tempfile::Builder::new().prefix("supermotion-look-").tempdir().expect("a temp dir");
        let project = dir.path();
        supermotion(project, &["add", name]);
        let imports = format!("import {{ {component} }} from \"./components/{name}\";");
        write_entry(project, "video.tsx", &imports, &element(component, "", props));
        assert!(magenta_pixels(&still(project, "30")) > 20, "{name}: no accent at frame 30");
        for frame in ["0", "59"] {
            assert_eq!(magenta_pixels(&still(project, frame)), 0, "{name}: accent at frame {frame}");
        }
        let mut seen: Vec<Vec<u8>> = Vec::new();
        for variant in *variants {
            write_entry(project, "video.tsx", &imports, &element(component, &format!("variant=\"{variant}\""), props));
            let pixels = std::fs::read(still(project, "30")).expect("the still");
            assert!(!seen.contains(&pixels), "{name}: {variant} looks like an earlier variant");
            seen.push(pixels);
        }
        if !variants.is_empty() {
            write_entry(project, "video.tsx", &imports, &element(component, "variant=\"nope\"", props));
            let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
                .args(["still", "video.tsx", "-o", "bad.png", "--renderer", "cpu"])
                .current_dir(project)
                .output()
                .expect("the CLI starts");
            let message = String::from_utf8_lossy(&output.stderr);
            assert!(message.contains(&format!("{component}: variant \"nope\"")), "{name}: {message}");
        }
    }
}

#[test]
fn official_items_pass_check_in_landscape_portrait_and_square() {
    for item in registry::official().expect("the embedded items") {
        let dir = tempfile::Builder::new().prefix("supermotion-sizes-").tempdir().expect("a temp dir");
        let project = dir.path();
        add_to(project, &item);
        for (width, height) in [(1920, 1080), (1080, 1920), (1080, 1080)] {
            let entry = std::fs::read_to_string(project.join("video.tsx")).expect("the entry");
            let sized = entry.replace("width={640} height={360}", &format!("width={{{width}}} height={{{height}}}"));
            std::fs::write(project.join("sized.tsx"), sized).expect("the sized entry");
            supermotion(project, &["check", "sized.tsx"]);
        }
    }
}

const BACKDROP: &str =
    r##"loopFrames={40} theme={{ accent: "#ff00ff", background: "#000000", foreground: "#ffffff" }}"##;

fn rgba_of(path: &Path) -> Vec<[u8; 4]> {
    let file = std::io::BufReader::new(std::fs::File::open(path).expect("the still"));
    let mut reader = png::Decoder::new(file).read_info().expect("a PNG header");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a PNG size")];
    reader.next_frame(&mut pixels).expect("PNG pixels");
    pixels.as_chunks::<4>().0.to_vec()
}

fn refuses(project: &Path, message: &str) {
    let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .args(["still", "video.tsx", "-o", "bad.png", "--renderer", "cpu"])
        .current_dir(project)
        .output()
        .expect("the CLI starts");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(message), "{message}: {stderr}");
}

fn loops_as_a_background(name: &str, component: &str, variants: &[&str]) {
    let dir = tempfile::Builder::new().prefix("supermotion-backdrop-").tempdir().expect("a temp dir");
    let project = dir.path();
    supermotion(project, &["add", name]);
    let imports = format!("import {{ {component} }} from \"./components/{name}\";");
    let show = |props: &str| write_entry(project, "video.tsx", &imports, &format!("<{component} {props} />"));
    let mut seen: Vec<Vec<[u8; 4]>> = Vec::new();
    let named: Vec<String> = variants.iter().map(|variant| format!("variant=\"{variant}\"")).collect();
    for variant in if named.is_empty() { vec![String::new()] } else { named } {
        show(&format!("{variant} {BACKDROP}"));
        let early = rgba_of(&still(project, "5"));
        assert!(early == rgba_of(&still(project, "45")), "{name} {variant}: the loop does not close");
        assert!(early != rgba_of(&still(project, "15")), "{name} {variant}: nothing moves");
        show(&format!("{variant} loopFrames={{40}}"));
        let entry = project.join("video.tsx");
        let source = std::fs::read_to_string(&entry).unwrap();
        std::fs::write(&entry, source.replace("durationInFrames={60} component", "durationInFrames={41} component"))
            .unwrap();
        assert!(
            rgba_of(&still(project, "0")) == rgba_of(&still(project, "40")),
            "{name} {variant}: frame loopFrames is not frame 0"
        );
        let tinted = early.iter().filter(|p| p[0] > 24 && p[2] > 24 && p[1] < p[0] / 2).count();
        assert!(tinted > 200, "{name} {variant}: {tinted} accent pixels");
        assert!(!seen.contains(&early), "{name}: {variant} looks like an earlier variant");
        seen.push(early);
    }
    show(&format!("{BACKDROP} durationInFrames={{60}}"));
    assert!(rgba_of(&still(project, "0")).iter().all(|p| *p == [0, 0, 0, 255]), "{name}: no entrance");
    show("loopFrames={1}");
    refuses(project, &format!("{component}: loopFrames"));
    if !variants.is_empty() {
        show("variant=\"nope\"");
        refuses(project, &format!("{component}: variant \"nope\""));
    }
}

#[test]
fn bg_grid_loops_in_every_pattern() {
    loops_as_a_background("bg-grid", "BgGrid", &["grid", "dots", "hexagons", "stripes", "checks"]);
}

#[test]
fn bg_floor_grid_loops() {
    loops_as_a_background("bg-floor-grid", "BgFloorGrid", &[]);
}

#[test]
fn bg_streaks_loops_in_every_style() {
    loops_as_a_background("bg-streaks", "BgStreaks", &["meteors", "beams", "speed-lines"]);
}

#[test]
fn bg_flow_loops_in_every_liquid() {
    loops_as_a_background("bg-flow", "BgFlow", &["silk", "liquid-metal", "domain-warp"]);
}

#[test]
fn caption_subtitle_keeps_a_wrapped_page_inside_its_strip() {
    let dir = tempfile::Builder::new().prefix("supermotion-strip-").tempdir().expect("a temp dir");
    let project = dir.path();
    supermotion(project, &["add", "caption-subtitle"]);
    let text = "Nothing whatsoever moves anywhere throughout the mountainous valley until springtime eventually thaws everything";
    let words: Vec<String> = text
        .split(' ')
        .enumerate()
        .map(|(at, word)| format!("{{ text: \"{word}\", startMs: {}, endMs: 1900 }}", 100 + at * 20))
        .collect();
    write_entry(
        project,
        "video.tsx",
        "import { CaptionSubtitle } from \"./components/caption-subtitle\";",
        &format!("<CaptionSubtitle words={{[{}]}} theme={{{{ background: \"#ff00ff\" }}}} />", words.join(", ")),
    );
    let file = std::io::BufReader::new(std::fs::File::open(still(project, "30")).expect("the still"));
    let mut reader = png::Decoder::new(file).read_info().expect("a PNG header");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a PNG size")];
    let width = reader.next_frame(&mut pixels).expect("PNG pixels").width as usize;
    let rows = |wanted: fn(&[u8; 4]) -> bool| -> Vec<usize> {
        pixels
            .chunks_exact(width * 4)
            .enumerate()
            .filter(|(_, row)| row.as_chunks::<4>().0.iter().any(wanted))
            .map(|(y, _)| y)
            .collect()
    };
    let strip = rows(|p| p[0] > 230 && p[1] < 25 && p[2] > 230);
    let ink = rows(|p| p[0] > 230 && p[1] > 230 && p[2] > 230);
    assert!(!ink.is_empty() && !strip.is_empty(), "nothing was drawn");
    assert!(ink.first() >= strip.first() && ink.last() <= strip.last(), "text {ink:?} leaves the strip {strip:?}");
}

fn magenta_bounds(path: &Path) -> (usize, usize, usize, usize) {
    let file = std::io::BufReader::new(std::fs::File::open(path).expect("the still"));
    let mut reader = png::Decoder::new(file).read_info().expect("a PNG header");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a PNG size")];
    let width = reader.next_frame(&mut pixels).expect("PNG pixels").width as usize;
    let mut bounds = (usize::MAX, usize::MAX, 0, 0);
    for (at, p) in pixels.as_chunks::<4>().0.iter().enumerate() {
        if p[0] > 230 && p[1] < 25 && p[2] > 230 {
            let (x, y) = (at % width, at / width);
            bounds = (bounds.0.min(x), bounds.1.min(y), bounds.2.max(x), bounds.3.max(y));
        }
    }
    bounds
}

fn project_with(name: &str, component: &str, element: &str) -> tempfile::TempDir {
    let dir = tempfile::Builder::new().prefix("supermotion-callout-").tempdir().expect("a temp dir");
    supermotion(dir.path(), &["add", name]);
    let imports = format!("import {{ View }} from \"nsh\";\nimport {{ {component} }} from \"./components/{name}\";");
    write_entry(dir.path(), "video.tsx", &imports, element);
    dir
}

#[test]
fn callout_ring_surrounds_its_target_and_leaves_it_clear() {
    let dir = project_with(
        "callout-circle",
        "CalloutCircle",
        r##"<CalloutCircle target={{ x: 0.3, y: 0.4, width: 0.3, height: 0.2 }} theme={{ accent: "#ff00ff" }} />"##,
    );
    let (left, top, right, bottom) = magenta_bounds(&still(dir.path(), "40"));
    assert!(left < 192 && top < 144 && right > 384 && bottom > 216, "{left} {top} {right} {bottom}");
    assert!(left > 100 && top > 80 && right < 480 && bottom < 290, "{left} {top} {right} {bottom}");
}

#[test]
fn step_badges_arrive_one_after_another() {
    let dir = project_with(
        "step-badge",
        "StepBadge",
        r##"<StepBadge steps={[{ x: 0.3, y: 0.5 }, { x: 0.7, y: 0.5 }]} everyFrames={30} theme={{ accent: "#ff00ff" }} />"##,
    );
    let (_, _, first, _) = magenta_bounds(&still(dir.path(), "25"));
    let (_, _, both, _) = magenta_bounds(&still(dir.path(), "55"));
    assert!(first < 320 && both > 420, "{first} {both}");
}

#[test]
fn zoom_callout_draws_its_region_larger_in_the_inset() {
    let dir = project_with(
        "zoom-callout",
        "ZoomCallout",
        r##"<ZoomCallout region={{ x: 0.1, y: 0.1, width: 0.2, height: 0.2 }} zoom={2} theme={{ accent: "#000000" }}><View style={{ position: "absolute", left: 108, top: 62, width: 20, height: 20, backgroundColor: "#ff00ff" }} /></ZoomCallout>"##,
    );
    let pixels = magenta_pixels(&still(dir.path(), "45"));
    assert!((1700..2300).contains(&pixels), "a 400 pixel square and its 1600 pixel copy, got {pixels}");
}

#[test]
fn chapter_bar_fills_as_the_video_plays() {
    let dir = project_with(
        "progress-chapters",
        "ProgressChapters",
        r##"<ProgressChapters chapters={[{ label: "Intro", from: 0 }, { label: "Setup", from: 30 }]} theme={{ accent: "#ff00ff" }} />"##,
    );
    let early = magenta_pixels(&still(dir.path(), "15"));
    let late = magenta_pixels(&still(dir.path(), "45"));
    assert!(late > early * 2, "{early} {late}");
}
const MARK: fn(&[u8; 4]) -> bool = |p| p[0] > 230 && p[1] < 25 && p[2] > 230;
const INK: fn(&[u8; 4]) -> bool = |p| p[0] > 150 && p[1] > 150 && p[2] > 150;

fn portrait(project: &Path, frame: &str) -> std::path::PathBuf {
    let entry = std::fs::read_to_string(project.join("video.tsx")).expect("the entry");
    let sized = entry.replace("width={640} height={360}", "width={1080} height={1920}");
    std::fs::write(project.join("video.tsx"), sized).expect("the sized entry");
    still(project, frame)
}

fn bounds(path: &Path, wanted: fn(&[u8; 4]) -> bool) -> (usize, usize, usize, usize) {
    let file = std::io::BufReader::new(std::fs::File::open(path).expect("the still"));
    let mut reader = png::Decoder::new(file).read_info().expect("a PNG header");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a PNG size")];
    let width = reader.next_frame(&mut pixels).expect("PNG pixels").width as usize;
    let mut bounds = (usize::MAX, usize::MAX, 0, 0);
    for (at, p) in pixels.as_chunks::<4>().0.iter().enumerate() {
        if wanted(p) {
            let (x, y) = (at % width, at / width);
            bounds = (bounds.0.min(x), bounds.1.min(y), bounds.2.max(x), bounds.3.max(y));
        }
    }
    assert!(bounds.0 <= bounds.2, "nothing was drawn");
    bounds
}

fn assert_inside(inner: (usize, usize, usize, usize), outer: (usize, usize, usize, usize)) {
    assert!(
        inner.0 >= outer.0 && inner.1 >= outer.1 && inner.2 <= outer.2 && inner.3 <= outer.3,
        "{inner:?} leaves {outer:?}"
    );
}

#[test]
fn headline_of_wide_capitals_stays_inside_its_margins_in_portrait() {
    let dir = project_with(
        "headline-slam",
        "HeadlineSlam",
        r##"<HeadlineSlam headline="MAXIMUM MOMENTUM" theme={{ foreground: "#ff00ff", accent: "#000000" }} />"##,
    );
    assert_inside(bounds(&portrait(dir.path(), "40"), MARK), (90, 0, 990, 1919));
}

#[test]
fn lower_third_bar_wraps_a_long_role_inside_its_card() {
    let dir = project_with(
        "lower-third-bar",
        "LowerThirdBar",
        r##"<LowerThirdBar name="Ada" role="Senior Principal Engineer, Platform Infrastructure and Developer Experience" theme={{ background: "#ff00ff", foreground: "#ffffff" }} />"##,
    );
    let frame = portrait(dir.path(), "40");
    assert_inside(bounds(&frame, INK), bounds(&frame, MARK));
}

#[test]
fn callout_label_wraps_inside_the_frame_and_stays_off_its_target() {
    let label = "An extraordinarily long callout label that will not fit on one line at all ok";
    let dir = project_with(
        "callout-circle",
        "CalloutCircle",
        &format!(
            r##"<CalloutCircle target={{{{ x: 0.85, y: 0.6, width: 0.1, height: 0.05 }}}} label="{label}" theme={{{{ background: "#ff00ff", foreground: "#ffffff", accent: "#000000" }}}} />"##
        ),
    );
    let frame = portrait(dir.path(), "40");
    let pill = bounds(&frame, MARK);
    assert_inside(pill, (48, 48, 1032, 1151));
    assert_inside(bounds(&frame, INK), pill);
}

#[test]
fn callout_label_has_a_length_limit() {
    let dir = project_with(
        "callout-circle",
        "CalloutCircle",
        &format!(
            r##"<CalloutCircle target={{{{ x: 0.3, y: 0.4, width: 0.3, height: 0.2 }}}} label="{}" />"##,
            "a".repeat(81)
        ),
    );
    let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .args(["still", "video.tsx", "-o", "long.png", "--renderer", "cpu"])
        .current_dir(dir.path())
        .output()
        .expect("the CLI starts");
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(message.contains("CalloutCircle: label must be at most 80 characters"), "{message}");
}

#[test]
fn caption_speaker_takes_a_page_down_when_the_next_speaker_starts() {
    let dir = project_with(
        "caption-speaker",
        "CaptionSpeaker",
        r##"<CaptionSpeaker words={[{ text: "Ready", startMs: 1000, endMs: 2000, speaker: "Ben" }, { text: "go", startMs: 1900, endMs: 2000, speaker: "Ana" }]} theme={{ accent: "#ff00ff" }} />"##,
    );
    assert!(magenta_pixels(&still(dir.path(), "54")) > 20, "the first speaker is not on screen");
    assert_eq!(magenta_pixels(&still(dir.path(), "58")), 0, "both speakers are on screen");
}

#[test]
fn add_says_what_a_partial_name_could_be() {
    let dir = tempfile::Builder::new().prefix("supermotion-hint-").tempdir().expect("a temp dir");
    for (typed, hint) in [
        ("lowerthird", "did you mean lower-third-bar, lower-third-block, lower-third-pill or lower-third-reveal?"),
        ("lower-third", "did you mean lower-third-bar, lower-third-block, lower-third-pill or lower-third-reveal?"),
        ("caption", "did you mean caption-bounce, caption-box, caption-one-word, caption-speaker or caption-subtitle?"),
        ("zzz", "see `supermotion add --list`"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
            .args(["add", typed])
            .current_dir(dir.path())
            .output()
            .expect("the CLI starts");
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success() && message.contains(hint), "{typed}: {message}");
    }
}

#[test]
fn bg_topo_loops() {
    loops_as_a_background("bg-topo", "BgTopo", &[]);
}

#[test]
fn bg_rings_loops_in_every_style() {
    loops_as_a_background("bg-rings", "BgRings", &["ripple", "radar"]);
}

#[test]
fn bg_bokeh_loops() {
    loops_as_a_background("bg-bokeh", "BgBokeh", &[]);
}

#[test]
fn kinetic_stack_adds_one_word_per_beat() {
    let dir = project_with(
        "kinetic-stack",
        "KineticStack",
        r##"<KineticStack words={["Make", "videos", "from", "code"]} everyFrames={12} theme={{ accent: "#ff00ff", background: "#000000", foreground: "#ffffff" }} />"##,
    );
    let rows = |frame: &str| {
        let pixels = rgba_of(&still(dir.path(), frame));
        let lit: Vec<usize> = pixels
            .as_chunks::<640>()
            .0
            .iter()
            .enumerate()
            .filter(|(_, row)| row.iter().any(|p| p[0] > 200))
            .map(|(y, _)| y)
            .collect();
        (lit.first().copied().unwrap_or(0), lit.last().copied().unwrap_or(0))
    };
    let (first, all) = (rows("10"), rows("58"));
    assert!(first.1 > first.0 && all.1 - all.0 > 2 * (first.1 - first.0), "{first:?} {all:?}");
}

#[test]
fn kinetic_stack_refuses_a_word_with_a_line_break() {
    let dir = project_with("kinetic-stack", "KineticStack", r##"<KineticStack words={["a\nbbbbbbbbbb", "c"]} />"##);
    refuses(dir.path(), "KineticStack: words[0] must be a single line");
}

#[test]
fn spotlight_steps_lights_one_area_and_then_the_next() {
    let dir = project_with(
        "spotlight-steps",
        "SpotlightSteps",
        r##"<SpotlightSteps areas={[{ x: 0.1, y: 0.2, width: 0.2, height: 0.2 }, { x: 0.6, y: 0.6, width: 0.2, height: 0.2 }]} everyFrames={30}><View style={{ width: "100%", height: "100%", backgroundColor: "#ffffff" }} /></SpotlightSteps>"##,
    );
    let red = |frame: &str, x: usize, y: usize| rgba_of(&still(dir.path(), frame))[y * 640 + x][0];
    let (first, second) = ((128, 108), (448, 252));
    assert!(
        red("25", first.0, first.1) > 240 && red("25", second.0, second.1) < 120,
        "the first area is not the lit one"
    );
    assert!(red("55", first.0, first.1) < 120 && red("55", second.0, second.1) > 240, "the light did not move");
}

#[test]
fn logo_sting_plays_in_every_style() {
    let dir = project_with(
        "logo-sting",
        "LogoSting",
        r##"<LogoSting name="Northwind" theme={{ accent: "#ff00ff" }} durationInFrames={60} />"##,
    );
    let mut seen: Vec<Vec<[u8; 4]>> = Vec::new();
    for variant in ["draw-on", "assemble", "flash", "rings"] {
        write_entry(
            dir.path(),
            "video.tsx",
            "import { LogoSting } from \"./components/logo-sting\";",
            &format!(
                r##"<LogoSting variant="{variant}" name="Northwind" theme={{{{ accent: "#ff00ff" }}}} durationInFrames={{60}} />"##
            ),
        );
        assert!(magenta_pixels(&still(dir.path(), "40")) > 200, "{variant}: no mark");
        assert_eq!(magenta_pixels(&still(dir.path(), "0")), 0, "{variant}: no entrance");
        assert_eq!(magenta_pixels(&still(dir.path(), "59")), 0, "{variant}: no exit");
        let early = rgba_of(&still(dir.path(), "8"));
        assert!(!seen.contains(&early), "{variant} looks like an earlier variant");
        seen.push(early);
    }
    write_entry(
        dir.path(),
        "video.tsx",
        "import { LogoSting } from \"./components/logo-sting\";",
        r##"<LogoSting variant="nope" name="N" />"##,
    );
    refuses(dir.path(), "LogoSting: variant \"nope\"");
}

#[test]
fn logo_sting_draws_a_long_outline_from_nothing() {
    let dir = project_with(
        "logo-sting",
        "LogoSting",
        r##"<LogoSting name="Northwind" path="M1 2 L23 3 L1 4 L23 5 L1 6 L23 7 L1 8 L23 9 L1 10 L23 11 L1 12 L23 13 L1 14 L23 15 L1 16 L23 17 L1 18 L23 19 L1 20 L23 21 L1 22" theme={{ accent: "#ff00ff" }} />"##,
    );
    let at_start = magenta_pixels(&still(dir.path(), "1"));
    let drawn = magenta_pixels(&still(dir.path(), "20"));
    assert!(at_start < 20 && drawn > 500, "{at_start} {drawn}");
}

#[test]
fn follow_card_button_gets_pressed() {
    let dir = project_with(
        "follow-card",
        "FollowCard",
        r##"<FollowCard name="Ada Okafor" handle="@ada" pressAt={30} theme={{ accent: "#ff00ff" }} durationInFrames={60} />"##,
    );
    let (before, after) = (magenta_pixels(&still(dir.path(), "24")), magenta_pixels(&still(dir.path(), "45")));
    assert!(before > after + 500 && after > 20, "{before} {after}");
    assert_eq!(magenta_pixels(&still(dir.path(), "59")), 0, "no exit");
}

#[test]
fn follow_card_keeps_an_emoji_initial_whole() {
    let avatar = |name: &str| {
        let dir = project_with("follow-card", "FollowCard", &format!(r##"<FollowCard name="{name}" handle="@r" />"##));
        let pixels = rgba_of(&still(dir.path(), "30"));
        (90..162).flat_map(|y| pixels[y * 640 + 284..y * 640 + 356].to_vec()).collect::<Vec<[u8; 4]>>()
    };
    assert!(avatar("🚀 Rocket") != avatar("🐱 Rocket"), "both emoji were cut to the same half");
}

#[test]
fn outro_grid_holds_a_slot_per_video_and_a_subscribe_button() {
    let dir = project_with(
        "outro-grid",
        "OutroGrid",
        r##"<OutroGrid videos={[{ title: "Part two" }, { title: "Start here" }]} theme={{ accent: "#ff00ff" }} durationInFrames={60} />"##,
    );
    let (left, _, right, _) = magenta_bounds(&still(dir.path(), "45"));
    assert!(left < 200 && right > 440, "{left} {right}");
    assert_eq!(magenta_pixels(&still(dir.path(), "0")), 0, "no entrance");
    assert_eq!(magenta_pixels(&still(dir.path(), "59")), 0, "no exit");
}
