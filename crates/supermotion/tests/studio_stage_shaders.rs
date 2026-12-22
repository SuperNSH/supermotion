use std::path::PathBuf;

use nsh_render::Gpu;
use supermotion::{StillJob, render_still};

fn have_gpu() -> bool {
    let available = Gpu::lazy().available();
    let required = std::env::var_os("NSH_REQUIRE_GPU").is_some_and(|value| !value.is_empty());
    assert!(available || !required, "NSH_REQUIRE_GPU is set, and this machine has no GPU adapter");
    if !available {
        eprintln!("skipping: no GPU adapter on this machine");
    }
    available
}

#[test]
fn the_live_stages_shaders_cast_several_shadows_and_keep_the_filter_order() {
    if !have_gpu() {
        return;
    }
    let dir = tempfile::Builder::new().prefix("supermotion-stage-shaders-").tempdir().expect("a temp dir");
    let output = dir.path().join("frame.png");
    let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/studio/stage-shaders.tsx");
    render_still(&StillJob::new(entry, &output)).expect("renders");
    let bytes = std::fs::read(&output).expect("the PNG");
    let mut reader = png::Decoder::new(std::io::Cursor::new(&bytes)).read_info().expect("a PNG header");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a buffer size")];
    let info = reader.next_frame(&mut pixels).expect("the pixels");
    let expected = [
        ("the box", (30, 30), [255, 255, 255]),
        ("the first shadow", (45, 30), [255, 0, 0]),
        ("the second shadow", (30, 50), [0, 0, 255]),
        ("no shadow", (10, 10), [0, 0, 0]),
        ("brightness, then invert", (90, 30), [0, 0, 0]),
        ("invert, then brightness", (150, 30), [255, 255, 255]),
        ("the blur", (210, 30), [255, 255, 255]),
    ];
    for (name, (x, y), color) in expected {
        let start = (y * info.width as usize + x) * info.color_type.samples();
        let near = pixels[start..start + 3].iter().zip(color).all(|(found, wanted)| found.abs_diff(wanted) <= 3);
        assert!(near, "{name} at {x},{y}: {:?}, not {color:?}", &pixels[start..start + 3]);
    }
}
