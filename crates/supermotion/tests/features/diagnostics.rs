use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

use serde_json::Value;
use supermotion::init::{Aspect, Template, scaffold_with};

fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::Builder::new().prefix("supermotion-diagnostics-").tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("nsh.json"), "{}").expect("nsh.json");
    for (name, text) in files {
        let path = dir.path().join(name);
        std::fs::create_dir_all(path.parent().expect("a directory")).expect("the directory");
        std::fs::write(path, text).expect("a source file");
    }
    dir
}

fn video(imports: &str, body: &str) -> String {
    format!(
        r#"import {{ mount, Text, View }} from "nsh";
import {{ Composition }} from "supermotion";
{imports}

function Scene() {{
{body}
}}

mount(() => <Composition id="main" width={{320}} height={{180}} fps={{30}} durationInFrames={{3}} component={{Scene}} />);
"#
    )
}

fn supermotion(dir: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_supermotion")).current_dir(dir).args(arguments).output().expect("the CLI starts")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn check(dir: &Path, entry: &str) -> Value {
    check_with(dir, entry, &[])
}

fn check_with(dir: &Path, entry: &str, extra: &[&str]) -> Value {
    let mut arguments = vec!["check", entry, "--every", "30", "--json"];
    arguments.extend_from_slice(extra);
    let output = supermotion(dir, &arguments);
    serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{entry}: {}", stderr(&output)))
}

fn gpu_available() -> bool {
    let required = std::env::var_os("NSH_REQUIRE_GPU").is_some_and(|value| !value.is_empty());
    let allow_software = std::env::var_os("SUPERMOTION_ALLOW_SOFTWARE_GPU")
        .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"));
    required
        || nsh_render::SharedGpuContext::get()
            .is_ok_and(|shared| (!shared.adapter_info().is_cpu || allow_software) && shared.ganesh_available().is_ok())
}

fn requires_gpu_renderer(report: &Value) -> bool {
    report["type"] == "error"
        && report["message"]
            .as_str()
            .is_some_and(|message| message.contains("requires the GPU renderer") && !message.contains("MOTION_"))
}

fn findings<'a>(report: &'a Value, code: &str) -> Vec<&'a Value> {
    let all = report["findings"].as_array().unwrap_or_else(|| panic!("no findings: {report}"));
    all.iter().filter(|finding| finding["code"] == code).collect()
}

#[test]
fn class_name_fails_the_bundle_at_its_line_and_class_does_not() {
    let badge = r#"import { View } from "nsh";

export const Badge = () => (
  <View
    className="p-4"
  />
);
"#;
    let source = video(r#"import { Badge } from "./ui/badge";"#, "  return <Badge />;");
    let dir = project(&[("video.tsx", &source), ("ui/badge.tsx", badge)]);
    let output = supermotion(dir.path(), &["still", "video.tsx", "-o", "a.png"]);
    let message = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{message}");
    assert!(message.contains("ERR_MOTION_BUNDLE"), "{message}");
    assert!(message.contains("<View> has no `className` prop; write `class`"), "{message}");
    assert!(message.contains("at ui/badge.tsx:5:5"), "{message}");

    let own = r#"  const Card = (props: { className: string }) => <View class={props.className} />;
  return <Card className="p-4" />;"#;
    let dir = project(&[("video.tsx", &video("", own))]);
    let output = supermotion(dir.path(), &["still", "video.tsx", "-o", "a.png"]);
    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn a_missing_export_is_reported_where_the_source_imports_it() {
    let imports = r#"
type Size = { width: number };

import {
  interpolate,
  Bogus,
} from "supermotion";
import { helper } from "./lib";"#;
    let body = "  return <View style={{ opacity: interpolate(1, [0, 1], [0, 1]) }}><Bogus />{helper()}</View>;";
    let dir = project(&[("video.tsx", &video(imports, body)), ("lib.ts", "export const other = 1;\n")]);
    let output = supermotion(dir.path(), &["compositions", "video.tsx"]);
    let message = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{message}");
    assert!(message.contains("\"Bogus\" is not exported by \"supermotion\"\n  at video.tsx:8:3"), "{message}");
    assert!(message.contains("\"helper\" is not exported by \"./lib\"\n  at video.tsx:10:10"), "{message}");
    assert!(!message.contains("../"), "{message}");
}

#[test]
fn a_missing_supermotion_export_names_the_nearest_one_and_the_search() {
    let imports = r#"
import { TextReveal } from "supermotion";
import { Confeti } from "supermotion";
import { helper } from "./lib";"#;
    let body = "  return <View><TextReveal /><Confeti />{helper()}</View>;";
    let dir = project(&[("video.tsx", &video(imports, body)), ("lib.ts", "export const other = 1;\n")]);
    let output = supermotion(dir.path(), &["compositions", "video.tsx"]);
    let message = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{message}");
    assert!(message.contains("; run supermotion find \"TextReveal\""), "{message}");
    assert!(message.contains("nearest: Confetti; run supermotion find \"Confeti\""), "{message}");
    assert!(!message.contains("supermotion find \"helper\""), "{message}");
}

#[test]
fn check_places_ignored_styles_and_names_the_nearest_key() {
    let body = r##"  const wide = true;
  return (
    <View style={{ flex: 1, backgroundColor: "#102030", padding: 8 }}>
      <Text style={{ width: wide ? "40px" : 40, colr: "#ffffff" }}>Hello</Text>
    </View>
  );"##;
    let dir = project(&[("video.tsx", &video("", body))]);
    let report = check(dir.path(), "video.tsx");
    let found = findings(&report, "MOTION_W016");
    assert_eq!(found.len(), 2, "{report}");
    let of = |key: &str| *found.iter().find(|finding| finding["node"] == key).expect("a finding for the key");
    let (size, color) = (of("width"), of("colr"));
    assert_eq!(size["location"], "video.tsx:9:22");
    assert!(size["message"].as_str().unwrap().contains("40px"), "{size}");
    assert!(size["fix"].as_str().unwrap().contains("`width: 40`"), "{size}");
    assert_eq!(color["location"], "video.tsx:9:49");
    assert!(color["message"].as_str().unwrap().contains("colr: \"#ffffff\""), "{color}");
    assert!(color["fix"].as_str().unwrap().contains("`color`"), "{color}");
    assert_eq!(color["severity"], "warning");

    let printed = supermotion(dir.path(), &["check", "video.tsx"]);
    assert!(String::from_utf8_lossy(&printed.stdout).contains("video.tsx:9:49: "));
    assert!(printed.status.success(), "a style warning alone passes");
}

#[test]
fn check_reports_unknown_props_at_their_line_with_the_right_name() {
    let imports = r#"import { LowerThird, LowerThird as Name } from "supermotion";
import * as sm from "supermotion";"#;
    let body = r#"  const rest = { titel: "spread contents are not read" };
  const Own = (props: { titel: string }) => <Text>{props.titel}</Text>;
  return (
    <View style={{ flex: 1 }}>
      <LowerThird key="a" name="Ada" subtitle="x" titel="y" {...rest} />
      <Name name="Ada" nmae="x" />
      <sm.LowerThird name="Ada" sdie="left" />
      <Own titel="mine" />
    </View>
  );"#;
    let dir = project(&[("video.tsx", &video(imports, body))]);
    let output = supermotion(dir.path(), &["check", "video.tsx", "--json"]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    let report: Value = serde_json::from_slice(&output.stdout).expect("a report");
    let found = findings(&report, "MOTION_E008");
    let seen: Vec<(&str, &str)> = found
        .iter()
        .map(|finding| (finding["location"].as_str().unwrap(), finding["message"].as_str().unwrap()))
        .collect();
    assert_eq!(
        seen,
        [
            ("video.tsx:11:38", "<LowerThird> has no prop `subtitle`; did you mean `title`?"),
            ("video.tsx:11:51", "<LowerThird> has no prop `titel`; did you mean `title`?"),
            ("video.tsx:12:24", "<Name> has no prop `nmae`; did you mean `name`?"),
            ("video.tsx:13:33", "<sm.LowerThird> has no prop `sdie`; did you mean `side`?"),
        ]
    );
    assert_eq!(found[0]["severity"], "error");
    assert_eq!(found[0]["fix"], "props: durationInFrames, name, side, style, theme, title");
}

#[test]
fn check_reports_unknown_keys_of_object_literals_written_in_a_typed_prop() {
    let body = r##"  const base = { metalnes: 1 };
  const made = { position: [0, 0, 5], target: [0, 0, 0], fvo: 1 };
  return (
    <View style={{ flex: 1 }}>
      <Scene3D width={320} height={180} camera={made} dof={{ focusDistanc: 2 } as const}>
        <Mesh geometry="box" material={{ ...base, roughnes: 0.2, color: "#ffffff" }} />
      </Scene3D>
    </View>
  );"##;
    let source = video(r#"import { Mesh, Scene3D } from "supermotion";"#, body);
    let dir = project(&[("video.tsx", &source)]);
    let report = check(dir.path(), "video.tsx");
    let found = findings(&report, "MOTION_E008");
    let seen: Vec<(&str, &str)> = found
        .iter()
        .map(|finding| (finding["location"].as_str().unwrap(), finding["message"].as_str().unwrap()))
        .collect();
    assert_eq!(
        seen,
        [
            ("video.tsx:10:62", "`dof` of <Scene3D> has no key `focusDistanc`; did you mean `focusDistance`?"),
            ("video.tsx:11:51", "`material` of <Mesh> has no key `roughnes`; did you mean `roughness`?"),
        ],
        "{report}"
    );
    assert!(found[1]["fix"].as_str().unwrap().starts_with("keys: "), "{report}");
    assert!(found[1]["fix"].as_str().unwrap().contains("roughness"), "{report}");
}

#[test]
fn check_fails_on_an_image_named_by_a_relative_path_and_names_the_import() {
    let body = r#"  return <Img src="./shot.png" style={{ width: 40, height: 40 }} />;"#;
    let dir = project(&[("video.tsx", &video(r#"import { Img } from "supermotion";"#, body))]);
    let output = supermotion(dir.path(), &["check", "video.tsx", "--json"]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    let report: Value = serde_json::from_slice(&output.stdout).expect("a report");
    let found = findings(&report, "MOTION_E007");
    assert_eq!(found.len(), 1, "{report}");
    assert_eq!(found[0]["node"], "./shot.png");
    assert!(found[0]["fix"].as_str().unwrap().contains("import shot from \"./shot.png\""), "{report}");

    let still = supermotion(dir.path(), &["still", "video.tsx", "-o", "a.png"]);
    assert!(stderr(&still).contains("import shot from \"./shot.png\""), "{}", stderr(&still));
}

#[test]
fn a_missing_asset_file_says_to_import_it() {
    let body = r#"  return <Img src="asset:/shot.png" style={{ width: 40, height: 40 }} />;"#;
    let dir = project(&[("video.tsx", &video(r#"import { Img } from "supermotion";"#, body))]);
    let output = supermotion(dir.path(), &["check", "video.tsx"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("import the file"), "{}", stderr(&output));
}

#[test]
fn a_runtime_error_prints_one_stack_with_project_paths() {
    let label = r#"import { interpolate, useCurrentFrame } from "supermotion";

export function fade() {
  const frame = useCurrentFrame() as unknown as number;
  return interpolate(frame, [0, 10], [0, 1]);
}
"#;
    let source = video(r#"import { fade } from "./lib/fade";"#, "  return <View style={{ opacity: fade() }} />;");
    let dir = project(&[("video.tsx", &source), ("lib/fade.ts", label)]);
    let output = supermotion(dir.path(), &["still", "video.tsx", "-o", "a.png"]);
    let message = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{message}");
    assert_eq!(message.matches("got a function; call frame()").count(), 1, "{message}");
    assert!(message.contains("(lib/fade.ts:5:"), "{message}");
    assert!(message.contains("(supermotion/math.ts:"), "{message}");
    assert!(!message.contains("../"), "{message}");
}

fn tsx_files(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("a directory").map(|entry| entry.expect("an entry").path()) {
        if entry.is_dir() {
            tsx_files(&entry, files);
        } else if entry.extension().is_some_and(|extension| extension == "tsx")
            && std::fs::read_to_string(&entry).expect("a source file").contains("<Composition")
        {
            files.push(entry);
        }
    }
}

#[test]
fn no_template_example_or_block_has_an_ignored_style_image_or_prop() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut entries = Vec::new();
    for template in Template::ALL {
        let project = dir.path().join(template.info().name);
        scaffold_with(&project, false, template, Aspect::Landscape).expect("a scaffold");
        entries.push(project.join("video.tsx"));
    }
    for sources in
        ["../../examples/captions", "../../examples/features", "../../examples/hello", "../../examples/showcase"]
    {
        tsx_files(&root.join(sources), &mut entries);
    }
    let shipped = entries.len();
    for sources in ["tests/fixtures/blocks", "tests/fixtures/charts", "tests/fixtures/text"] {
        tsx_files(&root.join(sources), &mut entries);
    }
    assert!(entries.len() > 40, "{entries:#?}");
    let gpu = gpu_available();
    let checked = AtomicUsize::new(0);
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(entry) = entries.get(index) else { break };
                    let project = entry.parent().expect("a project");
                    let path = entry.to_str().expect("a UTF-8 path");
                    let mut report = check(project, path);
                    // why: CPU-only CI hosts lack a hardware GPU, so examples using surfaceMaterial cannot render there.
                    if requires_gpu_renderer(&report) {
                        if gpu {
                            report = check_with(project, path, &["--renderer", "gpu"]);
                        } else {
                            continue;
                        }
                    }
                    // why: some feature fixtures exist to throw, so they have no findings to read.
                    if index >= shipped && report["type"] == "error" {
                        continue;
                    }
                    checked.fetch_add(1, Ordering::Relaxed);
                    for code in ["MOTION_W016", "MOTION_E007", "MOTION_E008"] {
                        assert!(findings(&report, code).is_empty(), "{}: {report}", entry.display());
                    }
                }
            });
        }
    });
    let checked = checked.into_inner();
    assert!(checked + 10 > entries.len(), "{checked} of {} entries were checked", entries.len());
}

fn animated(seconds: u32, scene: &str) -> String {
    format!(
        r##"import {{ mount, View }} from "nsh";
import {{ Captions, Composition, useCurrentFrame }} from "supermotion";

function Scene() {{
  const frame = useCurrentFrame();
  return (
    {scene}
  );
}}

mount(() => <Composition id="main" width={{640}} height={{360}} fps={{30}} durationInFrames={{{frames}}} component={{Scene}} />);
"##,
        frames = seconds * 30
    )
}

fn filled(color: &str, size: &str) -> String {
    format!(
        r##"<View style={{{{ width: "100%", height: "100%", backgroundColor: "#000000" }}}}>
      <View style={{{{ {size}, backgroundColor: {color} }}}} />
    </View>"##
    )
}

const WHOLE: &str = r##"width: "100%", height: "100%""##;
const SQUARE_WAVE: &str = r##"Math.floor((frame() * 12) / 30) % 2 ? "#ffffff" : "#000000""##;

fn checked(source: &str, extra: &[&str]) -> Value {
    let dir = project(&[("video.tsx", source)]);
    let mut arguments = vec!["check", "video.tsx", "--json"];
    arguments.extend_from_slice(extra);
    let output = supermotion(dir.path(), &arguments);
    serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{}", stderr(&output)))
}

#[test]
fn six_flashes_a_second_warn_and_say_it_is_only_a_screen() {
    let source = animated(2, &filled(SQUARE_WAVE, WHOLE));
    let report = checked(&source, &[]);
    let found = findings(&report, "MOTION_W018");
    assert_eq!(found.len(), 1, "{report}");
    let message = found[0]["message"].as_str().expect("a message");
    assert!(message.contains("flashes"), "{message}");
    assert!(message.contains("screening aid, not a certification"), "{message}");
    assert!(found[0]["fix"].as_str().is_some_and(|fix| fix.contains("3")), "{report}");
    assert_eq!(found[0]["crop"], "0,0,640,360");
    assert_eq!(checked(&source, &[])["findings"], report["findings"]);
    let part = checked(&source, &["--frames", "30-59"]);
    assert_eq!(findings(&part, "MOTION_W018").len(), 1, "{part}");
}

#[test]
fn a_cut_a_slow_fade_three_flashes_and_a_small_patch_do_not_warn() {
    let cut = filled(r##"frame() < 30 ? "#000000" : "#ffffff""##, WHOLE);
    let fade = filled(r##"`rgb(${frame() * 4}, ${frame() * 4}, ${frame() * 4})`"##, WHOLE);
    let three = filled(r##"Math.floor(frame() / 5) % 2 ? "#ffffff" : "#000000""##, WHOLE);
    let patch = filled(SQUARE_WAVE, r##"width: "10%", height: "10%""##);
    let bright = filled(r##"Math.floor((frame() * 12) / 30) % 2 ? "#ffffff" : "#eeeeee""##, WHOLE);
    for (name, scene) in [("cut", cut), ("fade", fade), ("three", three), ("patch", patch), ("bright", bright)] {
        let report = checked(&animated(2, &scene), &[]);
        assert!(findings(&report, "MOTION_W018").is_empty(), "{name}: {report}");
    }
}

#[test]
fn saturated_red_flashes_warn_though_they_hardly_change_in_brightness() {
    let scene = filled(r##"Math.floor((frame() * 12) / 30) % 2 ? "#ff0000" : "#7f7f7f""##, WHOLE);
    let report = checked(&animated(2, &scene), &[]);
    let found = findings(&report, "MOTION_W018");
    assert_eq!(found.len(), 1, "{report}");
    assert!(found[0]["message"].as_str().is_some_and(|text| text.contains("saturated red")), "{report}");
}

#[test]
fn a_sparse_check_skips_the_flash_screen_and_says_so() {
    let source = animated(2, &filled(SQUARE_WAVE, WHOLE));
    let report = checked(&source, &["--every", "2"]);
    assert!(findings(&report, "MOTION_W018").is_empty(), "{report}");
    assert!(report["notes"][0].as_str().is_some_and(|note| note.contains("MOTION_W018")), "{report}");
    let dir = project(&[("video.tsx", &source)]);
    let output = supermotion(dir.path(), &["check", "video.tsx", "--every", "2"]);
    let printed = String::from_utf8_lossy(&output.stdout);
    assert!(printed.contains("note: ") && printed.contains("MOTION_W018"), "{printed}");
    assert!(checked(&source, &[]).get("notes").is_none());
}

fn captioned(seconds: u32) -> String {
    let words: Vec<String> = (0..4u32)
        .map(|index| {
            let start = index * seconds * 250;
            let text = if index == 3 { "abcdefghijklmno" } else { "abcdefghijklmn" };
            format!(r#"{{ text: "{text}", startMs: {start}, endMs: {end} }}"#, end = start + seconds * 250)
        })
        .collect();
    let scene = format!("<Captions words={{[{}]}} maxWords={{4}} maxLines={{4}} />", words.join(", "));
    animated(4, &scene)
}

#[test]
fn sixty_characters_in_one_second_are_too_fast_and_in_four_are_not() {
    let fast = checked(&captioned(1), &[]);
    let found = findings(&fast, "MOTION_W019");
    assert_eq!(found.len(), 1, "{fast}");
    let message = found[0]["message"].as_str().expect("a message");
    assert!(message.contains("needs 60 characters a second"), "{message}");
    assert!(message.contains("maxWords") && message.contains("narration"), "{message}");
    let slow = checked(&captioned(4), &[]);
    assert!(findings(&slow, "MOTION_W019").is_empty(), "{slow}");
    let strict = checked(&captioned(4), &["--max-cps", "10"]);
    assert_eq!(findings(&strict, "MOTION_W019").len(), 1, "{strict}");
    let loose = checked(&captioned(1), &["--max-cps", "60"]);
    assert!(findings(&loose, "MOTION_W019").is_empty(), "{loose}");
}

#[test]
fn flicker_in_a_red_too_dim_to_see_does_not_warn_and_a_dark_red_that_shows_does() {
    let against_black = |red: &str| {
        let color = format!(r##"Math.floor((frame() * 12) / 30) % 2 ? "{red}" : "#000000""##);
        checked(&animated(2, &filled(&color, WHOLE)), &[])
    };
    for red in ["#020000", "#0a0000", "#400000"] {
        let report = against_black(red);
        assert!(findings(&report, "MOTION_W018").is_empty(), "{red}: {report}");
    }
    let report = against_black("#800000");
    let found = findings(&report, "MOTION_W018");
    assert_eq!(found.len(), 1, "{report}");
    assert!(found[0]["message"].as_str().is_some_and(|text| text.contains("saturated red")), "{report}");
}

#[test]
fn a_sequence_played_faster_shortens_the_time_its_captions_are_read() {
    let scene = |rate: u32| {
        let captions = r#"<Captions words={[{ text: "aaaaaaaaaaaaaaaaaa", startMs: 0, endMs: 1000 }]} />"#;
        let body = format!("  return <Sequence playbackRate={{{rate}}}>{captions}</Sequence>;");
        video(r#"import { Captions, Sequence } from "supermotion";"#, &body)
    };
    let normal = checked(&scene(1), &[]);
    assert!(findings(&normal, "MOTION_W019").is_empty(), "{normal}");
    let fast = checked(&scene(4), &[]);
    let found = findings(&fast, "MOTION_W019");
    assert_eq!(found.len(), 1, "{fast}");
    assert!(found[0]["message"].as_str().is_some_and(|text| text.contains("needs 72 characters")), "{fast}");
}

#[test]
fn a_misspelled_required_prop_is_named_beside_the_runtime_error_it_causes() {
    for from in [0, 1] {
        let body = format!(r#"  return <Sequence from={{{from}}}><LowerThird nmae="x" /></Sequence>;"#);
        let source = video(r#"import { LowerThird, Sequence } from "supermotion";"#, &body);
        let dir = project(&[("video.tsx", &source)]);
        let output = supermotion(dir.path(), &["check", "video.tsx"]);
        let message = stderr(&output);
        assert_eq!(output.status.code(), Some(1), "{message}");
        assert!(message.contains("name must be a non-empty string"), "{message}");
        assert!(message.contains("MOTION_E008 video.tsx:6:"), "{message}");
        assert!(message.contains("<LowerThird> has no prop `nmae`; did you mean `name`?"), "{message}");
    }
}
