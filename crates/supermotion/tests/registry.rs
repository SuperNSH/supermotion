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
    let scene: Vec<&str> =
        ["Light", "Mesh", "Scene3D"].into_iter().filter(|name| example.contains(&format!("<{name} "))).collect();
    if !scene.is_empty() {
        imports += &format!("import {{ {} }} from \"supermotion\";\n", scene.join(", "));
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

const SOCIAL_ITEMS: &[Look] = &[
    (
        "post-card",
        "PostCard",
        r##"author="Ada Okafor" handle="@ada" text="Shipped the new build today." likes={1280} replies={42} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    (
        "comment-thread",
        "CommentThread",
        r##"comment={{ author: "Ada", text: "Is this live yet?" }} replies={[{ author: "Ben", text: "Since this morning." }]} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    (
        "rating-stars",
        "RatingStars",
        r##"score={4.5} count={1280} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    (
        "logo-wall",
        "LogoWall",
        r##"logos={[{ name: "Northwind" }, { name: "Lumen" }, { name: "Harbor" }, { name: "Quill" }]} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &["grid", "rows"],
    ),
    (
        "avatar-cluster",
        "AvatarCluster",
        r##"people={[{ name: "Ada Okafor" }, { name: "Ben Ito" }, { name: "Cleo Marsh" }]} more={24} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    (
        "big-stat",
        "BigStat",
        r##"value={98} suffix="%" label="Builds passing" change={12} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    (
        "contribution-grid",
        "ContributionGrid",
        r##"values={Array.from({ length: 98 }, (_, day) => day % 9)} start="2026-03-02" title="Commits" theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
];

#[test]
fn social_items_build_up_and_count_as_the_video_plays() {
    let cases = [
        (
            "comment-thread",
            "CommentThread",
            r##"<CommentThread comment={{ author: "Ada", text: "Live yet?" }} replies={[{ author: "Ben", text: "Yes." }, { author: "Cleo", text: "Nice." }]} theme={{ accent: "#ff00ff" }} />"##,
        ),
        (
            "logo-wall",
            "LogoWall",
            r##"<LogoWall logos={[{ name: "One" }, { name: "Two" }, { name: "Three" }, { name: "Four" }]} theme={{ foreground: "#ff00ff" }} />"##,
        ),
        (
            "avatar-cluster",
            "AvatarCluster",
            r##"<AvatarCluster people={[{ name: "Ada" }, { name: "Ben" }, { name: "Cleo" }]} more={5} theme={{ accent: "#ff00ff" }} />"##,
        ),
    ];
    for (name, component, element) in cases {
        let dir = project_with(name, component, element);
        let early = magenta_pixels(&still(dir.path(), "8"));
        let late = magenta_pixels(&still(dir.path(), "55"));
        assert!(late > early + early / 4 && late > 20, "{name}: {early} then {late}");
    }
    for (name, component, element) in [
        ("post-card", "PostCard", r##"<PostCard author="Ada" text="Shipped." likes={98765} />"##),
        ("big-stat", "BigStat", r##"<BigStat value={98765} label="Downloads" />"##),
        (
            "logo-wall",
            "LogoWall",
            r##"<LogoWall variant="rows" logos={[{ name: "One" }, { name: "Two" }, { name: "Three" }, { name: "Four" }]} />"##,
        ),
    ] {
        let dir = project_with(name, component, element);
        let first = std::fs::read(still(dir.path(), "30")).expect("the still");
        let later = std::fs::read(still(dir.path(), "55")).expect("the still");
        assert!(first != later, "{name}: frame 55 looks like frame 30");
    }
}

#[test]
fn rating_stars_fill_to_the_score() {
    let lit = |score: &str| {
        let element = format!(r##"<RatingStars score={{{score}}} theme={{{{ accent: "#ff00ff" }}}} />"##);
        let dir = project_with("rating-stars", "RatingStars", &element);
        magenta_pixels(&still(dir.path(), "55"))
    };
    let (two, five) = (lit("2"), lit("5"));
    assert!(two > 100 && five > two * 2 && five < two * 3, "{two} {five}");
}

#[test]
fn social_items_name_themselves_when_a_limit_is_broken() {
    let cases = [
        ("post-card", "PostCard", r##"<PostCard author="Ada" text="" />"##, "PostCard: text"),
        (
            "comment-thread",
            "CommentThread",
            r##"<CommentThread comment={{ author: "Ada", text: "Hi" }} replies={[]} />"##,
            "CommentThread: replies",
        ),
        ("rating-stars", "RatingStars", r##"<RatingStars score={6} />"##, "RatingStars: score"),
        ("logo-wall", "LogoWall", r##"<LogoWall logos={[{ name: "One" }]} />"##, "LogoWall: logos"),
        ("avatar-cluster", "AvatarCluster", r##"<AvatarCluster people={[]} />"##, "AvatarCluster: people"),
        ("big-stat", "BigStat", r##"<BigStat value={1} label="" />"##, "BigStat: label"),
        ("contribution-grid", "ContributionGrid", r##"<ContributionGrid values={[]} />"##, "ContributionGrid: values"),
        (
            "contribution-grid",
            "ContributionGrid",
            r##"<ContributionGrid values={[1]} start="2026-02-30" />"##,
            "ContributionGrid: start",
        ),
        (
            "contribution-grid",
            "ContributionGrid",
            r##"<ContributionGrid values={[1]} start="2026-13-01" />"##,
            "ContributionGrid: start",
        ),
        (
            "contribution-grid",
            "ContributionGrid",
            r##"<ContributionGrid values={[1]} start="2026-00-10" />"##,
            "ContributionGrid: start",
        ),
    ];
    for (name, component, element, wanted) in cases {
        let dir = project_with(name, component, element);
        let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
            .args(["still", "video.tsx", "-o", "bad.png", "--renderer", "cpu"])
            .current_dir(dir.path())
            .output()
            .expect("the CLI starts");
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success() && message.contains(wanted), "{name}: {message}");
    }
}

const AD_ITEMS: &[Look] = &[
    ("price-tag", "PriceTag", r##"was="$120" price="$79" theme={{ accent: "#ff00ff" }} durationInFrames={60}"##, &[]),
    (
        "sale-burst",
        "SaleBurst",
        r##"text="50%" theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &["starburst", "ribbon", "corner"],
    ),
    (
        "photo-card",
        "PhotoCard",
        r##"src="data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='80' height='60'><rect width='80' height='60' fill='teal'/></svg>" caption="Harbour" theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &["polaroid", "frame"],
    ),
    (
        "photo-grid",
        "PhotoGrid",
        r##"photos={["data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='80' height='60'><rect width='80' height='60' fill='teal'/></svg>", "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='80' height='60'><rect width='80' height='60' fill='navy'/></svg>", "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='80' height='60'><rect width='80' height='60' fill='olive'/></svg>"]} caption="Summer" theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    (
        "spec-row",
        "SpecRow",
        r##"specs={[{ icon: "bed", value: 3, label: "Beds" }, { icon: "bath", value: 2, label: "Baths" }]} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
];

const TEXT_LOOK_ITEMS: &[Look] = &[
    ("text-shimmer", "TextShimmer", r##"text="Shimmer" theme={{ accent: "#ff00ff" }} durationInFrames={60}"##, &[]),
    (
        "text-swap",
        "TextSwap",
        r##"before="Made for" words={["teams", "you"]} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    ("text-echo", "TextEcho", r##"text="Echo" theme={{ accent: "#ff00ff" }} durationInFrames={60}"##, &[]),
    ("text-fold", "TextFold", r##"text="Unfold" theme={{ accent: "#ff00ff" }} durationInFrames={60}"##, &[]),
    (
        "text-wave",
        "TextWave",
        r##"text="Ride the wave" theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &["wave", "warp"],
    ),
];

#[test]
fn text_shimmer_light_crosses_the_letters() {
    let dir = project_with(
        "text-shimmer",
        "TextShimmer",
        r##"<TextShimmer text="Shimmering" theme={{ accent: "#ff00ff" }} />"##,
    );
    let (early, _, _, _) = magenta_bounds(&still(dir.path(), "18"));
    let (late, _, _, _) = magenta_bounds(&still(dir.path(), "36"));
    assert!(early < 320 && late > early + 120 && late < 640, "{early} {late}");
}

#[test]
fn text_swap_changes_one_word_and_keeps_the_sentence() {
    let dir = project_with(
        "text-swap",
        "TextSwap",
        r##"<TextSwap before="Made for" words={["teams", "everybody"]} theme={{ accent: "#ff00ff", foreground: "#00ff00" }} />"##,
    );
    let word = |frame: &str| {
        let (left, _, right, _) = magenta_bounds(&still(dir.path(), frame));
        right - left
    };
    let sentence = |frame: &str| rgba_of(&still(dir.path(), frame)).iter().filter(|p| p[1] > 200 && p[0] < 60).count();
    assert!(word("50") > word("25") * 3 / 2, "{} {}", word("25"), word("50"));
    assert!(sentence("25") > 100 && sentence("50") > 100, "the rest of the sentence is gone");
}

#[test]
fn text_swap_does_not_clip_the_wider_word_as_it_leaves() {
    let dir = project_with(
        "text-swap",
        "TextSwap",
        r##"<TextSwap words={["|wwwwww|", "i"]} theme={{ accent: "#ff00ff", background: "#000000" }} />"##,
    );
    let pixels = rgba_of(&still(dir.path(), "33"));
    let mut columns = [0usize; 640];
    for (at, p) in pixels.iter().enumerate() {
        if p[0] > 150 && p[1] < 40 && p[2] > 150 {
            columns[at % 640] += 1;
        }
    }
    let lit: Vec<usize> = columns.iter().copied().filter(|&count| count > 0).collect();
    let tallest = lit.iter().copied().max().expect("the word is shown");
    let (first, last) = (lit[0], lit[lit.len() - 1]);
    assert!(first * 3 > tallest * 2 && last * 3 > tallest * 2, "an end bar is cut off: {first} {last} of {tallest}");
}

#[test]
fn text_echo_puts_outline_copies_above_and_below_the_word() {
    let height = |copies: u32| {
        let element = format!(
            r##"<TextEcho text="ECHO" copies={{{copies}}} theme={{{{ accent: "#ff00ff", foreground: "#00ff00", background: "#000000" }}}} />"##
        );
        let dir = project_with("text-echo", "TextEcho", &element);
        let pixels = rgba_of(&still(dir.path(), "40"));
        let tinted = |row: &[[u8; 4]]| row.iter().any(|p| p[0] > 40 && p[2] > 40 && p[1] < 30);
        pixels.as_chunks::<640>().0.iter().filter(|row| tinted(&row[..])).count()
    };
    let (one, three) = (height(1), height(3));
    assert!(three > one + 40, "{one} {three}");
}

#[test]
fn text_fold_opens_letters_one_after_another() {
    let dir = project_with("text-fold", "TextFold", r##"<TextFold text="UNFOLDING" theme={{ accent: "#ff00ff" }} />"##);
    let (first, _, early, _) = magenta_bounds(&still(dir.path(), "10"));
    let (left, _, late, _) = magenta_bounds(&still(dir.path(), "45"));
    assert!(first < 200 && early + 100 < late && left < 200, "{first} {early} {left} {late}");
}

#[test]
fn text_wave_moves_letters_up_and_down() {
    let dir = project_with("text-wave", "TextWave", r##"<TextWave text="o" theme={{ accent: "#ff00ff" }} />"##);
    let top = |frame: &str| magenta_bounds(&still(dir.path(), frame)).1;
    let tops = [top("20"), top("28"), top("36"), top("44")];
    let (low, high) = (tops.iter().min().unwrap(), tops.iter().max().unwrap());
    assert!(high - low > 8, "{tops:?}");
}

#[test]
fn text_looks_name_what_they_refuse() {
    for (name, component, element, wanted) in [
        (
            "text-shimmer",
            "TextShimmer",
            r##"<TextShimmer text="" />"##,
            "TextShimmer: text must be a string of 1 to 24",
        ),
        ("text-swap", "TextSwap", r##"<TextSwap words={["only"]} />"##, "TextSwap: words must list 2 to 6 words"),
        (
            "text-echo",
            "TextEcho",
            r##"<TextEcho text="Echo" copies={9} />"##,
            "TextEcho: copies must be a whole number from 1 to 5",
        ),
        ("text-fold", "TextFold", r##"<TextFold text={"a\nb"} />"##, "TextFold: text must be a single line"),
        (
            "text-wave",
            "TextWave",
            r##"<TextWave text="This line is far too long to ride" />"##,
            "TextWave: text must be a string of 1 to 24",
        ),
    ] {
        let message = refusal(name, component, element);
        assert!(message.contains(wanted), "{name}: {message}");
    }
}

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
    for (name, component, props, variants) in WORD_AND_TITLE_ITEMS
        .iter()
        .chain(CALLOUT_ITEMS)
        .chain(PRODUCT_ITEMS)
        .chain(SOCIAL_ITEMS)
        .chain(AD_ITEMS)
        .chain(TEXT_LOOK_ITEMS)
    {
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
            let report = supermotion(project, &["check", "sized.tsx"]);
            let report = String::from_utf8_lossy(&report.stdout);
            assert!(!report.contains("MOTION_W016"), "{}: {report}", item.name);
        }
    }
}

fn filled(length: usize) -> String {
    let mut text: String = "We map new demand among markets ".chars().cycle().take(length).collect();
    if text.ends_with(' ') {
        text.replace_range(length - 1.., "s");
    }
    text
}

#[test]
fn items_filled_to_their_limits_fit_every_size() {
    let plan = |price: &str, period: &str| {
        let features = format!("\"{}\", ", filled(32)).repeat(4);
        format!(
            r##"{{ name: "{}", price: "{price}", period: "{period}", features: [{features}], action: "{}" }}"##,
            filled(20),
            filled(18)
        )
    };
    let step = format!(r##"{{ label: "{}", detail: "{}" }}, "##, filled(48), filled(64));
    let feature = format!(r##"{{ title: "{}", line: "{}" }}, "##, filled(40), filled(90));
    let cases = [
        (
            "ai-chat",
            "AiChat",
            format!(r##"<AiChat prompt="{}" answer="{}" assistant="{}" />"##, filled(160), filled(420), filled(30)),
        ),
        ("agent-run", "AgentRun", format!(r##"<AgentRun title="{}" steps={{[{}]}} />"##, filled(40), step.repeat(6))),
        (
            "feature-list",
            "FeatureList",
            format!(r##"<FeatureList heading="{}" features={{[{}]}} />"##, filled(60), feature.repeat(5)),
        ),
        (
            "pricing-cards",
            "PricingCards",
            format!(
                "<PricingCards plans={{[{}]}} />",
                [plan("$9999.99", &filled(12)), plan("$9999.99", "month"), plan("$9999.99", "month")].join(", ")
            ),
        ),
        (
            "pricing-cards",
            "PricingCards",
            format!(
                "<PricingCards plans={{[{}]}} />",
                [plan("$1299.99", "month"), plan("$2499.99", "month"), plan("$4999.99", "month")].join(", ")
            ),
        ),
        ("text-shimmer", "TextShimmer", format!(r##"<TextShimmer text="{}" />"##, filled(24))),
        (
            "text-swap",
            "TextSwap",
            format!(
                r##"<TextSwap before="{}" words={{["{}", "{}"]}} after="{}" />"##,
                filled(30),
                filled(16),
                filled(12),
                filled(30)
            ),
        ),
        ("text-echo", "TextEcho", format!(r##"<TextEcho text="{}" copies={{5}} />"##, filled(14))),
        ("text-fold", "TextFold", format!(r##"<TextFold text="{}" />"##, filled(24))),
        ("text-wave", "TextWave", format!(r##"<TextWave text="{}" variant="warp" />"##, filled(24))),
    ];
    let mut failures = Vec::new();
    for (name, component, element) in cases {
        let dir = project_with(name, component, &element);
        let entry = std::fs::read_to_string(dir.path().join("video.tsx")).expect("the entry");
        for (width, height) in [(1920, 1080), (1080, 1920), (1080, 1080)] {
            let sized = entry
                .replace("width={640} height={360}", &format!("width={{{width}}} height={{{height}}}"))
                .replace("durationInFrames={60}", "durationInFrames={150}");
            std::fs::write(dir.path().join("sized.tsx"), sized).expect("the sized entry");
            let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
                .args(["check", "sized.tsx"])
                .current_dir(dir.path())
                .output()
                .expect("the CLI starts");
            if !output.status.success() {
                let report = String::from_utf8_lossy(&output.stdout).into_owned();
                failures.push(format!("{name} {width}x{height}\n{report}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

const SOLID: fn(&[u8; 4]) -> Option<usize> =
    |p| (0..3).find(|&at| p[at] > 230 && (0..3).all(|other| other == at || p[other] < 25));

fn rows_of_three_pictures() -> tempfile::TempDir {
    let dir = tempfile::Builder::new().prefix("supermotion-marquee-").tempdir().expect("a temp dir");
    supermotion(dir.path(), &["add", "logo-wall"]);
    let mut imports = "import { LogoWall } from \"./components/logo-wall\";".to_owned();
    for (at, name) in ["red", "green", "blue"].into_iter().enumerate() {
        imports += &format!("\nimport {name} from \"./{name}.png\";");
        let file = std::fs::File::create(dir.path().join(format!("{name}.png"))).expect("the picture");
        let mut encoder = png::Encoder::new(file, 8, 8);
        encoder.set_color(png::ColorType::Rgba);
        let mut pixel = [0, 0, 0, 255];
        pixel[at] = 255;
        let mut writer = encoder.write_header().expect("a PNG header");
        writer.write_image_data(&pixel.repeat(64)).expect("PNG pixels");
        writer.finish().expect("a whole PNG");
    }
    write_entry(
        dir.path(),
        "video.tsx",
        &imports,
        r##"<LogoWall variant="rows" logos={[{ name: "Red", image: red }, { name: "Green", image: green }, { name: "Blue", image: blue }]} theme={{ background: "#ff00ff" }} />"##,
    );
    let entry = std::fs::read_to_string(dir.path().join("video.tsx")).expect("the entry");
    let longer = entry.replace("durationInFrames={60}", "durationInFrames={300}");
    std::fs::write(dir.path().join("video.tsx"), longer).expect("the longer entry");
    dir
}

#[test]
fn logo_rows_never_put_a_logo_next_to_itself() {
    let dir = rows_of_three_pictures();
    for frame in ["120", "150", "180", "210", "240"] {
        let file = std::io::BufReader::new(std::fs::File::open(still(dir.path(), frame)).expect("the still"));
        let mut reader = png::Decoder::new(file).read_info().expect("a PNG header");
        let mut pixels = vec![0; reader.output_buffer_size().expect("a PNG size")];
        let width = reader.next_frame(&mut pixels).expect("PNG pixels").width as usize;
        for (y, row) in pixels.chunks_exact(width * 4).enumerate() {
            let mut seen = Vec::new();
            let mut inside = None;
            for pixel in row.as_chunks::<4>().0 {
                let colour = SOLID(pixel);
                if colour != inside {
                    seen.extend(colour);
                    inside = colour;
                }
            }
            assert!(seen.windows(2).all(|pair| pair[0] != pair[1]), "frame {frame}, line {y}: {seen:?}");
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
        assert!(early != rgba_of(&still(project, "12")), "{name} {variant}: nothing moves");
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
fn logo_rows_run_off_both_edges_of_the_frame() {
    let dir = rows_of_three_pictures();
    for frame in ["15", "30", "45"] {
        let (left, _, right, _) = magenta_bounds(&still(dir.path(), frame));
        assert!(left <= 2 && right >= 637, "frame {frame}: tiles from {left} to {right}");
    }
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
const PRODUCT_ITEMS: &[Look] = &[
    (
        "ai-chat",
        "AiChat",
        r##"prompt="Plan my week" answer="Start with the report, then block two hours for review." theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    (
        "agent-run",
        "AgentRun",
        r##"title="Release" steps={[{ label: "Build" }, { label: "Test" }]} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    (
        "file-tree",
        "FileTree",
        r##"paths={["src/app/main.ts", "src/readme.md"]} highlight="src/app/main.ts" theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    (
        "bento-grid",
        "BentoGrid",
        r##"tiles={[{ title: "Fast", stat: "4x" }, { title: "Small" }, { title: "Safe", body: "No surprises" }]} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    (
        "feature-list",
        "FeatureList",
        r##"features={[{ title: "Offline", line: "Works anywhere" }, { title: "Quick" }]} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    (
        "pricing-cards",
        "PricingCards",
        r##"plans={[{ name: "Free", price: "$0", features: ["One user"] }, { name: "Team", price: "$12", period: "month", features: ["Ten users"] }]} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    (
        "toast-stack",
        "ToastStack",
        r##"toasts={[{ title: "Build passed" }, { title: "New comment", body: "Looks good" }]} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    (
        "search-type",
        "SearchType",
        r##"query="quiet hours" results={[{ title: "Quiet hours", detail: "Settings" }, { title: "Schedules" }]} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    (
        "toggle-settings",
        "ToggleSettings",
        r##"title="Settings" settings={[{ label: "Sync" }, { label: "Alerts" }, { label: "Beta", on: false }]} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    (
        "diff-view",
        "DiffView",
        r##"title="config.ts" lines={[" const app = {", "-  retries: 1,", "+  retries: 3,", " };"]} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    (
        "node-beam",
        "NodeBeam",
        r##"sources={["Web", "Phone"]} hub="API" targets={["Store", "Queue"]} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &[],
    ),
    ("orbit-icons", "OrbitIcons", r##"center="Core" theme={{ accent: "#ff00ff" }} durationInFrames={60}"##, &[]),
    (
        "card-stack",
        "CardStack",
        r##"cards={[{ title: "Plan" }, { title: "Build" }, { title: "Ship" }]} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &["stack", "fan", "swipe"],
    ),
    (
        "carousel",
        "Carousel",
        r##"slides={[{ title: "One" }, { title: "Two" }, { title: "Three" }, { title: "Four" }]} theme={{ accent: "#ff00ff" }} durationInFrames={60}"##,
        &["flat", "ring", "arc"],
    ),
];

#[test]
fn product_items_build_up_as_the_video_plays() {
    let cases = [
        (
            "ai-chat",
            "AiChat",
            r##"<AiChat prompt="Plan my week" answer="Start with the report, then block two hours for review and send it before lunch." theme={{ foreground: "#ff00ff", accent: "#000000" }} />"##,
        ),
        (
            "agent-run",
            "AgentRun",
            r##"<AgentRun title="Release" steps={[{ label: "Build" }, { label: "Test" }, { label: "Ship" }]} theme={{ accent: "#ff00ff" }} />"##,
        ),
        (
            "file-tree",
            "FileTree",
            r##"<FileTree paths={["src/app/pages/main.ts", "src/app/pages/home.ts"]} highlight="src/app/pages/home.ts" theme={{ foreground: "#ff00ff", accent: "#000000" }} />"##,
        ),
        (
            "bento-grid",
            "BentoGrid",
            r##"<BentoGrid tiles={[{ title: "Fast" }, { title: "Small" }, { title: "Safe" }]} theme={{ background: "#ff00ff", accent: "#000000" }} />"##,
        ),
        (
            "feature-list",
            "FeatureList",
            r##"<FeatureList features={[{ title: "Offline" }, { title: "Quick" }, { title: "Small" }]} theme={{ accent: "#ff00ff" }} />"##,
        ),
        (
            "toast-stack",
            "ToastStack",
            r##"<ToastStack toasts={[{ title: "Build passed" }, { title: "New comment" }, { title: "Deployed" }]} theme={{ accent: "#ff00ff" }} />"##,
        ),
        (
            "search-type",
            "SearchType",
            r##"<SearchType query="quiet hours" results={[{ title: "Quiet hours", detail: "Settings" }, { title: "Schedules" }]} theme={{ foreground: "#ff00ff", accent: "#000000" }} />"##,
        ),
        (
            "toggle-settings",
            "ToggleSettings",
            r##"<ToggleSettings title="Settings" settings={[{ label: "Sync" }, { label: "Alerts" }, { label: "Beta", on: false }]} theme={{ accent: "#ff00ff" }} />"##,
        ),
        (
            "diff-view",
            "DiffView",
            r##"<DiffView lines={["+const one = 1;", "+const two = 2;", "+const three = 3;"]} theme={{ foreground: "#ff00ff", accent: "#000000" }} />"##,
        ),
        (
            "node-beam",
            "NodeBeam",
            r##"<NodeBeam sources={["Web", "Phone"]} hub="API" targets={["Store", "Queue"]} theme={{ accent: "#ff00ff" }} />"##,
        ),
        (
            "orbit-icons",
            "OrbitIcons",
            r##"<OrbitIcons center="Core" theme={{ background: "#ff00ff", accent: "#000000" }} />"##,
        ),
    ];
    for (name, component, element) in cases {
        let dir = project_with(name, component, element);
        let early = magenta_pixels(&still(dir.path(), "12"));
        let late = magenta_pixels(&still(dir.path(), "55"));
        assert!(late > early + early / 4 && late > 20, "{name}: {early} then {late}");
    }
}

#[test]
fn pricing_cards_mark_the_highlighted_plan() {
    for (highlight, side) in [(0, 0..320), (2, 320..640)] {
        let element = format!(
            r##"<PricingCards highlight={{{highlight}}} plans={{[{{ name: "One", price: "1", features: [] }}, {{ name: "Two", price: "2", features: [] }}, {{ name: "Three", price: "3", features: [] }}]}} theme={{{{ accent: "#ff00ff" }}}} />"##
        );
        let dir = project_with("pricing-cards", "PricingCards", &element);
        let (left, _, right, _) = magenta_bounds(&still(dir.path(), "50"));
        assert!(side.contains(&left) && side.contains(&right), "{highlight}: {left} {right}");
    }
}

#[test]
fn product_items_name_themselves_when_a_limit_is_broken() {
    let cases = [
        ("ai-chat", "AiChat", r##"<AiChat prompt="" answer="x" />"##, "AiChat: prompt"),
        ("agent-run", "AgentRun", r##"<AgentRun steps={[]} />"##, "AgentRun: steps"),
        ("file-tree", "FileTree", r##"<FileTree paths={["a.ts"]} highlight="b.ts" />"##, "FileTree: highlight"),
        ("bento-grid", "BentoGrid", r##"<BentoGrid tiles={[{ title: "Only" }]} />"##, "BentoGrid: tiles"),
        ("feature-list", "FeatureList", r##"<FeatureList features={[]} />"##, "FeatureList: features"),
        (
            "pricing-cards",
            "PricingCards",
            r##"<PricingCards plans={[{ name: "One", price: "1", features: [] }]} />"##,
            "PricingCards: plans",
        ),
        ("toast-stack", "ToastStack", r##"<ToastStack toasts={[]} />"##, "ToastStack: toasts"),
        ("search-type", "SearchType", r##"<SearchType query="a" results={[]} />"##, "SearchType: results"),
        ("toggle-settings", "ToggleSettings", r##"<ToggleSettings settings={[]} />"##, "ToggleSettings: settings"),
        ("diff-view", "DiffView", r##"<DiffView lines={["no marker"]} />"##, "DiffView: lines[0]"),
        ("node-beam", "NodeBeam", r##"<NodeBeam sources={[]} hub="API" />"##, "NodeBeam: sources"),
        ("orbit-icons", "OrbitIcons", r##"<OrbitIcons center="Core" icons={["M0 0h1"]} />"##, "OrbitIcons: icons"),
        ("card-stack", "CardStack", r##"<CardStack cards={[{ title: "Only" }]} />"##, "CardStack: cards"),
        (
            "carousel",
            "Carousel",
            r##"<Carousel slides={[{ title: "One" }, {}, { title: "Three" }]} />"##,
            "Carousel: slides[1]",
        ),
    ];
    for (name, component, element, wanted) in cases {
        let dir = project_with(name, component, element);
        let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
            .args(["still", "video.tsx", "-o", "bad.png", "--renderer", "cpu"])
            .current_dir(dir.path())
            .output()
            .expect("the CLI starts");
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success() && message.contains(wanted), "{name}: {message}");
    }
}

#[test]
fn moving_product_items_keep_moving_after_they_arrive() {
    let cases = [
        (
            "node-beam",
            "NodeBeam",
            r##"<NodeBeam sources={["Web", "Phone"]} hub="API" targets={["Store", "Queue"]} theme={{ accent: "#ff00ff" }} />"##,
        ),
        ("orbit-icons", "OrbitIcons", r##"<OrbitIcons center="Core" theme={{ accent: "#ff00ff" }} />"##),
        (
            "card-stack",
            "CardStack",
            r##"<CardStack cards={[{ title: "Plan" }, { title: "Build" }, { title: "Ship" }]} />"##,
        ),
        (
            "carousel",
            "Carousel",
            r##"<Carousel slides={[{ title: "One" }, { title: "Two" }, { title: "Three" }, { title: "Four" }]} />"##,
        ),
    ];
    for (name, component, element) in cases {
        let dir = project_with(name, component, element);
        let first = std::fs::read(still(dir.path(), "35")).expect("the still");
        let later = std::fs::read(still(dir.path(), "55")).expect("the still");
        assert!(first != later, "{name}: frame 55 looks like frame 35");
    }
}

#[test]
fn carousel_shows_the_picture_of_a_slide() {
    let dir = tempfile::Builder::new().prefix("supermotion-picture-").tempdir().expect("a temp dir");
    supermotion(dir.path(), &["add", "carousel"]);
    let imports = "import { Carousel } from \"./components/carousel\";\nimport mark from \"./mark.png\";";
    write_entry(
        dir.path(),
        "video.tsx",
        imports,
        r##"<Carousel slides={[{ image: mark }, { title: "Two" }, { title: "Three" }]} />"##,
    );
    let file = std::fs::File::create(dir.path().join("mark.png")).expect("the picture");
    let mut encoder = png::Encoder::new(file, 8, 8);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().expect("a PNG header");
    writer.write_image_data(&[255, 0, 255, 255].repeat(64)).expect("PNG pixels");
    writer.finish().expect("a whole PNG");
    assert!(magenta_pixels(&still(dir.path(), "20")) > 2000);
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

fn refusal(name: &str, component: &str, element: &str) -> String {
    let dir = project_with(name, component, element);
    let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .args(["still", "video.tsx", "-o", "bad.png", "--renderer", "cpu"])
        .current_dir(dir.path())
        .output()
        .expect("the CLI starts");
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn price_tag_shows_the_old_price_before_striking_it() {
    let dir = project_with(
        "price-tag",
        "PriceTag",
        r##"<PriceTag was="$120" price="$79" theme={{ accent: "#ff00ff", foreground: "#ffffff" }} />"##,
    );
    let early = still(dir.path(), "11");
    assert_eq!(magenta_pixels(&early), 0, "struck before it could be read");
    bounds(&early, INK);
    let struck = magenta_pixels(&still(dir.path(), "24"));
    let priced = magenta_pixels(&still(dir.path(), "45"));
    assert!(struck > 100 && priced > struck * 3, "{struck} {priced}");
}

#[test]
fn a_long_price_stays_inside_its_margins_in_portrait() {
    let dir =
        project_with("price-tag", "PriceTag", r##"<PriceTag price="CHF 1,249,000" theme={{ accent: "#ff00ff" }} />"##);
    assert_inside(bounds(&portrait(dir.path(), "45"), MARK), (60, 0, 1019, 1919));
}

#[test]
fn sale_burst_variants_take_their_places() {
    for (variant, place) in [("starburst", (320, 0, 639, 200)), ("corner", (320, 0, 639, 250))] {
        let dir = project_with(
            "sale-burst",
            "SaleBurst",
            &format!(r##"<SaleBurst text="Sale" variant="{variant}" theme={{{{ accent: "#ff00ff" }}}} />"##),
        );
        assert_inside(bounds(&still(dir.path(), "40"), MARK), place);
    }
}

#[test]
fn photo_grid_moves_its_photos_between_layouts() {
    let dir = project_with(
        "photo-grid",
        "PhotoGrid",
        r##"<PhotoGrid photos={["data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='80' height='60'><rect width='80' height='60' fill='magenta'/></svg>", "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='80' height='60'><rect width='80' height='60' fill='navy'/></svg>", "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='80' height='60'><rect width='80' height='60' fill='olive'/></svg>"]} everyFrames={30} />"##,
    );
    let first = bounds(&still(dir.path(), "25"), MARK);
    let second = bounds(&still(dir.path(), "55"), MARK);
    assert!(first != second, "{first:?} {second:?}");
}

#[test]
fn specs_arrive_one_after_another() {
    let dir = project_with(
        "spec-row",
        "SpecRow",
        r##"<SpecRow specs={[{ icon: "bed", value: 3, label: "Beds" }, { icon: "area", value: 120, label: "m2" }]} theme={{ accent: "#ff00ff" }} />"##,
    );
    let (_, _, first, _) = magenta_bounds(&still(dir.path(), "8"));
    let (_, _, both, _) = magenta_bounds(&still(dir.path(), "45"));
    assert!(first < 320 && both > 320, "{first} {both}");
}

#[test]
fn ad_items_name_what_they_refuse() {
    for (name, component, element, wanted) in [
        (
            "price-tag",
            "PriceTag",
            r##"<PriceTag price="" />"##,
            "PriceTag: price must be a string of 1 to 14 characters",
        ),
        (
            "sale-burst",
            "SaleBurst",
            r##"<SaleBurst text="Everything must go" />"##,
            "SaleBurst: text must be a string of 1 to 10 characters",
        ),
        (
            "sale-burst",
            "SaleBurst",
            r##"<SaleBurst text="Sale" caption="today" variant="corner" />"##,
            "SaleBurst: the corner variant has no room for a caption",
        ),
        (
            "photo-card",
            "PhotoCard",
            r##"<PhotoCard src="a.png" tilt={40} />"##,
            "PhotoCard: tilt must be a number from -15 to 15",
        ),
        (
            "photo-grid",
            "PhotoGrid",
            r##"<PhotoGrid photos={["a.png"]} />"##,
            "PhotoGrid: photos must list 2 to 6 images",
        ),
        (
            "spec-row",
            "SpecRow",
            r##"<SpecRow specs={[{ icon: "bad", value: 1, label: "x" }]} />"##,
            "SpecRow: specs[0].icon \"bad\" is not one of",
        ),
    ] {
        let message = refusal(name, component, element);
        assert!(message.contains(wanted), "{name}: {message}");
    }
}

#[test]
fn spec_row_keeps_every_value_and_label_in_its_own_cell() {
    let specs = [("12,500", "Sqft"), ("12", "Bedrooms"), ("10", "Bathrooms"), ("4", "Garage"), ("1998", "Built")]
        .map(|(value, label)| format!("{{ value: \"{value}\", label: \"{label}\" }}"))
        .join(", ");
    let dir = project_with(
        "spec-row",
        "SpecRow",
        &format!(r##"<SpecRow specs={{[{specs}]}} theme={{{{ foreground: "#ff00ff", background: "#000000" }}}} />"##),
    );
    let entry = std::fs::read_to_string(dir.path().join("video.tsx")).expect("the entry");
    std::fs::write(dir.path().join("video.tsx"), entry.replace("height={360}", "height={640}"))
        .expect("a square entry");
    let file = std::io::BufReader::new(std::fs::File::open(still(dir.path(), "59")).expect("the still"));
    let mut reader = png::Decoder::new(file).read_info().expect("a PNG header");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a PNG size")];
    let width = reader.next_frame(&mut pixels).expect("PNG pixels").width as usize;
    let mut columns = vec![false; width];
    for (at, p) in pixels.as_chunks::<4>().0.iter().enumerate() {
        columns[at % width] |= p[0] > 80 && p[2] > 80 && p[1] < 40;
    }
    let mut words = 0;
    let mut blank = usize::MAX;
    for inked in columns {
        words += usize::from(inked && blank > 7);
        blank = if inked { 0 } else { blank.saturating_add(1) };
    }
    assert_eq!(words, 5, "neighbouring cells run into each other");
}

#[test]
fn a_long_sale_caption_stays_on_one_line_inside_the_ring() {
    let dir = project_with("sale-burst", "SaleBurst", r##"<SaleBurst text="50%" caption="on all winter bags" />"##);
    let output = supermotion(dir.path(), &["inspect", "video.tsx", "--frame", "40", "--json"]);
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("JSON");
    let caption = report["texts"]
        .as_array()
        .expect("the texts")
        .iter()
        .find(|text| text["text"].as_str().is_some_and(|text| text.eq_ignore_ascii_case("on all winter bags")))
        .expect("the caption");
    let number = |value: &serde_json::Value| value.as_f64().expect("a number");
    let (size, height) = (number(&caption["fontSize"]), number(&caption["rect"]["height"]));
    assert!(height < size * 1.6, "the caption wraps: {height} at {size}");
    let across = number(&caption["bounds"]["right"]) - number(&caption["bounds"]["left"]);
    assert!(across <= 92.0, "the caption is {across} wide, the ring holds 90");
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

const CUBE: &str = r##"<Mesh geometry="box" args={[0.8, 0.8, 0.8]} material={{ color: "#ff00ff", unlit: true }} />"##;

// why: the 3D renderer tone maps even unlit magenta down to about 216.
const PINK: fn(&[u8; 4]) -> bool = |p| p[0] > 190 && p[1] < 40 && p[2] > 190;

fn scene_with(name: &str, component: &str, element: &str) -> tempfile::TempDir {
    let dir = tempfile::Builder::new().prefix("supermotion-scene-").tempdir().expect("a temp dir");
    supermotion(dir.path(), &["add", name]);
    let imports = format!(
        "import {{ Light, Mesh, Scene3D }} from \"supermotion\";\nimport {{ {component} }} from \"./components/{name}\";"
    );
    write_entry(dir.path(), "video.tsx", &imports, element);
    dir
}

fn in_scene(children: &str) -> String {
    format!(
        "<Scene3D width={{640}} height={{360}} camera={{{{ position: [0, 0, 5], target: [0, 0, 0], fov: 40 }}}}>{children}</Scene3D>"
    )
}

#[test]
fn float_3d_hovers_its_children_and_repeats_exactly() {
    let element = in_scene(&format!("<Float3D lift={{0.4}} loopFrames={{40}}>{CUBE}</Float3D>"));
    let dir = scene_with("float-3d", "Float3D", &element);
    let [start, quarter, looped] = ["0", "10", "40"].map(|frame| rgba_of(&still(dir.path(), frame)));
    assert!(start == looped, "frame loopFrames is not frame 0");
    let top = |frame: &str| bounds(&still(dir.path(), frame), PINK).1;
    assert!(start != quarter && top("0") > top("10") + 15, "the cube does not rise");
    let bad = scene_with("float-3d", "Float3D", &in_scene("<Float3D loopFrames={1} />"));
    refuses(bad.path(), "Float3D: loopFrames");
}

#[test]
fn sparkles_3d_twinkle_and_repeat_exactly() {
    let element = in_scene(r##"<Sparkles3D size={0.3} loopFrames={40} theme={{ accent: "#ff00ff" }} />"##);
    let dir = scene_with("sparkles-3d", "Sparkles3D", &element);
    let [start, later, looped] = ["5", "25", "45"].map(|frame| rgba_of(&still(dir.path(), frame)));
    assert!(rgba_of(&still(dir.path(), "5")).iter().filter(|p| PINK(p)).count() > 100, "no sparkles");
    assert!(start != later, "nothing twinkles");
    assert!(start == looped, "the loop does not close");
    let other = in_scene(r##"<Sparkles3D seed={2} size={0.3} loopFrames={40} theme={{ accent: "#ff00ff" }} />"##);
    let other = scene_with("sparkles-3d", "Sparkles3D", &other);
    assert!(rgba_of(&still(other.path(), "5")) != start, "the seed changes nothing");
    let bad = scene_with("sparkles-3d", "Sparkles3D", &in_scene("<Sparkles3D count={301} />"));
    refuses(bad.path(), "Sparkles3D: count");
}

#[test]
fn stage_3d_stands_its_children_on_a_shaded_floor() {
    let stage = |child: &str| {
        let element = format!("<Stage3D durationInFrames={{60}}>{child}</Stage3D>");
        scene_with("stage-3d", "Stage3D", &element)
    };
    let cube = r##"<Mesh geometry="box" args={[1, 1, 1]} position={[0, 0.5, 0]} material={{ color: "#ff00ff", unlit: true }} />"##;
    let (with, without) = (stage(cube), stage(""));
    let shown = still(with.path(), "30");
    let (left, top, right, bottom) = bounds(&shown, PINK);
    assert!(left > 120 && right < 520 && top > 40 && bottom < 320, "{left} {top} {right} {bottom}");
    let (shown, empty) = (rgba_of(&shown), rgba_of(&still(without.path(), "30")));
    let under = (bottom + 6) * 640 + (left + right) / 2;
    let light = |p: [u8; 4]| p[..3].iter().map(|&c| u32::from(c)).sum::<u32>();
    assert!(light(shown[under]) + 6 < light(empty[under]), "no shadow: {:?} {:?}", shown[under], empty[under]);
    assert!(empty[under] != empty[0], "no floor");
    let start = rgba_of(&still(with.path(), "0"));
    assert!(start.iter().all(|p| *p == start[0]), "no entrance");
    let portrait_entry = std::fs::read_to_string(with.path().join("video.tsx")).expect("the entry");
    let portrait_entry = portrait_entry.replace("width={640} height={360}", "width={360} height={640}");
    std::fs::write(with.path().join("video.tsx"), portrait_entry).expect("the entry");
    let (left, _, right, _) = bounds(&still(with.path(), "30"), PINK);
    assert!(left > 20 && right < 340, "portrait: {left} {right}");
    let bad = scene_with("stage-3d", "Stage3D", "<Stage3D size={0} />");
    refuses(bad.path(), "Stage3D: size");
}

#[test]
fn a_text_look_paints_only_its_letters_until_it_is_given_a_backdrop() {
    for (name, component, props) in [
        ("text-shimmer", "TextShimmer", r#"text="Over""#),
        ("text-swap", "TextSwap", r#"words={["one", "two"]}"#),
        ("text-echo", "TextEcho", r#"text="Over""#),
        ("text-fold", "TextFold", r#"text="Over""#),
        ("text-wave", "TextWave", r#"text="Over""#),
    ] {
        let look = |backdrop: &str| {
            let element = format!(r##"<{component} {props} theme={{{{ background: "#00ff00" }}}} {backdrop} />"##);
            rgba_of(&still(project_with(name, component, &element).path(), "30"))
        };
        let (alone, filled) = (look(""), look("backdrop"));
        assert_eq!(alone[0], [16, 24, 32, 255], "{name} hides the layer behind it");
        assert_eq!(filled[0], [0, 255, 0, 255], "{name} has no backdrop");
        assert!(alone.iter().any(|pixel| *pixel != alone[0]), "{name} paints nothing");
    }
}
