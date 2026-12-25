use std::{
    path::Path,
    process::{Command, Output},
};

use nsh_core::prelude::*;
use serde_json::Value;
use supermotion::{Extensions, refresh_types};

#[derive(Debug, Clone, PartialEq, Props)]
pub struct ProbeProps {
    pub label: Prop<SharedString>,
}

#[component]
pub fn Probe(props: ProbeProps) -> impl IntoElement {
    view().child(text(move || props.label.get()))
}

#[native_module("probe/native")]
fn native(registry: &mut Registry) {
    registry.register::<Probe>();
}

fn supermotion(args: &[&str], dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_supermotion")).args(args).current_dir(dir).output().expect("runs supermotion")
}

fn init(args: &[&str], dir: &Path) {
    let output = supermotion(args, dir);
    assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("reading {}: {error}", path.display()))
}

#[test]
fn init_writes_a_tsconfig_whose_every_path_exists() {
    let dir = tempfile::tempdir().expect("a directory");
    init(&["init"], dir.path());

    let own: Value = serde_json::from_str(&read(&dir.path().join("tsconfig.json"))).expect("JSON");
    assert_eq!(own["extends"], "./.supermotion/tsconfig.json");
    let generated = dir.path().join(".supermotion");
    let base: Value = serde_json::from_str(&read(&generated.join("tsconfig.json"))).expect("JSON");
    let paths = base["compilerOptions"]["paths"].as_object().expect("paths");
    for name in ["nsh", "supermotion", "supermotion/player", "nsh-webgpu"] {
        let target = paths[name][0].as_str().expect("a target");
        assert!(generated.join(target).is_file(), "{name} points to {target}");
    }
    for file in base["files"].as_array().expect("files") {
        let file = file.as_str().expect("a path");
        assert!(generated.join(file).is_file(), "{file}");
    }
    assert!(generated.join("types/supermotion/blocks.tsx").is_file());
    assert!(generated.join("types/nsh-webgpu/tsx/index.tsx").is_file());
    assert!(read(&dir.path().join(".gitignore")).lines().any(|line| line == ".supermotion/"));
}

#[test]
fn init_types_refreshes_the_generated_files_and_no_user_file() {
    let dir = tempfile::tempdir().expect("a directory");
    init(&["init"], dir.path());
    let index = dir.path().join(".supermotion/types/supermotion/index.tsx");
    let shipped = read(&index);
    std::fs::write(&index, "stale").expect("writes");
    let stale = dir.path().join(".supermotion/types/supermotion/gone.tsx");
    std::fs::write(&stale, "stale").expect("writes");
    for name in ["video.tsx", "tsconfig.json", "nsh.json", "README.md", ".gitignore"] {
        std::fs::write(dir.path().join(name), "mine").expect("writes");
    }

    init(&["init", "--types"], dir.path());

    assert_eq!(read(&index), shipped);
    assert!(!stale.exists());
    for name in ["video.tsx", "tsconfig.json", "nsh.json", "README.md", ".gitignore"] {
        assert_eq!(read(&dir.path().join(name)), "mine", "{name}");
    }
}

#[test]
fn init_types_adds_a_tsconfig_to_a_project_without_one() {
    let dir = tempfile::tempdir().expect("a directory");
    init(&["init", "--types"], dir.path());

    assert!(dir.path().join("tsconfig.json").is_file());
    assert!(dir.path().join(".supermotion/types/nsh/index.d.ts").is_file());
    assert!(!dir.path().join("video.tsx").exists());
}

#[test]
fn init_keeps_a_tsconfig_that_is_already_there() {
    let dir = tempfile::tempdir().expect("a directory");
    std::fs::write(dir.path().join("tsconfig.json"), "mine").expect("writes");

    let output = supermotion(&["init"], dir.path());

    assert!(!output.status.success());
    assert_eq!(read(&dir.path().join("tsconfig.json")), "mine");
    assert!(!dir.path().join("video.tsx").exists());
}

#[test]
fn the_types_declare_the_ui_sets_the_binary_links() {
    let dir = tempfile::tempdir().expect("a directory");
    let extensions = Extensions::default().with_ui_set(__nsh_native_module());

    refresh_types(dir.path(), &extensions).expect("writes the types");

    assert!(read(&dir.path().join(".supermotion/types/probe/native.d.ts")).contains("Probe"));
}

#[test]
fn init_types_says_when_the_tsconfig_does_not_use_the_types() {
    let dir = tempfile::tempdir().expect("a directory");
    let own = dir.path().join("tsconfig.json");
    std::fs::write(&own, r#"{ "extends": "./.nsh/tsconfig.json" }"#).expect("writes");

    let output = supermotion(&["init", "--types"], dir.path());

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("tsconfig.json does not extend ./.supermotion/tsconfig.json"), "{stderr}");
    assert_eq!(read(&own), r#"{ "extends": "./.nsh/tsconfig.json" }"#);

    std::fs::write(&own, r#"{ "extends": ["./.nsh/tsconfig.json", "./.supermotion/tsconfig.json"] }"#).expect("writes");
    let output = supermotion(&["init", "--types"], dir.path());

    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
}

#[test]
fn init_types_ignores_what_it_generates_in_a_folder_init_did_not_scaffold() {
    let dir = tempfile::tempdir().expect("a directory");
    init(&["init", "--types"], dir.path());

    assert_eq!(read(&dir.path().join(".supermotion/.gitignore")), "*\n");
}
