use std::{path::Path, ptr::NonNull, slice};

use objc2::{
    AnyThread,
    rc::{Retained, autoreleasepool},
    runtime::ProtocolObject,
};
use objc2_av_foundation::{
    AVAssetReader, AVAssetReaderStatus, AVAssetReaderTrackOutput, AVAssetTrack, AVMediaType, AVMediaTypeAudio,
    AVMediaTypeVideo, AVURLAsset, AVURLAssetPreferPreciseDurationAndTimingKey,
};
use objc2_core_foundation::{
    CFBoolean, CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGAffineTransform, ConcreteType,
};
use objc2_core_media::{
    CMFormatDescription, CMSampleBuffer, CMTime, CMTimeMapping, CMTimeRange, CMVideoFormatDescriptionGetDimensions,
    kCMFormatDescriptionExtension_ChromaLocationTopField, kCMFormatDescriptionExtension_ColorPrimaries,
    kCMFormatDescriptionExtension_ContainsAlphaChannel, kCMFormatDescriptionExtension_ContentLightLevelInfo,
    kCMFormatDescriptionExtension_FullRangeVideo, kCMFormatDescriptionExtension_MasteringDisplayColorVolume,
    kCMFormatDescriptionExtension_PixelAspectRatio, kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms,
    kCMFormatDescriptionExtension_TransferFunction, kCMFormatDescriptionExtension_YCbCrMatrix,
    kCMSampleAttachmentKey_NotSync, kCMTimePositiveInfinity,
};
use objc2_core_video::{
    CVMetalTexture, CVMetalTextureCache, CVMetalTextureGetTexture, CVPixelBuffer, CVPixelBufferGetBaseAddress,
    CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRow, CVPixelBufferGetBytesPerRowOfPlane,
    CVPixelBufferGetHeight, CVPixelBufferGetHeightOfPlane, CVPixelBufferGetPixelFormatType, CVPixelBufferGetPlaneCount,
    CVPixelBufferGetWidth, CVPixelBufferGetWidthOfPlane, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress, kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
    kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange, kCVPixelFormatType_420YpCbCr8VideoRange_8A_TriPlanar,
    kCVPixelFormatType_420YpCbCr10BiPlanarFullRange, kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange,
    kCVPixelFormatType_422YpCbCr8BiPlanarFullRange, kCVPixelFormatType_422YpCbCr8BiPlanarVideoRange,
    kCVPixelFormatType_422YpCbCr10BiPlanarFullRange, kCVPixelFormatType_422YpCbCr10BiPlanarVideoRange,
    kCVPixelFormatType_444YpCbCr8BiPlanarFullRange, kCVPixelFormatType_444YpCbCr8BiPlanarVideoRange,
    kCVPixelFormatType_444YpCbCr10BiPlanarFullRange, kCVPixelFormatType_444YpCbCr10BiPlanarVideoRange,
    kCVPixelFormatType_4444AYpCbCr16, kCVReturnSuccess,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use objc2_metal::{MTLDevice, MTLPixelFormat, MTLTexture};

use super::{audio::seconds, dictionary, guarded, native_error, number};
use crate::{
    AudioShape, MediaError, MediaInfo, MediaShape, SourceInfo, VideoShape,
    decode::{ColourTags, stated_peak},
    mp4::Starts,
    planes::{Chroma, PlaneFormat, Planes},
};

const TIME_TOLERANCE_S: f64 = 2e-6;
const NTSC_TOLERANCE: f64 = 2e-3;

struct Clip {
    asset: Retained<AVURLAsset>,
    track: Retained<AVAssetTrack>,
    format: Format,
}

struct Format {
    codec: &'static str,
    width: u32,
    height: u32,
    planes: PlaneFormat,
    full_range: bool,
    turn: Turn,
    description: CFRetained<CMFormatDescription>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Turn {
    swap: bool,
    flip_x: bool,
    flip_y: bool,
}

impl Turn {
    fn from_transform(transform: CGAffineTransform) -> Option<Self> {
        let CGAffineTransform { a, b, c, d, .. } = transform;
        let zero = |value: f64| value.abs() < 1e-6;
        let unit = |value: f64| (value.abs() - 1.0).abs() < 1e-6;
        if zero(b) && zero(c) && unit(a) && unit(d) {
            Some(Self { swap: false, flip_x: a < 0.0, flip_y: d < 0.0 })
        } else if zero(a) && zero(d) && unit(b) && unit(c) {
            Some(Self { swap: true, flip_x: c < 0.0, flip_y: b < 0.0 })
        } else {
            None
        }
    }
}

struct Side<'a> {
    bytes: &'a [u8],
    width: usize,
    height: usize,
    stride: usize,
    step: usize,
    offset: usize,
}

impl Side<'_> {
    fn copy(&self, turn: Turn, shift: Option<u32>, out: &mut [u8]) {
        if !turn.swap && !turn.flip_x && !turn.flip_y {
            if self.step == 1 && shift.is_none() {
                if self.stride == self.width {
                    let len = self.width * self.height;
                    out[..len].copy_from_slice(&self.bytes[self.offset..self.offset + len]);
                } else {
                    for (row, out_row) in out.chunks_exact_mut(self.width).take(self.height).enumerate() {
                        let start = self.offset + row * self.stride;
                        out_row.copy_from_slice(&self.bytes[start..start + self.width]);
                    }
                }
                return;
            }
            if let Some(shift) = shift
                && self.step == 2
            {
                let row_bytes = self.width * 2;
                for (row, out_row) in out.chunks_exact_mut(row_bytes).take(self.height).enumerate() {
                    let start = self.offset + row * self.stride;
                    let src_row = &self.bytes[start..start + row_bytes];
                    for (dst, src) in out_row.as_chunks_mut::<2>().0.iter_mut().zip(src_row.as_chunks::<2>().0) {
                        *dst = (u16::from_le_bytes(*src) >> shift).to_le_bytes();
                    }
                }
                return;
            }
        }
        let (step, stride) = (self.step as isize, self.stride as isize);
        let (columns, rows, mut across, mut down) =
            if turn.swap { (self.height, self.width, stride, step) } else { (self.width, self.height, step, stride) };
        let mut origin = self.offset as isize;
        if turn.flip_x {
            origin += (columns as isize - 1) * across;
            across = -across;
        }
        if turn.flip_y {
            origin += (rows as isize - 1) * down;
            down = -down;
        }
        let sample = if shift.is_some() { 2 } else { 1 };
        for (row, out) in out.chunks_exact_mut(columns * sample).take(rows).enumerate() {
            let first = origin + row as isize * down;
            let at = (0..columns as isize).map(|column| (first + column * across) as usize);
            match shift {
                None => out.iter_mut().zip(at).for_each(|(out, at)| *out = self.bytes[at]),
                Some(shift) => {
                    for (out, at) in out.as_chunks_mut::<2>().0.iter_mut().zip(at) {
                        *out = (u16::from_le_bytes([self.bytes[at], self.bytes[at + 1]]) >> shift).to_le_bytes();
                    }
                }
            }
        }
    }
}

pub(crate) struct FrameReader {
    reader: Retained<AVAssetReader>,
    output: Retained<AVAssetReaderTrackOutput>,
    times: Vec<f64>,
    next: usize,
    pixel_format: u32,
    planes: PlaneFormat,
    turn: Turn,
    name: String,
}

// SAFETY: the reader and its output are made on one thread and moved once to the read-ahead thread, which makes
// every later call; no other reference to them is kept.
unsafe impl Send for FrameReader {}

impl FrameReader {
    pub(crate) fn open(path: &Path, info: &SourceInfo, start: usize) -> Result<Self, MediaError> {
        let Clip { asset, track, format } = Clip::open(path)?;
        let pixel_format = pixel_format(format.planes, format.full_range)?;
        let settings = dictionary(vec![(pixel_format_key(), number(NSNumber::numberWithUnsignedInt(pixel_format)))]);
        let (reader, output) = track_reader(&asset, &track, Some(&settings), path)?;
        if start > 0 {
            let from = (info.pts[start - 1] + info.pts[start]) / 2.0 - info.start_time;
            // SAFETY: values only; the reader has not started.
            unsafe {
                reader.setTimeRange(CMTimeRange::new(CMTime::with_seconds(from, 1_000_000), kCMTimePositiveInfinity))
            };
        }
        // SAFETY: startReading runs once, after the output was added.
        if !unsafe { reader.startReading() } {
            return Err(failure(&reader, path));
        }
        Ok(Self {
            reader,
            output,
            times: info.pts.iter().map(|time| time - info.start_time).collect(),
            next: start,
            pixel_format,
            planes: format.planes,
            turn: format.turn,
            name: path.display().to_string(),
        })
    }

    pub(crate) fn read_into(&mut self, frame: &mut [u8]) -> Result<bool, MediaError> {
        while let Some(&expected) = self.times.get(self.next) {
            let Some(shown) = guarded("reading a video frame", || self.read_sample(expected, frame))? else {
                return Ok(false);
            };
            if shown {
                self.next += 1;
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn read_sample(&mut self, expected: f64, frame: &mut [u8]) -> Result<Option<bool>, MediaError> {
        // SAFETY: the reader is reading; nil means the end of the track or a failure.
        let Some(sample) = (unsafe { self.output.copyNextSampleBuffer() }) else {
            // SAFETY: a read of the reader's state.
            if unsafe { self.reader.status() } == AVAssetReaderStatus::Failed {
                return Err(failure(&self.reader, Path::new(&self.name)));
            }
            return Ok(None);
        };
        // SAFETY: reads of the sample's picture and time.
        let (picture, time) = unsafe { (sample.image_buffer(), sample.presentation_time_stamp()) };
        let Some(picture) = picture else {
            return Ok(Some(false));
        };
        let time = microseconds(time);
        if time < expected - TIME_TOLERANCE_S {
            return Ok(Some(false));
        }
        if time > expected + TIME_TOLERANCE_S {
            return Err(MediaError::native(format!(
                "{} has no decodable frame at {expected} s: the next one is at {time} s",
                self.name
            )));
        }
        copy_picture(&picture, self.pixel_format, self.planes, self.turn, frame)?;
        Ok(Some(true))
    }
}

fn copy_picture(
    picture: &CVPixelBuffer,
    pixel_format: u32,
    planes: PlaneFormat,
    turn: Turn,
    out: &mut [u8],
) -> Result<(), MediaError> {
    let failed = |what: &str| MediaError::native(format!("{what} a decoded picture failed"));
    let (width, height) = (CVPixelBufferGetWidth(picture), CVPixelBufferGetHeight(picture));
    if CVPixelBufferGetPixelFormatType(picture) != pixel_format || out.len() != planes.frame_len(width, height) {
        return Err(MediaError::native(format!(
            "AVFoundation decoded a {width}x{height} picture in a layout that was not asked for"
        )));
    }
    // SAFETY: a live buffer, locked for reading and unlocked below.
    if unsafe { CVPixelBufferLockBaseAddress(picture, CVPixelBufferLockFlags::ReadOnly) } != 0 {
        return Err(failed("locking"));
    }
    let sides = sides_of(picture, planes, width, height);
    if let Some(sides) = &sides {
        let shift = (planes.depth > 8).then(|| 16 - planes.depth);
        let mut rest = out;
        for side in sides {
            let (plane, after) = rest.split_at_mut(side.width * side.height * planes.sample_bytes());
            side.copy(turn, shift, plane);
            rest = after;
        }
    }
    let copied = sides.is_some();
    // SAFETY: the buffer was locked above with the same flags, and nothing borrows its bytes any more.
    unsafe { CVPixelBufferUnlockBaseAddress(picture, CVPixelBufferLockFlags::ReadOnly) };
    copied.then_some(()).ok_or_else(|| failed("reading"))
}

fn sides_of(picture: &CVPixelBuffer, planes: PlaneFormat, width: usize, height: usize) -> Option<Vec<Side<'_>>> {
    let bytes = |base: *mut core::ffi::c_void, len: usize| {
        // SAFETY: the caller locked the buffer and passes the length its rows and strides cover.
        (!base.is_null()).then(|| unsafe { slice::from_raw_parts(base.cast::<u8>().cast_const(), len) })
    };
    if CVPixelBufferGetPixelFormatType(picture) == kCVPixelFormatType_4444AYpCbCr16 {
        let stride = CVPixelBufferGetBytesPerRow(picture);
        let bytes = bytes(CVPixelBufferGetBaseAddress(picture), stride * (height - 1) + width * 8)?;
        // why: this format stores alpha, Y, Cb and Cr in that order; ffmpeg's planes end with alpha.
        let offsets = [2, 4, 6, 0];
        return Some(offsets.map(|offset| Side { bytes, width, height, stride, step: 8, offset }).into());
    }
    let sample = planes.sample_bytes();
    let plane = |index: usize, (width, height): (usize, usize), step: usize, offset: usize| {
        let stride = CVPixelBufferGetBytesPerRowOfPlane(picture, index);
        let bytes = bytes(CVPixelBufferGetBaseAddressOfPlane(picture, index), stride * (height - 1) + width * step)?;
        Some(Side { bytes, width, height, stride, step, offset })
    };
    let chroma = planes.chroma_size(width, height);
    let mut sides = vec![
        plane(0, (width, height), sample, 0)?,
        plane(1, chroma, 2 * sample, 0)?,
        plane(1, chroma, 2 * sample, sample)?,
    ];
    if planes.alpha {
        sides.push(plane(2, (width, height), sample, 0)?);
    }
    Some(sides)
}

fn pixel_format_key() -> &'static NSString {
    // SAFETY: a CoreVideo constant that is never written; CFString and NSString are toll-free bridged.
    unsafe { &*core::ptr::from_ref(kCVPixelBufferPixelFormatTypeKey).cast::<NSString>() }
}

fn pixel_format(planes: PlaneFormat, full_range: bool) -> Result<u32, MediaError> {
    let format = match (planes.chroma, planes.depth, planes.alpha, full_range) {
        (Chroma::Yuv420, 8, true, false) => kCVPixelFormatType_420YpCbCr8VideoRange_8A_TriPlanar,
        (Chroma::Yuv444, 12, true, false) => kCVPixelFormatType_4444AYpCbCr16,
        (Chroma::Yuv420, 8, false, false) => kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
        (Chroma::Yuv420, 8, false, true) => kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
        (Chroma::Yuv422, 8, false, false) => kCVPixelFormatType_422YpCbCr8BiPlanarVideoRange,
        (Chroma::Yuv422, 8, false, true) => kCVPixelFormatType_422YpCbCr8BiPlanarFullRange,
        (Chroma::Yuv444, 8, false, false) => kCVPixelFormatType_444YpCbCr8BiPlanarVideoRange,
        (Chroma::Yuv444, 8, false, true) => kCVPixelFormatType_444YpCbCr8BiPlanarFullRange,
        (Chroma::Yuv420, 10, false, false) => kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange,
        (Chroma::Yuv420, 10, false, true) => kCVPixelFormatType_420YpCbCr10BiPlanarFullRange,
        (Chroma::Yuv422, 10, false, false) => kCVPixelFormatType_422YpCbCr10BiPlanarVideoRange,
        (Chroma::Yuv422, 10, false, true) => kCVPixelFormatType_422YpCbCr10BiPlanarFullRange,
        (Chroma::Yuv444, 10, false, false) => kCVPixelFormatType_444YpCbCr10BiPlanarVideoRange,
        (Chroma::Yuv444, 10, false, true) => kCVPixelFormatType_444YpCbCr10BiPlanarFullRange,
        _ => {
            return Err(MediaError::native(format!(
                "AVFoundation gives no {} pictures; install ffmpeg to read this clip",
                planes.name()
            )));
        }
    };
    Ok(format)
}

#[allow(deprecated, reason = "local files load synchronously")]
fn open_asset(path: &Path) -> Result<Retained<AVURLAsset>, MediaError> {
    std::fs::metadata(path).map_err(|error| MediaError::io(format!("reading {}", path.display()), error))?;
    let url = NSURL::from_file_path(path)
        .ok_or_else(|| MediaError::invalid_config(format!("{} is not a file path", path.display())))?;
    // SAFETY: a framework global that is never written after load.
    let precise = unsafe { AVURLAssetPreferPreciseDurationAndTimingKey };
    let options = dictionary(vec![(precise, number(NSNumber::numberWithBool(true)))]);
    // SAFETY: the URL and the options are live, and the option takes a boolean number.
    Ok(unsafe { AVURLAsset::initWithURL_options(AVURLAsset::alloc(), &url, Some(&options)) })
}

#[allow(deprecated, reason = "local files load synchronously")]
fn tracks(asset: &AVURLAsset, media_type: &AVMediaType) -> Vec<Retained<AVAssetTrack>> {
    // SAFETY: a read of the asset's tracks for this media type.
    unsafe { asset.tracksWithMediaType(media_type) }.to_vec()
}

fn video_track(asset: &AVURLAsset) -> Result<Option<Retained<AVAssetTrack>>, MediaError> {
    Ok(tracks(asset, constant!(AVMediaTypeVideo)).into_iter().next())
}

fn stream_of(track: &AVAssetTrack) -> u64 {
    // SAFETY: a read of the track's id.
    u64::try_from(unsafe { track.trackID() } - 1).unwrap_or(0)
}

fn unreadable(path: &Path) -> MediaError {
    MediaError::native(format!("AVFoundation cannot read {}; install ffmpeg to read it", path.display()))
}

fn track_reader(
    asset: &AVURLAsset,
    track: &AVAssetTrack,
    settings: Option<&NSDictionary<NSString, objc2::runtime::AnyObject>>,
    path: &Path,
) -> Result<(Retained<AVAssetReader>, Retained<AVAssetReaderTrackOutput>), MediaError> {
    // SAFETY: the asset is live; the reader is owned by the returned value.
    let reader = unsafe { AVAssetReader::assetReaderWithAsset_error(asset) }
        .map_err(|error| native_error(&format!("reading {}", path.display()), &error))?;
    // SAFETY: the track belongs to the reader's asset, and the settings are live.
    let output = unsafe { AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(track, settings) };
    // SAFETY: the samples are only read.
    unsafe { output.setAlwaysCopiesSampleData(false) };
    // SAFETY: a read of whether the reader accepts the output; it has not started.
    if !unsafe { reader.canAddOutput(&output) } {
        return Err(MediaError::native(format!("AVAssetReader refuses the video track of {}", path.display())));
    }
    // SAFETY: canAddOutput was checked above, and the reader has not started.
    unsafe { reader.addOutput(&output) };
    Ok((reader, output))
}

impl Clip {
    #[allow(deprecated, reason = "local files load synchronously")]
    fn open(path: &Path) -> Result<Self, MediaError> {
        let asset = open_asset(path)?;
        let Some(track) = video_track(&asset)? else {
            let has_audio = !tracks(&asset, constant!(AVMediaTypeAudio)).is_empty();
            return Err(if has_audio {
                MediaError::no_video_stream(path.display().to_string())
            } else {
                MediaError::native(format!(
                    "AVFoundation finds no video in {}; install ffmpeg to read it",
                    path.display()
                ))
            });
        };
        let format = Format::of(&track, path)?;
        Ok(Self { asset, track, format })
    }

    #[allow(deprecated, reason = "local files load synchronously")]
    fn edits(&self) -> Vec<Edit> {
        // SAFETY: a read of the track's edit list.
        let segments = unsafe { self.track.segments() }.to_vec();
        // SAFETY: reads of each segment's kind and its two time ranges.
        let mappings = segments
            .iter()
            .filter(|segment| !unsafe { segment.isEmpty() })
            .map(|segment| unsafe { segment.timeMapping() });
        mappings
            .map(|CMTimeMapping { source, target }| Edit {
                stored: seconds(source.start),
                length: seconds(source.duration),
                shown: seconds(target.start),
                shown_length: seconds(target.duration),
            })
            .collect()
    }

    fn times(&self, path: &Path) -> Result<Vec<Sample>, MediaError> {
        let (reader, output) = track_reader(&self.asset, &self.track, None, path)?;
        // SAFETY: startReading runs once, after the output was added.
        if !unsafe { reader.startReading() } {
            return Err(failure(&reader, path));
        }
        let edits = self.edits();
        let mut samples = Vec::new();
        // SAFETY: the reader is reading; nil means the end of the track or a failure.
        while let Some(sample) = autoreleasepool(|_| unsafe { output.copyNextSampleBuffer() }) {
            // SAFETY: reads of the sample's count and times.
            let (count, time, duration) =
                unsafe { (sample.num_samples(), sample.presentation_time_stamp(), sample.duration()) };
            if count == 0 {
                continue;
            }
            if count != 1 {
                return Err(MediaError::native(format!(
                    "AVFoundation packs {count} frames of {} together",
                    path.display()
                )));
            }
            let (stored, key) = (seconds(time), is_sync(&sample));
            samples.extend(edits.iter().filter_map(|edit| edit.shown_at(stored)).map(|time| Sample {
                time,
                duration: Some(microseconds(duration)).filter(|duration| duration.is_finite()),
                key,
            }));
        }
        // SAFETY: a read of the reader's state.
        if unsafe { reader.status() } == AVAssetReaderStatus::Failed {
            return Err(failure(&reader, path));
        }
        samples.sort_by(|a, b| a.time.total_cmp(&b.time));
        if samples.is_empty() {
            return Err(MediaError::native(format!("{} has no frames", path.display())));
        }
        Ok(samples)
    }
}

struct Edit {
    stored: f64,
    length: f64,
    shown: f64,
    shown_length: f64,
}

impl Edit {
    fn shown_at(&self, stored: f64) -> Option<f64> {
        let into = stored - self.stored;
        let inside = into > -TIME_TOLERANCE_S && into < self.length - TIME_TOLERANCE_S;
        let shown = self.shown + into * self.shown_length / self.length;
        inside.then_some((shown * 1e6).round() / 1e6)
    }
}

struct Sample {
    time: f64,
    duration: Option<f64>,
    key: bool,
}

fn is_sync(sample: &CMSampleBuffer) -> bool {
    // SAFETY: a read; the array holds one CFDictionary for each sample.
    let Some(attachments) = (unsafe { sample.sample_attachments_array(false) }) else {
        return true;
    };
    if attachments.is_empty() {
        return true;
    }
    // SAFETY: the array has a first element, a dictionary with CFString keys.
    let first = unsafe { &*attachments.value_at_index(0).cast::<CFDictionary>() };
    // SAFETY: a CoreMedia constant that is never written.
    let not_sync = entry::<CFBoolean>(first, unsafe { kCMSampleAttachmentKey_NotSync });
    !not_sync.is_some_and(|not_sync| not_sync.as_bool())
}

fn entry<T: ConcreteType>(dictionary: &CFDictionary, key: &CFString) -> Option<CFRetained<T>> {
    // SAFETY: the CoreMedia dictionaries read here have CFString keys and CFType values.
    let typed = unsafe { &*core::ptr::from_ref(dictionary).cast::<CFDictionary<CFString, CFType>>() };
    typed.get(key)?.downcast::<T>().ok()
}

impl Format {
    #[allow(deprecated, reason = "local files load synchronously")]
    fn of(track: &AVAssetTrack, path: &Path) -> Result<Self, MediaError> {
        // SAFETY: a read of the track's format descriptions, which are CMFormatDescription objects.
        let formats = unsafe { track.formatDescriptions() };
        let first = formats
            .firstObject()
            .ok_or_else(|| MediaError::native(format!("AVFoundation gives no video format for {}", path.display())))?;
        // SAFETY: a video track's format descriptions are CMFormatDescription objects, toll-free as AnyObject.
        let description =
            unsafe { CFRetained::retain(core::ptr::NonNull::from(&*first).cast::<CMFormatDescription>()) };
        // SAFETY: reads of a live video format description.
        let (subtype, size) =
            unsafe { (description.media_sub_type(), CMVideoFormatDescriptionGetDimensions(&description)) };
        let atom = |name: &'static str| {
            // SAFETY: a CoreMedia constant that is never written.
            let atoms = extension::<CFDictionary>(&description, unsafe {
                kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms
            })?;
            Some(entry::<CFData>(&atoms, &CFString::from_static_str(name))?.to_vec())
        };
        // SAFETY: CoreMedia constants that are never written.
        let (alpha_key, range_key) = unsafe {
            (kCMFormatDescriptionExtension_ContainsAlphaChannel, kCMFormatDescriptionExtension_FullRangeVideo)
        };
        let flag = |key| extension::<CFBoolean>(&description, key).is_some_and(|flag| flag.as_bool());
        let (codec, planes) = match &subtype.to_be_bytes() {
            b"avc1" | b"avc3" => ("h264", atom("avcC").map_or(Some((Chroma::Yuv420, 8)), |atom| avc_format(&atom))),
            b"hvc1" | b"hev1" | b"dvh1" | b"dvhe" | b"muxa" => {
                ("hevc", atom("hvcC").map_or(Some((Chroma::Yuv420, 8)), |atom| hevc_format(&atom)))
            }
            b"apco" | b"apcs" | b"apcn" | b"apch" => ("prores", Some((Chroma::Yuv422, 10))),
            b"ap4h" | b"ap4x" => ("prores", Some((Chroma::Yuv444, 12))),
            other => {
                return Err(MediaError::native(format!(
                    "{} is {} video; without ffmpeg only H.264, HEVC and ProRes are read, so install ffmpeg",
                    path.display(),
                    String::from_utf8_lossy(other)
                )));
            }
        };
        let (chroma, depth) = planes.ok_or_else(|| {
            MediaError::native(format!("{} has an unusual pixel format; install ffmpeg to read it", path.display()))
        })?;
        // SAFETY: a read of the track's transform.
        let turn = Turn::from_transform(unsafe { track.preferredTransform() }).ok_or_else(|| {
            MediaError::native(format!("{} is rotated by an odd angle; install ffmpeg to read it", path.display()))
        })?;
        // why: a quarter turn makes 4:2:2 into 4:4:0, which nothing reads, so the chroma is asked for in full.
        let chroma = if turn.swap && chroma == Chroma::Yuv422 { Chroma::Yuv444 } else { chroma };
        let alpha = depth == 12 || (codec == "hevc" && flag(alpha_key));
        Ok(Self {
            codec,
            width: u32::try_from(size.width).unwrap_or(0),
            height: u32::try_from(size.height).unwrap_or(0),
            planes: PlaneFormat { chroma, depth, alpha },
            full_range: flag(range_key),
            turn,
            description,
        })
    }

    fn text(&self, key: &CFString) -> Option<String> {
        extension::<CFString>(&self.description, key).map(|text| text.to_string())
    }

    fn aspect(&self) -> f64 {
        // SAFETY: a CoreMedia constant that is never written.
        let key = unsafe { kCMFormatDescriptionExtension_PixelAspectRatio };
        let ratio = extension::<CFDictionary>(&self.description, key).and_then(|ratio| {
            let side = |name| entry::<CFNumber>(&ratio, &CFString::from_static_str(name))?.as_f64();
            Some(side("HorizontalSpacing")? / side("VerticalSpacing")?)
        });
        ratio.filter(|ratio| ratio.is_finite() && *ratio > 0.0).unwrap_or(1.0)
    }

    fn peak_nits(&self) -> f32 {
        // SAFETY: CoreMedia constants that are never written.
        let (light_key, mastering_key) = unsafe {
            (
                kCMFormatDescriptionExtension_ContentLightLevelInfo,
                kCMFormatDescriptionExtension_MasteringDisplayColorVolume,
            )
        };
        let light = extension::<CFData>(&self.description, light_key).map(|data| data.to_vec());
        let mastering = extension::<CFData>(&self.description, mastering_key).map(|data| data.to_vec());
        stated_peak(light.as_deref().and_then(content_light), mastering.as_deref().and_then(mastering_peak))
    }

    fn tags(&self) -> [Option<String>; 4] {
        // SAFETY: CoreMedia constants that are never written.
        let [transfer, matrix, primaries, siting] = unsafe {
            [
                kCMFormatDescriptionExtension_TransferFunction,
                kCMFormatDescriptionExtension_YCbCrMatrix,
                kCMFormatDescriptionExtension_ColorPrimaries,
                kCMFormatDescriptionExtension_ChromaLocationTopField,
            ]
        }
        .map(|key| self.text(key));
        [transfer, matrix, primaries, siting].map(|tag| tag.map(|tag| ffmpeg_tag(&tag).to_owned()))
    }
}

fn extension<T: ConcreteType>(description: &CMFormatDescription, key: &CFString) -> Option<CFRetained<T>> {
    // SAFETY: a read of one extension of a live description.
    unsafe { description.extension(key) }?.downcast::<T>().ok()
}

fn ffmpeg_tag(tag: &str) -> &str {
    match tag {
        "SMPTE_ST_2084_PQ" => "smpte2084",
        "ITU_R_2100_HLG" => "arib-std-b67",
        "ITU_R_709_2" => "bt709",
        "ITU_R_601_4" => "smpte170m",
        "ITU_R_2020" => "bt2020nc",
        "SMPTE_240M_1995" => "smpte240m",
        "Center" => "center",
        "TopLeft" => "topleft",
        "Top" => "top",
        "Left" => "left",
        other => other,
    }
}

fn content_light(atom: &[u8]) -> Option<f64> {
    Some(f64::from(u16::from_be_bytes(*atom.first_chunk()?)))
}

fn mastering_peak(atom: &[u8]) -> Option<f64> {
    Some(f64::from(u32::from_be_bytes(*atom.get(16..)?.first_chunk()?)) / 10_000.0)
}

fn chroma_format(value: u8) -> Option<Chroma> {
    match value & 3 {
        1 => Some(Chroma::Yuv420),
        2 => Some(Chroma::Yuv422),
        3 => Some(Chroma::Yuv444),
        _ => None,
    }
}

fn even_depth(chroma: Option<Chroma>, depth: u8) -> Option<(Chroma, u32)> {
    let depth = u32::from(depth & 7) + 8;
    chroma.filter(|_| depth == 8 || depth == 10).map(|chroma| (chroma, depth))
}

fn hevc_format(atom: &[u8]) -> Option<(Chroma, u32)> {
    even_depth(chroma_format(*atom.get(16)?), *atom.get(17)?)
}

fn avc_format(atom: &[u8]) -> Option<(Chroma, u32)> {
    let profile = *atom.get(1)?;
    if matches!(profile, 66 | 77 | 88) {
        return Some((Chroma::Yuv420, 8));
    }
    let mut at = 5;
    for mask in [0x1F, 0xFF] {
        let sets = *atom.get(at)? & mask;
        at += 1;
        for _ in 0..sets {
            at += 2 + usize::from(u16::from_be_bytes([*atom.get(at)?, *atom.get(at + 1)?]));
        }
    }
    match atom.get(at..at + 2) {
        Some(&[chroma, depth]) => even_depth(chroma_format(chroma), depth),
        _ => (profile == 100).then_some((Chroma::Yuv420, 8)),
    }
}

fn microseconds(time: CMTime) -> f64 {
    (seconds(time) * 1e6).round() / 1e6
}

fn failure(reader: &AVAssetReader, path: &Path) -> MediaError {
    let context = format!("reading {}", path.display());
    // SAFETY: a read of the reader's error.
    match unsafe { reader.error() } {
        Some(error) => native_error(&context, &error),
        None => MediaError::native(format!("{context} failed")),
    }
}

pub(crate) fn probe(path: &Path) -> Result<SourceInfo, MediaError> {
    let clip = Clip::open(path)?;
    let video = video_shape(&clip.track, &clip.format, path)?;
    let samples = clip.times(path)?;
    let keys = samples.iter().enumerate().filter(|(_, sample)| sample.key).map(|(index, _)| index).collect();
    let last_duration = samples.last().and_then(|sample| sample.duration);
    let start = Starts::read(path).file_s;
    let times = samples.iter().map(|sample| sample.time - start).collect();
    let has_audio = !tracks(&clip.asset, constant!(AVMediaTypeAudio)).is_empty();
    Ok(SourceInfo::new(video, (times, keys, last_duration), -start, has_audio, true))
}

pub(crate) fn shape(path: &Path) -> Result<MediaShape, MediaError> {
    let asset = open_asset(path)?;
    let video = video_track(&asset)?.map(|track| video_shape(&track, &Format::of(&track, path)?, path)).transpose()?;
    let audio = tracks(&asset, constant!(AVMediaTypeAudio)).into_iter().next();
    if video.is_none() && audio.is_none() {
        return Err(unreadable(path));
    }
    // SAFETY: a read of the asset's duration.
    let length = microseconds(unsafe { asset.duration() }) - Starts::read(path).file_s;
    let audio = audio.map(|track| {
        let (rate, channels) = super::pcm::shape(&track).unwrap_or_default();
        AudioShape { stream: stream_of(&track), channels, sample_rate: rate as u32 }
    });
    Ok(MediaShape {
        native: true,
        seconds: Some(length).filter(|length| length.is_finite()),
        start_time: 0.0,
        audio,
        video,
    })
}

fn video_shape(track: &AVAssetTrack, format: &Format, path: &Path) -> Result<VideoShape, MediaError> {
    let sar = format.aspect();
    let stretched_width = (!format.turn.swap && (sar - 1.0).abs() > 1e-9)
        .then(|| (f64::from(format.width) * sar).round() as u32)
        .filter(|width| *width > 0 && *width != format.width);
    let (width, height) = if format.turn.swap { (format.height, format.width) } else { (format.width, format.height) };
    if width == 0 || height == 0 {
        return Err(unreadable(path));
    }
    let [transfer, matrix, primaries, siting] = format.tags();
    let untagged_hd = matrix.is_none() && height >= 720;
    let colour = ColourTags {
        transfer: transfer.as_deref(),
        matrix: matrix.as_deref(),
        wide_gamut: primaries.as_deref() == Some("bt2020nc"),
        siting: siting.as_deref(),
        full_range: format.full_range,
        peak_nits: format.peak_nits(),
        quarter_turn: format.turn.swap,
    }
    .colour(untagged_hd)
    .ok_or_else(|| {
        MediaError::native(format!("{} has a colour matrix that is not read without ffmpeg", path.display()))
    })?;
    // SAFETY: a read of the track's frame rate.
    let fps = standard_rate(f64::from(unsafe { track.nominalFrameRate() }));
    Ok(VideoShape {
        codec: format.codec.to_owned(),
        width: stretched_width.unwrap_or(width),
        height,
        stream: stream_of(track),
        fps: Some(fps).filter(|fps| *fps > 0.0),
        has_alpha: format.planes.alpha,
        pix_fmt: format.planes.name(),
        vp9_alpha: false,
        untagged_hd,
        stretched_width,
        planes: Some(Planes {
            format: format.planes,
            colour,
            premultiplied: format.planes.alpha && format.codec == "hevc",
            width: width as usize,
            height: height as usize,
        }),
        rounding: 0.0,
    })
}

#[allow(deprecated, reason = "local files load synchronously")]
pub(crate) fn describe(path: &Path) -> Result<MediaInfo, MediaError> {
    let asset = open_asset(path)?;
    let video = video_track(&asset)?;
    let audio = !tracks(&asset, constant!(AVMediaTypeAudio)).is_empty();
    // SAFETY: a read of the asset's duration.
    let duration = seconds(unsafe { asset.duration() }) - Starts::read(path).file_s;
    if video.is_none() && !audio {
        return Err(unreadable(path));
    }
    let size = video.as_ref().map(|track| {
        // SAFETY: reads of the track's size and frame rate.
        unsafe { (track.naturalSize(), f64::from(track.nominalFrameRate())) }
    });
    Ok(MediaInfo {
        duration: (duration * 1e6).round() / 1e6,
        has_audio: audio,
        has_video: video.is_some(),
        width: size.map_or(0, |(size, _)| size.width.round() as u32),
        height: size.map_or(0, |(size, _)| size.height.round() as u32),
        fps: size.map(|(_, fps)| standard_rate(fps)).filter(|fps| *fps > 0.0),
    })
}

fn standard_rate(fps: f64) -> f64 {
    let ntsc = (fps * 1.001).round() * 1000.0 / 1001.0;
    [fps.round(), ntsc].into_iter().find(|rate| (rate - fps).abs() < NTSC_TOLERANCE).unwrap_or(fps)
}

#[allow(dead_code)]
pub(crate) struct MetalTextureCache {
    cache: CFRetained<CVMetalTextureCache>,
}

#[allow(dead_code)]
impl MetalTextureCache {
    pub(crate) fn new(device: &ProtocolObject<dyn MTLDevice>) -> Result<Self, MediaError> {
        let mut created: *mut CVMetalTextureCache = std::ptr::null_mut();
        // SAFETY: `device` is a live Metal device and `created` is valid for one write.
        let status = unsafe { CVMetalTextureCache::create(None, None, device, None, NonNull::from(&mut created)) };
        let Some(cache) = NonNull::new(created).filter(|_| status == kCVReturnSuccess) else {
            return Err(MediaError::Native { message: format!("CVMetalTextureCacheCreate returned {status}") });
        };
        // SAFETY: `create` returns a +1 CoreFoundation reference owned by `CFRetained`.
        Ok(Self { cache: unsafe { CFRetained::from_raw(cache) } })
    }

    pub(crate) fn wrap_420v(&self, buffer: &CVPixelBuffer) -> Result<BiPlanarMetalTextures, MediaError> {
        let pixel_format = CVPixelBufferGetPixelFormatType(buffer);
        if pixel_format != kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange {
            return Err(MediaError::Native {
                message: format!(
                    "expected 420v pixel buffer ({kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange:#x}), got {pixel_format:#x}"
                ),
            });
        }
        let planes = CVPixelBufferGetPlaneCount(buffer);
        if planes != 2 {
            return Err(MediaError::Native {
                message: format!("expected biplanar 420v buffer with 2 planes, got {planes}"),
            });
        }
        let (luma_w, luma_h) = (CVPixelBufferGetWidthOfPlane(buffer, 0), CVPixelBufferGetHeightOfPlane(buffer, 0));
        let (chroma_w, chroma_h) = (CVPixelBufferGetWidthOfPlane(buffer, 1), CVPixelBufferGetHeightOfPlane(buffer, 1));
        if luma_w == 0 || luma_h == 0 || chroma_w == 0 || chroma_h == 0 {
            return Err(MediaError::Native {
                message: format!("invalid 420v plane dimensions: luma {luma_w}x{luma_h}, chroma {chroma_w}x{chroma_h}"),
            });
        }
        // why: retaining per-frame CVMetalTexture instead of caching MTLTexture avoids pinning IOSurface memory across frames.
        let luma = self.create_plane_texture(buffer, MTLPixelFormat::R8Unorm, luma_w, luma_h, 0)?;
        let chroma = self.create_plane_texture(buffer, MTLPixelFormat::RG8Unorm, chroma_w, chroma_h, 1)?;
        Ok(BiPlanarMetalTextures { luma, chroma })
    }

    fn create_plane_texture(
        &self,
        buffer: &CVPixelBuffer,
        pixel_format: MTLPixelFormat,
        width: usize,
        height: usize,
        plane: usize,
    ) -> Result<CFRetained<CVMetalTexture>, MediaError> {
        let mut created: *mut CVMetalTexture = std::ptr::null_mut();
        // SAFETY: `self.cache` and `buffer` are live CoreVideo objects and `created` is valid for one write.
        let status = unsafe {
            CVMetalTextureCache::create_texture_from_image(
                None,
                &self.cache,
                buffer,
                None,
                pixel_format,
                width,
                height,
                plane,
                NonNull::from(&mut created),
            )
        };
        let Some(texture) = NonNull::new(created).filter(|_| status == kCVReturnSuccess) else {
            return Err(MediaError::Native {
                message: format!("CVMetalTextureCacheCreateTextureFromImage failed for plane {plane} with {status}"),
            });
        };
        // SAFETY: `create_texture_from_image` returns a +1 CoreFoundation reference owned by `CFRetained`.
        Ok(unsafe { CFRetained::from_raw(texture) })
    }

    pub(crate) fn flush(&self) {
        self.cache.flush(0);
    }
}

impl Drop for MetalTextureCache {
    fn drop(&mut self) {
        self.flush();
    }
}

#[allow(dead_code)]
pub(crate) struct BiPlanarMetalTextures {
    luma: CFRetained<CVMetalTexture>,
    chroma: CFRetained<CVMetalTexture>,
}

#[allow(dead_code)]
impl BiPlanarMetalTextures {
    pub(crate) fn luma_texture(&self) -> Option<Retained<ProtocolObject<dyn MTLTexture>>> {
        CVMetalTextureGetTexture(&self.luma)
    }

    pub(crate) fn chroma_texture(&self) -> Option<Retained<ProtocolObject<dyn MTLTexture>>> {
        CVMetalTextureGetTexture(&self.chroma)
    }

    pub(crate) fn plane_count(&self) -> usize {
        2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_plane_is_read_in_the_order_it_is_shown() {
        let bytes = [1, 2, 3, 0, 4, 5, 6, 0];
        let side = Side { bytes: &bytes, width: 3, height: 2, stride: 4, step: 1, offset: 0 };
        let turned = |a: f64, b: f64, c: f64, d: f64| {
            let transform = CGAffineTransform { a, b, c, d, tx: 0.0, ty: 0.0 };
            let mut out = vec![0; 6];
            side.copy(Turn::from_transform(transform).unwrap(), None, &mut out);
            out
        };
        assert_eq!(turned(1.0, 0.0, 0.0, 1.0), [1, 2, 3, 4, 5, 6]);
        assert_eq!(turned(0.0, 1.0, -1.0, 0.0), [4, 1, 5, 2, 6, 3], "a quarter turn clockwise");
        assert_eq!(turned(-1.0, 0.0, 0.0, -1.0), [6, 5, 4, 3, 2, 1]);
        assert_eq!(turned(0.0, -1.0, 1.0, 0.0), [3, 6, 2, 5, 1, 4], "a quarter turn counter-clockwise");
    }

    #[test]
    fn codec_configurations_give_the_chroma_and_depth() {
        let mut hevc = [0u8; 23];
        (hevc[16], hevc[17]) = (0xFD, 0xFA);
        assert_eq!(hevc_format(&hevc), Some((Chroma::Yuv420, 10)));
        assert_eq!(avc_format(&[1, 77, 0, 30, 0xFF, 0xE0, 0]), Some((Chroma::Yuv420, 8)));
        let high_422 = [1, 122, 0, 30, 0xFF, 0xE1, 0, 2, 9, 9, 1, 0, 1, 9, 0xFE, 0xFA, 0xFA, 0];
        assert_eq!(avc_format(&high_422), Some((Chroma::Yuv422, 10)));
        assert_eq!(avc_format(&[1, 110, 0, 30, 0xFF, 0xE0, 0]), None, "the depth is not stated");
    }

    #[test]
    fn a_nominal_rate_is_snapped_to_the_rate_it_stands_for() {
        assert_eq!(standard_rate(f64::from(29.97003_f32)), 30_000.0 / 1001.0);
        assert_eq!(standard_rate(f64::from(24.0_f32)), 24.0);
        assert_eq!(standard_rate(12.7), 12.7);
    }

    #[cfg(target_os = "macos")]
    fn make_metal_pixel_buffer(width: usize, height: usize, format: u32) -> CFRetained<CVPixelBuffer> {
        use objc2_core_video::{
            CVPixelBufferCreate, kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferMetalCompatibilityKey,
        };
        let key = |name: &'static CFString| -> &'static NSString {
            // SAFETY: CoreVideo key constants are immutable static CFStrings toll-free bridged to NSString.
            unsafe { &*core::ptr::from_ref(name).cast::<NSString>() }
        };
        // SAFETY: reading immutable CoreVideo framework key constants.
        let (surfaces_key, metal_key) = unsafe { (kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferMetalCompatibilityKey) };
        let empty = NSDictionary::<NSString, objc2::runtime::AnyObject>::from_retained_objects::<NSString>(&[], &[]);
        let attrs = dictionary(vec![
            (key(surfaces_key), super::super::object(&*empty)),
            (key(metal_key), number(NSNumber::numberWithBool(true))),
        ]);
        // SAFETY: NSDictionary and CFDictionary are toll-free bridged and `attrs` outlives the call.
        let attrs_cf = unsafe { &*core::ptr::from_ref(&*attrs).cast::<CFDictionary>() };
        let mut created: *mut CVPixelBuffer = std::ptr::null_mut();
        // SAFETY: `attrs_cf` holds valid CoreVideo attributes and `created` is valid for one write.
        let status = unsafe { CVPixelBufferCreate(None, width, height, format, Some(attrs_cf), NonNull::from(&mut created)) };
        assert_eq!(status, kCVReturnSuccess);
        let ptr = NonNull::new(created).expect("CVPixelBufferCreate returned null");
        // SAFETY: `CVPixelBufferCreate` returns a +1 CoreFoundation reference owned by `CFRetained`.
        unsafe { CFRetained::from_raw(ptr) }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn metal_texture_cache_wraps_420v_biplanar_zero_copy() {
        let Some(device) = objc2_metal::MTLCreateSystemDefaultDevice() else {
            return;
        };
        let cache = MetalTextureCache::new(&device).expect("create CVMetalTextureCache");
        let buffer = make_metal_pixel_buffer(64, 48, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
        let wrapped = cache.wrap_420v(&buffer).expect("wrap 420v pixel buffer");
        assert_eq!(wrapped.plane_count(), 2);

        let luma = wrapped.luma_texture().expect("luma MTLTexture");
        assert_eq!(luma.pixelFormat(), MTLPixelFormat::R8Unorm);
        assert_eq!(luma.width(), 64);
        assert_eq!(luma.height(), 48);

        let chroma = wrapped.chroma_texture().expect("chroma MTLTexture");
        assert_eq!(chroma.pixelFormat(), MTLPixelFormat::RG8Unorm);
        assert_eq!(chroma.width(), 32);
        assert_eq!(chroma.height(), 24);

        drop(luma);
        drop(chroma);
        drop(wrapped);
        cache.flush();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn metal_texture_cache_rejects_non_420v_pixel_buffer() {
        let Some(device) = objc2_metal::MTLCreateSystemDefaultDevice() else {
            return;
        };
        let cache = MetalTextureCache::new(&device).expect("create CVMetalTextureCache");
        let buffer = make_metal_pixel_buffer(16, 16, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange);
        assert!(cache.wrap_420v(&buffer).is_err());
    }
}
