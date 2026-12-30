#[cfg(unix)]
use std::os::unix::process::CommandExt;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ffi::OsString,
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    process::{ChildStdout, Command, ExitStatus, Stdio},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use serde_json::Value;

use crate::{
    BufferPool, FrameSize, MediaError, USER_LOG_TARGET,
    ffmpeg::{FfmpegProcess, ffmpeg_binary, ffmpeg_encoders},
    picture::{Developer, Picture, View},
    planes::{Chroma, Colour, Converter, PlaneFormat, PlanePacking, Planes, Siting, YuvMatrix},
    probe::{ffprobe_binary, ffprobe_error, number, number_f64, parse_fps, text},
    tone::{DEFAULT_PEAK_NITS, ToneMapping, Transfer},
    util::stderr_tail,
};

const AHEAD_LIMIT_S: f64 = 2.0;
const IDLE_PASSES: u64 = 30;
const STDERR_LIMIT: usize = 64 * 1024;
const MAX_LEAD_FRAMES: usize = 600;
const READ_AHEAD: usize = 6;
const READ_AHEAD_BYTES: usize = 128 * 1024 * 1024;
const WINDOW_BYTES: usize = 32 * 1024 * 1024;
const BACKWARD_WINDOW_BYTES: usize = 256 * 1024 * 1024;
const BACKWARD_STEP: usize = 2;
const MIN_WINDOW: usize = 1;
const MAX_WINDOW: usize = 256;
const LEVEL_TOLERANCE: f32 = 1e-3;
pub const HARD_DECODER_CAP: usize = 24;

#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

type Seconds = f64;

#[derive(Clone, Debug, PartialEq)]
pub struct SourceInfo {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub stream: u64,
    pub pts: Vec<Seconds>,
    pub keys: Vec<usize>,
    pub last_duration: Option<f64>,
    pub start_time: Seconds,
    pub has_audio: bool,
    pub vp9_alpha: bool,
    pub untagged_hd: bool,
    pub stretched_width: Option<u32>,
    pub pix_fmt: String,
    pub(crate) planes: Option<Planes>,
    pub(crate) rounding: Seconds,
    pub(crate) native: bool,
}

impl SourceInfo {
    pub(crate) fn new(
        video: VideoShape,
        (pts, keys, last_duration): FrameTimes,
        start_time: Seconds,
        has_audio: bool,
        native: bool,
    ) -> Self {
        Self {
            codec: video.codec,
            width: video.width,
            height: video.height,
            stream: video.stream,
            pts,
            keys,
            last_duration,
            start_time,
            has_audio,
            vp9_alpha: video.vp9_alpha,
            untagged_hd: video.untagged_hd,
            stretched_width: video.stretched_width,
            pix_fmt: video.pix_fmt,
            planes: video.planes,
            rounding: video.rounding,
            native,
        }
    }

    pub fn is_hdr(&self) -> bool {
        self.planes.is_some_and(|planes| planes.colour.transfer != Transfer::Sdr)
    }

    pub fn frames(&self) -> usize {
        self.pts.len()
    }

    pub fn duration(&self) -> Option<f64> {
        let last = *self.pts.last()?;
        let held = match self.last_duration.filter(|held| *held > 0.0) {
            Some(held) => held,
            None => last - self.pts[self.pts.len().checked_sub(2)?],
        };
        Some(last + held)
    }

    pub fn frame_index(&self, seconds: f64) -> usize {
        let at = seconds + self.rounding + 1e-6;
        self.pts.partition_point(|pts| *pts <= at).saturating_sub(1)
    }

    pub fn shown_from(&self, k: usize) -> f64 {
        self.pts[k] - self.rounding
    }

    // why: B-frames shown before a keyframe can reference the GOP before it, so decoding starts one keyframe earlier.
    pub fn decode_start(&self, k: usize) -> usize {
        if self.keys.is_empty() || self.keys.len() == self.frames() {
            return k;
        }
        let at_or_before = self.keys.partition_point(|key| *key <= k);
        let Some(last) = at_or_before.checked_sub(1).map(|index| self.keys[index]) else {
            return 0;
        };
        let before = at_or_before.checked_sub(2).map_or(0, |index| self.keys[index]);
        if k - before > MAX_LEAD_FRAMES { last } else { before }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoShape {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub stream: u64,
    pub fps: Option<f64>,
    pub has_alpha: bool,
    pub pix_fmt: String,
    pub vp9_alpha: bool,
    pub untagged_hd: bool,
    pub stretched_width: Option<u32>,
    pub(crate) planes: Option<Planes>,
    pub(crate) rounding: Seconds,
}

impl VideoShape {
    pub fn scaled(&self, width: u32, height: u32) -> ScaledPictures {
        let scale = format!("scale={width}:{height}:flags=area");
        let Some(planes) = self.planes.filter(Planes::is_tone_mapped) else {
            let matrix = if self.untagged_hd { ":in_color_matrix=bt709:in_range=tv" } else { "" };
            let frame_len = FrameSize::new(width, height).rgba_len();
            return ScaledPictures {
                filter: format!("{scale}{matrix},setsar=1"),
                pixel_format: "rgba".into(),
                frame_len,
                converter: None,
            };
        };
        let format = PlaneFormat { chroma: Chroma::Yuv444, ..planes.format };
        let small = Planes { format, width: width as usize, height: height as usize, ..planes };
        ScaledPictures {
            filter: format!("{scale},setsar=1"),
            pixel_format: format.name(),
            frame_len: small.frame_len(),
            converter: Some(Converter::new(small, ToneMapping::Auto)),
        }
    }

    pub fn decoder_arguments(&self) -> &'static [&'static str] {
        // why: ffmpeg's native VP9 decoder drops the alpha plane; only libvpx keeps it.
        if self.vp9_alpha { &["-c:v", "libvpx-vp9"] } else { &[] }
    }
}

#[derive(Debug)]
pub struct ScaledPictures {
    filter: String,
    pixel_format: String,
    frame_len: usize,
    converter: Option<Converter>,
}

impl ScaledPictures {
    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn pixel_format(&self) -> &str {
        &self.pixel_format
    }

    pub fn frame_len(&self) -> usize {
        self.frame_len
    }

    pub fn rgba(&self, frame: &[u8]) -> Vec<u8> {
        let Some(converter) = &self.converter else { return frame.to_vec() };
        let mut rgba = vec![0; converter.output_len(0)];
        converter.convert(frame, 0, &mut rgba);
        rgba
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MediaShape {
    pub native: bool,
    pub seconds: Option<f64>,
    pub start_time: Seconds,
    pub audio: Option<AudioShape>,
    pub video: Option<VideoShape>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioShape {
    pub stream: u64,
    pub channels: u32,
    pub sample_rate: u32,
}

pub fn probe_shape(path: &Path, killer: &DecoderKill) -> Result<MediaShape, MediaError> {
    #[cfg(target_os = "macos")]
    if reads_natively() {
        return crate::apple::guarded("reading a video", || crate::apple::video::shape(path));
    }
    probe_shape_in(path, killer, killer.generation())
}

fn probe_shape_in(path: &Path, killer: &DecoderKill, generation: u64) -> Result<MediaShape, MediaError> {
    std::fs::metadata(path).map_err(|error| MediaError::io(format!("reading {}", path.display()), error))?;
    let json = ffprobe(path, &["-show_streams", "-show_format", "-of", "json"], killer, generation)?;
    let value: Value =
        serde_json::from_slice(&json).map_err(|error| ffprobe_error(format!("invalid ffprobe JSON: {error}")))?;
    let streams = value["streams"].as_array().ok_or_else(|| ffprobe_error("ffprobe returned no streams"))?;
    // why: cover art is a video stream with `attached_pic`, not a moving picture.
    let video = streams.iter().find(|stream| {
        stream["codec_type"].as_str() == Some("video") && stream["disposition"]["attached_pic"].as_i64() != Some(1)
    });
    Ok(MediaShape {
        native: false,
        seconds: number_f64(&value["format"], "duration").filter(|seconds| seconds.is_finite()),
        start_time: number_f64(&value["format"], "start_time").filter(|start| start.is_finite()).unwrap_or(0.0),
        audio: streams.iter().find(|stream| stream["codec_type"].as_str() == Some("audio")).map(|audio| AudioShape {
            stream: number(audio, "index").unwrap_or(0),
            channels: number(audio, "channels").unwrap_or(0) as u32,
            sample_rate: number(audio, "sample_rate").unwrap_or(0) as u32,
        }),
        video: video.map(|video| video_shape(path, video)).transpose()?,
    })
}

fn video_shape(path: &Path, video: &Value) -> Result<VideoShape, MediaError> {
    let stream = number(video, "index").ok_or_else(|| ffprobe_error("ffprobe gave a video stream no index"))?;
    let (stored_width, stored_height) =
        (number(video, "width").unwrap_or(0) as u32, number(video, "height").unwrap_or(0) as u32);
    if stored_width == 0 || stored_height == 0 {
        let hint = match path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("webp")) {
            true => "; an animated WebP needs an ffmpeg with the webp_anim decoder",
            false => "",
        };
        return Err(ffprobe_error(format!("ffprobe reported no picture size for {}{hint}", path.display())));
    }
    let rotated = quarter_turn(video);
    let sar = sample_aspect_ratio(video);
    let stretched_width = (!rotated && (sar - 1.0).abs() > 1e-9)
        .then(|| (f64::from(stored_width) * sar).round() as u32)
        .filter(|width| *width > 0 && *width != stored_width);
    let (width, height) = match (rotated, stretched_width) {
        (true, _) => (stored_height, stored_width),
        (false, Some(width)) => (width, stored_height),
        (false, None) => (stored_width, stored_height),
    };
    let untagged = matches!(video["color_space"].as_str(), None | Some("unknown") | Some("unspecified"));
    let codec = text(video, "codec_name").unwrap_or_default();
    let vp9_alpha = codec == "vp9" && tag(video, "alpha_mode").as_deref() == Some("1");
    let untagged_hd = untagged && height >= 720;
    // why: ffprobe names the format of ffmpeg's own VP9 decoder, which drops the alpha that libvpx-vp9 keeps.
    let pix_fmt = if vp9_alpha { "yuva420p".to_owned() } else { text(video, "pix_fmt").unwrap_or_default() };
    let (picture_width, picture_height) = if rotated { (width, height) } else { (stored_width, stored_height) };
    let planes =
        PlaneFormat::from_name(&pix_fmt).zip(colour_of(video, &pix_fmt, untagged_hd)).map(|(format, colour)| Planes {
            format,
            colour,
            premultiplied: format.alpha && codec == "hevc",
            width: picture_width as usize,
            height: picture_height as usize,
        });
    let rounding = stamp_rounding(&codec, video["time_base"].as_str());
    Ok(VideoShape {
        codec,
        width,
        height,
        stream,
        fps: parse_fps(video).map(|fps| fps.as_f64()),
        has_alpha: holds_alpha(&pix_fmt),
        vp9_alpha,
        untagged_hd,
        stretched_width,
        pix_fmt,
        planes,
        rounding,
    })
}

// why: GIF rounds every frame time to 10 ms, and Matroska and WebM to 1 ms, so a frame can be stamped after it is due.
fn stamp_rounding(codec: &str, time_base: Option<&str>) -> Seconds {
    match (codec, time_base) {
        ("gif", _) => 0.005,
        (_, Some("1/1000")) => 0.0005,
        _ => 0.0,
    }
}

fn colour_of(video: &Value, pix_fmt: &str, untagged_hd: bool) -> Option<Colour> {
    ColourTags {
        transfer: video["color_transfer"].as_str(),
        matrix: video["color_space"].as_str().filter(|matrix| !matches!(*matrix, "unknown" | "unspecified")),
        wide_gamut: video["color_primaries"].as_str() == Some("bt2020"),
        siting: video["chroma_location"].as_str(),
        full_range: video["color_range"].as_str() == Some("pc") || pix_fmt.starts_with("yuvj"),
        peak_nits: peak_nits(video),
        quarter_turn: quarter_turn(video),
    }
    .colour(untagged_hd)
}

pub(crate) struct ColourTags<'a> {
    pub(crate) transfer: Option<&'a str>,
    pub(crate) matrix: Option<&'a str>,
    pub(crate) wide_gamut: bool,
    pub(crate) siting: Option<&'a str>,
    pub(crate) full_range: bool,
    pub(crate) peak_nits: f32,
    pub(crate) quarter_turn: bool,
}

impl ColourTags<'_> {
    pub(crate) fn colour(&self, untagged_hd: bool) -> Option<Colour> {
        let transfer = match self.transfer {
            Some("smpte2084") => Transfer::Pq,
            Some("arib-std-b67") => Transfer::Hlg,
            _ => Transfer::Sdr,
        };
        let matrix = match self.matrix {
            Some("bt709") => YuvMatrix::Bt709,
            Some("smpte170m" | "bt470bg") => YuvMatrix::Bt601,
            Some("bt2020nc") => YuvMatrix::Bt2020,
            Some("smpte240m") => YuvMatrix::Smpte240,
            Some("fcc") => YuvMatrix::Fcc,
            Some(_) => return None,
            None if transfer != Transfer::Sdr => YuvMatrix::Bt2020,
            None if untagged_hd => YuvMatrix::Bt709,
            None => YuvMatrix::Bt601,
        };
        let siting = match self.siting {
            _ if self.quarter_turn => Siting { left: false, top: false },
            Some("center") => Siting { left: false, top: false },
            Some("topleft") => Siting { left: true, top: true },
            Some("top") => Siting { left: false, top: true },
            _ => Siting { left: true, top: false },
        };
        Some(Colour {
            matrix,
            full_range: self.full_range,
            transfer,
            wide_gamut: transfer != Transfer::Sdr || self.wide_gamut,
            siting,
            peak_nits: self.peak_nits,
        })
    }
}

fn peak_nits(video: &Value) -> f32 {
    let side_data = video["side_data_list"].as_array().map(Vec::as_slice).unwrap_or_default();
    let brightest_pixel = side_data.iter().find_map(|side| number_f64(side, "max_content"));
    let mastering = side_data.iter().find_map(|side| rational(side["max_luminance"].as_str()?));
    stated_peak(brightest_pixel, mastering)
}

pub(crate) fn stated_peak(brightest_pixel: Option<f64>, mastering: Option<f64>) -> f32 {
    let stated = [brightest_pixel, mastering].into_iter().flatten().filter(|nits| *nits > 0.0);
    stated.reduce(f64::min).map_or(DEFAULT_PEAK_NITS, |nits| nits as f32)
}

fn rational(text: &str) -> Option<f64> {
    let (num, den) = text.split_once('/')?;
    Some(num.parse::<f64>().ok()? / den.parse::<f64>().ok()?).filter(|value| value.is_finite())
}

fn holds_alpha(pixel_format: &str) -> bool {
    const ALPHA: [&str; 9] = ["yuva", "rgba", "bgra", "argb", "abgr", "gbrap", "ya8", "ya16", "pal8"];
    ALPHA.iter().any(|prefix| pixel_format.starts_with(prefix))
}

pub fn probe_source(path: &Path, killer: &DecoderKill) -> Result<SourceInfo, MediaError> {
    #[cfg(target_os = "macos")]
    if reads_natively() {
        return crate::apple::guarded("reading a video", || crate::apple::video::probe(path));
    }
    let generation = killer.generation();
    let shape = probe_shape_in(path, killer, generation)?;
    let video = shape.video.ok_or_else(|| MediaError::no_video_stream(path.display().to_string()))?;
    let step = video.fps.map_or(0.0, |fps| 1.0 / fps);
    let (mut pts, keys, last_duration) = frame_times(path, video.stream, step, killer, generation)?;
    // why: ffmpeg takes the file's start time off its sound, and an MPEG-TS file starts at 1.4 s.
    let late = shape.start_time.max(0.0);
    for time in &mut pts {
        *time -= late;
    }
    let frames = (pts, keys, last_duration);
    Ok(SourceInfo::new(video, frames, shape.start_time - late, shape.audio.is_some(), false))
}

pub(crate) type FrameTimes = (Vec<f64>, Vec<usize>, Option<f64>);

fn frame_times(
    path: &Path,
    stream: u64,
    step: f64,
    killer: &DecoderKill,
    generation: u64,
) -> Result<FrameTimes, MediaError> {
    let select = stream.to_string();
    let packets = ffprobe(
        path,
        &["-select_streams", &select, "-show_entries", "packet=pts_time,duration_time,flags", "-of", "csv=p=0"],
        killer,
        generation,
    )?;
    let rows = parse_packet_rows(&String::from_utf8_lossy(&packets));
    let last_duration = rows
        .iter()
        .filter_map(|row| Some((row.time?, row.duration)))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .and_then(|(_, duration)| duration);
    // why: a packet's dts is its decode order, which differs from the shown order when there are B-frames.
    let mut frames: Vec<(f64, bool)> = if rows.iter().all(|row| row.time.is_some()) {
        rows.into_iter().filter_map(|row| Some((row.time?, row.key))).collect()
    } else {
        let listing = ffprobe(
            path,
            &["-select_streams", &select, "-show_entries", "frame=best_effort_timestamp_time", "-of", "csv=p=0"],
            killer,
            generation,
        )?;
        // why: ffmpeg's seeks are not exact in a file without packet times, so every read starts at frame 0.
        let times = parse_frame_rows(&String::from_utf8_lossy(&listing), step);
        times.into_iter().enumerate().map(|(index, time)| (time, index == 0)).collect()
    };
    frames.sort_by(|a, b| a.0.total_cmp(&b.0));
    if frames.is_empty() {
        return Err(ffprobe_error(format!("{} has no frame times", path.display())));
    }
    let keys = frames.iter().enumerate().filter(|(_, (_, key))| *key).map(|(index, _)| index).collect();
    Ok((frames.into_iter().map(|(time, _)| time).collect(), keys, last_duration))
}

fn parse_packet_rows(text: &str) -> Vec<PacketRow> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, ',');
            let (time, duration, flags) = (fields.next()?, fields.next()?, fields.next()?);
            // why: ffprobe flags D the packets an edit list discards; no player shows them.
            if flags.contains('D') {
                return None;
            }
            Some(PacketRow {
                time: time.trim().parse::<f64>().ok().filter(|time| time.is_finite()),
                duration: duration.trim().parse::<f64>().ok().filter(|duration| duration.is_finite()),
                key: flags.contains('K'),
            })
        })
        .collect()
}

struct PacketRow {
    time: Option<f64>,
    duration: Option<f64>,
    key: bool,
}

fn parse_frame_rows(text: &str, step: f64) -> Vec<f64> {
    let mut previous: Option<f64> = None;
    let mut rows = Vec::new();
    for line in text.lines() {
        let Some(time) = line.split(',').next().filter(|time| !time.trim().is_empty()) else {
            continue;
        };
        let time = match time.trim().parse::<f64>().ok().filter(|time| time.is_finite()) {
            Some(time) => time,
            None => previous.map_or(0.0, |previous| previous + step),
        };
        previous = Some(time);
        rows.push(time);
    }
    rows
}

fn ffprobe_cancelled() -> MediaError {
    MediaError::ffprobe_failed("ffprobe cancelled", String::new())
}

fn decode_cancelled() -> MediaError {
    MediaError::ffmpeg_failed("cancelled", String::new())
}

#[cfg(target_os = "macos")]
pub(crate) fn reads_natively() -> bool {
    use crate::ffmpeg::installed;
    let overridden =
        ["FFMPEG", "FFPROBE"].iter().any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()));
    !overridden && !(installed(&ffmpeg_binary()) && installed(&ffprobe_binary()))
}

fn ffprobe(path: &Path, args: &[&str], killer: &DecoderKill, generation: u64) -> Result<Vec<u8>, MediaError> {
    let mut command = Command::new(ffprobe_binary());
    command.args(["-v", "error"]).args(args).arg(path);
    let mut output = Vec::new();
    read_child(Tool::Ffprobe, command, killer, generation, |chunk| {
        output.extend_from_slice(chunk);
        true
    })?;
    Ok(output)
}

pub fn read_ffmpeg(
    args: impl IntoIterator<Item = OsString>,
    killer: &DecoderKill,
    keep_reading: impl FnMut(&[u8]) -> bool,
) -> Result<(), MediaError> {
    crate::ffmpeg::require_ffmpeg()?;
    let mut command = Command::new(ffmpeg_binary());
    command.args(["-nostdin", "-v", "error"]).args(args);
    read_child(Tool::Ffmpeg, command, killer, killer.generation(), keep_reading)
}

#[derive(Clone, Copy)]
enum Tool {
    Ffmpeg,
    Ffprobe,
}

impl Tool {
    fn not_found(self, binary: &str) -> MediaError {
        match self {
            Self::Ffmpeg => MediaError::ffmpeg_not_found(binary),
            Self::Ffprobe => MediaError::ffprobe_not_found(binary),
        }
    }

    fn cancelled(self) -> MediaError {
        match self {
            Self::Ffmpeg => decode_cancelled(),
            Self::Ffprobe => ffprobe_cancelled(),
        }
    }

    fn failed(self, binary: &str, status: ExitStatus, stderr: &str) -> MediaError {
        let stderr_tail = stderr_tail(stderr);
        match self {
            Self::Ffmpeg => MediaError::ffmpeg_failed(status.to_string(), stderr_tail),
            Self::Ffprobe => MediaError::ffprobe_failed(format!("{binary} exited with {status}"), stderr_tail),
        }
    }
}

fn read_child(
    tool: Tool,
    mut command: Command,
    killer: &DecoderKill,
    generation: u64,
    mut keep_reading: impl FnMut(&[u8]) -> bool,
) -> Result<(), MediaError> {
    if killer.generation() != generation {
        return Err(tool.cancelled());
    }
    let binary = command.get_program().to_string_lossy().into_owned();
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    command.creation_flags(CREATE_NEW_PROCESS_GROUP);
    let mut child = command.spawn().map_err(|error| {
        if error.kind() == ErrorKind::NotFound {
            tool.not_found(&binary)
        } else {
            MediaError::io(format!("run {binary}"), error)
        }
    })?;
    let (Some(mut stdout), Some(stderr_pipe)) = (child.stdout.take(), child.stderr.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(MediaError::io(
            format!("{binary} pipes"),
            std::io::Error::other(format!("{binary}'s pipes were not created")),
        ));
    };
    let process = FfmpegProcess::new(child);
    let Some(id) = killer.register_if_current(process.clone(), generation) else {
        process.kill();
        let _ = process.wait(None);
        return Err(tool.cancelled());
    };
    let stderr = match drain_capped("media", stderr_pipe) {
        Ok(handle) => handle,
        Err(error) => {
            process.kill();
            let _ = process.wait(None);
            killer.unregister(id);
            return Err(error);
        }
    };
    let mut chunk = vec![0u8; 1 << 16];
    let read = loop {
        match stdout.read(&mut chunk) {
            Ok(0) => break Ok(()),
            Ok(read) => {
                if !keep_reading(&chunk[..read]) {
                    process.kill();
                    break Err(tool.cancelled());
                }
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => {
                process.kill();
                break Err(MediaError::io(format!("reading {binary}'s output"), error));
            }
        }
    };
    drop(stdout);
    let status = process.wait(None);
    killer.unregister(id);
    let stderr = stderr.join().unwrap_or_default();
    if killer.generation() != generation {
        return Err(tool.cancelled());
    }
    read?;
    let status = status.map_err(|error| MediaError::io(format!("wait for {binary}"), error))?;
    if status.success() { Ok(()) } else { Err(tool.failed(&binary, status, &stderr)) }
}

fn drain_capped(name: &str, pipe: impl Read + Send + 'static) -> Result<JoinHandle<String>, MediaError> {
    thread::Builder::new()
        .name(format!("nsh-media-{name}-stderr"))
        .spawn(move || {
            let mut pipe = pipe;
            let mut kept = Vec::new();
            let mut chunk = [0u8; 8192];
            while let Ok(read) = pipe.read(&mut chunk) {
                if read == 0 {
                    break;
                }
                kept.extend_from_slice(&chunk[..read]);
                if kept.len() > STDERR_LIMIT {
                    kept.drain(..kept.len() - STDERR_LIMIT);
                }
            }
            String::from_utf8_lossy(&kept).into_owned()
        })
        .map_err(|error| MediaError::io("spawn the stderr thread", error))
}

fn quarter_turn(stream: &Value) -> bool {
    let matrix = stream["side_data_list"].as_array().and_then(|list| {
        list.iter().find_map(|side| side["rotation"].as_i64().or_else(|| side["rotation"].as_str()?.parse().ok()))
    });
    let degrees = matrix.or_else(|| tag(stream, "rotate")?.parse().ok()).unwrap_or(0);
    degrees.rem_euclid(180) == 90
}

fn sample_aspect_ratio(stream: &Value) -> f64 {
    stream["sample_aspect_ratio"]
        .as_str()
        .and_then(|sar| sar.split_once(':'))
        .and_then(|(num, den)| Some(num.parse::<f64>().ok()? / den.parse::<f64>().ok()?))
        .filter(|sar| sar.is_finite() && *sar > 0.0)
        .unwrap_or(1.0)
}

fn tag(stream: &Value, key: &str) -> Option<String> {
    stream["tags"][key].as_str().map(str::to_string)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HwDecodeBackend {
    #[default]
    Auto,
    Software,
    VideoToolbox,
    Nvdec,
    D3d11va,
}

impl HwDecodeBackend {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Software => "software",
            Self::VideoToolbox => "videotoolbox",
            Self::Nvdec => "nvdec",
            Self::D3d11va => "d3d11va",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DecodeMode {
    #[default]
    Auto,
    StrictHardware,
    SoftwareOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HwDecodePlaneFormat {
    Nv12,
    P010le,
}

impl HwDecodePlaneFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Nv12 => "nv12",
            Self::P010le => "p010le",
        }
    }

    fn packing(self) -> PlanePacking {
        match self {
            Self::Nv12 => PlanePacking::Biplanar,
            Self::P010le => PlanePacking::P010,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HwDecodeSelection {
    pub backend: HwDecodeBackend,
    pub plane_format: HwDecodePlaneFormat,
    pub use_cuvid: bool,
    pub codec: String,
}

impl HwDecodeSelection {
    pub fn input_arguments(&self) -> Vec<OsString> {
        match self.backend {
            HwDecodeBackend::VideoToolbox => vec!["-hwaccel".into(), "videotoolbox".into()],
            HwDecodeBackend::Nvdec if self.use_cuvid => {
                if let Some(decoder) = cuvid_decoder_for(&self.codec) {
                    vec!["-c:v".into(), decoder.into()]
                } else {
                    vec!["-hwaccel".into(), "cuda".into()]
                }
            }
            HwDecodeBackend::Nvdec => vec!["-hwaccel".into(), "cuda".into()],
            HwDecodeBackend::D3d11va => vec!["-hwaccel".into(), "d3d11va".into()],
            HwDecodeBackend::Auto | HwDecodeBackend::Software => Vec::new(),
        }
    }

    pub fn pix_fmt(&self) -> &'static str {
        self.plane_format.as_str()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HwDecodeProbe {
    pub hwaccels: Vec<String>,
    pub cuvid_decoders: Vec<String>,
    pub available_backends: Vec<HwDecodeBackend>,
    pub uses_cuvid: bool,
}

const HW_DECODE_PROBE_SIZE: u32 = 256;
const HW_DECODE_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

fn cuvid_decoder_for(codec: &str) -> Option<&'static str> {
    match codec {
        "h264" => Some("h264_cuvid"),
        "hevc" => Some("hevc_cuvid"),
        "vp9" => Some("vp9_cuvid"),
        "av1" => Some("av1_cuvid"),
        _ => None,
    }
}

fn hw_decode_supported_codec(backend: HwDecodeBackend, codec: &str) -> bool {
    match backend {
        HwDecodeBackend::VideoToolbox => matches!(codec, "h264" | "hevc" | "vp9" | "av1" | "prores"),
        HwDecodeBackend::Nvdec | HwDecodeBackend::D3d11va => matches!(codec, "h264" | "hevc" | "vp9" | "av1"),
        HwDecodeBackend::Auto | HwDecodeBackend::Software => false,
    }
}

fn hw_decode_plane_format(pix_fmt: &str) -> Option<HwDecodePlaneFormat> {
    match pix_fmt {
        "yuv420p" | "yuvj420p" | "nv12" => Some(HwDecodePlaneFormat::Nv12),
        "yuv420p10le" | "p010le" => Some(HwDecodePlaneFormat::P010le),
        _ => None,
    }
}

fn parse_hwaccels_listing(stdout: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.eq_ignore_ascii_case("Hardware acceleration methods:"))
        .map(str::to_ascii_lowercase)
        .collect()
}

fn parse_cuvid_decoders(stdout: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(stdout)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let flags = parts.next()?;
            if flags.len() != 6 || !flags.starts_with('V') {
                return None;
            }
            let name = parts.next()?;
            name.ends_with("_cuvid").then(|| name.to_string())
        })
        .collect()
}

pub fn probe_hw_decoders_with(
    hwaccels: &[String],
    cuvid_decoders: &[String],
    platform_candidates: &[HwDecodeBackend],
    live_probe: impl Fn(HwDecodeBackend, bool) -> bool,
) -> HwDecodeProbe {
    let mut available_backends = Vec::new();
    let mut uses_cuvid = false;
    for &backend in platform_candidates {
        match backend {
            HwDecodeBackend::VideoToolbox => {
                if hwaccels.iter().any(|h| h == "videotoolbox") && live_probe(backend, false) {
                    available_backends.push(backend);
                }
            }
            HwDecodeBackend::Nvdec => {
                let has_cuda = hwaccels.iter().any(|h| h == "cuda");
                let has_cuvid = cuvid_decoders.iter().any(|d| d == "h264_cuvid");
                if has_cuda && live_probe(backend, false) {
                    available_backends.push(backend);
                } else if has_cuvid && live_probe(backend, true) {
                    uses_cuvid = true;
                    available_backends.push(backend);
                }
            }
            HwDecodeBackend::D3d11va => {
                if hwaccels.iter().any(|h| h == "d3d11va") && live_probe(backend, false) {
                    available_backends.push(backend);
                }
            }
            HwDecodeBackend::Auto | HwDecodeBackend::Software => {}
        }
    }
    HwDecodeProbe {
        hwaccels: hwaccels.to_vec(),
        cuvid_decoders: cuvid_decoders.to_vec(),
        available_backends,
        uses_cuvid,
    }
}

fn platform_hw_decode_candidates() -> &'static [HwDecodeBackend] {
    if cfg!(target_os = "macos") {
        &[HwDecodeBackend::VideoToolbox]
    } else if cfg!(target_os = "linux") {
        &[HwDecodeBackend::Nvdec]
    } else if cfg!(target_os = "windows") {
        &[HwDecodeBackend::Nvdec, HwDecodeBackend::D3d11va]
    } else {
        &[]
    }
}

struct ProbeClip {
    file: tempfile::NamedTempFile,
    codec: &'static str,
}

fn probe_clip_candidates(listed: Option<&HashSet<String>>) -> Vec<(&'static str, &'static str, &'static str)> {
    const ALL: &[(&str, &str, &str)] = &[
        ("libx264", "h264", ".mp4"),
        ("libopenh264", "h264", ".mp4"),
        ("h264_videotoolbox", "h264", ".mp4"),
        ("h264_nvenc", "h264", ".mp4"),
        ("h264_qsv", "h264", ".mp4"),
        ("h264_amf", "h264", ".mp4"),
        ("h264_mf", "h264", ".mp4"),
        ("libx265", "hevc", ".mp4"),
        ("hevc_videotoolbox", "hevc", ".mp4"),
        ("hevc_nvenc", "hevc", ".mp4"),
        ("libvpx-vp9", "vp9", ".webm"),
        ("mpeg4", "mpeg4", ".mp4"),
    ];
    let mut out: Vec<_> = match listed {
        Some(encoders) => ALL.iter().copied().filter(|(enc, _, _)| encoders.contains(*enc)).collect(),
        None => ALL.to_vec(),
    };
    out.push(("rawvideo", "rawvideo", ".nut"));
    out
}

fn live_probe_hw_decoder(
    binary: &str,
    sample_clip: Option<&ProbeClip>,
    backend: HwDecodeBackend,
    use_cuvid: bool,
) -> bool {
    let Some(clip) = sample_clip else {
        return false;
    };
    if use_cuvid && cuvid_decoder_for(clip.codec).is_none() {
        return false;
    }
    let sel =
        HwDecodeSelection { backend, plane_format: HwDecodePlaneFormat::Nv12, use_cuvid, codec: clip.codec.to_owned() };
    let mut command = Command::new(binary);
    command.args(["-hide_banner", "-loglevel", "error"]);
    command.args(sel.input_arguments());
    command.arg("-i").arg(clip.file.path());
    command.args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "nv12", "pipe:1"]);
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    command.creation_flags(CREATE_NEW_PROCESS_GROUP);
    let Ok(child) = command.spawn() else {
        return false;
    };
    let process = FfmpegProcess::new(child);
    process.wait(Some(HW_DECODE_PROBE_TIMEOUT)).is_ok_and(|status| status.success())
}

fn make_probe_clip(binary: &str) -> Option<ProbeClip> {
    let frame_bytes = (HW_DECODE_PROBE_SIZE as usize) * (HW_DECODE_PROBE_SIZE as usize) * 3 / 2;
    let size = format!("{HW_DECODE_PROBE_SIZE}x{HW_DECODE_PROBE_SIZE}");
    for (encoder, codec, suffix) in probe_clip_candidates(ffmpeg_encoders()) {
        let Ok(clip) = tempfile::Builder::new().prefix("nsh-hwdec-probe-").suffix(suffix).tempfile() else {
            continue;
        };
        let mut command = Command::new(binary);
        command
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "yuv420p",
                "-s",
                &size,
                "-r",
                "10",
                "-i",
                "pipe:0",
                "-c:v",
                encoder,
                "-pix_fmt",
                "yuv420p",
                "-frames:v",
                "1",
            ])
            .arg(clip.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        command.process_group(0);
        #[cfg(windows)]
        command.creation_flags(CREATE_NEW_PROCESS_GROUP);
        let Ok(mut child) = command.spawn() else {
            continue;
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(&vec![0u8; frame_bytes]);
        }
        let process = FfmpegProcess::new(child);
        if process.wait(Some(HW_DECODE_PROBE_TIMEOUT)).is_ok_and(|status| status.success()) {
            return Some(ProbeClip { file: clip, codec });
        }
    }
    None
}

pub fn probe_hw_decoders() -> &'static HwDecodeProbe {
    static PROBE: OnceLock<HwDecodeProbe> = OnceLock::new();
    PROBE.get_or_init(|| {
        let binary = ffmpeg_binary();
        let hwaccels = Command::new(&binary)
            .args(["-hide_banner", "-hwaccels"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| parse_hwaccels_listing(&out.stdout))
            .unwrap_or_default();
        let cuvid_decoders = Command::new(&binary)
            .args(["-hide_banner", "-decoders"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| parse_cuvid_decoders(&out.stdout))
            .unwrap_or_default();
        let clip = make_probe_clip(&binary);
        probe_hw_decoders_with(&hwaccels, &cuvid_decoders, platform_hw_decode_candidates(), |backend, cuvid| {
            live_probe_hw_decoder(&binary, clip.as_ref(), backend, cuvid)
        })
    })
}

pub fn resolve_hw_decode_with(
    codec: &str,
    pix_fmt: &str,
    width: u32,
    height: u32,
    has_alpha: bool,
    mode: DecodeMode,
    preferred: HwDecodeBackend,
    probe: &HwDecodeProbe,
) -> Result<Option<HwDecodeSelection>, MediaError> {
    if mode == DecodeMode::SoftwareOnly || preferred == HwDecodeBackend::Software {
        return Ok(None);
    }
    let fail_or_fallback = |reason: String| -> Result<Option<HwDecodeSelection>, MediaError> {
        if mode == DecodeMode::StrictHardware {
            return Err(MediaError::native(reason));
        }
        log::warn!(target: USER_LOG_TARGET, "{reason}; falling back to deterministic CPU video decode");
        Ok(None)
    };
    if has_alpha {
        return fail_or_fallback(format!(
            "hardware decode skipped for {codec} ({pix_fmt}): alpha channel requires CPU decode"
        ));
    }
    if !(width.is_multiple_of(2) && height.is_multiple_of(2)) {
        return fail_or_fallback(format!(
            "hardware decode skipped for {width}x{height}: odd dimensions require CPU decode"
        ));
    }
    let Some(plane_format) = hw_decode_plane_format(pix_fmt) else {
        return fail_or_fallback(format!(
            "hardware decode skipped for {codec} ({pix_fmt}): pixel format has no NV12/P010 hardware decode mapping"
        ));
    };
    let candidates: Vec<HwDecodeBackend> = match preferred {
        HwDecodeBackend::Auto => probe.available_backends.clone(),
        explicit => {
            if !probe.available_backends.contains(&explicit) {
                return fail_or_fallback(format!(
                    "requested hardware decoder {} is unavailable on this host",
                    explicit.as_str()
                ));
            }
            vec![explicit]
        }
    };
    for backend in candidates {
        if hw_decode_supported_codec(backend, codec) {
            return Ok(Some(HwDecodeSelection {
                backend,
                plane_format,
                use_cuvid: backend == HwDecodeBackend::Nvdec && probe.uses_cuvid,
                codec: codec.to_owned(),
            }));
        }
    }
    fail_or_fallback(format!("no compatible hardware video decoder available for {codec} ({pix_fmt})"))
}

pub fn resolve_hw_decode(
    codec: &str,
    pix_fmt: &str,
    width: u32,
    height: u32,
    has_alpha: bool,
    mode: DecodeMode,
    preferred: HwDecodeBackend,
) -> Result<Option<HwDecodeSelection>, MediaError> {
    if mode == DecodeMode::SoftwareOnly || preferred == HwDecodeBackend::Software {
        return Ok(None);
    }
    resolve_hw_decode_with(codec, pix_fmt, width, height, has_alpha, mode, preferred, probe_hw_decoders())
}

#[derive(Clone, Debug)]
pub struct VideoSource {
    path: PathBuf,
    info: Arc<SourceInfo>,
    developer: Option<Arc<Developer>>,
    hw_decode: Option<HwDecodeSelection>,
    decode_mode: DecodeMode,
}

impl VideoSource {
    pub fn open(path: &Path, killer: &DecoderKill) -> Result<Self, MediaError> {
        Ok(Self::with_info(path, probe_source(path, killer)?))
    }

    pub fn open_with_hw(
        path: &Path,
        killer: &DecoderKill,
        mode: DecodeMode,
        preferred: HwDecodeBackend,
    ) -> Result<Self, MediaError> {
        let mut source = Self::open(path, killer)?;
        source.configure_hw_decode(mode, preferred)?;
        Ok(source)
    }

    pub fn configure_hw_decode(&mut self, mode: DecodeMode, preferred: HwDecodeBackend) -> Result<(), MediaError> {
        self.decode_mode = mode;
        if self.info.native {
            self.hw_decode = None;
            return Ok(());
        }
        if self.developer.is_none() {
            if mode == DecodeMode::StrictHardware {
                return Err(MediaError::native(format!(
                    "hardware decode skipped for {} ({}): pixel format lacks planar YUV developer",
                    self.info.codec, self.info.pix_fmt
                )));
            }
            self.hw_decode = None;
            return Ok(());
        }
        let has_alpha = holds_alpha(&self.info.pix_fmt);
        self.hw_decode = resolve_hw_decode(
            &self.info.codec,
            &self.info.pix_fmt,
            self.info.width,
            self.info.height,
            has_alpha,
            mode,
            preferred,
        )?;
        Ok(())
    }

    pub fn hw_decode(&self) -> Option<&HwDecodeSelection> {
        self.hw_decode.as_ref()
    }

    #[cfg(target_os = "macos")]
    pub fn open_native(path: &Path) -> Result<Self, MediaError> {
        let info = crate::apple::guarded("reading a video", || crate::apple::video::probe(path))?;
        Ok(Self::with_info(path, info))
    }

    fn with_info(path: &Path, info: SourceInfo) -> Self {
        let developer = info.planes.map(|planes| Arc::new(Developer::new(planes, info.stretched_width)));
        Self {
            path: path.to_path_buf(),
            info: Arc::new(info),
            developer,
            hw_decode: None,
            decode_mode: DecodeMode::SoftwareOnly,
        }
    }

    pub fn level_for(&self, scale: f32) -> u32 {
        let levels = self.developer.as_ref().map_or(0, |developer| developer.max_level());
        (1..=levels).rev().find(|level| scale * (1u32 << level) as f32 <= 1.0 + LEVEL_TOLERANCE).unwrap_or(0)
    }

    fn nearest(&self, view: View) -> View {
        self.developer.as_ref().map_or(View::default(), |developer| developer.nearest(view))
    }

    fn raw_len(&self) -> usize {
        match &self.developer {
            Some(developer) => developer.frame_len(),
            None => self.rgba_len(),
        }
    }

    fn rgba_len(&self) -> usize {
        FrameSize::new(self.info.width, self.info.height).rgba_len()
    }

    fn held_len(&self, view: View) -> usize {
        match &self.developer {
            Some(developer) => developer.frame_len() + (self.rgba_len() >> (2 * view.level)),
            None => self.rgba_len(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn info(&self) -> &SourceInfo {
        &self.info
    }

    pub fn frame_index(&self, seconds: f64) -> usize {
        self.info.frame_index(seconds)
    }

    fn seek_for(&self, k: usize) -> Option<f64> {
        if k == 0 {
            return None;
        }
        let pts = &self.info.pts;
        // why: ffmpeg's -ss counts from the file's start time, which is below zero when the sound has priming.
        let seconds = (pts[k - 1] + pts[k]) / 2.0 - self.info.start_time;
        (seconds > 0.0).then_some(seconds)
    }

    fn filter(&self) -> Option<String> {
        if self.developer.is_some() {
            return None;
        }
        let mut filters = Vec::new();
        // why: ffmpeg decodes an untagged file as BT.601, while players take HD as BT.709.
        if self.info.untagged_hd {
            filters.push("scale=in_color_matrix=bt709:in_range=tv:flags=accurate_rnd+full_chroma_int".to_string());
        }
        if let Some(width) = self.info.stretched_width {
            filters.push(format!("scale={width}:{}", self.info.height));
        }
        (!filters.is_empty()).then(|| filters.join(","))
    }
}

#[derive(Clone, Debug, Default)]
pub struct DecoderKill(Arc<KillState>);

#[derive(Debug, Default)]
struct KillState {
    generation: AtomicU64,
    running: Mutex<Running>,
}

#[derive(Debug, Default)]
struct Running {
    last_id: u64,
    processes: Vec<(u64, FfmpegProcess)>,
}

impl DecoderKill {
    pub fn kill_all(&self) {
        let guard = lock(&self.0.running);
        self.0.generation.fetch_add(1, Ordering::SeqCst);
        for (_, process) in &guard.processes {
            process.kill();
        }
    }

    pub fn running(&self) -> usize {
        lock(&self.0.running).processes.len()
    }

    fn generation(&self) -> u64 {
        self.0.generation.load(Ordering::SeqCst)
    }

    fn register_if_current(&self, process: FfmpegProcess, expected_generation: u64) -> Option<u64> {
        let mut state = lock(&self.0.running);
        if self.0.generation.load(Ordering::SeqCst) != expected_generation {
            return None;
        }
        state.last_id += 1;
        let id = state.last_id;
        state.processes.push((id, process));
        Some(id)
    }

    fn unregister(&self, id: u64) {
        lock(&self.0.running).processes.retain(|(other, _)| *other != id);
    }
}

fn lock(mutex: &Mutex<Running>) -> MutexGuard<'_, Running> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct Decoder {
    process: FfmpegProcess,
    stdout: Option<ChildStdout>,
    stderr: Option<JoinHandle<String>>,
    killer: DecoderKill,
    id: u64,
}

impl Decoder {
    fn open(source: &VideoSource, start: usize, killer: &DecoderKill, generation: u64) -> Result<Self, MediaError> {
        Self::open_with_hw(source, start, killer, generation, source.hw_decode.as_ref())
    }

    fn open_with_hw(
        source: &VideoSource,
        start: usize,
        killer: &DecoderKill,
        generation: u64,
        hw: Option<&HwDecodeSelection>,
    ) -> Result<Self, MediaError> {
        if killer.generation() != generation {
            return Err(decode_cancelled());
        }
        let binary = ffmpeg_binary();
        let mut command = Command::new(&binary);
        command
            .args(decode_arguments(source, source.seek_for(start), hw))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // why: a terminal's Ctrl-C reaches the whole foreground group, and supermotion stops ffmpeg itself.
        #[cfg(unix)]
        command.process_group(0);
        #[cfg(windows)]
        command.creation_flags(CREATE_NEW_PROCESS_GROUP);
        let mut child = command.spawn().map_err(|error| {
            if error.kind() == ErrorKind::NotFound {
                MediaError::ffmpeg_not_found(&binary)
            } else {
                MediaError::io(format!("spawn {binary}"), error)
            }
        })?;
        let (Some(stdout), Some(stderr_pipe)) = (child.stdout.take(), child.stderr.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(MediaError::io("ffmpeg pipes", std::io::Error::other("ffmpeg's pipes were not created")));
        };
        let process = FfmpegProcess::new(child);
        let stderr = match drain_capped("decode", stderr_pipe) {
            Ok(handle) => handle,
            Err(error) => {
                process.kill();
                let _ = process.wait(None);
                return Err(error);
            }
        };
        let Some(id) = killer.register_if_current(process.clone(), generation) else {
            drop(stdout);
            process.kill();
            let _ = process.wait(None);
            let _ = stderr.join();
            return Err(decode_cancelled());
        };
        Ok(Self { process, stdout: Some(stdout), stderr: Some(stderr), killer: killer.clone(), id })
    }

    fn read_into(&mut self, buf: &mut [u8]) -> Result<bool, MediaError> {
        let Some(stdout) = self.stdout.as_mut() else {
            return Ok(false);
        };
        match stdout.read_exact(buf) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == ErrorKind::UnexpectedEof => {
                self.finish()?;
                Ok(false)
            }
            Err(error) => Err(MediaError::io("reading ffmpeg's frames", error)),
        }
    }

    fn finish(&mut self) -> Result<(), MediaError> {
        self.stdout = None;
        let status = self.process.wait(None).map_err(|error| MediaError::io("wait for ffmpeg", error))?;
        let stderr = self.stderr.take().and_then(|handle| handle.join().ok()).unwrap_or_default();
        if status.success() { Ok(()) } else { Err(MediaError::ffmpeg_failed(status.to_string(), stderr_tail(&stderr))) }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        self.stdout = None;
        self.process.kill();
        let _ = self.process.wait(None);
        if let Some(handle) = self.stderr.take() {
            let _ = handle.join();
        }
        self.killer.unregister(self.id);
    }
}

fn decode_arguments(source: &VideoSource, start: Option<f64>, hw: Option<&HwDecodeSelection>) -> Vec<OsString> {
    let info = source.info();
    let mut args: Vec<OsString> = vec!["-v".into(), "error".into()];
    if let Some(hw) = hw {
        args.extend(hw.input_arguments());
    }
    if let Some(seconds) = start {
        args.push("-ss".into());
        args.push(format!("{seconds:.6}").into());
    }
    if info.vp9_alpha {
        args.extend(["-c:v", "libvpx-vp9"].map(OsString::from));
    }
    args.push("-i".into());
    args.push(source.path().as_os_str().to_owned());
    args.push("-map".into());
    args.push(format!("0:{}", info.stream).into());
    args.extend(["-fps_mode", "passthrough"].map(OsString::from));
    if let Some(filter) = source.filter() {
        args.push("-vf".into());
        args.push(filter.into());
    }
    let pix_fmt = if let Some(hw) = hw {
        hw.pix_fmt()
    } else if source.developer.is_some() {
        info.pix_fmt.as_str()
    } else {
        "rgba"
    };
    args.extend(["-f", "rawvideo", "-pix_fmt", pix_fmt, "pipe:1"].map(OsString::from));
    args
}

struct Raw {
    bytes: Vec<u8>,
    raw_pool: BufferPool,
    rgba_pool: BufferPool,
}

impl Drop for Raw {
    fn drop(&mut self) {
        self.raw_pool.give(std::mem::take(&mut self.bytes));
    }
}

struct Decoded {
    raw: Option<Raw>,
    hw_packing: Option<PlanePacking>,
    made: Vec<(View, Picture)>,
}

impl Decoded {
    fn new(
        source: &VideoSource,
        bytes: Vec<u8>,
        demand: Demand,
        index: usize,
        raw_pool: &BufferPool,
        rgba_pool: &BufferPool,
        hw_packing: Option<PlanePacking>,
    ) -> Self {
        let Some(developer) = &source.developer else {
            let picture = Picture::pooled(source.info.width, source.info.height, bytes, rgba_pool);
            return Self { raw: None, hw_packing: None, made: vec![(View::default(), picture)] };
        };
        let made = (index >= demand.from).then(|| {
            let packing = hw_packing.unwrap_or(PlanePacking::Planar);
            let picture = developer.develop_packed(&bytes, demand.view, packing, rgba_pool);
            (demand.view, picture)
        });
        Self {
            raw: Some(Raw { bytes, raw_pool: raw_pool.clone(), rgba_pool: rgba_pool.clone() }),
            hw_packing,
            made: made.into_iter().collect(),
        }
    }

    fn picture(&mut self, source: &VideoSource, view: View) -> Option<Picture> {
        if let Some((_, picture)) = self.made.iter().find(|(made, _)| *made == view) {
            return Some(picture.clone());
        }
        let (developer, raw) = (source.developer.as_ref()?, self.raw.as_ref()?);
        let packing = self.hw_packing.unwrap_or(PlanePacking::Planar);
        let picture = developer.develop_packed(&raw.bytes, view, packing, &raw.rgba_pool);
        self.made.push((view, picture.clone()));
        Some(picture)
    }
}

#[derive(Clone, Copy)]
struct Demand {
    from: usize,
    view: View,
}

type Frame = Result<(usize, Decoded), MediaError>;

enum Frames {
    Ffmpeg(Decoder),
    #[cfg(target_os = "macos")]
    Apple(Box<crate::apple::video::FrameReader>),
    #[cfg(test)]
    Mock(VecDeque<Result<Vec<u8>, MediaError>>),
}

impl Frames {
    fn open(source: &VideoSource, start: usize, killer: &DecoderKill, generation: u64) -> Result<Self, MediaError> {
        #[cfg(target_os = "macos")]
        if source.info.native {
            let reader = crate::apple::guarded("reading a video", || {
                crate::apple::video::FrameReader::open(&source.path, &source.info, start)
            })?;
            return Ok(Self::Apple(Box::new(reader)));
        }
        Ok(Self::Ffmpeg(Decoder::open(source, start, killer, generation)?))
    }

    fn process(&self) -> Option<FfmpegProcess> {
        match self {
            Self::Ffmpeg(decoder) => Some(decoder.process.clone()),
            #[cfg(target_os = "macos")]
            Self::Apple(_) => None,
            #[cfg(test)]
            Self::Mock(_) => None,
        }
    }

    fn read_into(&mut self, frame: &mut [u8]) -> Result<bool, MediaError> {
        match self {
            Self::Ffmpeg(decoder) => decoder.read_into(frame),
            #[cfg(target_os = "macos")]
            Self::Apple(reader) => reader.read_into(frame),
            #[cfg(test)]
            Self::Mock(queue) => match queue.pop_front() {
                Some(Ok(bytes)) => {
                    frame[..bytes.len()].copy_from_slice(&bytes);
                    Ok(true)
                }
                Some(Err(error)) => Err(error),
                None => Ok(false),
            },
        }
    }
}

struct Feed {
    demand: Arc<Mutex<Demand>>,
    process: Arc<Mutex<Option<FfmpegProcess>>>,
    killer: DecoderKill,
    generation: u64,
    frames: Option<Receiver<Frame>>,
    worker: Option<JoinHandle<()>>,
    hw_failed: Arc<AtomicBool>,
    next: usize,
}

struct ReadAheadContext {
    source: VideoSource,
    start: usize,
    demand: Arc<Mutex<Demand>>,
    process: Arc<Mutex<Option<FfmpegProcess>>>,
    sender: SyncSender<Frame>,
    killer: DecoderKill,
    generation: u64,
    raw_pool: BufferPool,
    rgba_pool: BufferPool,
    hw_failed: Arc<AtomicBool>,
}

impl Feed {
    fn open(
        source: &VideoSource,
        start: usize,
        demand: Demand,
        killer: &DecoderKill,
        ahead: usize,
        generation: u64,
        raw_pool: BufferPool,
        rgba_pool: BufferPool,
    ) -> Result<Self, MediaError> {
        let decoder = Frames::open(source, start, killer, generation)?;
        let process = Arc::new(Mutex::new(decoder.process()));
        let demand = Arc::new(Mutex::new(demand));
        let hw_failed = Arc::new(AtomicBool::new(false));
        let (sender, frames) = mpsc::sync_channel(ahead);
        let ctx = ReadAheadContext {
            source: source.clone(),
            start,
            demand: Arc::clone(&demand),
            process: Arc::clone(&process),
            sender,
            killer: killer.clone(),
            generation,
            raw_pool,
            rgba_pool,
            hw_failed: Arc::clone(&hw_failed),
        };
        let worker = thread::Builder::new()
            .name("nsh-media-read-ahead".into())
            .spawn(move || read_ahead(decoder, ctx))
            .map_err(|error| MediaError::io("spawn the read-ahead thread", error))?;
        Ok(Self {
            demand,
            process,
            killer: killer.clone(),
            generation,
            frames: Some(frames),
            worker: Some(worker),
            hw_failed,
            next: start,
        })
    }

    fn expect(&self, demand: Demand) {
        *self.demand.lock().unwrap_or_else(PoisonError::into_inner) = demand;
    }

    fn next_frame(&mut self) -> Result<Option<(usize, Decoded)>, MediaError> {
        // why: read-ahead or ffmpeg may have buffered or finished frames before kill_all ran.
        if self.killer.generation() != self.generation {
            return Err(decode_cancelled());
        }
        let Some(frames) = self.frames.as_ref() else {
            return Ok(None);
        };
        let received = frames.recv();
        if self.killer.generation() != self.generation {
            return Err(decode_cancelled());
        }
        match received {
            Ok(Ok((index, decoded))) => {
                self.next = index + 1;
                Ok(Some((index, decoded)))
            }
            Ok(Err(error)) => Err(error),
            Err(_) => self.ended(),
        }
    }

    fn ended(&mut self) -> Result<Option<(usize, Decoded)>, MediaError> {
        let panicked = self.worker.take().is_some_and(|worker| worker.join().is_err());
        if panicked {
            return Err(MediaError::io(
                "reading ffmpeg's frames",
                std::io::Error::other("the read-ahead thread panicked"),
            ));
        }
        Ok(None)
    }
}

fn read_ahead(decoder: Frames, ctx: ReadAheadContext) {
    let source = ctx.source.clone();
    let killer = ctx.killer.clone();
    let generation = ctx.generation;
    read_ahead_with(decoder, &ctx, move |restart_at| {
        Decoder::open_with_hw(&source, restart_at, &killer, generation, None).map(Frames::Ffmpeg)
    });
}

fn read_ahead_with(
    mut decoder: Frames,
    ctx: &ReadAheadContext,
    open_sw: impl FnOnce(usize) -> Result<Frames, MediaError>,
) {
    let source = &ctx.source;
    let mut hw_packing = source.hw_decode.as_ref().map(|hw| hw.plane_format.packing());
    let frame_len = source.raw_len();
    let frame_pool = if source.developer.is_some() { &ctx.raw_pool } else { &ctx.rgba_pool };
    let mut index = ctx.start;
    let mut open_sw = Some(open_sw);
    loop {
        if ctx.killer.generation() != ctx.generation {
            let _ = ctx.sender.try_send(Err(decode_cancelled()));
            return;
        }
        let mut buffer = frame_pool.take(frame_len);
        let frame = match decoder.read_into(&mut buffer) {
            Ok(true) => {
                let demand = *ctx.demand.lock().unwrap_or_else(PoisonError::into_inner);
                Ok((index, Decoded::new(source, buffer, demand, index, &ctx.raw_pool, &ctx.rgba_pool, hw_packing)))
            }
            Ok(false) => {
                frame_pool.give(buffer);
                if ctx.killer.generation() != ctx.generation {
                    let _ = ctx.sender.try_send(Err(decode_cancelled()));
                }
                return;
            }
            Err(error) => {
                if source.hw_decode.is_some()
                    && source.decode_mode == DecodeMode::Auto
                    && let Some(open_sw) = open_sw.take()
                {
                    ctx.hw_failed.store(true, Ordering::Release);
                    log::warn!(
                        target: USER_LOG_TARGET,
                        "Hardware video decode failed at frame {index} ({error}); falling back to deterministic CPU decode"
                    );
                    let sw_start = if index == ctx.start { ctx.start } else { source.info().decode_start(index) };
                    if let Ok(mut sw_decoder) = open_sw(sw_start) {
                        *ctx.process.lock().unwrap_or_else(PoisonError::into_inner) = sw_decoder.process();
                        let mut sw_buf = frame_pool.take(frame_len);
                        let mut skip_result = Ok(true);
                        for _ in sw_start..index {
                            if ctx.killer.generation() != ctx.generation {
                                frame_pool.give(buffer);
                                frame_pool.give(sw_buf);
                                let _ = ctx.sender.try_send(Err(decode_cancelled()));
                                return;
                            }
                            match sw_decoder.read_into(&mut sw_buf) {
                                Ok(true) => {}
                                other => {
                                    skip_result = other;
                                    break;
                                }
                            }
                        }
                        let retry = match skip_result {
                            Ok(true) => match sw_decoder.read_into(&mut sw_buf) {
                                Ok(true) => {
                                    let demand = *ctx.demand.lock().unwrap_or_else(PoisonError::into_inner);
                                    hw_packing = None;
                                    decoder = sw_decoder;
                                    frame_pool.give(buffer);
                                    Ok((
                                        index,
                                        Decoded::new(
                                            source,
                                            sw_buf,
                                            demand,
                                            index,
                                            &ctx.raw_pool,
                                            &ctx.rgba_pool,
                                            None,
                                        ),
                                    ))
                                }
                                Ok(false) => {
                                    frame_pool.give(buffer);
                                    frame_pool.give(sw_buf);
                                    return;
                                }
                                Err(sw_err) => {
                                    frame_pool.give(buffer);
                                    frame_pool.give(sw_buf);
                                    Err(sw_err)
                                }
                            },
                            Ok(false) => {
                                frame_pool.give(buffer);
                                frame_pool.give(sw_buf);
                                return;
                            }
                            Err(sw_err) => {
                                frame_pool.give(buffer);
                                frame_pool.give(sw_buf);
                                Err(sw_err)
                            }
                        };
                        if ctx.killer.generation() != ctx.generation {
                            let _ = ctx.sender.try_send(Err(decode_cancelled()));
                            return;
                        }
                        let failed = retry.is_err();
                        if ctx.sender.send(retry).is_err() || failed {
                            return;
                        }
                        index += 1;
                        continue;
                    }
                }
                frame_pool.give(buffer);
                Err(error)
            }
        };
        if ctx.killer.generation() != ctx.generation {
            let _ = ctx.sender.try_send(Err(decode_cancelled()));
            return;
        }
        let failed = frame.is_err();
        if ctx.sender.send(frame).is_err() || failed {
            return;
        }
        index += 1;
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        if let Some(process) = self.process.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
            process.kill();
        }
        self.frames = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Reader {
    source: VideoSource,
    feed: Option<Feed>,
    window: VecDeque<(usize, Decoded)>,
    window_len: usize,
    pass: u64,
    stamp: u64,
}

impl Reader {
    fn held(&self) -> Option<usize> {
        self.window.back().map(|(at, _)| *at)
    }

    fn holds(&self, source: &VideoSource, index: usize) -> bool {
        self.source.path() == source.path() && self.window.iter().any(|(at, _)| *at == index)
    }

    fn picture(&mut self, index: usize, view: View) -> Option<Picture> {
        let (_, decoded) = self.window.iter_mut().rev().find(|(at, _)| *at == index)?;
        decoded.picture(&self.source, view)
    }

    fn raw_planes(&self, index: usize) -> Option<&[u8]> {
        let (_, decoded) = self.window.iter().rev().find(|(at, _)| *at == index)?;
        decoded.raw.as_ref().map(|raw| raw.bytes.as_slice())
    }

    fn push(&mut self, index: usize, decoded: Decoded) {
        if self.window.len() == self.window_len {
            self.window.pop_front();
        }
        self.window.push_back((index, decoded));
    }
}

pub struct Decoders {
    killer: DecoderKill,
    generation: u64,
    limit: usize,
    ahead: usize,
    decode_mode: DecodeMode,
    hw_backend: HwDecodeBackend,
    hw_resolved: HashMap<PathBuf, Option<HwDecodeSelection>>,
    readers: Vec<Reader>,
    raw_pool: BufferPool,
    rgba_pool: BufferPool,
    stamp: u64,
    pass: u64,
    starts: u64,
}

impl Decoders {
    pub fn new(killer: DecoderKill, limit: usize) -> Self {
        let generation = killer.generation();
        Self {
            killer,
            generation,
            limit: limit.max(1),
            ahead: READ_AHEAD,
            decode_mode: DecodeMode::SoftwareOnly,
            hw_backend: HwDecodeBackend::Auto,
            hw_resolved: HashMap::new(),
            readers: Vec::new(),
            raw_pool: BufferPool::default(),
            rgba_pool: BufferPool::default(),
            stamp: 0,
            pass: 0,
            starts: 0,
        }
    }

    pub fn with_hw_decode(mut self, mode: DecodeMode, backend: HwDecodeBackend) -> Self {
        self.decode_mode = mode;
        self.hw_backend = backend;
        self.hw_resolved.clear();
        self
    }

    fn resolve_cached_hw_decode(&mut self, source: &VideoSource) -> Result<Option<HwDecodeSelection>, MediaError> {
        if self.decode_mode == DecodeMode::SoftwareOnly || source.decode_mode != DecodeMode::SoftwareOnly {
            return Ok(source.hw_decode.clone());
        }
        if let Some(cached) = self.hw_resolved.get(source.path()) {
            return Ok(cached.clone());
        }
        let mut cloned = source.clone();
        cloned.configure_hw_decode(self.decode_mode, self.hw_backend)?;
        self.hw_resolved.insert(source.path().to_path_buf(), cloned.hw_decode.clone());
        Ok(cloned.hw_decode)
    }

    pub fn decode_mode(&self) -> DecodeMode {
        self.decode_mode
    }

    pub fn hw_backend(&self) -> HwDecodeBackend {
        self.hw_backend
    }

    fn ensure_active(&mut self) -> Result<(), MediaError> {
        if self.killer.generation() != self.generation {
            self.readers.clear();
            return Err(decode_cancelled());
        }
        Ok(())
    }

    pub fn with_read_ahead(mut self, frames: usize) -> Self {
        self.ahead = frames;
        self
    }

    pub fn killer(&self) -> DecoderKill {
        self.killer.clone()
    }

    pub fn starts(&self) -> u64 {
        self.starts
    }

    pub fn frame(&mut self, source: &VideoSource, k: usize) -> Result<Picture, MediaError> {
        self.picture(source, k, View::default())
    }

    pub fn raw_frame(&mut self, source: &VideoSource, k: usize) -> Result<Option<Vec<u8>>, MediaError> {
        let _ = self.picture(source, k, View::default())?;
        let k = k.min(source.info().frames().saturating_sub(1));
        for reader in &self.readers {
            if reader.holds(source, k)
                && let Some(raw) = reader.raw_planes(k)
            {
                return Ok(Some(raw.to_vec()));
            }
        }
        Ok(None)
    }

    pub fn picture(&mut self, source: &VideoSource, k: usize, view: View) -> Result<Picture, MediaError> {
        self.ensure_active()?;
        let k = k.min(source.info().frames().saturating_sub(1));
        let view = source.nearest(view);
        self.stamp += 1;
        let (stamp, pass) = (self.stamp, self.pass);
        for reader in &mut self.readers {
            if reader.holds(source, k)
                && let Some(picture) = reader.picture(k, view)
            {
                (reader.stamp, reader.pass) = (stamp, pass);
                return Ok(picture);
            }
        }
        let backward = self.backward_slot(source, k);
        let slot = backward.unwrap_or_else(|| self.slot_for(source, k));
        (self.readers[slot].stamp, self.readers[slot].pass) = (stamp, pass);
        let from = if backward.is_some() { 0 } else { k };
        let demand = Demand { from, view };
        if self.needs_restart(slot, source, k) {
            let window = if backward.is_some() { BACKWARD_WINDOW_BYTES } else { WINDOW_BYTES };
            self.restart(slot, source, k, demand, window)?;
        }
        self.advance(slot, k, demand)?;
        self.ensure_active()?;
        // why: ffmpeg may end before a frame that ffprobe lists; the last frame it gave is held.
        let reader = &mut self.readers[slot];
        reader.held().and_then(|at| reader.picture(at, view)).ok_or_else(|| {
            MediaError::ffmpeg_failed("no frames", format!("ffmpeg produced no frame from {}", source.path().display()))
        })
    }

    pub fn forget(&mut self, path: &Path) {
        self.readers.retain(|reader| reader.source.path() != path);
        self.hw_resolved.remove(path);
    }

    pub fn end_pass(&mut self) {
        self.pass += 1;
        let pass = self.pass;
        self.readers.retain(|reader| pass.saturating_sub(reader.pass) <= IDLE_PASSES);
    }

    fn backward_slot(&self, source: &VideoSource, k: usize) -> Option<usize> {
        self.readers.iter().position(|reader| {
            reader.source.path() == source.path()
                && reader.window.front().is_some_and(|(first, _)| *first > k && first - k <= BACKWARD_STEP)
        })
    }

    fn live(&self) -> usize {
        self.readers.iter().filter(|reader| reader.feed.is_some()).count()
    }

    fn free_slot(&mut self, source: &VideoSource) -> usize {
        if let Some(slot) = self.readers.iter().position(|reader| reader.feed.is_none()) {
            return slot;
        }
        self.readers.push(Reader {
            source: source.clone(),
            feed: None,
            window: VecDeque::new(),
            window_len: MIN_WINDOW,
            pass: self.pass,
            stamp: 0,
        });
        self.readers.len() - 1
    }

    fn slot_for(&mut self, source: &VideoSource, k: usize) -> usize {
        let pts = &source.info().pts;
        let near = self
            .readers
            .iter()
            .enumerate()
            .filter(|(_, reader)| reader.source.path() == source.path())
            .filter_map(|(slot, reader)| reader.held().map(|at| (at, slot)))
            .filter(|(at, _)| *at <= k && pts[k] - pts[*at] <= AHEAD_LIMIT_S)
            .max();
        if let Some((_, slot)) = near {
            return slot;
        }
        let idle = |reader: &Reader| reader.pass + 1 < self.pass;
        let left = self
            .readers
            .iter()
            .enumerate()
            .filter(|(_, reader)| idle(reader) && reader.source.path() == source.path())
            .max_by_key(|(_, reader)| reader.stamp)
            .map(|(slot, _)| slot);
        if let Some(slot) = left {
            return slot;
        }
        if self.live() < self.limit {
            return self.free_slot(source);
        }
        let unused = self
            .readers
            .iter()
            .enumerate()
            .filter(|(_, reader)| idle(reader))
            .min_by_key(|(_, reader)| reader.stamp)
            .map(|(slot, _)| slot);
        if let Some(slot) = unused {
            return slot;
        }
        if self.live() < HARD_DECODER_CAP {
            return self.free_slot(source);
        }
        self.readers.iter().enumerate().min_by_key(|(_, reader)| reader.stamp).map_or(0, |(slot, _)| slot)
    }

    fn needs_restart(&self, slot: usize, source: &VideoSource, k: usize) -> bool {
        let reader = &self.readers[slot];
        let pts = &source.info().pts;
        let Some(feed) = reader.feed.as_ref() else {
            return true;
        };
        if reader.source.path() != source.path() || k < feed.next {
            return true;
        }
        match reader.held() {
            None => true,
            Some(at) => pts[k] - pts[at] > AHEAD_LIMIT_S && source.info().decode_start(k) > at,
        }
    }

    fn restart(
        &mut self,
        slot: usize,
        source: &VideoSource,
        k: usize,
        demand: Demand,
        window: usize,
    ) -> Result<(), MediaError> {
        let hw_decode = self.resolve_cached_hw_decode(source)?;
        let mut effective = source.clone();
        if self.decode_mode != DecodeMode::SoftwareOnly && effective.decode_mode == DecodeMode::SoftwareOnly {
            effective.decode_mode = self.decode_mode;
            effective.hw_decode = hw_decode;
        }
        let start = effective.info().decode_start(k);
        let frame_len = effective.held_len(demand.view);
        let ahead = self.read_ahead_frames(slot, frame_len);
        let reader = &mut self.readers[slot];
        reader.feed = None;
        reader.window.clear();
        reader.source = effective;
        reader.window_len = (window / frame_len.max(1)).clamp(MIN_WINDOW, MAX_WINDOW);
        reader.feed = Some(Feed::open(
            &reader.source,
            start,
            demand,
            &self.killer,
            ahead,
            self.generation,
            self.raw_pool.clone(),
            self.rgba_pool.clone(),
        )?);
        self.starts += 1;
        Ok(())
    }

    fn read_ahead_frames(&self, slot: usize, frame_len: usize) -> usize {
        if self.ahead == 0 {
            return 0;
        }
        let others =
            self.readers.iter().enumerate().filter(|(other, reader)| *other != slot && reader.feed.is_some()).count();
        (READ_AHEAD_BYTES / frame_len.max(1) / (others + 1)).clamp(1, self.ahead)
    }

    fn advance(&mut self, slot: usize, target: usize, demand: Demand) -> Result<(), MediaError> {
        let mut failed_path = None;
        {
            let reader = &mut self.readers[slot];
            while let Some(feed) = reader.feed.as_mut().filter(|feed| feed.next <= target) {
                feed.expect(demand);
                let next = feed.next_frame();
                if feed.hw_failed.load(Ordering::Acquire) {
                    failed_path = Some(reader.source.path().to_path_buf());
                    reader.source.hw_decode = None;
                }
                let Some((index, decoded)) = next? else {
                    reader.feed = None;
                    break;
                };
                reader.push(index, decoded);
            }
        }
        if let Some(path) = failed_path {
            self.hw_resolved.insert(path, None);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIDEO: &str = r#"{
        "streams": [
            { "codec_name": "h264", "codec_type": "video", "width": 320, "height": 240,
              "side_data_list": [{ "side_data_type": "Display Matrix", "rotation": -90 }] },
            { "codec_name": "aac", "codec_type": "audio" }
        ],
        "format": { "start_time": "0.500000" }
    }"#;

    #[test]
    fn a_quarter_turn_swaps_the_picture_sides_and_audio_is_seen() {
        let value: Value = serde_json::from_str(VIDEO).unwrap();
        let video = &value["streams"][0];
        assert!(quarter_turn(video));
        assert_eq!(sample_aspect_ratio(video), 1.0, "a stream with no sample aspect ratio is square");
        assert_eq!(number_f64(&value["format"], "start_time"), Some(0.5));
    }

    #[test]
    fn a_sample_aspect_ratio_is_read_as_a_factor() {
        let stream: Value = serde_json::from_str(r#"{ "sample_aspect_ratio": "4:3" }"#).unwrap();
        assert!((sample_aspect_ratio(&stream) - 4.0 / 3.0).abs() < 1e-12);
        let unknown: Value = serde_json::from_str(r#"{ "sample_aspect_ratio": "N/A" }"#).unwrap();
        assert_eq!(sample_aspect_ratio(&unknown), 1.0);
    }

    #[test]
    fn packets_without_a_time_are_not_mixed_with_the_ones_that_have_one() {
        let rows =
            parse_packet_rows("N/A,N/A,K__\n0.033333,0.033333,___\n0.066667,0.033333,___\n0.100000,0.033333,K_D\n");
        assert_eq!(rows.len(), 3, "the discarded packet is left out");
        assert!(rows.iter().any(|row| row.time.is_none()), "a packet without a time stays a row");
        assert_eq!(rows[2].duration, Some(0.033333));
    }

    #[test]
    fn frames_without_a_time_take_the_frame_before_plus_one_step() {
        let rows = parse_frame_rows("N/A\n0.033333,\n\nN/A\n", 0.033333);
        assert_eq!((rows.len(), rows[0]), (3, 0.0));
        assert!((rows[2] - 0.066666).abs() < 1e-9, "{rows:?}");
    }

    fn source(pts: Vec<f64>, keys: Vec<usize>) -> VideoSource {
        VideoSource {
            path: PathBuf::from("clip.mov"),
            developer: None,
            hw_decode: None,
            decode_mode: DecodeMode::SoftwareOnly,
            info: Arc::new(SourceInfo {
                codec: "qtrle".into(),
                width: 2,
                height: 2,
                stream: 0,
                pts,
                keys,
                last_duration: None,
                start_time: 0.0,
                has_audio: false,
                vp9_alpha: false,
                untagged_hd: false,
                stretched_width: None,
                pix_fmt: "rgb24".into(),
                planes: None,
                rounding: 0.0,
                native: false,
            }),
        }
    }

    #[test]
    fn the_frame_shown_at_a_time_is_the_last_one_that_has_started() {
        let clip = source(vec![0.0, 0.5, 0.6, 1.0], vec![0]);
        let info = clip.info();
        assert_eq!(info.frame_index(-3.0), 0, "a time before the first frame shows the first");
        assert_eq!(info.frame_index(0.4), 0);
        assert_eq!(info.frame_index(0.5), 1, "a frame shows from its own time on");
        assert_eq!(info.frame_index(0.5 - 1e-7), 1, "a time a hair under a frame's start shows that frame");
        assert_eq!(info.frame_index(9.0), 3, "past the last frame shows the last");
    }

    #[test]
    fn a_frame_stamped_a_rounding_late_is_shown_when_it_is_due() {
        let stamps = (0..90).map(|k| (f64::from(k) / 30.0 * 1000.0).round() / 1000.0).collect();
        let info = SourceInfo { rounding: 0.0005, ..source(stamps, vec![0]).info().clone() };
        for k in 0..90 {
            assert_eq!(info.frame_index(k as f64 / 30.0), k);
        }
    }

    #[test]
    fn a_seek_is_the_midpoint_before_the_frame() {
        let clip = source(vec![0.0, 0.1, 0.2, 0.4], vec![0]);
        assert_eq!(clip.seek_for(0), None, "frame 0 needs no seek");
        assert!((clip.seek_for(2).unwrap() - 0.15).abs() < 1e-9);
        let early = source(vec![-0.5, -0.4], vec![0]);
        assert_eq!(early.seek_for(1), None, "a midpoint before the start reads from the start");
        let info = SourceInfo { start_time: -0.007, ..clip.info().clone() };
        let primed = VideoSource { info: Arc::new(info), ..clip };
        assert!((primed.seek_for(2).unwrap() - 0.157).abs() < 1e-9);
    }

    #[test]
    fn a_decoder_starts_at_the_keyframe_before_the_last_one() {
        let info = source((0..30).map(f64::from).collect(), vec![0, 12, 24]).info().clone();
        assert_eq!(info.decode_start(10), 0, "the keyframe before the last at or before 10 is none: the start");
        assert_eq!(info.decode_start(22), 0);
        assert_eq!(info.decode_start(23), 0);
        assert_eq!(info.decode_start(26), 12, "after keyframe 24 the one before it is 12");
        let long = SourceInfo { pts: (0..1500).map(f64::from).collect(), keys: vec![0, 1000], ..info };
        assert_eq!(long.decode_start(1500), 1000, "more than 600 frames past the keyframe before, the nearer one");
    }

    #[test]
    fn a_file_where_every_frame_is_a_keyframe_or_has_none_seeks_to_the_frame() {
        let all = source(vec![0.0, 1.0, 2.0], vec![0, 1, 2]).info().clone();
        assert_eq!(all.decode_start(2), 2);
        let none = source(vec![0.0, 1.0, 2.0], vec![]).info().clone();
        assert_eq!(none.decode_start(2), 2);
    }

    #[test]
    fn a_source_without_a_last_packet_duration_ends_one_gap_after_its_last_frame() {
        let info = source(vec![0.0, 0.1, 0.3], vec![0]).info().clone();
        assert!((info.duration().unwrap() - 0.5).abs() < 1e-9);
        assert_eq!(source(vec![], vec![]).info().duration(), None);
    }

    #[test]
    fn the_last_packet_duration_is_the_hold_on_the_last_frame_whatever_the_gap_before_it() {
        let info = SourceInfo { last_duration: Some(0.6), ..source(vec![0.0, 0.12, 0.24], vec![0]).info().clone() };
        assert!((info.duration().unwrap() - 0.84).abs() < 1e-9, "{:?}", info.duration());
    }

    #[test]
    fn a_one_frame_source_lasts_its_packet_duration_and_no_more() {
        let still = source(vec![0.0], vec![0]).info().clone();
        assert_eq!(still.duration(), None, "a single frame with no packet duration has no span");
        let untimed = SourceInfo { last_duration: Some(0.0), ..still.clone() };
        assert_eq!(untimed.duration(), None, "a frame with a zero delay has no span either");
        let timed = SourceInfo { last_duration: Some(0.04), ..still };
        assert!((timed.duration().unwrap() - 0.04).abs() < 1e-9);
    }

    #[test]
    fn untagged_hd_adds_the_bt709_matrix_and_sar_stretches_the_width() {
        let mut clip = source(vec![0.0], vec![0]);
        assert_eq!(clip.filter(), None);
        let info = Arc::make_mut(&mut clip.info);
        info.untagged_hd = true;
        info.stretched_width = Some(4);
        let filter = clip.filter().unwrap();
        assert!(filter.starts_with("scale=in_color_matrix=bt709:in_range=tv"), "{filter}");
        assert!(filter.ends_with("scale=4:2"), "{filter}");
    }

    #[test]
    fn hw_decode_probing_and_strict_vs_auto_fallback_contract() {
        let probe = probe_hw_decoders_with(
            &["videotoolbox".into(), "cuda".into(), "d3d11va".into()],
            &["h264_cuvid".into()],
            &[HwDecodeBackend::VideoToolbox, HwDecodeBackend::Nvdec, HwDecodeBackend::D3d11va],
            |_, _| true,
        );
        assert_eq!(
            probe.available_backends,
            vec![HwDecodeBackend::VideoToolbox, HwDecodeBackend::Nvdec, HwDecodeBackend::D3d11va]
        );

        let cuvid_probe =
            probe_hw_decoders_with(&[], &["h264_cuvid".into()], &[HwDecodeBackend::Nvdec], |_, use_cuvid| use_cuvid);
        assert_eq!(cuvid_probe.available_backends, vec![HwDecodeBackend::Nvdec]);
        assert!(cuvid_probe.uses_cuvid);

        let sel_8 = resolve_hw_decode_with(
            "h264",
            "yuv420p",
            1920,
            1080,
            false,
            DecodeMode::StrictHardware,
            HwDecodeBackend::Auto,
            &probe,
        )
        .unwrap()
        .unwrap();
        assert_eq!(sel_8.plane_format, HwDecodePlaneFormat::Nv12);
        assert_eq!(sel_8.pix_fmt(), "nv12");
        assert_eq!(sel_8.input_arguments(), vec![OsString::from("-hwaccel"), OsString::from("videotoolbox")]);

        let sel_10 = resolve_hw_decode_with(
            "hevc",
            "yuv420p10le",
            3840,
            2160,
            false,
            DecodeMode::StrictHardware,
            HwDecodeBackend::Nvdec,
            &cuvid_probe,
        )
        .unwrap()
        .unwrap();
        assert_eq!(sel_10.plane_format, HwDecodePlaneFormat::P010le);
        assert_eq!(sel_10.pix_fmt(), "p010le");
        assert_eq!(sel_10.input_arguments(), vec![OsString::from("-c:v"), OsString::from("hevc_cuvid")]);

        let empty_probe = HwDecodeProbe {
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
                &empty_probe,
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
                &empty_probe,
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
                HwDecodeBackend::Auto,
                &probe,
            )
            .unwrap(),
            None
        );
    }

    #[test]
    fn probe_clip_candidates_fall_back_past_libx264_to_other_encoders_and_rawvideo() {
        let no_x264: HashSet<String> = ["libopenh264", "mpeg4"].into_iter().map(str::to_owned).collect();
        let candidates = probe_clip_candidates(Some(&no_x264));
        assert_eq!(candidates[0], ("libopenh264", "h264", ".mp4"));
        assert_eq!(candidates[1], ("mpeg4", "mpeg4", ".mp4"));
        assert_eq!(*candidates.last().unwrap(), ("rawvideo", "rawvideo", ".nut"));

        let empty: HashSet<String> = HashSet::new();
        assert_eq!(probe_clip_candidates(Some(&empty)), vec![("rawvideo", "rawvideo", ".nut")]);
    }

    #[test]
    fn live_probe_rejects_backend_when_probe_clip_is_none() {
        assert!(!live_probe_hw_decoder("ffmpeg", None, HwDecodeBackend::VideoToolbox, false));
        assert!(!live_probe_hw_decoder("ffmpeg", None, HwDecodeBackend::Nvdec, true));
        let probe = probe_hw_decoders_with(
            &["videotoolbox".into(), "cuda".into(), "d3d11va".into()],
            &["h264_cuvid".into()],
            &[HwDecodeBackend::VideoToolbox, HwDecodeBackend::Nvdec, HwDecodeBackend::D3d11va],
            |backend, cuvid| live_probe_hw_decoder("ffmpeg", None, backend, cuvid),
        );
        assert!(probe.available_backends.is_empty());
        assert!(!probe.uses_cuvid);
    }

    #[test]
    fn auto_hw_to_sw_fallback_clears_hw_packing_for_subsequent_frames_and_reader_views() {
        for (pix_fmt, plane_format, hw_plane_format, samples) in [
            (
                "yuv420p",
                PlaneFormat { chroma: Chroma::Yuv420, depth: 8, alpha: false },
                HwDecodePlaneFormat::Nv12,
                false,
            ),
            (
                "yuv420p10le",
                PlaneFormat { chroma: Chroma::Yuv420, depth: 10, alpha: false },
                HwDecodePlaneFormat::P010le,
                true,
            ),
        ] {
            let planes =
                Planes { format: plane_format, colour: Colour::default(), premultiplied: false, width: 4, height: 4 };
            let developer = Developer::new(planes, None);
            let mut source = source(vec![0.0, 0.04, 0.08], vec![0]);
            let info = Arc::make_mut(&mut source.info);
            info.codec = "h264".into();
            info.width = 4;
            info.height = 4;
            info.pix_fmt = pix_fmt.into();
            info.planes = Some(planes);
            source.developer = Some(Arc::new(developer));
            source.decode_mode = DecodeMode::Auto;
            source.hw_decode = Some(HwDecodeSelection {
                backend: HwDecodeBackend::VideoToolbox,
                plane_format: hw_plane_format,
                use_cuvid: false,
                codec: "h264".into(),
            });

            let make_planar_frame = |y_val: u16, u_val: u16, v_val: u16| -> Vec<u8> {
                if !samples {
                    let mut out = vec![y_val as u8; 16];
                    out.extend(std::iter::repeat_n(u_val as u8, 4));
                    out.extend(std::iter::repeat_n(v_val as u8, 4));
                    out
                } else {
                    let mut out = Vec::with_capacity(48);
                    for _ in 0..16 {
                        out.extend_from_slice(&y_val.to_le_bytes());
                    }
                    for _ in 0..4 {
                        out.extend_from_slice(&u_val.to_le_bytes());
                    }
                    for _ in 0..4 {
                        out.extend_from_slice(&v_val.to_le_bytes());
                    }
                    out
                }
            };

            let f0 = make_planar_frame(128, 40, 220);
            let f1 = make_planar_frame(160, 50, 210);
            let f2 = make_planar_frame(90, 60, 200);

            let raw_pool = BufferPool::default();
            let rgba_pool = BufferPool::default();
            let killer = DecoderKill::default();
            let generation = killer.generation();
            let demand = Arc::new(Mutex::new(Demand { from: 1, view: View::default() }));
            let (sender, receiver) = mpsc::sync_channel(4);

            let hw_frames = Frames::Mock(VecDeque::from([Err(MediaError::ffmpeg_failed("hw failed", "init"))]));
            let sw_frames = Frames::Mock(VecDeque::from([Ok(f0.clone()), Ok(f1.clone()), Ok(f2.clone())]));

            let hw_failed = Arc::new(AtomicBool::new(false));
            let ctx = ReadAheadContext {
                source: source.clone(),
                start: 0,
                demand: Arc::clone(&demand),
                process: Arc::new(Mutex::new(None)),
                sender,
                killer: killer.clone(),
                generation,
                raw_pool: raw_pool.clone(),
                rgba_pool: rgba_pool.clone(),
                hw_failed: Arc::clone(&hw_failed),
            };
            let worker = thread::spawn(move || {
                read_ahead_with(hw_frames, &ctx, move |_| Ok(sw_frames));
            });

            let feed = Feed {
                demand,
                process: Arc::new(Mutex::new(None)),
                killer,
                generation,
                frames: Some(receiver),
                worker: Some(worker),
                hw_failed: Arc::clone(&hw_failed),
                next: 0,
            };
            let mut reader = Reader {
                source: source.clone(),
                feed: Some(feed),
                window: VecDeque::new(),
                window_len: 4,
                pass: 0,
                stamp: 0,
            };
            while let Some((index, decoded)) = reader.feed.as_mut().unwrap().next_frame().unwrap() {
                reader.push(index, decoded);
            }
            reader.feed = None;
            assert!(hw_failed.load(Ordering::Acquire));

            let ref_pool = BufferPool::default();
            let ref_dev = source.developer.as_ref().unwrap();
            let down_view = View { level: 1, tone: ToneMapping::Auto };

            let p0 = reader.picture(0, View::default()).unwrap();
            let expected0 = ref_dev.develop_packed(&f0, View::default(), PlanePacking::Planar, &ref_pool);
            assert_eq!(p0.rgba().as_slice(), expected0.rgba().as_slice());

            let p1 = reader.picture(1, View::default()).unwrap();
            let expected1 = ref_dev.develop_packed(&f1, View::default(), PlanePacking::Planar, &ref_pool);
            assert_eq!(p1.rgba().as_slice(), expected1.rgba().as_slice());
            let wrong1 = ref_dev.develop_packed(&f1, View::default(), hw_plane_format.packing(), &ref_pool);
            assert_ne!(p1.rgba().as_slice(), wrong1.rgba().as_slice());

            let p1_down = reader.picture(1, down_view).unwrap();
            let expected1_down = ref_dev.develop_packed(&f1, down_view, PlanePacking::Planar, &ref_pool);
            assert_eq!(p1_down.rgba().as_slice(), expected1_down.rgba().as_slice());

            let p2 = reader.picture(2, View::default()).unwrap();
            let expected2 = ref_dev.develop_packed(&f2, View::default(), PlanePacking::Planar, &ref_pool);
            assert_eq!(p2.rgba().as_slice(), expected2.rgba().as_slice());
        }
    }

    #[test]
    fn decoders_cache_hw_decode_resolution_per_path_and_forget_clears_it() {
        let clip = source(vec![0.0, 0.04], vec![0]);
        let mut decoders =
            Decoders::new(DecoderKill::default(), 1).with_hw_decode(DecodeMode::Auto, HwDecodeBackend::Auto);
        assert!(decoders.hw_resolved.is_empty());
        assert_eq!(decoders.resolve_cached_hw_decode(&clip).unwrap(), None);
        assert!(decoders.hw_resolved.contains_key(clip.path()));
        assert_eq!(decoders.resolve_cached_hw_decode(&clip).unwrap(), None);
        decoders.forget(clip.path());
        assert!(!decoders.hw_resolved.contains_key(clip.path()));
    }

    #[test]
    fn mid_stream_hw_failure_falls_back_to_cpu_at_keyframe_and_continues() {
        let planes = Planes {
            format: PlaneFormat { chroma: Chroma::Yuv420, depth: 8, alpha: false },
            colour: Colour::default(),
            premultiplied: false,
            width: 4,
            height: 4,
        };
        let developer = Arc::new(Developer::new(planes, None));
        let hw_selection = HwDecodeSelection {
            backend: HwDecodeBackend::Nvdec,
            plane_format: HwDecodePlaneFormat::Nv12,
            use_cuvid: false,
            codec: "h264".into(),
        };
        let info = Arc::new(SourceInfo {
            codec: "h264".into(),
            width: 4,
            height: 4,
            stream: 0,
            pts: vec![0.0, 0.04, 0.08],
            keys: vec![0],
            last_duration: Some(0.04),
            start_time: 0.0,
            has_audio: false,
            vp9_alpha: false,
            untagged_hd: false,
            stretched_width: None,
            pix_fmt: "yuv420p".into(),
            planes: Some(planes),
            rounding: 0.0,
            native: false,
        });
        let source = VideoSource {
            path: PathBuf::from("midstream.mp4"),
            info,
            developer: Some(developer.clone()),
            hw_decode: Some(hw_selection),
            decode_mode: DecodeMode::Auto,
        };
        let make_nv12 = |y: u8, u: u8, v: u8| {
            let mut out = vec![y; 16];
            for _ in 0..4 {
                out.push(u);
                out.push(v);
            }
            out
        };
        let make_planar = |y: u8, u: u8, v: u8| {
            let mut out = vec![y; 16];
            out.extend_from_slice(&[u; 4]);
            out.extend_from_slice(&[v; 4]);
            out
        };
        let f0_nv12 = make_nv12(100, 128, 128);
        let f0_planar = make_planar(100, 128, 128);
        let f1_planar = make_planar(140, 80, 180);
        let f2_planar = make_planar(180, 160, 100);

        let raw_pool = BufferPool::default();
        let rgba_pool = BufferPool::default();
        let killer = DecoderKill::default();
        let generation = killer.generation();
        let demand = Arc::new(Mutex::new(Demand { from: 0, view: View::default() }));
        let (sender, receiver) = mpsc::sync_channel(4);
        let hw_failed = Arc::new(AtomicBool::new(false));
        let hw_frames = Frames::Mock(VecDeque::from([
            Ok(f0_nv12),
            Err(MediaError::ffmpeg_failed("mid-stream hw failure", "nvdec")),
        ]));
        let sw_frames = Frames::Mock(VecDeque::from([Ok(f0_planar), Ok(f1_planar.clone()), Ok(f2_planar.clone())]));
        let ctx = ReadAheadContext {
            source: source.clone(),
            start: 0,
            demand: Arc::clone(&demand),
            process: Arc::new(Mutex::new(None)),
            sender,
            killer: killer.clone(),
            generation,
            raw_pool,
            rgba_pool,
            hw_failed: Arc::clone(&hw_failed),
        };
        let worker = thread::spawn(move || {
            read_ahead_with(hw_frames, &ctx, move |restart_at| {
                assert_eq!(restart_at, 0);
                Ok(sw_frames)
            });
        });
        let mut feed = Feed {
            demand,
            process: Arc::new(Mutex::new(None)),
            killer,
            generation,
            frames: Some(receiver),
            worker: Some(worker),
            hw_failed: Arc::clone(&hw_failed),
            next: 0,
        };
        let mut received = Vec::new();
        while let Some((idx, mut dec)) = feed.next_frame().unwrap() {
            received.push((idx, dec.picture(&source, View::default()).unwrap()));
        }
        assert!(hw_failed.load(Ordering::Acquire));
        assert_eq!(received.len(), 3);
        assert_eq!(received.iter().map(|(i, _)| *i).collect::<Vec<_>>(), vec![0, 1, 2]);
        let ref_pool = BufferPool::default();
        assert_eq!(
            received[1].1.rgba().as_slice(),
            developer.develop_packed(&f1_planar, View::default(), PlanePacking::Planar, &ref_pool).rgba().as_slice()
        );
        assert_eq!(
            received[2].1.rgba().as_slice(),
            developer.develop_packed(&f2_planar, View::default(), PlanePacking::Planar, &ref_pool).rgba().as_slice()
        );
    }
}
