#[cfg(target_os = "macos")]
mod apple;
mod biquad;
#[cfg(any(target_os = "windows", test))]
mod colour_tags;
mod decode;
mod duck;
mod effects;
mod encoder;
mod error;
mod ffmpeg;
mod frame;
#[cfg(any(target_os = "linux", test))]
mod gstreamer;
mod loudness;
mod master;
mod mix;
mod mp4;
#[cfg(any(target_os = "linux", test))]
mod nvenc_direct;
mod pcm;
mod picture;
mod planes;
mod probe;
mod sound;
mod still;
mod stretch;
mod synth;
mod time;
mod tone;
mod util;
#[cfg(any(target_os = "windows", test))]
mod windows;
mod writer;
mod yuv;

#[cfg(target_os = "macos")]
pub use apple::{
    AppleCancel, AppleEncoder, ApplePixelBuffer, ApplePixelFormat, ApplePixelPool, VtEncodedParams,
    VtPassthroughEncoder,
};
pub use decode::{
    AudioShape, DecodeMode, DecoderKill, Decoders, HARD_DECODER_CAP, HwDecodeBackend, HwDecodePlaneFormat,
    HwDecodeProbe, HwDecodeSelection, MediaShape, ScaledPictures, SourceInfo, VideoShape, VideoSource,
    probe_hw_decoders, probe_hw_decoders_with, probe_shape, probe_source, read_ffmpeg, resolve_hw_decode,
    resolve_hw_decode_with,
};
pub use duck::{ActiveClip, Duck, LoopCurve, active_clips, source_seconds};
pub use effects::{Compress, EFFECTS_VERSION, Effects, EqBand, EqKind, Reverb, effected_wav};
pub use encoder::{Backend, Encoder, EncoderCancel, SphericalProjection, check_backend};
pub use error::{MediaError, code};
pub use ffmpeg::{
    AudioInput, Codec, Container, EncodeSummary, EncoderConfig, FfmpegEncoder, FfmpegProcess, Hardware, Loudness,
    MAX_PLAYBACK_RATE, MIN_FFMPEG, MIN_PLAYBACK_RATE, PixelFormat, Preset, SubtitleTrack, Tune, WholeMix,
    add_subtitles, default_bitrate_bps, encode_audio, encode_segment_audio, encode_webp, ffmpeg_binary,
    ffmpeg_installed, ffmpeg_version, join_segments, join_segments_with_audio, resolve_hardware, subtitle_codec,
};
pub use frame::{BufferPool, Frame, FrameLayout};
#[cfg(target_os = "linux")]
pub use gstreamer::GStreamerEncoder;
pub use mp4::{inject_spherical_metadata, splice_mp4};
#[cfg(target_os = "linux")]
pub use nvenc_direct::{
    ExternalMemorySlotSpec, NvencCancel, NvencDirectEncoder, NvencPixelBuffer, NvencPixelPool, nvenc_direct_probe,
    nvenc_direct_supports_config, nvenc_pitch,
};
pub use pcm::{MAX_DECODE_SECONDS, Pcm, decode_mono};
pub use picture::{Picture, View};
pub use probe::{MediaInfo, ProbeInfo, ffprobe_binary, media_info, probe};
pub use sound::SoundReader;
pub use still::{
    ImageSequence, convert_still, crop, encode_jpeg, encode_png, flatten_over_black, write_jpeg, write_png,
};
pub use stretch::sped_up_mono;
pub use synth::{SFX, Sfx};
pub use time::{Fps, FrameSize};
pub use tone::ToneMapping;
#[cfg(target_os = "windows")]
pub use windows::WindowsEncoder;
pub use writer::{FrameSender, OrderedWriter, WRITER_STOPPED};
pub use yuv::{nv12_from_premultiplied, nv12_from_straight, yuv420p_from_premultiplied, yuv420p_from_straight};

pub const USER_LOG_TARGET: &str = "supermotion";
