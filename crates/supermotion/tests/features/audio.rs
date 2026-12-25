use std::{
    path::{Path, PathBuf},
    process::Command,
};

use nsh_core::{ApproxTextEngine, Points, Size};
use nsh_media::{AudioInput, Backend, Compress, Duck, EqBand, EqKind, Hardware, LoopCurve, Reverb, ffmpeg_binary};
use serde_json::json;
use supermotion::{
    AssetResolver, AudioClip, ClipMix, Driver, FrameRange, MixClip, RenderJob, Segments, compile,
    preview::{mix_wav_clips_to_file, parse_wav_pcm16},
    render, render_audio,
};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/audio").join(name)
}

fn driver(name: &str) -> Driver<ApproxTextEngine> {
    let bundle = compile(&fixture(name)).expect("compiles");
    Driver::start(&bundle, Size::new(Points(320.0), Points(180.0)), 1.0, ApproxTextEngine).expect("starts")
}

fn clips_of(name: &str, props: serde_json::Value) -> Vec<AudioClip> {
    let mut driver = driver(name);
    driver.set_props(props).expect("sets props");
    driver.select(None).expect("selects");
    driver.step(0).expect("steps");
    driver.audio_clips()
}

fn error_of(name: &str, props: serde_json::Value) -> String {
    let mut driver = driver(name);
    driver.set_props(props).expect("sets props");
    match driver.select(None) {
        Ok(_) => driver.step(0).expect_err("the element throws").to_string(),
        Err(error) => error.to_string(),
    }
}

fn envelope_gain(points: &[(f64, f64)], time: f64) -> f64 {
    let index = points.iter().rposition(|&(point, _)| point <= time).expect("a point at or before");
    match points.get(index + 1) {
        None => points[index].1,
        Some(&(next_time, next_gain)) => {
            let (point_time, point_gain) = points[index];
            point_gain + (next_gain - point_gain) * (time - point_time) / (next_time - point_time)
        }
    }
}

#[test]
fn a_duck_drops_the_clip_under_its_spans_and_fades_back() {
    let clips = clips_of("duck.tsx", json!({}));
    let envelope = &clips[0].envelope;
    assert!(envelope_gain(envelope, 0.0) > 1.0 - 1e-6, "{envelope:?}");
    assert!((envelope_gain(envelope, 15.0 / 30.0) - 0.2).abs() < 1e-6, "{envelope:?}");
    assert!((envelope_gain(envelope, 8.0 / 30.0) - 0.6).abs() < 0.02, "{envelope:?}");
    assert!((envelope_gain(envelope, 22.0 / 30.0) - 0.6).abs() < 0.02, "{envelope:?}");
}

#[test]
fn a_loop_posts_one_clip_per_pass_from_the_frame_each_pass_starts() {
    let clips = clips_of("loop.tsx", json!({}));
    assert_eq!(clips.len(), 3, "{clips:?}");
    for (pass, clip) in clips.iter().enumerate() {
        let pass = pass as f64;
        assert!((clip.start_s - (pass * 10.0 + 2.0) / 30.0).abs() < 1e-9, "{clip:?}");
        assert!((clip.end_s.expect("an end") - (pass * 10.0 + 10.0) / 30.0).abs() < 1e-9, "{clip:?}");
        assert_eq!(clip.volume, 0.5);
        assert!(!clip.looped && !clip.from_video);
    }
}

#[test]
fn a_seamless_loop_posts_its_sound_once_a_pass_not_once_a_copy() {
    let mut driver = driver("loop-seamless.tsx");
    driver.select(None).expect("selects");
    for frame in 0..30 {
        driver.step(frame).expect("steps");
    }
    let clips = driver.audio_clips();
    let starts: Vec<f64> = clips.iter().map(|clip| (clip.start_s * 30.0).round()).collect();
    assert_eq!(starts, [0.0, 10.0, 20.0], "{clips:?}");
}

#[test]
fn a_loop_without_a_pass_count_plays_until_the_composition_ends() {
    let clips = clips_of("loop-open.tsx", json!({}));
    assert_eq!(clips.len(), 3, "{clips:?}");
    assert_eq!(clips[2].end_s, Some(1.0));
}

fn clips_over(name: &str, frames: u32) -> Vec<AudioClip> {
    let mut driver = driver(name);
    driver.select(None).expect("selects");
    for frame in 0..frames {
        driver.step(frame).expect("steps");
    }
    driver.audio_clips()
}

#[test]
fn a_sequence_in_a_loop_posts_its_window_in_every_pass() {
    let clips = clips_over("loop-sequence.tsx", 90);
    assert_eq!(clips.len(), 3, "{clips:?}");
    for (pass, clip) in clips.iter().enumerate() {
        let pass = pass as f64;
        assert!((clip.start_s - (pass * 30.0 + 10.0) / 30.0).abs() < 1e-9, "{clip:?}");
        assert!((clip.end_s.expect("an end") - (pass * 30.0 + 30.0) / 30.0).abs() < 1e-9, "{clip:?}");
    }
}

#[test]
fn a_sequence_with_a_duration_in_a_loop_plays_its_span_in_every_pass() {
    let clips = clips_over("loop-sequence-duration.tsx", 90);
    assert_eq!(clips.len(), 3, "{clips:?}");
    for (pass, clip) in clips.iter().enumerate() {
        let pass = pass as f64;
        assert!((clip.start_s - (pass * 30.0 + 10.0) / 30.0).abs() < 1e-9, "{clip:?}");
        assert!((clip.end_s.expect("an end") - (pass * 30.0 + 18.0) / 30.0).abs() < 1e-9, "{clip:?}");
    }
}

fn trimmed_loop(kind: &str) -> Result<Vec<AudioClip>, supermotion::Error> {
    let mut driver = driver("loop-trimmed.tsx");
    driver.set_props(json!({ "kind": kind })).expect("sets props");
    driver.select(None)?;
    for frame in 0..30 {
        driver.step(frame)?;
    }
    let mut clips = driver.audio_clips();
    clips.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
    Ok(clips)
}

#[test]
fn a_sound_in_a_loop_follows_the_passes_a_trimmed_sequence_shows() {
    let frames = |seconds: f64| (seconds * 30.0 * 1000.0).round() / 1000.0;
    for (kind, windows) in [
        ("direct", &[(10.0, 11.0, 8.0), (11.0, 20.0, 0.0), (20.0, 29.0, 0.0), (29.0, 30.0, 0.0)][..]),
        ("counted", &[(10.0, 11.0, 8.0), (11.0, 20.0, 0.0)]),
        ("past-a-pass", &[(0.0, 7.0, 2.0), (7.0, 16.0, 0.0), (16.0, 25.0, 0.0), (25.0, 30.0, 0.0)]),
        ("nested", &[(10.0, 11.0, 5.0), (14.0, 20.0, 0.0), (23.0, 29.0, 0.0)]),
        ("short", &[(14.0, 16.0, 0.0), (23.0, 25.0, 0.0)]),
        ("ended", &[(11.0, 20.0, 0.0), (20.0, 29.0, 0.0), (29.0, 30.0, 0.0)]),
        ("frozen", &[(10.0, 11.0, 8.0), (11.0, 20.0, 0.0), (20.0, 29.0, 0.0), (29.0, 30.0, 0.0)]),
        ("fast", &[(10.0, 11.0, 2.0), (14.0, 16.0, 0.0), (19.0, 21.0, 0.0), (24.0, 26.0, 0.0), (29.0, 30.0, 0.0)]),
        ("video", &[(10.0, 11.0, 31.0), (11.0, 20.0, 15.0), (20.0, 29.0, 15.0), (29.0, 30.0, 15.0)]),
    ] {
        let clips = trimmed_loop(kind).unwrap_or_else(|error| panic!("{kind}: {error}"));
        let posted: Vec<(f64, f64, f64)> = clips
            .iter()
            .map(|clip| (frames(clip.start_s), frames(clip.end_s.expect("an end")), frames(clip.trim_start_s)))
            .collect();
        assert_eq!(posted, windows, "{kind}: the start, end and trim of each clip, in frames");
    }
}

#[test]
fn a_volume_curve_goes_on_in_the_pass_a_trim_cuts() {
    let clips = trimmed_loop("curve").expect("steps");
    let gain_at = |clip: &AudioClip, frame: f64| envelope_gain(&clip.envelope, frame / 30.0);
    assert!((gain_at(&clips[0], 0.0) - 4.0 / 9.0).abs() < 0.01, "{:?}", clips[0].envelope);
    assert!((gain_at(&clips[1], 0.0)).abs() < 0.01, "{:?}", clips[1].envelope);
}

#[test]
fn a_sound_that_starts_before_its_pass_of_a_loop_is_refused() {
    let error = trimmed_loop("early").expect_err("the sound starts two frames before the pass");
    assert!(error.to_string().contains("before the <Sequence> around it shows"), "{error}");
}

#[test]
fn a_loop_posts_only_the_passes_the_composition_fits_whatever_its_times() {
    let clips = clips_of("loop-many-passes.tsx", json!({}));
    assert_eq!(clips.len(), 100, "{clips:?}");
}

#[test]
fn a_loop_of_more_than_a_thousand_passes_is_refused_with_its_count() {
    let text = error_of("loop-cap.tsx", json!({}));
    assert!(text.contains("2000") && text.contains("1000"), "{text}");
}

#[test]
fn a_loop_refuses_a_sound_that_starts_after_its_pass_and_names_the_element() {
    let text = error_of("loop-late-sound.tsx", json!({}));
    assert!(text.contains("<Audio>") && text.contains("35") && text.contains("30"), "{text}");
}

#[test]
fn a_fade_out_on_a_looped_clip_with_a_trim_ends_at_the_end_of_the_window() {
    let clips = clips_of("fade-out-loop.tsx", json!({}));
    assert_eq!(clips.len(), 1, "{clips:?}");
    let clip = &clips[0];
    assert!(clip.looped, "{clip:?}");
    assert!(envelope_gain(&clip.envelope, 1.5) > 1.0 - 1e-6, "{:?}", clip.envelope);
    assert!(envelope_gain(&clip.envelope, 2.9) < 0.5, "{:?}", clip.envelope);
    assert!(envelope_gain(&clip.envelope, 2.99) < 0.05, "{:?}", clip.envelope);
}

#[test]
fn a_crossfade_fades_the_outgoing_clip_out_and_the_incoming_one_in_with_equal_power() {
    let clips = clips_of("crossfade.tsx", json!({}));
    assert_eq!(clips.len(), 2, "{clips:?}");
    let (outgoing, incoming) = (&clips[0], &clips[1]);
    let middle = std::f64::consts::FRAC_1_SQRT_2;
    assert!(envelope_gain(&outgoing.envelope, 5.0 / 30.0) > 1.0 - 1e-6, "{:?}", outgoing.envelope);
    assert!((envelope_gain(&outgoing.envelope, 20.0 / 30.0) - middle).abs() < 0.02, "{:?}", outgoing.envelope);
    assert!(envelope_gain(&outgoing.envelope, 30.0 / 30.0) < 1e-6, "{:?}", outgoing.envelope);
    assert!(envelope_gain(&incoming.envelope, 5.0 / 30.0) < 1e-6, "{:?}", incoming.envelope);
    assert!((envelope_gain(&incoming.envelope, 20.0 / 30.0) - middle).abs() < 0.02, "{:?}", incoming.envelope);
    assert!(envelope_gain(&incoming.envelope, 30.0 / 30.0) > 1.0 - 1e-6, "{:?}", incoming.envelope);
}

#[test]
fn a_fade_folds_into_an_envelope_that_starts_and_ends_silent() {
    let clips = clips_of("fade.tsx", json!({}));
    assert_eq!(clips.len(), 1);
    let clip = &clips[0];
    assert_eq!(clip.volume, 1.0, "a fade needs no volume of its own");
    assert!(envelope_gain(&clip.envelope, 0.0) < 1e-9, "{:?}", clip.envelope);
    assert!((envelope_gain(&clip.envelope, 0.5) - 1.0).abs() < 1e-6, "{:?}", clip.envelope);
    assert!(envelope_gain(&clip.envelope, 29.0 / 30.0) < 1e-6, "{:?}", clip.envelope);
}

#[test]
fn volume_goes_up_to_four_and_no_further() {
    let clips = clips_of("props.tsx", json!({ "volume": 4 }));
    assert_eq!(clips[0].volume, 4.0);
    let text = error_of("props.tsx", json!({ "volume": 4.5 }));
    assert!(text.contains("<Audio>") && text.contains("volume"), "{text}");
}

#[test]
fn the_sound_options_reach_the_clip_as_given() {
    let clips = clips_of(
        "props.tsx",
        json!({ "pan": -0.5, "playbackRate": 0.5, "pitch": 3, "lowpass": 8000, "highpass": 120 }),
    );
    let clip = &clips[0];
    assert_eq!((clip.pan, clip.playback_rate, clip.pitch_semitones), (-0.5, 0.5, 3.0));
    assert_eq!((clip.lowpass_hz, clip.highpass_hz), (Some(8000.0), Some(120.0)));
}

#[test]
fn a_sound_option_out_of_range_names_the_element_the_option_and_the_value() {
    for (patch, needle) in [
        (json!({ "pan": 2 }), "pan"),
        (json!({ "playbackRate": 200 }), "playbackRate"),
        (json!({ "audioStreamIndex": -1 }), "audioStreamIndex"),
        (json!({ "loopVolumeCurveBehavior": "bounce" }), "loopVolumeCurveBehavior"),
        (json!({ "duckUnderVoice": { "depthDb": 5 } }), "depthDb"),
        (json!({ "pitch": 13 }), "pitch"),
        (json!({ "lowpass": 0 }), "lowpass"),
        (json!({ "fadeIn": -1 }), "fadeIn"),
    ] {
        let text = error_of("props.tsx", patch.clone());
        assert!(text.contains("<Audio>") && text.contains(needle), "{patch}: {text}");
    }
}

fn mix_of(props: serde_json::Value) -> Vec<MixClip> {
    let mut driver = driver("props.tsx");
    driver.set_props(props).expect("sets props");
    driver.select(None).expect("selects");
    driver.step(0).expect("steps");
    driver.mix_clips()
}

#[test]
fn rates_beyond_half_and_double_reach_the_clip() {
    for rate in [0.25, 4.0] {
        let clips = clips_of("props.tsx", json!({ "playbackRate": rate }));
        assert_eq!(clips[0].playback_rate, rate);
    }
}

#[test]
fn the_mix_options_and_voice_ducking_reach_the_clip() {
    assert_eq!(mix_of(json!({}))[0].mix, ClipMix::default());
    let given = mix_of(json!({
        "preservePitch": false,
        "loopVolumeCurveBehavior": "repeat",
        "audioStreamIndex": 1,
        "voice": true,
    }));
    let mix = &given[0].mix;
    assert!(!mix.preserve_pitch && mix.voice && mix.stream_index == 1 && mix.duck.is_none(), "{mix:?}");
    assert_eq!(mix.loop_curve, LoopCurve::Repeat);
    assert_eq!(mix_of(json!({ "duckUnderVoice": true }))[0].mix.duck, Some(Duck::default()));
    let custom = mix_of(json!({ "duckUnderVoice": { "depthDb": -20, "release": 1.5 } }));
    assert_eq!(custom[0].mix.duck, Some(Duck { depth_db: -20.0, release_s: 1.5, ..Duck::default() }));
    assert_eq!(mix_of(json!({ "duckUnderVoice": false }))[0].mix.duck, None);
}

#[test]
fn a_composition_loudness_reaches_its_meta() {
    let mut driver = driver("loudness.tsx");
    assert_eq!(driver.select(None).expect("selects").loudness, Some(-14.0));
}

#[test]
fn a_loudness_outside_minus_seventy_to_minus_five_is_refused() {
    let bundle = compile(&fixture("loudness-invalid.tsx")).expect("compiles");
    let size = Size::new(Points(320.0), Points(180.0));
    let text = match Driver::start(&bundle, size, 1.0, ApproxTextEngine) {
        Ok(_) => panic!("a loudness of 3 is refused"),
        Err(error) => error.to_string(),
    };
    assert!(text.contains("loudness") && text.contains("-70"), "{text}");
}

fn have_ffmpeg() -> bool {
    Command::new(ffmpeg_binary()).arg("-version").output().map(|output| output.status.success()).unwrap_or(false)
}

fn scratch(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("supermotion-test-audio-{name}-")).tempdir().expect("a temp dir")
}

fn tone(dir: &Path, name: &str, frequency: f64, seconds: f64) -> PathBuf {
    let path = dir.join(name);
    let status = Command::new(ffmpeg_binary())
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("sine=frequency={frequency}:duration={seconds}"))
        .args(["-ac", "2", "-ar", "48000", "-c:a", "pcm_s16le"])
        .arg(&path)
        .status()
        .expect("ffmpeg runs");
    assert!(status.success(), "the tone is made");
    path
}

fn write_composition(dir: &Path, body: &str, frames: u32, loudness: Option<f64>) {
    let audio = loudness.map_or(String::new(), |lufs| format!(" audio={{{{ loudness: {lufs} }}}}"));
    let source = format!(
        "import {{ mount }} from \"nsh\";\nimport {{ AbsoluteFill, Audio, Composition }} from \"supermotion\";\n\nfunction Scene() {{\n  return <AbsoluteFill style={{{{ backgroundColor: \"#000000\" }}}}>{body}</AbsoluteFill>;\n}}\n\nmount(() => <Composition id=\"mix\" width={{320}} height={{180}} fps={{30}} durationInFrames={{{frames}}}{audio} component={{Scene}} />);\n"
    );
    std::fs::write(dir.join("video.tsx"), source).expect("writes the composition");
}

fn render_video(dir: &Path, output: &Path, frames: u32) {
    let mut job = RenderJob::new(dir.join("video.tsx"), output);
    job.frames = Some(FrameRange::new(0, frames - 1).expect("a range").into());
    render(&job, |_| {}).expect("renders");
}

fn max_volume(path: &Path, filter: &str) -> f64 {
    let output = Command::new(ffmpeg_binary())
        .args(["-hide_banner", "-nostats", "-i"])
        .arg(path)
        .args(["-map", "0:a", "-af"])
        .arg(format!("{filter},volumedetect"))
        .args(["-f", "null", "-"])
        .output()
        .expect("ffmpeg runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    let line = stderr.lines().find(|line| line.contains("max_volume:")).expect("a max_volume line");
    line.split("max_volume:").nth(1).expect("a value").trim().trim_end_matches("dB").trim().parse().expect("a number")
}

fn mono_samples(path: &Path) -> Vec<f32> {
    let output = Command::new(ffmpeg_binary())
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args(["-map", "0:a:0", "-ac", "1", "-ar", "48000", "-f", "f32le", "-"])
        .output()
        .expect("ffmpeg runs");
    output.stdout.as_chunks::<4>().0.iter().map(|bytes| f32::from_le_bytes(*bytes)).collect()
}

fn crossings(samples: &[f32]) -> usize {
    samples.windows(2).filter(|pair| (pair[0] < 0.0) != (pair[1] < 0.0)).count()
}

#[test]
fn a_loudness_target_normalizes_the_mix_within_half_a_unit() {
    if !have_ffmpeg() {
        return;
    }
    let dir = scratch("loudness");
    tone(dir.path(), "tone.wav", 440.0, 2.0);
    write_composition(dir.path(), r#"<Audio src="tone.wav" />"#, 60, Some(-14.0));
    let output = dir.path().join("loud.mp4");
    render_video(dir.path(), &output, 60);
    let integrated = integrated_lufs(&output);
    assert!((integrated + 14.0).abs() <= 0.5, "integrated loudness {integrated} LUFS");
}

#[test]
fn a_loudness_target_a_peaky_mix_cannot_reach_keeps_its_dynamics() {
    if !have_ffmpeg() {
        return;
    }
    let dir = scratch("peaky-loudness");
    peaky_tone(&dir.path().join("peaky.wav"));
    let quiet_to_loud = |name: &str, loudness: Option<f64>| {
        write_composition(dir.path(), r#"<Audio src="peaky.wav" />"#, 180, loudness);
        let output = dir.path().join(name);
        render_audio(&RenderJob::new(dir.path().join("video.tsx"), &output)).expect("renders the sound");
        let samples = mono_samples(&output);
        let level = |from: f64, to: f64| {
            let part = &samples[(from * 48_000.0) as usize..(to * 48_000.0) as usize];
            let power = part.iter().map(|&sample| f64::from(sample).powi(2)).sum::<f64>() / part.len() as f64;
            10.0 * power.log10()
        };
        assert!(max_volume(&output, "anull") <= -0.9, "the peaks stay below the limit");
        level(5.2, 5.8) - level(1.2, 1.8)
    };
    let (plain, normalized) = (quiet_to_loud("plain.wav", None), quiet_to_loud("normalized.wav", Some(-14.0)));
    assert!((plain - normalized).abs() < 0.5, "quiet to loud: {plain:.1} dB before, {normalized:.1} dB after");
}

fn peaky_tone(path: &Path) {
    let status = Command::new(ffmpeg_binary())
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("aevalsrc='if(lt(mod(t,2),0.05),0.9,if(lt(t,3),0.01,0.08))*sin(2*PI*440*t)':d=6:s=48000")
        .args(["-ac", "2", "-c:a", "pcm_s16le"])
        .arg(path)
        .status()
        .expect("ffmpeg runs");
    assert!(status.success(), "the peaky tone is made");
}

fn integrated_lufs(path: &Path) -> f64 {
    let measured = Command::new(ffmpeg_binary())
        .args(["-hide_banner", "-nostats", "-i"])
        .arg(path)
        .args(["-map", "0:a", "-af", "ebur128=peak=true", "-f", "null", "-"])
        .output()
        .expect("ffmpeg runs");
    let stderr = String::from_utf8_lossy(&measured.stderr);
    let summary = stderr.split("Integrated loudness:").nth(1).expect("an integrated loudness summary");
    let line = summary.lines().find(|line| line.contains("I:")).expect("an I line");
    line.split("I:").nth(1).expect("a value").trim().trim_end_matches("LUFS").trim().parse().expect("a number")
}

#[test]
fn an_audio_only_render_is_normalized_to_the_composition_loudness() {
    if !have_ffmpeg() {
        return;
    }
    let dir = scratch("audio-only-loudness");
    tone(dir.path(), "tone.wav", 440.0, 2.0);
    write_composition(dir.path(), r#"<Audio src="tone.wav" />"#, 60, Some(-14.0));
    let output = dir.path().join("loud.wav");
    render_audio(&RenderJob::new(dir.path().join("video.tsx"), &output)).expect("renders the sound");
    let integrated = integrated_lufs(&output);
    assert!((integrated + 14.0).abs() <= 0.5, "integrated loudness {integrated} LUFS");
}

#[test]
fn an_audio_only_render_writes_only_its_frame_range() {
    if !have_ffmpeg() {
        return;
    }
    let dir = scratch("audio-only-range");
    tone(dir.path(), "tone.wav", 440.0, 3.0);
    write_composition(dir.path(), r#"<Audio src="tone.wav" from={45} />"#, 90, None);
    let output = dir.path().join("range.wav");
    let mut job = RenderJob::new(dir.path().join("video.tsx"), &output);
    job.frames = Some(FrameRange::new(30, 59).expect("a range").into());
    let summary = render_audio(&job).expect("renders the range");
    assert!((summary.duration_s - 1.0).abs() < 1e-9, "{}", summary.duration_s);
    let samples = mono_samples(&output);
    assert!((samples.len() as f64 - 48_000.0).abs() < 480.0, "one second of sound: {}", samples.len());
    let quiet = samples[..23_000].iter().fold(0.0f32, |peak, sample| peak.max(sample.abs()));
    let loud = samples[25_000..47_000].iter().fold(0.0f32, |peak, sample| peak.max(sample.abs()));
    assert!(quiet < 1e-4 && loud > 0.05, "silent until frame 45, then the tone: {quiet} {loud}");
}

#[test]
fn an_audio_only_render_is_silent_from_its_last_sound_to_the_end_of_the_composition() {
    if !have_ffmpeg() {
        return;
    }
    let dir = scratch("audio-only-tail");
    tone(dir.path(), "tone.wav", 440.0, 0.5);
    write_composition(dir.path(), r#"<Audio src="tone.wav" />"#, 60, None);
    for name in ["tail.wav", "tail.mp3", "tail.m4a"] {
        let output = dir.path().join(name);
        let summary = render_audio(&RenderJob::new(dir.path().join("video.tsx"), &output)).expect("renders the sound");
        assert!((summary.duration_s - 2.0).abs() < 1e-9, "{}", summary.duration_s);
        let seconds = mono_samples(&output).len() as f64 / 48_000.0;
        assert!((seconds - 2.0).abs() < 0.06, "{name} lasts {seconds} s, not the 2 s it reports");
    }
}

#[test]
fn a_frame_range_keeps_the_level_it_has_in_the_whole_video() {
    if !have_ffmpeg() {
        return;
    }
    let dir = scratch("range-loudness");
    tone(dir.path(), "quiet.wav", 440.0, 1.5);
    tone(dir.path(), "loud.wav", 440.0, 1.5);
    let body = r#"<Audio src="quiet.wav" volume={0.1} /><Audio src="loud.wav" from={45} volume={0.8} />"#;
    write_composition(dir.path(), body, 90, Some(-24.0));
    let level = |name: &str, backend: Backend, segments: Segments, frames: Option<FrameRange>| {
        let output = dir.path().join(name);
        let mut job = RenderJob::new(dir.path().join("video.tsx"), &output);
        (job.backend, job.segments, job.frames) = (backend, segments, frames.map(Into::into));
        // why: segments need a software encoder, and auto takes VideoToolbox on a Mac with few cores.
        if segments != Segments::Off {
            job.hardware = Hardware::Software;
        }
        if name.ends_with(".wav") {
            render_audio(&job).expect("renders the sound");
        } else {
            render(&job, |_| {}).expect("renders");
        }
        20.0 * rms(&mono_samples(&output)[4_800..62_400]).log10()
    };
    let opening = Some(FrameRange::new(0, 44).expect("a range"));
    let mut outputs = vec![
        ("sound.wav", Backend::Ffmpeg, Segments::Off),
        ("ffmpeg.mp4", Backend::Ffmpeg, Segments::Off),
        ("segments.mp4", Backend::Ffmpeg, Segments::Count(2)),
    ];
    if cfg!(target_os = "macos") {
        outputs.push(("native.mp4", Backend::Native, Segments::Off));
    }
    for (name, backend, segments) in outputs {
        let (whole, part) = (level(name, backend, segments, None), level(name, backend, segments, opening));
        assert!((whole - part).abs() < 0.3, "{name}: {whole:.1} dB in the whole video, {part:.1} dB rendered alone");
    }
}

#[test]
fn a_loudness_target_on_a_mix_shorter_than_a_gating_block_still_renders_its_sound() {
    if !have_ffmpeg() {
        return;
    }
    let dir = scratch("short-loudness");
    tone(dir.path(), "tone.wav", 440.0, 0.3);
    write_composition(dir.path(), r#"<Audio src="tone.wav" />"#, 10, Some(-14.0));
    let output = dir.path().join("short.mp4");
    render_video(dir.path(), &output, 10);
    assert!(max_volume(&output, "anull") > -30.0, "the short mix keeps its sound");
}

#[test]
fn a_hard_pan_sends_the_sound_to_one_side() {
    if !have_ffmpeg() {
        return;
    }
    let dir = scratch("pan");
    tone(dir.path(), "tone.wav", 440.0, 1.0);
    write_composition(dir.path(), r#"<Audio src="tone.wav" pan={-1} />"#, 30, None);
    let output = dir.path().join("panned.mp4");
    render_video(dir.path(), &output, 30);
    let left = max_volume(&output, "pan=mono|c0=c0");
    let right = max_volume(&output, "pan=mono|c0=c1");
    assert!(left > -30.0 && right < left - 30.0, "left {left} dB, right {right} dB");
}

#[test]
fn a_playback_rate_shortens_the_sound_and_a_pitch_keeps_its_length() {
    if !have_ffmpeg() {
        return;
    }
    let dir = scratch("speed");
    let source = tone(dir.path(), "tone.wav", 440.0, 2.0);
    let fast = dir.path().join("fast.m4a");
    let mut doubled = AudioInput::new(&source);
    doubled.playback_rate = 2.0;
    nsh_media::encode_audio(&fast, &[doubled], 2.0, None, None, || false).expect("encodes");
    let heard = mono_samples(&fast).iter().rposition(|sample| sample.abs() > 0.01).expect("a sound");
    let length = heard as f64;
    assert!((length - 48_000.0).abs() < 4_800.0, "two source seconds at 2x end after one second: {length}");
    assert!(max_volume(&fast, "atrim=end=0.8") > -30.0, "the sound plays through the first second");

    let shifted = dir.path().join("shifted.m4a");
    let mut octave = AudioInput::new(&source);
    octave.pitch_semitones = 12.0;
    nsh_media::encode_audio(&shifted, &[octave], 2.0, None, None, || false).expect("encodes");
    let samples = mono_samples(&shifted);
    assert!((samples.len() as f64 - 96_000.0).abs() < 4_800.0, "the length is kept: {}", samples.len());
    let up = crossings(&samples) as f64;
    assert!((up - 3_520.0).abs() < 176.0, "an octave up doubles the 440 Hz crossings: {up}");
}

fn rms(samples: &[f32]) -> f64 {
    (samples.iter().map(|sample| f64::from(*sample).powi(2)).sum::<f64>() / samples.len() as f64).sqrt()
}

#[test]
fn music_under_a_voice_ducks_by_its_depth_in_an_ffmpeg_render() {
    if !have_ffmpeg() {
        return;
    }
    let dir = scratch("ducking");
    tone(dir.path(), "music.wav", 440.0, 3.0);
    let status = Command::new(ffmpeg_binary())
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo", "-t", "1"])
        .arg(dir.path().join("voice.wav"))
        .status()
        .expect("ffmpeg runs");
    assert!(status.success());
    write_composition(
        dir.path(),
        r#"<Audio src="music.wav" duckUnderVoice /><Audio src="voice.wav" voice from={30} trimEnd={0.5} />"#,
        90,
        None,
    );
    let output = dir.path().join("ducked.wav");
    render_audio(&RenderJob::new(dir.path().join("video.tsx"), &output)).expect("renders the sound");
    let samples = mono_samples(&output);
    let open = rms(&samples[4_800..24_000]);
    let ducked = rms(&samples[52_800..67_200]);
    let decibels = 20.0 * (ducked / open).log10();
    assert!((decibels + 12.0).abs() < 0.5, "the music sits 12 dB down under the voice: {decibels:.2} dB");
    let back = rms(&samples[124_800..139_200]);
    assert!((20.0 * (back / open).log10()).abs() < 0.5, "the music comes back after the release");
}

#[test]
fn a_quarter_speed_tape_and_a_second_stream_render_through_ffmpeg() {
    if !have_ffmpeg() {
        return;
    }
    let dir = scratch("tape");
    let status = Command::new(ffmpeg_binary())
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:duration=1"])
        .args(["-f", "lavfi", "-i", "sine=frequency=1760:duration=1", "-map", "0:a", "-map", "1:a", "-c:a", "aac"])
        .arg(dir.path().join("two.m4a"))
        .status()
        .expect("ffmpeg runs");
    assert!(status.success());
    write_composition(
        dir.path(),
        r#"<Audio src="two.m4a" audioStreamIndex={1} playbackRate={0.25} preservePitch={false} />"#,
        60,
        None,
    );
    let output = dir.path().join("tape.wav");
    render_audio(&RenderJob::new(dir.path().join("video.tsx"), &output)).expect("renders the sound");
    let samples = mono_samples(&output);
    let crossings = crossings(&samples[4_800..91_200]) as f64;
    assert!((crossings - 2.0 * 440.0 * 1.8).abs() < 40.0, "1760 Hz at quarter tape speed is 440 Hz: {crossings}");
}

#[test]
fn unknown_duck_under_voice_keys_fail_naming_valid_options() {
    let dir = scratch("bad-duck-key");
    tone(dir.path(), "music.wav", 440.0, 1.0);
    write_composition(
        dir.path(),
        r#"<Audio src="music.wav" duckUnderVoice={{ amountDb: -10 } as Record<string, number>} />"#,
        30,
        None,
    );
    let output = dir.path().join("bad.wav");
    let error = render_audio(&RenderJob::new(dir.path().join("video.tsx"), &output))
        .expect_err("unknown duckUnderVoice key is refused");
    let text = error.to_string();
    assert!(text.contains("amountDb") && text.contains("depthDb"), "{text}");
}

#[test]
fn audio_pass_preserves_audio_inside_visual_containers() {
    if !have_ffmpeg() {
        return;
    }
    let dir = scratch("audio-pass-containers");
    tone(dir.path(), "music.wav", 440.0, 1.0);
    let source = r##"import { mount } from "nsh";
import { AbsoluteFill, BarChart, Captions, Code, CodeWindow, Composition, Effects, Fx, Glass, Narration, Svg, Tex, WorldMap } from "supermotion";

const SVG = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><rect width="100" height="100" fill="#ff0000"/></svg>';

function Scene() {
  return (
    <AbsoluteFill>
      <Effects chain={[Fx.tint({ color: "#00ff00", amount: 0.5 })]}>
        <Glass>
          <CodeWindow title="demo.tsx" theme="auto" status="ok">
            <Narration src="music.wav" />
            <Code source="const x = 1;" lang="tsx" theme="auto" />
            <BarChart width={418} height={272} categories={["A", "B"]} series={[{ name: "S", values: [1, 2] }]} />
            <WorldMap width={400} height={200} highlight={{ SG: "#ff0000" }} />
            <Tex>{"x^2"}</Tex>
            <Captions words={[{ text: "Hi", startMs: 0, endMs: 500 }]} />
            <Svg src={SVG} width={50} height={50} />
          </CodeWindow>
        </Glass>
      </Effects>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="main" width={640} height={360} fps={30} durationInFrames={30} component={Scene} />);
"##;
    std::fs::write(dir.path().join("video.tsx"), source).expect("writes composition");
    let output = dir.path().join("out.wav");
    render_audio(&RenderJob::new(dir.path().join("video.tsx"), &output)).expect("renders audio from inside containers");
    let samples = mono_samples(&output);
    let level = rms(&samples[4_800..24_000]);
    assert!(
        level > 0.05,
        "audio inside Effects/Glass/CodeWindow is preserved during audio pass: rms={level}, len={}",
        samples.len()
    );
}

fn write_sfx_composition(dir: &Path, src: &str) {
    let source = format!(
        "import {{ mount }} from \"nsh\";\nimport {{ Audio, Composition, Sequence, sfx }} from \"supermotion\";\n\nfunction Scene() {{\n  return <Sequence from={{30}}><Audio src={{{src}}} /></Sequence>;\n}}\n\nmount(() => <Composition id=\"mix\" width={{320}} height={{180}} fps={{30}} durationInFrames={{60}} component={{Scene}} />);\n"
    );
    std::fs::write(dir.join("video.tsx"), source).expect("writes the composition");
}

#[test]
fn a_generated_sound_is_heard_from_its_frame_on_both_mixers() {
    if !have_ffmpeg() {
        return;
    }
    let dir = scratch("sfx");
    write_sfx_composition(dir.path(), r#"sfx("impact", { seed: 4 })"#);
    let backends: &[Backend] =
        if cfg!(target_os = "macos") { &[Backend::Ffmpeg, Backend::Native] } else { &[Backend::Ffmpeg] };
    for &backend in backends {
        let output = dir.path().join(format!("{backend:?}.mp4"));
        let mut job = RenderJob::new(dir.path().join("video.tsx"), &output);
        job.backend = backend;
        render(&job, |_| {}).expect("renders");
        let samples = mono_samples(&output);
        let loudest = |from: usize, to: usize| samples[from..to].iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
        assert!(loudest(0, 45_000) < 0.01, "{backend:?}: sound before frame 30");
        assert!(loudest(48_000, 52_800) > 0.2, "{backend:?}: no sound at frame 30");
    }
}

#[test]
fn the_preview_mixer_plays_a_generated_sound() {
    let dir = scratch("sfx-preview");
    write_sfx_composition(dir.path(), r#"sfx("tick")"#);
    let bundle = compile(&dir.path().join("video.tsx")).expect("compiles");
    let size = Size::new(Points(320.0), Points(180.0));
    let mut driver = Driver::start(&bundle, size, 1.0, ApproxTextEngine).expect("starts");
    driver.select(None).expect("selects");
    for frame in 0..=30 {
        driver.step(frame).expect("steps");
    }
    let assets = AssetResolver::new(dir.path(), &[]).expect("assets");
    let out = dir.path().join("mix.wav");
    assert!(mix_wav_clips_to_file(&driver.audio_clips(), &assets, 2.0, &out).expect("mixes"));
    let bytes = std::fs::read(&out).expect("the mix");
    let wav = parse_wav_pcm16(&bytes).expect("a WAV");
    assert!(wav.samples[48_000 * 2..48_500 * 2].iter().any(|sample| sample.unsigned_abs() > 1_000));
}

#[test]
fn a_wrong_generated_sound_is_refused_with_what_to_write_instead() {
    if !have_ffmpeg() {
        return;
    }
    for (src, needles) in [
        (r#"sfx("woosh" as "whoosh")"#, ["sfx: unknown sound \"woosh\"", "did you mean \"whoosh\"?"]),
        (r#"sfx("pop", { seconds: 11 })"#, ["seconds", "0.02 to 10"]),
        (r#"sfx("pop", { seed: 1.5 })"#, ["seed", "whole number"]),
    ] {
        let dir = scratch("sfx-bad");
        write_sfx_composition(dir.path(), src);
        let job = RenderJob::new(dir.path().join("video.tsx"), dir.path().join("out.wav"));
        let error = render_audio(&job).expect_err("refused").to_string();
        assert!(needles.iter().all(|needle| error.contains(needle)), "{src}: {error}");
    }
}

#[test]
fn effect_props_reach_the_clip_with_their_defaults() {
    let dry = clips_of("props.tsx", json!({}));
    assert!(dry[0].effects.is_none(), "{:?}", dry[0].effects);
    let clips = clips_of(
        "props.tsx",
        json!({ "eq": [{ "type": "highShelf", "hz": 6000, "gainDb": 3 }], "compress": true, "reverb": { "room": 0.4 } }),
    );
    let effects = clips[0].effects.as_ref().expect("effects");
    assert_eq!(effects.eq, [EqBand { kind: EqKind::HighShelf, hz: 6000.0, gain_db: 3.0, q: 0.707 }]);
    let compress = Compress { threshold_db: -18.0, ratio: 4.0, attack_ms: 5.0, release_ms: 120.0, makeup_db: 0.0 };
    assert_eq!(effects.compress, Some(compress));
    assert_eq!(effects.reverb, Some(Reverb { room: 0.4, damp: 0.5, mix: 0.2 }));
}

#[test]
fn a_wrong_effect_is_refused_naming_the_option() {
    for (patch, needles) in [
        (json!({ "eq": [{ "type": "notch", "hz": 100, "gainDb": 1 }] }), ["eq[0].type", "highShelf"]),
        (json!({ "eq": [{ "type": "bell", "hz": 5, "gainDb": 1 }] }), ["eq[0].hz", "20"]),
        (json!({ "eq": vec![json!({ "type": "bell", "hz": 100, "gainDb": 1 }); 9] }), ["eq", "8"]),
        (json!({ "compress": { "treshold": -10 } }), ["treshold", "thresholdDb"]),
        (json!({ "reverb": { "mix": 2 } }), ["reverb.mix", "1"]),
    ] {
        let text = error_of("props.tsx", patch.clone());
        assert!(needles.iter().all(|needle| text.contains(needle)), "{patch}: {text}");
    }
}

fn render_sound(dir: &Path, element: &str, backend: Backend) -> Vec<f32> {
    write_composition(dir, element, 45, None);
    let output = dir.join(format!("{backend:?}.mp4"));
    let mut job = RenderJob::new(dir.join("video.tsx"), &output);
    job.backend = backend;
    render(&job, |_| {}).expect("renders");
    let mut samples = mono_samples(&output);
    samples.resize(samples.len().max(48_000), 0.0);
    samples
}

#[test]
fn effects_change_the_sound_of_both_mixers_alike() {
    if !have_ffmpeg() {
        return;
    }
    let dir = scratch("effects");
    tone(dir.path(), "tone.wav", 440.0, 0.5);
    let backends: &[Backend] =
        if cfg!(target_os = "macos") { &[Backend::Ffmpeg, Backend::Native] } else { &[Backend::Ffmpeg] };
    let mut wet_levels = Vec::new();
    for &backend in backends {
        let dry = render_sound(dir.path(), r#"<Audio src="tone.wav" />"#, backend);
        let element = r#"<Audio src="tone.wav" eq={[{ type: "bell", hz: 440, gainDb: -12 }]} reverb={{ mix: 0.3 }} />"#;
        let wet = render_sound(dir.path(), element, backend);
        let (body, tail) = (rms(&wet[4_800..19_200]), rms(&wet[28_800..38_400]));
        assert!(body < 0.7 * rms(&dry[4_800..19_200]), "{backend:?}: the cut is not heard");
        assert!(tail > 0.001 && rms(&dry[28_800..38_400]) < 0.0001, "{backend:?}: no reverb tail, {tail}");
        wet_levels.push((body, tail));
    }
    for &(body, tail) in &wet_levels {
        let (first_body, first_tail) = wet_levels[0];
        assert!((20.0 * (body / first_body).log10()).abs() < 0.5, "{wet_levels:?}");
        assert!((20.0 * (tail / first_tail).log10()).abs() < 0.5, "{wet_levels:?}");
    }
}

#[test]
fn narration_and_video_sound_take_effects_too() {
    let dir = scratch("effects-elements");
    let source = r#"import { mount } from "nsh";
import { Composition, Narration, Video } from "supermotion";

function Scene() {
  return <><Narration src="vo.wav" compress /><Video src="clip.mp4" reverb /></>;
}

mount(() => <Composition id="mix" width={320} height={180} fps={30} durationInFrames={30} component={Scene} />);
"#;
    std::fs::write(dir.path().join("video.tsx"), source).expect("writes the composition");
    let bundle = compile(&dir.path().join("video.tsx")).expect("compiles");
    let size = Size::new(Points(320.0), Points(180.0));
    let mut driver = Driver::start(&bundle, size, 1.0, ApproxTextEngine).expect("starts");
    driver.select(None).expect("selects");
    driver.step(0).expect("steps");
    let clips = driver.audio_clips();
    let effects = |name: &str| clips.iter().find(|clip| clip.src == name).and_then(|clip| clip.effects.clone());
    assert!(effects("vo.wav").is_some_and(|effects| effects.compress.is_some()), "{clips:?}");
    assert!(effects("clip.mp4").is_some_and(|effects| effects.reverb.is_some()), "{clips:?}");
}

#[test]
fn the_preview_mixer_plays_the_effects() {
    if !have_ffmpeg() {
        return;
    }
    let dir = scratch("effects-preview");
    tone(dir.path(), "tone.wav", 440.0, 0.5);
    let assets = AssetResolver::new(dir.path(), &[]).expect("assets");
    let level = |element: &str| {
        write_composition(dir.path(), element, 45, None);
        let bundle = compile(&dir.path().join("video.tsx")).expect("compiles");
        let size = Size::new(Points(320.0), Points(180.0));
        let mut driver = Driver::start(&bundle, size, 1.0, ApproxTextEngine).expect("starts");
        driver.select(None).expect("selects");
        driver.step(0).expect("steps");
        let out = dir.path().join("mix.wav");
        assert!(mix_wav_clips_to_file(&driver.audio_clips(), &assets, 1.5, &out).expect("mixes"));
        let wav = parse_wav_pcm16(&std::fs::read(&out).expect("the mix")).expect("a WAV");
        let body: Vec<f32> = wav.samples[9_600..38_400].iter().map(|&s| f32::from(s) / 32_768.0).collect();
        rms(&body)
    };
    let dry = level(r#"<Audio src="tone.wav" />"#);
    let wet = level(r#"<Audio src="tone.wav" eq={[{ type: "bell", hz: 440, gainDb: -12 }]} />"#);
    assert!((20.0 * (wet / dry).log10() + 12.0).abs() < 0.3, "{dry} to {wet}");
}
