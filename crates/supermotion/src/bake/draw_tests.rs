use std::path::PathBuf;

use nsh_media::{Backend, Hardware};

use crate::{FrameRange, FrameSpan, MotionBlur, RenderJob, Renderer, Segments, render};

fn hashes(id: &str, change: impl FnOnce(&mut RenderJob)) -> Vec<String> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bake/draw.tsx");
    let list = dir.path().join("hashes.txt");
    let mut job = RenderJob::new(fixture, dir.path().join("out.mp4"));
    job.composition = Some(id.to_owned());
    job.hardware = Hardware::Software;
    job.backend = Backend::Ffmpeg;
    job.renderer = Renderer::Cpu;
    job.frame_hashes = Some(list.clone());
    change(&mut job);
    render(&job, |_| {}).expect("renders");
    std::fs::read_to_string(list).expect("hashes").lines().map(str::to_owned).collect()
}

fn renderers() -> Vec<Renderer> {
    let ready = nsh_render::SharedGpuContext::get().and_then(|shared| shared.ganesh_available());
    let required = std::env::var_os("NSH_REQUIRE_GPU").is_some_and(|value| !value.is_empty());
    assert!(ready.is_ok() || !required, "NSH_REQUIRE_GPU is set, and this machine has no GPU renderer: {ready:?}");
    if ready.is_ok() { vec![Renderer::Cpu, Renderer::Gpu] } else { vec![Renderer::Cpu] }
}

fn range(start: u32, end: u32) -> Option<FrameSpan> {
    Some(FrameRange::new(start, end).expect("a range").into())
}

#[test]
fn a_render_from_a_bake_matches_the_matrices_written_by_hand_on_cpu_and_gpu() {
    for renderer in renderers() {
        let draw = |id| {
            hashes(id, |job| {
                job.renderer = renderer;
                job.frames = range(0, 40);
            })
        };
        let baked = draw("baked");
        assert_eq!(baked.len(), 41);
        assert_ne!(baked[0], baked[40], "the boxes move");
        assert_eq!(baked, draw("written"), "{renderer:?}");
    }
}

#[test]
fn a_view_placed_from_a_track_matches_one_placed_by_hand() {
    let draw = |id, workers| hashes(id, |job| job.concurrency = Some(workers));
    let placed = draw("placed", 1);
    assert_ne!(placed[0], placed[40], "the dots move");
    assert_eq!(placed, draw("placed-written", 1));
    assert_eq!(draw("placed", 8), placed, "8 workers");
    assert_eq!(hashes("placed", |job| job.frames = range(60, 90)), placed[60..=90], "a range");
}

#[test]
fn baked_points_and_triangles_draw_like_the_same_ones_written_by_hand_on_cpu_and_gpu() {
    for renderer in renderers() {
        let draw = |id, workers| {
            hashes(id, |job| {
                job.renderer = renderer;
                job.concurrency = Some(workers);
                job.frames = range(0, 40);
            })
        };
        let sheet = draw("sheet", 1);
        assert_ne!(sheet[0], sheet[40], "the corner moves and the sheet tears");
        assert_eq!(sheet, draw("sheet-written", 1), "{renderer:?}");
        assert_eq!(draw("sheet", 8), sheet, "8 workers, {renderer:?}");
    }
}

#[test]
fn a_3d_track_read_as_the_wrong_thing_says_what_it_holds() {
    for (id, message) in [
        ("poses-as-points", r#"Points3D: track "lines" holds poses, not points"#),
        ("points-as-triangles", r#"CustomMesh3D: track "sheet" holds points, not indices"#),
    ] {
        let dir = tempfile::tempdir().expect("a temp dir");
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bake/declare.tsx");
        let mut job = RenderJob::new(fixture, dir.path().join("out.mp4"));
        job.composition = Some(id.to_owned());
        job.hardware = Hardware::Software;
        job.backend = Backend::Ffmpeg;
        job.renderer = Renderer::Cpu;
        let error = render(&job, |_| {}).expect_err(id).to_string();
        assert!(error.contains(message), "{id}: {error}");
    }
}

#[test]
fn baked_frames_do_not_depend_on_workers_ranges_or_segments() {
    let draw = |workers: usize, change: &dyn Fn(&mut RenderJob)| {
        hashes("baked", |job| {
            job.concurrency = Some(workers);
            change(job);
        })
    };
    let whole = draw(1, &|_| {});
    assert_eq!(whole.len(), 140);
    assert_eq!(draw(8, &|_| {}), whole, "8 workers");
    assert_eq!(draw(8, &|job| job.frames = range(100, 130)), whole[100..=130], "a range");
    assert_eq!(draw(3, &|job| job.segments = Segments::Count(3)), whole, "segments");
}

#[test]
fn motion_blur_over_a_bake_is_the_same_from_any_worker_count() {
    let draw = |id, workers| {
        hashes(id, |job| {
            job.concurrency = Some(workers);
            job.frames = range(10, 25);
            job.motion_blur = Some(MotionBlur::new(8, 180.0).expect("a blur"));
        })
    };
    let one = draw("baked", 1);
    assert_eq!(draw("baked", 8), one);
    assert_eq!(draw("written", 8), one, "sub-frames are blended");
}
