use supermotion::catalogue;
use supermotion::find::Finder;

fn queries(file: &str) -> Vec<(String, Vec<String>)> {
    let path = format!("{}/tests/fixtures/find/{file}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn top(finder: &Finder, need: &str, limit: usize) -> Vec<String> {
    finder.find(need, None, limit).matches.iter().map(|entry| entry.name.clone()).collect()
}

fn score(file: &str) -> (usize, usize, Vec<String>) {
    let finder = Finder::load().unwrap();
    let (mut first, mut three, mut missed) = (0, 0, Vec::new());
    for (need, wanted) in queries(file) {
        let found = top(&finder, &need, 3);
        let hit = |name: &String| wanted.contains(name);
        first += usize::from(found.first().is_some_and(hit));
        if found.iter().any(hit) {
            three += 1;
        } else {
            missed.push(format!("{need:?} wants {wanted:?}, got {found:?}"));
        }
    }
    (first, three, missed)
}

#[test]
fn every_jargon_probe_is_in_the_top_three() {
    let (_, three, missed) = score("probe-jargon.json");
    assert_eq!((three, missed), (18, Vec::new()));
}

#[test]
fn plain_requests_keep_their_floor() {
    let (first, three, missed) = score("queries.json");
    assert!(first >= 33 && three >= 36, "top1 {first}, top3 {three}, missed:\n{}", missed.join("\n"));
}

#[test]
fn blind_requests_keep_their_floor() {
    let (first, three, missed) = score("queries-blind.json");
    assert!(first >= 41 && three >= 52, "top1 {first}, top3 {three}, missed:\n{}", missed.join("\n"));
}

#[test]
fn every_newer_feature_is_found_by_plain_words() {
    let (_, three, missed) = score("queries-features.json");
    assert_eq!((three, missed), (72, Vec::new()));
}

#[test]
fn a_symbol_asked_for_by_what_it_shows_finds_the_icon_set() {
    let finder = Finder::load().unwrap();
    for need in ["rocket icon", "rocket symbol", "lucide icon set", "shopping cart picture"] {
        assert_eq!(top(&finder, need, 1), ["Icon"], "{need}");
    }
}

#[test]
fn following_a_moving_thing_is_not_read_as_letter_spacing() {
    let finder = Finder::load().unwrap();
    for need in ["object tracking", "motion tracking"] {
        let answer = finder.find(need, None, 1);
        let terms: Vec<&str> = answer.terms.iter().map(|term| term.term.as_str()).collect();
        assert_eq!(
            (terms, top(&finder, need, 1)),
            (vec!["point tracking"], vec!["cli:prep track".to_owned()]),
            "{need}"
        );
    }
}

fn run(arguments: &[&str]) -> (Option<i32>, String) {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .arg("find")
        .args(arguments)
        .output()
        .expect("supermotion runs");
    (output.status.code(), String::from_utf8(output.stdout).expect("text"))
}

#[test]
fn a_match_is_printed_with_its_example_and_exits_zero() {
    let (status, text) = run(&["Loupe"]);
    assert_eq!(status, Some(0));
    assert!(text.starts_with("1. Loupe (component): "), "{text}");
    assert!(text.contains("\n   <Loupe "), "{text}");
    assert!(text.contains("\n   see also: "), "{text}");
    assert!(!text.contains("\n4. "), "{text}");
    assert_eq!(run(&["Loupe"]).1, text);
}

#[test]
fn no_match_exits_one_and_bad_usage_exits_two() {
    let (status, text) = run(&["qqqqzzzz"]);
    assert_eq!(status, Some(1));
    assert!(text.starts_with("No match for \"qqqqzzzz\""), "{text}");
    assert_eq!(run(&[]).0, Some(2));
    assert_eq!(run(&["a", "--limit", "0"]).0, Some(2));
    assert_eq!(run(&["a", "--kind", "widget"]).0, Some(2));
    assert_eq!(run(&["a", "--list"]).0, Some(2));
}

#[test]
fn several_needs_and_a_kind_are_answered_as_json() {
    let (status, text) = run(&["confetti", "--need", "falling snow", "--kind", "component", "--limit", "1", "--json"]);
    assert_eq!(status, Some(0));
    let report: serde_json::Value = serde_json::from_str(&text).expect("one JSON object");
    assert_eq!(report["results"][0]["need"], "confetti");
    assert_eq!(report["results"][0]["matches"][0]["name"], "Confetti");
    assert_eq!(report["results"][1]["matches"][0]["name"], "Snow");
    assert_eq!(report["results"][1]["matches"].as_array().map(Vec::len), Some(1));
}

#[test]
fn the_list_names_every_entry_of_a_kind() {
    let (status, text) = run(&["--list", "--kind", "effect"]);
    assert_eq!(status, Some(0));
    let effects = catalogue::load().unwrap().into_iter().filter(|entry| entry.kind == "effect").count();
    assert_eq!(text.lines().count(), effects);
    assert!(text.contains("\nFx.chromaKey (effect): "), "{text}");
}

#[test]
fn a_trade_term_ranks_its_setting_and_explains_it() {
    let finder = Finder::load().unwrap();
    for (need, wanted, term) in [
        ("HDRI", "Scene3D.environment", "HDRI"),
        ("normal map", "Mesh", "normal map"),
        ("kerning", "AnimatedText", "kerning"),
    ] {
        assert!(top(&finder, need, 3).iter().any(|name| name == wanted), "{need}");
        let (status, text) = run(&[need]);
        assert_eq!(status, Some(0), "{need}");
        let first = text.lines().next().unwrap_or_default();
        assert!(first.starts_with(&format!("{term}: ")), "{need}: {text}");
    }
}

#[test]
fn the_longest_term_wins_and_its_targets_come_first() {
    let finder = Finder::load().unwrap();
    let answer = finder.find("add a shadow map", None, 3);
    assert_eq!(answer.terms.iter().map(|term| term.term.as_str()).collect::<Vec<_>>(), ["shadow map"]);
    assert_eq!(answer.matches[0].name, "Scene3D.shadows");
    assert_eq!(finder.find("LUFS", None, 1).matches[0].name, "cli:audio analyze");
    assert_eq!(finder.find("image based lighting", None, 1).terms[0].term, "IBL");
}

#[test]
fn metal_requests_offer_the_polished_metal_recipe() {
    let finder = Finder::load().unwrap();
    for need in ["polished metal", "shiny", "make it look like real metal", "PBR"] {
        let found = top(&finder, need, 3);
        assert!(found.iter().any(|name| name == "recipe:polished-metal"), "{need}: {found:?}");
    }
}

#[test]
fn a_fault_in_the_picture_is_answered_with_its_fix() {
    let finder = Finder::load().unwrap();
    for (need, wanted) in [
        ("fix grain in a 3D render", "recipe:fix-grain"),
        ("my 3D picture is noisy", "recipe:fix-grain"),
        ("the render looks grainy", "recipe:fix-grain"),
        ("get rid of speckles", "recipe:fix-grain"),
        ("soft shadow has steps", "recipe:fix-stepped-shadow"),
        ("shadow looks like several copies", "recipe:fix-stepped-shadow"),
        ("render is too slow", "recipe:fix-slow-3d"),
        ("3d takes forever to render", "recipe:fix-slow-3d"),
        ("add film grain", "Fx.filmGrain"),
        ("remove grain from a video", "cli:prep denoise"),
    ] {
        assert_eq!(top(&finder, need, 1), [wanted], "{need}");
    }
}

#[test]
fn an_exact_name_ranks_first() {
    let finder = Finder::load().unwrap();
    let names: Vec<&str> = finder.entries().map(|entry| entry.name.as_str()).collect();
    let buried: Vec<String> = names
        .iter()
        .filter_map(|name| {
            let found = top(&finder, name, 3);
            (found.first().map(String::as_str) != Some(*name)).then(|| format!("{name}: {found:?}"))
        })
        .collect();
    assert!(buried.is_empty(), "{} of {} names:\n{}", buried.len(), names.len(), buried.join("\n"));
}

#[test]
fn a_term_inside_a_component_name_does_not_outrank_it() {
    let finder = Finder::load().unwrap();
    assert_eq!(top(&finder, "mesh gradient background", 3)[0], "MeshGradient");
    assert!(finder.find("mesh gradient background", None, 3).terms.is_empty());
}

#[test]
fn words_scattered_over_a_request_do_not_report_a_missing_feature() {
    let finder = Finder::load().unwrap();
    for need in [
        "load the hdr environment and render the video in 3d",
        "render my hdr environment in the scene",
        "render in the style of hdr lighting",
        "add a face to the audio track",
    ] {
        let answer = finder.find(need, None, 3);
        let reported: Vec<&str> = answer.unsupported.iter().map(|missing| missing.absent.as_str()).collect();
        assert!(reported.is_empty(), "{need}: {reported:?}");
        assert!(!answer.matches.is_empty(), "{need}");
    }
    for (need, missing) in [("render the video in hdr", "HDR video output"), ("can it track my face", "face tracking")]
    {
        let answer = finder.find(need, None, 3);
        assert_eq!(answer.unsupported.first().map(|found| found.absent.as_str()), Some(missing), "{need}");
    }
}

#[test]
fn a_missing_feature_is_said_to_be_missing() {
    let needs = queries("queries-absent.json");
    assert_eq!(needs.len(), 11);
    for (need, _) in needs {
        let (status, text) = run(&[&need]);
        assert_eq!(status, Some(1), "{need}: {text}");
        assert!(text.lines().any(|line| line.starts_with("Not supported: ")), "{need}: {text}");
        assert!(!text.contains("\n1. "), "{need}: {text}");
    }
    let (status, text) = run(&["candlestick chart", "--json"]);
    assert_eq!(status, Some(1));
    let report: serde_json::Value = serde_json::from_str(&text).expect("one JSON object");
    assert_eq!(report["results"][0]["unsupported"][0]["absent"], "candlestick chart");
    assert_eq!(report["results"][0]["unsupported"][0]["nearest"][0], "LineChart");
}

fn show(arguments: &[&str]) -> (Option<i32>, String) {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .arg("show")
        .args(arguments)
        .output()
        .expect("supermotion runs");
    (output.status.code(), String::from_utf8(output.stdout).expect("text"))
}

#[test]
fn a_component_is_shown_with_its_import_props_and_page() {
    let (status, text) = show(&["Loupe"]);
    assert_eq!(status, Some(0), "{text}");
    assert!(text.starts_with("Loupe (component): "), "{text}");
    assert!(text.contains("\nimport { Loupe } from \"supermotion\";\n"), "{text}");
    assert!(text.contains("\nprops:\n"), "{text}");
    assert!(text.contains("\n  zoom: number\n"), "{text}");
    assert!(text.contains("\n  focusX: number | (() => number)\n"), "{text}");
    assert!(text.contains("\nexample:\n  <Loupe "), "{text}");
    assert!(text.contains("\nsee also: "), "{text}");
    assert!(text.contains("\nguide: supermotion skill media-fx\n"), "{text}");
    assert!(!text.to_lowercase().contains("default"), "{text}");
    assert_eq!(show(&["loupe"]).1, text);
}

#[test]
fn a_setting_is_shown_with_its_type_and_the_component_that_takes_it() {
    for (name, import, written) in [
        ("material.roughness", "Mesh", "type: number"),
        ("Scene3D.environment", "Scene3D", "type: "),
        ("Camera3D.fov", "Scene3D", "type: number"),
        ("fog.falloff", "Scene3D", "type: number"),
    ] {
        let (status, text) = show(&[name]);
        assert_eq!(status, Some(0), "{name}");
        assert!(text.contains(&format!("\nimport {{ {import} }} from \"supermotion\";\n")), "{text}");
        assert!(text.lines().any(|line| line.starts_with(written)), "{name}: {text}");
    }
}

#[test]
fn an_object_setting_lists_its_keys_and_a_recipe_its_imports() {
    let keys = concat!(
        "\nkeys:\n",
        "  base: \"studio\" | \"sunset\" | \"night\" | \"none\" | { src: string } | { sky: Sky3D }\n",
        "  panels: Panel3D[]\n",
        "  sky: Sky3D\n",
        "  src: string\n",
        "example:\n",
    );
    let (_, text) = show(&["Scene3D.environment"]);
    assert!(text.contains(keys), "{text}");
    let (_, text) = show(&["recipe:gold"]);
    assert!(text.contains("\nimport { Mesh, Scene3D, materials } from \"supermotion\";\n"), "{text}");
}

#[test]
fn a_named_type_is_shown_with_every_value_it_accepts() {
    for (name, values) in [
        ("Scene3D.output", &["\"color\"", "\"normal\"", "\"objectId\"", "\"depth\"", "\"matte\""][..]),
        ("Scene3D.environment", &["\"studio\"", "\"sunset\"", "\"night\"", "\"none\"", "src: string"][..]),
        ("Mesh.geometry", &["\"box\"", "\"torusKnot\"", "\"ring\""][..]),
        ("Mesh", &["\n  geometry: \"box\" | "][..]),
    ] {
        let (status, text) = show(&[name]);
        assert_eq!(status, Some(0), "{name}");
        for value in values {
            assert!(text.contains(value), "{name} without {value}: {text}");
        }
    }
}

#[test]
fn a_page_turn_is_found_and_shown_with_its_author_and_licence() {
    let finder = Finder::load().unwrap();
    for (need, wanted) in
        [("page turn", "gl:InvertedPageCurl"), ("turn a book page", "gl:BookFlip"), ("gl-transitions", "glTransition")]
    {
        assert_eq!(top(&finder, need, 1), [wanted], "{need}");
    }
    assert!(top(&finder, "shader transition", 3).contains(&"glTransition".to_owned()));
    let (status, text) = show(&["gl:InvertedPageCurl", "gl:Shatter"]);
    assert_eq!(status, Some(0));
    for line in [
        "author: Hewlett-Packard, licence: BSD-3-Clause",
        "author: lbl, licence: MIT",
        "import { glTransition } from \"supermotion\";",
        "  shards: kind: \"number\", value: 6, min: 3, max: 8",
        "guide: supermotion skill media-fx",
    ] {
        assert!(text.lines().any(|shown| shown == line), "{line}\n{text}");
    }
}

#[test]
fn a_function_is_shown_with_its_parameters() {
    for (name, written) in [
        ("Fx.bloom", &["signature: Fx.bloom({ intensity = 0.8,", "radius?: number", "): Effect"][..]),
        ("sdf.sphere", &["signature: sdf.sphere(radius: number, color?: SdfColor3D): SdfNode3D"][..]),
        ("useBeats", &["signature: useBeats(src: string): Beats"][..]),
        ("transitionSeries", &["signature: transitionSeries(items: TransitionItem[]): JSX.Element[]"][..]),
        ("Tl.wait", &["signature: Tl.wait("][..]),
    ] {
        let (status, text) = show(&[name]);
        assert_eq!(status, Some(0), "{name}");
        for part in written {
            assert!(text.contains(part), "{name} without {part}: {text}");
        }
    }
    let (_, text) = show(&["Fx.bloom", "--json"]);
    let report: serde_json::Value = serde_json::from_str(&text).expect("one JSON object");
    assert!(report["results"][0]["signatures"][0].as_str().unwrap().starts_with("Fx.bloom("));
    assert!(!show(&["Loupe"]).1.contains("signature"));
}

#[test]
fn a_template_is_shown_with_the_props_the_review_page_lists() {
    let (status, text) = show(&["template:quiz"]);
    assert_eq!(status, Some(0));
    assert!(text.contains("\ntemplate props: `question`, `options` (`2..4`), `answer`, `explanation`\n"), "{text}");
    assert!(!text.contains("\nimport "), "{text}");
    assert!(!show(&["template:blank"]).1.contains("template props"));
}

#[test]
fn a_copy_in_piece_is_shown_with_its_add_command() {
    let (status, text) = show(&["divider"]);
    assert_eq!(status, Some(0));
    assert!(text.contains("\nadd: supermotion add divider\n"), "{text}");
    assert!(!text.contains("\nimport "), "{text}");
}

#[test]
fn an_unknown_name_exits_one_and_names_the_nearest() {
    let (status, text) = show(&["Loupee", "Snow"]);
    assert_eq!(status, Some(1));
    assert!(
        text.starts_with("No entry named \"Loupee\". nearest: Loupe; run supermotion find \"Loupee\".\n"),
        "{text}"
    );
    assert!(text.contains("\nSnow (component): "), "{text}");
    assert_eq!(show(&[]).0, Some(2));
}

#[test]
fn shown_entries_are_one_json_object() {
    let (status, text) = show(&["Loupe", "qqqqzzzz", "--json"]);
    assert_eq!(status, Some(1));
    let report: serde_json::Value = serde_json::from_str(&text).expect("one JSON object");
    assert_eq!(report["type"], "show");
    let loupe = &report["results"][0];
    assert_eq!(loupe["import"], "import { Loupe } from \"supermotion\";");
    assert!(loupe["props"].as_array().unwrap().iter().any(|prop| prop["name"] == "zoom" && prop["type"] == "number"));
    assert_eq!(loupe["skill"], "media-fx");
    assert_eq!(report["results"][1]["name"], "qqqqzzzz");
    assert_eq!(report["results"][1]["found"], false);
}

#[test]
fn effects_work_is_found_by_its_common_names() {
    let finder = Finder::load().unwrap();
    let vfx = top(&finder, "vfx", 9);
    for name in ["Emitter3D", "Volume3D", "Trail3D", "shaderMaterial", "Fx", "Effects"] {
        assert!(vfx.iter().any(|found| found == name), "{name} missing from {vfx:?}");
    }
    let camera = top(&finder, "camera motion", 3);
    for name in ["cameraPath3D", "shake3"] {
        assert!(camera.iter().any(|found| found == name), "{name} missing from {camera:?}");
    }
}

#[test]
fn effects_keywords_leave_the_better_answer_first() {
    let finder = Finder::load().unwrap();
    for (need, wanted) in [("2d camera motion", "Camera"), ("fire vfx", "Fire"), ("smoke vfx", "Smoke")] {
        assert_eq!(top(&finder, need, 1), [wanted], "{need}");
    }
}
