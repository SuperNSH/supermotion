use std::{
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};

use nsh_core::{ApproxTextEngine, Points, Size};
use supermotion::{
    Driver, Extensions, FrameBound, FrameRange, FrameSpan, FramesJob, RenderJob, StillJob, compile, compositions_with,
    render, render_frames, render_still,
};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/timing").join(name)
}

fn tone() -> String {
    concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/showcase/assets/tone.wav").to_owned()
}

#[derive(Debug)]
struct Picture {
    width: usize,
    pixels: Vec<u8>,
}

impl Picture {
    fn pixel(&self, x: usize, y: usize) -> [u8; 3] {
        let at = (y * self.width + x) * 4;
        [self.pixels[at], self.pixels[at + 1], self.pixels[at + 2]]
    }

    fn row_count(&self, y: usize, matches: impl Fn([u8; 3]) -> bool) -> usize {
        (0..self.width).filter(|&x| matches(self.pixel(x, y))).count()
    }
}

fn red(pixel: [u8; 3]) -> bool {
    pixel[0] > 200 && pixel[1] < 60 && pixel[2] < 60
}

fn green(pixel: [u8; 3]) -> bool {
    pixel[1] > 200 && pixel[0] < 60 && pixel[2] < 60
}

fn blue(pixel: [u8; 3]) -> bool {
    pixel[2] > 200 && pixel[0] < 60 && pixel[1] < 60
}

fn still(entry: &str, frame: u32, props: Option<serde_json::Value>) -> Result<Picture, supermotion::Error> {
    still_in(entry, None, frame, props)
}

fn still_in(
    entry: &str,
    composition: Option<&str>,
    frame: u32,
    props: Option<serde_json::Value>,
) -> Result<Picture, supermotion::Error> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let out = dir.path().join("still.png");
    let mut job = StillJob::new(fixture(entry), &out);
    job.composition = composition.map(str::to_owned);
    job.frame = frame;
    job.props = props;
    let summary = render_still(&job)?;
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&out).expect("the still")));
    let mut reader = decoder.read_info().expect("a PNG");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a size")];
    reader.next_frame(&mut pixels).expect("pixels");
    Ok(Picture { width: summary.width as usize, pixels })
}

fn nested(kind: &str, first: u32, last: u32) -> Vec<Vec<u8>> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut job = FramesJob::new(fixture("nested.tsx"), dir.path().join("frames"));
    job.frames = Some(FrameRange::new(first, last).expect("a range").into());
    job.props = Some(serde_json::json!({ "kind": kind }));
    render_frames(&job, |_| {}).unwrap_or_else(|error| panic!("{kind}: {error}"));
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir.path().join("frames"))
        .expect("the frames")
        .map(|entry| entry.expect("an entry").path())
        .collect();
    files.sort();
    files.iter().map(|path| std::fs::read(path).expect("a frame")).collect()
}

fn red_bar(png: &[u8]) -> usize {
    let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().expect("a PNG");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a size")];
    let info = reader.next_frame(&mut pixels).expect("pixels");
    Picture { width: info.width as usize, pixels }.row_count(50, red)
}

fn near(actual: usize, expected: usize) {
    assert!(actual.abs_diff(expected) <= 1, "{actual} pixels, expected {expected}");
}

#[test]
fn a_sequence_plays_at_its_rate_from_its_trim_and_nests() {
    let before = still("sequence.tsx", 9, None).expect("renders");
    assert_eq!(before.row_count(20, red) + before.row_count(80, green), 0, "nothing shows before the sequence");
    let first = still("sequence.tsx", 10, None).expect("renders");
    near(first.row_count(20, red), 60);
    near(first.row_count(80, green), 26);
    let later = still("sequence.tsx", 20, None).expect("renders");
    near(later.row_count(20, red), 100);
    near(later.row_count(80, green), 46);
}

#[test]
fn the_composition_lists_the_size_and_length_its_metadata_resolves_to() {
    let listed = compositions_with(&fixture("resolve.tsx"), &Extensions::default()).expect("lists");
    let meta = listed.iter().find(|meta| meta.id == "resolved").expect("the composition");
    assert_eq!((meta.duration_in_frames, meta.width, meta.height), (120, 480, 180));
}

#[test]
fn metadata_reads_media_and_its_props_come_after_the_renderer_props() {
    let props = serde_json::json!({ "src": tone(), "tone": "#00ff00" });
    let picture = still("metadata.tsx", 0, Some(props)).expect("renders");
    assert_eq!(picture.width, 480, "the metadata sets the size before the first frame");
    assert_eq!(picture.row_count(10, blue), 480, "metadata props win over --props, which win over the defaults");
}

#[test]
fn the_frame_count_follows_the_length_the_media_measures() {
    let expected = (nsh_media::media_info(tone()).expect("probes").duration * 30.0).round() as u32;
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut job = FramesJob::new(fixture("metadata.tsx"), dir.path().join("frames"));
    job.props = Some(serde_json::json!({ "src": tone() }));
    let summary = render_frames(&job, |_| {}).expect("renders");
    assert_eq!(summary.frames, expected);
}

#[test]
fn a_rejected_metadata_fails_the_render_naming_the_composition() {
    let error = still("metadata-fail.tsx", 0, None).expect_err("the metadata throws");
    assert_eq!(error.code(), "ERR_MOTION_METADATA");
    assert!(error.to_string().contains("broken"), "{error}");
}

#[test]
fn a_delay_render_past_the_timeout_fails_the_render() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut job = StillJob::new(fixture("hold.tsx"), dir.path().join("hold.png"));
    job.delay_timeout = Duration::from_millis(500);
    let started = Instant::now();
    let error = render_still(&job).expect_err("the handle is never released");
    assert_eq!(error.code(), "ERR_MOTION_DELAY_RENDER");
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn frame_spans_in_seconds_and_percent_select_their_frames() {
    let count = |span: &str| -> u32 {
        let dir = tempfile::tempdir().expect("a temp dir");
        let mut job = FramesJob::new(fixture("sequence.tsx"), dir.path().join("frames"));
        job.frames = Some(span.parse().expect("a span"));
        render_frames(&job, |_| {}).expect("renders").frames
    };
    assert_eq!(count("1.5s..4s"), 76);
    assert_eq!(count("10%..50%"), 61);
    assert_eq!(count("..end"), 150);
    assert_eq!(count("140.."), 10);
}

#[test]
fn the_frame_grammar_reads_every_form_and_rejects_the_rest() {
    let parse = |text: &str| text.parse::<FrameSpan>();
    assert_eq!(parse(" 30 - 59 "), parse("30-59"), "whitespace around the numbers is ignored");
    assert_eq!(parse("30-59"), Ok(FrameSpan { start: Some(FrameBound::Frame(30)), end: Some(FrameBound::Frame(59)) }));
    assert_eq!(
        parse("1.5s..4s"),
        Ok(FrameSpan { start: Some(FrameBound::Seconds(1.5)), end: Some(FrameBound::Seconds(4.0)) })
    );
    assert_eq!(
        parse("10%..50%"),
        Ok(FrameSpan { start: Some(FrameBound::Percent(10.0)), end: Some(FrameBound::Percent(50.0)) })
    );
    assert_eq!(parse("90.."), Ok(FrameSpan { start: Some(FrameBound::Frame(90)), end: None }));
    assert_eq!(parse("..end"), Ok(FrameSpan { start: None, end: Some(FrameBound::End) }));
    for bad in ["", "30", "abc", "1.5x..2", "-5", "3s-4", "150%..", "-2s..4", "59-30", "9..3"] {
        assert!(parse(bad).is_err(), "{bad:?} is not a frame range");
    }
}

#[test]
fn a_video_render_resolves_the_metadata_in_both_passes() {
    let have_ffmpeg =
        Command::new(nsh_media::ffmpeg_binary()).arg("-version").output().is_ok_and(|output| output.status.success());
    if !have_ffmpeg {
        eprintln!("skipping: ffmpeg is not available");
        return;
    }
    let expected = (nsh_media::media_info(tone()).expect("probes").duration * 30.0).round() as u32;
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut job = RenderJob::new(fixture("metadata.tsx"), dir.path().join("out.mp4"));
    job.props = Some(serde_json::json!({ "src": tone() }));
    let summary = render(&job, |_| {}).expect("renders");
    assert_eq!(summary.frames, expected);
}

#[test]
fn seconds_takes_the_frame_rate_of_the_composition_it_renders_in() {
    let listed = compositions_with(&fixture("rates.tsx"), &Extensions::default()).expect("lists");
    let length = |id: &str| listed.iter().find(|meta| meta.id == id).expect("the composition").duration_in_frames;
    assert_eq!((length("slow"), length("fast")), (60, 120));
    let slow = still_in("rates.tsx", Some("slow"), 0, None).expect("renders");
    near(slow.row_count(20, red), 30);
    let fast = still_in("rates.tsx", Some("fast"), 0, None).expect("renders");
    near(fast.row_count(20, red), 60);
}

#[test]
fn seconds_outside_a_composition_needs_its_frame_rate() {
    let error = compositions_with(&fixture("seconds-bare.tsx"), &Extensions::default()).expect_err("no frame rate");
    assert!(error.to_string().contains("seconds(2)"), "{error}");
}

fn started(name: &str) -> Driver<ApproxTextEngine> {
    let bundle = compile(&fixture(name)).expect("compiles");
    Driver::start(&bundle, Size::new(Points(320.0), Points(180.0)), 1.0, ApproxTextEngine).expect("starts")
}

#[test]
fn a_sound_in_a_trimmed_sequence_starts_its_trim_into_the_clip() {
    let mut driver = started("audio-trim.tsx");
    driver.set_props(serde_json::json!({ "src": tone() })).expect("sets props");
    driver.select(None).expect("selects");
    driver.step(0).expect("steps");
    let clips = driver.audio_clips();
    assert_eq!(clips.len(), 1, "{clips:?}");
    assert_eq!((clips[0].start_s, clips[0].trim_start_s), (0.0, 0.5));
}

#[test]
fn a_video_sound_starts_its_trim_at_the_video_rate() {
    let mut driver = started("video-rate.tsx");
    driver.select(None).expect("a sequence rate of 2 and a video rate of 0.5 net to 1");
    driver.step(0).expect("steps");
    let clips = driver.audio_clips();
    assert_eq!(clips.len(), 1, "{clips:?}");
    assert!(clips[0].from_video);
    assert_eq!(clips[0].trim_start_s, 0.5, "30 sequence frames at the video's 0.5x rate");
}

#[test]
fn a_video_sound_whose_nested_rates_multiply_to_one_plays() {
    let mut driver = started("video-tolerance.tsx");
    driver.select(None).expect("selects");
    driver.step(0).expect("steps");
    let clips = driver.audio_clips();
    assert_eq!(clips.len(), 1, "{clips:?}");
    assert_eq!(clips[0].trim_start_s, 0.0);
}

#[test]
fn a_sound_whose_nested_rates_multiply_to_one_plays() {
    let mut driver = started("audio-rate.tsx");
    driver.set_props(serde_json::json!({ "src": tone() })).expect("sets props");
    driver.select(None).expect("selects");
    driver.step(0).expect("steps");
    assert_eq!(driver.audio_clips().len(), 1);
}

#[test]
fn a_sound_in_a_retimed_sequence_plays_at_the_sequence_rate() {
    let mut driver = started("audio-retimed.tsx");
    driver.set_props(serde_json::json!({ "src": tone() })).expect("sets props");
    driver.select(None).expect("selects");
    driver.step(0).expect("steps");
    let clips = driver.audio_clips();
    assert_eq!(clips.len(), 1, "{clips:?}");
    assert_eq!((clips[0].start_s, clips[0].trim_start_s, clips[0].playback_rate), (0.0, 1.0, 1.5));
}

#[test]
fn a_sound_whose_rate_times_the_sequence_rate_passes_a_hundred_is_refused() {
    let mut driver = started("audio-too-fast.tsx");
    driver.set_props(serde_json::json!({ "src": tone() })).expect("sets props");
    let error = driver.select(None).and_then(|_| driver.step(0)).expect_err("120 times is out of range");
    assert!(error.to_string().contains("0.01 to 100"), "{error}");
}

#[test]
fn a_video_playback_rate_function_plays_no_sound_unless_muted_is_set() {
    let mut driver = started("video-function-rate.tsx");
    let error = driver.select(None).and_then(|_| driver.step(0)).expect_err("a function rate has no sound");
    assert!(error.to_string().contains("set muted"), "{error}");
}

#[test]
fn a_window_in_a_rate_sequence_switches_at_its_own_frame() {
    let before = still("window-rate.tsx", 14, None).expect("renders");
    assert_eq!(before.row_count(20, red), before.width);
    let after = still("window-rate.tsx", 15, None).expect("renders");
    assert_eq!(after.row_count(20, green), after.width);
}

#[test]
fn a_sound_that_starts_before_the_composition_is_refused() {
    let mut driver = started("audio-nested-trim.tsx");
    driver.set_props(serde_json::json!({ "src": tone() })).expect("sets props");
    let error = driver.select(None).and_then(|_| driver.step(0)).expect_err("the clip starts at frame -30");
    assert!(error.to_string().contains("before the composition's first frame"), "{error}");
}

#[test]
fn a_lone_child_of_a_sequence_that_shows_later_is_drawn_and_goes_on_time() {
    let bar = |shown: std::ops::Range<usize>, from: usize| -> Vec<usize> {
        (0..24).map(|frame| if shown.contains(&frame) { (10 + (frame - from) * 10).min(160) } else { 0 }).collect()
    };
    let expected = bar(7..12, 7);
    let conditions = bar(7..12, 4);
    let growing = bar(4..24, 4);
    for (kind, expected) in [
        ("sequence", &expected),
        ("component", &expected),
        ("bare", &expected),
        ("premounted", &expected),
        ("bounded", &expected),
        ("deep", &expected),
        ("themed", &expected),
        ("series", &expected),
        ("loop", &expected),
        ("if", &conditions),
        ("each", &conditions),
        ("function", &conditions),
        ("function-child", &expected),
        ("function-child-no-frame", &expected),
        ("function-child-no-frame-bare", &expected),
        ("function-child-reads-frame", &growing),
    ] {
        let whole = nested(kind, 0, 23);
        let widths: Vec<usize> = whole.iter().map(|png| red_bar(png)).collect();
        assert_eq!(&widths, expected, "{kind}: the bar's width on every frame");
        for first in [5, 9, 13] {
            assert!(
                nested(kind, first, 23) == whole[first as usize..],
                "{kind}: frames {first}-23 differ from the whole render"
            );
        }
    }
}

#[test]
fn a_formula_alone_in_a_sequence_is_drawn_from_its_first_frame() {
    for kind in ["tex", "tex-write", "tex-morph"] {
        let whole = nested(kind, 0, 11);
        let blank = &whole[0];
        let shown: Vec<usize> = (0..12).filter(|&frame| whole[frame] != *blank).collect();
        let first = if kind == "tex-write" { 5 } else { 4 };
        assert_eq!(shown, (first..12).collect::<Vec<_>>(), "{kind}: the frames that show the formula");
        assert!(nested(kind, 6, 11) == whole[6..], "{kind}: frames 6-11 differ from the whole render");
    }
}

#[test]
fn a_sound_that_starts_before_the_sequence_around_it_shows_is_refused() {
    let clips = |kind: &str| {
        let mut driver = started("audio-before-trim.tsx");
        driver.set_props(serde_json::json!({ "kind": kind })).expect("sets props");
        driver.select(None)?;
        for frame in 0..=20 {
            driver.step(frame)?;
        }
        Ok::<Vec<f64>, supermotion::Error>(driver.audio_clips().iter().map(|clip| clip.start_s * 30.0).collect())
    };
    for kind in ["below-trim", "below-zero", "deeper", "frozen", "trail", "transitions", "video"] {
        let error = clips(kind).expect_err(kind);
        assert_eq!(error.code(), "ERR_MOTION_ENGINE", "{kind}");
        assert!(error.to_string().contains("before the <Sequence> around it shows, at frame 10"), "{kind}: {error}");
    }
    for (kind, starts) in [
        ("at-trim", vec![10.0]),
        ("after-trim", vec![13.0]),
        ("lagging-trail", vec![10.0]),
        ("motion-blur", vec![9.75, 10.25]),
        ("muted-video", vec![]),
        ("fast-trim", vec![10.0]),
    ] {
        assert_eq!(clips(kind).expect(kind), starts, "{kind}: the frames the sounds start at");
    }
}

#[test]
fn a_prop_that_breaks_the_metadata_is_named_by_the_schema() {
    let error = |props: serde_json::Value| {
        let error = still("metadata-schema.tsx", 0, Some(props)).expect_err("a prop is wrong");
        assert_eq!(error.code(), "ERR_MOTION_METADATA");
        error.to_string()
    };
    let text = error(serde_json::json!({ "hold": "x" }));
    assert!(text.contains("props.hold must be a finite number, got \"x\""), "{text}");
    assert!(text.contains("durationInFrames NaN"), "{text}");
    let text = error(serde_json::json!({ "mode": "throw" }));
    assert!(text.contains("the rows did not load"), "{text}");
    assert!(!text.contains("props.rows"), "a prop only the metadata gives is not blamed: {text}");
}

#[test]
fn the_metadata_sees_the_defaults_of_the_schema() {
    let listed = compositions_with(&fixture("metadata-defaults.tsx"), &Extensions::default()).expect("lists");
    assert_eq!((listed[0].duration_in_frames, listed[0].width, listed[0].height), (14, 400, 80));
    let props = serde_json::json!({ "hold": null, "rows": "rows.csv" });
    let picture = still("metadata-defaults.tsx", 13, Some(props)).expect("the metadata replaces the wrong value");
    near(picture.row_count(20, red), 30);
}

#[test]
fn a_required_prop_may_come_from_the_metadata() {
    let picture = still("metadata-schema.tsx", 0, None).expect("renders");
    near(picture.row_count(20, red), 30);
}
