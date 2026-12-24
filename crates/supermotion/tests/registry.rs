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
