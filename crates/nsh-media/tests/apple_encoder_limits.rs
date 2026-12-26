#![cfg(target_os = "macos")]

mod common;

use std::sync::{Mutex, PoisonError};

use common::{can_run, encode, first_frame_rgba, gradient, native_config, watchdog};
use nsh_media::{Codec, Encoder, Fps, Frame, FrameSize, probe};

const ENCODER_SESSIONS: usize = 32;

static HARDWARE: Mutex<()> = Mutex::new(());

#[test]
fn a_thread_that_encodes_or_drops_many_videos_keeps_none_of_the_hardware() {
    let _hardware = HARDWARE.lock().unwrap_or_else(PoisonError::into_inner);
    if !can_run("a_thread_that_encodes_or_drops_many_videos_keeps_none_of_the_hardware", Codec::H264) {
        return;
    }
    watchdog(|| {
        let dir = tempfile::tempdir().unwrap();
        let size = FrameSize::new(320, 180);
        for index in 0..ENCODER_SESSIONS + 4 {
            let config = |name: &str, frames: u64| {
                let output = dir.path().join(format!("{name}-{index}.mp4"));
                native_config(&output, size, Fps::new(30, 1), frames, Codec::H264)
            };
            encode(config("finished", 1), [gradient(size, index)])
                .unwrap_or_else(|error| panic!("encode {index}: {error}"));
            let mut dropped =
                Encoder::spawn(config("dropped", 9)).unwrap_or_else(|error| panic!("dropped encode {index}: {error}"));
            assert!(dropped.zero_copy_pool().is_some());
            dropped.write_frame(&gradient(size, index)).unwrap();
        }
    });
}

#[test]
fn hevc_stays_8_bit_with_true_colours_when_every_hardware_encoder_is_taken() {
    let _hardware = HARDWARE.lock().unwrap_or_else(PoisonError::into_inner);
    if !can_run("hevc_stays_8_bit_with_true_colours_when_every_hardware_encoder_is_taken", Codec::Hevc) {
        return;
    }
    watchdog(|| {
        let dir = tempfile::tempdir().unwrap();
        let size = FrameSize::new(320, 180);
        let colour = [200, 60, 20, 255];
        let open: Vec<_> = (0..ENCODER_SESSIONS + 2)
            .map(|index| {
                let output = dir.path().join(format!("{index}.mp4"));
                let config = native_config(&output, size, Fps::new(30, 1), 1, Codec::Hevc);
                let mut encoder = Encoder::spawn(config).unwrap();
                encoder.write_frame(&Frame::filled(size, colour)).unwrap();
                (output, encoder)
            })
            .collect();
        for (index, (output, encoder)) in open.into_iter().enumerate() {
            encoder.finish().unwrap();
            let format = probe(&output).unwrap().pix_fmt;
            assert!(["yuv420p", "yuvj420p"].contains(&format.as_str()), "video {index} is {format}");
            let pixel = &first_frame_rgba(&output, size)[(90 * 320 + 160) * 4..][..3];
            let off = pixel.iter().zip(colour).map(|(got, want)| got.abs_diff(want)).max();
            assert!(off <= Some(4), "video {index} ({format}) shows {pixel:?}");
        }
    });
}
