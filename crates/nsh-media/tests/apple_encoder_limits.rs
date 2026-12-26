#![cfg(target_os = "macos")]

mod common;

use std::sync::{Mutex, PoisonError};

use common::{can_run, encode, gradient, native_config, watchdog};
use nsh_media::{Codec, Encoder, Fps, FrameSize};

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
            dropped.write_frame(&gradient(size, index)).unwrap();
        }
    });
}
