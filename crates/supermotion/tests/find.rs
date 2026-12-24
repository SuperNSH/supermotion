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
    let recipes: Vec<String> =
        catalogue::load().unwrap().into_iter().filter(|entry| entry.kind == "recipe").map(|entry| entry.name).collect();
    let (mut first, mut three, mut missed) = (0, 0, Vec::new());
    for (need, wanted) in queries(file) {
        let found = top(&finder, &need, 3);
        let hit = |name: &String| wanted.contains(name) || recipes.contains(name);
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
    assert_eq!(needs.len(), 12);
    for (need, _) in needs {
        let (status, text) = run(&[&need]);
        assert_eq!(status, Some(1), "{need}: {text}");
        assert!(text.lines().any(|line| line.starts_with("Not supported: ")), "{need}: {text}");
        assert!(!text.contains("\n1. "), "{need}: {text}");
    }
    let (status, text) = run(&["word cloud", "--json"]);
    assert_eq!(status, Some(1));
    let report: serde_json::Value = serde_json::from_str(&text).expect("one JSON object");
    assert_eq!(report["results"][0]["unsupported"][0]["absent"], "word cloud");
    assert_eq!(report["results"][0]["unsupported"][0]["nearest"][0], "MotionText");
}