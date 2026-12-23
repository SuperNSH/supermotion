use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use nsh_media::{DecoderKill, SoundReader, probe_shape, read_ffmpeg};
use serde_json::{Value, json};

use super::{
    cache::DiskCache,
    project::Identity,
    protocol::{HostError, NO_SOUND, Ticket, UNSUPPORTED},
};
use crate::{stage::lock, waveform::WavSamples};

const FORMAT: &str = "peaks-1";
const CELL_FRAMES: u32 = 128;
const HEADER_BYTES: usize = 12;
const KEPT_FILES: usize = 8;
const PROGRESS_EVERY: Duration = Duration::from_millis(200);

#[derive(Debug, PartialEq)]
pub(super) struct Peaks {
    rate: u32,
    frames: u64,
    levels: Vec<Vec<u16>>,
}

impl Peaks {
    fn new(rate: u32, frames: u64, cells: Vec<u16>) -> Self {
        let mut levels = vec![cells];
        while let Some(finer) = levels.last().filter(|cells| cells.len() > 1) {
            let coarser = finer.as_chunks::<2>().0.iter().map(|pair| pair[0].max(pair[1])).collect();
            levels.push(coarser);
        }
        Self { rate, frames, levels }
    }

    fn to_bytes(&self) -> Vec<u8> {
        let cells = &self.levels[0];
        let mut bytes = Vec::with_capacity(HEADER_BYTES + cells.len() * 2);
        bytes.extend_from_slice(&self.rate.to_le_bytes());
        bytes.extend_from_slice(&self.frames.to_le_bytes());
        bytes.extend(cells.iter().flat_map(|cell| cell.to_le_bytes()));
        bytes
    }

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (rate, rest) = bytes.split_first_chunk::<4>()?;
        let (frames, cells) = rest.split_first_chunk::<8>()?;
        let (rate, frames) = (u32::from_le_bytes(*rate), u64::from_le_bytes(*frames));
        let (cells, []) = cells.as_chunks::<2>() else { return None };
        let cells: Vec<u16> = cells.iter().map(|cell| u16::from_le_bytes(*cell)).collect();
        (rate > 0 && cells.len() as u64 == frames.div_ceil(u64::from(CELL_FRAMES)))
            .then(|| Self::new(rate, frames, cells))
    }

    fn loudest(&self, from: usize, to: usize) -> u16 {
        let (mut from, mut to) = (from, to.min(self.levels[0].len()));
        let mut peak = 0;
        for level in &self.levels {
            if from >= to {
                break;
            }
            if from % 2 == 1 {
                peak = peak.max(level[from]);
                from += 1;
            }
            if to % 2 == 1 {
                to -= 1;
                peak = peak.max(level[to]);
            }
            (from, to) = (from / 2, to / 2);
        }
        peak
    }

    pub(super) fn buckets(&self, from: f64, to: f64, buckets: u32) -> Vec<f64> {
        let cells = self.frames as f64 / f64::from(CELL_FRAMES);
        let per_second = f64::from(self.rate) / f64::from(CELL_FRAMES);
        let edge = |index: u32| (from + (to - from) * f64::from(index) / f64::from(buckets)) * per_second;
        (0..buckets)
            .map(|index| {
                let (start, end) = (edge(index), edge(index + 1));
                if end <= 0.0 || start >= cells {
                    return 0.0;
                }
                let first = start.max(0.0).floor() as usize;
                let last = (end.ceil() as usize).max(first + 1);
                (f64::from(self.loudest(first, last)) / f64::from(u16::MAX) * 10_000.0).round() / 10_000.0
            })
            .collect()
    }
}

struct CellMaker {
    cells: Vec<u16>,
    samples_per_cell: usize,
    taken: usize,
    peak: f32,
    samples: u64,
}

impl CellMaker {
    fn new(channels: usize) -> Self {
        Self { cells: Vec::new(), samples_per_cell: channels * CELL_FRAMES as usize, taken: 0, peak: 0.0, samples: 0 }
    }

    fn push(&mut self, sample: f32) {
        self.peak = self.peak.max(if sample.is_finite() { sample.abs() } else { 0.0 });
        self.taken += 1;
        self.samples += 1;
        if self.taken == self.samples_per_cell {
            self.close();
        }
    }

    fn close(&mut self) {
        self.cells.push((self.peak.min(1.0) * f32::from(u16::MAX)).round() as u16);
        self.taken = 0;
        self.peak = 0.0;
    }

    fn finish(mut self, rate: u32, channels: usize) -> Peaks {
        if self.taken > 0 {
            self.close();
        }
        let frames = self.samples.div_ceil(channels as u64);
        Peaks::new(rate, frames, self.cells)
    }
}

pub(super) struct Range {
    pub(super) from: f64,
    pub(super) to: f64,
    pub(super) buckets: u32,
}

impl Range {
    fn answer(&self, peaks: &Peaks) -> Value {
        json!({ "peaks": peaks.buckets(self.from, self.to, self.buckets) })
    }
}

type Waiting = Vec<(Ticket, Range)>;

struct ActiveDecode {
    serial: u64,
    children: DecoderKill,
    waiting: Waiting,
}

pub(super) struct Waveforms {
    disk: Arc<DiskCache>,
    decoding: Mutex<BTreeMap<Identity, ActiveDecode>>,
    serial: Mutex<u64>,
    kept: Mutex<Vec<(Identity, Arc<Peaks>)>>,
    pub(super) evicted: Box<dyn Fn(Vec<PathBuf>) + Send + Sync>,
}

impl Waveforms {
    pub(super) fn new(disk: Arc<DiskCache>, evicted: Box<dyn Fn(Vec<PathBuf>) + Send + Sync>) -> Self {
        Self { disk, decoding: Mutex::default(), serial: Mutex::new(0), kept: Mutex::default(), evicted }
    }

    pub(super) fn join(&self, file: Identity, ticket: Ticket, range: Range) -> Option<u64> {
        if let Some(peaks) = self.known(&file) {
            ticket.finish(Ok(range.answer(&peaks)));
            return None;
        }
        let mut decoding = lock(&self.decoding);
        if let Some(active) = decoding.get_mut(&file) {
            active.waiting.push((ticket, range));
            return None;
        }
        let mut next = lock(&self.serial);
        *next += 1;
        let serial = *next;
        decoding
            .insert(file, ActiveDecode { serial, children: DecoderKill::default(), waiting: vec![(ticket, range)] });
        Some(serial)
    }

    pub(super) fn cancel_idle(&self) {
        let mut decoding = lock(&self.decoding);
        let idle: Vec<Identity> = decoding
            .iter()
            .filter(|(_, active)| active.waiting.iter().all(|(ticket, _)| ticket.is_cancelled()))
            .map(|(file, _)| file.clone())
            .collect();
        for file in idle {
            if let Some(active) = decoding.remove(&file) {
                active.children.kill_all();
            }
        }
    }

    pub(super) fn kill_all(&self) {
        for active in std::mem::take(&mut *lock(&self.decoding)).into_values() {
            active.children.kill_all();
        }
    }

    pub(super) fn refuse(&self, file: &Identity, serial: u64, error: &HostError) {
        let mut decoding = lock(&self.decoding);
        if decoding.get(file).is_some_and(|active| active.serial == serial)
            && let Some(active) = decoding.remove(file)
        {
            drop(decoding);
            for (ticket, _) in active.waiting {
                ticket.finish(Err(error.clone()));
            }
        }
    }

    pub(super) fn decode(&self, file: &Identity, serial: u64) {
        let Some(children) = lock(&self.decoding)
            .get(file)
            .filter(|active| active.serial == serial)
            .map(|active| active.children.clone())
        else {
            return;
        };
        let outcome = self.stored(file).map_or_else(|| self.read(file, serial, &children), Ok);
        let waiting = {
            let mut decoding = lock(&self.decoding);
            if decoding.get(file).is_some_and(|active| active.serial == serial) {
                decoding.remove(file).map(|active| active.waiting).unwrap_or_default()
            } else {
                Vec::new()
            }
        };
        if outcome.as_ref().is_err_and(HostError::is_cancelled) {
            for (ticket, _) in waiting {
                ticket.finish(Err(HostError::cancelled()));
            }
            return;
        }
        if let Ok(peaks) = &outcome {
            let mut kept = lock(&self.kept);
            kept.insert(0, (file.clone(), peaks.clone()));
            kept.truncate(KEPT_FILES);
        }
        for (ticket, range) in waiting {
            ticket.finish(outcome.as_ref().map(|peaks| range.answer(peaks)).map_err(Clone::clone));
        }
    }

    fn known(&self, file: &Identity) -> Option<Arc<Peaks>> {
        let mut kept = lock(&self.kept);
        let at = kept.iter().position(|(identity, _)| identity == file)?;
        let found = kept.remove(at);
        kept.insert(0, found.clone());
        Some(found.1)
    }

    fn stored(&self, file: &Identity) -> Option<Arc<Peaks>> {
        let bytes = std::fs::read(self.disk.find(&disk_name(file))?).ok()?;
        Peaks::from_bytes(&bytes).map(Arc::new)
    }

    fn read(&self, file: &Identity, serial: u64, children: &DecoderKill) -> Result<Arc<Peaks>, HostError> {
        let peaks = Arc::new(match self.read_directly(file, serial) {
            Ok(peaks) => peaks,
            Err(error) if error.is_cancelled() => return Err(error),
            Err(_) => self.read_media(file, serial, children)?,
        });
        (self.evicted)(self.disk.store(&disk_name(file), &peaks.to_bytes())?.evicted);
        Ok(peaks)
    }

    fn read_directly(&self, file: &Identity, serial: u64) -> Result<Peaks, HostError> {
        if let Ok(mut wav) = WavSamples::open(&file.path) {
            let (rate, channels, frames) = (wav.rate, wav.channels, wav.frames);
            return self.read_samples(file, serial, rate, channels, frames, |chunk| {
                wav.read(chunk).map_err(|error| HostError::io(file.path.display(), error))
            });
        }
        let mut sound = SoundReader::open(&file.path)?;
        let (rate, channels) = (sound.rate(), sound.channels());
        let frames = (sound.stated_seconds().unwrap_or(0.0) * f64::from(rate)) as u64;
        self.read_samples(file, serial, rate, channels, frames, |chunk| Ok(sound.read(chunk)?))
    }

    fn read_samples(
        &self,
        file: &Identity,
        serial: u64,
        rate: u32,
        channels: usize,
        frames: u64,
        mut read: impl FnMut(&mut Vec<f32>) -> Result<bool, HostError>,
    ) -> Result<Peaks, HostError> {
        let mut cells = CellMaker::new(channels);
        let mut pulse = Pulse::new(frames * channels as u64);
        let mut chunk = Vec::new();
        while read(&mut chunk)? {
            chunk.drain(..).for_each(|sample| cells.push(sample));
            self.pulse(file, serial, &mut pulse, cells.samples)?;
        }
        Ok(cells.finish(rate, channels))
    }

    fn read_media(&self, file: &Identity, serial: u64, children: &DecoderKill) -> Result<Peaks, HostError> {
        let shape = probe_shape(&file.path, children)?;
        let Some(audio) = shape.audio else {
            return Err(HostError::new(NO_SOUND, format!("{} has no sound", file.path.display())));
        };
        if audio.channels == 0 || audio.sample_rate == 0 {
            return Err(HostError::new(UNSUPPORTED, format!("the sound of {} cannot be read", file.path.display())));
        }
        let channels = audio.channels as usize;
        let mut cells = CellMaker::new(channels);
        let expected = shape.seconds.unwrap_or(0.0) * f64::from(audio.sample_rate) * f64::from(audio.channels);
        let mut pulse = Pulse::new(expected as u64);
        let mut half: Option<u8> = None;
        let mut stopped = Ok(());
        let map = format!("0:{}", audio.stream);
        let rate = audio.sample_rate.to_string();
        let args = [
            "-i".into(),
            file.path.clone().into_os_string(),
            "-map".into(),
            map.into(),
            "-ar".into(),
            rate.into(),
            "-ac".into(),
            channels.to_string().into(),
            "-f".into(),
            "s16le".into(),
            "-".into(),
        ];
        let sample = |low: u8, high: u8| f32::from(i16::from_le_bytes([low, high])) / 32_768.0;
        let read = read_ffmpeg(args, children, |mut bytes| {
            if let (Some(low), Some((high, rest))) = (half, bytes.split_first()) {
                cells.push(sample(low, *high));
                half = None;
                bytes = rest;
            }
            let (pairs, rest) = bytes.as_chunks::<2>();
            pairs.iter().for_each(|pair| cells.push(sample(pair[0], pair[1])));
            half = rest.first().copied().or(half);
            stopped = self.pulse(file, serial, &mut pulse, cells.samples);
            stopped.is_ok()
        });
        stopped?;
        read?;
        Ok(cells.finish(audio.sample_rate, channels))
    }

    fn pulse(&self, file: &Identity, serial: u64, pulse: &mut Pulse, done: u64) -> Result<(), HostError> {
        if pulse.at.elapsed() < PROGRESS_EVERY {
            return Ok(());
        }
        pulse.at = Instant::now();
        let mut decoding = lock(&self.decoding);
        let Some(active) = decoding.get(file).filter(|active| active.serial == serial) else {
            return Err(HostError::cancelled());
        };
        if active.waiting.iter().all(|(ticket, _)| ticket.is_cancelled()) {
            if let Some(removed) = decoding.remove(file) {
                removed.children.kill_all();
            }
            return Err(HostError::cancelled());
        }
        for (ticket, _) in &active.waiting {
            ticket.progress(done.min(pulse.total), pulse.total);
        }
        Ok(())
    }
}

struct Pulse {
    at: Instant,
    total: u64,
}

impl Pulse {
    fn new(total: u64) -> Self {
        Self { at: Instant::now(), total: total.max(1) }
    }
}

fn disk_name(file: &Identity) -> String {
    format!("{}.peaks", file.key(FORMAT))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peaks_of(samples: impl IntoIterator<Item = f32>, rate: u32) -> Peaks {
        let mut cells = CellMaker::new(1);
        samples.into_iter().for_each(|sample| cells.push(sample));
        cells.finish(rate, 1)
    }

    #[test]
    fn every_bucket_is_the_loudest_cell_it_touches() {
        let cells: Vec<u16> = (0..1013u32).map(|index| (index * 7919 % 65_521) as u16).collect();
        let peaks = Peaks::new(48_000, 1013 * 128, cells.clone());
        for (from, to) in [(0, 1013), (1, 2), (5, 900), (511, 513), (0, 1), (1012, 1013), (7, 5000)] {
            let expected = cells[from..to.min(cells.len())].iter().copied().max().unwrap();
            assert_eq!(peaks.loudest(from, to), expected, "{from}..{to}");
        }
    }

    #[test]
    fn a_range_past_the_sound_is_silent_and_a_click_is_where_it_was() {
        let click = (0..12_800).map(|index| if index == 6400 { -0.5 } else { 0.0 });
        let peaks = peaks_of(click, 12_800);
        let buckets = peaks.buckets(0.0, 2.0, 20);
        assert_eq!(buckets.iter().position(|peak| *peak > 0.0), Some(5));
        assert!((buckets[5] - 0.5).abs() < 1e-3);
        assert!(buckets[10..].iter().all(|peak| *peak == 0.0));
        assert_eq!(peaks.buckets(-1.0, 0.0, 4), [0.0; 4]);
    }

    #[test]
    fn stored_peaks_read_back_and_a_cut_file_is_refused() {
        let peaks = peaks_of((0..1000).map(|index| index as f32 / 1000.0), 8000);
        let bytes = peaks.to_bytes();
        assert_eq!(Peaks::from_bytes(&bytes), Some(peaks));
        assert_eq!(Peaks::from_bytes(&bytes[..bytes.len() - 2]), None);
        assert_eq!(Peaks::from_bytes(&[]), None);
    }
}
