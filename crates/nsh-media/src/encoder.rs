use std::{fmt, str::FromStr};

#[cfg(any(target_os = "macos", test))]
use crate::Container;
#[cfg(target_os = "macos")]
use crate::apple::{AppleCancel, AppleEncoder, VtPassthroughEncoder};
#[cfg(target_os = "linux")]
use crate::gstreamer::GStreamerEncoder;
#[cfg(target_os = "linux")]
use crate::nvenc_direct::{NvencCancel, NvencDirectEncoder};
#[cfg(target_os = "windows")]
use crate::windows::WindowsEncoder;
use crate::{
    Codec, EncodeSummary, EncoderConfig, FfmpegEncoder, FfmpegProcess, Frame, FrameLayout, Hardware, MediaError,
};
#[cfg(target_os = "windows")]
use std::sync::{Arc, atomic::AtomicBool};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backend {
    #[default]
    Auto,
    Ffmpeg,
    Native,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SphericalProjection {
    Equirectangular,
    Mono,
    TopBottom,
    LeftRight,
}

impl SphericalProjection {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Equirectangular => "equirectangular",
            Self::Mono => "mono",
            Self::TopBottom => "top-bottom",
            Self::LeftRight => "left-right",
        }
    }

    pub(crate) fn stereo_mode(self) -> u8 {
        match self {
            Self::Equirectangular | Self::Mono => 0,
            Self::TopBottom => 1,
            Self::LeftRight => 2,
        }
    }
}

impl fmt::Display for SphericalProjection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SphericalProjection {
    type Err = MediaError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text.trim().to_ascii_lowercase().as_str() {
            "equirectangular" => Ok(Self::Equirectangular),
            "mono" => Ok(Self::Mono),
            "top-bottom" | "top_bottom" => Ok(Self::TopBottom),
            "left-right" | "left_right" => Ok(Self::LeftRight),
            other => Err(MediaError::invalid_config(format!(
                "unsupported spherical projection '{other}'; expected equirectangular, mono, top-bottom or left-right"
            ))),
        }
    }
}

pub enum Encoder {
    Ffmpeg(Box<FfmpegEncoder>),
    #[cfg(target_os = "macos")]
    Apple(Box<AppleEncoder>),
    #[cfg(target_os = "macos")]
    ApplePassthrough(Box<VtPassthroughEncoder>),
    #[cfg(target_os = "windows")]
    Windows(Box<WindowsEncoder>),
    #[cfg(target_os = "linux")]
    GStreamer(Box<GStreamerEncoder>),
    #[cfg(target_os = "linux")]
    NvencDirect(Box<NvencDirectEncoder>),
}

impl Encoder {
    pub fn spawn(config: EncoderConfig) -> Result<Self, MediaError> {
        match config.backend {
            Backend::Ffmpeg => FfmpegEncoder::spawn(config).map(|encoder| Self::Ffmpeg(Box::new(encoder))),
            Backend::Native => {
                check_backend(Backend::Native, config.codec)?;
                reject_ffmpeg_only(&config)?;
                native(config)
            }
            Backend::Auto => {
                #[cfg(target_os = "macos")]
                if should_prefer_apple_zero_copy(&config) {
                    match VtPassthroughEncoder::new(config.clone()) {
                        Ok(encoder) => return Ok(Self::ApplePassthrough(Box::new(encoder))),
                        Err(error) => {
                            log::debug!("apple zero-copy auto-selection fell back to ffmpeg: {error}");
                        }
                    }
                }
                let native_supported = native_codec_supported(config.codec);
                let mut fallback = config.clone();
                fallback.input = FrameLayout::Rgba;
                match FfmpegEncoder::spawn(config) {
                    Ok(encoder) => Ok(Self::Ffmpeg(Box::new(encoder))),
                    Err(error)
                        if error.code() == crate::code::FFMPEG_NOT_FOUND && native_supported && ffmpeg_path_unset() =>
                    {
                        if fallback.hardware == Hardware::Auto {
                            reject_ffmpeg_only(&fallback)?;
                            native(fallback)
                        } else {
                            Err(MediaError::invalid_config(
                                "--hardware needs ffmpeg, which is not installed; install ffmpeg, or drop --hardware to use the native encoder",
                            ))
                        }
                    }
                    Err(error) => Err(error),
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    pub fn spawn_nvenc_direct(
        config: EncoderConfig,
        vulkan_device_uuid: [u8; 16],
        alloc_slot: impl FnMut(u32, u32, u32) -> Result<crate::ExternalMemorySlotSpec, String>,
    ) -> Result<Self, MediaError> {
        NvencDirectEncoder::spawn(config, vulkan_device_uuid, alloc_slot)
            .map(|encoder| Self::NvencDirect(Box::new(encoder)))
    }

    pub fn config(&self) -> &EncoderConfig {
        match self {
            Self::Ffmpeg(encoder) => encoder.config(),
            #[cfg(target_os = "macos")]
            Self::Apple(encoder) => encoder.config(),
            #[cfg(target_os = "macos")]
            Self::ApplePassthrough(encoder) => encoder.config(),
            #[cfg(target_os = "windows")]
            Self::Windows(encoder) => encoder.config(),
            #[cfg(target_os = "linux")]
            Self::GStreamer(encoder) => encoder.config(),
            #[cfg(target_os = "linux")]
            Self::NvencDirect(encoder) => encoder.config(),
        }
    }

    pub fn encoder_name(&self) -> &'static str {
        match self {
            Self::Ffmpeg(encoder) => encoder.encoder_name(),
            #[cfg(target_os = "macos")]
            Self::Apple(_) | Self::ApplePassthrough(_) => "apple_videotoolbox",
            #[cfg(target_os = "windows")]
            Self::Windows(_) => "windows_mf",
            #[cfg(target_os = "linux")]
            Self::GStreamer(_) => "gstreamer",
            #[cfg(target_os = "linux")]
            Self::NvencDirect(_) => "nvenc_direct",
        }
    }

    pub fn write_frame(&mut self, frame: &Frame) -> Result<(), MediaError> {
        match self {
            Self::Ffmpeg(encoder) => encoder.write_frame(frame),
            #[cfg(target_os = "macos")]
            Self::Apple(encoder) => {
                let is_420v = frame.layout() == FrameLayout::Nv12
                    && frame.apple_pixel_buffer().is_some_and(crate::apple::ApplePixelBuffer::is_420v);
                if frame.layout() != FrameLayout::Rgba && !is_420v {
                    return Err(MediaError::invalid_frame("the native encoders take straight RGBA frames"));
                }
                encoder.write_frame(frame)
            }
            #[cfg(target_os = "macos")]
            Self::ApplePassthrough(encoder) => {
                if !matches!(frame.layout(), FrameLayout::Rgba | FrameLayout::Nv12) {
                    return Err(MediaError::invalid_frame("the native encoders take straight RGBA frames"));
                }
                encoder.write_frame(frame)
            }
            #[cfg(target_os = "linux")]
            Self::NvencDirect(encoder) => encoder.write_frame(frame),
            #[cfg(target_os = "windows")]
            Self::Windows(encoder) => {
                if frame.layout() != FrameLayout::Rgba {
                    return Err(MediaError::invalid_frame("the native encoders take straight RGBA frames"));
                }
                encoder.write_frame(frame)
            }
            #[cfg(target_os = "linux")]
            Self::GStreamer(encoder) => {
                if frame.layout() != FrameLayout::Rgba {
                    return Err(MediaError::invalid_frame("the native encoders take straight RGBA frames"));
                }
                encoder.write_frame(frame)
            }
        }
    }

    pub fn finish(self) -> Result<EncodeSummary, MediaError> {
        match self {
            Self::Ffmpeg(encoder) => encoder.finish(),
            #[cfg(target_os = "macos")]
            Self::Apple(encoder) => encoder.finish(),
            #[cfg(target_os = "macos")]
            Self::ApplePassthrough(encoder) => encoder.finish(),
            #[cfg(target_os = "windows")]
            Self::Windows(encoder) => encoder.finish(),
            #[cfg(target_os = "linux")]
            Self::GStreamer(encoder) => encoder.finish(),
            #[cfg(target_os = "linux")]
            Self::NvencDirect(encoder) => encoder.finish(),
        }
    }

    #[cfg(target_os = "macos")]
    pub fn zero_copy_pool(&self) -> Option<crate::ApplePixelPool> {
        match self {
            Self::Apple(encoder) => encoder.zero_copy_pool(),
            Self::ApplePassthrough(encoder) => encoder.zero_copy_pool(),
            _ => None,
        }
    }

    #[cfg(target_os = "macos")]
    pub fn zero_copy_420v_pool(&self) -> Option<crate::ApplePixelPool> {
        match self {
            Self::Apple(encoder) => encoder.zero_copy_420v_pool(),
            Self::ApplePassthrough(encoder) => encoder.zero_copy_420v_pool(),
            _ => None,
        }
    }

    #[cfg(target_os = "linux")]
    pub fn zero_copy_nvenc_pool(&self) -> Option<crate::NvencPixelPool> {
        match self {
            Self::NvencDirect(encoder) => Some(encoder.pool()),
            _ => None,
        }
    }

    pub fn cancel_handle(&self) -> EncoderCancel {
        match self {
            Self::Ffmpeg(encoder) => EncoderCancel::Ffmpeg(encoder.process()),
            #[cfg(target_os = "macos")]
            Self::Apple(encoder) => EncoderCancel::Apple(encoder.cancel_handle()),
            #[cfg(target_os = "macos")]
            Self::ApplePassthrough(encoder) => EncoderCancel::Apple(encoder.cancel_handle()),
            #[cfg(target_os = "windows")]
            Self::Windows(encoder) => EncoderCancel::Windows(encoder.cancel_flag()),
            #[cfg(target_os = "linux")]
            Self::GStreamer(encoder) => EncoderCancel::GStreamer(encoder.process()),
            #[cfg(target_os = "linux")]
            Self::NvencDirect(encoder) => EncoderCancel::NvencDirect(encoder.cancel_handle()),
        }
    }
}

impl From<FfmpegEncoder> for Encoder {
    fn from(encoder: FfmpegEncoder) -> Self {
        Self::Ffmpeg(Box::new(encoder))
    }
}

#[cfg(target_os = "linux")]
impl From<NvencDirectEncoder> for Encoder {
    fn from(encoder: NvencDirectEncoder) -> Self {
        Self::NvencDirect(Box::new(encoder))
    }
}

#[derive(Clone, Debug)]
pub enum EncoderCancel {
    Ffmpeg(FfmpegProcess),
    #[cfg(target_os = "macos")]
    Apple(AppleCancel),
    #[cfg(target_os = "windows")]
    Windows(Arc<AtomicBool>),
    #[cfg(target_os = "linux")]
    GStreamer(FfmpegProcess),
    #[cfg(target_os = "linux")]
    NvencDirect(NvencCancel),
}

impl EncoderCancel {
    pub fn kill(&self) {
        match self {
            Self::Ffmpeg(process) => process.kill(),
            #[cfg(target_os = "macos")]
            Self::Apple(cancel) => cancel.kill(),
            #[cfg(target_os = "windows")]
            Self::Windows(flag) => flag.store(true, std::sync::atomic::Ordering::Release),
            #[cfg(target_os = "linux")]
            Self::GStreamer(process) => process.kill(),
            #[cfg(target_os = "linux")]
            Self::NvencDirect(cancel) => cancel.kill(),
        }
    }
}

fn reject_ffmpeg_only(config: &EncoderConfig) -> Result<(), MediaError> {
    if config.input != FrameLayout::Rgba {
        return Err(MediaError::invalid_config(format!(
            "{} frames need the ffmpeg encoder; use --encoder ffmpeg",
            config.input.as_str()
        )));
    }
    match config.ffmpeg_only_option() {
        Some(flag) => Err(MediaError::invalid_config(format!("{flag} needs ffmpeg; use --encoder ffmpeg"))),
        None => Ok(()),
    }
}

#[cfg(any(target_os = "macos", test))]
fn prefers_apple_zero_copy_with(config: &EncoderConfig, ffmpeg_unset: bool, vt_selected: bool) -> bool {
    ffmpeg_unset
        && vt_selected
        && config.backend == Backend::Auto
        && config.ffmpeg_only_option().is_none()
        && matches!(config.hardware, Hardware::Auto | Hardware::VideoToolbox)
        && matches!(config.input, FrameLayout::Rgba | FrameLayout::Nv12)
        && matches!(config.codec, Codec::H264 | Codec::Hevc)
        && matches!(config.container(), Ok(Container::Mp4 | Container::Mov))
        && config.pix_fmt.is_none_or(|format| format == config.codec.default_pix_fmt())
        && !(config.bitrate.is_none() && config.crf == Some(0))
}

#[cfg(target_os = "macos")]
fn should_prefer_apple_zero_copy(config: &EncoderConfig) -> bool {
    let vt_selected = config.hardware == Hardware::VideoToolbox
        || matches!(crate::resolve_hardware(config.codec, config.hardware), Ok(Hardware::VideoToolbox));
    prefers_apple_zero_copy_with(config, ffmpeg_path_unset(), vt_selected)
}

fn ffmpeg_path_unset() -> bool {
    std::env::var_os("FFMPEG").is_none_or(|value| value.is_empty())
}

const NATIVE_PLATFORM: bool = cfg!(any(target_os = "macos", target_os = "windows", target_os = "linux"));

fn native_codec_supported(codec: Codec) -> bool {
    match codec {
        Codec::H264 | Codec::Hevc => NATIVE_PLATFORM,
        Codec::HevcAlpha | Codec::ProRes422 | Codec::ProRes4444 => cfg!(target_os = "macos"),
        Codec::Vp9 => cfg!(target_os = "linux"),
        Codec::ProResProxy
        | Codec::ProResLt
        | Codec::ProRes422Standard
        | Codec::Av1
        | Codec::WebpAnim
        | Codec::Apng
        | Codec::Gif => false,
    }
}

pub fn check_backend(backend: Backend, codec: Codec) -> Result<(), MediaError> {
    if codec == Codec::HevcAlpha && !cfg!(target_os = "macos") {
        return Err(MediaError::invalid_config("HEVC with alpha needs macOS; use prores4444 for alpha elsewhere"));
    }
    if backend != Backend::Native {
        return Ok(());
    }
    if !NATIVE_PLATFORM {
        return Err(MediaError::invalid_config(
            "the native encoder needs macOS, Windows or Linux; use --encoder ffmpeg",
        ));
    }
    if native_codec_supported(codec) {
        return Ok(());
    }
    let platform = match codec {
        Codec::Vp9 => "VP9 is only supported by the native encoder on Linux".to_owned(),
        Codec::ProRes422 | Codec::ProRes4444 => {
            "ProRes 422 HQ and 4444 are only supported by the native encoder on macOS".to_owned()
        }
        other => format!("{other} is only written by ffmpeg"),
    };
    Err(MediaError::invalid_config(format!("{platform}; use --encoder ffmpeg")))
}

#[cfg(target_os = "macos")]
fn native(config: EncoderConfig) -> Result<Encoder, MediaError> {
    if VtPassthroughEncoder::supports(&config) {
        VtPassthroughEncoder::new(config).map(|encoder| Encoder::ApplePassthrough(Box::new(encoder)))
    } else {
        AppleEncoder::new(config).map(|encoder| Encoder::Apple(Box::new(encoder)))
    }
}

#[cfg(target_os = "windows")]
fn native(config: EncoderConfig) -> Result<Encoder, MediaError> {
    WindowsEncoder::new(config).map(|encoder| Encoder::Windows(Box::new(encoder)))
}

#[cfg(target_os = "linux")]
fn native(config: EncoderConfig) -> Result<Encoder, MediaError> {
    GStreamerEncoder::new(config).map(|encoder| Encoder::GStreamer(Box::new(encoder)))
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn native(_config: EncoderConfig) -> Result<Encoder, MediaError> {
    Err(MediaError::invalid_config("the native encoder needs macOS, Windows or Linux; use --encoder ffmpeg"))
}

#[cfg(test)]
mod tests {
    use crate::{Codec, EncoderConfig, Fps, FrameLayout, FrameSize, Hardware};

    use super::{prefers_apple_zero_copy_with, reject_ffmpeg_only};

    #[test]
    fn apple_zero_copy_auto_selection_gates_on_codec_layout_hardware_and_ffmpeg_override() {
        let mut config = EncoderConfig::new("out.mp4", FrameSize::new(1920, 1080), Fps::new(30, 1), 30, Codec::Hevc);
        assert!(prefers_apple_zero_copy_with(&config, true, true));
        assert!(!prefers_apple_zero_copy_with(&config, false, true));
        assert!(!prefers_apple_zero_copy_with(&config, true, false));
        config.input = FrameLayout::Nv12;
        assert!(prefers_apple_zero_copy_with(&config, true, true));
        config.input = FrameLayout::Yuv420p;
        assert!(!prefers_apple_zero_copy_with(&config, true, true));
        config.input = FrameLayout::Rgba;
        config.hardware = Hardware::Software;
        assert!(!prefers_apple_zero_copy_with(&config, true, true));
        config.hardware = Hardware::Auto;
        config.crf = Some(0);
        assert!(!prefers_apple_zero_copy_with(&config, true, true));
    }

    #[test]
    fn a_native_encoder_names_the_yuv_layout_it_cannot_take() {
        let mut config = EncoderConfig::new("out.mp4", FrameSize::new(320, 240), Fps::new(30, 1), 30, Codec::H264);
        assert!(reject_ffmpeg_only(&config).is_ok());
        for layout in [crate::FrameLayout::Nv12, crate::FrameLayout::Yuv420p] {
            config.input = layout;
            let message = reject_ffmpeg_only(&config).unwrap_err().to_string();
            assert!(message.contains(layout.as_str()) && message.contains("--encoder ffmpeg"), "{message}");
        }
    }

    #[test]
    fn spherical_projection_parses_and_maps_stereo_modes() {
        use super::SphericalProjection;
        assert_eq!("equirectangular".parse::<SphericalProjection>().unwrap(), SphericalProjection::Equirectangular);
        assert_eq!("mono".parse::<SphericalProjection>().unwrap(), SphericalProjection::Mono);
        assert_eq!("top-bottom".parse::<SphericalProjection>().unwrap(), SphericalProjection::TopBottom);
        assert_eq!("top_bottom".parse::<SphericalProjection>().unwrap(), SphericalProjection::TopBottom);
        assert_eq!("left-right".parse::<SphericalProjection>().unwrap(), SphericalProjection::LeftRight);
        assert_eq!("LEFT_RIGHT".parse::<SphericalProjection>().unwrap(), SphericalProjection::LeftRight);
        assert!("cubemap".parse::<SphericalProjection>().is_err());
        assert_eq!(SphericalProjection::Equirectangular.stereo_mode(), 0);
        assert_eq!(SphericalProjection::Mono.stereo_mode(), 0);
        assert_eq!(SphericalProjection::TopBottom.stereo_mode(), 1);
        assert_eq!(SphericalProjection::LeftRight.stereo_mode(), 2);
    }
}
