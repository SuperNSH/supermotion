use std::{
    ffi::OsStr,
    io::{IsTerminal, Write},
    path::{Path, PathBuf},
    process::{Command as Process, ExitCode},
    sync::{
        Arc, LazyLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use crate::progress_lines::ProgressLines;
use crate::remote::{self, RemoteAccess};
use crate::{
    Cancel, CompositionMeta, Crop, Driver, EditDocument, Encoding, Error, Extensions, FrameSpan, FramesJob,
    ImageFormat, MotionBlur, Progress, RenderJob, Renderer, Scope, Segments, audio_qa,
    batch::{self, BatchJob},
    bundle::{Bundle, CompileOptions, compile_with},
    capture, catalogue, compositions_with, doctor,
    exact::{ExactOptions, Server},
    find::{self, Finder},
    frame_cam::{self, FrameJob},
    init::{Aspect, Style, Template, listing, scaffold_styled},
    light_mix, mcp, pdf,
    prep::{self, Filter, SlowMode, Strength},
    registry, render, report, review, runner, show, skill, telemetry,
    timespec::{self, TimeList, TimePoint, TimeRange},
    types::{refresh_types, unused_tsconfig},
    voice,
    watch::{Entry, snapshot},
    watch3d,
};
use clap::{Args, Parser, Subcommand, ValueEnum, builder::PossibleValuesParser, value_parser};
use nsh_media::{
    Backend, Codec, Container, Hardware, PixelFormat, Preset, SphericalProjection, SubtitleTrack, Tune, probe,
    resolve_hardware,
};
use serde_json::{Value, json};

pub(crate) const INTERRUPTED: u8 = 130;

static SEGMENT_CACHE: LazyLock<String> =
    LazyLock::new(|| remote::cache_root().join(remote::SEGMENTS).to_string_lossy().into_owned());

// why: println! panics on a closed terminal, and a stopping render must still reach its cleanup.
macro_rules! say {
    ($($arg:tt)*) => {{
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}

macro_rules! say_inline {
    ($($arg:tt)*) => {{
        let _ = write!(std::io::stderr(), $($arg)*);
    }};
}

macro_rules! out {
    ($($arg:tt)*) => {{
        let _ = writeln!(std::io::stdout(), $($arg)*);
    }};
}

pub(crate) fn command_name(typed: Option<&std::ffi::OsStr>) -> String {
    let Some(typed) = typed.and_then(std::ffi::OsStr::to_str) else { return "none".to_owned() };
    match <Cli as clap::CommandFactory>::command().find_subcommand(typed) {
        Some(command) => command.get_name().to_owned(),
        None if typed.starts_with('-') => "none".to_owned(),
        None => "other".to_owned(),
    }
}

#[derive(Parser)]
#[command(name = "supermotion", version, about = "Headless video for Native Shell (NSH) apps, authored in TSX")]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Say what you want in your own words and get the component, effect, setting or command for it, with an
    /// example to paste. Exits 1 when a need has no match.
    Find(FindArgs),
    /// Print what one name from `find` takes: its import, props with their types, an example and the guide page
    /// that covers it. Exits 1 when a name is unknown.
    Show(ShowArgs),
    /// Scaffold a project in DIR (default: the current directory).
    Init {
        /// Where to write video.tsx, nsh.json, README.md, .gitignore, tsconfig.json and the editor types.
        dir: Option<PathBuf>,
        /// Replace files that already exist.
        #[arg(long)]
        force: bool,
        /// The starting composition; `--list` names them all.
        #[arg(long, value_enum, default_value = "blank")]
        template: InitTemplate,
        /// The frame shape of the composition: 16:9, 9:16 or 1:1.
        #[arg(long, value_enum, default_value = "16:9")]
        format: InitFormat,
        /// The art style the composition starts in; each template has its own default.
        #[arg(long, value_enum)]
        style: Option<InitStyle>,
        /// Print each template's name, length and description, and write nothing.
        #[arg(long)]
        list: bool,
        /// Only rewrite the editor types in .supermotion/, adding tsconfig.json if there is none.
        #[arg(long, conflicts_with_all = ["force", "template", "format", "style", "list"])]
        types: bool,
    },
    /// Copy a ready-made item's source into this project, where it is yours to edit.
    Add(AddArgs),
    /// Render a composition to a video file.
    Render(RenderArgs),
    /// Render one frame to a PNG, JPEG or WebP.
    Still(StillArgs),
    /// Save chosen moments as a PDF handout: one page per time, each page the still at that time stored as JPEG.
    Handout(HandoutArgs),
    /// Render a frame range to image files, each named by its composition frame (`frame-00000.png`).
    Frames(FramesArgs),
    /// Write a contact sheet of a composition's frames, each labelled with its frame number and time.
    Strip(StripArgs),
    #[command(
        about = "Find light strengths for a 3D scene: say how bright each part of the picture should be and get the intensity of every <Light> to paste."
    )]
    Lights(LightsArgs),
    /// Render at reduced scale and report what looks wrong: clipped or tiny text, low contrast, blank or frozen
    /// spans, pops, a black first frame, missing glyphs and audio that ends off the video. Exits 1 on an error.
    Check(CheckArgs),
    /// Search for cameras that show the named 3D subjects of one frame, and print the best ones as props to paste.
    Frame(FrameArgs),
    /// Compare two videos, or two directories of PNG frames, frame by frame. Exits 1 when a frame falls below the
    /// threshold or a frame number is in only one of the two.
    Diff(DiffArgs),
    /// Render a composition at several painter counts and print how long each run takes.
    Bench(BenchArgs),
    /// List the compositions an entry registers.
    Compositions(CompositionsArgs),
    /// Print what ffprobe reports about a video, or, for a .tsx, .ts or .js composition, the display list, texts,
    /// element boxes and tracks of one frame.
    Inspect(InspectArgs),
    /// Print a composition's size, frame rate and length, its <Sequence> scenes and its audio and video clips.
    Timeline(TimelineArgs),
    /// Capture a web page or a local .html file into a folder for <Img>: page.png, tokens.json and visible-text.txt.
    Capture(CaptureArgs),
    /// Open the native studio window for an entry; with --video, render a half-scale MP4 and open it; with --exact
    /// (legacy, deprecated, no longer maintained), serve the web studio in the browser.
    Preview(PreviewArgs),
    #[command(hide = true, name = "preview-3d")]
    Preview3d(Preview3dArgs),
    #[command(hide = true, name = "studio-host")]
    StudioHost(StudioHostArgs),
    /// Print the compositions and what the first frames commit.
    Dev(DevArgs),
    /// Print the guide that teaches an AI coding agent to make videos.
    Skill(SkillArgs),
    #[command(about = "Render one video per row of a data file (.jsonl, .json or .csv), each row's fields as props.")]
    Batch(BatchArgs),
    #[command(about = "Check ffmpeg, its encoders, the fonts and the GPU.")]
    Doctor(DoctorArgs),
    #[command(about = "Synthesise a script into one voice-over WAV and the timings that `<Narration>` reads.")]
    Voice(VoiceArgs),
    #[command(about = "List the voices of the speech engines found on this machine.")]
    Voices,
    #[command(about = "Write word-timed captions for an audio file: JSON words, SRT or WebVTT.")]
    Transcribe(TranscribeArgs),
    #[command(about = "Write mouth cues heard in a voice file, using the Rhubarb Lip Sync program.")]
    Lipsync(LipsyncArgs),
    #[command(about = "Run a slow filter over a clip once and save the result as a new file.")]
    Prep {
        #[command(subcommand)]
        command: PrepCmd,
    },
    #[command(about = "List the fonts in a folder, or add a Google Font to it.")]
    Fonts {
        #[command(subcommand)]
        command: FontsCmd,
    },
    #[command(about = "Show or clear the content cache of downloaded media, fonts, segments and bakes.")]
    Cache {
        #[command(subcommand)]
        command: CacheCmd,
    },
    #[command(about = "Turn the launch ping off or on, or say whether it is on.")]
    Telemetry {
        #[command(subcommand)]
        command: TelemetryCmd,
    },
    #[command(about = "Serve the commands as MCP tools over stdio: JSON-RPC, one message per line.")]
    Mcp,
    #[command(about = "Measure a mix's loudness, list the clips playing at a time, or read a file's beats.")]
    Audio {
        #[command(subcommand)]
        command: AudioCmd,
    },
}

#[derive(Args)]
struct AddArgs {
    #[arg(
        help = "Official item names, or an item's folder, item.json or http(s) address.",
        required_unless_present = "list"
    )]
    names: Vec<String>,
    #[arg(long, default_value = "components", help = "The folder to write to, inside the current directory.")]
    dir: String,
    #[arg(long, help = "Print what would be written, and write nothing.")]
    dry_run: bool,
    #[arg(long, help = "Replace files that have your changes.")]
    force: bool,
    #[arg(
        long,
        conflicts_with = "force",
        help = "Print how your files differ from the incoming ones, and write nothing."
    )]
    diff: bool,
    #[arg(long, conflicts_with_all = ["names", "diff"], help = "Print each official item and write nothing.")]
    list: bool,
    #[arg(long, value_name = "ID", help = "Also accept an item under this licence (SPDX id). May be repeated.")]
    allow_license: Vec<String>,
    #[arg(long, help = "Download items given as an http(s) address.")]
    allow_network: bool,
    #[arg(long, requires = "allow_network", help = "Let item addresses reach private, loopback and link-local hosts.")]
    allow_private_network: bool,
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
enum AudioCmd {
    #[command(
        about = "Measure loudness per EBU R128 / BS.1770: integrated LUFS, range, peaks, clipping, silences and each <Sequence>."
    )]
    Analyze(AudioAnalyzeArgs),
    #[command(about = "List the clips playing at each time with their file time, gain, ducking, rate and pan.")]
    At(AudioAtArgs),
    #[command(about = "Print the tempo, the beat times and the onset times of an audio file.")]
    Beats {
        #[arg(help = "The audio file.")]
        file: PathBuf,
        #[arg(long)]
        json: bool,
    },
    #[command(about = "Make a sound effect as a 48 kHz WAV file.")]
    Sfx {
        #[arg(help = "whoosh, impact, tick, click, pop, ding, riser or braam.")]
        name: String,
        #[arg(short, long, help = "The WAV file to write.")]
        output: PathBuf,
        #[arg(long, default_value_t = 0, help = "Another number gives another take of the sound.")]
        seed: u32,
        #[arg(long, help = "Length from 0.02 to 10; each sound has its own default.")]
        seconds: Option<f64>,
    },
}

#[derive(Args)]
struct AudioAnalyzeArgs {
    #[arg(help = "A TSX entry or app directory, whose mix is measured, or an audio file.")]
    input: PathBuf,
    #[command(flatten)]
    remote: RemoteArgs,
    #[arg(long, help = "Measure only these frames of an entry, as render --frames takes them.")]
    frames: Option<TimeRange>,
    #[arg(
        long,
        value_name = "PNG",
        help = "Draw the waveform, the momentary loudness, scene lines and cues to a PNG."
    )]
    waveform: Option<PathBuf>,
    #[arg(long, help = "The composition id; defaults to the first registered one.")]
    composition: Option<String>,
    #[arg(long, help = "A JSON object, or @file.json, merged over the composition's defaultProps.")]
    props: Option<String>,
    #[arg(
        long,
        value_name = "FILE",
        help = "A Studio sidecar (<entry>.studio.json) whose layers for the composition paint over every frame and join its sound."
    )]
    studio: Option<PathBuf>,
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct AudioAtArgs {
    #[arg(help = "The TSX entry: a file, or an app directory whose nsh.json names one.")]
    entry: PathBuf,
    #[command(flatten)]
    remote: RemoteArgs,
    #[arg(
        help = "Comma separated times: frames (90), times (1.5s, 250ms, 1:05.5), percents (50%), start, end, scenes (Intro) or scene offsets (Intro@50%)."
    )]
    times: TimeList,
    #[arg(long, help = "The composition id; defaults to the first registered one.")]
    composition: Option<String>,
    #[arg(long, help = "A JSON object, or @file.json, merged over the composition's defaultProps.")]
    props: Option<String>,
    #[arg(
        long,
        value_name = "FILE",
        help = "A Studio sidecar (<entry>.studio.json) whose layers for the composition paint over every frame and join its sound."
    )]
    studio: Option<PathBuf>,
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct RenderArgs {
    /// The TSX entry: a file, or an app directory whose nsh.json names one.
    entry: PathBuf,
    #[command(flatten)]
    remote: RemoteArgs,
    /// The output file; the container comes from its extension: .mp4, .mov, .mkv, .webm, .gif, .webp, .apng, or
    /// .wav, .mp3 or .m4a for the sound alone.
    #[arg(short = 'o', long = "out")]
    output: PathBuf,
    /// The composition id; defaults to the first registered one.
    #[arg(long)]
    composition: Option<String>,
    /// Video codec: h264, hevc, hevc-alpha, prores, prores4444, prores-422, prores-lt, prores-proxy, vp9, av1, webp,
    /// apng or gif. The extension picks the default.
    #[arg(long, value_enum)]
    codec: Option<CodecArg>,
    #[arg(long, alias = "quality", help = "Quality for x264, x265, VP9 and AV1 (lower is better; alias: --quality).")]
    crf: Option<u8>,
    /// Video bitrate: 12M, 8000k or a raw bits-per-second number.
    #[arg(long)]
    bitrate: Option<String>,
    #[arg(
        long,
        value_enum,
        default_value = "auto",
        help = "Hardware: auto, software, videotoolbox (ffmpeg on macOS), nvenc, qsv, amf or vaapi (ffmpeg hardware encoders). Windows native takes auto, software, nvenc, qsv and amf; Linux native takes auto, software, nvenc and vaapi; macOS native takes auto; hevc-alpha takes auto or videotoolbox only."
    )]
    hardware: HardwareArg,
    /// Encoder: auto uses ffmpeg when it is installed. native is the platform's own encoder: AVFoundation on macOS
    /// (H.264, HEVC, HEVC with alpha to .mov, ProRes 422 HQ and 4444), Media Foundation on Windows (H.264, HEVC) or GStreamer on Linux
    /// (H.264, HEVC, VP9).
    #[arg(long, value_enum, default_value = "auto")]
    encoder: EncoderArg,
    /// Render only these frames, both ends included: 30-59, 1.5s..4s, 10%..50%, 90.., ..end, a <Sequence> scene
    /// (Intro, #2, Intro[1]), Intro..Outro or Intro@50%..end.
    #[arg(long)]
    frames: Option<TimeRange>,
    /// How long a delayRender may hold a frame before the render fails, in seconds: 30 unless set.
    #[arg(long, value_name = "SECONDS", value_parser = parse_timeout)]
    timeout: Option<Duration>,
    /// Painter threads, 1-256; defaults by renderer and encoder (up to 4 on GPU, 12 for software video, 16 for
    /// native or VideoToolbox).
    #[arg(long)]
    concurrency: Option<usize>,
    /// Painter: auto paints heavy frames (4K, motion blur, filters, shaders) on the GPU when there is one; cpu or gpu
    /// forces one, and gpu fails without a GPU.
    #[arg(long, value_enum, default_value = "auto")]
    renderer: RendererArg,
    #[arg(
        long,
        help = "Allow --renderer gpu and --renderer auto to use a CPU software GPU adapter (such as SwiftShader or llvmpipe)."
    )]
    allow_software_gpu: bool,
    #[arg(long, help = "Allow CPU rendering of GPU-heavy or ray-traced 3D scenes without prompting.")]
    allow_slow_cpu: bool,
    /// Device pixels per point: 0.5 renders half resolution.
    #[arg(long, default_value_t = 1.0)]
    scale: f32,
    /// The composition's frame rate, replacing its own: the frames play at this rate (`--fps 60`).
    #[arg(long, value_name = "FPS")]
    fps: Option<f64>,
    /// A JSON object, or @file.json, merged over the composition's defaultProps.
    #[arg(long)]
    props: Option<String>,
    /// Write a blake3 hash of every frame's RGBA to PATH.
    #[arg(long)]
    frame_hashes: Option<PathBuf>,
    /// Write JSON stage timings and render counts to PATH.
    #[arg(long, value_name = "PATH")]
    timings: Option<PathBuf>,
    /// Reuse and store encoded segments across renders in DIR (defaults to .supermotion/cache/segments, or the
    /// segments folder of SUPERMOTION_CACHE).
    #[arg(long, value_name = "DIR", num_args = 0..=1, default_missing_value = SEGMENT_CACHE.as_str())]
    cache: Option<PathBuf>,
    /// Average this many sub-frames per frame, 1-64. Overrides the composition's motionBlur.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=64))]
    motion_blur: Option<u32>,
    /// Shutter angle in degrees, above 0 and at most 360; needs --motion-blur.
    #[arg(long, requires = "motion_blur")]
    shutter: Option<f64>,
    /// Fall back to the system's installed fonts after the registered and bundled ones.
    #[arg(long)]
    system_fonts: bool,
    /// Preset of the software encoders, from ultrafast to veryslow: x264 names for H.264 and HEVC, speed settings for VP9 and AV1.
    #[arg(long, value_enum)]
    preset: Option<PresetArg>,
    /// Tune for x264 or x265: film, animation, grain, stillimage, fastdecode or zerolatency (HEVC takes no film or stillimage).
    #[arg(long, value_enum)]
    tune: Option<TuneArg>,
    /// Frames between keyframes, at least 1.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    gop: Option<u32>,
    /// Peak video bitrate for H.264 and HEVC: 12M, 8000k or a raw bits-per-second number.
    #[arg(long)]
    max_rate: Option<String>,
    /// Output pixel format for the software encoders: yuv420p, yuv420p10, yuv422p10 or yuv444p.
    #[arg(long, value_enum)]
    pixel_format: Option<PixelFormatArg>,
    /// Audio bitrate for AAC, Opus and MP3: 192k, 128000. WAV is uncompressed and takes none.
    #[arg(long)]
    audio_bitrate: Option<String>,
    /// How many times an animated GIF, WebP or APNG plays: 1 plays once, 0 loops forever.
    #[arg(long, value_parser = clap::value_parser!(u16))]
    loop_count: Option<u16>,
    /// The size to write: 720p, 1080p, 4k (16:9) or WxH such as 1280x720. It keeps the composition's proportions.
    #[arg(long, value_parser = parse_size, conflicts_with = "scale")]
    size: Option<(u32, u32)>,
    /// Half size, with video sides rounded to even pixels, and the fastest encoder settings, for a quick look.
    #[arg(long)]
    draft: bool,
    /// Writes no sound, even when the composition has audio.
    #[arg(long)]
    muted: bool,
    #[arg(
        long,
        value_enum,
        help = "Write 360 spherical projection boxes (`sv3d`/`st3d`): equirectangular, mono, top-bottom or left-right."
    )]
    spherical: Option<SphericalArg>,
    /// A subtitle track viewers can switch on, such as eng=en.srt: a three-letter language code and an SRT or VTT
    /// file. Repeat it for more languages. .mp4, .mov, .webm and .mkv take them; needs ffmpeg.
    #[arg(long, value_name = "LANG=FILE")]
    subtitles: Vec<SubtitleTrack>,
    /// A Studio sidecar (<entry>.studio.json) whose layers for the rendered composition paint over every frame.
    #[arg(long, value_name = "FILE")]
    studio: Option<PathBuf>,
    #[arg(
        long,
        value_name = "N|auto",
        value_parser = parse_segments,
        help = "Encodes N segments at once, each by its own ffmpeg, then joins them with a stream copy: 1 is off; auto cuts segments by duration (at least two seconds) and pixel budget, at most 128, and runs --concurrency at a time. H.264, HEVC, VP9 and AV1 via ffmpeg (including VideoToolbox)"
    )]
    segments: Option<Segments>,
    /// Suppress the progress line.
    #[arg(long)]
    quiet: bool,
    #[arg(long, help = "Print one JSON object per line: progress, then the result or an error.")]
    json: bool,
    #[arg(
        long,
        help = "Stop, and remove the unfinished file, when standard input closes. A program that starts a render through a pipe stops it this way, and so does the end of that program"
    )]
    stop_with_stdin: bool,
}

#[derive(Args)]
struct RemoteArgs {
    #[arg(
        long,
        help = "Download remote http(s) media and Google Fonts into the content cache (.supermotion/cache, or SUPERMOTION_CACHE)."
    )]
    allow_network: bool,
    #[arg(
        long,
        requires = "allow_network",
        help = "Let remote sources reach private, loopback and link-local addresses."
    )]
    allow_private_network: bool,
}

impl RemoteArgs {
    fn access(&self) -> RemoteAccess {
        RemoteAccess::new(self.allow_network, self.allow_private_network)
    }
}

#[derive(Subcommand)]
enum FontsCmd {
    #[command(about = "List the families of the font files in a folder.")]
    List {
        #[arg(default_value = "fonts", help = "The folder of font files.")]
        dir: PathBuf,
        #[arg(long)]
        json: bool,
    },
    #[command(about = "Download a Google Font's TrueType files into a folder, and print where its licence is shown.")]
    Add {
        #[arg(help = "The family name as Google Fonts spells it, such as Poppins.")]
        family: String,
        #[arg(long, value_delimiter = ',', default_value = "400", help = "The weights to download, comma separated.")]
        weights: Vec<u16>,
        #[arg(long, help = "Also download the italic faces next to the upright ones.")]
        italic: bool,
        #[arg(long, default_value = "fonts", help = "The folder to write the files to.")]
        dir: PathBuf,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum TelemetryCmd {
    #[command(about = "Send no launch pings from this user account.")]
    Off,
    #[command(about = "Send launch pings again.")]
    On,
    #[command(about = "Say whether launch pings are sent, and if not, why.")]
    Status,
}

#[derive(Subcommand)]
enum CacheCmd {
    #[command(
        about = "Print the content cache's folders of downloaded media, rendered segments and bakes, with file counts and sizes."
    )]
    Info {
        #[arg(long)]
        json: bool,
    },
    #[command(about = "Delete every downloaded file, rendered segment and bake in the content cache.")]
    Clear {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args)]
struct StripArgs {
    /// The TSX entry: a file, or an app directory whose nsh.json names one.
    entry: PathBuf,
    #[command(flatten)]
    remote: RemoteArgs,
    /// The contact sheet to write, as a .png.
    #[arg(short = 'o', long = "out")]
    output: PathBuf,
    /// One thumbnail every interval: 1s, 500ms or 2.5s (a bare number is seconds). Conflicts with --count.
    #[arg(long, value_parser = parse_interval, conflicts_with = "count")]
    every: Option<f64>,
    /// How many thumbnails, the first and the last frame included and the rest spread evenly: 1 to 256. Default 12.
    #[arg(long)]
    count: Option<u32>,
    /// Sample only this range: 30-59, 1s..2s, a <Sequence> scene (Intro), Intro..Outro or Intro@50%..end.
    #[arg(long)]
    frames: Option<TimeRange>,
    /// Show exactly these times, comma separated: 0s,Intro@50%,end. Conflicts with --count, --every and --frames.
    #[arg(long, conflicts_with_all = ["count", "every", "frames"])]
    at: Option<TimeList>,
    /// Keep only this part of each thumbnail: x,y,w,h in composition pixels, such as 0,0,640,360.
    #[arg(long, value_parser = parse_crop)]
    crop: Option<Crop>,
    /// Thumbnails per row: 1 to 16.
    #[arg(long, default_value_t = 4)]
    cols: u32,
    /// Device pixels per point of each thumbnail; 0.25 keeps the sheet small.
    #[arg(long, default_value_t = review::DEFAULT_SCALE)]
    scale: f32,
    /// The composition id; defaults to the first registered one.
    #[arg(long)]
    composition: Option<String>,
    /// A JSON object, or @file.json, merged over the composition's defaultProps.
    #[arg(long)]
    props: Option<String>,
    #[arg(
        long,
        value_name = "FILE",
        help = "A Studio sidecar (<entry>.studio.json) whose layers for the composition paint over every frame and join its sound."
    )]
    studio: Option<PathBuf>,
    /// Overlay ghosted earlier samples onto each thumbnail to show motion across frames.
    #[arg(long)]
    onion: bool,
    /// Painter: auto paints heavy frames (4K, motion blur, filters, shaders) on the GPU when there is one; cpu or gpu
    /// forces one, and gpu fails without a GPU.
    #[arg(long, value_enum, default_value = "auto")]
    renderer: RendererArg,
    #[arg(long, help = "Allow CPU rendering of GPU-heavy or ray-traced 3D scenes without prompting.")]
    allow_slow_cpu: bool,
}

#[derive(Args)]
struct LightsArgs {
    #[arg(help = "The TSX entry: a file, or an app directory whose nsh.json names one.")]
    entry: PathBuf,
    #[command(flatten)]
    remote: RemoteArgs,
    #[arg(
        long,
        default_value = "0",
        help = "The time to light, as still --frame takes it: 96, 3.2s, 50% or Intro@end."
    )]
    at: TimePoint,
    #[arg(
        long = "target",
        value_name = "NAME:LEVEL",
        required = true,
        value_delimiter = ',',
        value_parser = parse_light_target,
        help = "How bright a part should be in the drawn picture, above 0 and below 1: face:0.42,place:0.2. A name is a --region, an object's lightGroup, watch name or objectId, or all for the whole 3D picture."
    )]
    targets: Vec<(String, f32)>,
    #[arg(
        long = "region",
        value_name = "NAME=X,Y,W,H",
        value_parser = parse_light_region,
        help = "Name a box in composition pixels, such as face=860,240,180,220. Repeat it for more boxes."
    )]
    regions: Vec<(String, Crop)>,
    #[arg(
        short = 'o',
        long = "out",
        help = "Write a .png sheet: 1 is the picture as it was, 2 with the new strengths, and the rest are one light each."
    )]
    output: Option<PathBuf>,
    #[arg(long, default_value_t = light_mix::DEFAULT_SCALE, help = "Device pixels per point of each picture.")]
    scale: f32,
    #[arg(long, help = "The composition id; defaults to the first registered one.")]
    composition: Option<String>,
    #[arg(long, help = "A JSON object, or @file.json, merged over the composition's defaultProps.")]
    props: Option<String>,
    #[arg(long, help = "Print one JSON object.")]
    json: bool,
    #[arg(
        long,
        value_enum,
        default_value = "auto",
        help = "Painter: auto draws the 3D pictures on the GPU when there is one; cpu or gpu forces one."
    )]
    renderer: RendererArg,
}

#[derive(Args)]
struct CheckArgs {
    /// The TSX entry: a file, or an app directory whose nsh.json names one.
    entry: PathBuf,
    #[command(flatten)]
    remote: RemoteArgs,
    /// Print one JSON object instead of one line per finding.
    #[arg(long)]
    json: bool,
    /// Device pixels per point of the frames it inspects; 0.25 keeps a check fast.
    #[arg(long, default_value_t = review::DEFAULT_SCALE)]
    scale: f32,
    /// The composition id; defaults to the first registered one.
    #[arg(long)]
    composition: Option<String>,
    /// A JSON object, or @file.json, merged over the composition's defaultProps.
    #[arg(long)]
    props: Option<String>,
    #[arg(
        long,
        value_name = "FILE",
        help = "A Studio sidecar (<entry>.studio.json) whose layers for the composition paint over every frame and join its sound."
    )]
    studio: Option<PathBuf>,
    /// Check only this range: 30-59, 1s..2s, a <Sequence> scene (Intro), Intro..Outro or Intro@50%..end.
    #[arg(long)]
    frames: Option<TimeRange>,
    /// Check every Nth frame (5) or one frame per interval (0.5s, 250ms) instead of every frame.
    #[arg(long, value_name = "DUR|N")]
    every: Option<review::Every>,
    /// Exit 1 on an error (the default), or on a warning as well.
    #[arg(long, value_enum, default_value = "error")]
    fail_on: FailOnArg,
    /// Flag text that leaves the 90% title-safe area.
    #[arg(long)]
    safe_area: bool,
    /// Flag text in the bottom PERCENT of the frame (20 unless given), kept clear for captions.
    #[arg(long, value_name = "PERCENT", num_args = 0..=1, default_missing_value = "20")]
    caption_zone: Option<f32>,
    /// Write a cropped PNG of each finding with a frame to DIR, named finding-NN-CODE.png.
    #[arg(long, value_name = "DIR")]
    snapshots: Option<PathBuf>,
    /// Flag a caption page that needs more than N characters a second to read (20 unless given).
    #[arg(long, value_name = "N")]
    max_cps: Option<f64>,
    /// Painter: auto paints heavy frames (4K, motion blur, filters, shaders) on the GPU when there is one; cpu or gpu
    /// forces one, and gpu fails without a GPU.
    #[arg(long, value_enum, default_value = "auto")]
    renderer: RendererArg,
    #[arg(long, help = "Allow CPU rendering of GPU-heavy or ray-traced 3D scenes without prompting.")]
    allow_slow_cpu: bool,
    /// Fall back to the system's installed fonts after the registered and bundled ones.
    #[arg(long)]
    system_fonts: bool,
    /// How long a delayRender may hold a frame before the check fails, in seconds: 30 unless set.
    #[arg(long, value_name = "SECONDS", value_parser = parse_timeout)]
    timeout: Option<Duration>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum FailOnArg {
    Error,
    Warning,
}

#[derive(Args)]
struct FrameArgs {
    /// The TSX entry: a file, or an app directory whose nsh.json names one.
    entry: PathBuf,
    #[command(flatten)]
    remote: RemoteArgs,
    /// The frame to search at: 96, 3.2s, 50%, a <Sequence> scene (Intro) or a scene offset (Intro@1.2s).
    #[arg(long)]
    at: TimeList,
    /// The last frame of the shot. The search then runs at both frames and prints pairs of cameras that stay on one
    /// side of the line between the first two subjects.
    #[arg(long, value_name = "TIME")]
    until: Option<TimeList>,
    /// The `watch` names, or model file names, to show, each with the share of the picture's height it should reach
    /// (0.5 unless given): hero:1,mayor:0.8.
    #[arg(long, value_name = "NAME[:HEIGHT],...")]
    subjects: String,
    /// Cameras in the first round; the second tries 40 small changes around each of the best 6.
    #[arg(long = "try", value_name = "N", default_value_t = 200, value_parser = clap::value_parser!(u16).range(1..=5000))]
    tries: u16,
    /// How many cameras to print.
    #[arg(long, value_name = "N", default_value_t = 6, value_parser = clap::value_parser!(u8).range(1..=24))]
    top: u8,
    /// Write a contact sheet of the printed cameras to this PNG.
    #[arg(short = 'o', long = "out")]
    output: Option<PathBuf>,
    /// Search threads; defaults to the number of cores. The result is the same for any number.
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u16).range(1..=256))]
    concurrency: Option<u16>,
    /// The composition id; defaults to the first registered one.
    #[arg(long)]
    composition: Option<String>,
    /// A JSON object, or @file.json, merged over the composition's defaultProps.
    #[arg(long)]
    props: Option<String>,
    /// Painter of the contact sheet: auto uses the GPU when there is one; cpu or gpu forces one.
    #[arg(long, value_enum, default_value = "auto")]
    renderer: RendererArg,
    #[arg(long, help = "Print one JSON object: the result or an error.")]
    json: bool,
}

#[derive(Args)]
struct DiffArgs {
    /// A video file, or a directory of PNG frames named by frame number, such as frame-00030.png.
    a: PathBuf,
    /// The other video file, or a directory of PNG frames of the same size, paired with A by frame number.
    b: PathBuf,
    /// The similarity each frame must reach, from 0 to 1.
    #[arg(long, default_value_t = review::DEFAULT_THRESHOLD)]
    threshold: f64,
    /// Where the worst frame is written, when a frame differs: the two frames side by side, then their difference.
    #[arg(short = 'o', long = "out", default_value = "diff.png")]
    output: PathBuf,
}

#[derive(Args)]
struct BenchArgs {
    /// The TSX entry: a file, or an app directory whose nsh.json names one.
    entry: PathBuf,
    #[command(flatten)]
    remote: RemoteArgs,
    /// Painter counts to time, comma separated: 1,2,4,8 by default.
    #[arg(long, value_delimiter = ',')]
    concurrency: Option<Vec<usize>>,
    /// Painter: auto paints heavy frames (4K, motion blur, filters, shaders) on the GPU when there is one; cpu or gpu
    /// forces one, and gpu fails without a GPU.
    #[arg(long, value_enum, default_value = "auto")]
    renderer: RendererArg,
    /// Device pixels per point; 1 renders the composition at its own size.
    #[arg(long, default_value_t = 1.0)]
    scale: f32,
    /// The composition id; defaults to the first registered one.
    #[arg(long)]
    composition: Option<String>,
    /// A JSON object, or @file.json, merged over the composition's defaultProps.
    #[arg(long)]
    props: Option<String>,
    #[arg(
        long,
        value_name = "FILE",
        help = "A Studio sidecar (<entry>.studio.json) whose layers for the composition paint over every frame and join its sound."
    )]
    studio: Option<PathBuf>,
}

#[derive(Args)]
struct StillArgs {
    /// How long a delayRender may hold a frame before the render fails, in seconds: 30 unless set.
    #[arg(long, value_name = "SECONDS", value_parser = parse_timeout)]
    timeout: Option<Duration>,
    /// The TSX entry: a file, or an app directory whose nsh.json names one.
    entry: PathBuf,
    #[command(flatten)]
    remote: RemoteArgs,
    /// The output image: .png, .jpg, .jpeg or .webp.
    #[arg(short = 'o', long = "out")]
    output: PathBuf,
    /// The frame to render: 120, 3.2s, 1:05.5, 50%, end, a <Sequence> scene (Intro, #2, Intro[1]) or a scene
    /// offset (Intro@1.2s). A comma-separated list writes one numbered file per frame: out-00012.png.
    #[arg(long, default_value = "0")]
    frame: TimeList,
    /// The size to write: 720p, 1080p, 4k (16:9) or WxH. It keeps the composition's proportions.
    #[arg(long, value_parser = parse_size, conflicts_with = "scale")]
    size: Option<(u32, u32)>,
    /// Half size, for a quick look.
    #[arg(long)]
    draft: bool,
    /// Keep only this part of the frame: x,y,w,h in pixels, such as 0,0,1280,720. Without --scale, --size or
    /// --draft the crop is in composition pixels and renders zoomed, about 960 pixels wide.
    #[arg(long, value_parser = parse_crop)]
    crop: Option<Crop>,
    /// Draw a numbered box over each text and image on the PNG, and print what each number is.
    #[arg(long)]
    ids: bool,
    #[arg(
        long,
        value_enum,
        conflicts_with = "ids",
        help = "Write a graph of the frame's brightness or colour instead of the frame."
    )]
    scope: Option<Scope>,
    /// The composition id; defaults to the first registered one.
    #[arg(long)]
    composition: Option<String>,
    /// Device pixels per point: 1 unless set.
    #[arg(long)]
    scale: Option<f32>,
    /// The composition's frame rate, replacing its own: the frames play at this rate (`--fps 60`).
    #[arg(long, value_name = "FPS")]
    fps: Option<f64>,
    /// A JSON object, or @file.json, merged over the composition's defaultProps.
    #[arg(long)]
    props: Option<String>,
    /// JPEG quality, 1-100; a .png output ignores it.
    #[arg(long, default_value_t = 90, value_parser = clap::value_parser!(u8).range(1..=100))]
    quality: u8,
    /// Average this many sub-frames per frame, 1-64. Overrides the composition's motionBlur.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=64))]
    motion_blur: Option<u32>,
    /// Shutter angle in degrees, above 0 and at most 360; needs --motion-blur.
    #[arg(long, requires = "motion_blur")]
    shutter: Option<f64>,
    /// Fall back to the system's installed fonts after the registered and bundled ones.
    #[arg(long)]
    system_fonts: bool,
    #[arg(long, help = "Print one JSON object: the result or an error.")]
    json: bool,
    /// Painter: auto paints heavy frames (4K, motion blur, filters, shaders) on the GPU when there is one; cpu or gpu
    /// forces one, and gpu fails without a GPU.
    #[arg(long, value_enum, default_value = "auto")]
    renderer: RendererArg,
    #[arg(
        long,
        help = "Allow --renderer gpu and --renderer auto to use a CPU software GPU adapter (such as SwiftShader or llvmpipe)."
    )]
    allow_software_gpu: bool,
    #[arg(long, help = "Allow CPU rendering of GPU-heavy or ray-traced 3D scenes without prompting.")]
    allow_slow_cpu: bool,
    /// A Studio sidecar (<entry>.studio.json) whose layers for the still's composition paint over it.
    #[arg(long, value_name = "FILE")]
    studio: Option<PathBuf>,
}

#[derive(Args)]
struct HandoutArgs {
    /// The TSX entry: a file, or an app directory whose nsh.json names one.
    entry: PathBuf,
    #[command(flatten)]
    remote: RemoteArgs,
    /// The .pdf file to write.
    #[arg(short = 'o', long = "out")]
    output: PathBuf,
    /// The moments, one page each, in this order: 120, 3.2s, 1:05.5, 50%, end, a <Sequence> scene (Intro, #2,
    /// Intro[1]) or a scene offset (Intro@1.2s), separated by commas. A frame named twice gets one page.
    #[arg(long)]
    at: TimeList,
    /// The composition id; defaults to the first registered one.
    #[arg(long)]
    composition: Option<String>,
    /// Pixels per page point: 1 unless set. A higher value gives sharper pages of the same size.
    #[arg(long)]
    scale: Option<f32>,
    /// A JSON object, or @file.json, merged over the composition's defaultProps.
    #[arg(long)]
    props: Option<String>,
    /// JPEG quality of the pages, 1-100.
    #[arg(long, default_value_t = 90, value_parser = clap::value_parser!(u8).range(1..=100))]
    quality: u8,
    /// Fall back to the system's installed fonts after the registered and bundled ones.
    #[arg(long)]
    system_fonts: bool,
    #[arg(long, help = "Allow CPU rendering of GPU-heavy or ray-traced 3D scenes without prompting.")]
    allow_slow_cpu: bool,
    #[arg(long, help = "Print one JSON object: the result or an error.")]
    json: bool,
}

#[derive(Args)]
struct FramesArgs {
    /// The TSX entry: a file, or an app directory whose nsh.json names one.
    entry: PathBuf,
    #[command(flatten)]
    remote: RemoteArgs,
    /// The directory that receives the frames.
    #[arg(short = 'o', long = "out")]
    output: PathBuf,
    /// Frames to render, both ends included: 0-59, 1.5s..4s, 10%..50%, 90.., ..end, a <Sequence> scene (Intro, #2,
    /// Intro[1]) or Intro..Outro.
    #[arg(long)]
    frames: Option<TimeRange>,
    /// How long a delayRender may hold a frame before the render fails, in seconds: 30 unless set.
    #[arg(long, value_name = "SECONDS", value_parser = parse_timeout)]
    timeout: Option<Duration>,
    /// The composition id; defaults to the first registered one.
    #[arg(long)]
    composition: Option<String>,
    /// Painter threads, 1-256; defaults to cores - 2, clamped to 1-16 (up to 4 on GPU).
    #[arg(long)]
    concurrency: Option<usize>,
    /// Painter: auto paints heavy frames (4K, motion blur, filters, shaders) on the GPU when there is one; cpu or gpu
    /// forces one, and gpu fails without a GPU.
    #[arg(long, value_enum, default_value = "auto")]
    renderer: RendererArg,
    #[arg(
        long,
        help = "Allow --renderer gpu and --renderer auto to use a CPU software GPU adapter (such as SwiftShader or llvmpipe)."
    )]
    allow_software_gpu: bool,
    #[arg(long, help = "Allow CPU rendering of GPU-heavy or ray-traced 3D scenes without prompting.")]
    allow_slow_cpu: bool,
    /// Device pixels per point.
    #[arg(long, default_value_t = 1.0)]
    scale: f32,
    /// The composition's frame rate, replacing its own: the frames play at this rate (`--fps 60`).
    #[arg(long, value_name = "FPS")]
    fps: Option<f64>,
    /// A JSON object, or @file.json, merged over the composition's defaultProps.
    #[arg(long)]
    props: Option<String>,
    /// The image format: png keeps alpha, jpeg and webp are lossy at --quality (jpeg composites over opaque black).
    #[arg(long = "image-format", alias = "format", value_enum, default_value = "png")]
    format: FormatArg,
    /// Write every Nth frame, counting from frame 0; each file is named by its composition frame.
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
    every: u32,
    /// The file name of each frame, with one placeholder such as shot-%04d.png (the extension must match the format).
    #[arg(long)]
    frame_pattern: Option<String>,
    /// The size to write: 720p, 1080p, 4k (16:9) or WxH. It keeps the composition's proportions.
    #[arg(long, value_parser = parse_size, conflicts_with = "scale")]
    size: Option<(u32, u32)>,
    /// Half size, for a quick look.
    #[arg(long)]
    draft: bool,
    /// JPEG and WebP quality, 1-100.
    #[arg(long, default_value_t = 90, value_parser = clap::value_parser!(u8).range(1..=100))]
    quality: u8,
    /// Average this many sub-frames per frame, 1-64. Overrides the composition's motionBlur.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=64))]
    motion_blur: Option<u32>,
    /// Shutter angle in degrees, above 0 and at most 360; needs --motion-blur.
    #[arg(long, requires = "motion_blur")]
    shutter: Option<f64>,
    /// Fall back to the system's installed fonts after the registered and bundled ones.
    #[arg(long)]
    system_fonts: bool,
    /// Suppress the progress line.
    #[arg(long)]
    quiet: bool,
    #[arg(long, help = "Print one JSON object per line: progress, then the result or an error.")]
    json: bool,
    /// A Studio sidecar (<entry>.studio.json) whose layers for the rendered composition paint over every frame.
    #[arg(long, value_name = "FILE")]
    studio: Option<PathBuf>,
}

#[derive(Args)]
struct CompositionsArgs {
    #[arg(help = "The TSX entry, or an app directory with nsh.json.")]
    entry: PathBuf,
    #[command(flatten)]
    remote: RemoteArgs,
    #[arg(long, help = "Print one JSON object: the compositions with their size, timing and props schema.")]
    json: bool,
}

#[derive(Args)]
struct InspectArgs {
    #[arg(help = "The video file, or a .tsx, .ts or .js composition entry.")]
    video: PathBuf,
    #[command(flatten)]
    remote: RemoteArgs,
    #[arg(long, help = "Print one JSON object.")]
    json: bool,
    #[arg(long, default_value = "0", help = "With a composition: the frame to inspect, as still --frame takes it.")]
    frame: TimePoint,
    #[arg(long, help = "With a composition: the composition id; defaults to the first registered one.")]
    composition: Option<String>,
    #[arg(long, help = "With a composition: a JSON object, or @file.json, merged over its defaultProps.")]
    props: Option<String>,
    #[arg(
        long,
        value_name = "FILE",
        help = "A Studio sidecar (<entry>.studio.json) whose layers for the composition paint over every frame and join its sound."
    )]
    studio: Option<PathBuf>,
    #[arg(long, default_value_t = 1.0, help = "With a composition: device pixels per point.")]
    scale: f32,
    #[arg(long, help = "With a composition: list the bounding box of each visible text and image.")]
    elements: bool,
}

#[derive(Args)]
struct TimelineArgs {
    #[arg(help = "The TSX entry: a file, or an app directory whose nsh.json names one.")]
    entry: PathBuf,
    #[command(flatten)]
    remote: RemoteArgs,
    #[arg(long, help = "The composition id; defaults to the first registered one.")]
    composition: Option<String>,
    #[arg(long, help = "A JSON object, or @file.json, merged over the composition's defaultProps.")]
    props: Option<String>,
    #[arg(
        long,
        value_name = "FILE",
        help = "A Studio sidecar (<entry>.studio.json) whose layers for the composition paint over every frame and join its sound."
    )]
    studio: Option<PathBuf>,
    #[arg(long, help = "Print one JSON object.")]
    json: bool,
}

#[derive(Args)]
struct CaptureArgs {
    #[arg(help = "An http(s) URL, a bare domain such as example.com, or a local .html file.")]
    url: String,
    #[arg(short = 'o', long = "out", help = "The folder to write page.png, tokens.json and visible-text.txt to.")]
    output: PathBuf,
    #[arg(long, default_value_t = capture::DEFAULT_WIDTH, help = "The viewport width in pixels, 320 to 3840.")]
    width: u32,
    #[arg(long, default_value_t = capture::DEFAULT_HEIGHT, help = "The viewport and screenshot height in pixels, 240 to 8192.")]
    height: u32,
    #[arg(long, help = "Save the whole page as page.png, not one window; a page over 8192 px is cut there.")]
    full_page: bool,
    #[arg(long, help = "The browser binary: Chrome, Chromium, Edge or agent-browser. Defaults to CHROME, then PATH.")]
    browser: Option<PathBuf>,
    #[arg(long, value_name = "SECONDS", value_parser = parse_timeout, help = "How long each browser step may run before it is stopped: 30 unless set.")]
    timeout: Option<Duration>,
    #[arg(long, help = "Print one JSON object.")]
    json: bool,
}

#[derive(Args)]
struct BatchArgs {
    #[arg(help = "The TSX entry: a file, or an app directory whose nsh.json names one.")]
    entry: PathBuf,
    #[command(flatten)]
    remote: RemoteArgs,
    #[arg(
        long,
        help = "The rows: a .jsonl, .json (an array) or .csv file. Each row's fields are the props of one video."
    )]
    data: PathBuf,
    #[arg(
        short = 'o',
        long = "out",
        help = "The output pattern, such as out/{id}.mp4: the directory is kept, the file name takes {id} and {index}."
    )]
    output: PathBuf,
    #[arg(long, help = "The composition id; defaults to the first registered one.")]
    composition: Option<String>,
    #[arg(
        long,
        value_name = "FILE",
        help = "A Studio sidecar (<entry>.studio.json) whose layers for the composition paint over every frame and join its sound."
    )]
    studio: Option<PathBuf>,
    #[arg(long, default_value_t = 1.0, help = "Device pixels per point.")]
    scale: f32,
    #[arg(
        long = "crf",
        alias = "quality",
        help = "Quality for x264, x265, VP9 and AV1 (lower is better; alias: --quality)."
    )]
    crf: Option<u8>,
    #[arg(long, value_enum, help = "Video codec: h264, hevc, hevc-alpha, prores, vp9, av1, webp, apng or gif.")]
    codec: Option<CodecArg>,
    #[arg(long, value_enum, default_value = "auto", help = "Encoder backend: auto, ffmpeg, native or null.")]
    encoder: EncoderArg,
    #[arg(long, value_enum, default_value = "auto", help = "Painter backend: auto, cpu or gpu.")]
    renderer: RendererArg,
    #[arg(
        long,
        value_enum,
        default_value = "auto",
        help = "Hardware acceleration: auto, software, videotoolbox, nvenc, qsv, amf or vaapi."
    )]
    hardware: HardwareArg,
    #[arg(long, help = "Painter threads, 1-256.")]
    concurrency: Option<usize>,
    #[arg(long, help = "Allow --renderer gpu and --renderer auto to use a CPU software GPU adapter.")]
    allow_software_gpu: bool,
    #[arg(long, help = "Allow CPU rendering of GPU-heavy or ray-traced 3D scenes without prompting.")]
    allow_slow_cpu: bool,
    #[arg(
        long,
        value_enum,
        help = "Write 360 spherical projection boxes (`sv3d`/`st3d`): equirectangular, mono, top-bottom or left-right."
    )]
    spherical: Option<SphericalArg>,
    #[arg(long, help = "Fall back to the system's installed fonts after the registered and bundled ones.")]
    system_fonts: bool,
    #[arg(long, help = "Leave out the rows whose video already exists.")]
    skip_existing: bool,
    #[arg(long, help = "Render the remaining rows after one fails; by default the batch stops at the first failure.")]
    keep_going: bool,
    #[arg(long, help = "Print one JSON object per line: a line per row, then the result.")]
    json: bool,
}

#[derive(Args)]
struct ShowArgs {
    #[arg(required = true, help = "Names as `find` prints them, such as Loupe or material.roughness.")]
    names: Vec<String>,
    #[arg(long, help = "Print one JSON object.")]
    json: bool,
}

#[derive(Args)]
struct FindArgs {
    #[arg(
        required_unless_present_any = ["more", "list"],
        conflicts_with = "list",
        help = "What you want, such as \"shiny metal\" or \"HDRI\"."
    )]
    need: Option<String>,
    #[arg(
        long = "need",
        value_name = "NEED",
        conflicts_with = "list",
        help = "Another need to answer in the same run."
    )]
    more: Vec<String>,
    #[arg(long, value_parser = PossibleValuesParser::new(catalogue::KINDS.iter().copied()), help = "Answer with this kind only.")]
    kind: Option<String>,
    #[arg(long, default_value_t = 3, value_parser = value_parser!(u8).range(1..), help = "Matches for each need.")]
    limit: u8,
    #[arg(long, help = "Print every name with its one line.")]
    list: bool,
    #[arg(long, help = "Print one JSON object.")]
    json: bool,
}

#[derive(Args)]
struct DoctorArgs {
    #[arg(long, help = "Print one JSON object per check, then a result.")]
    json: bool,
}

#[derive(Args)]
struct VoiceArgs {
    #[arg(
        help = "The script: a .txt or .md file with paragraphs separated by blank lines, or a .json array of {id, text, voice?, pauseAfter?, maxSeconds?}."
    )]
    script: PathBuf,
    #[arg(short = 'o', long, help = "The WAV to write: 48 kHz, mono, 16-bit PCM.")]
    output: PathBuf,
    #[arg(long, help = "The engine's voice name; for piper, the path to its .onnx model.")]
    voice: Option<String>,
    #[arg(long, help = "Words per minute, from 50 to 600. Unset: the engine's own rate.")]
    rate: Option<u32>,
    #[arg(
        long,
        value_enum,
        default_value = "auto",
        help = "The speech engine: auto, say, espeak, piper, powershell or command."
    )]
    engine: voice::VoiceEngine,
    #[arg(
        long,
        help = "With --engine command: the command, run without a shell, with {text}, {out}, {voice} and {rate} filled in."
    )]
    command: Option<String>,
    #[arg(long, help = "The timings JSON to write. Unset: the output's name with a .json extension.")]
    timings: Option<PathBuf>,
    #[arg(long, help = "Move the word times to what a transcriber hears in the finished WAV. Needs ffmpeg.")]
    align: bool,
    #[arg(long, requires = "align", help = "The model for --align: as transcribe --model.")]
    model: Option<String>,
    #[arg(
        long,
        requires = "align",
        help = "A transcriber for --align, run without a shell, with {audio} and {out} filled in."
    )]
    align_command: Option<String>,
}

#[derive(Args)]
struct TranscribeArgs {
    #[arg(help = "The audio file: any format ffmpeg reads.")]
    audio: PathBuf,
    #[arg(short = 'o', long, help = "The captions to write: .json (words), .srt or .vtt.")]
    output: PathBuf,
    #[arg(long, value_enum, default_value = "auto", help = "The transcriber: auto, whisper-cpp, whisper or command.")]
    engine: voice::TranscribeEngine,
    #[arg(long, help = "The model: a ggml model file for whisper-cli, or a model name for whisper (base by default).")]
    model: Option<String>,
    #[arg(
        long,
        help = "With --engine command: the command, run without a shell, with {audio} and {out} filled in; it writes whisper JSON to {out}."
    )]
    command: Option<String>,
}

#[derive(Args)]
struct LipsyncArgs {
    #[arg(help = "The audio file: any format ffmpeg reads.")]
    audio: PathBuf,
    #[arg(short = 'o', long, help = "The mouth cues to write, as JSON.")]
    output: PathBuf,
    #[arg(long, help = "The language spoken, such as de. Any but English is heard by its sounds alone.")]
    language: Option<String>,
    #[arg(long, help = "A text file with the words spoken, which makes English cues more exact.")]
    script: Option<PathBuf>,
}

#[derive(Subcommand)]
enum PrepCmd {
    #[command(about = "Slow a clip down, making the frames in between. The result has no sound.")]
    Slowmo {
        #[command(flatten)]
        clip: PrepArgs,
        #[arg(long, value_parser = clap::value_parser!(u32).range(2..=8), help = "How many times slower: 2 to 8.")]
        factor: u32,
        #[arg(
            long,
            value_enum,
            default_value = "motion",
            help = "motion follows moving things; blend cross-fades neighbouring frames."
        )]
        mode: SlowMode,
    },
    #[command(about = "Steady a shaky clip.")]
    Stabilize(PrepArgs),
    #[command(about = "Remove grain from a clip.")]
    Denoise {
        #[command(flatten)]
        clip: PrepArgs,
        #[arg(long, value_enum, default_value = "medium")]
        strength: Strength,
    },
    #[command(about = "Even out light that flickers between frames.")]
    Deflicker(PrepArgs),
    #[command(about = "Find the cuts in a clip and write their times as JSON.")]
    Scenes(PrepArgs),
    #[command(about = "Follow points of a clip and write where they go as JSON.")]
    Track {
        #[command(flatten)]
        clip: PrepArgs,
        #[arg(
            long = "point",
            required = true,
            value_parser = parse_point,
            help = "A pixel to follow, x,y in the first frame taken; give it again for more points."
        )]
        points: Vec<[f64; 2]>,
    },
}

fn parse_point(text: &str) -> Result<[f64; 2], String> {
    let number = |part: &str| part.trim().parse::<f64>().ok().filter(|value| value.is_finite());
    text.split_once(',')
        .and_then(|(x, y)| Some([number(x)?, number(y)?]))
        .ok_or_else(|| format!("a point is x,y in pixels, such as 640,360, not {text}"))
}

#[derive(Args)]
struct PrepArgs {
    #[arg(help = "The video file.")]
    input: PathBuf,
    #[arg(short = 'o', long, help = "The file to write: .mp4, .mov or .mkv, or the JSON of scenes and track.")]
    output: PathBuf,
    #[arg(long, value_parser = parse_clip_time, help = "Start here, on the clip's own clock: 2s or 500ms.")]
    from: Option<f64>,
    #[arg(long, value_parser = parse_clip_time, help = "Stop here; clips over 10 minutes need --from or --to.")]
    to: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum PreviewTargetArg {
    Macos,
    Linux,
    Windows,
    Web,
}

impl From<PreviewTargetArg> for crate::preview::PreviewTarget {
    fn from(value: PreviewTargetArg) -> Self {
        match value {
            PreviewTargetArg::Macos => Self::Macos,
            PreviewTargetArg::Linux => Self::Linux,
            PreviewTargetArg::Windows => Self::Windows,
            PreviewTargetArg::Web => Self::Web,
        }
    }
}

#[derive(Args)]
struct PreviewArgs {
    /// The TSX entry: a file, or an app directory whose nsh.json names one.
    entry: PathBuf,
    #[command(flatten)]
    remote: RemoteArgs,
    /// Render a half-scale MP4 and open it, instead of the preview window.
    #[arg(long, group = "mode")]
    video: bool,
    /// Legacy and deprecated (no longer maintained): serve the web studio in the browser; use `supermotion preview`
    /// (the native studio) instead.
    #[arg(long, group = "mode")]
    exact: bool,
    /// Open the preview in NSH's host for this platform (nsh run --target) instead of a window here.
    #[arg(long, value_enum, conflicts_with_all = ["video", "exact"])]
    target: Option<PreviewTargetArg>,
    /// The composition id to show (with --video or --exact); defaults to the first registered one.
    #[arg(long, requires = "mode")]
    composition: Option<String>,
    /// Re-render when a file next to the entry changes (with --video).
    #[arg(long, requires = "video")]
    watch: bool,
    /// Device pixels per point (with --video or --exact); defaults to 0.5.
    #[arg(long, requires = "mode")]
    scale: Option<f32>,
    /// A JSON object, or @file.json, merged over the composition's defaultProps (with --video or --exact).
    #[arg(long, requires = "mode")]
    props: Option<String>,
    /// Suppress the progress line (with --video).
    #[arg(long, requires = "video")]
    quiet: bool,
    /// The port to serve on (with --exact or --target web); with --exact, 0 picks a free one.
    #[arg(long)]
    port: Option<u16>,
    /// The address to listen on (with --exact): 127.0.0.1 by default; 0.0.0.0 or a LAN address serves the network.
    #[arg(long, value_name = "ADDR", requires = "exact")]
    host: Option<std::net::IpAddr>,
    /// Fall back to the system's installed fonts after the registered and bundled ones (with --video or --exact).
    #[arg(long, requires = "mode")]
    system_fonts: bool,
    /// Average this many sub-frames per frame, 1-64, at a 180 degree shutter (with --video or --exact). Overrides the
    /// composition's motionBlur.
    #[arg(long, value_name = "N", requires = "mode", value_parser = clap::value_parser!(u32).range(1..=64))]
    motion_blur: Option<u32>,
    /// Do not open the browser (with --exact).
    #[arg(long, requires = "exact")]
    no_open: bool,
    /// Painter: auto paints heavy frames (4K, motion blur, filters, shaders) on the GPU when there is one; cpu or gpu
    /// forces one, and gpu fails without a GPU.
    #[arg(long, value_enum, default_value = "auto")]
    renderer: RendererArg,
}

#[derive(Args)]
struct StudioHostArgs {
    #[arg(long)]
    entry: PathBuf,
    #[arg(long, hide = true)]
    cache_bytes: Option<u64>,
}

#[derive(clap::Args)]
struct Preview3dArgs {
    #[arg(long)]
    entry: PathBuf,
    #[arg(long)]
    out_dir: PathBuf,
    #[arg(long, default_value_t = crate::preview_3d::DEFAULT_MAX_SIDE, value_parser = clap::value_parser!(u32).range(1..=4096))]
    max_side: u32,
    #[arg(long, value_enum, default_value = "auto")]
    renderer: RendererArg,
}

#[derive(Args)]
struct DevArgs {
    /// The TSX entry.
    entry: PathBuf,
    /// How many frames to step.
    #[arg(long, default_value_t = 1)]
    frames: u32,
    /// The composition id.
    #[arg(long)]
    select: Option<String>,
}

#[derive(Args)]
struct SkillArgs {
    /// A reference page to print instead of the guide: animation, text, effects, charts, …
    #[arg(conflicts_with_all = ["output", "force"])]
    area: Option<String>,
    /// Write the guide to this file, and its pages to reference/ beside it, instead of printing it.
    #[arg(short = 'o', long = "out")]
    output: Option<PathBuf>,
    /// Replace the guide and its pages if they exist (with --out).
    #[arg(long, requires = "output")]
    force: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum CodecArg {
    H264,
    Hevc,
    #[value(name = "hevc-alpha")]
    HevcAlpha,
    #[value(name = "prores", alias = "prores-hq")]
    ProRes422,
    #[value(name = "prores4444", alias = "prores-4444")]
    ProRes4444,
    #[value(name = "prores-422")]
    ProRes422Standard,
    #[value(name = "prores-lt")]
    ProResLt,
    #[value(name = "prores-proxy")]
    ProResProxy,
    Vp9,
    Av1,
    Webp,
    Apng,
    Gif,
}

impl From<CodecArg> for Codec {
    fn from(value: CodecArg) -> Self {
        match value {
            CodecArg::H264 => Self::H264,
            CodecArg::Hevc => Self::Hevc,
            CodecArg::HevcAlpha => Self::HevcAlpha,
            CodecArg::ProRes422 => Self::ProRes422,
            CodecArg::ProRes4444 => Self::ProRes4444,
            CodecArg::ProRes422Standard => Self::ProRes422Standard,
            CodecArg::ProResLt => Self::ProResLt,
            CodecArg::ProResProxy => Self::ProResProxy,
            CodecArg::Vp9 => Self::Vp9,
            CodecArg::Av1 => Self::Av1,
            CodecArg::Webp => Self::WebpAnim,
            CodecArg::Apng => Self::Apng,
            CodecArg::Gif => Self::Gif,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum InitTemplate {
    Blank,
    Captions,
    Explainer,
    Chart,
    Social,
    Product,
    Podcast,
    Quote,
    Countdown,
    Listicle,
    News,
    Quiz,
    Code,
    Changelog,
    Stats,
    BarRace,
    Lyrics,
    Event,
    Pitch,
    Showreel,
    Promo,
    Listing,
    Slideshow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum InitFormat {
    #[value(name = "16:9")]
    Landscape,
    #[value(name = "9:16")]
    Portrait,
    #[value(name = "1:1")]
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum InitStyle {
    EditorialFolio,
    RisographCobalt,
    AtelierBloom,
    NeobrutalZine,
    BroadsidePoster,
    SignalMagazine,
    SwissPrecision,
    DraftingVellum,
    KineticBroadcast,
    TactileCandy,
}

impl From<InitStyle> for Style {
    fn from(style: InitStyle) -> Self {
        match style {
            InitStyle::EditorialFolio => Self::EditorialFolio,
            InitStyle::RisographCobalt => Self::RisographCobalt,
            InitStyle::AtelierBloom => Self::AtelierBloom,
            InitStyle::NeobrutalZine => Self::NeobrutalZine,
            InitStyle::BroadsidePoster => Self::BroadsidePoster,
            InitStyle::SignalMagazine => Self::SignalMagazine,
            InitStyle::SwissPrecision => Self::SwissPrecision,
            InitStyle::DraftingVellum => Self::DraftingVellum,
            InitStyle::KineticBroadcast => Self::KineticBroadcast,
            InitStyle::TactileCandy => Self::TactileCandy,
        }
    }
}

impl From<InitTemplate> for Template {
    fn from(template: InitTemplate) -> Self {
        match template {
            InitTemplate::Blank => Self::Blank,
            InitTemplate::Captions => Self::Captions,
            InitTemplate::Explainer => Self::Explainer,
            InitTemplate::Chart => Self::Chart,
            InitTemplate::Social => Self::Social,
            InitTemplate::Product => Self::Product,
            InitTemplate::Podcast => Self::Podcast,
            InitTemplate::Quote => Self::Quote,
            InitTemplate::Countdown => Self::Countdown,
            InitTemplate::Listicle => Self::Listicle,
            InitTemplate::News => Self::News,
            InitTemplate::Quiz => Self::Quiz,
            InitTemplate::Code => Self::Code,
            InitTemplate::Changelog => Self::Changelog,
            InitTemplate::Stats => Self::Stats,
            InitTemplate::BarRace => Self::BarRace,
            InitTemplate::Lyrics => Self::Lyrics,
            InitTemplate::Event => Self::Event,
            InitTemplate::Pitch => Self::Pitch,
            InitTemplate::Showreel => Self::Showreel,
            InitTemplate::Promo => Self::Promo,
            InitTemplate::Listing => Self::Listing,
            InitTemplate::Slideshow => Self::Slideshow,
        }
    }
}

impl From<InitFormat> for Aspect {
    fn from(format: InitFormat) -> Self {
        match format {
            InitFormat::Landscape => Self::Landscape,
            InitFormat::Portrait => Self::Portrait,
            InitFormat::Square => Self::Square,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum FormatArg {
    Png,
    Jpeg,
    Webp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lower")]
enum PresetArg {
    UltraFast,
    SuperFast,
    VeryFast,
    Faster,
    Fast,
    Medium,
    Slow,
    Slower,
    VerySlow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lower")]
enum TuneArg {
    Film,
    Animation,
    Grain,
    StillImage,
    FastDecode,
    ZeroLatency,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lower")]
enum PixelFormatArg {
    Yuv420p,
    Yuv420p10,
    Yuv422p10,
    Yuv444p,
}

impl From<PresetArg> for Preset {
    fn from(value: PresetArg) -> Self {
        match value {
            PresetArg::UltraFast => Self::UltraFast,
            PresetArg::SuperFast => Self::SuperFast,
            PresetArg::VeryFast => Self::VeryFast,
            PresetArg::Faster => Self::Faster,
            PresetArg::Fast => Self::Fast,
            PresetArg::Medium => Self::Medium,
            PresetArg::Slow => Self::Slow,
            PresetArg::Slower => Self::Slower,
            PresetArg::VerySlow => Self::VerySlow,
        }
    }
}

impl From<TuneArg> for Tune {
    fn from(value: TuneArg) -> Self {
        match value {
            TuneArg::Film => Self::Film,
            TuneArg::Animation => Self::Animation,
            TuneArg::Grain => Self::Grain,
            TuneArg::StillImage => Self::StillImage,
            TuneArg::FastDecode => Self::FastDecode,
            TuneArg::ZeroLatency => Self::ZeroLatency,
        }
    }
}

impl From<PixelFormatArg> for PixelFormat {
    fn from(value: PixelFormatArg) -> Self {
        match value {
            PixelFormatArg::Yuv420p => Self::Yuv420p,
            PixelFormatArg::Yuv420p10 => Self::Yuv420p10le,
            PixelFormatArg::Yuv422p10 => Self::Yuv422p10le,
            PixelFormatArg::Yuv444p => Self::Yuv444p,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum SphericalArg {
    Equirectangular,
    Mono,
    #[value(name = "top-bottom", alias = "top_bottom")]
    TopBottom,
    #[value(name = "left-right", alias = "left_right")]
    LeftRight,
}

impl From<SphericalArg> for SphericalProjection {
    fn from(arg: SphericalArg) -> Self {
        match arg {
            SphericalArg::Equirectangular => Self::Equirectangular,
            SphericalArg::Mono => Self::Mono,
            SphericalArg::TopBottom => Self::TopBottom,
            SphericalArg::LeftRight => Self::LeftRight,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
enum HardwareArg {
    #[default]
    Auto,
    Software,
    Videotoolbox,
    Nvenc,
    Qsv,
    Amf,
    Vaapi,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
enum RendererArg {
    #[default]
    Auto,
    Cpu,
    Gpu,
}

impl From<RendererArg> for Renderer {
    fn from(arg: RendererArg) -> Self {
        match arg {
            RendererArg::Auto => Self::Auto,
            RendererArg::Cpu => Self::Cpu,
            RendererArg::Gpu => Self::Gpu,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
enum EncoderArg {
    #[default]
    Auto,
    Ffmpeg,
    Native,
    #[value(hide = true)]
    Null,
}

impl EncoderArg {
    fn backend(self) -> Backend {
        match self {
            Self::Auto => Backend::Auto,
            Self::Ffmpeg => Backend::Ffmpeg,
            Self::Native => Backend::Native,
            Self::Null => Backend::Auto,
        }
    }
}

impl From<HardwareArg> for Hardware {
    fn from(value: HardwareArg) -> Self {
        match value {
            HardwareArg::Auto => Self::Auto,
            HardwareArg::Software => Self::Software,
            HardwareArg::Videotoolbox => Self::VideoToolbox,
            HardwareArg::Nvenc => Self::Nvenc,
            HardwareArg::Qsv => Self::Qsv,
            HardwareArg::Amf => Self::Amf,
            HardwareArg::Vaapi => Self::Vaapi,
        }
    }
}

pub fn command() -> clap::Command {
    <Cli as clap::CommandFactory>::command()
}

enum MaybeExtensions {
    Ready(Extensions),
    Lazy,
}

impl MaybeExtensions {
    fn get(&mut self) -> &Extensions {
        if matches!(self, Self::Lazy) {
            *self = Self::Ready(Extensions::default());
        }
        match self {
            Self::Ready(extensions) => extensions,
            Self::Lazy => unreachable!(),
        }
    }
}

pub fn run(extensions: Extensions) -> ExitCode {
    run_inner(MaybeExtensions::Ready(extensions), false).0
}

pub fn run_for_main(extensions: Extensions) -> (ExitCode, bool) {
    run_inner(MaybeExtensions::Ready(extensions), true)
}

pub fn run_default_for_main() -> (ExitCode, bool) {
    run_inner(MaybeExtensions::Lazy, true)
}

fn needs_engine_thread(command: &Cmd) -> bool {
    match command {
        Cmd::Render(_)
        | Cmd::Still(_)
        | Cmd::Handout(_)
        | Cmd::Frames(_)
        | Cmd::Strip(_)
        | Cmd::Lights(_)
        | Cmd::Check(_)
        | Cmd::Frame(_)
        | Cmd::Bench(_)
        | Cmd::Compositions(_)
        | Cmd::Timeline(_)
        | Cmd::Batch(_)
        | Cmd::Dev(_)
        | Cmd::Preview3d(_)
        | Cmd::StudioHost(_)
        | Cmd::Mcp => true,
        Cmd::Preview(args) => args.video || args.exact,
        Cmd::Inspect(args) => is_composition(&args.video),
        Cmd::Audio { command: AudioCmd::At(_) } => true,
        Cmd::Audio { command: AudioCmd::Analyze(args) } => audio_qa::is_entry(&args.input),
        Cmd::Find(_)
        | Cmd::Show(_)
        | Cmd::Init { .. }
        | Cmd::Add(_)
        | Cmd::Diff(_)
        | Cmd::Capture(_)
        | Cmd::Doctor(_)
        | Cmd::Voice(_)
        | Cmd::Voices
        | Cmd::Transcribe(_)
        | Cmd::Lipsync(_)
        | Cmd::Prep { .. }
        | Cmd::Fonts { .. }
        | Cmd::Cache { .. }
        | Cmd::Telemetry { .. }
        | Cmd::Skill(_)
        | Cmd::Audio { command: AudioCmd::Beats { .. } | AudioCmd::Sfx { .. } } => false,
    }
}

fn needs_vulkan_icd(command: &Cmd) -> bool {
    needs_engine_thread(command) || matches!(command, Cmd::Doctor(_))
}

fn run_inner(extensions: MaybeExtensions, allow_fast_exit: bool) -> (ExitCode, bool) {
    let cli = Cli::parse();
    let json = command_json(&cli.command);
    let delegated = match &cli.command {
        Cmd::Init { dir, types: true, list: false, .. } => {
            runner::delegate_app(dir.as_deref().unwrap_or(Path::new(".")))
        }
        command => entry_of(command).map_or(Ok(None), runner::delegate),
    };
    match delegated {
        Ok(Some(code)) => return (ExitCode::from(code), false),
        Ok(None) => {}
        Err(error) => return (failed(error, json), false),
    }
    if needs_vulkan_icd(&cli.command) {
        nsh_render::prepare_vulkan_icd();
    }
    if needs_engine_thread(&cli.command) {
        let command = std::thread::Builder::new()
            .name("supermotion-command".into())
            .stack_size(crate::render::ENGINE_STACK_BYTES)
            .spawn(move || execute_command(cli.command, extensions, allow_fast_exit, json));
        match command {
            Ok(thread) => thread.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            Err(error) => {
                say!("supermotion: {}", Error::io("starting the command", error));
                (ExitCode::FAILURE, false)
            }
        }
    } else {
        execute_command(cli.command, extensions, allow_fast_exit, json)
    }
}

fn is_fast_exit_command(command: &Cmd) -> bool {
    matches!(command, Cmd::Render(_) | Cmd::Still(_) | Cmd::Frames(_))
}

fn can_fast_exit(command_eligible: bool, status: ExitCode) -> bool {
    command_eligible && status == ExitCode::SUCCESS
}

fn execute_command(
    command: Cmd,
    mut extensions: MaybeExtensions,
    allow_fast_exit: bool,
    json: bool,
) -> (ExitCode, bool) {
    let command_eligible = allow_fast_exit && is_fast_exit_command(&command);
    if command_eligible && matches!(command, Cmd::Render(_) | Cmd::Frames(_)) {
        render::enable_fast_exit();
    }
    crate::app_log::print_to_stderr();
    crate::bake::progress::show(true);
    if !matches!(command, Cmd::Preview(_) | Cmd::Preview3d(_) | Cmd::StudioHost(_) | Cmd::Mcp) {
        crate::app_log::hold_uncaught();
    }
    let cancel = Cancel::new();
    let interruptible = matches!(
        command,
        Cmd::Render(_)
            | Cmd::Still(_)
            | Cmd::Handout(_)
            | Cmd::Frames(_)
            | Cmd::Preview(_)
            | Cmd::Batch(_)
            | Cmd::StudioHost(_)
    );
    if interruptible && let Err(error) = install_interrupt(cancel.clone()) {
        say!("supermotion: {error}");
        return (ExitCode::FAILURE, false);
    }
    let result = match command {
        Cmd::Preview(args) if !args.video && !args.exact => match run_player(args, &cancel, extensions.get()) {
            Ok(code) => return (ExitCode::from(code), false),
            Err(error) => Err(error),
        },
        command => dispatch(command, &cancel, &mut extensions),
    };
    let status = match result {
        Ok(status) => status,
        Err(error) => failed(error, json),
    };
    crate::app_log::print_unreported();
    (status, can_fast_exit(command_eligible, status))
}

fn command_json(command: &Cmd) -> bool {
    match command {
        Cmd::Add(args) => args.json,
        Cmd::Render(args) => args.json,
        Cmd::Still(args) => args.json,
        Cmd::Handout(args) => args.json,
        Cmd::Lights(args) => args.json,
        Cmd::Frames(args) => args.json,
        Cmd::Compositions(args) => args.json,
        Cmd::Inspect(args) => args.json,
        Cmd::Batch(args) => args.json,
        Cmd::Doctor(args) => args.json,
        Cmd::Find(args) => args.json,
        Cmd::Show(args) => args.json,
        Cmd::Check(args) => args.json,
        Cmd::Frame(args) => args.json,
        Cmd::Timeline(args) => args.json,
        Cmd::Capture(args) => args.json,
        Cmd::Fonts { command } => match command {
            FontsCmd::List { json, .. } | FontsCmd::Add { json, .. } => *json,
        },
        Cmd::Cache { command } => match command {
            CacheCmd::Info { json } | CacheCmd::Clear { json } => *json,
        },
        Cmd::Audio { command } => match command {
            AudioCmd::Analyze(args) => args.json,
            AudioCmd::At(args) => args.json,
            AudioCmd::Beats { json, .. } => *json,
            AudioCmd::Sfx { .. } => false,
        },
        Cmd::Strip(_)
        | Cmd::Diff(_)
        | Cmd::Bench(_)
        | Cmd::Init { .. }
        | Cmd::Preview(_)
        | Cmd::Preview3d(_)
        | Cmd::StudioHost(_)
        | Cmd::Dev(_)
        | Cmd::Skill(_)
        | Cmd::Voice(_)
        | Cmd::Voices
        | Cmd::Transcribe(_)
        | Cmd::Lipsync(_)
        | Cmd::Prep { .. }
        | Cmd::Telemetry { .. }
        | Cmd::Mcp => false,
    }
}

fn entry_of(command: &Cmd) -> Option<&Path> {
    match command {
        Cmd::Render(args) => Some(&args.entry),
        Cmd::Still(args) => Some(&args.entry),
        Cmd::Handout(args) => Some(&args.entry),
        Cmd::Frames(args) => Some(&args.entry),
        Cmd::Strip(args) => Some(&args.entry),
        Cmd::Lights(args) => Some(&args.entry),
        Cmd::Check(args) => Some(&args.entry),
        Cmd::Frame(args) => Some(&args.entry),
        Cmd::Bench(args) => Some(&args.entry),
        Cmd::Compositions(args) => Some(&args.entry),
        Cmd::Batch(args) => Some(&args.entry),
        Cmd::Dev(args) => Some(&args.entry),
        Cmd::Preview(args) => Some(&args.entry),
        Cmd::Preview3d(args) => Some(&args.entry),
        Cmd::StudioHost(args) => Some(&args.entry),
        Cmd::Audio { command: AudioCmd::Analyze(args) } if audio_qa::is_entry(&args.input) => Some(&args.input),
        Cmd::Audio { command: AudioCmd::At(args) } => Some(&args.entry),
        Cmd::Timeline(args) => Some(&args.entry),
        Cmd::Inspect(args) if is_composition(&args.video) => Some(&args.video),
        Cmd::Audio { .. }
        | Cmd::Init { .. }
        | Cmd::Add(_)
        | Cmd::Inspect(_)
        | Cmd::Capture(_)
        | Cmd::Diff(_)
        | Cmd::Skill(_)
        | Cmd::Doctor(_)
        | Cmd::Find(_)
        | Cmd::Show(_)
        | Cmd::Voice(_)
        | Cmd::Voices
        | Cmd::Transcribe(_)
        | Cmd::Lipsync(_)
        | Cmd::Prep { .. }
        | Cmd::Fonts { .. }
        | Cmd::Cache { .. }
        | Cmd::Telemetry { .. }
        | Cmd::Mcp => None,
    }
}

fn failed(error: Error, json: bool) -> ExitCode {
    if json {
        report::emit(&json!({ "type": "error", "code": error.code(), "message": error.to_string() }));
    }
    match error {
        Error::Cancelled => {
            if !json {
                say!("interrupted");
            }
            ExitCode::from(INTERRUPTED)
        }
        error => {
            if !json {
                say!("supermotion: {error}");
            }
            ExitCode::FAILURE
        }
    }
}

fn install_interrupt(cancel: Cancel) -> Result<(), Error> {
    let presses = AtomicUsize::new(0);
    ctrlc::set_handler(move || {
        // why: the terminal may already be gone, so the cancel comes before anything is written.
        if presses.fetch_add(1, Ordering::SeqCst) == 0 {
            cancel.cancel();
            say!("interrupting (press Ctrl-C again to exit now)");
            return;
        }
        cancel.discard_partial();
        say!("interrupted");
        std::process::exit(i32::from(INTERRUPTED));
    })
    .map_err(|error| Error::io("installing the Ctrl-C handler", std::io::Error::other(error.to_string())))
}

fn dispatch(command: Cmd, cancel: &Cancel, extensions: &mut MaybeExtensions) -> Result<ExitCode, Error> {
    if let Some(access) = remote_access(&command, cancel) {
        remote::install(access);
    }
    match command {
        Cmd::Find(args) => run_find(args),
        Cmd::Show(args) => run_show(args),
        Cmd::Init { dir, force, template, format, style, list, types } => {
            if list {
                out!("{}", listing());
                return Ok(ExitCode::SUCCESS);
            }
            let dir = dir.unwrap_or_else(|| PathBuf::from("."));
            if types {
                out!("wrote {} in {}", names(&refresh_types(&dir, extensions.get())?), dir.display());
                if let Some(own) = unused_tsconfig(&dir) {
                    say!(
                        "supermotion: {} does not extend ./.supermotion/tsconfig.json, so it does not use these types: add that path to \"extends\"",
                        own.display()
                    );
                }
                return Ok(ExitCode::SUCCESS);
            }
            let scaffolded = scaffold_styled(&dir, force, template.into(), format.into(), style.map(Style::from))?;
            out!("scaffolded {} in {}", names(&scaffolded.files), dir.display());
            out!("next: supermotion render video.tsx -o out.mp4");
            Ok(ExitCode::SUCCESS)
        }
        Cmd::Add(args) => run_add(args).map(|()| ExitCode::SUCCESS),
        Cmd::Render(args) => run_render(args, cancel, extensions.get()).map(|()| ExitCode::SUCCESS),
        Cmd::Still(args) => run_still(args, cancel, extensions.get()).map(|()| ExitCode::SUCCESS),
        Cmd::Handout(args) => run_handout(args, cancel, extensions.get()).map(|()| ExitCode::SUCCESS),
        Cmd::Frames(args) => run_frames(args, cancel, extensions.get()).map(|()| ExitCode::SUCCESS),
        Cmd::Compositions(args) => run_compositions(args, extensions.get()).map(|()| ExitCode::SUCCESS),
        Cmd::Inspect(args) => run_inspect(args, extensions).map(|()| ExitCode::SUCCESS),
        Cmd::Timeline(args) => run_timeline(args, extensions.get()).map(|()| ExitCode::SUCCESS),
        Cmd::Capture(args) => run_capture(args).map(|()| ExitCode::SUCCESS),
        Cmd::Preview(args) => run_preview(args, cancel, extensions.get()).map(|()| ExitCode::SUCCESS),
        Cmd::Preview3d(args) => crate::preview_3d::run(crate::preview_3d::Preview3dConfig {
            entry: args.entry,
            out_dir: args.out_dir,
            max_side: args.max_side,
            renderer: args.renderer.into(),
        })
        .map(|()| ExitCode::SUCCESS),
        Cmd::StudioHost(args) => crate::studio_host::run(
            crate::studio_host::HostConfig {
                entry: args.entry,
                extensions: extensions.get().clone(),
                cache_bytes: args.cache_bytes,
            },
            cancel,
        )
        .map(|()| ExitCode::SUCCESS),
        Cmd::Dev(args) => run_dev(args, extensions.get()).map(|()| ExitCode::SUCCESS),
        Cmd::Skill(args) => run_skill(args).map(|()| ExitCode::SUCCESS),
        Cmd::Batch(args) => run_batch(args, cancel, extensions.get()).map(|()| ExitCode::SUCCESS),
        Cmd::Doctor(args) => run_doctor(args).map(|()| ExitCode::SUCCESS),
        Cmd::Voice(args) => run_voice(args).map(|()| ExitCode::SUCCESS),
        Cmd::Voices => run_voices().map(|()| ExitCode::SUCCESS),
        Cmd::Transcribe(args) => run_transcribe(args).map(|()| ExitCode::SUCCESS),
        Cmd::Lipsync(args) => run_lipsync(args).map(|()| ExitCode::SUCCESS),
        Cmd::Prep { command } => run_prep(command).map(|()| ExitCode::SUCCESS),
        Cmd::Fonts { command } => run_fonts(command).map(|()| ExitCode::SUCCESS),
        Cmd::Cache { command } => run_cache(command).map(|()| ExitCode::SUCCESS),
        Cmd::Telemetry { command } => run_telemetry(command).map(|()| ExitCode::SUCCESS),
        Cmd::Mcp => run_mcp(extensions.get()).map(|()| ExitCode::SUCCESS),
        Cmd::Strip(args) => run_strip(args, extensions.get()).map(|()| ExitCode::SUCCESS),
        Cmd::Lights(args) => run_lights(args, extensions.get()).map(|()| ExitCode::SUCCESS),
        Cmd::Check(args) => run_check(args, extensions.get()),
        Cmd::Frame(args) => run_frame(args, extensions.get()).map(|()| ExitCode::SUCCESS),
        Cmd::Diff(args) => run_diff(args),
        Cmd::Bench(args) => run_bench(args, cancel, extensions.get()).map(|()| ExitCode::SUCCESS),
        Cmd::Audio { command } => run_audio(command, cancel, extensions).map(|()| ExitCode::SUCCESS),
    }
}

fn run_add(args: AddArgs) -> Result<(), Error> {
    if args.list {
        let items = registry::official()?;
        if args.json {
            report::emit(&add_list_json(&items));
            return Ok(());
        }
        for item in items {
            let registry::Item { name, version, license, released, maintainer, description, .. } = item;
            out!("{name}\t{version}\t{license}\t{released}\t{maintainer}\t{description}");
        }
        return Ok(());
    }
    let request = registry::Request {
        names: &args.names,
        dir: &args.dir,
        allowed_licenses: &args.allow_license,
        force: args.force,
        dry_run: args.dry_run,
        diff: args.diff,
    };
    let added = registry::add(Path::new("."), &request)?;
    if !added.unofficial.is_empty() {
        eprintln!(
            "add: not official: this code runs when you render, with the project's permissions:\n  {}",
            added.unofficial.join("\n  ")
        );
    }
    let dry_run = args.dry_run || args.diff;
    if args.json {
        report::emit(&add_json(&added, dry_run));
        return Ok(());
    }
    for file in added.files {
        if let Some(diff) = file.diff {
            out!("{}", diff.trim_end_matches('\n'));
            continue;
        }
        let done = match (file.changed, dry_run) {
            (false, _) => "unchanged",
            (true, true) => "would write",
            (true, false) => "wrote",
        };
        out!("{done} {}", file.path);
    }
    for line in added.imports.iter().filter(|_| !args.diff) {
        out!("import {{ {} }} from \"{}\";", line.names.join(", "), line.from);
    }
    Ok(())
}

pub(crate) fn add_list_json(items: &[registry::Item]) -> Value {
    let entries: Vec<Value> = items
        .iter()
        .map(|item| {
            json!({
                "name": item.name,
                "version": item.version,
                "license": item.license,
                "released": item.released,
                "maintainer": item.maintainer,
                "description": item.description,
            })
        })
        .collect();
    json!({ "type": "result", "command": "add --list", "items": entries })
}

pub(crate) fn add_json(added: &registry::Added, dry_run: bool) -> Value {
    let files: Vec<Value> = added
        .files
        .iter()
        .map(|file| {
            let mut entry = json!({ "path": file.path, "changed": file.changed });
            if let Some(diff) = &file.diff {
                entry["diff"] = diff.as_str().into();
            }
            entry
        })
        .collect();
    let imports: Vec<Value> =
        added.imports.iter().map(|line| json!({ "from": line.from, "names": line.names })).collect();
    json!({
        "type": "result",
        "command": "add",
        "dryRun": dry_run,
        "items": added.items,
        "files": files,
        "imports": imports,
    })
}

fn run_audio(command: AudioCmd, cancel: &Cancel, extensions: &mut MaybeExtensions) -> Result<(), Error> {
    let (report, json) = match command {
        AudioCmd::Analyze(args) => {
            let entry = audio_qa::is_entry(&args.input);
            for (given, flag) in [(args.frames.is_some(), "--frames"), (args.studio.is_some(), "--studio")] {
                if given && !entry {
                    return Err(Error::invalid(format!("{flag} applies only to a TSX entry, not an audio file")));
                }
            }
            let extensions = extensions.get();
            let source = review_source(
                args.input,
                args.composition,
                args.props.as_deref(),
                1.0,
                args.studio.as_deref(),
                extensions,
            )?;
            let job = audio_qa::AnalyzeJob {
                frames: frame_span(args.frames.as_ref(), &source, None)?,
                input: source.entry,
                composition: source.composition,
                props: source.props,
                studio: source.studio,
                extensions: source.extensions,
                waveform: args.waveform,
                cancel: cancel.clone(),
            };
            (audio_qa::analyze_job(&job)?, args.json)
        }
        AudioCmd::At(args) => {
            let extensions = extensions.get();
            let studio = studio_document(args.studio.as_deref(), &args.entry, args.composition.as_deref(), extensions)?;
            let job = audio_qa::AtJob {
                studio,
                entry: args.entry,
                times: args.times,
                composition: args.composition,
                props: parse_props(args.props.as_deref())?,
                extensions: extensions.clone(),
                cancel: cancel.clone(),
            };
            (audio_qa::at_job(&job)?, args.json)
        }
        AudioCmd::Beats { file, json } => (audio_qa::beats_job(&file)?, json),
        AudioCmd::Sfx { name, output, seed, seconds } => {
            let seconds = seconds.map(|seconds| seconds.to_string());
            let wav =
                crate::materialized::sfx_wav(&name, &seed.to_string(), seconds.as_deref()).map_err(Error::invalid)?;
            return std::fs::write(&output, wav)
                .map_err(|error| Error::io(format!("writing {}", output.display()), error));
        }
    };
    if json {
        report::emit(&report);
    } else {
        print_audio(&report);
    }
    Ok(())
}

fn print_audio(report: &Value) {
    let number =
        |value: &Value, unit: &str| value.as_f64().map_or_else(|| "-inf".to_owned(), |n| format!("{n:.2} {unit}"));
    match report["command"].as_str() {
        Some("audio analyze") => {
            out!("integrated   {}", number(&report["integratedLufs"], "LUFS"));
            out!("range        {}", number(&report["loudnessRangeLu"], "LU"));
            out!("momentary    {} max", number(&report["momentaryMaxLufs"], "LUFS"));
            out!("short-term   {} max", number(&report["shortTermMaxLufs"], "LUFS"));
            out!("sample peak  {}", number(&report["samplePeakDbfs"], "dBFS"));
            out!("true peak    {}", number(&report["truePeakDbtp"], "dBTP"));
            out!("clipped      {} samples", report["clippedSamples"]);
            for span in report["silentRanges"].as_array().into_iter().flatten() {
                out!("silent       {}s..{}s", span["start"], span["end"]);
            }
            for sequence in report["sequences"].as_array().into_iter().flatten() {
                out!(
                    "sequence     {} {}s..{}s {}",
                    sequence["name"].as_str().unwrap_or_default(),
                    sequence["start"],
                    sequence["end"],
                    number(&sequence["integratedLufs"], "LUFS")
                );
            }
            if let Some(path) = report["waveform"].as_str() {
                out!("waveform     {path}");
            }
        }
        Some("audio at") => {
            for time in report["times"].as_array().into_iter().flatten() {
                out!("{}s (frame {})", time["seconds"], time["frame"]);
                for clip in time["clips"].as_array().into_iter().flatten() {
                    out!(
                        "  {} at {}s, {} gain, {} duck, rate {}, pan {}{}",
                        clip["file"].as_str().unwrap_or_default(),
                        clip["fileSeconds"],
                        number(&clip["gainDb"], "dB"),
                        number(&clip["duckedDb"], "dB"),
                        clip["rate"],
                        clip["pan"],
                        if clip["voice"] == true { ", voice" } else { "" }
                    );
                }
            }
        }
        _ => {
            out!("{} BPM", report["bpm"]);
            out!("beats   {}", report["beats"]);
            out!("onsets  {}", report["onsets"]);
        }
    }
}

fn report_left_out(left_out: &[(String, u64)]) {
    if left_out.is_empty() {
        return;
    }
    let parts: Vec<String> = left_out.iter().map(|(kind, count)| format!("{kind} x{count}")).collect();
    say!("note: not drawn in the video: {}", parts.join(", "));
}

pub(crate) fn default_codec(output: &Path) -> Codec {
    match Container::from_path(output) {
        Ok(Container::Gif) => Codec::Gif,
        Ok(Container::WebP) => Codec::WebpAnim,
        Ok(Container::APng) => Codec::Apng,
        Ok(Container::WebM) => Codec::Vp9,
        _ => Codec::H264,
    }
}

fn cancel_at_end_of_stdin(cancel: Cancel) -> Result<(), Error> {
    std::thread::Builder::new()
        .name("supermotion-stdin".into())
        .spawn(move || {
            let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
            cancel.cancel();
        })
        .map(|_| ())
        .map_err(|error| Error::io("watching standard input", error))
}

struct CompiledEntry<'a> {
    entry: &'a Path,
    extensions: &'a Extensions,
    fps: Option<f64>,
    studio: bool,
    bundle: Option<Arc<Bundle>>,
    metas: Option<Vec<CompositionMeta>>,
}

impl<'a> CompiledEntry<'a> {
    fn new(entry: &'a Path, extensions: &'a Extensions, fps: Option<f64>, studio: bool) -> Self {
        Self { entry, extensions, fps, studio, bundle: None, metas: None }
    }

    fn bundle(&mut self) -> Result<Arc<Bundle>, Error> {
        if let Some(bundle) = &self.bundle {
            return Ok(Arc::clone(bundle));
        }
        let bundle = Arc::new(compile_with(
            self.entry,
            &CompileOptions {
                extensions: self.extensions.clone(),
                fps: self.fps,
                studio: self.studio,
                ..CompileOptions::default()
            },
        )?);
        self.bundle = Some(Arc::clone(&bundle));
        Ok(bundle)
    }

    fn meta(&mut self, composition: Option<&str>) -> Result<CompositionMeta, Error> {
        if self.metas.is_none() {
            let bundle = self.bundle()?;
            self.metas = Some(render::compositions_from_bundle(&bundle)?);
        }
        let metas = self.metas.as_deref().expect("metas loaded");
        render::find_composition_meta(metas, self.entry, composition).cloned()
    }

    fn scale_of(
        &mut self,
        composition: Option<&str>,
        size: Option<(u32, u32)>,
        scale: f32,
        draft: bool,
    ) -> Result<f32, Error> {
        if size.is_none() && !draft {
            return Ok(scale);
        }
        let meta = self.meta(composition)?;
        let base = match size {
            Some((width, height)) => render::scale_to_meta(&meta, width, height)?,
            None => scale,
        };
        Ok(if draft { render::draft_scale_meta(&meta, base * 0.5) } else { base })
    }

    fn studio_document(
        &mut self,
        path: Option<&Path>,
        composition: Option<&str>,
    ) -> Result<Option<(String, EditDocument)>, Error> {
        let Some(path) = path else { return Ok(None) };
        let meta = self.meta(composition)?;
        studio_document_with_meta(Some(path), &meta)
    }

    fn review_source(
        &mut self,
        composition: Option<String>,
        props: Option<&str>,
        scale: f32,
        studio: Option<&Path>,
    ) -> Result<review::Source, Error> {
        let mut source = review::Source::new(self.entry);
        source.studio = self.studio_document(studio, composition.as_deref())?;
        source.composition = composition;
        source.props = parse_props(props)?;
        source.scale = scale;
        source.fps = self.fps;
        source.extensions = self.extensions.clone();
        source.bundle = Some(self.bundle()?);
        Ok(source)
    }
}

fn run_render(args: RenderArgs, cancel: &Cancel, extensions: &Extensions) -> Result<(), Error> {
    if args.stop_with_stdin {
        cancel_at_end_of_stdin(cancel.clone())?;
    }
    let codec = args.codec.map_or_else(|| default_codec(&args.output), Codec::from);
    let null_encoder = args.encoder == EncoderArg::Null;
    let audio_only = !null_encoder && Container::from_path(&args.output).is_ok_and(Container::is_audio_only);
    if audio_only && let Some(flag) = video_only_flag(&args) {
        return Err(Error::invalid(format!(
            "{flag} applies to video, and {} is audio only; write a video file or drop {flag}",
            args.output.display()
        )));
    }
    if !audio_only
        && !null_encoder
        && args.crf.is_some()
        && args.bitrate.is_none()
        && let Some(note) = videotoolbox_crf_warning(codec, args.hardware.into(), args.encoder, true)
    {
        say!("{note}");
    }
    let use_studio_tracks = !audio_only && args.cache.is_none();
    let opens_gpu = Renderer::from(args.renderer) == Renderer::Gpu && !audio_only;
    let _gpu = opens_gpu.then(nsh_render::SharedGpuContext::open_early);
    // why: the warnings about unknown props parse the whole TSX library, which fits beside bundling.
    std::thread::spawn(crate::props::components);
    let mut compiled = CompiledEntry::new(&args.entry, extensions, args.fps, use_studio_tracks);
    let scale = compiled.scale_of(args.composition.as_deref(), args.size, args.scale, args.draft)?;
    let encoding = encoding_of(&args)?;
    let mut job = RenderJob::new(&args.entry, &args.output);
    let source = compiled.review_source(args.composition, args.props.as_deref(), 1.0, args.studio.as_deref())?;
    let bundle = compiled.bundle()?;
    job.cancel = cancel.clone();
    job.frames = frame_span(args.frames.as_ref(), &source, args.fps)?;
    job.extensions = source.extensions;
    job.composition = source.composition;
    job.codec = codec;
    job.crf = args.crf;
    job.bitrate = args.bitrate.as_deref().map(parse_bitrate).transpose()?;
    job.hardware = args.hardware.into();
    job.backend = args.encoder.backend();
    job.null_encoder = null_encoder;
    job.delay_timeout = args.timeout.unwrap_or(job.delay_timeout);
    job.concurrency = args.concurrency;
    job.renderer = args.renderer.into();
    job.allow_software_gpu = args.allow_software_gpu;
    job.allow_slow_cpu = args.allow_slow_cpu;
    job.scale = scale;
    job.sized = args.size.is_some();
    job.fps = args.fps;
    job.props = source.props;
    job.studio = source.studio;
    job.frame_hashes = args.frame_hashes;
    job.timings = args.timings;
    job.cache = args.cache;
    job.motion_blur = motion_blur(args.motion_blur, args.shutter)?;
    job.system_fonts = args.system_fonts;
    job.encoding = encoding;
    job.spherical = args.spherical.map(Into::into);
    job.subtitles = args.subtitles;
    job.segments = args.segments.unwrap_or_default();
    system_fonts_note(args.system_fonts);
    if audio_only {
        let summary = render::render_audio_with_bundle(&job, bundle)?;
        if args.json {
            report::emit(&report::audio(&summary));
            return Ok(());
        }
        out!(
            "{} - {:.2}s of audio in {:.2}s",
            summary.output.display(),
            summary.duration_s,
            summary.elapsed.as_secs_f64()
        );
        return Ok(());
    }
    let interactive_cpu_prompt = !args.json && !args.stop_with_stdin;
    let summary = with_progress(&args.quiet, args.json, |progress| {
        render::render_with_bundle(&job, bundle, interactive_cpu_prompt, progress)
    })?;
    report_left_out(&summary.left_out);
    if summary.audio_left_out {
        say!("note: {codec} has no sound; the audio is left out");
    }
    if args.json {
        report::emit(&report::render(&summary));
        return Ok(());
    }
    if !args.quiet {
        let adapter = summary.gpu_adapter.as_deref().map_or_else(String::new, |name| format!(", gpu={name}"));
        let encoder = summary.encoder_used.as_deref().unwrap_or("none");
        say!("render: renderer={}, encoder={encoder}{adapter}", summary.renderer_used);
    }
    out!(
        "{} - {} frames ({} painted, {} held) in {:.2}s ({:.1} fps)",
        summary.output.display(),
        summary.frames,
        summary.painted,
        summary.deduped,
        summary.elapsed.as_secs_f64(),
        summary.fps
    );
    Ok(())
}

fn run_still(args: StillArgs, cancel: &Cancel, extensions: &Extensions) -> Result<(), Error> {
    let format = still_format(&args.output, args.quality)?;
    if args.ids && format != ImageFormat::Png {
        return Err(Error::invalid(format!("--ids draws on a .png still; got {}", args.output.display())));
    }
    let motion_blur = motion_blur(args.motion_blur, args.shutter)?;
    let mut compiled = CompiledEntry::new(&args.entry, extensions, args.fps, true);
    let source = compiled.review_source(
        args.composition.clone(),
        args.props.as_deref(),
        args.scale.unwrap_or(1.0),
        args.studio.as_deref(),
    )?;
    let frames = still_frames(&args.frame, &source, args.fps)?;
    let mut scale = compiled.scale_of(args.composition.as_deref(), args.size, args.scale.unwrap_or(1.0), args.draft)?;
    let mut crop = args.crop;
    if let Some(area) = args.crop
        && args.scale.is_none()
        && args.size.is_none()
        && !args.draft
    {
        let meta = compiled.meta(args.composition.as_deref())?;
        scale = zoom_for(area.width, meta.width, meta.height);
        crop = Some(zoom_crop(area, scale));
    }
    let view = crop.map(|area| unzoom_crop(area, scale));
    let bundle = compiled.bundle()?;
    system_fonts_note(args.system_fonts);
    let targets: Vec<render::StillTarget> = frames
        .iter()
        .map(|&frame| render::StillTarget {
            frame,
            output: if frames.len() > 1 { numbered(&args.output, frame) } else { args.output.clone() },
            format,
            crop,
            scope: args.scope,
            capture_list: args.ids,
        })
        .collect();
    let captures = render::render_stills(
        render::StillSessionConfig {
            entry: args.entry.clone(),
            bundle: Some(bundle),
            composition: args.composition,
            scale,
            fps: args.fps,
            props: source.props,
            motion_blur,
            system_fonts: args.system_fonts,
            cancel: cancel.clone(),
            delay_timeout: args.timeout.unwrap_or_else(|| crate::DriverOptions::default().delay_timeout),
            extensions: extensions.clone(),
            renderer: args.renderer.into(),
            allow_software_gpu: args.allow_software_gpu,
            allow_slow_cpu: args.allow_slow_cpu,
            interactive_cpu_prompt: !args.json,
            studio: source.studio,
            initial_frame: None,
            crop,
        },
        &targets,
    )?;
    for capture in captures {
        let summary = capture.summary;
        let ids = if args.ids {
            let list = capture.list.as_ref().expect("display list captured for ids");
            review::overlay_ids_with_list(capture.meta_width, capture.meta_height, list, &summary.path, view, scale)?
        } else {
            Vec::new()
        };
        if args.json {
            let mut line = report::still(&summary);
            if args.ids {
                line["ids"] = Value::Array(ids.iter().map(id_json).collect());
            }
            report::emit(&line);
            continue;
        }
        out!(
            "{} - frame {}, {}x{}, in {:.2}s",
            summary.path.display(),
            summary.frame,
            summary.width,
            summary.height,
            summary.elapsed.as_secs_f64()
        );
        for id in &ids {
            let area = id.region;
            out!(
                "  {:>3}  {:<5}  {},{},{},{}  {}",
                id.number,
                id.kind,
                area.x,
                area.y,
                area.width,
                area.height,
                id.label
            );
        }
    }
    Ok(())
}

fn run_handout(args: HandoutArgs, cancel: &Cancel, extensions: &Extensions) -> Result<(), Error> {
    let started = Instant::now();
    if !args.output.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("pdf")) {
        return Err(Error::invalid(format!("a handout is written as .pdf; got {}", args.output.display())));
    }
    let scale = args.scale.unwrap_or(1.0);
    let mut compiled = CompiledEntry::new(&args.entry, extensions, None, true);
    let source = compiled.review_source(args.composition, args.props.as_deref(), scale, None)?;
    let frames = still_frames(&args.at, &source, None)?;
    let bundle = compiled.bundle()?;
    system_fonts_note(args.system_fonts);
    let dir = tempfile::tempdir().map_err(|error| Error::io("creating a folder for the pages", error))?;
    let targets: Vec<render::StillTarget> = frames
        .iter()
        .enumerate()
        .map(|(index, &frame)| render::StillTarget {
            frame,
            output: dir.path().join(format!("page-{index:05}.jpg")),
            format: ImageFormat::Jpeg { quality: args.quality },
            crop: None,
            scope: None,
            capture_list: false,
        })
        .collect();
    let captures = render::render_stills(
        render::StillSessionConfig {
            entry: source.entry,
            bundle: Some(bundle),
            composition: source.composition,
            scale,
            fps: None,
            props: source.props,
            motion_blur: None,
            system_fonts: args.system_fonts,
            cancel: cancel.clone(),
            delay_timeout: crate::DriverOptions::default().delay_timeout,
            extensions: extensions.clone(),
            renderer: Renderer::Auto,
            allow_software_gpu: false,
            allow_slow_cpu: args.allow_slow_cpu,
            interactive_cpu_prompt: !args.json,
            studio: None,
            initial_frame: None,
            crop: None,
        },
        &targets,
    )?;
    let mut pages = Vec::with_capacity(captures.len());
    for capture in captures {
        let summary = capture.summary;
        let jpeg = std::fs::read(&summary.path)
            .map_err(|error| Error::io(format!("reading {}", summary.path.display()), error))?;
        let points = |pixels: u32| f64::from(pixels) / f64::from(scale);
        pages.push(pdf::Page {
            jpeg,
            pixels: (summary.width, summary.height),
            points: (points(summary.width), points(summary.height)),
        });
    }
    std::fs::write(&args.output, pdf::document(&pages))
        .map_err(|error| Error::io(format!("writing {}", args.output.display()), error))?;
    let seconds = started.elapsed().as_secs_f64();
    if args.json {
        report::emit(&report::handout(&args.output, &frames, seconds));
    } else {
        out!("{} - {} pages, in {seconds:.2}s", args.output.display(), pages.len());
    }
    Ok(())
}

fn id_json(id: &review::ElementId) -> Value {
    let area = id.region;
    json!({
        "number": id.number,
        "kind": id.kind,
        "label": id.label,
        "crop": [area.x, area.y, area.width, area.height],
    })
}

pub(crate) fn still_frames(list: &TimeList, source: &review::Source, fps: Option<f64>) -> Result<Vec<u32>, Error> {
    let plain: Option<Vec<u32>> = list
        .0
        .iter()
        .map(|point| match point {
            TimePoint::At(timespec::Offset::Frame(frame)) => Some(*frame),
            _ => None,
        })
        .collect();
    let frames = match plain {
        Some(frames) => frames,
        None => timespec::resolve_list(source, fps, list)?,
    };
    Ok(unique_in_order(frames))
}

pub(crate) fn unique_in_order(frames: Vec<u32>) -> Vec<u32> {
    let mut seen = std::collections::BTreeSet::new();
    frames.into_iter().filter(|frame| seen.insert(*frame)).collect()
}

fn frame_span(
    range: Option<&TimeRange>,
    source: &review::Source,
    fps: Option<f64>,
) -> Result<Option<FrameSpan>, Error> {
    range.map(|range| timespec::resolve_range(source, fps, range)).transpose()
}

fn composition_meta(
    entry: &Path,
    composition: Option<&str>,
    extensions: &Extensions,
) -> Result<CompositionMeta, Error> {
    let list = compositions_with(entry, extensions)?;
    let found = match composition {
        Some(id) => list.iter().find(|meta| meta.id == id),
        None => list.first(),
    };
    found.cloned().ok_or_else(|| {
        Error::invalid(format!("{} registers no composition {}", entry.display(), composition.unwrap_or("")))
    })
}

const ZOOM_WIDTH: f32 = 960.0;
const ZOOM_STEPS: f32 = 4.0;
const MAX_ZOOM: f32 = 8.0;
const MAX_ZOOMED_SIDE: f32 = 8192.0;

pub(crate) fn zoom_for(crop_width: u32, width: u32, height: u32) -> f32 {
    let wanted = (ZOOM_WIDTH / crop_width.max(1) as f32 * ZOOM_STEPS).floor() / ZOOM_STEPS;
    let fits = (MAX_ZOOMED_SIDE / width.max(height).max(1) as f32 * ZOOM_STEPS).floor() / ZOOM_STEPS;
    wanted.min(MAX_ZOOM).min(fits).max(1.0)
}

pub(crate) fn zoom_crop(crop: Crop, zoom: f32) -> Crop {
    let scaled = |value: u32| (value as f32 * zoom).floor() as u32;
    Crop::new(scaled(crop.x), scaled(crop.y), scaled(crop.width).max(1), scaled(crop.height).max(1))
}

fn unzoom_crop(crop: Crop, zoom: f32) -> Crop {
    let scaled = |value: u32| (value as f32 / zoom).round() as u32;
    Crop::new(scaled(crop.x), scaled(crop.y), scaled(crop.width).max(1), scaled(crop.height).max(1))
}

pub(crate) fn numbered(output: &Path, frame: u32) -> PathBuf {
    let stem = output.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    let name = match output.extension() {
        Some(extension) => format!("{stem}-{frame:05}.{}", extension.to_string_lossy()),
        None => format!("{stem}-{frame:05}"),
    };
    output.with_file_name(name)
}

fn run_frames(args: FramesArgs, cancel: &Cancel, extensions: &Extensions) -> Result<(), Error> {
    let mut compiled = CompiledEntry::new(&args.entry, extensions, args.fps, true);
    let scale = compiled.scale_of(args.composition.as_deref(), args.size, args.scale, args.draft)?;
    let mut job = FramesJob::new(&args.entry, &args.output);
    let source = compiled.review_source(args.composition, args.props.as_deref(), 1.0, args.studio.as_deref())?;
    let bundle = compiled.bundle()?;
    job.cancel = cancel.clone();
    job.frames = frame_span(args.frames.as_ref(), &source, args.fps)?;
    job.extensions = source.extensions;
    job.delay_timeout = args.timeout.unwrap_or(job.delay_timeout);
    job.composition = source.composition;
    job.concurrency = args.concurrency;
    job.renderer = args.renderer.into();
    job.allow_software_gpu = args.allow_software_gpu;
    job.allow_slow_cpu = args.allow_slow_cpu;
    job.scale = scale;
    job.fps = args.fps;
    job.props = source.props;
    job.studio = source.studio;
    job.format = match args.format {
        FormatArg::Png => ImageFormat::Png,
        FormatArg::Jpeg => ImageFormat::Jpeg { quality: args.quality },
        FormatArg::Webp => ImageFormat::WebP { quality: args.quality },
    };
    job.every = args.every;
    job.frame_pattern = args.frame_pattern;
    job.motion_blur = motion_blur(args.motion_blur, args.shutter)?;
    job.system_fonts = args.system_fonts;
    system_fonts_note(args.system_fonts);
    let summary = with_progress(&args.quiet, args.json, |progress| {
        render::render_frames_with_bundle(&job, bundle, !args.json, progress)
    })?;
    if args.json {
        report::emit(&report::frames(&summary));
        return Ok(());
    }
    let kind = match args.format {
        FormatArg::Png => "PNG",
        FormatArg::Jpeg => "JPEG",
        FormatArg::Webp => "WebP",
    };
    out!("{} - {} {kind} frames in {:.2}s", summary.dir.display(), summary.frames, summary.elapsed.as_secs_f64());
    Ok(())
}

pub(crate) fn studio_document_with_meta(
    path: Option<&Path>,
    meta: &CompositionMeta,
) -> Result<Option<(String, EditDocument)>, Error> {
    let Some(path) = path else { return Ok(None) };
    let text =
        std::fs::read_to_string(path).map_err(|error| Error::io(format!("reading {}", path.display()), error))?;
    let mut compositions =
        EditDocument::read_sidecar(&text, |id| if id == meta.id { meta.fps } else { 30.0 }).map_err(Error::invalid)?;
    let document = compositions
        .remove(&meta.id)
        .ok_or_else(|| Error::invalid(format!("{} has no layers for composition {:?}", path.display(), meta.id)))?;
    Ok(Some((meta.id.clone(), document)))
}

pub(crate) fn studio_document(
    path: Option<&Path>,
    entry: &Path,
    composition: Option<&str>,
    extensions: &Extensions,
) -> Result<Option<(String, EditDocument)>, Error> {
    let Some(path) = path else { return Ok(None) };
    let meta = composition_meta(entry, composition, extensions)?;
    studio_document_with_meta(Some(path), &meta)
}

fn review_source(
    entry: PathBuf,
    composition: Option<String>,
    props: Option<&str>,
    scale: f32,
    studio: Option<&Path>,
    extensions: &Extensions,
) -> Result<review::Source, Error> {
    let mut source = review::Source::new(entry);
    source.studio = studio_document(studio, &source.entry, composition.as_deref(), extensions)?;
    source.composition = composition;
    source.props = parse_props(props)?;
    source.scale = scale;
    source.extensions = extensions.clone();
    Ok(source)
}

fn run_strip(args: StripArgs, extensions: &Extensions) -> Result<(), Error> {
    let sampling = match (args.every, args.count) {
        (Some(seconds), _) => review::Sampling::Every(seconds),
        (None, count) => review::Sampling::Count(count.unwrap_or(review::DEFAULT_STRIP_COUNT)),
    };
    let sampling = match args.at {
        Some(list) => review::Sampling::At(list),
        None => sampling,
    };
    let mut compiled = CompiledEntry::new(&args.entry, extensions, None, true);
    let mut source =
        compiled.review_source(args.composition, args.props.as_deref(), args.scale, args.studio.as_deref())?;
    source.renderer = args.renderer.into();
    source.allow_slow_cpu = args.allow_slow_cpu;
    source.interactive_cpu_prompt = true;
    let job = review::StripJob {
        source,
        output: args.output,
        sampling,
        columns: args.cols,
        frames: args.frames,
        crop: args.crop,
    };
    let options = review::StripOptions::new().with_onion(args.onion);
    let summary = review::strip_with(&job, &options)?;
    let frames: Vec<String> = summary.frames.iter().map(u32::to_string).collect();
    out!("{} - {} thumbnails, {}x{}", summary.output.display(), summary.frames.len(), summary.width, summary.height);
    out!("frames {}", frames.join(", "));
    Ok(())
}

fn run_lights(args: LightsArgs, extensions: &Extensions) -> Result<(), Error> {
    let mut source = review_source(args.entry, args.composition, args.props.as_deref(), args.scale, None, extensions)?;
    source.renderer = args.renderer.into();
    let job =
        light_mix::LightsJob { source, at: args.at, targets: args.targets, regions: args.regions, output: args.output };
    let mixed = light_mix::run(&job)?;
    if args.json {
        report::emit(&report::lights(&mixed, job.output.as_deref()));
        return Ok(());
    }
    out!("{}: frame {} ({:.2}s)", mixed.composition, mixed.frame, mixed.seconds);
    if mixed.scenes > 1 {
        out!("the frame draws {} Scene3D; these are the lights of the largest", mixed.scenes);
    }
    out!("lights, in the order the scene adds them:");
    for (index, light) in mixed.lights.iter().enumerate() {
        let at = if light.position.is_null() { String::new() } else { format!(" at {}", light.position) };
        out!(
            "  {:>3}  intensity={{{}}}  was {}  {} {}{at}",
            index + 1,
            light.intensity,
            light.before,
            light.kind,
            light.color
        );
    }
    out!("brightness, 0 to 1:");
    for target in &mixed.targets {
        let short = if target.reached() { "" } else { "  not reached: these lights cannot do it together" };
        out!("  {}: asked {}, drawn {:.3}, was {:.3}{short}", target.name, target.asked, target.after, target.before);
    }
    if !mixed.drawn_once.is_empty() {
        out!("{} do not add up light by light; the drawn numbers include them", mixed.drawn_once.join(", "));
    }
    if let Some(output) = &job.output {
        out!("{} - 1 as it was, 2 with these strengths, then one picture per light", output.display());
    }
    Ok(())
}

fn run_check(args: CheckArgs, extensions: &Extensions) -> Result<ExitCode, Error> {
    let mut compiled = CompiledEntry::new(&args.entry, extensions, None, true);
    let mut source =
        compiled.review_source(args.composition, args.props.as_deref(), args.scale, args.studio.as_deref())?;
    source.renderer = args.renderer.into();
    source.allow_slow_cpu = args.allow_slow_cpu;
    source.interactive_cpu_prompt = !args.json;
    source.system_fonts = args.system_fonts;
    source.delay_timeout = args.timeout.unwrap_or(source.delay_timeout);
    system_fonts_note(args.system_fonts);
    let mut options = check_options(args.frames, args.every, args.safe_area, args.caption_zone, args.snapshots)?;
    if let Some(limit) = args.max_cps {
        if !(limit.is_finite() && limit > 0.0) {
            return Err(Error::invalid(format!("--max-cps takes a number above 0, got {limit}")));
        }
        options.max_cps = Some(limit);
    }
    let report = review::check_with(&source, &options)?;
    let fail_on_warning = args.fail_on == FailOnArg::Warning;
    if args.json {
        out!("{}", check_json(&report, fail_on_warning));
    } else {
        print_check(&report);
    }
    Ok(if check_passed(&report, fail_on_warning) { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

fn run_frame(args: FrameArgs, extensions: &Extensions) -> Result<(), Error> {
    if let Some(path) = args.output.as_deref().filter(|path| !review::is_png(path)) {
        return Err(Error::invalid(format!("the contact sheet is written as .png; got {}", path.display())));
    }
    let subjects = frame_cam::subjects(&args.subjects)?;
    let mut source = review_source(args.entry, args.composition, args.props.as_deref(), 1.0, None, extensions)?;
    source.renderer = args.renderer.into();
    let one = |list: &TimeList, name: &str| match still_frames(list, &source, None)?.as_slice() {
        [frame] => Ok(*frame),
        frames => Err(Error::invalid(format!("{name} takes one time, got {}", frames.len()))),
    };
    let at = one(&args.at, "--at")?;
    let until = args.until.as_ref().map(|until| one(until, "--until")).transpose()?;
    if let Some(until) = until.filter(|until| *until <= at) {
        return Err(Error::invalid(format!("--until {until} must be after --at {at}")));
    }
    let cores = || std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let job = FrameJob {
        source,
        at,
        until,
        subjects,
        tries: usize::from(args.tries),
        top: usize::from(args.top),
        workers: args.concurrency.map_or_else(cores, usize::from),
        sheet: args.output,
    };
    let found = frame_cam::find(&job)?;
    if args.json {
        let mut result = json!({
            "type": "result",
            "command": "frame",
            "tried": found.tried,
            "cameras": frame_cam::takes_json(&found.takes),
            "sheet": job.sheet.as_ref().map(|path| path.display().to_string()),
        });
        if let Some(refused) = found.refused {
            result["refused"] = json!(refused);
        }
        out!("{result}");
        return Ok(());
    }
    for (rank, take) in found.takes.iter().enumerate() {
        out!("{}  score {:.2}", rank + 1, take.score);
        for shot in &take.shots {
            out!("   frame {}  {}", shot.frame, shot.props());
            for subject in &shot.subjects {
                out!(
                    "     {}: {:.0}% visible, {:.0}% inside, {:.1}% of the picture",
                    subject.name,
                    subject.visible * 100.0,
                    subject.inside * 100.0,
                    subject.size * 100.0
                );
            }
        }
    }
    out!("tried {} cameras", found.tried);
    if let Some(refused) = found.refused {
        out!("refused {refused} pairs that cross the line between the first two subjects");
    }
    if let Some(path) = &job.sheet {
        out!("{}", path.display());
    }
    Ok(())
}

pub(crate) fn check_options(
    frames: Option<TimeRange>,
    every: Option<review::Every>,
    safe_area: bool,
    caption_zone: Option<f32>,
    snapshots: Option<PathBuf>,
) -> Result<review::CheckOptions, Error> {
    let caption_zone = caption_zone
        .map(|percent| {
            if percent.is_finite() && percent > 0.0 && percent < 100.0 {
                Ok(percent / 100.0)
            } else {
                Err(Error::invalid(format!("--caption-zone takes a percent above 0 and under 100, got {percent}")))
            }
        })
        .transpose()?;
    Ok(review::CheckOptions { frames, every, safe_area, caption_zone, snapshots, max_cps: None })
}

fn print_check(report: &review::CheckReport) {
    out!(
        "{}: {}x{}, {} frames at {} fps",
        report.composition,
        report.width,
        report.height,
        report.frames,
        format_fps(report.fps)
    );
    if report.checked.count() != report.frames || report.step > 1 {
        out!(
            "checked {} every {} frame{}",
            span_label(report.checked.start, report.checked.end),
            report.step,
            if report.step == 1 { "" } else { "s" }
        );
    }
    for finding in &report.findings {
        let when = finding.frames.map_or_else(String::new, |range| span_label(range.start, range.end));
        let node = finding.node.as_ref().map_or_else(String::new, |name| format!("{name:?}: "));
        let label = finding.location.as_ref().map_or(node, |at| format!("{at}: "));
        out!("  {:<7} {:<11} {:<13} {label}{}", finding.severity.as_str(), finding.code, when, finding.message);
        if let Some(fix) = &finding.fix {
            out!("  {:<33} fix: {fix}", "");
        }
        if let Some(path) = &finding.snapshot {
            out!("  {:<33} snapshot {}", "", path.display());
        }
    }
    for note in &report.notes {
        out!("note: {note}");
    }
    out!("{} errors, {} warnings", report.errors(), report.warnings());
}

fn span_label(start: u32, end: u32) -> String {
    if start == end { format!("frame {start}") } else { format!("frames {start}-{end}") }
}

fn check_passed(report: &review::CheckReport, fail_on_warning: bool) -> bool {
    report.errors() == 0 && !(fail_on_warning && report.warnings() > 0)
}

pub(crate) fn check_json(report: &review::CheckReport, fail_on_warning: bool) -> Value {
    let findings: Vec<Value> = report
        .findings
        .iter()
        .map(|finding| {
            let mut entry = json!({
                "code": finding.code,
                "severity": finding.severity.as_str(),
                "frames": finding.frames.map(|range| json!({ "start": range.start, "end": range.end })),
                "node": finding.node,
                "message": finding.message,
                "crop": finding.region.map(|area| format!("{},{},{},{}", area.x, area.y, area.width, area.height)),
                "suggestedColor": finding.suggested_color,
                "snapshot": finding.snapshot.as_ref().map(|path| path.display().to_string()),
            });
            if let Some(fix) = &finding.fix {
                entry["fix"] = json!(fix);
            }
            if let Some(location) = &finding.location {
                entry["location"] = json!(location);
            }
            entry
        })
        .collect();
    let bakes: Vec<Value> = report
        .bakes
        .iter()
        .map(|bake| {
            json!({
                "name": bake.name,
                "kind": bake.kind,
                "frames": bake.frames,
                "tracks": bake.tracks,
                "events": bake.events,
                "cached": bake.cached,
                "ms": bake.ms,
            })
        })
        .collect();
    let mut result = json!({
        "type": "result",
        "command": "check",
        "passed": check_passed(report, fail_on_warning),
        "composition": report.composition,
        "width": report.width,
        "height": report.height,
        "frames": report.frames,
        "fps": report.fps,
        "checked": { "start": report.checked.start, "end": report.checked.end, "step": report.step },
        "errors": report.errors(),
        "warnings": report.warnings(),
        "findings": findings,
        "bakes": bakes,
    });
    if !report.notes.is_empty() {
        result["notes"] = json!(report.notes);
    }
    if !report.watched.is_empty() {
        result["watched"] = watch3d::things_json(&report.watched);
    }
    result
}

fn run_diff(args: DiffArgs) -> Result<ExitCode, Error> {
    let job = review::DiffJob { a: args.a, b: args.b, threshold: args.threshold, output: args.output };
    let report = review::diff(&job)?;
    out!(
        "{} vs {}: {} frames compared, {} below {:.2}",
        job.a.display(),
        job.b.display(),
        report.similarities.len(),
        report.below_threshold,
        job.threshold
    );
    if report.unmatched > 0 {
        say!(
            "note: {} and {} hold {} and {} frames; {} frame numbers are in only one of them",
            job.a.display(),
            job.b.display(),
            report.frames_a,
            report.frames_b,
            report.unmatched
        );
    }
    if let Some((index, similarity)) = report.worst {
        out!("worst frame {index}: similarity {similarity:.4}");
    }
    if let Some(image) = &report.image {
        out!("image: {}", image.display());
    }
    Ok(if report.passed() { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

const BENCH_PAINTERS: [usize; 4] = [1, 2, 4, 8];

fn run_bench(args: BenchArgs, cancel: &Cancel, extensions: &Extensions) -> Result<(), Error> {
    let levels = args.concurrency.unwrap_or_else(|| BENCH_PAINTERS.to_vec());
    let mut source = review_source(
        args.entry,
        args.composition,
        args.props.as_deref(),
        args.scale,
        args.studio.as_deref(),
        extensions,
    )?;
    source.renderer = args.renderer.into();
    let rows = review::bench(&source, &levels, cancel)?;
    if let Some(first) = rows.first() {
        out!("{} frames per run", first.frames);
    }
    out!("{:>9}  {:>9}  {:>9}  {:>8}  {:>6}", "painters", "time", "fps", "painted", "held");
    for row in &rows {
        out!(
            "{:>9}  {:>8.2}s  {:>9.1}  {:>8}  {:>6}",
            row.concurrency,
            row.elapsed.as_secs_f64(),
            row.fps,
            row.painted,
            row.deduped
        );
    }
    Ok(())
}

fn system_fonts_note(enabled: bool) {
    if enabled {
        say!("note: --system-fonts is on; the render depends on the fonts installed on this machine");
    }
}

fn run_compositions(args: CompositionsArgs, extensions: &Extensions) -> Result<(), Error> {
    let list = compositions_with(&args.entry, extensions)?;
    if args.json {
        report::emit(&report::compositions(&args.entry, &list));
        return Ok(());
    }
    out!("{}:", args.entry.display());
    for meta in list {
        let seconds = f64::from(meta.duration_in_frames) / meta.fps;
        out!(
            "  {:<16} {}x{}  {} fps  {} frames  {:.2}s",
            meta.id,
            meta.width,
            meta.height,
            format_fps(meta.fps),
            meta.duration_in_frames,
            seconds
        );
        if let Some(props) = meta.schema.as_ref().map(report::schema_summary).filter(|props| !props.is_empty()) {
            out!("      props: {props}");
        }
    }
    Ok(())
}

fn is_composition(path: &Path) -> bool {
    let script = path
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| ["tsx", "ts", "jsx", "js"].iter().any(|known| extension.eq_ignore_ascii_case(known)));
    script || path.is_dir()
}

fn run_inspect(args: InspectArgs, extensions: &mut MaybeExtensions) -> Result<(), Error> {
    if is_composition(&args.video) {
        return run_inspect_composition(args, extensions.get());
    }
    let info = probe(&args.video)?;
    if args.json {
        report::emit(&report::inspect(&args.video, &info));
        return Ok(());
    }
    out!("{}", args.video.display());
    out!(
        "  video: {}, {}x{}, {}, {} fps, {} frames, {:.3}s",
        info.codec,
        info.width,
        info.height,
        info.pix_fmt,
        info.fps.as_arg(),
        info.frames,
        info.duration
    );
    let tags = [info.color_space.as_deref(), info.color_primaries.as_deref(), info.color_transfer.as_deref()]
        .into_iter()
        .map(|tag| tag.unwrap_or("-"))
        .collect::<Vec<_>>()
        .join(" / ");
    out!("  color: {tags} / {}", info.color_range.as_deref().unwrap_or("-"));
    out!("  audio: {}", if info.has_audio { "yes" } else { "no" });
    Ok(())
}

fn run_inspect_composition(args: InspectArgs, extensions: &Extensions) -> Result<(), Error> {
    let mut compiled = CompiledEntry::new(&args.video, extensions, None, true);
    let source =
        compiled.review_source(args.composition.clone(), args.props.as_deref(), args.scale, args.studio.as_deref())?;
    let report = mcp::inspect_composition(&source, &args.frame, args.elements)?;
    if args.json {
        out!("{report}");
        return Ok(());
    }
    out!(
        "{}: frame {} ({:.2}s) of {}, {}x{}, {} items",
        report["composition"].as_str().unwrap_or(""),
        report["frame"],
        report["time"].as_f64().unwrap_or(0.0),
        report["durationInFrames"],
        report["width"],
        report["height"],
        report["itemCount"]
    );
    out!("tracks:");
    for track in report["tracks"].as_array().into_iter().flatten() {
        out!(
            "  {:<8} {:<24} from {} to {}",
            track["kind"].as_str().unwrap_or(""),
            track["name"].as_str().unwrap_or("-"),
            track["from"],
            track["end"]
        );
    }
    out!("texts:");
    for text in report["texts"].as_array().into_iter().flatten() {
        out!("  {}  {:?}", bounds_label(&text["bounds"]), text["text"].as_str().unwrap_or(""));
    }
    if args.elements {
        out!("elements:");
        for element in report["elements"].as_array().into_iter().flatten() {
            out!(
                "  {:>3}  {:<5}  {}  {}",
                element["number"],
                element["kind"].as_str().unwrap_or(""),
                bounds_label(&element["bounds"]),
                element["label"].as_str().unwrap_or("")
            );
        }
    }
    out!("tree:");
    print_tree(&report["tree"], 1);
    Ok(())
}

fn bounds_label(bounds: &Value) -> String {
    let side = |name: &str| bounds[name].as_f64().unwrap_or(0.0);
    format!(
        "{:.0},{:.0} {:.0}x{:.0}",
        side("left"),
        side("top"),
        side("right") - side("left"),
        side("bottom") - side("top")
    )
}

fn print_tree(node: &Value, depth: usize) {
    let kind = node["kind"].as_str().unwrap_or("?");
    let mut line = format!("{}{kind}", "  ".repeat(depth));
    if node.get("bounds").is_some() {
        line.push(' ');
        line.push_str(&bounds_label(&node["bounds"]));
    }
    if let Some(text) = node["text"].as_str() {
        line.push_str(&format!(" {text:?}"));
    }
    if let Some(key) = node["key"].as_str() {
        line.push_str(&format!(" {key}"));
    }
    out!("{line}");
    for child in node["children"].as_array().into_iter().flatten() {
        print_tree(child, depth + 1);
    }
}

fn run_timeline(args: TimelineArgs, extensions: &Extensions) -> Result<(), Error> {
    let mut compiled = CompiledEntry::new(&args.entry, extensions, None, true);
    let source = compiled.review_source(args.composition, args.props.as_deref(), 1.0, args.studio.as_deref())?;
    let loaded = timespec::timeline(&source, None)?;
    let report = timeline_json(&loaded);
    if args.json {
        out!("{report}");
        return Ok(());
    }
    let meta = &loaded.meta;
    out!(
        "{}: {}x{}, {} fps, {} frames, {:.2}s",
        meta.id,
        meta.width,
        meta.height,
        format_fps(meta.fps),
        meta.duration_in_frames,
        f64::from(meta.duration_in_frames) / meta.fps
    );
    out!("scenes:");
    for scene in report["scenes"].as_array().into_iter().flatten() {
        out!(
            "  #{:<3} {:<24} frames {}-{}  {:.2}s-{:.2}s",
            scene["index"],
            scene["name"].as_str().unwrap_or("-"),
            scene["start"],
            scene["end"],
            scene["startSeconds"].as_f64().unwrap_or(0.0),
            scene["endSeconds"].as_f64().unwrap_or(0.0)
        );
    }
    out!("audio:");
    for clip in report["audio"].as_array().into_iter().flatten() {
        out!(
            "  {:<32} {:.2}s-{}  gain {}  pan {}  rate {}{}",
            clip["src"].as_str().unwrap_or(""),
            clip["start"].as_f64().unwrap_or(0.0),
            clip["end"].as_f64().map_or_else(|| "end".to_owned(), |end| format!("{end:.2}s")),
            gain_text(clip),
            clip["pan"],
            clip["rate"],
            if clip["loop"] == true { "  loop" } else { "" }
        );
    }
    out!("video:");
    for clip in report["video"].as_array().into_iter().flatten() {
        out!(
            "  {:<32} frames {}-{}{}",
            clip["name"].as_str().unwrap_or(""),
            clip["start"],
            clip["end"],
            if clip["sound"] == true { "  with sound" } else { "" }
        );
    }
    Ok(())
}

fn gain_text(clip: &Value) -> String {
    let points = clip["envelope"].as_array().into_iter().flatten();
    match points.filter_map(|point| point[1].as_f64()).reduce(f64::min) {
        Some(lowest) => format!("{lowest:.2}-{:.2}", clip["gain"].as_f64().unwrap_or(1.0)),
        None => clip["gain"].to_string(),
    }
}

pub(crate) fn timeline_json(loaded: &timespec::Loaded) -> Value {
    let meta = &loaded.meta;
    let seconds = |frame: u32| f64::from(frame) / meta.fps;
    let scenes: Vec<Value> = loaded
        .timeline
        .scenes
        .iter()
        .map(|scene| {
            json!({
                "index": scene.index,
                "name": scene.name,
                "start": scene.start,
                "end": scene.last(),
                "startSeconds": seconds(scene.start),
                "endSeconds": seconds(scene.end),
                "depth": scene.depth,
            })
        })
        .collect();
    let audio: Vec<Value> = loaded
        .audio
        .iter()
        .map(|clip| {
            json!({
                "src": clip.src,
                "start": clip.start_s,
                "end": clip.end_s,
                "trimStart": clip.trim_start_s,
                "trimEnd": clip.trim_end_s,
                "gain": clip.envelope.iter().map(|&(_, gain)| gain * clip.volume).reduce(f64::max).unwrap_or(clip.volume),
                "envelope": (!clip.envelope.is_empty()).then_some(&clip.envelope),
                "pan": clip.pan,
                "rate": clip.playback_rate,
                "loop": clip.looped,
                "fromVideo": clip.from_video,
            })
        })
        .collect();
    let video: Vec<Value> = loaded
        .tracks
        .iter()
        .filter(|track| track.kind == "video")
        .map(|track| {
            let start = track.from.max(0.0).round() as u32;
            let end = track.end.map_or(meta.duration_in_frames, |end| end.round() as u32).saturating_sub(1);
            json!({ "name": track.name, "start": start, "end": end, "sound": track.sound })
        })
        .collect();
    json!({
        "type": "result",
        "command": "timeline",
        "composition": meta.id,
        "width": meta.width,
        "height": meta.height,
        "fps": meta.fps,
        "durationInFrames": meta.duration_in_frames,
        "seconds": f64::from(meta.duration_in_frames) / meta.fps,
        "scenes": scenes,
        "audio": audio,
        "video": video,
    })
}

fn run_capture(args: CaptureArgs) -> Result<(), Error> {
    let mut job = capture::CaptureJob::new(args.url, args.output);
    job.width = args.width;
    job.height = args.height;
    job.full_page = args.full_page;
    job.browser = args.browser;
    job.timeout = args.timeout.unwrap_or(job.timeout);
    let summary = capture::capture(&job)?;
    if summary.capped {
        say!("note: the viewport is clamped to {}x{}", summary.width, summary.height);
    }
    if summary.full_height > summary.page_height {
        say!("note: the page is {} px tall; page.png holds its top {} px", summary.full_height, summary.page_height);
    }
    if args.json {
        let mut result = json!({
            "type": "result",
            "command": "capture",
            "url": summary.url,
            "browser": summary.browser.display().to_string(),
            "width": summary.width,
            "height": summary.height,
            "page": summary.page.display().to_string(),
            "tokens": summary.tokens.display().to_string(),
            "text": summary.text.display().to_string(),
        });
        if args.full_page {
            result["pageHeight"] = json!(summary.page_height);
            result["fullHeight"] = json!(summary.full_height);
        }
        report::emit(&result);
        return Ok(());
    }
    out!("{} - {}x{} with {}", summary.url, summary.width, summary.page_height, summary.browser.display());
    out!("  {}", summary.page.display());
    out!("  {}", summary.tokens.display());
    out!("  {}", summary.text.display());
    Ok(())
}

fn run_batch(args: BatchArgs, cancel: &Cancel, extensions: &Extensions) -> Result<(), Error> {
    let null_encoder = args.encoder == EncoderArg::Null;
    let audio_only = !null_encoder && Container::from_path(&args.output).is_ok_and(Container::is_audio_only);
    if audio_only && let Some(flag) = batch_video_only_flag(&args) {
        return Err(Error::invalid(format!(
            "{flag} applies to video, and {} is audio only; write a video file or drop {flag}",
            args.output.display()
        )));
    }
    let codec = args.codec.map_or_else(|| default_codec(&args.output), Codec::from);
    if !audio_only
        && !null_encoder
        && args.crf.is_some()
        && let Some(note) = videotoolbox_crf_warning(codec, args.hardware.into(), args.encoder, false)
    {
        say!("{note}");
    }
    let mut job = BatchJob::new(&args.entry, &args.data, &args.output);
    job.studio = studio_document(args.studio.as_deref(), &args.entry, args.composition.as_deref(), extensions)?;
    job.composition = args.composition;
    job.scale = args.scale;
    job.codec = args.codec.map(Codec::from);
    job.crf = args.crf;
    job.hardware = args.hardware.into();
    job.backend = args.encoder.backend();
    job.null_encoder = null_encoder;
    job.renderer = args.renderer.into();
    job.allow_software_gpu = args.allow_software_gpu;
    job.allow_slow_cpu = args.allow_slow_cpu;
    job.interactive_cpu_prompt = !args.json;
    job.concurrency = args.concurrency;
    job.spherical = args.spherical.map(Into::into);
    job.system_fonts = args.system_fonts;
    job.skip_existing = args.skip_existing;
    job.keep_going = args.keep_going;
    job.cancel = cancel.clone();
    job.extensions = extensions.clone();
    system_fonts_note(args.system_fonts);
    let json = args.json;
    let summary = batch::run(&job, |outcome| {
        if json {
            report::emit(&report::outcome(outcome));
        } else {
            print_outcome(outcome);
        }
    })?;
    if json {
        report::emit(&report::batch(&summary));
    } else {
        out!(
            "batch: {} rendered, {} skipped, {} failed, {} not run in {:.2}s",
            summary.rendered,
            summary.skipped,
            summary.failed,
            summary.not_run,
            summary.elapsed.as_secs_f64()
        );
    }
    if summary.failed > 0 {
        return Err(Error::Batch { failed: summary.failed, rows: summary.rows });
    }
    Ok(())
}

fn print_outcome(outcome: &batch::Outcome) {
    let position = format!("[{}/{}] {}", outcome.index, outcome.total, outcome.id);
    match &outcome.status {
        batch::Status::Rendered { frames, seconds } => {
            out!("{position} -> {} ({frames} frames, {seconds:.2}s)", outcome.output.display());
        }
        batch::Status::Skipped => out!("{position} skipped: {} exists", outcome.output.display()),
        batch::Status::Failed { message, .. } => say!("{position} failed: {message}"),
    }
}

fn run_doctor(args: DoctorArgs) -> Result<(), Error> {
    let checks = doctor::run();
    let failed = checks.iter().filter(|check| check.status == doctor::Status::Fail).count();
    if args.json {
        for check in &checks {
            report::emit(&report::check(check));
        }
        report::emit(&json!({ "type": "result", "command": "doctor", "ok": failed == 0, "failed": failed }));
    } else {
        for check in &checks {
            out!("{:<4} {:<10} {}", check.status.as_str(), check.name, check.detail);
        }
    }
    if failed > 0 {
        return Err(Error::invalid(format!("{failed} doctor check(s) failed")));
    }
    Ok(())
}

fn run_voice(args: VoiceArgs) -> Result<(), Error> {
    let timings = args.timings.unwrap_or_else(|| args.output.with_extension("json"));
    let output = args.output.clone();
    let summary = voice::synthesize(&voice::Synthesis {
        script: args.script,
        output: args.output,
        timings: timings.clone(),
        voice: args.voice,
        rate: args.rate,
        engine: args.engine,
        command: args.command,
        align: args.align.then_some(voice::Align { model: args.model, command: args.align_command }),
    })?;
    out!(
        "wrote {} ({:.2} s, {} scene(s), {} from the cache, engine {}) and {}",
        output.display(),
        summary.duration,
        summary.scenes,
        summary.cached,
        summary.engine,
        timings.display()
    );
    Ok(())
}

fn run_voices() -> Result<(), Error> {
    for line in voice::listed_voices()? {
        out!("{line}");
    }
    Ok(())
}

fn run_transcribe(args: TranscribeArgs) -> Result<(), Error> {
    let output = args.output.clone();
    let summary = voice::transcribe(&voice::Transcription {
        audio: args.audio,
        output: args.output,
        engine: args.engine,
        model: args.model,
        command: args.command,
    })?;
    out!("wrote {} word(s) to {} (engine {})", summary.words, output.display(), summary.engine);
    Ok(())
}

fn run_lipsync(args: LipsyncArgs) -> Result<(), Error> {
    let job = voice::Lipsync { audio: args.audio, output: args.output, language: args.language, script: args.script };
    let count = voice::lipsync(&job)?;
    out!("wrote {count} mouth cue(s) to {}", job.output.display());
    Ok(())
}

fn run_prep(command: PrepCmd) -> Result<(), Error> {
    let (args, filter) = match command {
        PrepCmd::Slowmo { clip, factor, mode } => (clip, Filter::Slowmo { factor, mode }),
        PrepCmd::Stabilize(clip) => (clip, Filter::Stabilize),
        PrepCmd::Denoise { clip, strength } => (clip, Filter::Denoise { strength }),
        PrepCmd::Deflicker(clip) => (clip, Filter::Deflicker),
        PrepCmd::Scenes(clip) => (clip, Filter::Scenes),
        PrepCmd::Track { clip, points } => (clip, Filter::Track { points }),
    };
    let job = prep::Job { input: args.input, output: args.output, from: args.from, to: args.to, filter };
    let done = prep::run(&job)?;
    out!("wrote {}{}", job.output.display(), if done.cached { " (from the cache)" } else { "" });
    for lost in done.lost {
        out!("{lost}");
    }
    Ok(())
}

fn remote_access(command: &Cmd, cancel: &Cancel) -> Option<RemoteAccess> {
    let access = match command {
        Cmd::Render(args) => args.remote.access(),
        Cmd::Still(args) => args.remote.access(),
        Cmd::Handout(args) => args.remote.access(),
        Cmd::Frames(args) => args.remote.access(),
        Cmd::Strip(args) => args.remote.access(),
        Cmd::Lights(args) => args.remote.access(),
        Cmd::Check(args) => args.remote.access(),
        Cmd::Frame(args) => args.remote.access(),
        Cmd::Bench(args) => args.remote.access(),
        Cmd::Batch(args) => args.remote.access(),
        Cmd::Preview(args) => args.remote.access(),
        Cmd::Timeline(args) => args.remote.access(),
        Cmd::Inspect(args) => args.remote.access(),
        Cmd::Compositions(args) => args.remote.access(),
        Cmd::Audio { command: AudioCmd::Analyze(args) } => args.remote.access(),
        Cmd::Audio { command: AudioCmd::At(args) } => args.remote.access(),
        Cmd::Fonts { command: FontsCmd::Add { .. } } => RemoteAccess::new(true, false),
        Cmd::Add(args) => RemoteAccess::new(args.allow_network, args.allow_private_network),
        _ => return None,
    };
    Some(access.with_cancel(cancel.clone()))
}

fn run_fonts(command: FontsCmd) -> Result<(), Error> {
    match command {
        FontsCmd::List { dir, json } => {
            let fonts = remote::local_font_headers(&dir)?;
            if json {
                report::emit(&fonts_list_json(&dir, &fonts));
                return Ok(());
            }
            for font in fonts {
                out!("{}\t{}", font.family, font.path.display());
            }
            Ok(())
        }
        FontsCmd::Add { family, weights, italic, dir, json } => {
            let files = remote::google_font_files(&family, &weights, italic)?;
            std::fs::create_dir_all(&dir).map_err(|error| Error::io(format!("creating {}", dir.display()), error))?;
            let urls: Vec<&str> = files.iter().map(|file| file.url.as_str()).collect();
            let cached_paths = remote::fetch_all(&urls)?;
            let mut written = Vec::with_capacity(files.len());
            let mut bytes = 0;
            for (file, cached) in files.iter().zip(cached_paths) {
                let style = if file.italic { "-Italic" } else { "" };
                let target = dir.join(format!("{}-{}{style}.ttf", family.replace(' ', ""), file.weight));
                bytes += std::fs::copy(&cached, &target)
                    .map_err(|error| Error::io(format!("writing {}", target.display()), error))?;
                written.push(target);
            }
            let licence = remote::google_font_page(&family);
            if json {
                report::emit(&fonts_add_json(&family, &dir, &written, bytes, &licence));
                return Ok(());
            }
            for target in written {
                out!("{}", target.display());
            }
            out!("size: {}", megabytes(bytes));
            out!("licence: {licence}");
            Ok(())
        }
    }
}

fn fonts_list_json(dir: &Path, fonts: &[remote::LocalFontHeader]) -> Value {
    let entries: Vec<Value> =
        fonts.iter().map(|font| json!({ "family": font.family, "path": font.path.display().to_string() })).collect();
    json!({
        "type": "result",
        "command": "fonts list",
        "dir": dir.display().to_string(),
        "fonts": entries,
    })
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", (bytes as f64 / 1e6).max(0.1))
}

fn fonts_add_json(family: &str, dir: &Path, files: &[PathBuf], bytes: u64, licence: &str) -> Value {
    let paths: Vec<String> = files.iter().map(|path| path.display().to_string()).collect();
    json!({
        "type": "result",
        "command": "fonts add",
        "family": family,
        "dir": dir.display().to_string(),
        "files": paths,
        "bytes": bytes,
        "licence": licence,
    })
}

fn run_telemetry(command: TelemetryCmd) -> Result<(), Error> {
    match command {
        TelemetryCmd::Off => telemetry::save(false)?,
        TelemetryCmd::On => telemetry::save(true)?,
        TelemetryCmd::Status => {}
    }
    match telemetry::off_reason() {
        Some(reason) => out!("telemetry is off: {reason}"),
        None => out!("telemetry is on"),
    }
    Ok(())
}

fn run_cache(command: CacheCmd) -> Result<(), Error> {
    let cache = remote::cache_root();
    match command {
        CacheCmd::Info { json } => {
            let media = remote::cache_info(&cache)?;
            let segments = remote::segment_cache_info(&cache)?;
            let bakes = remote::bake_cache_info(&cache)?;
            if json {
                report::emit(&cache_info_json(&media, &segments, &bakes));
                return Ok(());
            }
            for info in [media, segments, bakes] {
                out!("{}", info.directory.display());
                out!("{} files, {} bytes", info.files, info.bytes);
            }
            Ok(())
        }
        CacheCmd::Clear { json } => {
            let removed = remote::clear_cache(&cache)?;
            let removed_segments = remote::clear_segment_cache(&cache)?;
            let removed_bakes = remote::clear_bake_cache(&cache)?;
            let media_dir = cache.join("media");
            let segment_dir = cache.join(remote::SEGMENTS);
            let bake_dir = cache.join(crate::bake::BAKES);
            if json {
                report::emit(&cache_clear_json(
                    (&media_dir, removed),
                    (&segment_dir, removed_segments),
                    (&bake_dir, removed_bakes),
                ));
                return Ok(());
            }
            out!("removed {removed} files from {}", media_dir.display());
            out!("removed {removed_segments} files from {}", segment_dir.display());
            out!("removed {removed_bakes} files from {}", bake_dir.display());
            Ok(())
        }
    }
}

fn cache_info_json(info: &remote::CacheInfo, segments: &remote::CacheInfo, bakes: &remote::CacheInfo) -> Value {
    json!({
        "type": "result",
        "command": "cache info",
        "directory": info.directory.display().to_string(),
        "files": info.files,
        "bytes": info.bytes,
        "segments": {
            "directory": segments.directory.display().to_string(),
            "files": segments.files,
            "bytes": segments.bytes,
        },
        "bakes": {
            "directory": bakes.directory.display().to_string(),
            "files": bakes.files,
            "bytes": bakes.bytes,
        },
    })
}

fn cache_clear_json((directory, removed): (&Path, u64), segments: (&Path, u64), bakes: (&Path, u64)) -> Value {
    json!({
        "type": "result",
        "command": "cache clear",
        "directory": directory.display().to_string(),
        "removed": removed,
        "segments": { "directory": segments.0.display().to_string(), "removed": segments.1 },
        "bakes": { "directory": bakes.0.display().to_string(), "removed": bakes.1 },
    })
}

fn run_mcp(extensions: &Extensions) -> Result<(), Error> {
    let cwd = std::env::current_dir().map_err(|error| Error::io("reading the working directory", error))?;
    mcp::serve(std::io::stdin().lock(), std::io::stdout().lock(), &cwd, extensions)
}

fn run_player(args: PreviewArgs, cancel: &Cancel, extensions: &Extensions) -> Result<u8, Error> {
    let target = args.target.map(crate::preview::PreviewTarget::from);
    crate::preview::check(target, args.port)?;
    let nsh = crate::preview::nsh_binary(
        std::env::var_os("NSH").as_deref(),
        std::env::var_os("PATH").as_deref(),
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).as_deref(),
    )?;
    crate::preview::require_nsh(&nsh)?;
    let (width, height) =
        compositions_with(&args.entry, extensions)?.first().map_or((1920, 1080), |meta| (meta.width, meta.height));
    let prepared = crate::preview::prepare(&args.entry)?;
    if let Some(notice) = &prepared.notice {
        say!("{notice}");
    }
    let window = crate::preview::window_size(width, height);
    let launch = crate::preview::launch(&nsh, &prepared.entry, target, window, args.port)?;
    let binary_dir = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf));
    let child_path = crate::preview::child_path(std::env::var_os("PATH").as_deref(), binary_dir.as_deref());
    let mut child = Process::new(&launch.program)
        .args(&launch.args)
        .env("PATH", child_path)
        .env_remove(crate::runner::RUNNER_ENV)
        .spawn()
        .map_err(|error| Error::io(format!("starting {}", nsh.display()), error))?;
    let stop = if target == Some(crate::preview::PreviewTarget::Web) {
        "press Ctrl-C to stop"
    } else {
        "close the window or press Ctrl-C to stop"
    };
    out!("preview: {} ({stop})", prepared.entry.display());
    loop {
        // why: the terminal's Ctrl-C reaches nsh too, so nsh's exit ends this loop.
        if let Some(status) = child.try_wait().map_err(|error| Error::io("waiting for nsh", error))? {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            return Ok(status.code().and_then(|code| u8::try_from(code).ok()).unwrap_or(1));
        }
        if cancel.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Cancelled);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn run_exact(args: PreviewArgs, cancel: &Cancel, extensions: &Extensions) -> Result<(), Error> {
    say!(
        "warning: `preview --exact` (the web studio) is legacy and deprecated and is no longer maintained; use `supermotion preview` (the native studio)."
    );
    let mut options = ExactOptions::new(args.entry.clone());
    options.composition = args.composition;
    options.props = parse_props(args.props.as_deref())?;
    options.props_file = args.props.as_deref().and_then(|text| text.strip_prefix('@')).map(PathBuf::from);
    options.scale = args.scale.unwrap_or(0.5);
    options.port = args.port.unwrap_or(0);
    if let Some(host) = args.host {
        options.host = host;
    }
    options.system_fonts = args.system_fonts;
    options.motion_blur = motion_blur(args.motion_blur, None)?;
    system_fonts_note(args.system_fonts);
    options.extensions = extensions.clone();
    options.renderer = args.renderer.into();
    let server = Server::start(options)?;
    let url = server.url();
    out!("preview: {url} (Ctrl-C to stop)");
    for lan in server.lan_urls() {
        out!("preview on the network: {lan}");
    }
    if args.host.is_some_and(|host| !host.is_loopback()) {
        say!("note: anyone on this network can open the preview, render videos and save props into the project");
    }
    if !args.no_open {
        open(Path::new(&url))?;
    }
    while !cancel.is_cancelled() {
        std::thread::sleep(Duration::from_millis(100));
    }
    server.shutdown();
    Ok(())
}

fn run_preview(args: PreviewArgs, cancel: &Cancel, extensions: &Extensions) -> Result<(), Error> {
    if args.exact {
        return run_exact(args, cancel, extensions);
    }
    crate::preview::check(None, args.port)?;
    let dir = std::env::temp_dir().join("supermotion");
    std::fs::create_dir_all(&dir).map_err(|error| Error::io(format!("creating {}", dir.display()), error))?;
    let output = preview_output();
    let props = parse_props(args.props.as_deref())?;

    let render_once = || -> Result<(), Error> {
        let mut job = RenderJob::new(&args.entry, &output);
        job.cancel = cancel.clone();
        job.extensions = extensions.clone();
        job.composition = args.composition.clone();
        job.scale = args.scale.unwrap_or(0.5);
        job.codec = Codec::H264;
        job.crf = Some(30);
        job.hardware = Hardware::Auto;
        job.props = props.clone();
        job.renderer = args.renderer.into();
        job.system_fonts = args.system_fonts;
        job.motion_blur = motion_blur(args.motion_blur, None)?;
        let summary = with_progress(&args.quiet, false, |progress| render(&job, progress))?;
        report_left_out(&summary.left_out);
        out!("preview: {} ({:.1} fps)", summary.output.display(), summary.fps);
        Ok(())
    };

    render_once()?;
    open(&output)?;
    if !args.watch {
        return Ok(());
    }
    out!("watching {} for changes; Ctrl-C stops", args.entry.display());
    let mut last = snapshot(&args.entry);
    loop {
        std::thread::sleep(Duration::from_millis(500));
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let next = snapshot(&args.entry);
        if next != last {
            let changed = changed_paths(&last, &next);
            last = next;
            let (restart, render) = watch_decision(&changed, in_runner());
            if restart {
                say!("{RESTART_NOTE}");
            }
            if !render {
                continue;
            }
            match render_once() {
                Ok(()) => {}
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(error) => say!("supermotion: {error}"),
            }
        }
    }
}

pub(crate) const RESTART_NOTE: &str = "the app's Rust changed: restart supermotion to build it";

pub(crate) fn changed_paths(before: &[Entry], after: &[Entry]) -> Vec<PathBuf> {
    let paths: std::collections::BTreeSet<_> = before
        .iter()
        .filter(|entry| !after.contains(entry))
        .chain(after.iter().filter(|entry| !before.contains(entry)))
        .map(|(path, _, _)| path.clone())
        .collect();
    paths.into_iter().collect()
}

fn is_rust_source(path: &Path) -> bool {
    path.extension() == Some(OsStr::new("rs")) || path.file_name() == Some(OsStr::new("Cargo.toml"))
}

pub(crate) fn in_runner() -> bool {
    std::env::var_os(crate::runner::RUNNER_ENV).is_some()
}

pub(crate) fn watch_decision(changed: &[PathBuf], in_runner: bool) -> (bool, bool) {
    let rust = in_runner && changed.iter().any(|path| is_rust_source(path));
    let other = changed.iter().any(|path| !is_rust_source(path));
    (rust, !rust || other)
}

fn preview_output() -> PathBuf {
    std::env::temp_dir().join("supermotion").join(format!("preview-{}.mp4", std::process::id()))
}

fn run_find(args: FindArgs) -> Result<ExitCode, Error> {
    let finder = Finder::load().map_err(Error::engine)?;
    let kind = args.kind.as_deref();
    if args.list {
        let mut listed: Vec<_> = finder.entries().filter(|entry| kind.is_none_or(|kind| entry.kind == kind)).collect();
        listed.sort_by(|a, b| a.name.cmp(&b.name));
        if args.json {
            let entries: Vec<_> = listed
                .iter()
                .map(|entry| json!({ "name": entry.name, "kind": entry.kind, "one_line": entry.one_line }))
                .collect();
            report::emit(&json!({ "type": "find", "entries": entries }));
        } else {
            for entry in listed {
                out!("{} ({}): {}", entry.name, entry.kind, entry.one_line);
            }
        }
        return Ok(ExitCode::SUCCESS);
    }
    let needs: Vec<String> = args.need.into_iter().chain(args.more).collect();
    let answers: Vec<_> = needs.iter().map(|need| (need, finder.find(need, kind, usize::from(args.limit)))).collect();
    let status =
        if answers.iter().any(|(_, answer)| answer.matches.is_empty()) { ExitCode::FAILURE } else { ExitCode::SUCCESS };
    if args.json {
        report::emit(&find::report(&answers));
        return Ok(status);
    }
    for (index, (need, answer)) in answers.iter().enumerate() {
        if answers.len() > 1 {
            out!("{}{need}:", if index == 0 { "" } else { "\n" });
        }
        for term in &answer.terms {
            out!("{}: {}.", term.term, term.line);
        }
        for absent in &answer.unsupported {
            out!("Not supported: {}. Nearest: {} ({}).", absent.absent, absent.nearest.join(", "), absent.note);
        }
        if answer.matches.is_empty() && answer.unsupported.is_empty() {
            out!("No match for \"{need}\". Try other words, or run supermotion find --list.");
        }
        for (place, entry) in answer.matches.iter().enumerate() {
            out!("{}. {} ({}): {}", place + 1, entry.name, entry.kind, entry.one_line);
            out!("   {}", entry.example.replace('\n', "\n   "));
            if !entry.related.is_empty() {
                out!("   see also: {}", entry.related.join(", "));
            }
        }
    }
    Ok(status)
}

fn run_show(args: ShowArgs) -> Result<ExitCode, Error> {
    let finder = Finder::load().map_err(Error::engine)?;
    let items = show::items()?;
    let mut results = Vec::new();
    let mut status = ExitCode::SUCCESS;
    for (index, asked) in args.names.iter().enumerate() {
        let answer = show::look_up(&finder, &items, asked);
        if answer.is_err() {
            status = ExitCode::FAILURE;
        }
        if args.json {
            results.push(show::result(asked, &answer));
        } else {
            let text = match &answer {
                Ok(shown) => shown.text(),
                Err(hint) => format!("No entry named \"{asked}\". {hint}."),
            };
            out!("{}{text}", if index == 0 { "" } else { "\n" });
        }
    }
    if args.json {
        report::emit(&show::report(results));
    }
    Ok(status)
}

fn run_skill(args: SkillArgs) -> Result<(), Error> {
    match args.output {
        Some(path) => {
            for written in skill::write(&path, args.force)? {
                out!("wrote {}", written.display());
            }
        }
        None => {
            let page = args.area.as_deref().map_or(Ok(skill::GUIDE), skill::reference)?;
            let _ = std::io::stdout().write_all(page.as_bytes());
        }
    }
    Ok(())
}

fn run_dev(args: DevArgs, extensions: &Extensions) -> Result<(), Error> {
    use nsh_core::{ApproxTextEngine, Points, Size};
    use serde_json::json;

    let options = CompileOptions { extensions: extensions.clone(), ..CompileOptions::default() };
    let bundle = compile_with(&args.entry, &options)?;
    let viewport = Size::new(Points(1920.0), Points(1080.0));
    let mut driver = Driver::start(&bundle, viewport, 1.0, ApproxTextEngine)?;
    driver.resolve_compositions(None)?;
    driver.set_fonts(std::sync::Arc::new(nsh_render::FontRegistry::new(false)));
    let list = driver.compositions();
    let meta = driver.select(args.select.as_deref())?;
    let mut frames = Vec::new();
    for frame in 0..args.frames {
        let output = driver.step(frame)?;
        frames.push(json!({
            "frame": output.frame,
            "time": output.time,
            "items": output.batches.iter().map(|batch| batch.items.len()).sum::<usize>(),
            "texts": texts(&output.batches),
        }));
    }
    let report = json!({
        "entry": bundle.entry().display().to_string(),
        "assetRoot": bundle.asset_root().display().to_string(),
        "compositions": list.iter().map(|meta| json!({
            "id": meta.id,
            "width": meta.width,
            "height": meta.height,
            "fps": meta.fps,
            "durationInFrames": meta.duration_in_frames,
            "seed": meta.seed,
        })).collect::<Vec<_>>(),
        "selected": meta.id,
        "frames": frames,
    });
    out!("{}", serde_json::to_string_pretty(&report).map_err(|error| Error::engine(error.to_string()))?);
    Ok(())
}

fn texts(batches: &[nsh_core::MountBatch]) -> Vec<Value> {
    let mut out = Vec::new();
    for batch in batches {
        for item in &batch.items {
            if let nsh_core::MountItem::Text { text, .. } = item {
                out.push(Value::String(text.text.clone()));
                if out.len() == 8 {
                    return out;
                }
            }
        }
    }
    out
}

fn with_progress<T>(
    quiet: &bool,
    json: bool,
    render: impl FnOnce(Box<dyn FnMut(Progress) + Send>) -> Result<T, Error>,
) -> Result<T, Error> {
    if *quiet {
        crate::bake::progress::show(false);
        return render(Box::new(|_| {}));
    }
    if json {
        let lines = ProgressLines::start();
        return render(Box::new(lines.taker()));
    }
    let terminal = std::io::stderr().is_terminal();
    let progress: Box<dyn FnMut(Progress) + Send> = if terminal {
        Box::new(|progress| {
            say_inline!(
                "\r\x1b[2Kframe {}/{} - {} painted, {} held",
                progress.done(),
                progress.total,
                progress.painted,
                progress.deduped
            );
        })
    } else {
        let mut next = 0;
        Box::new(move |progress| {
            if progress.done() > 0 && progress.done() >= next {
                say!("frame {}/{}", progress.done(), progress.total);
                next = progress.done() + (progress.total / 20).max(1);
            }
        })
    };
    let result = render(progress);
    if terminal {
        say!();
    }
    result
}

const MAX_TIMEOUT_SECONDS: f64 = 31_536_000.0;

fn parse_timeout(text: &str) -> Result<Duration, String> {
    let seconds: f64 = text.parse().map_err(|_| format!("--timeout {text:?} is not a number of seconds"))?;
    if seconds.is_finite() && seconds > 0.0 && seconds <= MAX_TIMEOUT_SECONDS {
        Ok(Duration::from_secs_f64(seconds))
    } else {
        Err(format!("--timeout must be a positive number of seconds up to a year, got {text:?}"))
    }
}

fn parse_interval(text: &str) -> Result<f64, String> {
    parse_clip_time(text)
        .ok()
        .filter(|seconds| *seconds > 0.0)
        .ok_or_else(|| format!("expected a positive time such as 1s, 500ms or 2.5s, got {text:?}"))
}

fn parse_clip_time(text: &str) -> Result<f64, String> {
    let (number, seconds_per_unit) = match text.strip_suffix("ms") {
        Some(number) => (number, 0.001),
        None => (text.strip_suffix('s').unwrap_or(text), 1.0),
    };
    number
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map(|value| value * seconds_per_unit)
        .ok_or_else(|| format!("expected a time such as 0s, 500ms or 2.5s, got {text:?}"))
}

fn parse_bitrate(text: &str) -> Result<u64, Error> {
    let text = text.trim();
    let (number, scale) = match text.strip_suffix(['M', 'm']) {
        Some(number) => (number, 1_000_000),
        None => match text.strip_suffix(['k', 'K']) {
            Some(number) => (number, 1_000),
            None => (text, 1),
        },
    };
    let value: f64 = number
        .trim()
        .parse()
        .map_err(|_| Error::invalid(format!("{text:?} is not a bitrate: use 12M, 8000k or bps")))?;
    if !value.is_finite() || value <= 0.0 {
        return Err(Error::invalid(format!("bitrate must be positive, got {text:?}")));
    }
    Ok((value * f64::from(scale)) as u64)
}

fn parse_size(text: &str) -> Result<(u32, u32), String> {
    match text {
        "720p" => return Ok((1280, 720)),
        "1080p" => return Ok((1920, 1080)),
        "4k" => return Ok((3840, 2160)),
        _ => {}
    }
    let invalid = || format!("{text:?} is not a size: use 720p, 1080p, 4k or WxH such as 1280x720");
    let (width, height) = text.split_once(['x', 'X']).ok_or_else(invalid)?;
    let dimension = |value: &str| value.trim().parse::<u32>().ok().filter(|value| *value > 0).ok_or_else(invalid);
    Ok((dimension(width)?, dimension(height)?))
}

fn parse_light_target(text: &str) -> Result<(String, f32), String> {
    text.rsplit_once(':')
        .and_then(|(name, level)| Some((name.trim(), level.trim().parse::<f32>().ok()?)))
        .filter(|(name, level)| !name.is_empty() && *level > 0.0 && *level < 1.0)
        .map(|(name, level)| (name.to_owned(), level))
        .ok_or_else(|| {
            format!("{text:?} is not a target: use name:level with a level above 0 and below 1, as face:0.42")
        })
}

fn parse_light_region(text: &str) -> Result<(String, Crop), String> {
    let (name, area) = text
        .split_once('=')
        .filter(|(name, _)| !name.trim().is_empty())
        .ok_or_else(|| format!("{text:?} is not a region: use name=x,y,w,h, as face=860,240,180,220"))?;
    Ok((name.trim().to_owned(), parse_crop(area)?))
}

fn parse_crop(text: &str) -> Result<Crop, String> {
    let invalid =
        || format!("{text:?} is not a crop: use x,y,w,h in pixels with w and h above 0, such as 0,0,1280,720");
    let values: Vec<u32> =
        text.split(',').map(|value| value.trim().parse::<u32>().map_err(|_| invalid())).collect::<Result<_, _>>()?;
    match values.as_slice() {
        [x, y, width, height] if *width > 0 && *height > 0 => Ok(Crop::new(*x, *y, *width, *height)),
        _ => Err(invalid()),
    }
}

fn batch_video_only_flag(args: &BatchArgs) -> Option<&'static str> {
    [(args.codec.is_some(), "--codec"), (args.crf.is_some(), "--crf"), (args.spherical.is_some(), "--spherical")]
        .into_iter()
        .find_map(|(given, flag)| given.then_some(flag))
}

fn videotoolbox_crf_note(codec: Codec, resolved: Hardware, supports_bitrate: bool) -> Option<String> {
    if resolved != Hardware::VideoToolbox {
        return None;
    }
    // why: hevc-alpha has no software encoder, so the bitrate is its only rate control.
    let fix = match (codec == Codec::HevcAlpha, supports_bitrate) {
        (true, true) => "use --bitrate",
        (true, false) => "drop --crf",
        (false, true) => "use --bitrate or --hardware software",
        (false, false) => "use --hardware software",
    };
    Some(format!("note: --crf is ignored by VideoToolbox (fixed bitrate); {fix}"))
}

fn videotoolbox_crf_warning(
    codec: Codec,
    hardware: Hardware,
    encoder: EncoderArg,
    supports_bitrate: bool,
) -> Option<String> {
    // why: VideoToolbox ignores a CRF and encodes at a fixed bitrate.
    if encoder == EncoderArg::Native {
        return None;
    }
    let resolved = resolve_hardware(codec, hardware).ok()?;
    videotoolbox_crf_note(codec, resolved, supports_bitrate)
}

fn video_only_flag(args: &RenderArgs) -> Option<&'static str> {
    [
        (args.codec.is_some(), "--codec"),
        (args.bitrate.is_some(), "--bitrate"),
        (args.crf.is_some(), "--crf"),
        (args.preset.is_some(), "--preset"),
        (args.tune.is_some(), "--tune"),
        (args.gop.is_some(), "--gop"),
        (args.max_rate.is_some(), "--max-rate"),
        (args.pixel_format.is_some(), "--pixel-format"),
        (args.loop_count.is_some(), "--loop-count"),
        (args.size.is_some(), "--size"),
        (args.draft, "--draft"),
        (args.motion_blur.is_some(), "--motion-blur"),
        (args.frame_hashes.is_some(), "--frame-hashes"),
        (args.timings.is_some(), "--timings"),
        (args.cache.is_some(), "--cache"),
        (args.segments.is_some(), "--segments"),
        (args.spherical.is_some(), "--spherical"),
    ]
    .into_iter()
    .find_map(|(given, flag)| given.then_some(flag))
}

fn encoding_of(args: &RenderArgs) -> Result<Encoding, Error> {
    Ok(Encoding {
        preset: args.preset.map(Preset::from),
        tune: args.tune.map(Tune::from),
        gop: args.gop,
        max_rate: args.max_rate.as_deref().map(parse_bitrate).transpose()?,
        pixel_format: args.pixel_format.map(PixelFormat::from),
        audio_bitrate: args.audio_bitrate.as_deref().map(parse_bitrate).transpose()?,
        loop_count: args.loop_count,
        draft: args.draft,
        muted: args.muted,
    })
}

fn parse_segments(text: &str) -> Result<Segments, String> {
    if text == "auto" {
        return Ok(Segments::Auto);
    }
    match text.parse::<u32>() {
        Ok(1) => Ok(Segments::Off),
        Ok(count) if (2..=128).contains(&count) => Ok(Segments::Count(count)),
        _ => Err(format!("expected auto or a count from 1 to 128, got `{text}`")),
    }
}

fn motion_blur(samples: Option<u32>, shutter: Option<f64>) -> Result<Option<MotionBlur>, Error> {
    match samples {
        Some(samples) => Ok(Some(MotionBlur::new(samples, shutter.unwrap_or(180.0))?)),
        None => Ok(None),
    }
}

pub(crate) fn still_format(output: &Path, quality: u8) -> Result<ImageFormat, Error> {
    match output.extension().and_then(OsStr::to_str).map(str::to_ascii_lowercase).as_deref() {
        Some("png") => Ok(ImageFormat::Png),
        Some("jpg" | "jpeg") => Ok(ImageFormat::Jpeg { quality }),
        Some("webp") => Ok(ImageFormat::WebP { quality }),
        _ => Err(Error::invalid(format!("a still is written as .png, .jpg, .jpeg or .webp; got {}", output.display()))),
    }
}

fn parse_props(text: Option<&str>) -> Result<Option<Value>, Error> {
    let Some(text) = text else { return Ok(None) };
    let (source, json) = match text.strip_prefix('@') {
        Some("") => return Err(Error::invalid("--props @ needs a file name, as in --props @props.json")),
        Some(path) => {
            let json = std::fs::read_to_string(path)
                .map_err(|error| Error::io(format!("reading the --props file {path}"), error))?;
            (path, json.trim_start_matches('\u{feff}').to_owned())
        }
        None => ("--props", text.to_owned()),
    };
    let value: Value =
        serde_json::from_str(&json).map_err(|error| Error::invalid(format!("{source} is not JSON: {error}")))?;
    if !value.is_object() {
        return Err(Error::invalid(format!("{source} must be a JSON object")));
    }
    Ok(Some(value))
}

fn format_fps(fps: f64) -> String {
    if (fps - fps.round()).abs() < 1e-6 { format!("{}", fps.round() as i64) } else { format!("{fps:.2}") }
}

fn names(files: &[PathBuf]) -> String {
    files
        .iter()
        .map(|path| path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default())
        .collect::<Vec<_>>()
        .join(", ")
}

fn open(path: &Path) -> Result<(), Error> {
    let (program, args): (&str, &[&str]) = if cfg!(target_os = "macos") {
        ("open", &[])
    } else if cfg!(target_os = "windows") {
        ("cmd", &["/C", "start", ""])
    } else {
        ("xdg-open", &[])
    };
    let mut command = Process::new(program);
    command.args(args).arg(path).env_remove(crate::runner::RUNNER_ENV);
    match command.status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => {
            say!("supermotion: {program} exited with {status}; the preview is at {}", path.display());
            Ok(())
        }
        Err(error) => {
            say!("supermotion: could not run {program}: {error}; the preview is at {}", path.display());
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_interval_is_a_positive_time_in_seconds() {
        assert_eq!(parse_interval("1s"), Ok(1.0));
        assert_eq!(parse_interval("500ms"), Ok(0.5));
        assert_eq!(parse_interval("2.5"), Ok(2.5));
        assert!(parse_interval("0s").is_err());
        assert!(parse_interval("-1s").is_err());
        assert!(parse_interval("soon").is_err());
    }

    fn entry(path: &str, size: u64) -> Entry {
        (PathBuf::from(path), None, size)
    }

    #[test]
    fn changed_paths_are_the_entries_that_differ() {
        let before = [entry("a.tsx", 1), entry("b.rs", 2), entry("gone.tsx", 3)];
        let after = [entry("a.tsx", 1), entry("b.rs", 5), entry("new.rs", 4)];
        let changed = changed_paths(&before, &after);
        assert_eq!(changed, [PathBuf::from("b.rs"), PathBuf::from("gone.tsx"), PathBuf::from("new.rs")]);
    }

    #[test]
    fn rust_sources_are_rs_files_and_manifests() {
        assert!(is_rust_source(Path::new("native/src/lib.rs")));
        assert!(is_rust_source(Path::new("native/Cargo.toml")));
        assert!(!is_rust_source(Path::new("video.tsx")));
        assert!(!is_rust_source(Path::new("native/Cargo.lock")));
    }

    #[test]
    fn a_rust_change_restarts_the_runner_without_a_render_only_there() {
        let rust = [PathBuf::from("native/src/lib.rs")];
        let both = [PathBuf::from("native/src/lib.rs"), PathBuf::from("video.tsx")];
        let tsx = [PathBuf::from("video.tsx")];
        assert_eq!(watch_decision(&rust, true), (true, false));
        assert_eq!(watch_decision(&both, true), (true, true));
        assert_eq!(watch_decision(&rust, false), (false, true));
        assert_eq!(watch_decision(&tsx, true), (false, true));
    }

    #[test]
    fn preview_exact_takes_a_host_and_only_with_exact() {
        let cli = Cli::try_parse_from(["supermotion", "preview", "--exact", "--host", "0.0.0.0", "app.tsx"])
            .expect("--host parses with --exact");
        let Cmd::Preview(args) = &cli.command else { panic!("expected the preview command") };
        assert_eq!(args.host, Some(std::net::IpAddr::from([0, 0, 0, 0])));
        let loopback = Cli::try_parse_from(["supermotion", "preview", "--exact", "app.tsx"]).expect("preview parses");
        let Cmd::Preview(args) = &loopback.command else { panic!("expected the preview command") };
        assert_eq!(args.host, None);
        let error = Cli::try_parse_from(["supermotion", "preview", "--host", "0.0.0.0", "app.tsx"])
            .err()
            .expect("--host needs --exact");
        assert!(error.to_string().contains("--exact"), "{error}");
    }

    #[test]
    fn preview_takes_system_fonts_and_motion_blur_with_a_mode() {
        let cli = Cli::try_parse_from([
            "supermotion",
            "preview",
            "--exact",
            "--system-fonts",
            "--motion-blur",
            "8",
            "app.tsx",
        ])
        .expect("the flags parse with --exact");
        let Cmd::Preview(args) = &cli.command else { panic!("expected the preview command") };
        assert!(args.system_fonts);
        assert_eq!(args.motion_blur, Some(8));
        let video = Cli::try_parse_from(["supermotion", "preview", "--video", "--motion-blur", "2", "app.tsx"])
            .expect("--motion-blur parses with --video");
        let Cmd::Preview(args) = &video.command else { panic!("expected the preview command") };
        assert_eq!(args.motion_blur, Some(2));
        assert!(Cli::try_parse_from(["supermotion", "preview", "--motion-blur", "8", "app.tsx"]).is_err());
        assert!(Cli::try_parse_from(["supermotion", "preview", "--exact", "--motion-blur", "65", "app.tsx"]).is_err());
    }

    #[test]
    fn cli_parses_profiler_cache_onion_and_json_flags() {
        let cli = Cli::try_parse_from([
            "supermotion",
            "render",
            "app.tsx",
            "-o",
            "out.mp4",
            "--encoder",
            "null",
            "--timings",
            "timings.json",
            "--cache",
            "--segments",
            "2",
        ])
        .expect("render flags parse");
        let Cmd::Render(render_args) = &cli.command else {
            panic!("expected render command");
        };
        assert_eq!(render_args.encoder, EncoderArg::Null);
        assert_eq!(render_args.timings.as_deref(), Some(Path::new("timings.json")));
        assert_eq!(render_args.cache.as_deref(), Some(Path::new(".supermotion/cache/segments")));

        let with_dir =
            Cli::try_parse_from(["supermotion", "render", "app.tsx", "-o", "out.mp4", "--cache", "/tmp/seg"])
                .expect("explicit cache dir parses");
        let Cmd::Render(render_dir) = with_dir.command else {
            panic!("expected render command");
        };
        assert_eq!(render_dir.cache.as_deref(), Some(Path::new("/tmp/seg")));

        let strip = Cli::try_parse_from(["supermotion", "strip", "app.tsx", "-o", "strip.png", "--onion"])
            .expect("strip onion parses");
        let Cmd::Strip(strip_args) = strip.command else {
            panic!("expected strip command");
        };
        assert!(strip_args.onion);

        let fonts = Cli::try_parse_from(["supermotion", "fonts", "list", "my-fonts", "--json"]).expect("fonts --json");
        assert!(command_json(&fonts.command));

        let cache = Cli::try_parse_from(["supermotion", "cache", "info", "--json"]).expect("cache --json");
        assert!(command_json(&cache.command));
    }

    #[test]
    fn an_added_font_says_how_large_it_is() {
        assert_eq!(megabytes(25_346_196), "25.3 MB");
        assert_eq!(megabytes(40_000), "0.1 MB");
        let added = fonts_add_json("Poppins", Path::new("fonts"), &[PathBuf::from("fonts/a.ttf")], 1200, "page");
        assert_eq!(added["bytes"], 1200);
    }
}

#[cfg(test)]
mod review_cli_tests {
    use super::*;

    fn parse(args: &[&str]) -> Cmd {
        let mut full = vec!["supermotion"];
        full.extend_from_slice(args);
        Cli::try_parse_from(full).expect("parses").command
    }

    #[test]
    fn read_only_commands_take_the_network_flags() {
        for args in [
            &["timeline", "app.tsx"][..],
            &["inspect", "app.tsx"],
            &["compositions", "app.tsx"],
            &["audio", "analyze", "app.tsx"],
            &["audio", "at", "app.tsx", "0"],
        ] {
            let mut full = args.to_vec();
            full.extend(["--allow-network", "--allow-private-network"]);
            let access = remote_access(&parse(&full), &Cancel::new());
            assert!(access.is_some_and(|access| access.network()), "{args:?}");
        }
    }

    #[test]
    fn still_takes_a_list_of_times_a_crop_and_ids() {
        let Cmd::Still(args) = parse(&[
            "still",
            "app.tsx",
            "-o",
            "a.png",
            "--frame",
            "0s,Intro@50%,end",
            "--crop",
            "10,10,100,50",
            "--ids",
        ]) else {
            panic!("expected still");
        };
        assert_eq!(args.frame.0.len(), 3);
        assert!(args.frame.uses_scenes());
        assert_eq!(args.crop, Some(Crop::new(10, 10, 100, 50)));
        assert!(args.ids && args.scale.is_none());
    }

    #[test]
    fn still_takes_a_scope_but_not_together_with_ids() {
        let Cmd::Still(args) = parse(&["still", "app.tsx", "-o", "a.png", "--scope", "vectorscope"]) else {
            panic!("expected still");
        };
        assert_eq!(args.scope, Some(Scope::Vectorscope));
        let both = ["supermotion", "still", "app.tsx", "-o", "a.png", "--scope", "parade", "--ids"];
        assert!(Cli::try_parse_from(both).is_err());
    }

    #[test]
    fn check_takes_a_range_a_step_zones_snapshots_and_a_failure_level() {
        let Cmd::Check(args) = parse(&[
            "check",
            "app.tsx",
            "--frames",
            "Intro..Outro",
            "--every",
            "0.5s",
            "--fail-on",
            "warning",
            "--safe-area",
            "--caption-zone",
            "--snapshots",
            "snaps",
            "--renderer",
            "cpu",
            "--system-fonts",
            "--timeout",
            "5",
        ]) else {
            panic!("expected check");
        };
        assert!(args.frames.is_some_and(|range| range.uses_scenes()));
        assert_eq!(args.every, Some(review::Every::Seconds(0.5)));
        assert_eq!(args.fail_on, FailOnArg::Warning);
        assert!(args.safe_area && args.system_fonts);
        assert_eq!(args.caption_zone, Some(20.0));
        assert_eq!(args.snapshots.as_deref(), Some(Path::new("snaps")));
        assert_eq!(args.timeout, Some(Duration::from_secs(5)));
        let options = check_options(None, None, false, Some(15.0), None).expect("options");
        assert_eq!(options.caption_zone, Some(0.15));
        assert!(check_options(None, None, false, Some(100.0), None).is_err());
    }

    #[test]
    fn strip_at_conflicts_with_count_and_takes_a_range_and_crop_otherwise() {
        let mut full = vec!["supermotion", "strip", "app.tsx", "-o", "s.png", "--at", "0,end", "--count", "3"];
        assert!(Cli::try_parse_from(full.clone()).is_err());
        full.truncate(7);
        let Cmd::Strip(args) = Cli::try_parse_from(full).expect("at parses").command else {
            panic!("expected strip");
        };
        assert_eq!(args.at.map(|list| list.0.len()), Some(2));
        let Cmd::Strip(args) =
            parse(&["strip", "app.tsx", "-o", "s.png", "--frames", "Intro", "--crop", "0,0,64,36", "--onion"])
        else {
            panic!("expected strip");
        };
        assert!(args.frames.is_some() && args.crop.is_some() && args.onion);
    }

    #[test]
    fn timeline_inspect_and_capture_parse_their_flags() {
        let Cmd::Timeline(args) = parse(&["timeline", "app.tsx", "--composition", "main", "--json"]) else {
            panic!("expected timeline");
        };
        assert!(args.json && args.composition.as_deref() == Some("main"));
        let Cmd::Inspect(args) = parse(&["inspect", "video.tsx", "--elements", "--frame", "Intro@end"]) else {
            panic!("expected inspect");
        };
        assert!(args.elements && is_composition(&args.video) && !is_composition(Path::new("out.mp4")));
        let Cmd::Capture(args) = parse(&["capture", "example.com", "-o", "site", "--width", "800"]) else {
            panic!("expected capture");
        };
        assert_eq!((args.url.as_str(), args.width, args.height), ("example.com", 800, capture::DEFAULT_HEIGHT));
        let render = parse(&["render", "app.tsx", "-o", "a.mp4", "--frames", "Intro..Outro"]);
        assert!(matches!(render, Cmd::Render(args) if args.frames.as_ref().is_some_and(TimeRange::uses_scenes)));
    }

    #[test]
    fn lights_takes_several_targets_and_named_boxes() {
        let Cmd::Lights(args) = parse(&[
            "lights",
            "app.tsx",
            "--at",
            "96",
            "--target",
            "face:0.42,place:0.2",
            "--region",
            "face=860,240,180,220",
        ]) else {
            panic!("expected lights");
        };
        assert_eq!(args.targets, [("face".to_owned(), 0.42), ("place".to_owned(), 0.2)]);
        assert_eq!(args.regions, [("face".to_owned(), Crop::new(860, 240, 180, 220))]);
        for bad in ["face", "face:0", "face:1", ":0.4", "face:bright"] {
            assert!(parse_light_target(bad).is_err(), "{bad}");
        }
        assert!(parse_light_region("860,240,180,220").is_err());
        assert!(Cli::try_parse_from(["supermotion", "lights", "app.tsx"]).is_err(), "a target is needed");
    }

    #[test]
    fn a_small_crop_zooms_to_about_960_pixels_within_the_texture_limit() {
        assert_eq!(zoom_for(100, 1920, 1080), 4.25);
        assert_eq!(zoom_for(320, 640, 360), 3.0);
        assert_eq!(zoom_for(2000, 1920, 1080), 1.0);
        assert_eq!(zoom_crop(Crop::new(10, 20, 100, 50), 3.0), Crop::new(30, 60, 300, 150));
        assert_eq!(unzoom_crop(Crop::new(30, 60, 300, 150), 3.0), Crop::new(10, 20, 100, 50));
    }

    #[test]
    fn a_repeated_frame_is_rendered_once_in_first_seen_order() {
        assert_eq!(unique_in_order(vec![3, 1, 3, 2, 1]), vec![3, 1, 2]);
    }

    #[test]
    fn several_frames_are_written_to_numbered_files() {
        assert_eq!(numbered(Path::new("out/shot.png"), 12), PathBuf::from("out/shot-00012.png"));
        assert_eq!(numbered(Path::new("shot"), 3), PathBuf::from("shot-00003"));
    }
}

#[cfg(test)]
mod quiet_tests {
    use super::*;

    #[test]
    fn quiet_turns_bake_progress_off() {
        crate::bake::progress::show(true);
        with_progress(&true, false, |_| {
            assert!(!crate::bake::progress::shown());
            Ok(())
        })
        .expect("runs");
    }
}

#[cfg(test)]
mod timeout_tests {
    use super::parse_timeout;

    #[test]
    fn a_timeout_is_a_positive_number_of_seconds() {
        assert_eq!(parse_timeout("1.5").expect("parses").as_millis(), 1500);
        assert!(parse_timeout("0").is_err());
        assert!(parse_timeout("-3").is_err());
        assert!(parse_timeout("soon").is_err());
        assert!(parse_timeout("1e18").is_err());
    }
}

#[cfg(test)]
mod fast_exit_tests {
    use super::{Cli, INTERRUPTED, can_fast_exit, is_fast_exit_command};
    use clap::Parser;
    use std::process::ExitCode;

    #[test]
    fn only_oneshot_render_commands_are_eligible_for_fast_exit() {
        let render = Cli::try_parse_from(["supermotion", "render", "video.tsx", "-o", "out.mp4"]).expect("parses");
        let still = Cli::try_parse_from(["supermotion", "still", "video.tsx", "-o", "out.png"]).expect("parses");
        let frames = Cli::try_parse_from(["supermotion", "frames", "video.tsx", "-o", "out"]).expect("parses");
        let bench = Cli::try_parse_from(["supermotion", "bench", "video.tsx"]).expect("parses");
        let doctor = Cli::try_parse_from(["supermotion", "doctor"]).expect("parses");
        let mcp = Cli::try_parse_from(["supermotion", "mcp"]).expect("parses");

        assert!(is_fast_exit_command(&render.command));
        assert!(is_fast_exit_command(&still.command));
        assert!(is_fast_exit_command(&frames.command));
        assert!(!is_fast_exit_command(&bench.command));
        assert!(!is_fast_exit_command(&doctor.command));
        assert!(!is_fast_exit_command(&mcp.command));
    }

    #[test]
    fn fast_exit_requires_eligible_command_and_zero_status() {
        assert!(can_fast_exit(true, ExitCode::SUCCESS));
        assert!(!can_fast_exit(false, ExitCode::SUCCESS));
        assert!(!can_fast_exit(true, ExitCode::FAILURE));
        assert!(!can_fast_exit(true, ExitCode::from(INTERRUPTED)));
    }

    #[test]
    fn hardware_nvenc_parses_and_maps_to_media_hardware() {
        let cases = [
            ("nvenc", super::HardwareArg::Nvenc, super::Hardware::Nvenc),
            ("qsv", super::HardwareArg::Qsv, super::Hardware::Qsv),
            ("amf", super::HardwareArg::Amf, super::Hardware::Amf),
            ("vaapi", super::HardwareArg::Vaapi, super::Hardware::Vaapi),
        ];
        for (flag, arg, expected) in cases {
            let parsed =
                Cli::try_parse_from(["supermotion", "render", "video.tsx", "-o", "out.mp4", "--hardware", flag])
                    .expect("parses");
            let super::Cmd::Render(args) = parsed.command else {
                panic!("expected render command");
            };
            assert_eq!(args.hardware, arg, "{flag}");
            assert_eq!(super::Hardware::from(args.hardware), expected, "{flag}");
        }
    }

    #[test]
    fn batch_and_render_align_crf_quality_and_batch_help_mentions_null() {
        let render_q =
            Cli::try_parse_from(["supermotion", "render", "video.tsx", "-o", "out.mp4", "--quality", "22"]).unwrap();
        let super::Cmd::Render(r_args) = render_q.command else { panic!("expected render") };
        assert_eq!(r_args.crf, Some(22));

        let batch_crf = Cli::try_parse_from([
            "supermotion",
            "batch",
            "video.tsx",
            "--data",
            "rows.jsonl",
            "-o",
            "out/{id}.mp4",
            "--crf",
            "24",
            "--encoder",
            "null",
            "--system-fonts",
        ])
        .unwrap();
        let super::Cmd::Batch(b_args) = batch_crf.command else { panic!("expected batch") };
        assert_eq!(b_args.crf, Some(24));
        assert_eq!(b_args.encoder, super::EncoderArg::Null);
        assert!(b_args.system_fonts);

        let batch_q = Cli::try_parse_from([
            "supermotion",
            "batch",
            "video.tsx",
            "--data",
            "rows.jsonl",
            "-o",
            "out/{id}.wav",
            "--quality",
            "20",
        ])
        .unwrap();
        let super::Cmd::Batch(b_q) = batch_q.command else { panic!("expected batch") };
        assert_eq!(b_q.crf, Some(20));
        assert_eq!(super::batch_video_only_flag(&b_q), Some("--crf"));

        let mut cmd = super::command();
        let batch_sub = cmd.find_subcommand_mut("batch").expect("batch subcommand");
        let help = batch_sub.render_long_help().to_string();
        assert!(help.contains("null"), "batch --help must mention null encoder:\n{help}");
        assert!(help.contains("--crf") && help.contains("--quality"), "batch --help:\n{help}");

        let note = super::videotoolbox_crf_note(super::Codec::H264, super::Hardware::VideoToolbox, false)
            .expect("VideoToolbox note");
        assert!(note.contains("--crf is ignored by VideoToolbox"), "{note}");
        assert!(super::videotoolbox_crf_note(super::Codec::H264, super::Hardware::Software, false).is_none());
    }

    #[test]
    fn allow_slow_cpu_parses_across_render_commands() {
        let render = Cli::try_parse_from([
            "supermotion",
            "render",
            "video.tsx",
            "-o",
            "out.mp4",
            "--renderer",
            "cpu",
            "--allow-slow-cpu",
        ])
        .expect("render parses");
        let super::Cmd::Render(args) = render.command else { panic!("expected render") };
        assert!(args.allow_slow_cpu);

        let still = Cli::try_parse_from([
            "supermotion",
            "still",
            "video.tsx",
            "-o",
            "out.png",
            "--renderer",
            "cpu",
            "--allow-slow-cpu",
        ])
        .expect("still parses");
        let super::Cmd::Still(args) = still.command else { panic!("expected still") };
        assert!(args.allow_slow_cpu);

        let frames = Cli::try_parse_from([
            "supermotion",
            "frames",
            "video.tsx",
            "-o",
            "frames",
            "--renderer",
            "cpu",
            "--allow-slow-cpu",
        ])
        .expect("frames parses");
        let super::Cmd::Frames(args) = frames.command else { panic!("expected frames") };
        assert!(args.allow_slow_cpu);

        let strip = Cli::try_parse_from([
            "supermotion",
            "strip",
            "video.tsx",
            "-o",
            "strip.png",
            "--renderer",
            "cpu",
            "--allow-slow-cpu",
        ])
        .expect("strip parses");
        let super::Cmd::Strip(args) = strip.command else { panic!("expected strip") };
        assert!(args.allow_slow_cpu);

        let batch = Cli::try_parse_from([
            "supermotion",
            "batch",
            "video.tsx",
            "--data",
            "rows.jsonl",
            "-o",
            "out/{id}.mp4",
            "--allow-slow-cpu",
        ])
        .expect("batch parses");
        let super::Cmd::Batch(args) = batch.command else { panic!("expected batch") };
        assert!(args.allow_slow_cpu);

        let check =
            Cli::try_parse_from(["supermotion", "check", "video.tsx", "--allow-slow-cpu"]).expect("check parses");
        let super::Cmd::Check(args) = check.command else { panic!("expected check") };
        assert!(args.allow_slow_cpu);

        let handout = Cli::try_parse_from([
            "supermotion",
            "handout",
            "video.tsx",
            "-o",
            "out.pdf",
            "--at",
            "0",
            "--allow-slow-cpu",
        ])
        .expect("handout parses");
        let super::Cmd::Handout(args) = handout.command else { panic!("expected handout") };
        assert!(args.allow_slow_cpu);
    }
}
