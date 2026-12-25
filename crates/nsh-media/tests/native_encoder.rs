//! Native encoder tests for AVFoundation, Media Foundation and GStreamer. Each test skips with a printed reason
//! when the tools or the codec are missing, and runs under a watchdog.

mod common;

use std::time::{Duration, Instant};

use common::{
    audio_clip, audio_duration, av_config, can_run, encode, extension, first_frame_rgba, gradient, native_config,
    platform_codecs, sine_wav, sine_wav_with, watchdog,
};
use nsh_media::{AudioInput, Codec, Encoder, Fps, Frame, FrameSize, code, probe};

fn assert_audio_ends(audio: f64, video_end: f64) {
    assert!((audio - video_end).abs() < 0.15, "the audio ends at {audio}, not with the video at {video_end}");
}

#[test]
fn encodes_sixty_frames_with_each_codec() {
    watchdog(|| {
        let dir = tempfile::tempdir().unwrap();
        let size = FrameSize::new(320, 180);
        for codec in platform_codecs() {
            if !can_run("encodes_sixty_frames_with_each_codec", codec) {
                continue;
            }
            let stem = match codec {
                Codec::H264 => "h264",
                Codec::Hevc => "hevc",
                _ => "vp9",
            };
            let name = format!("{stem}.{}", extension(codec));
            let output = dir.path().join(&name);
            let config = native_config(&output, size, Fps::new(30, 1), 60, codec);
            let summary = encode(config, (0..60).map(|index| gradient(size, index))).unwrap();
            assert_eq!(summary.frames, 60, "{name}");
            assert!(summary.bytes > 0, "{name}");
            let info = probe(&output).unwrap();
            assert_eq!(info.codec, stem, "{name}");
            assert_eq!((info.width, info.height), (320, 180), "{name}");
            assert_eq!(info.frames, 60, "{name}");
            assert_eq!(info.pix_fmt, "yuv420p", "{name}");
            assert!((info.duration - 2.0).abs() < 0.05, "{name}: duration {}", info.duration);
            if codec != Codec::Vp9 {
                assert_eq!(info.color_space.as_deref(), Some("bt709"), "{name}");
                assert_eq!(info.color_primaries.as_deref(), Some("bt709"), "{name}");
                assert_eq!(info.color_transfer.as_deref(), Some("bt709"), "{name}");
            }
        }
    });
}

#[test]
fn first_frame_colours_survive_the_round_trip() {
    if !can_run("first_frame_colours_survive_the_round_trip", Codec::H264) {
        return;
    }
    watchdog(|| {
        let dir = tempfile::tempdir().unwrap();
        let size = FrameSize::new(64, 64);
        let colours = [
            ("red", [255, 0, 0, 255]),
            ("green", [0, 255, 0, 255]),
            ("blue", [0, 0, 255, 255]),
            ("white", [255, 255, 255, 255]),
            ("grey", [128, 128, 128, 255]),
        ];
        for codec in [Codec::H264, Codec::Hevc] {
            if !can_run("first_frame_colours_survive_the_round_trip", codec) {
                continue;
            }
            for (name, rgba) in colours {
                let output = dir.path().join(format!("{name}-{codec}.mp4"));
                let config = native_config(&output, size, Fps::new(30, 1), 1, codec);
                encode(config, [Frame::filled(size, rgba)]).unwrap();
                assert_eq!(probe(&output).unwrap().color_space.as_deref(), Some("bt709"), "{codec} {name}");
                let pixels = first_frame_rgba(&output, size);
                let centre = (32 * 64 + 32) * 4;
                for channel in 0..3 {
                    let got = pixels[centre + channel];
                    assert!(
                        got.abs_diff(rgba[channel]) <= 4,
                        "{codec} {name}: channel {channel} is {got}, expected {}",
                        rgba[channel]
                    );
                }
            }
        }
    });
}

#[test]
fn ntsc_frame_rate_is_exact() {
    if !can_run("ntsc_frame_rate_is_exact", Codec::H264) {
        return;
    }
    watchdog(|| {
        let dir = tempfile::tempdir().unwrap();
        let size = FrameSize::new(320, 180);
        let fps = Fps::new(30_000, 1001);
        let output = dir.path().join("ntsc.mp4");
        let config = native_config(&output, size, fps, 60, Codec::H264);
        encode(config, (0..60).map(|index| gradient(size, index))).unwrap();
        let info = probe(&output).unwrap();
        if cfg!(windows) {
            assert!((info.fps.as_f64() - fps.as_f64()).abs() < 1e-3, "{:?}", info.fps);
        } else {
            assert_eq!(info.fps, fps);
        }
        assert_eq!(info.frames, 60);
        // 60 frames at 30000/1001 is 2.002 s; a rounded 30 fps timeline would be 2.0 s.
        assert!((info.duration - 2.002).abs() < 0.03, "duration {}", info.duration);
    });
}

#[test]
fn two_audio_clips_at_different_starts_mix_without_stalling() {
    if !can_run("two_audio_clips_at_different_starts_mix_without_stalling", Codec::H264) {
        return;
    }
    watchdog(|| {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.wav");
        let second = dir.path().join("second.wav");
        sine_wav(&first, 440, 2);
        sine_wav(&second, 880, 2);
        let size = FrameSize::new(320, 180);
        let output = dir.path().join("mix.mp4");
        let mut config = native_config(&output, size, Fps::new(30, 1), 150, Codec::H264);
        config.audio = vec![audio_clip(&first, 0.0, 1.0), audio_clip(&second, 1.5, 0.5)];
        let summary = encode(config, (0..150).map(|index| gradient(size, index))).unwrap();
        assert_eq!(summary.frames, 150);

        let info = probe(&output).unwrap();
        assert!(info.has_audio);
        assert_eq!(info.frames, 150);
        assert!((info.duration - 5.0).abs() < 0.1, "video duration {}", info.duration);
        let audio = audio_duration(&output);
        assert_audio_ends(audio, 5.0);
    });
}

#[test]
fn cancel_mid_encode_returns_quickly_and_keeps_other_files() {
    if !can_run("cancel_mid_encode_returns_quickly_and_keeps_other_files", Codec::H264) {
        return;
    }
    watchdog(|| {
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("other.txt");
        std::fs::write(&other, "keep").unwrap();
        let size = FrameSize::new(320, 180);
        let output = dir.path().join("cancelled.mp4");
        let config = native_config(&output, size, Fps::new(30, 1), 300, Codec::H264);
        let mut encoder = Encoder::spawn(config).unwrap();
        for index in 0..10 {
            encoder.write_frame(&gradient(size, index)).unwrap();
        }
        encoder.cancel_handle().kill();
        let started = Instant::now();
        let error = encoder.write_frame(&gradient(size, 10)).unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(5), "the cancelled write took {:?}", started.elapsed());
        assert!(error.to_string().starts_with("ERR_MEDIA"), "{error}");
        drop(encoder);
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "keep");
    });
}

#[test]
fn late_audio_clips_finish_with_audio() {
    if !can_run("late_audio_clips_finish_with_audio", Codec::H264) {
        return;
    }
    watchdog(|| {
        let dir = tempfile::tempdir().unwrap();
        let (first, second) = (dir.path().join("first.wav"), dir.path().join("second.wav"));
        sine_wav(&first, 440, 2);
        sine_wav(&second, 880, 2);
        let size = FrameSize::new(320, 180);
        let output = dir.path().join("late.mp4");
        let audio = vec![audio_clip(&first, 3.0, 1.0), audio_clip(&second, 4.5, 1.0)];
        encode(av_config(&output, 150, audio), (0..150).map(|index| gradient(size, index))).unwrap();
        let info = probe(&output).unwrap();
        assert!(info.has_audio);
        assert!((info.duration - 5.0).abs() < 0.1, "video duration {}", info.duration);
        // The first clip ends at 5.0 s; the second is cut by the video's end.
        let audio = audio_duration(&output);
        assert!((audio - 5.0).abs() < 0.15, "audio duration {audio}");
    });
}

#[test]
fn audio_with_a_gap_keeps_its_timing() {
    if !can_run("audio_with_a_gap_keeps_its_timing", Codec::H264) {
        return;
    }
    watchdog(|| {
        let dir = tempfile::tempdir().unwrap();
        let (first, second) = (dir.path().join("first.wav"), dir.path().join("second.wav"));
        sine_wav(&first, 440, 2);
        sine_wav(&second, 880, 2);
        let size = FrameSize::new(320, 180);
        let output = dir.path().join("gap.mp4");
        let audio = vec![audio_clip(&first, 0.0, 1.0), audio_clip(&second, 6.0, 1.0)];
        encode(av_config(&output, 300, audio), (0..300).map(|index| gradient(size, index))).unwrap();
        let info = probe(&output).unwrap();
        assert!((info.duration - 10.0).abs() < 0.1, "video duration {}", info.duration);
        let audio = audio_duration(&output);
        assert_audio_ends(audio, 10.0);
    });
}

#[test]
fn audio_longer_than_the_video_is_cut_to_the_video() {
    if !can_run("audio_longer_than_the_video_is_cut_to_the_video", Codec::H264) {
        return;
    }
    watchdog(|| {
        let dir = tempfile::tempdir().unwrap();
        let long = dir.path().join("long.wav");
        sine_wav(&long, 440, 5);
        let size = FrameSize::new(320, 180);
        let output = dir.path().join("cut.mp4");
        let audio = vec![audio_clip(&long, 0.0, 1.0)];
        encode(av_config(&output, 60, audio), (0..60).map(|index| gradient(size, index))).unwrap();
        let info = probe(&output).unwrap();
        assert!(info.has_audio);
        assert!((info.duration - 2.0).abs() < 0.1, "video duration {}", info.duration);
        let audio = audio_duration(&output);
        assert!((audio - 2.0).abs() < 0.1, "audio duration {audio}");
    });
}

#[test]
fn one_frame_of_video_with_audio() {
    if !can_run("one_frame_of_video_with_audio", Codec::H264) {
        return;
    }
    watchdog(|| {
        let dir = tempfile::tempdir().unwrap();
        let tone = dir.path().join("tone.wav");
        sine_wav(&tone, 440, 1);
        let size = FrameSize::new(320, 180);
        let output = dir.path().join("one.mp4");
        let audio = vec![audio_clip(&tone, 0.0, 1.0)];
        let summary = encode(av_config(&output, 1, audio), [gradient(size, 0)]).unwrap();
        assert_eq!(summary.frames, 1);
        let info = probe(&output).unwrap();
        assert_eq!(info.frames, 1);
        assert!(info.has_audio);
    });
}

#[test]
fn odd_row_stride_keeps_colours() {
    if !can_run("odd_row_stride_keeps_colours", Codec::H264) {
        return;
    }
    watchdog(|| {
        let dir = tempfile::tempdir().unwrap();
        // 98 pixels is 392 bytes a row: a padded stride in the source buffer would scramble a wrong conversion.
        let size = FrameSize::new(98, 62);
        let mut data = Vec::with_capacity(size.rgba_len());
        for _ in 0..62 {
            for x in 0..98 {
                data.extend_from_slice(if x < 49 { &[255, 0, 0, 255] } else { &[0, 0, 255, 255] });
            }
        }
        let output = dir.path().join("stride.mp4");
        let config = native_config(&output, size, Fps::new(30, 1), 1, Codec::H264);
        encode(config, [Frame::new(size, data).unwrap()]).unwrap();
        let pixels = first_frame_rgba(&output, size);
        let left = (30 * 98 + 10) * 4;
        let right = (30 * 98 + 80) * 4;
        for (name, index, expected) in [("left", left, [255u8, 0, 0]), ("right", right, [0, 0, 255])] {
            for channel in 0..3 {
                let got = pixels[index + channel];
                assert!(got.abs_diff(expected[channel]) <= 4, "{name} channel {channel} is {got}");
            }
        }
    });
}

#[test]
fn mono_44_1_khz_source_is_mixed() {
    if !can_run("mono_44_1_khz_source_is_mixed", Codec::H264) {
        return;
    }
    watchdog(|| {
        let dir = tempfile::tempdir().unwrap();
        let mono = dir.path().join("mono.wav");
        sine_wav_with(&mono, 440, 2, &["-ar", "44100", "-ac", "1"]);
        let size = FrameSize::new(320, 180);
        let output = dir.path().join("mono.mp4");
        let audio = vec![audio_clip(&mono, 0.0, 1.0)];
        encode(av_config(&output, 60, audio), (0..60).map(|index| gradient(size, index))).unwrap();
        let info = probe(&output).unwrap();
        assert!(info.has_audio);
        let audio = audio_duration(&output);
        assert!((audio - 2.0).abs() < 0.15, "audio duration {audio}");
    });
}

#[test]
fn unreadable_audio_is_a_typed_error() {
    if !can_run("unreadable_audio_is_a_typed_error", Codec::H264) {
        return;
    }
    watchdog(|| {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("bad.wav");
        std::fs::write(&bad, b"not audio at all").unwrap();
        let size = FrameSize::new(320, 180);
        let mut config = native_config(&dir.path().join("out.mp4"), size, Fps::new(30, 1), 30, Codec::H264);
        config.audio = vec![AudioInput::new(&bad)];
        match Encoder::spawn(config) {
            Ok(_) => panic!("an unreadable audio file was accepted"),
            Err(error) => assert!(error.code() == code::NATIVE || error.code() == code::AUDIO, "{error}"),
        }
    });
}

#[test]
fn codecs_the_platform_cannot_take_are_refused_before_a_file_is_made() {
    watchdog(|| {
        let dir = tempfile::tempdir().unwrap();
        // The codecs the native encoders take only on one platform, and GIF, which no native encoder writes.
        let codecs = [
            (Codec::Vp9, cfg!(target_os = "linux")),
            (Codec::ProRes422, cfg!(target_os = "macos")),
            (Codec::Gif, false),
        ];
        for codec in codecs.into_iter().filter(|(_, takes)| !takes).map(|(codec, _)| codec) {
            let output = dir.path().join(format!("refused.{}", extension(codec)));
            let size = FrameSize::new(320, 180);
            match Encoder::spawn(native_config(&output, size, Fps::new(30, 1), 30, codec)) {
                Ok(_) => panic!("{codec} was accepted on this platform"),
                Err(error) => {
                    assert_eq!(error.code(), code::INVALID_CONFIG, "{codec}: {error}");
                    assert!(error.to_string().contains("--encoder ffmpeg"), "{codec}: {error}");
                }
            }
            assert!(!output.exists(), "{codec} left a file behind");
        }
    });
}

#[test]
fn a_sound_that_starts_after_its_picture_keeps_its_delay() {
    if !can_run("a_sound_that_starts_after_its_picture_keeps_its_delay", Codec::H264) {
        return;
    }
    watchdog(|| {
        let dir = tempfile::tempdir().unwrap();
        let tone = dir.path().join("tone.wav");
        sine_wav(&tone, 440, 2);
        for (name, picture_late, sound_late, codec) in [
            ("sound", "0", "0.5", "aac"),
            ("both", "0.5", "1", "aac"),
            ("flac", "0", "0.5", "flac"),
            // why: ffmpeg 8.0 leaves AAC priming audible in a file where no track starts at zero; FLAC has none.
            ("all", "0.5", "0.5", "flac"),
        ] {
            let clip = dir.path().join(format!("{name}.mp4"));
            let status = std::process::Command::new(nsh_media::ffmpeg_binary())
                .args([
                    "-v",
                    "error",
                    "-y",
                    "-itsoffset",
                    picture_late,
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc=s=64x48:r=30:d=3",
                ])
                .args(["-itsoffset", sound_late, "-i"])
                .arg(&tone)
                // why: ffmpeg 6.1 otherwise fills the picture's late start with copies of its first frame.
                .args(["-fps_mode", "passthrough", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", codec])
                .arg(&clip)
                .status()
                .unwrap();
            assert!(status.success());
            let due = if name == "all" { 0.0 } else { 0.5 };
            for trim in [0.0, 0.2, 0.7] {
                let mut sound = AudioInput::new(&clip);
                sound.trim_start_s = trim;
                let (native, ffmpeg) =
                    (dir.path().join(format!("{name}{trim}.mp4")), dir.path().join(format!("{name}{trim}.wav")));
                let config = av_config(&native, 60, vec![sound.clone()]);
                encode(config, (0..60).map(|index| gradient(FrameSize::new(320, 180), index))).unwrap();
                nsh_media::encode_audio(&ffmpeg, &[sound], 2.0, None, None, || false).unwrap();
                for output in [&native, &ffmpeg] {
                    let samples = &nsh_media::decode_mono(output, 48_000).unwrap().samples;
                    let heard = samples.iter().position(|sample| sample.abs() > 0.02).unwrap() as f64 / 48_000.0;
                    let due = f64::max(due - trim, 0.0);
                    assert!((heard - due).abs() < 0.03, "{name} from {trim}: {} starts at {heard}", output.display());
                }
            }
            let own = &nsh_media::decode_mono(&clip, 48_000).unwrap().samples;
            let heard = own.iter().position(|sample| sample.abs() > 0.02).unwrap() as f64 / 48_000.0;
            assert!((heard - due).abs() < 0.03, "{name}: the waveform starts at {heard}");
        }
    });
}

#[test]
fn every_sound_feature_is_mixed_as_ffmpeg_mixes_it() {
    if !can_run("every_sound_feature_is_mixed_as_ffmpeg_mixes_it", Codec::H264) {
        return;
    }
    watchdog(|| {
        let dir = tempfile::tempdir().unwrap();
        let (tone, voice, beat) =
            (dir.path().join("tone.wav"), dir.path().join("voice.wav"), dir.path().join("beat.wav"));
        sine_wav(&tone, 440, 2);
        sine_wav(&beat, 1_300, 1);
        sine_wav_with(&voice, 880, 1, &["-ar", "44100", "-ac", "1"]);
        let two_streams = dir.path().join("two.mp4");
        let status = std::process::Command::new(nsh_media::ffmpeg_binary())
            .args(["-v", "error", "-y", "-i"])
            .arg(&voice)
            .arg("-i")
            .arg(&tone)
            .args(["-map", "0:a", "-map", "1:a", "-c:a", "flac"])
            .arg(&two_streams)
            .status()
            .unwrap();
        assert!(status.success());
        let mut fast = AudioInput::new(&tone);
        (fast.playback_rate, fast.pan, fast.volume, fast.lowpass_hz) = (1.5, -0.5, 1.6, Some(4_000.0));
        fast.duck = Some(nsh_media::Duck::default());
        let mut speech = audio_clip(&voice, 1.0, 1.0);
        (speech.voice, speech.pitch_semitones, speech.highpass_hz) = (true, 3.0, Some(200.0));
        let mut second = AudioInput::new(&two_streams);
        (second.stream_index, second.start_s) = (1, 2.0);
        let mut looped = AudioInput::new(&beat);
        (looped.looped, looped.trim_end_s, looped.loop_length_s) = (true, Some(0.5), Some(4.0));
        (looped.loop_curve, looped.envelope) =
            (nsh_media::LoopCurve::Repeat, vec![(0.0, 0.0), (0.25, 1.4), (0.5, 0.0)]);
        let audio = vec![fast, speech, second, looped];
        let size = FrameSize::new(320, 180);
        let output = dir.path().join("features.mp4");
        let mut config = av_config(&output, 120, audio.clone());
        config.loudness = Some((-20.0).into());
        encode(config, (0..120).map(|index| gradient(size, index))).unwrap();
        let reference = dir.path().join("reference.wav");
        nsh_media::encode_audio(&reference, &audio, 4.0, None, Some(&(-20.0).into()), || false).unwrap();
        let ours = nsh_media::decode_mono(&output, 48_000).unwrap();
        let theirs = nsh_media::decode_mono(&reference, 48_000).unwrap();
        let level = |samples: &[f32]| {
            let energy: f32 = samples.iter().map(|sample| sample * sample).sum();
            10.0 * (energy / samples.len() as f32).log10()
        };
        for (index, (ours, theirs)) in
            ours.samples.chunks(24_000).zip(theirs.samples.chunks(24_000)).enumerate().take(8)
        {
            let gap = level(ours) - level(theirs);
            assert!(gap.abs() < 0.6, "half second {index}: the native mix is {gap:.2} dB from ffmpeg's");
        }
    });
}

/// Twenty seconds of 640x360 at 30 fps with two clips that overlap: the audio and the video are written together, so
/// neither stream may stall the other or lose its timing.
#[test]
fn a_long_video_with_overlapping_audio_is_interleaved() {
    if !can_run("a_long_video_with_overlapping_audio_is_interleaved", Codec::H264) {
        return;
    }
    watchdog(|| {
        let dir = tempfile::tempdir().unwrap();
        let (first, second) = (dir.path().join("first.wav"), dir.path().join("second.wav"));
        sine_wav(&first, 440, 15);
        sine_wav(&second, 880, 10);
        let size = FrameSize::new(640, 360);
        let output = dir.path().join("long.mp4");
        let mut config = native_config(&output, size, Fps::new(30, 1), 600, Codec::H264);
        config.audio = vec![audio_clip(&first, 0.0, 1.0), audio_clip(&second, 5.0, 0.5)];
        let summary = encode(config, (0..600).map(|index| gradient(size, index))).unwrap();
        assert_eq!(summary.frames, 600);
        let info = probe(&output).unwrap();
        assert!(info.has_audio);
        assert_eq!(info.frames, 600);
        assert!((info.duration - 20.0).abs() < 0.1, "video duration {}", info.duration);
        let audio = audio_duration(&output);
        assert_audio_ends(audio, 20.0);
    });
}

/// A WAV whose header claims `seconds` of 16-bit stereo 48 kHz audio, with `actual` bytes of samples after it.
fn truncated_wav(path: &std::path::Path, seconds: u32, actual: usize) {
    let claimed = seconds * 48_000 * 4;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + claimed).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&48_000u32.to_le_bytes());
    bytes.extend_from_slice(&192_000u32.to_le_bytes());
    bytes.extend_from_slice(&4u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&claimed.to_le_bytes());
    bytes.extend(std::iter::repeat_n(0x40u8, actual));
    std::fs::write(path, bytes).unwrap();
}

/// A WAV cut off in the middle of its data chunk ends the audio where the file ends. The encode either finishes or
/// fails with a typed error; it must never hang.
#[test]
fn a_wav_cut_off_in_its_data_chunk_never_hangs_the_encode() {
    if !can_run("a_wav_cut_off_in_its_data_chunk_never_hangs_the_encode", Codec::H264) {
        return;
    }
    watchdog(|| {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("cut.wav");
        truncated_wav(&wav, 2, 48_000 * 4 * 3 / 10);
        let size = FrameSize::new(320, 180);
        let output = dir.path().join("cut.mp4");
        let config = av_config(&output, 60, vec![audio_clip(&wav, 0.0, 1.0)]);
        match encode(config, (0..60).map(|index| gradient(size, index))) {
            Ok(summary) => assert_eq!(summary.frames, 60),
            Err(error) => {
                assert!([code::AUDIO, code::IO, code::NATIVE, code::WRITER].contains(&error.code()), "{error}")
            }
        }
    });
}

/// HEVC with alpha is Apple's VideoToolbox format, so no other platform or backend may start it.
#[cfg(not(target_os = "macos"))]
#[test]
fn hevc_alpha_is_refused_off_macos_whatever_the_backend() {
    use nsh_media::Backend;
    let dir = tempfile::tempdir().unwrap();
    for backend in [Backend::Auto, Backend::Ffmpeg, Backend::Native] {
        let error = nsh_media::check_backend(backend, Codec::HevcAlpha).expect_err("HEVC with alpha is refused");
        assert_eq!(error.code(), code::INVALID_CONFIG, "{backend:?}: {error}");
    }
    let output = dir.path().join("refused.mov");
    let config = native_config(&output, FrameSize::new(320, 180), Fps::new(30, 1), 30, Codec::HevcAlpha);
    let error = Encoder::spawn(config).err().expect("the encoder refuses HEVC with alpha");
    assert_eq!(error.code(), code::INVALID_CONFIG, "{error}");
    assert!(!output.exists(), "a refused encode left a file behind");
}
