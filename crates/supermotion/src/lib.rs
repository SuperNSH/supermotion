mod app_log;
pub mod assets;
mod audio_qa;
mod bake;
mod batch;
pub mod bundle;
pub mod capture;
#[doc(hidden)]
pub mod catalogue;
#[doc(hidden)]
pub mod cli;
mod code_frame;
mod doctor;
pub mod driver;
pub mod error;
pub mod exact;
#[doc(hidden)]
pub mod find;
mod flash;
mod frame_cam;
mod gpu_views;
mod ignored;
pub mod init;
mod inspect;
mod kit;
mod leftovers;
mod light_mix;
mod lottie;
mod materialized;
mod mcp;
mod pdf;
mod prep;
pub mod preview;
mod preview_3d;
mod progress_lines;
#[doc(hidden)]
pub mod props;
mod reading_speed;
#[doc(hidden)]
pub mod registry;
pub mod remote;
pub mod render;
mod report;
pub mod review;
mod runner;
mod scope;
mod segment_cache;
mod show;
mod skill;
mod sksl;
mod stage;
pub mod studio_edits;
mod studio_host;
mod suggest;
mod svg_motion;
#[doc(hidden)]
pub mod telemetry;
mod three;
pub mod timespec;
mod track;
mod tsx_scan;
mod types;
mod unknown_props;
mod video;
mod voice;
pub mod watch;
mod watch3d;
mod watch_scene;
mod waveform;
mod webgpu_views;

pub use assets::AssetResolver;
pub use bundle::{Bundle, CompileOptions, DEFAULT_SEED, Extensions, compile, compile_with};
pub use driver::{AudioClip, ClipMix, CompositionMeta, Driver, DriverOptions, FrameOutput, MixClip, MotionBlur};
pub use error::Error;
pub use init::{Scaffold, scaffold};
pub use render::{
    AudioSummary, Cancel, Crop, Encoding, FrameBound, FrameRange, FrameSpan, FramesJob, FramesSummary, ImageFormat,
    Progress, RenderJob, RenderSummary, Renderer, Segments, StillJob, StillSummary, compositions, compositions_with,
    partial_path, render, render_audio, render_frames, render_still, scale_to,
};
pub use scope::Scope;
pub use studio_edits::{
    EditDocument, ImageCache, Kind, Layer, MAX_UNDO, SIDECAR_FORMAT, bundled_font, check_images, composite, fonts,
    measured, overlay, parse_hide, project_root, to_tsx,
};
pub use types::refresh_types;
