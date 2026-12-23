use std::path::{Path, PathBuf};

use supermotion::{FrameRange, FramesJob, RenderJob, Renderer, render, render_frames};

const CASES: [&str; 15] = [
    "centre",
    "right",
    "centre-wrapped",
    "justified",
    "spaced",
    "right-to-left",
    "moving",
    "fixed-height",
    "cut-by-height",
    "two-lines",
    "inline",
    "columns",
    "middle",
    "cues",
    "motion",
];
const ALONE: [u32; 3] = [31, 47, 58];
const STALE_BREAKS: [&str; 2] = ["fixed-height", "cut-by-height"];

fn frames_of(case: &str, out: &Path, (from, to): (u32, u32), scale: f32, workers: usize) -> Vec<Vec<u8>> {
    let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/text/fractional.tsx");
    let mut job = FramesJob::new(entry, out);
    job.composition = Some(case.to_owned());
    job.frames = Some(FrameRange::new(from, to).expect("a range").into());
    job.scale = scale;
    job.renderer = Renderer::Cpu;
    job.concurrency = Some(workers);
    render_frames(&job, |_| {}).unwrap_or_else(|error| panic!("{case}: {error}"));
    (from..=to).map(|frame| std::fs::read(out.join(format!("frame-{frame:05}.png"))).expect("the PNG")).collect()
}

fn differing(run: &[Vec<u8>], other: &[Vec<u8>], from: u32) -> Vec<u32> {
    (from..).zip(other).filter(|(frame, picture)| run[*frame as usize] != **picture).map(|(frame, _)| frame).collect()
}

fn misplaced(case: &str, dir: &Path, scale: f32) -> Option<String> {
    let at = |name: &str| dir.join(format!("{case}-{scale}-{name}"));
    let run = frames_of(case, &at("run"), (0, 60), scale, 4);
    let late = differing(&run, &frames_of(case, &at("late"), (45, 60), scale, 1), 45);
    let mut alone = ALONE.to_vec();
    alone.retain(|frame| run[*frame as usize] != frames_of(case, &at("alone"), (*frame, *frame), scale, 1)[0]);
    (!late.is_empty() || !alone.is_empty())
        .then(|| format!("{case} at scale {scale}: from frame 45 {late:?}, alone {alone:?}"))
}

#[test]
fn text_in_a_box_of_fractional_width_does_not_depend_on_the_first_frame() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let dir = dir.path();
    let wrong: Vec<String> = std::thread::scope(|scope| {
        let cases = CASES.map(|case| scope.spawn(move || [1.0, 2.0].map(|scale| misplaced(case, dir, scale))));
        cases.into_iter().flat_map(|case| case.join().expect("the case renders")).flatten().collect()
    });
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn hashes_of(case: &str, dir: &Path, (from, to): (u32, u32)) -> Vec<String> {
    let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/text/fractional.tsx");
    let hashes = dir.join(format!("{case}-{from}.txt"));
    let mut job = RenderJob::new(entry, dir.join("unwritten.mp4"));
    job.composition = Some(case.to_owned());
    job.frames = Some(FrameRange::new(from, to).expect("a range").into());
    job.renderer = Renderer::Cpu;
    job.null_encoder = true;
    job.frame_hashes = Some(hashes.clone());
    render(&job, |_| {}).unwrap_or_else(|error| panic!("{case}: {error}"));
    std::fs::read_to_string(hashes).expect("the hashes").lines().map(str::to_owned).collect()
}

#[test]
fn a_video_repeats_a_picture_only_when_its_text_has_not_moved() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for case in ["centre", "right", "cues"] {
        let run = hashes_of(case, dir.path(), (0, 60));
        for from in [31, 45] {
            assert_eq!(run[from as usize..], hashes_of(case, dir.path(), (from, 60)), "{case} from frame {from}");
        }
    }
}

#[test]
fn the_line_breaks_of_a_text_are_those_of_the_frame_shown() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for case in STALE_BREAKS {
        let run = frames_of(case, &dir.path().join(format!("{case}-run")), (0, 399), 1.0, 4);
        let changed: Vec<u32> = (1..400).filter(|frame| run[*frame as usize] != run[*frame as usize - 1]).collect();
        let stale: Vec<u32> = changed
            .iter()
            .flat_map(|frame| [frame - 1, *frame])
            .filter(|frame| {
                let out = dir.path().join(format!("{case}-{frame}"));
                run[*frame as usize] != frames_of(case, &out, (*frame, *frame), 1.0, 1)[0]
            })
            .collect();
        assert!(stale.is_empty(), "{case}: frames {stale:?} show the lines of an earlier frame");
    }
}
