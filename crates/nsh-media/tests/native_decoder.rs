#![cfg(target_os = "macos")]

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use nsh_media::{
    AppleEncoder, Codec, DecoderKill, Decoders, EncoderConfig, Fps, Frame, FrameSize, VideoSource, ffmpeg_binary,
    ffmpeg_installed,
};

const NOISY: &str = "testsrc2=s=320x240:r=30:d=2,noise=alls=12:allf=t";

fn clip(dir: &Path, name: &str, filter: &str, args: &[&str]) -> PathBuf {
    let output = Command::new(ffmpeg_binary())
        .current_dir(dir)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", filter])
        .args(args)
        .arg(name)
        .output()
        .expect("ffmpeg runs");
    assert!(output.status.success(), "{name}: {}", String::from_utf8_lossy(&output.stderr));
    dir.join(name)
}

fn copy_from(dir: &Path, source: &str, before: &[&str], after: &[&str], name: &str) -> PathBuf {
    let output = Command::new(ffmpeg_binary())
        .current_dir(dir)
        .args(["-v", "error", "-y"])
        .args(before)
        .args(["-i", source, "-c", "copy"])
        .args(after)
        .arg(name)
        .output()
        .expect("ffmpeg runs");
    assert!(output.status.success(), "{name}: {}", String::from_utf8_lossy(&output.stderr));
    dir.join(name)
}

fn both(path: &Path) -> (VideoSource, VideoSource) {
    let ffmpeg = VideoSource::open(path, &DecoderKill::default()).expect("ffprobe reads it");
    let native = VideoSource::open_native(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    (ffmpeg, native)
}

fn assert_same_timeline(path: &Path, (ffmpeg, native): &(VideoSource, VideoSource)) {
    let (ffmpeg, native) = (ffmpeg.info(), native.info());
    let name = path.display();
    assert_eq!((native.width, native.height), (ffmpeg.width, ffmpeg.height), "{name}");
    assert_eq!(native.codec, ffmpeg.codec, "{name}");
    assert_eq!(native.pts, ffmpeg.pts, "{name}");
    assert_eq!(native.keys, ffmpeg.keys, "{name}");
    assert_eq!(native.has_audio, ffmpeg.has_audio, "{name}");
    assert_eq!(native.is_hdr(), ffmpeg.is_hdr(), "{name}");
}

fn assert_same_pixels(path: &Path) {
    let sources = both(path);
    assert_same_timeline(path, &sources);
    let mut decoders = Decoders::new(DecoderKill::default(), 4);
    let frames = sources.0.info().frames();
    let order = (0..frames).chain([frames - 1, frames / 2, 1, frames / 3]);
    for k in order {
        let ffmpeg = decoders.frame(&sources.0, k).expect("ffmpeg decodes");
        let native = decoders.frame(&sources.1, k).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        assert_eq!((native.width(), native.height()), (ffmpeg.width(), ffmpeg.height()));
        if native.rgba() != ffmpeg.rgba() {
            let worst = native.rgba().iter().zip(ffmpeg.rgba().iter()).map(|(a, b)| a.abs_diff(*b)).max();
            panic!("{} frame {k} differs by up to {worst:?}", path.display());
        }
    }
}

fn psnr(path: &Path, k: usize) -> f64 {
    let sources = both(path);
    assert_same_timeline(path, &sources);
    let mut decoders = Decoders::new(DecoderKill::default(), 4);
    let ffmpeg = decoders.frame(&sources.0, k).expect("ffmpeg decodes");
    let native = decoders.frame(&sources.1, k).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let squares = native.rgba().iter().zip(ffmpeg.rgba().iter()).map(|(a, b)| f64::from(a.abs_diff(*b)).powi(2));
    let mean = squares.sum::<f64>() / native.rgba().len() as f64;
    10.0 * (255.0f64.powi(2) / mean.max(1e-9)).log10()
}

#[test]
fn h264_and_hevc_frames_are_the_ones_ffmpeg_gives() {
    if !ffmpeg_installed() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let b_frames = ["-c:v", "libx264", "-bf", "3", "-g", "15", "-pix_fmt", "yuv420p"];
    assert_same_pixels(&clip(dir, "h264.mp4", NOISY, &b_frames));
    let ntsc = "testsrc2=s=322x182:r=24000/1001:d=2";
    let tagged = ["-c:v", "libx264", "-pix_fmt", "yuv420p", "-colorspace", "bt709", "-color_primaries", "bt709"];
    assert_same_pixels(&clip(dir, "ntsc.mov", ntsc, &tagged));
    let hevc = ["-c:v", "libx265", "-x265-params", "log-level=error", "-tag:v", "hvc1"];
    assert_same_pixels(&clip(dir, "hevc.mp4", NOISY, &[&hevc[..], &["-pix_fmt", "yuv420p"]].concat()));
    assert_same_pixels(&clip(dir, "ten.mp4", NOISY, &[&hevc[..], &["-pix_fmt", "yuv420p10le"]].concat()));
    let full = format!("{NOISY},scale=out_range=pc,format=yuv420p");
    assert_same_pixels(&clip(dir, "full.mp4", &full, &["-c:v", "libx264", "-color_range", "pc"]));
}

#[test]
fn trimmed_turned_and_stretched_clips_match_ffmpeg() {
    if !ffmpeg_installed() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let args = ["-c:v", "libx264", "-bf", "2", "-g", "20", "-pix_fmt", "yuv420p"];
    let plain = clip(dir, "plain.mp4", NOISY, &args);
    assert_same_pixels(&plain);
    assert_same_pixels(&copy_from(dir, "plain.mp4", &["-ss", "0.9"], &[], "trimmed.mp4"));
    assert_same_pixels(&copy_from(dir, "plain.mp4", &["-itsoffset", "0.5"], &[], "late.mp4"));
    for turn in ["90", "180", "270"] {
        let name = format!("turned{turn}.mp4");
        assert_same_pixels(&copy_from(dir, "plain.mp4", &["-display_rotation", turn], &[], &name));
    }
    let wide = format!("{NOISY},setsar=4/3");
    assert_same_pixels(&clip(dir, "wide.mp4", &wide, &args));
}

#[test]
fn hdr_and_prores_clips_are_close_to_ffmpeg() {
    if !ffmpeg_installed() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    for (name, transfer) in [("pq.mp4", "smpte2084"), ("hlg.mov", "arib-std-b67")] {
        let filter = format!("{NOISY},format=yuv420p10le");
        let parameters = format!(
            "log-level=error:colorprim=bt2020:transfer={transfer}:colormatrix=bt2020nc:max-cll=600,200:\
             master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(8000000,50)"
        );
        let path = clip(
            dir,
            name,
            &filter,
            &[
                "-c:v",
                "libx265",
                "-x265-params",
                &parameters,
                "-tag:v",
                "hvc1",
                "-color_primaries",
                "bt2020",
                "-color_trc",
                transfer,
                "-colorspace",
                "bt2020nc",
            ],
        );
        assert_same_pixels(&path);
        assert!(VideoSource::open_native(&path).unwrap().info().is_hdr());
    }
    for (profile, format) in [("3", "yuv422p10le"), ("4", "yuva444p10le")] {
        let filter = format!("{NOISY},format={format}");
        let path = clip(dir, &format!("prores{profile}.mov"), &filter, &["-c:v", "prores_ks", "-profile:v", profile]);
        let db = psnr(&path, 20);
        assert!(db > 50.0, "ProRes profile {profile} is {db:.1} dB from ffmpeg");
    }
}

#[test]
fn a_codec_apple_does_not_read_is_named_with_the_way_out() {
    if !ffmpeg_installed() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = clip(dir.path(), "clip.mov", "testsrc2=s=64x64:d=0.2", &["-c:v", "qtrle"]);
    let error = VideoSource::open_native(&path).unwrap_err().to_string();
    assert!(error.contains("install ffmpeg"), "{error}");
}

#[test]
fn hevc_with_alpha_keeps_its_alpha() {
    if !ffmpeg_installed() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("alpha.mov");
    let size = FrameSize::new(320, 240);
    let config = EncoderConfig::new(&path, size, Fps::new(30, 1), 6, Codec::HevcAlpha);
    let mut encoder = AppleEncoder::new(config).unwrap();
    for _ in 0..6 {
        encoder.write_frame(&Frame::filled(size, [200, 40, 60, 128])).unwrap();
    }
    encoder.finish().unwrap();
    let mut decoders = Decoders::new(DecoderKill::default(), 2);
    let native = decoders.frame(&VideoSource::open_native(&path).unwrap(), 3).unwrap();
    let ffmpeg = decoders.frame(&both(&path).0, 3).unwrap();
    assert!(native.rgba() == ffmpeg.rgba(), "ffmpeg reads another picture");
    let shown = &native.rgba()[..4];
    assert!(shown.iter().zip([200, 40, 60, 128]).all(|(a, b)| a.abs_diff(b) <= 5), "straight RGBA is {shown:?}");
}
