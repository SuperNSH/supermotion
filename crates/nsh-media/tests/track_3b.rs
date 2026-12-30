use std::process::Command;

use nsh_media::{
    Backend, Codec, DecodeMode, DecoderKill, Decoders, Encoder, EncoderConfig, Fps, Frame, FrameSize, Hardware,
    HwDecodeBackend, HwDecodeProbe, SphericalProjection, VideoSource, default_bitrate_bps, ffmpeg_binary,
    ffmpeg_installed, ffprobe_binary, inject_spherical_metadata, probe_hw_decoders_with, resolve_hardware,
    resolve_hw_decode_with,
};

#[test]
fn resolution_scaled_bitrates_cover_320x180_through_4k60_and_preserve_overrides() {
    assert_eq!(default_bitrate_bps(1920, 1080, Fps::new(30, 1), Codec::H264), 12_000_000);
    let tiny = default_bitrate_bps(320, 180, Fps::new(30, 1), Codec::H264);
    assert!((500_000..=2_000_000).contains(&tiny), "320x180@30={tiny}");
    let hd720 = default_bitrate_bps(1280, 720, Fps::new(30, 1), Codec::H264);
    assert!(hd720 > tiny && hd720 < 12_000_000, "720p30={hd720}");
    let uhd60 = default_bitrate_bps(3840, 2160, Fps::new(60, 1), Codec::H264);
    assert!((35_000_000..=50_000_000).contains(&uhd60), "4k60={uhd60}");
    let uhd60_hevc = default_bitrate_bps(3840, 2160, Fps::new(60, 1), Codec::Hevc);
    assert!((35_000_000..=50_000_000).contains(&uhd60_hevc), "4k60 hevc={uhd60_hevc}");

    let mut cfg = EncoderConfig::new("out.mp4", FrameSize::new(3840, 2160), Fps::new(60, 1), 30, Codec::H264);
    cfg.hardware = Hardware::Software;
    cfg.bitrate = Some(7_500_000);
    let args: Vec<String> = cfg.arguments().unwrap().into_iter().map(|s| s.to_string_lossy().into_owned()).collect();
    assert!(args.windows(2).any(|w| w == ["-b:v", "7500000"]), "{args:?}");
    assert!(!args.iter().any(|a| a == "-crf"), "{args:?}");

    let mut crf_cfg = EncoderConfig::new("out.mp4", FrameSize::new(3840, 2160), Fps::new(60, 1), 30, Codec::H264);
    crf_cfg.hardware = Hardware::Software;
    crf_cfg.crf = Some(21);
    let crf_args: Vec<String> =
        crf_cfg.arguments().unwrap().into_iter().map(|s| s.to_string_lossy().into_owned()).collect();
    assert!(crf_args.windows(2).any(|w| w == ["-crf", "21"]), "{crf_args:?}");
    assert!(!crf_args.iter().any(|a| a == "-b:v"), "{crf_args:?}");
}

#[test]
fn hw_decode_probing_handles_strict_vs_auto_modes() {
    let probe = probe_hw_decoders_with(
        &["videotoolbox".into(), "cuda".into(), "d3d11va".into()],
        &["h264_cuvid".into(), "hevc_cuvid".into()],
        &[HwDecodeBackend::VideoToolbox, HwDecodeBackend::Nvdec, HwDecodeBackend::D3d11va],
        |_, _| true,
    );
    assert_eq!(probe.available_backends.len(), 3);

    let unavailable = HwDecodeProbe {
        hwaccels: Vec::new(),
        cuvid_decoders: Vec::new(),
        available_backends: Vec::new(),
        uses_cuvid: false,
    };
    assert!(
        resolve_hw_decode_with(
            "h264",
            "yuv420p",
            1920,
            1080,
            false,
            DecodeMode::StrictHardware,
            HwDecodeBackend::Auto,
            &unavailable,
        )
        .is_err()
    );
    assert_eq!(
        resolve_hw_decode_with(
            "h264",
            "yuv420p",
            1920,
            1080,
            false,
            DecodeMode::Auto,
            HwDecodeBackend::Auto,
            &unavailable,
        )
        .unwrap(),
        None
    );
    assert_eq!(
        resolve_hw_decode_with(
            "h264",
            "yuv420p",
            1920,
            1080,
            false,
            DecodeMode::SoftwareOnly,
            HwDecodeBackend::VideoToolbox,
            &probe,
        )
        .unwrap(),
        None
    );
}

#[test]
fn explicit_hardware_encoders_reject_unavailable_backends_without_silent_fallback() {
    if cfg!(target_os = "macos") {
        assert!(resolve_hardware(Codec::H264, Hardware::Nvenc).is_err());
        assert!(resolve_hardware(Codec::H264, Hardware::Qsv).is_err());
        assert!(resolve_hardware(Codec::H264, Hardware::Amf).is_err());
        assert!(resolve_hardware(Codec::H264, Hardware::Vaapi).is_err());
    } else if cfg!(target_os = "windows") {
        assert!(resolve_hardware(Codec::H264, Hardware::VideoToolbox).is_err());
        assert!(resolve_hardware(Codec::H264, Hardware::Vaapi).is_err());
    } else if cfg!(target_os = "linux") {
        assert!(resolve_hardware(Codec::H264, Hardware::VideoToolbox).is_err());
    }
}

#[test]
fn spherical_metadata_round_trips_through_mp4_moov_and_ffprobe() {
    if !ffmpeg_installed() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let size = FrameSize::new(128, 64);
    let fps = Fps::new(30, 1);
    for (projection, expected_stereo) in [
        (SphericalProjection::Equirectangular, "2D"),
        (SphericalProjection::Mono, "2D"),
        (SphericalProjection::TopBottom, "top and bottom"),
        (SphericalProjection::LeftRight, "side by side"),
    ] {
        let out = dir.path().join(format!("{}.mp4", projection.as_str()));
        let mut cfg = EncoderConfig::new(&out, size, fps, 2, Codec::H264);
        cfg.backend = Backend::Ffmpeg;
        cfg.hardware = Hardware::Software;
        cfg.spherical = Some(projection);

        let mut enc = Encoder::spawn(cfg).unwrap();
        let frame = Frame::filled(size, [32, 128, 220, 255]);
        enc.write_frame(&frame).unwrap();
        enc.write_frame(&frame).unwrap();
        let summary = enc.finish().unwrap();
        assert_eq!(summary.frames, 2);

        let bytes = std::fs::read(&out).unwrap();
        assert!(bytes.windows(4).any(|w| w == b"sv3d"), "sv3d missing for {projection}");
        assert!(bytes.windows(4).any(|w| w == b"st3d"), "st3d missing for {projection}");
        assert!(bytes.windows(4).any(|w| w == b"equi"), "equi missing for {projection}");

        let ffprobe_out = Command::new(ffprobe_binary())
            .args(["-v", "error", "-show_streams", "-of", "json"])
            .arg(&out)
            .output()
            .unwrap();
        assert!(ffprobe_out.status.success(), "{}", String::from_utf8_lossy(&ffprobe_out.stderr));
        let json: serde_json::Value = serde_json::from_slice(&ffprobe_out.stdout).unwrap();
        let side_data = json["streams"][0]["side_data_list"].as_array().expect("side_data_list present");
        let has_spherical = side_data.iter().any(|entry| {
            entry["side_data_type"].as_str() == Some("Spherical Mapping")
                && entry["projection"].as_str() == Some("equirectangular")
        });
        assert!(has_spherical, "missing Spherical Mapping in {side_data:?}");
        let has_stereo = side_data.iter().any(|entry| {
            entry["side_data_type"].as_str() == Some("Stereo 3D") && entry["type"].as_str() == Some(expected_stereo)
        });
        assert!(has_stereo, "missing Stereo 3D ({expected_stereo}) in {side_data:?}");

        let repatched = dir.path().join(format!("{}-repatch.mp4", projection.as_str()));
        std::fs::copy(&out, &repatched).unwrap();
        inject_spherical_metadata(&repatched, SphericalProjection::TopBottom).unwrap();
        let repatch_probe = Command::new(ffprobe_binary())
            .args(["-v", "error", "-show_streams", "-of", "json"])
            .arg(&repatched)
            .output()
            .unwrap();
        assert!(repatch_probe.status.success());
    }
}

#[test]
fn hw_decode_produces_frames_when_ffmpeg_and_platform_hw_are_present() {
    if !ffmpeg_installed() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("sample.mp4");
    let generated = Command::new(ffmpeg_binary())
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=256x256:d=0.2:r=10",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-frames:v",
            "2",
        ])
        .arg(&clip)
        .output()
        .unwrap();
    if !generated.status.success() {
        return;
    }

    let killer = DecoderKill::default();
    let source = VideoSource::open_with_hw(&clip, &killer, DecodeMode::Auto, HwDecodeBackend::Auto).unwrap();
    let mut decoders = Decoders::new(killer, 1).with_hw_decode(DecodeMode::Auto, HwDecodeBackend::Auto);
    let pic = decoders.frame(&source, 0).unwrap();
    assert_eq!((pic.width(), pic.height()), (256, 256));
    let raw = decoders.raw_frame(&source, 0).unwrap().expect("raw planes buffered");
    assert_eq!(raw.len(), 256 * 256 * 3 / 2);
}
