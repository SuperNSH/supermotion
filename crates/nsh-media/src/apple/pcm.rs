use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    ptr::NonNull,
};

use objc2::rc::{Retained, autoreleasepool};
use objc2_av_foundation::{
    AVAssetReader, AVAssetReaderStatus, AVAssetReaderTrackOutput, AVAssetTrack, AVMediaTypeAudio, AVURLAsset,
};
use objc2_core_media::{
    CMAudioFormatDescriptionGetRichestDecodableFormat, CMAudioFormatDescriptionGetStreamBasicDescription,
    CMFormatDescription,
};
use objc2_foundation::NSURL;

use super::{
    audio::{FRAME_BYTES, frames, pcm_settings, seconds},
    native_error,
};
use crate::{MediaError, mp4::Starts};

// why: AVFoundation decodes what symphonia cannot, such as HE-AAC, and hands it over at the mix rate.
pub(crate) struct PcmReader {
    path: PathBuf,
    reader: Retained<AVAssetReader>,
    output: Retained<AVAssetReaderTrackOutput>,
    window: VecDeque<[f32; 2]>,
    at: u64,
    drained: bool,
    scratch: Vec<f32>,
    pub(crate) mono: bool,
    pub(crate) rate: f64,
    pub(crate) seconds: Option<f64>,
    start_s: f64,
}

impl PcmReader {
    #[allow(deprecated, reason = "local files load synchronously")]
    pub(crate) fn open(path: &Path, stream: usize) -> Result<Self, MediaError> {
        let media_type = constant!(AVMediaTypeAudio);
        let url = NSURL::from_file_path(path)
            .ok_or_else(|| MediaError::invalid_config(format!("audio path {} is not a file path", path.display())))?;
        // SAFETY: the URL is live, and no asset options are passed.
        let asset = unsafe { AVURLAsset::URLAssetWithURL_options(&url, None) };
        // SAFETY: a read of the asset's tracks for this media type.
        let tracks = unsafe { asset.tracksWithMediaType(media_type) };
        let track = tracks.to_vec().into_iter().nth(stream).ok_or_else(|| MediaError::Native {
            message: format!("AVFoundation finds no audio stream {stream} in {}", path.display()),
        })?;
        let (rate, channels) = shape(&track).ok_or_else(|| MediaError::Native {
            message: format!("AVFoundation gives no audio format for {}", path.display()),
        })?;
        // SAFETY: a read of the asset's duration.
        let start_s = Starts::read(path).file_s;
        let length = seconds(unsafe { asset.duration() }) - start_s;
        // SAFETY: the asset is live; the reader is owned by the returned value.
        let reader = unsafe { AVAssetReader::assetReaderWithAsset_error(&asset) }
            .map_err(|error| native_error(&format!("reading {}", path.display()), &error))?;
        let settings = pcm_settings()?;
        // SAFETY: the track belongs to the reader's asset, and the settings are live.
        let output = unsafe {
            AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(&track, Some(&settings))
        };
        // SAFETY: a read of whether the reader accepts the output; it has not started.
        if !unsafe { reader.canAddOutput(&output) } {
            return Err(MediaError::Native { message: "AVAssetReader refuses the audio output".into() });
        }
        // SAFETY: canAddOutput was checked above, and the reader has not started.
        unsafe { reader.addOutput(&output) };
        // SAFETY: startReading runs once, after the output was added.
        if !unsafe { reader.startReading() } {
            return Err(failure(&reader, path));
        }
        Ok(Self {
            path: path.to_path_buf(),
            reader,
            output,
            window: VecDeque::new(),
            at: 0,
            drained: false,
            scratch: Vec::new(),
            mono: channels == 1,
            rate,
            seconds: (length.is_finite() && length > 0.0).then_some(length),
            start_s,
        })
    }

    pub(crate) fn frame(&mut self, index: u64) -> Result<Option<[f32; 2]>, MediaError> {
        loop {
            let passed = index.saturating_sub(self.at).min(self.window.len() as u64);
            self.window.drain(..passed as usize);
            self.at += passed;
            if let Some(frame) = self.window.front().filter(|_| self.at == index) {
                return Ok(Some(*frame));
            }
            if self.drained {
                return Ok(None);
            }
            autoreleasepool(|_| self.read())?;
        }
    }

    fn read(&mut self) -> Result<(), MediaError> {
        // SAFETY: the reader is reading; nil means the end of the track or a failure.
        let Some(sample) = (unsafe { self.output.copyNextSampleBuffer() }) else {
            self.drained = true;
            // SAFETY: a read of the reader's state.
            if unsafe { self.reader.status() } == AVAssetReaderStatus::Failed {
                return Err(failure(&self.reader, &self.path));
            }
            return Ok(());
        };
        // SAFETY: a read of the sample's frame count and its start on the 48 kHz timeline.
        let (count, first) = unsafe { (sample.num_samples(), sample.presentation_time_stamp()) };
        let count = usize::try_from(count).unwrap_or(0);
        if count == 0 {
            return Ok(());
        }
        // SAFETY: a read of the sample's data buffer, retained by the binding.
        let block = unsafe { sample.data_buffer() }.ok_or_else(|| MediaError::Native {
            message: format!("a sample of {} has no data", self.path.display()),
        })?;
        // SAFETY: a read of the buffer's length.
        if unsafe { block.data_length() } != count * FRAME_BYTES {
            return Err(MediaError::Native {
                message: format!("a sample of {} is not {count} stereo float frames", self.path.display()),
            });
        }
        self.scratch.clear();
        self.scratch.resize(count * 2, 0.0);
        // SAFETY: the scratch holds exactly the buffer's bytes.
        let status =
            unsafe { block.copy_data_bytes(0, count * FRAME_BYTES, NonNull::from(&mut self.scratch[..]).cast()) };
        if status != 0 {
            return Err(MediaError::Native { message: format!("reading {} failed ({status})", self.path.display()) });
        }
        let end = self.at as i64 + self.window.len() as i64;
        let first = Some(seconds(first) - self.start_s).filter(|at| at.is_finite()).map_or(end, frames);
        for _ in end..first {
            self.window.push_back([0.0; 2]);
        }
        // why: AVFoundation copies a mono sound to both sides at full level; ffmpeg pans it 3 dB down.
        let level = if self.mono { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
        let overlap = usize::try_from(end - first).unwrap_or(0);
        let read = self.scratch.as_chunks::<2>().0.iter().skip(overlap);
        self.window.extend(read.map(|frame| frame.map(|sample| sample * level)));
        Ok(())
    }
}

#[allow(deprecated, reason = "local files load synchronously")]
pub(crate) fn shape(track: &AVAssetTrack) -> Option<(f64, u32)> {
    // SAFETY: a read of the track's format descriptions, which are CMFormatDescription objects.
    let formats = unsafe { track.formatDescriptions() };
    let format = formats.firstObject()?;
    // SAFETY: an audio track's format descriptions are CMFormatDescription objects, toll-free as AnyObject.
    let format = unsafe { &*core::ptr::from_ref(&*format).cast::<CMFormatDescription>() };
    // SAFETY: the description is live; the returned pointer is into it and is read at once.
    let richest = unsafe { CMAudioFormatDescriptionGetRichestDecodableFormat(format).as_ref() };
    if let Some(item) = richest {
        return Some((item.mASBD.mSampleRate, item.mASBD.mChannelsPerFrame));
    }
    // SAFETY: as above.
    let stream = unsafe { CMAudioFormatDescriptionGetStreamBasicDescription(format).as_ref() }?;
    Some((stream.mSampleRate, stream.mChannelsPerFrame))
}

fn failure(reader: &AVAssetReader, path: &Path) -> MediaError {
    let context = format!("reading {}", path.display());
    // SAFETY: a read of the reader's error.
    match unsafe { reader.error() } {
        Some(error) => native_error(&context, &error),
        None => MediaError::Native { message: format!("{context} failed") },
    }
}
