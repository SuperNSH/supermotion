use std::{
    collections::HashMap,
    f64::consts::{FRAC_1_SQRT_2, PI},
    ffi::OsString,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

use symphonia::core::audio::Channels;

#[cfg(test)]
use crate::Duck;
use crate::{
    AudioInput, DecoderKill, LoopCurve, Loudness, MAX_DECODE_SECONDS, MediaError, USER_LOG_TARGET,
    biquad::{Coefficients, StereoBiquad},
    duck::{BlockDuck, Ducker, ducker_for, voice_spans},
    ffmpeg_installed,
    loudness::{LoudnessMeasure, Meter, silent_mix},
    master::{DECLICK_FRAMES, Limiter, MASTER_RATE, declick},
    read_ffmpeg,
    sound::{Packet, PacketDecoder, audio_failure},
    stretch::Stretch,
};
#[cfg(target_os = "macos")]
use crate::{apple::pcm::PcmReader, sound::apple_instead};

pub(crate) const MIX_RATE: u32 = MASTER_RATE;

const BLOCK_FRAMES: usize = 1024;

const PHASES: usize = 256;

const KERNEL_HALF_WIDTH: f64 = 32.0;

const PASSBAND: f64 = 0.95;

const KAISER_BETA: f64 = 9.0;

const COMPACT_AT: usize = 4096;

const REPLAY_FRAMES: usize = 60 * MIX_RATE as usize;

const SQRT_HALF: f32 = FRAC_1_SQRT_2 as f32;

pub(crate) struct Mixer {
    clips: Vec<Clip>,
    total_frames: u64,
    next_frame: u64,
    emitted: u64,
    limiter: Limiter,
    gain: f32,
    raw: Vec<f32>,
}

impl Mixer {
    pub(crate) fn open(clips: &[AudioInput], duration_s: f64, loudness: Option<&Loudness>) -> Result<Self, MediaError> {
        let mut mixer = Self::new(clips, duration_s)?;
        if let Some(loudness) = loudness {
            let target = loudness.target;
            let (clips, duration_s) = loudness.measured_mix(clips, duration_s);
            let measured = Self::new(clips, duration_s)?.measure()?.ok_or_else(silent_mix)?;
            if let Some(message) = measured.shortfall(target) {
                log::warn!(target: USER_LOG_TARGET, "{message}");
            }
            mixer.gain = 10f64.powf(measured.gain_db(target) / 20.0) as f32;
        }
        Ok(mixer)
    }

    pub(crate) fn measure(mut self) -> Result<Option<LoudnessMeasure>, MediaError> {
        let mut meter = Meter::new();
        let mut block = Vec::new();
        while self.next_block(&mut block)? > 0 {
            block.as_chunks::<2>().0.iter().for_each(|frame| meter.push(*frame));
        }
        Ok(meter.finish())
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn emitted(&self) -> u64 {
        self.emitted
    }

    pub(crate) fn new(clips: &[AudioInput], duration_s: f64) -> Result<Self, MediaError> {
        if !duration_s.is_finite() || duration_s < 0.0 {
            return Err(MediaError::invalid_config(format!(
                "audio duration must be finite and non-negative, got {duration_s}"
            )));
        }
        const MAX_PREOPENED_SOURCES: usize = 32;
        let keep_open = clips.len() <= MAX_PREOPENED_SOURCES;
        let mut opened = Vec::with_capacity(clips.len());
        for clip in clips {
            let source = Source::open(&clip.path, clip.stream_index)?;
            let shape = (source.is_mono(), source.seconds());
            opened.push((shape, keep_open.then_some(source)));
        }
        let lengths: Vec<Option<f64>> = opened.iter().map(|&((_, seconds), _)| seconds).collect();
        let voices = voice_spans(clips, &lengths, duration_s);
        let total = frames_at(duration_s);
        let mut mixed = Vec::with_capacity(clips.len());
        for (clip, ((mono, _), preopened)) in clips.iter().zip(opened) {
            if clip.volume == 0.0 {
                continue;
            }
            let first = frames_at(clip.trim_start_s);
            let start = frames_at(clip.start_s);
            let span = match clip.trim_end_s {
                Some(trim_end) => {
                    let span = frames_at(trim_end).saturating_sub(first);
                    if span == 0 {
                        continue;
                    }
                    Some(span)
                }
                None => None,
            };
            let stretch = Stretch::new(clip.varispeed(), clip.playback_rate / clip.varispeed());
            let end = if clip.looped {
                clip.loop_length_s.map(|length| start + frames_at(length))
            } else {
                span.map(|span| start + (span as f64 / clip.playback_rate).round() as u64)
            };
            mixed.push(Clip {
                path: clip.path.clone(),
                stream: clip.stream_index,
                start,
                first,
                end,
                fade_in: if clip.looped { clip.loop_offset_s > 0.0 } else { clip.trim_start_s > 0.0 },
                fade_end: end.unwrap_or(u64::MAX).min(total),
                looped: clip.looped,
                offset: if clip.looped { frames_at(clip.loop_offset_s) } else { 0 },
                volume: clip.volume as f32,
                pan: crate::ffmpeg::pan_gains(clip.pan, mono).map(|gain| gain as f32),
                envelope: Envelope { points: clip.envelope.clone(), cursor: 0 },
                repeat_curve: clip.looped && clip.loop_curve == LoopCurve::Repeat,
                ducker: ducker_for(clip, &voices),
                pass: 0,
                pass_len: if clip.looped && stretch.is_none() { span } else { None },
                source_span: span,
                consumed: 0,
                stretch,
                recording: clip.looped.then(Vec::new),
                replay: None,
                filters: clip_filters(clip),
                state: State::Waiting(preopened),
            });
        }
        Ok(Self {
            clips: mixed,
            total_frames: total,
            next_frame: 0,
            emitted: 0,
            limiter: Limiter::new(),
            gain: 1.0,
            raw: vec![0.0; BLOCK_FRAMES * 2],
        })
    }

    #[cfg(any(target_os = "linux", test))]
    pub(crate) fn total_frames(&self) -> u64 {
        self.total_frames
    }

    pub(crate) fn next_block(&mut self, out: &mut Vec<f32>) -> Result<usize, MediaError> {
        let frames = (self.total_frames - self.emitted).min(BLOCK_FRAMES as u64) as usize;
        out.clear();
        if frames == 0 {
            return Ok(0);
        }
        while self.limiter.ready() < frames {
            self.mix_raw()?;
        }
        self.limiter.pop(frames, out);
        if self.gain != 1.0 {
            out.iter_mut().for_each(|sample| *sample *= self.gain);
        }
        self.emitted += frames as u64;
        Ok(frames)
    }

    fn mix_raw(&mut self) -> Result<(), MediaError> {
        let start = self.next_frame;
        let end = start + BLOCK_FRAMES as u64;
        self.raw.fill(0.0);
        let mixed_end = end.min(self.total_frames);
        if mixed_end > start {
            for clip in &mut self.clips {
                clip.mix_into(start, mixed_end, &mut self.raw)?;
            }
        }
        for frame in self.raw.as_chunks::<2>().0 {
            self.limiter.push(*frame);
        }
        self.next_frame = end;
        Ok(())
    }
}

#[cfg(any(target_os = "linux", target_os = "windows", test))]
pub(crate) fn to_i16(sample: f32) -> i16 {
    (sample * 32767.0).round() as i16
}

fn clip_filters(clip: &AudioInput) -> Vec<StereoBiquad> {
    let rate = f64::from(MIX_RATE);
    let highpass = clip.highpass_hz.map(|cutoff| Coefficients::highpass(cutoff, rate));
    let lowpass = clip.lowpass_hz.map(|cutoff| Coefficients::lowpass(cutoff, rate));
    highpass.into_iter().chain(lowpass).map(StereoBiquad::new).collect()
}

fn frames_at(seconds: f64) -> u64 {
    (seconds * f64::from(MIX_RATE)).round() as u64
}

enum State {
    Waiting(Option<Source>),
    Playing(Source),
    Done,
}

struct Envelope {
    points: Vec<(f64, f64)>,
    cursor: usize,
}

impl Envelope {
    fn gain_at(&mut self, seconds: f64) -> f64 {
        let points = &self.points;
        if points.is_empty() {
            return 1.0;
        }
        if seconds < points[self.cursor].0 {
            self.cursor = 0;
        }
        while self.cursor + 1 < points.len() && points[self.cursor + 1].0 <= seconds {
            self.cursor += 1;
        }
        let (time, gain) = points[self.cursor];
        match points.get(self.cursor + 1) {
            Some(&(next_time, next_gain)) => gain + (next_gain - gain) * (seconds - time) / (next_time - time),
            None => gain,
        }
    }
}

struct Clip {
    path: PathBuf,
    stream: usize,
    start: u64,
    first: u64,
    end: Option<u64>,
    fade_in: bool,
    fade_end: u64,
    looped: bool,
    offset: u64,
    volume: f32,
    pan: [f32; 2],
    envelope: Envelope,
    repeat_curve: bool,
    ducker: Option<Ducker>,
    pass: u64,
    pass_len: Option<u64>,
    source_span: Option<u64>,
    consumed: u64,
    stretch: Option<Stretch>,
    recording: Option<Vec<[f32; 2]>>,
    replay: Option<Vec<[f32; 2]>>,
    filters: Vec<StereoBiquad>,
    state: State,
}

impl Clip {
    fn mix_into(&mut self, block_start: u64, block_end: u64, out: &mut [f32]) -> Result<(), MediaError> {
        if matches!(self.state, State::Done) || self.start >= block_end {
            return Ok(());
        }
        let stop = self.end.unwrap_or(u64::MAX);
        if stop <= block_start {
            self.state = State::Done;
            return Ok(());
        }
        if matches!(self.state, State::Waiting(_)) {
            if let State::Waiting(Some(source)) = std::mem::replace(&mut self.state, State::Done) {
                self.state = State::Playing(source);
                self.consumed = 0;
                if let Some(stretch) = &mut self.stretch {
                    stretch.reset();
                }
            } else {
                self.reopen()?;
            }
            self.skip_offset()?;
        }
        let (from, to) = (self.start.max(block_start), block_end.min(stop));
        if from >= to {
            if to == stop {
                self.state = State::Done;
            }
            return Ok(());
        }
        let inv_rate = 1.0 / f64::from(MIX_RATE);
        let duck_block = match &self.ducker {
            Some(ducker) => ducker.block_state(from as f64 * inv_rate, (to - 1) as f64 * inv_rate),
            None => BlockDuck::Constant(1.0),
        };
        let no_declick = (!self.fade_in || from - self.start >= DECLICK_FRAMES)
            && self.fade_end.saturating_sub(to) >= DECLICK_FRAMES;
        let mut exhausted = false;
        if self.filters.is_empty()
            && no_declick
            && self.envelope.points.is_empty()
            && let BlockDuck::Constant(duck_gain) = duck_block
        {
            let gain = self.volume * duck_gain as f32;
            let gain_l = gain * self.pan[0];
            let gain_r = gain * self.pan[1];
            let mut offset = (from - block_start) as usize * 2;
            for _ in from..to {
                let Some([left, right]) = self.next_frame()? else {
                    exhausted = true;
                    break;
                };
                out[offset] += left * gain_l;
                out[offset + 1] += right * gain_r;
                offset += 2;
            }
        } else {
            let mut offset = (from - block_start) as usize * 2;
            for timeline in from..to {
                let Some([left, right]) = self.next_frame()? else {
                    exhausted = true;
                    break;
                };
                let [left, right] = if self.filters.is_empty() {
                    [left, right]
                } else {
                    let input = [f64::from(left), f64::from(right)];
                    self.filters
                        .iter_mut()
                        .fold(input, |frame, filter| filter.process(frame))
                        .map(|sample| sample as f32)
                };
                let mut gain = if no_declick { self.volume } else { self.volume * self.declick(timeline) };
                if !self.envelope.points.is_empty() {
                    let frames = if self.repeat_curve { self.pass.saturating_sub(1) } else { timeline - self.start };
                    gain *= self.envelope.gain_at(frames as f64 / f64::from(MIX_RATE)) as f32;
                }
                match duck_block {
                    BlockDuck::Constant(duck_gain) => {
                        if duck_gain != 1.0 {
                            gain *= duck_gain as f32;
                        }
                    }
                    BlockDuck::Varying { first, last } => {
                        if let Some(ducker) = &self.ducker {
                            gain *= ducker.gain_in_range(first, last, timeline as f64 / f64::from(MIX_RATE)) as f32;
                        }
                    }
                }
                out[offset] += left * (gain * self.pan[0]);
                out[offset + 1] += right * (gain * self.pan[1]);
                offset += 2;
            }
        }
        if exhausted || to == stop {
            self.state = State::Done;
        }
        Ok(())
    }

    fn declick(&self, timeline: u64) -> f32 {
        declick(timeline - self.start, self.fade_in, self.fade_end.saturating_sub(timeline + 1))
    }

    fn reopen(&mut self) -> Result<(), MediaError> {
        self.state = State::Playing(Source::open(&self.path, self.stream)?);
        self.consumed = 0;
        if let Some(stretch) = &mut self.stretch {
            stretch.reset();
        }
        Ok(())
    }

    fn skip_offset(&mut self) -> Result<(), MediaError> {
        let mut remaining = self.offset;
        while remaining > 0 {
            if let Some(len) = self.pass_len {
                if len == 0 {
                    return Ok(());
                }
                remaining %= len;
            }
            if remaining == 0 || self.next_frame()?.is_none() {
                return Ok(());
            }
            remaining -= 1;
        }
        Ok(())
    }

    fn end_pass(&mut self) -> Result<(), MediaError> {
        self.pass = 0;
        match self.recording.take() {
            Some(recorded) => self.replay = Some(recorded),
            None if self.replay.is_none() => self.reopen()?,
            None => {}
        }
        Ok(())
    }

    fn next_frame(&mut self) -> Result<Option<[f32; 2]>, MediaError> {
        loop {
            if self.looped && self.pass_len.is_some_and(|len| self.pass >= len) {
                self.end_pass()?;
            }
            if let Some(replay) = &self.replay {
                let frame = replay.get(self.pass as usize).copied();
                if frame.is_some() {
                    self.pass += 1;
                }
                return Ok(frame);
            }
            let State::Playing(source) = &mut self.state else {
                return Ok(None);
            };
            let produced = match &mut self.stretch {
                None => source.frame(self.first + self.pass)?,
                Some(stretch) => {
                    let (first, limit, consumed) = (self.first, self.source_span, &mut self.consumed);
                    stretch.next(&mut || {
                        if limit.is_some_and(|limit| *consumed >= limit) {
                            return Ok(None);
                        }
                        let frame = source.frame(first + *consumed)?;
                        if frame.is_some() {
                            *consumed += 1;
                        }
                        Ok(frame)
                    })?
                }
            };
            match produced {
                Some(frame) => {
                    self.pass += 1;
                    let full = self.recording.as_mut().is_some_and(|recorded| {
                        recorded.push(frame);
                        recorded.len() > REPLAY_FRAMES
                    });
                    if full {
                        self.recording = None;
                    }
                    return Ok(Some(frame));
                }
                None if self.looped && self.pass > 0 => {
                    self.pass_len = Some(self.pass);
                    self.end_pass()?;
                }
                None => return Ok(None),
            }
        }
    }
}

enum Source {
    Symphonia(Box<FileSource>),
    #[cfg(target_os = "macos")]
    Apple(Box<PcmReader>),
}

impl Source {
    fn open(path: &Path, stream: usize) -> Result<Self, MediaError> {
        let source = FileSource::open(path, stream);
        #[cfg(target_os = "macos")]
        if let Some(apple) =
            apple_instead(path, stream, source.as_ref().ok().map(|source| (source.packets.aac, source.rate)))
        {
            return Ok(Self::Apple(Box::new(apple)));
        }
        source.map(|source| Self::Symphonia(Box::new(source)))
    }

    fn frame(&mut self, index: u64) -> Result<Option<[f32; 2]>, MediaError> {
        match self {
            Self::Symphonia(source) => source.frame(index),
            #[cfg(target_os = "macos")]
            Self::Apple(source) => source.frame(index),
        }
    }

    fn is_mono(&self) -> bool {
        match self {
            Self::Symphonia(source) => source.packets.format.is_some_and(|(_, channels)| channels.count() == 1),
            #[cfg(target_os = "macos")]
            Self::Apple(source) => source.mono,
        }
    }

    fn seconds(&self) -> Option<f64> {
        match self {
            Self::Symphonia(source) => source.packets.seconds(),
            #[cfg(target_os = "macos")]
            Self::Apple(source) => source.seconds,
        }
    }
}

pub(crate) fn decode_whole(path: &Path, stream: usize) -> Result<(Vec<[f64; 2]>, bool), MediaError> {
    decode_capped(path, stream, u64::from(MAX_DECODE_SECONDS) * u64::from(MIX_RATE))
}

pub(crate) fn decode_capped(path: &Path, stream: usize, cap: u64) -> Result<(Vec<[f64; 2]>, bool), MediaError> {
    let decoded = match decode_source(path, stream, cap) {
        Err(error) if error.code() != crate::code::IO && ffmpeg_installed() => {
            decode_through_ffmpeg(path, stream, cap).map_err(|_| error)?
        }
        read => read?,
    };
    decoded.ok_or_else(|| {
        audio_failure(path, &format!("is longer than {MAX_DECODE_SECONDS} seconds, too long for sound effects"))
    })
}

type Decoded = Option<(Vec<[f64; 2]>, bool)>;

fn decode_through_ffmpeg(path: &Path, stream: usize, cap: u64) -> Result<Decoded, MediaError> {
    let dir = tempfile::tempdir().map_err(|error| MediaError::io("make a temporary folder", error))?;
    let wav = dir.path().join("decoded.wav");
    let map = format!("0:a:{stream}");
    let mut args: Vec<OsString> = vec!["-i".into(), path.into(), "-map".into(), map.into()];
    args.extend(["-c:a", "pcm_f32le", "-ar", "48000"].map(OsString::from));
    args.push(wav.clone().into_os_string());
    read_ffmpeg(args, &DecoderKill::default(), |_| true)?;
    decode_source(&wav, 0, cap)
}

fn decode_source(path: &Path, stream: usize, cap: u64) -> Result<Decoded, MediaError> {
    let mut source = Source::open(path, stream)?;
    let mono = source.is_mono();
    let gain = if mono { std::f64::consts::SQRT_2 } else { 1.0 };
    let mut frames = match source.seconds() {
        Some(seconds) if seconds.is_finite() && seconds > 0.0 => {
            Vec::with_capacity(frames_at(seconds).min(cap) as usize)
        }
        _ => Vec::new(),
    };
    while let Some(frame) = source.frame(frames.len() as u64)? {
        if frames.len() as u64 == cap {
            return Ok(None);
        }
        frames.push(frame.map(|sample| f64::from(sample) * gain));
    }
    Ok(Some((frames, mono)))
}

struct FileSource {
    packets: PacketDecoder,
    mix: Vec<(f32, f32)>,
    window: Vec<[f32; 2]>,
    head: usize,
    window_start: u64,
    decoded: u64,
    ended: bool,
    kernel: Option<Arc<Kernel>>,
    rate: u32,
    keep_from: u64,
}

impl FileSource {
    fn open(path: &Path, stream: usize) -> Result<Self, MediaError> {
        let mut source = Self {
            packets: PacketDecoder::open(path, stream)?,
            mix: Vec::new(),
            window: Vec::new(),
            head: 0,
            window_start: 0,
            decoded: 0,
            ended: false,
            kernel: None,
            rate: 0,
            keep_from: 0,
        };
        // why: a container does not always state the rate and layout; the first decoded buffer does.
        source.decode_packet()?;
        if let Some((rate, _)) = source.packets.format {
            source.rate = rate;
            source.kernel = (rate != MIX_RATE).then(|| cached_kernel(rate));
        }
        Ok(source)
    }

    fn frame(&mut self, index: u64) -> Result<Option<[f32; 2]>, MediaError> {
        if self.packets.format.is_none() {
            return Ok(None);
        }
        let Some(kernel) = self.kernel.as_ref() else {
            self.keep_from = index;
            self.ensure(index)?;
            if index >= self.decoded {
                return Ok(None);
            }
            let frame = self.frame_at(index as i64);
            self.forget_before(index);
            return Ok(Some(frame));
        };
        let half = kernel.half;
        let position = u128::from(index) * u128::from(self.rate);
        let mix_rate = u128::from(MIX_RATE);
        let whole = (position / mix_rate) as u64;
        let scaled = (position % mix_rate) * PHASES as u128;
        let phase = (scaled / mix_rate) as usize;
        let blend = (scaled % mix_rate) as f32 / MIX_RATE as f32;
        self.keep_from = (whole + 1).saturating_sub(half);
        self.ensure(whole + half)?;
        if self.ended && whole >= self.decoded {
            return Ok(None);
        }
        let Some(kernel) = self.kernel.as_ref() else {
            return Ok(None);
        };
        let (low, high) = (kernel.row(phase), kernel.row(phase + 1));
        let mut out = [0.0f32; 2];
        let first_source = whole as i64 - (half as i64 - 1);
        let last_source = first_source + low.len() as i64;
        if first_source >= self.window_start as i64 && last_source <= self.decoded as i64 {
            let base = self.head + (first_source as u64 - self.window_start) as usize;
            let frames = &self.window[base..base + low.len()];
            for ((&weight_low, &weight_high), &[left, right]) in low.iter().zip(high).zip(frames) {
                let weight = weight_low + (weight_high - weight_low) * blend;
                out[0] += weight * left;
                out[1] += weight * right;
            }
        } else {
            for (tap, (&weight_low, &weight_high)) in low.iter().zip(high).enumerate() {
                let weight = weight_low + (weight_high - weight_low) * blend;
                let source = first_source + tap as i64;
                let [left, right] = self.frame_at(source);
                out[0] += weight * left;
                out[1] += weight * right;
            }
        }
        self.forget_before((whole + 1).saturating_sub(half));
        Ok(Some(out))
    }

    fn ensure(&mut self, upto: u64) -> Result<(), MediaError> {
        while !self.ended && self.decoded <= upto {
            self.decode_packet()?;
        }
        Ok(())
    }

    fn frame_at(&self, index: i64) -> [f32; 2] {
        match u64::try_from(index) {
            Ok(index) if (self.window_start..self.decoded).contains(&index) => {
                self.window[self.head + (index - self.window_start) as usize]
            }
            _ => [0.0; 2],
        }
    }

    fn forget_before(&mut self, index: u64) {
        let target = index.min(self.decoded);
        if target > self.window_start {
            self.head += (target - self.window_start) as usize;
            self.window_start = target;
        }
        if self.head > COMPACT_AT && self.head * 2 > self.window.len() {
            self.window.drain(..self.head);
            self.head = 0;
        }
    }

    fn decode_packet(&mut self) -> Result<(), MediaError> {
        let packet = self.packets.next()?;
        if self.mix.is_empty()
            && let Some((_, channels)) = self.packets.format
        {
            self.mix = downmix_weights(channels)
                .ok_or_else(|| audio_failure(self.packets.path(), "the channel layout cannot be mixed to stereo"))?;
        }
        match packet {
            Packet::End => self.ended = true,
            Packet::Silence(frames) => self.window.resize(self.window.len() + frames as usize, [0.0; 2]),
            Packet::Samples(range) => {
                let channels = self.mix.len();
                let frames = self.packets.samples(range).chunks_exact(channels);
                self.window.reserve(frames.len());
                if channels == 2 && self.mix == [(1.0, 0.0), (0.0, 1.0)] {
                    self.window.extend(frames.map(|frame| [frame[0], frame[1]]));
                } else if channels == 1 {
                    let (weight_left, weight_right) = self.mix[0];
                    self.window.extend(frames.map(|frame| [frame[0] * weight_left, frame[0] * weight_right]));
                } else {
                    self.window.extend(frames.map(|frame| {
                        let (mut left, mut right) = (0.0f32, 0.0f32);
                        for (sample, (weight_left, weight_right)) in frame.iter().zip(&self.mix) {
                            left += sample * weight_left;
                            right += sample * weight_right;
                        }
                        [left, right]
                    }));
                }
            }
        }
        self.decoded = self.window_start + (self.window.len() - self.head) as u64;
        self.forget_before(self.keep_from);
        Ok(())
    }
}

fn downmix_weights(channels: Channels) -> Option<Vec<(f32, f32)>> {
    match channels.count() {
        1 => return Some(vec![(SQRT_HALF, SQRT_HALF)]),
        2 => return Some(vec![(1.0, 0.0), (0.0, 1.0)]),
        _ => {}
    }
    if !channels.contains(Channels::FRONT_LEFT) || !channels.contains(Channels::FRONT_RIGHT) {
        return None;
    }
    Some(
        channels
            .iter()
            .map(|channel| {
                if channel.contains(Channels::FRONT_LEFT) {
                    (1.0, 0.0)
                } else if channel.contains(Channels::FRONT_RIGHT) {
                    (0.0, 1.0)
                } else if channel.contains(Channels::FRONT_CENTRE) {
                    (SQRT_HALF, SQRT_HALF)
                } else if channel.contains(Channels::REAR_LEFT) || channel.contains(Channels::SIDE_LEFT) {
                    (SQRT_HALF, 0.0)
                } else if channel.contains(Channels::REAR_RIGHT) || channel.contains(Channels::SIDE_RIGHT) {
                    (0.0, SQRT_HALF)
                } else if channel.contains(Channels::REAR_CENTRE) {
                    (0.5, 0.5)
                } else {
                    (0.0, 0.0)
                }
            })
            .collect(),
    )
}

fn cached_kernel(rate: u32) -> Arc<Kernel> {
    static KERNELS: OnceLock<Mutex<HashMap<u32, Arc<Kernel>>>> = OnceLock::new();
    let cache = KERNELS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut map = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    Arc::clone(map.entry(rate).or_insert_with(|| Arc::new(Kernel::new(rate))))
}

struct Kernel {
    half: u64,
    taps: usize,
    table: Vec<f32>,
}

impl Kernel {
    fn new(rate: u32) -> Self {
        let ratio = (f64::from(MIX_RATE) / f64::from(rate)).min(1.0);
        let cutoff = PASSBAND * ratio;
        let half = (KERNEL_HALF_WIDTH / ratio).ceil() as usize;
        let taps = 2 * half;
        let norm = bessel_i0(KAISER_BETA);
        let mut table = Vec::with_capacity((PHASES + 1) * taps);
        for phase in 0..=PHASES {
            let fraction = phase as f64 / PHASES as f64;
            let row: Vec<f64> = (0..taps)
                .map(|tap| {
                    let distance = (tap as f64 - (half as f64 - 1.0)) - fraction;
                    if distance.abs() >= half as f64 {
                        return 0.0;
                    }
                    let x = distance / half as f64;
                    let window = bessel_i0(KAISER_BETA * (1.0 - x * x).max(0.0).sqrt()) / norm;
                    cutoff * sinc(cutoff * distance) * window
                })
                .collect();
            let sum: f64 = row.iter().sum();
            table.extend(row.iter().map(|weight| (weight / sum) as f32));
        }
        Self { half: half as u64, taps, table }
    }

    fn row(&self, phase: usize) -> &[f32] {
        &self.table[phase * self.taps..(phase + 1) * self.taps]
    }
}

fn sinc(x: f64) -> f64 {
    if x == 0.0 { 1.0 } else { (PI * x).sin() / (PI * x) }
}

fn bessel_i0(x: f64) -> f64 {
    let quarter_square = x * x / 4.0;
    let mut sum = 1.0;
    let mut term = 1.0;
    for k in 1..=60 {
        term *= quarter_square / f64::from(k * k);
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::code;
    use std::process::{Command, Stdio};

    const MONO: f32 = SQRT_HALF;

    pub(crate) fn write_wav(path: &Path, rate: u32, channels: u16, samples: &[i16]) {
        let data_len = (samples.len() * 2) as u32;
        let mut bytes = Vec::with_capacity(44 + samples.len() * 2);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&channels.to_le_bytes());
        bytes.extend_from_slice(&rate.to_le_bytes());
        bytes.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
        bytes.extend_from_slice(&(channels * 2).to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        std::fs::write(path, bytes).unwrap();
    }

    pub(crate) fn sine_wav(path: &Path, rate: u32, frequency: f64, amplitude: f64, seconds: f64) {
        let samples: Vec<i16> = (0..(f64::from(rate) * seconds) as usize)
            .map(|index| {
                let value = amplitude * (2.0 * PI * frequency * index as f64 / f64::from(rate)).sin();
                (value * 32_768.0).round() as i16
            })
            .collect();
        write_wav(path, rate, 1, &samples);
    }

    fn mix_all(clips: &[AudioInput], duration_s: f64) -> Vec<f32> {
        let mut mixer = Mixer::new(clips, duration_s).unwrap();
        let (mut all, mut block) = (Vec::new(), Vec::new());
        loop {
            let frames = mixer.next_block(&mut block).unwrap();
            if frames == 0 {
                return all;
            }
            all.extend_from_slice(&block);
        }
    }

    fn amplitude_at(mixed: &[f32], frequency: f64) -> f64 {
        let (mut cos_sum, mut sin_sum) = (0.0f64, 0.0f64);
        for (index, frame) in mixed.as_chunks::<2>().0.iter().enumerate() {
            let phase = 2.0 * PI * frequency * index as f64 / f64::from(MIX_RATE);
            cos_sum += f64::from(frame[0]) * phase.cos();
            sin_sum += f64::from(frame[0]) * phase.sin();
        }
        2.0 * (cos_sum * cos_sum + sin_sum * sin_sum).sqrt() / (mixed.len() / 2) as f64
    }

    fn clip(path: &Path) -> AudioInput {
        AudioInput::new(path)
    }

    fn ffmpeg_decode(path: &Path) -> Option<Vec<f32>> {
        let output = Command::new(crate::ffmpeg_binary())
            .args(["-hide_banner", "-loglevel", "error", "-i"])
            .arg(path)
            .args(["-map", "0:a:0", "-f", "f32le", "-ac", "2", "-ar", "48000", "-"])
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        Some(output.stdout.as_chunks::<4>().0.iter().map(|bytes| f32::from_le_bytes(*bytes)).collect())
    }

    fn onset(stereo: &[f32]) -> Option<usize> {
        let peak = stereo.iter().fold(0.0f32, |peak, sample| peak.max(sample.abs()));
        if peak == 0.0 {
            return None;
        }
        stereo.as_chunks::<2>().0.iter().position(|frame| frame[0].abs() > 0.1 * peak)
    }

    fn click_wav(path: &Path) {
        let mut samples = vec![0i16; 48_000 * 2];
        for frame in 24_000..24_096 {
            let value = 0.5 * (2.0 * PI * 4000.0 * (frame - 24_000) as f64 / 48_000.0).sin();
            samples[frame * 2] = (value * 32_768.0).round() as i16;
            samples[frame * 2 + 1] = samples[frame * 2];
        }
        write_wav(path, 48_000, 2, &samples);
    }

    fn ffmpeg_encode(input: &Path, output: &Path, args: &[&str]) -> bool {
        Command::new(crate::ffmpeg_binary())
            .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(input)
            .args(args)
            .arg(output)
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    #[test]
    fn silence_without_clips() {
        assert_eq!(Mixer::new(&[], 0.5).unwrap().total_frames(), 24_000);
        let mixed = mix_all(&[], 0.5);
        assert_eq!(mixed.len(), 48_000);
        assert!(mixed.iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn one_mono_clip_at_volume_half_is_three_decibels_down_on_both_sides() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("half.wav");
        write_wav(&path, 48_000, 1, &vec![16_384; 48_000]);
        let mut input = clip(&path);
        input.volume = 0.5;
        let mixed = mix_all(&[input], 1.0);
        let expected = 0.25 * MONO;
        assert!((mixed[0] - expected).abs() < 1e-6 && (mixed[1] - expected).abs() < 1e-6, "{:?}", &mixed[..4]);
        assert!((mixed[mixed.len() - 2 * 241] - expected).abs() < 1e-6);
        assert_eq!(mixed[mixed.len() - 1], 0.0, "a clip cut by the end of the mix fades out");
    }

    #[test]
    fn stereo_keeps_its_channels_apart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stereo.wav");
        let samples: Vec<i16> = (0..48_000).flat_map(|_| [16_384i16, 8_192]).collect();
        write_wav(&path, 48_000, 2, &samples);
        let mixed = mix_all(&[clip(&path)], 1.0);
        assert!((mixed[0] - 0.5).abs() < 1e-6 && (mixed[1] - 0.25).abs() < 1e-6, "{:?}", &mixed[..2]);
    }

    #[test]
    fn a_clip_starts_at_its_exact_frame() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("late.wav");
        write_wav(&path, 48_000, 1, &vec![16_384; 48_000]);
        let mut input = clip(&path);
        input.start_s = 0.25;
        let mixed = mix_all(&[input], 1.0);
        assert_eq!(mixed[12_000 * 2 - 2], 0.0, "frame 11999 must be silent");
        assert_eq!(mixed[12_000 * 2 - 1], 0.0, "frame 11999 must be silent on the right too");
        assert!((mixed[12_000 * 2] - 0.5 * MONO).abs() < 1e-6, "frame 12000 starts the clip");
    }

    #[test]
    fn trims_are_applied_in_the_source_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ramp.wav");
        let samples: Vec<i16> = (0..48_000).map(|index| ((index % 1000) as i16 - 500) * 60).collect();
        write_wav(&path, 48_000, 1, &samples);
        let mut input = clip(&path);
        input.trim_start_s = 0.1;
        input.trim_end_s = Some(0.2);
        let mixed = mix_all(&[input], 0.3);
        assert_eq!(mixed.len(), 2 * 14_400);
        for frame in 240..4_800 - 241 {
            let expected = f32::from(samples[4_800 + frame]) / 32_768.0 * MONO;
            assert!((mixed[2 * frame] - expected).abs() < 1e-6, "frame {frame}");
        }
        assert!(mixed[2 * 4_800..].iter().all(|sample| *sample == 0.0), "the trimmed clip ends at 0.1 s");
    }

    #[test]
    fn overlapping_clips_sum() {
        let dir = tempfile::tempdir().unwrap();
        let (first, second) = (dir.path().join("a.wav"), dir.path().join("b.wav"));
        write_wav(&first, 48_000, 1, &vec![8_192; 48_000]);
        write_wav(&second, 48_000, 1, &vec![16_384; 48_000]);
        let mut late = clip(&second);
        late.start_s = 0.5;
        let mixed = mix_all(&[clip(&first), late], 1.0);
        assert!((mixed[2 * 100] - 0.25 * MONO).abs() < 1e-6);
        assert!((mixed[2 * 30_000] - 0.75 * MONO).abs() < 1e-6);
    }

    #[test]
    fn overlapping_loud_clips_are_limited_under_minus_one_dbfs_without_clipping() {
        let dir = tempfile::tempdir().unwrap();
        let (first, second) = (dir.path().join("a.wav"), dir.path().join("b.wav"));
        sine_wav(&first, 48_000, 440.0, 0.9, 1.0);
        sine_wav(&second, 48_000, 440.0, 0.9, 1.0);
        let mixed = mix_all(&[clip(&first), clip(&second)], 1.0);
        let ceiling = 10f32.powf(-1.0 / 20.0);
        let peak = mixed.iter().fold(0.0f32, |peak, sample| peak.max(sample.abs()));
        assert!(peak <= ceiling, "peak {peak}");
        assert!(peak > ceiling * 0.98, "the limiter holds the peak at the ceiling, got {peak}");
        let steady = &mixed[2 * 24_000..2 * 24_200];
        let rounded = steady.iter().filter(|sample| sample.abs() >= 0.9999).count();
        assert_eq!(rounded, 0);
    }

    #[test]
    fn the_limiter_adds_no_delay_and_leaves_a_quiet_mix_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("click.wav");
        let mut samples = vec![0i16; 48_000];
        samples[1_000] = 8_192;
        write_wav(&path, 48_000, 1, &samples);
        let mixed = mix_all(&[clip(&path)], 1.0);
        assert_eq!(impulses(&mixed), [1_000]);
        assert_eq!(mixed[2_000], 0.25 * MONO);
    }

    #[test]
    fn a_trimmed_clip_fades_in_and_out_over_five_milliseconds() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("level.wav");
        write_wav(&path, 48_000, 1, &vec![16_384; 48_000]);
        let mut input = clip(&path);
        input.trim_start_s = 0.1;
        input.trim_end_s = Some(0.6);
        let mixed = mix_all(&[input], 1.0);
        let level = 0.5 * MONO;
        assert_eq!(mixed[0], 0.0, "the first trimmed sample is silent");
        assert!((mixed[2 * 120] - level * 0.5).abs() < 1e-6, "{}", mixed[2 * 120]);
        assert!((mixed[2 * 240] - level).abs() < 1e-6, "{}", mixed[2 * 240]);
        assert!((mixed[2 * (24_000 - 241)] - level).abs() < 1e-6);
        assert!(mixed[2 * (24_000 - 1)].abs() < 1e-6, "the last sample before the trim end is silent");
        let untrimmed = mix_all(&[clip(&path)], 0.5);
        assert!((untrimmed[0] - level).abs() < 1e-6, "a clip that starts at its source start does not fade in");
    }

    #[test]
    fn a_clip_longer_than_the_video_is_cut() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("long.wav");
        write_wav(&path, 48_000, 1, &vec![16_384; 3 * 48_000]);
        let mixed = mix_all(&[clip(&path)], 1.0);
        assert_eq!(mixed.len(), 2 * 48_000);
    }

    #[test]
    fn a_44_1_khz_sine_comes_out_as_a_48_khz_sine() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sine44k.wav");
        let amplitude = 0.5f64;
        sine_wav(&path, 44_100, 1000.0, amplitude, 1.0);
        let mixed = mix_all(&[clip(&path)], 1.0);
        let level = amplitude_at(&mixed, 1000.0);
        let expected = amplitude * f64::from(MONO);
        assert!((level - expected).abs() / expected < 0.01, "level {level}");
        let peak = (0..48).max_by(|a, b| mixed[2 * a].total_cmp(&mixed[2 * b])).unwrap();
        assert_eq!(peak, 12);
        for frame in 100..47_700 {
            let ideal = expected * (2.0 * PI * 1000.0 * frame as f64 / 48_000.0).sin();
            assert!((f64::from(mixed[2 * frame]) - ideal).abs() < 0.01 * expected, "frame {frame}");
        }
    }

    #[test]
    fn a_96_khz_tone_keeps_its_level() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sine96k.wav");
        sine_wav(&path, 96_000, 1000.0, 0.5, 1.0);
        let mixed = mix_all(&[clip(&path)], 1.0);
        let level = amplitude_at(&mixed, 1000.0);
        let expected = 0.5 * f64::from(MONO);
        assert!((level - expected).abs() / expected < 0.01, "level {level}");
    }

    #[test]
    fn a_tone_above_the_output_nyquist_is_filtered_not_aliased() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tone30k.wav");
        sine_wav(&path, 96_000, 30_000.0, 0.5, 1.0);
        let mixed = mix_all(&[clip(&path)], 1.0);
        let alias = amplitude_at(&mixed, 18_000.0);
        assert!(alias < 0.5 * f64::from(MONO) * 1e-3, "alias level {alias}");
    }

    #[test]
    fn surround_downmix_uses_the_fixed_gains_without_normalising() {
        let channels = Channels::FRONT_LEFT
            | Channels::FRONT_RIGHT
            | Channels::FRONT_CENTRE
            | Channels::LFE1
            | Channels::REAR_LEFT
            | Channels::REAR_RIGHT;
        let weights = downmix_weights(channels).unwrap();
        assert_eq!(weights[0], (1.0, 0.0));
        assert_eq!(weights[1], (0.0, 1.0));
        assert!((weights[2].0 - MONO).abs() < 1e-6 && (weights[2].1 - MONO).abs() < 1e-6, "centre");
        assert_eq!(weights[3], (0.0, 0.0), "LFE is dropped");
        assert_eq!(
            downmix_weights(Channels::FRONT_LEFT | Channels::FRONT_RIGHT | Channels::REAR_CENTRE).unwrap()[2],
            (0.5, 0.5)
        );
        assert!((weights[4].0 - MONO).abs() < 1e-6 && weights[4].1 == 0.0, "rear left");
        assert!(weights[5].0 == 0.0 && (weights[5].1 - MONO).abs() < 1e-6, "rear right");
        assert!(downmix_weights(Channels::FRONT_CENTRE | Channels::LFE1 | Channels::REAR_LEFT).is_none());
    }

    #[test]
    fn two_renders_of_one_mix_are_equal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tone.wav");
        sine_wav(&path, 44_100, 440.0, 0.3, 1.0);
        let mut late = clip(&path);
        late.start_s = 0.2;
        let first = mix_all(&[late.clone()], 1.5);
        let second = mix_all(&[late], 1.5);
        assert_eq!(first, second);
    }

    #[test]
    fn a_missing_file_is_an_io_error_with_the_path() {
        let error = Mixer::new(&[AudioInput::new("/nonexistent/nsh-media/missing.wav")], 1.0).err().unwrap();
        assert_eq!(error.code(), code::IO);
        assert!(error.to_string().contains("missing.wav"), "{error}");
    }

    #[test]
    fn a_file_that_is_not_audio_is_an_audio_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.wav");
        std::fs::write(&path, "This is a text file, not audio. ".repeat(64)).unwrap();
        let error = Mixer::new(&[clip(&path)], 1.0).err().unwrap();
        assert_eq!(error.code(), code::AUDIO);
        assert!(error.to_string().contains("notes.wav"), "{error}");
    }

    #[test]
    fn ffmpeg_made_mp3_and_m4a_click_matches_ffmpeg() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("click.wav");
        click_wav(&wav);
        let encodings: [(&str, &[&str]); 2] =
            [("click.mp3", &["-c:a", "libmp3lame", "-b:a", "192k"]), ("click.m4a", &["-c:a", "aac", "-b:a", "192k"])];
        for (name, args) in encodings {
            let encoded = dir.path().join(name);
            if !ffmpeg_encode(&wav, &encoded, args) {
                eprintln!("note: skipping {name}: this ffmpeg cannot encode it");
                continue;
            }
            let Some(theirs) = ffmpeg_decode(&encoded) else {
                eprintln!("note: skipping {name}: ffmpeg cannot decode it");
                continue;
            };
            let ours = mix_all(&[clip(&encoded)], 1.0);
            assert_eq!(ours.len(), 2 * 48_000, "{name}: the mix has the video's length");
            // why: some ffmpeg releases keep the padding of an AAC file's last packet, which holds 1024 frames.
            let extra_frames = theirs.len() as i64 / 2 - 48_000;
            assert!((-2..=1024).contains(&extra_frames), "{name}: ffmpeg decoded {extra_frames} frames beyond 48000");
            let (ours_at, theirs_at) = (onset(&ours).unwrap(), onset(&theirs).unwrap());
            assert!(ours_at.abs_diff(theirs_at) <= 2, "{name}: the click starts at {ours_at}, ffmpeg has {theirs_at}");
        }
    }

    #[test]
    fn a_video_first_mp4_mixes_its_audio() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("click.wav");
        click_wav(&wav);
        let output = dir.path().join("video_first.mp4");
        let made = Command::new(crate::ffmpeg_binary())
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=64x64:rate=25:duration=1",
                "-i",
            ])
            .arg(&wav)
            .args(["-c:v", "mpeg4", "-c:a", "aac", "-shortest"])
            .arg(&output)
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !made {
            eprintln!("note: skipping a_video_first_mp4_mixes_its_audio: this ffmpeg cannot write the file");
            return;
        }
        let ours = mix_all(&[clip(&output)], 1.0);
        let theirs = ffmpeg_decode(&output).unwrap();
        assert_eq!(ours.len(), 2 * 48_000);
        let (ours_at, theirs_at) = (onset(&ours).unwrap(), onset(&theirs).unwrap());
        assert!(ours_at.abs_diff(theirs_at) <= 2, "the click starts at {ours_at}, ffmpeg has {theirs_at}");
    }

    #[test]
    fn an_envelope_ramps_the_gain_between_its_points() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("level.wav");
        write_wav(&path, 48_000, 1, &vec![16_384; 48_000]);
        let mut input = clip(&path);
        input.envelope = vec![(0.0, 0.0), (1.0, 1.0)];
        let mixed = mix_all(&[input], 1.0);
        assert_eq!(mixed[0], 0.0, "an envelope that starts at 0 is silent from the first sample");
        for (frame, gain) in [(12_000, 0.25), (24_000, 0.5), (36_000, 0.75)] {
            let expected = 0.5 * gain * MONO;
            assert!((mixed[2 * frame] - expected).abs() < 1e-6, "frame {frame}: {}", mixed[2 * frame]);
        }
    }

    #[test]
    fn an_envelope_holds_its_last_gain_after_the_last_point() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("level.wav");
        write_wav(&path, 48_000, 1, &vec![16_384; 48_000]);
        let mut input = clip(&path);
        input.envelope = vec![(0.0, 1.0), (0.5, 0.5)];
        let mixed = mix_all(&[input], 1.0);
        assert!((mixed[2 * 47_000] - 0.5 * 0.5 * MONO).abs() < 1e-6, "{}", mixed[2 * 47_000]);
    }

    #[test]
    fn a_hard_left_pan_silences_the_right_channel_and_lifts_the_left() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tone.wav");
        sine_wav(&path, MIX_RATE, 440.0, 0.5, 0.5);
        let peak = |samples: &[f32]| samples.iter().fold(0.0f32, |peak, sample| peak.max(sample.abs()));
        let centre = mix_all(&[clip(&path)], 0.5);
        let mut panned = clip(&path);
        panned.pan = -1.0;
        let mixed = mix_all(&[panned], 0.5);
        let left: Vec<f32> = mixed.iter().step_by(2).copied().collect();
        let right: Vec<f32> = mixed.iter().skip(1).step_by(2).copied().collect();
        assert_eq!(peak(&right), 0.0);
        assert!(peak(&left) > peak(&centre) * 1.3, "{} {}", peak(&left), peak(&centre));
    }

    #[test]
    fn a_panned_stereo_clip_attenuates_the_far_side_and_never_lifts_the_near_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stereo.wav");
        let samples: Vec<i16> = (0..24_000).flat_map(|_| [16_384i16, 16_384]).collect();
        write_wav(&path, 48_000, 2, &samples);
        let mut hard_left = clip(&path);
        hard_left.pan = -1.0;
        let mixed = mix_all(&[hard_left], 0.5);
        assert_eq!((mixed[2_000], mixed[2_001]), (0.5, 0.0));
        let mut half_right = clip(&path);
        half_right.pan = 0.5;
        let mixed = mix_all(&[half_right], 0.5);
        let far = 0.5 * (std::f32::consts::FRAC_PI_4).cos();
        assert!((mixed[2_000] - far).abs() < 1e-6 && mixed[2_001] == 0.5, "{:?}", &mixed[2_000..2_002]);
    }

    fn zero_crossings(left: &[f32]) -> usize {
        left.windows(2).filter(|pair| (pair[0] < 0.0) != (pair[1] < 0.0)).count()
    }

    fn left_of(mixed: &[f32]) -> Vec<f32> {
        mixed.iter().step_by(2).copied().collect()
    }

    fn audible_frames(left: &[f32]) -> usize {
        left.iter().rposition(|sample| sample.abs() > 1e-3).map_or(0, |last| last + 1)
    }

    #[test]
    fn a_rate_of_four_plays_four_times_shorter_at_the_same_pitch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tone.wav");
        sine_wav(&path, MIX_RATE, 440.0, 0.5, 1.0);
        let mut fast = clip(&path);
        fast.playback_rate = 4.0;
        let left = left_of(&mix_all(&[fast], 1.0));
        let length = audible_frames(&left);
        assert!((length as f64 - 12_000.0).abs() < 1_200.0, "a quarter of the second: {length}");
        let crossings = zero_crossings(&left[1_000..9_000]) as f64;
        assert!((crossings - 2.0 * 440.0 / 6.0).abs() < 8.0, "the pitch stays at 440 Hz: {crossings}");
    }

    #[test]
    fn tape_speed_halves_the_pitch_and_doubles_the_length() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tone.wav");
        sine_wav(&path, MIX_RATE, 440.0, 0.5, 0.5);
        let mut slow = clip(&path);
        slow.playback_rate = 0.5;
        slow.preserve_pitch = false;
        let left = left_of(&mix_all(&[slow], 1.5));
        let length = audible_frames(&left);
        assert!((length as f64 - 48_000.0).abs() < 480.0, "a second of sound: {length}");
        let crossings = zero_crossings(&left[4_800..43_200]) as f64;
        assert!((crossings - 2.0 * 220.0 * 0.8).abs() < 4.0, "an octave down: {crossings}");
    }

    #[test]
    fn a_repeating_loop_curve_restarts_the_envelope_every_pass() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("level.wav");
        write_wav(&path, 48_000, 1, &vec![16_384; 48_000]);
        let looped = |curve: LoopCurve| {
            let mut input = clip(&path);
            input.trim_end_s = Some(0.25);
            input.looped = true;
            input.loop_length_s = Some(1.0);
            input.envelope = vec![(0.0, 0.0), (0.25, 1.0)];
            input.loop_curve = curve;
            mix_all(&[input], 1.0)
        };
        let level = 0.5 * MONO;
        let repeat = looped(LoopCurve::Repeat);
        assert!((repeat[2 * 6_000] - level * 0.5).abs() < 1e-4, "{}", repeat[2 * 6_000]);
        assert!((repeat[2 * 18_000] - level * 0.5).abs() < 1e-4, "{}", repeat[2 * 18_000]);
        let extend = looped(LoopCurve::Extend);
        assert!((extend[2 * 18_000] - level).abs() < 1e-4, "{}", extend[2 * 18_000]);
    }

    #[test]
    fn a_ducked_clip_dips_under_a_voice_and_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let (music, voice) = (dir.path().join("music.wav"), dir.path().join("voice.wav"));
        write_wav(&music, 48_000, 1, &vec![16_384; 3 * 48_000]);
        write_wav(&voice, 48_000, 1, &vec![0; 48_000]);
        let mut speech = clip(&voice);
        speech.start_s = 0.5;
        speech.trim_end_s = Some(0.5);
        speech.voice = true;
        let mut bed = clip(&music);
        bed.duck = Some(Duck::default());
        let mixed = mix_all(&[speech, bed], 3.0);
        let level = 0.5 * MONO;
        let depth = 10f32.powf(-12.0 / 20.0);
        assert!((mixed[2 * 4_800] - level).abs() < 1e-5, "before the attack: {}", mixed[2 * 4_800]);
        assert!((mixed[2 * 36_000] - level * depth).abs() < 1e-5, "under the voice: {}", mixed[2 * 36_000]);
        assert!((mixed[2 * 132_000] - level).abs() < 1e-5, "after the release: {}", mixed[2 * 132_000]);
    }

    #[test]
    fn the_second_audio_stream_of_a_file_plays_by_its_index() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("two.mp4");
        let made = Command::new(crate::ffmpeg_binary())
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:duration=1"])
            .args(["-f", "lavfi", "-i", "sine=frequency=1760:duration=1", "-map", "0:a", "-map", "1:a", "-c:a", "aac"])
            .arg(&output)
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !made {
            eprintln!("note: skipping the_second_audio_stream_of_a_file_plays_by_its_index: ffmpeg cannot write it");
            return;
        }
        let mut second = clip(&output);
        second.stream_index = 1;
        let left = left_of(&mix_all(&[second], 1.0));
        let crossings = zero_crossings(&left[4_800..43_200]) as f64;
        assert!((crossings - 2.0 * 1760.0 * 0.8).abs() < 20.0, "the 1760 Hz stream: {crossings}");
    }

    #[test]
    fn a_volume_of_four_quadruples_the_mix_below_full_scale() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tone.wav");
        sine_wav(&path, MIX_RATE, 440.0, 0.1, 0.5);
        let peak = |samples: &[f32]| samples.iter().fold(0.0f32, |peak, sample| peak.max(sample.abs()));
        let unit = peak(&mix_all(&[clip(&path)], 0.5));
        let mut loud = clip(&path);
        loud.volume = 4.0;
        let four = peak(&mix_all(&[loud], 0.5));
        assert!((four / unit - 4.0).abs() < 0.01, "{four} {unit}");
    }

    fn impulse_wav(path: &Path) {
        let mut samples = vec![0i16; 48_000];
        samples[24_000] = 16_384;
        write_wav(path, 48_000, 1, &samples);
    }

    fn impulses(mixed: &[f32]) -> Vec<usize> {
        mixed
            .as_chunks::<2>()
            .0
            .iter()
            .enumerate()
            .filter(|(_, frame)| frame[0] != 0.0)
            .map(|(index, _)| index)
            .collect()
    }

    #[test]
    fn a_loop_repeats_its_trim_at_exact_frames() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("impulse.wav");
        impulse_wav(&path);
        let mut input = clip(&path);
        input.trim_start_s = 0.4;
        input.trim_end_s = Some(0.6);
        input.looped = true;
        let mixed = mix_all(&[input], 1.0);
        assert_eq!(impulses(&mixed), [4_800, 14_400, 24_000, 33_600, 43_200]);
    }

    #[test]
    fn a_loop_offset_starts_part_way_through_the_loop() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("impulse.wav");
        impulse_wav(&path);
        let mut input = clip(&path);
        input.trim_start_s = 0.4;
        input.trim_end_s = Some(0.6);
        input.looped = true;
        input.loop_offset_s = 0.1;
        let mixed = mix_all(&[input], 1.0);
        assert_eq!(impulses(&mixed), [9_600, 19_200, 28_800, 38_400], "the cut start fades in over the first impulse");
    }

    #[test]
    fn a_loop_without_a_trim_end_repeats_the_source_until_its_length() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("click.wav");
        let mut samples = vec![0i16; 4_800];
        samples[0] = 16_384;
        write_wav(&path, 48_000, 1, &samples);
        let mut input = clip(&path);
        input.looped = true;
        input.loop_length_s = Some(0.5);
        let mixed = mix_all(&[input], 0.5);
        assert_eq!(impulses(&mixed), [0, 4_800, 9_600, 14_400, 19_200]);
    }

    #[test]
    fn a_loop_past_the_end_of_its_source_ends_instead_of_looping() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("impulse.wav");
        impulse_wav(&path);
        let mut input = clip(&path);
        input.trim_start_s = 5.0;
        input.trim_end_s = Some(6.0);
        input.looped = true;
        let mixed = mix_all(&[input], 0.5);
        assert_eq!(mixed.len(), 2 * 24_000);
        assert!(mixed.iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn a_range_cut_shifts_the_envelope_and_the_loop_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("impulse.wav");
        impulse_wav(&path);
        let looped = |offset: f64| {
            let mut input = clip(&path);
            input.trim_start_s = 0.4;
            input.trim_end_s = Some(0.6);
            input.looped = true;
            input.loop_offset_s = offset;
            input
        };
        let whole = impulses(&mix_all(&[looped(0.0)], 1.0));
        let cut = impulses(&mix_all(&[looped(0.25)], 0.75));
        let shifted: Vec<usize> = whole.iter().filter(|&&frame| frame >= 12_000).map(|frame| frame - 12_000).collect();
        assert_eq!(cut, shifted);

        let ramp = |points: Vec<(f64, f64)>, duration: f64| {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("level.wav");
            write_wav(&path, 48_000, 1, &vec![16_384; 48_000]);
            let mut input = clip(&path);
            input.envelope = points;
            mix_all(&[input], duration)
        };
        let uncut = ramp(vec![(0.0, 0.0), (1.0, 1.0)], 1.0);
        let cut = ramp(vec![(0.0, 0.25), (0.75, 1.0)], 0.75);
        assert!(cut.iter().zip(&uncut[2 * 12_000..]).all(|(cut, uncut)| (cut - uncut).abs() < 1e-6));
    }

    #[test]
    fn to_i16_rounds_full_scale_symmetrically() {
        assert_eq!(to_i16(1.0), 32_767);
        assert_eq!(to_i16(-1.0), -32_767);
        assert_eq!(to_i16(0.0), 0);
    }

    fn noise_wav(path: &Path, seconds: f64, amplitude: f64) {
        let mut state = 0x2545_F491u32;
        let samples: Vec<i16> = (0..(96_000.0 * seconds) as usize)
            .map(|index| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                let swell = 0.55 + 0.45 * (2.0 * PI * 0.4 * (index / 2) as f64 / 48_000.0).sin();
                (f64::from(state as i32) / 2f64.powi(31) * amplitude * swell * 32_767.0) as i16
            })
            .collect();
        write_wav(path, 48_000, 2, &samples);
    }

    fn mix_with_ffmpeg(dir: &Path, clips: &[AudioInput], duration_s: f64, loudness: Option<f64>) -> Option<Vec<f32>> {
        let output = dir.join("ffmpeg-mix.wav");
        crate::encode_audio(&output, clips, duration_s, None, loudness.map(Loudness::from).as_ref(), || false).ok()?;
        ffmpeg_decode(&output)
    }

    fn drain(mut mixer: Mixer) -> Vec<f32> {
        let (mut all, mut block) = (Vec::new(), Vec::new());
        while mixer.next_block(&mut block).unwrap() > 0 {
            all.extend_from_slice(&block);
        }
        all
    }

    fn difference_db(ours: &[f32], theirs: &[f32]) -> f64 {
        let energy = |samples: &mut dyn Iterator<Item = f64>| samples.map(|value| value * value).sum::<f64>();
        let error = energy(&mut ours.iter().zip(theirs).map(|(a, b)| f64::from(a - b)));
        10.0 * (error / energy(&mut theirs.iter().map(|value| f64::from(*value)))).log10()
    }

    #[test]
    fn filtered_clips_match_ffmpeg_to_60_decibels() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("noise.wav");
        noise_wav(&path, 1.0, 0.4);
        for (lowpass, highpass) in [(Some(900.0), None), (None, Some(2_500.0)), (Some(6_000.0), Some(300.0))] {
            let mut input = clip(&path);
            (input.lowpass_hz, input.highpass_hz) = (lowpass, highpass);
            input.trim_start_s = 0.1;
            let ours = mix_all(std::slice::from_ref(&input), 0.8);
            let Some(theirs) = mix_with_ffmpeg(dir.path(), &[input], 0.8, None) else {
                eprintln!("skipping: ffmpeg is not available");
                return;
            };
            assert_eq!(ours.len(), theirs.len());
            let difference = difference_db(&ours, &theirs);
            assert!(difference < -60.0, "{lowpass:?} {highpass:?}: {difference:.1} dB");
        }
    }

    #[test]
    fn clips_with_effects_match_ffmpeg_to_60_decibels() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("noise.wav");
        noise_wav(&path, 1.0, 0.4);
        let effects = crate::Effects {
            eq: vec![crate::EqBand { kind: crate::EqKind::HighShelf, hz: 3_000.0, gain_db: -6.0, q: 0.707 }],
            compress: None,
            reverb: Some(crate::Reverb { room: 0.4, damp: 0.5, mix: 0.2 }),
        };
        let wet = dir.path().join("wet.wav");
        std::fs::write(&wet, crate::effected_wav(&path, 0, &effects, true).unwrap()).unwrap();
        let input = clip(&wet);
        let ours = mix_all(std::slice::from_ref(&input), 1.2);
        let Some(theirs) = mix_with_ffmpeg(dir.path(), &[input], 1.2, None) else {
            eprintln!("skipping: ffmpeg is not available");
            return;
        };
        let shared = ours.len().min(theirs.len());
        let difference = difference_db(&ours[..shared], &theirs[..shared]);
        assert!(shared >= 2 * 48_000 && difference < -60.0, "{shared} samples, {difference:.1} dB");
    }

    #[test]
    fn loudness_matches_ffmpeg_within_a_fifth_of_a_decibel() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("noise.wav");
        noise_wav(&path, 6.0, 0.25);
        for target in [-30.0, -16.0, -5.0] {
            let clips = [clip(&path)];
            let ours = drain(Mixer::open(&clips, 6.0, Some(&target.into())).unwrap());
            let Some(theirs) = mix_with_ffmpeg(dir.path(), &clips, 6.0, Some(target)) else {
                eprintln!("skipping: ffmpeg is not available");
                return;
            };
            let level = |samples: &[f32]| 10.0 * samples.iter().map(|v| f64::from(v * v)).sum::<f64>().log10();
            let gap = level(&ours) - level(&theirs);
            assert!(gap.abs() < 0.2, "target {target}: {gap:.3} dB apart");
        }
    }

    #[test]
    fn loudness_matches_ffmpeg_when_the_sound_ends_before_the_picture() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tone.wav");
        let tone = |index| ((index / 2) as f64 / 48_000.0 * 440.0 * 2.0 * PI).sin() * 8_000.0;
        write_wav(&path, 48_000, 2, &(0..96_000).map(|index| tone(index) as i16).collect::<Vec<_>>());
        let clips = [clip(&path)];
        let ours = drain(Mixer::open(&clips, 3.0, Some(&(-24.0).into())).unwrap());
        let Some(theirs) = mix_with_ffmpeg(dir.path(), &clips, 3.0, Some(-24.0)) else {
            eprintln!("skipping: ffmpeg is not available");
            return;
        };
        let level = |samples: &[f32]| 10.0 * samples.iter().map(|v| f64::from(v * v)).sum::<f64>().log10();
        let gap = level(&ours) - level(&theirs);
        assert!(gap.abs() < 0.1, "{gap:.3} dB apart");
    }

    #[test]
    fn a_loudness_target_is_reached_and_peaks_stay_under_the_true_peak_limit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("noise.wav");
        noise_wav(&path, 4.0, 0.2);
        let measure = |mixed: &[f32]| {
            let mut meter = Meter::new();
            mixed.as_chunks::<2>().0.iter().for_each(|frame| meter.push(*frame));
            meter.finish().unwrap()
        };
        let quiet = measure(&drain(Mixer::open(&[clip(&path)], 4.0, Some(&(-24.0).into())).unwrap()));
        assert!((quiet.integrated_lufs + 24.0).abs() < 0.05, "{quiet:?}");
        let loud = measure(&drain(Mixer::open(&[clip(&path)], 4.0, Some(&(-5.0).into())).unwrap()));
        assert!((loud.true_peak_dbtp + 1.5).abs() < 0.05, "{loud:?}");
        assert!(loud.integrated_lufs < -5.0, "{loud:?}");
    }

    #[test]
    fn a_silent_mix_cannot_be_normalized() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("silence.wav");
        write_wav(&path, 48_000, 1, &[0; 48_000]);
        let error = Mixer::open(&[clip(&path)], 1.0, Some(&(-14.0).into())).err().expect("silence is refused");
        assert!(error.to_string().contains("the mix is silent"), "{error}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_opus_clip_plays_in_time_with_ffmpeg() {
        let dir = tempfile::tempdir().unwrap();
        let (wav, opus) = (dir.path().join("click.wav"), dir.path().join("click.ogg"));
        click_wav(&wav);
        if !ffmpeg_encode(&wav, &opus, &["-c:a", "libopus", "-b:a", "192k"]) {
            eprintln!("skipping: ffmpeg cannot write Opus");
            return;
        }
        let ours = mix_all(&[clip(&opus)], 1.0);
        let theirs = ffmpeg_decode(&opus).expect("ffmpeg decodes its own file");
        let (ours_at, theirs_at) = (onset(&ours).expect("a click"), onset(&theirs).expect("a click"));
        assert!(ours_at.abs_diff(theirs_at) <= 2, "the click is at {ours_at}, with ffmpeg at {theirs_at}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn he_aac_keeps_its_high_band_and_its_timing() {
        let dir = tempfile::tempdir().unwrap();
        let (wav, he_aac) = (dir.path().join("tone.wav"), dir.path().join("tone.m4a"));
        noise_wav(&wav, 2.0, 0.6);
        let mut sound = std::fs::read(&wav).unwrap();
        sound[44..44 + 24_000 * 4].fill(0);
        std::fs::write(&wav, sound).unwrap();
        let encoded = Command::new("/usr/bin/afconvert")
            .args(["-f", "m4af", "-d", "aach", "-b", "48000"])
            .args([&wav, &he_aac])
            .stderr(Stdio::null())
            .status();
        if !encoded.is_ok_and(|status| status.success()) {
            eprintln!("skipping: afconvert cannot write HE-AAC");
            return;
        }
        let mixed = mix_all(&[clip(&he_aac)], 2.0);
        let mut filter = StereoBiquad::new(Coefficients::highpass(14_000.0, 48_000.0));
        let high = mixed[2 * 48_000..2 * 72_000]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|frame| filter.process(frame.map(f64::from))[0]);
        let level = (high.map(|sample| sample * sample).sum::<f64>() / 24_000.0).sqrt();
        assert!(level > 0.02, "the band above 14 kHz is at {level}");
        let start = onset(&mixed).expect("a sound");
        assert!(start.abs_diff(24_000) < 1_500, "the sound starts at frame {start}");
    }
}
