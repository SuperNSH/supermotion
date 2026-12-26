use std::fmt;

pub mod code {
    pub const IMAGE_DECODE: &str = "ERR_RENDER_IMAGE_DECODE";
    pub const FRAME_SIZE: &str = "ERR_RENDER_FRAME_SIZE";
    pub const FRAME_TOO_LARGE: &str = "ERR_RENDER_FRAME_TOO_LARGE";
    pub const SURFACE: &str = "ERR_RENDER_SURFACE";
    pub const READBACK: &str = "ERR_RENDER_READBACK";
    pub const FONTS: &str = "ERR_RENDER_FONTS";
    pub const SHADER: &str = "ERR_RENDER_SHADER";
    pub const GPU_VIEW: &str = "ERR_RENDER_GPU_VIEW";
    pub const GPU_RENDERER: &str = "ERR_RENDER_GPU_RENDERER";
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderError(Box<RenderErrorKind>);

#[derive(Debug, Clone, PartialEq, Eq)]
enum RenderErrorKind {
    ImageDecode { key: String, message: String },
    FrameSize { expected: usize, actual: usize },
    FrameTooLarge { width: u32, height: u32 },
    Surface { width: u32, height: u32 },
    Readback { width: u32, height: u32 },
    Fonts { version: u32, registered: u32 },
    Shader { message: String },
    GpuView { id: u32, message: String },
    GpuRenderer { message: String },
}

impl RenderError {
    pub fn code(&self) -> &'static str {
        match self.0.as_ref() {
            RenderErrorKind::ImageDecode { .. } => code::IMAGE_DECODE,
            RenderErrorKind::FrameSize { .. } => code::FRAME_SIZE,
            RenderErrorKind::FrameTooLarge { .. } => code::FRAME_TOO_LARGE,
            RenderErrorKind::Surface { .. } => code::SURFACE,
            RenderErrorKind::Readback { .. } => code::READBACK,
            RenderErrorKind::Fonts { .. } => code::FONTS,
            RenderErrorKind::Shader { .. } => code::SHADER,
            RenderErrorKind::GpuView { .. } => code::GPU_VIEW,
            RenderErrorKind::GpuRenderer { .. } => code::GPU_RENDERER,
        }
    }

    pub fn shader(message: impl Into<String>) -> Self {
        Self(Box::new(RenderErrorKind::Shader { message: message.into() }))
    }

    pub fn gpu_renderer(message: impl Into<String>) -> Self {
        Self(Box::new(RenderErrorKind::GpuRenderer { message: message.into() }))
    }

    pub fn frame_size(expected: usize, actual: usize) -> Self {
        Self(Box::new(RenderErrorKind::FrameSize { expected, actual }))
    }

    pub fn fonts(version: u32, registered: u32) -> Self {
        Self(Box::new(RenderErrorKind::Fonts { version, registered }))
    }

    pub(crate) fn image_decode(key: &str, message: impl Into<String>) -> Self {
        Self(Box::new(RenderErrorKind::ImageDecode { key: key.to_string(), message: message.into() }))
    }

    pub(crate) fn frame_too_large(width: u32, height: u32) -> Self {
        Self(Box::new(RenderErrorKind::FrameTooLarge { width, height }))
    }

    pub(crate) fn surface(width: u32, height: u32) -> Self {
        Self(Box::new(RenderErrorKind::Surface { width, height }))
    }

    pub(crate) fn readback(width: u32, height: u32) -> Self {
        Self(Box::new(RenderErrorKind::Readback { width, height }))
    }

    pub(crate) fn gpu_view(id: u32, message: impl Into<String>) -> Self {
        Self(Box::new(RenderErrorKind::GpuView { id, message: message.into() }))
    }
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = self.code();
        match self.0.as_ref() {
            RenderErrorKind::ImageDecode { key, message } => write!(f, "{code}: image {key:?}: {message}"),
            RenderErrorKind::FrameSize { expected, actual } => {
                write!(f, "{code}: the frame buffer is {actual} bytes, expected {expected}")
            }
            RenderErrorKind::FrameTooLarge { width, height } => {
                write!(f, "{code}: a {width}x{height} frame is too large for this machine")
            }
            RenderErrorKind::Surface { width, height } => {
                write!(f, "{code}: cannot create a {width}x{height} raster surface")
            }
            RenderErrorKind::Readback { width, height } => {
                write!(f, "{code}: cannot read a {width}x{height} raster surface into the frame buffer")
            }
            RenderErrorKind::Fonts { version, registered } => {
                write!(f, "{code}: the list uses {version} registered fonts, the registry holds {registered}")
            }
            RenderErrorKind::Shader { message } => write!(f, "{code}: {message}"),
            RenderErrorKind::GpuView { id, message } => write!(f, "{code}: GPU view {id}: {message}"),
            RenderErrorKind::GpuRenderer { message } => write!(f, "{code}: {message}"),
        }
    }
}

impl std::error::Error for RenderError {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn error_is_pointer_sized() {
        assert_eq!(std::mem::size_of::<RenderError>(), 8);
    }

    #[test]
    fn every_variant_has_its_own_code() {
        let errors = [
            RenderError::image_decode("k", "m"),
            RenderError::frame_size(4, 0),
            RenderError::frame_too_large(1, 1),
            RenderError::surface(1, 1),
            RenderError::readback(1, 1),
            RenderError::fonts(1, 0),
            RenderError::shader("m"),
            RenderError::gpu_view(1, "m"),
            RenderError::gpu_renderer("m"),
        ];
        let codes: HashSet<&str> = errors.iter().map(RenderError::code).collect();
        assert_eq!(codes.len(), errors.len());
    }
}
