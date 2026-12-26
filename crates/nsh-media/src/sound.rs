use std::{
    ffi::OsStr,
    fs::File,
    io::ErrorKind,
    ops::Range,
    path::{Path, PathBuf},
};

use symphonia::{
    core::{
        audio::{AudioBufferRef, Channels, SampleBuffer, SignalSpec},
        codecs::{CODEC_TYPE_AAC, CODEC_TYPE_NULL, CodecParameters, Decoder, DecoderOptions},
        errors::Error as SymphoniaError,
        formats::{FormatOptions, FormatReader},
        io::MediaSourceStream,
        meta::MetadataOptions,
        probe::Hint,
        units::TimeBase,
    },
    default::{get_codecs, get_probe},
};

use crate::{MediaError, mp4};
#[cfg(target_os = "macos")]
use crate::{
    apple::{guarded, pcm::PcmReader},
    mix::MIX_RATE,
};

const AAC_PRIMING_FRAMES: u64 = 1024;
const MAX_SILENCE_FRAMES: u64 = 1 << 16;
const MAX_LEAD_S: f64 = 3600.0;

pub(crate) enum Packet {
    Samples(Range<usize>),
    Silence(u64),
    End,
}

pub(crate) struct PacketDecoder {
    path: PathBuf,
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    stream: usize,
    buffer: Option<SampleBuffer<f32>>,
    skip: u64,
    lead_s: f64,
    lead: u64,
    held: Option<Range<usize>>,
    seconds: Option<f64>,
    time_base: Option<TimeBase>,
    pub(crate) format: Option<(u32, Channels)>,
    pub(crate) aac: bool,
}

impl PacketDecoder {
    pub(crate) fn open(path: &Path, stream: usize) -> Result<Self, MediaError> {
        let file = File::open(path).map_err(|error| MediaError::io(format!("open audio {}", path.display()), error))?;
        let mut hint = Hint::new();
        if let Some(extension) = path.extension().and_then(OsStr::to_str) {
            hint.with_extension(extension);
        }
        // why: symphonia's MP3 and Vorbis decoders apply the demuxer's gapless packet trims themselves.
        let options = FormatOptions { enable_gapless: true, ..Default::default() };
        let probed = get_probe()
            .format(
                &hint,
                MediaSourceStream::new(Box::new(file), Default::default()),
                &options,
                &MetadataOptions::default(),
            )
            .map_err(|error| audio_failure(path, &error.to_string()))?;
        let reader = probed.format;
        let track = reader.tracks().iter().filter(|track| is_audio_track(&track.codec_params)).nth(stream).ok_or_else(
            || match stream {
                0 => audio_failure(path, "the file has no audio track"),
                _ => audio_failure(path, &format!("the file has no audio stream {stream}")),
            },
        )?;
        let (track_id, params) = (track.id, track.codec_params.clone());
        let decoder = get_codecs().make(&params, &DecoderOptions::default()).map_err(|error| {
            audio_failure(path, &format!("no decoder for this codec ({error}); use --encoder ffmpeg"))
        })?;
        let lead_s = mp4::Starts::read(path).audio_lead_s(stream).min(MAX_LEAD_S);
        let stated = params.n_frames.zip(params.sample_rate).map(|(frames, rate)| frames as f64 / f64::from(rate));
        Ok(Self {
            path: path.to_path_buf(),
            reader,
            decoder,
            track_id,
            stream,
            buffer: None,
            skip: 0,
            lead_s,
            lead: 0,
            held: None,
            seconds: stated.map(|seconds| seconds + lead_s),
            time_base: params.time_base,
            format: None,
            aac: params.codec == CODEC_TYPE_AAC,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn seconds(&self) -> Option<f64> {
        self.seconds
    }

    pub(crate) fn samples(&self, range: Range<usize>) -> &[f32] {
        self.buffer.as_ref().map_or(&[], |buffer| &buffer.samples()[range])
    }

    pub(crate) fn next(&mut self) -> Result<Packet, MediaError> {
        loop {
            if self.lead > 0 {
                let piece = self.lead.min(MAX_SILENCE_FRAMES);
                self.lead -= piece;
                return Ok(Packet::Silence(piece));
            }
            if let Some(range) = self.held.take() {
                return Ok(Packet::Samples(range));
            }
            let packet = match self.reader.next_packet() {
                Ok(packet) => packet,
                Err(SymphoniaError::IoError(error)) if error.kind() == ErrorKind::UnexpectedEof => {
                    return Ok(Packet::End);
                }
                Err(error) => return Err(audio_error(&self.path, error)),
            };
            if packet.track_id() != self.track_id {
                continue;
            }
            match self.decoder.decode(&packet) {
                Ok(decoded) => {
                    let spec = (decoded.spec().rate, decoded.spec().channels);
                    match self.format {
                        None => {
                            self.skip = lead_in_frames(&self.path, self.aac, spec.0, self.stream);
                            self.lead = (self.lead_s * f64::from(spec.0)).round() as u64;
                            self.format = Some(spec);
                        }
                        Some(known) if known != spec => {
                            return Err(audio_failure(
                                &self.path,
                                "the sample rate or channel layout changes in the middle of the file",
                            ));
                        }
                        Some(_) => {}
                    }
                    let samples = interleave(&mut self.buffer, decoded);
                    let channels = spec.1.count();
                    let skipped = self.skip.min((samples / channels.max(1)) as u64);
                    self.skip -= skipped;
                    let heard = skipped as usize * channels..samples;
                    if self.lead == 0 {
                        return Ok(Packet::Samples(heard));
                    }
                    self.held = Some(heard);
                    continue;
                }
                Err(SymphoniaError::DecodeError(_)) => {}
                Err(SymphoniaError::ResetRequired) => self.decoder.reset(),
                Err(error) => return Err(audio_error(&self.path, error)),
            }
            if self.format.is_some() {
                let lost = packet.dur().min(MAX_SILENCE_FRAMES);
                let skipped = self.skip.min(lost);
                self.skip -= skipped;
                return Ok(Packet::Silence(lost - skipped));
            }
        }
    }

    fn measure(mut self) -> Result<Option<f64>, MediaError> {
        let Some(base) = self.time_base else { return Ok(None) };
        let mut units = 0;
        loop {
            match self.reader.next_packet() {
                Ok(packet) if packet.track_id() == self.track_id => units += packet.dur(),
                Ok(_) => {}
                Err(SymphoniaError::IoError(error)) if error.kind() == ErrorKind::UnexpectedEof => break,
                Err(error) => return Err(audio_error(&self.path, error)),
            }
        }
        Ok(Some(units as f64 * f64::from(base.numer) / f64::from(base.denom) + self.lead_s))
    }
}

fn interleave(buffer: &mut Option<SampleBuffer<f32>>, decoded: AudioBufferRef<'_>) -> usize {
    let spec = SignalSpec::new(decoded.spec().rate, decoded.spec().channels);
    let capacity = decoded.capacity();
    let buffer = match buffer {
        Some(existing) if existing.capacity() >= capacity * spec.channels.count() => existing,
        slot => slot.insert(SampleBuffer::new(capacity as u64, spec)),
    };
    buffer.copy_interleaved_ref(decoded);
    buffer.len()
}

fn is_audio_track(params: &CodecParameters) -> bool {
    params.codec != CODEC_TYPE_NULL && (params.sample_rate.is_some() || params.channels.is_some())
}

fn lead_in_frames(path: &Path, is_aac: bool, rate: u32, ordinal: usize) -> u64 {
    if !mp4::is_mp4(path) {
        return 0;
    }
    let default = if is_aac { AAC_PRIMING_FRAMES } else { 0 };
    match mp4::audio_edit(path, ordinal) {
        Some(mp4::AudioEdit { media_time: Some(media_time), timescale }) if timescale > 0 => {
            (u128::from(media_time) * u128::from(rate) / u128::from(timescale)) as u64
        }
        _ => default,
    }
}

pub(crate) fn audio_error(path: &Path, error: SymphoniaError) -> MediaError {
    match error {
        SymphoniaError::IoError(error) => MediaError::io(format!("read audio {}", path.display()), error),
        other => audio_failure(path, &other.to_string()),
    }
}

pub(crate) fn audio_failure(path: &Path, message: &str) -> MediaError {
    MediaError::Audio { path: path.display().to_string(), message: message.to_string() }
}

#[cfg(target_os = "macos")]
pub(crate) fn apple_instead(path: &Path, stream: usize, read: Option<(bool, u32)>) -> Option<PcmReader> {
    if !read.map_or(path.is_file(), |(aac, _)| aac) {
        return None;
    }
    // why: symphonia plays only the low half band of an HE-AAC file, at half the rate AVFoundation reports.
    guarded("reading a sound", || PcmReader::open(path, stream))
        .ok()
        .filter(|apple| read.is_none_or(|(_, rate)| apple.rate > f64::from(rate)))
}

enum Sound {
    Symphonia(Box<PacketDecoder>, Option<Packet>),
    #[cfg(target_os = "macos")]
    Apple(Box<PcmReader>, u64),
}

pub struct SoundReader {
    sound: Sound,
    rate: u32,
    channels: usize,
}

impl SoundReader {
    pub fn open(path: &Path) -> Result<Self, MediaError> {
        let read = Self::symphonia(path);
        #[cfg(target_os = "macos")]
        {
            let known = read.as_ref().ok().map(|reader| (reader.is_aac(), reader.rate));
            if let Some(apple) = apple_instead(path, 0, known) {
                let channels = if apple.mono { 1 } else { 2 };
                return Ok(Self { sound: Sound::Apple(Box::new(apple), 0), rate: MIX_RATE, channels });
            }
        }
        read
    }

    fn symphonia(path: &Path) -> Result<Self, MediaError> {
        let mut packets = PacketDecoder::open(path, 0)?;
        // why: a container does not always state the rate and layout; the first decoded buffer does.
        let first = packets.next()?;
        let (rate, channels) = packets.format.ok_or_else(|| audio_failure(path, "no sound could be decoded"))?;
        Ok(Self { sound: Sound::Symphonia(Box::new(packets), Some(first)), rate, channels: channels.count() })
    }

    #[cfg(target_os = "macos")]
    fn is_aac(&self) -> bool {
        matches!(&self.sound, Sound::Symphonia(packets, _) if packets.aac)
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn stated_seconds(&self) -> Option<f64> {
        match &self.sound {
            Sound::Symphonia(packets, _) => packets.seconds(),
            #[cfg(target_os = "macos")]
            Sound::Apple(apple, _) => apple.seconds,
        }
    }

    pub fn seconds(&self) -> Result<Option<f64>, MediaError> {
        match (&self.sound, self.stated_seconds()) {
            (Sound::Symphonia(packets, _), None) => PacketDecoder::open(packets.path(), 0)?.measure(),
            (_, stated) => Ok(stated),
        }
    }

    pub fn read(&mut self, out: &mut Vec<f32>) -> Result<bool, MediaError> {
        match &mut self.sound {
            Sound::Symphonia(packets, first) => {
                let packet = match first.take() {
                    Some(packet) => packet,
                    None => packets.next()?,
                };
                match packet {
                    Packet::Samples(range) => out.extend_from_slice(packets.samples(range)),
                    Packet::Silence(frames) => out.resize(out.len() + frames as usize * self.channels, 0.0),
                    Packet::End => return Ok(false),
                }
                Ok(true)
            }
            #[cfg(target_os = "macos")]
            Sound::Apple(apple, at) => {
                for _ in 0..1024 {
                    let Some([left, right]) = apple.frame(*at)? else { return Ok(false) };
                    *at += 1;
                    match self.channels {
                        1 => out.push(left * std::f32::consts::SQRT_2),
                        _ => out.extend([left, right]),
                    }
                }
                Ok(true)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;
    use crate::{ffmpeg_binary, ffmpeg_installed};

    #[test]
    fn a_sound_has_the_rate_channels_length_and_peak_of_its_file() {
        if !ffmpeg_installed() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.wav", "a.mp3", "a.m4a", "a.flac", "a.ogg"] {
            let path = dir.path().join(name);
            let made = Command::new(ffmpeg_binary())
                .args(["-v", "error", "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100:duration=3"])
                .args(["-af", "volume=4,pan=stereo|c0=c0|c1=0*c0"])
                // why: Homebrew's ffmpeg has no libvorbis, and ffmpeg's own Vorbis encoder is experimental.
                .args(if name == "a.ogg" { &["-c:a", "vorbis", "-strict", "experimental"][..] } else { &[] })
                .arg(&path)
                .status();
            assert!(made.unwrap().success(), "{name}");
            let mut reader = SoundReader::open(&path).unwrap();
            assert_eq!((reader.rate(), reader.channels()), (44_100, 2), "{name}");
            let seconds = reader.seconds().unwrap().unwrap();
            assert!((seconds - 3.0).abs() < 0.06, "{name} is {seconds} s");
            let mut samples = Vec::new();
            while reader.read(&mut samples).unwrap() {}
            let frames = samples.len() / 2;
            assert!(frames.abs_diff(3 * 44_100) < 2400, "{name} has {frames} frames");
            let steady = &samples[88_200..176_400];
            let peak =
                |channel: usize| steady.iter().skip(channel).step_by(2).fold(0.0f32, |peak, s| peak.max(s.abs()));
            assert!((peak(0) - 0.5).abs() < 0.05 && peak(1) < 0.02, "{name}: {} and {}", peak(0), peak(1));
        }
    }
}
