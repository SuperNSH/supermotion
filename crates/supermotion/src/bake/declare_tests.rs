use std::path::{Path, PathBuf};

use nsh_core::{ApproxTextEngine, MountItem, Points, Size};
use serde_json::{Value, json};

use super::lines;
use crate::{Driver, compile};

fn run(id: &str, props: Option<Value>) -> Result<String, String> {
    run_in(tempfile::tempdir().expect("a temp dir").path(), id, props)
}

fn run_in(cache: &Path, id: &str, props: Option<Value>) -> Result<String, String> {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bake/declare.tsx");
    let bundle = compile(&fixture).expect("compiles");
    let viewport = Size::new(Points(640.0), Points(360.0));
    let mut driver = Driver::start(&bundle, viewport, 1.0, ApproxTextEngine).expect("starts");
    driver.set_bake_cache(cache);
    if let Some(props) = props {
        driver.set_props(props).expect("props");
    }
    driver.select(Some(id)).map_err(|error| error.to_string())?;
    let output = driver.step(0).map_err(|error| error.to_string())?;
    Ok(output
        .batches
        .iter()
        .flat_map(|batch| &batch.items)
        .filter_map(|item| match item {
            MountItem::Text { text, .. } => Some(text.text.clone()),
            _ => None,
        })
        .collect())
}

fn shown(id: &str, props: Option<Value>) -> Value {
    serde_json::from_str(&run(id, props).expect("draws")).expect("JSON text")
}

fn end(frame: u32) -> Value {
    json!({ "frame": frame, "sub": 0, "kind": "end", "a": null, "b": null, "strength": 1, "position": [0, 0, 0] })
}

#[test]
fn events_and_tracks_are_there_at_frame_0() {
    let mut event = end(3);
    event["a"] = json!("640 360 30 4");
    assert_eq!(
        shown("function", None),
        json!({ "ready": true, "frames": 4, "count": 3, "names": [], "events": [event], "ends": 1, "hits": 0 })
    );
}

fn rows(id: &str) -> Result<Value, String> {
    let shown = run_in(crate::remote::current().cache(), id, None)?;
    Ok(serde_json::from_str(&shown).expect("JSON text"))
}

#[test]
fn a_track_reads_as_one_row_per_item_blended_and_held_at_the_ends() {
    let row = |x: &str, y: u8| format!("[{x},{y},0,0,0,0,1]");
    let one = |x| format!("[{},null]", row(x, 0));
    let both = |x| format!("[{},{}]", row(x, 0), row(x, 1));
    let want = [one("0"), one("0"), one("1.5"), both("2"), both("3"), both("3")].join(",");
    let shown = run_in(crate::remote::current().cache(), "rows", None).expect("draws");
    assert_eq!(shown, format!("[{want}]"));
}

#[test]
fn a_flat_scene_reads_as_pixels_and_degrees() {
    let rows = rows("flat-rows").expect("draws");
    for at in 0..6 {
        for (column, want) in [100.0, 50.0, 30.0].into_iter().enumerate() {
            let got = rows[at][0][column].as_f64().expect("a number");
            assert!((got - want).abs() < 1e-4, "row {at}: {}", rows[at]);
        }
    }
}

#[test]
fn a_track_too_large_to_hand_to_js_says_so() {
    let error = rows("too-long").expect_err("refused");
    assert!(
        error.contains(
            r#"track "lines" holds 1400000 numbers; useTrack reads at most 1000000: lower the count or the duration"#
        ),
        "{error}"
    );
}

#[test]
fn use_track_refuses_a_track_of_triangles() {
    let error = rows("triangles-as-rows").expect_err("refused");
    assert!(error.contains(r#"track "mesh" holds indices data; useTrack reads poses, points and numbers"#), "{error}");
}

#[test]
fn the_specs_see_the_resolved_props() {
    assert_eq!(shown("function", Some(json!({ "count": 5 })))["count"], 5);
    assert_eq!(shown("object", None)["count"], 2);
}

#[test]
fn a_calculated_composition_bakes_its_resolved_length() {
    let shown = shown("calculated", None);
    assert_eq!((&shown["frames"], &shown["events"]), (&json!(7), &json!([end(6)])));
}

#[test]
fn two_engines_solve_once() {
    let cache = tempfile::tempdir().expect("a temp dir");
    assert_eq!(run_in(cache.path(), "shared", None).expect("draws"), "1");
    assert_eq!(run_in(cache.path(), "shared", None).expect("draws"), "1");
    assert_eq!(lines::runs("shared"), 1);
}

#[test]
fn js_gets_the_first_20000_events() {
    assert_eq!(run("many-events", None).expect("draws"), "20000");
}

#[test]
fn a_bake_that_cannot_be_declared_says_why() {
    for (id, message) in [
        ("unknown-name", r#"useBake: no bake named "pil"; this composition declares "pile""#),
        ("no-bakes", r#"useBake: no bake named "pil"; this composition declares none"#),
        ("not-finite", r#"bake "pile": gravity[1] is NaN; a bake takes finite numbers only"#),
        ("function-inside", r#"bake "pile": each is a function; a bake takes plain data only"#),
        ("not-plain", r#"bake "pile": at is not plain data"#),
        ("too-many", "17 bakes: a composition takes 16"),
        ("too-big", r#"bake "pile": its spec is 17 MiB, over the 16 MiB limit"#),
        ("throws", r#"bakes of "throws" failed: no shapes"#),
    ] {
        let error = run(id, None).expect_err(id);
        assert!(error.contains(message), "{id}: {error}");
    }
}
