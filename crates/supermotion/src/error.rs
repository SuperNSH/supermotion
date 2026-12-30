use std::{fmt, path::PathBuf, time::Duration};

pub mod code {
    pub const BUNDLE: &str = "ERR_MOTION_BUNDLE";
    pub const ENGINE: &str = "ERR_MOTION_ENGINE";
    pub const COMPOSITION: &str = "ERR_MOTION_COMPOSITION";
    pub const METADATA: &str = "ERR_MOTION_METADATA";
    pub const FRAME_ORDER: &str = "ERR_MOTION_FRAME_ORDER";
    pub const DELAY_RENDER: &str = "ERR_MOTION_DELAY_RENDER";
    pub const IO: &str = "ERR_MOTION_IO";
    pub const INVALID: &str = "ERR_MOTION_INVALID";
    pub const CANCELLED: &str = "ERR_MOTION_CANCELLED";
    pub const RUNNER: &str = "ERR_MOTION_RUNNER";
    pub const BATCH: &str = "ERR_MOTION_BATCH";
    pub const SLOW_CPU: &str = "ERR_MOTION_SLOW_CPU";
}

#[derive(Debug)]
pub enum Error {
    Bundle {
        entry: PathBuf,
        message: String,
    },
    Engine(String),
    Composition(String),
    Metadata(String),
    FrameOrder {
        expected: u32,
        got: u32,
    },
    DelayRenderTimeout {
        labels: Vec<String>,
        waited: Duration,
    },
    Io {
        context: String,
        source: std::io::Error,
    },
    Invalid(String),
    Runner(String),
    SlowCpu(String),
    Media(nsh_media::MediaError),
    Render(nsh_render::RenderError),
    Cancelled,
    Batch {
        failed: usize,
        rows: usize,
    },
}

impl Error {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Bundle { .. } => code::BUNDLE,
            Self::Engine(_) => code::ENGINE,
            Self::Composition(_) => code::COMPOSITION,
            Self::Metadata(_) => code::METADATA,
            Self::FrameOrder { .. } => code::FRAME_ORDER,
            Self::DelayRenderTimeout { .. } => code::DELAY_RENDER,
            Self::Io { .. } => code::IO,
            Self::Invalid(_) => code::INVALID,
            Self::Runner(_) => code::RUNNER,
            Self::SlowCpu(_) => code::SLOW_CPU,
            Self::Media(error) => error.code(),
            Self::Render(error) => error.code(),
            Self::Cancelled => code::CANCELLED,
            Self::Batch { .. } => code::BATCH,
        }
    }

    pub(crate) fn bundle(entry: &std::path::Path, message: impl fmt::Display) -> Self {
        Self::Bundle { entry: entry.to_path_buf(), message: message.to_string() }
    }

    pub fn engine(message: impl Into<String>) -> Self {
        Self::Engine(message.into())
    }

    pub(crate) fn composition(message: impl Into<String>) -> Self {
        Self::Composition(message.into())
    }

    pub(crate) fn in_sub_frame(self) -> Self {
        let named = |message: String| {
            let (first, rest) = message.split_at(message.find('\n').unwrap_or(message.len()));
            format!("{first} (in a motion blur sub-frame, between two frames){rest}")
        };
        match self {
            Self::Engine(message) => Self::Engine(named(message)),
            Self::Composition(message) => Self::Composition(named(message)),
            Self::Invalid(message) => Self::Invalid(named(message)),
            other => other,
        }
    }

    pub fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        Self::Io { context: context.into(), source }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::Invalid(message.into())
    }

    pub(crate) fn runner(message: impl Into<String>) -> Self {
        Self::Runner(message.into())
    }

    pub fn slow_cpu(message: impl Into<String>) -> Self {
        Self::SlowCpu(message.into())
    }
}

impl From<nsh_media::MediaError> for Error {
    fn from(error: nsh_media::MediaError) -> Self {
        Self::Media(error)
    }
}

impl From<nsh_render::RenderError> for Error {
    fn from(error: nsh_render::RenderError) -> Self {
        Self::Render(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = self.code();
        match self {
            Self::Bundle { entry, message } => write!(f, "{code}: {}: {message}", entry.display()),
            Self::Engine(message) | Self::Composition(message) | Self::Metadata(message) => {
                write!(f, "{code}: {message}")
            }
            Self::FrameOrder { expected, got } => {
                write!(f, "{code}: expected frame {expected}, got {got}: step frames in order from 0")
            }
            Self::DelayRenderTimeout { labels, waited } if labels.is_empty() => {
                write!(f, "{code}: the ready hook held the gate for {} ms", waited.as_millis())
            }
            Self::DelayRenderTimeout { labels, waited } => write!(
                f,
                "{code}: delayRender held the gate for {} ms (labels: {})",
                waited.as_millis(),
                labels.join(", ")
            ),
            Self::Io { context, source } if context.is_empty() => write!(f, "{code}: {source}"),
            Self::Io { context, source } => write!(f, "{code}: {context}: {source}"),
            Self::Invalid(message) | Self::Runner(message) | Self::SlowCpu(message) => {
                write!(f, "{code}: {message}")
            }
            Self::Media(error) => write!(f, "{error}"),
            Self::Render(error) => write!(f, "{error}"),
            Self::Cancelled => write!(f, "{code}: the render was cancelled"),
            Self::Batch { failed, rows } => write!(f, "{code}: {failed} of {rows} rows failed"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Media(error) => Some(error),
            Self::Render(error) => Some(error),
            _ => None,
        }
    }
}
