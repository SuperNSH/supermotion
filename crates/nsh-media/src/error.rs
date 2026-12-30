use std::fmt;

pub mod code {
    pub const FFMPEG_NOT_FOUND: &str = "ERR_MEDIA_FFMPEG_NOT_FOUND";
    pub const FFMPEG_TOO_OLD: &str = "ERR_MEDIA_FFMPEG_TOO_OLD";
    pub const FFMPEG_FAILED: &str = "ERR_MEDIA_FFMPEG_FAILED";
    pub const FFPROBE_NOT_FOUND: &str = "ERR_MEDIA_FFPROBE_NOT_FOUND";
    pub const FFPROBE_FAILED: &str = "ERR_MEDIA_FFPROBE_FAILED";
    pub const INVALID_CONFIG: &str = "ERR_MEDIA_INVALID_CONFIG";
    pub const INVALID_FRAME: &str = "ERR_MEDIA_INVALID_FRAME";
    pub const IO: &str = "ERR_MEDIA_IO";
    pub const WRITER: &str = "ERR_MEDIA_WRITER";
    pub const PNG: &str = "ERR_MEDIA_PNG";
    pub const JPEG: &str = "ERR_MEDIA_JPEG";
    pub const NATIVE: &str = "ERR_MEDIA_NATIVE";
    pub const NO_VIDEO_STREAM: &str = "ERR_MEDIA_NO_VIDEO_STREAM";
    pub const AUDIO: &str = "ERR_MEDIA_AUDIO";
}

#[derive(Debug)]
pub struct MediaError(Box<MediaErrorKind>);

#[derive(Debug)]
enum MediaErrorKind {
    FfmpegNotFound { binary: String, hint: String },
    FfmpegTooOld { binary: String, found: (u32, u32), needed: (u32, u32) },
    FfmpegFailed { status: String, stderr_tail: String },
    FfprobeNotFound { binary: String, hint: String },
    FfprobeFailed { message: String, stderr_tail: String },
    InvalidConfig(String),
    InvalidFrame(String),
    Io { context: String, source: std::io::Error },
    Writer(String),
    Png(png::EncodingError),
    Jpeg(jpeg_encoder::EncodingError),
    Native { message: String },
    NoVideoStream { path: String },
    Audio { path: String, message: String },
}

impl MediaError {
    pub fn code(&self) -> &'static str {
        match self.0.as_ref() {
            MediaErrorKind::FfmpegNotFound { .. } => code::FFMPEG_NOT_FOUND,
            MediaErrorKind::FfmpegTooOld { .. } => code::FFMPEG_TOO_OLD,
            MediaErrorKind::FfmpegFailed { .. } => code::FFMPEG_FAILED,
            MediaErrorKind::FfprobeNotFound { .. } => code::FFPROBE_NOT_FOUND,
            MediaErrorKind::FfprobeFailed { .. } => code::FFPROBE_FAILED,
            MediaErrorKind::InvalidConfig(_) => code::INVALID_CONFIG,
            MediaErrorKind::InvalidFrame(_) => code::INVALID_FRAME,
            MediaErrorKind::Io { .. } => code::IO,
            MediaErrorKind::Writer(_) => code::WRITER,
            MediaErrorKind::Png(_) => code::PNG,
            MediaErrorKind::Jpeg(_) => code::JPEG,
            MediaErrorKind::Native { .. } => code::NATIVE,
            MediaErrorKind::NoVideoStream { .. } => code::NO_VIDEO_STREAM,
            MediaErrorKind::Audio { .. } => code::AUDIO,
        }
    }

    pub fn ffmpeg_failed(status: impl Into<String>, stderr_tail: impl Into<String>) -> Self {
        Self(Box::new(MediaErrorKind::FfmpegFailed { status: status.into(), stderr_tail: stderr_tail.into() }))
    }

    pub fn writer(message: impl Into<String>) -> Self {
        Self(Box::new(MediaErrorKind::Writer(message.into())))
    }

    pub fn writer_message(&self) -> Option<&str> {
        match self.0.as_ref() {
            MediaErrorKind::Writer(message) => Some(message),
            _ => None,
        }
    }

    pub(crate) fn ffmpeg_not_found(binary: &str) -> Self {
        Self(Box::new(MediaErrorKind::FfmpegNotFound { binary: binary.to_string(), hint: ffmpeg_hint() }))
    }

    pub(crate) fn ffmpeg_too_old(binary: &str, found: (u32, u32), needed: (u32, u32)) -> Self {
        Self(Box::new(MediaErrorKind::FfmpegTooOld { binary: binary.to_string(), found, needed }))
    }

    pub(crate) fn gif_needs_ffmpeg(binary: &str) -> Self {
        Self(Box::new(MediaErrorKind::FfmpegNotFound {
            binary: binary.to_string(),
            hint: format!("GIF needs ffmpeg; {FFMPEG_INSTALL}"),
        }))
    }

    pub(crate) fn ffprobe_not_found(binary: &str) -> Self {
        Self(Box::new(MediaErrorKind::FfprobeNotFound {
            binary: binary.to_string(),
            hint:
                "install ffmpeg's probe tool (macOS: brew install ffmpeg; Debian/Ubuntu: sudo apt-get install ffmpeg) \
                   or set FFPROBE to the binary path"
                    .to_string(),
        }))
    }

    pub(crate) fn ffprobe_failed(message: impl Into<String>, stderr_tail: impl Into<String>) -> Self {
        Self(Box::new(MediaErrorKind::FfprobeFailed { message: message.into(), stderr_tail: stderr_tail.into() }))
    }

    pub(crate) fn invalid_config(message: impl Into<String>) -> Self {
        Self(Box::new(MediaErrorKind::InvalidConfig(message.into())))
    }

    pub(crate) fn invalid_frame(message: impl Into<String>) -> Self {
        Self(Box::new(MediaErrorKind::InvalidFrame(message.into())))
    }

    pub(crate) fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        Self(Box::new(MediaErrorKind::Io { context: context.into(), source }))
    }

    pub(crate) fn png(error: png::EncodingError) -> Self {
        Self(Box::new(MediaErrorKind::Png(error)))
    }

    pub(crate) fn jpeg(error: jpeg_encoder::EncodingError) -> Self {
        Self(Box::new(MediaErrorKind::Jpeg(error)))
    }

    pub(crate) fn native(message: impl Into<String>) -> Self {
        Self(Box::new(MediaErrorKind::Native { message: message.into() }))
    }

    pub(crate) fn no_video_stream(path: impl Into<String>) -> Self {
        Self(Box::new(MediaErrorKind::NoVideoStream { path: path.into() }))
    }

    pub(crate) fn audio(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self(Box::new(MediaErrorKind::Audio { path: path.into(), message: message.into() }))
    }
}

const FFMPEG_INSTALL: &str = "install ffmpeg (macOS: brew install ffmpeg; Debian/Ubuntu: sudo apt-get install ffmpeg) \
                              or set FFMPEG to the binary path";

fn ffmpeg_hint() -> String {
    let base = FFMPEG_INSTALL;
    if cfg!(target_os = "macos") {
        format!("{base}; H.264, HEVC and ProRes also encode without ffmpeg with --encoder native")
    } else if cfg!(target_os = "windows") {
        format!("{base}; H.264 and HEVC also encode without ffmpeg with --encoder native (Media Foundation)")
    } else if cfg!(target_os = "linux") {
        format!(
            "{base}; H.264, HEVC and VP9 also encode without ffmpeg with --encoder native (GStreamer, \
             gstreamer1.0-tools and the plugin packages)"
        )
    } else {
        base.to_string()
    }
}

impl fmt::Display for MediaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = self.code();
        match self.0.as_ref() {
            MediaErrorKind::FfmpegNotFound { binary, hint } => write!(f, "{code}: {binary:?} was not found; {hint}"),
            MediaErrorKind::FfmpegTooOld { binary, found, needed } => write!(
                f,
                "{code}: {binary:?} is ffmpeg {}.{}, and Super Motion needs {}.{} or newer; update it (macOS: brew upgrade \
                 ffmpeg) or set FFMPEG to the path of a newer one",
                found.0, found.1, needed.0, needed.1
            ),
            MediaErrorKind::FfmpegFailed { status, stderr_tail } => {
                write!(f, "{code}: ffmpeg failed ({status})")?;
                if !stderr_tail.is_empty() {
                    write!(f, "\n{stderr_tail}")?;
                }
                Ok(())
            }
            MediaErrorKind::FfprobeNotFound { binary, hint } => write!(f, "{code}: {binary:?} was not found; {hint}"),
            MediaErrorKind::FfprobeFailed { message, stderr_tail } => {
                write!(f, "{code}: {message}")?;
                if !stderr_tail.is_empty() {
                    write!(f, "\n{stderr_tail}")?;
                }
                Ok(())
            }
            MediaErrorKind::InvalidConfig(message) => write!(f, "{code}: {message}"),
            MediaErrorKind::InvalidFrame(message) => write!(f, "{code}: {message}"),
            MediaErrorKind::Io { context, source } if context.is_empty() => write!(f, "{code}: {source}"),
            MediaErrorKind::Io { context, source } => write!(f, "{code}: {context}: {source}"),
            MediaErrorKind::Writer(message) => write!(f, "{code}: {message}"),
            MediaErrorKind::Png(error) => write!(f, "{code}: {error}"),
            MediaErrorKind::Jpeg(error) => write!(f, "{code}: {error}"),
            MediaErrorKind::Native { message } => write!(f, "{code}: {message}"),
            MediaErrorKind::NoVideoStream { path } => write!(f, "{code}: {path} has no video stream"),
            MediaErrorKind::Audio { path, message } => write!(f, "{code}: {path}: {message}"),
        }
    }
}

impl std::error::Error for MediaError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self.0.as_ref() {
            MediaErrorKind::Io { source, .. } => Some(source),
            MediaErrorKind::Png(error) => Some(error),
            MediaErrorKind::Jpeg(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for MediaError {
    fn from(source: std::io::Error) -> Self {
        Self(Box::new(MediaErrorKind::Io { context: String::new(), source }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_is_pointer_sized() {
        assert_eq!(std::mem::size_of::<MediaError>(), 8);
    }
}
